//! Flyers: agents that head for a target through a [`FlightVolume`], at a height above it if
//! asked, keep clear of walls and of each other, and swoop on request (NAV-26).
//!
//! A flyer that can see its goal flies straight at it and searches for nothing. The others take
//! turns at one [`FlightSearch`], within a node budget per step, and keep their last way until
//! the next is ready, so a goal that never stops starves nobody.
//!
//! As in the crowd on foot, searches run in turn on the caller's thread, while steering,
//! avoidance and movement write only their own flyer and run on jobs when
//! [`FlightCrowd::update_with`] is given them. The result is the same at any worker count.

use std::collections::VecDeque;
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{Vec3, WorldPos};

use crate::crowd::{each_agent, live};
use crate::orca3::{choose, plane, Encounter, HalfSpace, MAX_PLANES};
use crate::{FlightFailure, FlightSearch, FlightSearchStatus, FlightVolume, NavError, NavSettings};

/// A flyer plans again once its goal has moved this fraction of its distance to it since it last
/// planned.
const REPLAN_DRIFT: f32 = 0.1;
/// What starting a search counts for against the budget, in nodes.
const SEARCH_START_NODES: usize = 16;
/// Slowest a flyer takes a corner, as a fraction of its speed.
const CORNER_PACE: f32 = 0.3;
/// How much of the way back up from a swoop is forwards.
const PULL_OUT_FORWARD: f32 = 0.6;

/// Handle of a flyer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct FlyerId(pub u32);

/// Per-flyer settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlyerParams {
    /// No more than the volume's clearance.
    pub radius_m: f32,
    pub max_speed_mps: f32,
    pub max_accel_mps2: f32,
    /// Higher is yielded to.
    pub avoidance_priority: u8,
    /// Distance from the goal that counts as arrived.
    pub arrive_radius_m: f32,
}

impl Default for FlyerParams {
    fn default() -> Self {
        Self {
            radius_m: 0.4,
            max_speed_mps: 6.0,
            max_accel_mps2: 12.0,
            avoidance_priority: 0,
            arrive_radius_m: 0.5,
        }
    }
}

impl FlyerParams {
    fn check(&self, volume: &FlightVolume) -> Result<(), NavError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if !(positive(self.radius_m)
            && positive(self.max_speed_mps)
            && positive(self.max_accel_mps2)
            && positive(self.arrive_radius_m))
        {
            return Err(NavError::BadProfile(
                "a flyer's radius, speed, acceleration and arrive radius must be positive".into(),
            ));
        }
        if self.radius_m > volume.clearance_m() + 1e-4 {
            return Err(NavError::FlyerTooLarge {
                radius_m: self.radius_m,
                clearance_m: volume.clearance_m(),
            });
        }
        Ok(())
    }
}

/// Where a flyer goes. To chase something, set it as often as you like: small moves cost
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum FlightTarget {
    /// Hovers, and makes way for others.
    #[default]
    None,
    /// To the point. One on a floor or against a wall is moved to the nearest place the flyer
    /// fits, and it arrives there.
    Point(WorldPos),
    /// Over the point: `height_m` above it, or as high as what is overhead lets it.
    Above { point: WorldPos, height_m: f32 },
    /// Stops and holds its place: others go round it.
    Stop,
}

/// What a flyer is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlyerState {
    Idle,
    /// Hovering until its search has had its turn.
    WaitingForPath,
    Flying,
    Arrived,
    /// Diving ([`FlightCrowd::swoop`]).
    Swooping,
    /// On its way back up from a swoop.
    PullingOut,
    /// It has no way to its goal, and hovers. It tries again when the goal moves or the volume
    /// changes, and after the re-plan interval.
    Failed(FlightFailure),
}

/// A dive at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swoop {
    /// What it dives at; [`FlightCrowd::aim_swoop`] moves it.
    pub at: WorldPos,
    pub speed_mps: f32,
    /// How near its centre must come to `at` to strike it. At least the volume's clearance plus
    /// a voxel for a point on a floor or a wall.
    pub strike_m: f32,
}

