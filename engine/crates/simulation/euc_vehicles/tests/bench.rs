//! The vehicles' own costs (vehicles spec, Performance budgets). Run with
//! `cargo test --release -p euc_vehicles --test bench -- --ignored --nocapture`.

// A bench times itself by the wall clock.
#![allow(clippy::disallowed_methods)]

mod support;

use std::time::Instant;

use euc_physics::{PhysicsSnapshotFilter, PhysicsWorld};
use euc_vehicles::{examples, Fidelity, VehicleInput, VehicleNetState, Wheels};
use euc_verify_harness::bench::{exclusive, record, sample_count};
use support::*;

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
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Rolling, 15.0);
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
    let mut drive = car();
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
