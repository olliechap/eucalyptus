//! ECS-23: whole-world rollback. A restore puts the whole world back as captured: the
//! allocator, every component in its archetype and row, the hierarchy, the guid index, and the
//! resources and events the set lists.

use euc_ecs::{
    Added, ChildOf, Children, Component, EcsError, Entity, EntityGuid, Event, Query, QueryState,
    Resource, World, WorldDesc, WorldRollbackSet, WorldRollbackSetBuilder, WorldSnapshot,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(i32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(i32);
impl Component for Vel {}

/// A table component the mispredicted future adds, so it makes archetypes the true one lacks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Boost(u8);
impl Component for Boost {}

/// Stored sparse.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Stun(u8);
impl Component for Stun {}

/// Not `Copy`: copied through `clone_from`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Trail(Vec<i32>);
impl Component for Trail {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Player(u8);
impl Component for Player {}

/// How far a player has run: one marker type per tier, so a fast mispredicted future makes
/// archetypes before the true one does.
macro_rules! tiers {
    ($($tier:ident),*) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
            struct $tier;
            impl Component for $tier {}
        )*

        fn register_tiers(world: &mut World) {
            $(world.register_reflected::<$tier>(concat!("t::", stringify!($tier)));)*
        }

        fn with_tiers(builder: WorldRollbackSetBuilder) -> WorldRollbackSetBuilder {
            builder$(.with::<$tier>())*
        }

        fn set_tier(world: &mut World, player: Entity, tier: i32) {
            let mut at = 0;
            $(
                if at == tier {
                    world.insert(player, $tier).unwrap();
                } else {
                    let _ = world.remove::<$tier>(player);
                }
                at += 1;
            )*
            let _ = at;
        }
    };
}

tiers!(Tier1, Tier2, Tier3, Tier4, Tier5);

/// Outside every set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Cosmetic(u32);
impl Component for Cosmetic {}

/// Simulation state, in the set.
#[derive(Clone, Debug, Default, PartialEq)]
struct Score(i64, Vec<u32>);
impl Resource for Score {}

/// The session's own state, not in the set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Input(u8);
impl Resource for Input {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit(u32);
impl Event for Hit {}

fn world() -> World {
    let mut world = World::new(WorldDesc {
        removal_log_capacity: 4096,
        ..WorldDesc::default()
    });
    world.register_reflected::<Pos>("t::Pos");
    world.register_reflected::<Vel>("t::Vel");
    world.register_reflected::<Boost>("t::Boost");
    world.register_component::<Stun>("t::Stun", true);
    world.register_reflected::<Stun>("t::Stun");
    world.register_reflected::<Trail>("t::Trail");
    world.register_reflected::<Player>("t::Player");
    world.register_reflected::<Cosmetic>("t::Cosmetic");
    register_tiers(&mut world);
    world
}

fn set(world: &World) -> WorldRollbackSet {
    with_tiers(WorldRollbackSet::builder())
        .with::<Pos>()
        .with::<Vel>()
        .with::<Boost>()
        .with::<Stun>()
        .with::<Trail>()
        .with::<Player>()
        .resource::<Score>()
        .event::<Hit>()
        .bind(world)
        .unwrap()
}

/// `count` entities with `Pos` and `Vel`, every third `Stun`, every fourth a `Trail`.
fn populate(world: &mut World, count: i32) -> Vec<Entity> {
    (0..count)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Pos(i)).unwrap();
            world.insert(e, Vel(1 + i % 3)).unwrap();
            if i % 3 == 0 {
                world.insert(e, Stun(i as u8)).unwrap();
            }
            if i % 4 == 0 {
                world.insert(e, Trail(vec![i; 3])).unwrap();
            }
            e
        })
        .collect()
}

/// Everything a peer could see: the RON snapshot (allocator, every column, the hierarchy and
/// guids), the iteration order of a table query and of a sparse one, and the listed resource.
fn state(world: &mut World) -> (String, Vec<Entity>, Vec<Entity>, Option<Score>, usize) {
    let ron = world.snapshot_ron().unwrap();
    let mut tables = world.query::<(Entity, &Pos)>();
    let order = tables.iter(world).map(|(e, _)| e).collect();
    let mut sparse = world.query::<(Entity, &Stun)>();
    let stunned = sparse.iter(world).map(|(e, _)| e).collect();
    (
        ron,
        order,
        stunned,
        world.resource::<Score>().cloned(),
        world.archetype_count(),
    )
}