/// Things that happened during an update, for gameplay and brains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlightEvent {
    /// The flyer has a way round what is between it and its goal, having had none. `partial`
    /// when it only leads nearer; it plans again at the end of it.
    PathReady { flyer: FlyerId, partial: bool },
    /// Sent once until the flyer has a way again, or fails for another reason.
    PathFailed {
        flyer: FlyerId,
        failure: FlightFailure,
    },
    /// The flyer reached its goal. Sent once; moving the target arms it again only when the new
    /// goal is beyond the arrive radius.
    Arrived { flyer: FlyerId },
    /// A swoop came within reach of what it was aimed at. Sent at most once a swoop. What it
    /// does to it is the game's.
    SwoopStruck { flyer: FlyerId, at: WorldPos },
    /// A dive ended: it went past, or something solid was in the way. Sent once a swoop, before
    /// the way back up.
    SwoopEnded { flyer: FlyerId, struck: bool },
}

/// Crowd-wide settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightConfig {
    /// Neighbours each flyer avoids (`nav.orca_max_neighbours`), at most 32.
    pub max_neighbours: usize,
    /// Flyers farther than this are ignored.
    pub neighbour_range_m: f32,
    /// How far ahead flyers avoid each other.
    pub time_horizon_s: f32,
    /// How far flyers and goals in something solid are moved to be out of it.
    pub snap_m: f32,
    /// Wait before a search that ran out of nodes is tried again.
    pub replan_interval_s: f32,
    /// Search nodes in one step of the crowd, over every flyer (`nav.flight_nodes_per_tick`).
    pub nodes_per_tick: usize,
    /// Search nodes one flyer's way may take before it settles for a partial one.
    pub nodes_per_search: usize,
}

impl Default for FlightConfig {
    fn default() -> Self {
        Self {
            max_neighbours: 10,
            neighbour_range_m: 8.0,
            time_horizon_s: 1.5,
            snap_m: 2.0,
            replan_interval_s: 1.0,
            nodes_per_tick: 2048,
            nodes_per_search: 16384,
        }
    }
}

impl FlightConfig {
    /// The defaults with navigation's settings applied.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            max_neighbours: settings.orca_max_neighbours.clamp(1, 32) as usize,
            nodes_per_tick: settings.flight_nodes_per_tick.max(1) as usize,
            ..Self::default()
        }
    }
}

/// What the crowd's searches are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlightStats {
    /// Flyers waiting for a search, or having one.
    pub waiting: usize,
    /// Search nodes taken in the last step.
    pub nodes: usize,
    /// Search nodes taken since the crowd was made.
    pub total_nodes: u64,
    /// Searches finished since the crowd was made.
    pub searches: u64,
}

/// A swoop under way.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dive {
    swoop: Swoop,
    /// The height to go back to.
    from_y: f64,
    /// How far the dive may go.
    reach_m: f32,
    /// How long the dive, and then the way back up, may still take.
    left_s: f32,
    flown_m: f32,
    /// It has been getting nearer.
    closing: bool,
    struck: bool,
    /// The dive is over, and this is the way it was going.
    pull_out: Option<Vec3>,
}

/// A flyer.
#[derive(Clone, Debug, PartialEq)]
pub struct Flyer {
    params: FlyerParams,
    pos: WorldPos,
    vel: Vec3,
    pref_vel: Vec3,
    /// This step's velocity, between avoidance and movement.
    next_vel: Vec3,
    target: FlightTarget,
    state: FlyerState,
    /// Where the target puts it, moved out of anything solid.
    goal: Option<Result<WorldPos, FlightFailure>>,
    goal_dirty: bool,
    /// The target was set since `Arrived` was last armed against it.
    goal_moved: bool,
    arrived_sent: bool,
    path: Vec<WorldPos>,
    next: usize,
    /// The goal its path was planned for.
    planned: Option<WorldPos>,
    wants_path: bool,
    queued: bool,
    retry_s: f32,
    failed: Option<FlightFailure>,
    dive: Option<Dive>,
    outbox: Vec<FlightEvent>,
}

impl Flyer {
    pub fn params(&self) -> &FlyerParams {
        &self.params
    }

    pub fn position(&self) -> WorldPos {
        self.pos
    }

    /// How it moved in the last step.
    pub fn velocity(&self) -> Vec3 {
        self.vel
    }

    /// The velocity it wanted before avoidance.
    pub fn preferred_velocity(&self) -> Vec3 {
        self.pref_vel
    }

