//! The HLOD runtime (WPART-09): which proxies are loaded, which are shown, and the rule that
//! content never goes before what stands in for it is on screen.
//!
//! A cell at level 1 or above can have a proxy ([`crate::HlodDesc`]) that stands for every
//! content cell below it. The runtime keeps the proxies near the sources resident, and each
//! tick picks the ones to show:
//!
//! - A proxy is not shown while everything below it is live: every content cell under it is
//!   active and still wanted.
//! - A proxy gives way to its children when each child cell's own content is live and each
//!   child's subtree is either live or has a resident proxy of its own. The children's
//!   proxies then show instead, each deciding the same way.
//! - Otherwise it is shown, and no proxy below it is: one region is never drawn by two
//!   proxies.
//!
//! So proxies follow the cells' states, not a second set of radii: near a source the planner
//! has the cells active and the proxies above them fall away; far off, the coarse proxies
//! stay. A proxy fades in and out over [`HlodConfig::fade_ticks`], and a proxy too small on
//! screen is not shown at all.
//!
//! The hole rule (module invariant 2): a content cell the planner has released stays active
//! until the proxy that stands in for it is fully faded in. The runtime works out which
//! cells that holds ([`HlodRuntime::holds`]) and [`crate::WorldPartition`] passes it to the
//! state machine. A proxy's start of fade-in is the cell being released, so the wait is the
//! length of one fade.
//!
//! This module decides and loads; it draws nothing. [`HlodRuntime::shown`] is the list a
//! renderer-side feature draws, with each proxy's opacity.

use std::collections::{BTreeMap, BTreeSet};

use crate::hlod::{HLOD_DESC_KIND, HLOD_MESH_KIND};
use crate::{
    CellId, CellIo, CellRecord, CellState, CellStreamer, GridDesc, HlodDesc, IoPoll, IoTicket,
    PayloadRecord, PayloadRequest, PlannerSource, WorldManifest,
};

/// True for the payload kinds that make up a proxy, which a cell's own load never reads.
pub fn is_hlod_kind(kind: u64) -> bool {
    kind == HLOD_MESH_KIND || kind == HLOD_DESC_KIND
}

/// True when `record` has content of its own: a payload that is not part of a proxy.
pub fn has_content<B: AsRef<[u8]>>(manifest: &WorldManifest<B>, record: &CellRecord) -> bool {
    manifest.payloads(record).any(|p| !is_hlod_kind(p.kind))
}

/// The HLOD runtime's ranges and timings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HlodConfig {
    /// How far from a source a proxy of each cell level is kept resident, in metres to the
    /// cell's bounds on the ground plane. `f32::INFINITY` keeps every proxy of the level; a
    /// negative value turns the level off. Level 0 has no proxies.
    pub radius_m: [f32; 16],
    /// A proxy is not shown when its cell's size divided by its distance is below this.
    /// 0 shows every resident proxy.
    pub min_screen_ratio: f32,
    /// A shown proxy stays until its ratio is this share below `min_screen_ratio`
    /// (`world.hlod_hysteresis`).
    pub hysteresis: f32,
    /// Ticks a proxy takes to fade in or out. 0 switches at once.
    pub fade_ticks: u32,
    /// Ticks before a failed proxy read is tried again.
    pub retry_ticks: u32,
}

impl Default for HlodConfig {
    /// Proxies of 256 m cells out to 3 km, 512 m to 6 km, 1 km to 12 km, and every proxy of
    /// 2 km cells and larger; a proxy smaller than 1/64 of its distance is hidden, with 10%
    /// hysteresis; an 8-tick fade.
    fn default() -> Self {
        let mut radius_m = [f32::INFINITY; 16];
        radius_m[0] = -1.0;
        radius_m[1..4].copy_from_slice(&[3_072.0, 6_144.0, 12_288.0]);
        Self {
            radius_m,
            min_screen_ratio: 1.0 / 64.0,
            hysteresis: 0.1,
            fade_ticks: 8,
            retry_ticks: 30,
        }
    }
}

/// One proxy to draw this tick.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HlodDraw {
    pub cell: CellId,
    /// 0 to 1: how far the proxy has faded in. Below 1 it is drawn dithered.
    pub opacity: f32,
}

/// Counters since the runtime was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HlodCounters {
    /// Proxy payload reads asked for.
    pub requests: u64,
    /// Proxies that became resident.
    pub loaded: u64,
    /// Proxies dropped because they went out of range.
    pub dropped: u64,
    /// Proxy reads that failed, or descriptors that did not decode.
    pub failures: u64,
    /// Cell-ticks a released cell was kept active for its proxy.
    pub held_cell_ticks: u64,
}