/// The next eight ids `spawn` would give, read on a copy of the allocator.
fn next_ids(world: &World) -> Vec<Entity> {
    let mut copy = World::new(WorldDesc::default());
    copy.restore_entities(&world.snapshot_entities().unwrap())
        .unwrap();
    (0..8).map(|_| copy.spawn()).collect()
}

#[test]
fn restore_gives_back_the_captured_world() {
    let mut world = world();
    let entities = populate(&mut world, 40);
    world.insert_resource(Score(7, vec![1, 2]));
    world.send_event(Hit(3));
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let before = state(&mut world);

    // A future: values, archetype moves, a new archetype, sparse churn, spawns and despawns.
    for e in &entities[..10] {
        world.get_mut::<Pos>(*e).unwrap().0 += 100;
    }
    world.insert(entities[3], Boost(1)).unwrap();
    world.remove::<Vel>(entities[4]).unwrap();
    world.remove::<Stun>(entities[0]).unwrap();
    world.insert(entities[1], Stun(9)).unwrap();
    world.get_mut::<Trail>(entities[8]).unwrap().0.push(5);
    for e in &entities[20..30] {
        world.despawn(*e).unwrap();
    }
    for i in 0..15 {
        let e = world.spawn();
        world.insert(e, Pos(-i)).unwrap();
    }
    world.resource_mut::<Score>().unwrap().0 = 99;
    world.send_event(Hit(4));
    assert_ne!(state(&mut world), before);

    let report = world.restore_world(&snap).unwrap();
    assert!(report.allocator_changed);
    assert_eq!(
        report.archetypes_dropped, 2,
        "the Boost archetype and the one without Vel"
    );
    assert_eq!(state(&mut world), before);
    assert_eq!(world.read_events::<Hit>(), Vec::<Hit>::new());
    world.run_schedule();
    assert_eq!(world.read_events::<Hit>(), vec![Hit(3)], "the queued event");
}

#[test]
fn rollback_respawns_same_ids() {
    let mut world = world();
    let entities = populate(&mut world, 12);
    world.despawn(entities[2]).unwrap();
    world.despawn(entities[7]).unwrap();
    world.despawn(entities[5]).unwrap();
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let ids = next_ids(&world);
    let captured: Vec<Entity> = (0..8).map(|_| world.spawn()).collect();
    assert_eq!(captured, ids);
    for e in &captured[..4] {
        world.despawn(*e).unwrap();
    }
    world.despawn(entities[0]).unwrap();

    world.restore_world(&snap).unwrap();
    assert_eq!(next_ids(&world), ids);
    let respawned: Vec<Entity> = (0..8).map(|_| world.spawn()).collect();
    assert_eq!(
        respawned, captured,
        "later spawns give the captured world's ids"
    );
    world.restore_world(&snap).unwrap();
    let reserved: Vec<Entity> = (0..8).map(|_| world.reserve_entity()).collect();
    assert_eq!(reserved, captured, "and so do reservations");
}

#[test]
fn whole_world_rollback_keeps_hierarchy() {
    let mut world = world();
    let entities = populate(&mut world, 8);
    world.insert(entities[1], ChildOf(entities[0])).unwrap();
    world.insert(entities[2], ChildOf(entities[0])).unwrap();
    world.insert(entities[3], ChildOf(entities[2])).unwrap();
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let before = state(&mut world);

    let late = world.spawn();
    world.insert(late, ChildOf(entities[0])).unwrap();
    world.insert(entities[2], ChildOf(late)).unwrap();
    world.insert(entities[5], ChildOf(entities[4])).unwrap();
    world.despawn(entities[0]).unwrap();
    assert!(
        !world.is_alive(entities[3]),
        "the cascade took the grandchild"
    );

    world.restore_world(&snap).unwrap();
    assert_eq!(state(&mut world), before);
    assert!(entities.iter().all(|e| world.is_alive(*e)));
    // `Children` equals a rebuild from `ChildOf`.
    for parent in world.entities().collect::<Vec<_>>() {
        let rebuilt: Vec<Entity> = world
            .entities()
            .filter(|e| world.get::<ChildOf>(*e).map(|c| c.0) == Some(parent))
            .collect();
        let held = world
            .get::<Children>(parent)
            .map(|c| c.0.clone())
            .unwrap_or_default();
        assert_eq!(held, rebuilt, "{parent:?}");
    }
    // The hooks still run on the restored hierarchy.
    world.despawn(entities[0]).unwrap();
    assert!(!world.is_alive(entities[3]));
    assert!(world.is_alive(entities[4]));
}

