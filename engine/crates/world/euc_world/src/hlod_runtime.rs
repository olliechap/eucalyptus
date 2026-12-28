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
//! A proxy is read before it is in range (WPART-49): [`crate::WorldPartition`] has the runtime
//! look ahead of a moving source as the planner does, and read the proxies in range of a pinned
//! region. One in range and not resident is late, and counted. A read made ahead of time is due
//! when a source is predicted to bring the proxy into range, so that a disk that orders by
//! deadline takes it in turn with the cells' reads; one already in range is due the next tick,
//! after the cells needed now (WPART-50).
//!
//! This module decides and loads; it draws nothing. [`HlodRuntime::shown`] is the list a
//! renderer-side feature draws, with each proxy's opacity.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::{DAabb, WorldPos};

use crate::hlod::{HlodAtlas, HLOD_ATLAS_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND};
use crate::planner::{
    ground_distance, lookahead_samples, ticks_to_come_within, ticks_to_turn_to, turn_margin_m,
    LookaheadSample, EDGE_PAD_M,
};
use crate::{
    CellId, CellIo, CellRecord, CellState, CellStreamer, GridDesc, HlodDesc, IoPoll, IoTicket,
    MotionModel, PayloadRecord, PayloadRequest, PlannerConfig, PlannerSource, RegionPin,
    WorldManifest,
};

/// True for the payload kinds that make up a proxy, which a cell's own load never reads.
pub fn is_hlod_kind(kind: u64) -> bool {
    kind == HLOD_MESH_KIND || kind == HLOD_DESC_KIND || kind == HLOD_ATLAS_KIND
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
    /// Proxy reads that failed or were not back in time, or descriptors that did not decode.
    pub failures: u64,
    /// Cell-ticks a released cell was kept active for its proxy.
    pub held_cell_ticks: u64,
    /// Proxy-ticks a proxy in range of a source was not resident, whatever else stood in for
    /// its region (WPART-49).
    pub late_proxy_ticks: u64,
    /// Times a proxy came into range of a source while not resident.
    pub late_proxy_events: u64,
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
    /// The proxy's atlas payload (`MHAT`), when its descriptor names one (WPART-16).
    atlas: Option<Vec<u8>>,
    /// The tick `reads` were asked for.
    requested_tick: u64,
    /// The tick a failed read may be tried again; `u64::MAX` when the descriptor is bad.
    retry_at: u64,
    in_range: bool,
    /// In range, or soon to be: worth holding.
    wanted: bool,
    /// In range and not resident, last tick.
    late: bool,
    shown: bool,
    /// 0 to `fade_ticks`.
    fade: u32,
    /// What the manifest has below this proxy, counted once.
    below: Option<Below>,
}

/// What the manifest has below a proxy cell: it never changes, so it is counted once, when the
/// proxy is first considered for showing.
#[derive(Debug)]
struct Below {
    /// Content cells below the proxy, at every level and slab.
    content: u32,
    /// Each child: its id, whether it has content of its own, and the content cells below it.
    children: Vec<(CellId, bool, u32)>,
}

impl Proxy {
    fn resident(&self) -> bool {
        self.desc.is_some()
    }

    /// The mesh and atlas bytes held. The descriptor is decoded, and its bytes let go.
    fn held_bytes(&self) -> u64 {
        let len = |bytes: &Option<Vec<u8>>| bytes.as_ref().map_or(0, |b| b.len() as u64);
        len(&self.mesh) + len(&self.atlas)
    }

