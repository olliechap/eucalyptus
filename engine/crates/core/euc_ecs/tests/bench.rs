//! The module spec's performance budgets as perf-gate benchmarks (ECS-08).
//!
//! Each `bench_*` test is ignored; the perf gate runs them in release with `--ignored bench_`
//! and judges the samples `euc_verify_harness::bench` logs against `verify/baselines/` and the
//! spec's hard limits. Nothing here asserts a time (README rule 11). The standard fixtures from
//! item 19 of the spec (simple entities, characters, high churn) also run in a smoke mode at
//! 10,000 entities inside `cargo test`, so they keep building and working.
//!
//! `bench_changed_since` (ECS-11) times change iteration by `ComponentId` over 100k entities
//! in 8 archetypes with 1% changed.
//!
//! `bench_relation_link` and `bench_relation_cascade_despawn` (ECS-13) time relating,
//! retargeting and unrelating, and a `Cascade` despawn through relation sources.
//!
//! Not measured yet: `bench_change_ticks` (there is no untracked mutable path to compare with)
//! and the memory-per-entity metric (an `ecs.memory` metric, not a benchmark).

use euc_ecs::{
    ChildOf, ColumnSnapshot, Component, DespawnPolicy, Entity, EntityGuid, ExecutorMode,
    QueryState, Relation, RelationKind, Res, RollbackSet, SpawnCommands, World, WorldDesc,
    WorldRollbackSet, WorldSnapshot,
};
use euc_kernel::{JobSystem, Stopwatch};
use euc_math::{Rng, StreamId};
use euc_verify_harness::bench::{measure, record, sample_count};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const SMOKE: usize = 10_000;

// ---------- fixtures ----------

/// 32 bytes, as the iteration budget asks.
#[derive(Clone, Copy, Default)]
struct A([u64; 4]);
impl Component for A {}

#[derive(Clone, Copy, Default)]
struct B([u64; 4]);
impl Component for B {}

/// A table component that entities gain and lose.
#[derive(Clone, Copy)]
struct Moved(#[allow(dead_code)] u32);
impl Component for Moved {}

/// A sparse tag.
#[derive(Clone, Copy)]
struct Tag;
impl Component for Tag {}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Pos([f32; 3]);
impl Component for Pos {}
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Vel([f32; 3]);
impl Component for Vel {}
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Health(i32, i32);
impl Component for Health {}
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Facing(f32);
impl Component for Facing {}
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Team(u8);
impl Component for Team {}
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Anim(u16, f32);
impl Component for Anim {}

/// `count` simple entities with `A` and `B`.
fn simple(count: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    for index in 0..count {
        let entity = world.spawn();
        world.insert(entity, A([index as u64; 4])).unwrap();
        world.insert(entity, B::default()).unwrap();
    }
    world
}

/// A world whose six character components snapshot by name.
fn character_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Pos>("Pos");
    world.register_reflected::<Vel>("Vel");
    world.register_reflected::<Health>("Health");
    world.register_reflected::<Facing>("Facing");
    world.register_reflected::<Team>("Team");
    world.register_reflected::<Anim>("Anim");
    world
}

fn character(world: &mut World, entity: Entity, index: usize) {
    let f = index as f32;
    world.insert(entity, Pos([f, 0.0, -f])).unwrap();
    world.insert(entity, Vel([1.0, 0.0, 0.5])).unwrap();
    world.insert(entity, Health(100, 100)).unwrap();
    world.insert(entity, Facing(f * 0.01)).unwrap();
    world.insert(entity, Team((index % 4) as u8)).unwrap();
    world
        .insert(entity, Anim((index % 32) as u16, 0.0))
        .unwrap();
}

/// `count` characters with six components each.
fn characters(count: usize) -> World {
    let mut world = character_world();
    for index in 0..count {
        let entity = world.spawn();
        character(&mut world, entity, index);
    }
    world
}

/// How many entities `churn` replaces each run.
struct ChurnRate(usize);
impl euc_ecs::Resource for ChurnRate {}

