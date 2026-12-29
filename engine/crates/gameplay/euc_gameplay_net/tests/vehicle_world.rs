//! VEH-17: a driver on ground that something else moves, and among other players.

#[path = "common/cars.rs"]
mod cars;
mod common;

use std::collections::BTreeMap;

use cars::*;
use common::*;
use euc_animation::{RiderSeat, SocketAttach};
use euc_asset_db::AssetId;
use euc_ecs::{Entity, SystemDesc, World};
use euc_gameplay_net::{make_networked_vehicle, NetPawn, NetVehicle, HAND_OVER_VEHICLES};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_netcode::InterpolationClock;
use euc_physics::{
    drawn_transform, Collider, PhysicsWorldDesc, RigidBody, Velocity, WorldTransform,
    PHYSICS_ACCESS, TRANSFORM_ACCESS,
};
use euc_replication::ReplicationRegistry;
use euc_vehicles::{
    give_path_body, leave_path, spawn_vehicle, ExternalVehicle, Fidelity, KinematicPath,
    VehicleDesc, VehicleEvent, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn, LOD,
};

const BED: AssetId = AssetId(0x1_0000_0000_0000_0008);
const HALF: Vec3 = Vec3::new(4.0, 0.4, 7.0);
/// Where the bed's middle is, and its top is the floor's height above it.
const X: f64 = 60.0;

const DECK: AssetId = AssetId(0x1_0000_0000_0000_000a);

/// A flat bed, big enough to stand on, and one to drive on.
fn bed(half: Vec3) -> VehicleDesc {
    let mut desc = cars::car();
    desc.chassis.half_extents_m = [half.x, half.y, half.z];
    desc.chassis.com_offset = [0.0; 3];
    desc
}

fn bed_stage(world: &mut World) {
    stage(world);
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(BED, VehicleModel::new(bed(HALF)).unwrap());
    let half = Vec3::new(35.0, HALF.y, 35.0);
    models.insert(DECK, VehicleModel::new(bed(half)).unwrap());
}

/// Where a bed is after some seconds: how far along and up, and how it is turned.
type Course = fn(f32) -> (Vec3, Quat);

/// Up to speed within a second and on at that.
fn ramp(t: f32, speed: f32) -> f32 {
    if t < 1.0 {
        0.5 * speed * t * t
    } else {
        speed * (t - 0.5)
    }
}

fn lift(t: f32) -> (Vec3, Quat) {
    (Vec3::new(0.0, ramp(t, 3.0), 0.0), Quat::IDENTITY)
}

fn truck(t: f32) -> (Vec3, Quat) {
    let along = -ramp(t / 5.0, 15.0) * 5.0;
    (Vec3::new(0.0, 0.0, along), Quat::IDENTITY)
}

fn raft(t: f32) -> (Vec3, Quat) {
    let ease = (t / 4.0).min(1.0);
    (
        Vec3::new(0.0, 0.3 * ease * (1.3 * t).sin(), -ramp(t, 4.0)),
        Quat::from_axis_angle(Vec3::Z, 0.06 * ease * (0.9 * t).sin()),
    )
}

fn turntable(t: f32) -> (Vec3, Quat) {
    let turned = Quat::from_axis_angle(Vec3::Y, ramp(t, 0.4));
    (Vec3::ZERO, turned)
}

