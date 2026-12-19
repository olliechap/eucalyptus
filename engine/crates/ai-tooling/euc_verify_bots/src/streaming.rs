//! Streaming gates (VER-06): scripted sources driven and flown through a streamed world, with
//! limits on pop-in, holes, activation spikes, teleport waits and growth.
//!
//! A [`StreamCase`] is a generated world ([`StreamWorld`]: content in every leaf cell of a
//! square city, HLOD proxies above it, read from a scripted disk with a latency), a
//! [`StreamRoute`] for one streaming source, and the partition's settings. [`run_case`] plays
//! it tick by tick through `euc_world`'s [`WorldPartition`], exactly as a game's tick does, and
//! returns a [`StreamReport`]; [`StreamReport::check`] compares it with [`StreamLimits`], whose
//! [`target`](StreamLimits::target) and [`hard`](StreamLimits::hard) values are world
//! partition's budget table.
//!
//! Everything is counted in ticks and cells, so a run is the same on every machine and can be
//! compared to the bit. What a person would see as a hitch is measured here as work per tick
//! (entities spawned, cells activated); the milliseconds belong to a run on reference
//! hardware.
//!
//! The cases in this module ([`drive_300`], [`fly_500`], [`teleport_random`], [`circuit`]) are
//! the bots world partition's spec names, on a generated world. The P4 game's own world takes
//! the same routes once it exists.
//!
//! [`run_case_timed`] also returns a [`StreamTiming`]: the wall time of each counted tick's
//! partition update, which the nightly `gate.streaming_full` logs beside the target and hard
//! verdicts ([`StreamReport::judge`]). The times depend on the machine, so they are kept out of
//! the report and never judged (VER-28).

use std::collections::BTreeMap;
use std::fmt;
use std::time::Instant;

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, HlodDesc, MotionModel, PartitionRole,
    PartitionSettings, PayloadRecord, ScriptedIo, SourcePriority, StreamingSource, StreamingStats,
    WorldManifest, WorldPartition, ENTITIES_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};
use serde::{Deserialize, Serialize};

/// Ticks per second of every streaming case.
pub const STREAM_TICK_HZ: u32 = 60;

/// 300 km/h and 500 km/h in metres per second.
pub const DRIVE_300_MPS: f64 = 300.0 / 3.6;
pub const FLY_500_MPS: f64 = 500.0 / 3.6;

/// The component on every entity of a generated streaming world.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct StreamProp {
    pub serial: i32,
}

impl Component for StreamProp {}

/// A generated world to stream.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamWorld {
    /// Leaf cells either side of the origin: the city is `2 × half_cells` cells square.
    pub half_cells: u32,
    pub entities_per_cell: u32,
    /// Every cell of levels 1 to this over the city has an HLOD proxy. 0: no proxies.
    pub hlod_top_level: u8,
    /// Ticks a read takes, and up to this many more, from `seed`.
    pub read_latency_ticks: u32,
    pub read_jitter_ticks: u32,
    pub seed: u64,
}

impl StreamWorld {
    /// An 8 km city (64 × 64 cells of 128 m, four entities each) with proxies on three levels,
    /// on a disk that answers in 6 to 12 ticks (100 to 200 ms).
    pub fn city() -> Self {
        Self {
            half_cells: 32,
            entities_per_cell: 4,
            hlod_top_level: 3,
            read_latency_ticks: 6,
            read_jitter_ticks: 6,
            seed: 0x57_52_45_41_4D,
        }
    }

    /// Half the city's side, in metres.
    pub fn half_extent_m(&self) -> f64 {
        f64::from(self.half_cells) * GridDesc::default().leaf_size_m
    }
}

/// How a source moves through a case.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StreamRoute {
    /// Travels the points in order at a constant speed, `laps` times round (the last point
    /// joins the first), then stands.
    Path {
        points: Vec<[f64; 3]>,
        speed_mps: f64,
        air: bool,
        laps: u32,
    },
    /// Jumps to `count` seeded random points of the city. Before each jump the destination
    /// is pinned and the source waits until it is ready, as a teleport behind a fade does;
    /// then it stands there for `dwell_ticks`.
    Teleports {
        count: u32,
        seed: u64,
        dwell_ticks: u32,
    },
}

