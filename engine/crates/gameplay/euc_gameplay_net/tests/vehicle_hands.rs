//! VEH-17: taking a vehicle over, leaving it, and what else ends or upsets a drive.

#[path = "common/cars.rs"]
mod cars;
mod common;

use cars::*;
use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay_net::{NetVehicle, NetVehicleModel, NetVehicleWheels, PUBLISH_VEHICLES};
use euc_math::Vec3;
use euc_netcode::{HostOwned, Predicted};
use euc_physics::{BodyKind, PhysicsWorld, RigidBody, Velocity};
use euc_replication::{Owner, ReplicationRegistry};
use euc_transport::{BitReader, NetCodec};
use euc_vehicles::{ExternalVehicle, Fidelity, Vehicle, VehicleInput, VehicleModel, VehicleModels};

fn throttle(_: usize, _: u64) -> &'static [&'static str] {
    &["slot_1"]
}

fn ownerless(link: Link, setup: Setup) -> (Scene, Entity) {
    let mut scene = Scene::with(1, link, false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    (scene, car)
}

fn fast(scene: &Scene, car: Entity) -> f32 {
    let w = scene.server_world.lock().unwrap();
    w.get::<Velocity>(car).unwrap().linear.length()
}

/// Owns it, drives for half a second, and is where the server has it.
fn take_over(link: Link, setup: Setup, rolls: bool, later: u64, pushed: bool) {
    let what = format!(
        "{} ms, rolls {rolls}, {later} later, pushed {pushed}",
        link.latency_ms
    );
    let (mut scene, car) = ownerless(link, setup);
    if rolls {
        shove(&scene, car, Vec3::ZERO, Vec3::new(0.0, 0.0, -20.0));
    }
    scene.frames(20 + later);
    own(&scene, 0, car);
    if pushed {
        // The driver's pawn is corrected from a tick before this client has the vehicle.
        let mut w = scene.server_world.lock().unwrap();
        let pawn = scene.pawns[0];
        let mut m = *w.get::<euc_gameplay_net::NetPawn>(pawn).unwrap();
        m.x += 0.5;
        w.insert(pawn, m).unwrap();
    }
    let mut log = Log::default();
    let from = scene.rollbacks(0);
    run(&mut scene, &mut log, car, 40);
    let started = stats(&scene, 0).started;
    let corrections = log.corrections.clone();
    log.corrections.clear();
    run(&mut scene, &mut log, car, 60);
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!(
        "{what}: {corrections:?}, then {:?}, {apart:?}",
        log.corrections
    );
    assert_eq!(started, 1, "{what}");
    assert!(!pushed || scene.rollbacks(0) > from);
    assert!(fast(&scene, car) > if rolls { 15.0 } else { 2.0 }, "{what}");
    assert!(corrections.iter().all(|c| c.1 < 1.0), "{what}");
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{what}: {:?}",
        log.corrections
    );
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{what}: {apart:?}");
}

/// Both ticks of a vehicle that is stepped every other one while nobody drives it.
fn far_away(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    cars(world, reg, pawns);
    let car = vehicles(world)[0];
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Reduced;
}

#[test]
fn a_parked_car_is_taken_over() {
    for latency in [0.0, 50.0] {
        take_over(clean(latency), driving(throttle), false, 0, false);
    }
}

/// One that sleeps, on the server and as its new driver first has it: it goes on as if it had not.
#[test]
fn a_sleeping_car_is_taken_over() {
    fn later(_: usize, t: u64) -> &'static [&'static str] {
        if t < 260 {
            &[]
        } else {
            &["slot_1"]
        }
    }
    let (mut scene, car) = ownerless(clean(50.0), driving(later));
    scene.frames(200);
    let sleeps = |scene: &Scene| {
        let w = scene.server_world.lock().unwrap();
        let physics = w.resource::<PhysicsWorld>().unwrap();
        physics.is_sleeping(physics.body_of(car).unwrap())
    };
    assert_eq!(sleeps(&scene), Some(true));
    own(&scene, 0, car);
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 160);
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{:?}, {apart:?}", log.corrections);
    assert_eq!(sleeps(&scene), Some(false));
    assert!(fast(&scene, car) > 2.0);
    assert!(log.corrections.len() <= 1, "{:?}", log.corrections);
    assert!(log.corrections.iter().all(|c| c.1 < 0.005));
    assert!(apart.0 < 0.005 && apart.1 < 0.05, "{apart:?}");
}

