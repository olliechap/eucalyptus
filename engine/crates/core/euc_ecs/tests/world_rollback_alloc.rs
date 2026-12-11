//! A whole-world rollback ring allocates nothing in steady state (ECS-23): `capture_world_into`
//! a snapshot last filled from a world of the same shape, and a restore after a window that
//! edited values (heap ones included), toggled a sparse component, despawned and spawned, and
//! made a new archetype, make no allocation. A restore that brings back a despawned entity's
//! heap value clones it, so the window despawns one without heap data.

use euc_ecs::{
    ChildOf, Component, Entity, EntityGuid, Resource, World, WorldDesc, WorldRollbackSet,
};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Clone, Copy)]
struct Pos([f32; 3]);
impl Component for Pos {}

#[derive(Clone, Copy)]
struct Vel(#[allow(dead_code)] [f32; 3]);
impl Component for Vel {}

/// Stored sparse.
#[derive(Clone, Copy)]
struct Stun(#[allow(dead_code)] u8);
impl Component for Stun {}

/// Heap data, copied through `clone_from`. `derive(Clone)` does not forward `clone_from`, so a
/// type that wants its buffers kept implements it.
struct Trail(Vec<u32>);
impl Component for Trail {}
impl Clone for Trail {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }

    fn clone_from(&mut self, source: &Self) {
        self.0.clone_from(&source.0);
    }
}

#[derive(Clone, Copy)]
struct Boost;
impl Component for Boost {}

#[derive(Clone, Copy)]
struct Clock(u64);
impl Resource for Clock {}

fn window(world: &mut World, entities: &[Entity], tick: u32) {
    for (at, entity) in entities.iter().enumerate() {
        world.get_mut::<Pos>(*entity).unwrap().0[0] += 1.0;
        if let Some(trail) = world.get_mut::<Trail>(*entity) {
            trail.0[0] = tick;
        }
        if at % 7 == 0 {
            if world.get::<Stun>(*entity).is_some() {
                world.remove::<Stun>(*entity).unwrap();
            } else {
                world.insert(*entity, Stun(1)).unwrap();
            }
        }
    }
    world.insert(entities[3], Boost).unwrap();
    world.despawn(entities[11]).unwrap();
    let spawned = world.spawn();
    world.insert(spawned, Pos([0.0; 3])).unwrap();
    world.resource_mut::<Clock>().unwrap().0 += 1;
}

fn allocations(run: impl FnOnce()) -> u64 {
    let before = GLOBAL.report().allocations;
    run();
    GLOBAL.report().allocations - before
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Pos>("alloc::Pos", false);
    world.register_component::<Vel>("alloc::Vel", false);
    world.register_component::<Stun>("alloc::Stun", true);
    world.register_component::<Trail>("alloc::Trail", false);
    world.register_component::<Boost>("alloc::Boost", false);
    let entities: Vec<Entity> = (0..500)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Pos([i as f32; 3])).unwrap();
            world.insert(e, Vel([0.0; 3])).unwrap();
            if i % 4 == 0 {
                world.insert(e, Stun(0)).unwrap();
            }
            if i % 5 == 0 {
                world.insert(e, Trail(vec![i; 8])).unwrap();
            }
            e
        })
        .collect();
    world.insert(entities[1], ChildOf(entities[0])).unwrap();
    world.assign_guid(entities[2], EntityGuid(7)).unwrap();
    world.insert_resource(Clock(0));
    let set = WorldRollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Stun>()
        .with::<Trail>()
        .with::<Boost>()
        .resource::<Clock>()
        .bind(&world)
        .unwrap();
    // A ring of four, filled once; one window and restore size every buffer.
    let mut ring: Vec<_> = (0..4).map(|_| world.capture_world(&set).unwrap()).collect();
    window(&mut world, &entities, 0);
    world.restore_world(&ring[0]).unwrap();
    for tick in 0..16 {
        let slot = tick % ring.len();
        let captured = allocations(|| world.capture_world_into(&set, &mut ring[slot]).unwrap());
        assert_eq!(captured, 0, "capture_world_into allocated {captured} times");
        window(&mut world, &entities, tick as u32);
        let restored = allocations(|| {
            world.restore_world(&ring[slot]).unwrap();
        });
        assert_eq!(restored, 0, "restore_world allocated {restored} times");
        assert!(world.is_alive(entities[11]));
    }
    println!("world_rollback_alloc: ok");
}