/// High churn: each run despawns the oldest `ChurnRate` entities and spawns as many through
/// commands.
fn churn(rate: Res<ChurnRate>, live: euc_ecs::Query<Entity>, mut commands: SpawnCommands) {
    for entity in live.iter().take(rate.0) {
        commands.despawn(entity);
        let spawned = commands.spawn();
        commands.insert(spawned, A::default());
    }
}

fn churning(count: usize) -> World {
    let mut world = simple(count);
    world.insert_resource(ChurnRate(count / 10));
    world.add_fn_system(churn).unwrap();
    world
}

// ---------- measured bodies, sized so the smoke test can run them small ----------

fn iterate(world: &mut World, query: &mut QueryState<(&'static A, &'static mut B)>) -> u64 {
    let mut sum = 0u64;
    for (a, b) in query.iter_mut(world) {
        b.0[0] = a.0[0].wrapping_add(1);
        sum = sum.wrapping_add(b.0[0]);
    }
    sum
}

/// Spawns `count` entities with a bundle of five components through one system's commands: as one
/// batch, or with a `spawn_bundle` for each.
fn spawn_with_commands(count: usize, batched: bool) -> World {
    struct Count(usize, bool);
    impl euc_ecs::Resource for Count {}
    fn spawner(count: Res<Count>, mut commands: SpawnCommands) {
        let bundles = (0..count.0).map(|index| {
            let f = index as f32;
            (
                Pos([f, 0.0, 0.0]),
                Vel::default(),
                Health(1, 1),
                Facing(f),
                Team(1),
            )
        });
        if count.1 {
            commands.spawn_batch(bundles);
        } else {
            for bundle in bundles {
                commands.spawn_bundle(bundle);
            }
        }
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(Count(count, batched));
    world.add_fn_system(spawner).unwrap();
    world.run_schedule();
    world
}

fn spawn_batch(count: usize) -> World {
    spawn_with_commands(count, true)
}

/// `spawn_batch` with all five components tracked for removal records (ECS-19).
fn spawn_batch_tracked(count: usize) -> World {
    let mut world = spawn_batch(count);
    let ids = [
        world.register_component::<Pos>("bench::Pos", false),
        world.register_component::<Vel>("bench::Vel", false),
        world.register_component::<Health>("bench::Health", false),
        world.register_component::<Facing>("bench::Facing", false),
        world.register_component::<Team>("bench::Team", false),
    ];
    for id in ids {
        assert!(world.track_removals(id));
    }
    world
}

/// Samples of `run` on a fresh `setup()` each, in ms; setup is not timed.
fn timed<S>(bench: &str, mut setup: impl FnMut() -> S, mut run: impl FnMut(&mut S)) {
    let mut samples = Vec::new();
    for warm in std::iter::once(true).chain(std::iter::repeat_n(false, sample_count())) {
        let mut state = setup();
        let clock = Stopwatch::start();
        run(&mut state);
        let ms = clock.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&mut state);
        if !warm {
            samples.push(ms);
        }
    }
    record(bench, "ms", &samples);
}

/// Samples of one op, in ns: `ops` operations per timed run of `run`.
fn per_op(bench: &str, ops: usize, mut run: impl FnMut()) {
    run();
    let samples: Vec<f64> = (0..sample_count())
        .map(|_| {
            let clock = Stopwatch::start();
            run();
            clock.elapsed().as_secs_f64() * 1e9 / ops as f64
        })
        .collect();
    record(bench, "ns", &samples);
}

fn toggle_moved(world: &mut World, entities: &[Entity]) {
    for (index, entity) in entities.iter().enumerate() {
        world.insert(*entity, Moved(index as u32)).unwrap();
    }
    for entity in entities {
        world.remove::<Moved>(*entity).unwrap();
    }
}

fn toggle_tag(world: &mut World, entities: &[Entity]) {
    for entity in entities {
        world.insert(*entity, Tag).unwrap();
    }
    for entity in entities {
        world.remove::<Tag>(*entity).unwrap();
    }
}

