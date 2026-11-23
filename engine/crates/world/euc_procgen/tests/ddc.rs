//! PROC-04: node results in the derived-data cache. The gate: a hit runs nothing, and every
//! change to what a piece depends on is a miss for that piece and what reads it, and for
//! nothing else.

mod eval_toys;

use std::path::PathBuf;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, FolderShare};
use euc_kernel::JobSystem;
use euc_procgen::{
    compile, CompileOptions, CompiledGraph, EvalConfig, EvalMode, EvalRequest, Evaluator,
    GenContext, GenOutput, GridRect, NodeDesc, NodeInputs, NodeOutputs, NodeRegistry, NodeStableId,
    NodeStats, Params, PinData, PinRef, ProcCache, ProcDdc, ProcError, ProcGraph, ProcNode,
};
use eval_toys::{blur, edge, hash, node, pin, registry, ty};

const SEED: u64 = 0xdd0c;

/// A folder under the system's temp folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-procddc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        Self(dir)
    }

    /// A cache over this folder, opened as a new process would.
    fn ddc(&self) -> Arc<ProcDdc> {
        Arc::new(ProcDdc::new(Arc::new(
            DerivedDataCache::open(&self.0, 1 << 30).expect("opens"),
        )))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `toy.hash@2`: what `toy.hash@1` gives, under a new version, as a node whose author bumped
/// the version for an output change would be.
struct HashV2;

impl ProcNode for HashV2 {
    fn desc(&self) -> NodeDesc {
        let mut desc = eval_toys::Hash.desc();
        desc.name = ty("toy.hash@2");
        desc
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        eval_toys::Hash.evaluate(ctx, params, inputs)
    }
}

fn registry_v2() -> NodeRegistry {
    let mut registry = registry();
    registry.register(Box::new(HashV2)).expect("registers");
    registry
}

/// hash(1) → blur(2, r1) ─┬→ add(4) → blur(5, r2) → slope(6)
/// hash(3) ───────────────┘ (b)
fn stack(r1: i64, r2: i64, first: &str) -> ProcGraph {
    let mut source = hash(1, 100.0);
    source.node_type = ty(first);
    ProcGraph {
        nodes: vec![
            source,
            blur(2, r1),
            hash(3, 7.0),
            node(4, "toy.add@1", Params::new()),
            blur(5, r2),
            node(6, "toy.slope@1", Params::new()),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (4, "a")),
            edge((3, "height"), (4, "b")),
            edge((4, "height"), (5, "height")),
            edge((5, "height"), (6, "height")),
        ],
        ..ProcGraph::default()
    }
}

fn outputs() -> [PinRef; 1] {
    [pin(6, "mask")]
}

fn region() -> GridRect {
    GridRect::new(-5, 3, 40, 28)
}

fn request(seed: u64, mode: EvalMode) -> EvalRequest {
    EvalRequest {
        outputs: outputs().to_vec(),
        region: region(),
        seed,
        mode,
    }
}

/// One run in a fresh evaluator (an empty memory cache, as in a new process) over `ddc`.
fn run(
    registry: &NodeRegistry,
    graph: &ProcGraph,
    ddc: Option<Arc<ProcDdc>>,
    request: &EvalRequest,
) -> GenOutput {
    let compiled: CompiledGraph =
        compile(graph, registry, &CompileOptions::default()).expect("compiles");
    let mut evaluator = Evaluator::new(registry, ProcCache::new(), EvalConfig { tile_size_m: 8.0 });
    if let Some(ddc) = ddc {
        evaluator = evaluator.with_ddc(ddc);
    }
    evaluator
        .evaluate(&JobSystem::new(2), &compiled, request)
        .expect("runs")
}

fn same_bits(a: &GenOutput, b: &GenOutput) -> bool {
    a.outputs.len() == b.outputs.len()
        && a.outputs
            .iter()
            .zip(&b.outputs)
            .all(|(x, y)| match (&x.1, &y.1) {
                (PinData::Heightfield(x), PinData::Heightfield(y))
                | (PinData::Mask(x), PinData::Mask(y)) => x.same_bits(y),
                (x, y) => x == y,
            })
}

fn stats_of(output: &GenOutput, node: u64) -> Option<NodeStats> {
    output
        .stats
        .nodes
        .iter()
        .copied()
        .find(|stats| stats.node == NodeStableId(node))
}

