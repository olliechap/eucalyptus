//! Traffic made to the density of the districts (module spec, "Density and spawning"; POP-11).
//!
//! Twice a second it counts the cars of each district against the density field's target. A tile
//! holds about one car and a car crosses it in seconds, so the accounts are kept by district and
//! an area (a district's part of a leaf cell) only says where a car comes or goes. In between it
//! puts cars on hidden places, a few a tick. A made member's record lives as long as its car.

use std::collections::BTreeSet;

use euc_diagnostics::{MetricDesc, Metrics};
use euc_ecs::{Resource, World};
use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneId, LaneKind};
use euc_world::CellId;

use crate::tiers::nearest;
use crate::traffic_vehicles::{goes_on, NewCar, NewDriver, Onlookers};
use crate::{
    agent_seed, tier_for, ActivityRef, AgentId, AgentKind, ArchetypeId, ArchetypeRole, CapacityMap,
    DensityField, DensityInputs, DensitySource, DistrictMap, PopTier, PopulationTables, SpawnTile,
    TierRules, TierSource, TrafficVehicles, VirtualAgent, VirtualAgentStore, VirtualFlags,
    MADE_IDS,
};

/// How often the cars are counted, in s, and the counts the error is taken over: 30 s.
const COUNT_EVERY_S: f32 = 0.5;
const WINDOW: usize = 60;
/// Cars the manager tries to make in a tick.
pub(crate) const MADE_TRIES_PER_TICK: u32 = 4;
/// Tries an area may refuse before it is left alone until the next count.
const REFUSALS: u8 = 4;
/// More than this on a km of lane and nothing moves.
const PACKED_PER_KM: f32 = 40.0;
/// A district may hold this many times its target before cars go.
const TOO_MANY: f32 = 1.1;
/// Places for a car on a lane are this far apart, and a car comes up to half of it off one.
const SLOT_EVERY_M: f32 = 16.0;
/// A district that wants fewer cars than this has no error worth telling.
const LEAST_TARGET: f32 = 10.0;

/// A tile in no area.
const NOWHERE: u32 = u32::MAX;

/// Makes traffic to meet the density of the districts, on the ticks of
/// [`crate::population_tick_on_lanes`]. A resource. It needs [`TrafficVehicles`],
/// [`PopulationTables`], [`DistrictMap`] and [`CapacityMap`] in the world, and does nothing
/// without them. The game's own members count towards the target and are never touched.
#[derive(Clone, Debug)]
pub struct TrafficDensity {
    /// The most cars it asks for round all sources together. Where the districts want more, all
    /// get the same share of what they want.
    pub max_cars: u32,
    world_seed: u64,
    next_id: u64,
    tries: u64,
    /// Ticks until the next count.
    wait: u32,
    slots_due: bool,
    field: DensityField,
    /// The area of each of the field's tiles, in its order, or [`NOWHERE`].
    tile_area: Vec<u32>,
    /// By district, then cell.
    areas: Vec<Area>,
    /// In the order of the tables.
    districts: Vec<District>,
    /// By area, then lane, then place.
    slots: Vec<Slot>,
    /// Each district's cars and target at the last [`WINDOW`] counts.
    window: Vec<(f32, f32)>,
    /// Counts taken since the tables last changed in number.
    counts: usize,
    stats: TrafficDensityStats,
    /// The district in which a parked car would drive off if there were room for one more.
    asked: Option<u32>,
    /// Archetypes a warning was given for.
    warned: BTreeSet<ArchetypeId>,
    // Scratch.
    around: Vec<DensitySource>,
    keys: Vec<(u32, CellId)>,
    cars: Vec<Counted>,
    leaving: Vec<AgentId>,
}

impl Resource for TrafficDensity {}

#[derive(Clone, Copy, Debug)]
struct Area {
    district: u32,
    cell: CellId,
    lane_m: f32,
    target: f32,
    live: u32,
    refused: u8,
    /// Its slots.
    from: u32,
    to: u32,
}

