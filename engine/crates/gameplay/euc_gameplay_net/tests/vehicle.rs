//! VEH-17: a vehicle that a player drives over the network, on a server and its clients.

#[path = "common/cars.rs"]
mod cars;
mod common;

use cars::*;
use common::*;
use euc_ecs::World;
use euc_gameplay_net::{repair_networked_vehicle, NetVehicle, NetVehicleStats};
use euc_math::Vec3;
use euc_physics::{PhysicsWorld, WorldTransform};
use euc_transport::NetCodec;
use euc_vehicles::{
    damage_vehicle, DamageComponentId, VehicleDamage, VehicleEvent, VehicleInput, VehicleModel,
    VehicleNetState, VehicleTelemetry, Wheels,
};

/// A drive that nothing disturbs is predicted as the server has it, from
/// each of 12 states that its driver starts in. Only as the car brakes to a stop may both catch its tyres a tick apart, and are together again
/// on the next.
#[test]
fn a_driver_is_not_corrected_on_a_clean_link() {
    let mut stops = 0;
    for later in 0..12 {
        let mut scene = Scene::with(1, clean(50.0), false, driving(drive));
        scene.connect_and_own();
        let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
        scene.frames(later);
        own(&scene, 0, car);
        let mut log = Log::default();
        for _ in 0..30 {
            log.frame(&mut scene, 0, car);
        }
        let from = server_tick(&scene);
        log.corrections.clear();
        for _ in 0..560 {
            log.frame(&mut scene, 0, car);
        }
        let (metres, degrees) = log.apart(from);
        let went = log.server[&server_tick(&scene)].position();
        println!(
            "{later} later: {metres} m, {degrees} degrees, went to {went:?}, {:?}, {:?}",
            log.corrections,
            stats(&scene, 0)
        );
        assert_eq!(stats(&scene, 0).started, 1);
        assert!(went.0.z < -30.0, "it did not drive: {went:?}");
        // The first tick on which it goes backwards: its tyres spring back.
        let stop = log
            .server
            .range(from + 60..)
            .find(|(_, car)| car.chassis().linear.z > 0.0)
            .map(|(tick, _)| *tick);
        let stop = stop.expect("it stops");
        for (tick, size) in &log.corrections {
            let at_the_stop = (stop..stop + 30).contains(tick);
            assert!(at_the_stop && *size < 0.005, "{:?}", log.corrections);
        }
        assert!(log.corrections.len() <= 1, "{:?}", log.corrections);
        stops += log.corrections.len();
        assert!(metres < 0.01 && degrees < 0.1);
    }
    println!("{stops} of 12 are corrected as they stop");
}

/// Its car sleeps on the server while the driver does nothing, and drives off when asked to.
#[test]
fn a_driver_who_waits_is_not_corrected() {
    fn wait(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            0..60 => &["slot_1"],
            60..180 => &["slot_2"],
            180..420 => &[],
            _ => &["slot_1"],
        }
    }
    let mut scene = Scene::with(1, clean(50.0), false, driving(wait));
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    own(&scene, 0, car);
    let mut log = Log::default();
    let (mut slept, mut from) = (0, 0);
    for frame in 0..600 {
        log.frame(&mut scene, 0, car);
        if frame == 30 {
            from = server_tick(&scene);
            log.corrections.clear();
        }
        let w = scene.server_world.lock().unwrap();
        let physics = w.resource::<PhysicsWorld>().unwrap();
        let body = physics.body_of(car).unwrap();
        slept += usize::from(physics.is_sleeping(body) == Some(true));
    }
    let (metres, degrees) = log.apart(from);
    println!("slept {slept} ticks, {metres} m, {degrees} degrees apart");
    assert!(slept > 100, "{slept}");
    assert!(log.corrections.is_empty(), "{:?}", log.corrections);
    assert!(metres < 0.01 && degrees < 0.1);
    let w = scene.server_world.lock().unwrap();
    assert!(w.get::<NetVehicle>(car).unwrap().chassis().linear.length() > 3.0);
}