#[test]
fn whole_world_rollback_keeps_guid_index() {
    let mut world = world();
    let entities = populate(&mut world, 6);
    world.assign_guid(entities[0], EntityGuid(10)).unwrap();
    world.assign_guid(entities[1], EntityGuid(11)).unwrap();
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();

    world.remove::<EntityGuid>(entities[0]).unwrap();
    world.assign_guid(entities[2], EntityGuid(12)).unwrap();
    let late = world.spawn();
    world.assign_guid(late, EntityGuid(13)).unwrap();
    world.despawn(entities[1]).unwrap();

    world.restore_world(&snap).unwrap();
    let index: Vec<_> = (10..14)
        .map(|g| (g, world.guid_entity(EntityGuid(g))))
        .collect();
    assert_eq!(
        index,
        vec![
            (10, Some(entities[0])),
            (11, Some(entities[1])),
            (12, None),
            (13, None)
        ]
    );
    let scan: Vec<_> = world
        .entities()
        .filter_map(|e| world.get::<EntityGuid>(e).map(|g| (g.0, e)))
        .collect();
    assert_eq!(scan, vec![(10, entities[0]), (11, entities[1])]);
    // The index is live: a duplicate is refused and a freed guid can be given again.
    assert!(matches!(
        world.assign_guid(entities[2], EntityGuid(10)),
        Err(EcsError::DuplicateGuid { .. })
    ));
    world.assign_guid(entities[2], EntityGuid(12)).unwrap();
}

#[test]
fn capture_refuses_a_component_the_set_does_not_list() {
    let mut world = world();
    let entities = populate(&mut world, 4);
    let set = set(&world);
    let mut snap = world.capture_world(&set).unwrap();
    let kept = snap.memory_bytes();
    world.insert(entities[1], Cosmetic(1)).unwrap();
    let err = world.capture_world_into(&set, &mut snap).unwrap_err();
    assert!(err.to_string().contains("t::Cosmetic"), "{err}");
    assert_eq!(snap.memory_bytes(), kept, "the snapshot was left as it was");
    // Once no live entity holds it, its empty archetype does not matter.
    world.remove::<Cosmetic>(entities[1]).unwrap();
    world.capture_world_into(&set, &mut snap).unwrap();
}

#[test]
fn bind_refuses_an_unregistered_type() {
    #[derive(Clone)]
    struct Unknown;
    impl Component for Unknown {}
    let world = world();
    let err = WorldRollbackSet::builder()
        .with::<Unknown>()
        .bind(&world)
        .err()
        .unwrap();
    assert!(err.to_string().contains("Unknown"), "{err}");
}

#[test]
fn restore_refuses_and_changes_nothing() {
    let mut world = world();
    populate(&mut world, 5);
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    world.spawn();
    let before = state(&mut world);

    assert!(world.restore_world(&WorldSnapshot::new()).is_err());
    let mut other = self::world();
    populate(&mut other, 5);
    let foreign = other.capture_world(&self::set(&other)).unwrap();
    assert!(world.restore_world(&foreign).is_err());
    assert!(world.capture_world(&self::set(&other)).is_err());
    let reserved = world.reserve_entity();
    assert!(world.restore_world(&snap).is_err());
    world.flush_reserved();
    assert!(world.is_alive(reserved));
    world.despawn(reserved).unwrap();
    world.defer(|_| {});
    assert!(world.restore_world(&snap).is_err());
    world.run_schedule();
    let mut after = state(&mut world);
    // The reserved entity came and went, so only the free list order may differ.
    after.0 = before.0.clone();
    assert_eq!(after, before);
    world.restore_world(&snap).unwrap();
}

