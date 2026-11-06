//! Iterating `World::changed_since` allocates and frees nothing, over table and sparse
//! components, so a hot-path reader such as replication's gatherer can call it every tick (ECS-11).

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Clone, Copy)]
struct Hp(i32);
impl Component for Hp {}

#[derive(Clone, Copy)]
struct Shield(i32);
impl Component for Shield {}

#[derive(Clone, Copy)]
struct Moving;
impl Component for Moving {}

fn main() {
    let mut world = World::new(WorldDesc::default());
    let hp = world.register_component::<Hp>("alloc::Hp", false);
    let shield = world.register_component::<Shield>("alloc::Shield", true);
    let entities: Vec<Entity> = (0..2_000)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            if i % 3 == 0 {
                world.insert(entity, Moving).unwrap();
            }
            if i % 5 == 0 {
                world.insert(entity, Shield(i)).unwrap();
            }
            entity
        })
        .collect();
    let mut last = world.advance_change_tick();
    let mut seen = 0usize;
    let mut allocs = 0;
    let mut frees = 0;
    for round in 0..200usize {
        for entity in entities.iter().skip(round % 7).step_by(13) {
            world.get_mut::<Hp>(*entity).unwrap().0 += 1;
            if let Some(value) = world.get_mut::<Shield>(*entity) {
                value.0 += 1;
            }
        }
        let now = world.advance_change_tick();
        // The first rounds are warm-up; the rest are counted.
        let before = GLOBAL.report();
        let mut count = 0usize;
        for entity in world.changed_since(hp, last) {
            count += entity.index() as usize & 1;
        }
        count += world.changed_since(shield, last).count();
        count += world.changed_since(hp, 0).count();
        let after = GLOBAL.report();
        if round >= 5 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
        seen += count;
        last = now;
    }
    assert!(seen > 0, "the reads should find changes");
    assert_eq!((allocs, frees), (0, 0), "changed_since allocated or freed");
    println!("changed_alloc: ok, {seen} entities read, no allocations");
}