/// 100 ms there and back with 2 % of all packets lost: what is lost is only made up for.
#[test]
fn a_lossy_link_never_corrects_a_driver_far() {
    let link = Link {
        latency_ms: 50.0,
        loss: 0.02,
    };
    let (mut scene, car, mut log) = drive_alone(link, driving(drive));
    run(&mut scene, &mut log, car, 590);
    let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
    println!(
        "{} corrections in {:.1} s, {most} m at most: {:?}",
        log.corrections.len(),
        590.0 / 60.0,
        log.corrections
    );
    assert!(most <= 0.05, "{:?}", log.corrections);
}

/// A client whose physics take the other step (`physics.backend`) is refused, and told for which setting (NETC-59). When it was
/// let in it drove, and was put right by up to 2 cm two or three times in ten seconds.
#[test]
fn a_client_on_the_other_step_is_refused_by_name() {
    let setup = Setup {
        client_on_other_step: true,
        ..driving(drive)
    };
    let mut scene = Scene::with(1, clean(50.0), false, setup);
    let why = scene.try_connect_and_own().unwrap_err();
    println!("{why}");
    let core = scene.clients[0].replication.lock().unwrap();
    let differs = core.setting_mismatch().expect("no setting is named");
    println!("{differs:?}");
    assert_eq!(differs.name, "physics.backend");
    let mut both = [&*differs.local, &*differs.remote];
    both.sort_unstable();
    assert_eq!(both, ["engine", "rapier"]);
    drop(core);
    assert!(scene.conn(0).is_none(), "it is still connected");
}

/// Drives off, brakes to a stand, backs, stands and drives off again: by the brake (INPUT-10), and
/// by the gear button at the same speeds.
#[test]
fn a_brake_that_backs_is_predicted_as_the_server_has_it() {
    fn by_the_brake(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            0..120 => &["slot_1"],
            120..360 => &["slot_2"],
            _ => &["slot_1"],
        }
    }
    fn by_the_button(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            0..120 => &["slot_1"],
            // Neutral, and reverse.
            200..204 | 206..210 => &["slot_2", "crouch"],
            120..225 => &["slot_2"],
            225..360 => &["slot_1"],
            430..434 => &["slot_2", "fire"],
            360..450 => &["slot_2"],
            _ => &["slot_1"],
        }
    }
    for loss in [0.0, 0.02] {
        let went = [
            (by_the_brake as fn(_, _) -> _, true),
            (by_the_button, false),
        ];
        let [brake, button] = went.map(|(script, backs)| {
            let link = Link {
                loss,
                ..clean(50.0)
            };
            let setup = euc_gameplay_net::harness::Setup {
                backs,
                ..driving(script)
            };
            let (mut scene, car, mut log) = drive_alone(link, setup);
            run(&mut scene, &mut log, car, 30);
            log.corrections.clear();
            let from = server_tick(&scene);
            run(&mut scene, &mut log, car, 560);
            // How fast it went backwards, and how fast it goes at the end.
            let along = |car: &NetVehicle| car.chassis().linear.z;
            let back = log.server.values().map(along).fold(0.0, f32::max);
            let end = along(&log.server[&server_tick(&scene)]);
            assert!(back > 2.0 && end < -2.0, "{backs}: {back}, {end}");
            let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
            println!(
                "{backs}: {:?}, apart {:?}",
                log.corrections,
                log.apart(from)
            );
            (log.corrections.len(), most)
        });
        if loss == 0.0 {
            assert_eq!(brake.0, 0, "{brake:?}, {button:?}");
        } else {
            assert!(
                brake.0 <= button.0 && brake.1 <= 0.05,
                "{brake:?}, {button:?}"
            );
        }
    }
}

/// The same on two wheels (VEH-10): the client's rider does what the server's does.
#[test]
fn a_lossy_link_never_corrects_a_rider_far() {
    let link = Link {
        latency_ms: 50.0,
        loss: 0.02,
    };
    let (mut scene, bike, mut log) = drive_alone(link, riding(drive));
    log.frame(&mut scene, 0, bike);
    let from = log.server[&server_tick(&scene)].position();
    let mut leant = 0.0f32;
    for _ in 0..589 {
        log.frame(&mut scene, 0, bike);
        let world = scene.server_world.lock().unwrap();
        leant = leant.max(world.get::<VehicleTelemetry>(bike).unwrap().lean_rad.abs());
    }
    let went = log.server[&server_tick(&scene)].position();
    let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
    println!(
        "leant {leant} rad, went {:?}; {} corrections, {most} m at most: {:?}",
        went.relative_to(from),
        log.corrections.len(),
        log.corrections
    );
    assert!(went.relative_to(from).length() > 30.0 && leant > 0.3);
    assert!(most <= 0.05, "{:?}", log.corrections);
}