    pub fn state(&self) -> FlyerState {
        self.state
    }

    pub fn target(&self) -> FlightTarget {
        self.target
    }

    /// Where its target puts it, once an update has looked: moved out of anything solid.
    pub fn goal(&self) -> Option<WorldPos> {
        self.goal?.ok()
    }

    /// The points left on its way; empty while it can see its goal.
    pub fn path(&self) -> &[WorldPos] {
        &self.path[self.next.min(self.path.len())..]
    }

    /// The dive under way; `None` once it is pulling out.
    pub fn swoop(&self) -> Option<&Swoop> {
        self.dive
            .as_ref()
            .filter(|d| d.pull_out.is_none())
            .map(|d| &d.swoop)
    }

    fn drop_path(&mut self) {
        self.path.clear();
        self.next = 0;
        self.planned = None;
    }

    fn fail(&mut self, id: FlyerId, failure: FlightFailure) {
        if self.failed != Some(failure) {
            self.failed = Some(failure);
            self.outbox
                .push(FlightEvent::PathFailed { flyer: id, failure });
        }
        self.state = FlyerState::Failed(failure);
    }

    fn hover(&mut self) {
        self.pref_vel = Vec3::ZERO;
    }

    /// The fastest it may go now.
    fn top_speed(&self) -> f32 {
        let max = self.params.max_speed_mps;
        match &self.dive {
            Some(d) if d.pull_out.is_none() => max.max(d.swoop.speed_mps),
            _ => max,
        }
    }

    /// Ends the dive, if it has not ended, and sends so.
    fn end_dive(&mut self, id: FlyerId) {
        let (vel, y) = (self.vel, self.pos.0.y);
        let (max, accel) = (self.params.max_speed_mps, self.params.max_accel_mps2);
        if let Some(d) = self.dive.as_mut().filter(|d| d.pull_out.is_none()) {
            d.pull_out = Some(Vec3::new(vel.x, 0.0, vel.z).normalize_or_zero());
            // Time enough to stop going down and climb, unless others hold it there.
            let up = (d.from_y - y).max(0.0) as f32;
            d.left_s = 2.0 * (up / max + vel.length().max(max) / accel) + 1.0;
            self.outbox.push(FlightEvent::SwoopEnded {
                flyer: id,
                struck: d.struck,
            });
        }
    }
}

/// What others see of a flyer in one step.
#[derive(Clone, Copy, Debug)]
struct Seen {
    pos: WorldPos,
    vel: Vec3,
    radius: f32,
    priority: u8,
    diving: bool,
    holding: bool,
}

type Cell = [i64; 3];

/// The flyers in one [`FlightVolume`].
#[derive(Clone, Debug)]
pub struct FlightCrowd {
    volume: Arc<FlightVolume>,
    config: FlightConfig,
    flyers: Vec<Option<Flyer>>,
    events: Vec<FlightEvent>,
    search: FlightSearch,
    /// The flyer the search is for, and its goal when it began.
    searching: Option<(u32, WorldPos)>,
    queue: VecDeque<u32>,
    stats: FlightStats,
    seen: Vec<Option<Seen>>,
    /// Flyers by the grid cell they are in, sorted.
    cells: Vec<(Cell, u32)>,
}

fn finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

impl FlightCrowd {
    pub fn new(volume: Arc<FlightVolume>, config: FlightConfig) -> Self {
        Self {
            volume,
            config,
            flyers: Vec::new(),
            events: Vec::new(),
            search: FlightSearch::default(),
            searching: None,
            queue: VecDeque::new(),
            stats: FlightStats::default(),
            seen: Vec::new(),
            cells: Vec::new(),
        }
    }

    pub fn config(&self) -> &FlightConfig {
        &self.config
    }

    pub fn volume(&self) -> &Arc<FlightVolume> {
        &self.volume
    }

    /// Changes the space they fly in, such as after a door opened or a wall fell. Flyers now in
    /// something solid are moved out of it if there is open space near, and everyone plans
    /// again. Refuses a volume with less clearance than a flyer needs, and keeps the old one.
    pub fn set_volume(&mut self, volume: Arc<FlightVolume>) -> Result<(), NavError> {
        for f in self.flyers.iter().flatten() {
            f.params.check(&volume)?;
        }
        self.volume = volume;
        self.searching = None;
        self.queue.clear();
        for f in self.flyers.iter_mut().flatten() {
            if let Some(open) = self.volume.nearest_open(f.pos, self.config.snap_m, None) {
                f.pos = open;
            }
            f.drop_path();
            f.goal_dirty = true;
            f.queued = false;
            f.retry_s = 0.0;
        }
        Ok(())
    }

