//! Parked cars (module spec, "Density and spawning"; POP-17): what stands in the parking lanes
//! round the sources. All of them are on a list that a game draws; those near a source are vehicles
//! too, which stand still and sleep. What stands in a spot follows from the seed, the spot and the
//! hour, so the same car is back when the player is. Nobody comes or goes in view, unless it drives off
//! (POP-31): then it goes from the list to the traffic in one tick, with the entity it has.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, Resource, Without, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_nav::{Lane, LaneGraph, LaneId, LaneKey, LaneKind};
use euc_vehicles::{
    make_vehicle, spawn_standing_vehicle, take_path, vehicle_pose, Fidelity, KinematicPath,
    Vehicle, VehicleDamage, VehicleError, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn,
};

use crate::kerb::{sweeps_m, AtKerb, Looks, Place};
use crate::lane_change::next_piece;
use crate::leaving::{is_at as somebody_is_at, keeps, wishes_now, LeftSpots, Wishes};
use crate::parking::{
    draw, draw_after, fits, place_in, spots_of, whole_spots, widest_half_m, Spot, SpotKey, Strip,
    SPOT_M,
};
use crate::road_users::{RoadUser, Vehicles};
use crate::tiers::unseen;
use crate::traffic::{right_at, to_change_m, FromKerb, CAR_LENGTH_M, CAR_WIDTH_M, CREEP_M};
use crate::traffic_density::come_tier;
use crate::traffic_vehicles::{goes_on, Onlookers};
use crate::{
    ActivityRef, AgentId, AgentKind, ArchetypeId, ArchetypeRole, DensityInputs, DistrictMap,
    LiveMembers, MemberHooks, MemberPose, PopTier, PopulationMember, PopulationProfile,
    PopulationSources, PopulationStats, PopulationTables, PopulationTiers, TierRules, TierSource,
    TrafficCar, TrafficDensity, TrafficFlow, TrafficVehicles, VirtualAgent, VirtualAgentStore,
    VirtualFlags, VirtualSim,
};

/// Lanes whose spots are worked out in one tick at most.
const LANES_PER_TICK: usize = 2;
/// How often each lane has its turn, in s.
const TURN_S: f32 = 0.5;
/// A car this near a source is a vehicle, and one further than `BODY_GOES_M` is not.
pub(crate) const BODY_M: f64 = 80.0;
pub(crate) const BODY_GOES_M: f64 = 96.0;
/// Vehicles that come in one tick at most, or try to.
pub(crate) const BODIES_PER_TICK: usize = 2;
/// With as many vehicles as may be, a car takes the place of one that is this much further off.
pub(crate) const NEARER_M: f64 = 16.0;
/// How long a car whose place refused a vehicle waits before it asks again, in s.
const REFUSED_S: u64 = 2;
/// How far a parked car may be from where it was set down before it is somebody else's.
const MOVED_M: f32 = 0.25;
const TURNED_DEG: f32 = 3.0;
/// On a steep street it turns further while it settles, for this long, in s.
const SETTLES_DEG: f32 = 10.0;
const SETTLES_S: u64 = 3;
/// A vehicle that went off its place on the list by more than this takes the place with it when it
/// goes from an entity to the list again.
const LIST_OFF_M: f32 = 0.05;
const LIST_OFF_DEG: f32 = 1.0;
/// A car lane is beside a parking lane if both begin and end within this, and if their edges are
/// this near.
const SAME_END_M: f32 = 0.1;
const EDGE_TO_EDGE_M: f32 = 0.3;
/// One that drives off sweeps no further than over this many spots ahead.
const LOOKS_SPOTS: u32 = 3;
/// How long the spot of a car that went stays empty, in s, and how many are remembered.
const GONE_S: u64 = 20 * 60;
const MOST_GONE: usize = 256;

/// On the entity of a parked car. While it is there, population may take the car away unseen.
/// Remove it to keep the car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParkedCar {
    pub spot: SpotKey,
    pub archetype: ArchetypeId,
    pub appearance_seed: u64,
}

impl Component for ParkedCar {}

/// One parked car, near or far. A game draws those with no entity itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownCar {
    pub car: ParkedCar,
    pub vehicle: AssetId,
    /// Of the chassis' origin, as a vehicle's `WorldTransform`.
    pub pos: WorldPos,
    pub rotation: Quat,
    pub entity: Option<Entity>,
}

/// Counts of [`ParkedCars`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParkedStats {
    /// Spots of the loaded lanes.
    pub spots: u32,
    /// Cars on the list.
    pub shown: u32,
    /// Those of them that are vehicles.
    pub bodies: u32,
    /// Cars near enough to be one whose place refused it.
    pub without_ground: u32,
    /// Spots that stay empty for now because their car was moved, damaged or taken.
    pub gone: u32,
    /// Cars that drove off since the resource was made.
    pub drove_off: u32,
}

/// The parked cars round the sources, on the ticks of [`crate::population_tick_on_lanes`]. A
/// resource. It needs [`PopulationTables`] and [`DistrictMap`], and does nothing without them.
/// Traffic is not needed, but only with [`TrafficVehicles`] and [`TrafficDensity`] in the world do
/// cars drive off, as often as [`PopulationProfile::parked_leave_per_h`] says. It belongs to one
/// world and one lane graph: take it out or put another in its place, and the vehicles it has stay
/// behind.
#[derive(Clone, Debug, Default)]
pub struct ParkedCars {
    /// The most vehicles, round all sources together.
    pub max_bodies: u32,
    world_seed: u64,
    models: BTreeMap<ArchetypeId, AssetId>,
    /// Ticks it has done.
    ticks: u64,
    revision: u64,
    shown: Vec<ShownCar>,
    bodies: Vec<Body>,
    refused: Vec<(SpotKey, u64)>,
    /// The one gone longest first.
    gone: Vec<(SpotKey, u64)>,
    /// Those that wait to drive off, how many did, and from where.
    wishes: Wishes,
    drove_off: u32,
    left_spots: LeftSpots,
    /// Those that are not parked cars any more, to be cleared away.
    left: Vec<Entity>,
    others: Others,
    /// What [`TrafficFlow::left_kerb`] was when they were last looked at.
    left_kerb: u64,
    streets: Streets,
    /// Archetypes a warning was given for.
    warned: BTreeSet<ArchetypeId>,
    // Scratch.
    sources: Vec<TierSource>,
    places: Vec<WorldPos>,
    comes: Vec<ShownCar>,
    goes: Vec<SpotKey>,
}

impl Resource for ParkedCars {}

/// A parked car that may drive off in this tick.
struct Leaver {
    shown: ShownCar,
    /// Which of the bodies is its own.
    body: Option<usize>,
    id: AgentId,
    tier: PopTier,
    car: FromKerb,
    /// Of its front and its rear, and the way it faces.
    ends: [WorldPos; 2],
    forward: Vec3,
    /// Whether its district may have one more car. All else is as it must be.
    has_room: bool,
}

/// The entity of a car on the list, and where it was set down, or stood when it had settled.
#[derive(Clone, Copy, Debug)]
struct Body {
    spot: SpotKey,
    entity: Entity,
    pos: WorldPos,
    rotation: Quat,
    /// The tick at which it has settled, until then.
    settles: Option<u64>,
}

/// The vehicles that are neither traffic nor parked cars of the list: a spot that one reaches into
/// is not free.
#[derive(Clone, Debug, Default)]
struct Others {
    vehicles: Vehicles<Without<KinematicPath>>,
    found: Vec<RoadUser>,
}