/// A fall that only the server knows the reason of reaches the rider's client, which hears of it
/// once.
#[test]
fn a_rider_learns_of_a_fall() {
    let (mut scene, bike, mut log) = drive_alone(clean(50.0), riding(drive));
    run(&mut scene, &mut log, bike, 60);
    {
        let mut world = scene.server_world.lock().unwrap();
        let physics = world.resource_mut::<PhysicsWorld>().unwrap();
        let body = physics.body_of(bike).unwrap();
        let (at, _) = physics.body_pose(body).unwrap();
        let above = at.offset(Vec3::Y * 0.4);
        physics
            .apply_impulse(body, Vec3::X * 1000.0, above)
            .unwrap();
    }
    let mine = here(&scene, 0, bike).unwrap();
    let mut heard = [0; 2];
    for _ in 0..240 {
        log.frame(&mut scene, 0, bike);
        for (heard, world) in heard
            .iter_mut()
            .zip([&scene.server_world, &scene.clients[0].world])
        {
            let world = world.lock().unwrap();
            let fell = |e: &&VehicleEvent| matches!(e, VehicleEvent::RiderEjected { .. });
            *heard += world.events::<VehicleEvent>().filter(fell).count();
        }
    }
    let world = scene.clients[0].world.lock().unwrap();
    println!("heard {heard:?}, {:?}", log.corrections);
    assert!(world.get::<Wheels>(mine).unwrap().has_fallen());
    assert!(world.get::<VehicleTelemetry>(mine).unwrap().fallen);
    assert_eq!(heard, [1, 1]);
}

/// The driver's pawn is pushed, so the client simulates the ticks since again, the vehicle's too.
/// Nothing of the vehicle's has changed, and it goes the same way to the last bit.
#[test]
fn a_vehicle_simulated_again_repeats_bit_for_bit() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(drive));
    run(&mut scene, &mut log, car, 150);
    let (before, unpacked) = (scene.rollbacks(0), stats(&scene, 0).unpacked);
    let pawn = scene.pawns[0];
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut m = w.get::<euc_gameplay_net::NetPawn>(pawn).copied().unwrap();
        m.x += 0.5;
        w.insert(pawn, m).unwrap();
    }
    let e = here(&scene, 0, car).unwrap();
    let mut again = 0;
    for _ in 0..30 {
        let had = scene.rollbacks(0);
        log.frame(&mut scene, 0, car);
        if scene.rollbacks(0) == had {
            continue;
        }
        let kept: Vec<(u64, NetVehicle)> = scene.clients[0]
            .netcode
            .inspect(|p, _, _| {
                let from = p.history_from().unwrap();
                let to = p.newest_tick().unwrap();
                (from..to)
                    .filter_map(|t| Some((t, p.predicted_at::<NetVehicle>(e, t)?)))
                    .collect()
            })
            .unwrap();
        for (tick, state) in kept {
            if let Some(first) = log.client.get(&tick) {
                assert_eq!(*first, state, "tick {tick}");
                again += 1;
            }
        }
    }
    assert!(scene.rollbacks(0) > before, "the pawn was not corrected");
    assert!(again > 10, "{again}");
    assert_eq!(
        stats(&scene, 0).unpacked,
        unpacked,
        "it left the exact wheels"
    );
}

