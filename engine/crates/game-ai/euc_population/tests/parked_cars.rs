//! Parked cars (POP-17): as many as a district wants, the same ones each time, out of the way of
//! traffic, on a list from afar and as sleeping vehicles near the player.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Component, Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_nav::{ChunkLane, LaneChunk, LaneChunkKey, LaneGraph, LaneKey, LaneKind, LaneSettings};
use euc_nav_build::LaneTravel;
use euc_physics::{Collider, PhysicsWorld, QueryFilter, Ray, ShapeRef, WorldTransform};
use euc_population::{
    population_tick, ArchetypeId, DensityCurve, DistrictId, DistrictRules, MemberHooks, NoHooks,
    NoRouter, ParkedCar, ParkedCars, ParkedStats, PopulationProfile, PopulationTables,
    PopulationTiers, ShownCar, SpotKey, TierDistances, TierRules, TierSource, ViewCone,
    VirtualAgentStore,
};
use euc_vehicles::{
    damage_vehicle, examples, spawn_standing_vehicle, vehicle_pose, DamageComponentId, Fidelity,
    Vehicle, VehicleInput, VehicleModel, VehicleModels,
};
use euc_weather::{Curve24h, WorldClock};
use roads::*;
use town::*;

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

/// A profile with this share of the spots taken all day, and no traffic.
fn share(name: &str, parked: f32) -> PopulationProfile {
    PopulationProfile {
        parked: DensityCurve::flat(parked),
        ..profile(name, 0.0, MIX)
    }
}

/// The vehicle of each archetype, as the traffic of the town has it.
fn vehicles() -> BTreeMap<ArchetypeId, euc_asset_db::AssetId> {
    models().into_iter().map(|(a, m)| (a, m.vehicle)).collect()
}

/// A town on flat ground, with cars parked in it.
fn town_with(
    lanes: LaneGraph,
    rules: TierRules,
    hooks: impl MemberHooks + 'static,
    profile: PopulationProfile,
    workers: usize,
) -> Town {
    let mut town = Town::with_workers(lanes, rules, hooks, workers);
    ground(&mut town.world, 1_500.0);
    town.dense(profile, Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
    town
}

fn town_of(lanes: LaneGraph, parked: f32) -> Town {
    town_with(lanes, anywhere(), NoHooks, share("town", parked), 0)
}

/// What the tests ask of the parked cars of a town.
trait Parked {
    fn parked(&self) -> &ParkedCars;
    fn list(&self) -> Vec<ShownCar>;
    fn count(&self) -> ParkedStats;
    /// Ticks without the world's own schedule: the list, and no bodies.
    fn lists(&mut self, ticks: u64);
    fn ticks(&mut self, ticks: u64);
    /// Those with an entity.
    fn bodies(&self) -> Vec<(ShownCar, Entity)>;
}

impl Parked for Town {
    fn parked(&self) -> &ParkedCars {
        self.world.resource::<ParkedCars>().unwrap()
    }

    fn list(&self) -> Vec<ShownCar> {
        self.parked().shown().to_vec()
    }

    fn count(&self) -> ParkedStats {
        self.parked().stats()
    }

    fn lists(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.populate();
        }
    }

    fn ticks(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick();
        }
    }

    fn bodies(&self) -> Vec<(ShownCar, Entity)> {
        let shown = self.parked().shown().iter();
        shown.filter_map(|s| Some((*s, s.entity?))).collect()
    }
}

fn with<T: Component>(world: &World) -> Vec<Entity> {
    let all = world.entities();
    all.filter(|e| world.get::<T>(*e).is_some()).collect()
}

fn spots(list: &[ShownCar]) -> BTreeSet<SpotKey> {
    list.iter().map(|s| s.car.spot).collect()
}

/// The list without what is alive of it.
fn cars(list: &[ShownCar]) -> Vec<ShownCar> {
    let bare = |s: &ShownCar| ShownCar { entity: None, ..*s };
    list.iter().map(bare).collect()
}

/// The box of a car of the list.
fn slab_of(world: &World, shown: &ShownCar) -> Slab {
    let models = world.resource::<VehicleModels>().unwrap();
    let [width, _, length] = models
        .get(shown.vehicle)
        .unwrap()
        .desc()
        .chassis
        .half_extents_m;
    let ahead = shown.rotation.rotate(-Vec3::Z);
    let flat = f64::from(ahead.x.hypot(ahead.z));
    Slab {
        middle: (shown.pos.0.x, shown.pos.0.z),
        ahead: (f64::from(ahead.x) / flat, f64::from(ahead.z) / flat),
        half: (f64::from(width), f64::from(length)),
    }
}

/// Its nose and its tail.
fn ends_of(world: &World, shown: &ShownCar) -> [WorldPos; 2] {
    let slab = slab_of(world, shown);
    [slab.half.1, -slab.half.1].map(|m| {
        let (x, z) = slab.along(m);
        at(x, z)
    })
}

#[test]
fn nothing_parks_without_a_parking_lane() {
    for (roads, parks) in [(grid(4, 100.0), false), (parked_grid(4, 4, 100.0), true)] {
        let mut town = town_of(roads.graph(), 1.0);
        town.sources(everywhere(150.0, 150.0));
        town.lists(5 * MINUTE);
        assert_eq!(town.count().spots > 400, parks);
        assert_eq!(town.count().shown > 400, parks, "{:?}", town.count());
    }
}

