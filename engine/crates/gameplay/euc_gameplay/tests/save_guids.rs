//! GAME-31: saves key persistent entities by `EntityGuid`.

use euc_ecs::{Entity, EntityGuid, GuidMinter, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_physics::WorldTransform;

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "test".into(),
        timestamp_unix_secs: 0,
        playtime_secs: 0.0,
        kind: SaveKind::Manual,
    }
}

fn place(world: &mut World, x: f64) -> Entity {
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(wp(x, 0.0, 0.0)))
        .unwrap();
    e
}

fn x_of(world: &World, e: Entity) -> f64 {
    world.get::<WorldTransform>(e).unwrap().position.0.x
}

/// Captures, encodes and decodes, as a save to disk and back would.
fn save(world: &World) -> SaveGame {
    let codec = SaveCodec::default();
    let game = capture_save(world, &[], header()).unwrap();
    codec.decode(&codec.encode(&game).unwrap()).unwrap()
}

/// A schema 1 file with these `save_id`s.
fn v1_file(ids: &[serde_json::Value]) -> Vec<u8> {
    let pawns: Vec<serde_json::Value> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            serde_json::json!({
                "save_id": id,
                "transform": serde_json::to_value(WorldTransform::at(wp(i as f64, 0.0, 0.0))).unwrap(),
                "movement": null,
                "respawn": null,
            })
        })
        .collect();
    let payload = serde_json::json!({
        "header": serde_json::to_value(header()).unwrap(),
        "global": { "pawns": pawns },
        "subsystems": [],
        "cells": [],
    });
    SaveCodec::new(1, Vec::new())
        .encode_payload(1, &serde_json::to_vec(&payload).unwrap())
        .unwrap()
}

#[test]
fn old_save_ids_migrate_to_guids() {
    let codec = SaveCodec::default();
    let game = codec.decode(&v1_file(&[3.into(), 41.into()])).unwrap();
    let guids: Vec<EntityGuid> = game.global.pawns.iter().map(|p| p.guid).collect();
    assert_eq!(guids, [EntityGuid(3), EntityGuid(41)]);
    assert_eq!(game.global.minter, None);

    // The migrated save finds the authored entity that carries guid 41.
    let mut world = World::new(WorldDesc::default());
    let authored = place(&mut world, 50.0);
    world.assign_guid(authored, EntityGuid(41)).unwrap();
    let restored = restore_save(&mut world, &game, &[]).unwrap();
    assert_eq!(
        restored,
        Restored {
            patched: 1,
            spawned: 1,
            despawned: 0,
            tombstoned: 0,
            dropped_tombstones: 0,
            items_left: 0,
        }
    );
    assert_eq!(x_of(&world, authored), 1.0);

    // 0, bit 63 and a missing or non-integer id are damaged.
    for bad in [
        0.into(),
        (EntityGuid::RUNTIME_BIT | 5).into(),
        serde_json::Value::from("7"),
        serde_json::Value::from(-2),
    ] {
        let file = v1_file(&[3.into(), bad.clone()]);
        assert!(
            matches!(
                codec.decode(&file),
                Err(SaveError::Migration { from: 1, .. })
            ),
            "{bad} was accepted"
        );
    }
}

#[test]
fn load_patches_live_entity_by_guid() {
    let mut world = World::new(WorldDesc::default());
    let saved = place(&mut world, 1.0);
    world.assign_guid(saved, EntityGuid(5)).unwrap();
    world.insert(saved, Persistent).unwrap();
    let other = place(&mut world, 9.0);
    world.assign_guid(other, EntityGuid(6)).unwrap();
    let game = save(&world);
    assert_eq!(game.global.pawns.len(), 1, "only Persistent entities save");

    world
        .insert(saved, WorldTransform::at(wp(30.0, 0.0, 0.0)))
        .unwrap();
    world
        .insert(other, WorldTransform::at(wp(40.0, 0.0, 0.0)))
        .unwrap();
    let count = world.alive_count();
    let restored = restore_save(&mut world, &game, &[]).unwrap();
    assert_eq!(
        restored,
        Restored {
            patched: 1,
            spawned: 0,
            despawned: 0,
            tombstoned: 0,
            dropped_tombstones: 0,
            items_left: 0,
        }
    );
    assert_eq!(world.alive_count(), count, "no entity spawned");
    assert_eq!(world.guid_entity(EntityGuid(5)), Some(saved));
    assert_eq!(x_of(&world, saved), 1.0);
    assert_eq!(x_of(&world, other), 40.0, "an unsaved entity is left alone");
}

