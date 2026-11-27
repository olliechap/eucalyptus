//! ECS-10: rollback column snapshots. A restore puts a set's values back on the captured entities
//! that are still alive with the captured generation, and changes nothing else.

use euc_ecs::{
    Added, ChildOf, Children, ColumnRestore, ColumnSnapshot, Component, ComponentId, EcsError,
    Entity, EntityGuid, QueryState, RollbackSet, World, WorldDesc,
};
use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(i32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(i32);
impl Component for Vel {}

/// Stored sparse, in the set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Stun(u8);
impl Component for Stun {}

/// Outside every set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Name(u32);
impl Component for Name {}

/// A table scope marker.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Predicted;
impl Component for Predicted {}

/// A sparse scope marker.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Local;
impl Component for Local {}

struct Ids {
    pos: ComponentId,
    vel: ComponentId,
    stun: ComponentId,
}

fn world() -> (World, Ids) {
    let mut world = World::new(WorldDesc {
        removal_log_capacity: 4096,
        ..WorldDesc::default()
    });
    world.register_reflected::<Name>("t::Name");
    world.register_reflected::<Pos>("t::Pos");
    world.register_reflected::<Vel>("t::Vel");
    world.register_component::<Stun>("t::Stun", true);
    world.register_reflected::<Stun>("t::Stun");
    world.register_reflected::<Predicted>("t::Predicted");
    world.register_component::<Local>("t::Local", true);
    world.register_component::<ChildOf>("t::ChildOf", false);
    world.register_component::<Children>("t::Children", false);
    world.register_component::<EntityGuid>("t::EntityGuid", false);
    let ids = Ids {
        pos: world.component_id_of::<Pos>().unwrap(),
        vel: world.component_id_of::<Vel>().unwrap(),
        stun: world.component_id_of::<Stun>().unwrap(),
    };
    (world, ids)
}

fn set(world: &World) -> RollbackSet {
    RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Stun>()
        .bind(world)
        .unwrap()
}

/// What a set type and the outside type hold on `entity`.
type Row = (Option<Pos>, Option<Vel>, Option<Stun>, Option<Name>);

fn row(world: &World, entity: Entity) -> Row {
    (
        world.get::<Pos>(entity).copied(),
        world.get::<Vel>(entity).copied(),
        world.get::<Stun>(entity).copied(),
        world.get::<Name>(entity).copied(),
    )
}

fn rows(world: &World) -> Vec<(Entity, Row)> {
    world.entities().map(|e| (e, row(world, e))).collect()
}

/// `count` entities with `Pos`, `Vel` and `Name`, every third with `Stun`.
fn populate(world: &mut World, count: i32) -> Vec<Entity> {
    (0..count)
        .map(|i| {
            let e = world.spawn();
            world.insert(e, Pos(i)).unwrap();
            world.insert(e, Vel(-i)).unwrap();
            world.insert(e, Name(i as u32)).unwrap();
            if i % 3 == 0 {
                world.insert(e, Stun(i as u8)).unwrap();
            }
            e
        })
        .collect()
}

/// Generations, alive bits, the free list and the next ids, as the snapshot and allocator see
/// them: the next eight `spawn`s and `reserve_entity`s are read on a copy.
fn allocator(world: &World) -> (usize, Vec<Entity>, Vec<Entity>) {
    let mut spawns = World::new(WorldDesc::default());
    spawns
        .restore_entities(&world.snapshot_entities().unwrap())
        .unwrap();
    let mut reserves = World::new(WorldDesc::default());
    reserves
        .restore_entities(&world.snapshot_entities().unwrap())
        .unwrap();
    (
        world.alive_count(),
        (0..8).map(|_| spawns.spawn()).collect(),
        (0..8).map(|_| reserves.reserve_entity()).collect(),
    )
}

#[test]
fn restore_puts_back_values_on_survivors() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 12);
    let set = set(&world);
    let snap = world.capture_columns(&set).unwrap();
    let captured = rows(&world);

    world.get_mut::<Pos>(entities[0]).unwrap().0 = 100;
    world.get_mut::<Vel>(entities[1]).unwrap().0 = 100;
    world.get_mut::<Stun>(entities[3]).unwrap().0 = 100;
    world.remove::<Pos>(entities[2]).unwrap();
    world.remove::<Stun>(entities[6]).unwrap();
    world.insert(entities[4], Stun(9)).unwrap();
    world.get_mut::<Name>(entities[5]).unwrap().0 = 500;
    world.despawn(entities[11]).unwrap();
    let late = world.spawn();
    world.insert(late, Pos(77)).unwrap();
    world.insert(late, Name(77)).unwrap();
    let names: Vec<_> = world
        .entities()
        .map(|e| (e, world.get::<Name>(e).copied()))
        .collect();
    let before = allocator(&world);
    let live_before: Vec<Entity> = world.entities().collect();

    let report = world.restore_columns(&snap).unwrap();
    assert_eq!(report.restored, 11);
    assert_eq!(report.dead, 1);

    for (entity, (pos, vel, stun, _)) in &captured {
        if *entity == entities[11] {
            continue;
        }
        let (p, v, s, _) = row(&world, *entity);
        assert_eq!((p, v, s), (*pos, *vel, *stun), "{entity:?}");
    }
    let names_after: Vec<_> = world
        .entities()
        .map(|e| (e, world.get::<Name>(e).copied()))
        .collect();
    assert_eq!(
        names_after, names,
        "components outside the set are untouched"
    );
    assert_eq!(world.get::<Name>(entities[5]), Some(&Name(500)));
    assert_eq!(
        row(&world, late),
        (Some(Pos(77)), None, None, Some(Name(77)))
    );
    assert_eq!(world.entities().collect::<Vec<_>>(), live_before);
    assert_eq!(
        allocator(&world),
        before,
        "the restore touched the allocator"
    );
}