impl Area {
    fn short(&self) -> f32 {
        self.target - self.live as f32
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct District {
    lane_m: f32,
    target: f32,
    live: u32,
}

impl District {
    fn is_short(&self) -> bool {
        self.live as f32 + 0.5 <= self.target
    }

    /// The most cars it is left with.
    fn most(&self) -> f32 {
        (self.target * TOO_MANY).ceil()
    }

    /// Whether it may have one more and still not have too many.
    fn has_room(&self) -> bool {
        (self.live + 1) as f32 <= self.most()
    }
}

/// A place for the front of a car.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    area: u32,
    lane: LaneId,
    s_m: f32,
}

/// A made car in a district with too many.
#[derive(Clone, Copy, Debug)]
struct Counted {
    id: AgentId,
    area: u32,
    district: u32,
    distance_m: f64,
    /// How many its area has too many once the cars before it are gone.
    excess: f32,
}

/// What the last count found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrafficDensityStats {
    /// Cars wanted.
    pub target: f32,
    /// Cars there.
    pub live: u32,
    /// Cars missing in areas with no hidden place to put one.
    pub short_in_view: u32,
    /// Of the densest district, over 30 s: how far its cars were from its target, as a share of
    /// it. 0.1 is 10 %. None in the first 30 s, and where no district wants 10 cars.
    pub density_error: Option<f32>,
}

/// The metrics [`TrafficDensityStats::publish`] writes, for the engine's metric registry.
pub const POPULATION_METRICS: [MetricDesc; 4] = [
    MetricDesc::gauge(
        "euc.population.density_error",
        "permille",
        "How far the cars of the densest district were from its target over 30 s.",
    ),
    MetricDesc::gauge(
        "euc.population.traffic_target",
        "count",
        "Cars the districts want round the sources.",
    ),
    MetricDesc::gauge(
        "euc.population.traffic_live",
        "count",
        "Cars there are round the sources.",
    ),
    MetricDesc::gauge(
        "euc.population.traffic_short_in_view",
        "count",
        "Cars missing where every place for one is in view or too near.",
    ),
];

impl TrafficDensityStats {
    /// Writes the last count to `metrics` as [`POPULATION_METRICS`]. The error is left as it was
    /// while there is none.
    pub fn publish(&self, metrics: &Metrics) {
        if let Some(error) = self.density_error {
            let permille = (error * 1000.0).round() as i64;
            metrics.set_gauge("euc.population.density_error", permille);
        }
        for (name, value) in [
            ("euc.population.traffic_target", self.target.round() as i64),
            ("euc.population.traffic_live", i64::from(self.live)),
            (
                "euc.population.traffic_short_in_view",
                i64::from(self.short_in_view),
            ),
        ] {
            metrics.set_gauge(name, value);
        }
    }
}

/// What the world says about its districts.
#[derive(Clone, Copy)]
struct City<'a> {
    tables: &'a PopulationTables,
    map: &'a DistrictMap,
    capacity: &'a CapacityMap,
}

impl TrafficDensity {
    /// At most 150 cars. The same seed makes the same cars.
    pub fn new(world_seed: u64) -> Self {
        Self {
            max_cars: 150,
            world_seed,
            next_id: MADE_IDS,
            tries: 0,
            wait: 0,
            slots_due: false,
            field: DensityField::new(),
            tile_area: Vec::new(),
            areas: Vec::new(),
            districts: Vec::new(),
            slots: Vec::new(),
            window: Vec::new(),
            counts: 0,
            stats: TrafficDensityStats::default(),
            asked: None,
            warned: BTreeSet::new(),
            around: Vec::new(),
            keys: Vec::new(),
            cars: Vec::new(),
            leaving: Vec::new(),
        }
    }

    /// The density field of the last count.
    pub fn field(&self) -> &DensityField {
        &self.field
    }

    pub fn stats(&self) -> TrafficDensityStats {
        self.stats
    }