/// One streaming scenario.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamCase {
    pub name: String,
    pub world: StreamWorld,
    pub route: StreamRoute,
    /// Ticks the source stands at its start before the route begins.
    pub warm_up_ticks: u32,
    /// Ticks of the route that are not counted. A path's source goes from standing to its
    /// full speed in one tick, which no vehicle does; the cells that jump brings into reach
    /// are left out. 0 counts from the first tick of the route.
    pub settle_ticks: u32,
    /// Stop after this many counted ticks even if the route has not ended.
    pub max_ticks: u32,
    /// Seconds of look-ahead; `None` keeps the engine's default.
    pub lookahead_s: Option<f32>,
}

/// What a case measured. Counters cover the route only, after the warm-up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamReport {
    pub name: String,
    /// Ticks counted.
    pub ticks: u32,
    /// Times a content cell came into a source's load radius while not active.
    pub pop_in_events: u64,
    pub pop_in_cell_ticks: u64,
    /// Cell-ticks with neither content nor a proxy on screen.
    pub hole_cell_ticks: u64,
    pub deadlines_met: u64,
    pub deadlines_missed: u64,
    pub cells_activated: u64,
    pub cells_failed: u64,
    pub read_failures: u64,
    pub origin_shifts: u64,
    /// Most entities spawned, and cells made active, in one tick.
    pub max_spawned_in_tick: u32,
    pub max_activated_in_tick: u32,
    pub peak_resident_cells: u32,
    pub peak_in_flight_bytes: u64,
    pub peak_live_entities: u32,
    /// Live entities each time a lap ended (a `Path` route with more than one lap).
    pub lap_live_entities: Vec<u32>,
    pub lap_resident_cells: Vec<u32>,
    /// The longest a teleport waited for its destination, in ticks.
    pub max_teleport_wait_ticks: u32,
    /// Teleports whose destination was not ready by the case's end.
    pub teleports_unready: u32,
    /// Entities and tracked cells left after the source is removed and the world drains.
    pub leaked_entities: u32,
    pub leaked_cells: u32,
    /// A hash of every state transition in order: two runs of a case must agree.
    pub timeline_hash: u64,
    /// A hash of the HLOD proxies drawn on every tick, each with its opacity, in order.
    pub proxies_hash: u64,
}

impl StreamReport {
    /// Pop-in events scaled to ten minutes of the run.
    pub fn pop_ins_per_10_min(&self) -> f64 {
        if self.ticks == 0 {
            return 0.0;
        }
        let ten_minutes = f64::from(STREAM_TICK_HZ) * 600.0;
        self.pop_in_events as f64 * ten_minutes / f64::from(self.ticks)
    }

    /// Every limit the report breaks, as a sentence each. Empty when it passes.
    pub fn check(&self, limits: &StreamLimits) -> Vec<String> {
        let mut broken = Vec::new();
        let mut fail = |text: String| broken.push(format!("{}: {text}", self.name));
        let pop_ins = self.pop_ins_per_10_min();
        if pop_ins > limits.max_pop_ins_per_10_min {
            fail(format!(
                "{pop_ins:.1} pop-ins per 10 min, limit {}",
                limits.max_pop_ins_per_10_min
            ));
        }
        if self.hole_cell_ticks > limits.max_hole_cell_ticks {
            fail(format!(
                "{} cell-ticks with a hole, limit {}",
                self.hole_cell_ticks, limits.max_hole_cell_ticks
            ));
        }
        if self.max_spawned_in_tick > limits.max_spawned_in_tick {
            fail(format!(
                "{} entities spawned in one tick, limit {}",
                self.max_spawned_in_tick, limits.max_spawned_in_tick
            ));
        }
        if self.max_teleport_wait_ticks > limits.max_teleport_wait_ticks {
            fail(format!(
                "a teleport waited {} ticks, limit {}",
                self.max_teleport_wait_ticks, limits.max_teleport_wait_ticks
            ));
        }
        if self.teleports_unready > 0 {
            fail(format!(
                "{} teleports never became ready",
                self.teleports_unready
            ));
        }
        if self.cells_failed > 0 {
            fail(format!("{} cells failed to load", self.cells_failed));
        }
        if self.leaked_entities > 0 || self.leaked_cells > 0 {
            fail(format!(
                "{} entities and {} cells left after the source was removed",
                self.leaked_entities, self.leaked_cells
            ));
        }
        // Growth: after the first lap, no lap ends with more than the limit above it.
        for (what, laps) in [
            ("live entities", &self.lap_live_entities),
            ("resident cells", &self.lap_resident_cells),
        ] {
            if let Some((&first, rest)) = laps.split_first() {
                let allowed = f64::from(first) * (1.0 + limits.max_lap_growth);
                if let Some(worst) = rest.iter().max().filter(|w| f64::from(**w) > allowed) {
                    fail(format!(
                        "{what} grew from {first} at the first lap to {worst}, limit {:.0}%",
                        limits.max_lap_growth * 100.0
                    ));
                }
            }
        }
        broken
    }
}