#[test]
fn restore_after_spawns_and_despawns_matches_capture() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 4);
    let set = set(&world);
    let snap = world.capture_columns(&set).unwrap();

    world.despawn(entities[1]).unwrap();
    world.despawn(entities[2]).unwrap();
    // Reuses a freed slot with a new generation.
    let reused = world.spawn();
    assert!(reused.index() == entities[1].index() || reused.index() == entities[2].index());
    world.insert(reused, Pos(-50)).unwrap();
    world.insert(reused, Name(50)).unwrap();
    let fresh = world.spawn();
    world.insert(fresh, Vel(60)).unwrap();
    world.insert(fresh, Stun(6)).unwrap();

    let report = world.restore_columns(&snap).unwrap();
    assert_eq!(report.restored, 2);
    assert_eq!(report.dead, 2);
    assert!(!world.is_alive(entities[1]) && !world.is_alive(entities[2]));
    assert_eq!(
        row(&world, reused),
        (Some(Pos(-50)), None, None, Some(Name(50)))
    );
    assert_eq!(
        row(&world, fresh),
        (None, Some(Vel(60)), Some(Stun(6)), None)
    );
    assert_eq!(world.get::<Pos>(entities[3]), Some(&Pos(3)));
}

#[test]
fn restore_is_idempotent() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 9);
    let set = set(&world);
    let snap = world.capture_columns(&set).unwrap();
    world.get_mut::<Pos>(entities[0]).unwrap().0 = 1000;
    world.remove::<Vel>(entities[1]).unwrap();
    world.insert(entities[2], Stun(2)).unwrap();
    world.restore_columns(&snap).unwrap();
    let once = rows(&world);
    let bytes = world.snapshot_binary().unwrap();
    world.advance_change_tick();
    world.restore_columns(&snap).unwrap();
    assert_eq!(rows(&world), once);
    // Only the change tick in the header moved.
    let again = world.snapshot_binary().unwrap();
    assert_eq!(again.len(), bytes.len());
    assert_eq!(again[16..], bytes[16..]);
}

#[test]
fn scope_limits_capture_and_restore() {
    for sparse in [false, true] {
        let (mut world, _) = world();
        let entities = populate(&mut world, 6);
        let mark = |world: &mut World, e: Entity| {
            if sparse {
                world.insert(e, Local).unwrap()
            } else {
                world.insert(e, Predicted).unwrap()
            }
        };
        mark(&mut world, entities[4]);
        mark(&mut world, entities[1]);
        let builder = RollbackSet::builder().with::<Pos>().with::<Stun>();
        let set = if sparse {
            builder.scope::<Local>()
        } else {
            builder.scope::<Predicted>()
        }
        .bind(&world)
        .unwrap();
        let snap = world.capture_columns(&set).unwrap();
        assert_eq!(
            snap.entities(),
            &[entities[1], entities[4]],
            "ascending index"
        );

        for e in &entities {
            world.get_mut::<Pos>(*e).unwrap().0 += 10;
        }
        // Gains the marker after the capture: neither captured nor written.
        mark(&mut world, entities[2]);
        // Loses it: still restored.
        if sparse {
            world.remove::<Local>(entities[4]).unwrap();
        } else {
            world.remove::<Predicted>(entities[4]).unwrap();
        }
        let report = world.restore_columns(&snap).unwrap();
        assert_eq!((report.restored, report.dead), (2, 0));
        for (i, e) in entities.iter().enumerate() {
            let expected = if i == 1 || i == 4 {
                i as i32
            } else {
                i as i32 + 10
            };
            assert_eq!(
                world.get::<Pos>(*e),
                Some(&Pos(expected)),
                "sparse {sparse}, {i}"
            );
        }
    }
}

