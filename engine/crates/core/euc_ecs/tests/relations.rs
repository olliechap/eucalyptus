//! Typed relations (ECS-13, `reviews/ecs13-ruling.md`): linking, refusals, the despawn
//! policies and their one ordered cascade, the reads, commands, both executors and rollback.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use euc_ecs::{
    ChildOf, Commands, Component, ComponentId, DespawnPolicy, EcsError, Entity, ExecutorMode,
    Query, Related, Relation, RelationKind, Res, ResMut, Resource, SpawnCommands, With, Without,
    World, WorldDesc, WorldRollbackSet,
};
use euc_kernel::JobSystem;
use serde::{Deserialize, Serialize};

/// `Cascade`: despawning the owner despawns what it owns.
struct OwnedBy;
impl RelationKind for OwnedBy {
    const NAME: &'static str = "OwnedBy";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

/// `Orphan`: despawning the leader leaves its followers without one.
struct Follows;
impl RelationKind for Follows {
    const NAME: &'static str = "Follows";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
}

/// `Forbid`: an anchor cannot be despawned while something outside the despawn is pinned to it.
struct PinnedTo;
impl RelationKind for PinnedTo {
    const NAME: &'static str = "PinnedTo";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Forbid;
}

struct Alpha;
impl RelationKind for Alpha {
    const NAME: &'static str = "Alpha";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

struct Beta;
impl RelationKind for Beta {
    const NAME: &'static str = "Beta";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

/// On every entity, so removal records show the despawn order.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Mark(u32);
impl Component for Mark {}

fn world() -> World {
    World::new(WorldDesc::default())
}

/// A world whose `Mark` removals are tracked, and the change tick to read records from.
fn tracked_world() -> (World, ComponentId) {
    let mut world = world();
    let mark = world.register_component::<Mark>("Mark", false);
    assert!(world.track_removals(mark));
    (world, mark)
}

fn spawn_marked(world: &mut World, count: usize) -> Vec<Entity> {
    (0..count)
        .map(|at| {
            let e = world.spawn();
            world.insert(e, Mark(at as u32)).unwrap();
            e
        })
        .collect()
}

/// The entities whose `Mark` was removed after `since`, in removal order.
fn removed(world: &World, mark: ComponentId, since: u64) -> Vec<Entity> {
    world.removed_since(mark, since).unwrap().collect()
}

fn relate<R: RelationKind>(world: &mut World, source: Entity, target: Entity) {
    world.insert(source, Relation::<R>::new(target)).unwrap();
}

/// Every relation in the world, both ways, for comparing worlds.
type RelationList = Vec<(Entity, Vec<(String, Entity)>, Vec<(String, Vec<Entity>)>)>;

fn relation_list(world: &World) -> RelationList {
    world
        .entities()
        .map(|e| {
            (
                e,
                world
                    .relations_of(e)
                    .map(|(name, target)| (name.to_string(), target))
                    .collect(),
                world
                    .relations_to(e)
                    .map(|(name, sources)| (name.to_string(), sources.to_vec()))
                    .collect(),
            )
        })
        .collect()
}

// ---------- linking ----------

#[test]
fn relate_sets_target_and_reverse_index() {
    let mut world = world();
    let owner = world.spawn();
    let item = world.spawn();
    relate::<OwnedBy>(&mut world, item, owner);
    assert_eq!(world.target::<OwnedBy>(item), Some(owner));
    assert_eq!(
        world.get::<Relation<OwnedBy>>(item).map(Relation::target),
        Some(owner)
    );
    assert_eq!(world.sources::<OwnedBy>(owner), &[item]);
    assert_eq!(
        world.get::<Related<OwnedBy>>(owner).unwrap().sources(),
        &[item]
    );
    assert_eq!(world.target::<Follows>(item), None);
    assert!(world.sources::<OwnedBy>(item).is_empty());
}

#[test]
fn retarget_moves_source_between_targets() {
    let mut world = world();
    let a = world.spawn();
    let b = world.spawn();
    let item = world.spawn();
    relate::<OwnedBy>(&mut world, item, a);
    relate::<OwnedBy>(&mut world, item, b);
    assert_eq!(world.target::<OwnedBy>(item), Some(b));
    assert!(world.sources::<OwnedBy>(a).is_empty());
    assert!(
        world.get::<Related<OwnedBy>>(a).is_none(),
        "Related goes with its last source"
    );
    assert_eq!(world.sources::<OwnedBy>(b), &[item]);
    // Despawning the old owner no longer reaches the item.
    world.despawn(a).unwrap();
    assert!(world.is_alive(item));
}

#[test]
fn removing_relation_unlinks_target() {
    let mut world = world();
    let owner = world.spawn();
    let one = world.spawn();
    let two = world.spawn();
    relate::<OwnedBy>(&mut world, one, owner);
    relate::<OwnedBy>(&mut world, two, owner);
    world.remove::<Relation<OwnedBy>>(one).unwrap();
    assert_eq!(world.target::<OwnedBy>(one), None);
    assert_eq!(world.sources::<OwnedBy>(owner), &[two]);
    world.remove::<Relation<OwnedBy>>(two).unwrap();
    assert!(world.get::<Related<OwnedBy>>(owner).is_none());
    world.despawn(owner).unwrap();
    assert!(world.is_alive(one) && world.is_alive(two));
}

#[test]
fn same_target_again_is_a_no_op() {
    let mut world = world();
    let owner = world.spawn();
    let item = world.spawn();
    relate::<OwnedBy>(&mut world, item, owner);
    let since = world.advance_change_tick();
    world.advance_change_tick();
    relate::<OwnedBy>(&mut world, item, owner);
    assert!(!world.changed::<Relation<OwnedBy>>(item, since));
    assert!(!world.changed::<Related<OwnedBy>>(owner, since));
    assert_eq!(world.sources::<OwnedBy>(owner), &[item]);
}

#[test]
fn sources_are_sorted_by_index() {
    let mut world = world();
    let owner = world.spawn();
    let items: Vec<Entity> = (0..6).map(|_| world.spawn()).collect();
    for at in [4, 1, 5, 0, 3, 2] {
        relate::<OwnedBy>(&mut world, items[at], owner);
    }
    assert_eq!(world.sources::<OwnedBy>(owner), items.as_slice());
    world.remove::<Relation<OwnedBy>>(items[3]).unwrap();
    let mut left = items.clone();
    left.remove(3);
    assert_eq!(world.sources::<OwnedBy>(owner), left.as_slice());
}

// ---------- refusals ----------

#[test]
fn dead_and_self_targets_are_refused() {
    let mut world = world();
    let item = world.spawn();
    let gone = world.spawn();
    world.despawn(gone).unwrap();
    assert_eq!(
        world.insert(item, Relation::<OwnedBy>::new(gone)),
        Err(EcsError::Dead(gone.to_bits()))
    );
    assert_eq!(
        world.insert(item, Relation::<OwnedBy>::new(item)),
        Err(EcsError::RelationToSelf {
            relation: "OwnedBy",
            entity: item.to_bits()
        })
    );
    assert_eq!(world.target::<OwnedBy>(item), None);
    // A longer cycle is allowed.
    let other = world.spawn();
    relate::<OwnedBy>(&mut world, item, other);
    relate::<OwnedBy>(&mut world, other, item);
    assert_eq!(world.target::<OwnedBy>(other), Some(item));
}

#[test]
fn related_cannot_be_inserted_or_removed() {
    let mut world = world();
    let owner = world.spawn();
    let item = world.spawn();
    let refused = |result: Result<(), EcsError>| {
        assert!(
            matches!(result, Err(EcsError::EngineMaintained(name)) if name.contains("Related")),
            "{result:?}"
        );
    };
    // Before the kind is known, and after.
    let forged = world.get::<Related<Follows>>(owner).cloned();
    assert!(forged.is_none());
    refused(world.remove::<Related<Follows>>(owner));
    relate::<OwnedBy>(&mut world, item, owner);
    let copy = world.get::<Related<OwnedBy>>(owner).unwrap().clone();
    refused(world.insert(item, copy.clone()));
    refused(world.remove::<Related<OwnedBy>>(owner));
    assert_eq!(world.get::<Related<OwnedBy>>(owner), Some(&copy));
}

struct OtherOwnedBy;
impl RelationKind for OtherOwnedBy {
    const NAME: &'static str = "OwnedBy";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
}

#[test]
#[should_panic(expected = "relation kind name `OwnedBy` is taken")]
fn duplicate_kind_name_panics() {
    let mut world = world();
    let a = world.spawn();
    let b = world.spawn();
    relate::<OwnedBy>(&mut world, a, b);
    relate::<OtherOwnedBy>(&mut world, b, a);
}

struct FakeGuid;
impl RelationKind for FakeGuid {
    const NAME: &'static str = "EntityGuid";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
}

struct FakeChildOf;
impl RelationKind for FakeChildOf {
    const NAME: &'static str = "ChildOf";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

#[test]
fn reserved_kind_names_panic() {
    let message = |payload: Box<dyn std::any::Any + Send>| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    };
    let at_registration = catch_unwind(AssertUnwindSafe(|| {
        world().register_relation::<FakeGuid>();
    }))
    .unwrap_err();
    assert!(message(at_registration).contains("`EntityGuid` is reserved"));
    let at_store = catch_unwind(AssertUnwindSafe(|| {
        let mut world = world();
        let a = world.spawn();
        let b = world.spawn();
        let _ = world.insert(a, Relation::<FakeChildOf>::new(b));
    }))
    .unwrap_err();
    assert!(message(at_store).contains("`ChildOf` is reserved"));
}

// ---------- despawn ----------

#[test]
fn despawning_source_unlinks_target() {
    let mut world = world();
    let owner = world.spawn();
    let one = world.spawn();
    let two = world.spawn();
    relate::<OwnedBy>(&mut world, one, owner);
    relate::<OwnedBy>(&mut world, two, owner);
    world.despawn(one).unwrap();
    assert!(world.is_alive(owner));
    assert_eq!(world.sources::<OwnedBy>(owner), &[two]);
    world.despawn(two).unwrap();
    assert!(world.get::<Related<OwnedBy>>(owner).is_none());
}

#[test]
fn cascade_despawns_sources_depth_first() {
    let (mut world, mark) = tracked_world();
    let e = spawn_marked(&mut world, 5);
    let (owner, one, two, under_one, other) = (e[0], e[1], e[2], e[3], e[4]);
    relate::<OwnedBy>(&mut world, one, owner);
    relate::<OwnedBy>(&mut world, two, owner);
    relate::<OwnedBy>(&mut world, under_one, one);
    let since = world.advance_change_tick();
    world.despawn(owner).unwrap();
    assert_eq!(
        removed(&world, mark, since),
        [owner, one, under_one, two],
        "the owner, then each source's subtree in index order"
    );
    assert_eq!(world.alive_count(), 1);
    assert!(world.is_alive(other));
}

#[test]
fn orphan_removes_relation_from_sources() {
    let mut world = world();
    let follows = world.register_component::<Relation<Follows>>("Follows", false);
    assert!(world.track_removals(follows));
    let leader = world.spawn();
    let a = world.spawn();
    let b = world.spawn();
    relate::<Follows>(&mut world, a, leader);
    relate::<Follows>(&mut world, b, leader);
    let since = world.advance_change_tick();
    world.despawn(leader).unwrap();
    assert!(world.is_alive(a) && world.is_alive(b));
    assert_eq!(world.target::<Follows>(a), None);
    assert_eq!(world.target::<Follows>(b), None);
    assert_eq!(
        world
            .removed_since(follows, since)
            .unwrap()
            .collect::<Vec<_>>(),
        [a, b],
        "each orphaning is a recorded removal, in index order"
    );
}

#[test]
fn forbid_refuses_despawn_with_world_unchanged() {
    let mut world = world();
    world.register_reflected::<Mark>("Mark");
    let anchor = world.spawn();
    let child = world.spawn();
    let pinned = world.spawn();
    let item = world.spawn();
    world.insert(child, ChildOf(anchor)).unwrap();
    world.insert(child, Mark(1)).unwrap();
    relate::<OwnedBy>(&mut world, item, anchor);
    // Pinned to the child: the despawn would remove the child, and the pin is outside it.
    relate::<PinnedTo>(&mut world, pinned, child);
    let before = (
        world.snapshot_ron().unwrap(),
        relation_list(&world),
        world.change_tick(),
        world.alive_count(),
    );
    assert_eq!(
        world.despawn(anchor),
        Err(EcsError::DespawnForbidden {
            relation: "PinnedTo",
            target: child.to_bits(),
            source_entity: pinned.to_bits(),
        })
    );
    let after = (
        world.snapshot_ron().unwrap(),
        relation_list(&world),
        world.change_tick(),
        world.alive_count(),
    );
    assert_eq!(before, after);
    // Unpinned, the despawn goes ahead.
    world.remove::<Relation<PinnedTo>>(pinned).unwrap();
    world.despawn(anchor).unwrap();
    assert_eq!(world.alive_count(), 1);
}

#[test]
fn forbid_allows_sources_inside_the_despawn() {
    let mut world = world();
    let anchor = world.spawn();
    let child = world.spawn();
    let owned = world.spawn();
    world.insert(child, ChildOf(anchor)).unwrap();
    relate::<OwnedBy>(&mut world, owned, anchor);
    // Both pins are inside the set the despawn removes: the child subtree and a Cascade source.
    relate::<PinnedTo>(&mut world, child, anchor);
    relate::<PinnedTo>(&mut world, owned, child);
    world.despawn(anchor).unwrap();
    assert_eq!(world.alive_count(), 0);
    // A despawn of the source itself is always allowed.
    let anchor = world.spawn();
    let pin = world.spawn();
    relate::<PinnedTo>(&mut world, pin, anchor);
    world.despawn(pin).unwrap();
    assert!(world.sources::<PinnedTo>(anchor).is_empty());
    world.despawn(anchor).unwrap();
}

#[derive(Clone, Copy)]
struct Doomed(Entity);
impl Resource for Doomed {}

fn despawn_doomed(doomed: Res<Doomed>, mut commands: Commands) {
    commands.despawn(doomed.0);
}

#[test]
fn deferred_forbidden_despawn_is_dropped() {
    let mut world = world();
    let anchor = world.spawn();
    let pin = world.spawn();
    relate::<PinnedTo>(&mut world, pin, anchor);
    world.insert_resource(Doomed(anchor));
    world.add_fn_system(despawn_doomed).unwrap();
    world.run_fixed_ticks(1);
    assert!(world.is_alive(anchor), "the refused despawn is dropped");
    assert_eq!(world.sources::<PinnedTo>(anchor), &[pin]);
    world.remove::<Relation<PinnedTo>>(pin).unwrap();
    world.run_fixed_ticks(1);
    assert!(!world.is_alive(anchor));
}

#[test]
fn mutual_cascade_terminates() {
    let mut world = world();
    let a = world.spawn();
    let b = world.spawn();
    let c = world.spawn();
    relate::<OwnedBy>(&mut world, a, b);
    relate::<OwnedBy>(&mut world, b, c);
    relate::<OwnedBy>(&mut world, c, a);
    world.despawn(a).unwrap();
    assert_eq!(world.alive_count(), 0);
}

#[test]
fn hierarchy_cascades_before_relations() {
    let (mut world, mark) = tracked_world();
    let e = spawn_marked(&mut world, 4);
    let (root, owned, child, grandchild) = (e[0], e[1], e[2], e[3]);
    world.insert(child, ChildOf(root)).unwrap();
    world.insert(grandchild, ChildOf(child)).unwrap();
    relate::<OwnedBy>(&mut world, owned, root);
    let since = world.advance_change_tick();
    world.despawn(root).unwrap();
    assert_eq!(
        removed(&world, mark, since),
        [root, child, grandchild, owned],
        "the Children subtree before the relation kinds, whatever the indices"
    );
}

/// One world: a target with an `Alpha` source and a `Beta` source of lower index, each with a
/// source of its own of the other kind, and the kinds met in the order given.
fn named_world(alpha_first: bool) -> (World, ComponentId, Vec<Entity>) {
    let (mut world, mark) = tracked_world();
    if alpha_first {
        world.register_relation::<Alpha>();
        world.register_relation::<Beta>();
    } else {
        world.register_relation::<Beta>();
        world.register_relation::<Alpha>();
    }
    let e = spawn_marked(&mut world, 6);
    let (target, by_beta, by_alpha, under_beta, under_alpha) = (e[0], e[1], e[2], e[3], e[4]);
    relate::<Beta>(&mut world, by_beta, target);
    relate::<Alpha>(&mut world, by_alpha, target);
    relate::<Alpha>(&mut world, under_beta, by_beta);
    relate::<Beta>(&mut world, under_alpha, by_alpha);
    (world, mark, e)
}

#[test]
fn kinds_cascade_in_name_order_whatever_first_met() {
    let mut orders = Vec::new();
    let mut allocators = Vec::new();
    for alpha_first in [true, false] {
        let (mut world, mark, e) = named_world(alpha_first);
        let since = world.advance_change_tick();
        world.despawn(e[0]).unwrap();
        orders.push(removed(&world, mark, since));
        allocators.push((
            world.snapshot_entities().unwrap(),
            (0..4).map(|_| world.spawn()).collect::<Vec<_>>(),
        ));
        // Alpha before Beta, each source's subtree first.
        assert_eq!(orders.last().unwrap(), &[e[0], e[2], e[4], e[1], e[3]]);
    }
    assert_eq!(orders[0], orders[1]);
    assert_eq!(
        allocators[0], allocators[1],
        "equal free lists and next ids"
    );
}

// ---------- reads ----------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Gold(u32);
impl Component for Gold {}

#[test]
fn wildcard_queries_over_targets() {
    let mut world = world();
    let owners: Vec<Entity> = (0..2).map(|_| world.spawn()).collect();
    let items: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
    let loose = world.spawn();
    for (at, item) in items.iter().enumerate() {
        world.insert(*item, Gold(at as u32)).unwrap();
        relate::<OwnedBy>(&mut world, *item, owners[at % 2]);
    }
    world.insert(loose, Gold(9)).unwrap();
    world.insert(items[0], Gold(10)).unwrap();

    // (OwnedBy, *): every source with its target.
    let mut owned = world.query::<(Entity, &Relation<OwnedBy>)>();
    let pairs: Vec<(Entity, Entity)> = owned
        .iter(&world)
        .map(|(e, relation)| (e, relation.target()))
        .collect();
    assert_eq!(pairs.len(), 4);
    let mut unowned = world.query_filtered::<(Entity, &Gold), Without<Relation<OwnedBy>>>();
    assert_eq!(
        unowned.iter(&world).map(|(e, _)| e).collect::<Vec<_>>(),
        [loose]
    );
    // The targets of OwnedBy with their sources.
    let mut targets = world.query::<(Entity, &Related<OwnedBy>)>();
    let mut seen: Vec<(Entity, Vec<Entity>)> = targets
        .iter(&world)
        .map(|(e, related)| (e, related.sources().to_vec()))
        .collect();
    seen.sort_by_key(|(e, _)| e.index());
    assert_eq!(
        seen,
        [
            (owners[0], vec![items[0], items[2]]),
            (owners[1], vec![items[1], items[3]])
        ]
    );
    let mut with = world.query_filtered::<Entity, With<Related<OwnedBy>>>();
    assert_eq!(with.iter(&world).count(), 2);
    // One target's sources joined with their data.
    let mut gold = world.query::<&Gold>();
    let total: u32 = world
        .sources::<OwnedBy>(owners[0])
        .iter()
        .filter_map(|source| gold.get(&world, *source).map(|g| g.0))
        .sum();
    assert_eq!(total, 10 + 2);
}

#[test]
fn relations_of_and_to_list_every_kind() {
    let mut world = world();
    let hub = world.spawn();
    let a = world.spawn();
    let b = world.spawn();
    // Met in an order other than by name.
    relate::<PinnedTo>(&mut world, a, hub);
    relate::<Follows>(&mut world, a, hub);
    relate::<OwnedBy>(&mut world, a, b);
    world.insert(a, ChildOf(hub)).unwrap();
    relate::<Follows>(&mut world, b, hub);
    assert_eq!(
        world.relations_of(a).collect::<Vec<_>>(),
        [
            ("ChildOf", hub),
            ("Follows", hub),
            ("OwnedBy", b),
            ("PinnedTo", hub)
        ]
    );
    assert_eq!(
        world.relations_to(hub).collect::<Vec<_>>(),
        [
            ("ChildOf", &[a][..]),
            ("Follows", &[a, b][..]),
            ("PinnedTo", &[a][..])
        ]
    );
    assert_eq!(
        world.relations_to(b).collect::<Vec<_>>(),
        [("OwnedBy", &[a][..])]
    );
    assert_eq!(world.relations_of(hub).count(), 0);
    assert_eq!(world.relations_to(a).count(), 0);
}

// ---------- commands, executors, rollback and snapshots ----------

fn relate_spawned(mut spawn: SpawnCommands, mut commands: Commands) {
    let owner = spawn.spawn();
    let item = spawn.spawn();
    commands.insert(item, Relation::<OwnedBy>::new(owner));
}

#[test]
fn commands_relate_reserved_entities() {
    let mut world = world();
    world.add_fn_system(relate_spawned).unwrap();
    world.run_fixed_ticks(1);
    let entities: Vec<Entity> = world.entities().collect();
    assert_eq!(entities.len(), 2);
    assert_eq!(world.target::<OwnedBy>(entities[1]), Some(entities[0]));
    assert_eq!(world.sources::<OwnedBy>(entities[0]), &[entities[1]]);
}

#[derive(Default)]
struct Turn(u32);
impl Resource for Turn {}

/// Spawns three marked entities a run.
fn spawner(turn: Res<Turn>, mut commands: SpawnCommands) {
    for k in 0..3 {
        let value = turn.0 * 10 + k;
        commands.spawn_with(move |world, entity| {
            world.insert(entity, Mark(value)).unwrap();
        });
    }
}

/// Relates, retargets and unrelates by value, through both kinds.
fn relinker(turn: Res<Turn>, marks: Query<(Entity, &Mark)>, mut commands: Commands) {
    let mut all: Vec<(Entity, u32)> = marks.iter().map(|(e, m)| (e, m.0)).collect();
    all.sort_by_key(|(e, _)| e.index());
    let count = all.len() as u32;
    for (entity, value) in &all {
        let pick = all[((value * 7 + turn.0) % count) as usize].0;
        match (value + turn.0) % 5 {
            0 => commands.insert(*entity, Relation::<OwnedBy>::new(pick)),
            1 => commands.insert(*entity, Relation::<Follows>::new(pick)),
            2 => commands.remove::<Relation<OwnedBy>>(*entity),
            _ => {}
        }
    }
}

/// Despawns some, cascading through `OwnedBy` and orphaning through `Follows`.
fn culler(turn: Res<Turn>, marks: Query<(Entity, &Mark)>, mut commands: Commands) {
    for (entity, mark) in marks.iter() {
        if (mark.0 + turn.0).is_multiple_of(11) {
            commands.despawn(entity);
        }
    }
}

fn counter(mut turn: ResMut<Turn>) {
    turn.0 += 1;
}

fn executor_world() -> World {
    let mut world = world();
    world.register_reflected::<Mark>("Mark");
    world.insert_resource(Turn::default());
    world.add_fn_system(spawner).unwrap();
    world.add_fn_system(relinker).unwrap();
    world.add_fn_system(culler).unwrap();
    world.add_fn_system(counter).unwrap();
    for name in ["spawner", "relinker", "culler"] {
        world.chain(euc_ecs::ScheduleLabel::Tick, &[name, "counter"]);
    }
    world
}

#[test]
fn relations_same_under_both_executors() {
    let mut reference = executor_world();
    reference.run_fixed_ticks(30);
    let expected = (
        reference.snapshot_binary().unwrap(),
        relation_list(&reference),
    );
    assert!(
        expected.1.iter().any(|(_, of, _)| of.len() > 1),
        "the run relates through more than one kind"
    );
    for workers in [1, 2, 8] {
        let mut parallel = executor_world();
        parallel.set_executor(ExecutorMode::Parallel);
        parallel.set_job_system(Arc::new(JobSystem::new(workers)));
        parallel.run_fixed_ticks(30);
        assert_eq!(
            (
                parallel.snapshot_binary().unwrap(),
                relation_list(&parallel)
            ),
            expected,
            "{workers} workers"
        );
    }
}

#[test]
fn world_rollback_restores_relations() {
    let mut world = world();
    let e: Vec<Entity> = (0..5).map(|_| world.spawn()).collect();
    relate::<OwnedBy>(&mut world, e[1], e[0]);
    relate::<OwnedBy>(&mut world, e[2], e[0]);
    relate::<Follows>(&mut world, e[3], e[1]);
    let unlisted = WorldRollbackSet::builder()
        .relation::<OwnedBy>()
        .bind(&world)
        .unwrap();
    match world.capture_world(&unlisted) {
        Err(EcsError::Snapshot(message)) => assert!(message.contains("Follows"), "{message}"),
        other => panic!("{:?}", other.err()),
    }
    let set = WorldRollbackSet::builder()
        .relation::<OwnedBy>()
        .relation::<Follows>()
        .bind(&world)
        .unwrap();
    assert!(set.contains::<Relation<OwnedBy>>() && set.contains::<Related<Follows>>());
    let snap = world.capture_world(&set).unwrap();
    let before = (relation_list(&world), world.snapshot_entities().unwrap());

    relate::<OwnedBy>(&mut world, e[2], e[4]);
    world.remove::<Relation<Follows>>(e[3]).unwrap();
    world.despawn(e[0]).unwrap();
    assert_ne!(relation_list(&world), before.0);

    world.restore_world(&snap).unwrap();
    assert_eq!(
        (relation_list(&world), world.snapshot_entities().unwrap()),
        before
    );
    assert_eq!(world.sources::<OwnedBy>(e[0]), &[e[1], e[2]]);
    // The restored index keeps working through the hooks.
    world.despawn(e[0]).unwrap();
    assert!(!world.is_alive(e[1]) && !world.is_alive(e[2]));
    assert_eq!(world.target::<Follows>(e[3]), None);
}

#[test]
fn snapshot_restore_leaves_no_relations() {
    let mut world = world();
    let owner = world.spawn();
    let item = world.spawn();
    relate::<OwnedBy>(&mut world, item, owner);
    let bytes = world.snapshot_binary().unwrap();
    let ron = world.snapshot_ron().unwrap();
    world.restore_binary(&bytes).unwrap();
    assert!(world.is_alive(owner) && world.is_alive(item));
    assert_eq!(world.target::<OwnedBy>(item), None);
    assert!(world.get::<Related<OwnedBy>>(owner).is_none());
    assert_eq!(world.relations_to(owner).count(), 0);
    relate::<OwnedBy>(&mut world, item, owner);
    world.restore_ron(&ron).unwrap();
    assert!(world.sources::<OwnedBy>(owner).is_empty());
    // The kind is still known: relating again works.
    relate::<OwnedBy>(&mut world, item, owner);
    assert_eq!(world.sources::<OwnedBy>(owner), &[item]);
}
