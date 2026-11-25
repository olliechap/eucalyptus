//! Typed queries (ECS-02).

use std::collections::BTreeSet;

use euc_ecs::{Added, Changed, Component, Entity, QueryState, With, Without, World, WorldDesc};
use euc_math::{Rng, StreamId};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pos(f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Vel(f32);
impl Component for Vel {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Player;
impl Component for Player {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Dead;
impl Component for Dead {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Stunned(u8);
impl Component for Stunned {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Big([u64; 64]);
impl Component for Big {}

fn world() -> World {
    World::new(WorldDesc::default())
}

fn sorted(entities: impl IntoIterator<Item = Entity>) -> Vec<Entity> {
    let mut out: Vec<Entity> = entities.into_iter().collect();
    out.sort_by_key(|entity| entity.index());
    out
}

#[test]
fn query_matches_all_archetypes_with_component() {
    let mut world = world();
    let mut expected = Vec::new();
    for i in 0..50 {
        let entity = world.spawn();
        world.insert(entity, Pos(i as f32)).unwrap();
        // Five archetypes: {Pos}, {Pos, Vel}, {Pos, Player}, {Pos, Dead}, {Pos, Vel, Player}.
        match i % 5 {
            1 => world.insert(entity, Vel(1.0)).unwrap(),
            2 => world.insert(entity, Player).unwrap(),
            3 => world.insert(entity, Dead).unwrap(),
            4 => {
                world.insert(entity, Vel(1.0)).unwrap();
                world.insert(entity, Player).unwrap();
            }
            _ => {}
        }
        expected.push((entity, i as f32));
    }
    let lone = world.spawn();
    world.insert(lone, Vel(3.0)).unwrap();

    let mut query = world.query::<(Entity, &Pos)>();
    let mut found: Vec<(Entity, f32)> = query.iter(&world).map(|(e, p)| (e, p.0)).collect();
    found.sort_by_key(|(entity, _)| entity.index());
    assert_eq!(found, expected);

    let mut moving = world.query::<(&mut Pos, &Vel)>();
    for (pos, vel) in moving.iter_mut(&mut world) {
        pos.0 += vel.0;
    }
    assert_eq!(world.get::<Pos>(expected[1].0), Some(&Pos(2.0)));
    assert_eq!(world.get::<Pos>(expected[0].0), Some(&Pos(0.0)));
}

#[test]
fn query_filters_with_without() {
    let mut world = world();
    let mut players = Vec::new();
    let mut dead_players = Vec::new();
    for i in 0..12 {
        let entity = world.spawn();
        world.insert(entity, Pos(0.0)).unwrap();
        if i % 2 == 0 {
            world.insert(entity, Player).unwrap();
            if i % 4 == 0 {
                world.insert(entity, Dead).unwrap();
                dead_players.push(entity);
            } else {
                players.push(entity);
            }
        }
    }
    let mut alive = world.query_filtered::<Entity, (With<Player>, Without<Dead>)>();
    assert_eq!(sorted(alive.iter(&world)), players);
    let mut dead = world.query_filtered::<Entity, (With<Player>, With<Dead>)>();
    assert_eq!(sorted(dead.iter(&world)), dead_players);
    let mut none = world.query_filtered::<Entity, (With<Dead>, Without<Player>)>();
    assert_eq!(none.iter(&world).count(), 0);
}

#[test]
fn query_added_and_changed_respect_ticks() {
    let mut world = world();
    let first = world.spawn();
    world.insert(first, Pos(1.0)).unwrap();
    let mut added = world.query_filtered::<Entity, Added<Pos>>();
    let mut changed = world.query_filtered::<Entity, Changed<Pos>>();
    let mut writer = world.query::<&mut Pos>();
    assert_eq!(added.iter(&world).collect::<Vec<_>>(), [first]);
    assert_eq!(changed.iter(&world).collect::<Vec<_>>(), [first]);

    world.run_schedule();
    let second = world.spawn();
    world.insert(second, Pos(2.0)).unwrap();
    // Replacing a value changes it but does not add it again.
    world.insert(first, Pos(1.5)).unwrap();
    assert_eq!(added.iter(&world).collect::<Vec<_>>(), [second]);
    assert_eq!(sorted(changed.iter(&world)), [first, second]);

    world.run_schedule();
    assert_eq!(added.iter(&world).count(), 0);
    assert_eq!(changed.iter(&world).count(), 0);
    // Reading through a read-only query marks nothing; writing through `&mut` does.
    let mut reader = world.query::<&Pos>();
    assert_eq!(reader.iter(&world).count(), 2);
    world.run_schedule();
    assert_eq!(changed.iter(&world).count(), 0);
    for pos in writer.iter_mut(&mut world) {
        pos.0 += 1.0;
    }
    world.run_schedule();
    assert_eq!(sorted(changed.iter(&world)), [first, second]);
    assert_eq!(added.iter(&world).count(), 0);
}

#[test]
fn query_optional_component() {
    let mut world = world();
    let a = world.spawn();
    world.insert(a, Pos(1.0)).unwrap();
    let b = world.spawn();
    world.insert(b, Pos(2.0)).unwrap();
    world.insert(b, Vel(5.0)).unwrap();
    let mut query = world.query::<(Entity, &Pos, Option<&Vel>)>();
    let mut rows: Vec<(Entity, f32, Option<f32>)> = query
        .iter(&world)
        .map(|(e, p, v)| (e, p.0, v.map(|v| v.0)))
        .collect();
    rows.sort_by_key(|row| row.0.index());
    assert_eq!(rows, [(a, 1.0, None), (b, 2.0, Some(5.0))]);

    let mut boost = world.query::<(&Pos, Option<&mut Vel>)>();
    for (_, vel) in boost.iter_mut(&mut world) {
        if let Some(vel) = vel {
            vel.0 *= 2.0;
        }
    }
    assert_eq!(world.get::<Vel>(b), Some(&Vel(10.0)));
}

#[test]
fn query_sparse_component() {
    let mut world = world();
    world.register_component::<Stunned>("Stunned", true);
    let mut stunned = Vec::new();
    for i in 0..10u8 {
        let entity = world.spawn();
        world.insert(entity, Pos(f32::from(i))).unwrap();
        if i % 2 == 1 {
            world.insert(entity, Vel(0.0)).unwrap();
        }
        if i % 3 == 0 {
            world.insert(entity, Stunned(i)).unwrap();
            stunned.push(entity);
        }
    }
    let mut query = world.query::<(Entity, &Stunned)>();
    assert_eq!(sorted(query.iter(&world).map(|(e, _)| e)), stunned);
    let mut tick_down = world.query::<(&Pos, &mut Stunned)>();
    for (_, stun) in tick_down.iter_mut(&mut world) {
        stun.0 += 100;
    }
    assert_eq!(world.get::<Stunned>(stunned[1]), Some(&Stunned(103)));

    let mut free = world.query_filtered::<Entity, (With<Pos>, Without<Stunned>)>();
    assert_eq!(free.iter(&world).count(), 10 - stunned.len());
    let mut maybe = world.query::<(Entity, Option<&Stunned>)>();
    assert_eq!(maybe.iter(&world).filter(|(_, s)| s.is_some()).count(), 4);

    world.run_schedule();
    let mut changed = world.query_filtered::<Entity, Changed<Stunned>>();
    changed.set_last_run(world.change_tick() as u32);
    world.run_schedule();
    *world.get_mut::<Stunned>(stunned[2]).unwrap() = Stunned(0);
    world.run_schedule();
    assert_eq!(changed.iter(&world).collect::<Vec<_>>(), [stunned[2]]);
}

#[test]
fn query_cache_picks_up_new_archetype() {
    let mut world = world();
    let a = world.spawn();
    world.insert(a, Pos(1.0)).unwrap();
    let mut query = world.query::<&Pos>();
    assert_eq!(query.iter(&world).count(), 1);
    let b = world.spawn();
    world.insert(b, Pos(2.0)).unwrap();
    world.insert(b, Player).unwrap();
    assert_eq!(query.iter(&world).count(), 2);
    assert_eq!(query.get(&world, b), Some(&Pos(2.0)));
    let c = world.spawn();
    world.insert(c, Vel(0.0)).unwrap();
    assert_eq!(query.get(&world, c), None);
    world.despawn(b).unwrap();
    assert_eq!(query.get(&world, b), None);
    assert_eq!(query.iter(&world).count(), 1);
}

#[test]
#[should_panic(expected = "&mut query::Pos twice")]
fn conflicting_query_access_panics() {
    let mut world = world();
    let _ = world.query::<(&mut Pos, &mut Pos)>();
}

#[test]
#[should_panic(expected = "&query::Pos and &mut query::Pos together")]
fn read_and_write_of_one_type_panics() {
    let mut world = world();
    let _ = world.query::<(&Pos, Option<&mut Pos>)>();
}

#[test]
fn chunks_cover_every_row_once() {
    let mut world = world();
    for i in 0..1_000 {
        let entity = world.spawn();
        world.insert(entity, Big([i; 64])).unwrap();
        world.insert(entity, Pos(0.0)).unwrap();
    }
    let mut query = world.query::<(&Big, &mut Pos)>();
    let mut sizes = Vec::new();
    query.for_each_chunk(&mut world, |chunk| {
        let rows = chunk.entities().len();
        let mut count = 0;
        for (big, pos) in chunk {
            pos.0 = big.0[0] as f32;
            count += 1;
        }
        assert_eq!(count, rows);
        sizes.push(rows);
    });
    // `Big` is 512 bytes, so 32 rows to a 16 KiB chunk.
    assert_eq!(sizes.iter().sum::<usize>(), 1_000);
    assert!(sizes.iter().all(|rows| *rows <= 32));
    let mut check = world.query::<(&Big, &Pos)>();
    assert!(check
        .iter(&world)
        .all(|(big, pos)| big.0[0] as f32 == pos.0));
}

#[test]
fn get_mut_reaches_one_row() {
    let mut world = world();
    let entities: Vec<Entity> = (0..100)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Pos(i as f32)).unwrap();
            e
        })
        .collect();
    let mut query = world.query::<&mut Pos>();
    *query.get_mut(&mut world, entities[77]).unwrap() = Pos(-1.0);
    assert_eq!(world.get::<Pos>(entities[77]), Some(&Pos(-1.0)));
    assert_eq!(world.get::<Pos>(entities[76]), Some(&Pos(76.0)));
}

/// Random spawns, inserts, removes and despawns; then each query's rows must equal a model
/// built from `World::get`.
#[test]
fn query_matches_naive_model() {
    let mut rng = Rng::stream(0x5eed, StreamId::from_name("euc.ecs.query_property"));
    for case in 0..1_000 {
        let mut world = world();
        if case % 2 == 0 {
            world.register_component::<Stunned>("Stunned", true);
        }
        let mut live: Vec<Entity> = Vec::new();
        for _ in 0..rng.range_u32(1..40) {
            match rng.range_u32(0..8) {
                0 | 1 => live.push(world.spawn()),
                2 if !live.is_empty() => {
                    let e = live.swap_remove(rng.range_u32(0..live.len() as u32) as usize);
                    world.despawn(e).unwrap();
                }
                _ if !live.is_empty() => {
                    let e = live[rng.range_u32(0..live.len() as u32) as usize];
                    let value = rng.range_u32(0..100) as u8;
                    match rng.range_u32(0..8) {
                        0 => world.insert(e, Pos(f32::from(value))).unwrap(),
                        1 => world.insert(e, Vel(f32::from(value))).unwrap(),
                        2 => world.insert(e, Player).unwrap(),
                        3 => world.insert(e, Stunned(value)).unwrap(),
                        4 => world.remove::<Pos>(e).unwrap(),
                        5 => world.remove::<Vel>(e).unwrap(),
                        6 => world.remove::<Player>(e).unwrap(),
                        _ => world.remove::<Stunned>(e).unwrap(),
                    }
                }
                _ => {}
            }
        }
        let model = |keep: &dyn Fn(Entity) -> bool| -> BTreeSet<u64> {
            live.iter()
                .copied()
                .filter(|e| keep(*e))
                .map(Entity::to_bits)
                .collect()
        };
        let bits = |rows: Vec<Entity>| -> BTreeSet<u64> {
            rows.into_iter().map(Entity::to_bits).collect()
        };

        let mut q1 = world.query::<(Entity, &Pos)>();
        let rows1 = bits(q1.iter(&world).map(|(e, _)| e).collect());
        assert_eq!(
            rows1,
            model(&|e| world.get::<Pos>(e).is_some()),
            "case {case}"
        );

        let mut q2 = world.query_filtered::<(Entity, &Vel, Option<&Stunned>), Without<Player>>();
        let rows2: Vec<(Entity, Option<u8>)> = q2
            .iter(&world)
            .map(|(e, _, s)| (e, s.map(|s| s.0)))
            .collect();
        for (e, stunned) in &rows2 {
            assert_eq!(
                *stunned,
                world.get::<Stunned>(*e).map(|s| s.0),
                "case {case}"
            );
        }
        assert_eq!(
            bits(rows2.into_iter().map(|(e, _)| e).collect()),
            model(&|e| world.get::<Vel>(e).is_some() && world.get::<Player>(e).is_none()),
            "case {case}"
        );

        let mut q3 = world.query_filtered::<Entity, (With<Stunned>, With<Player>)>();
        let rows3 = bits(q3.iter(&world).collect());
        assert_eq!(
            rows3,
            model(&|e| world.get::<Stunned>(e).is_some() && world.get::<Player>(e).is_some()),
            "case {case}"
        );

        let mut q4: QueryState<(&mut Stunned, &Pos)> = world.query();
        let count = q4.iter_mut(&mut world).map(|(s, _)| s.0 = 7).count();
        let expected =
            model(&|e| world.get::<Stunned>(e).is_some() && world.get::<Pos>(e).is_some());
        assert_eq!(count, expected.len(), "case {case}");
        for e in &live {
            if expected.contains(&e.to_bits()) {
                assert_eq!(world.get::<Stunned>(*e), Some(&Stunned(7)), "case {case}");
            }
        }
    }
}

/// ECS-25: a sparse `&mut T` column of many chunks hands out the right row, whichever slot
/// order the entities come in, through `get_mut` and through iteration.
#[test]
fn sparse_writes_reach_the_right_rows_across_chunks() {
    #[derive(Clone, Copy)]
    struct Big([u32; 1024]);
    impl Component for Big {}

    let mut world = World::new(WorldDesc::default());
    world.register_component::<Big>("query::Big", true);
    let entities: Vec<Entity> = (0..40).map(|_| world.spawn()).collect();
    // Inserted in reverse, so slot order runs against entity order.
    for (i, entity) in entities.iter().enumerate().rev() {
        world.insert(*entity, Big([i as u32; 1024])).unwrap();
    }
    let mut query = world.query::<(Entity, &mut Big)>();
    for (entity, big) in query.iter_mut(&mut world) {
        let i = entities.iter().position(|e| *e == entity).unwrap() as u32;
        assert_eq!(big.0[0], i);
        big.0[1023] = i * 10;
    }
    let mut one = world.query::<&mut Big>();
    for (i, entity) in entities.iter().enumerate() {
        let big = one.get_mut(&mut world, *entity).unwrap();
        assert_eq!((big.0[0], big.0[1023]), (i as u32, i as u32 * 10));
        big.0[5] = 7;
    }
    let mut read = world.query::<&Big>();
    assert!(read.iter(&world).all(|big| big.0[5] == 7));
}