/// The chassis alone is put elsewhere: the wheels must not read the move as slip.
#[test]
fn a_correction_of_the_chassis_alone_does_not_jolt_the_wheels() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(|_, _| &["slot_1"]));
    run(&mut scene, &mut log, car, 150);
    log.corrections.clear();
    shove(&scene, car, Vec3::new(0.4, 0.0, 0.0), Vec3::ZERO);
    run(&mut scene, &mut log, car, 60);
    println!("{:?}", log.corrections);
    assert!(!log.corrections.is_empty());
    assert!(log.corrections[0].1 > 0.35 && log.corrections[0].1 < 0.45);
    assert!(log.corrections[1..].iter().all(|c| c.1 < 0.05));
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    assert!(apart.0 < 0.02 && apart.1 < 0.2, "{apart:?}");
}

/// The server moves it and says so: no correction is counted.
#[test]
fn a_vehicle_that_is_placed_elsewhere_is_no_correction() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(|_, _| &["slot_1"]));
    run(&mut scene, &mut log, car, 120);
    log.corrections.clear();
    let had = totals(&scene, 0);
    {
        let mut w = scene.server_world.lock().unwrap();
        let place = euc_physics::WorldTransform::at(at(-60.0, RIDE_M, 40.0));
        let velocity = euc_physics::Velocity {
            linear: Vec3::new(0.0, 0.0, -20.0),
            angular: Vec3::ZERO,
        };
        euc_gameplay_net::place_networked_vehicle(&mut w, car, place, velocity).unwrap();
    }
    run(&mut scene, &mut log, car, 60);
    let now = totals(&scene, 0);
    println!("{:?} {:?}", log.corrections, stats(&scene, 0));
    assert_eq!(now.teleports, had.teleports + 1);
    assert!(
        log.corrections.iter().all(|c| c.1 < 0.05),
        "{:?}",
        log.corrections
    );
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
    assert!(log.server.last_key_value().unwrap().1.x < -50.0);
}

/// A tyre bursts on the server. The driver's client takes it up at its tick and both drive on alike.
#[test]
fn a_burst_reaches_the_driver_at_its_tick() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(|_, _| &["slot_1"]));
    run(&mut scene, &mut log, car, 150);
    let e = here(&scene, 0, car).unwrap();
    damage_vehicle(
        &mut scene.server_world.lock().unwrap(),
        car,
        DamageComponentId(1),
        1000.0,
        None,
    )
    .unwrap();
    let mut heard = 0;
    for _ in 0..90 {
        log.frame(&mut scene, 0, car);
        let w = scene.clients[0].world.lock().unwrap();
        heard += w
            .read_events::<VehicleEvent>()
            .iter()
            .filter(
                |event| matches!(event, VehicleEvent::TyreBurst { vehicle, .. } if *vehicle == e),
            )
            .count();
    }
    println!("{:?}", log.corrections);
    assert_eq!(heard, 1);
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
    let (mine, theirs) = (
        scene.clients[0]
            .world
            .lock()
            .unwrap()
            .get::<VehicleDamage>(e)
            .copied(),
        scene
            .server_world
            .lock()
            .unwrap()
            .get::<VehicleDamage>(car)
            .copied(),
    );
    assert!(mine.is_some() && !theirs.unwrap().is_whole());
    assert!(!mine.unwrap().is_whole());
}

/// A burst tyre is mended as the car drives on: it is stood on its wheels, which is no correction.
#[test]
fn a_repair_is_no_correction() {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(|_, _| &["slot_1"]));
    run(&mut scene, &mut log, car, 90);
    {
        let mut w = scene.server_world.lock().unwrap();
        damage_vehicle(&mut w, car, DamageComponentId(1), 1000.0, None).unwrap();
    }
    run(&mut scene, &mut log, car, 90);
    log.corrections.clear();
    let had = totals(&scene, 0).teleports;
    repair_networked_vehicle(&mut scene.server_world.lock().unwrap(), car).unwrap();
    run(&mut scene, &mut log, car, 60);
    assert_eq!(totals(&scene, 0).teleports, had + 1);
    assert!(log.corrections.is_empty(), "{:?}", log.corrections);
    let e = here(&scene, 0, car).unwrap();
    {
        let w = scene.clients[0].world.lock().unwrap();
        assert!(w.get::<VehicleDamage>(e).unwrap().is_whole());
    }
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("{apart:?}");
    assert!(apart.0 < 0.05 && apart.1 < 0.5, "{apart:?}");
}