    /// Adds a flyer at `pos`, or the nearest open place to it.
    pub fn add_agent(&mut self, pos: WorldPos, params: FlyerParams) -> Result<FlyerId, NavError> {
        params.check(&self.volume)?;
        let pos = self.place(pos)?;
        let flyer = Flyer {
            params,
            pos,
            vel: Vec3::ZERO,
            pref_vel: Vec3::ZERO,
            next_vel: Vec3::ZERO,
            target: FlightTarget::None,
            state: FlyerState::Idle,
            goal: None,
            goal_dirty: false,
            goal_moved: false,
            arrived_sent: false,
            path: Vec::new(),
            next: 0,
            planned: None,
            wants_path: false,
            queued: false,
            retry_s: 0.0,
            failed: None,
            dive: None,
            outbox: Vec::new(),
        };
        let slot = match self.flyers.iter().position(Option::is_none) {
            Some(slot) => slot,
            None => {
                self.flyers.push(None);
                self.flyers.len() - 1
            }
        };
        self.flyers[slot] = Some(flyer);
        Ok(FlyerId(slot as u32))
    }

    fn place(&self, pos: WorldPos) -> Result<WorldPos, NavError> {
        self.volume
            .nearest_open(pos, self.config.snap_m, None)
            .ok_or(NavError::NoOpenSpace)
    }

    pub fn remove_agent(&mut self, id: FlyerId) -> Result<(), NavError> {
        self.flyer_mut(id)?;
        self.forget_search(id);
        self.flyers[id.0 as usize] = None;
        Ok(())
    }

    /// Moves a flyer at once, to `pos` or the nearest open place to it. Ends a swoop; its target
    /// stays.
    pub fn teleport(&mut self, id: FlyerId, pos: WorldPos) -> Result<(), NavError> {
        let pos = self.place(pos)?;
        self.flyer_mut(id)?;
        self.forget_search(id);
        self.cancel_swoop(id);
        let f = self.flyer_mut(id)?;
        f.pos = pos;
        f.vel = Vec3::ZERO;
        f.drop_path();
        f.goal_dirty = true;
        f.goal_moved = true;
        f.queued = false;
        f.retry_s = 0.0;
        Ok(())
    }

    pub fn agent(&self, id: FlyerId) -> Option<&Flyer> {
        self.flyers.get(id.0 as usize)?.as_ref()
    }

    pub fn agents(&self) -> impl Iterator<Item = (FlyerId, &Flyer)> {
        self.flyers
            .iter()
            .enumerate()
            .filter_map(|(i, f)| Some((FlyerId(i as u32), f.as_ref()?)))
    }