#[derive(Debug)]
struct Read {
    record: PayloadRecord,
    ticket: Option<IoTicket>,
    bytes: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
struct Proxy {
    /// Outstanding or finished reads of the proxy's payloads; empty when not asked for.
    reads: Vec<Read>,
    desc: Option<HlodDesc>,
    /// The proxy mesh payload's bytes, when the proxy has a mesh.
    mesh: Option<Vec<u8>>,
    /// The tick a failed read may be tried again; `u64::MAX` when the descriptor is bad.
    retry_at: u64,
    in_range: bool,
    shown: bool,
    /// 0 to `fade_ticks`.
    fade: u32,
    /// Content cells below this proxy, counted once.
    content_below: Option<u32>,
}

impl Proxy {
    fn resident(&self) -> bool {
        self.desc.is_some()
    }
}

/// Loads, selects and fades the HLOD proxies of one world.
#[derive(Debug, Default)]
pub struct HlodRuntime {
    config: HlodConfig,
    proxies: BTreeMap<CellId, Proxy>,
    /// Proxy cells of always-resident levels, listed on the first update.
    always: Option<Vec<CellId>>,
    /// Bit `n` is set when some cell of level `n` has a proxy; found on the first update, so
    /// a world without proxies costs nothing after it.
    proxy_levels: u16,
    shown: Vec<HlodDraw>,
    held: BTreeSet<CellId>,
    counters: HlodCounters,
    /// Scratch: this tick's proxies in range, with the distance to the nearest source.
    near: BTreeMap<CellId, f64>,
}

/// Distance on the ground plane from a source to a cell's bounds; 0 inside.
fn distance_to(cell: CellId, grid: &GridDesc, source: &PlannerSource) -> f64 {
    let b = cell.bounds(grid);
    let (x, z) = (source.position.0.x, source.position.0.z);
    let dx = (b.min.0.x - x).max(x - b.max.0.x).max(0.0);
    let dz = (b.min.0.z - z).max(z - b.max.0.z).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// The proxy payloads of `record`, descriptor first; `None` when it has no descriptor.
fn proxy_payloads<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    record: &CellRecord,
) -> Option<Vec<PayloadRecord>> {
    let mut found: Vec<PayloadRecord> = manifest
        .payloads(record)
        .filter(|p| is_hlod_kind(p.kind) && p.layer.is_none())
        .collect();
    found.sort_by_key(|p| p.kind != HLOD_DESC_KIND);
    found
        .first()
        .is_some_and(|p| p.kind == HLOD_DESC_KIND)
        .then_some(found)
}

impl HlodRuntime {
    pub fn new(config: HlodConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn config(&self) -> &HlodConfig {
        &self.config
    }

    pub fn counters(&self) -> HlodCounters {
        self.counters
    }

    /// Whether `cell`'s proxy is loaded and decoded.
    pub fn is_resident(&self, cell: CellId) -> bool {
        self.proxies.get(&cell).is_some_and(Proxy::resident)
    }

    /// The descriptor of `cell`'s proxy, once resident.
    pub fn desc(&self, cell: CellId) -> Option<&HlodDesc> {
        self.proxies.get(&cell)?.desc.as_ref()
    }

    /// The bytes of `cell`'s proxy mesh payload, once resident; `None` for a proxy of
    /// impostors alone.
    pub fn mesh_bytes(&self, cell: CellId) -> Option<&[u8]> {
        self.proxies.get(&cell)?.mesh.as_deref()
    }

    /// Number of resident proxies.
    pub fn resident_count(&self) -> usize {
        self.proxies.values().filter(|p| p.resident()).count()
    }

    /// The proxies to draw this tick, ascending by cell, each with its opacity. A proxy
    /// fading out is still listed until it reaches 0.
    pub fn shown(&self) -> &[HlodDraw] {
        &self.shown
    }

    /// The opacity `cell`'s proxy is drawn at this tick; 0 when it is not drawn.
    pub fn opacity(&self, cell: CellId) -> f32 {
        self.shown
            .binary_search_by_key(&cell, |d| d.cell)
            .map_or(0.0, |i| self.shown[i].opacity)
    }

    /// Whether a released cell must stay active this tick: the proxy that will stand in for
    /// it is in range and not yet fully faded in.
    pub fn holds(&self, cell: CellId) -> bool {
        self.held.contains(&cell)
    }

    /// The cells held this tick, ascending.
    pub fn held(&self) -> impl ExactSizeIterator<Item = CellId> + '_ {
        self.held.iter().copied()
    }