#[test]
fn a_rolling_car_is_taken_over() {
    for latency in [0.0, 50.0] {
        take_over(clean(latency), driving(throttle), true, 0, false);
    }
}

#[test]
fn a_reduced_car_is_taken_over_on_either_of_its_ticks() {
    for later in [0, 1] {
        let setup = Setup {
            server: far_away,
            ..driving(throttle)
        };
        take_over(clean(50.0), setup, true, later, false);
    }
}

#[test]
fn a_pawns_correction_may_reach_before_the_take_over() {
    for rolls in [false, true] {
        take_over(clean(50.0), driving(throttle), rolls, 0, true);
    }
}

fn is_followed(scene: &Scene, e: Entity) -> bool {
    let w = scene.clients[0].world.lock().unwrap();
    w.get::<ExternalVehicle>(e) == Some(&ExternalVehicle::Followed)
        && w.get::<RigidBody>(e)
            .is_some_and(|b| b.kind == BodyKind::Kinematic)
        && w.get::<Predicted>(e).is_none()
}

/// Out of the car at full throttle: it rolls out, and its last driver sees it as others do.
#[test]
fn a_driver_who_leaves_at_full_throttle_lets_go_of_the_pedal() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(throttle));
    run(&mut scene, &mut log, car, 240);
    let quick = fast(&scene, car);
    let e = here(&scene, 0, car).unwrap();
    assert!(!is_followed(&scene, e));
    {
        let mut w = scene.server_world.lock().unwrap();
        w.remove::<Owner>(car).unwrap();
    }
    scene.frames(1);
    {
        let w = scene.server_world.lock().unwrap();
        assert_eq!(w.get::<VehicleInput>(car), Some(&VehicleInput::default()));
    }
    scene.frames(120);
    assert!(is_followed(&scene, e));
    assert!(fast(&scene, car) < quick, "{quick} {}", fast(&scene, car));
    // And once more.
    own(&scene, 0, car);
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 40);
    log.corrections.clear();
    run(&mut scene, &mut log, car, 60);
    assert_eq!(stats(&scene, 0).started, 2);
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// A driver whose connection is gone gives no input: the car does not drive on.
#[test]
fn a_driver_who_disconnects_lets_go_of_the_pedal() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(throttle));
    run(&mut scene, &mut log, car, 240);
    let quick = fast(&scene, car);
    let conn = scene.conn(0).unwrap();
    scene
        .server_endpoint
        .lock()
        .unwrap()
        .disconnect(conn, euc_transport::DisconnectReason::Kicked);
    scene.frames(120);
    let w = scene.server_world.lock().unwrap();
    assert_eq!(w.get::<VehicleInput>(car), Some(&VehicleInput::default()));
    drop(w);
    assert!(fast(&scene, car) < quick);
}

/// The vehicle is gone while its driver predicts it.
#[test]
fn a_vehicle_that_is_despawned_ends_its_prediction() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(throttle));
    run(&mut scene, &mut log, car, 120);
    let e = here(&scene, 0, car).unwrap();
    assert!(scene.server_world.lock().unwrap().despawn(car).is_ok());
    scene.frames(60);
    let w = scene.clients[0].world.lock().unwrap();
    assert!(!w.is_alive(e));
    let physics = w.resource::<PhysicsWorld>().unwrap();
    assert!(physics.body_of(e).is_none());
}