/// A report judged against both columns of world partition's budget table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamVerdict {
    pub name: String,
    /// What breaks [`StreamLimits::target`]; empty when the case meets it.
    pub target: Vec<String>,
    /// What breaks [`StreamLimits::hard`]; empty when the case is inside it.
    pub hard: Vec<String>,
}

impl StreamVerdict {
    /// The case met the target, so it is inside the hard limit too.
    pub fn meets_target(&self) -> bool {
        self.target.is_empty()
    }

    /// One line for a log: the case, then `pass` or `FAIL` for each column.
    pub fn line(&self) -> String {
        let word = |broken: &[String]| if broken.is_empty() { "pass" } else { "FAIL" };
        format!(
            "{:<16} target {:<4}  hard {:<4}",
            self.name,
            word(&self.target),
            word(&self.hard)
        )
    }
}

impl StreamReport {
    /// The report against both columns, with `activate_slice` the partition's
    /// `world.activate_slice_entities`.
    pub fn judge(&self, activate_slice: u32) -> StreamVerdict {
        StreamVerdict {
            name: self.name.clone(),
            target: self.check(&StreamLimits::target(activate_slice)),
            hard: self.check(&StreamLimits::hard(activate_slice)),
        }
    }
}

/// What a streaming case may measure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamLimits {
    pub max_pop_ins_per_10_min: f64,
    pub max_hole_cell_ticks: u64,
    /// The activation slice: no tick spawns more.
    pub max_spawned_in_tick: u32,
    pub max_teleport_wait_ticks: u32,
    /// Share a lap's end may exceed the first lap's by.
    pub max_lap_growth: f64,
}

impl StreamLimits {
    /// World partition's Target column: no pop-in, no hole, a teleport ready in 1.5 s, no
    /// growth past 1% after warm-up. `activate_slice` is `world.activate_slice_entities`.
    pub fn target(activate_slice: u32) -> Self {
        Self {
            max_pop_ins_per_10_min: 0.0,
            max_hole_cell_ticks: 0,
            max_spawned_in_tick: activate_slice,
            max_teleport_wait_ticks: STREAM_TICK_HZ * 3 / 2,
            max_lap_growth: 0.01,
        }
    }

    /// The Hard limit column: 3 pop-ins per 10 minutes, a teleport ready in 3 s.
    pub fn hard(activate_slice: u32) -> Self {
        Self {
            max_pop_ins_per_10_min: 3.0,
            max_teleport_wait_ticks: STREAM_TICK_HZ * 3,
            ..Self::target(activate_slice)
        }
    }
}

fn content_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 1)
}

fn desc_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 2)
}

fn mesh_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 3)
}

fn record(kind: u64, asset: AssetId, bytes: usize) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes as u32,
        raw_bytes: bytes as u32,
    }
}

