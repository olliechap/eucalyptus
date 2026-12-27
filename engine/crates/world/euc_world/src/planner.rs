//! Streaming sources and the planner (WPART-04): which cells are wanted, in what order, within
//! which budgets.
//!
//! Once a tick the planner looks at every [`PlannerSource`] (a player, a camera, a server-side
//! player), finds the cells of each level within that level's load radius, and tells the
//! [`CellStreamer`] which cells are wanted. New wants are issued nearest first, highest
//! priority first, and stop when the bytes in flight or the resident cell count reach their
//! budgets; the cell a source stands in is never held back. A wanted cell is kept until it is
//! outside the load radius by a margin, so a source pacing on a boundary does not thrash; when
//! the resident budget is full, the farthest cells give way to nearer ones.
//!
//! The work is proportional to the cells within the radii, never to the size of the world:
//! each level's candidates come from [`GridDesc::cell_range`] around the source, and each is
//! one binary search in the manifest (module rule 6). Levels whose radius is infinite are
//! always loaded; they are listed once, when the planner first runs.
//!
//! The planner looks ahead of a moving source (WPART-05): it samples where the source is
//! expected to be over the next few seconds ([`lookahead_samples`]), wants the cells within
//! the load radius of each sample, and gives each the tick the source gets there as its due
//! tick, which the IO service turns into a deadline. Requests are ranked by that time first.
//! A cell is wanted in full or not at all; what stands in for the rest is the HLOD runtime's
//! business ([`crate::HlodRuntime`]).

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Component, World};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_memory::PressureLevel;

use crate::hlod_runtime::has_content;
use crate::indoors::{Indoors, Need, Outside, WayOut};
use crate::portal::{Look, Reach, SearchScratch};
use crate::{
    CellId, CellState, CellStreamer, DataLayerId, GridDesc, InteriorConfig, InteriorId,
    InteriorWant, PortalGraph, SourcePriority,
};

/// How a source moves, which decides how the planner looks ahead of it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MotionModel {
    /// Stays where it is: no look-ahead.
    Static,
    /// Keeps its ground velocity and acceleration, no faster than `max_speed_mps`, for
    /// `lookahead_s`.
    Ground { max_speed_mps: f32 },
    /// Keeps its velocity and acceleration for `air_lookahead_s`, and may turn at up to
    /// `max_turn_rate_rad_s`, so the area looked at widens with time.
    Air {
        max_speed_mps: f32,
        max_turn_rate_rad_s: f32,
    },
    /// Goes exactly where [`StreamingSource::future`] says: a vehicle on a scripted path, a
    /// cinematic camera with its cuts. Whoever owns the path or the camera samples it.
    Scripted,
}

/// Marks an entity the world streams around: a player's pawn or vehicle, a camera, a
/// cinematic, a server-side player.
///
/// The component carries its own position and velocity, written each tick by whoever moves
/// the entity. World partition sits below nothing that owns transforms (physics has no crate
/// edge to it, and a camera is no physics body), so it reads the position from here.
#[derive(Clone, PartialEq, Debug)]
pub struct StreamingSource {
    pub position: WorldPos,
    pub velocity_m_s: Vec3,
    /// How the velocity is changing: a launch, braking, or the pull of a bend. Zero when
    /// the owner does not know it; look-ahead then follows the velocity in a straight line.
    pub acceleration_m_s2: Vec3,
    pub priority: SourcePriority,
    pub motion: MotionModel,
    /// Multiplies every level's load radius for this source.
    pub radius_scale: f32,
    /// Data layers this source needs loaded besides the world's active ones (a mission's).
    pub layers: Vec<DataLayerId>,
    /// For [`MotionModel::Scripted`]: where the source will be, as `(seconds from now,
    /// position)`. Only entries within the look-ahead time are read.
    pub future: Vec<(f32, WorldPos)>,
}

impl Component for StreamingSource {}

impl StreamingSource {
    /// A static source at `position` with the default radii.
    pub fn new(position: WorldPos, priority: SourcePriority) -> Self {
        Self {
            position,
            velocity_m_s: Vec3::new(0.0, 0.0, 0.0),
            acceleration_m_s2: Vec3::new(0.0, 0.0, 0.0),
            priority,
            motion: MotionModel::Static,
            radius_scale: 1.0,
            layers: Vec::new(),
            future: Vec::new(),
        }
    }

    /// What the planner reads of this source.
    pub fn planner_source(&self) -> PlannerSource {
        PlannerSource {
            position: self.position,
            velocity_m_s: self.velocity_m_s,
            acceleration_m_s2: self.acceleration_m_s2,
            priority: self.priority,
            motion: self.motion,
            radius_scale: self.radius_scale,
            future: self.future.clone(),
        }
    }
}

/// One source as the planner sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct PlannerSource {
    pub position: WorldPos,
    pub velocity_m_s: Vec3,
    pub acceleration_m_s2: Vec3,
    pub priority: SourcePriority,
    pub motion: MotionModel,
    pub radius_scale: f32,
    /// See [`StreamingSource::future`].
    pub future: Vec<(f32, WorldPos)>,
}

impl PlannerSource {
    /// A static source at `position` with the default radii.
    pub fn new(position: WorldPos, priority: SourcePriority) -> Self {
        Self {
            position,
            velocity_m_s: Vec3::new(0.0, 0.0, 0.0),
            acceleration_m_s2: Vec3::new(0.0, 0.0, 0.0),
            priority,
            motion: MotionModel::Static,
            radius_scale: 1.0,
            future: Vec::new(),
        }
    }
}

/// Most look-ahead samples of one source at one level, after the one at its position.
pub const MAX_LOOKAHEAD_SAMPLES: usize = 16;

/// One place a source is expected to be.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LookaheadSample {
    /// Seconds from now.
    pub time_s: f32,
    pub position: WorldPos,
    /// Added to the load radius here: how far a turning aircraft may have strayed.
    pub spread_m: f32,
}

/// Where `source` is expected to be over its look-ahead time, for a level whose cells are
/// `cell_size_m` across: its position now, then samples no further apart than half a cell (at
/// most [`MAX_LOOKAHEAD_SAMPLES`]). A static or stopped source gives its position alone.
pub fn lookahead_samples(
    source: &PlannerSource,
    config: &PlannerConfig,
    cell_size_m: f64,
    out: &mut Vec<LookaheadSample>,
) {
    out.clear();
    out.push(LookaheadSample {
        time_s: 0.0,
        position: source.position,
        spread_m: 0.0,
    });
    if source.motion == MotionModel::Scripted {
        let horizon =
            finite_or_zero(config.lookahead_s).max(finite_or_zero(config.air_lookahead_s));
        for &(time_s, position) in &source.future {
            // Written so a NaN time fails.
            let usable = time_s > 0.0
                && time_s <= horizon
                && position.0.x.is_finite()
                && position.0.z.is_finite();
            if usable && out.len() <= MAX_LOOKAHEAD_SAMPLES {
                out.push(LookaheadSample {
                    time_s,
                    position,
                    spread_m: 0.0,
                });
            }
        }
        return;
    }
    let Some(motion) = Extrapolation::of(source, config) else {
        return;
    };
    let horizon = motion.horizon_s;
    let travel = motion.ahead(horizon).2;
    // Written so a NaN fails.
    if !(travel >= 1.0 && horizon > 0.0) {
        return;
    }
    let count = ((travel / (cell_size_m * 0.5)).ceil() as usize).clamp(1, MAX_LOOKAHEAD_SAMPLES);
    for i in 1..=count {
        let t = horizon * i as f64 / count as f64;
        let (position, spread) = motion.at(source, t);
        out.push(LookaheadSample {
            time_s: t as f32,
            position,
            spread_m: spread as f32,
        });
    }
}

fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// The motion model of a `Ground` or `Air` source as a function of time.
#[derive(Clone, Copy, Debug)]
struct Extrapolation {
    velocity: (f64, f64),
    acceleration: (f64, f64),
    max_speed: f64,
    turn_rate: f64,
    horizon_s: f64,
}