    /// Whether something is on screen for the content cell `cell`: it is active, or a proxy
    /// above it is fully faded in.
    pub fn is_represented<B: AsRef<[u8]>>(&self, cell: CellId, streamer: &CellStreamer<B>) -> bool {
        streamer.state(cell) == CellState::Active || self.covered_by_proxy(cell)
    }

    /// Whether a fully faded-in proxy stands above `cell`.
    fn covered_by_proxy(&self, cell: CellId) -> bool {
        let mut at = cell.parent();
        while let Some(ancestor) = at {
            if self
                .proxies
                .get(&ancestor)
                .is_some_and(|p| p.shown && p.fade >= self.config.fade_ticks)
            {
                return true;
            }
            at = ancestor.parent();
        }
        false
    }

    /// One tick: finds the proxies in range of `sources`, reads and drops them through `io`,
    /// decides which are shown, steps the fades, and works out which released cells are
    /// held. Call it after the planner and before the state machine's update.
    pub fn update<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        streamer: &CellStreamer<B>,
        io: &mut dyn CellIo,
    ) {
        let manifest = streamer.manifest();
        let grid = *manifest.grid();
        self.find_in_range(sources, manifest, &grid);
        self.load_and_drop(tick, manifest, io);
        self.select(streamer, &grid);
        self.step_fades();
        self.find_held(streamer);
    }

    /// Fills `near` with the proxy cells within their level's radius of a source.
    fn find_in_range<B: AsRef<[u8]>>(
        &mut self,
        sources: &[PlannerSource],
        manifest: &WorldManifest<B>,
        grid: &GridDesc,
    ) {
        self.near.clear();
        let has_proxy = |cell: CellId| {
            manifest
                .find(cell)
                .is_some_and(|record| proxy_payloads(manifest, &record).is_some())
        };
        if self.always.is_none() {
            // Once: which levels have proxies at all, and the proxies of always-resident
            // levels. Level 0 cells, the bulk of a world, are never looked at.
            let mut always = Vec::new();
            for level in 1..grid.levels {
                let radius = self.config.radius_m[usize::from(level)];
                if radius.is_nan() || radius < 0.0 {
                    continue;
                }
                for record in manifest
                    .level_range(level)
                    .filter_map(|i| manifest.cell(i))
                    .filter(|record| proxy_payloads(manifest, record).is_some())
                {
                    self.proxy_levels |= 1 << level;
                    if radius == f32::INFINITY {
                        always.push(record.id);
                    }
                }
            }
            self.always = Some(always);
        }
        let nearest = |cell: CellId| {
            sources
                .iter()
                .filter(|s| s.position.0.x.is_finite() && s.position.0.z.is_finite())
                .map(|s| distance_to(cell, grid, s))
                .fold(f64::INFINITY, f64::min)
        };
        for &cell in self.always.iter().flatten() {
            self.near.insert(cell, nearest(cell));
        }
        for source in sources {
            if !(source.position.0.x.is_finite() && source.position.0.z.is_finite()) {
                continue;
            }
            for level in 1..grid.levels {
                let radius = self.config.radius_m[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 || self.proxy_levels & (1 << level) == 0 {
                    continue;
                }
                let radius = f64::from(radius);
                let mut query = euc_math::DAabb {
                    min: source.position,
                    max: source.position,
                };
                query.min.0.x -= radius;
                query.min.0.z -= radius;
                query.max.0.x += radius;
                query.max.0.z += radius;
                for cell in grid.cell_range(level, query) {
                    if self.near.contains_key(&cell) || !has_proxy(cell) {
                        continue;
                    }
                    let distance = distance_to(cell, grid, source);
                    if distance <= radius {
                        self.near.insert(cell, nearest(cell).min(distance));
                    }
                }
            }
        }
    }

    /// Asks for proxies that came into range, takes the reads that are back, and drops the
    /// proxies that went out of range and have finished fading.
    fn load_and_drop<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        manifest: &WorldManifest<B>,
        io: &mut dyn CellIo,
    ) {
        for proxy in self.proxies.values_mut() {
            proxy.in_range = false;
        }
        for &cell in self.near.keys() {
            self.proxies.entry(cell).or_default().in_range = true;
        }
        let mut gone = Vec::new();
        for (&cell, proxy) in &mut self.proxies {
            if !proxy.in_range {
                // Out of range: give up reads at once; drop the proxy when it has faded.
                for read in proxy.reads.drain(..) {
                    if let Some(ticket) = read.ticket {
                        io.cancel(ticket);
                    }
                }
                if proxy.fade == 0 {
                    gone.push(cell);
                }
                continue;
            }
            if proxy.resident() {
                continue;
            }
            if proxy.reads.is_empty() {
                if tick < proxy.retry_at {
                    continue;
                }
                let Some(payloads) = manifest
                    .find(cell)
                    .and_then(|record| proxy_payloads(manifest, &record))
                else {
                    continue;
                };
                for record in payloads {
                    let ticket = io.request(&PayloadRequest {
                        cell,
                        asset: record.asset,
                        level: record.level,
                        stored_bytes: record.stored_bytes,
                        due_tick: None,
                    });
                    self.counters.requests += 1;
                    proxy.reads.push(Read {
                        record,
                        ticket: Some(ticket),
                        bytes: None,
                    });
                }
                continue;
            }
            let mut failed = false;
            for read in &mut proxy.reads {
                let Some(ticket) = read.ticket else {
                    continue;
                };
                match io.poll(ticket) {
                    IoPoll::Pending => {}
                    IoPoll::Ready(bytes) => {
                        read.ticket = None;
                        read.bytes = Some(bytes);
                    }
                    IoPoll::Failed(_) => {
                        read.ticket = None;
                        failed = true;
                    }
                }
            }
            if failed {
                for read in proxy.reads.drain(..) {
                    if let Some(ticket) = read.ticket {
                        io.cancel(ticket);
                    }
                }
                self.counters.failures += 1;
                proxy.retry_at = tick.saturating_add(u64::from(self.config.retry_ticks.max(1)));
                continue;
            }
            if proxy.reads.iter().all(|r| r.bytes.is_some()) {
                let mut desc = None;
                let mut mesh = None;
                for read in proxy.reads.drain(..) {
                    let bytes = read.bytes.unwrap_or_default();
                    if read.record.kind == HLOD_DESC_KIND {
                        desc = HlodDesc::decode(&bytes).ok().filter(|d| d.cell == cell);
                    } else {
                        mesh = Some(bytes);
                    }
                }
                match desc {
                    Some(desc) => {
                        proxy.desc = Some(desc);
                        proxy.mesh = mesh;
                        self.counters.loaded += 1;
                    }
                    None => {
                        // A descriptor that does not decode will not decode next time
                        // either: the proxy counts as absent from now on.
                        self.counters.failures += 1;
                        proxy.retry_at = u64::MAX;
                    }
                }
            }
        }
        for cell in gone {
            if self.proxies.remove(&cell).is_some_and(|p| p.resident()) {
                self.counters.dropped += 1;
            }
        }
    }

