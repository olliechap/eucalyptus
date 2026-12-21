// The perf-budget tests below time real work with the wall clock; nothing here runs on a tick.
#![allow(clippy::disallowed_methods)]
// The older entity lists stay covered until they are removed (ECS-02 deprecates them).
#![allow(deprecated)]

use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Position(f32);
#[derive(Clone, Copy, Debug, PartialEq)]
struct Velocity(f32);
impl Component for Position {}
impl Component for Velocity {}

struct Step(u32);
impl Resource for Step {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Hit(i32);
impl Component for Hit {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Tag(u8);
impl Component for Tag {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark(i32);
impl Component for Mark {}

struct Order(Vec<&'static str>);
impl Resource for Order {}

struct Flag(bool);
impl Resource for Flag {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ping(u8);
impl Event for Ping {}

#[test]
fn spawn_insert_query_and_despawn() {
    let mut world = World::new(WorldDesc {
        kind: WorldKind::Editor,
        ..WorldDesc::default()
    });
    let entity = world.spawn();
    world.insert(entity, Position(1.0)).unwrap();
    world.insert(entity, Velocity(0.5)).unwrap();
    assert_eq!(world.get::<Position>(entity).copied(), Some(Position(1.0)));
    world.despawn(entity).unwrap();
    assert!(world.get::<Position>(entity).is_none());
    assert!(world.insert(entity, Position(0.0)).is_err());
    let reused = world.spawn();
    assert_ne!(reused.generation(), entity.generation());
    assert!(Entity::from_bits(entity.to_bits()).is_some());
    assert!(
        !world.is_alive(entity),
        "a stale handle to a reused slot is dead"
    );
    assert!(world.is_alive(reused));
    let other = world.spawn();
    assert_eq!(world.entities().collect::<Vec<_>>(), [reused, other]);
}

#[test]
fn schedule_moves_positions() {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world.insert(entity, Position(0.0)).unwrap();
    world.insert(entity, Velocity(2.0)).unwrap();
    world.insert_resource(Step(0));
    world.add_system("move", |world| {
        let entities = world.entities_with::<Velocity>();
        for entity in entities {
            let velocity = world
                .get::<Velocity>(entity)
                .copied()
                .unwrap_or(Velocity(0.0));
            if let Some(position) = world.get_mut::<Position>(entity) {
                position.0 += velocity.0;
            }
        }
        if let Some(step) = world.resource_mut::<Step>() {
            step.0 += 1;
        }
    });
    world.run_schedule();
    assert_eq!(world.get::<Position>(entity).copied(), Some(Position(2.0)));
    assert_eq!(world.resource::<Step>().map(|step| step.0), Some(1));
    assert_eq!(world.system_names().collect::<Vec<_>>(), vec!["move"]);
}

#[test]
fn commands_changes_conflicts_and_snapshots() {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world.insert(entity, Hit(1)).unwrap();
    assert!(world.changed::<Hit>(entity, 0));
    world.add_system_with(
        SystemDesc {
            name: "spawn",
            reads: &[],
            writes: &["Hit"],
        },
        |world| {
            world.defer(|world| {
                let _ = world.spawn();
            })
        },
    );
    world.add_system_with(
        SystemDesc {
            name: "read",
            reads: &["Hit"],
            writes: &[],
        },
        |_| {},
    );
    assert_eq!(world.conflicts(), vec![("spawn", "read")]);
    // The reader sees what the spawner wrote this tick (ECS-12e).
    world.chain(ScheduleLabel::Tick, &["spawn", "read"]);
    world.run_schedule();
    assert_eq!(world.entities_with::<Hit>().len(), 1);
    let column = world.snapshot_column::<Hit>("Hit").unwrap();
    let entities = world.snapshot_entities().unwrap();
    let mut fresh = World::new(WorldDesc::default());
    fresh.restore_entities(&entities).unwrap();
    fresh.restore_column::<Hit>(&column).unwrap();
    let restored = fresh.entities_with::<Hit>();
    assert_eq!(fresh.get::<Hit>(restored[0]).copied(), Some(Hit(1)));
    let jobs = euc_kernel::JobSystem::new(0);
    world.map_parallel(&jobs, true, |hit: Hit| Hit(hit.0 + 1));
    assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(2)));
}

#[test]
fn archetype_move_uses_aligned_chunks_and_records_edges() {
    assert!(column_chunk_capacity::<u64>() * std::mem::size_of::<u64>() <= 16 * 1024);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    assert_eq!(world.archetype_count(), 1);
    world.insert(entity, Position(1.0)).unwrap();
    world.insert(entity, Velocity(2.0)).unwrap();
    assert!(world.archetype_count() >= 3);
    assert!(world.archetype_edge_count() >= 2);
    assert_eq!(
        world.entities_with_both::<Position, Velocity>(),
        vec![entity]
    );
    world.remove::<Velocity>(entity).unwrap();
    assert!(world.get::<Velocity>(entity).is_none());
    assert_eq!(world.get::<Position>(entity).copied(), Some(Position(1.0)));
}

#[test]
fn sparse_set_does_not_change_the_table() {
    let mut world = World::new(WorldDesc::default());
    let id = world.register_component::<Tag>("Tag", true);
    assert_eq!(id, ComponentId(0));
    assert!(world.component_is_sparse(id));
    assert_eq!(world.component_name(id), Some("Tag"));
    assert_eq!(world.component_size(id), Some(std::mem::size_of::<Tag>()));
    let entity = world.spawn();
    world.insert(entity, Tag(3)).unwrap();
    assert_eq!(world.archetype_count(), 1);
    assert_eq!(world.get::<Tag>(entity).copied(), Some(Tag(3)));
    assert_eq!(world.entities_with::<Tag>(), vec![entity]);
    world.remove::<Tag>(entity).unwrap();
    assert!(world.get::<Tag>(entity).is_none());
    let table = world.register_component::<Position>("Position", false);
    assert_eq!(table, ComponentId(1));
    assert!(!world.component_is_sparse(table));
}

#[test]
fn commands_events_and_change_ticks_follow_the_schedule() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Order(Vec::new()));
    world.add_system("defer", |world| {
        world.defer(|world| world.resource_mut::<Order>().unwrap().0.push("first"));
        world.defer(|world| world.resource_mut::<Order>().unwrap().0.push("second"));
        world.send_event(Ping(1));
    });
    world.add_system("watch", |world| {
        let seen = if world.read_events::<Ping>().is_empty() {
            "empty"
        } else {
            "held"
        };
        world.resource_mut::<Order>().unwrap().0.push(seen);
    });
    world.run_schedule();
    assert_eq!(
        world.resource::<Order>().unwrap().0,
        ["empty", "first", "second"]
    );
    assert_eq!(world.read_events::<Ping>(), vec![Ping(1)]);
    world.resource_mut::<Order>().unwrap().0.clear();
    world.run_schedule();
    assert_eq!(
        world.resource::<Order>().unwrap().0,
        ["held", "first", "second"]
    );
    assert_eq!(world.read_events::<Ping>(), vec![Ping(1)]);

    let mut buffer = CommandBuffer::new();
    buffer.push(|world| world.insert_resource(Step(4)));
    buffer.push(|world| world.resource_mut::<Step>().unwrap().0 += 1);
    buffer.apply(&mut world);
    assert_eq!(world.resource::<Step>().map(|step| step.0), Some(5));

    let entity = world.spawn();
    world.insert(entity, Hit(1)).unwrap();
    let since = world.change_tick();
    world.run_schedule();
    assert!(!world.changed::<Hit>(entity, since));
    world.get_mut::<Hit>(entity).unwrap().0 += 1;
    assert!(world.changed::<Hit>(entity, since));
    assert!(tick_changed(1, u32::MAX - 1));
    assert!(!tick_changed(4, 4));
}

#[test]
fn schedules_conditions_ordering_and_kernel_jobs() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Step(0));
    for label in SCHEDULES {
        world.add_scheduled_system(
            label,
            SystemDesc {
                name: "count",
                reads: &[],
                writes: &[],
            },
            |world| world.resource_mut::<Step>().unwrap().0 += 1,
        );
    }
    for label in SCHEDULES {
        world.run_label(label);
    }
    assert_eq!(world.resource::<Step>().unwrap().0, 7);

    world.insert_resource(Flag(false));
    world.insert_resource(Order(Vec::new()));
    world.add_system_when(
        SystemDesc {
            name: "gated",
            reads: &[],
            writes: &[],
        },
        |world| world.resource::<Flag>().unwrap().0,
        |world| world.resource_mut::<Order>().unwrap().0.push("gated"),
    );
    world.add_system_with(
        SystemDesc {
            name: "late",
            reads: &[],
            writes: &[],
        },
        |world| world.resource_mut::<Order>().unwrap().0.push("late"),
    );
    world.add_system_before(
        "late",
        SystemDesc {
            name: "early",
            reads: &[],
            writes: &[],
        },
        |world| world.resource_mut::<Order>().unwrap().0.push("early"),
    );
    world.run_schedule();
    assert_eq!(world.resource::<Order>().unwrap().0, ["early", "late"]);
    world.resource_mut::<Flag>().unwrap().0 = true;
    world.resource_mut::<Order>().unwrap().0.clear();
    world.run_schedule();
    assert_eq!(
        world.resource::<Order>().unwrap().0,
        ["gated", "early", "late"]
    );

    assert!(!world.system_timings().is_empty());
}

