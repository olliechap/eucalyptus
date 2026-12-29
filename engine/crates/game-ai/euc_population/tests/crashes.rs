//! Somebody drives into a car of the traffic (POP-29): it is thrown as its weight says, brakes and
//! stands, the others mind it, and it is gone when nobody looks.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Entity, Resource, SystemDesc, World};
use euc_math::{Quat, Rng, StreamId, Vec3, WorldPos};
use euc_nav_build::LaneTravel;
use euc_physics::{Velocity, WorldTransform};
use euc_population::{
    AgentId, MemberHooks, PopulationMember, RoadUser, RoadUsers, TierRules, TierSource,
    TrafficVehicles, ViewCone, VirtualAgentStore,
};
use euc_vehicles::{
    damage_vehicle, examples, has_path_body, spawn_standing_vehicle, spawn_vehicle,
    DamageComponentId, Fidelity, KinematicPath, Vehicle, VehicleDamage, VehicleEvent, VehicleInput,
    VehicleModel, VehicleModels, VehicleSpawn,
};
use roads::*;
use town::{anywhere, at, everywhere, ground, record, Slab, Town, HATCHBACK, HZ, TRUCK};

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;
const MOTORBIKE: AssetId = AssetId(4);

type Lanes = &'static [(f32, LaneTravel)];

/// Which entities population told of.
#[derive(Clone, Default)]
struct Told(Arc<Mutex<Vec<(AgentId, Entity)>>>);

impl MemberHooks for Told {
    fn crashed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        assert!(world.get::<KinematicPath>(entity).is_none());
        self.0.lock().unwrap().push((member.id, entity));
    }
}

impl Told {
    fn all(&self) -> Vec<(AgentId, Entity)> {
        self.0.lock().unwrap().clone()
    }

    fn ids(&self) -> Vec<u64> {
        self.all().iter().map(|c| c.0 .0).collect()
    }
}

fn velocity(world: &World, entity: Entity) -> Vec3 {
    world.get::<Velocity>(entity).unwrap().linear
}

fn mass_kg(world: &World, entity: Entity) -> f32 {
    let model = world.get::<Vehicle>(entity).unwrap().model;
    let models = world.resource::<VehicleModels>().unwrap();
    models.get(model).unwrap().desc().chassis.mass_kg
}

/// The impulse that the vehicles gave each other, as each of them says, in N s.
#[derive(Default)]
struct Blows(Vec<(Entity, f32)>);

impl Resource for Blows {}

fn note_blows(world: &mut World) {
    let events: Vec<VehicleEvent> = world.read_events();
    let blows = world.resource_mut::<Blows>().unwrap();
    for event in events {
        if let VehicleEvent::Impact {
            vehicle, impulse, ..
        } = event
        {
            blows.0.push((vehicle, impulse));
        }
    }
}

/// How much of its health a vehicle has lost, over all its parts.
fn hurt(world: &World, entity: Entity) -> f32 {
    let damage = world.get::<VehicleDamage>(entity).unwrap();
    damage.shares().iter().map(|share| 1.0 - share).sum()
}

/// A player's vehicle, whose middle is there and that goes at this speed already.
fn player(town: &mut Town, model: AssetId, (x, z): (f64, f64), ahead: Vec3, mps: f32) -> Entity {
    let world = &mut town.world;
    // How high it stands, found where nobody is.
    let far = at(-60.0, -60.0);
    let stands = spawn_standing_vehicle(world, model, far, 0.0, Fidelity::Full).unwrap();
    let up = world.get::<WorldTransform>(stands).unwrap().position.0.y;
    world.despawn(stands).unwrap();
    let spawn = VehicleSpawn {
        rotation: Quat::from_axis_angle(Vec3::Y, (-ahead.x).atan2(-ahead.z)),
        velocity: Velocity {
            linear: ahead * mps,
            ..Velocity::default()
        },
        ..VehicleSpawn::at(model, at(x, z).offset(Vec3::Y * up as f32))
    };
    spawn_vehicle(world, &spawn).unwrap()
}