impl Others {
    fn look(&mut self, world: &mut World, bodies: &[Body]) {
        let vehicles = self.vehicles.of(world);
        self.found.clear();
        let world = &*world;
        let Some(models) = world.resource::<VehicleModels>() else {
            return;
        };
        for (entity, vehicle) in vehicles.iter(world) {
            if !bodies.iter().any(|b| b.entity == entity) {
                let model = models.get(vehicle.model);
                let found = model.and_then(|m| RoadUser::vehicle(world, entity, m.desc()));
                self.found.extend(found);
            }
        }
    }

    fn are_in(&self, spot: &Spot, lane_width_m: f32) -> bool {
        let mut found = self.found.iter();
        found.any(|other| other.reaches_into(spot, lane_width_m))
    }
}

/// The parking lanes there are.
#[derive(Clone, Debug, Default)]
struct Streets {
    /// Of the graph when it was last looked at.
    revision: Option<u64>,
    /// By slot of the graph.
    known: Vec<Option<Known>>,
    /// By key, then by the first spot.
    parking: Vec<ParkingLane>,
    due: usize,
    /// The car lanes beside a parking lane, ascending.
    kerbs: Vec<LaneId>,
    // Scratch.
    new: Vec<Known>,
    strips: Vec<Strip>,
}

/// A loaded lane that a parked car could stand in or in the way of.
#[derive(Clone, Copy, Debug)]
struct Known {
    id: LaneId,
    key: LaneKey,
    kind: LaneKind,
    half_m: f32,
    bounds: Bounds,
}

#[derive(Clone, Debug)]
struct ParkingLane {
    id: LaneId,
    key: LaneKey,
    /// The first of its spots, and the one after the last.
    whole: (u32, u32),
    width_m: f32,
    bounds: Bounds,
    /// Whether a parking lane goes on at its entry and at its exit, or did.
    goes_on: [bool; 2],
    /// The car lane beside it, that goes the same way.
    car_lane: Option<LaneId>,
    /// Its spots are to be worked out.
    due: bool,
    spots: Vec<Spot>,
}

/// A box round a line, in m.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: [f64; 3],
    max: [f64; 3],
}

impl Bounds {
    fn of(lane: &Lane) -> Self {
        let mut found = Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for at in lane.points() {
            for (k, x) in [at.0.x, at.0.y, at.0.z].into_iter().enumerate() {
                found.min[k] = found.min[k].min(x);
                found.max[k] = found.max[k].max(x);
            }
        }
        found
    }

    fn within(&self, other: &Self, m: f64) -> bool {
        (0..3).all(|k| self.min[k] - m <= other.max[k] && other.min[k] - m <= self.max[k])
    }

    /// Over the ground.
    fn distance_m(&self, at: WorldPos) -> f64 {
        let off = |k: usize, x: f64| (self.min[k] - x).max(x - self.max[k]).max(0.0);
        let (x, z) = (off(0, at.0.x), off(2, at.0.z));
        (x * x + z * z).sqrt()
    }
}

impl Known {
    /// Whether a car in the lane `key` must keep clear of this one. Of two parking lanes in one
    /// place the first by key has it.
    fn is_in_the_way_of(&self, key: LaneKey) -> bool {
        match self.kind {
            LaneKind::Parking => self.key < key,
            kind => kind.road_group().is_some(),
        }
    }

    /// Both lie so near that a spot of one could be in the other.
    fn is_beside(&self, bounds: &Bounds, half_m: f32) -> bool {
        self.bounds
            .within(bounds, f64::from(self.half_m + half_m) + 1.0)
    }
}

impl Streets {
    /// Takes up the lanes that came and lets go of those that went.
    fn look(&mut self, lanes: &LaneGraph) {
        if self.revision == Some(lanes.revision()) {
            return;
        }
        self.revision = Some(lanes.revision());
        self.new.clear();
        let known = &mut self.known;
        for slot in known.iter_mut() {
            if slot.is_some_and(|k| lanes.lane(k.id).is_none()) {
                *slot = None;
            }
        }
        known.resize(lanes.slot_count().max(known.len()), None);
        self.parking.retain(|p| lanes.lane(p.id).is_some());
        for (id, lane) in lanes.lanes() {
            let slot = &mut known[id.slot() as usize];
            if slot.is_some() || lane.kind() == LaneKind::Sidewalk {
                continue;
            }
            let half_m = match lane.kind() {
                LaneKind::Parking => widest_half_m(lane.width_m()),
                _ => lane.width_m() / 2.0,
            };
            let new = Known {
                id,
                key: lane.key(),
                kind: lane.kind(),
                half_m,
                bounds: Bounds::of(lane),
            };
            *slot = Some(new);
            self.new.push(new);
        }
        // A new lane may lie over spots that were good.
        for lane in self.parking.iter_mut().filter(|lane| !lane.due) {
            let half_m = widest_half_m(lane.width_m);
            lane.due = self
                .new
                .iter()
                .any(|new| new.is_in_the_way_of(lane.key) && new.is_beside(&lane.bounds, half_m));
        }
        for new in self.new.iter().filter(|new| new.kind == LaneKind::Parking) {
            let Some(lane) = lanes.lane(new.id) else {
                continue;
            };
            self.parking.push(ParkingLane {
                id: new.id,
                key: new.key,
                whole: whole_spots(lane),
                width_m: lane.width_m(),
                bounds: new.bounds,
                goes_on: [false; 2],
                car_lane: None,
                due: true,
                spots: Vec::new(),
            });
        }
        // By id first, to find where each goes on.
        self.parking.sort_unstable_by_key(|p| p.id);
        for i in 0..self.parking.len() {
            for next in lanes.successors(self.parking[i].id) {
                let found = self.parking.binary_search_by_key(&next.to, |p| p.id);
                let Ok(k) = found else { continue };
                for (at, end) in [(i, 1), (k, 0)] {
                    let lane = &mut self.parking[at];
                    if !std::mem::replace(&mut lane.goes_on[end], true) {
                        lane.due = true;
                    }
                }
            }
        }
        self.parking
            .sort_unstable_by_key(|p| (p.key, p.whole, p.id));
        self.due = self.parking.iter().filter(|p| p.due).count();
        self.note_kerbs();
    }