    fn flyer_mut(&mut self, id: FlyerId) -> Result<&mut Flyer, NavError> {
        self.flyers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownFlyer(id))
    }

    /// Sets where a flyer goes. During a swoop it is kept for afterwards.
    pub fn set_target(&mut self, id: FlyerId, target: FlightTarget) -> Result<(), NavError> {
        let f = self.flyer_mut(id)?;
        if f.target != target {
            f.target = target;
            f.goal_dirty = true;
            f.goal_moved = true;
        }
        Ok(())
    }

    /// Changes a flyer's speed, size or manners.
    pub fn set_params(&mut self, id: FlyerId, params: FlyerParams) -> Result<(), NavError> {
        params.check(&self.volume)?;
        self.flyer_mut(id)?.params = params;
        Ok(())
    }

    /// Dives a flyer at a point, straight, at the swoop's speed. It strikes when it comes within
    /// `strike_m`, carries on past, climbs back to the height it dived from, and goes on to its
    /// target. False, and nothing happens, when the way there is not clear, when it is diving
    /// already, or when there is no such flyer.
    ///
    /// Others get out of its way. It turns no harder than its acceleration allows, so a target
    /// that moves late is missed.
    pub fn swoop(&mut self, id: FlyerId, swoop: Swoop) -> bool {
        let volume = Arc::clone(&self.volume);
        let Ok(f) = self.flyer_mut(id) else {
            return false;
        };
        let valid = finite(swoop.at)
            && swoop.speed_mps.is_finite()
            && swoop.speed_mps > 0.0
            && swoop.strike_m.is_finite()
            && swoop.strike_m >= 0.0;
        if !valid || f.swoop().is_some() {
            return false;
        }
        let to = swoop.at.relative_to(f.pos);
        let far = to.length();
        let near = (far - swoop.strike_m).max(0.0);
        let strike = f.pos.offset(to.normalize_or_zero() * near);
        if !volume.line_of_sight(f.pos, strike) {
            return false;
        }
        // One that is still pulling out of a swoop goes back to where that one began.
        let from_y = match &f.dive {
            Some(d) => d.from_y,
            None => f.pos.0.y,
        };
        let speed_up = swoop.speed_mps / f.params.max_accel_mps2;
        f.dive = Some(Dive {
            swoop,
            from_y,
            reach_m: (2.0 * far).max(1.0),
            left_s: 2.0 * far / swoop.speed_mps + 2.0 * speed_up + 1.0,
            flown_m: 0.0,
            closing: false,
            struck: false,
            pull_out: None,
        });
        f.state = FlyerState::Swooping;
        true
    }

    /// Moves what a dive is aimed at, to follow a target that moves. False once it has gone
    /// past it, or when the flyer is not diving.
    pub fn aim_swoop(&mut self, id: FlyerId, at: WorldPos) -> bool {
        let dive = self.flyer_mut(id).ok().and_then(|f| f.dive.as_mut());
        match dive.filter(|d| d.pull_out.is_none() && finite(at)) {
            Some(d) => {
                d.swoop.at = at;
                true
            }
            None => false,
        }
    }

    /// Calls off a swoop: the flyer goes back to its target at once, without climbing first.
    /// False when it is not in one.
    pub fn cancel_swoop(&mut self, id: FlyerId) -> bool {
        let Ok(f) = self.flyer_mut(id) else {
            return false;
        };
        f.end_dive(id);
        f.goal_dirty |= f.dive.is_some();
        f.dive.take().is_some()
    }

    /// What its searches are doing.
    pub fn stats(&self) -> FlightStats {
        self.stats
    }

    /// Takes the events since the last call.
    pub fn drain_events(&mut self) -> impl Iterator<Item = FlightEvent> + '_ {
        self.events.drain(..)
    }

    fn forget_search(&mut self, id: FlyerId) {
        self.queue.retain(|&q| q != id.0);
        if self.searching.is_some_and(|(f, _)| f == id.0) {
            self.searching = None;
        }
    }

    /// One step: goals, searches, avoidance, movement.
    pub fn update(&mut self, dt: f32) {
        self.update_with(dt, None);
    }

    /// [`FlightCrowd::update`] with steering, avoidance and movement on `jobs` when given. The
    /// result is the same either way.
    pub fn update_with(&mut self, dt: f32, jobs: Option<&JobSystem>) {
        let dt = if dt.is_finite() {
            dt.max(1e-4)
        } else {
            1.0 / 60.0
        };
        let volume = Arc::clone(&self.volume);
        let config = self.config;
        each_agent(&mut self.flyers, jobs, |offset, part| {
            for (i, f) in live(part, offset) {
                steer(f, FlyerId(i), &volume, &config, dt);
            }
        });
        self.search();
        self.look();
        let (seen, cells) = (&self.seen, &self.cells);
        each_agent(&mut self.flyers, jobs, |offset, part| {
            for (i, f) in live(part, offset) {
                avoid(f, i, &config, seen, cells, dt);
                fly(f, FlyerId(i), &volume, dt);
            }
        });
        for f in self.flyers.iter_mut().flatten() {
            self.events.append(&mut f.outbox);
        }
    }

    /// Searches for the flyers that need a way, first come first served.
    fn search(&mut self) {
        for (i, f) in live(&mut self.flyers, 0) {
            if f.wants_path && !f.queued {
                f.queued = true;
                self.queue.push_back(i);
            }
        }
        let budget = self.config.nodes_per_tick.max(1);
        let mut used = 0;
        while used < budget {
            if self.searching.is_none() {
                let Some(i) = self.queue.pop_front() else {
                    break;
                };
                let Some(f) = self.flyers.get_mut(i as usize).and_then(Option::as_mut) else {
                    continue;
                };
                let Some(Ok(goal)) = f.goal.filter(|_| f.wants_path) else {
                    // It came into sight, or was given up, while it waited.
                    f.queued = false;
                    continue;
                };
                used += SEARCH_START_NODES;
                self.search
                    .begin(&self.volume, f.pos, goal, self.config.nodes_per_search);
                self.searching = Some((i, goal));
            }
            used += self
                .search
                .step(&self.volume, budget.saturating_sub(used).max(1));
            let status = self.search.status();
            if status == FlightSearchStatus::Searching {
                break;
            }
            self.stats.searches += 1;
            let Some((i, goal)) = self.searching.take() else {
                break;
            };
            let Some(f) = self.flyers.get_mut(i as usize).and_then(Option::as_mut) else {
                continue;
            };
            f.queued = false;
            if !f.wants_path {
                continue;
            }
            f.wants_path = false;
            let id = FlyerId(i);
            if let FlightSearchStatus::Failed(failure) = status {
                f.drop_path();
                f.hover();
                f.fail(id, failure);
                f.retry_s = self.config.replan_interval_s.max(0.0);
                continue;
            }
            if f.path.is_empty() {
                f.outbox.push(FlightEvent::PathReady {
                    flyer: id,
                    partial: status == FlightSearchStatus::Partial,
                });
            }
            f.path.clear();
            f.path.extend_from_slice(self.search.path());
            f.next = 0;
            f.planned = Some(goal);
            f.failed = None;
        }
        self.stats.nodes = used;
        self.stats.total_nodes += used as u64;
        self.stats.waiting = self.queue.len() + usize::from(self.searching.is_some());
    }

    /// Notes where every flyer is before any moves.
    fn look(&mut self) {
        self.seen.clear();
        self.cells.clear();
        let size = cell_size(&self.config);
        for (i, f) in self.flyers.iter().enumerate() {
            self.seen.push(f.as_ref().map(|f| Seen {
                pos: f.pos,
                vel: f.vel,
                radius: f.params.radius_m,
                priority: f.params.avoidance_priority,
                diving: f.swoop().is_some(),
                holding: f.dive.is_none() && f.target == FlightTarget::Stop,
            }));
            if let Some(f) = f {
                self.cells.push((cell_of(f.pos, size), i as u32));
            }
        }
        self.cells.sort_unstable();
    }
}

