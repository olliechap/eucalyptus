//! The tiled evaluator: runs a compiled graph over a region, tile by tile, on kernel jobs.
//!
//! A request names output pins and a region. Halo propagation ([`CompiledGraph::margins`])
//! says how far beyond the region each node must produce; that rectangle is cut along the
//! tile grid, and every piece is one job. Nodes run sources first, a node's pieces in
//! parallel. A piece's inputs are stitched from the pieces upstream that cover it plus the
//! node's halo, so a node never sees a tile edge. Results are memoised in a [`ProcCache`]
//! keyed by everything they depend on, so a second run, or a run after a change downstream,
//! computes only what changed. An offline run with a [`ProcDdc`] also reads pieces from and
//! writes them to the derived-data cache, so a later process or another machine gets them too.
//!
//! Before anything runs, the run looks pieces up from the requested outputs upstream: a node
//! whose readers found every piece they need in a cache is not run or loaded at all, so a warm
//! run reads only the outputs asked for.
//!
//! The output does not depend on the tile size, the worker count or the order jobs finish in:
//! each piece is a pure function of its inputs, results are stored by index, and the first
//! error is the first in node and tile order, not the first to happen.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_kernel::JobSystem;
use euc_reflect::settings::SettingValue;

use crate::ddc::ProcDdc;
use crate::field::MAX_FIELD_SAMPLES;
use crate::{
    CompiledGraph, CompiledNode, EvalMode, Field, GenContext, GridRect, InputSource, NodeInputs,
    NodeOutputs, NodeRegistry, NodeScope, NodeStableId, PinData, PinRef, PinType, ProcError,
    ProcNode, SourceInputs, TileKey,
};

/// `procgen.tile_size_m`: the edge of the tiles evaluation splits a domain into. Output does
/// not depend on it; smaller tiles use less memory per job.
pub const TILE_SIZE_M: &str = "procgen.tile_size_m";

/// How an [`Evaluator`] cuts up its work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EvalConfig {
    /// Tile edge in metres (`procgen.tile_size_m`).
    pub tile_size_m: f32,
}

impl Default for EvalConfig {
    fn default() -> Self {
        Self { tile_size_m: 512.0 }
    }
}

impl EvalConfig {
    /// The configuration with `procgen.tile_size_m` taken from a resolved settings value; a
    /// value that is not a number of at least one keeps the default.
    pub fn with_tile_size(mut self, value: &SettingValue) -> Self {
        let metres = match value {
            SettingValue::Int(v) => Some(*v as f32),
            SettingValue::Float(v) => Some(*v as f32),
            _ => None,
        };
        if let Some(metres) = metres.filter(|m| m.is_finite() && *m >= 1.0) {
            self.tile_size_m = metres;
        }
        self
    }

    /// The tile edge in whole samples at `resolution_m`: at least 1.
    pub fn tile_samples(&self, resolution_m: f32) -> u32 {
        let samples = (f64::from(self.tile_size_m) / f64::from(resolution_m)).round();
        if samples.is_finite() && samples >= 1.0 {
            samples.min(f64::from(1u32 << 24)) as u32
        } else {
            1
        }
    }
}

/// What to evaluate.
#[derive(Clone, Debug, PartialEq)]
pub struct EvalRequest {
    /// The output pins wanted. Only the nodes they depend on run.
    pub outputs: Vec<PinRef>,
    /// The samples wanted, on the lattice of the compiled graph's resolution.
    pub region: GridRect,
    /// The root seed of the run.
    pub seed: u64,
    pub mode: EvalMode,
}

/// Stops a run from another thread. Jobs that have started finish; the run then returns
/// [`ProcError::Cancelled`].
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What one node did in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeStats {
    pub node: NodeStableId,
    /// Pieces of this node the run needed.
    pub pieces: u32,
    /// How many of them came from a cache, in memory or the derived-data cache.
    pub cache_hits: u32,
    /// How many of the cache hits came from the derived-data cache ([`ProcDdc`]).
    pub ddc_hits: u32,
}

/// What a run did, node by node in evaluation order. Nodes the outputs do not depend on are
/// left out, and so are nodes no piece computed in the run reads: when every piece of the
/// requested outputs comes from a cache, only their nodes are listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GenStats {
    pub nodes: Vec<NodeStats>,
}