    /// Works out the spots of the lanes that wait for it, those nearest a source first.
    fn make(&mut self, lanes: &LaneGraph, places: &[WorldPos]) {
        for _ in 0..LANES_PER_TICK.min(self.due) {
            let distance = |lane: &ParkingLane| nearest_m(places, |at| lane.bounds.distance_m(at));
            let waits = self.parking.iter().enumerate().filter(|(_, p)| p.due);
            let next = waits
                .map(|(i, lane)| (i, distance(lane)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((next, _)) = next else { break };
            self.due -= 1;
            self.parking[next].due = false;
            self.make_one(lanes, next);
            self.note_kerbs();
        }
    }

    fn note_kerbs(&mut self) {
        self.kerbs.clear();
        self.kerbs
            .extend(self.parking.iter().filter_map(|p| p.car_lane));
        self.kerbs.sort_unstable();
        self.kerbs.dedup();
    }

    fn make_one(&mut self, lanes: &LaneGraph, index: usize) {
        let own = &mut self.parking[index];
        own.spots.clear();
        own.car_lane = None;
        let Some(lane) = lanes.lane(own.id) else {
            return;
        };
        let half_m = widest_half_m(own.width_m);
        self.strips.clear();
        for other in self.known.iter().flatten() {
            // One written for both ways is two lanes in one place.
            let twin = LaneKey {
                reverse: false,
                ..own.key
            };
            if other.kind == LaneKind::Parking
                && own.key.reverse
                && other.key == twin
                && other.bounds.within(&own.bounds, 0.0)
            {
                return;
            }
            if !other.is_in_the_way_of(own.key) || !other.is_beside(&own.bounds, half_m) {
                continue;
            }
            let Some(other_lane) = lanes.lane(other.id) else {
                continue;
            };
            let mut from: Option<WorldPos> = None;
            for to in other_lane.points() {
                if let Some(from) = from {
                    self.strips.push(Strip {
                        from,
                        to,
                        half_m: other.half_m,
                    });
                }
                from = Some(to);
            }
        }
        spots_of(lane, own.goes_on, &self.strips, &mut own.spots);
        let cars = self.known.iter().flatten().filter(|other| {
            other.kind == LaneKind::Car
                && (other.key.road, other.key.reverse) == (own.key.road, own.key.reverse)
        });
        let mut beside = cars.filter(|other| {
            lanes
                .lane(other.id)
                .is_some_and(|other| is_beside(lane, other))
        });
        own.car_lane = beside.next().map(|other| other.id);
    }

    /// The spot with this key, and the width of its lane.
    fn spot(&self, key: SpotKey) -> Option<(&Spot, f32)> {
        let lane = self.lane_of(key)?;
        let at = lane.spots.binary_search_by_key(&key.index, |s| s.index);
        Some((&lane.spots[at.ok()?], lane.width_m))
    }

    /// The piece of lane that a spot is on.
    fn lane_of(&self, key: SpotKey) -> Option<&ParkingLane> {
        let after = self
            .parking
            .partition_point(|p| (p.key, p.whole.0) <= (key.lane, key.index));
        // Pieces with no whole spot have the number of the next one's first.
        let pieces = self.parking[..after].iter().rev();
        pieces
            .take_while(|p| p.key == key.lane)
            .find(|p| p.whole.1 > key.index)
    }
}

/// Whether a car lane lies along the whole of a parking lane, edge to edge.
fn is_beside(parking: &Lane, cars: &Lane) -> bool {
    let is_same = |a: f32, b: f32| (a - b).abs() <= SAME_END_M;
    let edges_m = (parking.width_m() + cars.width_m()) / 2.0;
    is_same(parking.s_entry_m(), cars.s_entry_m())
        && is_same(parking.s_exit_m(), cars.s_exit_m())
        && [0.0, 0.5, 1.0].iter().all(|share| {
            let at = parking.point_at(share * parking.length_m());
            (cars.project(at).1 - edges_m).abs() <= EDGE_TO_EDGE_M
        })
}

fn nearest_m(places: &[WorldPos], distance: impl Fn(WorldPos) -> f64) -> f64 {
    let all = places.iter().map(|at| distance(*at));
    all.fold(f64::INFINITY, f64::min)
}

/// Over the ground, as the tiers measure.
pub(crate) fn ground_m(places: &[WorldPos], pos: WorldPos) -> f64 {
    nearest_m(places, |at| {
        let (x, z) = (at.0.x - pos.0.x, at.0.z - pos.0.z);
        (x * x + z * z).sqrt()
    })
}

/// What the world says about its districts and its vehicles.
#[derive(Clone, Copy)]
struct City<'a> {
    tables: &'a PopulationTables,
    map: &'a DistrictMap,
    models: &'a VehicleModels,
    hour: f32,
    scale: f32,
}

impl City<'_> {
    /// The profile at a spot, and the share of the spots there that are taken.
    fn wants(&self, at: WorldPos) -> Option<(&PopulationProfile, f32)> {
        let district = self.tables.district_index(self.map.district_at(at))?;
        let profile = self.tables.profile_at(district);
        let scale = self.tables.districts()[district].density_scale * self.scale;
        Some((profile, profile.parked.at(self.hour) * scale))
    }
}

/// Where a vehicle's front and rear are.
fn ends(pos: WorldPos, rotation: Quat, model: Option<&VehicleModel>) -> [WorldPos; 2] {
    let half_m = model.map_or(SPOT_M / 2.0, |m| m.desc().chassis.half_extents_m[2]);
    let ahead = rotation.rotate(-Vec3::Z) * half_m;
    [pos.offset(ahead), pos.offset(-ahead)]
}

/// Who looks, and from where cars are counted near.
#[derive(Clone, Copy)]
struct Round<'a> {
    sources: &'a [TierSource],
    rules: &'a TierRules,
    /// Where the sources are and will be.
    places: &'a [WorldPos],
    hour: f32,
    scale: f32,
}

impl Round<'_> {
    fn unseen(&self, ends: [WorldPos; 2]) -> bool {
        ends.iter().all(|at| unseen(self.sources, self.rules, *at))
    }

    /// Nearer than where one comes.
    fn is_near(&self, pos: WorldPos) -> bool {
        ground_m(self.places, pos) <= self.rules.distances.minimal_m
    }

    /// Further than where one goes.
    fn is_far(&self, pos: WorldPos) -> bool {
        ground_m(self.places, pos) > self.rules.distances.minimal_m * (1.0 + self.rules.band)
    }
}

impl ParkedCars {
    /// Which vehicle each archetype is; one that is not here does not park. At most 64 are
    /// vehicles at a time. The same seed parks the same cars.
    pub fn new(world_seed: u64, models: BTreeMap<ArchetypeId, AssetId>) -> Self {
        Self {
            max_bodies: 64,
            world_seed,
            models,
            ..Self::default()
        }
    }

    /// The cars, ascending by spot.
    pub fn shown(&self) -> &[ShownCar] {
        &self.shown
    }