#[test]
fn restore_refuses_and_changes_nothing() {
    let (mut world, ids) = world();
    let entities = populate(&mut world, 5);
    assert!(world.track_removals(ids.pos));
    let since = world.advance_change_tick();
    world.remove::<Pos>(entities[0]).unwrap();
    let (other, _) = {
        let (mut other, ids) = self::world();
        populate(&mut other, 5);
        (other, ids)
    };
    let foreign = other.capture_columns(&set(&other)).unwrap();
    let ron = world.snapshot_ron().unwrap();
    let removals: Vec<_> = world.removals_since(since).unwrap().collect();

    for snap in [&foreign, &ColumnSnapshot::new()] {
        assert!(matches!(
            world.restore_columns(snap),
            Err(EcsError::Snapshot(_))
        ));
        assert_eq!(world.snapshot_ron().unwrap(), ron);
        assert_eq!(
            world.removals_since(since).unwrap().collect::<Vec<_>>(),
            removals
        );
    }
    let mut kept = world.capture_columns(&set(&world)).unwrap();
    assert!(matches!(
        world.capture_columns_into(&set(&other), &mut kept),
        Err(EcsError::Snapshot(_))
    ));
    assert!(matches!(
        world.capture_columns(&set(&other)),
        Err(EcsError::Snapshot(_))
    ));
    assert_eq!(
        kept.get::<Pos>(entities[1]),
        Some(&Pos(1)),
        "a refused capture keeps the snapshot"
    );
}

#[test]
fn bind_orders_by_component_id() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 6);
    let forward = set(&world);
    let backward = RollbackSet::builder()
        .with::<Stun>()
        .with::<Vel>()
        .with::<Pos>()
        .with::<Vel>()
        .bind(&world)
        .unwrap();
    assert_eq!(forward.len(), 3);
    assert_eq!(backward.len(), 3);
    assert!(backward.contains::<Pos>() && !backward.contains::<Name>());

    let mut a = world.capture_columns(&forward).unwrap();
    let edit = |world: &mut World| {
        world.remove::<Pos>(entities[0]).unwrap();
        world.insert(entities[1], Stun(1)).unwrap();
        world.remove::<Vel>(entities[2]).unwrap();
        world.get_mut::<Pos>(entities[3]).unwrap().0 = 9;
    };
    edit(&mut world);
    world.restore_columns(&a).unwrap();
    let after_forward = (rows(&world), world.snapshot_binary().unwrap());
    let b = world.capture_columns(&backward).unwrap();
    world.capture_columns_into(&forward, &mut a).unwrap();
    edit(&mut world);
    world.restore_columns(&b).unwrap();
    assert_eq!(
        (rows(&world), world.snapshot_binary().unwrap()),
        after_forward
    );

    #[derive(Clone, Copy)]
    struct Unregistered;
    impl Component for Unregistered {}
    let Err(EcsError::Snapshot(why)) = RollbackSet::builder().with::<Unregistered>().bind(&world)
    else {
        panic!("an unregistered type binds");
    };
    assert!(why.contains("Unregistered"), "{why}");
    assert!(matches!(
        RollbackSet::builder()
            .with::<Pos>()
            .scope::<Predicted>()
            .scope::<Local>()
            .bind(&world),
        Err(EcsError::Snapshot(_))
    ));
}