impl Extrapolation {
    /// `None` for a source that is not extrapolated: a static or a scripted one.
    fn of(source: &PlannerSource, config: &PlannerConfig) -> Option<Self> {
        let (max_speed, turn_rate, horizon) = match source.motion {
            MotionModel::Static | MotionModel::Scripted => return None,
            MotionModel::Ground { max_speed_mps } => (max_speed_mps, 0.0, config.lookahead_s),
            MotionModel::Air {
                max_speed_mps,
                max_turn_rate_rad_s,
            } => (max_speed_mps, max_turn_rate_rad_s, config.air_lookahead_s),
        };
        let ground = |v: Vec3| {
            let (x, z) = (f64::from(v.x), f64::from(v.z));
            if x.is_finite() && z.is_finite() {
                (x, z)
            } else {
                (0.0, 0.0)
            }
        };
        Some(Self {
            velocity: ground(source.velocity_m_s),
            acceleration: ground(source.acceleration_m_s2),
            max_speed: f64::from(finite_or_zero(max_speed)),
            turn_rate: f64::from(finite_or_zero(turn_rate)),
            horizon_s: f64::from(finite_or_zero(horizon)),
        })
    }

    /// How far the source has gone on each axis after `t` seconds at constant acceleration, no
    /// further than its top speed could take it, and how far that is.
    fn ahead(&self, t: f64) -> (f64, f64, f64) {
        let ((vx, vz), (ax, az)) = (self.velocity, self.acceleration);
        let (mut dx, mut dz) = (vx * t + 0.5 * ax * t * t, vz * t + 0.5 * az * t * t);
        let mut distance = (dx * dx + dz * dz).sqrt();
        let limit = self.max_speed * t;
        if distance > limit {
            dx *= limit / distance;
            dz *= limit / distance;
            distance = limit;
        }
        (dx, dz, distance)
    }

    /// Where `source` is after `t` seconds, and how far it may have strayed from there.
    fn at(&self, source: &PlannerSource, t: f64) -> (WorldPos, f64) {
        let (dx, dz, along) = self.ahead(t);
        // A turn of up to `turn_rate × t` moves the far end of the path sideways. The server
        // plans too, so the sine goes through `det::sin`: strict mode gives the same bits on
        // every platform.
        let turn = (self.turn_rate * t).min(std::f64::consts::FRAC_PI_2) as f32;
        let spread = along * f64::from(euc_math::det::sin(turn)) * 0.5;
        let position = WorldPos(DVec3::new(
            source.position.0.x + dx,
            source.position.0.y,
            source.position.0.z + dz,
        ));
        (position, spread)
    }
}

/// How soon a source may be going another way than its motion says, in seconds.
const TURN_S: f64 = 1.0;

/// How far `source` may be from where it is, whichever way it turns, before its motion shows
/// it: what it goes in [`TURN_S`] at its speed now, or in its look-ahead if that is shorter. 0
/// for a source that is not extrapolated (WPART-49).
pub(crate) fn turn_margin_m(source: &PlannerSource, config: &PlannerConfig) -> f64 {
    Extrapolation::of(source, config).map_or(0.0, |motion| {
        let (vx, vz) = motion.velocity;
        let speed = (vx * vx + vz * vz).sqrt().min(motion.max_speed);
        speed * motion.horizon_s.min(TURN_S)
    })
}

/// The furthest from where it is, in metres, that `source` is predicted to be at any of its
/// look-ahead samples, with their spread. `samples` is scratch.
fn furthest_ahead(
    source: &PlannerSource,
    config: &PlannerConfig,
    cell_size_m: f64,
    samples: &mut Vec<LookaheadSample>,
) -> f64 {
    lookahead_samples(source, config, cell_size_m, samples);
    let from = source.position.0;
    samples.iter().fold(0.0, |far, sample| {
        let (dx, dz) = (sample.position.0.x - from.x, sample.position.0.z - from.z);
        far.max((dx * dx + dz * dz).sqrt() + f64::from(sample.spread_m))
    })
}

/// Added to the box a radius is searched in, so that a cell whose loose bounds touch the radius
/// exactly is found on every side: a cell owns its lower edges and not its upper ones, so the
/// box alone would find it on one side only (WPART-48).
pub(crate) const EDGE_PAD_M: f64 = 1.0e-3;

/// How closely the time a source reaches a cell is found, in halvings of the time between two
/// look-ahead samples: 4 s down to under a millisecond.
const REACH_STEPS: u32 = 12;

/// Seconds from now to when a source is predicted to come within `radius_m`, and its spread, of
/// `bounds`, for bounds out of reach at the sample `before` and in reach at the sample `after`:
/// never later than the prediction. Between the samples a `Ground` or `Air` source follows its
/// motion model; a scripted one goes in a straight line.
fn time_to_reach(
    source: &PlannerSource,
    motion: Option<&Extrapolation>,
    before: LookaheadSample,
    after: LookaheadSample,
    bounds: DAabb,
    radius_m: f64,
) -> f64 {
    let (start, end) = (f64::from(before.time_s), f64::from(after.time_s));
    let in_reach = |share: f64| {
        let (position, spread) = match motion {
            Some(motion) => motion.at(source, start + (end - start) * share),
            None => {
                let (a, b) = (before.position.0, after.position.0);
                let position =
                    DVec3::new(a.x + (b.x - a.x) * share, b.y, a.z + (b.z - a.z) * share);
                (WorldPos(position), 0.0)
            }
        };
        ground_distance(position, bounds) <= radius_m + spread
    };
    let (mut out, mut inside) = (0.0, 1.0);
    for _ in 0..REACH_STEPS {
        let middle = (out + inside) * 0.5;
        if in_reach(middle) {
            inside = middle;
        } else {
            out = middle;
        }
    }
    start + (end - start) * out
}

/// Ticks until `source`, at its look-ahead `samples`, is first predicted within `radius_m` and its
/// spread of `bounds`; none when no sample after the first reaches it. Never later than the
/// prediction. What a proxy read ahead is due by (WPART-50).
pub(crate) fn ticks_to_come_within(
    source: &PlannerSource,
    config: &PlannerConfig,
    samples: &[LookaheadSample],
    bounds: DAabb,
    radius_m: f64,
) -> Option<u32> {
    let pair = samples.windows(2).find(|pair| {
        let reach = radius_m + f64::from(pair[1].spread_m);
        ground_distance(pair[1].position, bounds) <= reach
    })?;
    let motion = Extrapolation::of(source, config);
    let seconds = time_to_reach(source, motion.as_ref(), pair[0], pair[1], bounds, radius_m);
    Some((seconds * f64::from(config.tick_hz.max(1))).floor() as u32)
}

/// Ticks until `source` could be `distance_m` from where it is, at its speed now and whichever
/// way it turns; none when that is further than [`turn_margin_m`] (WPART-50).
pub(crate) fn ticks_to_turn_to(
    source: &PlannerSource,
    config: &PlannerConfig,
    distance_m: f64,
) -> Option<u32> {
    let motion = Extrapolation::of(source, config)?;
    let (vx, vz) = motion.velocity;
    let speed = (vx * vx + vz * vz).sqrt().min(motion.max_speed);
    // Written so a NaN fails.
    let within = speed > 0.0 && distance_m <= turn_margin_m(source, config);
    within.then(|| (distance_m / speed * f64::from(config.tick_hz.max(1))).floor() as u32)
}

/// Collects every [`StreamingSource`] in `world` into `out` (cleared first). The planner's
/// result does not depend on the order.
pub fn gather_sources(world: &mut World, out: &mut Vec<PlannerSource>) {
    out.clear();
    let mut query = world.query::<&StreamingSource>();
    out.extend(query.iter(world).map(StreamingSource::planner_source));
}

/// The planner's radii and budgets.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlannerConfig {
    /// Load radius of each level, in metres, from a source to a cell's loose bounds on the
    /// ground plane. `f32::INFINITY` keeps the whole level loaded.
    pub load_radius_m: [f32; 16],
    /// A wanted cell is kept until it is beyond its load radius times `1 + keep_margin`.
    pub keep_margin: f32,
    /// Most cells wanted at once (`world.max_resident_cells`). The cells under a source are
    /// wanted even past it.
    pub max_resident_cells: u32,
    /// New cells are not asked for while this many stored bytes are in flight
    /// (`world.stream_inflight_mb`).
    pub stream_inflight_bytes: u64,
    /// How far ahead of a moving source the planner looks, in seconds (`world.lookahead_s`).
    /// 0 turns look-ahead off.
    pub lookahead_s: f32,
    /// The same for [`MotionModel::Air`] (`world.lookahead_air_s`).
    pub air_lookahead_s: f32,
    /// Ticks per second, to turn a time-to-need into a due tick.
    pub tick_hz: u32,
}

