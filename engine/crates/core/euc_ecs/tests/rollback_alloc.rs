//! A rollback ring allocates nothing in steady state (ECS-10): `capture_columns_into` a
//! snapshot last filled from the same set, and a restore after a window that held only value
//! edits, make no allocation. Both unscoped and scoped sets are checked.

use euc_ecs::{Component, Entity, RollbackSet, World, WorldDesc};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Clone, Copy)]
struct Pos([f32; 3]);
impl Component for Pos {}

#[derive(Clone, Copy)]
struct Vel([f32; 3]);
impl Component for Vel {}

/// Stored sparse.
#[derive(Clone, Copy)]
struct Stun(u8);
impl Component for Stun {}

#[derive(Clone, Copy)]
struct Predicted;
impl Component for Predicted {}

fn edit(world: &mut World, entities: &[Entity], step: f32) {
    for entity in entities {
        world.get_mut::<Pos>(*entity).unwrap().0[0] += step;
        world.get_mut::<Vel>(*entity).unwrap().0[1] -= step;
        if let Some(stun) = world.get_mut::<Stun>(*entity) {
            stun.0 = stun.0.wrapping_add(1);
        }
    }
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
    world.register_component::<Predicted>("alloc::Predicted", false);
    let entities: Vec<Entity> = (0..500)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Pos([i as f32; 3])).unwrap();
            world.insert(e, Vel([0.0; 3])).unwrap();
            if i % 4 == 0 {
                world.insert(e, Stun(0)).unwrap();
            }
            if i % 8 == 0 {
                world.insert(e, Predicted).unwrap();
            }
            e
        })
        .collect();
    let builder = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Stun>();
    let sets = [
        builder.clone().bind(&world).unwrap(),
        builder.scope::<Predicted>().bind(&world).unwrap(),
    ];
    for set in &sets {
        // A ring of four, filled once; the first restore sizes the world's scratch.
        let mut ring: Vec<_> = (0..4)
            .map(|_| world.capture_columns(set).unwrap())
            .collect();
        world.restore_columns(&ring[0]).unwrap();
        for tick in 0..16 {
            let slot = tick % ring.len();
            let captured =
                allocations(|| world.capture_columns_into(set, &mut ring[slot]).unwrap());
            assert_eq!(
                captured, 0,
                "capture_columns_into allocated {captured} times"
            );
            edit(&mut world, &entities, 1.0);
            let restored = allocations(|| {
                world.restore_columns(&ring[slot]).unwrap();
            });
            assert_eq!(
                restored, 0,
                "a value-only restore allocated {restored} times"
            );
        }
    }
    println!("rollback_alloc: ok");
}
