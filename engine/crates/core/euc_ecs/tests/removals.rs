//! ECS-19: removal records by component id.

use euc_ecs::{
    ChildOf, Children, Commands, Component, ComponentId, EcsError, Entity, Query, Removal, World,
    WorldDesc,
};
use euc_math::{Rng, StreamId};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hp(i32);
impl Component for Hp {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Armor(i32);
impl Component for Armor {}

/// Stored sparse.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stun;
impl Component for Stun {}

struct Ids {
    hp: ComponentId,
    armor: ComponentId,
    stun: ComponentId,
    child_of: ComponentId,
    children: ComponentId,
}

fn world_with(capacity: u32) -> (World, Ids) {
    let mut world = World::new(WorldDesc {
        removal_log_capacity: capacity,
        ..WorldDesc::default()
    });
    let ids = Ids {
        hp: world.register_component::<Hp>("t::Hp", false),
        armor: world.register_component::<Armor>("t::Armor", false),
        stun: world.register_component::<Stun>("t::Stun", true),
        child_of: world.register_component::<ChildOf>("t::ChildOf", false),
        children: world.register_component::<Children>("t::Children", false),
    };
    (world, ids)
}

fn tracked(capacity: u32) -> (World, Ids) {
    let (mut world, ids) = world_with(capacity);
    for id in [ids.hp, ids.armor, ids.stun, ids.child_of, ids.children] {
        assert!(world.track_removals(id));
    }
    (world, ids)
}

fn all(world: &World, since: u64) -> Vec<(Entity, ComponentId)> {
    world
        .removals_since(since)
        .unwrap()
        .map(|r| (r.entity, r.component))
        .collect()
}

#[test]
fn removed_since_reports_remove_and_despawn() {
    let (mut world, ids) = tracked(1024);
    let a = world.spawn();
    let b = world.spawn();
    let c = world.spawn();
    for e in [a, b, c] {
        world.insert(e, Hp(1)).unwrap();
        world.insert(e, Stun).unwrap();
    }
    let since = world.advance_change_tick();
    world.remove::<Hp>(b).unwrap();
    world.remove::<Stun>(a).unwrap();
    world.despawn(c).unwrap();
    // Removals applied from `Commands` at a sync point.
    fn strip(query: Query<(Entity, &Hp)>, mut commands: Commands) {
        for (entity, _) in query.iter() {
            commands.remove::<Hp>(entity);
        }
    }
    world.add_fn_system(strip).unwrap();
    world.run_schedule();

    assert_eq!(
        world
            .removed_since(ids.hp, since)
            .unwrap()
            .collect::<Vec<_>>(),
        [b, c, a]
    );
    assert_eq!(
        world
            .removed_since(ids.stun, since)
            .unwrap()
            .collect::<Vec<_>>(),
        [a, c]
    );
    let dead = world.removed_since(ids.hp, since).unwrap().nth(1).unwrap();
    assert_eq!(dead, c, "the generation it had");
    assert!(!world.is_alive(dead));
}

#[test]
fn despawn_records_in_id_order_and_cascade_pre_order() {
    let (mut world, ids) = tracked(1024);
    let parent = world.spawn();
    let kid1 = world.spawn();
    let kid2 = world.spawn();
    let grandkid = world.spawn();
    world.insert(parent, Stun).unwrap();
    world.insert(parent, Hp(1)).unwrap();
    world.insert(kid1, ChildOf(parent)).unwrap();
    world.insert(kid1, Armor(1)).unwrap();
    world.insert(kid2, ChildOf(parent)).unwrap();
    world.insert(grandkid, ChildOf(kid1)).unwrap();
    world.insert(grandkid, Stun).unwrap();
    let since = world.advance_change_tick();
    world.despawn(parent).unwrap();
    assert_eq!(
        all(&world, since),
        [
            (parent, ids.hp),
            (parent, ids.stun),
            (parent, ids.children),
            (kid1, ids.armor),
            (kid1, ids.child_of),
            (kid1, ids.children),
            (grandkid, ids.stun),
            (grandkid, ids.child_of),
            (kid2, ids.child_of),
        ]
    );
}

#[test]
fn root_despawn_records_parents_children_first() {
    let (mut world, ids) = tracked(1024);
    let parent = world.spawn();
    let kid = world.spawn();
    world.insert(kid, ChildOf(parent)).unwrap();
    world.insert(kid, Hp(1)).unwrap();
    let since = world.advance_change_tick();
    world.despawn(kid).unwrap();
    assert_eq!(
        all(&world, since),
        [(parent, ids.children), (kid, ids.hp), (kid, ids.child_of)]
    );
    assert!(world.is_alive(parent));
}

#[test]
fn reparent_is_not_a_childof_removal() {
    let (mut world, ids) = tracked(1024);
    let old = world.spawn();
    let new = world.spawn();
    let kid = world.spawn();
    world.insert(kid, ChildOf(old)).unwrap();
    let since = world.advance_change_tick();
    world.insert(kid, ChildOf(new)).unwrap();
    assert_eq!(all(&world, since), [(old, ids.children)]);
}

#[test]
fn untracked_or_unknown_is_an_error() {
    let (mut world, ids) = world_with(1024);
    let unknown = ComponentId(999);
    assert!(matches!(
        world.removed_since(ids.hp, 0).err(),
        Some(EcsError::RemovalsUntracked(id)) if id == ids.hp
    ));
    assert!(!world.track_removals(unknown));
    assert!(world.track_removals(ids.hp));
    assert!(world.track_removals(ids.hp), "idempotent");
    assert!(matches!(
        world.removed_since(ids.armor, 0).err(),
        Some(EcsError::RemovalsUntracked(id)) if id == ids.armor
    ));
    assert!(matches!(
        world.removed_since(unknown, 0).err(),
        Some(EcsError::RemovalsUntracked(_))
    ));
    let err = world.removed_since(ids.armor, 0).err().unwrap().to_string();
    assert!(err.contains("track_removals"), "{err}");
}

#[test]
fn reader_loop_sees_each_removal_once() {
    let (mut world, ids) = tracked(1024);
    let entities: Vec<Entity> = (0..30)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Hp(i)).unwrap();
            e
        })
        .collect();
    let mut last = world.advance_change_tick();
    let mut seen = Vec::new();
    for pass in 0..10 {
        for e in entities.iter().skip(pass * 3).take(3) {
            world.remove::<Hp>(*e).unwrap();
        }
        let now = world.advance_change_tick();
        let tick = world.change_tick();
        seen.extend(world.removed_since(ids.hp, last).unwrap());
        assert_eq!(world.change_tick(), tick, "reads leave the change tick");
        last = now;
    }
    assert_eq!(seen, entities);
}

