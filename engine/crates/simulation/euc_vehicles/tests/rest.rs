//! VEH-18: parked vehicles sleep, and wake for whatever would move them.

mod support;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, RigidBody, ShapeRef, SimJobs,
    WorldTransform,
};
use euc_vehicles::{
    examples, repair_vehicle, spawn_vehicle, DamageComponentDesc, DamagePart, Fidelity,
    GearRequest, VehicleDesc, VehicleInput, VehicleModel, VehicleModels, VehicleRules,
    VehicleSettings, VehicleSpawn, VehiclesPlugin,
};
use support::*;

fn handbrake() -> VehicleInput {
    VehicleInput {
        handbrake: true,
        ..VehicleInput::default()
    }
}

fn sleeps(drive: &Drive) -> bool {
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let still = physics.body_velocity(drive.body()) == Some((Vec3::ZERO, Vec3::ZERO));
    physics.is_sleeping(drive.body()) == Some(true) && still
}

/// Steps until the vehicle sleeps, and says after how many ticks it did.
fn park(drive: &mut Drive, input: VehicleInput) -> usize {
    for tick in 0..600 {
        drive.step(input);
        if sleeps(drive) {
            return tick;
        }
    }
    panic!("it does not sleep: {:?}", drive.chassis());
}

/// Parked cars, 6 m apart, on a slope that they stand along (gravity is what tilts).
fn row(count: usize, workers: usize, degrees: f32) -> (World, Vec<Entity>) {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(workers));
    let (sin, cos) = degrees.to_radians().sin_cos();
    let gravity = Vec3::new(0.0, -9.81 * cos, 9.81 * sin);
    PhysicsPlugin::new(PhysicsWorldDesc {
        gravity,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let model = VehicleModel::new(car()).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(AssetId(1), model);
    let ground = world.spawn();
    let at = |x: f32, y: f32, z: f32| WorldPos::ORIGIN.offset(Vec3::new(x, y, z));
    let slab = Collider::new(ShapeRef::cuboid(Vec3::new(200.0, 1.0, 200.0)));
    world
        .insert(ground, WorldTransform::at(at(0.0, -1.0, 0.0)))
        .unwrap();
    world.insert(ground, slab).unwrap();
    let cars = (0..count)
        .map(|i| {
            let (x, z) = ((i / 20) as f32 * 8.0, (i % 20) as f32 * 6.0);
            let car = spawn_vehicle(&mut world, &VehicleSpawn::at(AssetId(1), at(x, 0.84, z)));
            let car = car.unwrap();
            world.insert(car, handbrake()).unwrap();
            car
        })
        .collect();
    (world, cars)
}

/// What 100 parked cars cost a tick, asleep and kept awake by a hand on the wheel.
#[test]
#[ignore = "a measurement"]
#[allow(
    clippy::disallowed_methods,
    reason = "it times itself by the wall clock"
)]
fn cost_of_parked_cars() {
    for workers in [0, 4] {
        let (mut world, cars) = row(100, workers, 0.0);
        for asleep in [false, true] {
            let mut took = Vec::new();
            for tick in 0..400 {
                if !asleep {
                    for car in &cars {
                        let steer = if tick % 2 == 0 { 0.0 } else { 1e-3 };
                        let input = VehicleInput {
                            steer,
                            ..handbrake()
                        };
                        world.insert(*car, input).unwrap();
                    }
                }
                let start = std::time::Instant::now();
                world.run_schedule();
                if tick >= 200 {
                    took.push(1e6 * start.elapsed().as_secs_f64());
                }
            }
            let sleeping = world.resource::<PhysicsWorld>().unwrap().stats().sleeping;
            assert_eq!(sleeping, if asleep { 100 } else { 0 });
            took.sort_by(f64::total_cmp);
            println!(
                "100 parked cars, {workers} workers, asleep {asleep}: {:.0} us a tick",
                took[took.len() / 2]
            );
        }
    }
}

/// Whether it sleeps after one more tick.
fn after(drive: &mut Drive, input: VehicleInput) -> bool {
    drive.step(input);
    sleeps(drive)
}

fn held() -> VehicleInput {
    VehicleInput {
        brake: 1.0,
        ..handbrake()
    }
}

fn car() -> VehicleDesc {
    examples::car().unwrap()
}

fn parked() -> Drive {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    park(&mut drive, handbrake());
    drive
}

fn place(world: &mut World, entity: Entity, at: Vec3) {
    let slot = world.get_mut::<WorldTransform>(entity).unwrap();
    slot.position = WorldPos::ORIGIN.offset(at);
}