/// The bed and a car on it. The server's game moves the bed by its place alone.
fn carried(world: &mut World, reg: &ReplicationRegistry, model: AssetId, course: Course) {
    bed_stage(world);
    let class = reg.class("vehicle").unwrap();
    let start = at(X, f64::from(HALF.y) + 1.0, 0.0);
    let bed = spawn_vehicle(world, &VehicleSpawn::at(model, start)).unwrap();
    make_networked_vehicle(world, bed, class).unwrap();
    world.insert(bed, ExternalVehicle::Followed).unwrap();
    spawn_car(
        world,
        reg,
        start.offset(Vec3::new(0.0, HALF.y + RIDE_M as f32, 0.0)),
        0.0,
    );
    let mut ticks = 0u32;
    let pose = move |t: f32| {
        let (moved, turned) = if t > 0.0 {
            course(t)
        } else {
            (Vec3::ZERO, Quat::IDENTITY)
        };
        (start.offset(moved), turned)
    };
    world.add_system_before(
        LOD,
        SystemDesc {
            name: "test.course",
            reads: &[],
            writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
        },
        move |world: &mut World| {
            ticks += 1;
            // The players have their pawns and the driver its car by then.
            let t = ticks as f32 / 60.0 - 7.0;
            let ((now, turned), (next, turned_next)) = (pose(t), pose(t + 1.0 / 60.0));
            let turns = turned_next * turned.inverse();
            let place = WorldTransform {
                position: now,
                rotation: turned,
            };
            let speed = Velocity {
                linear: next.relative_to(now) * 60.0,
                angular: Vec3::new(turns.x, turns.y, turns.z) * 120.0,
            };
            world.insert(bed, place).unwrap();
            world.insert(bed, speed).unwrap();
        },
    );
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            euc_gameplay::WARPED_STARTS,
            euc_gameplay_net::PUBLISH_RIGS,
            HAND_OVER_VEHICLES,
            "test.course",
            LOD,
        ],
    );
}