    /// Counts, if it is time to. True if there is a city to count.
    pub(crate) fn count(
        &mut self,
        world: &World,
        store: &VirtualAgentStore,
        traffic: &mut TrafficVehicles,
        lanes: &LaneGraph,
        onlookers: Onlookers,
        scale: f32,
    ) -> bool {
        let (Some(tables), Some(map), Some(capacity)) = (
            world.resource::<PopulationTables>(),
            world.resource::<DistrictMap>(),
            world.resource::<CapacityMap>(),
        ) else {
            return false;
        };
        let city = City {
            tables,
            map,
            capacity,
        };
        // The places are looked for a tick after the cars are counted, to share out the work.
        let counts = self.wait == 0;
        if counts {
            self.wait = ((traffic.tick_hz() * COUNT_EVERY_S).round() as u32).max(1);
            let first = onlookers.sources.first();
            let at = first.map_or(WorldPos::ORIGIN, |s| s.pos);
            let inputs = DensityInputs::of_world(world, at, scale);
            self.set_targets(city, &inputs, onlookers);
            self.count_cars(store, traffic, lanes, onlookers, map);
            self.note_error();
            self.choose_leaving(traffic);
            self.slots.clear();
            self.slots_due = true;
            self.stats.target = self.districts.iter().map(|d| d.target).sum();
            self.stats.live = self.districts.iter().map(|d| d.live).sum();
        }
        self.wait -= 1;
        if self.slots_due && (!counts || self.wait == 0) {
            self.slots_due = false;
            self.find_slots(lanes, onlookers, map);
            let areas = self.areas.iter();
            let hidden = areas.filter(|a| a.from == a.to).map(|a| a.short().max(0.0));
            self.stats.short_in_view = hidden.sum::<f32>().round() as u32;
        }
        true
    }

    /// The field, the areas and what each wants.
    fn set_targets(&mut self, city: City, inputs: &DensityInputs, onlookers: Onlookers) {
        let radius_m = onlookers.rules.distances.minimal_m;
        self.around.clear();
        for source in onlookers.sources {
            let places = source.places(onlookers.rules);
            let place = |pos| DensitySource { pos, radius_m };
            self.around.extend(places.map(place));
        }
        self.field
            .update(&self.around, inputs, city.tables, city.map, city.capacity);

        let grid = city.map.grid();
        self.keys.clear();
        for t in self.field.targets() {
            let district = city.map.district_at(t.tile.center(grid));
            let index = city.tables.district_index(district);
            self.keys
                .push((index.map_or(NOWHERE, |i| i as u32), t.tile.cell()));
        }
        self.areas.clear();
        self.areas
            .extend(self.keys.iter().map(|&(district, cell)| Area {
                district,
                cell,
                lane_m: 0.0,
                target: 0.0,
                live: 0,
                refused: 0,
                from: 0,
                to: 0,
            }));
        self.areas.retain(|a| a.district != NOWHERE);
        self.areas.sort_unstable_by_key(|a| (a.district, a.cell));
        self.areas.dedup_by_key(|a| (a.district, a.cell));
        self.tile_area.clear();
        for (t, key) in self.field.targets().iter().zip(&self.keys) {
            let found = self
                .areas
                .binary_search_by_key(key, |a| (a.district, a.cell));
            self.tile_area.push(found.map_or(NOWHERE, |i| i as u32));
            if let Ok(i) = found {
                self.areas[i].lane_m += city.capacity.tile(t.tile).lane_m;
                self.areas[i].target += t.vehicles;
            }
        }
        let mut sum = 0.0;
        for area in &mut self.areas {
            area.target = area.target.min(area.lane_m / 1000.0 * PACKED_PER_KM);
            sum += area.target;
        }
        let share = (self.max_cars as f32 / sum.max(1.0)).min(1.0);

        let count = city.tables.districts().len();
        if self.districts.len() != count {
            self.counts = 0;
            self.window.clear();
            self.window.resize(WINDOW * count, (0.0, 0.0));
        }
        self.districts.clear();
        self.districts.resize(count, District::default());
        for area in &mut self.areas {
            area.target *= share;
            let district = &mut self.districts[area.district as usize];
            district.lane_m += area.lane_m;
            district.target += area.target;
        }
    }

