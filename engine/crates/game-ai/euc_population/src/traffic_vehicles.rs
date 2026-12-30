//! The cars of [`TrafficFlow`] as real vehicles (module spec, "Traffic"; POP-13). The flow holds
//! each car's place; its [`KinematicPath`] is only how the vehicle is drawn along the road, at
//! the speed that takes its front axle to that place by the end of the tick.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_ecs::{Entity, Resource, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneId, LaneKind, LaneKindMask};
use euc_vehicles::{
    can_follow_path, give_path_body, leave_path, take_path_body, Fidelity, KinematicPath, Vehicle,
    VehicleDesc, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn,
};

use crate::crashes::{strikes, Striker};
use crate::lane_change::needs;
use crate::parked_cars::{ground_m, BODIES_PER_TICK, BODY_GOES_M, BODY_M, NEARER_M};
use crate::road_users::{RoadUser, RoadUsers, Vehicles};
use crate::tiers::unseen;
use crate::traffic::{
    check_tick_hz, stopping_speed, to_change_m, wanted_mps, way_out, FromKerb, Road, RoadKey,
    CAR_WIDTH_M,
};
use crate::trips::Order;
use crate::{
    AgentId, AgentKind, ArchetypeId, CarTrip, DriverParams, LiveMembers, MemberPose, ParkedCars,
    PopulationError, PopulationMember, PopulationSources, PopulationTiers, TierRules, TierSource,
    Traffic, TrafficCar, TrafficController, TrafficFlow, VirtualAgent, VirtualAgentStore,
    VirtualFlags, VirtualMotion,
};

/// Traffic members that come alive in one tick at most, and those that try to. A try looks at
/// every lane and every car.
pub(crate) const COMES_PER_TICK: u32 = 4;
pub(crate) const TRIES_PER_TICK: usize = 4;
/// A member further from every lane than this gets no car.
const LANE_WITHIN_M: f64 = 12.0;
/// Pieces of lane too short for a car that it passes over to come on the next.
const SHORT_PIECES: usize = 3;
/// The least a new car leaves of its lane behind it and in front of it.
const BEHIND_M: f32 = 0.5;
const AHEAD_M: f32 = 1.0;
/// The share of the speed that would just stop by the lane's end, or where it has to change out
/// of the lane, at which a car comes in.
const STOPS_WELL: f32 = 0.95;
/// Ticks between two looks at which cars are near enough for a body.
const LOOK_TICKS: u64 = 2;
/// How long a car whose place refused it a body waits before it asks again, in s.
const REFUSED_S: f32 = 0.5;
/// How long a car stays where it crashed, though nobody looks, in s.
const WRECK_S: f32 = 60.0;
/// A wreck this far below its crash has fallen, and goes at once when nobody looks. Less than how
/// far from a lane a record may be to have a car.
const FALLEN_M: f64 = 10.0;
/// Ticks between two looks at whether a car is too broken to drive on.
const BROKEN_TICKS: u64 = 30;
/// Points of a path this close along the ground are one.
const LEAST_STEP_M: f32 = 0.05;

/// What a traffic member drives, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficModel {
    /// In [`VehicleModels`]. Its length is twice `chassis.half_extents_m[2]`, 1 to 25 m.
    pub vehicle: AssetId,
    pub driver: DriverParams,
}

/// A car that crashed. It is a member still, and no traffic.
#[derive(Clone, Copy, Debug)]
struct Wreck {
    /// The tick of its crash.
    since: u64,
    /// How high it was then.
    height_m: f64,
    /// Where its tail is.
    rear: WorldPos,
    /// It fell, off an edge or because there is no ground any more. Its last place stays.
    fell: bool,
}

