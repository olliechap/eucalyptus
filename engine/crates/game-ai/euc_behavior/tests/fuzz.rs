//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_behavior::*;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const GUARD: &str = include_str!("../examples/neutral.brain.ron");
const CIVILIAN: &str = include_str!("../examples/civilian.brain.ron");
const SMALL: &str =
    r#"(version: 1, name: "small", trees: [("t", Task(name: "wait", params: {"ticks": Num(1)}))])"#;

fn brain(text: &str) -> BrainAsset {
    BrainAsset::cook(
        &BrainAssetDef::from_ron(text).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap()
}

fn cover() -> Vec<Vec<u8>> {
    let point = |x: f64, facing: Vec3, height, lean_left, lean_right| CoverPoint {
        pos: WorldPos(DVec3::new(x, 1.0, -x)),
        facing,
        height,
        lean_left,
        lean_right,
    };
    let points = vec![
        point(
            0.0,
            Vec3::new(1.0, 0.0, 0.0),
            CoverHeight::Low,
            false,
            false,
        ),
        point(
            3.5,
            Vec3::new(0.0, 0.0, -1.0),
            CoverHeight::High,
            true,
            false,
        ),
        point(
            -1e5,
            Vec3::new(0.6, 0.0, 0.8),
            CoverHeight::High,
            true,
            true,
        ),
    ];
    vec![
        CoverIndex::new(Vec::new()).to_bytes(),
        CoverIndex::new(points).to_bytes(),
    ]
}

/// What a brain does once loaded: thinks a few ticks.
fn think_some(asset: &BrainAsset, registry: &BtTaskRegistry) {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    let mut bb = Blackboard::new(asset.layout.clone());
    let mut actions = BrainActions::default();
    let mut runtime = BrainRuntime::new(asset, 7, entity);
    for tick in 0..8 {
        think(
            asset,
            registry,
            ThinkParts {
                entity,
                tick,
                bb: &mut bb,
                squad_bb: None,
                actions: &mut actions,
                perception: None,
                outcomes: &[],
                runtime: &mut runtime,
                tracing: true,
                pos: None,
                tier: None,
            },
        );
    }
}

#[test]
fn fuzz_decoders() {
    let registry = BtTaskRegistry::new();
    let (guard, small) = (brain(GUARD), brain(SMALL));
    let brains = vec![
        small.to_bytes(),
        guard.to_bytes(),
        brain(CIVILIAN).to_bytes(),
    ];
    let layout = guard.layout.clone();
    let trees: Vec<Vec<u8>> = guard.trees.iter().map(BehaviorTree::to_bytes).collect();
    let covers = cover();
    for seed in &brains {
        assert!(BrainAsset::from_bytes(seed, &registry).is_ok());
    }
    for seed in &trees {
        assert!(BehaviorTree::from_bytes(seed, &registry, &layout).is_ok());
    }
    for seed in &covers {
        assert!(CoverIndex::from_bytes(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("behavior_brain", brains, |bytes| {
            let registry = BtTaskRegistry::new();
            round_trip(
                bytes,
                |b| BrainAsset::from_bytes(b, &registry),
                BrainAsset::to_bytes,
            );
            if let Ok(asset) = BrainAsset::from_bytes(bytes, &registry) {
                think_some(&asset, &registry);
            }
        }))
        // A tree alone, against the guard's blackboard: the brain target reaches trees only
        // through its own framing.
        .target(Target::new("behavior_tree", trees, move |bytes| {
            let registry = BtTaskRegistry::new();
            round_trip(
                bytes,
                |b| BehaviorTree::from_bytes(b, &registry, &layout),
                BehaviorTree::to_bytes,
            );
        }))
        .target(Target::new("behavior_cover", covers, |bytes| {
            round_trip(bytes, CoverIndex::from_bytes, CoverIndex::to_bytes);
            // A loaded index is queried next.
            if let Ok(index) = CoverIndex::from_bytes(bytes) {
                let mut found = Vec::new();
                let threat = WorldPos(DVec3::new(10.0, 1.0, 10.0));
                index.query(
                    WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                    50.0,
                    &[threat],
                    &mut found,
                );
                for (id, point) in index.points() {
                    let _ = point.protection(threat);
                    let _ = index.is_destroyed(id);
                }
            }
        }))
        .run_or_panic();
}