#[test]
fn as_many_as_the_district_wants() {
    let shown = |parked: f32| {
        let mut town = town_of(parked_grid(4, 4, 100.0).graph(), parked);
        town.sources(everywhere(150.0, 150.0));
        town.lists(5 * SECOND);
        assert!(town.count().spots > 400, "{:?}", town.count());
        assert_eq!(town.count().shown as usize, town.list().len());
        (town.list().len() as f32, town.count().spots as f32)
    };
    for parked in [0.0, 0.3, 0.6, 1.0] {
        let (cars, spots) = shown(parked);
        println!("{parked}: {cars} of {spots}");
        assert!(
            (cars / spots - parked).abs() < 0.05,
            "{parked}: {cars} of {spots}"
        );
    }

    // Two districts, and one whose own scale halves its profile.
    let mut town = town_of(parked_grid(9, 3, 100.0).graph(), 1.0);
    let boxes = vec![
        (share("few", 0.2), [-50.0, -50.0, 250.0, 250.0]),
        (share("half", 0.8), [250.0, -50.0, 550.0, 250.0]),
    ];
    town.dense(share("many", 0.9), boxes, 1);
    let old = town.world.resource::<PopulationTables>().unwrap();
    let mut districts: Vec<DistrictRules> = old.districts().to_vec();
    let of = |id| move |d: &&mut DistrictRules| d.id == DistrictId(id);
    districts.iter_mut().find(of(3)).unwrap().density_scale = 0.5;
    let tables = PopulationTables::new(old.profiles().to_vec(), districts).unwrap();
    town.world.insert_resource(tables);
    town.sources(everywhere(400.0, 100.0));
    town.lists(5 * SECOND);
    let taken = town.list();
    town.dense(share("many", 1.0), Vec::new(), 1);
    town.lists(5 * SECOND);
    let all = town.list();
    for (from, to, wanted) in [
        (-50.0, 250.0, 0.2),
        (250.0, 550.0, 0.4),
        (550.0, 850.0, 0.9),
    ] {
        let here = |list: &[ShownCar]| {
            let x = |s: &&ShownCar| (from + 6.0..to - 6.0).contains(&s.pos.0.x);
            list.iter().filter(x).count() as f32
        };
        let found = here(&taken) / here(&all);
        println!("{from} to {to}: {found} of {}", here(&all));
        assert!((found - wanted).abs() < 0.07, "{found}, not {wanted}");
    }
    // `pop.density_scale` counts too.
    town.world
        .resource_mut::<PopulationTiers>()
        .unwrap()
        .density_scale = 0.5;
    town.lists(5 * SECOND);
    let half = town.list().len() as f32 / all.len() as f32;
    assert!((half - 0.5).abs() < 0.05, "{half}");
}

#[test]
fn a_spot_in_a_driving_lane_is_left_out() {
    let street = |parking: f32, more: &[Line]| {
        let mut lines = vec![
            Line(-1.75, LaneTravel::Backward, LaneKind::Car, 3.5),
            Line(1.75, LaneTravel::Forward, LaneKind::Car, 3.5),
            Line(parking, LaneTravel::Forward, LaneKind::Parking, 2.3),
        ];
        lines.extend(more);
        lines
    };
    let open = |x, z| End::Open(x, z);
    let spots = |make: &dyn Fn(&mut Roads)| {
        let mut roads = Roads::default();
        make(&mut roads);
        let mut town = town_of(roads.graph(), 1.0);
        town.sources(everywhere(50.0, 0.0));
        town.lists(3 * SECOND);
        let list = town.list();
        assert_eq!(list.len(), town.count().spots as usize);
        list.iter().map(|s| s.pos.0.x).collect::<Vec<f64>>()
    };
    let (a, b) = (open(5.0, 0.0), open(125.0, 0.0));
    // From 10 m to 120 m: spots 5 m clear of both ends, on a road that begins at 0.
    let good = spots(&|r| r.lines(a, b, &street(4.65, &[]), LIMIT_MPS));
    assert_eq!(good.len(), 18, "{good:?}");
    // Half a metre into the car lane.
    let bad = spots(&|r| r.lines(a, b, &street(4.15, &[]), LIMIT_MPS));
    assert!(bad.is_empty(), "{bad:?}");
    // Over a bike lane.
    let bike = Line(4.65, LaneTravel::Forward, LaneKind::Bike, 1.5);
    let bad = spots(&|r| r.lines(a, b, &street(4.65, &[bike]), LIMIT_MPS));
    assert!(bad.is_empty(), "{bad:?}");
    // Another road that crosses at 65 m takes only what is under it.
    let across = [Line(0.0, LaneTravel::Forward, LaneKind::Car, 3.5)];
    let some = spots(&|r| {
        r.lines(a, b, &street(4.65, &[]), LIMIT_MPS);
        r.lines(open(65.0, -40.0), open(65.0, 40.0), &across, LIMIT_MPS);
    });
    assert!(some.len() >= 16 && some.len() < 18, "{some:?}");
    assert!(some.iter().all(|x| (x - 65.0).abs() > 4.0), "{some:?}");
    // The same lane twice, for both ways, is one lane.
    let twice = spots(&|r| {
        let mut lines = street(4.65, &[]);
        lines[2].1 = LaneTravel::Both;
        r.lines(a, b, &lines, LIMIT_MPS);
    });
    assert_eq!(twice, good);
}

#[test]
fn the_same_cars_come_back() {
    let run = |seed: u64| {
        let mut town = town_of(parked_grid(4, 4, 100.0).graph(), 0.6);
        town.world
            .insert_resource(ParkedCars::new(seed, vehicles()));
        town.sources(everywhere(150.0, 150.0));
        town.ticks(5 * SECOND);
        let before = town.list();
        assert!(town.bodies().len() > 20);
        town.sources(everywhere(1_650.0, 150.0));
        town.ticks(2 * SECOND);
        assert!(town.list().is_empty());
        town.sources(everywhere(150.0, 150.0));
        town.ticks(5 * SECOND);
        assert_eq!(cars(&town.list()), cars(&before));
        before
    };
    let (one, other) = (run(5), run(6));
    assert!(one.len() > 200);
    assert_ne!(spots(&one), spots(&other));
}

