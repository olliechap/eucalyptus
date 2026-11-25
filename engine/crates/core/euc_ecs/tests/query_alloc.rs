//! Typed queries allocate and free nothing after warm-up (ECS-25): `iter`, `iter_mut`,
//! `get_mut` and `for_each_chunk`, over table and sparse components, reading and writing.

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

/// Runs `body` 50 times; the first 5 rounds warm up, the rest must not allocate or free.
fn counted(name: &str, mut body: impl FnMut() -> i64) {
    let mut allocs = 0;
    let mut frees = 0;
    let mut total = 0i64;
    for round in 0..50 {
        let before = GLOBAL.report();
        total += body();
        let after = GLOBAL.report();
        if round >= 5 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
    }
    assert!(total != 0, "{name}: the query should see rows");
    assert_eq!((allocs, frees), (0, 0), "{name} allocated or freed");
    println!("query_alloc: {name} ok");
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Hp>("alloc::Hp", false);
    world.register_component::<Shield>("alloc::Shield", true);
    let entities: Vec<Entity> = (0..3_000)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            if i % 3 == 0 {
                world.insert(entity, Shield(i)).unwrap();
            }
            entity
        })
        .collect();
    // Shields inserted in reverse too, so sparse slots run against entity order.
    for entity in entities.iter().rev().filter(|e| e.index() % 3 == 1) {
        world.insert(*entity, Shield(1)).unwrap();
    }

    let mut hp = world.query::<&Hp>();
    let mut shield = world.query::<&Shield>();
    let mut both = world.query::<(&Hp, &Shield)>();
    counted("iter, table read", || {
        hp.iter(&world).map(|h| i64::from(h.0)).sum()
    });
    counted("iter, sparse read", || {
        shield.iter(&world).map(|s| i64::from(s.0)).sum()
    });
    counted("iter, table and sparse read", || {
        both.iter(&world).map(|(h, s)| i64::from(h.0 + s.0)).sum()
    });

    let mut hp_mut = world.query::<&mut Hp>();
    let mut shield_mut = world.query::<&mut Shield>();
    let mut both_mut = world.query::<(&mut Hp, &mut Shield)>();
    counted("iter_mut, table write", || {
        hp_mut
            .iter_mut(&mut world)
            .map(|h| {
                h.0 += 1;
                1
            })
            .sum()
    });
    counted("iter_mut, sparse write", || {
        shield_mut
            .iter_mut(&mut world)
            .map(|s| {
                s.0 += 1;
                1
            })
            .sum()
    });
    counted("iter_mut, table and sparse write", || {
        both_mut
            .iter_mut(&mut world)
            .map(|(h, s)| {
                h.0 += 1;
                s.0 += 1;
                1
            })
            .sum()
    });

    let picks: Vec<Entity> = entities.iter().step_by(7).copied().collect();
    counted("get_mut, table and sparse write", || {
        let mut n = 0;
        for entity in &picks {
            if let Some(h) = hp_mut.get_mut(&mut world, *entity) {
                h.0 += 1;
                n += 1;
            }
            if let Some(s) = shield_mut.get_mut(&mut world, *entity) {
                s.0 += 1;
                n += 1;
            }
            if let Some((h, s)) = both_mut.get_mut(&mut world, *entity) {
                h.0 += s.0 & 1;
                n += 1;
            }
        }
        n
    });

    counted("for_each_chunk, table and sparse write", || {
        let mut n = 0;
        both_mut.for_each_chunk(&mut world, |chunk| {
            for (h, s) in chunk {
                h.0 += 1;
                s.0 += 1;
                n += 1;
            }
        });
        n
    });
    let mut read = world.query::<(&Hp, Option<&Shield>)>();
    counted("for_each_chunk, table and sparse read", || {
        let mut n = 0;
        read.for_each_chunk(&mut world, |chunk| {
            for (_, s) in chunk {
                n += i64::from(s.is_some());
            }
        });
        n
    });
}