    /// Goes up when [`ParkedCars::shown`] changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn stats(&self) -> ParkedStats {
        ParkedStats {
            spots: self
                .streets
                .parking
                .iter()
                .map(|p| p.spots.len())
                .sum::<usize>() as u32,
            shown: self.shown.len() as u32,
            bodies: self.bodies.len() as u32,
            without_ground: self.refused.len() as u32,
            gone: self.gone.len() as u32,
            drove_off: self.drove_off,
        }
    }

    /// The car lanes that have a parking lane beside them, ascending.
    pub(crate) fn kerbs(&self) -> &[LaneId] {
        &self.streets.kerbs
    }

    /// The nearest free place at the kerb for a car of the traffic.
    pub(crate) fn place_at_kerb(
        &self,
        lanes: &LaneGraph,
        looks: &Looks,
        users: &[RoadUser],
        flow: &TrafficFlow,
    ) -> Option<Place> {
        let mut best: Option<(f64, Place)> = None;
        let (mut id, mut begins_m) = (looks.lane, -looks.s_m);
        while begins_m <= looks.most_m() {
            let car_lane = lanes.lane(id)?;
            for own in self.streets.parking.iter() {
                if own.car_lane != Some(id) {
                    continue;
                }
                let Some(lane) = lanes.lane(own.id) else {
                    continue;
                };
                let goes_up = lane.s_exit_m() > lane.s_entry_m();
                for three in own.spots.windows(3) {
                    if three[2].index != three[0].index + 2 {
                        continue;
                    }
                    let spots = if goes_up {
                        [&three[0], &three[1], &three[2]]
                    } else {
                        [&three[2], &three[1], &three[0]]
                    };
                    let place = Place::in_spots(
                        (own.id, lane),
                        (id, car_lane),
                        spots,
                        looks.size_m,
                        looks.out_m,
                    );
                    let Some(place) = place else { continue };
                    if !looks.may_take(&place, begins_m) {
                        continue;
                    }
                    // Of two on both sides of a street the one on the side it was sent to.
                    let off_m = ground_m(&[looks.to], lane.point_at(place.stands_m));
                    let is_free = |spot: &&Spot| {
                        let key = SpotKey {
                            lane: own.key,
                            index: spot.index,
                        };
                        self.find(key).is_err()
                            && !flow.holds(key)
                            && !users.iter().any(|u| u.reaches_into(spot, own.width_m))
                    };
                    if best.is_none_or(|(least_m, _)| off_m < least_m)
                        && to_change_m(lanes, id, place.out_m, looks.size_m[0]) >= 0.0
                        && spots.iter().all(is_free)
                    {
                        best = Some((off_m, place));
                    }
                }
            }
            begins_m += car_lane.length_m();
            match next_piece(lanes, id) {
                Some(next) => id = next,
                None => break,
            }
        }
        best.map(|(_, place)| place)
    }

    /// One tick. Without lanes the list stands still.
    pub(crate) fn step(
        &mut self,
        world: &mut World,
        lanes: Option<&LaneGraph>,
        hooks: &dyn MemberHooks,
    ) {
        // Nothing parks, and nothing did.
        if self.models.is_empty() && self.shown.is_empty() && self.left.is_empty() {
            return;
        }
        let (Some(tiers), Some(sources), Some(sim)) = (
            world.resource::<PopulationTiers>(),
            world.resource::<PopulationSources>(),
            world.resource::<VirtualSim>(),
        ) else {
            return;
        };
        if world.resource::<PopulationTables>().is_none()
            || world.resource::<DistrictMap>().is_none()
        {
            return;
        }
        let (rules, scale) = (tiers.rules, tiers.density_scale);
        let at = sources.0.first().map_or(WorldPos::ORIGIN, |s| s.pos);
        let inputs = DensityInputs::of_world(world, at, scale);
        let hz = u64::from(sim.config().tick_hz);
        let mut around = std::mem::take(&mut self.sources);
        let mut places = std::mem::take(&mut self.places);
        around.clear();
        around.extend_from_slice(&sources.0);
        places.clear();
        places.extend(
            around
                .iter()
                .flat_map(|s| s.places(&rules))
                .filter(|at| at.0.x.is_finite() && at.0.z.is_finite()),
        );
        let round = Round {
            sources: &around,
            rules: &rules,
            places: &places,
            hour: inputs.hour,
            scale: inputs.scale,
        };
        self.ticks += 1;
        let turns = ((hz as f32 * TURN_S).round() as u64).max(1);
        let turn = (self.ticks % turns) as usize;

        self.let_go(world, hz);
        if turn == 0 {
            self.clear_away(world, round, hooks);
        }
        let traffic = world.resource::<TrafficVehicles>();
        let left_kerb = traffic.map_or(0, |traffic| traffic.flow().left_kerb());
        if turn == 0 || self.left_kerb != left_kerb {
            self.left_kerb = left_kerb;
            self.others.look(world, &self.bodies);
        }
        if let Some(lanes) = lanes {
            self.bodies_go(world, round, hooks);
            self.bodies_come(world, round, hz, hooks);
            self.streets.look(lanes);
            self.streets.make(lanes, round.places);
            self.some_go(world, round, (turn, turns as usize), hz, hooks);
            self.some_come(world, round, (turn, turns as usize));
            self.one_drives_off(world, lanes, round, hz, hooks);
        }
        self.sources = around;
        self.places = places;
    }

    pub(crate) fn has_bodies(&self) -> bool {
        !self.bodies.is_empty()
    }

    /// Whether this is the vehicle of a car on the list.
    pub(crate) fn has(&self, entity: Entity) -> bool {
        self.bodies.iter().any(|body| body.entity == entity)
    }

    fn find(&self, spot: SpotKey) -> Result<usize, usize> {
        self.shown.binary_search_by_key(&spot, |s| s.car.spot)
    }

    /// Where the vehicle of a parked car stands, if it is as population left it.
    fn ours(world: &World, body: &Body) -> Option<(WorldPos, Quat)> {
        let reduced = |v: &Vehicle| v.fidelity == Fidelity::Reduced;
        let whole = world.get::<VehicleDamage>(body.entity);
        if !world.get::<Vehicle>(body.entity).is_some_and(reduced)
            || world.get::<ParkedCar>(body.entity).is_none()
            || !whole.is_none_or(VehicleDamage::is_whole)
        {
            return None;
        }
        let turned_deg = match body.settles {
            Some(_) => SETTLES_DEG,
            None => TURNED_DEG,
        };
        let pose = vehicle_pose(world, body.entity)?;
        is_at(pose, (body.pos, body.rotation), MOVED_M, turned_deg).then_some(pose)
    }

    /// Those that somebody moved, damaged or took are not parked cars any more.
    fn let_go(&mut self, world: &World, hz: u64) {
        let ticks = self.ticks;
        self.gone.retain(|(_, until)| *until > ticks);
        let mut i = 0;
        while i < self.bodies.len() {
            let body = self.bodies[i];
            if let Some((pos, rotation)) = Self::ours(world, &body) {
                if body.settles.is_some_and(|at| at <= ticks) {
                    self.bodies[i] = Body {
                        pos,
                        rotation,
                        settles: None,
                        ..body
                    };
                }
                i += 1;
                continue;
            }
            self.bodies.swap_remove(i);
            if let Ok(at) = self.find(body.spot) {
                self.shown.remove(at);
                self.revision += 1;
            }
            if self.gone.len() == MOST_GONE {
                self.gone.remove(0);
            }
            self.gone.push((body.spot, ticks + GONE_S * hz));
            if world.is_alive(body.entity) {
                self.left.push(body.entity);
            }
        }
    }

    /// Takes the cars away that somebody left, unseen and far from everybody.
    fn clear_away(&mut self, world: &mut World, round: Round, hooks: &dyn MemberHooks) {
        self.left.retain(|&entity| {
            let Some((pos, rotation)) = vehicle_pose(world, entity) else {
                return false;
            };
            let Some(car) = world.get::<ParkedCar>(entity).copied() else {
                // Somebody keeps it.
                return false;
            };
            let model = world
                .get::<Vehicle>(entity)
                .and_then(|v| world.resource::<VehicleModels>()?.get(v.model));
            let goes = round.is_far(pos) && round.unseen(ends(pos, rotation, model));
            if goes {
                hooks.unparked(world, entity, &car);
                let _ = world.despawn(entity);
            }
            !goes
        });
    }

    /// Takes the vehicle of a car on the list away. The car is where the vehicle was, so that one
    /// which was nudged does not jump.
    fn take_body(&mut self, world: &mut World, at: usize, hooks: &dyn MemberHooks) {
        let body = self.bodies.swap_remove(at);
        if let Ok(at) = self.find(body.spot) {
            let shown = &mut self.shown[at];
            shown.entity = None;
            let listed = (shown.pos, shown.rotation);
            let off = vehicle_pose(world, body.entity)
                .filter(|pose| !is_at(*pose, listed, LIST_OFF_M, LIST_OFF_DEG));
            (shown.pos, shown.rotation) = off.unwrap_or(listed);
            self.revision += 1;
            hooks.unparked(world, body.entity, &self.shown[at].car);
        }
        let _ = world.despawn(body.entity);
    }

    fn bodies_go(&mut self, world: &mut World, round: Round, hooks: &dyn MemberHooks) {
        for at in (0..self.bodies.len()).rev() {
            if ground_m(round.places, self.bodies[at].pos) > BODY_GOES_M {
                self.take_body(world, at, hooks);
            }
        }
    }

    /// The nearest cars without a vehicle get theirs.
    fn bodies_come(&mut self, world: &mut World, round: Round, hz: u64, hooks: &dyn MemberHooks) {
        let ticks = self.ticks;
        let mut nearest: [Option<(f64, usize)>; BODIES_PER_TICK] = [None; BODIES_PER_TICK];
        for (i, shown) in self.shown.iter().enumerate() {
            if shown.entity.is_some() {
                continue;
            }
            let far_m = ground_m(round.places, shown.pos);
            if far_m > BODY_M {
                continue;
            }
            let last = nearest[BODIES_PER_TICK - 1];
            if last.is_some_and(|last| last.0 <= far_m) {
                continue;
            }
            let spot = shown.car.spot;
            if self
                .refused
                .iter()
                .any(|(s, until)| *s == spot && *until > ticks)
            {
                continue;
            }
            nearest[BODIES_PER_TICK - 1] = Some((far_m, i));
            nearest.sort_by(|a, b| {
                let far = |of: &Option<(f64, usize)>| of.map_or(f64::INFINITY, |of| of.0);
                far(a).total_cmp(&far(b))
            });
        }
        for (far_m, i) in nearest.into_iter().flatten() {
            let mut gives_way = None;
            if self.bodies.len() >= self.max_bodies as usize {
                let furthest = (self.bodies.iter().enumerate())
                    .map(|(k, body)| (ground_m(round.places, body.pos), k))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                match furthest {
                    Some((other_m, k)) if other_m > far_m + NEARER_M => {
                        gives_way = Some(k);
                    }
                    _ => return,
                }
            }
            let shown = self.shown[i];
            let spot = shown.car.spot;
            self.refused.retain(|(s, _)| *s != spot);
            match stand(world, &shown) {
                Ok(entity) => {
                    // Only now, for the place could have refused.
                    if let Some(k) = gives_way {
                        self.take_body(world, k, hooks);
                    }
                    self.shown[i].entity = Some(entity);
                    self.revision += 1;
                    let _ = world.insert(entity, shown.car);
                    if let Some((pos, rotation)) = vehicle_pose(world, entity) {
                        self.bodies.push(Body {
                            spot,
                            entity,
                            pos,
                            rotation,
                            settles: Some(ticks + SETTLES_S * hz),
                        });
                    }
                    hooks.parked(world, entity, &shown.car);
                }
                Err(_) => self.refused.push((spot, ticks + REFUSED_S * hz)),
            }
        }
    }

    /// Takes those off the list that are too far, or that the hour no longer wants there.
    fn some_go(
        &mut self,
        world: &mut World,
        round: Round,
        (turn, turns): (usize, usize),
        hz: u64,
        hooks: &dyn MemberHooks,
    ) {
        let looks = self.ticks / turns as u64;
        let look_s = turns as f32 / hz as f32;
        let may_wish = world.resource::<TrafficVehicles>().is_some()
            && world.resource::<TrafficDensity>().is_some()
            && !round.places.is_empty();
        let mut wishes = None;
        let mut goes = std::mem::take(&mut self.goes);
        goes.clear();
        if let Some(city) = city(world, round.hour, round.scale) {
            for shown in &self.shown {
                let spot = shown.car.spot;
                if spot.index as usize % turns != turn {
                    continue;
                }
                let mut per_h = 0.0;
                let stays = !round.is_far(shown.pos)
                    && self.streets.spot(spot).is_some_and(|(at, width_m)| {
                        let wants = city.wants(at.middle);
                        let is_free = shown.entity.is_some() || !self.others.are_in(at, width_m);
                        if let Some((profile, _)) = wants.filter(|_| may_wish) {
                            per_h = profile.parked_leave_per_h;
                        }
                        is_free
                            && wants
                                .is_some_and(|(_, share)| draw(self.world_seed, spot).taken < share)
                    });
                if stays
                    && wishes.is_none()
                    && wishes_now(self.world_seed, spot, looks, per_h, look_s)
                {
                    wishes = Some(spot);
                }
                let model = city.models.get(shown.vehicle);
                if !stays && round.unseen(ends(shown.pos, shown.rotation, model)) {
                    goes.push(spot);
                }
            }
        }
        if let Some(spot) = wishes {
            self.wishes.add(spot, self.ticks, hz);
        }
        if !goes.is_empty() {
            for at in (0..self.bodies.len()).rev() {
                if goes.binary_search(&self.bodies[at].spot).is_ok() {
                    self.take_body(world, at, hooks);
                }
            }
            self.shown
                .retain(|s| goes.binary_search(&s.car.spot).is_err());
            self.revision += 1;
        }
        self.goes = goes;
        let near = |spot: &SpotKey| {
            let at = self.shown.binary_search_by_key(spot, |s| s.car.spot);
            at.is_ok_and(|at| ground_m(round.places, self.shown[at].pos) <= BODY_GOES_M)
        };
        if turn == 0 {
            self.refused.retain(|(spot, _)| near(spot));
            self.left_spots.0.retain(|left| !round.is_far(left.at));
        }
    }

    /// Puts those on the list that are missing.
    fn some_come(&mut self, world: &World, round: Round, (turn, turns): (usize, usize)) {
        let Some(city) = city(world, round.hour, round.scale) else {
            return;
        };
        let mut comes = std::mem::take(&mut self.comes);
        let reach_m = round.rules.distances.minimal_m;
        let flow = world
            .resource::<TrafficVehicles>()
            .map(TrafficVehicles::flow);
        for lane in self.streets.parking.iter().skip(turn).step_by(turns) {
            if nearest_m(round.places, |at| lane.bounds.distance_m(at)) > reach_m {
                continue;
            }
            for spot in &lane.spots {
                let key = SpotKey {
                    lane: lane.key,
                    index: spot.index,
                };
                if !round.is_near(spot.middle) || self.find(key).is_ok() {
                    continue;
                }
                let Some(times) = self.left_spots.times(key, self.ticks) else {
                    continue;
                };
                let dice = draw_after(self.world_seed, key, times);
                let Some((profile, share)) = city.wants(spot.middle) else {
                    continue;
                };
                if dice.taken.partial_cmp(&share) != Some(std::cmp::Ordering::Less)
                    || self.gone.iter().any(|(s, _)| *s == key)
                {
                    continue;
                }
                let Some((archetype, vehicle, model)) = pick(
                    &self.models,
                    &mut self.warned,
                    city,
                    profile,
                    |size| fits(spot, lane.width_m, size[0], size[1]),
                    dice.model,
                ) else {
                    continue;
                };
                let [half_width, _, half_length] = model.desc().chassis.half_extents_m;
                let size = (2.0 * half_length, 2.0 * half_width);
                let on = place_in(spot, lane.width_m, size.0, size.1, dice.place);
                let level = facing(spot.forward);
                let pos = on.offset(level.rotate(Vec3::Y) * model.rest_height_m());
                let rotation = level * nose_up(model.rest_pitch_rad());
                if !round.unseen(ends(pos, rotation, Some(model)))
                    || self.others.are_in(spot, lane.width_m)
                    || flow.is_some_and(|flow| flow.holds(key))
                {
                    continue;
                }
                comes.push(ShownCar {
                    car: ParkedCar {
                        spot: key,
                        archetype,
                        appearance_seed: dice.appearance_seed,
                    },
                    vehicle,
                    pos,
                    rotation,
                    entity: None,
                });
            }
        }
        if !comes.is_empty() {
            self.shown.append(&mut comes);
            // Runs that are in order already.
            self.shown.sort_by_key(|s| s.car.spot);
            self.revision += 1;
        }
        self.comes = comes;
    }

    /// One car that wishes to go drives off, if its whole way out is free: in one tick it goes from
    /// the list and begins to pull out in the traffic. If only the count of its district keeps it, it
    /// asks for room there.
    fn one_drives_off(
        &mut self,
        world: &mut World,
        lanes: &LaneGraph,
        round: Round,
        hz: u64,
        hooks: &dyn MemberHooks,
    ) {
        let Some(spot) = self.wishes.next(self.ticks, hz) else {
            return;
        };
        if self.find(spot).is_err() {
            self.wishes.forget(spot);
            return;
        }
        let Some(leaver) = self.may_drive_off(world, lanes, round, spot) else {
            return;
        };
        if !leaver.has_room {
            if let Some(mut density) = world.remove_resource::<TrafficDensity>() {
                if let Some(map) = world.resource::<DistrictMap>() {
                    density.asks_room(map, leaver.ends[0]);
                }
                world.insert_resource(density);
            }
            return;
        }
        if self.drives_off(world, lanes, leaver, hooks) {
            self.wishes.forget(spot);
            if let Some((at, _)) = self.streets.spot(spot) {
                self.left_spots.note(spot, at.middle, self.ticks, hz);
            }
            self.drove_off += 1;
        }
    }

    /// The road along the kerb from a car's front to the next car of the list ahead of it, if that is
    /// one that could be in its way.
    fn to_next_m(
        &self,
        world: &World,
        models: &VehicleModels,
        at: usize,
        goes_up: bool,
        [front, _]: [WorldPos; 2],
        forward: Vec3,
    ) -> f32 {
        let own = self.shown[at].car.spot;
        let next = if goes_up {
            self.shown.get(at + 1)
        } else {
            at.checked_sub(1).map(|at| &self.shown[at])
        };
        let is_near = |next: &&ShownCar| {
            let spot = next.car.spot;
            spot.lane == own.lane && spot.index.abs_diff(own.index) <= LOOKS_SPOTS
        };
        let Some(next) = next.filter(is_near) else {
            return f32::INFINITY;
        };
        let pose = next.entity.and_then(|entity| vehicle_pose(world, entity));
        let (pos, rotation) = pose.unwrap_or((next.pos, next.rotation));
        let [_, rear] = ends(pos, rotation, models.get(next.vehicle));
        rear.relative_to(front).dot(forward)
    }

    /// Whether a piece of lane still has enough cars with one fewer.
    fn keeps_its_cars(&self, city: City, lane: &ParkingLane) -> bool {
        let (mut wanted, mut has) = (0, 0);
        for spot in &lane.spots {
            let key = SpotKey {
                lane: lane.key,
                index: spot.index,
            };
            let share = city.wants(spot.middle).map_or(0.0, |(_, share)| share);
            wanted += usize::from(draw(self.world_seed, key).taken < share);
            has += usize::from(self.find(key).is_ok());
        }
        has > keeps(wanted)
    }

    /// Everything that is asked of a car before it drives off. The count of its district comes last, so
    /// that only one that could go in this very tick asks for room. Reads only.
    fn may_drive_off(
        &self,
        world: &World,
        lanes: &LaneGraph,
        round: Round,
        spot: SpotKey,
    ) -> Option<Leaver> {
        let traffic = world.resource::<TrafficVehicles>()?;
        let density = world.resource::<TrafficDensity>()?;
        let store = world.resource::<VirtualAgentStore>()?;
        let city = city(world, round.hour, round.scale)?;
        let at = self.find(spot).ok()?;
        let shown = self.shown[at];
        let listed = (shown.pos, shown.rotation);

        // The car itself.
        let drives = traffic.model(shown.car.archetype)?;
        let desc = city.models.get(shown.vehicle)?.desc();
        let [half_width, _, half_length] = desc.chassis.half_extents_m;
        let length_m = 2.0 * half_length;
        if drives.vehicle != shown.vehicle || !CAR_LENGTH_M.contains(&length_m) {
            return None;
        }
        let body = match shown.entity {
            Some(_) => Some(self.bodies.iter().position(|body| body.spot == spot)?),
            None => None,
        };
        let (pos, rotation) = match body {
            Some(k) => {
                let body = &self.bodies[k];
                let pose = Self::ours(world, body).filter(|_| body.settles.is_none())?;
                let is_there = is_at(pose, listed, LIST_OFF_M, LIST_OFF_DEG);
                (is_there && traffic.has_room_for_a_body()).then_some(pose)?
            }
            None if ground_m(round.places, shown.pos) <= BODY_M => return None,
            None => listed,
        };
        let tier = come_tier(
            Onlookers {
                sources: round.sources,
                rules: round.rules,
            },
            pos,
        );
        if tier == PopTier::Virtual {
            return None;
        }

        // Its lanes.
        let own = self.streets.lane_of(spot)?;
        let lane = lanes.lane(own.id)?;
        let car_lane = own.car_lane.filter(|id| goes_on(lanes, *id))?;
        let beside = lanes.lane(car_lane)?;
        let forward = rotation.rotate(-Vec3::Z);
        let goes_up = lane.s_exit_m() > lane.s_entry_m();
        let ends = ends(pos, rotation, city.models.get(shown.vehicle));
        if self.to_next_m(world, city.models, at, goes_up, ends, forward) < sweeps_m(length_m) {
            return None;
        }
        let aside = rotation.rotate(Vec3::X) * half_width;
        let mut users = traffic.road_users().iter();
        if users.any(|user| somebody_is_at(user, pos, forward * half_length, aside))
            || !self.keeps_its_cars(city, own)
        {
            return None;
        }

        // The spots it keeps until it is out: its own, and the next two as far as nobody has them.
        let mut spots = [spot.index; 3];
        for k in 1..3 {
            let next = if goes_up {
                spot.index.checked_add(k)
            } else {
                spot.index.checked_sub(k)
            };
            let Some(index) = next else { break };
            let key = SpotKey { index, ..spot };
            if traffic.flow().holds(key) {
                return None;
            }
            if self.find(key).is_ok() {
                break;
            }
            spots[k as usize] = index;
        }
        let (middle_m, _) = lane.project(pos);
        let off = pos.relative_to(lane.point_at(middle_m));
        let stands_m = middle_m + half_length;
        let out_m = drives.driver.min_gap_m + CREEP_M;
        let place = Place::to_leave(
            (own.id, lane),
            (car_lane, beside),
            spots,
            stands_m,
            length_m,
            out_m,
        )?;
        if to_change_m(lanes, car_lane, place.out_m, length_m) < 0.0 {
            return None;
        }
        let id = density.next_id(store);
        let parked = TrafficCar {
            id,
            seed: shown.car.appearance_seed,
            lane: own.id,
            s_m: stands_m,
            speed_mps: 0.0,
            length_m,
            width_m: (2.0 * half_width).clamp(*CAR_WIDTH_M.start(), *CAR_WIDTH_M.end()),
            driver: drives.driver,
        };
        let aside_m = off.dot(right_at(lane, middle_m));
        let car = traffic
            .flow()
            .may_leave_kerb(lanes, &parked, AtKerb::leaving(place), aside_m)?;
        Some(Leaver {
            shown,
            body,
            id,
            tier,
            car,
            ends,
            forward,
            has_room: density.has_room(city.map, ends[0]),
        })
    }

    /// Makes a parked car one of the traffic, a member that has the vehicle it had. False if something
    /// refuses: then nothing has changed.
    fn drives_off(
        &mut self,
        world: &mut World,
        lanes: &LaneGraph,
        leaver: Leaver,
        hooks: &dyn MemberHooks,
    ) -> bool {
        let Leaver {
            shown,
            body,
            id,
            tier,
            car,
            ends,
            forward,
            has_room: _,
        } = leaver;
        let Some(mut traffic) = world.remove_resource::<TrafficVehicles>() else {
            return false;
        };
        let models = world.resource::<VehicleModels>();
        let path = models
            .and_then(|models| models.get(shown.vehicle))
            .and_then(|model| traffic.joins(lanes, model.desc(), car, ends, forward));
        let entity = path.and_then(|path| with_path(world, &shown, path));
        if entity.is_none() {
            traffic.forget(id);
        } else if body.is_some() {
            traffic.note_body(id);
        }
        world.insert_resource(traffic);
        let Some(entity) = entity else { return false };

        let member = self.enlist(world, &shown, id, tier, ends[0]);
        let _ = world.insert(entity, member);
        let _ = world.insert(entity, MemberPose { pos: ends[0] });
        if let Some(live) = world.resource_mut::<LiveMembers>() {
            live.insert(id, entity);
        }
        if let Some(k) = body {
            self.bodies.swap_remove(k);
        }
        if let Ok(at) = self.find(shown.car.spot) {
            self.shown.remove(at);
        }
        self.revision += 1;
        hooks.drives_off(world, entity, &shown.car, &member, body.is_some());
        true
    }

    /// The record of a car that drives off, as of any that is made, and its place in the counts.
    fn enlist(
        &self,
        world: &mut World,
        shown: &ShownCar,
        id: AgentId,
        tier: PopTier,
        front: WorldPos,
    ) -> PopulationMember {
        let tick = world.resource::<VirtualSim>().map_or(0, VirtualSim::tick);
        let mut agent = VirtualAgent::new(
            id,
            AgentKind::Vehicle,
            shown.car.archetype,
            self.world_seed,
            front,
            ActivityRef::NONE,
            u64::MAX,
        );
        agent.seed = shown.car.appearance_seed;
        agent.flags = VirtualFlags::default().with(VirtualFlags::MADE);
        if let Some(store) = world.resource_mut::<VirtualAgentStore>() {
            // The id is a free one, and the place is on a lane.
            let _ = store.insert(agent);
            let _ = store.promote(id, tier, tick);
        }
        if let Some(mut density) = world.remove_resource::<TrafficDensity>() {
            if let Some(map) = world.resource::<DistrictMap>() {
                density.joined(map, front, id);
            }
            world.insert_resource(density);
        }
        if let Some(stats) = world.resource_mut::<PopulationStats>() {
            stats.made += 1;
        }
        PopulationMember {
            id,
            kind: AgentKind::Vehicle,
            tier,
            archetype: agent.archetype,
            notable: false,
            appearance_seed: agent.seed,
            activity: agent.activity,
            last_seen_tick: 0,
        }
    }
}

