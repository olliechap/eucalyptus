//! GAME-43: saves remember destroyed authored entities.

use euc_ecs::{Entity, EntityGuid, World, WorldDesc};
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

/// Captures, encodes and decodes, as a save to disk and back would.
fn save(world: &World) -> SaveGame {
    let codec = SaveCodec::default();
    let game = capture_save(world, &[], header()).unwrap();
    codec.decode(&codec.encode(&game).unwrap()).unwrap()
}

/// The level's authored content: three persistent crates with authored guids 1, 2 and 3.
fn level() -> (World, [Entity; 3]) {
    let mut w = World::new(WorldDesc::default());
    let crates = [1u64, 2, 3].map(|g| {
        let e = w.spawn();
        w.assign_guid(e, EntityGuid(g)).unwrap();
        w.insert(e, WorldTransform::at(wp(g as f64, 0.0, 0.0)))
            .unwrap();
        w.insert(e, Persistent).unwrap();
        e
    });
    (w, crates)
}

fn live_guids(w: &World) -> Vec<u64> {
    let mut guids: Vec<u64> = (1..=3)
        .filter(|&g| w.guid_entity(EntityGuid(g)).is_some())
        .collect();
    guids.sort_unstable();
    guids
}

#[test]
fn destroyed_authored_entity_stays_gone_after_reload() {
    let (mut w, crates) = level();
    assert!(
        destroy(&mut w, crates[1]).unwrap(),
        "a tombstone is recorded"
    );
    let game = save(&w);
    assert_eq!(game.global.tombstones, vec![EntityGuid(2)]);

    // Reload into a fresh copy of the level: the crate destroyed before the save stays gone.
    let (mut fresh, _) = level();
    let restored = restore_save(&mut fresh, &game, &[]).unwrap();
    assert_eq!(restored.tombstoned, 1);
    assert_eq!(live_guids(&fresh), [1, 3]);
    assert!(fresh
        .resource::<Tombstones>()
        .unwrap()
        .contains(EntityGuid(2)));

    // A streamed cell that loads later is cleared by its loader before it activates.
    let late = fresh.spawn();
    fresh.assign_guid(late, EntityGuid(2)).unwrap();
    assert_eq!(apply_tombstones(&mut fresh), 1);
    assert!(!fresh.is_alive(late));

    // The tombstones carry into the next save.
    assert_eq!(save(&fresh).global.tombstones, vec![EntityGuid(2)]);
}

#[test]
fn tombstones_skip_runtime_guids() {
    let (mut w, _) = level();
    let spawned = w.spawn();
    w.insert(spawned, WorldTransform::at(wp(9.0, 0.0, 0.0)))
        .unwrap();
    let guid = persist(&mut w, spawned).unwrap();
    assert!(guid.is_runtime());
    assert!(
        !destroy(&mut w, spawned).unwrap(),
        "no tombstone for a runtime guid"
    );
    assert!(!w.is_alive(spawned), "but it is gone");
    let mut tombstones = Tombstones::default();
    assert!(!tombstones.insert(guid));
    assert!(tombstones.is_empty());
    assert!(save(&w).global.tombstones.is_empty());

    // Not persistent: despawned, not remembered.
    let (mut w, crates) = level();
    w.remove::<Persistent>(crates[0]).unwrap();
    assert!(!destroy(&mut w, crates[0]).unwrap());
    assert!(save(&w).global.tombstones.is_empty());

    // A file naming a runtime guid as a tombstone is refused as damaged.
    let codec = SaveCodec::default();
    let mut value = serde_json::to_value(capture_save(&level().0, &[], header()).unwrap()).unwrap();
    value["global"]["tombstones"] = serde_json::json!([guid.0]);
    let bytes = codec
        .encode_payload(SAVE_SCHEMA, &serde_json::to_vec(&value).unwrap())
        .unwrap();
    assert!(codec.decode(&bytes).is_err());
}

#[test]
fn old_saves_load_with_no_tombstones() {
    let (w, _) = level();
    let mut value = serde_json::to_value(capture_save(&w, &[], header()).unwrap()).unwrap();
    value["global"]
        .as_object_mut()
        .unwrap()
        .remove("tombstones");
    let v2 = SaveCodec::new(2, Vec::new())
        .encode_payload(2, &serde_json::to_vec(&value).unwrap())
        .unwrap();
    let game = SaveCodec::default().decode(&v2).unwrap();
    assert!(game.global.tombstones.is_empty());
    assert_eq!(game.global.pawns.len(), 3);
    let (mut fresh, _) = level();
    let restored = restore_save(&mut fresh, &game, &[]).unwrap();
    assert_eq!(restored.tombstoned, 0);
    assert_eq!(live_guids(&fresh), [1, 2, 3]);
}

#[test]
fn an_in_place_load_reports_entities_destroyed_after_the_save() {
    let (mut w, crates) = level();
    destroy(&mut w, crates[0]).unwrap();
    let game = save(&w);
    destroy(&mut w, crates[2]).unwrap();
    // Loading in place: crate 3 was destroyed after the save, so it comes back only as the save
    // holds it (guid, `Persistent` and saved state), not as the level authored it.
    let restored = restore_save(&mut w, &game, &[]).unwrap();
    assert_eq!(restored.dropped_tombstones, 1);
    assert_eq!(restored.spawned, 1);
    assert_eq!(live_guids(&w), [2, 3]);
    // The canonical load, a fresh level then the save, brings back the authored crate.
    let (mut fresh, _) = level();
    let restored = restore_save(&mut fresh, &game, &[]).unwrap();
    assert_eq!(restored.dropped_tombstones, 0);
    assert_eq!(live_guids(&fresh), [2, 3]);
}