/// The player steers along a line through `to`, and keeps this speed.
fn drives(world: &mut World, car: Entity, to: WorldPos, along: Vec3, mps: f32) {
    let place = *world.get::<WorldTransform>(car).unwrap();
    let ahead = place.rotation.rotate(-Vec3::Z);
    let aside = along.cross(Vec3::Y);
    let off = place.position.relative_to(to).dot(aside);
    let wanted = along - aside * (0.15 * off).clamp(-0.8, 0.8);
    let turn = wanted.dot(ahead.cross(Vec3::Y)).atan2(wanted.dot(ahead));
    let slower = mps - velocity(world, car).dot(ahead);
    let input = VehicleInput {
        throttle: (slower * 0.5).clamp(0.0, 1.0),
        brake: (-slower * 0.3 - 0.1).clamp(0.0, 1.0),
        steer: (1.5 * turn).clamp(-1.0, 1.0),
        ..VehicleInput::default()
    };
    world.insert(car, input).unwrap();
}

/// A street along x from 0, and who crashed in it.
fn street(long_m: f32, lanes: Lanes, mps: f32) -> (Town, Told) {
    street_with(long_m, lanes, mps, anywhere())
}

fn street_with(long_m: f32, lanes: Lanes, mps: f32, rules: TierRules) -> (Town, Told) {
    let mut roads = Roads::default();
    let ends = (End::Open(0.0, 0.0), End::Open(long_m, 0.0));
    roads.street_of(ends.0, ends.1, lanes, mps);
    let told = Told::default();
    let mut town = Town::new(roads.graph(), rules, told.clone());
    let ground = ground(&mut town.world, 2_000.0);
    town.world.insert_resource(Ground(ground));
    let bike = VehicleModel::new(examples::motorbike().unwrap()).unwrap();
    let models = town.world.resource_mut::<VehicleModels>().unwrap();
    models.insert(MOTORBIKE, bike);
    (town, told)
}

/// What the town stands on.
struct Ground(Entity);

impl Resource for Ground {}

/// Somebody stands in the road there, or nobody.
fn stands(town: &mut Town, x: Option<f64>) {
    let person = |x| RoadUser::person(at(x, 0.0), Vec3::ZERO);
    let users = RoadUsers(x.map(person).into_iter().collect());
    town.world.insert_resource(users);
}

/// A street in which this many cars stand one behind another, the first before x = 200.
fn queue(count: u64, archetype: u32) -> (Town, Told) {
    let (mut town, told) = street(600.0, ONE_WAY, 14.0);
    town.sources(everywhere(200.0, 0.0));
    stands(&mut town, Some(200.0));
    for id in 0..count {
        let x = 190.0 - 15.0 * id as f64;
        town.add(record(id, archetype, at(x, 0.0), 1));
    }
    for _ in 0..40 * SECOND {
        town.tick();
    }
    assert_eq!(traffic(&town).bodies(), count as u32);
    (town, told)
}

fn traffic(town: &Town) -> &TrafficVehicles {
    town.world.resource::<TrafficVehicles>().unwrap()
}

/// The boxes of the cars that are traffic.
fn driving(town: &Town) -> Vec<(AgentId, Slab)> {
    let cars = town.flow().ids().filter_map(|id| {
        let entity = town.entity(id.0)?;
        Some((id, town.slab(entity)))
    });
    cars.collect()
}

/// The deepest that two cars of the traffic are in each other.
fn touch(town: &Town) -> f64 {
    let cars = driving(town);
    let mut deepest = 0.0f64;
    for (i, a) in cars.iter().enumerate() {
        for b in &cars[i + 1..] {
            let far = (a.1.middle.0 - b.1.middle.0).hypot(a.1.middle.1 - b.1.middle.1);
            if far < 15.0 {
                deepest = deepest.max(a.1.overlap(&b.1));
            }
        }
    }
    deepest
}