/// Builds `world`: its manifest, and a scripted disk that holds every payload.
pub fn generate(world: &StreamWorld) -> Result<(WorldManifest, ScriptedIo), String> {
    let grid = GridDesc::default();
    let centre = grid.cells_per_side(0) / 2;
    if world.half_cells == 0 || world.half_cells > centre {
        return Err(format!("half_cells must be 1 to {centre}"));
    }
    if world.hlod_top_level >= grid.levels {
        return Err(format!(
            "hlod_top_level must be below the grid's {} levels",
            grid.levels
        ));
    }
    let entities = payload_kind_hash(ENTITIES_KIND);
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(world.seed);
    io.set_latency(world.read_latency_ticks, world.read_jitter_ticks);
    let half = world.half_cells;
    for y in centre - half..centre + half {
        for x in centre - half..centre + half {
            let Some(cell) = CellId::new(0, x, y, 0) else {
                continue;
            };
            let mut payload = EntityPayloadBuilder::new();
            for i in 0..world.entities_per_cell {
                payload.add_value(
                    (u64::from(y) << 40) | (u64::from(x) << 20) | u64::from(i + 1),
                    StreamProp::type_info().path,
                    &StreamProp { serial: i as i32 }.to_value(),
                );
            }
            let bytes = payload.finish().map_err(|err| err.to_string())?;
            builder.add_payload(cell, record(entities, content_asset(cell), bytes.len()));
            builder.include_height(cell, 0.0, 30.0);
            io.insert(content_asset(cell), 0, bytes);
        }
    }
    for level in 1..=world.hlod_top_level {
        // Every cell of the level that has a leaf of the city below it.
        let lo = (centre - half) >> level;
        let hi = (centre + half - 1) >> level;
        for y in lo..=hi {
            for x in lo..=hi {
                let Some(cell) = CellId::new(level, x, y, 0) else {
                    continue;
                };
                let size = grid.cell_size_m(level) as f32;
                let desc = HlodDesc {
                    cell,
                    mesh: mesh_asset(cell),
                    source_count: 4,
                    triangle_count: 12,
                    error_m: 0.5,
                    bounds_min: [-size * 0.5, 0.0, -size * 0.5],
                    bounds_max: [size * 0.5, 30.0, size * 0.5],
                    materials: vec![AssetId::NONE],
                    impostors: Vec::new(),
                    atlas: AssetId::NONE,
                    atlas_px: 0,
                    emissive_scale: 0.0,
                };
                let bytes = desc.encode().map_err(|err| err.to_string())?;
                builder.add_payload(cell, record(HLOD_DESC_KIND, desc_asset(cell), bytes.len()));
                builder.add_payload(cell, record(HLOD_MESH_KIND, mesh_asset(cell), 2_048));
                io.insert(desc_asset(cell), 0, bytes);
                io.insert(mesh_asset(cell), 0, vec![7u8; 2_048]);
            }
        }
    }
    let bytes = builder.finish().map_err(|err| err.to_string())?;
    let manifest = WorldManifest::open(bytes).map_err(|err| err.to_string())?;
    Ok((manifest, io))
}

/// A small seeded generator (SplitMix64), so a case names its own randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `-1.0..1.0`.
    fn signed(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

fn fnv(hash: &mut u64, value: u64) {
    for byte in value.to_le_bytes() {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

fn point(p: [f64; 3]) -> DVec3 {
    DVec3::new(p[0], p[1], p[2])
}

/// The wall time of world partition's update over a case's counted ticks. It depends on the
/// machine and the build, so it is logged and never judged; the milliseconds that count are a
/// run on reference hardware (VER-20).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamTiming {
    pub name: String,
    /// Each counted tick's `WorldPartition::update`, in nanoseconds, in order.
    pub update_ns: Vec<u64>,
    /// For each counted tick, whether it made a cell active.
    pub activating: Vec<bool>,
    /// Grid cells the planner looked up in the manifest, over the counted ticks.
    pub cells_examined: u64,
}

impl StreamTiming {
    pub fn ticks(&self) -> usize {
        self.update_ns.len()
    }

    /// Every counted update together, in nanoseconds.
    pub fn total_ns(&self) -> u64 {
        self.update_ns.iter().sum()
    }

    /// The mean update in nanoseconds; 0 with no ticks.
    pub fn mean_ns(&self) -> f64 {
        mean(self.update_ns.iter().copied())
    }

    /// The update at quantile `q` (0 to 1, nearest rank), in nanoseconds; 0 with no ticks.
    pub fn quantile_ns(&self, q: f64) -> u64 {
        let mut sorted = self.update_ns.clone();
        sorted.sort_unstable();
        if sorted.is_empty() {
            return 0;
        }
        let rank = (q.clamp(0.0, 1.0) * sorted.len() as f64).ceil() as usize;
        sorted[rank.clamp(1, sorted.len()) - 1]
    }

    /// Mean updates of the ticks that made a cell active and of the rest, in nanoseconds,
    /// with how many ticks each.
    pub fn split_by_activation(&self) -> ((usize, f64), (usize, f64)) {
        let pick = |want: bool| {
            let times: Vec<u64> = self
                .update_ns
                .iter()
                .zip(&self.activating)
                .filter(|(_, a)| **a == want)
                .map(|(t, _)| *t)
                .collect();
            (times.len(), mean(times.into_iter()))
        };
        (pick(true), pick(false))
    }
}

fn mean(values: impl Iterator<Item = u64>) -> f64 {
    let (sum, n) = values.fold((0u128, 0u64), |(s, n), v| (s + u128::from(v), n + 1));
    if n == 0 {
        0.0
    } else {
        sum as f64 / n as f64
    }
}

impl fmt::Display for StreamTiming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = |ns: f64| ns / 1e6;
        let ticks = self.ticks();
        let examined = if ticks == 0 {
            0.0
        } else {
            self.cells_examined as f64 / ticks as f64
        };
        let ((busy, busy_ns), (quiet, quiet_ns)) = self.split_by_activation();
        write!(
            f,
            "{}: {ticks} ticks, {:.1} s in the partition's update; a tick mean {:.3} ms, \
             p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms; {examined:.0} cells examined a tick; \
             {busy} ticks activating a cell, mean {:.3} ms, the other {quiet} mean {:.3} ms",
            self.name,
            self.total_ns() as f64 / 1e9,
            ms(self.mean_ns()),
            ms(self.quantile_ns(0.5) as f64),
            ms(self.quantile_ns(0.99) as f64),
            ms(self.quantile_ns(1.0) as f64),
            ms(busy_ns),
            ms(quiet_ns),
        )
    }
}

