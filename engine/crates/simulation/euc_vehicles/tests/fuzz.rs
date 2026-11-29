//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_vehicles::{examples, VehicleDesc};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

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
    Fuzzer::new(Some(PROBE))
        .target(Target::new("vehicle_desc", seeds, |bytes| {
            round_trip(bytes, VehicleDesc::from_binary, VehicleDesc::to_binary);
            if let Ok(desc) = VehicleDesc::from_binary(bytes) {
                let _ = desc.wheel_count();
            }
        }))
        .run_or_panic();
}