/// The entity of a car that drives off, on its path: the one it has, or a new one. None if its
/// surroundings refuse: then nothing has changed.
fn with_path(world: &mut World, shown: &ShownCar, path: KinematicPath) -> Option<Entity> {
    if let Some(entity) = shown.entity {
        take_path(world, entity, path).ok()?;
        let _ = world.remove::<ParkedCar>(entity);
        let _ = world.insert(entity, VehicleInput::default());
        return Some(entity);
    }
    let entity = world.spawn();
    let spawn = VehicleSpawn {
        rotation: shown.rotation,
        fidelity: Fidelity::Kinematic,
        ..VehicleSpawn::at(shown.vehicle, shown.pos)
    };
    let made = make_vehicle(world, entity, &spawn);
    if made.is_err() {
        let _ = world.despawn(entity);
        return None;
    }
    let _ = world.insert(entity, path);
    Some(entity)
}

fn city(world: &World, hour: f32, scale: f32) -> Option<City<'_>> {
    Some(City {
        tables: world.resource()?,
        map: world.resource()?,
        models: world.resource()?,
        hour,
        scale,
    })
}

/// Whether two places are the same within this.
fn is_at(a: (WorldPos, Quat), b: (WorldPos, Quat), m: f32, deg: f32) -> bool {
    let half = det::cos((deg / 2.0).to_radians());
    a.0.relative_to(b.0).length() <= m && a.1.dot(b.1).abs() >= half
}