    fn area_at(&self, map: &DistrictMap, pos: WorldPos) -> Option<u32> {
        let tile = SpawnTile::from_world(pos, map.grid());
        let targets = self.field.targets();
        let at = targets.binary_search_by_key(&tile, |t| t.tile).ok()?;
        Some(self.tile_area[at]).filter(|area| *area != NOWHERE)
    }

    /// Each car of the flow in the area its front is in, and the made ones that may go.
    fn count_cars(
        &mut self,
        store: &VirtualAgentStore,
        traffic: &TrafficVehicles,
        lanes: &LaneGraph,
        onlookers: Onlookers,
        map: &DistrictMap,
    ) {
        self.cars.clear();
        for id in traffic.flow().ids() {
            let Some(pose) = traffic.flow().pose(lanes, id) else {
                continue;
            };
            let Some(area) = self.area_at(map, pose.pos) else {
                continue;
            };
            let holds = &mut self.areas[area as usize];
            holds.live += 1;
            self.districts[holds.district as usize].live += 1;
            if store.get(id).is_some_and(|a| a.is_passing()) && onlookers.unseen(pose.pos) {
                self.cars.push(Counted {
                    id,
                    area,
                    district: holds.district,
                    distance_m: nearest(onlookers.sources, onlookers.rules, pose.pos),
                    excess: 0.0,
                });
            }
        }
    }