#[test]
fn rollback_keeps_guid_index() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 6);
    world.assign_guid(entities[0], EntityGuid(10)).unwrap();
    world.assign_guid(entities[1], EntityGuid(11)).unwrap();
    let snap = world.capture_columns(&set(&world)).unwrap();

    world.remove::<EntityGuid>(entities[0]).unwrap();
    world.assign_guid(entities[2], EntityGuid(12)).unwrap();
    let late = world.spawn();
    world.assign_guid(late, EntityGuid(13)).unwrap();
    world.despawn(entities[1]).unwrap();
    world.get_mut::<Pos>(entities[2]).unwrap().0 = 99;
    let guids = |world: &World| -> Vec<(u64, Option<Entity>)> {
        (10..14)
            .map(|g| (g, world.guid_entity(EntityGuid(g))))
            .collect()
    };
    let before = guids(&world);

    world.restore_columns(&snap).unwrap();
    assert_eq!(guids(&world), before, "the restore changed the guid index");
    for (g, e) in guids(&world) {
        if let Some(e) = e {
            assert_eq!(world.get::<EntityGuid>(e), Some(&EntityGuid(g)));
        }
    }
    let scan: Vec<_> = world
        .entities()
        .filter_map(|e| world.get::<EntityGuid>(e).map(|g| (g.0, e)))
        .collect();
    assert_eq!(scan, vec![(12, entities[2]), (13, late)]);
    assert!(entities
        .iter()
        .enumerate()
        .all(|(i, e)| i == 1 || world.is_alive(*e)));
    assert_eq!(world.get::<Pos>(entities[2]), Some(&Pos(2)));
}

#[test]
fn rollback_keeps_hierarchy() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 6);
    world.insert(entities[1], ChildOf(entities[0])).unwrap();
    world.insert(entities[2], ChildOf(entities[0])).unwrap();
    let snap = world.capture_columns(&set(&world)).unwrap();

    let late = world.spawn();
    world.insert(late, ChildOf(entities[0])).unwrap();
    world.insert(entities[2], ChildOf(late)).unwrap();
    world.insert(entities[3], ChildOf(entities[4])).unwrap();
    let doomed = world.spawn();
    world.insert(doomed, ChildOf(entities[5])).unwrap();
    world.despawn(doomed).unwrap();
    let tree = |world: &World| -> Vec<(Entity, Option<ChildOf>, Option<Children>)> {
        world
            .entities()
            .map(|e| {
                (
                    e,
                    world.get::<ChildOf>(e).copied(),
                    world.get::<Children>(e).cloned(),
                )
            })
            .collect()
    };
    let before = tree(&world);
    world.restore_columns(&snap).unwrap();
    let after = tree(&world);
    assert_eq!(after, before, "the restore changed the hierarchy");
    // `Children` equals a rebuild from `ChildOf`.
    for (parent, _, children) in &after {
        let rebuilt: Vec<Entity> = world
            .entities()
            .filter(|e| world.get::<ChildOf>(*e).map(|c| c.0) == Some(*parent))
            .collect();
        let mut held = children.as_ref().map(|c| c.0.clone()).unwrap_or_default();
        held.sort_by_key(|e| e.index());
        assert_eq!(held, rebuilt, "{parent:?}");
    }
    assert!(entities.iter().all(|e| world.is_alive(*e)));
}

#[test]
fn restore_with_reservations_pending() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 4);
    let snap = world.capture_columns(&set(&world)).unwrap();
    world.get_mut::<Pos>(entities[0]).unwrap().0 = 40;
    let reserved: Vec<Entity> = (0..3).map(|_| world.reserve_entity()).collect();
    let report = world.restore_columns(&snap).unwrap();
    assert_eq!(report.restored, 4);
    assert_eq!(world.get::<Pos>(entities[0]), Some(&Pos(0)));
    world.flush_reserved();
    assert!(reserved.iter().all(|e| world.is_alive(*e)));
    assert_eq!(world.alive_count(), 7);
}

#[test]
fn restored_values_are_changes() {
    let (mut world, ids) = world();
    let entities = populate(&mut world, 6);
    let snap = world.capture_columns(&set(&world)).unwrap();
    world.remove::<Pos>(entities[1]).unwrap();
    world.insert(entities[2], Stun(2)).unwrap();
    world.get_mut::<Vel>(entities[4]).unwrap().0 = 44;
    let since = world.advance_change_tick();
    let mut added: QueryState<Entity, Added<Pos>> = world.query_filtered();
    let _ = added.iter(&world).count();
    world.advance_change_tick();

    world.restore_columns(&snap).unwrap();
    let pos: Vec<Entity> = world.changed_since(ids.pos, since).collect();
    let mut pos_sorted = pos.clone();
    pos_sorted.sort_by_key(|e| e.index());
    assert_eq!(pos_sorted, entities, "every written Pos row is a change");
    assert_eq!(world.changed_since(ids.vel, since).count(), 6);
    // Removed rows are not changes.
    assert_eq!(world.changed_since(ids.stun, since).count(), 2);
    let added_now: Vec<Entity> = added.iter(&world).collect();
    assert_eq!(
        added_now,
        vec![entities[1]],
        "only the re-inserted value is Added"
    );
    assert!(world.changed::<Vel>(entities[4], since));
}