#[test]
fn a_new_process_reads_the_requested_pieces_from_the_ddc_and_runs_nothing() {
    let scratch = Scratch::new("hit");
    let registry = registry();
    let graph = stack(2, 1, "toy.hash@1");
    let plain = run(&registry, &graph, None, &request(SEED, EvalMode::Offline));

    let cold_ddc = scratch.ddc();
    let cold = run(
        &registry,
        &graph,
        Some(Arc::clone(&cold_ddc)),
        &request(SEED, EvalMode::Offline),
    );
    assert!(same_bits(&cold, &plain), "the cache changes no output");
    assert_eq!(cold.stats, plain.stats, "and nothing a cold run does");
    assert_eq!(cold_ddc.stats().puts, cold.stats.computed());
    assert_eq!(cold_ddc.stats().hits, 0);

    // A new process: the memory cache is empty and the derived-data cache is reopened.
    let warm_ddc = scratch.ddc();
    let warm = run(
        &registry,
        &graph,
        Some(Arc::clone(&warm_ddc)),
        &request(SEED, EvalMode::Offline),
    );
    assert!(
        same_bits(&warm, &plain),
        "a hit is the bits that were stored"
    );
    assert_eq!(warm.stats.computed(), 0);
    // Only the output node is read: nothing upstream is run or loaded.
    let output = stats_of(&warm, 6).expect("the output node");
    assert_eq!(warm.stats.nodes, vec![output]);
    assert_eq!(output.ddc_hits, output.pieces);
    assert_eq!(warm_ddc.stats().hits, u64::from(output.pieces));
    assert_eq!(warm_ddc.stats().puts, 0);
    assert!(warm_ddc.stats().bytes_read > 0);
}