fn sparse_world(count: usize) -> (World, Vec<Entity>) {
    let mut world = simple(count);
    world.register_component::<Tag>("Tag", true);
    let entities = world.entities().collect();
    (world, entities)
}

/// Entities of `world` in a seeded random order, for cache-cold gets.
fn shuffled(world: &World, take: usize) -> Vec<Entity> {
    let mut entities: Vec<Entity> = world.entities().collect();
    let mut rng = Rng::stream(19, StreamId(3));
    for i in (1..entities.len()).rev() {
        let j = (rng.f32() * (i + 1) as f32) as usize % (i + 1);
        entities.swap(i, j);
    }
    entities.truncate(take);
    entities
}

fn random_gets(world: &World, order: &[Entity]) -> u64 {
    order
        .iter()
        .filter_map(|entity| world.get::<A>(*entity))
        .fold(0u64, |sum, a| sum.wrapping_add(a.0[0]))
}

fn schedule_world(systems: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    for index in 0..systems {
        let name: &'static str = Box::leak(format!("bench.empty{index}").into_boxed_str());
        world.add_system(name, |_| {});
    }
    world.set_executor(ExecutorMode::Parallel);
    world
}

/// A marker for the entities a scoped rollback set captures.
#[derive(Clone, Copy)]
struct Predicted;
impl Component for Predicted {}

/// `count` characters, the four predicted columns a rollback restores, and their capture.
fn predicted_columns(count: usize) -> (World, ColumnSnapshot, Vec<Entity>) {
    let world = characters(count);
    let set = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Facing>()
        .with::<Anim>()
        .bind(&world)
        .unwrap();
    let snap = world.capture_columns(&set).unwrap();
    let entities = world.entities().collect();
    (world, snap, entities)
}

/// Changes every predicted value, as a mispredicted window does.
fn mispredict(world: &mut World, entities: &[Entity], step: f32) {
    for entity in entities {
        world.get_mut::<Pos>(*entity).unwrap().0[0] += step;
        world.get_mut::<Vel>(*entity).unwrap().0[1] += step;
        world.get_mut::<Facing>(*entity).unwrap().0 += step;
        world.get_mut::<Anim>(*entity).unwrap().1 += step;
    }
}

/// `count` characters with eight `Copy` components each, and the set of all eight. One entity in
/// 200 lacks `B` at capture and one in 200 more lacks `A` after it, so a window can make 1% of
/// the entities gain or lose a set component.
fn rollback_world(count: usize) -> (World, RollbackSet, Vec<Entity>) {
    let mut world = characters(count);
    world.register_component::<A>("bench::A", false);
    world.register_component::<B>("bench::B", false);
    let entities: Vec<Entity> = world.entities().collect();
    for (index, entity) in entities.iter().enumerate() {
        world.insert(*entity, A([index as u64; 4])).unwrap();
        if index % 200 != 100 {
            world.insert(*entity, B::default()).unwrap();
        }
    }
    let set = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Health>()
        .with::<Facing>()
        .with::<Team>()
        .with::<Anim>()
        .with::<A>()
        .with::<B>()
        .bind(&world)
        .unwrap();
    (world, set, entities)
}

/// Every value of the eight changed, and 1% of the entities gain or lose one set component.
fn mispredict_all(world: &mut World, entities: &[Entity]) {
    for (index, entity) in entities.iter().enumerate() {
        world.get_mut::<Pos>(*entity).unwrap().0[0] += 1.0;
        world.get_mut::<Vel>(*entity).unwrap().0[1] += 1.0;
        world.get_mut::<Health>(*entity).unwrap().0 -= 1;
        world.get_mut::<Facing>(*entity).unwrap().0 += 1.0;
        world.get_mut::<Team>(*entity).unwrap().0 ^= 1;
        world.get_mut::<Anim>(*entity).unwrap().1 += 1.0;
        match index % 200 {
            0 => world.remove::<A>(*entity).unwrap(),
            100 => world.insert(*entity, B([1; 4])).unwrap(),
            _ => {
                world.get_mut::<A>(*entity).unwrap().0[0] += 1;
                world.get_mut::<B>(*entity).unwrap().0[0] += 1;
            }
        }
    }
}

