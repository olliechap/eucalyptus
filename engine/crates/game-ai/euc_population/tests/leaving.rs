//! Parked cars that drive off (POP-31): the same car, in one tick, when its way out is free and nobody
//! is at it, and never so many that the street empties.

#[path = "support/errands.rs"]
mod errands;
#[path = "support/roads.rs"]
mod roads;
#[path = "support/stops.rs"]
mod stops;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use errands::side_by_side;
use euc_ecs::{Component, Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_nav::LaneKey;
use euc_physics::WorldTransform;
use euc_population::{
    AgentId, DensityCurve, LiveMembers, MemberHooks, ParkedCar, ParkedCars, PopulationMember,
    PopulationProfile, PopulationStats, PopulationTiers, RoadUser, RoadUsers, ShownCar, SpotKey,
    TierSource, TrafficDensity, TrafficVehicles, TripEnd, ViewCone, VirtualAgentStore,
};
use euc_vehicles::{
    damage_vehicle, has_path_body, spawn_standing_vehicle, vehicle_pose, DamageComponentId,
    Fidelity, KinematicPath, Vehicle, VehicleModels,
};
use roads::*;
use stops::*;
use town::*;

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

/// A profile with this share of the spots taken all day, traffic, and how often a parked car leaves.
fn city(parked: f32, per_km: f32, leave_per_h: f32) -> PopulationProfile {
    PopulationProfile {
        parked: DensityCurve::flat(parked),
        parked_leave_per_h: leave_per_h,
        ..profile("town", per_km, MIX)
    }
}

/// One that drove off.
#[derive(Clone, Copy, Debug)]
struct Went {
    entity: Entity,
    car: ParkedCar,
    member: PopulationMember,
    was_parked: bool,
}

/// Who drove off, and who crashed.
#[derive(Clone, Default)]
struct Told {
    went: Arc<Mutex<Vec<Went>>>,
    crashed: Arc<Mutex<Vec<AgentId>>>,
}

impl MemberHooks for Told {
    fn drives_off(
        &self,
        world: &mut World,
        entity: Entity,
        car: &ParkedCar,
        member: &PopulationMember,
        was_parked: bool,
    ) {
        // It is what it will be.
        assert_eq!(world.get::<PopulationMember>(entity), Some(member));
        assert!(world.get::<ParkedCar>(entity).is_none());
        assert!(world.get::<KinematicPath>(entity).is_some());
        let live = world.resource::<LiveMembers>().unwrap();
        assert_eq!(live.entity(member.id), Some(entity));
        self.went.lock().unwrap().push(Went {
            entity,
            car: *car,
            member: *member,
            was_parked,
        });
    }

    fn crashed(&self, _: &mut World, _: Entity, member: &PopulationMember) {
        self.crashed.lock().unwrap().push(member.id);
    }
}

impl Told {
    fn all(&self) -> Vec<Went> {
        self.went.lock().unwrap().clone()
    }

    fn has(&self, spot: SpotKey) -> bool {
        self.all().iter().any(|went| went.car.spot == spot)
    }
}

/// A street of 480 m along x with parking lanes, one lane or one each way. Its cells meet at 160 and
/// 320.
fn street(lanes: Lanes) -> Roads {
    let mut r = Roads::default();
    r.parking = true;
    r.street(End::Open(0.0, 0.0), End::Open(480.0, 0.0), lanes);
    r
}

/// The parked cars of a street with nobody else in it, that stand and have settled; `per_h` times an
/// hour each wishes to leave. Nobody comes any more.
fn quiet(roads: Roads, source: TierSource, parked: f32, per_h: f32) -> (Town, Told) {
    let told = Told::default();
    let mut town = Town::new(roads.graph(), anywhere(), told.clone());
    ground(&mut town.world, 1_500.0);
    town.dense(city(parked, 0.0, 0.0), Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
    // They come while nobody looks.
    town.sources(vec![TierSource {
        view: None,
        ..source
    }]);
    for _ in 0..6 * SECOND {
        town.tick();
    }
    town.sources(vec![source]);
    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
    tiers.rules.min_spawn_m = 1.0e6;
    town.dense(city(parked, 30.0, per_h), Vec::new(), 1);
    (town, told)
}

/// A camera at `(x, z)` that looks along `way`.
fn camera(x: f64, z: f64, way: Vec3) -> TierSource {
    TierSource {
        pos: at(x, z).offset(Vec3::Y * 1.7),
        view: Some(ViewCone::from_fov(way, 1.4, 350.0)),
        velocity_mps: Vec3::ZERO,
    }
}

fn parked(town: &Town) -> &ParkedCars {
    town.world.resource::<ParkedCars>().unwrap()
}

fn list(town: &Town) -> Vec<ShownCar> {
    parked(town).shown().to_vec()
}

fn is_parked(town: &Town, spot: SpotKey) -> bool {
    parked(town).shown().iter().any(|s| s.car.spot == spot)
}

/// The box of a car of the list, where the list has it.
fn slab_of(world: &World, shown: &ShownCar) -> Slab {
    let models = world.resource::<VehicleModels>().unwrap();
    let desc = models.get(shown.vehicle).unwrap().desc();
    let [width, _, length] = desc.chassis.half_extents_m;
    let ahead = shown.rotation.rotate(-Vec3::Z);
    let flat = f64::from(ahead.x).hypot(f64::from(ahead.z));
    Slab {
        middle: (shown.pos.0.x, shown.pos.0.z),
        ahead: (f64::from(ahead.x) / flat, f64::from(ahead.z) / flat),
        half: (f64::from(width), f64::from(length)),
    }
}

/// Whole ticks until a car has left for which this holds.
fn until_one_goes(
    town: &mut Town,
    told: &Told,
    most: u64,
    is: impl Fn(&Went) -> bool,
) -> (u64, Went) {
    let from = told.all().len();
    for tick in 1..=most {
        town.tick();
        if let Some(went) = told.all()[from..].iter().find(|went| is(went)) {
            return (tick, *went);
        }
    }
    panic!("nobody left in {most} ticks");
}

fn turned_deg(a: Quat, b: Quat) -> f32 {
    2.0 * a.dot(b).abs().min(1.0).acos().to_degrees()
}

#[test]
fn a_parked_car_drives_off() {
    let (mut went_there, mut most_slide, mut most_off) = (0, 0.0f64, 0.0f32);
    let mut most_apart = 0.0f64;
    for lanes in [ONE_WAY, TWO_WAY] {
        let watches = camera(240.0, 10.0, -Vec3::Z);
        let (mut town, told) = quiet(street(lanes), watches, 0.5, 12.0);
        for _ in 0..6 {
            let mut before: BTreeMap<u64, WorldTransform> = BTreeMap::new();
            let mut went = None;
            for _ in 0..15 * MINUTE {
                before.clear();
                for shown in parked(&town).shown() {
                    if let Some(entity) = shown.entity {
                        let place = *town.world.get::<WorldTransform>(entity).unwrap();
                        before.insert(entity.to_bits(), place);
                    }
                }
                let had = told.all().len();
                town.tick();
                if let Some(new) = told.all().get(had).filter(|went| went.was_parked) {
                    went = Some(*new);
                    break;
                }
            }
            // The street keeps three of four, so in the end nobody leaves.
            let Some(went) = went else { break };
            let Went {
                entity,
                car,
                member,
                ..
            } = went;
            went_there += 1;
            // The same car, a member now, and no parked one any more.
            let was = before[&entity.to_bits()];
            assert_eq!(member.appearance_seed, car.appearance_seed);
            assert_eq!(member.archetype, car.archetype);
            let vehicle = town.world.get::<Vehicle>(entity).unwrap();
            assert_eq!(vehicle.model, vehicles()[&car.archetype]);
            assert!(!is_parked(&town, car.spot) && has_path_body(&town.world, entity));
            assert!(town.flow().ids().any(|id| id == member.id));
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            assert_eq!(store.get(member.id).unwrap().seed, car.appearance_seed);
            // Nothing jumps, and nothing slides aside.
            let place = |town: &Town| *town.world.get::<WorldTransform>(entity).unwrap();
            let mut last = place(&town);
            // The flow has it where it stands, also beside the middle of its lane.
            let front = town.flow().pose(&town.lanes, member.id).unwrap().pos;
            let nose = town.slab(entity).nose();
            let apart = (front.0.x - nose.0).hypot(front.0.z - nose.1);
            most_apart = most_apart.max(apart);
            most_off = most_off.max(last.position.relative_to(was.position).length());
            for tick in 0..60 {
                town.tick();
                assert!(town.flow().stats().pulling > 0);
                let now = place(&town);
                let step = now.position.relative_to(last.position);
                let ahead = last.rotation.rotate(-Vec3::Z);
                let along = step.dot(ahead);
                let aside = f64::from((step - ahead * along).length());
                let slides = aside - 0.12 * f64::from(along.max(0.0));
                assert!(slides < 0.002, "tick {tick}: {aside} m aside, {along} m on");
                most_slide = most_slide.max(slides);
                last = now;
            }
            let first = told.all().len();
            for _ in 0..12 * SECOND {
                town.tick();
            }
            // It is in the car lane, or gone where that ends, and nobody was told twice.
            if let Some(pose) = town.flow().pose(&town.lanes, member.id) {
                let lane = if lanes.len() == 1 { 0.0 } else { 1.75 };
                assert!((pose.pos.0.z.abs() - lane).abs() < 0.01, "{pose:?}");
            }
            let twice = told
                .all()
                .iter()
                .filter(|w| w.member.id == member.id)
                .count();
            assert_eq!(twice, 1);
            assert!(told.all().len() >= first);
        }
        assert!(told.crashed.lock().unwrap().is_empty());
        let drove_off = parked(&town).stats().drove_off;
        assert_eq!(drove_off as usize, told.all().len());
    }
    println!(
        "{went_there} left: {most_off} m off in the tick, slides {:.3} mm a tick at most, the flow has it {:.1} mm off",
        1_000.0 * most_slide,
        1_000.0 * most_apart
    );
    assert!(went_there >= 5);
    assert!(most_apart < 0.02, "{most_apart} m");
    assert!(most_off < 0.001, "{most_off} m");
    // A car 10 cm beside its path would slide by 0.6 mm a tick.
    assert!(most_slide < 0.000_3, "{most_slide} m");
}

#[test]
fn a_far_one_too() {
    for seen in [false, true] {
        // 120 m off the middle of the street, which nobody has a body from.
        let mut source = camera(240.0, 120.0, -Vec3::Z);
        if !seen {
            source.view = None;
        }
        let (mut town, told) = quiet(street(TWO_WAY), source, 0.5, 12.0);
        let mut left = 0;
        while left < 5 {
            let before = list(&town);
            let entities = town.world.entities().count();
            let had = told.all().len();
            town.tick();
            let all = told.all();
            let Some(went) = all.get(had) else {
                assert!(town.tick < 60 * MINUTE, "only {left} left");
                continue;
            };
            left += 1;
            assert!(!went.was_parked);
            let shown = before.iter().find(|s| s.car == went.car).unwrap();
            assert!(shown.entity.is_none() && !is_parked(&town, went.car.spot));
            let (pos, rotation) = vehicle_pose(&town.world, went.entity).unwrap();
            let off_m = pos.relative_to(shown.pos).length();
            let turned = turned_deg(rotation, shown.rotation);
            assert!(off_m < 0.05 && turned < 1.0, "{off_m} m, {turned} degrees");
            assert!(town.world.entities().count() <= entities + 1);
            assert!(!has_path_body(&town.world, went.entity));
            assert_eq!(town.world.resource::<PopulationStats>().unwrap().made, 1);
        }
    }
}

/// The parked car with a body that leaves first in this street, and when.
fn first_to_go(parked: f32) -> (u64, ShownCar) {
    let (mut town, told) = quiet(street(TWO_WAY), everywhere(240.0, 10.0)[0], parked, 12.0);
    let before = list(&town);
    let (tick, went) = until_one_goes(&mut town, &told, 20 * MINUTE, |went| went.was_parked);
    let shown = before.iter().find(|s| s.car == went.car).unwrap();
    (tick, *shown)
}

#[test]
fn who_does_not_leave() {
    type Why = fn(&mut Town, &ShownCar);
    /// Somebody on foot, this far along and beside the middle of the car.
    fn stands(town: &mut Town, car: &ShownCar, ahead_m: f32, aside_m: f32, up_m: f32) {
        let off = Vec3::new(aside_m, up_m, -ahead_m);
        let ground = WorldPos(euc_math::DVec3::new(car.pos.0.x, 0.0, car.pos.0.z));
        let pos = ground.offset(car.rotation.rotate(off));
        let person = RoadUser::person(pos, Vec3::ZERO);
        town.world.insert_resource(RoadUsers(vec![person]));
    }
    let gone: Why = |town, _| {
        town.world.insert_resource(RoadUsers::default());
    };
    let whys: [(&str, Why, bool); 10] = [
        (
            "a person at its door",
            |t, c| stands(t, c, 0.0, -2.0, 0.0),
            true,
        ),
        ("one on its roof", |t, c| stands(t, c, 0.0, 0.0, 1.5), true),
        ("one before it", |t, c| stands(t, c, 3.6, 0.0, 0.0), true),
        (
            "somebody parks before it",
            |town, car| {
                let ahead = car.rotation.rotate(-Vec3::Z);
                let pos = car.pos.offset(ahead * 5.6);
                let pos = at(pos.0.x, pos.0.z);
                let yaw = (-ahead.x).atan2(-ahead.z);
                spawn_standing_vehicle(&mut town.world, HATCHBACK, pos, yaw, Fidelity::Reduced)
                    .unwrap();
            },
            false,
        ),
        (
            "nudged",
            |town, car| {
                let place = town.world.get_mut::<WorldTransform>(car.entity.unwrap());
                let place = place.unwrap();
                place.position = place.position.offset(Vec3::X * 0.1);
            },
            false,
        ),
        (
            "damaged",
            |town, car| {
                let part = DamageComponentId(0);
                damage_vehicle(&mut town.world, car.entity.unwrap(), part, 5.0, None).unwrap();
            },
            false,
        ),
        (
            "the player's",
            |town, car| {
                town.world.remove::<ParkedCar>(car.entity.unwrap()).unwrap();
            },
            false,
        ),
        (
            "its model does not drive",
            |town, car| {
                let others = models()
                    .into_iter()
                    .filter(|(a, _)| *a != car.car.archetype);
                let traffic = TrafficVehicles::new(HZ, others.collect()).unwrap();
                town.world.insert_resource(traffic);
            },
            false,
        ),
        (
            "no cars wanted",
            |town, _| town.dense(city(0.3, 0.0, 12.0), Vec::new(), 1),
            false,
        ),
        (
            "no density",
            |town, _| {
                town.world.remove_resource::<TrafficDensity>();
            },
            false,
        ),
    ];
    let (goes_at, first) = first_to_go(0.3);
    println!("{:?} leaves after {goes_at} ticks", first.car.spot);
    let five = 5 * MINUTE;
    assert!(goes_at < five);
    std::thread::scope(|scope| {
        for (name, why, goes_later) in whys {
            let first = &first;
            scope.spawn(move || {
                let source = everywhere(240.0, 10.0)[0];
                let (mut town, told) = quiet(street(TWO_WAY), source, 0.3, 12.0);
                let car = list(&town)
                    .into_iter()
                    .find(|s| s.car == first.car)
                    .unwrap();
                why(&mut town, &car);
                for _ in 0..five {
                    town.tick();
                }
                assert!(!told.has(car.car.spot), "{name}");
                let others = told.all().len();
                if name.starts_with("no ") {
                    assert_eq!(others, 0, "{name}");
                } else if name != "its model does not drive" {
                    assert!(others > 0, "{name}: nobody left at all");
                }
                if goes_later {
                    gone(&mut town, &car);
                    // The others that left have made way for new ones, or the street keeps it.
                    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
                    tiers.rules.min_spawn_m = 0.0;
                    let is = |went: &Went| went.car.spot == car.car.spot;
                    until_one_goes(&mut town, &told, 60 * MINUTE, is);
                }
            });
        }
        // Somebody gets in in the very tick in which it would leave.
        scope.spawn(|| {
            let source = everywhere(240.0, 10.0)[0];
            let (mut town, told) = quiet(street(TWO_WAY), source, 0.3, 12.0);
            for _ in 1..goes_at {
                town.tick();
            }
            let car = list(&town)
                .into_iter()
                .find(|s| s.car == first.car)
                .unwrap();
            let entity = car.entity.unwrap();
            town.world.get_mut::<Vehicle>(entity).unwrap().fidelity = Fidelity::Full;
            town.tick();
            assert!(!told.has(car.car.spot) && !is_parked(&town, car.car.spot));
            assert!(town.world.get::<KinematicPath>(entity).is_none());
        });
    });
}

/// A car that has just left, near the source, and its town.
fn one_that_left() -> (Town, Told, Went) {
    let source = everywhere(240.0, 10.0)[0];
    let (mut town, told) = quiet(street(TWO_WAY), source, 0.3, 12.0);
    let (_, went) = until_one_goes(&mut town, &told, 20 * MINUTE, |went| went.was_parked);
    // Nobody else leaves, but whoever may comes back to the kerb.
    let tables = city(0.3, 30.0, 0.0);
    town.dense(tables, Vec::new(), 1);
    (town, told, went)
}

#[test]
fn somebody_gets_in_its_way() {
    // Half way out somebody steps before it.
    let (mut town, _, went) = one_that_left();
    let from = town.slab(went.entity);
    let moved = |town: &Town| {
        let now = town.slab(went.entity).middle;
        (now.0 - from.middle.0).hypot(now.1 - from.middle.1)
    };
    while moved(&town) < 4.0 {
        town.tick();
    }
    let (x, z) = town.slab(went.entity).along(from.half.1 + 3.0);
    let person = RoadUser::person(at(x, z), Vec3::ZERO);
    let body = Slab {
        middle: (x, z),
        ahead: (1.0, 0.0),
        half: (0.3, 0.3),
    };
    town.world.insert_resource(RoadUsers(vec![person]));
    for _ in 0..10 * SECOND {
        town.tick();
        assert_eq!(town.slab(went.entity).overlap(&body), 0.0);
    }
    let stood_at = moved(&town);
    town.tick();
    assert!((moved(&town) - stood_at).abs() < 1.0e-3 && town.flow().stats().pulling == 1);
    town.world.insert_resource(RoadUsers::default());
    for _ in 0..8 * SECOND {
        town.tick();
    }
    assert!(town.flow().stats().pulling == 0);

    // In the tick after it left it is the player's, or it is shot.
    type Takes = fn(&mut World, Entity);
    let ways: [(&str, Takes); 2] = [
        ("taken", |world, entity| {
            world.get_mut::<Vehicle>(entity).unwrap().fidelity = Fidelity::Full;
        }),
        ("shot", |world, entity| {
            let model = world.get::<Vehicle>(entity).unwrap().model;
            let models = world.resource::<VehicleModels>().unwrap();
            let parts = &models.get(model).unwrap().desc().damage.components;
            let tyre = parts
                .iter()
                .position(|c| c.name.starts_with("tyre"))
                .unwrap();
            let tyre = DamageComponentId(tyre as u8);
            damage_vehicle(world, entity, tyre, 1.0e4, None).unwrap();
        }),
    ];
    for (way, takes) in ways {
        let (mut town, told, went) = one_that_left();
        takes(&mut town.world, went.entity);
        for _ in 0..3 * MINUTE {
            town.tick();
            assert!(!is_parked(&town, went.car.spot), "{way}");
        }
        let crashed = told.crashed.lock().unwrap().clone();
        let is_wreck = way == "shot";
        assert_eq!(
            crashed,
            vec![went.member.id; usize::from(is_wreck)],
            "{way}"
        );
        assert!(!town.flow().ids().any(|id| id == went.member.id), "{way}");
        assert_eq!(
            told.all().len(),
            told.all().iter().filter(|w| w.car == went.car).count()
        );
        assert!(is_wreck || town.world.is_alive(went.entity));
        assert!(town.world.get::<KinematicPath>(went.entity).is_none());
    }
}

#[test]
fn another_car_comes() {
    let source = everywhere(240.0, 10.0)[0];
    let (mut town, told) = quiet(street(TWO_WAY), source, 0.5, 12.0);
    let before = list(&town);
    let (_, went) = until_one_goes(&mut town, &told, 20 * MINUTE, |_| true);
    let was = before.iter().find(|s| s.car == went.car).unwrap();
    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
    tiers.rules.min_spawn_m = 0.0;
    town.dense(city(0.5, 0.0, 0.0), Vec::new(), 1);
    let now = |town: &Town| {
        let mut all = list(town).into_iter();
        all.find(|s| s.car.spot == went.car.spot)
    };
    // Two minutes with nobody there, and then another one.
    for tick in 1..120 * SECOND {
        town.populate();
        assert!(now(&town).is_none(), "tick {tick}");
    }
    for _ in 0..SECOND {
        town.populate();
    }
    let other = now(&town).expect("no other car came");
    assert_ne!(other.car.appearance_seed, was.car.appearance_seed);
    assert!(other.vehicle != was.vehicle || other.pos != was.pos);
    // The same one as long as it is near, and the first again for one who went away.
    town.sources(everywhere(2_000.0, 10.0));
    for _ in 0..2 * SECOND {
        town.populate();
    }
    assert!(list(&town).is_empty());
    town.sources(everywhere(240.0, 10.0));
    for _ in 0..2 * SECOND {
        town.populate();
    }
    let back = now(&town).unwrap();
    assert_eq!((back.car, back.pos), (was.car, was.pos));
}

/// Marks a car by its seed when it is parked, and again when it comes alive.
struct Painted(u64, u32);

impl Component for Painted {}

struct Paints(Arc<Mutex<[u32; 2]>>);

impl MemberHooks for Paints {
    fn parked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        world
            .insert(entity, Painted(car.appearance_seed, 0))
            .unwrap();
    }

    fn unparked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {
        assert_eq!(world.get::<Painted>(entity).unwrap().0, car.appearance_seed);
        world.remove::<Painted>(entity).unwrap();
        self.0.lock().unwrap()[0] += 1;
    }

    fn spawned(&self, world: &mut World, entity: Entity, member: &PopulationMember, _: WorldPos) {
        assert!(world.get::<Painted>(entity).is_none());
        let paint = Painted(member.appearance_seed, 1);
        world.insert(entity, paint).unwrap();
        self.0.lock().unwrap()[1] += 1;
    }
}

#[test]
fn a_game_that_paints_needs_nothing_new() {
    let count = Arc::new(Mutex::new([0; 2]));
    let hooks = Paints(Arc::clone(&count));
    let mut town = Town::new(street(TWO_WAY).graph(), anywhere(), hooks);
    ground(&mut town.world, 1_500.0);
    town.dense(city(0.5, 0.0, 0.0), Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
    town.sources(everywhere(240.0, 10.0));
    for _ in 0..6 * SECOND {
        town.tick();
    }
    assert_eq!(*count.lock().unwrap(), [0, 0]);
    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
    tiers.rules.min_spawn_m = 1.0e6;
    town.dense(city(0.5, 30.0, 12.0), Vec::new(), 1);
    while parked(&town).stats().drove_off < 4 {
        town.tick();
        assert!(town.tick < 30 * MINUTE);
    }
    let [unparked, spawned] = *count.lock().unwrap();
    // Those further off than 80 m had no entity.
    assert!(
        spawned == 4 && (1..=4).contains(&unparked),
        "{unparked} {spawned}"
    );
    for (_, entity) in town.live() {
        assert_eq!(town.world.get::<Painted>(entity).unwrap().1, 1);
    }
}

#[test]
fn a_profile_says_how_often() {
    let text = city(0.5, 30.0, 4.0).to_ron().unwrap();
    assert_eq!(
        PopulationProfile::from_ron(&text)
            .unwrap()
            .parked_leave_per_h,
        4.0
    );
    // One from before says nothing.
    let line = text.lines().find(|l| l.contains("parked_leave_per_h"));
    let old = text.replace(line.unwrap(), "");
    let old = PopulationProfile::from_ron(&old).unwrap();
    assert_eq!(old, city(0.5, 30.0, 0.0));
    for bad in [-1.0, 12.1, f32::NAN, f32::INFINITY] {
        assert!(city(0.5, 30.0, bad).validate().is_err(), "{bad}");
    }
    assert!(city(0.5, 30.0, 12.0).validate().is_ok());
}

/// The hooks of a town of stops that tells who drove off.
struct Both(StopsAgain, Told);

impl MemberHooks for Both {
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) {
        self.0.arrived(world, entity, member, end);
    }

    fn drives_off(
        &self,
        world: &mut World,
        entity: Entity,
        car: &ParkedCar,
        member: &PopulationMember,
        was_parked: bool,
    ) {
        self.1.drives_off(world, entity, car, member, was_parked);
    }

    fn crashed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        self.1.crashed(world, entity, member);
    }
}

