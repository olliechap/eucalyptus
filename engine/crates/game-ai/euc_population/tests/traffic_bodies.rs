//! Cars near a source have a body (POP-28): people, loose things and other vehicles meet it, and
//! the traffic knows nothing of it.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::BTreeMap;

use euc_ecs::{Entity, World};
use euc_math::{Vec3, WorldPos};
use euc_nav::LaneGraph;
use euc_physics::{
    move_and_slide, BodyKind, CharacterShape, Collider, MoveSettings, PhysicsWorld, QueryFilter,
    RigidBody, ShapeRef, WorldTransform,
};
use euc_population::{
    DensityCurve, NoHooks, ParkedCars, PopulationProfile, RoadUser, RoadUsers, TierSource,
    TrafficVehicles,
};
use euc_vehicles::{has_path_body, Fidelity, KinematicPath, Vehicle, VehicleInput, Wheels};
use roads::*;
use town::{anywhere, at, everywhere, ground, record, Town, HZ, MIX};

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

fn traffic(town: &mut Town) -> &mut TrafficVehicles {
    town.world.resource_mut::<TrafficVehicles>().unwrap()
}

fn set_most(town: &mut Town, most: u32) {
    traffic(town).max_bodies = most;
}

fn one_at(x: f64, z: f64) -> Vec<TierSource> {
    everywhere(x, z)
}

/// Which body physics has for a vehicle.
fn body(world: &World, entity: Entity) -> Option<BodyKind> {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    physics.body_kind(physics.body_of(entity)?)
}

/// Where somebody is after this many ticks who drives round the town.
fn rounds(tick: u64) -> (f64, f64) {
    let turn = tick as f64 / f64::from(HZ) * 15.0 / 100.0;
    (150.0 + 100.0 * turn.cos(), 150.0 + 100.0 * turn.sin())
}

#[test]
fn the_flow_does_not_notice() {
    let start = |workers: usize, most: u32| {
        let lanes = grid(4, 100.0).graph();
        let mut town = Town::with_workers(lanes, anywhere(), NoHooks, workers);
        ground(&mut town.world, 1_500.0);
        town.fill(150, 12.0, 1);
        set_most(&mut town, most);
        town
    };
    let mut towns = [start(0, 64), start(0, 0), start(3, 64)];
    let mut most = 0;
    for tick in 0..10 * MINUTE {
        let (x, z) = rounds(tick);
        for town in &mut towns {
            town.sources(one_at(x, z));
            town.tick();
        }
        let [with, without, workers] = &towns;
        let hashes = [with, without, workers].map(|town| town.flow().state_hash());
        assert!(hashes[1..].iter().all(|h| *h == hashes[0]), "tick {tick}");
        most = most.max(traffic_of(with).bodies());
        assert_eq!(traffic_of(without).bodies(), 0);
        if tick % 10 != 0 {
            continue;
        }
        let places = |town: &Town| -> Vec<WorldTransform> {
            let at = |(_, e)| *town.world.get::<WorldTransform>(e).unwrap();
            town.live().into_iter().map(at).collect()
        };
        let [with, without, workers] = [with, without, workers].map(places);
        assert_eq!(with, workers, "tick {tick}");
        for (a, b) in with.iter().zip(&without) {
            assert!(a.position.distance(b.position) < 1.0e-3, "tick {tick}");
        }
    }
    println!("at most {most} bodies");
    assert!(most > 20);
}

fn traffic_of(town: &Town) -> &TrafficVehicles {
    town.world.resource::<TrafficVehicles>().unwrap()
}