    /// Whether every content cell below `cell` is active and still wanted. Stops at the first
    /// one that is not.
    fn live_below<B: AsRef<[u8]>>(cell: CellId, streamer: &CellStreamer<B>) -> bool {
        let manifest = streamer.manifest();
        for level in (0..cell.level()).rev() {
            for index in manifest.descendants(cell, level) {
                let Some(record) = manifest.cell(index) else {
                    continue;
                };
                if has_content(manifest, &record) && !Self::live(record.id, streamer) {
                    return false;
                }
            }
        }
        true
    }

    fn live<B: AsRef<[u8]>>(cell: CellId, streamer: &CellStreamer<B>) -> bool {
        streamer.state(cell) == CellState::Active && streamer.is_wanted(cell)
    }

    /// How many content cells are below `cell`.
    fn count_below<B: AsRef<[u8]>>(cell: CellId, manifest: &WorldManifest<B>) -> u32 {
        let mut count = 0u32;
        for level in 0..cell.level() {
            for index in manifest.descendants(cell, level) {
                if manifest
                    .cell(index)
                    .is_some_and(|record| has_content(manifest, &record))
                {
                    count = count.saturating_add(1);
                }
            }
        }
        count
    }

    /// Decides, coarsest level first, which resident proxies are shown.
    fn select<B: AsRef<[u8]>>(&mut self, streamer: &CellStreamer<B>, grid: &GridDesc) {
        let manifest = streamer.manifest();
        let mut order: Vec<CellId> = self.proxies.keys().copied().collect();
        order.sort_by_key(|cell| (std::cmp::Reverse(cell.level()), *cell));
        let mut showing: BTreeSet<CellId> = BTreeSet::new();
        for cell in order {
            let Some(proxy) = self.proxies.get(&cell) else {
                continue;
            };
            let was_shown = proxy.shown;
            let mut show = proxy.resident() && proxy.in_range;
            // Never two proxies over one region: a shown ancestor covers this one.
            if show {
                let mut at = cell.parent();
                while let Some(ancestor) = at {
                    if showing.contains(&ancestor) {
                        show = false;
                        break;
                    }
                    at = ancestor.parent();
                }
            }
            if show {
                let below = match proxy.content_below {
                    Some(count) => count,
                    None => {
                        let count = Self::count_below(cell, manifest);
                        if let Some(proxy) = self.proxies.get_mut(&cell) {
                            proxy.content_below = Some(count);
                        }
                        count
                    }
                };
                // Nothing below, or everything below live: the proxy has nothing to stand for.
                show = below > 0 && !Self::live_below(cell, streamer);
            }
            if show {
                // Too small on screen to be worth drawing.
                let size = grid.cell_size_m(cell.level());
                let distance = self.near.get(&cell).copied().unwrap_or(f64::INFINITY);
                let ratio = if distance <= size {
                    1.0
                } else {
                    size / distance
                };
                let mut limit = f64::from(self.config.min_screen_ratio.max(0.0));
                if was_shown {
                    limit *= 1.0 - f64::from(self.config.hysteresis.clamp(0.0, 1.0));
                }
                show = ratio >= limit;
            }
            if show && self.children_take_over(cell, streamer) {
                show = false;
            }
            if show {
                showing.insert(cell);
            }
            if let Some(proxy) = self.proxies.get_mut(&cell) {
                proxy.shown = show;
            }
        }
    }