#[test]
fn resources_and_events_the_set_lists_come_back() {
    let mut world = world();
    world.insert_resource(Input(4));
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    assert!(world.resource::<Score>().is_none());

    world.insert_resource(Score(5, vec![1]));
    world.insert_resource(Input(9));
    world.send_event(Hit(1));
    world.restore_world(&snap).unwrap();
    assert!(world.resource::<Score>().is_none(), "absent at the capture");
    assert_eq!(world.resource::<Input>(), Some(&Input(9)), "not in the set");
    world.run_schedule();
    assert!(world.read_events::<Hit>().is_empty());

    world.insert_resource(Score(6, vec![2, 3]));
    world.send_event(Hit(2));
    world.run_schedule();
    world.send_event(Hit(3));
    let snap = world.capture_world(&set).unwrap();
    world.resource_mut::<Score>().unwrap().1.push(4);
    world.run_schedule();
    world.restore_world(&snap).unwrap();
    assert_eq!(world.resource::<Score>(), Some(&Score(6, vec![2, 3])));
    assert_eq!(world.read_events::<Hit>(), vec![Hit(2)], "last run's");
    world.run_schedule();
    assert_eq!(world.read_events::<Hit>(), vec![Hit(3)], "sent since");
}

#[test]
fn timeline_moves_when_the_allocator_changes() {
    let mut world = world();
    let entities = populate(&mut world, 4);
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    assert_eq!(world.timeline(), 0);

    world.get_mut::<Pos>(entities[0]).unwrap().0 = 50;
    let report = world.restore_world(&snap).unwrap();
    assert!(!report.allocator_changed);
    assert_eq!(
        world.timeline(),
        0,
        "a value-only window keeps the timeline"
    );

    world.spawn();
    assert!(world.restore_world(&snap).unwrap().allocator_changed);
    assert_eq!(world.timeline(), 1);

    let text = world.snapshot_ron().unwrap();
    world.restore_ron(&text).unwrap();
    assert_eq!(world.timeline(), 1, "the same allocator");
    world.despawn(entities[1]).unwrap();
    world.restore_ron(&text).unwrap();
    assert_eq!(
        world.timeline(),
        2,
        "a RON restore that changed the allocator"
    );
}

#[test]
fn restore_after_a_ron_restore_rebuilds_the_tables() {
    let mut world = world();
    let entities = populate(&mut world, 9);
    world.insert(entities[2], Boost(3)).unwrap();
    world.insert(entities[1], ChildOf(entities[0])).unwrap();
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let before = state(&mut world);

    // A RON restore rebuilds the tables in its own order.
    world.despawn(entities[4]).unwrap();
    let text = world.snapshot_ron().unwrap();
    world.restore_ron(&text).unwrap();

    world.restore_world(&snap).unwrap();
    assert_eq!(state(&mut world), before);
}

#[test]
fn restored_rows_are_changes_and_keep_their_added_ticks() {
    let mut world = world();
    let entities = populate(&mut world, 4);
    let pos = world.component_id_of::<Pos>().unwrap();
    world.track_removals(pos);
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let mut added = world.query_filtered::<Entity, Added<Pos>>();
    assert_eq!(added.iter(&world).count(), 4);

    world.remove::<Pos>(entities[0]).unwrap();
    let since = world.advance_change_tick();
    world.restore_world(&snap).unwrap();
    assert!(
        world.changed::<Pos>(entities[1], since),
        "a restored row is a change"
    );
    assert_eq!(
        added.iter(&world).count(),
        0,
        "the captured added ticks are kept"
    );
    // The removal log starts again, as after every whole-world restore.
    assert!(matches!(
        world.removals_since(since),
        Err(EcsError::RemovalsLost { .. })
    ));
    let now = world.change_tick();
    assert_eq!(world.removals_since(now).unwrap().count(), 0);
}

