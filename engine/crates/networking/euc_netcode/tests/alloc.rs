//! NETC-13: a steady decay of the visual offsets allocates nothing, and it inserts and removes
//! no component, so no entity changes archetype while an offset eases. Its own test binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Quat, Vec3};
use euc_memory::CountingAllocator;
use euc_netcode::{NetVisualOffset, VisualDecay};
use euc_physics::VisualOffset;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    let entities: Vec<Entity> = (0..64)
        .map(|i| {
            let e = world.spawn();
            let offset = NetVisualOffset {
                // Half the entities start settled.
                translation: Vec3::new((i % 2) as f32 * 0.4, 0.0, 0.0),
                rotation: if i % 4 == 1 {
                    Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.2)
                } else {
                    Quat::IDENTITY
                },
                ..NetVisualOffset::default()
            };
            world.insert(e, offset).unwrap();
            world.insert(e, VisualOffset::default()).unwrap();
            e
        })
        .collect();
    let mut decay = VisualDecay::new();
    // The first run builds the query.
    decay.run(&mut world, 1.0 / 60.0);
    let archetypes = world.archetype_count();
    let before = allocations();
    for _ in 0..600 {
        decay.run(&mut world, 1.0 / 60.0);
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "a steady decay allocated {allocated} times");
    assert_eq!(world.archetype_count(), archetypes);
    for e in entities {
        let net = world.get::<NetVisualOffset>(e).unwrap();
        assert!(net.is_settled(), "ten seconds settle every offset");
        assert_eq!(world.get::<VisualOffset>(e), Some(&VisualOffset::default()));
    }
    println!("netcode alloc: a steady visual decay allocates nothing");
}
