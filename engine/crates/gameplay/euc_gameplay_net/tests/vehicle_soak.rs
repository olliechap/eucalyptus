//! VEH-17: eight players among 24 other cars, and what it costs to send.
//!
//! `EUC_VEHICLE_SOAK_S` sets how long it runs; the suite runs a short one.
//! `EUC_VEHICLE_SOAK_KBPS` sets the server's budget for a client; 64 is more than all of it takes.

#[path = "common/cars.rs"]
mod cars;
mod common;

use cars::*;
use common::*;
use euc_ecs::{Entity, With, World};
use euc_gameplay_net::NetVehicle;
use euc_math::Vec3;
use euc_netcode::{InterpolationBuffer, Predicted};
use euc_replication::ReplicationRegistry;
use euc_vehicles::{VehicleEvent, VehicleInput, VehicleModel, VehicleModels};

const PLAYERS: usize = 8;
const LANES: usize = 8;
const ROWS: usize = 4;
/// `repl.budget_kbps_avg` for a game of so many cars, in KB a second. The rest of what may go to a
/// client is its headers and what else a game sends.
const BUDGET_KBPS: u64 = 24;
/// How long after the server's present a car's newest state on a client may be, at most: the class
/// is sent twice a second at its slowest, and the way there takes 3 ticks.
const STALE_TICKS: u64 = 33;

fn road(world: &mut World) {
    slab(world, at(0.0, -1.0, 0.0), Vec3::new(500.0, 1.0, 4000.0));
    slab(world, at(0.0, 9.0, 0.0), Vec3::new(20.0, 1.0, 20.0));
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(cars::car()).unwrap());
}

/// Eight lanes of four: the second row is the players'.
fn traffic(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    road(world);
    for row in 0..ROWS {
        for lane in 0..LANES {
            let place = at(40.0 + 8.0 * lane as f64, RIDE_M, 25.0 * row as f64);
            spawn_car(world, reg, place, 15.0);
        }
    }
}

/// Weaving along at some 15 to 20 m/s, each in its own time.
fn weave(i: usize, t: u64) -> &'static [&'static str] {
    let t = t + 37 * i as u64;
    let on = t % 60 < 18;
    match (on, t % 90) {
        (true, 0..5 | 50..55) => &["slot_1", "aim"],
        (true, 25..30 | 75..80) => &["slot_1", "reload"],
        (true, _) => &["slot_1"],
        (false, 0..5 | 50..55) => &["aim"],
        (false, 25..30 | 75..80) => &["reload"],
        (false, _) => &[],
    }
}

/// The 24 that no player drives: they keep up with the players, and steer a little.
fn go_along(scene: &Scene, others: &[Entity], frame: u64) {
    let mut w = scene.server_world.lock().unwrap();
    for (i, car) in others.iter().enumerate() {
        let speed = w.get::<NetVehicle>(*car).unwrap().linear().length();
        let input = VehicleInput {
            throttle: ((17.0 - speed) * 0.3).clamp(0.0, 1.0),
            steer: 0.03 * ((frame as f32) * 0.05 + i as f32).sin(),
            ..VehicleInput::default()
        };
        w.insert(*car, input).unwrap();
    }
}

#[test]
fn eight_players_among_24_other_cars() {
    let from_env = |name: &str| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok());
    let seconds = from_env("EUC_VEHICLE_SOAK_S").unwrap_or(4);
    let budget = from_env("EUC_VEHICLE_SOAK_KBPS").unwrap_or(BUDGET_KBPS) as u32;
    let setup = Setup {
        server: traffic,
        client: road,
        ..driving(weave)
    };
    let link = Link {
        latency_ms: 40.0,
        loss: 0.01,
    };
    let mut scene = Scene::with(PLAYERS, link, false, setup);
    scene
        .replication
        .lock()
        .unwrap()
        .set_budget_kbps(budget, budget * 4 / 3);
    scene.connect_and_own();
    let all = vehicles(&mut scene.server_world.lock().unwrap());
    let players = all[LANES..LANES + PLAYERS].to_vec();
    let others: Vec<Entity> = all
        .iter()
        .copied()
        .filter(|car| !players.contains(car))
        .collect();
    for (i, car) in players.iter().enumerate() {
        own(&scene, i, *car);
        leave_pawn(&scene, i);
    }
    for frame in 0..120 {
        go_along(&scene, &others, frame);
        scene.frame();
    }
    let mut logs: Vec<Log> = (0..PLAYERS).map(|_| Log::default()).collect();
    for (i, log) in logs.iter_mut().enumerate() {
        log.look(&scene, i, players[i]);
        log.corrections.clear();
    }
    let (mut replicated, mut wire, mut most, mut stalest) =
        ([0u64; PLAYERS], [0u64; PLAYERS], 0, 0);
    let mut struck = [0; PLAYERS];
    for frame in 0..seconds * 60 {
        go_along(&scene, &others, frame + 120);
        scene.frame();
        for (i, log) in logs.iter_mut().enumerate() {
            log.look(&scene, i, players[i]);
        }
        for event in scene.server_world.lock().unwrap().events::<VehicleEvent>() {
            if let VehicleEvent::Impact { vehicle, .. } = event
                && let Some(i) = players.iter().position(|car| car == vehicle)
            {
                struck[i] += 1;
            }
        }
        if frame % 60 != 59 {
            continue;
        }
        let now = server_tick(&scene);
        for i in 0..PLAYERS {
            let conn = scene.conn(i).unwrap();
            let sent = scene
                .replication
                .lock()
                .unwrap()
                .client_stats(conn)
                .unwrap();
            replicated[i] += u64::from(sent.bytes_per_s);
            let bytes = scene
                .server_endpoint
                .lock()
                .unwrap()
                .connections()
                .find(|c| c.id() == conn)
                .unwrap()
                .stats()
                .send_bytes_per_sec;
            wire[i] += u64::from(bytes);
            most = most.max(bytes);
            let mut w = scene.clients[i].world.lock().unwrap();
            assert_eq!(
                w.query_filtered::<Entity, With<Predicted>>()
                    .iter(&w)
                    .filter(|e| w.get::<NetVehicle>(*e).is_some())
                    .count(),
                1
            );
            let mut seen = 0;
            for buffer in w.query::<&InterpolationBuffer<NetVehicle>>().iter(&w) {
                let Some(newest) = buffer.newest_tick() else {
                    continue;
                };
                seen += 1;
                stalest = stalest.max(now.saturating_sub(newest));
            }
            assert!(seen >= all.len() - 1, "client {i} has {seen}");
            if frame + 60 >= seconds * 60 && i == 0 {
                println!(
                    "{:?}\n{:?}",
                    sent.bytes_by_component, sent.budget_saturation
                );
            }
        }
    }
    let per = |sum: &[u64]| sum.iter().max().unwrap() / seconds;
    println!(
        "{seconds} s: replication {} B/s, wire {} B/s for the client with the most, {most} B/s in \
         its worst second; the oldest state {stalest} ticks",
        per(&replicated),
        per(&wire)
    );
    for (i, log) in logs.iter().enumerate() {
        let most = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
        println!(
            "  driver {i}: {:.0} corrections a minute, {:.0} of more than 5 cm, {most} m at most, {:?} \
             apart, struck for {} ticks",
            log.corrections.len() as f32 * 60.0 / seconds as f32,
            log.corrections.iter().filter(|c| c.1 > 0.05).count() as f32 * 60.0 / seconds as f32,
            log.apart(0),
            struck[i]
        );
    }
    assert!(per(&wire) < 32 * 1024, "{wire:?}");
    assert!(stalest <= STALE_TICKS, "{stalest}");
}