#[test]
fn spawned_persistent_entity_round_trips_with_minted_guid() {
    let mut world = World::new(WorldDesc::default());
    let spawned = place(&mut world, 2.0);
    let guid = persist(&mut world, spawned).unwrap();
    assert!(guid.is_runtime());
    assert_eq!(
        world.resource::<GuidMinter>().unwrap().minter_id(),
        SAVE_MINTER_ID
    );
    assert_eq!(
        persist(&mut world, spawned).unwrap(),
        guid,
        "persist is idempotent"
    );
    let game = save(&world);
    assert_eq!(game.global.pawns[0].guid, guid);
    assert_eq!(
        game.global.minter,
        Some(world.resource::<GuidMinter>().unwrap().state())
    );

    // A fresh world, as after a restart: the entity comes back with its minted guid.
    let mut fresh = World::new(WorldDesc::default());
    let restored = restore_save(&mut fresh, &game, &[]).unwrap();
    assert_eq!(
        restored,
        Restored {
            patched: 0,
            spawned: 1,
            despawned: 0,
            tombstoned: 0,
            dropped_tombstones: 0,
            items_left: 0,
        }
    );
    let back = fresh
        .guid_entity(guid)
        .expect("spawned with its saved guid");
    assert!(fresh.get::<Persistent>(back).is_some());
    assert_eq!(x_of(&fresh, back), 2.0);
    assert_eq!(save(&fresh).global, game.global);

    // A persistent entity with no guid is refused at capture, and the saves system mints one.
    let bare = place(&mut fresh, 3.0);
    fresh.insert(bare, Persistent).unwrap();
    assert_eq!(
        capture_save(&fresh, &[], header()).map(|_| ()),
        Err(SaveError::NoGuid(bare))
    );
    persist_unidentified(&mut fresh).unwrap();
    assert!(fresh.get::<EntityGuid>(bare).unwrap().is_runtime());
}

#[test]
fn minter_resumes_after_load_without_reuse() {
    let mut world = World::new(WorldDesc::default());
    let a = place(&mut world, 0.0);
    let b = place(&mut world, 1.0);
    let saved = [
        persist(&mut world, a).unwrap(),
        persist(&mut world, b).unwrap(),
    ];
    let game = save(&world);

    // A fresh world resumes from the saved state.
    let mut fresh = World::new(WorldDesc::default());
    restore_save(&mut fresh, &game, &[]).unwrap();
    let c = place(&mut fresh, 2.0);
    let next = persist(&mut fresh, c).unwrap();
    assert!(!saved.contains(&next));
    assert_eq!(next.0, saved[1].0 + 1);

    // A live world that minted past the save keeps going from where it is, so loading the older
    // save never hands out a guid a live entity still holds.
    let later = place(&mut world, 3.0);
    let later_guid = persist(&mut world, later).unwrap();
    restore_save(&mut world, &game, &[]).unwrap();
    let d = place(&mut world, 4.0);
    let after = persist(&mut world, d).unwrap();
    assert!(after != later_guid && !saved.contains(&after));
    assert_eq!(after.0, later_guid.0 + 1);

    // A damaged minter state is refused.
    let mut damaged = game.clone();
    damaged.global.minter = Some(euc_ecs::GuidMinterState {
        minter_id: GuidMinter::MAX_MINTER_ID + 1,
        next: 0,
    });
    assert!(matches!(
        restore_save(&mut World::new(WorldDesc::default()), &damaged, &[]),
        Err(SaveError::Corrupt(_))
    ));
}

#[test]
fn quickload_removes_entities_spawned_after_the_save() {
    let mut world = World::new(WorldDesc::default());
    let kept = place(&mut world, 0.0);
    let kept_guid = persist(&mut world, kept).unwrap();
    let authored = place(&mut world, 1.0);
    world.assign_guid(authored, EntityGuid(9)).unwrap();
    world.insert(authored, Persistent).unwrap();
    let game = save(&world);

    // After the save: a minted entity and an authored one appear.
    let late = place(&mut world, 2.0);
    let late_guid = persist(&mut world, late).unwrap();
    let late_authored = place(&mut world, 3.0);
    world.assign_guid(late_authored, EntityGuid(10)).unwrap();
    world.insert(late_authored, Persistent).unwrap();
    // Another minter's entity (a networked service's) is not the save's to remove.
    let foreign = place(&mut world, 4.0);
    let foreign_guid = GuidMinter::new(SAVE_MINTER_ID + 1).unwrap().mint().unwrap();
    world.assign_guid(foreign, foreign_guid).unwrap();
    world.insert(foreign, Persistent).unwrap();

    let restored = restore_save(&mut world, &game, &[]).unwrap();
    assert_eq!(
        restored,
        Restored {
            patched: 2,
            spawned: 0,
            despawned: 1,
            tombstoned: 0,
            dropped_tombstones: 0,
            items_left: 0,
        }
    );
    assert!(!world.is_alive(late));
    assert_eq!(world.guid_entity(late_guid), None);
    assert_eq!(world.guid_entity(kept_guid), Some(kept));
    assert!(world.is_alive(authored));
    assert!(
        world.is_alive(late_authored),
        "authored content is left alone"
    );
    assert!(
        world.is_alive(foreign),
        "another minter's guids are left alone"
    );
}
