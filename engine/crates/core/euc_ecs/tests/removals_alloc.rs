//! Recording removals adds no allocation (ECS-19): the same remove and despawn workload, including
//! overflow of a 64-record ring, makes as many allocations in a world that tracks every component as
//! in one that tracks none, and reading the records allocates nothing. The remove and despawn paths
//! allocate on their own today (signature clones, row parts), so the test compares the two worlds
//! rather than asking for zero.

use euc_ecs::{ChildOf, Component, Entity, World, WorldDesc};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Clone, Copy)]
struct Hp(#[allow(dead_code)] i32);
impl Component for Hp {}

#[derive(Clone, Copy)]
struct Armor(#[allow(dead_code)] i32);
impl Component for Armor {}

#[derive(Clone, Copy)]
struct Stun;
impl Component for Stun {}

fn world(track: bool) -> World {
    let mut world = World::new(WorldDesc {
        removal_log_capacity: 64,
        ..WorldDesc::default()
    });
    let ids = [
        world.register_component::<Hp>("alloc::Hp", false),
        world.register_component::<Armor>("alloc::Armor", false),
        world.register_component::<Stun>("alloc::Stun", true),
        world.register_component::<ChildOf>("alloc::ChildOf", false),
    ];
    if track {
        for id in ids {
            assert!(world.track_removals(id));
        }
    }
    world
}

/// Spawns 200 entities, a quarter of them children, then strips and despawns them.
fn workload(world: &mut World) {
    let entities: Vec<Entity> = (0..200).map(|_| world.spawn()).collect();
    for (i, e) in entities.iter().enumerate() {
        world.insert(*e, Hp(i as i32)).unwrap();
        world.insert(*e, Armor(1)).unwrap();
        if i % 2 == 0 {
            world.insert(*e, Stun).unwrap();
        }
        if i % 4 == 1 {
            world.insert(*e, ChildOf(entities[i - 1])).unwrap();
        }
    }
    for e in entities.iter().step_by(3) {
        world.remove::<Armor>(*e).unwrap();
        world.remove::<Stun>(*e).unwrap();
    }
    for e in &entities {
        if world.is_alive(*e) {
            world.despawn(*e).unwrap();
        }
    }
}

/// Allocations of the second run of the workload; the first creates the archetypes.
fn counted(world: &mut World) -> u64 {
    workload(world);
    let before = GLOBAL.report();
    workload(world);
    GLOBAL.report().allocations - before.allocations
}

fn main() {
    let mut untracked = world(false);
    let mut tracked = world(true);
    let plain = counted(&mut untracked);
    let with_records = counted(&mut tracked);
    assert_eq!(
        with_records, plain,
        "recording removals allocated: {with_records} allocations against {plain}"
    );

    let since = 0;
    assert!(
        tracked.removals_since(since).is_err(),
        "the 64-record ring overflowed"
    );
    // Fewer records than the ring holds, so the read is complete.
    let few: Vec<Entity> = (0..20)
        .map(|_| {
            let e = tracked.spawn();
            tracked.insert(e, Hp(1)).unwrap();
            e
        })
        .collect();
    let since = tracked.advance_change_tick();
    for e in &few {
        tracked.despawn(*e).unwrap();
    }
    let before = GLOBAL.report();
    let mut seen = 0usize;
    match tracked.removals_since(since) {
        Ok(records) => seen += records.count(),
        Err(err) => panic!("{err}"),
    }
    let after = GLOBAL.report();
    assert_eq!(
        after.allocations - before.allocations,
        0,
        "reading allocated"
    );
    assert_eq!(seen, few.len());
    println!("removals_alloc: ok, {plain} allocations either way, {seen} records read");
}