/// Of the town's own cars, those that have stood their time go to their next stop. The others wander.
fn send_own(town: &mut Town, stops: &StopsAgain, count: u64) {
    let traffic = town.world.resource::<TrafficVehicles>().unwrap();
    let idle: Vec<AgentId> = (traffic.flow().ids())
        .filter(|id| id.0 < count && traffic.trip(*id).is_none())
        .collect();
    for id in idle {
        stops.next(&mut town.world, id);
    }
}

#[test]
fn a_spot_has_one_holder() {
    let left = AtomicU32::new(0);
    // Unoptimised one town is enough.
    let seeds = &[7, 8, 9][..if cfg!(debug_assertions) { 1 } else { 3 }];
    side_by_side(seeds, |seed| {
        left.fetch_add(one_holder(seed), Ordering::Relaxed);
    });
    let left = left.into_inner();
    println!("{left} left in all");
    assert!(left >= if cfg!(debug_assertions) { 6 } else { 60 });
}

/// A town with this seed, in every tick. How many drove off.
fn one_holder(seed: u64) -> u32 {
    const COUNT: u64 = 150;
    let minutes = if cfg!(debug_assertions) { 2 } else { 10 };
    let stops = StopsAgain {
        seed,
        stops_s: (5.0, 40.0),
        least_m: 20.0,
        ..StopsAgain::default()
    };
    let told = Told::default();
    let hooks = Both(stops.clone(), told.clone());
    let mut town = town_of_stops_told(&stops, hooks, COUNT, Some(0.6), 0);
    // One who stands at a corner and looks down a street.
    let source = camera(100.0, 92.0, Vec3::X);
    town.sources(vec![source]);
    let tables = city(0.6, 45.0, 12.0);
    town.dense(tables, Vec::new(), 1);
    town.world
        .resource_mut::<TrafficDensity>()
        .unwrap()
        .max_cars = 200;
    let others = |town: &Town| town.world.entities().count() - town.live().len();
    let has_body = |s: &ShownCar| s.entity.is_some();
    let nobody = others(&town) - list(&town).iter().filter(|s| has_body(s)).count();
    let mut left: BTreeMap<SpotKey, u64> = BTreeMap::new();
    let mut had: BTreeSet<SpotKey> = list(&town).iter().map(|s| s.car.spot).collect();
    let (mut told_of, mut back, mut most) = (0, 0, 0);
    for tick in 0..minutes * MINUTE {
        town.tick();
        if tick % 10 == 0 {
            send_own(&mut town, &stops, COUNT);
        }
        let all = told.all();
        for went in &all[told_of..] {
            assert!(!is_parked(&town, went.car.spot), "tick {tick}: {went:?}");
            left.insert(went.car.spot, tick);
        }
        let nobody_left = told_of == all.len();
        told_of = all.len();
        let shown = list(&town);
        let has: BTreeSet<SpotKey> = shown.iter().map(|s| s.car.spot).collect();
        for new in shown.iter().filter(|s| !had.contains(&s.car.spot)) {
            let Some(at) = left.remove(&new.car.spot) else {
                continue;
            };
            back += 1;
            assert!(tick - at >= 120 * SECOND, "tick {tick}: {new:?}");
            let sees = source.view.unwrap().sees(source.pos, new.pos);
            assert!(!sees, "tick {tick}: {new:?}");
        }
        had = has;
        // As many entities as cars, and no box of the list in another, also in the very tick.
        if tick % 6 > 0 && nobody_left {
            continue;
        }
        let mut boxes: Vec<Slab> = shown.iter().map(|s| slab_of(&town.world, s)).collect();
        let live = town.live();
        let bodies = shown.iter().filter(|s| has_body(s)).count();
        assert_eq!(others(&town), nobody + bodies);
        most = most.max(live.len());
        boxes.extend(live.iter().map(|(_, entity)| town.slab(*entity)));
        let mut by_cell: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        for (i, slab) in boxes.iter().enumerate() {
            let cell = |m: f64| (m / 8.0).floor() as i64;
            by_cell
                .entry((cell(slab.middle.0), cell(slab.middle.1)))
                .or_default()
                .push(i);
        }
        for ((x, z), here) in &by_cell {
            for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
                let Some(near) = by_cell.get(&(x + dx, z + dz)) else {
                    continue;
                };
                for (i, k) in here.iter().flat_map(|i| near.iter().map(move |k| (*i, *k))) {
                    // Two that the flow drives are its own tests' matter.
                    if i < k && i < shown.len() {
                        let over = boxes[i].overlap(&boxes[k]);
                        assert_eq!(over, 0.0, "tick {tick}: {:?} {:?}", boxes[i], boxes[k]);
                    }
                }
            }
        }
    }
    let [kerb, ..] = *stops.ended.lock().unwrap();
    let target = town.density().stats().target;
    println!(
        "{told_of} left, {back} spots taken again, {kerb} stops, {most} cars, target {target}"
    );
    assert!(kerb > 2 * minutes as u32);
    assert!(cfg!(debug_assertions) || back > 0);
    assert!(told.crashed.lock().unwrap().is_empty());
    told_of as u32
}