/// The running state of a case.
struct Run {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    source: Entity,
    tick: u64,
    hash: u64,
    seen: usize,
    counted: bool,
    /// Ticks of the route still to run before counting starts.
    settle: u32,
    before: StreamingStats,
    report: StreamReport,
    last: StreamingStats,
    timing: StreamTiming,
    /// Runs each counted tick's partition update ([`run_case_metered`]).
    meter: Option<StreamMeter>,
}

/// Runs one partition update: a bench passes `euc_verify_harness::bench::counted`'s wrapper
/// so that callgrind counts the counted ticks' updates and nothing else (WPART-32).
pub type StreamMeter = fn(&mut dyn FnMut());

impl Run {
    // The update's wall time goes to `StreamTiming` only, which is logged and never judged;
    // nothing in the report or the run reads it.
    #[allow(clippy::disallowed_methods)]
    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let started = Instant::now();
        let plan = match self.meter.filter(|_| self.counted) {
            Some(meter) => {
                let (partition, world, io, tick) = (
                    &mut self.partition,
                    &mut self.world,
                    &mut self.io,
                    self.tick,
                );
                let mut plan = None;
                meter(&mut || plan = Some(partition.update(tick, world, io)));
                plan.expect("the meter runs the update it is given")
            }
            None => self
                .partition
                .update(self.tick, &mut self.world, &mut self.io),
        };
        let took = started.elapsed();
        let stats = self.partition.stats();
        for draw in self.partition.hlod().shown() {
            fnv(&mut self.report.proxies_hash, self.tick);
            fnv(&mut self.report.proxies_hash, draw.cell.to_bits());
            fnv(
                &mut self.report.proxies_hash,
                u64::from(draw.opacity.to_bits()),
            );
        }
        // The timeline keeps the newest transitions; hash the ones of this tick.
        for transition in self.partition.timeline().filter(|t| t.tick == self.tick) {
            fnv(&mut self.hash, transition.tick);
            fnv(&mut self.hash, transition.cell.to_bits());
            fnv(&mut self.hash, transition.to as u64);
            self.seen += 1;
        }
        if self.counted && self.settle > 0 {
            self.settle -= 1;
            self.before = stats;
        } else if self.counted {
            let report = &mut self.report;
            report.ticks += 1;
            let spawned = (stats.entities_spawned - self.last.entities_spawned) as u32;
            let activated = (stats.cells_activated - self.last.cells_activated) as u32;
            report.max_spawned_in_tick = report.max_spawned_in_tick.max(spawned);
            report.max_activated_in_tick = report.max_activated_in_tick.max(activated);
            report.peak_resident_cells = report.peak_resident_cells.max(stats.resident);
            report.peak_in_flight_bytes = report.peak_in_flight_bytes.max(stats.in_flight_bytes);
            report.peak_live_entities = report.peak_live_entities.max(stats.live_entities);
            let timing = &mut self.timing;
            timing
                .update_ns
                .push(u64::try_from(took.as_nanos()).unwrap_or(u64::MAX));
            timing.activating.push(activated > 0);
            timing.cells_examined += u64::from(plan.examined);
        }
        self.last = stats;
    }

    fn source(&mut self) -> &mut StreamingSource {
        self.world
            .get_mut::<StreamingSource>(self.source)
            .expect("the case's source lives for the whole run")
    }

    fn place(&mut self, at: DVec3) {
        let source = self.source();
        source.position = WorldPos(at);
        source.velocity_m_s = Vec3::new(0.0, 0.0, 0.0);
    }
}