impl Default for PlannerConfig {
    /// The defaults of `world.load_radius_l0_m` to `l3_m`: 384 m, 768 m, 1.5 km and 3 km, and L4 and above
    /// always loaded; a quarter of the radius as keep margin; 6,000 cells; 512 MiB in flight;
    /// 4 s of look-ahead, 8 s in the air, at 60 ticks a second.
    fn default() -> Self {
        let mut load_radius_m = [f32::INFINITY; 16];
        load_radius_m[..4].copy_from_slice(&[384.0, 768.0, 1_500.0, 3_000.0]);
        Self {
            load_radius_m,
            keep_margin: 0.25,
            max_resident_cells: 6_000,
            stream_inflight_bytes: 512 * 1024 * 1024,
            lookahead_s: 4.0,
            air_lookahead_s: 8.0,
            tick_hz: 60,
        }
    }
}

/// What one [`StreamingPlanner::plan`] call did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PlanStats {
    /// Grid cells looked up in the manifest this tick.
    pub examined: u32,
    /// Cells inside a load radius (or always loaded) that have content.
    pub desired: u32,
    /// Cells newly wanted this tick.
    pub requested: u32,
    /// Cells within a load radius held back by a budget; they are tried again next tick.
    pub deferred: u32,
    /// Cells no longer wanted this tick.
    pub released: u32,
    /// Cells wanted after this tick.
    pub wanted: u32,
    /// Wanted cells released this tick only because of memory pressure: at Hard and above
    /// they were kept by the keep margin alone (WPART-30).
    pub shed: u32,
    /// Cells a look-ahead sample would have asked for this tick, held back because prefetch
    /// halts at Hard and above (WPART-30).
    pub prefetch_held: u32,
    /// Cells within a load radius left to their proxies, because every source in range of them
    /// is in an interior and sees them through no portal (WPART-40).
    pub out_of_sight: u32,
    /// Cells let go this tick, before they were active, after the tick a source was predicted
    /// to need them had passed: missed deadlines (WPART-49).
    pub let_go_late: u32,
}

/// What one [`StreamingPlanner::plan_interiors`] call did (WPART-15).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct InteriorPlanStats {
    /// Portals the searches looked at: the cost, which follows the portals near the sources.
    pub portals_examined: u32,
    /// Interiors some source reached within the keep radius.
    pub reached: u32,
    /// Interiors newly wanted, or wanted differently, this tick.
    pub requested: u32,
    /// Interiors no longer wanted this tick.
    pub released: u32,
    /// Interiors held back because the bytes in flight are at budget.
    pub deferred: u32,
    /// Interiors wanted loaded and wanted active after this tick.
    pub wanted_loaded: u32,
    pub wanted_active: u32,
    /// Interiors let go this tick, before they were staged, after the tick a source was
    /// predicted to need them had passed: missed deadlines (WPART-49).
    pub let_go_late: u32,
}

/// What the sources make of one interior this tick.
#[derive(Clone, Copy, Debug)]
struct InteriorSeen {
    distance: f64,
    /// Wanted active now: a source inside, within the activate radius (along open portals, and
    /// the view margin), or in sight through open portals within the stream radius.
    active: bool,
    /// Kept active, if it already is: the activate radius within the keep margin, or an open
    /// path within the stream radius's, in sight or not.
    keep_active: bool,
    /// Within the stream radius.
    load: bool,
    /// The soonest tick a source reaches the activate radius, while within the stream radius.
    due: Option<u64>,
    /// The same whatever the distance; none for an interior only a pin reaches.
    reached: Option<u64>,
    pinned: bool,
}

/// How good a reason there is to load a cell: lower sorts first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Score {
    /// 0 when a source is inside the cell's loose bounds, else 1.
    not_under_source: u8,
    /// Ticks until a source is expected within the cell's load radius; 0 when one is now.
    due_in_ticks: u32,
    priority: u8,
    /// Distance from the nearest source, in millimetres.
    distance_mm: u64,
}

/// What a plan knows of one cell within a keep radius.
#[derive(Clone, Copy, Debug)]
struct Near {
    /// The best of every reason to load it.
    score: Score,
    /// It is within a load radius, and not only a keep radius.
    load: bool,
    /// Ticks until a source is predicted to bring it inside its load radius, 0 when it is
    /// inside now; none when no source is on its way, or its deadline is judged already
    /// (WPART-48).
    needed_in: Option<u32>,
    /// A source has it within a load radius where it is now, and needs it there.
    in_range: bool,
}

/// Whether a want let go at `tick`, not judged yet and needed by `needed`, is a miss: only once
/// that tick has passed. One let go before it, or on it, might still have been met, so it is
/// not judged (WPART-49).
fn let_go_late(needed: Option<u64>, tick: u64) -> bool {
    needed.is_some_and(|needed| tick > needed)
}

/// The earlier of two ticks, either of which may be missing.
fn soonest<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn priority_rank(priority: SourcePriority) -> u8 {
    match priority {
        SourcePriority::Player | SourcePriority::Server => 0,
        SourcePriority::Cinematic => 1,
        SourcePriority::Camera => 2,
        SourcePriority::Editor => 3,
    }
}