/// How many cars stand on each piece of a street: its side, and which of the cells of 160 m.
fn on_pieces(town: &Town) -> BTreeMap<(LaneKey, i64), usize> {
    let mut pieces = BTreeMap::new();
    for shown in parked(town).shown() {
        let cell = (shown.pos.0.x / f64::from(CELL_M)).floor() as i64;
        *pieces.entry((shown.car.spot.lane, cell)).or_default() += 1;
    }
    pieces
}

#[test]
fn the_share_holds() {
    let minutes = if cfg!(debug_assertions) { 10 } else { 60 };
    side_by_side(
        &[(0.3, false), (0.6, false), (0.3, true), (0.6, true)],
        |(share, seen)| {
            // Further off than anybody has a body from, and nobody looks; or somebody sees all of it.
            let away = |z: f64| TierSource {
                view: None,
                ..camera(240.0, z, Vec3::X)
            };
            let mut town = Town::new(street(TWO_WAY).graph(), anywhere(), Told::default());
            ground(&mut town.world, 1_500.0);
            town.dense(city(share, 0.0, 0.0), Vec::new(), 1);
            town.world.insert_resource(ParkedCars::new(5, vehicles()));
            town.sources(vec![away(120.0)]);
            for _ in 0..6 * SECOND {
                town.populate();
            }
            let (all, pieces) = (list(&town).len(), on_pieces(&town));
            if seen {
                let view = ViewCone::from_fov(-Vec3::Z, 2.8, 600.0);
                town.sources(vec![TierSource {
                    view: Some(view),
                    ..away(120.0)
                }]);
                let (eye, all) = (at(240.0, 120.0), list(&town));
                assert!(all.iter().all(|s| view.sees(eye, s.pos)));
            }
            town.dense(city(share, 30.0, 4.0), Vec::new(), 1);
            let mut least = all;
            for tick in 1..=minutes * MINUTE {
                town.populate();
                if tick % MINUTE > 0 {
                    continue;
                }
                let now = list(&town).len();
                least = least.min(now);
                if !seen {
                    assert!(now as f32 >= 0.85 * all as f32, "{now} of {all}");
                    continue;
                }
                let now = on_pieces(&town);
                for (piece, had) in &pieces {
                    let has = now.get(piece).copied().unwrap_or(0);
                    assert!(has >= had * 3 / 4, "{has} of {had} at {piece:?}");
                }
            }
            let left = parked(&town).stats().drove_off;
            println!("share {share}, seen {seen}: {left} left in {minutes} min, {least} of {all} at least");
            assert!(left > 3, "{left}");
        },
    );
}