fn cell_size(config: &FlightConfig) -> f64 {
    f64::from(config.neighbour_range_m.max(0.5))
}

fn cell_of(p: WorldPos, size: f64) -> Cell {
    [p.0.y, p.0.z, p.0.x].map(|c| (c / size).floor() as i64)
}

/// Where the flyer's target puts it.
fn find_goal(
    f: &Flyer,
    volume: &FlightVolume,
    config: &FlightConfig,
) -> Option<Result<WorldPos, FlightFailure>> {
    let (point, height) = match f.target {
        FlightTarget::Point(p) => (p, 0.0),
        FlightTarget::Above { point, height_m } => (point, height_m),
        FlightTarget::None | FlightTarget::Stop => return None,
    };
    let Some(space) = volume.space(f.pos) else {
        return Some(Err(FlightFailure::NoStart));
    };
    if volume.space(point).is_some_and(|s| s != space) {
        return Some(Err(FlightFailure::Unreachable));
    }
    let Some(open) = volume.nearest_open(point, config.snap_m, Some(space)) else {
        // In the solid, with open space near but none this flyer can get to.
        let other = volume.nearest_open(point, config.snap_m, None).is_some();
        return Some(Err(if other {
            FlightFailure::Unreachable
        } else {
            FlightFailure::NoGoal
        }));
    };
    if height.is_finite() && height > 0.0 {
        // Counted from the point asked for, not from where it was moved to.
        let height = height - (open.0.y - point.0.y) as f32;
        return volume.rise(open, height).map(Ok);
    }
    Some(Ok(open))
}

