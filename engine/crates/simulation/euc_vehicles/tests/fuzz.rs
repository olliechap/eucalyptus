//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

mod support;

use euc_memory::CountingAllocator;
use euc_vehicles::{
    examples, DamageEffects, VehicleDamage, VehicleDamageNetState, VehicleDesc, VehicleInput,
    VehicleModel, VehicleNetState,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use support::{Drive, Ground, DT};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

#[test]
fn fuzz_decoders() {
    // The cooked form of every example vehicle (a car, a motorbike, a cart, a boat).
    let seeds: Vec<Vec<u8>> = examples::ALL
        .iter()
        .map(|(_, text)| VehicleDesc::from_ron(text).unwrap().to_binary())
        .collect();
    for seed in &seeds {
        assert!(VehicleDesc::from_binary(seed).is_ok());
    }
    // A net state is unpacked on whatever model the client has, so on all of them.
    let models: Vec<VehicleModel> = examples::ALL
        .iter()
        .map(|(_, text)| VehicleModel::new(VehicleDesc::from_ron(text).unwrap()).unwrap())
        .collect();
    let mut states: Vec<Vec<u8>> = vec![Vec::new()];
    VehicleNetState::default().to_bytes(&mut states[0]);
    for (ground, brake) in [(Ground::Slabs, 0.0), (Ground::Ice, 1.0)] {
        let mut drive = Drive::new(&examples::car().unwrap(), ground, 15.0);
        let input = VehicleInput {
            throttle: 1.0,
            brake,
            steer: 0.3,
            ..VehicleInput::default()
        };
        for _ in 0..12 {
            drive.step(input);
            let mut bytes = Vec::new();
            drive.net_state().to_bytes(&mut bytes);
            states.push(bytes);
        }
    }
    let mut damages = Vec::new();
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 15.0);
    drive.step(VehicleInput::default());
    let parts = ["steering", "engine", "tyre_rear_left", "fuel_tank"];
    for part in [None].into_iter().chain(parts.map(Some)) {
        if let Some(part) = part {
            drive.hurt(part, if part == "steering" { 0.4 } else { 1.0 });
        }
        let mut bytes = Vec::new();
        VehicleDamageNetState::pack(&drive.damage()).to_bytes(&mut bytes);
        damages.push(bytes);
    }
    let car = drive.model.clone();
    let chassis = Drive::new(&examples::car().unwrap(), Ground::Slabs, 0.0).chassis();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("vehicle_net_state", states, move |bytes| {
            round_trip(bytes, VehicleNetState::from_bytes, |state| {
                let mut out = Vec::new();
                state.to_bytes(&mut out);
                out
            });
            if let Ok(state) = VehicleNetState::from_bytes(bytes) {
                for model in &models {
                    let Ok(wheels) = state.unpack(model, &chassis, DT) else {
                        continue;
                    };
                    assert!(wheels.drivetrain().engine_rad_s.is_finite());
                    assert!(wheels.states().iter().all(|w| w.spin_rad_s.is_finite()
                        && w.deflection_m.iter().all(|d| d.is_finite())));
                }
            }
        }))
        .target(Target::new(
            "vehicle_damage_net_state",
            damages,
            move |bytes| {
                let read = |bytes: &[u8]| VehicleDamageNetState::from_bytes(bytes, &car);
                round_trip(bytes, read, |state| {
                    let mut out = Vec::new();
                    state.to_bytes(&mut out);
                    out
                });
                if let Ok(state) = read(bytes) {
                    let damage: VehicleDamage = state.unpack(&car).unwrap();
                    let effects = DamageEffects::of(car.desc(), &damage);
                    assert!((0.0..=1.0).contains(&effects.engine()));
                    assert!((0.0..=1.0).contains(&effects.steering()));
                }
            },
        ))
        .target(Target::new("vehicle_desc", seeds, |bytes| {
            round_trip(bytes, VehicleDesc::from_binary, VehicleDesc::to_binary);
            if let Ok(desc) = VehicleDesc::from_binary(bytes) {
                let _ = desc.wheel_count();
            }
        }))
        .run_or_panic();
}