fn cube(drive: &mut Drive, at: Vec3, half: Vec3, body: Option<RigidBody>) -> Entity {
    let entity = drive.world.spawn();
    let place = WorldTransform::at(WorldPos::ORIGIN.offset(at));
    drive.world.insert(entity, place).unwrap();
    let collider = Collider::new(ShapeRef::cuboid(half));
    drive.world.insert(entity, collider).unwrap();
    if let Some(body) = body {
        drive.world.insert(entity, body).unwrap();
    }
    entity
}

/// Every vehicle with wheels, level and on 20 degrees, sleeps soon after it stands, stays exactly
/// where it is, and goes on when it wakes as if it had never slept.
#[test]
fn a_parked_vehicle_sleeps_and_does_not_creep() {
    for desc in [
        car(),
        examples::motorbike().unwrap(),
        examples::gravity_cart().unwrap(),
    ] {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            for degrees in [0.0, 20.0] {
                let mut drive = if degrees > 0.0 {
                    Drive::on_slope(&desc, degrees)
                } else {
                    Drive::new(&desc, Ground::Slabs, 0.0)
                };
                drive.fidelity(fidelity);
                let what = format!("{} {fidelity:?} on {degrees} degrees", desc.name);
                let ticks = park(&mut drive, held());
                let (from, wheels) = (drive.chassis(), drive.wheels());
                for _ in 0..600 {
                    assert!(after(&mut drive, held()), "{what}");
                }
                assert_eq!(drive.chassis(), from);
                assert_eq!(drive.wheels(), wheels);
                // Another input that holds it as well.
                let input = VehicleInput {
                    brake: 0.99,
                    ..held()
                };
                assert!(!after(&mut drive, input), "{what}");
                let mut furthest = 0.0f32;
                for _ in 0..55 {
                    assert!(!after(&mut drive, input), "{what}");
                    let at = drive.chassis().position;
                    furthest = furthest.max(at.relative_to(from.position).length());
                }
                println!("{what}: sleeps after {ticks} ticks, moves {furthest} m on waking");
                assert!(ticks < 240 && furthest < 0.001);
                park(&mut drive, input);
            }
        }
    }
}

/// Without a brake it rolls down the slope, however gently that begins, and does not sleep.
#[test]
fn what_rolls_does_not_sleep() {
    let mut drive = Drive::on_slope(&car(), 20.0);
    park(&mut drive, held());
    let from = drive.chassis().position;
    for _ in 0..60 {
        assert!(!after(&mut drive, VehicleInput::default()));
    }
    assert!(drive.chassis().position.relative_to(from).length() > 1.0);
    let mut drive = Drive::on_slope(&car(), 1.5);
    for _ in 0..240 {
        assert!(!after(&mut drive, VehicleInput::default()));
    }
    assert!(drive.chassis().linear.length() > 0.2);
}

/// Each thing the driver may ask, and each of what a step reads, wakes it in the same tick.
#[test]
fn what_a_step_reads_wakes_it() {
    let inputs = [
        VehicleInput {
            throttle: 0.2,
            ..handbrake()
        },
        VehicleInput {
            steer: 0.3,
            ..handbrake()
        },
        VehicleInput {
            gear_request: GearRequest::Up,
            ..handbrake()
        },
        VehicleInput::default(),
    ];
    for input in inputs {
        let mut drive = parked();
        assert!(!after(&mut drive, input), "{input:?}");
    }
    type Change = fn(&mut Drive);
    let changes: [(&str, Change); 11] = [
        ("fidelity", |d| d.fidelity(Fidelity::Reduced)),
        ("model", |d| {
            let mut desc = car();
            desc.axles[0].wheel.suspension.spring_n_per_m *= 1.2;
            d.reload(&desc);
        }),
        ("burst tyre", |d| d.hurt("tyre_front_left", 1.0)),
        ("bent steering", |d| d.hurt("steering", 0.5)),
        ("wetness", |d| {
            let settings = d.world.resource_mut::<VehicleSettings>().unwrap();
            settings.wetness = 0.5;
        }),
        ("rules", |d| {
            let mut settings = *d.world.resource::<VehicleSettings>().unwrap();
            settings.substeps = 2;
            let rules = VehicleRules::of(&settings);
            d.world.insert(d.vehicle, rules).unwrap();
        }),
        ("push", |d| d.kick(50.0, 0.0)),
        ("speed", |d| {
            let body = d.body();
            let physics = d.world.resource_mut::<PhysicsWorld>().unwrap();
            physics.set_velocity(body, Vec3::X, Vec3::ZERO).unwrap();
        }),
        ("lifted", |d| d.lift(0.05)),
        ("another place", |d| {
            let vehicle = d.vehicle;
            let at = d.chassis().position.relative_to(WorldPos::ORIGIN);
            place(&mut d.world, vehicle, at + Vec3::X * 20.0);
        }),
        ("repair", |d| {
            d.hurt("tyre_front_left", 1.0);
            park(d, handbrake());
            repair_vehicle(&mut d.world, d.vehicle).unwrap();
        }),
    ];
    for (what, change) in changes {
        let mut drive = parked();
        change(&mut drive);
        assert!(!after(&mut drive, handbrake()), "{what}");
        park(&mut drive, handbrake());
    }
}

