//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! The cell cook's entity input and the HLOD step's recipe are decoded too, but only by their
//! own cook steps from bytes the same cook wrote; they are not reachable without a cook graph.

use euc_asset_db::{AssetId, ContentHash};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_world::CellId;
use euc_world_cook::{HlodCookRecord, HlodStepRecord};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// Records: no steps, and steps with and without children.
fn records() -> Vec<Vec<u8>> {
    let hash = |b: u8| ContentHash([b; 32]);
    let leaf = CellId::new(1, 2, 4, 0).unwrap();
    let rich = HlodCookRecord {
        world: AssetId(0x77),
        steps: vec![
            HlodStepRecord {
                cell: leaf,
                impostors: false,
                recipe: hash(1),
                children: vec![],
                output: hash(2),
                cache_hit: false,
            },
            HlodStepRecord {
                cell: CellId::new(2, 1, 2, 0).unwrap(),
                impostors: true,
                recipe: hash(3),
                children: vec![(leaf, hash(2)), (CellId::new(1, 3, 4, 0).unwrap(), hash(5))],
                output: hash(4),
                cache_hit: false,
            },
        ],
    };
    vec![HlodCookRecord::default().encode(), rich.encode()]
}

#[test]
fn fuzz_decoders() {
    let seeds = records();
    for seed in &seeds {
        assert!(HlodCookRecord::decode(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("world_hlod_cook_record", seeds, |bytes| {
            round_trip(bytes, HlodCookRecord::decode, HlodCookRecord::encode);
        }))
        .run_or_panic();
}