/// The model for a spot: by the weights of the profile, of those that are loaded and fit.
fn pick<'a>(
    models: &BTreeMap<ArchetypeId, AssetId>,
    warned: &mut BTreeSet<ArchetypeId>,
    city: City<'a>,
    profile: &PopulationProfile,
    fits: impl Fn([f32; 2]) -> bool,
    unit: f32,
) -> Option<(ArchetypeId, AssetId, &'a VehicleModel)> {
    let mut one = |archetype: ArchetypeId| {
        let vehicle = *models.get(&archetype)?;
        let Some(model) = city.models.get(vehicle) else {
            if warned.insert(archetype) {
                tracing::warn!("parked cars: the vehicle model of {archetype:?} is not loaded");
            }
            return None;
        };
        let [half_width, _, half_length] = model.desc().chassis.half_extents_m;
        fits([2.0 * half_length, 2.0 * half_width]).then_some((archetype, vehicle, model))
    };
    let role = ArchetypeRole::Vehicle;
    let entries = profile.archetypes.iter();
    let entries = entries.filter(|e| e.role == role && e.weight > 0.0);
    let mut total = 0.0;
    for entry in entries.clone() {
        if one(entry.archetype).is_some() {
            total += entry.weight;
        }
    }
    let (mut sum, mut last) = (0.0, None);
    for entry in entries {
        if let Some(found) = one(entry.archetype) {
            sum += entry.weight;
            last = Some(found);
            if unit * total < sum {
                break;
            }
        }
    }
    last
}