#[test]
fn a_parameter_change_recomputes_only_what_reads_it() {
    let scratch = Scratch::new("param");
    let registry = registry();
    let before = stack(2, 1, "toy.hash@1");
    run(
        &registry,
        &before,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );

    // The second blur's radius: nodes 5 and 6 miss. Node 4 is asked for a wider margin, so
    // its edge pieces are new and its inner pieces are hits; its new pieces need nodes 1 to
    // 3, whose shared pieces are hits too.
    let after = stack(2, 3, "toy.hash@1");
    let warm = run(
        &registry,
        &after,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    let plain = run(&registry, &after, None, &request(SEED, EvalMode::Offline));
    assert!(same_bits(&warm, &plain));
    for changed in [5, 6] {
        let stats = stats_of(&warm, changed).expect("ran");
        assert_eq!(stats.cache_hits, 0, "node {changed}");
    }
    for unchanged in [1, 2, 3, 4] {
        let stats = stats_of(&warm, unchanged).expect("ran");
        assert!(stats.ddc_hits > 0, "node {unchanged}: {stats:?}");
        assert_eq!(stats.ddc_hits, stats.cache_hits);
    }

    // Back to the first graph: every requested piece is still there.
    let undone = run(
        &registry,
        &before,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    assert_eq!(undone.stats.computed(), 0);
    assert_eq!(undone.stats.nodes.len(), 1);
}

#[test]
fn a_node_version_bump_misses_for_that_node_and_everything_downstream() {
    let scratch = Scratch::new("version");
    let registry = registry_v2();
    run(
        &registry,
        &stack(2, 1, "toy.hash@1"),
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    // `toy.hash@2` gives the same values; the cache cannot know that and must not assume it.
    let bumped = run(
        &registry,
        &stack(2, 1, "toy.hash@2"),
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    for downstream in [1, 2, 4, 5, 6] {
        let stats = stats_of(&bumped, downstream).expect("ran");
        assert_eq!(stats.cache_hits, 0, "node {downstream}");
    }
    // The other source does not read the bumped node: all hits.
    let other = stats_of(&bumped, 3).expect("ran");
    assert_eq!(other.ddc_hits, other.pieces);
}

#[test]
fn the_seed_and_a_global_nodes_domain_are_in_the_key() {
    let scratch = Scratch::new("seed");
    let registry = registry();
    let graph = stack(2, 1, "toy.hash@1");
    run(
        &registry,
        &graph,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    let reseeded = run(
        &registry,
        &graph,
        Some(scratch.ddc()),
        &request(SEED ^ 1, EvalMode::Offline),
    );
    assert_eq!(reseeded.stats.cache_hits(), 0);

    // hash(1) → level(2, global) → blur(3): a wider region changes the global node's domain,
    // so it and its reader miss, while the tiled source's shared pieces hit.
    let levelled = ProcGraph {
        nodes: vec![
            hash(1, 100.0),
            node(2, "toy.level@1", Params::new()),
            blur(3, 1),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (3, "height")),
        ],
        ..ProcGraph::default()
    };
    let at = |region: GridRect| EvalRequest {
        outputs: vec![pin(3, "height")],
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    };
    run(
        &registry,
        &levelled,
        Some(scratch.ddc()),
        &at(GridRect::new(0, 0, 16, 16)),
    );
    let wide = run(
        &registry,
        &levelled,
        Some(scratch.ddc()),
        &at(GridRect::new(0, 0, 64, 16)),
    );
    assert_eq!(stats_of(&wide, 3).expect("ran").cache_hits, 0);
    assert_eq!(stats_of(&wide, 2).expect("ran").cache_hits, 0);
    assert!(stats_of(&wide, 1).expect("ran").ddc_hits > 0);
    let plain = run(&registry, &levelled, None, &at(GridRect::new(0, 0, 64, 16)));
    assert!(same_bits(&wide, &plain));
}

#[test]
fn runtime_runs_never_touch_the_ddc() {
    let scratch = Scratch::new("runtime");
    let registry = registry();
    let graph = stack(2, 1, "toy.hash@1");
    let ddc = scratch.ddc();
    let runtime = EvalMode::Runtime { budget_us: 1_500 };
    run(
        &registry,
        &graph,
        Some(Arc::clone(&ddc)),
        &request(SEED, runtime),
    );
    assert_eq!(ddc.stats(), Default::default());
    // Nor does an offline run read what a runtime run computed: it was never stored.
    run(
        &registry,
        &graph,
        Some(Arc::clone(&ddc)),
        &request(SEED, EvalMode::Offline),
    );
    assert_eq!(ddc.stats().hits, 0);
}

#[test]
fn a_damaged_cache_is_a_miss_and_changes_no_output() {
    let scratch = Scratch::new("damaged");
    let registry = registry();
    let graph = stack(2, 1, "toy.hash@1");
    let plain = run(&registry, &graph, None, &request(SEED, EvalMode::Offline));
    run(
        &registry,
        &graph,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    // Flip a byte in the middle of every entry on disk.
    let mut damaged = 0;
    let mut stack_dirs = vec![scratch.0.clone()];
    while let Some(dir) = stack_dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("reads").flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack_dirs.push(path);
            } else if let Ok(mut bytes) = std::fs::read(&path)
                && bytes.len() > 64
            {
                let at = bytes.len() / 2;
                bytes[at] ^= 0x5a;
                std::fs::write(&path, bytes).expect("writes");
                damaged += 1;
            }
        }
    }
    assert!(damaged > 0);
    let again = run(
        &registry,
        &graph,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    assert!(same_bits(&again, &plain));
    assert_eq!(again.stats.cache_hits(), 0);
    // The pieces were computed again and stored whole: the next run hits.
    let healed = run(
        &registry,
        &graph,
        Some(scratch.ddc()),
        &request(SEED, EvalMode::Offline),
    );
    assert_eq!(healed.stats.computed(), 0);
}

#[test]
fn a_shared_cache_serves_another_machine() {
    let (first, second, share) = (
        Scratch::new("machine-a"),
        Scratch::new("machine-b"),
        Scratch::new("share"),
    );
    let registry = registry();
    let graph = stack(2, 1, "toy.hash@1");
    let machine = |local: &Scratch, write: bool| {
        Arc::new(ProcDdc::new(Arc::new(
            DerivedDataCache::open(&local.0, 1 << 30)
                .expect("opens")
                .with_shared(
                    Arc::new(FolderShare::open(&share.0, true).expect("share")),
                    write,
                ),
        )))
    };
    let cooked = run(
        &registry,
        &graph,
        Some(machine(&first, true)),
        &request(SEED, EvalMode::Offline),
    );
    let reader = machine(&second, false);
    let served = run(
        &registry,
        &graph,
        Some(Arc::clone(&reader)),
        &request(SEED, EvalMode::Offline),
    );
    assert!(same_bits(&served, &cooked));
    assert_eq!(served.stats.computed(), 0);
    assert!(reader.ddc().stats().shared_hits > 0);
}