    /// Whether `cell`'s children can stand in for its proxy: each child's own content is
    /// live, and what is below each child is live or has a resident proxy.
    fn children_take_over<B: AsRef<[u8]>>(&self, cell: CellId, streamer: &CellStreamer<B>) -> bool {
        let manifest = streamer.manifest();
        for child in cell.children() {
            if manifest
                .find(child)
                .is_some_and(|record| has_content(manifest, &record))
                && !Self::live(child, streamer)
            {
                return false;
            }
            if child.level() == 0 || Self::live_below(child, streamer) {
                continue;
            }
            let ready = self
                .proxies
                .get(&child)
                .is_some_and(|p| p.resident() && p.in_range);
            if !ready {
                return false;
            }
        }
        true
    }

    /// Steps every proxy's fade toward shown or hidden and rebuilds the draw list.
    fn step_fades(&mut self) {
        let full = self.config.fade_ticks;
        self.shown.clear();
        for (&cell, proxy) in &mut self.proxies {
            if proxy.shown {
                proxy.fade = if full == 0 {
                    0
                } else {
                    (proxy.fade + 1).min(full)
                };
            } else {
                proxy.fade = proxy.fade.saturating_sub(1);
            }
            let opacity = if full == 0 {
                f32::from(u8::from(proxy.shown))
            } else {
                proxy.fade as f32 / full as f32
            };
            if opacity > 0.0 {
                self.shown.push(HlodDraw { cell, opacity });
            }
        }
    }

    /// Works out which released cells must stay active: those whose nearest proxy above is in
    /// range, usable, and not yet fully faded in.
    fn find_held<B: AsRef<[u8]>>(&mut self, streamer: &CellStreamer<B>) {
        self.held.clear();
        let manifest = streamer.manifest();
        let full = self.config.fade_ticks;
        for cell in streamer.cells_in_state(CellState::Active) {
            if streamer.is_wanted(cell) {
                continue;
            }
            let has_content = manifest
                .find(cell)
                .is_some_and(|record| has_content(manifest, &record));
            if !has_content || self.covered_by_proxy(cell) {
                continue;
            }
            // Walk up the proxies the runtime is tracking that could stand in for the cell.
            // One out of range is far from every source, and one whose descriptor is bad
            // will never load: neither is worth waiting for. If one is being shown, wait
            // for its fade; if none is, wait only while the nearest is still loading (a
            // resident proxy that is not shown is too small on screen to matter).
            let mut at = cell.parent();
            let mut nearest_loading: Option<bool> = None;
            let mut wait = false;
            while let Some(ancestor) = at {
                if let Some(proxy) = self.proxies.get(&ancestor)
                    && proxy.in_range
                    && proxy.retry_at != u64::MAX
                {
                    if proxy.shown {
                        wait = full != 0 && proxy.fade < full;
                        nearest_loading = Some(false);
                        break;
                    }
                    nearest_loading.get_or_insert(!proxy.resident());
                }
                at = ancestor.parent();
            }
            if nearest_loading == Some(true) {
                wait = true;
            }
            if wait {
                self.held.insert(cell);
                self.counters.held_cell_ticks += 1;
            }
        }
    }
}