#[test]
fn those_near_have_one() {
    for most in [64, 8] {
        let mut town = Town::new(grid(4, 100.0).graph(), anywhere(), NoHooks);
        ground(&mut town.world, 1_500.0);
        town.fill(150, 12.0, 1);
        set_most(&mut town, most);
        // A round, and then a stop.
        let stops = 2 * MINUTE;
        let mut without: BTreeMap<u64, u64> = BTreeMap::new();
        for tick in 0..stops + 10 * SECOND {
            let (x, z) = rounds(tick.min(stops));
            town.sources(one_at(x, z));
            town.tick();
            let mut far_m = Vec::new();
            let mut count = 0;
            for (id, entity) in town.live() {
                let nose = town.slab(entity).nose();
                let m = (nose.0 - x).hypot(nose.1 - z);
                let has = has_path_body(&town.world, entity);
                assert_eq!(has, body(&town.world, entity).is_some());
                count += u32::from(has);
                far_m.push((m, has));
                // The source moved a quarter of a metre since population looked.
                assert!(!has || m < 97.0, "tick {tick}: {m} m off");
                let waits = without.entry(id.0).or_default();
                *waits = if has || m > 79.0 { 0 } else { *waits + 1 };
                assert!(most < 64 || *waits <= 2 * SECOND, "tick {tick}, {id:?}");
            }
            assert!(count <= most);
            assert_eq!(count, traffic_of(&town).bodies());
            if tick + 1 == stops + 10 * SECOND && most == 8 {
                far_m.sort_by(|a, b| a.0.total_cmp(&b.0));
                let furthest = far_m.iter().filter(|c| c.1).map(|c| c.0);
                let furthest = furthest.fold(0.0, f64::max);
                let nearest = far_m.iter().find(|c| !c.1).unwrap().0;
                println!("furthest with {furthest} m, nearest without {nearest} m");
                assert_eq!(count, 8);
                assert!(furthest < nearest + 16.5);
            }
        }
        // Fewer may have one from now on.
        set_most(&mut town, 3);
        town.tick();
        assert_eq!(traffic_of(&town).bodies(), 3);
    }
}

/// Somebody on foot: 1.8 m high, 0.7 m wide.
struct Person {
    feet: WorldPos,
    shape: CharacterShape,
}

impl Person {
    fn new(feet: WorldPos) -> Self {
        let shape = CharacterShape {
            radius: 0.35,
            half_height: 0.55,
            ..CharacterShape::default()
        };
        Self { feet, shape }
    }

    /// Their own move after the world's tick, with these wishes for it.
    fn moves(&mut self, world: &World, wish: Vec3) {
        let physics = world.resource::<PhysicsWorld>().unwrap();
        let (settings, filter) = (MoveSettings::default(), QueryFilter::default());
        let falls = wish - Vec3::Y * 0.1;
        let moved = move_and_slide(
            &physics.query(),
            &self.shape,
            self.feet,
            falls,
            &settings,
            &filter,
        );
        self.feet = moved.position;
    }

    /// How deep they are in a car, on the ground.
    fn overlap(&self, town: &Town, entity: Entity) -> f64 {
        let slab = town.slab(entity);
        let d = (self.feet.0.x - slab.middle.0, self.feet.0.z - slab.middle.1);
        let along = (d.0 * slab.ahead.0 + d.1 * slab.ahead.1).abs() - slab.half.1;
        let across = (d.1 * slab.ahead.0 - d.0 * slab.ahead.1).abs() - slab.half.0;
        let out = along.max(0.0).hypot(across.max(0.0)) + along.max(across).min(0.0);
        (0.35 - out).max(0.0)
    }
}

/// A street along x with one lane and one car, that has driven for a while.
fn street(limit_mps: f32, archetype: u32, x: f64) -> (Town, Entity) {
    let mut roads = Roads::default();
    let ends = (End::Open(0.0, 0.0), End::Open(1_500.0, 0.0));
    roads.street_of(ends.0, ends.1, ONE_WAY, limit_mps);
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    ground(&mut town.world, 2_000.0);
    town.add(record(0, archetype, at(x, 0.0), 1));
    town.sources(everywhere(x, 0.0));
    town.tick();
    let car = town.entity(0).unwrap();
    (town, car)
}

fn follow(town: &mut Town, car: Entity) {
    let (x, z) = town.slab(car).middle;
    town.sources(everywhere(x, z));
}

#[test]
fn a_person_is_pushed_not_passed() {
    for (limit_mps, most) in [(8.0, 64), (14.0, 64), (20.0, 64), (25.0, 64), (14.0, 0)] {
        let (mut town, car) = street(limit_mps, 2, 20.0);
        set_most(&mut town, most);
        let mut person = Person::new(at(400.3, 0.2));
        let (mut deepest, mut passed) = (0.0f64, false);
        let mut speeds = Vec::new();
        while town.slab(car).nose().0 < 440.0 {
            follow(&mut town, car);
            town.tick();
            let was = person.feet.0.x;
            person.moves(&town.world, Vec3::ZERO);
            deepest = deepest.max(person.overlap(&town, car));
            passed |= person.feet.0.x < town.slab(car).middle.0;
            if town.slab(car).nose().0 > 405.0 {
                speeds.push((person.feet.0.x - was) * f64::from(HZ));
            }
        }
        let mean = speeds.iter().sum::<f64>() / speeds.len() as f64;
        let mps = town.world.get::<KinematicPath>(car).unwrap().speed_mps;
        println!("{limit_mps} m/s, {most}: {deepest} m deep, go at {mean} m/s of {mps}");
        if most == 0 {
            assert!(passed && deepest > 0.5);
        } else if limit_mps < 21.0 {
            assert!(deepest <= 0.02 && !passed, "{limit_mps}: {deepest} m");
            assert!((mean - f64::from(mps)).abs() < 0.2, "{mean} m/s");
        }
    }
}