#[test]
fn two_equal_cars() {
    for from in ["behind", "ahead", "its side"] {
        let (mut town, told) = if from == "ahead" {
            let (mut town, told) = street(600.0, ONE_WAY, 8.0);
            town.sources(everywhere(200.0, 0.0));
            town.add(record(0, 1, at(100.0, 0.0), 1));
            for _ in 0..8 * SECOND {
                town.tick();
            }
            (town, told)
        } else {
            queue(1, 1)
        };
        let car = town.entity(0).unwrap();
        let own = town.slab(car);
        let (place, ahead) = match from {
            "behind" => (own.along(-2.0 * own.half.1 - 3.0), Vec3::X),
            "ahead" => (own.along(2.0 * own.half.1 + 4.0), -Vec3::X),
            _ => ((own.middle.0, -own.half.0 - own.half.1 - 3.0), Vec3::Z),
        };
        let other = player(&mut town, HATCHBACK, place, ahead, 14.0);
        town.world.insert_resource(Blows::default());
        let reads = SystemDesc {
            name: "test.blows",
            reads: &[],
            writes: &[],
        };
        town.world
            .add_system_after("vehicles.damage", reads, note_blows);
        let momentum = |town: &Town| {
            let of = |entity| velocity(&town.world, entity) * mass_kg(&town.world, entity);
            let all = of(car) + of(other);
            // What the ground gives, up and down, is not the blow's.
            Vec3::new(all.x, 0.0, all.z)
        };
        let (mut before, mut met, mut deepest) = (Vec3::ZERO, None, 0.0f64);
        for tick in 0..2 * SECOND {
            let was = velocity(&town.world, other);
            if met.is_none() {
                before = momentum(&town);
            }
            let speed = velocity(&town.world, car);
            town.tick();
            deepest = deepest.max(town.slab(car).overlap(&town.slab(other)));
            if met.is_none() && (velocity(&town.world, other) - was).length() > 1.0 {
                met = Some((tick, speed));
            }
            let Some((_, speed)) = met.filter(|(first, _)| tick == first + 6) else {
                continue;
            };
            let after = momentum(&town);
            let lost = (after - before).length() / before.length();
            let moved = (velocity(&town.world, car) - speed).dot(ahead);
            println!("{from}: momentum {before:?} to {after:?}, thrown at {moved} m/s");
            assert!(lost < 0.15, "{from}: {lost}");
            assert!(moved > 3.0, "{from}: {moved}");
        }
        assert_eq!(told.ids(), [0], "{from}");
        assert_eq!(town.flow().ids().count(), 0);
        let [struck, by] = [car, other].map(|entity| hurt(&town.world, entity));
        println!("{from}: hurt {struck} and {by}, {deepest} m deep");
        assert!(met.is_some() && deepest < 0.2, "{from}: {deepest} m");
        // A car has fewer parts to hurt at its side than at its front, so there it is the blow
        // that both feel alike.
        let within = |a: f32, b: f32, share: f32| a > 0.0 && a < share * b && b < share * a;
        let share = if from == "its side" { 4.0 } else { 2.0 };
        assert!(within(struck, by, share), "{from}");
        let blows = &town.world.resource::<Blows>().unwrap().0;
        let sum = |entity| -> f32 {
            let of = blows.iter().filter(|b| b.0 == entity);
            of.map(|b| b.1).sum()
        };
        println!("{from}: blows {} and {} N s", sum(car), sum(other));
        assert!(within(sum(car), sum(other), 2.0), "{from}");
        assert!(velocity(&town.world, car).length() < 14.0);
    }
}

#[test]
fn a_nudge_is_a_wall() {
    for (model, mps, archetype, leaves) in [
        (HATCHBACK, 1.5, 1, false),
        (MOTORBIKE, 5.0, 3, false),
        (HATCHBACK, 2.5, 1, true),
    ] {
        let (mut town, told) = queue(1, archetype);
        let car = town.entity(0).unwrap();
        let own = town.slab(car);
        let other = player(&mut town, model, own.along(-own.half.1 - 2.6), Vec3::X, mps);
        let mut nearest = f64::INFINITY;
        for _ in 0..3 * SECOND {
            drives(&mut town.world, other, at(0.0, 0.0), Vec3::X, mps);
            town.tick();
            let tail = own.along(-own.half.1).0;
            nearest = nearest.min(tail - town.slab(other).nose().0);
        }
        println!(
            "{model:?} at {mps} m/s: {:?}, nearest {nearest} m",
            told.ids()
        );
        assert!(nearest < 0.05, "they met: {nearest} m");
        assert_eq!(!told.all().is_empty(), leaves, "{model:?} at {mps} m/s");
        assert_eq!(town.flow().ids().count(), usize::from(!leaves));
    }
}