#[test]
fn rollback_removals_are_recorded() {
    let (mut world, ids) = world();
    let entities = populate(&mut world, 8);
    for id in [ids.pos, ids.vel, ids.stun] {
        assert!(world.track_removals(id));
    }
    let reader = world.advance_change_tick();
    let snap = world.capture_columns(&set(&world)).unwrap();
    for e in [entities[5], entities[2], entities[7]] {
        world.remove::<Pos>(e).unwrap();
        world.remove::<Vel>(e).unwrap();
    }
    // Absent at capture, present now: the restore removes them.
    world.insert(entities[4], Stun(4)).unwrap();
    world.insert(entities[1], Stun(1)).unwrap();
    world.restore_columns(&snap).unwrap();
    let records: Vec<(Entity, ComponentId)> = world
        .removals_since(reader)
        .unwrap()
        .map(|r| (r.entity, r.component))
        .collect();
    let tail = &records[6..];
    assert_eq!(tail, &[(entities[1], ids.stun), (entities[4], ids.stun)]);
    // The reader from before the restore keeps its window.
    assert!(world.removals_since(reader).is_ok());
}

#[test]
fn rollback_removals_follow_component_id_then_index() {
    let (mut world, ids) = world();
    let entities = populate(&mut world, 8);
    for id in [ids.pos, ids.vel, ids.stun] {
        assert!(world.track_removals(id));
    }
    for e in [entities[6], entities[1]] {
        world.remove::<Pos>(e).unwrap();
        world.remove::<Vel>(e).unwrap();
    }
    let snap = world.capture_columns(&set(&world)).unwrap();
    world.insert(entities[6], Vel(6)).unwrap();
    world.insert(entities[6], Pos(6)).unwrap();
    world.insert(entities[1], Pos(1)).unwrap();
    world.insert(entities[1], Vel(1)).unwrap();
    let since = world.advance_change_tick();
    world.restore_columns(&snap).unwrap();
    let records: Vec<(Entity, ComponentId)> = world
        .removals_since(since)
        .unwrap()
        .map(|r| (r.entity, r.component))
        .collect();
    let mut expected = vec![
        (entities[1], ids.pos),
        (entities[6], ids.pos),
        (entities[1], ids.vel),
        (entities[6], ids.vel),
    ];
    expected.sort_by_key(|(e, id)| (id.0, e.index()));
    assert_eq!(records, expected);
}

/// A rebound capture restores the moved values on the new entity and skips the old one; values
/// the new entity already had in the capture are replaced, and ascending index order holds.
#[test]
fn rebind_moves_captured_values_to_another_entity() {
    for sparse in [false, true] {
        let (mut world, _) = world();
        let entities = populate(&mut world, 6);
        let mark = |world: &mut World, e: Entity| {
            if sparse {
                world.insert(e, Local).unwrap()
            } else {
                world.insert(e, Predicted).unwrap()
            }
        };
        for i in [1, 3, 4] {
            mark(&mut world, entities[i]);
        }
        let builder = RollbackSet::builder().with::<Pos>().with::<Stun>();
        let set = if sparse {
            builder.scope::<Local>()
        } else {
            builder.scope::<Predicted>()
        }
        .bind(&world)
        .unwrap();
        let mut snap = world.capture_columns(&set).unwrap();
        // 4 to 0: across the others, to an entity not captured.
        assert!(snap.rebind(entities[4], entities[0]));
        assert_eq!(snap.entities(), &[entities[0], entities[1], entities[3]]);
        assert_eq!(snap.get::<Pos>(entities[0]), Some(&Pos(4)));
        assert_eq!(snap.get::<Stun>(entities[0]), None, "4 had no Stun");
        assert_eq!(snap.get::<Stun>(entities[3]), Some(&Stun(3)));
        assert_eq!(snap.get::<Pos>(entities[4]), None);
        // 1 to 3: over a captured entity.
        assert!(snap.rebind(entities[1], entities[3]));
        assert_eq!(snap.entities(), &[entities[0], entities[3]]);
        assert_eq!(snap.get::<Pos>(entities[3]), Some(&Pos(1)));
        assert_eq!(snap.get::<Stun>(entities[3]), None, "1 had no Stun");
        // Not captured: nothing changes.
        assert!(!snap.rebind(entities[5], entities[2]));
        assert_eq!(snap.entities(), &[entities[0], entities[3]]);

        for e in &entities {
            world.get_mut::<Pos>(*e).unwrap().0 += 10;
        }
        let report = world.restore_columns(&snap).unwrap();
        assert_eq!((report.restored, report.dead), (2, 0), "sparse {sparse}");
        let pos: Vec<i32> = entities
            .iter()
            .map(|e| world.get::<Pos>(*e).unwrap().0)
            .collect();
        assert_eq!(pos, vec![4, 11, 12, 1, 14, 15], "sparse {sparse}");
        assert_eq!(world.get::<Stun>(entities[3]), None, "sparse {sparse}");
        assert_eq!(world.get::<Stun>(entities[0]), None, "sparse {sparse}");
    }
}