#[test]
fn a_system_runs_after_the_one_it_names_wherever_that_one_lands() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Order(Vec::new()));
    let desc = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[],
    };
    let push = |name| move |world: &mut World| world.resource_mut::<Order>().unwrap().0.push(name);
    // `post` is added first, and `last` has a system ordered before it that is added after
    // both, so insertion order alone would run `post` first.
    world.add_system_after("last", desc("post"), push("post"));
    world.add_system_with(desc("first"), push("first"));
    world.add_system_with(desc("last"), push("last"));
    world.add_system_before("last", desc("feeds_last"), push("feeds_last"));
    world.add_system_with(desc("other"), push("other"));
    world.run_schedule();
    let order = world.resource::<Order>().unwrap().0.clone();
    let at = |name| order.iter().position(|n| *n == name).unwrap();
    assert_eq!(order.len(), 5);
    assert!(at("feeds_last") < at("last"), "{order:?}");
    assert!(at("last") < at("post"), "{order:?}");
    // A name nothing has leaves the system in insertion order.
    world.add_system_after("missing", desc("loose"), push("loose"));
    world.resource_mut::<Order>().unwrap().0.clear();
    world.run_schedule();
    assert_eq!(world.resource::<Order>().unwrap().0.last(), Some(&"loose"));
}

#[test]
fn parallel_plan_keeps_conflicts_in_different_waves() {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Parallel);
    world.add_system_with(
        SystemDesc {
            name: "write_a",
            reads: &[],
            writes: &["a"],
        },
        |_| {},
    );
    world.add_system_with(
        SystemDesc {
            name: "read_b",
            reads: &["b"],
            writes: &[],
        },
        |_| {},
    );
    world.add_system_with(
        SystemDesc {
            name: "write_a_too",
            reads: &["a"],
            writes: &["a"],
        },
        |_| {},
    );
    world.run_schedule();
    let plan = world.last_plan();
    // Systems that take the whole world keep schedule order against every earlier one (PR #706
    // review, B1): such a wave ran one system at a time anyway, so each gets its own.
    assert_eq!(plan, [vec!["write_a"], vec!["read_b"], vec!["write_a_too"]]);
    let graph = world.system_graph_json();
    assert!(graph.contains("write_a"));
    assert!(graph.contains("conflicts"));
    assert!(world.system_graph_dot().contains("digraph systems"));
    assert!(world.agent_surface().contains("archetypes"));
    for wave in plan {
        for (left, right) in wave.iter().zip(wave.iter().skip(1)) {
            let pair = (*left, *right);
            assert!(pair.0 == "write_a" && pair.1 == "read_b" || pair.0 != "write_a");
        }
    }
    let conflicting = plan
        .iter()
        .any(|wave| wave.contains(&"write_a") && wave.contains(&"write_a_too"));
    assert!(!conflicting);
}

#[test]
fn random_schedules_do_not_overlap_conflicts() {
    fn access(kind: usize) -> (&'static [&'static str], &'static [&'static str]) {
        match kind % 4 {
            0 => (&["a"], &["a"]),
            1 => (&["b"], &["b"]),
            2 => (&["a"], &[]),
            _ => (&[], &["c"]),
        }
    }
    fn overlaps(
        left: (&'static [&'static str], &'static [&'static str]),
        right: (&'static [&'static str], &'static [&'static str]),
    ) -> bool {
        left.1
            .iter()
            .any(|write| right.0.contains(write) || right.1.contains(write))
            || right
                .1
                .iter()
                .any(|write| left.0.contains(write) || left.1.contains(write))
    }
    let names = ["s0", "s1", "s2", "s3", "s4", "s5"];
    let mut state = 0x1234_5678_9abc_def0u64;
    for _ in 0..2_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Parallel);
        let count = 2 + (state as usize % 4);
        let mut chosen = Vec::new();
        for (index, name) in names.iter().copied().enumerate().take(count) {
            let kind = ((state >> (index * 3)) as usize) % 4;
            let (reads, writes) = access(kind);
            chosen.push((name, reads, writes));
            world.add_system_with(
                SystemDesc {
                    name,
                    reads,
                    writes,
                },
                |_| {},
            );
        }
        world.run_schedule();
        for wave in world.last_plan() {
            for left in 0..wave.len() {
                for right in (left + 1)..wave.len() {
                    let a = chosen.iter().find(|item| item.0 == wave[left]).unwrap();
                    let b = chosen.iter().find(|item| item.0 == wave[right]).unwrap();
                    assert!(!overlaps((a.1, a.2), (b.1, b.2)));
                }
            }
        }
    }
}

#[test]
fn property_spawn_insert_remove_matches_a_map() {
    let mut state = 0xdecafu64;
    let mut world = World::new(WorldDesc::default());
    let mut generations = Vec::new();
    let mut alive = Vec::new();
    let mut free = Vec::new();
    let mut values: BTreeMap<u32, i32> = BTreeMap::new();
    for step in 0..4_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        match state % 5 {
            0 | 1 => {
                let entity = world.spawn();
                if let Some(index) = free.pop() {
                    generations[index as usize] = entity.generation();
                    alive[index as usize] = true;
                    assert_eq!(entity.index(), index);
                } else {
                    generations.push(entity.generation());
                    alive.push(true);
                }
                let value = step % 17;
                world.insert(entity, Mark(value)).unwrap();
                values.insert(entity.index(), value);
            }
            2 => {
                if let Some((&index, _)) = values.iter().next() {
                    let entity = Entity::from_bits(
                        (u64::from(generations[index as usize]) << 32) | u64::from(index),
                    )
                    .unwrap();
                    world.remove::<Mark>(entity).unwrap();
                    values.remove(&index);
                }
            }
            3 => {
                if let Some((&index, _)) = values.iter().next() {
                    let entity = Entity::from_bits(
                        (u64::from(generations[index as usize]) << 32) | u64::from(index),
                    )
                    .unwrap();
                    world.despawn(entity).unwrap();
                    values.remove(&index);
                    alive[index as usize] = false;
                    free.push(index);
                }
            }
            _ => {
                if let Some(index) = alive
                    .iter()
                    .enumerate()
                    .find(|(_, live)| **live)
                    .map(|(index, _)| index as u32)
                {
                    let entity = Entity::from_bits(
                        (u64::from(generations[index as usize]) << 32) | u64::from(index),
                    )
                    .unwrap();
                    let next = values.get(&index).copied().unwrap_or(0).wrapping_add(1);
                    world.insert(entity, Mark(next)).unwrap();
                    values.insert(index, next);
                }
            }
        }
        let found: BTreeSet<u32> = world
            .entities_with::<Mark>()
            .into_iter()
            .map(|entity| entity.index())
            .collect();
        let expect: BTreeSet<u32> = values.keys().copied().collect();
        assert_eq!(found, expect);
        for (index, value) in &values {
            let entity = Entity::from_bits(
                (u64::from(generations[*index as usize]) << 32) | u64::from(*index),
            )
            .unwrap();
            assert_eq!(world.get::<Mark>(entity).copied(), Some(Mark(*value)));
        }
    }
}

#[test]
fn child_despawn_cascades() {
    let mut world = World::new(WorldDesc::default());
    let parent = world.spawn();
    let child = world.spawn();
    let grand = world.spawn();
    world.insert(child, ChildOf(parent)).unwrap();
    world.insert(grand, ChildOf(child)).unwrap();
    assert_eq!(world.get::<Children>(parent).unwrap().0, vec![child]);
    world.despawn(parent).unwrap();
    assert_eq!(world.alive_count(), 0);
    assert!(world.despawn(child).is_err());
}

#[test]
fn reflected_snapshots_round_trip_ron_and_binary() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Hit>("Hit");
    let entity = world.spawn();
    world.insert(entity, Hit(9)).unwrap();
    let ron = world.snapshot_ron().unwrap();
    let bytes = world.snapshot_binary().unwrap();
    assert_eq!(&bytes[0..4], b"MSNP");
    world.get_mut::<Hit>(entity).unwrap().0 = 1;
    world.restore_ron(&ron).unwrap();
    assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(9)));
    world.get_mut::<Hit>(entity).unwrap().0 = 2;
    world.restore_binary(&bytes).unwrap();
    assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(9)));
}

#[test]
fn two_worlds_and_deterministic_hashes_match_across_worker_counts() {
    let mut set = WorldSet::new();
    let left = set.add(World::new(WorldDesc::default()));
    let right = set.add(World::new(WorldDesc::default()));
    assert_ne!(left, right);
    assert!(set.get(left).is_some());
    assert!(set.get_mut(right).is_some());

    fn played() -> String {
        let mut world = World::new(WorldDesc::default());
        let entity = world.spawn();
        world.insert(entity, Position(0.0)).unwrap();
        world.insert(entity, Velocity(0.5)).unwrap();
        world.add_system("move", |world| {
            let entities = world.entities_with::<Velocity>();
            for entity in entities {
                let velocity = world
                    .get::<Velocity>(entity)
                    .copied()
                    .unwrap_or(Velocity(0.0));
                if let Some(position) = world.get_mut::<Position>(entity) {
                    position.0 += velocity.0;
                }
            }
        });
        for _ in 0..100 {
            world.run_schedule();
        }
        world.snapshot_column::<Position>("Position").unwrap()
    }
    assert_eq!(played(), played());
}