/// Decides the velocity a flyer wants, and whether it needs a search.
fn steer(f: &mut Flyer, id: FlyerId, volume: &FlightVolume, config: &FlightConfig, dt: f32) {
    f.wants_path = false;
    f.retry_s = (f.retry_s - dt).max(0.0);
    if f.dive.is_some() && dive(f, id, volume, dt) {
        return;
    }
    if f.goal_dirty {
        f.goal_dirty = false;
        f.goal = find_goal(f, volume, config);
    }
    let goal = match f.goal {
        None => {
            f.drop_path();
            f.hover();
            f.failed = None;
            f.arrived_sent = false;
            f.state = FlyerState::Idle;
            return;
        }
        Some(Err(failure)) => {
            f.drop_path();
            f.hover();
            f.fail(id, failure);
            return;
        }
        Some(Ok(goal)) => goal,
    };
    let to = goal.relative_to(f.pos);
    let far = to.length();
    let arrive = f.params.arrive_radius_m;
    if std::mem::take(&mut f.goal_moved) && far > arrive {
        f.arrived_sent = false;
    }
    let (max, accel) = (f.params.max_speed_mps, f.params.max_accel_mps2);
    if volume.line_of_sight(f.pos, goal) {
        f.drop_path();
        f.failed = None;
        if far <= arrive && !f.arrived_sent {
            f.arrived_sent = true;
            f.outbox.push(FlightEvent::Arrived { flyer: id });
        }
        if f.arrived_sent && far <= arrive * 1.5 {
            f.state = FlyerState::Arrived;
            f.hover();
        } else {
            f.state = FlyerState::Flying;
            f.pref_vel = to.normalize_or_zero() * max.min((accel * far).sqrt());
        }
        return;
    }
    if f.path.is_empty() {
        f.wants_path = f.retry_s <= 0.0;
        f.state = match f.failed {
            Some(failure) => FlyerState::Failed(failure),
            None => FlyerState::WaitingForPath,
        };
        f.hover();
        return;
    }
    while f.next + 1 < f.path.len() && volume.line_of_sight(f.pos, f.path[f.next + 1]) {
        f.next += 1;
    }
    let point = f.path[f.next];
    let way = point.relative_to(f.pos);
    let left = way.length();
    let ahead = way.normalize_or_zero();
    let last = f.next + 1 >= f.path.len();
    let drift = f.planned.map_or(f32::MAX, |p| goal.relative_to(p).length());
    f.wants_path = (last && left < 0.5 * volume.voxel_size_m())
        || drift > REPLAN_DRIFT * far
        || !volume.line_of_sight(f.pos, point);
    // Slow enough at the corner to turn it.
    let turn = match f.path.get(f.next + 1) {
        Some(n) => ahead.dot(n.relative_to(point).normalize_or_zero()),
        None => CORNER_PACE,
    };
    let corner = max * turn.clamp(CORNER_PACE, 1.0);
    f.pref_vel = ahead * max.min((corner * corner + accel * left).sqrt());
    f.state = FlyerState::Flying;
}

/// Steers a dive, or the way back up from one. False once it is over.
fn dive(f: &mut Flyer, id: FlyerId, volume: &FlightVolume, dt: f32) -> bool {
    let (max, accel) = (f.params.max_speed_mps, f.params.max_accel_mps2);
    if let Some(d) = f.dive.as_mut() {
        d.left_s -= dt;
        if d.pull_out.is_none() && d.left_s > 0.0 {
            let to = d.swoop.at.relative_to(f.pos);
            f.pref_vel = to.normalize_or_zero() * d.swoop.speed_mps;
            f.state = FlyerState::Swooping;
            return true;
        }
    }
    f.end_dive(id);
    let Some(d) = f.dive else { return false };
    let up = (d.from_y - f.pos.0.y).max(0.0) as f32;
    let top = volume.rise(f.pos, up).filter(|_| d.left_s > 0.0);
    let left = top.map_or(0.0, |top| top.relative_to(f.pos).y);
    if top.is_none() || (left < 0.1 && f.vel.y > -0.5) {
        f.dive = None;
        f.goal_dirty = true;
        f.drop_path();
        return false;
    }
    let forward = d.pull_out.unwrap_or(Vec3::ZERO);
    let way = (forward * PULL_OUT_FORWARD + Vec3::UP).normalize_or_zero();
    f.pref_vel = way * max.min((accel * left).sqrt() + 0.2);
    f.state = FlyerState::PullingOut;
    true
}