fn block(world: &mut World, middle: WorldPos, half: Vec3) -> Entity {
    let entity = world.spawn();
    world.insert(entity, WorldTransform::at(middle)).unwrap();
    let collider = Collider::new(ShapeRef::cuboid(half));
    world.insert(entity, collider).unwrap();
    entity
}

#[test]
fn beside_a_wall() {
    let (mut town, car) = street(14.0, 1, 20.0);
    let side = town.slab(car).half.0;
    // Its face is 0.4 m from the car's side.
    let face = side + 0.4;
    let wall = at(400.0, face + 0.25).offset(Vec3::Y * 1.5);
    block(&mut town.world, wall, Vec3::new(40.0, 1.5, 0.25));
    let mut person = Person::new(at(400.0, face - 0.36));
    let mut deepest = f64::NEG_INFINITY;
    while town.slab(car).middle.0 < 480.0 {
        follow(&mut town, car);
        town.tick();
        person.moves(&town.world, Vec3::ZERO);
        // At its end they are beside it.
        if person.feet.0.x < 440.0 {
            deepest = deepest.max(person.feet.0.z + 0.35 - face);
        }
        let y = person.feet.0.y;
        assert!((-0.05..0.5).contains(&y), "{:?}", person.feet);
    }
    println!("{deepest} m into the wall, ends at {:?}", person.feet);
    assert!(deepest <= 0.02, "{deepest} m");
    let was = person.feet;
    for _ in 0..SECOND {
        town.tick();
        person.moves(&town.world, Vec3::Z * (-2.0 / HZ as f32));
    }
    assert!(person.feet.distance(was) > 1.0);
}

#[test]
fn on_the_roof() {
    let mut roads = Roads::default();
    let j = roads.junction(200.0, 0.0);
    roads.street(End::Open(0.0, 0.0), End::At(j), ONE_WAY);
    roads.street(End::At(j), End::Open(700.0, 0.0), ONE_WAY);
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    ground(&mut town.world, 2_000.0);
    // It stands behind somebody at the line, as at a light.
    let front = at(180.0, 0.0);
    let waits = |town: &mut Town, users: Vec<RoadUser>| {
        town.world.insert_resource(RoadUsers(users));
        town.tick();
    };
    town.add(record(0, 1, at(150.0, 0.0), 1));
    town.add(record(1, 1, at(100.0, 0.0), 1));
    town.sources(everywhere(170.0, 0.0));
    for _ in 0..40 * SECOND {
        waits(&mut town, vec![RoadUser::person(front, Vec3::ZERO)]);
    }
    let [first, second] = [0, 1].map(|id| town.entity(id).unwrap());
    let top = |world: &World| {
        let physics = world.resource::<PhysicsWorld>().unwrap();
        let at = world.get::<WorldTransform>(first).unwrap().position;
        let ray = euc_physics::Ray::new(at.offset(Vec3::Y * 5.0), -Vec3::Y, 10.0);
        let hit = physics.query().raycast(&ray, &QueryFilter::default());
        at.offset(Vec3::Y * (5.0 - hit.unwrap().distance))
    };
    let mut person = Person::new(top(&town.world).offset(Vec3::Y * 0.05));
    let up = person.feet.0.y;
    assert!(up > 1.0, "{up}");
    for _ in 0..5 * SECOND {
        waits(&mut town, vec![RoadUser::person(front, Vec3::ZERO)]);
        person.moves(&town.world, Vec3::ZERO);
    }
    assert!((person.feet.0.y - up).abs() < 0.1, "{:?}", person.feet);
    // The road is free, and they are left behind.
    let mut falls = 0.0;
    let mut nearest = f64::INFINITY;
    for _ in 0..20 * SECOND {
        waits(&mut town, vec![RoadUser::person(person.feet, Vec3::ZERO)]);
        falls = if person.feet.0.y > 0.05 {
            falls + 0.0027
        } else {
            0.0
        };
        person.moves(&town.world, -Vec3::Y * falls);
        assert!(person.overlap(&town, first) < 0.02 || person.feet.0.y > 0.5);
        if person.feet.0.y < 0.05 {
            nearest = nearest.min(person.feet.0.x - town.slab(second).nose().0);
        }
    }
    println!(
        "comes down at {:?}, the next stops {nearest} m off",
        person.feet
    );
    assert!(town.slab(first).middle.0 > 250.0);
    assert!(person.feet.0.y < 0.05 && nearest > 1.0);
}

