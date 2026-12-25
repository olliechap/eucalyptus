//! The vehicles' own costs (vehicles spec, Performance budgets). Run with
//! `cargo test --release -p euc_vehicles --test bench -- --ignored --nocapture`.

// A bench times itself by the wall clock.
#![allow(clippy::disallowed_methods)]

mod support;
#[path = "support/traffic.rs"]
mod traffic;

use std::time::Instant;

use euc_physics::{PhysicsSnapshotFilter, PhysicsWorld, SYNC_IN};
use euc_vehicles::{
    examples, predict_vehicle, vehicle_capabilities, Fidelity, VehicleInput, VehicleLodStats,
    VehicleNetState, Wheels, CHASSIS, FOLLOW, LOD, SIMULATE, TELEMETRY,
};
use euc_verify_harness::bench::{exclusive, record, sample_count};
use support::*;
use traffic::Traffic;

/// Ticks a client runs again after a correction.
const TICKS: usize = 16;
const ROUNDS: usize = 64;

fn driven(tick: usize) -> VehicleInput {
    VehicleInput {
        throttle: 0.6,
        steer: 0.2 * (tick as f32 * 0.05).sin(),
        ..VehicleInput::default()
    }
}

/// The example car on rolling ground, two seconds into a drive.
fn car() -> Drive {
    car_on(Ground::Rolling)
}

fn car_on(ground: Ground) -> Drive {
    let mut drive = Drive::new(&examples::car().unwrap(), ground, 15.0);
    for tick in 0..120 {
        drive.step(driven(tick));
    }
    drive
}

/// Microseconds that one of `count` runs of `body` takes, `sample_count` times.
fn time(count: usize, mut body: impl FnMut()) -> Vec<f64> {
    body();
    (0..sample_count())
        .map(|_| {
            let start = Instant::now();
            for _ in 0..count {
                body();
            }
            1e6 * start.elapsed().as_secs_f64() / count as f64
        })
        .collect()
}

/// For a bench that holds [`exclusive`].
fn step(bench: &str, fidelity: Fidelity) {
    step_on(car(), bench, fidelity);
}