/// `count` characters, 16 of them `Predicted`, and a six-component set scoped to them.
fn scoped_world(count: usize) -> (World, RollbackSet) {
    let mut world = characters(count);
    world.register_component::<Predicted>("bench::Predicted", false);
    let entities: Vec<Entity> = world.entities().collect();
    for entity in entities.iter().step_by(count / 16).take(16) {
        world.insert(*entity, Predicted).unwrap();
    }
    let set = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Health>()
        .with::<Facing>()
        .with::<Team>()
        .with::<Anim>()
        .scope::<Predicted>()
        .bind(&world)
        .unwrap();
    (world, set)
}

/// Every value of the scoped set's six changed on `entities`.
fn mispredict_scoped(world: &mut World, entities: &[Entity]) {
    for entity in entities {
        world.get_mut::<Pos>(*entity).unwrap().0[0] += 1.0;
        world.get_mut::<Vel>(*entity).unwrap().0[1] += 1.0;
        world.get_mut::<Health>(*entity).unwrap().0 -= 1;
        world.get_mut::<Facing>(*entity).unwrap().0 += 1.0;
        world.get_mut::<Team>(*entity).unwrap().0 ^= 1;
        world.get_mut::<Anim>(*entity).unwrap().1 += 1.0;
    }
}

/// Samples of `run` on `state`, in ms, after an untimed `prepare` each.
fn timed_on<S>(
    bench: &str,
    state: &mut S,
    mut prepare: impl FnMut(&mut S),
    mut run: impl FnMut(&mut S),
) {
    let mut samples = Vec::new();
    for warm in std::iter::once(true).chain(std::iter::repeat_n(false, sample_count())) {
        prepare(state);
        let clock = Stopwatch::start();
        run(state);
        let ms = clock.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&mut *state);
        if !warm {
            samples.push(ms);
        }
    }
    record(bench, "ms", &samples);
}

/// The P1-scale rollback world (ECS-23): 2,000 characters with six components, 1 in 20 a
/// parent of two of them and 1 in 10 holding a guid, a `Tick` schedule that moves them and
/// steps their animation, and the set of everything it holds.
fn p1_world() -> (World, WorldRollbackSet, Vec<Entity>) {
    let mut world = characters(2_000);
    let entities: Vec<Entity> = world.entities().collect();
    for (index, entity) in entities.iter().enumerate() {
        if index % 20 == 0 {
            world.insert(entities[index + 1], ChildOf(*entity)).unwrap();
            world.insert(entities[index + 2], ChildOf(*entity)).unwrap();
        }
        if index % 10 == 0 {
            world
                .assign_guid(*entity, EntityGuid(index as u64 + 1))
                .unwrap();
        }
    }
    world.add_fn_system(p1_move).unwrap();
    world.add_fn_system(p1_animate).unwrap();
    let set = WorldRollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Health>()
        .with::<Facing>()
        .with::<Team>()
        .with::<Anim>()
        .bind(&world)
        .unwrap();
    (world, set, entities)
}

fn p1_move(mut movers: euc_ecs::Query<(&mut Pos, &Vel)>) {
    for (pos, vel) in movers.iter_mut() {
        pos.0[0] += vel.0[0] * 0.016;
        pos.0[2] += vel.0[2] * 0.016;
    }
}

fn p1_animate(mut anims: euc_ecs::Query<(&mut Anim, &Facing)>) {
    for (anim, facing) in anims.iter_mut() {
        anim.1 += 0.016 + facing.0 * 0.001;
    }
}

/// A mispredicted window over the P1 world: every value changed, a few entities despawned and
/// as many spawned.
fn p1_mispredict(world: &mut World, entities: &[Entity]) {
    mispredict(world, entities, 1.0);
    let spawned: Vec<Entity> = world
        .entities()
        .filter(|entity| entity.index() as usize >= entities.len())
        .collect();
    for entity in spawned {
        world.despawn(entity).unwrap();
    }
    for index in 0..8 {
        let entity = world.spawn();
        character(world, entity, index);
    }
}

