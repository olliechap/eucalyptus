//! The cars of [`TrafficFlow`] as real vehicles (module spec, "Traffic"; POP-13). The flow holds
//! each car's place; its [`KinematicPath`] is only how the vehicle is drawn along the road, at
//! the speed that takes its front axle to that place by the end of the tick.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_ecs::{Entity, Resource, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneKind, LaneKindMask};
use euc_vehicles::{
    Fidelity, KinematicPath, Vehicle, VehicleDesc, VehicleModel, VehicleModels, VehicleSpawn,
};

use crate::tiers::unseen;
use crate::traffic::{check_tick_hz, stopping_speed, wanted_mps, Road, RoadKey};
use crate::{
    AgentId, AgentKind, ArchetypeId, DriverParams, LiveMembers, MemberPose, PopulationError,
    PopulationMember, TierRules, TierSource, Traffic, TrafficCar, TrafficController, TrafficFlow,
    VirtualAgent, VirtualFlags,
};

/// Traffic members that come alive in one tick at most, and those that try to. A try looks at
/// every lane and every car.
pub(crate) const COMES_PER_TICK: u32 = 4;
pub(crate) const TRIES_PER_TICK: usize = 4;
/// A member further from every lane than this gets no car.
const LANE_WITHIN_M: f64 = 12.0;
/// The least a new car leaves of its lane behind it and in front of it.
const BEHIND_M: f32 = 0.5;
const AHEAD_M: f32 = 1.0;
/// The share of the speed that would just stop by the lane's end at which a car comes in.
const STOPS_WELL: f32 = 0.95;
/// Points of a path this close along the ground are one.
const LEAST_STEP_M: f32 = 0.05;

/// What a traffic member drives, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficModel {
    /// In [`VehicleModels`]. Its length is twice `chassis.half_extents_m[2]`, 1 to 25 m.
    pub vehicle: AssetId,
    pub driver: DriverParams,
}

/// A live car.
#[derive(Clone, Copy, Debug)]
struct Run {
    key: RoadKey,
    /// Where the piece its front is on begins on its path, and how long it is there for each
    /// metre the flow counts.
    begins_m: f32,
    stretch: f32,
    /// From its nose back to its front axle.
    overhang_m: f32,
    length_m: f32,
    /// Where its tail is; kept up only while it is to go.
    rear: WorldPos,
    /// The road under it went. It stands where it is until it can go unseen.
    lost: bool,
}

impl Run {
    /// How far along its path the front axle is when the front is `s_m` along its piece.
    fn axle_m(&self, s_m: f32) -> f32 {
        (self.begins_m + s_m * self.stretch - self.overhang_m).max(0.0)
    }
}

/// A car the flow has just taken, for the entity it will be.
#[derive(Clone, Debug)]
pub(crate) struct NewCar {
    pub spawn: VehicleSpawn,
    pub path: KinematicPath,
    /// Where its front is.
    pub pos: WorldPos,
}

/// The signals, the cars and the vehicles they are. A resource:
/// [`crate::population_tick_on_lanes`] drives it.
#[derive(Clone, Debug)]
pub struct TrafficVehicles {
    traffic: Traffic,
    dt: f32,
    models: BTreeMap<ArchetypeId, TrafficModel>,
    runs: BTreeMap<AgentId, Run>,
    /// Vehicle models a warning was given for.
    warned: BTreeSet<AssetId>,
    // Scratch.
    road: Road,
    gone: Vec<AgentId>,
}

impl Resource for TrafficVehicles {}