/// Unscoped, the old entity is still alive after a rebind but no longer captured: a restore
/// writes its values to the new entity and leaves it as it is.
#[test]
fn rebind_in_an_unscoped_snapshot_leaves_the_old_entity_alone() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 4);
    let mut snap = world.capture_columns(&set(&world)).unwrap();
    assert!(snap.rebind(entities[3], entities[1]));
    assert_eq!(snap.entities(), &[entities[0], entities[1], entities[2]]);
    for e in &entities {
        world.get_mut::<Pos>(*e).unwrap().0 += 10;
    }
    let report = world.restore_columns(&snap).unwrap();
    assert_eq!((report.restored, report.dead), (3, 0));
    let pos: Vec<i32> = entities
        .iter()
        .map(|e| world.get::<Pos>(*e).unwrap().0)
        .collect();
    assert_eq!(pos, vec![0, 3, 2, 13], "1 took 3's values; 3 kept its own");
    assert_eq!(world.get::<Stun>(entities[1]), Some(&Stun(3)));
    assert_eq!(world.get::<Vel>(entities[1]), Some(&Vel(-3)));
}

#[test]
fn snapshot_get_reads_captured_values() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 4);
    let snap = world.capture_columns(&set(&world)).unwrap();
    assert_eq!(snap.entities(), entities.as_slice());
    assert_eq!(snap.get::<Pos>(entities[2]), Some(&Pos(2)));
    assert_eq!(snap.get::<Stun>(entities[3]), Some(&Stun(3)));
    assert_eq!(snap.get::<Stun>(entities[1]), None, "absent at capture");
    assert_eq!(snap.get::<Name>(entities[1]), None, "not in the set");
    world.despawn(entities[1]).unwrap();
    let reused = world.spawn();
    assert_eq!(reused.index(), entities[1].index());
    assert_eq!(snap.get::<Pos>(reused), None, "another generation");
    let late = world.spawn();
    assert_eq!(snap.get::<Pos>(late), None, "not captured");
}

#[test]
fn value_only_window_round_trips_bytes() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 32);
    // Iterating moves the change tick, which the header holds, so the order is read first.
    let order: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
    let snap = world.capture_columns(&set(&world)).unwrap();
    let bytes = world.snapshot_binary().unwrap();
    for e in &entities {
        world.get_mut::<Pos>(*e).unwrap().0 *= 3;
        world.get_mut::<Vel>(*e).unwrap().0 += 5;
        if let Some(stun) = world.get_mut::<Stun>(*e) {
            stun.0 ^= 0xff;
        }
    }
    assert_ne!(world.snapshot_binary().unwrap(), bytes);
    world.restore_columns(&snap).unwrap();
    assert!(
        world.snapshot_binary().unwrap() == bytes,
        "the bytes differ"
    );
    let after: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
    assert_eq!(after, order, "no row moved");
}