#[test]
fn remove_then_reinsert_shows_in_both() {
    let (mut world, ids) = tracked(1024);
    let e = world.spawn();
    world.insert(e, Hp(1)).unwrap();
    let since = world.advance_change_tick();
    world.remove::<Hp>(e).unwrap();
    world.insert(e, Hp(2)).unwrap();
    assert_eq!(
        world
            .removed_since(ids.hp, since)
            .unwrap()
            .collect::<Vec<_>>(),
        [e]
    );
    assert_eq!(world.changed_since(ids.hp, since).collect::<Vec<_>>(), [e]);
    assert!(world.has_component(e, ids.hp));
}

#[test]
fn nothing_is_recorded_for_absent_dead_or_replaced() {
    let (mut world, ids) = tracked(1024);
    let e = world.spawn();
    let dead = world.spawn();
    world.insert(e, Hp(1)).unwrap();
    world.insert(dead, Hp(1)).unwrap();
    world.despawn(dead).unwrap();
    let since = world.advance_change_tick();
    world.remove::<Armor>(e).unwrap();
    world.remove::<Stun>(e).unwrap();
    assert!(world.remove::<Hp>(dead).is_err());
    assert!(world.despawn(dead).is_err());
    world.insert(e, Hp(2)).unwrap();
    assert!(all(&world, since).is_empty());
    assert!(!world.has_component(dead, ids.hp));
    assert!(!world.has_component(e, ComponentId(999)));
}