/// Plays `case` and reports what it measured. An error is a case that cannot be built.
pub fn run_case(case: &StreamCase) -> Result<StreamReport, String> {
    run_case_timed(case).map(|(report, _)| report)
}

/// [`run_case`], with the wall time of each counted tick's partition update.
pub fn run_case_timed(case: &StreamCase) -> Result<(StreamReport, StreamTiming), String> {
    run_case_inner(case, None)
}

/// [`run_case_timed`], with each counted tick's partition update run through `meter`.
pub fn run_case_metered(
    case: &StreamCase,
    meter: StreamMeter,
) -> Result<(StreamReport, StreamTiming), String> {
    run_case_inner(case, Some(meter))
}

fn run_case_inner(
    case: &StreamCase,
    meter: Option<StreamMeter>,
) -> Result<(StreamReport, StreamTiming), String> {
    let (manifest, io) = generate(&case.world)?;
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.planner.tick_hz = STREAM_TICK_HZ;
    if let Some(seconds) = case.lookahead_s {
        settings.planner.lookahead_s = seconds;
        settings.planner.air_lookahead_s = seconds * 2.0;
    }
    let partition =
        WorldPartition::with_settings(manifest, &settings).map_err(|err| err.to_string())?;
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<StreamProp>();
    let start = match &case.route {
        StreamRoute::Path { points, .. } => points
            .first()
            .copied()
            .ok_or_else(|| "a path needs at least one point".to_string())?,
        StreamRoute::Teleports { .. } => [0.0, 0.0, 0.0],
    };
    let source = world.spawn();
    world
        .insert(
            source,
            StreamingSource::new(WorldPos(point(start)), SourcePriority::Player),
        )
        .map_err(|err| err.to_string())?;
    let mut run = Run {
        partition,
        io,
        world,
        source,
        tick: 0,
        hash: 0xCBF2_9CE4_8422_2325,
        seen: 0,
        counted: false,
        settle: case.settle_ticks,
        before: StreamingStats::default(),
        report: StreamReport {
            name: case.name.clone(),
            ticks: 0,
            pop_in_events: 0,
            pop_in_cell_ticks: 0,
            hole_cell_ticks: 0,
            deadlines_met: 0,
            deadlines_missed: 0,
            cells_activated: 0,
            cells_failed: 0,
            read_failures: 0,
            origin_shifts: 0,
            max_spawned_in_tick: 0,
            max_activated_in_tick: 0,
            peak_resident_cells: 0,
            peak_in_flight_bytes: 0,
            peak_live_entities: 0,
            lap_live_entities: Vec::new(),
            lap_resident_cells: Vec::new(),
            max_teleport_wait_ticks: 0,
            teleports_unready: 0,
            leaked_entities: 0,
            leaked_cells: 0,
            timeline_hash: 0,
            proxies_hash: 0xCBF2_9CE4_8422_2325,
        },
        last: StreamingStats::default(),
        timing: StreamTiming {
            name: case.name.clone(),
            ..StreamTiming::default()
        },
        meter,
    };
    for _ in 0..case.warm_up_ticks {
        run.step();
    }
    run.before = run.partition.stats();
    run.counted = true;
    match &case.route {
        StreamRoute::Path {
            points,
            speed_mps,
            air,
            laps,
        } => drive(&mut run, points, *speed_mps, *air, *laps, case.max_ticks)?,
        StreamRoute::Teleports {
            count,
            seed,
            dwell_ticks,
        } => {
            let reach = f64::from(settings.planner.load_radius_m[0]);
            teleport(
                &mut run,
                &case.world,
                reach,
                (*count, *seed, *dwell_ticks),
                case.max_ticks,
            );
        }
    }
    run.counted = false;
    let after = run.partition.stats();
    let before = run.before;
    let report = &mut run.report;
    report.pop_in_events = after.pop_in_events - before.pop_in_events;
    report.pop_in_cell_ticks = after.pop_in_cell_ticks - before.pop_in_cell_ticks;
    report.hole_cell_ticks = after.hole_cell_ticks - before.hole_cell_ticks;
    report.deadlines_met = after.deadlines_met - before.deadlines_met;
    report.deadlines_missed = after.deadlines_missed - before.deadlines_missed;
    report.cells_activated = after.cells_activated - before.cells_activated;
    report.cells_failed = after.cells_failed - before.cells_failed;
    report.read_failures = after.read_failures - before.read_failures;
    report.origin_shifts = after.origin_shifts - before.origin_shifts;
    // Drain: with the source gone, everything must go.
    run.world
        .despawn(run.source)
        .map_err(|err| err.to_string())?;
    for _ in 0..STREAM_TICK_HZ * 10 {
        run.tick += 1;
        run.io.set_tick(run.tick);
        run.partition.update(run.tick, &mut run.world, &mut run.io);
        if run.partition.stats().cells.iter().sum::<u32>() == 0 {
            break;
        }
    }
    let drained = run.partition.stats();
    run.report.leaked_cells = drained.cells.iter().sum();
    run.report.leaked_entities = run.world.alive_count() as u32;
    run.report.timeline_hash = run.hash ^ run.seen as u64;
    Ok((run.report, run.timing))
}