/// Turns the wanted velocity into one that misses the others, as hard as the flyer can turn.
fn avoid(
    f: &mut Flyer,
    i: u32,
    config: &FlightConfig,
    seen: &[Option<Seen>],
    cells: &[(Cell, u32)],
    dt: f32,
) {
    let Some(me) = seen.get(i as usize).copied().flatten() else {
        return;
    };
    let mut near = [(f32::INFINITY, 0u32); MAX_PLANES];
    let most = config.max_neighbours.min(MAX_PLANES);
    let mut count = 0;
    if most > 0 && !me.holding {
        let size = cell_size(config);
        let [y, z, x] = cell_of(me.pos, size);
        for (dy, dz) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dz| (dy, dz))) {
            let row = |x| [y + dy, z + dz, x];
            let first = cells.partition_point(|(c, _)| *c < row(x - 1));
            let in_row = cells[first..].iter().take_while(|(c, _)| *c <= row(x + 1));
            for &(_, j) in in_row {
                let Some(o) = seen[j as usize].filter(|_| j != i) else {
                    continue;
                };
                // A diver holds its line for nobody but another diver.
                if me.diving && !o.diving {
                    continue;
                }
                let d = o.pos.relative_to(me.pos).length();
                if d >= config.neighbour_range_m {
                    continue;
                }
                // Kept sorted: the nearest, and of equals the lowest.
                let at = near[..count].partition_point(|&(e, k)| (e, k) < (d, j));
                if at < most {
                    count = (count + 1).min(most);
                    near[at..count].rotate_right(1);
                    near[at] = (d, j);
                }
            }
        }
    }
    let nothing = HalfSpace {
        point: Vec3::ZERO,
        normal: Vec3::ZERO,
    };
    let mut planes = [nothing; MAX_PLANES];
    for (slot, &(_, j)) in planes.iter_mut().zip(&near[..count]) {
        let Some(o) = &seen[j as usize] else { continue };
        let share = match (me.diving, o.diving) {
            (true, true) => 0.5,
            (false, true) => 1.0,
            _ if o.holding => 1.0,
            _ => match me.priority.cmp(&o.priority) {
                std::cmp::Ordering::Less => 0.9,
                std::cmp::Ordering::Equal => 0.5,
                std::cmp::Ordering::Greater => 0.1,
            },
        };
        let e = Encounter {
            to: o.pos.relative_to(me.pos),
            their_vel: o.vel,
            my_vel: me.vel,
            radii: me.radius + o.radius,
            share,
            first: i < j,
        };
        *slot = plane(&e, config.time_horizon_s.max(dt), dt);
    }
    let want = choose(&planes[..count], f.pref_vel, f.top_speed());
    let change = want - f.vel;
    let (len, most) = (change.length(), f.params.max_accel_mps2 * dt);
    f.next_vel = if len > most {
        f.vel + change * (most / len)
    } else {
        want
    };
}

/// Moves a flyer, and sees what a dive met on the way.
fn fly(f: &mut Flyer, id: FlyerId, volume: &FlightVolume, dt: f32) {
    let from = f.pos;
    let by = f.next_vel * dt;
    let (to, hit) = volume.slide(from, by);
    f.pos = to;
    let moved = to.relative_to(from);
    f.vel = if hit { moved * (1.0 / dt) } else { f.next_vel };
    let Some(d) = f.dive.as_mut().filter(|d| d.pull_out.is_none()) else {
        return;
    };
    let aim = d.swoop.at.relative_to(from);
    let len2 = moved.dot(moved);
    let along = if len2 > 0.0 {
        (aim.dot(moved) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !d.struck && (aim - moved * along).length() <= d.swoop.strike_m {
        d.struck = true;
        f.outbox.push(FlightEvent::SwoopStruck {
            flyer: id,
            at: d.swoop.at,
        });
    }
    d.flown_m += len2.sqrt();
    let left = aim - moved;
    let nearer = left.dot(moved) > 0.0;
    let past = left.length() < 1e-3 || (d.closing && !nearer);
    d.closing |= nearer;
    // Brushing along a floor is no end to it; being stopped is.
    let stopped = hit && moved.dot(by) < 0.5 * by.dot(by);
    if past || stopped || d.flown_m > d.reach_m {
        f.end_dive(id);
    }
}