#[test]
fn the_cells_come_in_any_order() {
    let list = |order: usize| {
        let mut chunks = parked_grid(6, 4, 100.0).chunks();
        match order {
            1 => chunks.reverse(),
            2 => chunks.rotate_left(5),
            _ => {}
        }
        let mut town = town_of(LaneGraph::new(LaneSettings::default()), 0.6);
        town.sources(everywhere(250.0, 150.0));
        for chunk in chunks {
            town.lanes.insert_chunk(chunk).unwrap();
            // At once, or one a second.
            town.lists(if order == 2 { SECOND } else { 0 });
        }
        town.lists(10 * SECOND);
        assert!(town.list().len() > 200);
        cars(&town.list())
    };
    let forwards = list(0);
    assert_eq!(forwards, list(1));
    assert_eq!(forwards, list(2));
    // A street that is cut by a cell counts on over the cut.
    for two in forwards.windows(2) {
        let [a, b] = [two[0], two[1]];
        if a.car.spot.lane == b.car.spot.lane {
            let spots = b.car.spot.index - a.car.spot.index;
            let off = a.pos.distance(b.pos) - 6.0 * f64::from(spots);
            assert!(off.abs() < 1.5, "{a:?} and {b:?}");
        }
    }
}

/// A camera at `(x, z)` that looks along `way` and moves at `mps` there, and sees as far as a game
/// is told to let it: 7/8 of `minimal_m`.
fn looks(rules: &TierRules, (x, z): (f64, f64), way: Vec3, mps: f32) -> TierSource {
    let range_m = rules.distances.minimal_m * 7.0 / 8.0;
    TierSource {
        pos: at(x, z).offset(Vec3::Y * 1.7),
        view: Some(ViewCone::from_fov(way, 1.4, range_m)),
        velocity_mps: way * mps,
    }
}

/// 2.4 km of streets, two blocks deep.
fn long_street(rules: TierRules, profile: PopulationProfile) -> Town {
    let lanes = parked_grid(25, 3, 100.0).graph();
    town_with(lanes, rules, NoHooks, profile, 0)
}

#[test]
fn nobody_sees_one_come_or_go() {
    let rules = TierRules::default();
    let (mut came, mut went) = (0, 0);
    for (mps, seconds) in [(1.5, 120), (14.0, 120), (33.0, 50)] {
        // Full at the start and empty at the end.
        let mut hourly = [1.0f32; 24];
        hourly[13] = 0.0;
        let mut profile = share("street", 0.9);
        profile.parked.hourly = Curve24h { samples: hourly };
        let mut town = long_street(rules, profile);
        town.sources(everywhere(100.0, 100.0));
        town.world.insert_resource(WorldClock::at(0, 1, 12.0));
        town.lists(5 * SECOND);
        let mut was: BTreeMap<SpotKey, ShownCar> = BTreeMap::new();
        let mut sees = town.world.resource::<ParkedCars>().map(|_| None);
        for tick in 0..seconds * SECOND {
            let t = tick as f64 / SECOND as f64;
            // There, a turn on the spot, and back.
            let half = seconds as f64 / 2.0;
            let turn = ((t - half) / 2.0).clamp(0.0, 1.0) * std::f64::consts::PI;
            let way = Vec3::new(turn.cos() as f32, 0.0, turn.sin() as f32);
            let gone = if t < half { t } else { 2.0 * half - t };
            let source = looks(&rules, (100.0 + gone * f64::from(mps), 101.75), way, mps);
            let hour = 12.0 + (t / seconds as f64) as f32;
            town.world.insert_resource(WorldClock::at(0, 1, hour));
            town.sources(vec![source]);
            town.lists(1);
            let now: BTreeMap<_, _> = town.list().iter().map(|s| (s.car.spot, *s)).collect();
            if let Some(Some(())) = sees {
                let new = now.iter().filter(|(k, _)| !was.contains_key(k));
                let old = was.iter().filter(|(k, _)| !now.contains_key(k));
                came += new.clone().count();
                went += old.clone().count();
                for (_, car) in new.chain(old) {
                    for end in ends_of(&town.world, car) {
                        let end = end.offset(Vec3::Y * (car.pos.0.y as f32));
                        let view = source.view.unwrap();
                        assert!(!view.sees(source.pos, end), "{t} s at {mps} m/s: {car:?}");
                        let off = end.distance(source.pos);
                        assert!(off >= rules.min_spawn_m, "{off} m off");
                    }
                }
            }
            sees = Some(Some(()));
            was = now;
        }
    }
    println!("{came} came, {went} went");
    assert!(came > 200 && went > 400, "{came} came, {went} went");
}

/// On a drive at 33 m/s: the least share of the cars that should be within 300 m ahead, or as far
/// as the source looks if that is less, that are.
/// The source says it goes at `says_mps`.
fn least_ahead(rules: TierRules, says_mps: f32) -> f64 {
    let everything = {
        let mut rules = anywhere();
        rules.distances.minimal_m = 3_000.0;
        let mut town = long_street(rules, share("street", 0.6));
        town.sources(everywhere(1_200.0, 100.0));
        town.lists(10 * SECOND);
        town.list()
    };
    let mut town = long_street(rules, share("street", 0.6));
    town.sources(everywhere(100.0, 100.0));
    town.lists(5 * SECOND);
    let mut least = 1.0f64;
    let reach_m = (rules.distances.minimal_m * 7.0 / 8.0).min(300.0);
    for tick in 0..60 * SECOND {
        let x = 100.0 + 33.0 * tick as f64 / SECOND as f64;
        let source = looks(&rules, (x, 101.75), Vec3::X, says_mps);
        town.sources(vec![source]);
        town.lists(1);
        if tick % 30 > 0 || tick < 10 * SECOND {
            continue;
        }
        let here = spots(&town.list());
        let ahead = |s: &&ShownCar| s.pos.0.x > x && s.pos.distance(source.pos) < reach_m;
        let wanted: Vec<_> = everything.iter().filter(ahead).collect();
        if wanted.len() > 8 {
            let there = wanted.iter().filter(|s| here.contains(&s.car.spot)).count();
            least = least.min(there as f64 / wanted.len() as f64);
        }
    }
    least
}