impl TrafficVehicles {
    /// `tick_hz` is the world's tick, the same as physics'. Members of kind
    /// [`AgentKind::Vehicle`] whose archetype is in `models` are traffic. Refuses a driver out of
    /// range.
    pub fn new(
        tick_hz: u32,
        models: BTreeMap<ArchetypeId, TrafficModel>,
    ) -> Result<Self, PopulationError> {
        check_tick_hz(tick_hz)?;
        for (archetype, model) in &models {
            for (name, value, least, most) in model.driver.ranges() {
                if !(least..=most).contains(&value) {
                    return Err(PopulationError::Invalid(format!(
                        "traffic model of {archetype:?}: driver.{name} {value} is not {least} to {most}"
                    )));
                }
            }
        }
        Ok(Self {
            traffic: Traffic::new(tick_hz)?,
            dt: 1.0 / tick_hz as f32,
            models,
            runs: BTreeMap::new(),
            warned: BTreeSet::new(),
            road: Road::default(),
            gone: Vec::new(),
        })
    }

    pub fn flow(&self) -> &TrafficFlow {
        &self.traffic.flow
    }

    pub fn signals(&self) -> &TrafficController {
        &self.traffic.signals
    }

    pub fn signals_mut(&mut self) -> &mut TrafficController {
        &mut self.traffic.signals
    }

    /// Whether this member gets a car, or nothing.
    pub(crate) fn drives(&self, agent: &VirtualAgent) -> bool {
        agent.kind == AgentKind::Vehicle && self.models.contains_key(&agent.archetype)
    }

    /// A tick of the signals and the cars, and what it makes of the vehicles' paths.
    pub(crate) fn step(&mut self, world: &mut World, live: &LiveMembers, lanes: &mut LaneGraph) {
        self.let_go(world, live);
        self.traffic.step(lanes);
        let Self {
            traffic,
            runs,
            road,
            dt,
            ..
        } = self;
        for (id, run) in runs.iter_mut() {
            let Some(entity) = live.entity(*id) else {
                continue;
            };
            if !run.lost && !drive(world, entity, *id, run, traffic, lanes, road, *dt) {
                traffic.flow.remove(*id);
                run.lost = true;
            }
            if run.lost {
                stand(world, entity);
            }
            if (run.lost || traffic.flow.at_end().binary_search(id).is_ok())
                && let Some(path) = world.get::<KinematicPath>(entity)
            {
                run.rear = back_along(path, run.length_m - run.overhang_m).unwrap_or(run.rear);
            }
        }
    }

    /// Every car stands: there are no lanes this tick.
    pub(crate) fn stand(&mut self, world: &mut World, live: &LiveMembers) {
        self.let_go(world, live);
        for id in self.runs.keys() {
            if let Some(entity) = live.entity(*id) {
                stand(world, entity);
            }
        }
    }

    /// Lets go of the cars whose entity is gone or is the game's now.
    fn let_go(&mut self, world: &mut World, live: &LiveMembers) {
        self.gone.clear();
        for id in self.runs.keys() {
            let entity = live.entity(*id);
            let ours = entity.is_some_and(|e| {
                let vehicle = world.get::<Vehicle>(e);
                world.get::<PopulationMember>(e).is_some()
                    && world.get::<KinematicPath>(e).is_some()
                    && vehicle.is_some_and(|v| v.fidelity == Fidelity::Kinematic)
            });
            if !ours {
                self.gone.push(*id);
                if let Some(entity) = entity {
                    // Or it would drive off by itself when the game is done with it.
                    let _ = world.remove::<KinematicPath>(entity);
                }
            }
        }
        while let Some(id) = self.gone.pop() {
            self.forget(id);
        }
    }

    /// The car is no longer one of these.
    pub(crate) fn forget(&mut self, id: AgentId) {
        self.traffic.flow.remove(id);
        self.runs.remove(&id);
    }

    /// The cars that are to go as soon as nobody sees either end of them, ascending, each with
    /// where its tail is: those at the end of the road, and those whose road went.
    pub(crate) fn leaving(&self) -> Vec<(AgentId, WorldPos)> {
        let at_end = self.traffic.flow.at_end();
        let leaves = |(id, run): (&AgentId, &Run)| {
            (run.lost || at_end.binary_search(id).is_ok()).then_some((*id, run.rear))
        };
        self.runs.iter().filter_map(leaves).collect()
    }

