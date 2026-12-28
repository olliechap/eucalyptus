//! Save inputs the VER-07 fuzz target (`tests/fuzz.rs`, `gameplay_save`) found, kept as tests.

use euc_ecs::EntityGuid;
use euc_gameplay::harness::wp;
use euc_gameplay::{
    GlobalSave, PawnSave, RespawnPoint, SaveCodec, SaveError, SaveGame, SaveHeader, SaveKind,
};
use euc_physics::WorldTransform;

fn game() -> SaveGame {
    SaveGame {
        header: SaveHeader {
            game_version: "1.0".into(),
            timestamp_unix_secs: 1_700_000_000,
            playtime_secs: 12.5,
            kind: SaveKind::Manual,
        },
        global: GlobalSave {
            pawns: vec![PawnSave {
                riding: None,
                items: None,
                carried: None,
                guid: EntityGuid(3),
                transform: WorldTransform::at(wp(1.0, 2.0, 3.0)),
                movement: None,
                respawn: Some(RespawnPoint {
                    position: wp(-4.0, 0.5, 9.25),
                    yaw: 1.5,
                    checkpoint: Some(2),
                }),
            }],
            minter: None,
            tombstones: Vec::new(),
        },
        subsystems: Vec::new(),
        cells: Vec::new(),
    }
}

/// A respawn yaw of 1e39 read into an `f32` as infinity, which JSON writes as `null`, so the
/// save loaded and the next save written from it never loaded (seed 20786, case 130047).
#[test]
fn a_number_past_f32_range_is_refused_rather_than_saved_as_null() {
    let codec = SaveCodec::default();
    let mut payload = serde_json::to_value(game()).unwrap();
    payload["global"]["pawns"][0]["respawn"]["yaw"] = serde_json::json!(1e39);
    let bytes = codec
        .encode_payload(codec.schema(), &serde_json::to_vec(&payload).unwrap())
        .unwrap();
    match codec.decode(&bytes) {
        Err(SaveError::Corrupt(message)) => assert!(message.contains("write back"), "{message}"),
        other => panic!("{other:?}"),
    }
    // The same save with a yaw in range loads and writes back.
    let good = codec.encode(&game()).unwrap();
    let loaded = codec.decode(&good).unwrap();
    assert_eq!(codec.encode(&loaded).unwrap(), good);
}

/// A pawn position of 4.4e147 (a schema-1 file) moved one unit in the last place on each load
/// and save, so a loaded save did not write back the same (seed 20786, case 214437). Saves now
/// parse floats exactly.
#[test]
fn a_float_outside_the_fast_path_writes_back_the_same() {
    let codec = SaveCodec::default();
    let mut payload = serde_json::to_value(game()).unwrap();
    let position = serde_json::from_str::<serde_json::Value>(
        "[4444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444441.0,0.0,0.0]",
    )
    .unwrap();
    payload["global"]["pawns"][0]["transform"]["position"] = position;
    let bytes = codec
        .encode_payload(codec.schema(), &serde_json::to_vec(&payload).unwrap())
        .unwrap();
    let first = codec.encode(&codec.decode(&bytes).unwrap()).unwrap();
    let second = codec.encode(&codec.decode(&first).unwrap()).unwrap();
    assert_eq!(first, second);
}
