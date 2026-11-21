//! WPART-11 (done sweep, reviews/done-sweep/batch13-ruling-b.md B6): what expanding a cell's
//! level instances keeps is bounded by its input, however often nesting places a level, and
//! each level is parsed once. Its own test binary without libtest's harness, so nothing else allocates while the counting
//! allocator counts.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_reflect::{Patch, PatchOp, Path, Value};
use euc_world::{expand_instances, InstanceList, InstanceTransform};
use euc_world_cook::{InstanceDesc, InstanceListBuilder, InstanceOverride, LevelBuilder};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The bytes of each override's patch value.
const PATCH_BYTES: usize = 16 * 1024;

/// The records in each level of the chain.
const FAN: u64 = 16;

fn level_asset(n: u128) -> AssetId {
    AssetId(0x3000 + n)
}

/// An instance of `level` with one override that sets a 16 KiB string.
fn placed(guid: u64, level: AssetId) -> InstanceDesc {
    InstanceDesc {
        guid,
        level,
        transform: InstanceTransform::at(WorldPos(DVec3::new(guid as f64, 0.0, 0.0))),
        overrides: vec![InstanceOverride {
            path: vec![1],
            type_path: "game::Sign".to_string(),
            patch: Patch::new(vec![PatchOp::Set {
                path: Path::root().field("text"),
                value: Value::Str("x".repeat(PATCH_BYTES)),
            }]),
        }],
    }
}

fn main() {
    // Levels 1 to 3 each place the next 16 times, each placement with its override; level 4
    // is empty. The cell places level 1 once: 4,369 instances, as deep as nesting goes, and
    // 4,369 overrides from 49 in the input.
    let mut levels: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    levels.insert(level_asset(4), LevelBuilder::new().finish().unwrap());
    for n in 1..=3u128 {
        let mut level = LevelBuilder::new();
        for guid in 1..=FAN {
            level.instances.add(placed(guid, level_asset(n + 1)));
        }
        levels.insert(level_asset(n), level.finish().unwrap());
    }
    let mut list = InstanceListBuilder::new();
    list.add(placed(0xA00, level_asset(1)));
    let list = list.finish().unwrap();
    let input: usize = list.len() + levels.values().map(Vec::len).sum::<usize>();
    let parsed = InstanceList::parse(&list).unwrap();
    let lookup = |asset: AssetId| levels.get(&asset).map(Vec::as_slice);

    let before = GLOBAL.report();
    let expansion = expand_instances(&parsed, &lookup).unwrap();
    let after = GLOBAL.report();
    let kept = after.live_bytes.saturating_sub(before.live_bytes) as usize;
    let allocations = (after.allocations - before.allocations) as usize;

    assert_eq!(expansion.instances.len(), 1 + 16 + 256 + 4096);
    let overrides: usize = expansion.overrides.values().map(Vec::len).sum();
    assert_eq!(overrides, 1 + 16 + 256 + 4096);
    // A decoded copy of each override for every instance would keep 4,369 × 16 KiB, about
    // 70 MB, from about 0.8 MB of input. Shared, each of the 49 is kept once: the bound is the
    // input's bytes twice over, plus 256 bytes for each instance and each override placed.
    let bound = 2 * input + 256 * (expansion.instances.len() + overrides);
    assert!(
        kept <= bound,
        "the expansion keeps {kept} bytes from {input} bytes of input (bound {bound})"
    );
    // Each level is parsed once: parsing one again for each instance of it would allocate its
    // records and check-decode its overrides each time, over ten allocations an instance.
    let placed = expansion.instances.len() + overrides;
    assert!(
        allocations <= 2 * placed,
        "{allocations} allocations for {placed} instances and overrides placed"
    );
    println!(
        "instance_alloc: ok, {kept} bytes kept from {input} bytes of input (bound {bound}), \
         {allocations} allocations (bound {})",
        2 * placed
    );
}