/// Distance on the ground plane from `pos` to `bounds`; 0 inside.
pub(crate) fn ground_distance(pos: WorldPos, bounds: DAabb) -> f64 {
    let dx = (bounds.min.0.x - pos.0.x)
        .max(pos.0.x - bounds.max.0.x)
        .max(0.0);
    let dz = (bounds.min.0.z - pos.0.z)
        .max(pos.0.z - bounds.max.0.z)
        .max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// A region pinned with [`StreamingPlanner::pin`]: its cells stay wanted until it is unpinned.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RegionPin(pub u32);

/// Decides each tick which cells a [`CellStreamer`] should hold.
#[derive(Clone, Debug)]
pub struct StreamingPlanner {
    config: PlannerConfig,
    /// The cells this planner has asked for and not released, with the due tick it gave.
    wanted: BTreeMap<CellId, Option<u64>>,
    /// Cells of always-loaded levels, listed on the first plan.
    always: Option<Vec<CellId>>,
    /// Scratch, reused between ticks: every cell within a keep radius this tick, with its best
    /// score and whether it is also within a load radius.
    near: BTreeMap<CellId, Near>,
    /// The cell wants not judged yet, each with the earliest tick a source was predicted to
    /// bring the cell inside its load radius (WPART-48).
    needed: BTreeMap<CellId, u64>,
    queue: Vec<(Score, CellId)>,
    target: BTreeSet<CellId>,
    samples: Vec<LookaheadSample>,
    /// Regions wanted whatever the sources do: a teleport's landing, a cutscene's set, an
    /// editor's or a tool's forced load.
    pins: BTreeMap<RegionPin, DAabb>,
    next_pin: u32,
    /// The memory pressure the next plans answer (WPART-30).
    pressure: PressureLevel,
    /// Scratch: cells a look-ahead sample reached and pressure held back this tick.
    held: BTreeSet<CellId>,
    /// The interiors this planner wants, with the due tick it gave (WPART-15).
    interior_wanted: BTreeMap<InteriorId, (InteriorWant, Option<u64>)>,
    /// The wants not judged yet, each with the earliest tick a source was predicted to reach
    /// the activate radius (WPART-47).
    interior_needed: BTreeMap<InteriorId, u64>,
    /// The hosts of those interiors: wanted past every budget, as the cell under a source is.
    /// Each with the soonest tick a source reaches the activate radius of one of its interiors;
    /// none when only pins want them.
    forced_hosts: BTreeMap<CellId, Option<u64>>,
    /// The world has proxies round the sources, so an indoor one may leave cells to them.
    proxies: bool,
    /// By source, as of the last interior plan: what one that stands in an interior needs of the
    /// exterior (WPART-40). Empty when none does.
    indoors: Vec<Option<Indoors>>,
    /// Cells within a load radius of a source that every such source leaves to their proxies,
    /// as of the last plan.
    out_of_sight: BTreeSet<CellId>,
    /// Interiors a source sees (an open path within the activate radius) or stands in, and
    /// those a source stands in, as of the last interior plan.
    interiors_seen: BTreeSet<InteriorId>,
    interiors_occupied: BTreeSet<InteriorId>,
    seen: BTreeMap<InteriorId, InteriorSeen>,
    reaches: Vec<Reach>,
    /// The same for a fast indoor source's search for its way out. Scratch.
    far_reaches: Vec<Reach>,
    search: SearchScratch,
    overlapping: Vec<InteriorId>,
}

impl StreamingPlanner {
    pub fn new(config: PlannerConfig) -> Self {
        Self {
            config,
            wanted: BTreeMap::new(),
            always: None,
            samples: Vec::new(),
            near: BTreeMap::new(),
            needed: BTreeMap::new(),
            queue: Vec::new(),
            target: BTreeSet::new(),
            pins: BTreeMap::new(),
            next_pin: 0,
            pressure: PressureLevel::Ok,
            held: BTreeSet::new(),
            interior_wanted: BTreeMap::new(),
            interior_needed: BTreeMap::new(),
            forced_hosts: BTreeMap::new(),
            proxies: false,
            indoors: Vec::new(),
            out_of_sight: BTreeSet::new(),
            interiors_seen: BTreeSet::new(),
            interiors_occupied: BTreeSet::new(),
            seen: BTreeMap::new(),
            reaches: Vec::new(),
            far_reaches: Vec::new(),
            search: SearchScratch::default(),
            overlapping: Vec::new(),
        }
    }

    /// The interiors this planner wants, ascending by id, with what it wants of each.
    pub fn wanted_interiors(
        &self,
    ) -> impl ExactSizeIterator<Item = (InteriorId, InteriorWant)> + '_ {
        self.interior_wanted
            .iter()
            .map(|(id, (want, _))| (*id, *want))
    }

    /// The tick `interior`'s reads are due by, if the planner gave one: what orders the reads
    /// and the activation. Its deadline is judged by `judge_interior` instead.
    pub fn interior_due_tick(&self, interior: InteriorId) -> Option<u64> {
        self.interior_wanted
            .get(&interior)
            .and_then(|(_, due)| *due)
    }

    /// Judges the want of `cell`, active at `tick`: whether that was no later than the earliest
    /// tick a source was predicted to bring the cell inside its load radius since the want was
    /// made, at once for a cell already inside. A host wanted for an interior is needed when a
    /// source reaches the interior's activate radius. Each want is judged once: `None` for one
    /// judged already, for a cell that no source asked for (pinned, or always loaded), that has
    /// no content of its own or that was still active when it was wanted again, and for a cell
    /// not wanted (WPART-48).
    pub(crate) fn judge_cell(&mut self, cell: CellId, tick: u64) -> Option<bool> {
        self.needed.remove(&cell).map(|needed| tick <= needed)
    }

    /// Whether there are proxies to leave cells to. Without them an indoor source needs of the
    /// exterior what one outside does, and what it sees of it is not worked out.
    pub(crate) fn set_proxies(&mut self, proxies: bool) {
        self.proxies = proxies;
    }

    /// The tick `cell` is needed by, for a want not judged yet ([`Self::judge_cell`]).
    pub(crate) fn needed_tick(&self, cell: CellId) -> Option<u64> {
        self.needed.get(&cell).copied()
    }

    /// Whether every source in range of `cell` leaves it to its proxy, as of the last plan: they
    /// stand in interiors and see it through no portal (WPART-40).
    pub fn is_out_of_sight(&self, cell: CellId) -> bool {
        self.out_of_sight.contains(&cell)
    }

    /// Judges the want of `interior`, staged (`Loaded`) at `tick`: whether that was no later
    /// than the earliest tick a source was predicted to reach the activate radius since the
    /// want was made. Each want is judged once: `None` for one judged already, for one only a
    /// pinned region made, and for an interior not wanted (WPART-47).
    pub(crate) fn judge_interior(&mut self, interior: InteriorId, tick: u64) -> Option<bool> {
        self.interior_needed
            .remove(&interior)
            .map(|needed| tick <= needed)
    }

    /// Interiors that, as of the last interior plan, a source sees through open portals within
    /// the activate radius or stands in: the ones that pop in if they are not active.
    pub fn interiors_seen(&self) -> impl ExactSizeIterator<Item = InteriorId> + '_ {
        self.interiors_seen.iter().copied()
    }

    /// Interiors a source stands in, as of the last interior plan.
    pub fn interiors_occupied(&self) -> impl ExactSizeIterator<Item = InteriorId> + '_ {
        self.interiors_occupied.iter().copied()
    }

    /// One interior planning pass at `tick` (WPART-15), applied to `streamer` with
    /// `set_interior_wanted`. Call it before [`Self::plan`], which then wants every wanted
    /// interior's host past every budget.
    ///
    /// Per source, a shortest-path search over the portals of `graph` (see
    /// [`crate::PortalGraph`]): an interior reached within the stream radius is wanted
    /// loaded; it is wanted active within the activate radius, when a source sees into it through
    /// open portals (WPART-40), or when the source is inside it; one that is active stays so
    /// while every portal on a path to it is open. Wants are kept until 1.25 times the radius
    /// (the keep margin). A loaded want is due when the source, at its speed (at least 1 m/s),
    /// reaches the activate radius; an active one now. A pinned region's interiors are wanted
    /// active. New wants wait while the bytes in flight are at budget, except the interior a
    /// source stands in.
    pub fn plan_interiors<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        graph: &PortalGraph,
        config: &InteriorConfig,
        streamer: &mut CellStreamer<B>,
    ) -> InteriorPlanStats {
        let mut stats = InteriorPlanStats::default();
        self.seen.clear();
        self.interiors_seen.clear();
        self.interiors_occupied.clear();
        self.indoors.clear();
        if graph.interior_count() == 0 {
            self.forced_hosts.clear();
            return stats;
        }
        let margin = 1.0 + f64::from(self.config.keep_margin.max(0.0));
        let (act, st) = (
            config.activate_radius_m.max(0.0),
            config.stream_radius_m.max(0.0),
        );
        let limit = st * margin;
        let tick_hz = f64::from(self.config.tick_hz.max(1));
        let mut reaches = std::mem::take(&mut self.reaches);
        let mut far_reaches = std::mem::take(&mut self.far_reaches);
        let margin_m = config.view_margin_m.max(0.0);
        for (index, source) in sources.iter().enumerate() {
            let found = graph.search(source.position, limit, &mut self.search, &mut reaches);
            stats.portals_examined += found.examined;
            let v = source.velocity_m_s;
            let (vx, vy, vz) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
            let speed = (vx * vx + vy * vy + vz * vz).sqrt();
            let speed = if speed.is_finite() {
                speed.max(1.0)
            } else {
                1.0
            };
            let ticks_to = |metres: f64| (metres.max(0.0) / speed * tick_hz).floor() as u32;
            if found.indoors && self.proxies {
                // A way out the source could be at within its look-ahead is as near as one within
                // the stream radius: at 300 km/h that radius is half a second.
                let cell_m = streamer.manifest().grid().cell_size_m(0);
                let ahead = furthest_ahead(source, &self.config, cell_m, &mut self.samples);
                let near = st.max(ahead);
                let way_out = if near > st {
                    let pos = source.position;
                    let far = graph.search(pos, near * margin, &mut self.search, &mut far_reaches);
                    stats.portals_examined += far.examined;
                    far.way_out
                } else {
                    found.way_out
                };
                let mut look = |margin_m: f64| {
                    let sight = graph.look(source.position, margin_m, Look::Out);
                    stats.portals_examined += sight.examined;
                    sight.outside
                };
                let indoors = Indoors {
                    reach: match way_out {
                        Some(d) if d <= near => WayOut::Near,
                        Some(_) => WayOut::Margin,
                        None => WayOut::Far,
                    },
                    out_in: way_out.map(ticks_to),
                    sight_in: ticks_to(margin_m),
                    plain: look(0.0),
                    wide: look(margin_m),
                    keep: look(margin_m * 2.0),
                };
                self.indoors.resize(index, None);
                self.indoors.push(Some(indoors));
            }
            // Along open doors an interior is live a view margin before the activate radius, so
            // that one round a corner is there when the source is at it. Past that, sight decides.
            let soon = (act + margin_m).min(st);
            let sight = reaches
                .iter()
                .any(|reach| reach.open && reach.distance > soon && reach.distance <= st)
                .then(|| graph.look(source.position, margin_m, Look::Open { limit_m: st }));
            if let Some(sight) = &sight {
                stats.portals_examined += sight.examined;
            }
            let sees = |interior: InteriorId| {
                sight
                    .as_ref()
                    .is_some_and(|sight| sight.whole || sight.interiors.contains(&interior))
            };
            for reach in &reaches {
                let d = reach.distance;
                let load = d <= st;
                let ticks = ((d - act).max(0.0) / speed * tick_hz).floor();
                let reached = tick.saturating_add(ticks as u64);
                let seen = InteriorSeen {
                    distance: d,
                    active: reach.inside
                        || d <= act
                        || (reach.open && (d <= soon || (d <= st && sees(reach.interior)))),
                    keep_active: d <= act * margin || (reach.open && d <= limit),
                    load,
                    due: load.then_some(reached),
                    reached: Some(reached),
                    pinned: false,
                };
                if reach.inside || (reach.open && d <= act) {
                    self.interiors_seen.insert(reach.interior);
                }
                if reach.inside {
                    self.interiors_occupied.insert(reach.interior);
                }
                self.seen
                    .entry(reach.interior)
                    .and_modify(|old| {
                        old.distance = old.distance.min(d);
                        old.active |= seen.active;
                        old.keep_active |= seen.keep_active;
                        old.load |= seen.load;
                        old.due = soonest(old.due, seen.due);
                        old.reached = soonest(old.reached, seen.reached);
                    })
                    .or_insert(seen);
            }
        }
        self.reaches = reaches;
        self.far_reaches = far_reaches;
        // Pinned regions bring their interiors (a teleport into a building).
        let mut overlapping = std::mem::take(&mut self.overlapping);
        for bounds in self.pins.values() {
            graph.interiors_overlapping(*bounds, &mut overlapping);
            for &id in &overlapping {
                let entry = self.seen.entry(id).or_insert(InteriorSeen {
                    distance: 0.0,
                    active: true,
                    keep_active: true,
                    load: true,
                    due: None,
                    reached: None,
                    pinned: true,
                });
                entry.pinned = true;
            }
        }
        self.overlapping = overlapping;
        stats.reached = self.seen.len() as u32;

        // This tick's wants.
        let old = std::mem::take(&mut self.interior_wanted);
        let mut in_flight = streamer.in_flight_bytes();
        for (&id, seen) in &self.seen {
            let before = old.get(&id).copied();
            let was = before.map(|(want, _)| want);
            let active = seen.active
                || seen.pinned
                || (was == Some(InteriorWant::Active) && seen.keep_active);
            let loaded = seen.load || (was.is_some() && seen.distance <= limit);
            let (want, due) = if active {
                let due = match before {
                    Some((InteriorWant::Active, due)) => due,
                    _ if seen.pinned => None,
                    _ => Some(tick),
                };
                (InteriorWant::Active, due)
            } else if loaded {
                (
                    InteriorWant::Loaded,
                    seen.due.or(before.and_then(|(_, d)| d)),
                )
            } else {
                continue;
            };
            if before.is_none() {
                let urgent = self.interiors_occupied.contains(&id) || seen.pinned;
                if !urgent && in_flight >= self.config.stream_inflight_bytes {
                    stats.deferred += 1;
                    continue;
                }
                in_flight = in_flight.saturating_add(graph.bytes(id));
            }
            // What its deadline is judged against (WPART-47). A live interior that is only
            // wanted staged again is read again, so that is a want of its own.
            let made = match before {
                None => !seen.pinned,
                Some((was, _)) => {
                    was == InteriorWant::Active
                        && want == InteriorWant::Loaded
                        && matches!(
                            streamer.interior_state(id),
                            CellState::Activating | CellState::Active
                        )
                }
            };
            if let Some(reached) = seen.reached {
                if made {
                    self.interior_needed.insert(id, reached);
                } else if let Some(needed) = self.interior_needed.get_mut(&id) {
                    *needed = reached.min(*needed);
                }
            }
            if before != Some((want, due)) {
                streamer.set_interior_wanted(id, Some(want), due);
                stats.requested += 1;
            }
            self.interior_wanted.insert(id, (want, due));
        }
        for id in old.keys() {
            if !self.interior_wanted.contains_key(id) {
                streamer.set_interior_wanted(*id, None, None);
                let needed = self.interior_needed.remove(id);
                stats.let_go_late += u32::from(let_go_late(needed, tick));
                stats.released += 1;
            }
        }
        self.forced_hosts.clear();
        for (&id, (want, _)) in &self.interior_wanted {
            match want {
                InteriorWant::Loaded => stats.wanted_loaded += 1,
                InteriorWant::Active => stats.wanted_active += 1,
            }
            if let Some(host) = graph.host(id) {
                let reached = self.seen.get(&id).and_then(|seen| seen.reached);
                let needed = self.forced_hosts.entry(host).or_insert(reached);
                *needed = soonest(*needed, reached);
            }
        }
        stats
    }

    /// Pins `bounds`: from the next plan, every cell whose content can reach into it is wanted
    /// at every level with a finite load radius, as if a source stood there, until
    /// [`Self::unpin`]. Pinned cells count against the resident budget like any other, and
    /// have no due tick. Poll `WorldPartition::is_region_ready` to know when they are in.
    pub fn pin(&mut self, bounds: DAabb) -> RegionPin {
        let pin = RegionPin(self.next_pin);
        self.next_pin = self.next_pin.wrapping_add(1);
        self.pins.insert(pin, bounds);
        pin
    }

    /// Lets a pinned region go; its cells unload unless a source keeps them. False when
    /// there is no such pin.
    pub fn unpin(&mut self, pin: RegionPin) -> bool {
        self.pins.remove(&pin).is_some()
    }

    /// The pinned regions, by pin.
    pub fn pins(&self) -> impl ExactSizeIterator<Item = (RegionPin, DAabb)> + '_ {
        self.pins.iter().map(|(pin, bounds)| (*pin, *bounds))
    }

    /// The pinned regions, for the HLOD runtime to read their proxies.
    pub(crate) fn pinned(&self) -> &BTreeMap<RegionPin, DAabb> {
        &self.pins
    }

    pub fn config(&self) -> &PlannerConfig {
        &self.config
    }

    /// The memory pressure the next plans answer (WPART-30). Below Hard nothing changes. At
    /// Hard and above a wanted cell is kept only while it is within a load radius of where a
    /// source is now, a pinned region's or an always-loaded level's (the keep margin is 0),
    /// and a look-ahead sample asks for no cell that is not wanted already: prefetch halts,
    /// and what was asked for before stays, since a source is on its way to it. A cell a
    /// source is in range of, or that is pinned, is wanted at every level.
    pub fn set_pressure(&mut self, level: PressureLevel) {
        self.pressure = level;
    }

    /// The level [`Self::set_pressure`] last set; `Ok` until then.
    pub fn pressure(&self) -> PressureLevel {
        self.pressure
    }

    /// The tick `cell`'s reads are due by, if the planner gave one: what orders the reads and
    /// the activation. It is the look-ahead sample before the cell is in reach, so it is early,
    /// and at once for a slow source; the deadline is judged by `judge_cell` instead.
    /// `None` for a cell it does not want or wants without a time (kept by the margin, or
    /// always loaded).
    pub fn due_tick(&self, cell: CellId) -> Option<u64> {
        self.wanted.get(&cell).copied().flatten()
    }

    /// The cells the planner currently asks for, ascending.
    pub fn wanted(&self) -> impl ExactSizeIterator<Item = CellId> + '_ {
        self.wanted.keys().copied()
    }

    /// One planning pass at `tick` for `sources`, applied to `streamer` with `set_wanted`.
    /// Call it before the streamer's `update` for the tick.
    pub fn plan<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        streamer: &mut CellStreamer<B>,
    ) -> PlanStats {
        self.plan_over_proxies(tick, sources, &|_| false, streamer)
    }

    /// [`Self::plan`] for a caller that knows which HLOD proxies are resident: a source that
    /// stands in an interior, as of the last [`Self::plan_interiors`] for the same sources,
    /// leaves the exterior cells it cannot see through a portal to a resident proxy above them
    /// (WPART-40). Without proxies nothing is left out, which is what `plan` does.
    pub(crate) fn plan_over_proxies<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        resident: &dyn Fn(CellId) -> bool,
        streamer: &mut CellStreamer<B>,
    ) -> PlanStats {
        let mut stats = PlanStats::default();
        // They are for this tick's sources alone.
        let indoors = std::mem::take(&mut self.indoors);
        self.out_of_sight.clear();
        let grid = *streamer.manifest().grid();
        self.near.clear();
        self.held.clear();
        let shed = self.pressure >= PressureLevel::Hard;

        // Always-loaded levels: every cell of the level, found once. They stand in for
        // everything below them, so they rank ahead of all but the cells under a source.
        if self.always.is_none() {
            let manifest = streamer.manifest();
            let mut always = Vec::new();
            for level in 0..grid.levels {
                if self.config.load_radius_m[usize::from(level)] == f32::INFINITY {
                    always.extend(
                        manifest
                            .level_range(level)
                            .filter_map(|i| manifest.cell(i))
                            .map(|record| record.id),
                    );
                }
            }
            self.always = Some(always);
        }
        let standing = Score {
            not_under_source: 1,
            due_in_ticks: 0,
            priority: 0,
            distance_mm: 0,
        };
        for &cell in self.always.iter().flatten() {
            self.near.insert(
                cell,
                Near {
                    score: standing,
                    load: true,
                    needed_in: None,
                    in_range: false,
                },
            );
        }
        // WPART-15: the host of a wanted interior is wanted past every budget.
        let hosting = Score {
            not_under_source: 0,
            due_in_ticks: 0,
            priority: 0,
            distance_mm: 0,
        };
        for (&cell, needed) in &self.forced_hosts {
            if streamer.manifest().find(cell).is_some() {
                let near = Near {
                    score: hosting,
                    load: true,
                    // WPART-48: a host is needed when its interior is.
                    needed_in: needed
                        .map(|at| u32::try_from(at.saturating_sub(tick)).unwrap_or(u32::MAX)),
                    in_range: false,
                };
                self.near.insert(cell, near);
            }
        }

        let mut samples = std::mem::take(&mut self.samples);
        let tick_hz = f64::from(self.config.tick_hz.max(1));
        // The middles of the wanted interiors' hosts, for the indoor sources.
        let hosts: Vec<WorldPos> = if indoors.is_empty() {
            Vec::new()
        } else {
            let middle = |cell: &CellId| cell.bounds(&grid).center();
            self.forced_hosts.keys().map(middle).collect()
        };
        let hosted = |bounds: DAabb| hosts.iter().any(|host| bounds.contains_point(*host));
        for (index, source) in sources.iter().enumerate() {
            if !(source.position.0.x.is_finite() && source.position.0.z.is_finite()) {
                continue;
            }
            let scale = if source.radius_scale.is_finite() {
                f64::from(source.radius_scale.max(0.0))
            } else {
                1.0
            };
            let priority = priority_rank(source.priority);
            for level in 0..grid.levels {
                let radius = self.config.load_radius_m[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 {
                    continue;
                }
                let load_r = f64::from(radius) * scale;
                let keep_r = load_r * (1.0 + f64::from(self.config.keep_margin.max(0.0)));
                lookahead_samples(source, &self.config, grid.cell_size_m(level), &mut samples);
                let approach = Approach {
                    source,
                    motion: Extrapolation::of(source, &self.config),
                    radius_m: load_r,
                    tick_hz,
                    indoors: indoors.get(index).and_then(Option::as_ref),
                    outside: Outside {
                        grid: &grid,
                        source: source.position,
                        hosts: &hosted,
                        resident,
                    },
                };
                for (i, sample) in samples.iter().enumerate() {
                    // Where the source is now, cells are kept out to the margin. Where it is
                    // expected, they are wanted within the load radius, widened by how far
                    // the source may have strayed, and due when it gets there.
                    let spread = f64::from(sample.spread_m);
                    let (load, keep) = if i == 0 {
                        (load_r, keep_r)
                    } else {
                        (load_r + spread, load_r + spread)
                    };
                    // A cell first in reach at this sample came into reach some time after
                    // the sample before, so that earlier time is when it is due: never late.
                    let before = i.checked_sub(1).map(|at| samples[at]);
                    let since = before.map_or(0.0, |sample| sample.time_s);
                    let due_in = (f64::from(since) * tick_hz).floor() as u32;
                    let visit = Visit {
                        at: *sample,
                        before,
                        level,
                        load_r: load,
                        keep_r: keep,
                        due_in_ticks: due_in,
                        priority,
                    };
                    self.visit(&grid, streamer, &approach, visit, &mut stats);
                }
            }
        }
        self.samples = samples;
        // What one source leaves to its proxy another in range may need.
        let near = &self.near;
        self.out_of_sight
            .retain(|cell| !near.get(cell).is_some_and(|near| near.in_range));
        stats.out_of_sight = self.out_of_sight.len() as u32;

        // Pinned regions: the cells whose loose bounds reach into one, ranked with the
        // always-loaded cells.
        for bounds in self.pins.values() {
            let manifest = streamer.manifest();
            for level in 0..grid.levels {
                let radius = self.config.load_radius_m[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 {
                    continue;
                }
                let pad = grid.cell_size_m(level) * 0.5;
                let mut query = *bounds;
                query.min.0.x -= pad;
                query.min.0.z -= pad;
                query.max.0.x += pad;
                query.max.0.z += pad;
                for cell in grid.cell_range(level, query) {
                    stats.examined += 1;
                    if manifest.find(cell).is_none() {
                        continue;
                    }
                    self.near
                        .entry(cell)
                        .and_modify(|near| {
                            near.score = near.score.min(standing);
                            near.load = true;
                        })
                        .or_insert(Near {
                            score: standing,
                            load: true,
                            needed_in: None,
                            in_range: false,
                        });
                }
            }
        }
        // A look-ahead want held back by pressure is still a cell in a load radius.
        let held = &self.held;
        let near = &self.near;
        stats.prefetch_held = held
            .iter()
            .filter(|cell| near.get(cell).is_some_and(|near| !near.load))
            .count() as u32;
        stats.desired =
            self.near.values().filter(|near| near.load).count() as u32 + stats.prefetch_held;

        // This tick's target: the cells under a source, then the best of the rest up to the
        // resident budget. A cell is in the running if it is within a load radius, or is
        // already wanted and within the keep radius; under pressure the keep margin is
        // given up (WPART-30).
        self.queue.clear();
        let wanted = &self.wanted;
        let mut shed_cells = 0u32;
        self.queue.extend(
            self.near
                .iter()
                .filter(|(cell, near)| {
                    if near.load || !wanted.contains_key(cell) {
                        return near.load;
                    }
                    shed_cells += u32::from(shed);
                    !shed
                })
                .map(|(cell, near)| (near.score, *cell)),
        );
        stats.shed = shed_cells;
        self.queue.sort_unstable();
        self.target.clear();
        let cap = self.config.max_resident_cells as usize;
        for &(score, cell) in &self.queue {
            if score.not_under_source == 0 || self.target.len() < cap {
                self.target.insert(cell);
            } else if !self.wanted.contains_key(&cell) {
                stats.deferred += 1;
            }
        }

        // Release what is not in the target: out of range, or squeezed out by the budget.
        let target = &self.target;
        let mut released = 0;
        let mut late = 0;
        let needed = &mut self.needed;
        self.wanted.retain(|cell, _| {
            let stay = target.contains(cell);
            if !stay {
                streamer.set_wanted(*cell, false, None);
                late += u32::from(let_go_late(needed.remove(cell), tick));
                released += 1;
            }
            stay
        });
        stats.released = released;
        stats.let_go_late = late;

        // Ask for the target's new cells, soonest needed first, while the bytes in flight
        // allow, and bring forward the due tick of a wanted cell that is needed sooner.
        let mut in_flight = streamer.in_flight_bytes();
        for &(score, cell) in &self.queue {
            if !self.target.contains(&cell) {
                continue;
            }
            // A cell kept only by the margin, or always loaded, has no due tick.
            let near = self.near.get(&cell);
            let in_reach = near.is_some_and(|near| near.load);
            let needed = near
                .and_then(|near| near.needed_in)
                .map(|ticks| tick.saturating_add(u64::from(ticks)));
            let always = score == standing;
            let due =
                (in_reach && !always).then(|| tick.saturating_add(u64::from(score.due_in_ticks)));
            if let Some(old) = self.wanted.get_mut(&cell) {
                if let Some(due) = due
                    && old.is_none_or(|old| due < old)
                {
                    *old = Some(due);
                    streamer.set_wanted(cell, true, Some(due));
                }
                // A source that is now predicted sooner brings the deadline forward.
                if let Some(needed) = needed
                    && let Some(old) = self.needed.get_mut(&cell)
                {
                    *old = needed.min(*old);
                }
                continue;
            }
            let under_source = score.not_under_source == 0;
            if !under_source && in_flight >= self.config.stream_inflight_bytes {
                stats.deferred += 1;
                continue;
            }
            let (bytes, content) = streamer.manifest().find(cell).map_or((0, false), |record| {
                let content = has_content(streamer.manifest(), &record);
                (u64::from(record.bytes), content)
            });
            if streamer.set_wanted(cell, true, due) {
                self.wanted.insert(cell, due);
                // A cell of proxies alone asks for nothing, so it is never late, as it is no
                // pop-in; one still active from the want before is there already.
                if let Some(needed) = needed
                    && content
                    && streamer.state(cell) != CellState::Active
                {
                    self.needed.insert(cell, needed);
                }
                in_flight = in_flight.saturating_add(bytes);
                stats.requested += 1;
            }
        }
        stats.wanted = self.wanted.len() as u32;
        stats
    }

    /// Adds the cells around one sample of a source to this tick's candidates.
    fn visit<B: AsRef<[u8]>>(
        &mut self,
        grid: &GridDesc,
        streamer: &CellStreamer<B>,
        approach: &Approach<'_>,
        visit: Visit,
        stats: &mut PlanStats,
    ) {
        // A cell's content can reach half a cell past its edge (its loose bounds), so the
        // search box grows by that much, and a little more: a cell exactly at the radius is in
        // it, whichever side it is on, and the distance below is what decides.
        let reach = visit.keep_r + grid.cell_size_m(visit.level) * 0.5 + EDGE_PAD_M;
        let pos = visit.at.position;
        let now = visit.before.is_none();
        let query = DAabb::from_center_half_extents(
            WorldPos(DVec3::new(pos.0.x, 0.0, pos.0.z)),
            DVec3::new(reach, 0.0, reach),
        );
        let manifest = streamer.manifest();
        for cell in grid.cell_range(visit.level, query) {
            stats.examined += 1;
            if manifest.find(cell).is_none() {
                continue;
            }
            let bounds = cell.loose_bounds(grid);
            let distance = ground_distance(pos, bounds);
            if distance > visit.keep_r {
                continue;
            }
            let mut load = distance <= visit.load_r;
            // WPART-30: under pressure a look-ahead sample asks for nothing new.
            if load
                && !now
                && self.pressure >= PressureLevel::Hard
                && !self.wanted.contains_key(&cell)
            {
                self.held.insert(cell);
                load = false;
            }
            // WPART-40: a source inside needs what it sees, and leaves the rest to its proxies.
            // What it will need on its way out is due when it could be out.
            let mut not_before = 0;
            if let Some(indoors) = approach.indoors {
                let need = indoors.need(cell, &approach.outside);
                if now && load && !matches!(need, Need::Load(_)) {
                    self.out_of_sight.insert(cell);
                }
                match need {
                    Need::Load(ticks) => not_before = if now { ticks } else { 0 },
                    Need::Keep => load = false,
                    Need::Proxy => continue,
                }
            }
            // WPART-48: when a source is predicted to bring the cell inside its load radius, for
            // a want that is new or not judged yet. A cell in reach at the sample before was
            // given its time there.
            let needed_in = match visit.before {
                _ if !load => None,
                None => Some(not_before),
                Some(before)
                    if ground_distance(before.position, bounds)
                        > approach.radius_m + f64::from(before.spread_m)
                        && (!self.wanted.contains_key(&cell)
                            || self.needed.contains_key(&cell)) =>
                {
                    Some(approach.ticks_to_reach(before, visit.at, bounds))
                }
                Some(_) => None,
            };
            let score = Score {
                not_under_source: u8::from(!(now && distance <= 0.0)),
                // A cell only within the keep margin is not needed at any time.
                due_in_ticks: if load {
                    visit.due_in_ticks.max(not_before)
                } else {
                    u32::MAX
                },
                priority: visit.priority,
                distance_mm: (distance * 1_000.0) as u64,
            };
            self.near
                .entry(cell)
                .and_modify(|near| {
                    near.score = near.score.min(score);
                    near.load |= load;
                    near.needed_in = soonest(near.needed_in, needed_in);
                    near.in_range |= now && load;
                })
                .or_insert(Near {
                    score,
                    load,
                    needed_in,
                    in_range: now && load,
                });
        }
    }
}

/// One sample of one source at one level, for [`StreamingPlanner::visit`].
#[derive(Clone, Copy)]
struct Visit {
    at: LookaheadSample,
    /// The sample before it: none for the source's position now, which is no prediction.
    before: Option<LookaheadSample>,
    level: u8,
    load_r: f64,
    keep_r: f64,
    due_in_ticks: u32,
    priority: u8,
}

/// How one source comes near the cells of one level: what every sample of it shares.
struct Approach<'a> {
    source: &'a PlannerSource,
    motion: Option<Extrapolation>,
    /// The level's load radius for the source, without any spread.
    radius_m: f64,
    tick_hz: f64,
    /// What the source needs of the exterior, when it stands in an interior.
    indoors: Option<&'a Indoors>,
    outside: Outside<'a>,
}