/// What is under its wheels: taken away, put there, raised, lowered, or on the move, with nothing
/// that touches the chassis.
#[test]
fn its_ground_wakes_it() {
    // On four plates of its own, 0.3 m thick.
    let on_plates = |body: Option<RigidBody>| {
        let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
        let half = Vec3::new(0.3, 0.15, 0.3);
        let plates = [(-0.78, -1.3), (0.78, -1.3), (-0.78, 1.35), (0.78, 1.35)]
            .map(|(x, z)| cube(&mut drive, Vec3::new(x, 0.15, z), half, body));
        drive.step(handbrake());
        drive.lift(0.32);
        park(&mut drive, handbrake());
        assert!(drive.chassis().position.0.y > 0.8);
        (drive, plates)
    };
    let (mut drive, plates) = on_plates(None);
    drive.world.despawn(plates[2]).unwrap();
    assert!(!after(&mut drive, handbrake()), "taken away");
    let (mut drive, plates) = on_plates(None);
    for plate in plates {
        drive.world.despawn(plate).unwrap();
    }
    let from = drive.chassis().position;
    assert!(!after(&mut drive, handbrake()), "all taken away");
    park(&mut drive, handbrake());
    let fell = from.relative_to(drive.chassis().position).y;
    assert!((fell - 0.3).abs() < 0.02, "it fell {fell} m");

    for by in [-0.05, 0.05] {
        let (mut drive, plates) = on_plates(None);
        place(
            &mut drive.world,
            plates[1],
            Vec3::new(0.78, 0.15 + by, -1.3),
        );
        assert!(!after(&mut drive, handbrake()), "moved by {by}");
    }
    let (mut drive, plates) = on_plates(Some(RigidBody::kinematic()));
    let mut sunk = 0.0;
    // A lift may take a tick to start: its move is seen from the step that made it.
    let mut woke = 0;
    for tick in 1..=30 {
        sunk += 0.005;
        for (plate, (x, z)) in
            plates
                .iter()
                .zip([(-0.78, -1.3), (0.78, -1.3), (-0.78, 1.35), (0.78, 1.35)])
        {
            place(&mut drive.world, *plate, Vec3::new(x, 0.15 - sunk, z));
        }
        if !after(&mut drive, handbrake()) && woke == 0 {
            woke = tick;
        }
    }
    assert!((1..=2).contains(&woke), "a lift, after {woke} ticks");

    let mut drive = parked();
    cube(
        &mut drive,
        Vec3::new(0.78, 0.03, -1.3),
        Vec3::new(0.2, 0.03, 0.2),
        None,
    );
    assert!(!after(&mut drive, handbrake()), "put there");
}

/// A ball that rolls into it, and a crate on its roof that is taken off.
#[test]
fn what_touches_it_wakes_it() {
    let mut drive = parked();
    let ball = cube(
        &mut drive,
        Vec3::new(3.0, 0.6, 0.0),
        Vec3::ONE * 0.2,
        Some(RigidBody::dynamic()),
    );
    drive.step(handbrake());
    let physics = drive.world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(ball).unwrap();
    physics
        .set_velocity(body, Vec3::X * -10.0, Vec3::ZERO)
        .unwrap();
    let woke = (0..60).find(|_| !after(&mut drive, handbrake()));
    let gap = drive
        .world
        .get::<WorldTransform>(ball)
        .unwrap()
        .position
        .relative_to(drive.chassis().position)
        .x;
    assert!(woke.is_some() && gap < 1.25, "{woke:?}, {gap} m");
    park(&mut drive, handbrake());

    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    let crate_ = cube(
        &mut drive,
        Vec3::new(0.0, 1.75, 0.0),
        Vec3::ONE * 0.25,
        Some(RigidBody::dynamic()),
    );
    park(&mut drive, handbrake());
    let low = drive.chassis().position.0.y;
    drive.world.despawn(crate_).unwrap();
    let woke = (1..4).find(|_| !after(&mut drive, handbrake()));
    assert_eq!(woke, Some(1));
    park(&mut drive, handbrake());
    println!(
        "a crate off its roof: up {} m",
        drive.chassis().position.0.y - low
    );
    assert!(drive.chassis().position.0.y > low + 0.001);
}