/// Turned so that its nose, -Z, points along `forward`, and no more to a side than it must.
fn facing(forward: Vec3) -> Quat {
    let up = det::asin(forward.y.clamp(-1.0, 1.0));
    Quat::from_axis_angle(Vec3::Y, yaw_of(forward)) * nose_up(up)
}

fn nose_up(rad: f32) -> Quat {
    Quat::from_axis_angle(Vec3::X, rad)
}

fn yaw_of(forward: Vec3) -> f32 {
    det::atan2(-forward.x, -forward.z)
}

/// The vehicle of a car on the list, where the list has it.
fn stand(world: &mut World, shown: &ShownCar) -> Result<Entity, VehicleError> {
    let (high_m, pitch_rad) = world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(shown.vehicle))
        .map(|model| (model.rest_height_m(), model.rest_pitch_rad()))
        .ok_or(VehicleError::UnknownModel(shown.vehicle))?;
    let level = shown.rotation * nose_up(-pitch_rad);
    // It rises straight up from the place it is given, on a slope too.
    let on = shown.pos.offset(Vec3::Y * -high_m);
    let yaw = yaw_of(level.rotate(-Vec3::Z));
    spawn_standing_vehicle(world, shown.vehicle, on, yaw, Fidelity::Reduced)
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;
    use euc_nav::{ChunkLane, LaneChunk, LaneChunkKey, LaneSettings};
    use euc_vehicles::examples;

    use super::*;
    use crate::parking::apart_m;
    use crate::{DriverParams, TrafficModel};

    /// The parking lane is this wide.
    const PARKING_M: f32 = 2.3;

    /// A road of 90 m with a car lane and a parking lane beside it: straight, or a bend with the
    /// middle of the car lane on this radius, to the right if it is more than 0.
    fn road(car_lane_m: f32, radius_m: Option<f32>) -> LaneGraph {
        let lane = |lane, kind, width_m: f32, right_m: f32| ChunkLane {
            key: LaneKey {
                road: 1,
                lane,
                reverse: false,
            },
            kind,
            width_m,
            speed_limit_mps: 13.9,
            s_entry_m: 0.0,
            s_exit_m: 90.0,
            points: (0..=90)
                .map(|k| match radius_m {
                    None => Vec3::new(k as f32, 0.0, right_m),
                    Some(r) => {
                        let (sin, cos) = (k as f32 / r).sin_cos();
                        Vec3::new((r - right_m) * sin, 0.0, r - (r - right_m) * cos)
                    }
                })
                .collect(),
            left: None,
            right: None,
        };
        let beside_m = (car_lane_m + PARKING_M) / 2.0;
        let mut graph = LaneGraph::new(LaneSettings::default());
        let chunk = LaneChunk {
            key: LaneChunkKey(1),
            origin: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            lanes: vec![
                lane(0, LaneKind::Car, car_lane_m, 0.0),
                lane(1, LaneKind::Parking, PARKING_M, beside_m),
            ],
            connectors: Vec::new(),
            junctions: Vec::new(),
        };
        graph.insert_chunk(chunk).unwrap();
        graph
    }

    /// The box of a car on the ground: its corners.
    fn corners(middle: WorldPos, forward: Vec3, size_m: [f32; 2]) -> [Vec3; 4] {
        let flat = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
        let (ahead, aside) = (
            flat * (size_m[0] / 2.0),
            flat.cross(Vec3::Y) * (size_m[1] / 2.0),
        );
        let at = middle.relative_to(WorldPos::ORIGIN);
        let at = Vec3::new(at.x, 0.0, at.z);
        [
            at + ahead + aside,
            at + ahead - aside,
            at - ahead - aside,
            at - ahead + aside,
        ]
    }

    /// The place this far along a path, in m.
    fn on_path(path: &KinematicPath, at_m: f32) -> WorldPos {
        let points: Vec<WorldPos> = path.points().collect();
        let mut left_m = at_m;
        for pair in points.windows(2) {
            let step = pair[1].relative_to(pair[0]);
            if left_m <= step.length() {
                return pair[0].offset(step * (left_m / step.length()));
            }
            left_m -= step.length();
        }
        *points.last().unwrap()
    }

    /// Every way out from one spot past another car that stands just so far ahead as it must. Gives the
    /// least road to that one, and how far a corner goes over the outer edge of the parking lane.
    #[test]
    fn the_way_out_is_free() {
        const LENGTHS: [(f32, f32); 3] = [(3.9, 1.7), (4.5, 1.8), (5.2, 2.1)];
        const EDGES: [f32; 2] = [-1.0, 1.0];
        let (mut nearest, mut least) = ([f32::INFINITY; 2], f32::INFINITY);
        let mut over = [0.0f32; 3];
        for (width_m, radius_m) in [
            (3.0, None),
            (3.5, None),
            (3.0, Some(60.0)),
            (3.5, Some(60.0)),
            (3.0, Some(-60.0)),
            (3.5, Some(-60.0)),
        ] {
            let g = road(width_m, radius_m);
            let of = |kind| g.lanes().find(|l| l.1.kind() == kind).unwrap();
            let (car_lane, (lane_id, lane)) = (of(LaneKind::Car), of(LaneKind::Parking));
            let mut spots = Vec::new();
            spots_of(lane, [true; 2], &[], &mut spots);
            let spot = spots.iter().find(|spot| spot.index == 5).unwrap();
            for (own, size) in LENGTHS.into_iter().enumerate() {
                let (length_m, wide_m) = size;
                if !fits(spot, PARKING_M, length_m, wide_m) {
                    continue;
                }
                let mut desc = examples::suv().unwrap();
                let longer = length_m / (2.0 * desc.chassis.half_extents_m[2]);
                desc.chassis.half_extents_m[0] = wide_m / 2.0;
                desc.chassis.half_extents_m[2] *= longer;
                for axle in &mut desc.axles {
                    axle.position[2] *= longer;
                }
                let axles = [desc.axles[0].position[2], desc.axles[1].position[2]];
                for edge in EDGES {
                    let middle = place_in(spot, PARKING_M, length_m, wide_m, [1.0, edge]);
                    let (middle_m, _) = lane.project(middle);
                    let off = middle.relative_to(lane.point_at(middle_m));
                    let driver = DriverParams::default();
                    let car = TrafficCar {
                        id: AgentId(1),
                        seed: 0,
                        lane: lane_id,
                        s_m: middle_m + length_m / 2.0,
                        speed_mps: 0.0,
                        length_m,
                        width_m: wide_m,
                        driver,
                    };
                    let place = Place::to_leave(
                        (lane_id, lane),
                        car_lane,
                        [5, 6, 7],
                        car.s_m,
                        length_m,
                        driver.min_gap_m + CREEP_M,
                    );
                    let model = TrafficModel {
                        vehicle: AssetId(1),
                        driver,
                    };
                    let models = [(ArchetypeId(1), model)].into();
                    let mut traffic = TrafficVehicles::new(60, models).unwrap();
                    let kerb = AtKerb::leaving(place.unwrap());
                    let aside_m = off.dot(right_at(lane, middle_m));
                    let joins = traffic.flow().may_leave_kerb(&g, &car, kerb, aside_m);
                    let ahead = spot.forward * (length_m / 2.0);
                    let ends = [middle.offset(ahead), middle.offset(-ahead)];
                    let path = traffic.joins(&g, &desc, joins.unwrap(), ends, spot.forward);
                    let path = path.unwrap();
                    // The one ahead has its rear just as far off as step 3 of POP-31 asks.
                    for (other_m, other_wide_m) in LENGTHS {
                        if !fits(spot, PARKING_M, other_m, other_wide_m) {
                            continue;
                        }
                        for other_edge in EDGES {
                            let across_m = (PARKING_M - other_wide_m) / 2.0 - 0.05;
                            let other = |at_m: f32| {
                                let right = right_at(lane, at_m) * (across_m * other_edge);
                                (lane.point_at(at_m).offset(right), lane.direction_at(at_m))
                            };
                            let free_m = |at_m: f32| {
                                let (at, way) = other(at_m);
                                let rear = at.offset(way * (-other_m / 2.0));
                                rear.relative_to(ends[0]).dot(spot.forward)
                            };
                            let mut at_m = car.s_m;
                            while free_m(at_m) < sweeps_m(length_m) {
                                at_m += 0.01;
                            }
                            let (at, way) = other(at_m);
                            let fixed = corners(at, way, [other_m, other_wide_m]);
                            let mut went_m = 0.0;
                            while went_m < 25.0 {
                                let nose_m = path.travelled_m() + went_m;
                                let front = on_path(&path, nose_m);
                                let rear = on_path(&path, nose_m - (axles[1] - axles[0]));
                                let forward = front.relative_to(rear).normalize_or_zero();
                                let middle = front.offset(forward * axles[0]);
                                let moves = corners(middle, forward, [length_m, wide_m]);
                                for (i, k) in (0..16).map(|n| (n / 4, n % 4)) {
                                    let a = [moves[i], moves[(i + 1) % 4]];
                                    let b = [fixed[k], fixed[(k + 1) % 4]];
                                    let m = apart_m(a, b);
                                    let nearest = &mut nearest[usize::from(length_m > 5.0)];
                                    *nearest = nearest.min(m);
                                    least = least.min(m);
                                }
                                for corner in moves {
                                    let corner = WorldPos::ORIGIN.offset(corner);
                                    let (s_m, _) = lane.project(corner);
                                    let off = corner.relative_to(lane.point_at(s_m));
                                    let right_m = off.dot(right_at(lane, s_m));
                                    over[own] = over[own].max(right_m - PARKING_M / 2.0);
                                }
                                went_m += 0.05;
                            }
                        }
                    }
                }
            }
        }
        println!(
            "at least {:.2} m to the next car, {:.2} m for a car of 5.2 m; over the edge by {over:.2?} m",
            nearest[0], nearest[1]
        );
        assert!(least >= 0.05, "{least} m");
        assert!(over.iter().all(|m| *m < 0.35), "{over:?}");
    }
}
