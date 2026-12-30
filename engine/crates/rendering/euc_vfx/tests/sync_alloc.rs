//! VFX-05: `sync_ecs` runs every frame, so once it has seen the world's `Emitter`s it must
//! not allocate (VFX invariant 6, "no per-frame CPU allocation"). Its own test binary without
//! libtest's harness, so nothing else allocates on another thread while the counting allocator counts.

use euc_ecs::{World, WorldDesc};
use euc_math::WorldPos;
use euc_memory::CountingAllocator;
use euc_physics::WorldTransform;
use euc_vfx::{Emitter, VfxSeed, VfxSettings, VfxSystem, VfxWorld};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn a_warmed_sync_ecs_does_not_allocate() {
    let mut vfx = VfxWorld::new(VfxSettings::default());
    let system = VfxSystem::from_ron(
        "(version: 1, name: \"test\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: 16, modules: [SpawnRate(per_second: 60.0), Lifetime(min_s: 0.5, max_s: 0.5)])])",
    )
    .expect("asset");
    let system = vfx.load(&system).expect("load");
    let mut world = World::new(WorldDesc::default());
    let mut entities = Vec::new();
    for k in 0..50u64 {
        let entity = world.spawn();
        world
            .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
            .unwrap();
        world
            .insert(entity, Emitter::new(system, VfxSeed(k)))
            .unwrap();
        entities.push(entity);
    }
    // Warm up: the first call starts the 50 effects and grows the lists.
    let first = vfx.sync_ecs(&world);
    assert_eq!(first.spawned, 50);
    vfx.sync_ecs(&world);

    let before = GLOBAL.report();
    let mut moved = 0;
    for _ in 0..100 {
        moved += vfx.sync_ecs(&world).moved;
    }
    let after = GLOBAL.report();
    assert_eq!(moved, 100 * 50, "every effect follows its entity each call");
    assert_eq!(
        (
            after.allocations - before.allocations,
            after.frees - before.frees
        ),
        (0, 0),
        "100 warmed sync_ecs calls with 50 emitters allocated or freed"
    );

    // The lists still do their work afterwards: a removed `Emitter` stops its effect.
    world.despawn(entities[7]).unwrap();
    assert_eq!(vfx.sync_ecs(&world).stopped, 1);
    assert_eq!(vfx.emitter_instance(entities[7]), None);
    assert!(vfx.emitter_instance(entities[8]).is_some());
}

fn main() {
    println!("running 1 test (harness = false)");
    a_warmed_sync_ecs_does_not_allocate();
    println!("test a_warmed_sync_ecs_does_not_allocate ... ok");
}