/// It never sleeps on what may move, nor under a car that stands on it.
#[test]
fn it_stays_awake_on_a_raft() {
    let mut drive = Drive::new(&car(), Ground::Loose, 0.0);
    for _ in 0..300 {
        assert!(!after(&mut drive, handbrake()));
    }
}

/// A car that lost a wheel lies on a corner of its chassis and crawled along on it.
#[test]
fn a_wreck_sleeps() {
    let mut desc = car();
    desc.damage.components.push(DamageComponentDesc {
        name: "wheel".to_string(),
        part: DamagePart::Wheel(0),
        ..DamageComponentDesc::default()
    });
    let mut drive = Drive::new(&desc, Ground::Slabs, 0.0);
    drive.step(handbrake());
    drive.hurt("wheel", 1.0);
    let ticks = park(&mut drive, handbrake());
    let from = drive.chassis().position;
    for _ in 0..600 {
        assert!(after(&mut drive, handbrake()));
    }
    println!("a wreck sleeps after {ticks} ticks");
    assert_eq!(drive.chassis().position, from);
}

/// Restored on any tick before, in and after its sleep, everything comes to the same bits.
#[test]
fn a_restore_repeats_the_sleep() {
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        let mut drive = Drive::new(&car(), Ground::Slabs, 3.0);
        drive.fidelity(fidelity);
        let input = |tick: usize| match tick {
            0..230 => held(),
            230..260 => VehicleInput {
                throttle: 0.6,
                ..VehicleInput::default()
            },
            _ => held(),
        };
        let (mut saved, mut slept) = (Vec::new(), Vec::new());
        for tick in 0..480 {
            if tick % 7 == 0 || (225..240).contains(&tick) {
                saved.push((
                    tick,
                    drive.world.snapshot_ron().unwrap(),
                    drive.world.resource::<PhysicsWorld>().unwrap().snapshot(),
                ));
            }
            drive.step(input(tick));
            slept.push(sleeps(&drive));
        }
        assert!(slept[229] && !slept[230] && slept[479]);
        let hash = drive.world.state_hash().unwrap();
        for (from, ecs, physics) in saved {
            drive.world.restore_ron(&ecs).unwrap();
            let world = drive.world.resource_mut::<PhysicsWorld>().unwrap();
            world.restore(&physics).unwrap();
            for (tick, slept) in slept.iter().enumerate().skip(from) {
                drive.step(input(tick));
                assert_eq!(
                    sleeps(&drive),
                    *slept,
                    "{fidelity:?} from {from}, tick {tick}"
                );
            }
            assert_eq!(
                drive.world.state_hash().unwrap(),
                hash,
                "{fidelity:?} from {from}"
            );
        }
    }
}

/// A row of cars parked on 20 degrees sleeps and does not creep. A few drive out of it, and all of it
/// is the same on any number of workers.
#[test]
fn a_row_on_a_slope_sleeps_the_same_on_any_number_of_workers() {
    let run = |workers: usize| {
        let (mut world, cars) = row(40, workers, 20.0);
        let mut asleep = Vec::new();
        let place = |world: &World| world.get::<WorldTransform>(cars[1]).unwrap().position;
        let mut stood = place(&world);
        for tick in 0..420 {
            if tick == 150 {
                stood = place(&world);
            }
            if tick == 200 {
                assert_eq!(place(&world), stood);
                for car in cars.iter().step_by(7) {
                    let input = VehicleInput {
                        throttle: 1.0,
                        steer: 0.5,
                        ..VehicleInput::default()
                    };
                    world.insert(*car, input).unwrap();
                }
            }
            world.run_schedule();
            asleep.push(world.resource::<PhysicsWorld>().unwrap().stats().sleeping);
        }
        assert_eq!(asleep[149..200], [40; 51]);
        assert_eq!(place(&world), stood, "those that stay");
        assert!(asleep[210] < 40 && asleep[210] >= 30, "{}", asleep[210]);
        (world.state_hash().unwrap(), asleep)
    };
    let one = run(0);
    for workers in [1, 4, 14] {
        assert!(run(workers) == one, "{workers} workers");
    }
}