impl GenStats {
    /// Pieces computed in this run.
    pub fn computed(&self) -> u64 {
        self.nodes
            .iter()
            .map(|node| u64::from(node.pieces - node.cache_hits))
            .sum()
    }

    /// Pieces taken from a cache.
    pub fn cache_hits(&self) -> u64 {
        self.nodes
            .iter()
            .map(|node| u64::from(node.cache_hits))
            .sum()
    }

    /// Pieces taken from the derived-data cache.
    pub fn ddc_hits(&self) -> u64 {
        self.nodes.iter().map(|node| u64::from(node.ddc_hits)).sum()
    }
}

/// The result of a run: each requested pin's value over the requested region.
#[derive(Clone, Debug, PartialEq)]
pub struct GenOutput {
    /// One entry per requested pin, in request order.
    pub outputs: Vec<(PinRef, PinData)>,
    pub stats: GenStats,
}

impl GenOutput {
    pub fn get(&self, pin: &PinRef) -> Option<&PinData> {
        self.outputs
            .iter()
            .find(|(name, _)| name == pin)
            .map(|(_, data)| data)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking node is caught before it can poison anything here; if a lock is poisoned
    // all the same, the data under it is still whole (every update is one insert or remove).
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct CacheEntry {
    outputs: Arc<NodeOutputs>,
    bytes: u64,
    /// When the entry was last used; the lowest goes first when the cache is over its limit.
    stamp: u64,
}

#[derive(Default)]
struct CacheInner {
    entries: BTreeMap<[u8; 32], CacheEntry>,
    bytes: u64,
    clock: u64,
}

/// In-memory memoisation of node results, keyed by a hash of everything a result depends on:
/// the node's key, the seed, the resolution, the mode, the tile, the rectangle, and the
/// rectangles any global node upstream ran over. Shared by
/// the runs of one [`Evaluator`]; what it holds never changes what a run returns.
pub struct ProcCache {
    inner: Mutex<CacheInner>,
    limit_bytes: u64,
}

impl Default for ProcCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcCache {
    /// A cache that keeps everything until [`ProcCache::clear`].
    pub fn new() -> Self {
        Self::with_limit(u64::MAX)
    }

    /// A cache that, after each run, drops its least recently used results until it holds at
    /// most `limit_bytes` of sample data. A limit of 0 keeps nothing between runs.
    pub fn with_limit(limit_bytes: u64) -> Self {
        Self {
            inner: Mutex::new(CacheInner::default()),
            limit_bytes,
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.inner).entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The sample data held, in bytes.
    pub fn bytes(&self) -> u64 {
        lock(&self.inner).bytes
    }

    pub fn clear(&self) {
        *lock(&self.inner) = CacheInner::default();
    }

    fn get(&self, key: &[u8; 32]) -> Option<Arc<NodeOutputs>> {
        let mut inner = lock(&self.inner);
        inner.clock += 1;
        let stamp = inner.clock;
        let entry = inner.entries.get_mut(key)?;
        entry.stamp = stamp;
        Some(Arc::clone(&entry.outputs))
    }

    fn insert(&self, key: [u8; 32], outputs: Arc<NodeOutputs>) {
        let bytes = outputs.iter().map(|(_, data)| data.byte_size()).sum();
        let mut inner = lock(&self.inner);
        inner.clock += 1;
        let stamp = inner.clock;
        let entry = CacheEntry {
            outputs,
            bytes,
            stamp,
        };
        if let Some(old) = inner.entries.insert(key, entry) {
            inner.bytes -= old.bytes;
        }
        inner.bytes += bytes;
    }

    fn trim(&self) {
        let mut inner = lock(&self.inner);
        if inner.bytes <= self.limit_bytes {
            return;
        }
        let mut oldest: Vec<(u64, [u8; 32])> = inner
            .entries
            .iter()
            .map(|(key, entry)| (entry.stamp, *key))
            .collect();
        oldest.sort_unstable();
        for (_, key) in oldest {
            if inner.bytes <= self.limit_bytes {
                break;
            }
            if let Some(entry) = inner.entries.remove(&key) {
                inner.bytes -= entry.bytes;
            }
        }
    }
}

/// Where a piece's outputs came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Computed,
    Memory,
    Ddc,
}

/// A piece's outputs and where they came from.
type Sourced = (Arc<NodeOutputs>, Source);

/// What running a piece gives.
type PieceResult = Result<Sourced, ProcError>;

/// One job: a node over one rectangle.
#[derive(Clone, Copy)]
struct Piece {
    tile: Option<TileKey>,
    rect: GridRect,
}

/// What a node must produce in a run, and what it did produce.
struct NodePlan {
    pieces: Vec<Piece>,
    results: Vec<Arc<NodeOutputs>>,
    /// A hash of the rectangles the global nodes upstream ran over, and this node's own if
    /// it is global. The same for every run of a graph with no global node.
    domain: [u8; 32],
}

/// The most pieces one node may be cut into in a run.
const MAX_PIECES: u64 = 1 << 22;
/// The furthest from the origin a requested region may start, in samples.
const MAX_REGION_COORDINATE: u64 = 1 << 40;

/// How many tiles of `tile_samples` a side `rect` touches, without listing them.
fn tile_count(rect: GridRect, tile_samples: u32) -> u64 {
    if rect.is_empty() || tile_samples == 0 {
        return 0;
    }
    let t = i64::from(tile_samples);
    let (x1, z1) = rect.end();
    let across = ((x1 - 1).div_euclid(t) - rect.x.div_euclid(t) + 1) as u64;
    let down = ((z1 - 1).div_euclid(t) - rect.z.div_euclid(t) + 1) as u64;
    across.saturating_mul(down)
}

fn rect_bytes(rect: GridRect) -> [u8; 24] {
    let mut bytes = [0u8; 24];
    bytes[..8].copy_from_slice(&rect.x.to_le_bytes());
    bytes[8..16].copy_from_slice(&rect.z.to_le_bytes());
    bytes[16..20].copy_from_slice(&rect.w.to_le_bytes());
    bytes[20..].copy_from_slice(&rect.h.to_le_bytes());
    bytes
}

/// Runs compiled graphs. Holds the node registry, the cache and the tile size; a run borrows
/// a job system.
pub struct Evaluator<'r> {
    registry: &'r NodeRegistry,
    cache: ProcCache,
    config: EvalConfig,
    ddc: Option<Arc<ProcDdc>>,
    sources: Option<Arc<SourceInputs>>,
}

impl<'r> Evaluator<'r> {
    pub fn new(registry: &'r NodeRegistry, cache: ProcCache, config: EvalConfig) -> Self {
        Self {
            registry,
            cache,
            config,
            ddc: None,
            sources: None,
        }
    }