#[test]
fn storage_is_fixed_once_values_exist_and_alive_count_tracks_restores() {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world.insert(entity, Hit(3)).unwrap();
    let id = world.register_component::<Hit>("Hit", true);
    assert!(!world.component_is_sparse(id));
    assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(3)));
    let other = world.spawn();
    assert_eq!(world.alive_count(), 2);
    world.despawn(other).unwrap();
    assert_eq!(world.alive_count(), 1);
    let snap = world.snapshot_entities().unwrap();
    let mut fresh = World::new(WorldDesc::default());
    fresh.restore_entities(&snap).unwrap();
    assert_eq!(fresh.alive_count(), 1);
}

#[test]
fn query_changed_across_tick_wraparound() {
    let mut world = World::new(WorldDesc::default());
    // Run up to the edge of the u32 tick, where stamps wrap past zero.
    world
        .change_tick
        .store(u64::from(u32::MAX) - 1, Ordering::Relaxed);
    let entity = world.spawn();
    world.insert(entity, Hit(1)).unwrap();
    let mut changed = world.query_filtered::<Entity, query::Changed<Hit>>();
    changed.set_last_run(u32::MAX - 3);
    assert_eq!(changed.iter(&world).collect::<Vec<_>>(), vec![entity]);
    assert_eq!(changed.iter(&world).count(), 0, "nothing written since");
    world.run_schedule();
    world.run_schedule();
    world.get_mut::<Hit>(entity).unwrap().0 = 2;
    let stamp = world.component_stamp::<Hit>(entity).unwrap();
    assert!(stamp < 4, "the stamp wrapped: {stamp}");
    assert_eq!(changed.iter(&world).collect::<Vec<_>>(), vec![entity]);
    assert_eq!(changed.iter(&world).count(), 0);
}

#[test]
fn chunk_columns_are_64_byte_aligned() {
    #[derive(Clone, Copy)]
    struct Small(u8);
    impl Component for Small {}
    #[derive(Clone, Copy)]
    struct Wide([u32; 3]);
    impl Component for Wide {}

    let mut world = World::new(WorldDesc::default());
    for i in 0..3_000u32 {
        let entity = world.spawn();
        world.insert(entity, Small(i as u8)).unwrap();
        // Three archetypes: {Small}, {Small, Wide}, {Small, Wide, Position}.
        if i % 3 > 0 {
            world.insert(entity, Wide([i; 3])).unwrap();
        }
        if i % 3 == 2 {
            world.insert(entity, Position(i as f32)).unwrap();
        }
    }
    let mut checked = 0;
    for archetype in &world.archetypes[1..] {
        for addr in archetype.chunk_addrs() {
            assert_eq!(addr % 64, 0, "chunk at {addr:#x}");
            checked += 1;
        }
    }
    // 1,000 rows fit one chunk of each column: one, two and three columns.
    assert_eq!(checked, 6);
    let mut query = world.query::<(&Small, &Wide)>();
    assert!(query
        .iter(&world)
        .all(|(small, wide)| wide.0[0] as u8 == small.0));
}

#[test]
fn agent_ids_round_trip_and_refuse_junk() {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    let id = entity.agent_id();
    assert_eq!(id, format!("{}v{}", entity.index(), entity.generation()));
    assert_eq!(Entity::from_agent_id(&id), Some(entity));
    for junk in ["", "3", "v1", "3v", "3v0", "xv1", "3v1v2"] {
        assert_eq!(Entity::from_agent_id(junk), None, "{junk}");
    }
}

// ---------- change iteration by component id (ECS-11) ----------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hp(i32);
impl Component for Hp {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Armor(i32);
impl Component for Armor {}

fn hp_world(sparse: bool) -> (World, ComponentId) {
    let mut world = World::new(WorldDesc::default());
    let hp = world.register_component::<Hp>("test::Hp", sparse);
    (world, hp)
}

fn changed_list(world: &World, id: ComponentId, since: u64) -> Vec<Entity> {
    world.changed_since(id, since).collect()
}

#[test]
fn changed_since_reports_only_changed() {
    let (mut world, hp) = hp_world(false);
    let entities: Vec<Entity> = (0..100)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            entity
        })
        .collect();
    // A third of the even entities go through a `&mut Hp` query: they carry `Tag`, which also
    // puts them in a second archetype.
    for entity in entities.iter().step_by(6) {
        world.insert(*entity, Tag(0)).unwrap();
    }
    let since = world.advance_change_tick();
    for (i, entity) in entities.iter().enumerate().filter(|(i, _)| i % 2 == 0) {
        match i % 6 {
            0 => {}
            2 => world.get_mut::<Hp>(*entity).unwrap().0 += 1,
            _ => world.insert(*entity, Hp(-1)).unwrap(),
        }
    }
    let mut tagged = world.query_filtered::<&mut Hp, query::With<Tag>>();
    for value in tagged.iter_mut(&mut world) {
        value.0 += 1;
    }
    let mut got: Vec<u32> = changed_list(&world, hp, since)
        .iter()
        .map(|entity| entity.index())
        .collect();
    got.sort_unstable();
    let even: Vec<u32> = entities
        .iter()
        .step_by(2)
        .map(|entity| entity.index())
        .collect();
    assert_eq!(got, even);
    let last = world.advance_change_tick();
    assert!(changed_list(&world, hp, last).is_empty());
}

#[test]
fn changed_since_survives_archetype_move() {
    let (mut world, hp) = hp_world(false);
    let entity = world.spawn();
    world.insert(entity, Hp(1)).unwrap();
    let before_write = world.advance_change_tick();
    world.get_mut::<Hp>(entity).unwrap().0 = 2;
    let after_write = world.advance_change_tick();
    world.insert(entity, Armor(1)).unwrap();
    world.remove::<Armor>(entity).unwrap();
    world.insert(entity, Tag(1)).unwrap();
    assert_eq!(changed_list(&world, hp, before_write), vec![entity]);
    assert!(changed_list(&world, hp, after_write).is_empty());
}

#[test]
fn changed_since_covers_sparse_components() {
    let (mut world, hp) = hp_world(true);
    let entities: Vec<Entity> = (0..10)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            entity
        })
        .collect();
    let since = world.advance_change_tick();
    world.get_mut::<Hp>(entities[3]).unwrap().0 = 30;
    world.insert(entities[7], Hp(70)).unwrap();
    world.insert(entities[5], Tag(0)).unwrap();
    let mut got = changed_list(&world, hp, since);
    got.sort_unstable_by_key(|entity| entity.index());
    assert_eq!(got, vec![entities[3], entities[7]]);
    assert_eq!(
        changed_list(&world, hp, 0).len(),
        10,
        "every insert is a change"
    );
}

/// Seeded writes, inserts, removes and despawns over a table and a sparse component. Returns
/// what `changed_since` yields for each component and each `since`, after checking each set
/// against `changed::<T>`.
fn churned(seed: u64) -> Vec<Vec<Entity>> {
    use euc_math::{Rng, StreamId};
    let mut rng = Rng::stream(seed, StreamId::from_name("changed_since"));
    let mut world = World::new(WorldDesc::default());
    let hp = world.register_component::<Hp>("test::Hp", false);
    let armor = world.register_component::<Armor>("test::Armor", true);
    let mut live: Vec<Entity> = Vec::new();
    let mut marks = Vec::new();
    for _ in 0..400 {
        if rng.range_u32(0..8) == 0 {
            marks.push(world.advance_change_tick());
        }
        let pick = |rng: &mut Rng, len: usize| rng.range_u32(0..len as u32) as usize;
        match rng.range_u32(0..8) {
            0 | 1 => {
                let entity = world.spawn();
                world.insert(entity, Hp(0)).unwrap();
                live.push(entity);
            }
            _ if live.is_empty() => {}
            2 => {
                let entity = live.swap_remove(pick(&mut rng, live.len()));
                world.despawn(entity).unwrap();
            }
            3 => {
                let entity = live[pick(&mut rng, live.len())];
                world.insert(entity, Armor(1)).unwrap();
            }
            4 => {
                let entity = live[pick(&mut rng, live.len())];
                let _ = world.remove::<Armor>(entity);
            }
            5 => {
                let entity = live[pick(&mut rng, live.len())];
                if let Some(value) = world.get_mut::<Armor>(entity) {
                    value.0 += 1;
                }
            }
            6 => {
                let entity = live[pick(&mut rng, live.len())];
                let _ = world.remove::<Hp>(entity);
                world.insert(entity, Tag(0)).unwrap();
            }
            _ => {
                let entity = live[pick(&mut rng, live.len())];
                if let Some(value) = world.get_mut::<Hp>(entity) {
                    value.0 += 1;
                } else {
                    world.insert(entity, Hp(1)).unwrap();
                }
            }
        }
    }
    marks.insert(0, 0);
    let mut out = Vec::new();
    for since in marks {
        let hp_set: BTreeSet<u64> = world
            .changed_since(hp, since)
            .map(Entity::to_bits)
            .collect();
        let armor_set: BTreeSet<u64> = world
            .changed_since(armor, since)
            .map(Entity::to_bits)
            .collect();
        let hp_typed: BTreeSet<u64> = live
            .iter()
            .filter(|entity| world.changed::<Hp>(**entity, since))
            .map(|entity| entity.to_bits())
            .collect();
        let armor_typed: BTreeSet<u64> = live
            .iter()
            .filter(|entity| world.changed::<Armor>(**entity, since))
            .map(|entity| entity.to_bits())
            .collect();
        assert_eq!(hp_set, hp_typed, "table, since {since}");
        assert_eq!(armor_set, armor_typed, "sparse, since {since}");
        out.push(world.changed_since(hp, since).collect());
        out.push(world.changed_since(armor, since).collect());
    }
    out
}