fn drive(
    run: &mut Run,
    points: &[[f64; 3]],
    speed_mps: f64,
    air: bool,
    laps: u32,
    max_ticks: u32,
) -> Result<(), String> {
    if !(speed_mps.is_finite() && speed_mps > 0.0) {
        return Err("a path needs a speed above 0".to_string());
    }
    if points.len() < 2 {
        return Err("a path needs at least two points".to_string());
    }
    let dt = 1.0 / f64::from(STREAM_TICK_HZ);
    run.source().motion = if air {
        MotionModel::Air {
            max_speed_mps: speed_mps as f32,
            max_turn_rate_rad_s: 0.5,
        }
    } else {
        MotionModel::Ground {
            max_speed_mps: speed_mps as f32,
        }
    };
    let laps = laps.max(1);
    let mut lap = 0;
    // With more than one lap the route closes: after the last point comes the first.
    let mut next = 1;
    let mut pos = point(points[0]);
    while lap < laps && run.report.ticks < max_ticks {
        let start = pos;
        let mut left = speed_mps * dt;
        while left > 0.0 && lap < laps {
            let to = point(points[next]);
            let (dx, dy, dz) = (to.x - pos.x, to.y - pos.y, to.z - pos.z);
            let distance = (dx * dx + dy * dy + dz * dz).sqrt();
            if distance <= left {
                pos = to;
                left -= distance;
                let closing = next == 0 || (laps == 1 && next == points.len() - 1);
                if closing {
                    lap += 1;
                    if laps > 1 {
                        let stats = run.partition.stats();
                        run.report.lap_live_entities.push(stats.live_entities);
                        run.report.lap_resident_cells.push(stats.resident);
                    }
                }
                next = (next + 1) % points.len();
            } else {
                let k = left / distance;
                pos = DVec3::new(pos.x + dx * k, pos.y + dy * k, pos.z + dz * k);
                left = 0.0;
            }
        }
        let source = run.source();
        source.position = WorldPos(pos);
        source.velocity_m_s = Vec3::new(
            ((pos.x - start.x) / dt) as f32,
            ((pos.y - start.y) / dt) as f32,
            ((pos.z - start.z) / dt) as f32,
        );
        run.step();
    }
    let at = pos;
    run.place(at);
    Ok(())
}

/// `load_radius_m` is the leaf cells' load radius: the destination is pinned out to it, so
/// everything the source will ask for on arrival is already there.
fn teleport(
    run: &mut Run,
    world: &StreamWorld,
    load_radius_m: f64,
    (count, seed, dwell_ticks): (u32, u64, u32),
    max_ticks: u32,
) {
    let mut rng = Rng(seed);
    // Destinations stay a load radius inside the city, so every one has content around it.
    let reach = (world.half_extent_m() - load_radius_m - 256.0).max(64.0);
    let r = load_radius_m;
    for _ in 0..count {
        let to = DVec3::new(rng.signed() * reach, 0.0, rng.signed() * reach);
        let bounds = DAabb {
            min: WorldPos(DVec3::new(to.x - r, 0.0, to.z - r)),
            max: WorldPos(DVec3::new(to.x + r, 30.0, to.z + r)),
        };
        let pin = run.partition.pin_region(bounds);
        let mut waited = 0;
        while !run.partition.is_region_ready(bounds) && run.report.ticks < max_ticks {
            run.step();
            waited += 1;
        }
        if run.partition.is_region_ready(bounds) {
            run.report.max_teleport_wait_ticks = run.report.max_teleport_wait_ticks.max(waited);
        } else {
            run.report.teleports_unready += 1;
        }
        run.place(to);
        // The source holds the region from the next plan; the pin has done its job.
        run.step();
        run.partition.unpin(pin);
        for _ in 0..dwell_ticks {
            if run.report.ticks >= max_ticks {
                break;
            }
            run.step();
        }
    }
}