impl Approach<'_> {
    /// Ticks until the source is predicted to reach `bounds`, out of reach at `before` and in
    /// reach at `after` ([`time_to_reach`]).
    fn ticks_to_reach(
        &self,
        before: LookaheadSample,
        after: LookaheadSample,
        bounds: DAabb,
    ) -> u32 {
        let seconds = time_to_reach(
            self.source,
            self.motion.as_ref(),
            before,
            after,
            bounds,
            self.radius_m,
        );
        (seconds * self.tick_hz).floor() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gather_collects_every_source_in_the_world() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let mut out = vec![PlannerSource {
            radius_scale: 9.0,
            ..PlannerSource::new(WorldPos::ORIGIN, SourcePriority::Editor)
        }];
        gather_sources(&mut world, &mut out);
        assert!(out.is_empty());
        let a = world.spawn();
        let b = world.spawn();
        let _no_source = world.spawn();
        let mut player = StreamingSource::new(
            WorldPos(DVec3::new(10.0, 2.0, -30.0)),
            SourcePriority::Player,
        );
        player.radius_scale = 1.5;
        player.motion = MotionModel::Ground {
            max_speed_mps: 80.0,
        };
        world.insert(a, player.clone()).unwrap();
        world
            .insert(
                b,
                StreamingSource::new(WorldPos(DVec3::new(-5.0, 0.0, 5.0)), SourcePriority::Camera),
            )
            .unwrap();
        gather_sources(&mut world, &mut out);
        out.sort_by(|l, r| l.position.0.x.total_cmp(&r.position.0.x));
        assert_eq!(
            out,
            [
                PlannerSource {
                    radius_scale: 1.0,
                    ..PlannerSource::new(
                        WorldPos(DVec3::new(-5.0, 0.0, 5.0)),
                        SourcePriority::Camera
                    )
                },
                player.planner_source(),
            ]
        );
        assert_eq!(out[1].radius_scale, 1.5);
    }

    #[test]
    fn ground_distance_is_zero_inside_and_euclidean_outside() {
        let b = DAabb {
            min: WorldPos(DVec3::new(0.0, -5.0, 0.0)),
            max: WorldPos(DVec3::new(10.0, 5.0, 10.0)),
        };
        let at = |x, z| WorldPos(DVec3::new(x, 900.0, z));
        assert_eq!(ground_distance(at(5.0, 5.0), b), 0.0);
        assert_eq!(ground_distance(at(10.0, 0.0), b), 0.0);
        assert_eq!(ground_distance(at(13.0, 5.0), b), 3.0);
        assert_eq!(ground_distance(at(-3.0, 14.0), b), 5.0);
    }

    fn moving(motion: MotionModel, velocity: [f32; 3]) -> PlannerSource {
        PlannerSource {
            velocity_m_s: Vec3::new(velocity[0], velocity[1], velocity[2]),
            motion,
            ..PlannerSource::new(
                WorldPos(DVec3::new(100.0, 7.0, -50.0)),
                SourcePriority::Player,
            )
        }
    }

    #[test]
    fn a_static_or_stopped_source_is_sampled_where_it_is() {
        let config = PlannerConfig::default();
        let mut out = Vec::new();
        for source in [
            moving(MotionModel::Static, [50.0, 0.0, 0.0]),
            moving(
                MotionModel::Ground {
                    max_speed_mps: 90.0,
                },
                [0.0, 0.0, 0.0],
            ),
            // Falling is not travel on the ground.
            moving(
                MotionModel::Ground {
                    max_speed_mps: 90.0,
                },
                [0.0, -30.0, 0.0],
            ),
            moving(MotionModel::Ground { max_speed_mps: 0.0 }, [50.0, 0.0, 0.0]),
            moving(MotionModel::Scripted, [50.0, 0.0, 0.0]),
        ] {
            lookahead_samples(&source, &config, 128.0, &mut out);
            assert_eq!(out.len(), 1, "{:?}", source.motion);
            assert_eq!(out[0].position, source.position);
            assert_eq!((out[0].time_s, out[0].spread_m), (0.0, 0.0));
        }
        // Look-ahead switched off.
        let off = PlannerConfig {
            lookahead_s: 0.0,
            ..config
        };
        let car = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [80.0, 0.0, 0.0],
        );
        lookahead_samples(&car, &off, 128.0, &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_ground_source_is_sampled_along_its_velocity_every_half_cell() {
        let config = PlannerConfig::default();
        let mut out = Vec::new();
        // 60 m/s along -Z for 4 s is 240 m: four samples at half of a 128 m cell.
        let car = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [0.0, 3.0, -60.0],
        );
        lookahead_samples(&car, &config, 128.0, &mut out);
        assert_eq!(out.len(), 5);
        for (i, sample) in out.iter().enumerate() {
            assert_eq!(sample.time_s, i as f32);
            assert_eq!(
                sample.position,
                WorldPos(DVec3::new(100.0, 7.0, -50.0 - 60.0 * i as f64))
            );
            assert_eq!(sample.spread_m, 0.0);
        }
        // Coarser cells need fewer samples, finer ones more, never more than the cap.
        lookahead_samples(&car, &config, 1_024.0, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].time_s, 4.0);
        lookahead_samples(&car, &config, 1.0, &mut out);
        assert_eq!(out.len(), 1 + MAX_LOOKAHEAD_SAMPLES);
        assert_eq!(out.last().unwrap().time_s, 4.0);
        // No faster than the top speed says.
        let capped = moving(
            MotionModel::Ground {
                max_speed_mps: 30.0,
            },
            [0.0, 0.0, -60.0],
        );
        lookahead_samples(&capped, &config, 128.0, &mut out);
        assert_eq!(out.last().unwrap().position.0.z, -50.0 - 120.0);
    }

    #[test]
    fn acceleration_bends_and_stretches_the_samples() {
        let config = PlannerConfig::default();
        let mut out = Vec::new();
        // From rest at 10 m/s²: 80 m after 4 s.
        let mut launch = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [0.0, 0.0, 0.0],
        );
        launch.acceleration_m_s2 = Vec3::new(10.0, 0.0, 0.0);
        lookahead_samples(&launch, &config, 128.0, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1].position.0.x, 100.0 + 20.0);
        assert_eq!(out[2].position.0.x, 100.0 + 80.0);
        // Moving along X and pulled toward +Z, as on a bend.
        let mut bend = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [80.0, 0.0, 0.0],
        );
        bend.acceleration_m_s2 = Vec3::new(0.0, 0.0, 6.4);
        lookahead_samples(&bend, &config, 128.0, &mut out);
        let last = out.last().unwrap().position;
        assert!((last.0.x - 420.0).abs() < 1.0e-4 && (last.0.z - 1.2).abs() < 1.0e-4);
        // Braking to a stop does not look ahead backwards past where the velocity gives out
        // by more than the model allows, and never beyond the top speed.
        let mut braking = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [80.0, 0.0, 0.0],
        );
        braking.acceleration_m_s2 = Vec3::new(1.0e9, 0.0, 0.0);
        lookahead_samples(&braking, &config, 128.0, &mut out);
        assert_eq!(out.last().unwrap().position.0.x, 100.0 + 360.0);
    }

    #[test]
    fn an_aircraft_looks_further_and_spreads_with_its_turn_rate() {
        let config = PlannerConfig::default();
        let mut out = Vec::new();
        let air = MotionModel::Air {
            max_speed_mps: 200.0,
            max_turn_rate_rad_s: 0.1,
        };
        lookahead_samples(&moving(air, [140.0, -5.0, 0.0]), &config, 128.0, &mut out);
        // 8 s, not 4.
        let last = *out.last().unwrap();
        assert_eq!(last.time_s, 8.0);
        assert_eq!(last.position.0.x, 100.0 + 1_120.0);
        // The spread grows along the path and is half the sideways reach of a full turn.
        assert!(out.windows(2).all(|w| w[1].spread_m > w[0].spread_m));
        let expected = 1_120.0 * (0.8f64).sin() * 0.5;
        assert!((f64::from(last.spread_m) - expected).abs() < 1.0e-3);
        // A turn rate that would turn it right round spreads no wider than a quarter turn.
        let nimble = MotionModel::Air {
            max_speed_mps: 200.0,
            max_turn_rate_rad_s: 50.0,
        };
        lookahead_samples(&moving(nimble, [140.0, 0.0, 0.0]), &config, 128.0, &mut out);
        assert_eq!(out.last().unwrap().spread_m, 560.0);
    }

    #[test]
    fn the_time_to_reach_a_cell_is_when_the_motion_brings_it_into_range() {
        let config = PlannerConfig::default();
        let cell = DAabb {
            min: WorldPos(DVec3::new(500.0, -10.0, -300.0)),
            max: WorldPos(DVec3::new(756.0, 10.0, 200.0)),
        };
        let radius = 200.0;
        let mut launch = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [5.0, 0.0, 0.0],
        );
        launch.acceleration_m_s2 = Vec3::new(30.0, 0.0, 2.0);
        let mut braking = moving(
            MotionModel::Ground {
                max_speed_mps: 90.0,
            },
            [80.0, 0.0, 0.0],
        );
        braking.acceleration_m_s2 = Vec3::new(-10.0, 0.0, 0.0);
        let turning = moving(
            MotionModel::Air {
                max_speed_mps: 200.0,
                max_turn_rate_rad_s: 0.3,
            },
            [60.0, 0.0, 0.0],
        );
        let mut scripted = moving(MotionModel::Scripted, [0.0, 0.0, 0.0]);
        scripted.future = vec![
            (1.0, WorldPos(DVec3::new(150.0, 0.0, 0.0))),
            (3.0, WorldPos(DVec3::new(450.0, 0.0, 0.0))),
        ];
        let mut samples = Vec::new();
        for source in [launch, braking, turning, scripted] {
            let motion = Extrapolation::of(&source, &config);
            lookahead_samples(&source, &config, 128.0, &mut samples);
            let reached = |sample: &LookaheadSample| {
                ground_distance(sample.position, cell) <= radius + f64::from(sample.spread_m)
            };
            let first = samples.iter().position(reached).expect("it gets there");
            let (before, after) = (samples[first - 1], samples[first]);
            let found = time_to_reach(&source, motion.as_ref(), before, after, cell, radius);
            // Stepped through a tenth of a millisecond at a time, it is the same moment.
            let stepped = match motion {
                Some(motion) => (0..80_000)
                    .map(|i| f64::from(i) * 1.0e-4)
                    .find(|t| {
                        let (position, spread) = motion.at(&source, *t);
                        ground_distance(position, cell) <= radius + spread
                    })
                    .unwrap(),
                // 150 m on, at 150 m/s, after the first second.
                None => 2.0,
            };
            assert!(
                found <= stepped && stepped - found < 2.0e-3,
                "{:?}: {found} for {stepped}",
                source.motion
            );
        }
    }

    #[test]
    fn a_scripted_source_is_sampled_where_its_owner_says() {
        let config = PlannerConfig::default();
        let mut out = Vec::new();
        let there = WorldPos(DVec3::new(9_000.0, 0.0, 9_000.0));
        let mut camera = moving(MotionModel::Scripted, [0.0, 0.0, 0.0]);
        camera.future = vec![
            (2.0, there),
            (-1.0, there),
            (f32::NAN, there),
            (0.0, there),
            (8.5, there),
            (1.0, WorldPos(DVec3::new(f64::NAN, 0.0, 0.0))),
            (8.0, WorldPos(DVec3::new(1.0, 2.0, 3.0))),
        ];
        lookahead_samples(&camera, &config, 128.0, &mut out);
        // Only the entries within the look-ahead time (the longer of the two) and with real
        // positions, in the order given.
        assert_eq!(out.len(), 3);
        assert_eq!((out[1].time_s, out[1].position), (2.0, there));
        assert_eq!(out[2].time_s, 8.0);
        camera.future = (0..40).map(|i| (1.0 + i as f32 * 0.1, there)).collect();
        lookahead_samples(&camera, &config, 128.0, &mut out);
        assert_eq!(out.len(), 1 + MAX_LOOKAHEAD_SAMPLES);
    }

    #[test]
    fn default_config_matches_the_spec_table() {
        let config = PlannerConfig::default();
        assert_eq!(config.load_radius_m[..4], [384.0, 768.0, 1_500.0, 3_000.0]);
        assert!(config.load_radius_m[4..]
            .iter()
            .all(|r| *r == f32::INFINITY));
        assert_eq!(config.max_resident_cells, 6_000);
        assert_eq!(config.stream_inflight_bytes, 512 << 20);
        assert_eq!((config.lookahead_s, config.air_lookahead_s), (4.0, 8.0));
        assert_eq!(config.tick_hz, 60);
    }
}
