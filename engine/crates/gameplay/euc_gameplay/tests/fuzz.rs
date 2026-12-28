//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_ecs::{EntityGuid, GuidMinterState};
use euc_gameplay::harness::wp;
use euc_gameplay::{
    CellDelta, GlobalSave, ItemCount, ItemsSave, PawnSave, RespawnPoint, SaveCodec, SaveGame,
    SaveHeader, SaveKind, SlotSave, SubsystemBlob,
};
use euc_memory::CountingAllocator;
use euc_physics::WorldTransform;
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// The `.msav` frame: magic, format `u16`, schema `u32`, stored length `u64`, the stored bytes,
/// then a blake3 of everything before it. Format 3's stored bytes are the game's schema `u32`, the
/// decoded length, the frame table and the zstd frames (GAME-61); format 2's leave out the game's
/// schema, and format 1's are the JSON (GAME-16).
const HEADER_LEN: usize = 18;
const HASH_LEN: usize = 32;

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "1.0".into(),
        timestamp_unix_secs: 1_700_000_000,
        playtime_secs: 12.5,
        kind: SaveKind::Manual,
    }
}

fn empty_game() -> SaveGame {
    SaveGame {
        header: header(),
        global: GlobalSave {
            pawns: Vec::new(),
            minter: None,
            tombstones: Vec::new(),
        },
        subsystems: Vec::new(),
        cells: Vec::new(),
    }
}

fn rich_game() -> SaveGame {
    SaveGame {
        header: SaveHeader {
            kind: SaveKind::Checkpoint,
            ..header()
        },
        global: GlobalSave {
            pawns: vec![
                PawnSave {
                    riding: None,
                    items: Some(ItemsSave {
                        layout: "pack".into(),
                        slots: vec![SlotSave {
                            slot: 2,
                            item: "bolt".into(),
                            count: 20,
                        }],
                        unplaced: vec![ItemCount {
                            item: "old_coin".into(),
                            count: 7,
                        }],
                    }),
                    carried: Some([("scrap".to_string(), 40)].into()),
                    guid: EntityGuid(3),
                    transform: WorldTransform::at(wp(1.0, 2.0, 3.0)),
                    movement: None,
                    respawn: Some(RespawnPoint {
                        position: wp(-4.0, 0.5, 9.25),
                        yaw: 1.5,
                        checkpoint: Some(2),
                    }),
                },
                PawnSave {
                    riding: None,
                    items: None,
                    carried: None,
                    guid: EntityGuid(0x55),
                    transform: WorldTransform::at(wp(1e6, -2.0, 0.125)),
                    movement: None,
                    respawn: None,
                },
            ],
            minter: Some(GuidMinterState {
                minter_id: 7,
                next: 12,
            }),
            tombstones: vec![EntityGuid(9), EntityGuid(10)],
        },
        subsystems: vec![SubsystemBlob {
            key: "narrative".into(),
            version: 2,
            data: vec![1, 2, 3],
        }],
        cells: vec![CellDelta {
            cell: 0x1234,
            data: vec![0, 1, 2, 3, 4],
        }],
    }
}

/// A schema `schema` file holding `payload`.
fn old_file(schema: u32, payload: serde_json::Value) -> Vec<u8> {
    SaveCodec::new(schema, Vec::new())
        .encode_payload(schema, &serde_json::to_vec(&payload).unwrap())
        .unwrap()
}

/// A format-1 file (the JSON stored as it is), built by hand: no shipping code writes one.
fn format1(schema: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"MSAV");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&schema.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(payload);
    let hash = blake3::hash(&out);
    out.extend_from_slice(hash.as_bytes());
    out
}

/// Files of this schema and of the older schemas the engine migrates (1: `save_id`s, 2: no
/// tombstones), so mutations reach the migrations.
fn saves() -> Vec<Vec<u8>> {
    let codec = SaveCodec::default();
    let transform = serde_json::to_value(WorldTransform::at(wp(1.0, 0.0, 0.0))).unwrap();
    let pawn = serde_json::json!({
        "save_id": 4, "transform": transform, "movement": null, "respawn": null,
    });
    let header = serde_json::to_value(header()).unwrap();
    let schema1 = serde_json::json!({
        "header": header, "global": { "pawns": [pawn] }, "subsystems": [], "cells": [],
    });
    let mut files = vec![
        codec.encode(&empty_game()).unwrap(),
        codec.encode(&rich_game()).unwrap(),
        old_file(1, schema1.clone()),
        old_file(
            2,
            serde_json::json!({
                "header": header, "global": { "pawns": [] }, "subsystems": [], "cells": [],
            }),
        ),
    ];
    // Format 1, so mutations of the JSON itself reach the parser and the migrations; a format-2
    // file; and a format-3 file of more than one frame, so mutations reach the frame table.
    files.push(include_bytes!("save_corpus/schema4-format2.msav").to_vec());
    files.push(format1(1, &serde_json::to_vec(&schema1).unwrap()));
    files.push(format1(
        codec.schema(),
        &serde_json::to_vec(&rich_game()).unwrap(),
    ));
    let mut big = rich_game();
    big.subsystems[0].data = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
    files.push(codec.encode(&big).unwrap());
    files
}

/// Re-frames a mutated file: the payload length and the trailing hash.
fn reseal(bytes: &mut [u8]) {
    if bytes.len() < HEADER_LEN + HASH_LEN {
        return;
    }
    let end = bytes.len() - HASH_LEN;
    let len = (end - HEADER_LEN) as u64;
    bytes[10..18].copy_from_slice(&len.to_le_bytes());
    let hash = blake3::hash(&bytes[..end]);
    bytes[end..].copy_from_slice(hash.as_bytes());
}

#[test]
fn fuzz_decoders() {
    let seeds = saves();
    let codec = SaveCodec::default();
    for seed in &seeds {
        assert!(codec.decode(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("gameplay_save", seeds, move |bytes| {
                round_trip(
                    bytes,
                    |b| codec.decode(b),
                    |game| codec.encode(game).unwrap(),
                );
            })
            .fixup(|b| reseal(b))
            // A save allocates its stated decoded size once every frame has stated
            // its chunk's size. Each 64 KiB chunk costs a 4-byte table entry and at least a
            // ~9-byte zstd frame, so a valid file decodes to under 5,100 times its length
            // (GAME-16). The bound is on the largest single allocation: a format-3 section is
            // copied out of the payload, so it is no larger, and the JSON parses within that.
            .alloc_bound(AllocBound {
                floor: 1 << 20,
                per_byte: 8192,
            }),
        )
        .run_or_panic();
}