    /// Whether nothing is to be waited for: it is resident, or has failed to load at least once,
    /// which nobody should wait for behind a fade (WPART-49).
    fn settled(&self) -> bool {
        self.resident() || self.retry_at > 0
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
    /// The held cells whose standing-in proxy is still loading: no resident representative
    /// exists yet, so not even memory pressure may let them go (invariant 2, WPART-33).
    held_loading: BTreeSet<CellId>,
    counters: HlodCounters,
    /// Scratch: this tick's proxies in range, with the distance to the nearest source.
    near: BTreeMap<CellId, f64>,
    /// Scratch: this tick's proxies out of range that a source is predicted to bring into it,
    /// each not asked for yet with the ticks until the first does; `u32::MAX` for the others.
    ahead: BTreeMap<CellId, u32>,
    /// Where the sources are, and where the scripted ones say they will be, as of the last update:
    /// the places a region is waited for without a pin (WPART-50).
    places: Vec<WorldPos>,
    /// Mesh and atlas bytes of the resident proxies, and stored bytes of the proxy reads not
    /// back yet, as of the last update.
    resident_bytes: u64,
    in_flight_bytes: u64,
    samples: Vec<LookaheadSample>,
    /// The proxies in range of each pinned region, listed when it is first seen.
    pinned: BTreeMap<RegionPin, Vec<CellId>>,
    /// The cells active last tick, each with whether it has content and whether it was live
    /// (still wanted).
    active: BTreeMap<CellId, Tracked>,
    /// For each column with live content below it (keyed by its cell in slab 0, as
    /// [`WorldManifest::descendants`] takes every slab), how many live content cells it has
    /// below, at every lower level. Kept up to date from the cells that change, so whether
    /// everything below a proxy is live is one lookup and not a walk (WPART-32).
    live_below: BTreeMap<CellId, u32>,
    /// Scratch: this tick's active cells, ascending, each with whether it is wanted.
    active_now: Vec<(CellId, bool)>,
    /// Scratch: released content cells that may be held.
    released: Vec<CellId>,
    /// Cells in range last tick that have no proxy, so they are not looked up again while
    /// they stay in range; and this tick's, being filled.
    no_proxy: BTreeSet<CellId>,
    no_proxy_now: BTreeSet<CellId>,
    /// Manifest records read to learn what is below proxies and whether live cells have
    /// content.
    below_lookups: u64,
}

/// What the runtime reads proxies ahead of time for (WPART-49).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReadAhead<'a> {
    /// The planner's look-ahead: how far along a source's motion proxies are read.
    pub planner: &'a PlannerConfig,
    /// The planner's pinned regions: whoever pins one is about to put a source there.
    pub pins: &'a BTreeMap<RegionPin, DAabb>,
    /// Memory pressure halts prefetch: look-ahead asks for no proxy not asked for already.
    pub halted: bool,
}

/// An active cell the runtime follows.
#[derive(Clone, Copy, Debug)]
struct Tracked {
    /// It has content of its own (looked up once, when it became active).
    content: bool,
    /// It is still wanted: active and wanted is live.
    live: bool,
}

/// The column `cell` stands in: the same cell in slab 0.
fn column(cell: CellId) -> CellId {
    cell.with_slab(0).unwrap_or(cell)
}