#[test]
fn reused_index_is_another_entity() {
    let (mut world, ids) = tracked(1024);
    let old = world.spawn();
    world.insert(old, Hp(1)).unwrap();
    let since = world.advance_change_tick();
    world.despawn(old).unwrap();
    let new = world.spawn();
    assert_eq!(new.index(), old.index());
    world.insert(new, Hp(2)).unwrap();
    world.remove::<Hp>(new).unwrap();
    let records: Vec<Entity> = world.removed_since(ids.hp, since).unwrap().collect();
    assert_eq!(records, [old, new]);
    assert_ne!(records[0], records[1]);
    world.insert(new, Hp(3)).unwrap();
    assert!(!world.has_component(old, ids.hp));
    assert!(world.has_component(new, ids.hp));
}

#[test]
fn overflow_reports_lost_then_resync_continues() {
    let (mut world, ids) = tracked(64);
    let entities: Vec<Entity> = (0..100)
        .map(|_| {
            let e = world.spawn();
            world.insert(e, Hp(0)).unwrap();
            e
        })
        .collect();
    let last = world.advance_change_tick();
    let mut stamps = Vec::new();
    for e in &entities {
        stamps.push(world.change_tick());
        world.remove::<Hp>(*e).unwrap();
        world.advance_change_tick();
    }
    let now = world.advance_change_tick();
    // 100 records into 64: the oldest 36 are dropped, and the last dropped one sets the horizon.
    assert_eq!(
        world.removals_since(last).err(),
        Some(EcsError::RemovalsLost {
            horizon: stamps[35]
        })
    );
    assert_eq!(
        world.removed_since(ids.hp, last).err(),
        Some(EcsError::RemovalsLost {
            horizon: stamps[35]
        })
    );
    assert!(
        world.removals_since(stamps[35]).is_ok(),
        "complete from the horizon"
    );
    // The reader resyncs from the world, then continues from `now`.
    let mut last = now;
    world.insert(entities[0], Hp(1)).unwrap();
    world.remove::<Hp>(entities[0]).unwrap();
    let now = world.advance_change_tick();
    assert_eq!(
        world
            .removed_since(ids.hp, last)
            .unwrap()
            .collect::<Vec<_>>(),
        [entities[0]]
    );
    last = now;
    assert_eq!(world.removed_since(ids.hp, last).unwrap().count(), 0);
}

#[test]
fn late_tracking_starts_at_its_tick() {
    let (mut world, ids) = world_with(1024);
    assert!(world.track_removals(ids.hp));
    let e = world.spawn();
    world.insert(e, Hp(1)).unwrap();
    world.insert(e, Armor(1)).unwrap();
    let early = world.advance_change_tick();
    world.advance_change_tick();
    let from = world.change_tick();
    assert!(world.track_removals(ids.armor));
    let after = world.advance_change_tick();
    world.remove::<Armor>(e).unwrap();
    world.remove::<Hp>(e).unwrap();
    assert_eq!(
        world.removed_since(ids.armor, early).err(),
        Some(EcsError::RemovalsLost { horizon: from })
    );
    assert_eq!(
        world.removals_since(early).err(),
        Some(EcsError::RemovalsLost { horizon: from })
    );
    assert_eq!(
        world
            .removed_since(ids.hp, early)
            .unwrap()
            .collect::<Vec<_>>(),
        [e],
        "another component's reader is unaffected"
    );
    assert_eq!(world.removed_since(ids.armor, after).unwrap().count(), 1);
    assert_eq!(world.removals_since(after).unwrap().count(), 2);
}