#[test]
fn restore_matches_a_model() {
    fn case(seed: u64) -> (Vec<u8>, Vec<(Entity, ComponentId)>) {
        let (mut world, ids) = world();
        for id in [ids.pos, ids.vel, ids.stun] {
            assert!(world.track_removals(id));
        }
        let mut rng = Rng::stream(seed, StreamId(10));
        let mut live = populate(&mut world, 8);
        for e in live.iter().step_by(2) {
            world.insert(*e, Predicted).unwrap();
        }
        let scoped = seed % 2 == 1;
        let builder = RollbackSet::builder()
            .with::<Vel>()
            .with::<Stun>()
            .with::<Pos>();
        let set = if scoped {
            builder.scope::<Predicted>()
        } else {
            builder
        }
        .bind(&world)
        .unwrap();
        let snap = world.capture_columns(&set).unwrap();
        let captured: Vec<(Entity, Row)> = world
            .entities()
            .filter(|e| !scoped || world.get::<Predicted>(*e).is_some())
            .map(|e| (e, row(&world, e)))
            .collect();
        assert_eq!(
            snap.entities(),
            captured.iter().map(|(e, _)| *e).collect::<Vec<_>>()
        );

        let ops = rng.next_u32() % 65;
        for _ in 0..ops {
            let roll = rng.next_u32() % 12;
            let pick =
                |rng: &mut Rng, live: &[Entity]| live[(rng.next_u32() as usize) % live.len()];
            if live.is_empty() || roll == 0 {
                let e = world.spawn();
                world.insert(e, Pos(rng.next_u32() as i32)).unwrap();
                live.push(e);
                continue;
            }
            let e = pick(&mut rng, &live);
            let value = rng.next_u32() as i32;
            match roll {
                1 => {
                    world.despawn(e).unwrap();
                    live.retain(|x| world.is_alive(*x));
                }
                2 => world.insert(e, Pos(value)).unwrap(),
                3 => world.remove::<Pos>(e).unwrap(),
                4 => world.insert(e, Vel(value)).unwrap(),
                5 => world.remove::<Vel>(e).unwrap(),
                6 => world.insert(e, Stun(value as u8)).unwrap(),
                7 => world.remove::<Stun>(e).unwrap(),
                8 => world.insert(e, Name(value as u32)).unwrap(),
                9 => {
                    let parent = pick(&mut rng, &live);
                    let _ = world.insert(e, ChildOf(parent));
                }
                10 => {
                    if world.get::<Predicted>(e).is_some() {
                        world.remove::<Predicted>(e).unwrap();
                    } else {
                        world.insert(e, Predicted).unwrap();
                    }
                }
                _ => {
                    if let Some(pos) = world.get_mut::<Pos>(e) {
                        pos.0 = value;
                    }
                }
            }
        }

        // The model: captured survivors get the captured set values; everything else is as now.
        let now = rows(&world);
        let tree: Vec<_> = world
            .entities()
            .map(|e| {
                (
                    world.get::<ChildOf>(e).copied(),
                    world.get::<Children>(e).cloned(),
                )
            })
            .collect();
        let predicted: Vec<_> = world
            .entities()
            .map(|e| world.get::<Predicted>(e).copied())
            .collect();
        let expected: Vec<(Entity, Row)> = now
            .iter()
            .map(|(e, r)| match captured.iter().find(|(c, _)| c == e) {
                Some((_, (p, v, s, _))) => (*e, (*p, *v, *s, r.3)),
                None => (*e, *r),
            })
            .collect();
        let dead = captured.iter().filter(|(e, _)| !world.is_alive(*e)).count() as u32;
        let since = world.advance_change_tick();
        let report = world.restore_columns(&snap).unwrap();
        assert_eq!(
            (report.restored, report.dead),
            (captured.len() as u32 - dead, dead)
        );
        assert_ne!(report, ColumnRestore::default());
        assert_eq!(rows(&world), expected, "seed {seed}");
        let tree_after: Vec<_> = world
            .entities()
            .map(|e| {
                (
                    world.get::<ChildOf>(e).copied(),
                    world.get::<Children>(e).cloned(),
                )
            })
            .collect();
        assert_eq!(tree_after, tree);
        let predicted_after: Vec<_> = world
            .entities()
            .map(|e| world.get::<Predicted>(e).copied())
            .collect();
        assert_eq!(predicted_after, predicted);
        let removals = world
            .removals_since(since)
            .unwrap()
            .map(|r| (r.entity, r.component))
            .collect();
        (world.snapshot_binary().unwrap(), removals)
    }
    for seed in 0..200 {
        assert_eq!(case(seed), case(seed), "seed {seed} is not deterministic");
    }
}

#[test]
fn scoped_snapshot_memory_follows_the_capture() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 100_000);
    for e in entities.iter().step_by(100_000 / 16) {
        world.insert(*e, Predicted).unwrap();
    }
    let set = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Stun>()
        .scope::<Predicted>()
        .bind(&world)
        .unwrap();
    let mut snap = world.capture_columns(&set).unwrap();
    assert_eq!(snap.entities().len(), 16);
    let bytes = snap.memory_bytes();
    assert!(bytes < 4096, "a scoped capture of 16 holds {bytes} bytes");
    world.capture_columns_into(&set, &mut snap).unwrap();
    assert_eq!(
        snap.memory_bytes(),
        bytes,
        "a steady-state capture keeps its size"
    );
    let whole = world
        .capture_columns(&RollbackSet::builder().with::<Pos>().bind(&world).unwrap())
        .unwrap();
    assert!(
        whole.memory_bytes() > 100_000 * 8,
        "an unscoped one follows the world"
    );
}