/// A live car.
#[derive(Clone, Copy, Debug)]
struct Run {
    key: RoadKey,
    /// Places on the piece its front is on, as the flow counts them and on its path: where the
    /// piece begins, where a change of lanes begins and ends, and where the piece ends. Between
    /// two of them the path is evenly longer or shorter.
    places: [(f32, f32); 4],
    /// From its nose back to its front axle.
    overhang_m: f32,
    length_m: f32,
    /// Where its front is.
    pos: WorldPos,
    /// About where its middle is: straight back from its front, which in a bend is a little off.
    middle: WorldPos,
    /// Where its tail is; kept up only while it is to go.
    rear: WorldPos,
    /// Its vehicle has a body, which its path moves.
    has_body: bool,
    /// Its place refused it one. It does not ask again before this tick.
    asks_from: u64,
    /// The road under it went. It stands where it is until it can go unseen.
    lost: bool,
    /// There are too many: it drives on, and goes when it can go unseen.
    leaves: bool,
    /// The errand of its record that it was told of, by its number.
    errand: u32,
}

impl Run {
    /// How far along its path the front axle is when the front is `s_m` along its piece.
    fn axle_m(&self, s_m: f32) -> f32 {
        let mut parts = self.places.windows(2);
        let part = parts.find(|part| s_m <= part[1].0 && part[0].0 < part[1].0);
        let [from, to] = part.map_or([self.places[0], self.places[3]], |part| [part[0], part[1]]);
        let stretch = (to.1 - from.1) / (to.0 - from.0).max(LEAST_STEP_M);
        (from.1 + (s_m - from.0) * stretch - self.overhang_m).max(0.0)
    }
}

/// Who is to have a car.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewDriver {
    pub id: AgentId,
    pub seed: u64,
    pub archetype: ArchetypeId,
}

/// Who may see a car come.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Onlookers<'a> {
    pub sources: &'a [TierSource],
    pub rules: &'a TierRules,
}