/// The most a braked car on a moving bed is off, seen by its driver: at first, and once the bed
/// goes evenly.
fn on_a_bed(
    what: &str,
    server: fn(&mut World, &ReplicationRegistry, &[Entity]),
) -> Vec<(u64, f32)> {
    let setup = Setup {
        server,
        client: bed_stage,
        ..driving(|_, _| &["slot_0", "slot_2"])
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[1];
    own(&scene, 0, car);
    leave_pawn(&scene, 0);
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 60);
    log.corrections.clear();
    let from = server_tick(&scene);
    assert!(from < 7 * 60, "{from}");
    run(&mut scene, &mut log, car, 720);
    let (metres, degrees) = log.apart(from);
    let went = log.server.last_key_value().unwrap().1.position();
    let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
    println!(
        "{what}: {} corrections of {most} m at most in 12 s, {metres} m and {degrees} degrees \
         apart at most, to {went:?}",
        log.corrections.len(),
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    assert_eq!(stats(&scene, 0).started, 1);
    assert!((went.0.x - X).abs() < 1.0, "it fell off: {went:?}");
    log.corrections
}

#[test]
fn a_lift_at_3_m_s_carries_a_driver() {
    let corrections = on_a_bed("lift", |world, reg, _| carried(world, reg, BED, lift));
    assert!(corrections.iter().all(|c| c.1 < 0.05));
}

#[test]
fn a_bed_carries_a_driver() {
    let corrections = on_a_bed("bed", |world, reg, _| carried(world, reg, BED, truck));
    assert!(corrections.iter().all(|c| c.1 < 0.1));
}

#[test]
fn a_raft_carries_a_driver() {
    let corrections = on_a_bed("raft", |world, reg, _| carried(world, reg, BED, raft));
    assert!(corrections.iter().all(|c| c.1 < 0.1));
}

/// On a deck that turns, the driver's assists go by how the car moves over it, on both sides.
#[test]
fn a_driver_goes_round_on_a_turntable() {
    let setup = Setup {
        server: |world, reg, _| carried(world, reg, DECK, turntable),
        client: bed_stage,
        ..driving(|_, t| match t {
            0..540 => &["slot_0", "slot_2"],
            540..600 => &["slot_1"],
            600..720 => &["aim"],
            _ => &["reload"],
        })
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[1];
    own(&scene, 0, car);
    leave_pawn(&scene, 0);
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 540);
    let parked = std::mem::take(&mut log.corrections);
    let from = server_tick(&scene);
    run(&mut scene, &mut log, car, 300);
    let went = log.server[&server_tick(&scene)].position();
    let most = |all: &[(u64, f32)]| all.iter().fold(0.0f32, |m, c| m.max(c.1));
    println!(
        "turntable: parked {} corrections of {} m at most; driving {} of {} m, {:?} apart, to {went:?}",
        parked.len(),
        most(&parked),
        log.corrections.len(),
        most(&log.corrections),
        log.apart(from),
    );
    let rides = at(X, 1.0 + 2.0 * f64::from(HALF.y) + RIDE_M, 0.0);
    let off = went.relative_to(rides);
    // It is still on the deck, and got somewhere.
    assert!(off.y.abs() < 0.4 && off.length() > 10.0, "{off:?}");
    assert!(most(&parked) < 0.01 && most(&log.corrections) < 0.05);
}

const TRUCK: AssetId = AssetId(0x1_0000_0000_0000_0009);

/// Nine tonnes on tyres to match, its hull a flat bed.
fn heavy() -> VehicleDesc {
    let mut desc = cars::car();
    desc.chassis.mass_kg = 9000.0;
    desc.chassis.inertia = [30_000.0, 32_000.0, 8_000.0];
    desc.chassis.half_extents_m = [1.6, 0.6, 4.5];
    for axle in &mut desc.axles {
        axle.position[2] *= 2.5;
        axle.half_track_m = 1.4;
        axle.brake_torque_nm *= 7.0;
        axle.anti_roll_n_per_m *= 7.0;
        let wheel = &mut axle.wheel;
        wheel.suspension.spring_n_per_m *= 7.0;
        wheel.suspension.bump_damping *= 7.0;
        wheel.suspension.rebound_damping *= 7.0;
        wheel.suspension.bump_stop_n_per_m *= 7.0;
        wheel.tyre.nominal_load_n *= 7.0;
        wheel.tyre.longitudinal_stiffness *= 7.0;
        wheel.tyre.cornering_stiffness *= 7.0;
    }
    desc
}

/// A truck that the server simulates and that gives way under the car: its driver's client has
/// neither its springs nor what the car does to it.
#[test]
fn a_truck_carries_a_driver() {
    let setup = Setup {
        server: |world, reg, _| {
            truck_stage(world);
            let start = at(X, RIDE_M, 200.0);
            let mut spawn = VehicleSpawn::at(TRUCK, start);
            spawn.velocity.linear.z = -10.0;
            let truck = spawn_vehicle(world, &spawn).unwrap();
            make_networked_vehicle(world, truck, reg.class("vehicle").unwrap()).unwrap();
            spawn_car(
                world,
                reg,
                start.offset(Vec3::new(0.0, 0.6 + RIDE_M as f32, 0.0)),
                10.0,
            );
        },
        client: truck_stage,
        ..driving(|_, _| &["slot_0", "slot_2"])
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[1];
    own(&scene, 0, car);
    leave_pawn(&scene, 0);
    let mut log = Log::default();
    run(&mut scene, &mut log, car, 60);
    log.corrections.clear();
    let from = server_tick(&scene);
    // It speeds up, bends and brakes.
    let truck = vehicles(&mut scene.server_world.lock().unwrap())[0];
    for (seconds, throttle, steer, brake) in
        [(4, 0.6, 0.0, 0.0), (3, 0.2, 0.05, 0.0), (3, 0.0, 0.0, 0.3)]
    {
        let input = VehicleInput {
            throttle,
            steer,
            brake,
            ..VehicleInput::default()
        };
        scene
            .server_world
            .lock()
            .unwrap()
            .insert(truck, input)
            .unwrap();
        run(&mut scene, &mut log, car, seconds * 60);
    }
    report("truck", &log, from);
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    let height = log.server.last_key_value().unwrap().1.y - 100.0;
    assert!(height > 1.0, "it fell off: {height}");
    assert!(log.corrections.iter().all(|c| c.1 < 0.1));
}

fn truck_stage(world: &mut World) {
    stage(world);
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(TRUCK, VehicleModel::new(heavy()).unwrap());
}

fn report(what: &str, log: &Log, from: u64) {
    let (metres, degrees) = log.apart(from);
    let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
    println!(
        "{what}: {} corrections of {most} m at most, {metres} m and {degrees} degrees apart at \
         most: {:?}",
        log.corrections.len(),
        log.corrections
            .iter()
            .filter(|c| c.1 > 0.05)
            .collect::<Vec<_>>()
    );
}

/// Whether the worlds here are on the in-house step.
fn is_in_house() -> bool {
    PhysicsWorldDesc::default().in_house_step
}

/// Two drivers who meet: what each has to put right, and that both are where the server has them
/// half a second after they last touched.
///
/// On the in-house step two cars part slowly after a blow, and a client may see them touch once more
/// where the server does not: of 16 starts, 1 cm apart, 4 are then up to 0.15 m and 0.77 degrees out
/// half a second after the server's last touch, and none over 0.03 m and 0.06 degrees after a whole one.
fn collide(
    what: &str,
    server: fn(&mut World, &ReplicationRegistry, &[Entity]),
    script: fn(usize, u64) -> &'static [&'static str],
    frames: u64,
    most_m: f32,
) {
    let setup = Setup {
        server,
        ..driving(script)
    };
    let mut scene = Scene::with(2, clean(50.0), false, setup);
    scene.connect_and_own();
    let cars = vehicles(&mut scene.server_world.lock().unwrap());
    let mut logs = [Log::default(), Log::default()];
    for (i, car) in cars.iter().enumerate() {
        own(&scene, i, *car);
        leave_pawn(&scene, i);
    }
    let mut struck = Vec::new();
    for frame in 0..frames {
        logs[0].frame(&mut scene, 0, cars[0]);
        logs[1].look(&scene, 1, cars[1]);
        let w = scene.server_world.lock().unwrap();
        for event in w.events::<VehicleEvent>() {
            if let VehicleEvent::Impact {
                vehicle, impulse, ..
            } = event
                && *vehicle == cars[0]
            {
                struck.push((frame, *impulse));
            }
        }
    }
    let last = struck.last().expect("they never met").0;
    println!(
        "{what}: struck {:?} ... at {last}",
        &struck[..struck.len().min(4)]
    );
    for (i, log) in logs.iter().enumerate() {
        report(&format!("  driver {i}"), log, 0);
        assert!(log.corrections.iter().all(|c| c.1 < most_m), "{what} {i}");
    }
    assert!(last + 96 < frames, "still touching at {last}");
    for (i, log) in logs.iter().enumerate() {
        let checks: &[_] = match is_in_house() {
            true => &[(36, 0.2, 1.0), (66, 0.05, 0.5)],
            false => &[(36, 0.05, 0.5)],
        };
        for (after, most_m, most_degrees) in checks {
            let from = *log.server.keys().next().unwrap() + last + after;
            let (metres, degrees) = log.apart(from);
            println!("  driver {i}, {after} ticks after it: {metres} m, {degrees} degrees");
            assert!(
                metres < *most_m && degrees < *most_degrees,
                "{what} {i}, {after} ticks after"
            );
        }
    }
}

#[test]
fn two_racers_who_touch_agree_again() {
    collide(
        "side by side",
        |world, reg, _| {
            stage(world);
            for x in [30.0, 34.0] {
                spawn_car(world, reg, at(x, RIDE_M, 0.0), 0.0);
            }
        },
        |i, t| match (i, t) {
            // And away: where the other will be is a guess, and scraping along a centimetre apart
            // may be a touch to one of them.
            (0, 200..220) => &["slot_1", "aim"],
            (0, 240..) | (1, 330..) => &["slot_2"],
            (0, 120..135) => &["slot_1", "reload"],
            _ => &["slot_1"],
        },
        560,
        0.5,
    );
}

/// One leans on the other for a while at 15 m/s and more. Another's car that stood still in the
/// client's steps would hold up the car that brushes against it, by 0.27 m here on the backend's step.
///
/// Another's car is a wall to the client: the first touch gives its own car 1.07 m/s sideways, where the
/// server's shares the blow and gets 0.58. The backend's step finds that touch two ticks late, so less is wrong
/// by the server's answer: over 16 starts, 1 cm apart, 0.18 m at the most, and 0.28 on the in-house step (NETC-60).
#[test]
fn a_racer_who_leans_on_another_is_not_stopped() {
    collide(
        "leaning",
        |world, reg, _| {
            stage(world);
            for x in [30.0, 32.6] {
                spawn_car(world, reg, at(x, RIDE_M, 0.0), 15.0);
            }
        },
        |i, t| match (i, t) {
            (0, 60..90 | 110..125) => &["slot_1", "reload"],
            (0, 200..230) => &["slot_1", "aim"],
            (0, 240..) | (1, 330..) => &["slot_2"],
            _ => &["slot_1"],
        },
        500,
        if is_in_house() { 0.3 } else { 0.2 },
    );
}

#[test]
fn a_driver_struck_from_behind_agrees_again() {
    collide(
        "from behind",
        |world, reg, _| {
            stage(world);
            spawn_car(world, reg, at(30.0, RIDE_M, 0.0), 0.0);
            spawn_car(world, reg, at(30.3, RIDE_M, 30.0), 0.0);
        },
        |i, t| match (i, t) {
            (0, _) => &[],
            (_, 0..230) => &["slot_1"],
            _ => &["slot_2"],
        },
        560,
        2.0,
    );
}

/// One close behind the other at 20 m/s and more: the one ahead is, by the newest that its follower
/// has heard of it, where the follower is. That is no touch.
#[test]
fn a_driver_close_behind_another_is_not_held_up() {
    let setup = Setup {
        server: |world, reg, _| {
            stage(world);
            for z in [200.0, 206.0] {
                spawn_car(world, reg, at(30.0, RIDE_M, z), 0.0);
            }
        },
        ..driving(|_, _| &["slot_1"])
    };
    let mut scene = Scene::with(2, clean(50.0), false, setup);
    scene.connect_and_own();
    let cars = vehicles(&mut scene.server_world.lock().unwrap());
    let mut logs = [Log::default(), Log::default()];
    for (i, car) in cars.iter().enumerate() {
        own(&scene, i, *car);
        leave_pawn(&scene, i);
    }
    for _ in 0..420 {
        logs[0].frame(&mut scene, 0, cars[0]);
        logs[1].look(&scene, 1, cars[1]);
    }
    for (i, log) in logs.iter().enumerate() {
        report(&format!("in line, {i}"), log, 0);
        let end = log.server.last_key_value().unwrap().1;
        assert!(end.linear().z < -20.0, "{end:?}");
        assert!(log.corrections.iter().all(|c| c.1 < 0.05));
    }
}

/// How often the driver's client stopped another's car, close behind, at one of its own bodies. The
/// driver's pawn goes with the car it drives, and sits in it or not.
fn stopped_behind(seated: bool) -> u64 {
    let setup = Setup {
        server: |world, reg, _| {
            stage(world);
            for z in [0.0, 5.0] {
                spawn_car(world, reg, at(30.0, RIDE_M, z), 20.0);
            }
        },
        ..driving(|_, _| &["slot_1"])
    };
    let mut scene = Scene::with(2, clean(50.0), false, setup);
    scene.connect_and_own();
    let cars = vehicles(&mut scene.server_world.lock().unwrap());
    let mut log = Log::default();
    for (i, car) in cars.iter().enumerate() {
        own(&scene, i, *car);
    }
    let mut met = 0;
    for frame in 0..180 {
        {
            let mut w = scene.server_world.lock().unwrap();
            let pawn = scene.pawns[0];
            let _ = w.remove::<Collider>(pawn);
            let _ = w.remove::<RigidBody>(pawn);
            let place = w.get::<NetVehicle>(cars[0]).unwrap().position().0;
            let mut m = *w.get::<NetPawn>(pawn).unwrap();
            (m.x, m.y, m.z) = (place.x as f32, place.y as f32, place.z as f32);
            w.insert(pawn, m).unwrap();
        }
        if let (true, Some(pawn), Some(car)) = (seated, scene.own_pawn(0), here(&scene, 0, cars[0]))
        {
            let mut w = scene.clients[0].world.lock().unwrap();
            let seat = SocketAttach::SocketName("seat".into());
            w.insert(pawn, RiderSeat::new(car, seat)).unwrap();
        }
        log.frame(&mut scene, 0, cars[0]);
        if frame == 60 {
            met = times_stopped(&scene);
        }
    }
    times_stopped(&scene) - met
}

fn times_stopped(scene: &Scene) -> u64 {
    scene.clients[0]
        .netcode
        .inspect(|p, _, _| p.proxy_lead_stats().met)
        .unwrap()
}

/// Whoever sits in a vehicle is met with it, and not as one who stands on the road.
#[test]
fn a_seated_driver_does_not_stop_the_car_behind() {
    let (stands, sits) = (stopped_behind(false), stopped_behind(true));
    println!("{stands} times by a pawn that stands there, {sits} by one that sits");
    assert!(stands > 0);
    assert_eq!(sits, 0);
}

/// Traffic's cars (POP-13): the server drives a car without a body along a path, and a client
/// sees it go.
#[test]
fn a_car_on_a_path_is_seen() {
    const SPEED: f32 = 13.9;
    let setup = Setup {
        server: |world, reg, _| {
            stage(world);
            // Straight on, a corner of 8 m as at a junction, and on.
            let mut points: Vec<WorldPos> =
                (0..=80).map(|k| at(X, 0.0, 80.0 - f64::from(k))).collect();
            for k in 1..=12 {
                let turned = std::f32::consts::FRAC_PI_2 * k as f32 / 12.0;
                let (across, along) = (1.0 - det::cos(turned), det::sin(turned));
                points.push(at(
                    X + f64::from(8.0 * across),
                    0.0,
                    -f64::from(8.0 * along),
                ));
            }
            points.extend((1..=100).map(|k| at(X + 8.0 + f64::from(k), 0.0, -8.0)));
            let spawn = VehicleSpawn {
                fidelity: Fidelity::Kinematic,
                ..VehicleSpawn::at(CAR, points[0])
            };
            let car = spawn_vehicle(world, &spawn).unwrap();
            let path = KinematicPath::new(&points, SPEED).unwrap();
            world.insert(car, path.starting_at(3.0)).unwrap();
            make_networked_vehicle(world, car, reg.class("vehicle").unwrap()).unwrap();
        },
        ..driving(|_, _| &[])
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    let mut log = Log::default();
    let (mut worst, mut looks, mut went) = (0.0f64, 0, 0.0f64);
    let mut last: Option<WorldPos> = None;
    let mut look = |scene: &mut Scene, log: &mut Log| -> Option<WorldPos> {
        log.frame(scene, 0, car);
        let e = here(scene, 0, car)?;
        let w = scene.clients[0].world.lock().unwrap();
        let shown = w.resource::<InterpolationClock>().unwrap().render_tick()?;
        let drawn = drawn_transform(&w, e)?.position;
        let (before, after) = (shown.floor() as u64, shown.ceil() as u64);
        let (a, b) = (log.server.get(&before)?, log.server.get(&after)?);
        let part = (shown - shown.floor()) as f32;
        let was = a.position();
        let was = was.offset(b.position().relative_to(was) * part);
        worst = worst.max(drawn.distance(was));
        looks += 1;
        Some(drawn)
    };
    for _ in 0..420 {
        if let Some(now) = look(&mut scene, &mut log) {
            went += last.map_or(0.0, |last| last.distance(now));
            last = Some(now);
        }
    }
    // The control: a server that stops it.
    let speed = |scene: &Scene, mps: f32| {
        let mut w = scene.server_world.lock().unwrap();
        w.get_mut::<KinematicPath>(car).unwrap().speed_mps = mps;
    };
    speed(&scene, 0.0);
    for _ in 0..60 {
        last = look(&mut scene, &mut log).or(last);
    }
    let stood = last.unwrap();
    for _ in 0..60 {
        last = look(&mut scene, &mut log).or(last);
    }
    println!("seen to go {went:.1} m in {looks} looks, {worst:.4} m off at most");
    assert!(looks > 400 && went > 80.0, "{looks} {went}");
    assert!(worst < 0.5, "{worst}");
    assert!(stood.distance(last.unwrap()) < 0.01);
    assert!(log.client.is_empty(), "nobody predicts it");
    assert!(log.corrections.is_empty());
}

/// Where the path of the car below begins. It goes along -z, as the driver behind it does.
const STANDS_Z: f64 = -6.1;

/// A car of the traffic that stands on its path, with a body or without.
fn standing(world: &mut World, reg: &ReplicationRegistry, solid: bool) {
    let points = [at(30.0, 0.0, STANDS_Z), at(30.0, 0.0, STANDS_Z - 100.0)];
    let spawn = VehicleSpawn {
        fidelity: Fidelity::Kinematic,
        ..VehicleSpawn::at(CAR, points[0])
    };
    let car = spawn_vehicle(world, &spawn).unwrap();
    let path = KinematicPath::new(&points, 0.0).unwrap();
    world.insert(car, path.starting_at(3.0)).unwrap();
    make_networked_vehicle(world, car, reg.class("vehicle").unwrap()).unwrap();
    if solid {
        give_path_body(world, car).unwrap();
    }
}

fn no_overlap(what: &str, deepest: f32, late: usize, solid: bool) {
    println!("{what}, body {solid}: {deepest} m deep, {late} late corrections over 5 cm");
    if solid {
        assert!(deepest <= 0.05 && late <= 3, "{what}");
    } else {
        assert!(late > 3, "{what}: the control agrees too");
    }
}

/// A player's car against one of the traffic (POP-28) at 5 m/s, the throttle held for 3 s.
fn drives_at_a_standing_car(solid: bool) {
    let setup = Setup {
        server: if solid {
            |world, reg, _| {
                stage(world);
                spawn_car(world, reg, at(30.0, RIDE_M, 0.0), 0.0);
                standing(world, reg, true);
            }
        } else {
            |world, reg, _| {
                stage(world);
                spawn_car(world, reg, at(30.0, RIDE_M, 0.0), 0.0);
                standing(world, reg, false);
            }
        },
        ..driving(|_, _| &["slot_1"])
    };
    let (mut scene, mine, mut log) = drive_alone(clean(50.0), setup);
    let other = vehicles(&mut scene.server_world.lock().unwrap())[1];
    let mut others = Log::default();
    let mut met = None;
    for _ in 0..600 {
        log.frame(&mut scene, 0, mine);
        others.look(&scene, 0, other);
        let (&tick, state) = log.server.last_key_value().unwrap();
        let fast = log.server.get(&(tick - 1)).unwrap_or(state).linear().z;
        if met.is_none() && gap(state, &others.server[&tick]) < 0.03 {
            met = Some((tick, fast));
        }
        if met.is_some_and(|(first, _)| tick >= first + 180) {
            break;
        }
    }
    let (first, fast) = met.expect("they never met");
    println!("met at {fast} m/s");
    assert!((-6.0..-4.0).contains(&fast), "{fast}");
    let stands = others.server[&first];
    let deepest = |log: &BTreeMap<u64, NetVehicle>| {
        let after = log.range(first..);
        after.fold(0.0f32, |m, (_, now)| m.max(-gap(now, &stands)))
    };
    let deepest = deepest(&log.server).max(deepest(&log.client));
    let late = log.corrections.iter();
    let late = late.filter(|c| c.0 > first + 30 && c.1 > 0.05).count();
    no_overlap("a car", deepest, late, solid);
    if solid {
        let ends = log.server.last_key_value().unwrap().1.linear();
        assert!(ends.length() < 0.2, "{ends:?}");
    }
}

/// From the nose of one car to the tail of the other in the same lane.
fn gap(behind: &NetVehicle, ahead: &NetVehicle) -> f32 {
    let length = 2.0 * cars::car().chassis.half_extents_m[2];
    behind.position().relative_to(ahead.position()).z - length
}

#[test]
fn a_driver_stops_at_a_car_of_the_traffic() {
    drives_at_a_standing_car(true);
    drives_at_a_standing_car(false);
}

/// A player's car into one of the traffic that stands, at 14 m/s and 50 and 100 ms there and back.
/// The server lets that one go before they touch, as population does (POP-29); the driver's client
/// learns of it after the blow.
#[test]
fn a_driver_who_strikes_traffic_agrees_again() {
    // One who brakes 0.2 s after the blow, and one who keeps the throttle down and pushes it on.
    let brakes = |_, t: u64| -> &'static [&'static str] {
        if t < 186 {
            &["slot_1"]
        } else {
            &["slot_2"]
        }
    };
    let cases: [(f32, bool); 4] = [(25.0, false), (50.0, false), (25.0, true), (50.0, true)];
    for (ms, pushes) in cases {
        let setup = Setup {
            server: |world, reg, _| {
                stage(world);
                spawn_car(world, reg, at(30.0, RIDE_M, 20.0), 0.0);
                standing(world, reg, true);
            },
            ..driving(if pushes { |_, _| &["slot_1"] } else { brakes })
        };
        let (mut scene, mine, mut log) = drive_alone(clean(ms), setup);
        let other = vehicles(&mut scene.server_world.lock().unwrap())[1];
        let mut met = None;
        for _ in 0..900 {
            log.frame(&mut scene, 0, mine);
            let mut world = scene.server_world.lock().unwrap();
            let state = |e| *world.get::<NetVehicle>(e).unwrap();
            let (own, theirs) = (state(mine), state(other));
            let mps = own.linear().length();
            if met.is_none() && gap(&own, &theirs) < 0.1 + mps * 2.0 / 60.0 {
                let stops = VehicleInput {
                    brake: 1.0,
                    ..VehicleInput::default()
                };
                leave_path(&mut world, other, stops).unwrap();
                met = Some((log.server.len(), mps, theirs.position()));
            }
            if met.is_some_and(|(at, ..)| log.server.len() > at + 300) {
                break;
            }
        }
        let (count, mps, stood) = met.expect("they never met");
        let first = *log.server.keys().nth(count - 1).unwrap();
        let world = scene.server_world.lock().unwrap();
        let now = world.get::<NetVehicle>(other).unwrap().position();
        let thrown = now.distance(stood);
        let (off_m, off_deg) = log.apart(first + 60);
        println!(
            "{ms} ms, pushes {pushes}: met at {mps} m/s, thrown {thrown} m; {} m apart in the first second, then \
             {off_m} m and {off_deg} degrees",
            log.apart(first).0
        );
        assert!((13.0..15.0).contains(&mps), "{mps}");
        assert!(thrown > 1.0, "{thrown}");
        if pushes {
            // For as long as they push, their own car is a little ahead of the server's.
            let later = log.apart(first + 180).0;
            println!("{later} m when it stands");
            assert!(off_m < 0.1 && later < 0.05, "{ms} ms: {off_m} m, {later} m");
        } else {
            assert!(off_m < 0.05, "{ms} ms: {off_m} m");
        }
    }
}

/// Somebody on foot walks against its tail for 3 s and more.
fn walks_at_a_standing_car(solid: bool) {
    let setup = Setup {
        place: Some(|_| (at(30.0, 0.0, -2.0), 0.0)),
        server: if solid {
            |world, reg, _| {
                stage(world);
                standing(world, reg, true);
            }
        } else {
            |world, reg, _| {
                stage(world);
                standing(world, reg, false);
            }
        },
        ..driving(|_, _| &["move_forward"])
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    scene.connect_and_own();
    let other = vehicles(&mut scene.server_world.lock().unwrap())[0];
    let half = f64::from(cars::car().chassis.half_extents_m[2]);
    let (mut met, mut deepest, mut late) = (None, 0.0f64, 0);
    let mut before = scene.rollbacks(0);
    for frame in 0..420 {
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        let tail = w.get::<NetVehicle>(other).unwrap().position().0.z + half;
        let there = w.get::<NetPawn>(scene.pawns[0]).unwrap().z;
        drop(w);
        let own = scene.own_pawn(0).unwrap();
        let mine = scene.clients[0].netcode.inspect(|p, _, _| {
            let tick = p.newest_tick().unwrap_or(0);
            let z = p.predicted_at::<NetPawn>(own, tick).map(|pawn| pawn.z);
            (z, p.last_report().max_position_error_m)
        });
        let (mine, size) = mine.unwrap();
        let nearest = there.min(mine.unwrap_or(there));
        let into = tail + 0.3 - f64::from(nearest);
        if met.is_none() && into > -0.1 {
            met = Some(frame);
        }
        deepest = deepest.max(into);
        let now = scene.rollbacks(0);
        let after = met.is_some_and(|met| frame > met + 30);
        late += usize::from(now != before && size > 0.05 && after);
        before = now;
    }
    assert!(met.is_some_and(|met| met < 240), "{met:?}");
    no_overlap("somebody on foot", deepest as f32, late, solid);
}

#[test]
fn somebody_on_foot_stops_at_a_car_of_the_traffic() {
    walks_at_a_standing_car(true);
    walks_at_a_standing_car(false);
}