#[test]
fn changed_since_matches_typed_changed() {
    for seed in [1, 2, 3] {
        let first = churned(seed);
        assert!(first.iter().any(|list| !list.is_empty()));
        assert_eq!(first, churned(seed), "same history, same order");
    }
}

#[test]
fn changed_since_reports_new_and_reused_entities() {
    for sparse in [false, true] {
        let (mut world, hp) = hp_world(sparse);
        let old = world.spawn();
        world.insert(old, Hp(1)).unwrap();
        let doomed = world.spawn();
        world.insert(doomed, Hp(2)).unwrap();
        let since = world.advance_change_tick();
        let fresh = world.spawn();
        world.insert(fresh, Hp(3)).unwrap();
        world.get_mut::<Hp>(doomed).unwrap().0 = 4;
        world.despawn(doomed).unwrap();
        assert_eq!(changed_list(&world, hp, since), vec![fresh]);
        let reused = world.spawn();
        world.insert(reused, Hp(5)).unwrap();
        assert_eq!(reused.index(), doomed.index(), "the index is reused");
        let got = changed_list(&world, hp, since);
        assert!(got.contains(&reused));
        assert!(!got.contains(&doomed), "the stale handle is not reported");
        assert_eq!(got.len(), 2);
    }
}

#[test]
fn changed_since_works_past_u32_ticks() {
    for sparse in [false, true] {
        let (mut world, hp) = hp_world(sparse);
        world
            .change_tick
            .store(u64::from(u32::MAX) - 2, Ordering::Relaxed);
        let a = world.spawn();
        world.insert(a, Hp(1)).unwrap();
        let b = world.spawn();
        world.insert(b, Hp(2)).unwrap();
        let since = world.advance_change_tick();
        world.get_mut::<Hp>(a).unwrap().0 = 10;
        while world.change_tick() <= u64::from(u32::MAX) + 2 {
            world.advance_change_tick();
        }
        let crossed = world.advance_change_tick();
        assert!(crossed > u64::from(u32::MAX));
        world.get_mut::<Hp>(b).unwrap().0 = 20;
        let mut got = changed_list(&world, hp, since);
        got.sort_unstable_by_key(|entity| entity.index());
        assert_eq!(got, vec![a, b], "writes on both sides of 2^32");
        assert!(world.changed::<Hp>(a, since) && world.changed::<Hp>(b, since));
        assert_eq!(changed_list(&world, hp, crossed), vec![b]);
        assert!(world.changed::<Hp>(b, crossed) && !world.changed::<Hp>(a, crossed));
    }
}

#[test]
fn changed_since_stale_since_reports_every_holder() {
    let (mut world, hp) = hp_world(false);
    let holders: Vec<Entity> = (0..3)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            entity
        })
        .collect();
    let bare = world.spawn();
    world.insert(bare, Tag(0)).unwrap();
    world.change_tick.store(1 << 40, Ordering::Relaxed);
    let stale = (1 << 40) - (1 << 31);
    assert_eq!(changed_list(&world, hp, stale), holders);
    assert!(holders
        .iter()
        .all(|entity| world.changed::<Hp>(*entity, stale)));
    assert!(changed_list(&world, hp, stale + 1).is_empty());
    assert!(
        changed_list(&world, hp, 1 << 41).is_empty(),
        "a future since"
    );
    assert!(!world.changed::<Hp>(holders[0], 1 << 41));
}

#[test]
fn reader_protocol_reports_each_write_once() {
    let (mut world, hp) = hp_world(false);
    let entities: Vec<Entity> = (0..8)
        .map(|i| {
            let entity = world.spawn();
            world.insert(entity, Hp(i)).unwrap();
            entity
        })
        .collect();
    let mut last = world.advance_change_tick();
    let mut seen = Vec::new();
    for round in 0..20usize {
        let written = entities[round % entities.len()];
        world.get_mut::<Hp>(written).unwrap().0 += 1;
        // Some rounds also run a query, which moves the change tick too.
        if round % 3 == 0 {
            let _ = world.query::<&Hp>().iter(&world).count();
        }
        let now = world.advance_change_tick();
        let tick = world.change_tick();
        let got: Vec<Entity> = world.changed_since(hp, last).collect();
        assert_eq!(
            world.change_tick(),
            tick,
            "changed_since does not move the tick"
        );
        last = now;
        seen.push(got);
        // A write right after the read lands in the next pass, not this one.
        if round % 4 == 1 {
            world.get_mut::<Hp>(written).unwrap().0 += 1;
            let now = world.advance_change_tick();
            assert_eq!(
                world.changed_since(hp, last).collect::<Vec<_>>(),
                vec![written]
            );
            last = now;
        }
    }
    for (round, got) in seen.iter().enumerate() {
        assert_eq!(
            got,
            &vec![entities[round % entities.len()]],
            "round {round}"
        );
    }
    world.advance_change_tick();
    assert!(world.changed_since(hp, last).next().is_none());
}

#[test]
fn component_id_finds_the_registered_name() {
    let (mut world, hp) = hp_world(false);
    let tag = world.register_component::<Tag>("test::Tag", true);
    assert_eq!(world.component_id("test::Hp"), Some(hp));
    assert_eq!(world.component_id("test::Tag"), Some(tag));
    assert_eq!(world.component_id("Hp"), None);
    assert_eq!(world.component_id_of::<Hp>(), Some(hp));
    assert_eq!(world.component_id_of::<Armor>(), None);
    let entity = world.spawn();
    world.insert(entity, Hp(1)).unwrap();
    assert_eq!(world.changed_since(ComponentId(999), 0).count(), 0);
}

#[test]
#[should_panic(expected = "component name `test::Hp` is registered for")]
fn duplicate_component_name_panics() {
    let (mut world, _) = hp_world(false);
    world.register_component::<Armor>("test::Hp", false);
}

#[test]
#[should_panic(expected = "it cannot also be registered as `test::Health`")]
fn component_renamed_panics() {
    let (mut world, _) = hp_world(false);
    world.register_component::<Hp>("test::Health", false);
}

#[test]
fn same_type_same_name_is_idempotent() {
    let (mut world, hp) = hp_world(false);
    assert_eq!(world.register_component::<Hp>("test::Hp", false), hp);
    assert_eq!(world.register_component::<Hp>("test::Hp", true), hp);
    assert_eq!(world.component_id("test::Hp"), Some(hp));
}

// ---------- `ChildOf` on the hook table (ECS-16) ----------

fn family(world: &mut World) -> (Entity, Entity, Entity) {
    let p1 = world.spawn();
    let p2 = world.spawn();
    let child = world.spawn();
    world.insert(child, ChildOf(p1)).unwrap();
    (p1, p2, child)
}

fn kids(world: &World, parent: Entity) -> Vec<Entity> {
    world
        .get::<Children>(parent)
        .map(|children| children.0.clone())
        .unwrap_or_default()
}

#[test]
fn reparent_moves_child_between_parents() {
    let mut world = World::new(WorldDesc::default());
    let (p1, p2, child) = family(&mut world);
    world.insert(child, ChildOf(p2)).unwrap();
    assert!(kids(&world, p1).is_empty());
    assert_eq!(kids(&world, p2), vec![child]);
    assert_eq!(world.get::<ChildOf>(child), Some(&ChildOf(p2)));
}

#[test]
fn removing_childof_unlinks_parent() {
    let mut world = World::new(WorldDesc::default());
    let (p1, _, child) = family(&mut world);
    world.remove::<ChildOf>(child).unwrap();
    assert!(kids(&world, p1).is_empty());
    assert!(world.get::<ChildOf>(child).is_none());
}

#[test]
fn despawning_old_parent_after_reparent_keeps_child() {
    let mut world = World::new(WorldDesc::default());
    let (p1, p2, child) = family(&mut world);
    world.insert(child, ChildOf(p2)).unwrap();
    world.despawn(p1).unwrap();
    assert!(world.is_alive(child));
    assert_eq!(kids(&world, p2), vec![child]);
    world.despawn(p2).unwrap();
    assert!(
        !world.is_alive(child),
        "the new parent's despawn still cascades"
    );
}