impl Onlookers<'_> {
    pub(crate) fn unseen(&self, pos: WorldPos) -> bool {
        unseen(self.sources, self.rules, pos)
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
    /// The most cars with a body, round all sources together. Those near a source have one, which
    /// people, shots and other vehicles meet; 0 for none.
    pub max_bodies: u32,
    /// How many have one.
    bodies: u32,
    ticks: u64,
    traffic: Traffic,
    dt: f32,
    models: BTreeMap<ArchetypeId, TrafficModel>,
    runs: BTreeMap<AgentId, Run>,
    /// Vehicle models a warning was given for.
    warned: BTreeSet<AssetId>,
    // Scratch.
    road: Road,
    gone: Vec<AgentId>,
    vehicles: Vehicles,
    /// The entities of the cars.
    own: Vec<u64>,
    users: Vec<RoadUser>,
    /// Those of them that may strike a car.
    strikers: Vec<Striker>,
    /// The cars that are struck in this tick, or too broken to drive on.
    struck: Vec<(AgentId, Entity, RoadUser)>,
    /// Cars that crashed and that nobody has taken away.
    wrecks: BTreeMap<AgentId, Wreck>,
    /// Those of this tick, of whom the game is not told yet.
    crashed: Vec<AgentId>,
    /// How often members had been sent somewhere when the records were last looked at.
    sent: u64,
    /// Where the sources are and soon will be.
    places: Vec<WorldPos>,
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
            max_bodies: 64,
            bodies: 0,
            ticks: 0,
            traffic: Traffic::new(tick_hz)?,
            dt: 1.0 / tick_hz as f32,
            models,
            runs: BTreeMap::new(),
            warned: BTreeSet::new(),
            road: Road::default(),
            gone: Vec::new(),
            vehicles: Vehicles::default(),
            own: Vec::new(),
            users: Vec::new(),
            strikers: Vec::new(),
            struck: Vec::new(),
            wrecks: BTreeMap::new(),
            crashed: Vec::new(),
            sent: 0,
            places: Vec::new(),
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

    /// [`TrafficFlow::measure_congestion`].
    pub fn measure_congestion(&mut self, on: bool) {
        self.traffic.flow.measure_congestion(on);
    }

    /// [`TrafficFlow::set_delay`].
    pub fn set_delay(&mut self, lane: LaneId, seconds: f32) {
        self.traffic.flow.set_delay(lane, seconds);
    }

    /// How many cars have a body now.
    pub fn bodies(&self) -> u32 {
        self.bodies
    }

    /// Whether this member gets a car, or nothing.
    pub(crate) fn drives(&self, agent: &VirtualAgent) -> bool {
        agent.kind == AgentKind::Vehicle && self.models.contains_key(&agent.archetype)
    }

    /// A tick of the signals and the cars, and what it makes of the vehicles' paths.
    pub(crate) fn step(&mut self, world: &mut World, live: &LiveMembers, lanes: &mut LaneGraph) {
        self.let_go(world, live);
        self.find_road_users(world);
        self.find_crashes(world, live);
        self.keep_wrecks(world, live);
        self.read_errands(world, lanes);
        self.traffic.flow.set_road_users(&self.users);
        self.traffic.step(lanes);
        self.find_kerbs(world, lanes);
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
            if (run.lost || run.leaves || is_done(&traffic.flow, *id))
                && let Some(path) = world.get::<KinematicPath>(entity)
            {
                run.rear = back_along(path, run.length_m - run.overhang_m).unwrap_or(run.rear);
            }
        }
        self.ticks += 1;
        if self.ticks.is_multiple_of(LOOK_TICKS) || self.bodies > self.max_bodies {
            self.bodies_go(world, live);
            self.bodies_come(world, live);
        }
    }

    /// One car a tick that is to stop near looks for a place at the kerb.
    fn find_kerbs(&mut self, world: &World, lanes: &LaneGraph) {
        let flow = &mut self.traffic.flow;
        let Some(parked) = world.resource::<ParkedCars>() else {
            flow.set_kerbs(&[]);
            return;
        };
        flow.set_kerbs(parked.kerbs());
        if let Some((id, looks)) = flow.looks_for_kerb(lanes)
            && let Some(place) = parked.place_at_kerb(lanes, &looks, &self.users, flow)
        {
            flow.comes_to(id, place);
        }
    }

    /// Sends the cars whose records were sent somewhere since the last look.
    fn read_errands(&mut self, world: &World, lanes: &LaneGraph) {
        let Some(store) = world.resource::<VirtualAgentStore>() else {
            return;
        };
        if self.sent == store.sent() {
            return;
        }
        self.sent = store.sent();
        let tick_hz = self.tick_hz();
        for (id, run) in &mut self.runs {
            if let Some(agent) = store.get(*id).filter(|agent| agent.cursor != run.errand) {
                run.errand = agent.cursor;
                run.leaves = false;
                self.traffic
                    .flow
                    .set_trip(lanes, *id, order_of(&agent, tick_hz));
            }
        }
    }

    /// Where a car is driving to, if it is on a trip.
    pub fn trip(&self, id: AgentId) -> Option<CarTrip> {
        self.traffic.flow.trip(id)
    }

    /// Takes the bodies of the cars that are far from every source, and of the furthest where
    /// there are more than may be.
    fn bodies_go(&mut self, world: &mut World, live: &LiveMembers) {
        self.places.clear();
        if let (Some(tiers), Some(sources)) = (
            world.resource::<PopulationTiers>(),
            world.resource::<PopulationSources>(),
        ) {
            let all = sources.0.iter().flat_map(|s| s.places(&tiers.rules));
            self.places
                .extend(all.filter(|at| at.0.x.is_finite() && at.0.z.is_finite()));
        }
        if self.bodies == 0 {
            return;
        }
        for (id, run) in &mut self.runs {
            if run.has_body && ground_m(&self.places, run.pos) > BODY_GOES_M {
                take_body(world, live, *id, run, &mut self.bodies);
            }
        }
        while self.bodies > self.max_bodies {
            let Some((_, id)) = self.furthest_body() else {
                return;
            };
            self.take_body_of(world, live, id);
        }
    }

    /// The car with a body that is furthest from every source, and how far.
    fn furthest_body(&self) -> Option<(f64, AgentId)> {
        let with = self.runs.iter().filter(|(_, run)| run.has_body);
        with.map(|(id, run)| (ground_m(&self.places, run.pos), *id))
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    fn take_body_of(&mut self, world: &mut World, live: &LiveMembers, id: AgentId) {
        if let Some(run) = self.runs.get_mut(&id) {
            take_body(world, live, id, run, &mut self.bodies);
        }
    }

    /// The nearest cars without a body ask for theirs. The flow knows nothing of it.
    fn bodies_come(&mut self, world: &mut World, live: &LiveMembers) {
        if self.places.is_empty() || self.max_bodies == 0 {
            return;
        }
        let mut nearest: [Option<(f64, AgentId)>; BODIES_PER_TICK] = [None; BODIES_PER_TICK];
        for (id, run) in &self.runs {
            if run.has_body || run.asks_from > self.ticks {
                continue;
            }
            let far_m = ground_m(&self.places, run.pos);
            let last = nearest[BODIES_PER_TICK - 1];
            if far_m > BODY_M || last.is_some_and(|last| last.0 <= far_m) {
                continue;
            }
            nearest[BODIES_PER_TICK - 1] = Some((far_m, *id));
            nearest.sort_unstable_by(|a, b| {
                let far = |of: &Option<(f64, AgentId)>| of.map_or(f64::INFINITY, |of| of.0);
                far(a).total_cmp(&far(b))
            });
        }
        for (far_m, id) in nearest.into_iter().flatten() {
            let mut gives_way = None;
            if self.bodies >= self.max_bodies {
                match self.furthest_body() {
                    Some((other_m, other)) if other_m > far_m + NEARER_M => {
                        gives_way = Some(other);
                    }
                    _ => return,
                }
            }
            let given = live
                .entity(id)
                .is_some_and(|entity| give_path_body(world, entity).is_ok());
            let Some(run) = self.runs.get_mut(&id) else {
                continue;
            };
            run.has_body = given;
            if !given {
                run.asks_from = self.ticks + (REFUSED_S / self.dt).round() as u64;
                continue;
            }
            self.bodies += 1;
            // Only now, for the place could have refused.
            if let Some(other) = gives_way {
                self.take_body_of(world, live, other);
            }
        }
    }

    /// Every vehicle that is neither one of these nor a parked car in its spot, and whom the game
    /// names.
    fn find_road_users(&mut self, world: &mut World) {
        let vehicles = self.vehicles.of(world);
        self.users.clear();
        self.strikers.clear();
        let world = &*world;
        if let Some(models) = world.resource::<VehicleModels>() {
            let parked = world.resource::<ParkedCars>();
            let parked = parked.filter(|parked| parked.has_bodies());
            // Mostly there are no others, and to see that takes no look at each.
            let is_all = parked.is_none() && vehicles.iter(world).count() == self.own.len();
            if !is_all {
                self.own.sort_unstable();
            }
            for (entity, vehicle) in vehicles.iter(world).take_while(|_| !is_all) {
                if self.own.binary_search(&entity.to_bits()).is_err()
                    && !parked.is_some_and(|parked| parked.has(entity))
                {
                    let Some(other) = striker(world, models, entity, vehicle, self.dt) else {
                        continue;
                    };
                    self.users.push(other.user);
                    if vehicle.fidelity != Fidelity::Kinematic {
                        self.strikers.push(other);
                    }
                }
            }
        }
        if let Some(named) = world.resource::<RoadUsers>() {
            self.users.extend_from_slice(&named.0);
        }
    }

    /// Lets the cars go that something is about to strike, and those that are too broken to drive on.
    /// They brake, and the others see them in the road from this tick on.
    fn find_crashes(&mut self, world: &mut World, live: &LiveMembers) {
        let looks_at_all = self.ticks.is_multiple_of(BROKEN_TICKS);
        if self.bodies == 0 || (self.strikers.is_empty() && !looks_at_all) {
            return;
        }
        self.struck.clear();
        if let Some(models) = world.resource::<VehicleModels>() {
            let world = &*world;
            let having = self.runs.iter().filter(|(_, run)| run.has_body);
            for (id, run) in having {
                let find = || {
                    let entity = live.entity(*id)?;
                    Some((entity, car_box(world, models, entity, self.dt)?))
                };
                let mut found = None;
                let mut strikers = self.strikers.iter();
                let is_struck = strikers.any(|by| {
                    by.may_reach(run.middle, run.length_m)
                        && found
                            .get_or_insert_with(find)
                            .is_some_and(|(_, car)| strikes(&car, by, self.dt))
                });
                if !is_struck && !looks_at_all {
                    continue;
                }
                if let Some((entity, car)) = found.unwrap_or_else(find)
                    && (is_struck || !can_follow_path(world, entity))
                {
                    self.struck.push((*id, entity, car.user));
                }
            }
        }
        let struck = std::mem::take(&mut self.struck);
        for (id, entity, car) in &struck {
            let brakes = VehicleInput {
                brake: 1.0,
                ..VehicleInput::default()
            };
            // One that cannot stand on its wheels here drives on as it did.
            if leave_path(world, *entity, brakes).is_ok() {
                self.crashed.push(*id);
                self.users.push(*car);
                self.forget(*id);
                let wreck = Wreck {
                    since: self.ticks,
                    height_m: car.pos.0.y,
                    rear: car.pos.offset(-car.ahead),
                    fell: false,
                };
                self.wrecks.insert(*id, wreck);
            }
        }
        self.struck = struck;
    }

    /// Follows where the wrecks are, until the game has them or population takes them away.
    fn keep_wrecks(&mut self, world: &mut World, live: &LiveMembers) {
        self.wrecks.retain(|id, wreck| {
            let entity = live.entity(*id).filter(|entity| {
                world.get::<PopulationMember>(*entity).is_some()
                    && world.get::<KinematicPath>(*entity).is_none()
            });
            let car = entity.and_then(|entity| {
                let models = world.resource::<VehicleModels>()?;
                Some((entity, car_box(world, models, entity, self.dt)?.user))
            });
            let Some((entity, car)) = car else {
                return false;
            };
            // Its record must not be sent below the lanes, where it would never have a car again.
            wreck.fell |= car.pos.0.y < wreck.height_m - FALLEN_M;
            if wreck.fell {
                return true;
            }
            if let Some(at) = world.get_mut::<MemberPose>(entity) {
                at.pos = car.pos.offset(car.ahead);
            }
            wreck.rear = car.pos.offset(-car.ahead);
            true
        });
    }

    /// The cars that crashed in this tick, once.
    pub(crate) fn take_crashed(&mut self) -> Vec<AgentId> {
        std::mem::take(&mut self.crashed)
    }

    /// Every car stands: there are no lanes this tick.
    pub(crate) fn stand(&mut self, world: &mut World, live: &LiveMembers) {
        self.let_go(world, live);
        self.keep_wrecks(world, live);
        for id in self.runs.keys() {
            if let Some(entity) = live.entity(*id) {
                stand(world, entity);
            }
        }
    }

    /// Lets go of the cars whose entity is gone or is the game's now.
    fn let_go(&mut self, world: &mut World, live: &LiveMembers) {
        self.gone.clear();
        self.own.clear();
        for id in self.runs.keys() {
            let entity = live.entity(*id);
            let ours = entity.is_some_and(|e| {
                let vehicle = world.get::<Vehicle>(e);
                world.get::<PopulationMember>(e).is_some()
                    && world.get::<KinematicPath>(e).is_some()
                    && vehicle.is_some_and(|v| v.fidelity == Fidelity::Kinematic)
            });
            if ours {
                self.own.extend(entity.map(Entity::to_bits));
            } else {
                self.gone.push(*id);
                if let Some(entity) = entity {
                    // Or it would drive off by itself when the game is done with it.
                    let _ = world.remove::<KinematicPath>(entity);
                    take_path_body(world, entity);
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
        if self.runs.remove(&id).is_some_and(|run| run.has_body) {
            self.bodies -= 1;
        }
        self.wrecks.remove(&id);
    }

    /// The cars that are to go as soon as nobody sees either end of them, ascending, each with
    /// where its tail is: those at the end of the road, those whose road went, those that are too
    /// many, those shut in half way to or from the kerb, and those that crashed a while ago or fell.
    pub(crate) fn leaving(&self) -> Vec<(AgentId, WorldPos)> {
        let leaves = |(id, run): (&AgentId, &Run)| {
            let goes = run.lost || run.leaves || is_done(&self.traffic.flow, *id);
            goes.then_some((*id, run.rear))
        };
        let mut leaving: Vec<_> = self.runs.iter().filter_map(leaves).collect();
        let is_old =
            |wreck: &Wreck| wreck.fell || (self.ticks - wreck.since) as f32 * self.dt >= WRECK_S;
        let old = self.wrecks.iter().filter(|(_, wreck)| is_old(wreck));
        leaving.extend(old.map(|(id, wreck)| (*id, wreck.rear)));
        leaving.sort_unstable_by_key(|(id, _)| *id);
        leaving
    }

    /// Whether members of this archetype get a car.
    pub(crate) fn has_model(&self, archetype: ArchetypeId) -> bool {
        self.models.contains_key(&archetype)
    }

    /// Ticks a second.
    pub(crate) fn tick_hz(&self) -> f32 {
        1.0 / self.dt
    }

    /// These cars, ascending, are too many from now on, and no others.
    pub(crate) fn set_leaving(&mut self, leaving: &[AgentId]) {
        for (id, run) in &mut self.runs {
            run.leaves = leaving.binary_search(id).is_ok();
        }
    }

    /// Puts a member's car on the lane nearest to `pos`. None if there is no lane, no room, or
    /// no place there that is hidden and far enough off.
    pub(crate) fn come(
        &mut self,
        world: &World,
        lanes: &LaneGraph,
        onlookers: Onlookers,
        agent: &VirtualAgent,
        pos: WorldPos,
    ) -> Option<NewCar> {
        if agent.flags.contains(VirtualFlags::PARKED) {
            return None;
        }
        let desc = self.desc(world, self.models.get(&agent.archetype)?.vehicle)?;
        let room_m = 2.0 * desc.chassis.half_extents_m[2] + BEHIND_M + AHEAD_M;
        let order = order_of(agent, self.tick_hz());
        let nearest = |heading: Vec3| {
            let at = lanes.nearest_lane(pos, heading, LaneKindMask::of(LaneKind::Car));
            at.filter(|(id, offset_m)| {
                let lane = lanes.lane(*id);
                lane.is_some_and(|l| l.point_at(*offset_m).distance(pos) <= LANE_WITHIN_M)
            })
        };
        // On the side of the street that goes the way of its trip, if there is one.
        let onward = order.and_then(|order| nearest(order.to.relative_to(pos)));
        let (mut id, mut offset_m) = onward.or_else(|| nearest(Vec3::ZERO))?;
        // A street is cut where the cells meet, and a piece can be too short for a car: then it
        // comes on the next one, or its record would wait there for good.
        for _ in 0..SHORT_PIECES {
            if lanes.lane(id)?.length_m() >= room_m {
                break;
            }
            (id, offset_m) = (
                lanes
                    .successors(id)
                    .iter()
                    .find(|c| is_car(lanes, c.to))?
                    .to,
                0.0,
            );
        }
        // In a lane that leads nowhere, too near its end to change any more, it would stand for
        // good: it comes on the lane that goes on beside it.
        while let Some(to) = way_out(lanes, id, offset_m, room_m) {
            offset_m *= lanes.lane(to)?.length_m() / lanes.lane(id)?.length_m();
            id = to;
        }
        let driver = NewDriver {
            id: agent.id,
            seed: agent.seed,
            archetype: agent.archetype,
        };
        let new = self.come_on(world, lanes, onlookers, driver, id, offset_m)?;
        if let Some(run) = self.runs.get_mut(&agent.id) {
            run.errand = agent.cursor;
        }
        self.traffic.flow.set_trip(lanes, agent.id, order);
        Some(new)
    }

    /// Puts a car on a lane with its front about `offset_m` along. None if the lane is too short
    /// or leads nowhere, or leaves no road to change out of it any more, if there is no room, or
    /// if either end of the car would be seen to come.
    pub(crate) fn come_on(
        &mut self,
        world: &World,
        lanes: &LaneGraph,
        onlookers: Onlookers,
        agent: NewDriver,
        id: LaneId,
        offset_m: f32,
    ) -> Option<NewCar> {
        let model = *self.models.get(&agent.archetype)?;
        let desc = self.desc(world, model.vehicle)?;
        let [half_width, half_height, half_length] = desc.chassis.half_extents_m;
        let length_m = 2.0 * half_length;

        let lane = lanes.lane(id)?;
        let last_m = lane.length_m() - AHEAD_M;
        if last_m < length_m + BEHIND_M {
            return None;
        }
        let s_m = offset_m.max(length_m + BEHIND_M).min(last_m);
        let (front, forward) = (lane.point_at(s_m), lane.direction_at(s_m));
        let rear = lane.point_at(s_m - length_m);
        if ![front, rear].iter().all(|at| onlookers.unseen(*at)) {
            return None;
        }
        // Most places are seen, so where the lane leads comes last.
        if !goes_on(lanes, id) {
            return None;
        }
        let stops_m = to_change_m(lanes, id, s_m, length_m).min(lane.length_m() - s_m);
        if stops_m < 0.0 {
            return None;
        }
        let stops_mps = STOPS_WELL * stopping_speed(stops_m);
        let wants_mps = wanted_mps(&model.driver, lane.speed_limit_mps());
        let mut car = TrafficCar {
            id: agent.id,
            seed: agent.seed,
            lane: id,
            s_m,
            speed_mps: wants_mps.min(stops_mps),
            length_m,
            width_m: (2.0 * half_width).clamp(*CAR_WIDTH_M.start(), *CAR_WIDTH_M.end()),
            driver: model.driver,
        };
        let flow = &mut self.traffic.flow;
        if flow.insert(lanes, car.clone()).is_err() {
            car.speed_mps = 0.0;
            flow.insert(lanes, car.clone()).ok()?;
        }

        let path = self.begins(lanes, &desc, agent.id, [front, rear], forward)?;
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

    /// The path of a car the flow has just taken, with its front and its rear here. None if there is none: then the
    /// flow does not have it any more.
    fn begins(
        &mut self,
        lanes: &LaneGraph,
        desc: &VehicleDesc,
        id: AgentId,
        [front, rear]: [WorldPos; 2],
        forward: Vec3,
    ) -> Option<KinematicPath> {
        let half_length = desc.chassis.half_extents_m[2];
        let length_m = 2.0 * half_length;
        let axle_m = desc.axles.first().map_or(-half_length, |a| a.position[2]);
        let mut run = Run {
            key: RoadKey::default(),
            places: [(0.0, 0.0); 4],
            overhang_m: (half_length + axle_m).max(0.0),
            length_m,
            pos: front,
            middle: front.offset(forward * -half_length),
            rear,
            has_body: false,
            asks_from: 0,
            lost: false,
            leaves: false,
            errand: 0,
        };
        let path = path_of(&mut run, &self.traffic, lanes, id, &mut self.road, self.dt);
        if path.is_some() {
            self.runs.insert(id, run);
        } else {
            self.traffic.flow.remove(id);
        }
        path
    }

    /// Which vehicle members of this archetype drive, and how.
    pub(crate) fn model(&self, archetype: ArchetypeId) -> Option<&TrafficModel> {
        self.models.get(&archetype)
    }

    /// Who is in the streets in this tick beside the traffic's own cars and the parked ones.
    pub(crate) fn road_users(&self) -> &[RoadUser] {
        &self.users
    }

    /// Whether one more car may have a body.
    pub(crate) fn has_room_for_a_body(&self) -> bool {
        self.bodies < self.max_bodies
    }

    /// Takes a parked car in that pulls out from this tick on, with its front and its rear
    /// here, and gives its path. None if there is none: then nothing has changed.
    pub(crate) fn joins(
        &mut self,
        lanes: &LaneGraph,
        desc: &VehicleDesc,
        car: FromKerb,
        ends: [WorldPos; 2],
        forward: Vec3,
    ) -> Option<KinematicPath> {
        let id = car.id();
        self.traffic.flow.joins(car);
        self.begins(lanes, desc, id, ends, forward)
    }

    /// The vehicle of a car that has just joined has a body that its path moves already.
    pub(crate) fn note_body(&mut self, id: AgentId) {
        if let Some(run) = self.runs.get_mut(&id).filter(|run| !run.has_body) {
            run.has_body = true;
            self.bodies += 1;
        }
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

/// Where a record's trip leads, if it is on one.
fn order_of(agent: &VirtualAgent, tick_hz: f32) -> Option<Order> {
    let VirtualMotion::Travel {
        to, dwell_ticks, ..
    } = agent.motion
    else {
        return None;
    };
    let stops = agent.flags.contains(VirtualFlags::STOPS);
    Some(Order {
        to,
        stands_s: stops.then_some(dwell_ticks as f32 / tick_hz),
    })
}

/// Whether a car stands at the end of the road, or somebody has long kept it from getting over to
/// the kerb or from it.
fn is_done(flow: &TrafficFlow, id: AgentId) -> bool {
    flow.at_end().binary_search(&id).is_ok() || flow.shut_in().binary_search(&id).is_ok()
}

/// Whether a car can drive on from a lane: from its end, or by the lane beside it.
pub(crate) fn goes_on(lanes: &LaneGraph, id: LaneId) -> bool {
    lanes.successors(id).iter().any(|c| is_car(lanes, c.to)) || needs(lanes, id).is_some()
}

fn is_car(lanes: &LaneGraph, id: LaneId) -> bool {
    lanes.lane(id).is_some_and(|l| l.kind() == LaneKind::Car)
}

/// A vehicle's box on the road, its speed and its mass.
fn striker(
    world: &World,
    models: &VehicleModels,
    entity: Entity,
    vehicle: &Vehicle,
    dt: f32,
) -> Option<Striker> {
    let desc = models.get(vehicle.model)?.desc();
    let user = RoadUser::vehicle(world, entity, desc)?;
    Some(Striker::new(user, desc.chassis.mass_kg, dt))
}

fn car_box(world: &World, models: &VehicleModels, entity: Entity, dt: f32) -> Option<Striker> {
    striker(world, models, entity, world.get::<Vehicle>(entity)?, dt)
}

fn take_body(world: &mut World, live: &LiveMembers, id: AgentId, run: &mut Run, bodies: &mut u32) {
    if let Some(entity) = live.entity(id) {
        take_path_body(world, entity);
    }
    if std::mem::take(&mut run.has_body) {
        *bodies -= 1;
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
    run.pos = pose.pos;
    run.middle = pose.pos.offset(pose.forward * (-0.5 * run.length_m));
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
    let mut change = road
        .change
        .map(|marks| marks.map(|(point, s_m)| (point, s_m, 0.0)));
    let (mut kept, mut last) = (0, None::<WorldPos>);
    for i in 0..road.points.len() {
        if i == front {
            begins = length;
        }
        if i == next {
            ends = length;
        }
        let point = road.points[i];
        for mark in change.iter_mut().flatten().filter(|mark| mark.0 == i) {
            // The piece's first point is where the one before it ends.
            let step_m = last.map_or(0.0, |last| point.relative_to(last).length());
            mark.2 = length + if i == front { 0.0 } else { step_m };
        }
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
    let (from, to) = ((0.0, begins), (road.piece_m, ends));
    run.places = match change {
        Some([a, b]) => [from, (a.1, a.2), (b.1, b.2), to],
        None => [from, from, from, to],
    };
    let axle_m = run.axle_m(s_m);
    let path = KinematicPath::new(&road.points[..kept], 0.0).ok()?;
    let mut path = path.starting_at(axle_m - moved_m);
    path.speed_mps = speed_to(&path, axle_m, dt);
    Some(path)
}
