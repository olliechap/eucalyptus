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
    assert!(plan.iter().any(|wave| wave.len() >= 2));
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
fn perf_smoke_matches_the_budget_table() {
    let sample = measure_linear(128);
    let expect = (0..128).sum::<u32>() as u64;
    assert_eq!(sample.checksum, expect);
    assert!(measure_spawn(32) > 0 || sample.nanos < u128::MAX);
    assert_eq!(world_alive_after_despawn_smoke(), 0);
    assert_eq!(perf_budget::LINEAR_1M_NS, 600_000);
    assert_eq!(perf_budget::SPAWN_100K_NS, 6_000_000);
    assert_eq!(perf_budget::DESPAWN_100K_NS, 4_000_000);
    assert_eq!(perf_budget::SCHEDULE_500_NS, 1_000_000);
    assert_eq!(perf_budget::PARALLEL_1M_NS, 120_000);
    let _ = measure_schedule(2);
}

fn world_alive_after_despawn_smoke() -> usize {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world.despawn(entity).unwrap();
    world.alive_count()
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
#[ignore = "console-baseline hard limits; run in release with --ignored"]
fn perf_hard_limits() {
    let sample = measure_linear(1_000_000);
    assert_eq!(
        sample.checksum,
        (0..1_000_000u32).map(u64::from).sum::<u64>()
    );
    assert!(
        sample.nanos <= perf_budget::LINEAR_1M_NS,
        "linear {} ns",
        sample.nanos
    );
    let spawn = measure_spawn(100_000);
    assert!(spawn <= perf_budget::SPAWN_100K_NS, "spawn {spawn} ns");
    let despawn = measure_despawn(100_000);
    assert!(
        despawn <= perf_budget::DESPAWN_100K_NS,
        "despawn {despawn} ns"
    );
    let schedule = measure_schedule(500);
    assert!(
        schedule <= perf_budget::SCHEDULE_500_NS,
        "schedule {schedule} ns"
    );
}

// Perf probes for the budget table above. Kept here so the library ships no bench types.

#[derive(Clone, Copy)]
struct BenchA(u32);
impl Component for BenchA {}
#[derive(Clone, Copy)]
struct BenchB(#[allow(dead_code)] u32);
impl Component for BenchB {}

struct PerfSample {
    nanos: u128,
    checksum: u64,
}

/// Iterate `count` entities with two table components. Returns the checksum so the loop stays live.
fn measure_linear(count: usize) -> PerfSample {
    let mut world = World::new(WorldDesc::default());
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
        let _ = world.insert(entity, BenchB(1));
    }
    let start = std::time::Instant::now();
    let mut checksum = 0u64;
    for arch in &world.archetypes {
        arch.for_each::<BenchA>(|_, value| checksum = checksum.wrapping_add(u64::from(value.0)));
    }
    PerfSample {
        nanos: start.elapsed().as_nanos(),
        checksum,
    }
}

fn measure_spawn(count: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    let start = std::time::Instant::now();
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
    }
    let nanos = start.elapsed().as_nanos();
    std::hint::black_box(world.alive_count());
    nanos
}

fn measure_despawn(count: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    let mut entities = Vec::with_capacity(count);
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
        entities.push(entity);
    }
    let start = std::time::Instant::now();
    for entity in entities {
        let _ = world.despawn(entity);
    }
    let nanos = start.elapsed().as_nanos();
    std::hint::black_box(world.alive_count());
    nanos
}

fn measure_schedule(systems: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    for index in 0..systems {
        let name: &'static str = leak_name(index);
        world.add_system(name, |_| {});
    }
    let start = std::time::Instant::now();
    world.run_schedule();
    start.elapsed().as_nanos()
}

fn leak_name(index: usize) -> &'static str {
    let label = format!("sys{index}");
    Box::leak(label.into_boxed_str())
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