/// Distance on the ground plane from a source to a cell's bounds; 0 inside.
fn distance_to(cell: CellId, grid: &GridDesc, source: &PlannerSource) -> f64 {
    let b = cell.bounds(grid);
    let (x, z) = (source.position.0.x, source.position.0.z);
    let dx = (b.min.0.x - x).max(x - b.max.0.x).max(0.0);
    let dz = (b.min.0.z - z).max(z - b.max.0.z).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// Distance on the ground plane between two boxes; 0 when they overlap.
fn box_distance(a: DAabb, b: DAabb) -> f64 {
    let dx = (a.min.0.x - b.max.0.x).max(b.min.0.x - a.max.0.x).max(0.0);
    let dz = (a.min.0.z - b.max.0.z).max(b.min.0.z - a.max.0.z).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// `bounds` grown by `by` metres on the ground plane, and a little more so that a cell exactly
/// that far is in it whichever side it is on: a cell owns its lower edges only.
fn grown(mut bounds: DAabb, by: f64) -> DAabb {
    let by = by + EDGE_PAD_M;
    bounds.min.0.x -= by;
    bounds.min.0.z -= by;
    bounds.max.0.x += by;
    bounds.max.0.z += by;
    bounds
}

/// Adds `next` to the boxes a search covers: into the last one where the two together are no
/// larger than each on its own, so that places close by are searched once, and a cinematic's
/// cut across the world does not search all that is between.
fn add_box(boxes: &mut Vec<DAabb>, next: DAabb) {
    let area = |b: DAabb| (b.max.0.x - b.min.0.x) * (b.max.0.z - b.min.0.z);
    if let Some(last) = boxes.last_mut() {
        let both = last.union(next);
        if area(both) <= area(*last) + area(next) {
            *last = both;
            return;
        }
    }
    boxes.push(next);
}

/// Whether `record` has a proxy: what [`proxy_payloads`] answers `Some` for, without listing.
fn has_proxy_desc<B: AsRef<[u8]>>(manifest: &WorldManifest<B>, record: &CellRecord) -> bool {
    manifest
        .payloads(record)
        .any(|p| p.kind == HLOD_DESC_KIND && p.layer.is_none())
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

    /// Whether `cell`'s proxy is resident and in range of a source, as of the last update: only
    /// then is it shown for what is below it. One read ahead of time, or for a pinned region, is
    /// resident and stands for nothing yet.
    pub(crate) fn can_stand_in(&self, cell: CellId) -> bool {
        self.proxies
            .get(&cell)
            .is_some_and(|proxy| proxy.resident() && proxy.in_range)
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

    /// The bytes of `cell`'s baked material atlas (`MHAT`, [`crate::HlodAtlas`]), once
    /// resident; `None` for a proxy without one. A proxy whose descriptor names an atlas is
    /// resident only with an atlas that parses and agrees with it.
    pub fn atlas_bytes(&self, cell: CellId) -> Option<&[u8]> {
        self.proxies.get(&cell)?.atlas.as_deref()
    }

    /// Number of resident proxies.
    pub fn resident_count(&self) -> usize {
        self.proxies.values().filter(|p| p.resident()).count()
    }

    /// Bytes the resident proxies hold, meshes and atlases, as of the last update. They are in no
    /// other count of what streaming holds (WPART-50).
    pub fn resident_bytes(&self) -> u64 {
        self.resident_bytes
    }

    /// Stored bytes of the proxy reads asked for and not yet back, as of the last update.
    pub fn in_flight_bytes(&self) -> u64 {
        self.in_flight_bytes
    }

    /// The proxies in range of a source and not resident, as of the last update, ascending: each
    /// is late, also while a coarser proxy or live cells stand in for it (WPART-49).
    pub fn late_proxies(&self) -> impl Iterator<Item = CellId> + '_ {
        let late = self.proxies.iter().filter(|(_, proxy)| proxy.late);
        late.map(|(&cell, _)| cell)
    }

    /// Whether the runtime follows any proxy: false for a world without them, and on a server.
    pub(crate) fn has_proxies(&self) -> bool {
        !self.proxies.is_empty()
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

    /// Manifest records the runtime has read to learn what is below its proxies and whether
    /// the cells that became live have content. It grows only when a proxy is first
    /// considered or a cell becomes live: a tick in which no cell changes state reads none.
    pub fn below_lookups(&self) -> u64 {
        self.below_lookups
    }

    /// Checks what the runtime keeps about live cells against a walk of every cell below each
    /// proxy it tracks and below each proxy's children, the walk WPART-32 replaced: `Err`
    /// names the first cell where the two disagree. Call it between [`Self::update`] and the
    /// state machine's update, with the same streamer. For tests: it costs what the walk did.
    #[doc(hidden)]
    pub fn check_live_counts<B: AsRef<[u8]>>(
        &self,
        streamer: &CellStreamer<B>,
    ) -> Result<(), String> {
        let manifest = streamer.manifest();
        let walked = |cell: CellId| {
            (0..cell.level()).rev().all(|level| {
                manifest.descendants(cell, level).all(|index| {
                    manifest.cell(index).is_none_or(|record| {
                        !has_content(manifest, &record) || Self::live(record.id, streamer)
                    })
                })
            })
        };
        let mut lookups = 0;
        for &cell in self.proxies.keys() {
            let below = Self::count_proxy_below(cell, manifest, &mut lookups);
            let kept = self.proxies[&cell].below.as_ref();
            if kept.is_some_and(|kept| kept.content != below.content) {
                return Err(format!("{cell}: {below:?} below, {kept:?} kept"));
            }
            let check = std::iter::once((cell, below.content)).chain(
                below
                    .children
                    .iter()
                    .map(|&(child, _, count)| (child, count)),
            );
            for (at, content) in check {
                if self.live_below(at, content) != walked(at) {
                    return Err(format!(
                        "{at}: the walk says {}, the kept count {:?} of {content}",
                        walked(at),
                        self.live_below.get(&column(at))
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether a released cell must stay active this tick: the proxy that will stand in for
    /// it is in range and not yet fully faded in.
    pub fn holds(&self, cell: CellId) -> bool {
        self.held.contains(&cell)
    }

    /// Whether `cell` is held because the proxy that will stand in for it is still loading,
    /// not only for its fade. Such a hold is kept even at Critical pressure, where a fade hold
    /// is dropped (WPART-33): letting the cell go would leave nothing resident for it.
    pub fn holds_for_load(&self, cell: CellId) -> bool {
        self.held_loading.contains(&cell)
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
    ///
    /// It reads a proxy once it is in range. [`crate::WorldPartition`] also reads ahead, as
    /// `update_ahead` does.
    pub fn update<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        streamer: &CellStreamer<B>,
        io: &mut dyn CellIo,
    ) {
        self.update_inner(tick, sources, None, streamer, io);
    }

    /// [`Self::update`] that also reads the proxies the sources are predicted to bring into
    /// range within their look-ahead, and those in range of a pinned region (WPART-49). They
    /// are shown, and content is held for them, only once they are in range.
    pub(crate) fn update_ahead<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        read_ahead: ReadAhead<'_>,
        streamer: &CellStreamer<B>,
        io: &mut dyn CellIo,
    ) {
        self.update_inner(tick, sources, Some(read_ahead), streamer, io);
    }

    fn update_inner<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        read_ahead: Option<ReadAhead<'_>>,
        streamer: &CellStreamer<B>,
        io: &mut dyn CellIo,
    ) {
        let manifest = streamer.manifest();
        let grid = *manifest.grid();
        self.find_in_range(sources, read_ahead, manifest, &grid);
        self.find_pinned(read_ahead, manifest, &grid);
        let timeout = u64::from(streamer.config().request_timeout_ticks);
        self.load_and_drop(tick, timeout, manifest, io);
        self.count_late();
        self.track_live(streamer, grid.levels);
        self.select(streamer, &grid);
        self.step_fades();
        self.find_held();
    }

    /// Fills `near` with the proxy cells within their level's radius of a source, and `ahead`
    /// with those that will be within it at one of the source's look-ahead samples.
    fn find_in_range<B: AsRef<[u8]>>(
        &mut self,
        sources: &[PlannerSource],
        read_ahead: Option<ReadAhead<'_>>,
        manifest: &WorldManifest<B>,
        grid: &GridDesc,
    ) {
        self.near.clear();
        self.ahead.clear();
        self.no_proxy_now.clear();
        let mut samples = std::mem::take(&mut self.samples);
        self.find_places(sources, read_ahead, &mut samples);
        let mut boxes = Vec::new();
        // A cell the runtime already tracks has a proxy, and one in range last tick without a
        // proxy still has none: only cells new to the range are looked up (WPART-32).
        let proxies = &self.proxies;
        let no_proxy = &self.no_proxy;
        let no_proxy_now = &mut self.no_proxy_now;
        let mut has_proxy = |cell: CellId| {
            if proxies.contains_key(&cell) {
                return true;
            }
            let found = !no_proxy.contains(&cell)
                && manifest
                    .find(cell)
                    .is_some_and(|record| has_proxy_desc(manifest, &record));
            if !found {
                no_proxy_now.insert(cell);
            }
            found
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
                    .filter(|record| has_proxy_desc(manifest, record))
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
                samples.clear();
                if let Some(ahead) = read_ahead {
                    lookahead_samples(source, ahead.planner, grid.cell_size_m(level), &mut samples);
                    // Where it is now stands for a turn no prediction shows yet.
                    if let Some(now) = samples.first_mut() {
                        now.spread_m = turn_margin_m(source, ahead.planner) as f32;
                    }
                }
                let here = DAabb {
                    min: source.position,
                    max: source.position,
                };
                boxes.clear();
                boxes.push(grown(here, radius));
                for sample in &samples {
                    let at = DAabb {
                        min: sample.position,
                        max: sample.position,
                    };
                    add_box(&mut boxes, grown(at, radius + f64::from(sample.spread_m)));
                }
                for cell in boxes
                    .iter()
                    .flat_map(|query| grid.cell_range(level, *query))
                {
                    if self.near.contains_key(&cell) || !has_proxy(cell) {
                        continue;
                    }
                    let distance = distance_to(cell, grid, source);
                    if distance <= radius {
                        self.near.insert(cell, nearest(cell).min(distance));
                        continue;
                    }
                    if read_ahead.is_some_and(|ahead| ahead.halted) && !proxies.contains_key(&cell)
                    {
                        continue;
                    }
                    let bounds = cell.bounds(grid);
                    if !samples.iter().any(|sample| {
                        ground_distance(sample.position, bounds)
                            <= radius + f64::from(sample.spread_m)
                    }) {
                        continue;
                    }
                    // When it is needed matters only to a read still to be asked for.
                    let asked = proxies
                        .get(&cell)
                        .is_some_and(|proxy| proxy.resident() || !proxy.reads.is_empty());
                    let due = read_ahead.filter(|_| !asked).and_then(|ahead| {
                        let planner = ahead.planner;
                        let on_its_way =
                            ticks_to_come_within(source, planner, &samples, bounds, radius);
                        let turning = ticks_to_turn_to(source, planner, distance - radius);
                        on_its_way.into_iter().chain(turning).min()
                    });
                    let due = due.unwrap_or(u32::MAX);
                    let soonest = self.ahead.entry(cell).or_insert(due);
                    *soonest = due.min(*soonest);
                }
            }
        }
        self.samples = samples;
        std::mem::swap(&mut self.no_proxy, &mut self.no_proxy_now);
    }

    /// Notes where the sources are, and where a scripted one says it will be: a cinematic has its
    /// next shots' places there.
    fn find_places(
        &mut self,
        sources: &[PlannerSource],
        read_ahead: Option<ReadAhead<'_>>,
        samples: &mut Vec<LookaheadSample>,
    ) {
        self.places.clear();
        for source in sources {
            samples.clear();
            match read_ahead {
                // The cell size spaces only the samples of a source that is extrapolated.
                Some(ahead) if source.motion == MotionModel::Scripted => {
                    lookahead_samples(source, ahead.planner, 1.0, samples);
                    self.places.extend(samples.iter().map(|s| s.position));
                }
                _ => self.places.push(source.position),
            }
        }
    }

    /// Whether the proxies in range of each source in `bounds`, and of each place in it a scripted
    /// source says it will be at, are in, as [`Self::pin_ready`] has it. Every one of them is being
    /// read already, except those memory pressure holds back, which are not waited for (WPART-50).
    pub(crate) fn sources_ready(&self, bounds: DAabb, grid: &GridDesc) -> bool {
        let places: Vec<DAabb> = self
            .places
            .iter()
            .map(|&at| DAabb { min: at, max: at })
            .filter(|at| box_distance(*at, bounds) <= 0.0)
            .collect();
        if places.is_empty() {
            return true;
        }
        self.proxies.iter().all(|(cell, proxy)| {
            if !proxy.wanted || proxy.settled() {
                return true;
            }
            let radius = f64::from(self.config.radius_m[usize::from(cell.level())]);
            let at = cell.bounds(grid);
            places.iter().all(|place| box_distance(at, *place) > radius)
        })
    }

    /// Lists the proxies in range of each region pinned since the last tick: those a source
    /// anywhere in it would have in range. The regions do not change, so each is listed once.
    fn find_pinned<B: AsRef<[u8]>>(
        &mut self,
        read_ahead: Option<ReadAhead<'_>>,
        manifest: &WorldManifest<B>,
        grid: &GridDesc,
    ) {
        let Some(ReadAhead { pins, .. }) = read_ahead else {
            self.pinned.clear();
            return;
        };
        self.pinned.retain(|pin, _| pins.contains_key(pin));
        for (&pin, &bounds) in pins {
            if self.pinned.contains_key(&pin) {
                continue;
            }
            let mut cells = Vec::new();
            for level in 1..grid.levels {
                let radius = self.config.radius_m[usize::from(level)];
                // The proxies of an always-resident level are asked for already.
                if !radius.is_finite() || radius < 0.0 || self.proxy_levels & (1 << level) == 0 {
                    continue;
                }
                let radius = f64::from(radius);
                cells.extend(
                    grid.cell_range(level, grown(bounds, radius))
                        .filter(|cell| box_distance(cell.bounds(grid), bounds) <= radius)
                        .filter(|cell| {
                            manifest
                                .find(*cell)
                                .is_some_and(|record| has_proxy_desc(manifest, &record))
                        }),
                );
            }
            self.pinned.insert(pin, cells);
        }
    }

    /// Whether the proxies in range of the pinned region `pin` are in: each is resident, or has
    /// failed to load at least once, which nobody should wait for behind a fade (WPART-49).
    pub(crate) fn pin_ready(&self, pin: RegionPin) -> bool {
        let Some(cells) = self.pinned.get(&pin) else {
            // Pinned since the last update: not looked at yet.
            return self.proxy_levels == 0;
        };
        cells
            .iter()
            .all(|cell| self.proxies.get(cell).is_some_and(Proxy::settled))
    }

    /// Asks for proxies that came into range or soon will, takes the reads that are back, and
    /// drops the proxies that went out of range and have finished fading. A proxy with a read not
    /// back within `timeout` ticks has failed, as a cell's has.
    fn load_and_drop<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        timeout: u64,
        manifest: &WorldManifest<B>,
        io: &mut dyn CellIo,
    ) {
        for proxy in self.proxies.values_mut() {
            proxy.in_range = false;
            proxy.wanted = false;
        }
        for &cell in self.near.keys() {
            let proxy = self.proxies.entry(cell).or_default();
            proxy.in_range = true;
            proxy.wanted = true;
        }
        for &cell in self.ahead.keys().chain(self.pinned.values().flatten()) {
            self.proxies.entry(cell).or_default().wanted = true;
        }
        let mut gone = Vec::new();
        for (&cell, proxy) in &mut self.proxies {
            if !proxy.wanted {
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
                proxy.requested_tick = tick;
                // Never due this tick, so that the cells needed now go first: where nothing was read
                // ahead there are hundreds of proxies in range, and few such cells. One that only a
                // pinned region wants has no due tick, as its cells have none (WPART-50).
                let due_in = match self.ahead.get(&cell) {
                    _ if proxy.in_range => Some(1),
                    Some(&ticks) if ticks < u32::MAX => Some(ticks.max(1)),
                    _ => None,
                };
                let due_tick = due_in.map(|ticks| tick.saturating_add(u64::from(ticks)));
                for record in payloads {
                    let ticket = io.request(&PayloadRequest {
                        cell,
                        asset: record.asset,
                        level: record.level,
                        stored_bytes: record.stored_bytes,
                        due_tick,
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
            let timed_out = proxy.reads.iter().any(|read| read.ticket.is_some())
                && tick.saturating_sub(proxy.requested_tick) >= timeout;
            if failed || timed_out {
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
                let mut atlas = None;
                for read in proxy.reads.drain(..) {
                    let bytes = read.bytes.unwrap_or_default();
                    match read.record.kind {
                        HLOD_DESC_KIND => {
                            desc = HlodDesc::decode(&bytes).ok().filter(|d| d.cell == cell);
                        }
                        HLOD_ATLAS_KIND => atlas = Some((read.record.asset, bytes)),
                        _ => mesh = Some(bytes),
                    }
                }
                // A descriptor that names an atlas needs that atlas, whole and of its side;
                // one that names none takes no atlas payload.
                let atlas_ok = |desc: &HlodDesc| match &atlas {
                    None => desc.atlas == euc_asset_db::AssetId::NONE,
                    Some((asset, bytes)) => {
                        *asset == desc.atlas
                            && HlodAtlas::parse(bytes).is_ok_and(|a| a.px == desc.atlas_px)
                    }
                };
                match desc.filter(atlas_ok) {
                    Some(desc) => {
                        proxy.desc = Some(desc);
                        proxy.mesh = mesh;
                        proxy.atlas = atlas.map(|(_, bytes)| bytes);
                        self.counters.loaded += 1;
                    }
                    None => {
                        // A descriptor that does not decode, or an atlas that does not parse
                        // or disagrees with it, will not do better next time: the proxy
                        // counts as absent from now on.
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

    /// Counts the proxies in range that are not resident, and the bytes of them all.
    fn count_late(&mut self) {
        (self.resident_bytes, self.in_flight_bytes) = (0, 0);
        for proxy in self.proxies.values_mut() {
            self.resident_bytes += proxy.held_bytes();
            let pending = proxy.reads.iter().filter(|read| read.ticket.is_some());
            self.in_flight_bytes += pending
                .map(|read| u64::from(read.record.stored_bytes))
                .sum::<u64>();
            let late = proxy.in_range && !proxy.resident();
            self.counters.late_proxy_ticks += u64::from(late);
            self.counters.late_proxy_events += u64::from(late && !proxy.late);
            proxy.late = late;
        }
    }

    /// Brings `active` and `live_below` up to this tick's active cells. Only a cell that
    /// became active reads the manifest, once; a tick where no cell changed costs one pass
    /// over the active cells.
    fn track_live<B: AsRef<[u8]>>(&mut self, streamer: &CellStreamer<B>, levels: u8) {
        let manifest = streamer.manifest();
        let mut now = std::mem::take(&mut self.active_now);
        now.clear();
        now.extend(streamer.active_cells());
        // Cells that stopped being active: count them out.
        let mut gone = Vec::new();
        {
            let mut next = now.iter().peekable();
            for (&cell, tracked) in &self.active {
                while next.next_if(|(is, _)| *is < cell).is_some() {}
                if next.peek().is_none_or(|(is, _)| *is != cell) {
                    gone.push((cell, *tracked));
                }
            }
        }
        for (cell, tracked) in gone {
            self.active.remove(&cell);
            if tracked.content && tracked.live {
                self.count_live(cell, levels, false);
            }
        }
        // Cells that became active, and cells whose wanted flag changed.
        for &(cell, wanted) in &now {
            let (content, was_live) = match self.active.get_mut(&cell) {
                Some(tracked) if tracked.live == wanted => continue,
                Some(tracked) => {
                    tracked.live = wanted;
                    (tracked.content, !wanted)
                }
                None => {
                    self.below_lookups += 1;
                    let content = manifest
                        .find(cell)
                        .is_some_and(|record| has_content(manifest, &record));
                    self.active.insert(
                        cell,
                        Tracked {
                            content,
                            live: wanted,
                        },
                    );
                    (content, false)
                }
            };
            if content && was_live != wanted {
                self.count_live(cell, levels, wanted);
            }
        }
        self.active_now = now;
    }

    /// Counts the live content cell `cell` in, or out of, every column above it.
    fn count_live(&mut self, cell: CellId, levels: u8, live: bool) {
        let mut at = column(cell).parent();
        while let Some(up) = at.filter(|up| up.level() < levels) {
            if live {
                *self.live_below.entry(up).or_insert(0) += 1;
            } else if let Some(count) = self.live_below.get_mut(&up) {
                *count -= 1;
                if *count == 0 {
                    self.live_below.remove(&up);
                }
            }
            at = up.parent();
        }
    }

    /// Whether every one of the `content` content cells below `cell` is active and still
    /// wanted.
    fn live_below(&self, cell: CellId, content: u32) -> bool {
        self.live_below.get(&column(cell)).copied().unwrap_or(0) == content
    }

    fn live<B: AsRef<[u8]>>(cell: CellId, streamer: &CellStreamer<B>) -> bool {
        streamer.state(cell) == CellState::Active && streamer.is_wanted(cell)
    }

    /// How many content cells are below `cell`.
    fn count_below<B: AsRef<[u8]>>(
        cell: CellId,
        manifest: &WorldManifest<B>,
        lookups: &mut u64,
    ) -> u32 {
        let mut count = 0u32;
        for level in 0..cell.level() {
            for index in manifest.descendants(cell, level) {
                *lookups += 1;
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

    /// What the manifest has below `cell` and below each of its children.
    fn count_proxy_below<B: AsRef<[u8]>>(
        cell: CellId,
        manifest: &WorldManifest<B>,
        lookups: &mut u64,
    ) -> Below {
        let content = Self::count_below(cell, manifest, lookups);
        let children = cell
            .children()
            .map(|child| {
                *lookups += 1;
                let own = manifest
                    .find(child)
                    .is_some_and(|record| has_content(manifest, &record));
                let below = if child.level() == 0 {
                    0
                } else {
                    Self::count_below(child, manifest, lookups)
                };
                (child, own, below)
            })
            .collect();
        Below { content, children }
    }

    /// Decides, coarsest level first, which resident proxies are shown.
    fn select<B: AsRef<[u8]>>(&mut self, streamer: &CellStreamer<B>, grid: &GridDesc) {
        let manifest = streamer.manifest();
        // One read ahead of time, out of range and not shown, stays as it is.
        let mut order: Vec<CellId> = self
            .proxies
            .iter()
            .filter(|(_, proxy)| proxy.in_range || proxy.shown)
            .map(|(&cell, _)| cell)
            .collect();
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
                let below = match &proxy.below {
                    Some(below) => below.content,
                    None => {
                        let below =
                            Self::count_proxy_below(cell, manifest, &mut self.below_lookups);
                        let content = below.content;
                        if let Some(proxy) = self.proxies.get_mut(&cell) {
                            proxy.below = Some(below);
                        }
                        content
                    }
                };
                // Nothing below, or everything below live: the proxy has nothing to stand for.
                show = below > 0 && !self.live_below(cell, below);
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
        // `select` counts what is below a proxy before it gets here.
        let Some(below) = self.proxies.get(&cell).and_then(|p| p.below.as_ref()) else {
            return false;
        };
        for &(child, content, child_below) in &below.children {
            if content && !Self::live(child, streamer) {
                return false;
            }
            if child.level() == 0 || self.live_below(child, child_below) {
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
    fn find_held(&mut self) {
        self.held.clear();
        self.held_loading.clear();
        let full = self.config.fade_ticks;
        // `track_live` ran this tick: `active` is the streamer's active cells.
        let mut released = std::mem::take(&mut self.released);
        released.clear();
        released.extend(
            self.active
                .iter()
                .filter(|(_, t)| t.content && !t.live)
                .map(|(&cell, _)| cell),
        );
        for &cell in &released {
            if self.covered_by_proxy(cell) {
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
                self.held_loading.insert(cell);
            }
            if wait {
                self.held.insert(cell);
                self.counters.held_cell_ticks += 1;
            }
        }
        self.released = released;
    }
}