/// A serpentine through the city: east and west along rows `row_gap_m` apart, `margin_m` in
/// from the edge, at height `y`.
fn serpentine(world: &StreamWorld, margin_m: f64, row_gap_m: f64, y: f64) -> Vec<[f64; 3]> {
    let edge = world.half_extent_m() - margin_m;
    let mut points = Vec::new();
    let mut z = -edge;
    let mut east = true;
    while z <= edge {
        let (from, to) = if east { (-edge, edge) } else { (edge, -edge) };
        points.push([from, y, z]);
        points.push([to, y, z]);
        east = !east;
        z += row_gap_m;
    }
    points
}

/// Ten minutes at 300 km/h on the ground, back and forth across the city with a hairpin at
/// the end of every row.
pub fn drive_300() -> StreamCase {
    let world = StreamWorld::city();
    StreamCase {
        name: "drive_300".to_string(),
        route: StreamRoute::Path {
            points: serpentine(&world, 600.0, 700.0, 0.0),
            speed_mps: DRIVE_300_MPS,
            air: false,
            laps: 1,
        },
        world,
        warm_up_ticks: STREAM_TICK_HZ * 2,
        settle_ticks: STREAM_TICK_HZ * 5,
        max_ticks: STREAM_TICK_HZ * 600,
        lookahead_s: None,
    }
}

/// Five minutes at 500 km/h, 300 m up, across the city in wide rows.
pub fn fly_500() -> StreamCase {
    let world = StreamWorld::city();
    StreamCase {
        name: "fly_500".to_string(),
        route: StreamRoute::Path {
            points: serpentine(&world, 600.0, 1_400.0, 300.0),
            speed_mps: FLY_500_MPS,
            air: true,
            laps: 1,
        },
        world,
        warm_up_ticks: STREAM_TICK_HZ * 2,
        settle_ticks: STREAM_TICK_HZ * 10,
        max_ticks: STREAM_TICK_HZ * 300,
        lookahead_s: None,
    }
}

/// Twenty teleports to random points, a second's stay at each.
pub fn teleport_random() -> StreamCase {
    StreamCase {
        name: "teleport_random".to_string(),
        world: StreamWorld::city(),
        route: StreamRoute::Teleports {
            count: 20,
            seed: 0x7E1E,
            dwell_ticks: STREAM_TICK_HZ,
        },
        warm_up_ticks: STREAM_TICK_HZ * 2,
        settle_ticks: 0,
        max_ticks: STREAM_TICK_HZ * 120,
        lookahead_s: None,
    }
}

/// Four laps of a 3.2 km square circuit at 300 km/h: every lap must end with what the first
/// did.
pub fn circuit() -> StreamCase {
    let world = StreamWorld::city();
    let edge = 400.0;
    StreamCase {
        name: "circuit".to_string(),
        route: StreamRoute::Path {
            points: vec![
                [-edge, 0.0, -edge],
                [edge, 0.0, -edge],
                [edge, 0.0, edge],
                [-edge, 0.0, edge],
            ],
            speed_mps: DRIVE_300_MPS,
            air: false,
            laps: 4,
        },
        world,
        warm_up_ticks: STREAM_TICK_HZ * 2,
        settle_ticks: STREAM_TICK_HZ * 5,
        max_ticks: STREAM_TICK_HZ * 300,
        lookahead_s: None,
    }
}

/// The streaming cases world partition's spec names, by name.
pub fn cases() -> BTreeMap<&'static str, StreamCase> {
    BTreeMap::from([
        ("drive_300", drive_300()),
        ("fly_500", fly_500()),
        ("teleport_random", teleport_random()),
        ("circuit", circuit()),
    ])
}

// A state's number is part of the timeline hash; keep the hash stable if states are added.
const _: () = assert!(CellState::Active as u64 == 4);