#[test]
fn despawning_former_parent_after_remove_keeps_child() {
    let mut world = World::new(WorldDesc::default());
    let (p1, _, child) = family(&mut world);
    world.remove::<ChildOf>(child).unwrap();
    world.despawn(p1).unwrap();
    assert!(world.is_alive(child));
}

#[test]
fn despawning_a_child_unlinks_it() {
    let mut world = World::new(WorldDesc::default());
    let (p1, _, child) = family(&mut world);
    world.despawn(child).unwrap();
    assert!(kids(&world, p1).is_empty());
}

#[test]
fn same_parent_again_is_a_no_op() {
    let mut world = World::new(WorldDesc::default());
    let (p1, _, child) = family(&mut world);
    let other = world.spawn();
    world.insert(other, ChildOf(p1)).unwrap();
    let before = world.component_stamp::<ChildOf>(child).unwrap();
    let children_before = world.component_stamp::<Children>(p1).unwrap();
    world.advance_change_tick();
    world.advance_change_tick();
    world.insert(child, ChildOf(p1)).unwrap();
    assert_eq!(world.component_stamp::<ChildOf>(child), Some(before));
    assert_eq!(world.component_stamp::<Children>(p1), Some(children_before));
    assert_eq!(kids(&world, p1), vec![child, other]);
}

#[test]
fn last_child_leaving_removes_children() {
    let mut world = World::new(WorldDesc::default());
    let (p1, p2, child) = family(&mut world);
    world.remove::<ChildOf>(child).unwrap();
    assert!(world.get::<Children>(p1).is_none(), "removed");
    world.insert(child, ChildOf(p1)).unwrap();
    world.insert(child, ChildOf(p2)).unwrap();
    assert!(world.get::<Children>(p1).is_none(), "re-parented away");
    let second = world.spawn();
    world.insert(second, ChildOf(p2)).unwrap();
    world.despawn(child).unwrap();
    assert_eq!(kids(&world, p2), vec![second]);
    world.despawn(second).unwrap();
    assert!(world.get::<Children>(p2).is_none(), "despawned");
}

#[test]
fn children_are_sorted_by_index() {
    let mut world = World::new(WorldDesc::default());
    let parent = world.spawn();
    let children: Vec<Entity> = (0..5).map(|_| world.spawn()).collect();
    for child in children.iter().rev() {
        world.insert(*child, ChildOf(parent)).unwrap();
    }
    assert_eq!(kids(&world, parent), children);
    world.remove::<ChildOf>(children[2]).unwrap();
    let mut expected = children.clone();
    expected.remove(2);
    assert_eq!(kids(&world, parent), expected);
}

#[test]
fn dead_self_and_cyclic_parents_are_refused() {
    let mut world = World::new(WorldDesc::default());
    let root = world.spawn();
    let child = world.spawn();
    let grand = world.spawn();
    world.insert(child, ChildOf(root)).unwrap();
    world.insert(grand, ChildOf(child)).unwrap();
    let dead = world.spawn();
    world.despawn(dead).unwrap();
    let snapshot = world.snapshot_ron().unwrap();
    assert_eq!(
        world.insert(root, ChildOf(dead)),
        Err(EcsError::Dead(dead.to_bits()))
    );
    assert_eq!(
        world.insert(root, ChildOf(root)),
        Err(EcsError::HierarchyCycle {
            child: root.to_bits(),
            parent: root.to_bits()
        })
    );
    assert_eq!(
        world.insert(root, ChildOf(grand)),
        Err(EcsError::HierarchyCycle {
            child: root.to_bits(),
            parent: grand.to_bits()
        })
    );
    // Re-parenting the child under its own grandchild is a cycle too.
    assert!(matches!(
        world.insert(child, ChildOf(grand)),
        Err(EcsError::HierarchyCycle { .. })
    ));
    assert_eq!(
        world.snapshot_ron().unwrap(),
        snapshot,
        "the world is unchanged"
    );
}

#[test]
fn children_cannot_be_inserted() {
    let mut world = World::new(WorldDesc::default());
    let parent = world.spawn();
    let other = world.spawn();
    assert_eq!(
        world.insert(parent, Children(vec![other])),
        Err(EcsError::EngineMaintained("Children"))
    );
    assert!(world.get::<Children>(parent).is_none());
}

#[test]
fn children_cannot_be_removed() {
    let mut world = World::new(WorldDesc::default());
    let (p1, _, child) = family(&mut world);
    assert_eq!(
        world.remove::<Children>(p1),
        Err(EcsError::EngineMaintained("Children"))
    );
    assert_eq!(kids(&world, p1), vec![child], "the hierarchy is unchanged");
    world.despawn(p1).unwrap();
    assert!(!world.is_alive(child), "the cascade still finds the child");
}

/// Three levels, with a re-parent and a remove before the snapshot.
fn tree(world: &mut World) -> Vec<Entity> {
    let ents: Vec<Entity> = (0..7).map(|_| world.spawn()).collect();
    world.insert(ents[1], ChildOf(ents[0])).unwrap();
    world.insert(ents[2], ChildOf(ents[0])).unwrap();
    world.insert(ents[3], ChildOf(ents[1])).unwrap();
    world.insert(ents[4], ChildOf(ents[1])).unwrap();
    world.insert(ents[4], ChildOf(ents[2])).unwrap();
    world.insert(ents[5], ChildOf(ents[3])).unwrap();
    world.insert(ents[6], ChildOf(ents[2])).unwrap();
    world.remove::<ChildOf>(ents[6]).unwrap();
    ents
}

#[test]
fn hierarchy_survives_snapshot_round_trip() {
    let mut world = World::new(WorldDesc::default());
    let ents = tree(&mut world);
    let ron = world.snapshot_ron().unwrap();
    let binary = world.snapshot_binary().unwrap();
    for restored in [
        {
            let mut w = World::new(WorldDesc::default());
            w.restore_ron(&ron).unwrap();
            w
        },
        {
            let mut w = World::new(WorldDesc::default());
            w.restore_binary(&binary).unwrap();
            w
        },
    ] {
        let mut restored = restored;
        for entity in &ents {
            assert_eq!(kids(&restored, *entity), kids(&world, *entity));
            assert_eq!(
                restored.get::<ChildOf>(*entity),
                world.get::<ChildOf>(*entity)
            );
            assert_eq!(
                restored.get::<Children>(*entity).is_some(),
                world.get::<Children>(*entity).is_some()
            );
        }
        assert_eq!(restored.snapshot_ron().unwrap(), ron);
        assert_eq!(restored.snapshot_binary().unwrap(), binary);
        // After the byte checks: a query moves the change tick, which MSNP records.
        let count = |w: &mut World| w.query::<&Children>().iter(w).count();
        assert_eq!(
            count(&mut restored),
            count(&mut world),
            "live and restored agree"
        );
        restored.despawn(ents[1]).unwrap();
        assert!(!restored.is_alive(ents[3]) && !restored.is_alive(ents[5]));
        assert!(
            restored.is_alive(ents[4]),
            "re-parented away before the snapshot"
        );
        assert!(kids(&restored, ents[0]) == vec![ents[2]]);
    }
}

#[test]
fn hierarchy_survives_restore_ron_known() {
    let mut world = World::new(WorldDesc::default());
    let ents = tree(&mut world);
    let ron = world.snapshot_ron().unwrap();
    let mut fresh = World::new(WorldDesc::default());
    let (restored, skipped) = fresh.restore_ron_known(&ron).unwrap();
    assert_eq!((restored, skipped), (1, Vec::<String>::new()));
    for entity in &ents {
        assert_eq!(kids(&fresh, *entity), kids(&world, *entity));
    }
}

#[test]
fn world_without_hierarchy_snapshots_as_before() {
    let build = |links: bool| {
        let mut world = World::new(WorldDesc::default());
        world.register_reflected::<Hit>("Hit");
        let a = world.spawn();
        let b = world.spawn();
        world.insert(a, Hit(1)).unwrap();
        world.insert(b, Hit(2)).unwrap();
        if links {
            world.insert(b, ChildOf(a)).unwrap();
            world.remove::<ChildOf>(b).unwrap();
        }
        world.snapshot_binary().unwrap()
    };
    let plain = build(false);
    assert_eq!(
        blake3::hash(&plain).to_hex().as_str(),
        WITHOUT_HIERARCHY_MSNP,
        "a world without a hierarchy snapshots byte for byte as before"
    );
    assert_eq!(
        build(true),
        plain,
        "links that were all removed leave no trace"
    );
}

/// The blake3 of `world_without_hierarchy_snapshots_as_before`'s MSNP, taken on `main` before
/// ECS-16.
const WITHOUT_HIERARCHY_MSNP: &str =
    "ca4ca94c32bba46781df3e7a657129e71df1b640ca8e508724254b52ca549901";