/// Further out than its place can be sent: counted, and others see it at the edge.
#[test]
fn a_vehicle_out_of_reach_is_seen_at_the_edge() {
    let setup = Setup {
        server: |world, reg, _| {
            stage(world);
            slab(world, at(8100.0, -1.0, 0.0), Vec3::new(400.0, 1.0, 400.0));
            for x in [8050.0, 8300.0] {
                spawn_car(world, reg, at(x, RIDE_M, 0.0), 0.0);
            }
        },
        client: |world| {
            stage(world);
            slab(world, at(8100.0, -1.0, 0.0), Vec3::new(400.0, 1.0, 400.0));
        },
        ..driving(|_, _| &[])
    };
    let (mut scene, near, _) = drive_alone(clean(50.0), setup);
    leave_pawn(&scene, 0);
    let far = vehicles(&mut scene.server_world.lock().unwrap())[1];
    assert_ne!(near, far);
    scene.frames(120);
    let counted = {
        let w = scene.server_world.lock().unwrap();
        w.resource::<NetVehicleStats>().unwrap().out_of_reach
    };
    assert!(counted >= 120, "{counted}");
    let e = here(&scene, 0, far).expect("it is near enough to be seen");
    let w = scene.clients[0].world.lock().unwrap();
    let x = w.get::<NetVehicle>(e).unwrap().x;
    assert!((8191.0..=8192.0).contains(&x), "{x}");
}

/// How many impacts the driver's client hears of when it drives into a wall, with its ticks
/// simulated again every so often or not, and how far it was corrected.
fn into_the_wall(pushed: bool) -> (usize, usize, u64, f32) {
    fn wall(world: &mut World) {
        stage(world);
        slab(world, at(30.0, 2.0, -60.0), Vec3::new(20.0, 2.0, 1.0));
    }
    let setup = Setup {
        server: |world, reg, _| {
            wall(world);
            spawn_car(world, reg, at(30.0, RIDE_M, 0.0), 0.0);
        },
        client: wall,
        ..driving(|_, t| if t < 260 { &["slot_1"] } else { &["slot_2"] })
    };
    let (mut scene, car, mut log) = drive_alone(clean(50.0), setup);
    run(&mut scene, &mut log, car, 30);
    let e = here(&scene, 0, car).unwrap();
    // The crash itself: what the car does as it settles against the wall is far softer.
    let impacts = |w: &World, of| {
        w.read_events::<VehicleEvent>()
            .iter()
            .filter(|event| match event {
                VehicleEvent::Impact {
                    vehicle, impulse, ..
                } if *vehicle == of => *impulse > 5_000.0,
                _ => false,
            })
            .count()
    };
    let (mut mine, mut theirs) = (0, 0);
    let before = scene.rollbacks(0);
    for frame in 0..400 {
        if pushed && frame % 6 == 0 {
            let mut w = scene.server_world.lock().unwrap();
            let pawn = scene.pawns[0];
            let mut m = *w.get::<euc_gameplay_net::NetPawn>(pawn).unwrap();
            m.x += if frame % 12 == 0 { 0.5 } else { -0.5 };
            w.insert(pawn, m).unwrap();
        }
        log.frame(&mut scene, 0, car);
        mine += impacts(&scene.clients[0].world.lock().unwrap(), e);
        theirs += impacts(&scene.server_world.lock().unwrap(), car);
    }
    let again = scene.rollbacks(0) - before;
    let apart = now_apart(&mut scene, &mut log, 0, car);
    println!("pushed {pushed}: {mine} and {theirs} impacts, {again} times again, {apart:?}");
    assert!(
        log.server.last_key_value().unwrap().1.z < -45.0,
        "it never came to the wall"
    );
    (mine, theirs, again, apart.0)
}

/// A crash is heard once, however often its tick is simulated again.
#[test]
fn a_crash_simulated_again_is_heard_once() {
    let (mine, theirs, _, apart) = into_the_wall(false);
    assert!(mine > 0 && mine == theirs, "{mine}, {theirs}");
    assert!(apart < 0.05, "{apart}");
    let (pushed, theirs, again, apart) = into_the_wall(true);
    assert!(again > 40, "{again}");
    assert_eq!(pushed, theirs);
    assert!(apart < 0.05, "{apart}");
}