#[test]
fn the_parked_cars_stay_parked() {
    let lanes: LaneGraph = parked_grid(3, 3, 100.0).graph();
    let mut town = Town::new(lanes, anywhere(), NoHooks);
    ground(&mut town.world, 1_500.0);
    let profile = PopulationProfile {
        parked: DensityCurve::flat(1.0),
        ..town::profile("town", 20.0, MIX)
    };
    town.dense(profile, Vec::new(), 1);
    let vehicles = town::models().into_iter().map(|(a, m)| (a, m.vehicle));
    town.world
        .insert_resource(ParkedCars::new(5, vehicles.collect()));
    let (mut parked, mut most) = (0, 0);
    for tick in 0..10 * MINUTE {
        let turn = tick as f64 / f64::from(HZ) * 5.0 / 60.0;
        let (x, z) = (100.0 + 60.0 * turn.cos(), 100.0 + 60.0 * turn.sin());
        town.sources(everywhere(x, z));
        town.tick();
        let stats = town.world.resource::<ParkedCars>().unwrap().stats();
        assert_eq!(stats.gone, 0, "tick {tick}");
        parked = parked.max(stats.bodies);
        most = most.max(traffic_of(&town).bodies());
    }
    println!("{parked} parked and {most} driving bodies at once");
    assert!(parked > 30 && most > 10);
}

#[test]
fn the_game_takes_one_with_a_body() {
    for by in 0..3 {
        let (mut town, first) = street(14.0, 1, 100.0);
        town.add(record(1, 1, at(70.0, 0.0), 1));
        for _ in 0..5 * SECOND {
            follow(&mut town, first);
            town.tick();
        }
        assert_eq!(traffic_of(&town).bodies(), 2);
        assert_eq!(body(&town.world, first), Some(BodyKind::Kinematic));
        match by {
            0 => {
                town.world.get_mut::<Vehicle>(first).unwrap().fidelity = Fidelity::Full;
                let brakes = VehicleInput {
                    brake: 1.0,
                    ..VehicleInput::default()
                };
                town.world.insert(first, brakes).unwrap();
            }
            1 => town.world.despawn(first).unwrap(),
            _ => {
                town.world.remove::<KinematicPath>(first).unwrap();
            }
        }
        let second = town.entity(1).unwrap();
        for tick in 0..20 * SECOND {
            follow(&mut town, second);
            town.tick();
            if tick < 1 {
                continue;
            }
            assert_eq!(traffic_of(&town).bodies(), 1, "{by}");
            assert!(!has_path_body(&town.world, first), "{by}");
            if by != 1 {
                let gap = town.slab(first).along(-town.slab(first).half.1).0;
                assert!(gap - town.slab(second).nose().0 > 1.0, "{by}, tick {tick}");
            }
        }
        let has = body(&town.world, first);
        assert_eq!(has, (by == 0).then_some(BodyKind::Dynamic));
        assert_eq!(town.world.get::<Wheels>(first).is_some(), by == 0);
        assert_eq!(town.world.get::<RigidBody>(first).is_some(), by == 0);
    }
}

#[test]
fn a_body_that_is_refused_comes_later() {
    let (mut town, car) = street(14.0, 1, 100.0);
    // A thing that moves with it, inside it, from before it has one.
    let thing = block(&mut town.world, at(0.0, 0.0), Vec3::ONE * 0.2);
    town.world.insert(thing, RigidBody::kinematic()).unwrap();
    set_most(&mut town, 0);
    for tick in 0..3 * SECOND {
        if tick == 2 {
            set_most(&mut town, 64);
        }
        let pos = town.world.get::<WorldTransform>(car).unwrap().position;
        town.world
            .get_mut::<WorldTransform>(thing)
            .unwrap()
            .position = pos;
        town.tick();
        follow(&mut town, car);
        assert!(!has_path_body(&town.world, car));
    }
    town.world.despawn(thing).unwrap();
    let mut ticks = 0;
    while !has_path_body(&town.world, car) {
        town.tick();
        ticks += 1;
    }
    assert!(ticks <= 31, "{ticks}");
}