/// One rollback: restore the oldest frame, then re-simulate eight, capturing before each.
fn p1_rollback_8(world: &mut World, set: &WorldRollbackSet, ring: &mut [WorldSnapshot]) {
    let (oldest, rest) = ring.split_first_mut().expect("a ring of nine");
    world.restore_world(oldest).unwrap();
    world.run_schedule();
    for snap in rest.iter_mut().take(8) {
        world.capture_world_into(set, snap).unwrap();
        world.run_schedule();
    }
}

// ---------- the parallel iteration fixture ----------

macro_rules! shards {
    ($($a:ident $b:ident $system:ident),*) => {
        $(
            #[derive(Clone, Copy, Default)]
            struct $a([u64; 4]);
            impl Component for $a {}
            #[derive(Clone, Copy, Default)]
            struct $b([u64; 4]);
            impl Component for $b {}
            fn $system(mut q: euc_ecs::Query<(&$a, &mut $b)>) {
                for (a, b) in q.iter_mut() {
                    b.0[0] = a.0[0].wrapping_add(1);
                }
            }
        )*

        /// `count` entities in 14 shards, each with its own component pair and system, so one
        /// parallel wave iterates them on 14 workers at once.
        fn sharded(count: usize, jobs: Arc<JobSystem>) -> World {
            let mut world = World::new(WorldDesc::default());
            let mut shard = 0usize;
            let per = count.div_ceil(14);
            $(
                for index in 0..per.min(count.saturating_sub(shard * per)) {
                    let entity = world.spawn();
                    world.insert(entity, $a([index as u64; 4])).unwrap();
                    world.insert(entity, $b::default()).unwrap();
                }
                world.add_fn_system($system).unwrap();
                shard += 1;
            )*
            let _ = shard;
            world.set_executor(ExecutorMode::Parallel);
            world.set_job_system(jobs);
            world
        }
    };
}

shards!(
    A0 B0 s0, A1 B1 s1, A2 B2 s2, A3 B3 s3, A4 B4 s4, A5 B5 s5, A6 B6 s6,
    A7 B7 s7, A8 B8 s8, A9 B9 s9, A10 B10 s10, A11 B11 s11, A12 B12 s12, A13 B13 s13
);

/// `count` entities with `Health` spread over 8 archetypes (every mix of `Pos`, `Vel` and
/// `Facing`), 1% of them written after the returned change tick (ECS-11).
fn changed_world(count: usize) -> (World, euc_ecs::ComponentId, u64) {
    let mut world = World::new(WorldDesc::default());
    let health = world.register_component::<Health>("bench::Health", false);
    for i in 0..count {
        let entity = world.spawn();
        world.insert(entity, Health(1, 1)).unwrap();
        if i & 1 != 0 {
            world.insert(entity, Pos::default()).unwrap();
        }
        if i & 2 != 0 {
            world.insert(entity, Vel::default()).unwrap();
        }
        if i & 4 != 0 {
            world.insert(entity, Facing::default()).unwrap();
        }
    }
    let since = world.advance_change_tick();
    let entities: Vec<Entity> = world.entities().collect();
    for entity in entities.iter().step_by(100) {
        world.get_mut::<Health>(*entity).unwrap().0 -= 1;
    }
    (world, health, since)
}

fn count_changed(world: &World, id: euc_ecs::ComponentId, since: u64) -> usize {
    world.changed_since(id, since).count()
}

// ---------- smoke ----------