/// VEH-08's drift with the chassis rounded too, over a second of hard driving. A player who takes a
/// vehicle over goes on from one rounded state, and from then on gets it exact: 5 cm and 0.5
/// degrees. One that is rounded on every tick, as nobody's is, goes 6 cm and 0.7 degrees astray:
/// within the module spec's hard limit of 10 cm, and over its target.
#[test]
fn a_second_from_a_rounded_chassis_hardly_drifts() {
    const APART_M: f32 = 8.0;
    let setup = Setup {
        server: |world, reg, _| {
            stage(world);
            for i in 0..3 {
                let x = 64.0 + f64::from(APART_M) * f64::from(i);
                spawn_car(world, reg, at(x, RIDE_M, 0.0), 20.0);
            }
        },
        ..driving(drive)
    };
    let mut scene = Scene::with(1, clean(0.0), false, setup);
    let cars = vehicles(&mut scene.server_world.lock().unwrap());
    let model = VehicleModel::new(car()).unwrap();
    // The one rounded once a second, and the one rounded on every tick.
    let mut worst = [(0.0f32, 0.0f32); 2];
    for tick in 0..480 {
        let hard = VehicleInput {
            throttle: if tick % 120 < 90 { 1.0 } else { 0.0 },
            brake: if tick % 120 < 90 { 0.0 } else { 0.8 },
            steer: [0.0, 0.5, -0.5][tick / 40 % 3],
            ..VehicleInput::default()
        };
        for car in &cars {
            let mut w = scene.server_world.lock().unwrap();
            w.insert(*car, hard).unwrap();
        }
        scene.frame();
        let mut w = scene.server_world.lock().unwrap();
        let whole = *w.get::<NetVehicle>(cars[0]).unwrap();
        for (i, &rounded) in cars[1..].iter().enumerate() {
            let mut state = *w.get::<NetVehicle>(rounded).unwrap();
            let mut wheels = *w.get::<Wheels>(rounded).unwrap();
            if tick % 60 == 59 {
                // How far it went astray, and from the same state on.
                let mut aside = whole;
                aside.x += APART_M * (i + 1) as f32;
                let apart = difference(&aside, &state);
                println!(
                    "{i}, to tick {tick}: {:.1} mm, {:.3} degrees",
                    1e3 * apart.0,
                    apart.1
                );
                worst[i] = (worst[i].0.max(apart.0), worst[i].1.max(apart.1));
                let exact = *w.get::<Wheels>(cars[0]).unwrap();
                wheels = VehicleNetState::pack(&model, &whole.chassis(), DT, &exact)
                    .unpack(&model, &aside.chassis(), DT)
                    .unwrap();
                state = aside;
            } else if i == 0 {
                continue;
            }
            let sent = sent(&state);
            let net = VehicleNetState::pack(&model, &state.chassis(), DT, &wheels);
            let wheels = net.unpack(&model, &sent.chassis(), DT).unwrap();
            w.insert(rounded, wheels).unwrap();
            put(&mut w, rounded, &sent);
        }
    }
    assert!(worst[0].0 < 0.05 && worst[0].1 < 0.5, "{worst:?}");
    assert!(worst[1].0 < 0.10 && worst[1].1 < 1.0, "{worst:?}");
}

/// A chassis as those get it who do not drive it.
fn sent(state: &NetVehicle) -> NetVehicle {
    let mut bytes = [0u8; 64];
    let mut out = euc_transport::BitWriter::new(&mut bytes);
    state.encode(&mut out).unwrap();
    out.finish();
    let sent = NetVehicle::decode(&mut euc_transport::BitReader::new(&bytes)).unwrap();
    assert_ne!(sent, *state);
    sent
}

const DT: f32 = 1.0 / 60.0;