#[test]
fn a_near_miss_is_none() {
    let mut cars = 0;
    for (from, ahead) in [(-20.0, Vec3::X), (900.0, -Vec3::X)] {
        let (mut town, told) = street(1_100.0, ONE_WAY, 14.0);
        town.sources(everywhere(450.0, 0.0));
        stands(&mut town, Some(890.0));
        for id in 0..100 {
            town.add(record(id, 1, at(880.0 - 8.5 * id as f64, 0.0), 1));
        }
        for _ in 0..60 * SECOND {
            town.tick();
        }
        let half = driving(&town)[0].1.half.0;
        let line = at(0.0, 2.0 * half + 0.3);
        let other = player(&mut town, HATCHBACK, (from, line.0.z), ahead, 20.0);
        let (mut nearest, mut passed) = (f64::INFINITY, BTreeSet::new());
        for _ in 0..46 * SECOND {
            drives(&mut town.world, other, line, ahead, 20.0);
            let x = town.slab(other).middle.0;
            // The whole queue stays, and those beside them have a body.
            town.sources([everywhere(450.0, 0.0), everywhere(x, 0.0)].concat());
            town.tick();
            let own = town.slab(other);
            let side = own.middle.1 - own.half.0 - own.half.1 * own.ahead.1.abs();
            nearest = nearest.min(side - half);
            let beside = driving(&town).into_iter();
            let beside = beside.filter(|c| (c.1.middle.0 - x).abs() < 2.0);
            passed.extend(beside.map(|c| c.0));
        }
        println!(
            "passes {} at {nearest} m, {:?} crashed",
            passed.len(),
            told.ids()
        );
        assert!((0.15..0.32).contains(&nearest), "{nearest}");
        assert_eq!(told.all(), []);
        cars += passed.len();
    }
    assert!(cars >= 100, "{cars}");
}

#[test]
fn the_others_stop_behind_it() {
    for lanes in [ONE_WAY, TWO_ONE_WAY] {
        let (mut town, told) = street(1_200.0, lanes, 14.0);
        town.sources(everywhere(700.0, 0.0));
        town.fill(if lanes.len() == 1 { 15 } else { 30 }, 15.0, 1);
        for _ in 0..15 * SECOND {
            town.tick();
        }
        // Head on into one in the middle.
        let cars = driving(&town).into_iter();
        let near =
            |c: &(AgentId, Slab)| (c.1.middle.0 - 700.0).abs() + c.1.middle.1.min(0.0) * -99.0;
        let struck = cars.min_by(|a, b| near(a).total_cmp(&near(b))).unwrap();
        let car = town.entity(struck.0 .0).unwrap();
        let x = struck.1.middle.0;
        let place = struck.1.along(struck.1.half.1 + 5.0);
        let other = player(&mut town, HATCHBACK, place, -Vec3::X, 8.0);
        // Somebody looks at it all the while.
        let near = ViewCone {
            forward: -Vec3::Z,
            half_angle_rad: 4.0,
            range_m: 120.0,
        };
        looks(&mut town, at(x, 0.0), Some(near));
        let (mut most, mut passed) = (0, BTreeSet::new());
        for tick in 0..3 * MINUTE {
            // Twenty more come in its lane.
            if tick % (3 * SECOND) == 0 && tick < MINUTE {
                let id = 100 + tick / (3 * SECOND);
                town.add(record(id, 1, at(x - 250.0, struck.1.middle.1), 1));
            }
            let brakes = VehicleInput {
                brake: f32::from(u8::from(tick > SECOND / 2)),
                ..VehicleInput::default()
            };
            town.world.insert(other, brakes).unwrap();
            town.tick();
            assert_eq!(touch(&town), 0.0, "tick {tick}");
            most = most.max(town.flow().stats().blocked);
            let wrecks: Vec<Slab> = [car, other].map(|e| town.slab(e)).into();
            for (id, own) in driving(&town) {
                let deep = wrecks.iter().map(|w| own.overlap(w)).fold(0.0, f64::max);
                assert!(tick < SECOND || deep < 0.02, "tick {tick}: {id:?} {deep} m");
                if id.0 >= 100 && own.middle.0 > x + 60.0 {
                    passed.insert(id);
                }
            }
        }
        println!(
            "{} lanes: {:?} crashed, {} passed, {most} blocked",
            lanes.len(),
            told.ids(),
            passed.len()
        );
        assert_eq!(told.ids()[0], struck.0 .0);
        assert!(told.ids().len() <= 2 && most > 0);
        assert_eq!(passed.len() >= 10, lanes.len() == 2, "{passed:?}");
        assert!(lanes.len() == 2 || passed.is_empty());
    }
}