fn step_on(mut drive: Drive, bench: &str, fidelity: Fidelity) {
    drive.fidelity(fidelity);
    drive.step(driven(120));
    let wheels = drive.wheels();
    let samples = time(1000, || {
        let mut wheels = wheels;
        std::hint::black_box(drive.step_alone(&driven(121), &mut wheels));
    });
    record(bench, "µs", &samples);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_full() {
    let _alone = exclusive();
    step("euc_vehicles::bench_car_full", Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_reduced() {
    let _alone = exclusive();
    step("euc_vehicles::bench_car_reduced", Fidelity::Reduced);
}

/// The motorbike with its rider, at the same speed.
fn motorbike() -> Drive {
    let mut drive = Drive::new(&examples::motorbike().unwrap(), Ground::Rolling, 15.0);
    for tick in 0..120 {
        drive.step(driven(tick));
    }
    drive
}

#[test]
#[ignore = "a benchmark"]
fn bench_motorbike_full() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_motorbike_full";
    step_on(motorbike(), bench, Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_motorbike_reduced() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_motorbike_reduced";
    step_on(motorbike(), bench, Fidelity::Reduced);
}

/// Two seconds of a car's path in 60 steps of two ticks, and in 120 of one; and what it can do.
#[test]
#[ignore = "a benchmark"]
fn bench_predict_path() {
    let _alone = exclusive();
    let drive = car();
    let mut path = Vec::with_capacity(120);
    for (bench, inputs, ticks) in [
        ("euc_vehicles::bench_predict_path", 60, 2),
        ("euc_vehicles::bench_predict_path_every_tick", 120, 1),
    ] {
        let inputs = vec![driven(121); inputs];
        let samples = time(100, || {
            let found = predict_vehicle(&drive.world, drive.vehicle, &inputs, ticks, &mut path);
            assert!(std::hint::black_box(found));
        });
        record(bench, "µs", &samples);
    }
    let samples = time(100, || {
        std::hint::black_box(vehicle_capabilities(&drive.world, drive.vehicle));
    });
    record("euc_vehicles::bench_capabilities", "µs", &samples);
}

/// The same with every wheel on a body that moves, against [`bench_car_level`].
#[test]
#[ignore = "a benchmark"]
fn bench_car_moving_ground() {
    let _alone = exclusive();
    let drive = car_on(Ground::Loose);
    assert!((0..4).all(|w| drive.wheels().stood_on(w).is_some()));
    let bench = "euc_vehicles::bench_car_moving_ground";
    step_on(drive, bench, Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_level() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_car_level";
    step_on(car_on(Ground::Slabs), bench, Fidelity::Full);
}

/// A step with a bent steering, a worn engine and a burst tyre, against [`bench_car_full`].
#[test]
#[ignore = "a benchmark"]
fn bench_car_damaged() {
    let _alone = exclusive();
    let mut drive = car();
    drive.step(driven(120));
    for (part, share) in [("steering", 0.5), ("engine", 0.5), ("tyre_rear_left", 1.0)] {
        drive.hurt(part, share);
    }
    for _ in 0..60 {
        drive.step(driven(121));
    }
    let wheels = drive.wheels();
    let samples = time(1000, || {
        let mut wheels = wheels;
        std::hint::black_box(drive.step_alone(&driven(121), &mut wheels));
    });
    record("euc_vehicles::bench_car_damaged", "µs", &samples);
}

/// A correction: the body put back, the wheels unpacked and 16 ticks run again. The step's own
/// part is printed apart from physics' (`step_subset`, whose cost is physics' to bring down).
#[test]
#[ignore = "a benchmark"]
fn bench_vehicle_resim() {
    let _alone = exclusive();
    let mut drive = car();
    let body = drive.body();
    let filter = PhysicsSnapshotFilter::only([body]);
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let saved = physics.snapshot_filtered(&filter).unwrap();
    let (chassis, net) = (drive.chassis(), drive.net_state());

    let model = drive.model.clone();
    let unpacked = || net.unpack(&model, &chassis, DT).unwrap();
    let whole = time(ROUNDS, || {
        drive.restore(&saved, unpacked());
        for tick in 0..TICKS {
            drive.resimulate(&driven(120 + tick));
        }
    });
    record("euc_vehicles::bench_vehicle_resim", "µs", &whole);

    // The same steps over the same places, without physics between them.
    drive.restore(&saved, unpacked());
    let mut places: Vec<Wheels> = Vec::new();
    let mut poses = Vec::new();
    for tick in 0..TICKS {
        places.push(drive.wheels());
        poses.push(drive.chassis());
        drive.resimulate(&driven(120 + tick));
    }
    let own = time(ROUNDS, || {
        for (tick, (wheels, chassis)) in places.iter().zip(&poses).enumerate() {
            let mut wheels = *wheels;
            let forces = drive.step_from(&driven(120 + tick), chassis, &mut wheels);
            std::hint::black_box(forces);
        }
    });
    let wheels = drive.wheels();
    let packing = time(1000, || {
        let net = VehicleNetState::pack(&model, &chassis, DT, std::hint::black_box(&wheels));
        std::hint::black_box(net.unpack(&model, &chassis, DT)).unwrap();
    });
    let median = |samples: &[f64]| {
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted[sorted.len() / 2]
    };
    let (whole, own) = (median(&whole), median(&own));
    println!(
        "{TICKS} ticks: {whole:.1} us, of which vehicle steps {own:.1} us and physics {:.1} us; \
         a state packed and unpacked: {:.2} us",
        whole - own,
        median(&packing)
    );
}

/// The vehicles' systems.
const SYSTEMS: [&str; 5] = [LOD, CHASSIS, FOLLOW, SIMULATE, TELEMETRY];

/// Runs a tick and says how many microseconds each of `systems` took.
fn tick<const N: usize>(traffic: &mut Traffic, z: f32, systems: [&str; N]) -> [f64; N] {
    let taken = |traffic: &Traffic| {
        let timings = traffic.world.system_timings();
        systems.map(|own| timings.iter().find(|(name, _)| *name == own).unwrap().1)
    };
    let before = taken(traffic);
    traffic.tick(z);
    let after = taken(traffic);
    std::array::from_fn(|i| (after[i] - before[i]) as f64 / 1000.0)
}

/// 150 cars in ten lanes round a player: 32 Full, 60 Reduced and 58 Kinematic. Three quarters of
/// the time the player drives along with them; then they jump up and down the road, and vehicles
/// get and lose bodies as fast as `vehicles.max_lod_changes_per_tick` lets them.
fn traffic(mesh: bool, workers: usize) {
    const CARS: usize = 150;
    let mut traffic = Traffic::new(CARS, mesh, workers);
    let settings = traffic.settings();
    (settings.max_full, settings.max_reduced) = (32, 60);
    let most = settings.max_lod_changes_per_tick;
    let middle = |tick| Traffic::middle(CARS / 10, tick);
    let stats = |t: &Traffic| *t.world.resource::<VehicleLodStats>().unwrap();
    for tick in 0..240 {
        traffic.tick(middle(tick));
    }
    assert!(traffic.is_split(), "{:?}", stats(&traffic));
    let (mut along, mut parts) = (Vec::new(), [0.0; 5]);
    for at in 240..600 {
        let took = tick(&mut traffic, middle(at), SYSTEMS);
        along.push(took.iter().sum());
        for (part, took) in parts.iter_mut().zip(took) {
            *part += took / 360.0;
        }
    }
    let calm = traffic.steps_every_other_tick();
    let (mut jumping, mut changing) = (Vec::new(), Vec::new());
    for at in 600..840 {
        let jump = if at / 40 % 2 == 0 { 120.0 } else { -120.0 };
        let took = tick(&mut traffic, middle(at) + jump, SYSTEMS).iter().sum();
        jumping.push(took);
        if stats(&traffic).changes == most {
            changing.push(took);
        }
    }
    assert!(changing.len() > 20, "{} ticks of changes", changing.len());
    let ground = if mesh { "mesh" } else { "height field" };
    println!(
        "{CARS} cars on a {ground}, {workers} workers; {calm} of 60 Reduced step every other tick:"
    );
    for (what, samples) in [
        ("driving along", &along),
        ("jumping", &jumping),
        ("ticks of the most changes", &changing),
    ] {
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share) as usize];
        println!(
            "  {what} ({}): mean {:.0} us, median {:.0}, 99 in 100 within {:.0}, worst {:.0} (the {}th)",
            sorted.len(),
            sorted.iter().sum::<f64>() / sorted.len() as f64,
            at(0.5),
            at(0.99),
            at(1.0),
            samples.iter().position(|&took| took == at(1.0)).unwrap(),
        );
    }
    println!("  mean of {SYSTEMS:?} driving along: {parts:.1?} us");
    if !mesh && workers == 4 {
        record("euc_vehicles::bench_traffic_150", "µs", &along);
    }
}

#[test]
#[ignore = "a benchmark"]
fn bench_traffic_150() {
    let _alone = exclusive();
    for (mesh, workers) in [(false, 1), (true, 1), (false, 4), (true, 4)] {
        traffic(mesh, workers);
    }
}

/// What following its path costs a vehicle a tick.
#[test]
#[ignore = "a benchmark"]
fn bench_car_kinematic() {
    let _alone = exclusive();
    let mut traffic = Traffic::new(150, false, 0);
    traffic.settings().max_full = 0;
    traffic.settings().max_reduced = 0;
    let samples: Vec<f64> = (0..600)
        .map(|_| {
            let [follow] = tick(&mut traffic, 0.0, [FOLLOW]);
            follow / 150.0
        })
        .collect();
    record("euc_vehicles::bench_car_kinematic", "µs", &samples);
}

/// What a tick that gives one car its body costs over the tick before it, physics' making of the
/// body included.
#[test]
#[ignore = "a benchmark"]
fn bench_promote() {
    let _alone = exclusive();
    let mut traffic = Traffic::new(1, false, 0);
    let mut samples = Vec::new();
    let mut before = 0.0;
    for at in 0..1200 {
        // Near for a while, then far for a while.
        let z = if at / 40 % 2 == 0 { 0.0 } else { 5000.0 };
        let took = tick(&mut traffic, z, [LOD, CHASSIS, SYNC_IN]);
        let now: f64 = took.iter().sum();
        let stats = traffic.world.resource::<VehicleLodStats>().unwrap();
        if stats.changes == 1 && stats.kinematic == 0 {
            samples.push((now - before).max(0.0));
        }
        before = now;
    }
    record("euc_vehicles::bench_promote", "µs", &samples);
}