#[test]
fn fixtures_run_in_smoke_mode() {
    let mut world = simple(SMOKE);
    let mut query = world.query::<(&A, &mut B)>();
    assert_ne!(iterate(&mut world, &mut query), 0);

    let mut world = sharded(SMOKE, Arc::new(JobSystem::new(2)));
    world.run_schedule();
    assert_eq!(world.last_plan().len(), 1, "every shard in one wave");
    assert_eq!(world.alive_count(), SMOKE);

    assert_eq!(spawn_with_commands(SMOKE, false).alive_count(), SMOKE);
    let mut world = spawn_batch(SMOKE);
    assert_eq!(world.alive_count(), SMOKE);
    let entities: Vec<Entity> = world.entities().collect();
    for entity in entities {
        world.despawn(entity).unwrap();
    }
    assert_eq!(world.alive_count(), 0);

    let mut world = spawn_batch_tracked(SMOKE);
    let entities: Vec<Entity> = world.entities().collect();
    let since = world.advance_change_tick();
    for entity in entities {
        world.despawn(entity).unwrap();
    }
    assert_eq!(world.removals_since(since).unwrap().count(), 5 * SMOKE);

    let mut world = simple(SMOKE);
    let entities: Vec<Entity> = world.entities().collect();
    toggle_moved(&mut world, &entities);
    let (mut world, entities) = sparse_world(SMOKE);
    toggle_tag(&mut world, &entities);

    let world = simple(SMOKE);
    let order = shuffled(&world, SMOKE);
    assert_eq!(order.len(), SMOKE);
    assert_ne!(random_gets(&world, &order), 0);

    let mut world = schedule_world(500);
    world.run_schedule();

    let world = characters(SMOKE);
    assert!(!world.snapshot_binary().unwrap().is_empty());
    let (mut world, snap, entities) = predicted_columns(2_000);
    mispredict(&mut world, &entities, 1.0);
    let report = world.restore_columns(&snap).unwrap();
    assert_eq!(report.restored, 2_000);
    assert_eq!(world.get::<Pos>(entities[7]).unwrap().0[0], 7.0);

    let (mut world, set, entities) = rollback_world(SMOKE);
    let mut snap = world.capture_columns(&set).unwrap();
    mispredict_all(&mut world, &entities);
    assert_eq!(
        world.restore_columns(&snap).unwrap().restored as usize,
        SMOKE
    );
    world.capture_columns_into(&set, &mut snap).unwrap();
    assert_eq!(snap.entities().len(), SMOKE);

    let (mut world, set) = scoped_world(SMOKE);
    let snap = world.capture_columns(&set).unwrap();
    assert_eq!(snap.entities().len(), 16);
    let scoped = snap.entities().to_vec();
    mispredict_scoped(&mut world, &scoped);
    assert_eq!(world.restore_columns(&snap).unwrap().restored, 16);

    let (mut world, set, entities) = p1_world();
    let mut ring: Vec<WorldSnapshot> = (0..9).map(|_| world.capture_world(&set).unwrap()).collect();
    let before = world.snapshot_ron().unwrap();
    p1_mispredict(&mut world, &entities);
    p1_rollback_8(&mut world, &set, &mut ring);
    world.restore_world(&ring[0]).unwrap();
    assert_eq!(world.snapshot_ron().unwrap(), before);

    let mut world = churning(SMOKE);
    world.run_fixed_ticks(3);
    assert_eq!(world.alive_count(), SMOKE, "churn replaces what it removes");

    let (world, health, since) = changed_world(SMOKE);
    assert_eq!(count_changed(&world, health, since), SMOKE / 100);

    let (mut world, targets, sources) = relation_world(100, SMOKE);
    relation_link(&mut world, &targets, &sources);
    assert!(world.sources::<OwnedBy>(targets[0]).is_empty());
    relation_link(&mut world, &targets, &sources);

    let (mut world, targets) = cascade_world(100, 100);
    assert_eq!(world.alive_count(), 10_100);
    despawn_targets(&mut world, &targets);
    assert_eq!(world.alive_count(), 0);
}