#[test]
fn one_after_another() {
    let (mut town, told) = queue(5, 1);
    let cars: Vec<Entity> = (0..5).map(|id| town.entity(id).unwrap()).collect();
    let last = town.slab(cars[4]);
    let other = player(
        &mut town,
        HATCHBACK,
        last.along(-last.half.1 - 12.0),
        Vec3::X,
        30.0,
    );
    let mut fastest = 0.0f32;
    for tick in 0..10 * SECOND {
        town.tick();
        for entity in cars.iter().chain([&other]) {
            let place = town.world.get::<WorldTransform>(*entity).unwrap();
            let mps = velocity(&town.world, *entity).length();
            assert!(
                mps.is_finite() && place.position.0.x.is_finite(),
                "tick {tick}"
            );
            fastest = fastest.max(mps);
            assert!(place.position.0.y > -0.5, "tick {tick}: under the road");
        }
    }
    println!("{:?} in turn, at most {fastest} m/s", told.ids());
    assert!(told.ids().len() >= 2 && told.ids().is_sorted_by(|a, b| a > b));
    assert!(fastest <= 30.1, "{fastest}");
}

fn looks(town: &mut Town, eye: WorldPos, view: Option<ViewCone>) {
    town.sources(vec![TierSource {
        pos: eye,
        view,
        velocity_mps: Vec3::ZERO,
    }]);
}

/// A wreck of this archetype before x = 200, whose crash was just now, under the usual rules.
fn wreck(archetype: u32) -> (Town, Told, Entity) {
    let (mut town, told) = street_with(600.0, ONE_WAY, 14.0, TierRules::default());
    looks(&mut town, at(200.0, 60.0), None);
    stands(&mut town, Some(200.0));
    town.add(record(0, archetype, at(170.0, 0.0), 1));
    for _ in 0..30 * SECOND {
        town.tick();
    }
    let car = town.entity(0).unwrap();
    let own = town.slab(car);
    let other = player(
        &mut town,
        TRUCK,
        own.along(-own.half.1 - 7.0),
        Vec3::X,
        10.0,
    );
    while told.all().is_empty() {
        town.tick();
    }
    for _ in 0..SECOND {
        town.tick();
    }
    town.world.despawn(other).unwrap();
    stands(&mut town, None);
    (town, told, car)
}

#[test]
fn a_wreck_goes_unseen() {
    let eye = at(200.0, 60.0);
    let everything = ViewCone {
        forward: -Vec3::Z,
        half_angle_rad: 4.0,
        range_m: 1_000.0,
    };
    // For as long as somebody looks, and at once when they do not.
    let (mut town, _, car) = wreck(1);
    looks(&mut town, eye, Some(everything));
    for _ in 0..3 * MINUTE {
        town.tick();
        assert_eq!(town.entity(0), Some(car));
    }
    // One who stands beside it and sees nothing keeps it too.
    let (x, z) = town.slab(car).middle;
    looks(&mut town, at(x, z + 20.0), None);
    for _ in 0..10 * SECOND {
        town.tick();
        assert_eq!(town.entity(0), Some(car));
    }
    looks(&mut town, eye, None);
    town.tick();
    assert_eq!(town.entity(0), None);
    assert!(town.world.get::<Vehicle>(car).is_none());

    // A minute though nobody looks.
    let (mut town, _, _) = wreck(1);
    town.add(record(1, 1, at(100.0, 0.0), 1));
    let mut lasts = SECOND;
    while town.entity(0).is_some() {
        town.tick();
        lasts += 1;
        assert!(lasts <= 61 * SECOND);
    }
    println!("it is gone after {lasts} ticks");
    assert!(lasts + 1 >= 60 * SECOND);
    // Who waited behind it goes on, and its record has a car again.
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    assert!(store.get(AgentId(0)).is_some());
    let (mut again, mut furthest) = (None, 0.0f64);
    for tick in 0..MINUTE {
        town.tick();
        again = again.or(town.entity(0).map(|_| tick));
        let next = town.entity(1).map_or(0.0, |e| town.slab(e).middle.0);
        furthest = furthest.max(next);
    }
    println!("it has a car again after {again:?} ticks");
    assert!(again.is_some());
    assert!(furthest > 300.0);

    // A lorry, whose tail alone is seen.
    let (mut town, _, lorry) = wreck(3);
    for _ in 0..58 * SECOND {
        town.tick();
    }
    let slab = town.slab(lorry);
    let (nose, tail) = (slab.nose(), slab.along(-slab.half.1));
    let eye = at(nose.0, nose.1 + 40.0);
    let to_tail = (nose.0 - tail.0).atan2(eye.0.z - tail.1) as f32;
    let view = |edge: f32| {
        let middle = edge * to_tail + 0.3;
        ViewCone {
            forward: Vec3::new(-middle.sin(), 0.0, -middle.cos()),
            half_angle_rad: 0.3,
            range_m: 350.0,
        }
    };
    let sees = |view: ViewCone| [nose, tail].map(|p| view.sees(eye, at(p.0, p.1)));
    assert_eq!(sees(view(0.5)), [false, true]);
    looks(&mut town, eye, Some(view(0.5)));
    for _ in 0..10 * SECOND {
        town.tick();
        assert_eq!(town.entity(0), Some(lorry), "its tail is seen");
    }
    assert_eq!(sees(view(1.2)), [false, false]);
    looks(&mut town, eye, Some(view(1.2)));
    town.tick();
    assert_eq!(town.entity(0), None);
}