#[test]
fn the_street_ahead_is_full() {
    let least = least_ahead(TierRules::default(), 33.0);
    println!("{least}");
    assert!(least >= 0.95, "{least}");
    // Where the source does not say that it moves, and the list reaches less far.
    let short = TierRules {
        distances: TierDistances {
            active_m: 20.0,
            reduced_m: 50.0,
            minimal_m: 100.0,
        },
        ..TierRules::default()
    };
    let (says, silent) = (least_ahead(short, 33.0), least_ahead(short, 0.0));
    println!("at 100 m: {says}, silent {silent}");
    assert!(says >= 0.95 && silent < 0.95, "{says}, {silent}");
}

/// One straight road along x with a parking lane each way, that climbs by `slope`.
fn climbing(slope: f32) -> LaneGraph {
    street_on(slope, 0.0)
}

/// The same, on ground that rises by `along` for each metre of x and by `across` for each of z.
fn street_on(along: f32, across: f32) -> LaneGraph {
    let mut graph = LaneGraph::new(LaneSettings::default());
    graph.insert_chunk(street_chunk(along, across)).unwrap();
    graph
}

fn street_chunk(along: f32, across: f32) -> LaneChunk {
    let lane = |index: u8, reverse: bool, z: f32| {
        let at = |x: f32| Vec3::new(x, x * along + z * across, z);
        let (from, to) = if reverse { (300.0, 0.0) } else { (0.0, 300.0) };
        ChunkLane {
            key: LaneKey {
                road: 0,
                lane: index,
                reverse,
            },
            kind: LaneKind::Parking,
            width_m: 2.3,
            speed_limit_mps: 5.0,
            s_entry_m: from,
            s_exit_m: to,
            points: vec![at(from), at(to)],
            left: None,
            right: None,
        }
    };
    LaneChunk {
        key: LaneChunkKey(1),
        origin: WorldPos::ORIGIN,
        lanes: vec![lane(0, false, 4.65), lane(1, true, -4.65)],
        connectors: Vec::new(),
        junctions: Vec::new(),
    }
}

/// Turns the ground under the town so.
fn tilt_ground(town: &mut Town, tilt: Quat) {
    let ground = with::<Collider>(&town.world)[0];
    *town.world.get_mut::<WorldTransform>(ground).unwrap() = WorldTransform {
        position: WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y)),
        rotation: tilt,
    };
}

/// A street of steep ground is as full as any other: a car that only settles is not taken.
#[test]
fn they_stay_on_a_steep_street() {
    const BICYCLE: ArchetypeId = ArchetypeId(7);
    let model = euc_asset_db::AssetId(7);
    for (deg, across) in [(10.0f32, false), (15.0, false), (10.0, true), (15.0, true)] {
        let slope = deg.to_radians().tan();
        let (lanes, tilt) = if across {
            let tilt = Quat::from_axis_angle(Vec3::X, -deg.to_radians());
            (street_on(0.0, slope), tilt)
        } else {
            let tilt = Quat::from_axis_angle(Vec3::Z, deg.to_radians());
            (street_on(slope, 0.0), tilt)
        };
        let mix = [(1, 1.0), (2, 1.0), (BICYCLE.0, 1.0)];
        let profile = PopulationProfile {
            parked: DensityCurve::flat(1.0),
            ..profile("town", 0.0, &mix)
        };
        let mut town = town_with(lanes, anywhere(), NoHooks, profile, 0);
        let models = town.world.resource_mut::<VehicleModels>().unwrap();
        let bicycle = VehicleModel::new(examples::bicycle().unwrap()).unwrap();
        models.insert(model, bicycle);
        let mut vehicles = vehicles();
        vehicles.insert(BICYCLE, model);
        town.world.insert_resource(ParkedCars::new(5, vehicles));
        tilt_ground(&mut town, tilt);
        town.sources(everywhere(60.0, 0.0));
        town.ticks(2 * SECOND);
        let before = town.bodies();
        assert!(before.len() > 20, "{deg} {across}: {:?}", town.count());
        assert!(before.iter().any(|b| b.0.vehicle == model));
        for _ in 0..60 {
            town.ticks(SECOND);
            let count = town.count();
            let parked = with::<ParkedCar>(&town.world).len();
            assert_eq!(count.gone, 0, "{deg} {across}: {count:?}");
            assert!(count.bodies <= 64 && count.bodies as usize == parked);
        }
        let after = town.bodies();
        assert!(before.iter().all(|b| after.iter().any(|a| a.1 == b.1)));
    }
}