    /// The densest district's cars against its target over the window.
    fn note_error(&mut self) {
        let count = self.districts.len();
        self.stats.density_error = None;
        if count == 0 {
            return;
        }
        let row = self.counts % WINDOW;
        for (i, d) in self.districts.iter().enumerate() {
            self.window[row * count + i] = (d.live as f32, d.target);
        }
        self.counts += 1;
        let density = |d: &District| d.target / d.lane_m.max(1.0);
        let wants = self.districts.iter().enumerate();
        let densest = wants
            .filter(|(_, d)| d.target >= LEAST_TARGET)
            .max_by(|a, b| density(a.1).total_cmp(&density(b.1)).then(b.0.cmp(&a.0)));
        if let Some((i, _)) = densest
            && self.counts >= WINDOW
        {
            let counts = self.window.iter().skip(i).step_by(count);
            let (live, target) = counts.fold((0.0, 0.0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
            self.stats.density_error = Some((live - target).abs() / f32::max(target, 1.0));
        }
    }

    /// Which made cars are to go: those that bring a district with too many down to its target,
    /// from the areas with the most too many, the farthest first. One that a parked car asked for room
    /// has too many if it has none.
    fn choose_leaving(&mut self, traffic: &mut TrafficVehicles) {
        let districts = &self.districts;
        let asked = self.asked.take();
        let too_many = |at: u32| {
            let d = &districts[at as usize];
            d.live as f32 > d.most() || asked == Some(at) && !d.has_room()
        };
        let in_area = |c: &Counted| (c.district, c.area);
        let cars = &mut self.cars;
        // One that is on its way somewhere stays until it is there.
        cars.retain(|c| too_many(c.district) && traffic.trip(c.id).is_none());
        cars.sort_unstable_by(|a, b| {
            in_area(a)
                .cmp(&in_area(b))
                .then(b.distance_m.total_cmp(&a.distance_m))
                .then(a.id.cmp(&b.id))
        });
        let (mut area, mut before) = (NOWHERE, 0.0);
        for car in cars.iter_mut() {
            if car.area != area {
                (area, before) = (car.area, 0.0);
            }
            car.excess = -self.areas[area as usize].short() - before;
            before += 1.0;
        }
        cars.sort_unstable_by(|a, b| {
            (a.district.cmp(&b.district))
                .then(b.excess.total_cmp(&a.excess))
                .then(b.distance_m.total_cmp(&a.distance_m))
                .then(a.id.cmp(&b.id))
        });
        let (mut district, mut left) = (NOWHERE, 0);
        cars.retain(|c| {
            if c.district != district {
                district = c.district;
                let d = &districts[c.district as usize];
                left = d.live.saturating_sub(d.target.round() as u32);
            }
            let goes = left > 0;
            left = left.saturating_sub(1);
            goes
        });
        self.leaving.clear();
        self.leaving.extend(cars.iter().map(|c| c.id));
        self.leaving.sort_unstable();
        traffic.set_leaving(&self.leaving);
    }

    /// The hidden places for a car in the areas that are short of them. An area of a full district
    /// has them too, though no car is made there, so that `short_in_view` counts only what is seen.
    fn find_slots(&mut self, lanes: &LaneGraph, onlookers: Onlookers, map: &DistrictMap) {
        self.slots.clear();
        for (id, lane) in lanes.lanes() {
            if lane.kind() != LaneKind::Car {
                continue;
            }
            let (middle, reach_m) = lane.bounds();
            let near = |s: &DensitySource| {
                let off = middle.relative_to(s.pos);
                let within = s.radius_m as f32 + reach_m;
                off.x * off.x + off.z * off.z <= within * within
            };
            if !self.around.iter().any(near) || !goes_on(lanes, id) {
                continue;
            }
            let mut s_m = SLOT_EVERY_M / 2.0;
            while s_m < lane.length_m() {
                let pos = lane.point_at(s_m);
                if let Some(area) = self.area_at(map, pos)
                    && self.areas[area as usize].short() > 0.0
                    && come_tier(onlookers, pos) != PopTier::Virtual
                    && onlookers.unseen(pos)
                {
                    self.slots.push(Slot {
                        area,
                        lane: id,
                        s_m,
                    });
                }
                s_m += SLOT_EVERY_M;
            }
        }
        // The lanes come in the order of their ids, and stay so.
        self.slots.sort_unstable_by(|a, b| {
            (a.area, a.lane)
                .cmp(&(b.area, b.lane))
                .then(a.s_m.total_cmp(&b.s_m))
        });
        for (i, slot) in self.slots.iter().enumerate() {
            let area = &mut self.areas[slot.area as usize];
            if area.from == area.to {
                area.from = i as u32;
            }
            area.to = i as u32 + 1;
        }
    }

    /// The area whose turn it is: one a moving source heads for if there is one, then the one
    /// that is shortest of cars.
    fn next_area(
        &self,
        sources: &[TierSource],
        rules: &TierRules,
        map: &DistrictMap,
    ) -> Option<usize> {
        let half_m = map.grid().cell_size_m(0) / 2.0;
        let headed_for = |a: &Area| {
            let min = a.cell.bounds(map.grid()).min;
            let middle = min.offset(Vec3::new(half_m as f32, 0.0, half_m as f32));
            sources.iter().any(|s| {
                let v = s.ground_velocity();
                let to = middle.relative_to(s.pos);
                let to = Vec3::new(to.x, 0.0, to.z);
                let along = v.dot(to);
                along > 0.0
                    && f64::from(to.length()) > 0.75 * rules.distances.minimal_m
                    && along >= std::f32::consts::FRAC_1_SQRT_2 * v.length() * to.length()
            })
        };
        let mut best: Option<(usize, bool)> = None;
        for (i, area) in self.areas.iter().enumerate() {
            if area.from == area.to
                || area.refused >= REFUSALS
                || area.short() <= 0.0
                || !self.districts[area.district as usize].is_short()
            {
                continue;
            }
            let first = headed_for(area);
            let better = best.is_none_or(|(b, b_first)| {
                (first, area.short()) > (b_first, self.areas[b].short())
            });
            if better {
                best = Some((i, first));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Tries once to make a car. `Some(None)` when it was refused; none when there is nothing to
    /// make, or nowhere to.
    pub(crate) fn make(
        &mut self,
        world: &World,
        store: &VirtualAgentStore,
        traffic: &mut TrafficVehicles,
        lanes: &LaneGraph,
        onlookers: Onlookers,
    ) -> Option<Option<(VirtualAgent, PopTier, NewCar)>> {
        let (tables, map) = (
            world.resource::<PopulationTables>()?,
            world.resource::<DistrictMap>()?,
        );
        let at = self.next_area(onlookers.sources, onlookers.rules, map)?;
        let area = self.areas[at];
        let stream = StreamId(self.tries);
        let mut rng = Rng::stream(mix64(self.world_seed ^ 0x6d61_6465_5f63_6172), stream);
        self.tries += 1;
        let slot = self.slots[rng.range_u32(area.from..area.to) as usize];
        let s_m = slot.s_m + (rng.f32() - 0.5) * SLOT_EVERY_M;
        let id = self.next_id(store);
        self.next_id = id.0;
        let made = tables
            .profile_at(area.district as usize)
            .pick(ArchetypeRole::Vehicle, rng.f32())
            .filter(|archetype| self.may_drive(traffic, *archetype))
            .and_then(|archetype| {
                let driver = NewDriver {
                    id,
                    seed: agent_seed(self.world_seed, id),
                    archetype,
                };
                let car = traffic.come_on(world, lanes, onlookers, driver, slot.lane, s_m)?;
                let tier = come_tier(onlookers, car.pos);
                if tier == PopTier::Virtual {
                    traffic.forget(id);
                    return None;
                }
                let mut agent = VirtualAgent::new(
                    id,
                    AgentKind::Vehicle,
                    archetype,
                    self.world_seed,
                    car.pos,
                    ActivityRef::NONE,
                    u64::MAX,
                );
                agent.flags = VirtualFlags::default().with(VirtualFlags::MADE);
                Some((agent, tier, car))
            });
        if made.is_some() {
            self.next_id += 1;
            self.areas[at].live += 1;
            self.districts[area.district as usize].live += 1;
        } else {
            self.areas[at].refused += 1;
        }
        Some(made)
    }

    /// The id of the next car that is made.
    pub(crate) fn next_id(&self, store: &VirtualAgentStore) -> AgentId {
        let mut id = AgentId(self.next_id);
        while store.contains(id) {
            id.0 += 1;
        }
        id
    }

    /// Whether the district at a place may have one more car and still not have too many: a parked
    /// one that drives off. Nowhere that is not counted.
    pub(crate) fn has_room(&self, map: &DistrictMap, pos: WorldPos) -> bool {
        let district = self.district_at(map, pos);
        district.is_some_and(|at| self.districts[at as usize].has_room())
    }

    /// A parked car would drive off here if there were room: at the next count made cars that nobody
    /// sees are to go, as where there are too many. The last that asks counts.
    pub(crate) fn asks_room(&mut self, map: &DistrictMap, pos: WorldPos) {
        self.asked = self.district_at(map, pos);
    }

    fn district_at(&self, map: &DistrictMap, pos: WorldPos) -> Option<u32> {
        let area = self.area_at(map, pos)?;
        Some(self.areas[area as usize].district)
    }

    /// Counts a car that joined at a place, with the id of [`TrafficDensity::next_id`].
    pub(crate) fn joined(&mut self, map: &DistrictMap, pos: WorldPos, id: AgentId) {
        self.next_id = id.0 + 1;
        if let Some(at) = self.area_at(map, pos) {
            let area = &mut self.areas[at as usize];
            area.live += 1;
            self.districts[area.district as usize].live += 1;
        }
    }

    /// Whether the traffic table has this archetype; a warning, once, if not.
    fn may_drive(&mut self, traffic: &TrafficVehicles, archetype: ArchetypeId) -> bool {
        let known = traffic.has_model(archetype);
        if !known && self.warned.insert(archetype) {
            tracing::warn!(
                "traffic: {archetype:?} is in a district's mix but not in the traffic table, so it gets no car"
            );
        }
        known
    }
}

/// The tier a member that comes alive at `pos` gets.
pub(crate) fn come_tier(onlookers: Onlookers, pos: WorldPos) -> PopTier {
    let distance = nearest(onlookers.sources, onlookers.rules, pos);
    tier_for(distance, PopTier::Virtual, false, onlookers.rules)
}