#[test]
fn a_wreck_that_falls() {
    // The game takes its ground away far from the player. The wreck does not take its record along.
    let (mut town, _, car) = wreck(1);
    let ground_there = town.world.resource::<Ground>().unwrap().0;
    town.world.despawn(ground_there).unwrap();
    let mut lasts = 0;
    while town.entity(0).is_some() {
        town.tick();
        lasts += 1;
        assert!(lasts < 5 * SECOND);
    }
    assert!(town.world.get::<Vehicle>(car).is_none());
    ground(&mut town.world, 2_000.0);
    let mut again = 0;
    while town.entity(0).is_none() {
        town.tick();
        again += 1;
        assert!(again < MINUTE);
    }
    println!("it is gone after {lasts} ticks and has a car {again} ticks later");
}

#[test]
fn a_wreck_that_is_taken() {
    let (mut town, _, car) = wreck(1);
    town.world.remove::<PopulationMember>(car).unwrap();
    // Off, back onto the street and on; nobody looks.
    let from = town.slab(car).middle.0;
    for tick in 0..3 * MINUTE {
        let mps = if tick < 20 * SECOND { 8.0 } else { 0.0 };
        drives(&mut town.world, car, at(0.0, 0.0), Vec3::X, mps);
        town.tick();
        assert!(town.world.get::<Vehicle>(car).is_some(), "tick {tick}");
        assert_ne!(town.entity(0), Some(car));
    }
    let went = town.slab(car).middle.0 - from;
    println!("driven {went} m");
    assert!(went > 100.0);
}

#[test]
fn a_broken_car_stops() {
    let desc = examples::hatchback().unwrap();
    let part = |name: &str| {
        let at = desc.damage.components.iter().position(|c| c.name == name);
        DamageComponentId(at.unwrap() as u8)
    };
    for name in ["tyre_front_left", "tyre_rear_right", "engine"] {
        let (mut town, told) = street(600.0, ONE_WAY, 14.0);
        town.sources(everywhere(200.0, 0.0));
        town.add(record(0, 1, at(60.0, 0.0), 1));
        for _ in 0..10 * SECOND {
            town.tick();
        }
        let car = town.entity(0).unwrap();
        assert!(has_path_body(&town.world, car));
        let mps = f64::from(velocity(&town.world, car).length());
        damage_vehicle(&mut town.world, car, part(name), 1.0e4, None).unwrap();
        let from = town.slab(car).middle.0;
        let mut ticks = 0;
        while velocity(&town.world, car).length() > 0.1 {
            town.tick();
            ticks += 1;
            assert!(ticks < 6 * SECOND, "{name}: it does not stop");
        }
        let took = town.slab(car).middle.0 - from;
        println!("{name}: from {mps} m/s in {took} m and {ticks} ticks");
        // Half a second, and its road at 6 m/s².
        assert!(took < 0.5 * mps + mps * mps / 12.0, "{name}: {took} m");
        assert_eq!(told.ids(), [0]);
    }
}