/// A spot with a vehicle in it that is not on the list is not free, whoever left it there.
#[test]
fn a_spot_somebody_parks_in_stays_empty() {
    let set_share = |town: &mut Town, parked: f32| town.dense(share("town", parked), Vec::new(), 1);
    let has = |town: &Town, spot: SpotKey| spots(&town.list()).contains(&spot);
    let next = |spot: SpotKey, by: i32| SpotKey {
        index: spot.index.checked_add_signed(by).unwrap(),
        ..spot
    };
    let mut full = town_of(climbing(0.0), 1.0);
    full.sources(everywhere(60.0, 0.0));
    full.lists(2 * SECOND);
    let car = full.list()[8];
    let spot = car.car.spot;

    // The player's own, half a metre from where a car of the list would stand.
    let mut town = town_of(climbing(0.0), 0.0);
    town.sources(everywhere(60.0, 0.0));
    town.ticks(SECOND);
    let place = at(car.pos.0.x, car.pos.0.z).offset(Vec3::X * 0.2);
    let yaw = -std::f32::consts::FRAC_PI_2;
    let own =
        spawn_standing_vehicle(&mut town.world, HATCHBACK, place, yaw, Fidelity::Reduced).unwrap();
    set_share(&mut town, 1.0);
    town.ticks(3 * SECOND);
    assert!(!has(&town, spot));
    assert!(has(&town, next(spot, 1)) && has(&town, next(spot, -1)));
    // It drives off, and nobody looks.
    town.world.despawn(own).unwrap();
    town.ticks(2 * SECOND);
    assert!(has(&town, spot));

    // A car the player kept, also when its cell goes and comes again.
    let kept = town.bodies().into_iter().find(|b| b.0.car.spot == spot);
    let kept = kept.unwrap().1;
    town.world.remove::<ParkedCar>(kept).unwrap();
    town.ticks(SECOND);
    assert!(!has(&town, spot));
    town.lists(21 * MINUTE);
    assert_eq!(town.count().gone, 0);
    assert!(!has(&town, spot), "two in one spot");
    assert!(town.lanes.remove_chunk(LaneChunkKey(1)));
    town.lists(2 * SECOND);
    assert!(town.list().is_empty());
    town.lanes.insert_chunk(street_chunk(0.0, 0.0)).unwrap();
    town.lists(5 * SECOND);
    assert!(
        !has(&town, spot),
        "two in one spot, once the cell came again"
    );
    assert!(has(&town, next(spot, 1)) && has(&town, next(spot, -1)));

    // One that is on the list already goes when somebody parks in its place, but not in view.
    let mut town = town_of(climbing(0.0), 1.0);
    town.sources(everywhere(car.pos.0.x + 120.0, 0.0));
    town.ticks(2 * SECOND);
    assert!(has(&town, spot) && town.bodies().iter().all(|b| b.0.car.spot != spot));
    let sees = looks(
        &TierRules::default(),
        (car.pos.0.x + 120.0, 0.0),
        -Vec3::X,
        0.0,
    );
    town.sources(vec![sees]);
    spawn_standing_vehicle(&mut town.world, HATCHBACK, place, yaw, Fidelity::Reduced).unwrap();
    town.ticks(2 * SECOND);
    assert!(has(&town, spot), "it went in view");
    town.sources(everywhere(car.pos.0.x + 120.0, 0.0));
    town.ticks(2 * SECOND);
    assert!(!has(&town, spot));
}

/// A car that was nudged stays where it is when it goes back to the list.
#[test]
fn one_that_is_nudged_does_not_jump() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.sources(everywhere(60.0, 0.0));
    town.ticks(4 * SECOND);
    let (car, entity) = town.bodies()[8];
    let place = town.world.get_mut::<WorldTransform>(entity).unwrap();
    place.position = place.position.offset(Vec3::X * 0.2);
    town.ticks(SECOND);
    assert_eq!(town.count().gone, 0);
    let (was, _) = vehicle_pose(&town.world, entity).unwrap();
    town.sources(everywhere(car.pos.0.x + 100.0, 0.0));
    town.ticks(SECOND);
    assert!(!town.world.is_alive(entity));
    let list = town.list();
    let now = list.iter().find(|s| s.car == car.car).unwrap();
    assert!(now.entity.is_none());
    let off = now.pos.relative_to(was).length();
    assert!(off < 1.0e-3, "it jumped {off} m");
}

/// A near car whose place refuses it costs no other its body.
#[test]
fn a_refused_one_takes_no_body_away() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.world.resource_mut::<ParkedCars>().unwrap().max_bodies = 20;
    let far = |s: &ShownCar| (s.pos.0.x - 60.0).hypot(s.pos.0.z);
    town.sources(everywhere(300.0, 0.0));
    town.lists(3 * SECOND);
    let list = town.list();
    let nearest = list.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
    let nearest = *nearest.unwrap();
    assert!(nearest.entity.is_none());
    let crate_is = town.world.spawn();
    let on = WorldTransform::at(nearest.pos);
    town.world.insert(crate_is, on).unwrap();
    let collider = Collider::new(ShapeRef::cuboid(Vec3::new(1.0, 1.5, 0.8)));
    town.world.insert(crate_is, collider).unwrap();
    town.world.run_schedule();
    town.sources(everywhere(60.0, 0.0));
    town.ticks(5 * SECOND);
    let bodies = |town: &Town| -> BTreeSet<u64> {
        let all = town.bodies();
        all.iter().map(|b| b.1.to_bits()).collect()
    };
    let before = bodies(&town);
    assert_eq!(before.len(), 20);
    assert!(town.count().without_ground >= 1);
    for _ in 0..10 * SECOND {
        town.tick();
        assert_eq!(bodies(&town), before);
    }
}

fn turned_deg(a: Quat, b: Quat) -> f32 {
    (2.0 * a.dot(b).abs().min(1.0).acos()).to_degrees()
}

#[test]
fn a_near_one_is_where_the_far_one_was() {
    for slope in [0.0f32, 0.05] {
        let mut town = town_of(climbing(slope), 0.8);
        tilt_ground(&mut town, Quat::from_axis_angle(Vec3::Z, slope.atan()));
        let (mut worst_m, mut worst_deg, mut seen, mut gone) = (0.0f32, 0.0f32, 0, 0);
        let mut off = |car: &ShownCar, pose: (WorldPos, Quat)| {
            worst_m = worst_m.max(pose.0.relative_to(car.pos).length());
            worst_deg = worst_deg.max(turned_deg(pose.1, car.rotation));
        };
        let mut was: BTreeMap<u64, (ShownCar, (WorldPos, Quat))> = BTreeMap::new();
        for tick in 0..100 * SECOND {
            let x = 3.0 * tick as f64 / SECOND as f64;
            town.sources(everywhere(x, 0.0));
            town.populate();
            let mut now = BTreeMap::new();
            for (car, entity) in town.bodies() {
                let pose = vehicle_pose(&town.world, entity).unwrap();
                if !was.contains_key(&entity.to_bits()) {
                    seen += 1;
                    off(&car, pose);
                }
                now.insert(entity.to_bits(), (car, pose));
            }
            for (_, (car, pose)) in was.iter().filter(|(e, _)| !now.contains_key(e)) {
                gone += 1;
                off(car, *pose);
            }
            was = now;
            town.world.run_schedule();
        }
        println!("slope {slope}: {seen} came, {gone} went, {worst_m} m, {worst_deg} degrees");
        assert!(seen > 50 && gone > 20, "{seen} came, {gone} went");
        assert!(worst_m <= 0.05, "{worst_m} m");
        assert!(worst_deg <= 1.0, "{worst_deg} degrees");
    }
}