/// Ten table tags, combined in 1,024 ways, give the world over 1,000 archetypes.
macro_rules! tags {
    ($($tag:ident),*) => {
        $(
            #[derive(Clone, Copy)]
            struct $tag;
            impl Component for $tag {}
        )*
        fn tag_all(world: &mut World, e: Entity, bits: u32) {
            let mut bit = 0;
            $(
                if bits & (1 << bit) != 0 {
                    world.insert(e, $tag).unwrap();
                }
                bit += 1;
            )*
            let _ = bit;
        }
    };
}
tags!(T0, T1, T2, T3, T4, T5, T6, T7, T8, T9);

#[test]
fn scoped_snapshot_memory_ignores_world_archetypes() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 2_048);
    for (i, e) in entities.iter().enumerate() {
        tag_all(&mut world, *e, (i % 1024) as u32);
    }
    assert!(
        world.archetype_count() > 1_000,
        "{}",
        world.archetype_count()
    );
    for e in entities.iter().step_by(2_048 / 16) {
        world.insert(*e, Predicted).unwrap();
    }
    let set = RollbackSet::builder()
        .with::<Pos>()
        .with::<Vel>()
        .with::<Stun>()
        .scope::<Predicted>()
        .bind(&world)
        .unwrap();
    let mut snap = world.capture_columns(&set).unwrap();
    assert_eq!(snap.entities().len(), 16);
    let bytes = snap.memory_bytes();
    assert!(bytes < 4096, "a scoped capture of 16 holds {bytes} bytes");
    world.capture_columns_into(&set, &mut snap).unwrap();
    assert_eq!(snap.memory_bytes(), bytes);
    // The capture reads every archetype's rows right, and the restore puts them back.
    for e in snap.entities() {
        assert_eq!(snap.get::<Pos>(*e), world.get::<Pos>(*e));
        assert_eq!(snap.get::<Stun>(*e), world.get::<Stun>(*e));
    }
    for e in snap.entities().to_vec() {
        world.get_mut::<Pos>(e).unwrap().0 += 1;
    }
    world.restore_columns(&snap).unwrap();
    for e in snap.entities() {
        assert_eq!(snap.get::<Pos>(*e), world.get::<Pos>(*e));
    }
}

/// batch11-ruling-a A5.1: captured entities that are gone may have indices past the end of the
/// world; a restore counts them dead and touches nothing for them.
#[test]
fn a_restore_after_the_world_shrank_counts_the_vanished_entities_dead() {
    let (mut world, _) = world();
    populate(&mut world, 12);
    let snap = world.capture_columns(&set(&world)).unwrap();
    // A whole-world restore of a three-entity world into the same world.
    let (mut small, _) = self::world();
    populate(&mut small, 3);
    world.restore_ron(&small.snapshot_ron().unwrap()).unwrap();
    assert_eq!(world.alive_count(), 3);
    let before = rows(&world);
    let report = world.restore_columns(&snap).unwrap();
    assert_eq!(report.restored + report.dead, 12);
    assert!(report.dead >= 9, "{report:?}");
    assert_eq!(
        rows(&world),
        before,
        "the survivors had the captured values already"
    );
}

/// The same after `rebind` to a reserved, unflushed id, whose index is past the end.
#[test]
fn a_restore_after_a_rebind_to_a_reserved_id_counts_it_dead() {
    let (mut world, _) = world();
    let entities = populate(&mut world, 4);
    let mut snap = world.capture_columns(&set(&world)).unwrap();
    let reserved = world.reserve_entity();
    assert!(snap.rebind(entities[3], reserved));
    world.get_mut::<Pos>(entities[0]).unwrap().0 = 100;
    let report = world.restore_columns(&snap).unwrap();
    assert_eq!((report.restored, report.dead), (3, 1));
    assert_eq!(world.get::<Pos>(entities[0]), Some(&Pos(0)));
    assert_eq!(
        world.get::<Pos>(entities[3]),
        Some(&Pos(3)),
        "no longer captured, left alone"
    );
}