    /// The authored rasters source nodes read (PROC-23). Bind the graph to the same set
    /// ([`SourceInputs::bind`]) before compiling it, so each source's hash is in its node key.
    pub fn with_sources(mut self, sources: Arc<SourceInputs>) -> Self {
        self.sources = Some(sources);
        self
    }

    pub fn sources(&self) -> Option<&Arc<SourceInputs>> {
        self.sources.as_ref()
    }

    /// The evaluator with a derived-data cache behind its memory cache. Offline runs read a
    /// piece from it before computing the piece and write every piece they compute; runtime
    /// runs never touch it.
    pub fn with_ddc(mut self, ddc: Arc<ProcDdc>) -> Self {
        self.ddc = Some(ddc);
        self
    }

    pub fn cache(&self) -> &ProcCache {
        &self.cache
    }

    pub fn ddc(&self) -> Option<&Arc<ProcDdc>> {
        self.ddc.as_ref()
    }

    pub fn config(&self) -> EvalConfig {
        self.config
    }

    /// Evaluates `request` and waits for it. Pieces run as jobs on `jobs`; this thread helps.
    pub fn evaluate(
        &self,
        jobs: &JobSystem,
        graph: &CompiledGraph,
        request: &EvalRequest,
    ) -> Result<GenOutput, ProcError> {
        self.evaluate_with_cancel(jobs, graph, request, &CancelToken::new())
    }