fn is_asleep(world: &World, entity: Entity) -> bool {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity).unwrap();
    physics.is_sleeping(body).unwrap()
}

#[test]
fn they_stand_and_sleep() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.sources(everywhere(150.0, 0.0));
    town.ticks(2);
    let mut set_down: BTreeMap<u64, WorldPos> = BTreeMap::new();
    let mut slept: BTreeMap<u64, (u64, WorldPos)> = BTreeMap::new();
    let mut first: BTreeMap<u64, u64> = BTreeMap::new();
    let mut worst = (0.0f32, 0.0f32, 0u64);
    for tick in 0..MINUTE {
        town.populate();
        for (_, entity) in town.bodies() {
            let (pos, _) = vehicle_pose(&town.world, entity).unwrap();
            let down = *set_down.entry(entity.to_bits()).or_insert(pos);
            let came = *first.entry(entity.to_bits()).or_insert(tick);
            worst.0 = worst.0.max(pos.relative_to(down).length());
            if let Some((_, pos_asleep)) = slept.get(&entity.to_bits()) {
                worst.1 = worst.1.max(pos.relative_to(*pos_asleep).length());
                assert!(is_asleep(&town.world, entity), "one woke");
            } else if tick > came && is_asleep(&town.world, entity) {
                slept.insert(entity.to_bits(), (tick, pos));
                worst.2 = worst.2.max(tick - came);
            }
        }
        town.world.run_schedule();
    }
    println!("{worst:?} of {}", set_down.len());
    assert!(set_down.len() >= 40, "{}", set_down.len());
    assert_eq!(slept.len(), set_down.len());
    assert!(worst.0 <= 0.012, "{} m before it slept", worst.0);
    assert!(worst.1 <= 1e-4, "{} m asleep", worst.1);
    assert!(worst.2 <= 3 * SECOND, "{} ticks awake", worst.2);

    // One that is pushed wakes, and nobody else.
    let (_, entity) = town.bodies()[7];
    push(&mut town.world, entity, Vec3::X * 1.0);
    town.tick();
    let awake = |e: &(ShownCar, Entity)| !is_asleep(&town.world, e.1);
    let awake: Vec<Entity> = town
        .bodies()
        .iter()
        .filter(|e| awake(e))
        .map(|e| e.1)
        .collect();
    assert_eq!(awake, [entity]);
}

/// Gives a vehicle this speed.
fn push(world: &mut World, entity: Entity, mps: Vec3) {
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity).unwrap();
    physics.set_velocity(body, mps, Vec3::ZERO).unwrap();
}

#[test]
fn a_person_and_a_shot_stop_at_one() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.sources(everywhere(0.0, 0.0));
    town.ticks(3 * SECOND);
    let physics = town.world.resource::<PhysicsWorld>().unwrap().query();
    // Across the road at each car of this side.
    let meets = |car: &ShownCar| {
        let from = at(car.pos.0.x, 0.0).offset(Vec3::Y * 0.9);
        let ray = Ray::new(from, Vec3::Z, 10.0);
        let shot = physics.raycast(&ray, &QueryFilter::default());
        let person = ShapeRef::capsule(0.5, 0.3);
        let filter = QueryFilter::default();
        let sweep = physics.sweep(&person, from, Quat::IDENTITY, Vec3::Z, 10.0, &filter);
        (shot.and_then(|h| h.entity), sweep.and_then(|h| h.entity))
    };
    let side: Vec<ShownCar> = town
        .list()
        .into_iter()
        .filter(|s| s.pos.0.z > 0.0)
        .collect();
    let near = side.iter().filter(|s| s.pos.0.x < 78.0);
    assert!(near.clone().count() >= 10);
    for car in near {
        assert!(car.entity.is_some());
        assert_eq!(meets(car), (car.entity, car.entity));
    }
    let far = side.iter().filter(|s| s.pos.0.x > 100.0);
    assert!(far.clone().count() >= 10);
    for car in far {
        assert_eq!((car.entity, meets(car)), (None, (None, None)));
    }
}