    /// Puts a member's car on the lane nearest to `pos`. None if there is no lane, no room, or
    /// no place there that is hidden and far enough off.
    pub(crate) fn come(
        &mut self,
        world: &World,
        lanes: &LaneGraph,
        sources: &[TierSource],
        rules: &TierRules,
        agent: &VirtualAgent,
        pos: WorldPos,
    ) -> Option<NewCar> {
        if agent.flags.contains(VirtualFlags::PARKED) {
            return None;
        }
        let model = *self.models.get(&agent.archetype)?;
        let desc = self.desc(world, model.vehicle)?;
        let [_, half_height, half_length] = desc.chassis.half_extents_m;
        let length_m = 2.0 * half_length;

        let (id, offset_m) =
            lanes.nearest_lane(pos, Vec3::ZERO, LaneKindMask::of(LaneKind::Car))?;
        let lane = lanes.lane(id)?;
        let is_car = |to| lanes.lane(to).is_some_and(|l| l.kind() == LaneKind::Car);
        let last_m = lane.length_m() - AHEAD_M;
        if lane.point_at(offset_m).distance(pos) > LANE_WITHIN_M
            || last_m < length_m + BEHIND_M
            || !lanes.successors(id).iter().any(|c| is_car(c.to))
        {
            return None;
        }
        let s_m = offset_m.max(length_m + BEHIND_M).min(last_m);
        let (front, forward) = (lane.point_at(s_m), lane.direction_at(s_m));
        let rear = lane.point_at(s_m - length_m);
        if ![front, rear].iter().all(|at| unseen(sources, rules, *at)) {
            return None;
        }
        let stops_mps = STOPS_WELL * stopping_speed(lane.length_m() - s_m);
        let wants_mps = wanted_mps(&model.driver, lane.speed_limit_mps());
        let mut car = TrafficCar {
            id: agent.id,
            seed: agent.seed,
            lane: id,
            s_m,
            speed_mps: wants_mps.min(stops_mps),
            length_m,
            driver: model.driver,
        };
        let flow = &mut self.traffic.flow;
        if flow.insert(lanes, car.clone()).is_err() {
            car.speed_mps = 0.0;
            flow.insert(lanes, car.clone()).ok()?;
        }

        let axle_m = desc.axles.first().map_or(-half_length, |a| a.position[2]);
        let mut run = Run {
            key: RoadKey::default(),
            begins_m: 0.0,
            stretch: 1.0,
            overhang_m: (half_length + axle_m).max(0.0),
            length_m,
            rear,
            lost: false,
        };
        let Some(path) = path_of(
            &mut run,
            &self.traffic,
            lanes,
            agent.id,
            &mut self.road,
            self.dt,
        ) else {
            self.traffic.flow.remove(agent.id);
            return None;
        };
        self.runs.insert(agent.id, run);
        // `vehicles.follow` puts it on its path this tick; until then it is about there.
        let middle = front.offset(forward * -half_length + Vec3::Y * half_height);
        let mut spawn = VehicleSpawn {
            rotation: Quat::from_axis_angle(Vec3::Y, det::atan2(-forward.x, -forward.z))
                .normalize_or_identity(),
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(model.vehicle, middle)
        };
        spawn.velocity.linear = forward * car.speed_mps;
        Some(NewCar {
            spawn,
            path,
            pos: front,
        })
    }

    /// The description of a model a car can have, or a warning, once.
    fn desc(&mut self, world: &World, id: AssetId) -> Option<std::sync::Arc<VehicleDesc>> {
        let models = world.resource::<VehicleModels>();
        let desc = models.and_then(|m| m.get(id)).map(VehicleModel::desc);
        let fits = |d: &&std::sync::Arc<VehicleDesc>| {
            crate::traffic::CAR_LENGTH_M.contains(&(2.0 * d.chassis.half_extents_m[2]))
        };
        let found = desc.filter(fits).cloned();
        if found.is_none() && self.warned.insert(id) {
            let why = match desc {
                None => "is not loaded",
                Some(_) => "is not 1 to 25 m long",
            };
            tracing::warn!("traffic: vehicle model {id:?} {why}, so its members get no car");
        }
        found
    }
}

