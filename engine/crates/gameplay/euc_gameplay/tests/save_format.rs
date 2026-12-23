//! GAME-16: the `.msav` container's format 2 (the JSON payload as zstd frames over 64 KiB
//! chunks) and the migration corpus: a checked-in file for every schema and format this build
//! reads, each loaded and compared with what it should load to.
//!
//! `EUC_BLESS=1` writes a corpus file that is missing, from the hand-written payloads below, and
//! rewrites the expected loads. A file already in the corpus is never rewritten: each rise in
//! `SAVE_SCHEMA` or `SAVE_FORMAT` adds a file written by the build that made it.

use std::path::PathBuf;

use euc_ecs::EntityGuid;
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_physics::WorldTransform;

const HEADER_LEN: usize = 18;
const HASH_LEN: usize = 32;

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "corpus".into(),
        timestamp_unix_secs: 1_700_000_000,
        playtime_secs: 61.5,
        kind: SaveKind::Checkpoint,
    }
}

/// A save with a payload of `blob` bytes of blob data.
fn game_with_blob(blob: usize) -> SaveGame {
    SaveGame {
        header: header(),
        global: GlobalSave {
            pawns: vec![PawnSave {
                guid: EntityGuid(0x42),
                transform: WorldTransform::at(wp(1.0, 2.0, 3.0)),
                movement: None,
                respawn: Some(RespawnPoint {
                    position: wp(4.0, 5.0, 6.0),
                    yaw: 0.25,
                    checkpoint: Some(1),
                }),
                riding: None,
            }],
            minter: None,
            tombstones: vec![EntityGuid(9)],
        },
        subsystems: vec![SubsystemBlob {
            key: "blob".into(),
            version: 1,
            data: (0..blob).map(|i| (i * 31 % 253) as u8).collect(),
        }],
        cells: vec![CellDelta {
            cell: 0x10_0002,
            data: vec![7; 12],
        }],
    }
}

/// A format-1 file, built by hand: no shipping code writes one.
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

/// Re-hashes a file whose stored bytes were edited, keeping the stored length right.
fn reseal(bytes: &mut Vec<u8>) {
    bytes.truncate(bytes.len() - HASH_LEN);
    let len = (bytes.len() - HEADER_LEN) as u64;
    bytes[10..18].copy_from_slice(&len.to_le_bytes());
    let hash = blake3::hash(bytes);
    bytes.extend_from_slice(hash.as_bytes());
}

/// A format-2 file's stored bytes: decoded length, frame lengths, frames.
fn stored(bytes: &[u8]) -> (u64, Vec<u32>, usize) {
    let s = &bytes[HEADER_LEN..bytes.len() - HASH_LEN];
    let decoded = u64::from_le_bytes(s[..8].try_into().unwrap());
    let n = (decoded as usize).div_ceil(SAVE_CHUNK);
    let table = (0..n)
        .map(|i| u32::from_le_bytes(s[8 + 4 * i..12 + 4 * i].try_into().unwrap()))
        .collect();
    (decoded, table, HEADER_LEN + 8 + 4 * n)
}

fn corrupt(result: Result<SaveGame, SaveError>, want: &str) {
    match result {
        Err(SaveError::Corrupt(message)) => {
            assert!(
                message.contains(want),
                "{message:?} should contain {want:?}"
            )
        }
        other => panic!("expected Corrupt({want:?}), got {other:?}"),
    }
}

#[test]
fn format_2_writes_one_frame_per_chunk_and_reads_back() {
    let codec = SaveCodec::default();
    assert_eq!(SAVE_FORMAT, 2);
    for blob in [0, 1_000, 40_000, 100_000] {
        let game = game_with_blob(blob);
        let bytes = codec.encode(&game).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 2);
        let json = serde_json::to_vec(&game).unwrap();
        let (decoded, table, frames_at) = stored(&bytes);
        assert_eq!(decoded, json.len() as u64);
        assert_eq!(table.len(), json.len().div_ceil(SAVE_CHUNK));
        assert_eq!(
            frames_at + table.iter().map(|&l| l as usize).sum::<usize>() + HASH_LEN,
            bytes.len()
        );
        assert_eq!(codec.decode(&bytes).unwrap(), game);
        // The same game gives the same bytes.
        assert_eq!(codec.encode(&game).unwrap(), bytes);
    }
    // A big save is several frames and smaller than its JSON.
    let game = game_with_blob(100_000);
    let bytes = codec.encode(&game).unwrap();
    assert!(stored(&bytes).1.len() > 1);
    assert!(bytes.len() < serde_json::to_vec(&game).unwrap().len());
}