/// Somebody who drives round a grid of streets and brakes for nobody.
struct BadDriver {
    car: Entity,
    /// The crossing they go to, and which way.
    to: (i32, i32),
    way: (i32, i32),
    stuck: u64,
}

const BLOCK_M: f64 = 100.0;

fn below(rng: &mut Rng, n: u32) -> u32 {
    (rng.next_u64() % u64::from(n)) as u32
}

impl BadDriver {
    fn new(town: &mut Town, rng: &mut Rng) -> Self {
        // Somewhere where nobody is.
        loop {
            let (i, k) = (below(rng, 3) as i32, below(rng, 4) as i32);
            let (to, way) = if below(rng, 2) == 0 {
                ((i + 1, k), (1, 0))
            } else {
                ((k, i + 1), (0, 1))
            };
            let from = (
                (f64::from(to.0) - 0.5 * f64::from(way.0)) * BLOCK_M,
                (f64::from(to.1) - 0.5 * f64::from(way.1)) * BLOCK_M,
            );
            let mut all = town.world.query::<(Entity, &Vehicle)>();
            let taken: Vec<Entity> = all.iter(&town.world).map(|(e, _)| e).collect();
            let near = |e: &Entity| {
                let (x, z) = town.slab(*e).middle;
                (x - from.0).hypot(z - from.1) < 9.0
            };
            if taken.iter().any(near) {
                continue;
            }
            let ahead = Vec3::new(way.0 as f32, 0.0, way.1 as f32);
            let car = player(town, HATCHBACK, from, ahead, 15.0);
            return Self {
                car,
                to,
                way,
                stuck: 0,
            };
        }
    }

    fn drive(&mut self, town: &mut Town, rng: &mut Rng) {
        let (x, z) = town.slab(self.car).middle;
        let along = Vec3::new(self.way.0 as f32, 0.0, self.way.1 as f32);
        let corner = at(
            f64::from(self.to.0) * BLOCK_M,
            f64::from(self.to.1) * BLOCK_M,
        );
        let left = corner.relative_to(at(x, z)).dot(along);
        if left < 6.0 {
            let ways = [(1, 0), (-1, 0), (0, 1), (0, -1)];
            loop {
                let way = ways[below(rng, 4) as usize];
                let to = (self.to.0 + way.0, self.to.1 + way.1);
                let back = (way.0 + self.way.0, way.1 + self.way.1) == (0, 0);
                if !back && (0..4).contains(&to.0) && (0..4).contains(&to.1) {
                    (self.to, self.way) = (to, way);
                    break;
                }
            }
        }
        let mps = if left < 30.0 { 8.0 } else { 20.0 };
        let slow = velocity(&town.world, self.car).length() < 1.0;
        self.stuck = if slow { self.stuck + 1 } else { 0 };
        if self.stuck > 2 * SECOND {
            // They walk off and take another car.
            town.world.despawn(self.car).unwrap();
            *self = Self::new(town, rng);
        } else {
            drives(&mut town.world, self.car, corner, along, mps);
        }
    }
}

#[test]
fn ten_minutes_of_a_bad_driver() {
    let ends = std::thread::scope(|scope| {
        let runs = [0, 3].map(|workers| scope.spawn(move || with_a_bad_driver(workers)));
        runs.map(|run| run.join().unwrap())
    });
    assert!(ends[0] == ends[1], "the same with workers");
}