#[test]
fn queries_see_the_restored_tables() {
    let mut world = world();
    let entities = populate(&mut world, 6);
    let set = set(&world);
    let snap = world.capture_world(&set).unwrap();
    let mut query: QueryState<(Entity, &Pos)> = world.query();
    let before: Vec<Entity> = query.iter(&world).map(|(e, _)| e).collect();

    world.insert(entities[0], Boost(1)).unwrap();
    world.insert(entities[1], Boost(1)).unwrap();
    let _ = query.iter(&world).count();
    world.restore_world(&snap).unwrap();
    let after: Vec<Entity> = query.iter(&world).map(|(e, _)| e).collect();
    assert_eq!(after, before);

    // A table made again after the restore is matched again.
    world.insert(entities[2], Boost(1)).unwrap();
    assert_eq!(query.iter(&world).count(), 6);
}

// ---------- the gate: two peers, one of them mispredicting ----------

/// The confirmed input of `frame`, bit 0 boosts, bit 1 stuns, bit 2 fires.
fn real_input(frame: u32) -> u8 {
    ((frame / 3).wrapping_mul(7) ^ frame.wrapping_mul(frame)) as u8 & 7
}

fn movement(mut movers: Query<(&mut Pos, &Vel)>) {
    for (pos, vel) in movers.iter_mut() {
        pos.0 += vel.0;
    }
}

/// An exclusive system whose result depends on iteration order.
fn act(world: &mut World) {
    let input = world.resource::<Input>().copied().unwrap_or_default().0;
    let mut query = world.query::<(Entity, &Pos)>();
    let mut fold = 0i64;
    let mut order = Vec::new();
    for (at, (entity, pos)) in query.iter(world).enumerate() {
        fold = fold
            .wrapping_mul(31)
            .wrapping_add(at as i64 * i64::from(pos.0) + i64::from(entity.index()));
        order.push(entity);
    }
    for hit in world.read_events::<Hit>() {
        fold = fold.wrapping_add(i64::from(hit.0));
    }
    {
        let score = world.get_resource_or_default();
        score.0 = score.0.wrapping_add(fold);
        score.1.push(order.len() as u32);
        if score.1.len() > 4 {
            score.1.remove(0);
        }
    }
    let players: Vec<Entity> = order
        .iter()
        .copied()
        .filter(|e| world.get::<Player>(*e).is_some())
        .collect();
    for player in players {
        let speed = 1 + 2 * i32::from(input & 1) + 3 * i32::from((input >> 1) & 1);
        world.get_mut::<Vel>(player).unwrap().0 = speed;
        let pos = world.get::<Pos>(player).unwrap().0;
        if pos >= 600 {
            world.get_mut::<Pos>(player).unwrap().0 = 0;
        }
        set_tier(world, player, pos / 120 - 1);
        if input & 1 != 0 {
            world.insert(player, Boost(input)).unwrap();
        } else {
            let _ = world.remove::<Boost>(player);
        }
        if input & 2 != 0 {
            world.insert(player, Stun(input)).unwrap();
        } else {
            let _ = world.remove::<Stun>(player);
        }
        if input & 4 != 0 {
            let shot = world.spawn();
            let at = world.get::<Pos>(player).unwrap().0;
            world.insert(shot, Pos(at)).unwrap();
            world.insert(shot, Vel(3)).unwrap();
            world.insert(shot, Trail(vec![at])).unwrap();
            world.insert(shot, ChildOf(player)).unwrap();
        }
    }
    for entity in order {
        if let Some(trail) = world.get_mut::<Trail>(entity) {
            let last = trail.0.last().copied().unwrap_or(0);
            trail.0.push(last + 1);
            if trail.0.len() > 6 {
                let gone = trail.0.len() as u32;
                world.despawn(entity).unwrap();
                world.send_event(Hit(gone));
            }
        }
    }
}

trait ScoreExt {
    fn get_resource_or_default(&mut self) -> &mut Score;
}

impl ScoreExt for World {
    fn get_resource_or_default(&mut self) -> &mut Score {
        if self.resource::<Score>().is_none() {
            self.insert_resource(Score::default());
        }
        self.resource_mut::<Score>().unwrap()
    }
}