#[test]
fn format_1_still_loads() {
    let game = game_with_blob(70_000);
    let bytes = format1(SAVE_SCHEMA, &serde_json::to_vec(&game).unwrap());
    assert_eq!(SaveCodec::default().decode(&bytes).unwrap(), game);
}

#[test]
fn the_hash_is_checked_before_anything_is_decompressed() {
    let mut bytes = SaveCodec::default().encode(&game_with_blob(1_000)).unwrap();
    let (_, _, frames_at) = stored(&bytes);
    bytes[frames_at + 5] ^= 0x40;
    assert_eq!(
        SaveCodec::default().decode(&bytes),
        Err(SaveError::ChecksumMismatch)
    );
}

#[test]
fn a_damaged_frame_table_or_frame_is_refused_as_corrupt() {
    let codec = SaveCodec::default();
    let good = codec.encode(&game_with_blob(100_000)).unwrap();
    let (decoded, table, frames_at) = stored(&good);
    assert!(table.len() >= 2);

    // A decoded length past the cap, refused before anything is allocated.
    let mut over = good.clone();
    over[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&(MAX_SAVE_PAYLOAD + 1).to_le_bytes());
    reseal(&mut over);
    corrupt(codec.decode(&over), "over the");

    // A decoded length that needs more frames than the table holds bytes for.
    let mut long = good.clone();
    long[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&(200 * 1024 * 1024u64).to_le_bytes());
    reseal(&mut long);
    corrupt(codec.decode(&long), "cut short");

    // A decoded length one chunk shorter: the table then misreads the frames.
    let mut short = good.clone();
    short[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&(decoded - SAVE_CHUNK as u64).to_le_bytes());
    reseal(&mut short);
    corrupt(codec.decode(&short), "");

    // A table whose lengths do not add up to the frames.
    let mut sum = good.clone();
    let at = HEADER_LEN + 8;
    let first = u32::from_le_bytes(sum[at..at + 4].try_into().unwrap());
    sum[at..at + 4].copy_from_slice(&(first + 1).to_le_bytes());
    reseal(&mut sum);
    corrupt(codec.decode(&sum), "the table states");

    // Two frame lengths swapped: each frame decodes to the wrong place or size.
    let mut swapped = good.clone();
    let second = u32::from_le_bytes(swapped[at + 4..at + 8].try_into().unwrap());
    swapped[at..at + 4].copy_from_slice(&second.to_le_bytes());
    swapped[at + 4..at + 8].copy_from_slice(&first.to_le_bytes());
    reseal(&mut swapped);
    corrupt(codec.decode(&swapped), "frame 0");

    // The last frame cut short.
    let mut cut = good.clone();
    cut.truncate(cut.len() - HASH_LEN - 3);
    cut.extend_from_slice(&[0; HASH_LEN]);
    let last = HEADER_LEN + 8 + 4 * (table.len() - 1);
    let l = u32::from_le_bytes(cut[last..last + 4].try_into().unwrap());
    cut[last..last + 4].copy_from_slice(&(l - 3).to_le_bytes());
    reseal(&mut cut);
    corrupt(codec.decode(&cut), "frame");

    // A chunk that decodes to less than 64 KiB in front of another.
    let mut small = Vec::new();
    euc_compress::compress_zstd(&[b' '; 100], 3, None, &mut small).unwrap();
    let mut rest = Vec::new();
    euc_compress::compress_zstd(b"{}", 3, None, &mut rest).unwrap();
    let mut bytes = good[..HEADER_LEN].to_vec();
    bytes.extend_from_slice(&((SAVE_CHUNK + 2) as u64).to_le_bytes());
    bytes.extend_from_slice(&(small.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&(rest.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&small);
    bytes.extend_from_slice(&rest);
    bytes.extend_from_slice(&[0; HASH_LEN]);
    reseal(&mut bytes);
    corrupt(codec.decode(&bytes), "frame 0");
    let _ = frames_at;
}

// ---------- The migration corpus ----------

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/save_corpus")
}

/// The hand-written payload of a schema `schema` save: what each older build wrote.
fn corpus_payload(schema: u32) -> serde_json::Value {
    let header = serde_json::to_value(header()).unwrap();
    let transform = serde_json::to_value(WorldTransform::at(wp(1.0, 2.0, 3.0))).unwrap();
    let respawn = serde_json::json!({
        "position": serde_json::to_value(RespawnPoint {
            position: wp(4.0, 5.0, 6.0), yaw: 0.25, checkpoint: Some(1),
        }).unwrap()["position"],
        "yaw": 0.25, "checkpoint": 1,
    });
    let blob = serde_json::json!([{ "key": "narrative", "version": 3, "data": [1, 2, 3, 4] }]);
    match schema {
        // GAME-31's schema 1: pawns keyed by `save_id`; no minter or tombstones.
        1 => serde_json::json!({
            "header": header,
            "global": { "pawns": [
                { "save_id": 4, "transform": transform, "movement": null, "respawn": respawn },
                { "save_id": 9, "transform": transform, "movement": null, "respawn": null },
            ] },
            "subsystems": blob, "cells": [],
        }),
        // Schema 2: guids and the minter; no tombstones.
        2 => serde_json::json!({
            "header": header,
            "global": {
                "pawns": [
                    { "guid": 4, "transform": transform, "movement": null, "respawn": respawn },
                ],
                "minter": { "minter_id": 0, "next": 3 },
            },
            "subsystems": blob, "cells": [],
        }),
        // Schema 3: tombstones, all global.
        3 => serde_json::json!({
            "header": header,
            "global": {
                "pawns": [
                    { "guid": 4, "transform": transform, "movement": null, "respawn": null },
                ],
                "minter": { "minter_id": 0, "next": 3 },
                "tombstones": [17, 18],
            },
            "subsystems": blob, "cells": [],
        }),
        // Schema 4: cells hold their own changes.
        4 => serde_json::json!({
            "header": header,
            "global": {
                "pawns": [
                    { "guid": 4, "transform": transform, "movement": null, "respawn": respawn },
                ],
                "minter": { "minter_id": 0, "next": 3 },
                "tombstones": [18],
            },
            "subsystems": blob,
            "cells": [{ "cell": 1048578, "data": [5, 6, 7] }],
        }),
        other => panic!("no hand-written payload for schema {other}: add the file the build that raised SAVE_SCHEMA wrote"),
    }
}

fn corpus_file(schema: u32, format: u16) -> PathBuf {
    corpus_dir().join(format!("schema{schema}-format{format}.msav"))
}

/// The corpus files every build must read: every schema in format 1, and the current schema in
/// every format from 2 on.
fn required() -> Vec<(u32, u16)> {
    let mut files: Vec<(u32, u16)> = (1..=SAVE_SCHEMA).map(|s| (s, 1)).collect();
    files.extend((2..=SAVE_FORMAT).map(|f| (SAVE_SCHEMA, f)));
    files
}

fn bless() -> bool {
    std::env::var_os("EUC_BLESS").is_some()
}

#[test]
fn the_corpus_holds_a_file_for_every_schema_and_format() {
    for (schema, format) in required() {
        let path = corpus_file(schema, format);
        if !path.exists() && bless() {
            let payload = serde_json::to_vec(&corpus_payload(schema)).unwrap();
            let bytes = match format {
                1 => format1(schema, &payload),
                f if f == SAVE_FORMAT => SaveCodec::default()
                    .encode_payload(schema, &payload)
                    .unwrap(),
                f => panic!(
                    "format {f} is older than this build's: its file must already be in the corpus"
                ),
            };
            std::fs::create_dir_all(corpus_dir()).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        assert!(
            path.exists(),
            "{} is missing: a rise in SAVE_SCHEMA or SAVE_FORMAT adds a corpus file (EUC_BLESS=1)",
            path.display()
        );
    }
}

#[test]
fn every_corpus_file_loads_to_what_it_should() {
    let codec = SaveCodec::default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "msav"))
        .collect();
    files.sort();
    assert!(files.len() >= required().len());
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        let loaded = codec
            .decode(&bytes)
            .unwrap_or_else(|e| panic!("{} does not load: {e}", path.display()));
        let got = serde_json::to_string_pretty(&loaded).unwrap() + "\n";
        let expected = path.with_extension("expected.json");
        if bless() {
            std::fs::write(&expected, &got).unwrap();
        }
        let want = std::fs::read_to_string(&expected)
            .unwrap_or_else(|_| panic!("{} is missing (EUC_BLESS=1)", expected.display()));
        assert_eq!(got, want, "{} loads differently", path.display());
        // What it loads to saves and loads again unchanged.
        assert_eq!(
            codec.decode(&codec.encode(&loaded).unwrap()).unwrap(),
            loaded
        );
    }
}