    /// [`Evaluator::evaluate`], stopping with [`ProcError::Cancelled`] soon after `cancel` is
    /// set. Results finished before then stay in the cache.
    pub fn evaluate_with_cancel(
        &self,
        jobs: &JobSystem,
        graph: &CompiledGraph,
        request: &EvalRequest,
        cancel: &CancelToken,
    ) -> Result<GenOutput, ProcError> {
        let result = self.run(jobs, graph, request, cancel);
        self.cache.trim();
        result
    }

    fn run(
        &self,
        jobs: &JobSystem,
        graph: &CompiledGraph,
        request: &EvalRequest,
        cancel: &CancelToken,
    ) -> Result<GenOutput, ProcError> {
        if request.region.is_empty() {
            return Err(ProcError::EmptyRegion);
        }
        // Far enough from the ends of `i64` that no margin or tile arithmetic can overflow.
        let far = |v: i64| v.unsigned_abs() > MAX_REGION_COORDINATE;
        if far(request.region.x) || far(request.region.z) {
            return Err(ProcError::Field(format!(
                "the region {:?} is further than {MAX_REGION_COORDINATE} samples from the origin",
                request.region
            )));
        }
        let margins = graph.margins(&request.outputs)?;
        // A requested pin is stitched into one value over the whole region.
        for pin in &request.outputs {
            if request.region.sample_count() > MAX_FIELD_SAMPLES {
                return Err(ProcError::TooLarge {
                    node: pin.node,
                    samples: request.region.sample_count(),
                });
            }
        }
        let tile_samples = self.config.tile_samples(graph.resolution_m());
        let runtime = matches!(request.mode, EvalMode::Runtime { .. });

        // Plan: what each needed node must cover, cut along the tile grid.
        let mut plans: Vec<Option<NodePlan>> = Vec::with_capacity(graph.nodes().len());
        let mut nodes: Vec<Option<&dyn ProcNode>> = Vec::with_capacity(graph.nodes().len());
        for (node, margin) in graph.nodes().iter().zip(&margins) {
            let Some(margin) = *margin else {
                plans.push(None);
                nodes.push(None);
                continue;
            };
            let implementation = self
                .registry
                .get(&node.node_type)
                .ok_or_else(|| ProcError::UnknownNode(node.node_type.clone()))?;
            if runtime && !node.runtime_allowed {
                return Err(ProcError::OfflineNodeAtRuntime(node.node_type.clone()));
            }
            let need = request.region.expand(margin);
            if node.scope == NodeScope::Tiled && tile_count(need, tile_samples) > MAX_PIECES {
                return Err(ProcError::TooLarge {
                    node: node.id,
                    samples: need.sample_count(),
                });
            }
            // What this node's result depends on beyond its own piece: the rectangle every
            // global node upstream ran over (a global node's output changes with its domain).
            let mut domain = blake3::Hasher::new();
            for source in node.inputs.iter().flatten() {
                let upstream = plans[source.node]
                    .as_ref()
                    .expect("halo propagation plans every node a needed node reads");
                domain.update(&upstream.domain);
            }
            if node.scope != NodeScope::Tiled {
                domain.update(b"global");
                domain.update(&rect_bytes(need));
            }
            let domain = *domain.finalize().as_bytes();
            let pieces: Vec<Piece> = match node.scope {
                NodeScope::Tiled => need
                    .tiles(tile_samples)
                    .into_iter()
                    .map(|tile| Piece {
                        tile: Some(tile),
                        rect: tile.rect(tile_samples).intersect(need),
                    })
                    .collect(),
                NodeScope::Global => vec![Piece {
                    tile: None,
                    rect: need,
                }],
                NodeScope::GlobalThenTiled => {
                    return Err(ProcError::NodeFailed {
                        node: node.node_type.clone(),
                        reason: "two-level (GlobalThenTiled) evaluation is not built yet".into(),
                    })
                }
            };
            for piece in &pieces {
                let reads = piece.rect.expand(node.halo);
                if reads.sample_count() > MAX_FIELD_SAMPLES {
                    return Err(ProcError::TooLarge {
                        node: node.id,
                        samples: reads.sample_count(),
                    });
                }
            }
            plans.push(Some(NodePlan {
                pieces,
                results: Vec::new(),
                domain,
            }));
            nodes.push(Some(implementation));
        }

        // Look up: from the requested outputs upstream, take every piece a cache holds. A node
        // is wanted when a requested pin is on it or a wanted node reads it and has a piece no
        // cache holds; nodes that are not wanted neither run nor load.
        let count = graph.nodes().len();
        let mut wanted = vec![false; count];
        for pin in &request.outputs {
            wanted[graph.output(pin)?.node] = true;
        }
        let mut found: Vec<Vec<Option<Sourced>>> = vec![Vec::new(); count];
        for index in (0..count).rev() {
            let Some(plan) = &plans[index] else { continue };
            if !wanted[index] {
                continue;
            }
            if cancel.is_cancelled() {
                return Err(ProcError::Cancelled);
            }
            let node = &graph.nodes()[index];
            let slots: Vec<Mutex<Option<Sourced>>> =
                plan.pieces.iter().map(|_| Mutex::new(None)).collect();
            jobs.parallel_for(0..plan.pieces.len(), 1, |at| {
                let piece = plan.pieces[at];
                let key = cache_key(graph, node, piece, request, &plan.domain);
                *lock(&slots[at]) = self.lookup(node, piece, &key, !runtime);
            });
            let hits: Vec<_> = slots
                .into_iter()
                .map(|slot| slot.into_inner().unwrap_or_else(PoisonError::into_inner))
                .collect();
            if hits.iter().any(Option::is_none) {
                for source in node.inputs.iter().flatten() {
                    wanted[source.node] = true;
                }
            }
            found[index] = hits;
        }

        // Run: sources first; the pieces of one node no cache held, in parallel.
        let mut stats = GenStats::default();
        for index in 0..count {
            let Some(plan) = &plans[index] else { continue };
            if !wanted[index] {
                continue;
            }
            let node = &graph.nodes()[index];
            let implementation = nodes[index].expect("planned nodes have an implementation");
            let found = std::mem::take(&mut found[index]);
            let missing: Vec<usize> = (0..found.len()).filter(|at| found[*at].is_none()).collect();
            let slots: Vec<Mutex<Option<PieceResult>>> =
                missing.iter().map(|_| Mutex::new(None)).collect();
            let run_piece = |at: usize| {
                let result = if cancel.is_cancelled() {
                    Err(ProcError::Cancelled)
                } else {
                    self.piece(
                        graph,
                        node,
                        implementation,
                        plan.pieces[missing[at]],
                        &plans,
                        request,
                    )
                };
                *lock(&slots[at]) = Some(result);
            };
            jobs.parallel_for(0..missing.len(), 1, run_piece);

            // Results in piece order, so the first error is the first piece's, whatever ran
            // first.
            let mut computed = slots.into_iter().map(|slot| {
                slot.into_inner()
                    .unwrap_or_else(PoisonError::into_inner)
                    .expect("every piece ran")
            });
            let mut results = Vec::with_capacity(found.len());
            let (mut hits, mut ddc_hits) = (0, 0);
            for hit in found {
                let (outputs, source) = match hit {
                    Some(hit) => hit,
                    None => computed.next().expect("one result per missing piece")?,
                };
                hits += u32::from(source != Source::Computed);
                ddc_hits += u32::from(source == Source::Ddc);
                results.push(outputs);
            }
            stats.nodes.push(NodeStats {
                node: node.id,
                pieces: results.len() as u32,
                cache_hits: hits,
                ddc_hits,
            });
            plans[index].as_mut().expect("planned").results = results;
        }

        // Gather the requested pins over the requested region.
        let mut outputs = Vec::with_capacity(request.outputs.len());
        for pin in &request.outputs {
            let source = graph.output(pin)?;
            let data = gather(graph, &plans, source, request.region)?;
            outputs.push((pin.clone(), data));
        }
        Ok(GenOutput { outputs, stats })
    }