#[test]
fn one_that_is_driven_off() {
    type Takes = fn(&mut Town, Entity);
    let ways: [(&str, Takes); 5] = [
        ("driven", |town, entity| {
            *town.world.get_mut::<VehicleInput>(entity).unwrap() = VehicleInput {
                throttle: 1.0,
                ..VehicleInput::default()
            };
        }),
        ("pushed", |town, entity| {
            let place = town.world.get_mut::<WorldTransform>(entity).unwrap();
            place.position = place.position.offset(Vec3::X * 0.3);
        }),
        ("damaged", |town, entity| {
            damage_vehicle(&mut town.world, entity, DamageComponentId(0), 5.0, None).unwrap();
        }),
        ("made Full", |town, entity| {
            town.world.get_mut::<Vehicle>(entity).unwrap().fidelity = Fidelity::Full;
        }),
        ("kept", |town, entity| {
            town.world.remove::<ParkedCar>(entity).unwrap();
        }),
    ];
    for (way, takes) in ways {
        let mut town = town_of(climbing(0.0), 1.0);
        town.sources(everywhere(60.0, 0.0));
        town.ticks(4 * SECOND);
        let before = town.list();
        let (car, entity) = town.bodies()[8];
        takes(&mut town, entity);
        let mut left_at = None;
        for tick in 0..3 * SECOND {
            let (pos, _) = vehicle_pose(&town.world, entity).unwrap();
            town.populate();
            let there = spots(&town.list()).contains(&car.car.spot);
            if !there && left_at.is_none() {
                left_at = Some((tick, pos.relative_to(car.pos).length()));
                // It stops before it meets the next one.
                *town.world.get_mut::<VehicleInput>(entity).unwrap() = VehicleInput {
                    brake: 1.0,
                    handbrake: true,
                    ..VehicleInput::default()
                };
            }
            town.world.run_schedule();
        }
        let (tick, moved) = left_at.unwrap_or_else(|| panic!("{way}: it is still parked"));
        println!("{way}: off the list after {tick} ticks, {moved} m");
        if way == "driven" {
            assert!((0.2..0.4).contains(&moved), "{moved} m");
        } else {
            assert_eq!(tick, 0, "{way}");
        }
        assert!(town.world.is_alive(entity), "{way}");
        assert_eq!(town.list().len() + 1, before.len(), "{way}");
        assert_eq!(town.count().gone, 1);
        for (other, body) in town.bodies() {
            assert_ne!(body, entity);
            assert!(before
                .iter()
                .any(|s| s.entity == Some(body) && s.car == other.car));
        }

        // Its spot stays empty for 20 minutes, and while somebody looks at it, or the car is in it.
        let is_back = |town: &Town| spots(&town.list()).contains(&car.car.spot);
        town.lists(19 * MINUTE);
        assert!(!is_back(&town), "{way}");
        let x = car.pos.0.x;
        let looks = |sees: bool| {
            let mut source = looks(&TierRules::default(), (x - 60.0, 0.0), Vec3::X, 0.0);
            if !sees {
                source.view = None;
            }
            vec![source]
        };
        town.sources(looks(true));
        town.lists(2 * MINUTE);
        assert!(!is_back(&town), "{way}: it came back in view");
        town.sources(looks(false));
        town.lists(2 * SECOND);
        assert!(!is_back(&town), "{way}: two in one spot");
        town.world.despawn(entity).unwrap();
        town.lists(2 * SECOND);
        assert!(is_back(&town), "{way}");
        assert_eq!(town.count().gone, 0);
        assert_eq!(cars(&town.list()), cars(&before));
    }
}

#[test]
fn one_that_is_left() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.sources(everywhere(60.0, 0.0));
    town.ticks(4 * SECOND);
    let bodies = town.bodies();
    let (left, kept) = (bodies[5].1, bodies[9].1);
    for entity in [left, kept] {
        let place = town.world.get_mut::<WorldTransform>(entity).unwrap();
        place.position = place.position.offset(Vec3::X * 0.4);
    }
    town.ticks(SECOND);
    assert_eq!(town.count().gone, 2);
    town.world.remove::<ParkedCar>(kept).unwrap();
    let alive = |town: &Town| [left, kept].map(|e| town.world.is_alive(e));
    // 400 m off, then further but in view, then unseen.
    town.sources(everywhere(440.0, 0.0));
    town.ticks(5 * SECOND);
    assert_eq!(alive(&town), [true, true]);
    let rules = TierRules::default();
    let mut far = looks(&rules, (600.0, 0.0), -Vec3::X, 0.0);
    far.view = far.view.map(|view| ViewCone {
        range_m: 1_000.0,
        ..view
    });
    town.sources(vec![far]);
    town.ticks(5 * SECOND);
    assert_eq!(alive(&town), [true, true]);
    town.sources(everywhere(600.0, 0.0));
    town.ticks(SECOND);
    assert_eq!(alive(&town), [false, true]);
}

#[test]
fn no_more_bodies_than_allowed() {
    let mut town = town_of(climbing(0.0), 1.0);
    town.world.resource_mut::<ParkedCars>().unwrap().max_bodies = 10;
    let far = |car: &ShownCar, x: f64| (car.pos.0.x - x).hypot(car.pos.0.z);
    let mut x = 60.0;
    town.sources(everywhere(x, 0.0));
    town.ticks(5 * SECOND);
    for step in 0..60 * SECOND {
        // A walk, and then a stand.
        if step < 40 * SECOND {
            x += 1.5 / SECOND as f64;
        }
        town.sources(everywhere(x, 0.0));
        let before = town.bodies();
        town.tick();
        let bodies = town.bodies();
        assert!(bodies.len() <= 10);
        if step > 40 * SECOND {
            let same = |a: &[(ShownCar, Entity)]| a.iter().map(|b| b.1).collect::<Vec<_>>();
            assert_eq!(same(&before), same(&bodies), "they change places");
        }
        if step % SECOND == 0 {
            assert_eq!(bodies.len(), 10);
            let furthest = bodies.iter().map(|b| far(&b.0, x)).fold(0.0, f64::max);
            let list = town.list();
            let without = list.iter().filter(|s| s.entity.is_none());
            let nearest = without.map(|s| far(s, x)).fold(f64::INFINITY, f64::min);
            assert!(
                furthest <= nearest + 16.5,
                "{furthest} m has one, {nearest} m none"
            );
        }
    }
    // One that comes back and forth over a line does not swap them each time.
    let mut swaps = 0;
    for step in 0..20 * SECOND {
        let off = if (step / 30) % 2 == 0 { 1.0 } else { -1.0 };
        town.sources(everywhere(x + off, 0.0));
        let before: BTreeSet<u64> = town.bodies().iter().map(|b| b.1.to_bits()).collect();
        town.tick();
        swaps += town
            .bodies()
            .iter()
            .filter(|b| !before.contains(&b.1.to_bits()))
            .count();
    }
    assert_eq!(swaps, 0);
}

#[test]
fn no_ground_no_body() {
    let mut town = town_of(climbing(0.0), 1.0);
    let ground_is = with::<Collider>(&town.world)[0];
    town.world.despawn(ground_is).unwrap();
    town.sources(everywhere(60.0, 0.0));
    town.ticks(5 * SECOND);
    let count = town.count();
    assert!(count.shown > 40 && count.bodies == 0, "{count:?}");
    assert!(count.without_ground > 20, "{count:?}");
    ground(&mut town.world, 500.0);
    town.ticks(3 * SECOND);
    let count = town.count();
    assert!(count.bodies > 20 && count.without_ground == 0, "{count:?}");
}