fn peer() -> World {
    let mut world = world();
    for i in 0..3 {
        let player = world.spawn();
        world.insert(player, Player(i)).unwrap();
        world.insert(player, Pos(i as i32 * 10)).unwrap();
        world.insert(player, Vel(0)).unwrap();
        world
            .assign_guid(player, EntityGuid(100 + u64::from(i)))
            .unwrap();
    }
    populate(&mut world, 30);
    world.insert_resource(Input(0));
    world.add_fn_system(movement).unwrap();
    world.add_fn_system(act).unwrap();
    world
}

fn simulate(world: &mut World, input: u8) {
    world.insert_resource(Input(input));
    world.run_schedule();
}

/// GGPO-style: a peer learns each frame's input `delay` frames late, predicts the last
/// confirmed input meanwhile, and on a wrong guess restores the frame's snapshot and
/// re-simulates.
struct RollbackPeer {
    world: WorldRollbackSet,
    ring: Vec<WorldSnapshot>,
    used: Vec<u8>,
    rollbacks: u32,
    dropped: u32,
}

const WINDOW: u32 = 8;

impl RollbackPeer {
    fn input(confirmed: Option<u32>, frame: u32) -> u8 {
        match confirmed {
            Some(c) if frame <= c => real_input(frame),
            Some(c) => real_input(c),
            None => 0,
        }
    }

    /// Simulates `frame` with the input it predicts, capturing first.
    fn step(&mut self, world: &mut World, frame: u32, confirmed: Option<u32>) {
        let slot = (frame % (WINDOW + 1)) as usize;
        world
            .capture_world_into(&self.world, &mut self.ring[slot])
            .unwrap();
        let input = Self::input(confirmed, frame);
        self.used[frame as usize] = input;
        simulate(world, input);
    }

    /// Frame `confirmed`'s input arrives; `next` frames have been simulated.
    fn confirm(&mut self, world: &mut World, confirmed: u32, next: u32) {
        if self.used[confirmed as usize] == real_input(confirmed) {
            return;
        }
        assert!(next - confirmed <= WINDOW);
        let slot = (confirmed % (WINDOW + 1)) as usize;
        let report = world.restore_world(&self.ring[slot]).unwrap();
        self.rollbacks += 1;
        self.dropped += report.archetypes_dropped;
        for frame in confirmed..next {
            self.step(world, frame, Some(confirmed));
        }
    }
}

#[test]
fn two_peers_with_different_mispredicted_histories_checksum_the_same() {
    const FRAMES: u32 = 240;
    const DELAY: u32 = 5;
    let mut truth = peer();
    let mut predicted = peer();
    let set = set(&predicted);
    let mut session = RollbackPeer {
        world: set,
        ring: (0..=WINDOW).map(|_| WorldSnapshot::new()).collect(),
        used: vec![0; FRAMES as usize],
        rollbacks: 0,
        dropped: 0,
    };
    let checksum = |world: &mut World| {
        let (ron, order, stunned, score, archetypes) = state(world);
        let mut hasher = blake3::Hasher::new();
        hasher.update(ron.as_bytes());
        hasher.update(format!("{order:?}{stunned:?}{score:?}{archetypes}").as_bytes());
        *hasher.finalize().as_bytes()
    };
    for frame in 0..FRAMES {
        simulate(&mut truth, real_input(frame));
        let confirmed = frame.checked_sub(DELAY);
        if let Some(c) = confirmed {
            session.confirm(&mut predicted, c, frame);
        }
        session.step(&mut predicted, frame, confirmed);
    }
    for c in FRAMES - DELAY..FRAMES {
        session.confirm(&mut predicted, c, FRAMES);
    }
    assert!(session.rollbacks > 20, "{} rollbacks", session.rollbacks);
    assert!(
        session.dropped > 0,
        "the mispredicted futures made archetypes the true one did not"
    );
    assert_ne!(predicted.timeline(), truth.timeline());
    assert_eq!(checksum(&mut predicted), checksum(&mut truth));

    // The same frames without rollback diverge, so the checksum can see a misprediction.
    let mut stale = peer();
    for frame in 0..FRAMES {
        simulate(
            &mut stale,
            RollbackPeer::input(frame.checked_sub(DELAY), frame),
        );
    }
    assert_ne!(checksum(&mut stale), checksum(&mut truth));
}