/// The client stands still for longer than netcode's history: it starts anew from the server's
/// state, and drives on.
#[test]
fn a_client_that_stalls_starts_anew() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(throttle));
    run(&mut scene, &mut log, car, 120);
    for _ in 0..50 {
        scene.server.step_frames(1, DT);
    }
    for c in &mut scene.clients {
        c.app.step_frames(1, DT * 50.0);
    }
    scene.frames_run += 50;
    let had = totals(&scene, 0);
    // Its clock runs too far ahead at first, and until that has worn off every state it gets is
    // older than its history: a pawn's as well.
    run(&mut scene, &mut log, car, 240);
    log.corrections.clear();
    run(&mut scene, &mut log, car, 60);
    let now = totals(&scene, 0);
    println!(
        "snaps {} {}, resyncs {} {}, {:?}, {:?}",
        had.snaps,
        now.snaps,
        had.resyncs,
        now.resyncs,
        log.corrections,
        stats(&scene, 0)
    );
    assert!(now.snaps + now.resyncs > 0, "the stall was too short");
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// The history is dropped in the middle of a bend.
#[test]
fn a_resync_goes_on_from_the_mirrors() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(drive));
    run(&mut scene, &mut log, car, 150);
    let had = totals(&scene, 0).resyncs;
    {
        let client = &scene.clients[0];
        let mut replication = client.replication.lock().unwrap();
        client
            .netcode
            .inspect(|p, w, _| p.resync(w, &mut replication))
            .unwrap();
    }
    run(&mut scene, &mut log, car, 30);
    log.corrections.clear();
    run(&mut scene, &mut log, car, 60);
    println!("{:?} {:?}", log.corrections, stats(&scene, 0));
    assert_eq!(totals(&scene, 0).resyncs, had + 1);
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// The client runs two ticks in one frame after one with none, as a hitch or a held tick has it.
#[test]
fn uneven_frames_do_not_upset_a_drive() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(drive));
    run(&mut scene, &mut log, car, 60);
    log.corrections.clear();
    for _ in 0..60 {
        scene.server.step_frames(3, DT);
        for c in &mut scene.clients {
            c.app.step_frames(1, DT * 3.0);
        }
        scene.frames_run += 3;
    }
    run(&mut scene, &mut log, car, 30);
    println!("{:?}", log.corrections);
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// The player at the server's own machine: `HostOwned` is in the player's hands too, and is not
/// thinned out.
#[test]
fn a_hosts_vehicle_is_in_its_hands() {
    let setup = Setup {
        server: far_away,
        ..driving(throttle)
    };
    let (mut scene, car) = ownerless(clean(50.0), setup);
    let fidelity = |scene: &Scene| {
        let w = scene.server_world.lock().unwrap();
        w.get::<Vehicle>(car).unwrap().fidelity
    };
    assert_eq!(fidelity(&scene), Fidelity::Reduced);
    let host = |scene: &Scene| {
        scene
            .server_world
            .lock()
            .unwrap()
            .insert(car, HostOwned)
            .unwrap()
    };
    host(&scene);
    scene.frames(2);
    assert_eq!(fidelity(&scene), Fidelity::Full);
    {
        let w = scene.server_world.lock().unwrap();
        assert!(w.get::<Predicted>(car).is_some());
    }
    scene
        .server_world
        .lock()
        .unwrap()
        .remove::<HostOwned>(car)
        .unwrap();
    scene.frames(2);
    assert_eq!(fidelity(&scene), Fidelity::Reduced);
}

/// The host drives by the same step as any player, and a client sees it go.
#[test]
fn a_host_drives_and_a_client_follows() {
    let setup = Setup {
        host_script: Some(|_| &["slot_1"]),
        ..driving(|_, _| &[])
    };
    let (mut scene, car) = ownerless(clean(50.0), setup);
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(car, HostOwned)
        .unwrap();
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 240);
    let speed = fast(&scene, car);
    assert!(speed > 10.0, "{speed}");
    let e = here(&scene, 0, car).unwrap();
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<Predicted>(e).is_none());
    // As far behind as the server's states are on their way, and no further.
    let state = w.get::<NetVehicle>(e).unwrap();
    let behind = log
        .server
        .last_key_value()
        .unwrap()
        .1
        .position()
        .relative_to(state.position());
    println!("{speed} m/s, {behind:?} behind");
    assert!(behind.length() < 0.25 * speed, "{behind:?}");
}

/// Whoever has another model of the vehicle does not predict it, and drives it all the same; its
/// pawn is predicted as ever.
#[test]
fn a_client_with_another_model_does_not_predict_it() {
    let setup = Setup {
        client: |world| {
            stage(world);
            let mut other = car();
            other.chassis.mass_kg += 1.0;
            let models = world.resource_mut::<VehicleModels>().unwrap();
            models.insert(CAR, VehicleModel::new(other).unwrap());
        },
        ..driving(throttle)
    };
    let (mut scene, car, mut log) = drive_alone(clean(50.0), setup);
    run(&mut scene, &mut log, car, 240);
    let e = here(&scene, 0, car).unwrap();
    assert!(is_followed(&scene, e));
    assert_eq!(stats(&scene, 0).model_mismatches, 1);
    assert_eq!(stats(&scene, 0).started, 0);
    assert_eq!(scene.rollbacks(0), 0);
    assert!(scene.own_pawn(0).is_some());
    assert!(fast(&scene, car) > 10.0, "the server drives it");
    let mine = *scene.clients[0]
        .world
        .lock()
        .unwrap()
        .get::<NetVehicle>(e)
        .unwrap();
    let last = log.server.last_key_value().unwrap().1;
    // As far behind as the way here is long.
    assert!(difference(&mine, last).0 < 4.0);
}