#[test]
fn restore_refuses_bad_childof_column() {
    let mut world = World::new(WorldDesc::default());
    let a = world.spawn();
    let b = world.spawn();
    let dead = world.spawn();
    world.insert(b, ChildOf(a)).unwrap();
    world.despawn(dead).unwrap();
    let good = world.snapshot_ron().unwrap();
    let bits = |entity: Entity| format!("{:016x}", entity.to_bits());
    let row_b = format!("Some(\"{}\")", bits(a));
    assert!(good.contains(&row_b), "{good}");
    let dead_parent = good.replace(&row_b, &format!("Some(\"{}\")", bits(dead)));
    let self_parent = good.replace(&row_b, &format!("Some(\"{}\")", bits(b)));
    // a -> b and b -> a.
    let cycle = good.replacen("None", &format!("Some(\"{}\")", bits(b)), 1);
    for bad in [dead_parent, self_parent, cycle] {
        let mut target = World::new(WorldDesc::default());
        target.register_reflected::<Hit>("Hit");
        let keep = target.spawn();
        target.insert(keep, Hit(9)).unwrap();
        let before = target.snapshot_ron().unwrap();
        assert!(
            matches!(target.restore_ron(&bad), Err(EcsError::Snapshot(_))),
            "{bad}"
        );
        assert_eq!(
            target.snapshot_ron().unwrap(),
            before,
            "the world is unchanged"
        );
    }
}

#[test]
fn removal_stamps_past_u32_are_exact() {
    let mut world = World::new(WorldDesc::default());
    let pos = world.register_component::<Position>("t::Position", false);
    let entities: Vec<Entity> = (0..4)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Position(i as f32)).unwrap();
            e
        })
        .collect();
    *world.change_tick.get_mut() = (1 << 32) - 2;
    assert!(world.track_removals(pos));
    let last = world.advance_change_tick();
    world.remove::<Position>(entities[0]).unwrap();
    let mid = world.advance_change_tick();
    assert_eq!(world.change_tick(), 1 << 32);
    world.remove::<Position>(entities[1]).unwrap();
    world.advance_change_tick();
    let removed = |since| world.removed_since(pos, since).unwrap().collect::<Vec<_>>();
    assert_eq!(removed(last), [entities[0], entities[1]]);
    assert_eq!(removed(mid), [entities[1]], "the stamp past 2^32 is exact");

    // A `since` more than 2^31 behind, with the log complete from then.
    let mut world = World::new(WorldDesc::default());
    let pos = world.register_component::<Position>("t::Position", false);
    let e = world.spawn();
    let kept = world.spawn();
    world.insert(e, Position(1.0)).unwrap();
    world.insert(kept, Position(2.0)).unwrap();
    assert!(world.track_removals(pos));
    let since = world.advance_change_tick();
    *world.change_tick.get_mut() = since + (1 << 31) + 10;
    world.remove::<Position>(e).unwrap();
    assert_eq!(
        world.removed_since(pos, since).unwrap().collect::<Vec<_>>(),
        [e],
        "exact records, no 2^31 window"
    );
    assert_eq!(
        world.changed_since(pos, since).collect::<Vec<_>>(),
        [kept],
        "changed_since reports every holder that far behind"
    );
}

#[test]
fn a_damaged_last_row_fails_the_restore_and_leaves_the_world_unchanged() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Hit>("Hit");
    for n in 0..4 {
        let e = world.spawn();
        world.insert(e, Hit(n)).unwrap();
    }
    let good = world.snapshot_ron().unwrap();
    // The last row, `Hit(3)`, no longer decodes.
    let at = good.rfind("Some(").expect("a row");
    let mut bad = good.clone();
    bad.insert(at + "Some(\"".len(), '!');
    assert_ne!(bad, good);

    let mut target = World::new(WorldDesc::default());
    target.register_reflected::<Hit>("Hit");
    let keep = target.spawn();
    target.insert(keep, Hit(9)).unwrap();
    let before = target.snapshot_ron().unwrap();
    assert!(matches!(
        target.restore_ron(&bad),
        Err(EcsError::Snapshot(_))
    ));
    assert_eq!(target.snapshot_ron().unwrap(), before, "restore_ron");
    assert!(target.restore_ron_known(&bad).is_err());
    assert_eq!(target.snapshot_ron().unwrap(), before, "restore_ron_known");
    let column = good_column(&world);
    let at = column.rfind("Some(").unwrap();
    let mut bad_column = column.clone();
    bad_column.insert(at + "Some(\"".len(), '!');
    assert!(target.restore_column::<Hit>(&bad_column).is_err());
    assert_eq!(target.snapshot_ron().unwrap(), before, "restore_column");

    target.restore_ron(&good).unwrap();
    assert_eq!(target.snapshot_ron().unwrap(), good);
}

fn good_column(world: &World) -> String {
    world.snapshot_column::<Hit>("Hit").unwrap()
}

#[test]
fn registered_names_are_the_worlds_own_copies() {
    // SCRIPT-15: a plugin library passes names that point into its own memory. The world keeps
    // a copy instead, so a name it hands out outlives the library. Text built at run time
    // stands in for the library's: the copy is equal text at another address.
    let system: &'static str = Box::leak(format!("copy.{}", "system").into_boxed_str());
    let component: &'static str = Box::leak(format!("Copy{}", "Hit").into_boxed_str());
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Hit>(component);
    world.add_system(system, |_: &mut World| {});
    let id = world.component_id_of::<Hit>().expect("registered");
    let named = world.component_name(id).expect("named");
    assert_eq!(named, component);
    assert_ne!(named.as_ptr(), component.as_ptr(), "the world keeps a copy");
    let listed = world.system_names().next().expect("one system");
    assert_eq!(listed, system);
    assert_ne!(listed.as_ptr(), system.as_ptr());
    assert_eq!(world.system_timings()[0].0.as_ptr(), listed.as_ptr());
    // One copy per distinct text: another world registering the same names shares it.
    let mut other = World::new(WorldDesc::default());
    other.register_reflected::<Hit>(component);
    other.add_system(system, |_: &mut World| {});
    let other_id = other.component_id_of::<Hit>().expect("registered");
    assert_eq!(
        other.component_name(other_id).map(str::as_ptr),
        Some(named.as_ptr())
    );
    assert_eq!(
        other.system_names().next().map(str::as_ptr),
        Some(listed.as_ptr())
    );
}