/// A town that is all in reach, so no car ever leaves it: 47 cars are wanted in it.
fn closed_town(rate: f32) -> Town {
    let lanes = parked_grid(4, 4, 100.0).graph();
    let mut town = Town::new(lanes, anywhere(), Told::default());
    ground(&mut town.world, 1_500.0);
    town.dense(city(0.5, 12.0, rate), Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
    town.sources(everywhere(150.0, 150.0));
    town
}

/// How many cars there may be: 1.1 times what the hour wants.
fn most_cars(town: &Town) -> u32 {
    (1.1 * town.density().stats().target).ceil() as u32
}

#[test]
fn the_traffic_keeps_its_count() {
    let minutes = if cfg!(debug_assertions) { 10 } else { 60 };
    side_by_side(&[0.0, 4.0, 12.0], |rate| {
        let mut town = closed_town(rate);
        let (mut most, mut error, mut looks) = (0, 0.0f32, 0u32);
        for tick in 0..minutes * MINUTE {
            town.populate();
            let live = town.flow().stats().cars;
            // It learns its target in the first half second.
            if tick < MINUTE {
                continue;
            }
            let may = most_cars(&town);
            assert!(live <= may, "tick {tick}: {live} cars, {may} may be");
            most = most.max(live);
            if tick % SECOND == 0 {
                error += town.density().stats().density_error.unwrap_or(0.0);
                looks += 1;
            }
        }
        let left = parked(&town).stats().drove_off;
        println!(
            "rate {rate}: {left} left, {most} cars at most, target {:.1}, density error {:.3}",
            town.density().stats().target,
            error / looks as f32
        );
        assert_eq!(left > 0, rate > 0.0);
    });
}

#[test]
fn a_closed_town_goes_on() {
    let minutes = if cfg!(debug_assertions) { 20 } else { 60 };
    let mut town = closed_town(4.0);
    // Somebody looks down a street, over a junction.
    let source = camera(100.0, 92.0, Vec3::X);
    for _ in 0..10 * SECOND {
        town.populate();
    }
    town.sources(vec![source]);
    let live = |town: &Town| -> BTreeMap<AgentId, WorldPos> {
        let flow = town.flow();
        let place = |id| Some((id, flow.pose(&town.lanes, id)?.pos));
        flow.ids().filter_map(place).collect()
    };
    let (mut had, mut went, mut by_quarter) = (live(&town), 0, Vec::new());
    for tick in 1..=minutes * MINUTE {
        town.populate();
        let now = live(&town);
        for (id, pos) in had.iter().filter(|(id, _)| !now.contains_key(id)) {
            went += 1;
            let sees = source.view.unwrap().sees(source.pos, *pos);
            assert!(!sees, "tick {tick}: {id:?} went in view at {pos:?}");
        }
        assert!(now.len() as u32 <= most_cars(&town), "tick {tick}");
        had = now;
        if tick % (minutes * MINUTE / 4) == 0 {
            by_quarter.push(parked(&town).stats().drove_off);
        }
    }
    println!("drove off by the end of each quarter: {by_quarter:?}; {went} went unseen");
    assert!(by_quarter[3] >= if cfg!(debug_assertions) { 13 } else { 40 });
    assert!(by_quarter[3] - by_quarter[2] >= 5);
}

/// The town of stops with this rate, or without a density at all: its flow, records and list in every
/// tick, and how many drove off.
fn each_tick(rate: Option<f32>, workers: usize) -> (Vec<(u64, u64, u64)>, Vec<ShownCar>, u32) {
    const COUNT: u64 = 100;
    let stops = StopsAgain {
        seed: 5,
        stops_s: (5.0, 40.0),
        least_m: 20.0,
        ..StopsAgain::default()
    };
    let mut town = town_of_stops(&stops, COUNT, Some(0.4), workers);
    match rate {
        Some(rate) if rate > 0.0 => town.dense(city(0.4, 30.0, rate), Vec::new(), 1),
        Some(_) => {}
        None => {
            town.world.remove_resource::<TrafficDensity>();
        }
    }
    let mut all = Vec::new();
    for tick in 0..5 * MINUTE {
        town.populate();
        if tick % 10 == 0 {
            send_own(&mut town, &stops, COUNT);
        }
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        let revision = parked(&town).revision();
        all.push((town.flow().state_hash(), store.state_hash(), revision));
    }
    (all, list(&town), parked(&town).stats().drove_off)
}

#[test]
fn none_leaves_unasked() {
    let (with, without) = (each_tick(Some(0.0), 0), each_tick(None, 0));
    assert_eq!(
        with.0.iter().zip(&without.0).position(|(a, b)| a != b),
        None
    );
    assert!(with.1 == without.1);
    assert_eq!((with.2, without.2), (0, 0));
}

#[test]
fn the_same_with_workers_when_they_leave() {
    let (one, other) = (each_tick(Some(12.0), 0), each_tick(Some(12.0), 3));
    assert_eq!(one.0.iter().zip(&other.0).position(|(a, b)| a != b), None);
    assert!(one.1 == other.1);
    println!("{} left", one.2);
    assert!(one.2 == other.2 && one.2 > 10, "{}", one.2);
}