/// The model comes later than the vehicle does: that is no mismatch.
#[test]
fn a_model_that_is_not_loaded_yet_is_waited_for() {
    let setup = Setup {
        client: |world| {
            stage(world);
            world.resource_mut::<VehicleModels>().unwrap().remove(CAR);
        },
        ..driving(throttle)
    };
    let (mut scene, car, mut log) = drive_alone(clean(50.0), setup);
    run(&mut scene, &mut log, car, 60);
    assert_eq!(stats(&scene, 0).started, 0);
    scene.clients[0]
        .world
        .lock()
        .unwrap()
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(CAR, VehicleModel::new(cars::car()).unwrap());
    run(&mut scene, &mut log, car, 40);
    log.corrections.clear();
    run(&mut scene, &mut log, car, 60);
    let now = stats(&scene, 0);
    assert_eq!((now.started, now.model_mismatches, now.refused), (1, 0, 0));
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// The server's model is loaded anew, and the client's a third of a second later: until then the
/// vehicle is followed, and from then on it is predicted again.
#[test]
fn a_model_that_is_loaded_anew_is_predicted_again() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(throttle));
    run(&mut scene, &mut log, car, 60);
    let reload = |world: &mut World| {
        let mut other = cars::car();
        other.chassis.mass_kg += 10.0;
        let models = world.resource_mut::<VehicleModels>().unwrap();
        models.insert(CAR, VehicleModel::new(other).unwrap());
    };
    reload(&mut scene.server_world.lock().unwrap());
    run(&mut scene, &mut log, car, 20);
    let e = here(&scene, 0, car).unwrap();
    assert!(is_followed(&scene, e));
    assert_eq!(stats(&scene, 0).model_mismatches, 1);
    reload(&mut scene.clients[0].world.lock().unwrap());
    run(&mut scene, &mut log, car, 30);
    log.corrections.clear();
    run(&mut scene, &mut log, car, 90);
    assert!(!is_followed(&scene, e));
    let now = stats(&scene, 0);
    assert_eq!((now.started, now.model_mismatches, now.refused), (2, 1, 0));
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
}

/// Wheels whose bytes say nothing: refused and counted once, and the vehicle is followed.
#[test]
fn wheels_that_say_nothing_are_refused() {
    let setup = Setup {
        server: |world, reg, pawns| {
            cars(world, reg, pawns);
            let car = vehicles(world)[0];
            world.add_system_after(
                PUBLISH_VEHICLES,
                euc_ecs::SystemDesc {
                    name: "test.nonsense",
                    reads: &[],
                    writes: &[euc_physics::PHYSICS_ACCESS, euc_physics::TRANSFORM_ACCESS],
                },
                move |world: &mut World| {
                    let nonsense = [0xFF; 128];
                    let mut bytes = nonsense;
                    // A length of 20, and then nothing that makes sense.
                    bytes[0] = 20;
                    let wheels = NetVehicleWheels::decode(&mut BitReader::new(&bytes)).unwrap();
                    let _ = world.insert(car, wheels);
                },
            );
            world.chain(
                euc_ecs::ScheduleLabel::Tick,
                &[
                    PUBLISH_VEHICLES,
                    "test.nonsense",
                    euc_gameplay_net::PLACE_RIDERS,
                    euc_gameplay_net::PUBLISH_INTEREST,
                ],
            );
        },
        ..driving(throttle)
    };
    let (mut scene, car, mut log) = drive_alone(clean(50.0), setup);
    run(&mut scene, &mut log, car, 120);
    let e = here(&scene, 0, car).unwrap();
    println!("{:?}", stats(&scene, 0));
    assert_eq!(stats(&scene, 0).refused, 1);
    assert!(is_followed(&scene, e));
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<NetVehicleModel>(e).is_some());
    drop(w);
    assert!(scene.own_pawn(0).is_some());
}