/// The server's body of a vehicle, put into a state.
fn put(w: &mut World, vehicle: euc_ecs::Entity, state: &NetVehicle) {
    let chassis = state.chassis();
    let physics = w.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(vehicle).unwrap();
    physics
        .teleport_body(body, chassis.position, chassis.rotation)
        .unwrap();
    physics
        .set_velocity(body, chassis.linear, chassis.angular)
        .unwrap();
    *w.get_mut::<WorldTransform>(vehicle).unwrap() = WorldTransform {
        position: chassis.position,
        rotation: chassis.rotation,
    };
}

/// What another player's client shows of a vehicle: its engine, gear, wheels and lights are the
/// driver's, a moment ago.
#[test]
fn another_player_sees_and_hears_the_drive() {
    let mut scene = Scene::with(
        2,
        clean(50.0),
        false,
        driving(|i, _| if i == 0 { &["slot_1"] } else { &[] }),
    );
    scene.connect_and_own();
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    own(&scene, 0, car);
    let mut then = std::collections::VecDeque::new();
    let mut turned = 0;
    for frame in 0..300 {
        scene.frame();
        let theirs = *scene
            .server_world
            .lock()
            .unwrap()
            .get::<VehicleTelemetry>(car)
            .unwrap();
        then.push_back(theirs);
        if then.len() > 20 {
            then.pop_front();
        }
        let Some(e) = here(&scene, 1, car) else {
            continue;
        };
        let w = scene.clients[1].world.lock().unwrap();
        let Some(shown) = w.get::<VehicleTelemetry>(e).copied().filter(|_| frame > 60) else {
            continue;
        };
        assert_eq!(shown.wheels().len(), 4);
        assert!(!shown.airborne);
        // Within what the server had over the last third of a second.
        let any = |ok: &dyn Fn(&VehicleTelemetry) -> bool| then.iter().any(ok);
        assert!(
            any(&|t| t.gear == shown.gear),
            "{frame}: gear {}",
            shown.gear
        );
        assert!(
            any(&|t| (t.engine_rpm - shown.engine_rpm).abs() < 150.0),
            "{frame}: {} rpm, {:?}",
            shown.engine_rpm,
            then.iter().map(|t| t.engine_rpm).collect::<Vec<_>>()
        );
        assert!(any(&|t| (t.speed_mps - shown.speed_mps).abs() < 0.5));
        turned += u32::from(shown.throttle > 0.9);
    }
    assert!(turned > 200, "{turned}");
}

/// A driver whose pawn and vehicle are both predicted, and the tick 15 before the newest.
fn window() -> (Scene, u64) {
    let (mut scene, car, mut log) = drive_alone(clean(50.0), driving(drive));
    run(&mut scene, &mut log, car, 200);
    assert!(scene.own_pawn(0).is_some());
    let from = scene.clients[0].netcode.newest_tick().unwrap() - 15;
    (scene, from)
}

/// The module spec's worst case for a client: `euc_netcode`'s `bench_resim_window` with a real pawn
/// and a real vehicle. 0.8 ms, 1.5 ms at the most.
#[test]
#[ignore = "a benchmark"]
fn bench_resim_window_with_a_vehicle() {
    let _alone = euc_verify_harness::bench::exclusive();
    let (scene, from) = window();
    scene.clients[0]
        .netcode
        .inspect(|p, w, history| {
            assert_eq!(p.resimulate(w, history, from), Some(15));
            euc_verify_harness::bench::measure("euc_gameplay_net::resim_window_vehicle", || {
                std::hint::black_box(p.resimulate(w, history, from));
            });
        })
        .unwrap();
}

/// All of a window simulated again, a hundred times over: each time to the same bit.
#[test]
fn a_window_simulated_again_ends_where_it_did() {
    let (scene, from) = window();
    let e = vehicles(&mut scene.clients[0].world.lock().unwrap())[0];
    scene.clients[0]
        .netcode
        .inspect(|p, w, history| {
            let states = |p: &euc_netcode::PredictionClient| -> Vec<_> {
                (from..from + 15)
                    .map(|t| p.predicted_at::<NetVehicle>(e, t))
                    .collect()
            };
            let first = states(p);
            assert!(first.iter().all(Option::is_some));
            for _ in 0..100 {
                assert_eq!(p.resimulate(w, history, from), Some(15));
                assert_eq!(states(p), first);
            }
        })
        .unwrap();
}