    /// A piece from the memory cache, or from the derived-data cache on an offline run. An
    /// entry whose pins do not match what the node declares is a miss.
    fn lookup(
        &self,
        node: &CompiledNode,
        piece: Piece,
        key: &[u8; 32],
        offline: bool,
    ) -> Option<Sourced> {
        if let Some(outputs) = self.cache.get(key) {
            return Some((outputs, Source::Memory));
        }
        let ddc = self.ddc.as_ref().filter(|_| offline)?;
        let outputs = ddc.get(key)?;
        check_outputs(node, &outputs, piece.rect).ok()?;
        let outputs = Arc::new(outputs);
        self.cache.insert(*key, Arc::clone(&outputs));
        Some((outputs, Source::Ddc))
    }

    /// One piece computed, then stored in the memory cache and, on an offline run, the
    /// derived-data cache.
    fn piece(
        &self,
        graph: &CompiledGraph,
        node: &CompiledNode,
        implementation: &dyn ProcNode,
        piece: Piece,
        plans: &[Option<NodePlan>],
        request: &EvalRequest,
    ) -> PieceResult {
        let domain = plans[graph.index_of(node.id).expect("a compiled node")]
            .as_ref()
            .expect("a running node is planned")
            .domain;
        let key = cache_key(graph, node, piece, request, &domain);
        let reads = piece.rect.expand(node.halo);
        let mut values: Vec<Option<PinData>> = Vec::with_capacity(node.inputs.len());
        for source in &node.inputs {
            values.push(match source {
                Some(source) => Some(gather(graph, plans, *source, reads)?),
                None => None,
            });
        }
        let pins: Vec<(&str, Option<&PinData>)> = node
            .desc
            .inputs
            .iter()
            .zip(&values)
            .map(|(desc, value)| (desc.name.as_str(), value.as_ref()))
            .collect();
        let ctx = GenContext {
            seed: request.seed,
            node: node.id,
            region: piece.rect,
            tile: piece.tile,
            resolution_m: graph.resolution_m(),
            mode: request.mode,
            sources: self.sources.clone(),
        };
        let failed = |reason: String| ProcError::NodeFailed {
            node: node.node_type.clone(),
            reason: format!("node {}: {reason}", node.id),
        };
        // A node is plugin code: a panic in it fails the run, not the process.
        let outputs = catch_unwind(AssertUnwindSafe(|| {
            implementation.evaluate(&ctx, &node.params, &NodeInputs::new(&pins))
        }))
        .map_err(|payload| {
            let message = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panicked".into());
            failed(format!("panicked: {message}"))
        })??;
        check_outputs(node, &outputs, piece.rect).map_err(failed)?;
        if let Some(ddc) = self
            .ddc
            .as_ref()
            .filter(|_| request.mode == EvalMode::Offline)
        {
            ddc.put(&key, &outputs);
        }
        let outputs = Arc::new(outputs);
        self.cache.insert(key, Arc::clone(&outputs));
        Ok((outputs, Source::Computed))
    }
}

/// A node must return exactly the pins it declares, of their types, over the region asked.
fn check_outputs(node: &CompiledNode, outputs: &NodeOutputs, rect: GridRect) -> Result<(), String> {
    for desc in &node.desc.outputs {
        let Some(data) = outputs.get(&desc.name) else {
            return Err(format!("returned no value for output `{}`", desc.name));
        };
        if data.pin_type() != desc.ty {
            return Err(format!(
                "output `{}` is declared {:?} and came back {:?}",
                desc.name,
                desc.ty,
                data.pin_type()
            ));
        }
        if let Some(found) = data.rect()
            && found != rect
        {
            return Err(format!(
                "output `{}` covers {found:?}, not the region asked for, {rect:?}",
                desc.name
            ));
        }
    }
    if outputs.iter().count() != node.desc.outputs.len() {
        return Err("returned an output it does not declare".into());
    }
    Ok(())
}

/// The value of an upstream output over `rect`, stitched from the pieces that cover it.
fn gather(
    graph: &CompiledGraph,
    plans: &[Option<NodePlan>],
    source: InputSource,
    rect: GridRect,
) -> Result<PinData, ProcError> {
    let node = &graph.nodes()[source.node];
    let desc = &node.desc.outputs[source.output];
    let plan = plans[source.node]
        .as_ref()
        .expect("halo propagation plans every node a needed node reads");
    let value = |result: &'_ Arc<NodeOutputs>| -> PinData {
        result
            .get(&desc.name)
            .expect("outputs were checked when the piece ran")
            .clone()
    };
    let internal = |reason: &str| ProcError::NodeFailed {
        node: node.node_type.clone(),
        reason: format!("node {}: output `{}` {reason}", node.id, desc.name),
    };
    match desc.ty {
        PinType::Heightfield | PinType::Mask => {
            let mut parts = plan
                .pieces
                .iter()
                .zip(&plan.results)
                .filter(|(piece, _)| !piece.rect.intersect(rect).is_empty());
            // A piece that is exactly the rectangle is shared, not copied.
            if let Some((piece, result)) = parts.clone().next()
                && piece.rect == rect
            {
                return Ok(value(result));
            }
            let mut out = Field::new(rect, 0.0);
            let mut covered = 0;
            for (piece, result) in &mut parts {
                let data = value(result);
                let field = data.field().expect("a spatial pin holds a field");
                covered += piece.rect.intersect(rect).sample_count();
                out.copy_from(field);
            }
            if covered != rect.sample_count() {
                return Err(internal("does not cover the region a reader needs"));
            }
            let stitched = Arc::new(out);
            Ok(match desc.ty {
                PinType::Heightfield => PinData::Heightfield(stitched),
                _ => PinData::Mask(stitched),
            })
        }
        PinType::SplineSet => {
            let parts: Vec<PinData> = plan
                .pieces
                .iter()
                .zip(&plan.results)
                .filter(|(piece, _)| !piece.rect.intersect(rect).is_empty())
                .map(|(_, result)| value(result))
                .collect();
            if let [only] = parts.as_slice()
                && only.rect() == Some(rect)
            {
                return Ok(only.clone());
            }
            let sets = parts.iter().filter_map(|part| match part {
                PinData::SplineSet(set) => Some(&**set),
                _ => None,
            });
            let set = crate::SplineSet::gather(rect, graph.resolution_m(), sets)
                .map_err(|err| internal(&format!("could not be stitched: {err}")))?;
            Ok(PinData::SplineSet(Arc::new(set)))
        }
        PinType::PointSet | PinType::Placements => {
            let parts: Vec<PinData> = plan
                .pieces
                .iter()
                .zip(&plan.results)
                .filter(|(piece, _)| !piece.rect.intersect(rect).is_empty())
                .map(|(_, result)| value(result))
                .collect();
            if let [only] = parts.as_slice()
                && only.rect() == Some(rect)
            {
                return Ok(only.clone());
            }
            let resolution_m = graph.resolution_m();
            let failed = |err: ProcError| internal(&format!("could not be stitched: {err}"));
            if desc.ty == PinType::PointSet {
                let sets = parts.iter().filter_map(|part| match part {
                    PinData::PointSet(set) => Some(&**set),
                    _ => None,
                });
                let set = crate::PointSet::gather(rect, resolution_m, sets).map_err(failed)?;
                Ok(PinData::PointSet(Arc::new(set)))
            } else {
                let sets = parts.iter().filter_map(|part| match part {
                    PinData::Placements(set) => Some(&**set),
                    _ => None,
                });
                let set = crate::PlacementSet::gather(rect, resolution_m, sets).map_err(failed)?;
                Ok(PinData::Placements(Arc::new(set)))
            }
        }
        // A value with no place: every piece computed the same one.
        _ => plan
            .results
            .first()
            .map(value)
            .ok_or_else(|| internal("has no value")),
    }
}

fn cache_key(
    graph: &CompiledGraph,
    node: &CompiledNode,
    piece: Piece,
    request: &EvalRequest,
    domain: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"euc.procgen.piece.v1");
    hasher.update(&node.key.0);
    hasher.update(domain);
    hasher.update(&request.seed.to_le_bytes());
    hasher.update(&graph.resolution_m().to_bits().to_le_bytes());
    hasher.update(&[match request.mode {
        EvalMode::Offline => 0,
        EvalMode::Runtime { .. } => 1,
    }]);
    match piece.tile {
        Some(tile) => {
            hasher.update(&[1]);
            hasher.update(&tile.x.to_le_bytes());
            hasher.update(&tile.z.to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hasher.update(&rect_bytes(piece.rect));
    *hasher.finalize().as_bytes()
}