#[test]
fn registration_copies_through_the_worlds_interners() {
    // SCRIPT-23: a plugin library's registration code is its own copy of this crate, whose
    // sets start empty on every load. It must make its copies through the interners of the
    // world it registers into, which `World::new` filled with the host's functions. Counting
    // interners stand in for the host's: every copy registration makes goes through them.
    use std::cell::Cell;
    thread_local! {
        static NAMES: Cell<usize> = const { Cell::new(0) };
        static LISTS: Cell<usize> = const { Cell::new(0) };
        static TYPES: Cell<usize> = const { Cell::new(0) };
    }
    fn name(text: &'static str) -> &'static str {
        NAMES.with(|n| n.set(n.get() + 1));
        intern(text)
    }
    fn list(names: &'static [&'static str]) -> &'static [&'static str] {
        LISTS.with(|n| n.set(n.get() + 1));
        intern_list(names)
    }
    fn type_info(info: &'static euc_reflect::TypeInfo) -> &'static euc_reflect::TypeInfo {
        TYPES.with(|n| n.set(n.get() + 1));
        euc_reflect::detached(info)
    }
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    struct Copied {
        count: i64,
    }
    impl Component for Copied {}
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    struct Shared {
        level: i32,
    }
    impl Resource for Shared {}

    let mut world = World::new(WorldDesc::default());
    world.interners = Interners {
        name,
        list,
        type_info,
    };
    world.register_reflect::<Copied>();
    world.register_reflected::<Hit>("Hit");
    world.register_reflect_resource::<Shared>();
    world.add_system_with(
        SystemDesc {
            name: "copied.read",
            reads: &["Hit"],
            writes: &[],
        },
        |_: &mut World| {},
    );
    world.add_system_between("copied.read", "copied.last", plain_desc(), |_| {});
    world.add_fn_system(plan_pos).unwrap();
    let names = NAMES.with(Cell::get);
    let lists = LISTS.with(Cell::get);
    let types = TYPES.with(Cell::get);
    // Copied's path, Hit twice (register_reflected and register_component), Shared's path,
    // three system names, two anchors and plan_pos's one written type, at least.
    assert!(names >= 9, "names copied through the world: {names}");
    // Two lists per system desc.
    assert_eq!(lists, 6, "access lists copied through the world");
    // Copied and Shared.
    assert_eq!(types, 2, "type descriptions copied through the world");
    // A world from `World::new` uses this copy of the crate's own interners.
    let fresh = World::new(WorldDesc::default());
    assert!(std::ptr::fn_addr_eq(
        fresh.interners.name,
        intern as fn(&'static str) -> &'static str
    ));
}

fn plain_desc() -> SystemDesc {
    SystemDesc {
        name: "copied.between",
        reads: &[],
        writes: &[],
    }
}

// ---------- ECS-33: the cached schedule plan ----------

fn plan_pos(mut q: Query<&mut Position>) {
    for p in q.iter_mut() {
        p.0 += 1.0;
    }
}
fn plan_vel(mut q: Query<&mut Velocity>) {
    for v in q.iter_mut() {
        v.0 += 1.0;
    }
}
fn plan_read_pos(q: Query<&Position>) {
    for p in q.iter() {
        std::hint::black_box(p);
    }
}
fn plan_frame(mut q: Query<&mut Mark>) {
    for m in q.iter_mut() {
        m.0 += 1;
    }
}

/// Every run's cached plan equals a fresh plan, as systems are added (with anchors, in two
/// labels) between runs in both modes, and when an exclusive system runs another schedule from
/// inside its body.
#[test]
fn a_cached_plan_equals_a_fresh_replan() {
    use std::sync::atomic::{AtomicBool, AtomicU32};
    let mut world = World::new(WorldDesc::default());
    for _ in 0..4 {
        let e = world.spawn();
        world.insert(e, Position(0.0)).unwrap();
        world.insert(e, Velocity(0.0)).unwrap();
        world.insert(e, Mark(0)).unwrap();
    }
    let check = |world: &mut World| {
        for mode in [ExecutorMode::Parallel, ExecutorMode::Deterministic] {
            world.set_executor(mode);
            world.run_schedule();
            world.run_label(ScheduleLabel::Frame);
            for label in [ScheduleLabel::Tick, ScheduleLabel::Frame] {
                assert_eq!(
                    world.plans_held(label, mode),
                    1,
                    "{label:?} {mode:?}: one plan"
                );
                let [cached, fresh] = world.plan_against_fresh(label, mode);
                assert_eq!(cached, fresh, "{label:?} {mode:?}");
            }
            let shown: Vec<Vec<&str>> = world.last_plan().to_vec();
            let fresh = world.plan(ScheduleLabel::Frame, mode, None);
            assert_eq!(shown, fresh.names, "last_plan shows the last run's plan");
        }
    };
    world.add_fn_system(plan_pos).unwrap();
    world.add_fn_system(plan_vel).unwrap();
    check(&mut world);
    world.add_fn_system(plan_read_pos).unwrap();
    // A Deterministic world refuses the pair unordered (ECS-12e); the reader only looks.
    world.allow_ambiguity("plan_pos", "plan_read_pos");
    world
        .add_fn_system_to(ScheduleLabel::Frame, plan_frame)
        .unwrap();
    check(&mut world);
    world.add_system_before(
        "plan_vel",
        SystemDesc {
            name: "first",
            reads: &[],
            writes: &[],
        },
        |_| {},
    );
    world.add_system_after(
        "plan_pos",
        SystemDesc {
            name: "after_pos",
            reads: &["Position"],
            writes: &[],
        },
        |_| {},
    );
    check(&mut world);
    // An exclusive system that runs the Frame schedule from inside its body, while its own
    // body is out of its slot: the plans it makes and keeps match fresh ones.
    world
        .add_fn_system(|world: &mut World| world.run_label(ScheduleLabel::Frame))
        .unwrap();
    check(&mut world);
    check(&mut world);
    // A nested run of the schedule the outer run holds: the Tick run's exclusive system runs
    // Tick once more from inside its body. The nested run plans its own copy and puts it back
    // first; the outer run's copy is then dropped, so the cache holds one plan.
    static NEST: AtomicBool = AtomicBool::new(false);
    static NESTED: AtomicU32 = AtomicU32::new(0);
    world
        .add_fn_system(|world: &mut World| {
            if NEST.swap(false, Ordering::Relaxed) {
                NESTED.fetch_add(1, Ordering::Relaxed);
                world.run_schedule();
            }
        })
        .unwrap();
    for mode in [ExecutorMode::Parallel, ExecutorMode::Deterministic] {
        world.set_executor(mode);
        NEST.store(true, Ordering::Relaxed);
        world.run_schedule();
        assert_eq!(world.plans_held(ScheduleLabel::Tick, mode), 1, "{mode:?}");
        let [cached, fresh] = world.plan_against_fresh(ScheduleLabel::Tick, mode);
        assert_eq!(cached, fresh, "{mode:?}: the nested run's kept plan");
    }
    assert_eq!(NESTED.load(Ordering::Relaxed), 2, "each mode nested once");
    check(&mut world);
    // A run that panics keeps its plan: the next run's plan equals a fresh one, and so does
    // what `last_plan` shows.
    static PANIC: AtomicBool = AtomicBool::new(false);
    world.add_fn_system(plan_panics).unwrap();
    check(&mut world);
    for mode in [ExecutorMode::Parallel, ExecutorMode::Deterministic] {
        world.set_executor(mode);
        PANIC.store(true, Ordering::Relaxed);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.run_schedule()));
        assert!(ran.is_err(), "{mode:?}: the run panicked");
        assert_eq!(world.plans_held(ScheduleLabel::Tick, mode), 1, "{mode:?}");
        let [cached, fresh] = world.plan_against_fresh(ScheduleLabel::Tick, mode);
        assert_eq!(cached, fresh, "{mode:?}: the plan a panicking run kept");
        let shown: Vec<Vec<&str>> = world.last_plan().to_vec();
        assert_eq!(
            shown,
            world.plan(ScheduleLabel::Tick, mode, None).names,
            "{mode:?}"
        );
    }
    check(&mut world);

    fn plan_panics(q: Query<&Mark>) {
        if PANIC.swap(false, Ordering::Relaxed) {
            panic!("plan_panics: once");
        }
        assert!(q.iter().count() > 0);
    }
}

/// ECS-12a: every set configuration, set membership and allowed ambiguity moves the schedule
/// version on, so the next run's cached plan equals a fresh one and follows the new order.
#[test]
fn plan_cache_moves_on_set_changes() {
    const FIRST: SystemSet = SystemSet::new("first");
    const SECOND: SystemSet = SystemSet::new("second");
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    world.insert(e, Position(0.0)).unwrap();
    world.insert(e, Velocity(0.0)).unwrap();
    world
        .add_fn_system(plan_pos.into_system().in_set(SECOND))
        .unwrap();
    world.add_fn_system(plan_vel).unwrap();
    world.add_fn_system(plan_read_pos).unwrap();
    let check = |world: &mut World| -> Vec<Vec<&'static str>> {
        let mut plans = Vec::new();
        // A Deterministic world refuses a cycle (ECS-12e): only Parallel runs one.
        let modes: &[ExecutorMode] = if world.check_schedule(ScheduleLabel::Tick).is_ok() {
            &[ExecutorMode::Parallel, ExecutorMode::Deterministic]
        } else {
            &[ExecutorMode::Parallel]
        };
        for &mode in modes {
            world.set_executor(mode);
            world.run_schedule();
            assert_eq!(world.plans_held(ScheduleLabel::Tick, mode), 1, "{mode:?}");
            let [cached, fresh] = world.plan_against_fresh(ScheduleLabel::Tick, mode);
            assert_eq!(cached, fresh, "{mode:?}");
            plans.push(world.last_plan().iter().flatten().copied().collect());
        }
        plans
    };
    let mut version = world.schedule_version;
    let mut moved = |world: &World| {
        assert!(world.schedule_version > version, "the version moved on");
        version = world.schedule_version;
    };
    // The reader only looks, so either order will do; a Deterministic world refuses the pair
    // otherwise (ECS-12e).
    world.allow_ambiguity("plan_pos", "plan_read_pos");
    moved(&world);
    let before = check(&mut world);
    assert_eq!(before[1], vec!["plan_pos", "plan_vel", "plan_read_pos"]);
    world.add_to_set(ScheduleLabel::Tick, "plan_vel", FIRST);
    moved(&world);
    world
        .configure_set(ScheduleLabel::Tick, FIRST)
        .before(OrderTarget::Set(SECOND));
    moved(&world);
    // `plan_read_pos` is in no set and was added before FIRST first appeared, so it comes first.
    let after = check(&mut world);
    assert_eq!(after[1], vec!["plan_read_pos", "plan_vel", "plan_pos"]);
    world
        .configure_set(ScheduleLabel::Tick, SECOND)
        .in_set(FIRST);
    moved(&world);
    // A cycle now (SECOND inside FIRST, FIRST before SECOND): the plan still equals a fresh one,
    // and a Deterministic run is refused.
    check(&mut world);
    world.set_executor(ExecutorMode::Deterministic);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.run_schedule()));
    assert!(refused.is_err(), "a Deterministic world refuses the cycle");
}

/// A world whose slot 0 is dead one generation before the last, so its next spawn takes the
/// last generation (ECS-27).
fn world_one_before_last_generation() -> World {
    let mut world = World::new(WorldDesc::default());
    let first = world.spawn();
    let _second = world.spawn();
    world.despawn(first).unwrap();
    world.generations[first.index() as usize] = u32::MAX - 1;
    world
}

#[test]
fn a_slot_at_the_last_generation_is_retired_through_spawn() {
    let mut world = world_one_before_last_generation();
    let last = world.spawn();
    assert_eq!((last.index(), last.generation()), (0, u32::MAX));
    world.despawn(last).unwrap();
    assert!(!world.is_alive(last));
    // Never handed out again: not at generation 1, not at any generation.
    for _ in 0..4 {
        let next = world.spawn();
        assert_ne!(next.index(), 0, "the retired slot was reused: {next:?}");
    }
    assert!(!world.is_alive(last));
}