fn with_a_bad_driver(workers: usize) -> Vec<u64> {
    let told = Told::default();
    let lanes = grid(4, 100.0).graph();
    let mut town = Town::with_workers(lanes, anywhere(), told.clone(), workers);
    ground(&mut town.world, 1_500.0);
    town.fill(150, 12.0, 1);
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..30 * SECOND {
        town.tick();
    }
    let mut rng = Rng::stream(5, StreamId(1));
    let mut player = BadDriver::new(&mut town, &mut rng);
    let mut hashes = Vec::new();
    for tick in 0..10 * MINUTE {
        player.drive(&mut town, &mut rng);
        let (x, z) = town.slab(player.car).middle;
        town.sources(everywhere(x, z));
        town.tick();
        assert!(traffic(&town).bodies() <= 64, "tick {tick}");
        if tick % 5 != 0 {
            continue;
        }
        for (id, entity) in town.live() {
            let place = town.world.get::<WorldTransform>(entity).unwrap();
            let p = place.position.0;
            assert!((p.x + p.y + p.z).is_finite() && p.y > -1.0, "{id:?}: {p:?}");
        }
        let deep = touch(&town);
        assert_eq!(deep, 0.0, "tick {tick}");
        hashes.push(town.flow().state_hash());
    }
    // They leave the town, and nobody looks.
    town.world.despawn(player.car).unwrap();
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..MINUTE {
        town.tick();
    }
    let was: BTreeMap<AgentId, Slab> = driving(&town).into_iter().collect();
    let mut moved = BTreeSet::new();
    for _ in 0..MINUTE + SECOND {
        town.tick();
        for (id, own) in driving(&town) {
            let far = was
                .get(&id)
                .map(|w| (w.middle.0 - own.middle.0).hypot(w.middle.1 - own.middle.1));
            if far.is_some_and(|m| m > 5.0) {
                moved.insert(id);
            }
        }
    }
    let crashed = told.all();
    println!(
        "{} crashed, {} of {} moved",
        crashed.len(),
        moved.len(),
        was.len()
    );
    assert!(crashed.len() > 40);
    for (id, entity) in crashed {
        assert!(
            town.world.get::<Vehicle>(entity).is_none(),
            "{id:?} is there"
        );
    }
    let still: Vec<_> = driving(&town)
        .into_iter()
        .filter(|c| was.contains_key(&c.0) && !moved.contains(&c.0))
        .collect();
    assert!(still.is_empty(), "{still:?}");
    hashes
}

#[test]
fn the_same_town_without_a_crash() {
    // Without bodies nobody can crash, and the flow is as it was with them (POP-28).
    let run = |most: u32| {
        let (mut town, told) = street(1_500.0, TWO_WAY, 14.0);
        let all = town.world.resource_mut::<TrafficVehicles>().unwrap();
        all.max_bodies = most;
        town.fill(80, 14.0, 1);
        town.sources(everywhere(300.0, 0.0));
        let line = at(0.0, 1.75);
        // The backs of those who go their way. By the flow: a body moves a car's place by a hair.
        let backs = |town: &Town| -> Vec<f64> {
            let poses = town.flow().ids().filter_map(|id| {
                let pose = town.flow().pose(&town.lanes, id)?;
                let long = 2.0 * town.slab(town.entity(id.0)?).half.1;
                (pose.forward.x > 0.0).then_some(pose.pos.0.x - long)
            });
            poses.collect()
        };
        for _ in 0..2 * SECOND {
            town.tick();
        }
        let ahead = backs(&town).into_iter().filter(|x| *x > 250.0);
        let x = ahead.fold(f64::INFINITY, f64::min) - 9.0;
        let other = player(&mut town, HATCHBACK, (x, line.0.z), Vec3::X, 3.0);
        let (mut hashes, mut bodies, mut nearest) = (Vec::new(), 0, f64::INFINITY);
        while town.slab(other).middle.0 < 1_300.0 {
            // They keep two seconds from who is before them.
            let own = town.slab(other);
            let before = backs(&town).into_iter().filter(|x| *x > own.middle.0);
            let gaps = before.map(|x| x - own.nose().0);
            let gap = gaps.fold(f64::INFINITY, f64::min);
            nearest = nearest.min(gap);
            let mps = ((gap - 4.0) * 0.4).clamp(0.0, 12.0) as f32;
            drives(&mut town.world, other, line, Vec3::X, mps);
            town.sources(everywhere(own.middle.0, 0.0));
            town.tick();
            bodies = bodies.max(traffic(&town).bodies());
            hashes.push(town.flow().state_hash());
        }
        println!(
            "{bodies} bodies, {} ticks, nearest {nearest} m",
            hashes.len()
        );
        assert_eq!(told.all(), []);
        (hashes, bodies)
    };
    let ((with, bodies), (without, none)) = (run(64), run(0));
    assert!(bodies > 10 && none == 0);
    assert!(with == without);
}