#[test]
fn it_adds_nothing_by_default() {
    let run = |parks: bool| {
        let mut town = Town::new(parked_grid(3, 3, 100.0).graph(), anywhere(), NoHooks);
        ground(&mut town.world, 500.0);
        town.dense(profile("town", 20.0, MIX), Vec::new(), 4);
        if parks {
            town.world.insert_resource(ParkedCars::new(5, vehicles()));
        }
        town.sources(everywhere(100.0, 100.0));
        town.ticks(30 * SECOND);
        assert!(town.live().len() > 10);
        if parks {
            assert!(town.count().spots > 100 && town.count().shown == 0);
        }
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        (town.flow().state_hash(), store.state_hash())
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn the_same_seed_the_same_street() {
    let run = |workers: usize| {
        let lanes = parked_grid(4, 4, 100.0).graph();
        let mut town = town_with(
            lanes,
            TierRules::default(),
            NoHooks,
            share("town", 0.6),
            workers,
        );
        for tick in 0..20 * SECOND {
            town.sources(everywhere(5.0 * tick as f64 / SECOND as f64, 100.0));
            town.tick();
        }
        assert!(town.bodies().len() > 20);
        let pose = |(_, e): &(ShownCar, Entity)| vehicle_pose(&town.world, *e).unwrap();
        let bits = |(pos, q): (WorldPos, Quat)| {
            let p = [pos.0.x, pos.0.y, pos.0.z].map(f64::to_bits);
            (p, [q.x, q.y, q.z, q.w].map(f32::to_bits))
        };
        let poses: Vec<_> = town.bodies().iter().map(|b| bits(pose(b))).collect();
        (town.list(), poses)
    };
    assert_eq!(run(0), run(0));
    assert_eq!(run(0), run(3));
}

/// Marks what the hooks were called for.
struct Painted(u64);

impl Component for Painted {}

struct Paints;

impl MemberHooks for Paints {
    fn parked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        assert!(world.get::<Vehicle>(entity).is_some());
        assert_eq!(world.get::<ParkedCar>(entity), Some(car));
        world.insert(entity, Painted(car.appearance_seed)).unwrap();
    }

    fn unparked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        assert_eq!(world.get::<Painted>(entity).unwrap().0, car.appearance_seed);
        world.spawn_painted();
    }
}

/// Counts the cars that went, as entities of their own.
trait SpawnPainted {
    fn spawn_painted(&mut self);
}

impl SpawnPainted for World {
    fn spawn_painted(&mut self) {
        let entity = self.spawn();
        self.insert(entity, Painted(0)).unwrap();
    }
}

#[test]
fn the_hooks_run_and_without_lanes_the_list_stands_still() {
    let mut town = town_with(climbing(0.0), anywhere(), Paints, share("town", 1.0), 0);
    town.sources(everywhere(60.0, 0.0));
    town.ticks(4 * SECOND);
    let bodies = town.bodies();
    assert!(bodies.len() > 20);
    let seed = |e: Entity| town.world.get::<Painted>(e).unwrap().0;
    assert!(bodies
        .iter()
        .all(|(s, e)| seed(*e) == s.car.appearance_seed));

    // Without lanes nothing comes or goes, but one that is taken is let go of.
    let before = town.list();
    town.sources(everywhere(2_000.0, 0.0));
    town.world.get_mut::<Vehicle>(bodies[0].1).unwrap().fidelity = Fidelity::Full;
    for _ in 0..SECOND {
        town.tick += 1;
        population_tick(&mut town.world, town.tick, &mut NoRouter, None);
        town.world.run_schedule();
    }
    assert_eq!(town.list().len() + 1, before.len());
    let after = town.bodies().len();
    assert_eq!(after + 1, bodies.len());

    town.ticks(2 * SECOND);
    assert!(town.list().is_empty());
    assert!(bodies.iter().all(|(_, e)| !town.world.is_alive(*e)));
    // Each of them, and the one that was left.
    let went = with::<Painted>(&town.world).len();
    assert_eq!(went, bodies.len());
}

#[test]
fn no_car_touches_traffic() {
    let lanes = parked_grid(5, 5, 100.0).graph();
    let mut town = Town::new(lanes, anywhere(), NoHooks);
    ground(&mut town.world, 1_000.0);
    let traffic = PopulationProfile {
        parked: DensityCurve::flat(1.0),
        ..profile("town", 30.0, MIX)
    };
    town.dense(traffic, Vec::new(), 3);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
    town.sources(everywhere(200.0, 200.0));
    let (mut most, mut changing, mut checked) = (0, 0, 0u64);
    let mut worst = 0.0f64;
    for tick in 0..10 * MINUTE {
        town.tick();
        if tick % 10 > 0 {
            continue;
        }
        let live = town.live();
        most = most.max(live.len());
        changing += town.flow().stats().changing;
        let parked: Vec<Slab> = {
            let list = town.parked().shown().iter();
            list.map(|s| slab_of(&town.world, s)).collect()
        };
        for (_, entity) in live {
            let car = town.slab(entity);
            for other in &parked {
                let off = (car.middle.0 - other.middle.0).hypot(car.middle.1 - other.middle.1);
                if off < 12.0 {
                    checked += 1;
                    worst = worst.max(car.overlap(other));
                }
            }
        }
        if tick == MINUTE {
            for (i, a) in parked.iter().enumerate() {
                let all = parked[..i].iter().map(|b| a.overlap(b));
                assert_eq!(all.fold(0.0, f64::max), 0.0, "two parked cars");
            }
        }
    }
    let shown = town.count().shown;
    println!("{most} cars, {changing} changes seen, {shown} parked, {checked} pairs, {worst} m");
    assert!(most >= 120 && changing > 0 && shown > 600 && checked > 10_000);
    assert_eq!(worst, 0.0, "a car touches a parked one by {worst} m");
}