#[test]
fn a_slot_at_the_last_generation_is_retired_through_reserve() {
    let mut world = world_one_before_last_generation();
    let last = world.reserve_entity();
    assert_eq!((last.index(), last.generation()), (0, u32::MAX));
    world.flush_reserved();
    assert!(world.is_alive(last));
    world.despawn(last).unwrap();
    let reserved: Vec<Entity> = (0..3).map(|_| world.reserve_entity()).collect();
    assert!(
        reserved.iter().all(|entity| entity.index() != 0),
        "{reserved:?}"
    );
    world.flush_reserved();
    for entity in reserved {
        assert!(world.is_alive(entity), "the reservation was what spawned");
    }
}

#[test]
fn a_retired_slot_stays_retired_through_a_snapshot() {
    let mut world = world_one_before_last_generation();
    let last = world.spawn();
    let other = world.spawn();
    world.despawn(last).unwrap();
    world.despawn(other).unwrap();
    // The free list (just `other`) is ascending, so the snapshot leaves it out and the restore
    // derives it, skipping the retired slot.
    let text = world.snapshot_ron().unwrap();
    assert!(!text.contains("free:"), "{text}");
    let mut restored = World::new(WorldDesc::default());
    restored.restore_ron(&text).unwrap();
    let a = restored.spawn();
    let b = restored.spawn();
    let c = restored.spawn();
    for entity in [a, b, c] {
        assert_ne!(entity.index(), 0, "the retired slot was reused: {entity:?}");
    }
    assert_eq!(
        a,
        world.spawn(),
        "the restored world hands out the live one's ids"
    );

    // A snapshot that lists the retired slot as free is refused, and changes nothing.
    let bad = text.replacen("columns:", "free:Some([0]),columns:", 1);
    let mut fresh = World::new(WorldDesc::default());
    let err = fresh.restore_ron(&bad).unwrap_err();
    assert!(err.to_string().contains("index 0 is retired"), "{err}");
}

#[derive(Clone, Copy)]
struct Hooked;
impl Component for Hooked {
    const HOOKED: bool = true;
}

#[test]
fn only_hooked_types_join_the_hook_table() {
    let mut world = World::new(WorldDesc::default());
    let engine = world.hook_entries();
    assert_eq!(engine, 3, "EntityGuid, ChildOf, Children");
    let e = world.spawn();
    world.insert(e, Position(1.0)).unwrap();
    world.remove::<Position>(e).unwrap();
    world.despawn(e).unwrap();
    assert_eq!(
        world.hook_entries(),
        engine,
        "an unhooked type adds nothing"
    );
    let e = world.spawn();
    world.insert(e, Hooked).unwrap();
    world.insert(e, Hooked).unwrap();
    assert_eq!(world.hook_entries(), engine + 1, "once per hooked type");
}

/// ECS-45: counts its drops, by value.
struct Dropped(u32, std::sync::Arc<std::sync::Mutex<Vec<u32>>>);
impl Component for Dropped {}
impl Drop for Dropped {
    fn drop(&mut self) {
        self.1.lock().unwrap().push(self.0);
    }
}

/// ECS-45: a move between tables carries each value and its ticks, puts the last row in the
/// place it left, and drops only the removed value, once.
#[test]
fn an_archetype_move_keeps_values_and_ticks_and_drops_only_what_is_removed() {
    let drops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut world = World::new(WorldDesc::default());
    let entities: Vec<Entity> = (0..5u32)
        .map(|index| {
            let entity = world.spawn();
            world.insert(entity, Position(index as f32)).unwrap();
            world
                .insert(entity, Dropped(index, std::sync::Arc::clone(&drops)))
                .unwrap();
            world.insert(entity, Mark(-(index as i32))).unwrap();
            entity
        })
        .collect();
    let stamps: Vec<_> = entities
        .iter()
        .map(|e| world.component_stamp::<Position>(*e))
        .collect();
    world.advance_change_tick();
    // The same two edges for every entity, from the first row and from the middle.
    for index in [0usize, 2, 4, 1, 3] {
        let edges = world.archetype_edge_count();
        world.insert(entities[index], Velocity(9.0)).unwrap();
        world.remove::<Mark>(entities[index]).unwrap();
        if index != 0 {
            assert_eq!(world.archetype_edge_count(), edges, "no edge twice");
        }
    }
    assert!(drops.lock().unwrap().is_empty(), "a move drops no value");
    for (index, entity) in entities.iter().enumerate() {
        assert_eq!(
            world.get::<Position>(*entity),
            Some(&Position(index as f32))
        );
        assert_eq!(world.get::<Dropped>(*entity).unwrap().0, index as u32);
        assert_eq!(world.get::<Velocity>(*entity), Some(&Velocity(9.0)));
        assert_eq!(world.get::<Mark>(*entity), None);
        assert_eq!(world.component_stamp::<Position>(*entity), stamps[index]);
        assert_ne!(world.component_stamp::<Velocity>(*entity), stamps[index]);
    }
    world.remove::<Dropped>(entities[3]).unwrap();
    assert_eq!(*drops.lock().unwrap(), [3]);
    world.despawn(entities[0]).unwrap();
    assert_eq!(*drops.lock().unwrap(), [3, 0]);
    drop(world);
    let mut all = drops.lock().unwrap().clone();
    all.sort_unstable();
    assert_eq!(all, [0, 1, 2, 3, 4], "each value once");
}

/// ECS-45: a removed value whose `Drop` panics is dropped after its row has moved, so every
/// entity's values stay readable (the world runs on after a caught panic, ECS-26).
#[test]
fn a_panic_dropping_a_removed_value_leaves_every_row_whole() {
    struct Fuse(bool);
    impl Drop for Fuse {
        fn drop(&mut self) {
            assert!(!self.0, "fuse");
        }
    }
    impl Component for Fuse {}

    let mut world = World::new(WorldDesc::default());
    // Two tables of six: one row in each blows.
    let entities: Vec<Entity> = (0..12i32)
        .map(|n| {
            let entity = world.spawn();
            world.insert(entity, Hit(n)).unwrap();
            if n >= 6 {
                world.insert(entity, Mark(n)).unwrap();
                world.insert(entity, Tag(n as u8)).unwrap();
            }
            world.insert(entity, Fuse(n % 6 == 1)).unwrap();
            entity
        })
        .collect();
    for at in [1, 7] {
        let removed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            world.remove::<Fuse>(entities[at])
        }));
        assert!(removed.is_err());
        assert!(world.get::<Fuse>(entities[at]).is_none());
    }
    for (n, &entity) in (0i32..).zip(&entities) {
        assert_eq!(world.get::<Hit>(entity), Some(&Hit(n)));
        assert_eq!(world.get::<Fuse>(entity).is_some(), n % 6 != 1);
        if n >= 6 {
            assert_eq!(world.get::<Mark>(entity), Some(&Mark(n)));
            assert_eq!(world.get::<Tag>(entity), Some(&Tag(n as u8)));
        }
    }
}

/// ECS-45: a restore that drops tables drops the moves remembered into them, so a later table
/// at the same index with other columns is not taken for the old one.
#[test]
fn a_restore_forgets_moves_into_the_tables_it_drops() {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Hit>("Hit", false);
    world.register_component::<Mark>("Mark", false);
    world.register_component::<Tag>("Tag", false);
    let set = WorldRollbackSet::builder()
        .with::<Hit>()
        .with::<Mark>()
        .with::<Tag>()
        .bind(&world)
        .unwrap();
    let entity = world.spawn();
    world.insert(entity, Hit(1)).unwrap();
    let snap = world.capture_world(&set).unwrap();
    let edges = world.archetype_edge_count();

    // Hit → Hit + Mark, remembered in Hit's table; the restore drops that table.
    world.insert(entity, Mark(2)).unwrap();
    let dropped_at = world.archetype_count() - 1;
    world.restore_world(&snap).unwrap();
    assert_eq!(world.archetype_count(), dropped_at);
    assert_eq!(world.archetype_edge_count(), edges);

    // The next table takes its index.
    world.insert(entity, Tag(3)).unwrap();
    assert_eq!(world.archetype_count() - 1, dropped_at);
    world.remove::<Tag>(entity).unwrap();
    world.insert(entity, Mark(4)).unwrap();
    assert_eq!(world.get::<Mark>(entity), Some(&Mark(4)));
    assert_eq!(world.get::<Hit>(entity), Some(&Hit(1)));
    assert_eq!(world.get::<Tag>(entity), None);
}

/// ECS-45: a table's answer about hooked types is worked out again once another type is hooked,
/// and a table first seen without one still runs its hooks after.
#[test]
fn a_type_hooked_later_still_runs_its_hooks_on_despawn() {
    struct Owns;
    impl RelationKind for Owns {
        const NAME: &'static str = "test::Owns";
        const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
    }
    let mut world = World::new(WorldDesc::default());
    let plain: Vec<Entity> = (0..3).map(|_| world.spawn()).collect();
    for entity in &plain {
        world.insert(*entity, Hit(0)).unwrap();
    }
    world.despawn(plain[0]).unwrap();
    world
        .insert(plain[1], Relation::<Owns>::new(plain[2]))
        .unwrap();
    world.despawn(plain[2]).unwrap();
    assert!(!world.is_alive(plain[1]), "the cascade ran");
    let parent = world.spawn();
    let child = world.spawn();
    world.insert(child, ChildOf(parent)).unwrap();
    world.despawn(parent).unwrap();
    assert!(!world.is_alive(child));
}