fn stand(world: &mut World, entity: Entity) {
    if let Some(path) = world.get_mut::<KinematicPath>(entity) {
        path.speed_mps = 0.0;
    }
}

/// Gives a car's path the speed that takes it to where the flow has it, and a new path when its
/// road has changed. False when the flow has lost it, or no path can be made.
#[allow(clippy::too_many_arguments)]
fn drive(
    world: &mut World,
    entity: Entity,
    id: AgentId,
    run: &mut Run,
    traffic: &Traffic,
    lanes: &LaneGraph,
    road: &mut Road,
    dt: f32,
) -> bool {
    let (Some((key, s_m, _)), Some(pose)) = (traffic.flow.place(id), traffic.flow.pose(lanes, id))
    else {
        return false;
    };
    let fresh = if key == run.key {
        None
    } else {
        match path_of(run, traffic, lanes, id, road, dt) {
            None => return false,
            path => path,
        }
    };
    if let Some(path) = world.get_mut::<KinematicPath>(entity) {
        match fresh {
            Some(fresh) => *path = fresh,
            None => path.speed_mps = speed_to(path, run.axle_m(s_m), dt),
        }
    }
    if let Some(at) = world.get_mut::<MemberPose>(entity) {
        at.pos = pose.pos;
    }
    true
}

/// The place `back_m` behind the front axle on its path, or the path's first point.
fn back_along(path: &KinematicPath, back_m: f32) -> Option<WorldPos> {
    let mut left_m = (path.travelled_m() - back_m).max(0.0);
    let mut points = path.points();
    let mut last = points.next()?;
    for point in points {
        let step = point.relative_to(last);
        let step_m = step.length();
        if left_m <= step_m {
            return Some(last.offset(step * (left_m / step_m)));
        }
        left_m -= step_m;
        last = point;
    }
    Some(last)
}

fn speed_to(path: &KinematicPath, axle_m: f32, dt: f32) -> f32 {
    ((axle_m - path.travelled_m()) / dt).max(0.0)
}

/// A path along a car's road as it is now, behind the car's place by what it moved this tick.
/// Writes how the flow's places lie on it to `run`.
fn path_of(
    run: &mut Run,
    traffic: &Traffic,
    lanes: &LaneGraph,
    id: AgentId,
    road: &mut Road,
    dt: f32,
) -> Option<KinematicPath> {
    let (key, s_m, moved_m) = traffic.flow.place(id)?;
    if !traffic.flow.road(lanes, id, road) {
        return None;
    }
    // Where the pieces meet two points are one, or nearly.
    let (front, next) = (road.front, road.next);
    let (mut length, mut begins, mut ends) = (0.0f32, 0.0, 0.0);
    let (mut kept, mut last) = (0, None::<WorldPos>);
    for i in 0..road.points.len() {
        if i == front {
            begins = length;
        }
        if i == next {
            ends = length;
        }
        let point = road.points[i];
        if let Some(last) = last {
            let step = point.relative_to(last);
            if (step.x * step.x + step.z * step.z).sqrt() < LEAST_STEP_M {
                continue;
            }
            length += step.length();
        }
        road.points[kept] = point;
        kept += 1;
        last = Some(point);
    }
    if next == road.points.len() {
        ends = length;
    }
    run.key = key;
    run.begins_m = begins;
    run.stretch = (ends - begins) / road.piece_m.max(LEAST_STEP_M);
    let axle_m = run.axle_m(s_m);
    let path = KinematicPath::new(&road.points[..kept], 0.0).ok()?;
    let mut path = path.starting_at(axle_m - moved_m);
    path.speed_mps = speed_to(&path, axle_m, dt);
    Some(path)
}