/// A `Cascade` relation kind for the relation benches (ECS-13).
struct OwnedBy;
impl RelationKind for OwnedBy {
    const NAME: &'static str = "OwnedBy";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

/// `targets` targets, then `sources` unrelated entities with an `A` each.
fn relation_world(targets: usize, sources: usize) -> (World, Vec<Entity>, Vec<Entity>) {
    let mut world = World::new(WorldDesc::default());
    world.register_relation::<OwnedBy>();
    let targets: Vec<Entity> = (0..targets).map(|_| world.spawn()).collect();
    let sources: Vec<Entity> = (0..sources)
        .map(|index| {
            let entity = world.spawn();
            world.insert(entity, A([index as u64; 4])).unwrap();
            entity
        })
        .collect();
    (world, targets, sources)
}

/// Relates every source to a target, retargets it to the next, and unrelates it: three ops
/// per source.
fn relation_link(world: &mut World, targets: &[Entity], sources: &[Entity]) {
    let count = targets.len();
    for (index, source) in sources.iter().enumerate() {
        let target = targets[index % count];
        world
            .insert(*source, Relation::<OwnedBy>::new(target))
            .unwrap();
    }
    for (index, source) in sources.iter().enumerate() {
        let target = targets[(index + 1) % count];
        world
            .insert(*source, Relation::<OwnedBy>::new(target))
            .unwrap();
    }
    for source in sources {
        world.remove::<Relation<OwnedBy>>(*source).unwrap();
    }
}

/// `targets` targets with `per_target` `Cascade` sources each.
fn cascade_world(targets: usize, per_target: usize) -> (World, Vec<Entity>) {
    let (mut world, targets, sources) = relation_world(targets, targets * per_target);
    for (index, source) in sources.iter().enumerate() {
        world
            .insert(
                *source,
                Relation::<OwnedBy>::new(targets[index % targets.len()]),
            )
            .unwrap();
    }
    (world, targets)
}

fn despawn_targets(world: &mut World, targets: &[Entity]) {
    for target in targets {
        world.despawn(*target).unwrap();
    }
}

// ---------- benchmarks ----------

#[test]
#[ignore = "a benchmark"]
fn bench_iter_simple() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = simple(1_000_000);
    let mut query = world.query::<(&A, &mut B)>();
    measure("euc_ecs::bench_iter_simple", || {
        iterate(&mut world, &mut query)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_par_iter_simple() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = sharded(1_000_000, Arc::new(JobSystem::new(14)));
    measure("euc_ecs::bench_par_iter_simple", || world.run_schedule());
}

#[test]
#[ignore = "a benchmark"]
fn bench_spawn_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    measure("euc_ecs::bench_spawn_batch", || spawn_batch(100_000));
}

/// The same entities with a `spawn_bundle` each, to compare: no row of its own (ECS-46).
#[test]
#[ignore = "a benchmark"]
fn bench_spawn_bundles() {
    let _alone = euc_verify_harness::bench::exclusive();
    measure("euc_ecs::bench_spawn_bundles", || {
        spawn_with_commands(100_000, false)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_despawn_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    timed(
        "euc_ecs::bench_despawn_batch",
        || {
            let world = spawn_batch(100_000);
            let entities: Vec<Entity> = world.entities().collect();
            (world, entities)
        },
        |(world, entities)| {
            for entity in entities.iter() {
                world.despawn(*entity).unwrap();
            }
        },
    );
}

#[test]
#[ignore = "a benchmark"]
fn bench_despawn_tracked() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    timed(
        "euc_ecs::bench_despawn_tracked",
        || {
            let world = spawn_batch_tracked(100_000);
            let entities: Vec<Entity> = world.entities().collect();
            (world, entities)
        },
        |(world, entities)| {
            for entity in entities.iter() {
                world.despawn(*entity).unwrap();
            }
        },
    );
}

#[test]
#[ignore = "a benchmark"]
fn bench_archetype_move() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = simple(100_000);
    let entities: Vec<Entity> = world.entities().collect();
    per_op("euc_ecs::bench_archetype_move", entities.len() * 2, || {
        toggle_moved(&mut world, &entities)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_sparse_toggle() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut world, entities) = sparse_world(100_000);
    per_op("euc_ecs::bench_sparse_toggle", entities.len() * 2, || {
        toggle_tag(&mut world, &entities)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_random_get() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = simple(1_000_000);
    let order = shuffled(&world, 100_000);
    per_op("euc_ecs::bench_random_get", order.len(), || {
        std::hint::black_box(random_gets(&world, &order));
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_schedule_500_systems() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = schedule_world(500);
    // The spec's row is per system per run.
    per_op("euc_ecs::bench_schedule_500_systems", 500, || {
        world.run_schedule()
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_snapshot() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = characters(100_000);
    measure("euc_ecs::bench_snapshot", || {
        world.snapshot_binary().unwrap()
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_changed_since() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, health, since) = changed_world(100_000);
    measure("euc_ecs::bench_changed_since", || {
        count_changed(&world, health, since)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_rollback_restore() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, snap, entities) = predicted_columns(2_000);
    let mut state = (world, 0.0f32);
    timed_on(
        "euc_ecs::bench_rollback_restore",
        &mut state,
        |(world, step)| {
            *step += 1.0;
            mispredict(world, &entities, *step);
        },
        |(world, _)| {
            world.restore_columns(&snap).unwrap();
        },
    );
}

#[test]
#[ignore = "a benchmark"]
fn bench_rollback_capture_10k_x8() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set, _) = rollback_world(10_000);
    let mut snap = world.capture_columns(&set).unwrap();
    measure("euc_ecs::bench_rollback_capture_10k_x8", || {
        world.capture_columns_into(&set, &mut snap).unwrap()
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_rollback_restore_10k_x8() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set, entities) = rollback_world(10_000);
    let snap = world.capture_columns(&set).unwrap();
    let mut world = world;
    timed_on(
        "euc_ecs::bench_rollback_restore_10k_x8",
        &mut world,
        |world| mispredict_all(world, &entities),
        |world| {
            world.restore_columns(&snap).unwrap();
        },
    );
}

/// Reported in the ECS-10 PR; no budget row names it. Every entity holds the set's types, so a
/// restore that walked their holders would grow with the world.
#[test]
#[ignore = "a benchmark"]
fn bench_rollback_restore_scoped() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set) = scoped_world(100_000);
    let snap = world.capture_columns(&set).unwrap();
    let entities = snap.entities().to_vec();
    let mut world = world;
    timed_on(
        "euc_ecs::bench_rollback_restore_scoped",
        &mut world,
        |world| mispredict_scoped(world, &entities),
        |world| {
            world.restore_columns(&snap).unwrap();
        },
    );
}

/// Reported in the ECS-10 PR; no budget row names it.
#[test]
#[ignore = "a benchmark"]
fn bench_rollback_capture_scoped() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set) = scoped_world(100_000);
    let mut snap = world.capture_columns(&set).unwrap();
    measure("euc_ecs::bench_rollback_capture_scoped", || {
        world.capture_columns_into(&set, &mut snap).unwrap()
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_world_capture_p1() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set, _) = p1_world();
    let mut snap = world.capture_world(&set).unwrap();
    measure("euc_ecs::bench_world_capture_p1", || {
        world.capture_world_into(&set, &mut snap).unwrap()
    });
}

/// The work of the prediction spec's `bench_rollback_8` without the session around it: one
/// whole-world restore, then eight `Tick` runs with a capture before each.
#[test]
#[ignore = "a benchmark"]
fn bench_world_rollback_8() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, set, entities) = p1_world();
    let ring: Vec<WorldSnapshot> = (0..9).map(|_| world.capture_world(&set).unwrap()).collect();
    let mut state = (world, ring);
    timed_on(
        "euc_ecs::bench_world_rollback_8",
        &mut state,
        |(world, _)| p1_mispredict(world, &entities),
        |(world, ring)| p1_rollback_8(world, &set, ring),
    );
}

#[test]
#[ignore = "a benchmark"]
fn bench_relation_link() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut world, targets, sources) = relation_world(1_000, 100_000);
    per_op("euc_ecs::bench_relation_link", sources.len() * 3, || {
        relation_link(&mut world, &targets, &sources)
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_relation_cascade_despawn() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    timed(
        "euc_ecs::bench_relation_cascade_despawn",
        || cascade_world(1_000, 100),
        |(world, targets)| despawn_targets(world, targets),
    );
}