#[test]
fn restore_clears_the_log() {
    type Restore = fn(&mut World, &World) -> Result<(), EcsError>;
    let paths: [(&str, Restore); 4] = [
        ("restore_ron", |w, src| {
            w.restore_ron(&src.snapshot_ron().unwrap())
        }),
        ("restore_ron_known", |w, src| {
            w.restore_ron_known(&src.snapshot_ron().unwrap())
                .map(|_| ())
        }),
        ("restore_binary", |w, src| {
            w.restore_binary(&src.snapshot_binary().unwrap())
        }),
        ("restore_entities", |w, src| {
            w.restore_entities(&src.snapshot_entities().unwrap())
        }),
    ];
    for (name, restore) in paths {
        let (mut world, ids) = tracked(1024);
        let e = world.spawn();
        world.insert(e, Hp(1)).unwrap();
        let before = world.advance_change_tick();
        world.remove::<Hp>(e).unwrap();
        let (source, _) = world_with(1024);
        restore(&mut world, &source).unwrap();
        assert!(
            matches!(
                world.removals_since(before),
                Err(EcsError::RemovalsLost { .. })
            ),
            "{name}"
        );
        let after = world.advance_change_tick();
        let e = world.spawn();
        world.insert(e, Hp(1)).unwrap();
        world.remove::<Hp>(e).unwrap();
        assert_eq!(
            world
                .removed_since(ids.hp, after)
                .unwrap()
                .collect::<Vec<_>>(),
            [e],
            "{name}: tracking is kept"
        );
    }

    // A refused restore and `restore_column` leave the log intact.
    let (mut world, ids) = tracked(1024);
    let e = world.spawn();
    world.insert(e, Hp(1)).unwrap();
    let before = world.advance_change_tick();
    world.remove::<Hp>(e).unwrap();
    let _pending = world.reserve_entity();
    assert!(world
        .restore_ron(&world_with(1024).0.snapshot_ron().unwrap())
        .is_err());
    world.flush_reserved();
    assert_eq!(world.removed_since(ids.hp, before).unwrap().count(), 1);

    #[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
    struct Score(i32);
    impl Component for Score {}
    world.insert(e, Score(1)).unwrap();
    let column = world.snapshot_column::<Score>("Score").unwrap();
    world.restore_column::<Score>(&column).unwrap();
    assert_eq!(world.removed_since(ids.hp, before).unwrap().count(), 1);

    // Tracking changes no snapshot bytes.
    let build = |track: bool| {
        let (mut world, ids) = world_with(1024);
        if track {
            world.track_removals(ids.hp);
        }
        let e = world.spawn();
        world.insert(e, Hp(1)).unwrap();
        world.remove::<Hp>(e).unwrap();
        world.snapshot_binary().unwrap()
    };
    assert_eq!(build(true), build(false));
}

#[test]
fn removals_since_matches_a_model() {
    fn run(seed: u64) -> Vec<Removal> {
        let (mut world, ids) = tracked(1 << 16);
        let mut rng = Rng::stream(seed, StreamId(19));
        let mut live: Vec<Entity> = Vec::new();
        let mut model: Vec<(Entity, ComponentId)> = Vec::new();
        let since = world.advance_change_tick();
        for _ in 0..3_000 {
            let roll = rng.next_u32() % 10;
            if live.is_empty() || roll < 3 {
                let e = world.spawn();
                world.insert(e, Hp(1)).unwrap();
                if rng.next_u32().is_multiple_of(2) {
                    world.insert(e, Stun).unwrap();
                }
                live.push(e);
                continue;
            }
            let at = (rng.next_u32() as usize) % live.len();
            let e = live[at];
            match roll {
                3..=4 => {
                    if world.has_component(e, ids.hp) {
                        model.push((e, ids.hp));
                    }
                    world.remove::<Hp>(e).unwrap();
                }
                5 => {
                    if world.has_component(e, ids.stun) {
                        model.push((e, ids.stun));
                    }
                    world.remove::<Stun>(e).unwrap();
                }
                6 => world.insert(e, Armor(1)).unwrap(),
                _ => {
                    // A leaf despawn: every tracked component it holds, in id order.
                    for id in [ids.hp, ids.armor, ids.stun] {
                        if world.has_component(e, id) {
                            model.push((e, id));
                        }
                    }
                    world.despawn(e).unwrap();
                    live.swap_remove(at);
                }
            }
        }
        let records: Vec<Removal> = world.removals_since(since).unwrap().collect();
        let got: Vec<(Entity, ComponentId)> =
            records.iter().map(|r| (r.entity, r.component)).collect();
        assert_eq!(got, model);
        let hp: Vec<Entity> = world.removed_since(ids.hp, since).unwrap().collect();
        let filtered: Vec<Entity> = records
            .iter()
            .filter(|r| r.component == ids.hp)
            .map(|r| r.entity)
            .collect();
        assert_eq!(hp, filtered);
        records
    }
    assert_eq!(run(7), run(7), "the same history gives the same records");
}
