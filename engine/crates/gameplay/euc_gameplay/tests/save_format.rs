//! The `.msav` container: format 3 (GAME-61: a JSON head and raw sections, as zstd frames over
//! 64 KiB chunks), what it does with older formats, the engine's and a game's schema numbers, and
//! the migration corpus (GAME-16): a checked-in file for every schema and format this build
//! reads, each loaded and compared with what it should load to.
//!
//! `EUC_BLESS=1` writes a corpus file that is missing, from the hand-written payloads below, and
//! rewrites the expected loads. A file already in the corpus is never rewritten: each rise in
//! `SAVE_SCHEMA` or `SAVE_FORMAT` adds a file written by the build that made it.

use std::cell::RefCell;
use std::path::PathBuf;

use euc_ecs::EntityGuid;
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_physics::WorldTransform;

const HEADER_LEN: usize = 18;
const HASH_LEN: usize = 32;
/// Where a format-3 file's decoded length is: after the header and the game's schema.
const DECODED_AT: usize = HEADER_LEN + 4;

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
                items: None,
                carried: None,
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

/// A save of several frames, whose sections do not compress to nothing.
fn noisy_game() -> SaveGame {
    let mut game = game_with_blob(100_000);
    let mut x = 1u32;
    for b in &mut game.subsystems[0].data {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = (x >> 24) as u8;
    }
    game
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

/// A format-3 file's decoded length, frame lengths, and where its frames start.
fn stored(bytes: &[u8]) -> (u64, Vec<u32>, usize) {
    let s = &bytes[DECODED_AT..bytes.len() - HASH_LEN];
    let decoded = u64::from_le_bytes(s[..8].try_into().unwrap());
    let n = (decoded as usize).div_ceil(SAVE_CHUNK);
    let table = (0..n)
        .map(|i| u32::from_le_bytes(s[8 + 4 * i..12 + 4 * i].try_into().unwrap()))
        .collect();
    (decoded, table, DECODED_AT + 8 + 4 * n)
}

/// The payload in a file's frames.
fn payload(bytes: &[u8]) -> Vec<u8> {
    let (decoded, table, mut at) = stored(bytes);
    let mut out = vec![0; decoded as usize];
    let mut decoder = euc_compress::BlockDecoder::new().unwrap();
    for (len, chunk) in table.iter().zip(out.chunks_mut(SAVE_CHUNK)) {
        let end = at + *len as usize;
        decoder
            .decompress_zstd(&bytes[at..end], chunk, None)
            .unwrap();
        at = end;
    }
    out
}

/// A file holding `payload` as it is, whatever it says.
fn framed(schema: u32, game_schema: u32, payload: &[u8]) -> Vec<u8> {
    let mut frames = Vec::new();
    let mut table = Vec::new();
    for chunk in payload.chunks(SAVE_CHUNK) {
        let start = frames.len();
        euc_compress::compress_zstd(chunk, 3, None, &mut frames).unwrap();
        table.extend_from_slice(&((frames.len() - start) as u32).to_le_bytes());
    }
    let mut out = b"MSAV".to_vec();
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&schema.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&game_schema.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&table);
    out.extend_from_slice(&frames);
    out.extend_from_slice(&[0; HASH_LEN]);
    reseal(&mut out);
    out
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
fn format_3_stores_sections_as_raw_bytes() {
    let codec = SaveCodec::default();
    assert_eq!(SAVE_FORMAT, 3);
    for blob in [0, 1_000, 40_000, 100_000] {
        let mut game = game_with_blob(blob);
        game.cells.push(CellDelta {
            cell: 0x10_0003,
            data: (0..300).map(|i| (i % 256) as u8).collect(),
        });
        let bytes = codec.encode(&game).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 3);
        let payload = payload(&bytes);
        let (decoded, table, frames_at) = stored(&bytes);
        assert_eq!(table.len(), payload.len().div_ceil(SAVE_CHUNK));
        assert_eq!(
            frames_at + table.iter().map(|&l| l as usize).sum::<usize>() + HASH_LEN,
            bytes.len()
        );

        let head_len = u64::from_le_bytes(payload[..8].try_into().unwrap()) as usize;
        assert_eq!(decoded as usize, 8 + head_len + blob + 12 + 300);
        let head: serde_json::Value = serde_json::from_slice(&payload[8..8 + head_len]).unwrap();
        assert_eq!(head["subsystems"][0]["bytes"], blob);
        assert_eq!(head["cells"][0]["bytes"], 12);
        assert_eq!(head["cells"][1]["bytes"], 300);
        let mut at = 8 + head_len;
        for want in [
            &game.subsystems[0].data,
            &game.cells[0].data,
            &game.cells[1].data,
        ] {
            assert_eq!(&payload[at..at + want.len()], &want[..]);
            at += want.len();
        }

        assert_eq!(codec.decode(&bytes).unwrap(), game);
        // The same game gives the same bytes.
        assert_eq!(codec.encode(&game).unwrap(), bytes);
    }
    // A big save is several frames.
    let bytes = codec.encode(&game_with_blob(100_000)).unwrap();
    assert!(stored(&bytes).1.len() > 1);
}

thread_local! {
    /// What [`record`] was given, and which steps ran.
    static SEEN: RefCell<Vec<serde_json::Value>> = const { RefCell::new(Vec::new()) };
    static STEPS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

const RECORD: Migration = Migration {
    from: 0,
    apply: |value| {
        SEEN.with_borrow_mut(|s| s.push(value.clone()));
        Ok(())
    },
};

#[test]
fn the_section_view_is_the_same_from_every_format() {
    let codec = SaveCodec::default().with_game(1, vec![RECORD]);
    for format in 1..=3 {
        let bytes = std::fs::read(corpus_file(4, format)).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), format);
        codec.decode(&bytes).unwrap();
    }
    let seen = SEEN.take();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    assert_eq!(
        seen[0]["subsystems"],
        serde_json::json!([{ "key": "narrative", "version": 3, "section": 0 }])
    );
    assert_eq!(
        seen[0]["cells"],
        serde_json::json!([{ "cell": 1_048_578, "section": 1 }])
    );
}

/// A step over the `subsystems` list, from game schema 0.
fn over_subsystems(
    file: &[u8],
    apply: fn(&mut serde_json::Value) -> Result<(), String>,
) -> Result<SaveGame, SaveError> {
    SaveCodec::default()
        .with_game(1, vec![Migration { from: 0, apply }])
        .decode(file)
}

fn subsystems(value: &mut serde_json::Value) -> &mut Vec<serde_json::Value> {
    value["subsystems"].as_array_mut().unwrap()
}

#[test]
fn a_migration_may_drop_or_reorder_sections() {
    let mut game = game_with_blob(0);
    game.subsystems = ["a", "b", "c"]
        .iter()
        .enumerate()
        .map(|(i, key)| SubsystemBlob {
            key: key.to_string(),
            version: 1,
            data: vec![i as u8 + 1; i + 2],
        })
        .collect();
    let json = serde_json::to_vec(&game).unwrap();
    for file in [
        format1(SAVE_SCHEMA, &json),
        SaveCodec::default().encode(&game).unwrap(),
    ] {
        let loaded = over_subsystems(&file, |v| {
            subsystems(v).reverse();
            subsystems(v).remove(1);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            loaded.subsystems,
            [game.subsystems[2].clone(), game.subsystems[0].clone()]
        );
        assert_eq!(loaded.cells, game.cells);

        // Two entries with one section, and one past the end.
        let twice = over_subsystems(&file, |v| {
            subsystems(v)[1]["section"] = 0.into();
            Ok(())
        });
        corrupt(twice, "section 0");
        let past = over_subsystems(&file, |v| {
            subsystems(v)[1]["section"] = 4.into();
            Ok(())
        });
        corrupt(past, "section 4");
    }
}

const ENGINE_STEP: Migration = Migration {
    from: SAVE_SCHEMA,
    apply: |_| {
        STEPS.with_borrow_mut(|s| s.push("engine"));
        Ok(())
    },
};

const GAME_STEP: Migration = Migration {
    from: 1,
    apply: |_| {
        STEPS.with_borrow_mut(|s| s.push("game"));
        Ok(())
    },
};

#[test]
fn a_games_schema_is_its_own() {
    let game = game_with_blob(10);
    // A game at its schema 1 saves; then the engine's schema rises, and the game's too.
    let file = SaveCodec::default()
        .with_game(1, Vec::new())
        .encode(&game)
        .unwrap();
    let mut engine_steps = engine_migrations();
    engine_steps.push(ENGINE_STEP);
    let next = SaveCodec::new(SAVE_SCHEMA + 1, engine_steps).with_game(2, vec![GAME_STEP]);
    assert_eq!(next.decode(&file).unwrap(), game);
    assert_eq!(STEPS.take(), ["engine", "game"]);

    // Control: a game that counts on from the engine's number, as games had to before. Its files
    // look like the next engine schema's, whose step never runs on them.
    let shared = SaveCodec::new(SAVE_SCHEMA + 1, Vec::new())
        .encode(&game)
        .unwrap();
    let mut steps = engine_migrations();
    steps.push(ENGINE_STEP);
    steps.push(Migration {
        from: SAVE_SCHEMA + 1,
        apply: GAME_STEP.apply,
    });
    let next = SaveCodec::new(SAVE_SCHEMA + 2, steps);
    assert_eq!(next.decode(&shared).unwrap(), game);
    assert_eq!(STEPS.take(), ["game"]);
}

#[test]
fn a_newer_game_schema_is_refused() {
    let newer = SaveCodec::default().with_game(3, Vec::new());
    let mut file = newer.encode(&game_with_blob(10)).unwrap();
    // Its frames are damaged too: the schema is checked before they are read.
    let (_, _, frames_at) = stored(&file);
    file[frames_at] ^= 0xff;
    reseal(&mut file);
    let older = SaveCodec::default().with_game(2, Vec::new());
    assert_eq!(
        older.decode(&file),
        Err(SaveError::NewerGameSchema {
            found: 3,
            supported: 2
        })
    );
    corrupt(newer.decode(&file), "frame 0");

    // A step that is missing, or that fails, says that it is the game's.
    let file = older.encode(&game_with_blob(10)).unwrap();
    assert_eq!(newer.decode(&file), Err(SaveError::MissingGameMigration(2)));
    let fails = Migration {
        from: 2,
        apply: |_| Err("no".into()),
    };
    assert_eq!(
        SaveCodec::default().with_game(3, vec![fails]).decode(&file),
        Err(SaveError::GameMigration {
            from: 2,
            message: "no".into()
        })
    );
}

#[test]
fn a_damaged_head_is_refused() {
    let codec = SaveCodec::default();
    let good = payload(&codec.encode(&game_with_blob(100)).unwrap());
    let head_len = u64::from_le_bytes(good[..8].try_into().unwrap()) as usize;
    let load = |payload: &[u8]| codec.decode(&framed(SAVE_SCHEMA, 0, payload));
    assert!(load(&good).is_ok());

    corrupt(load(&good[..5]), "no head length");
    for len in [(good.len() - 7) as u64, u64::MAX] {
        let mut past = good.clone();
        past[..8].copy_from_slice(&len.to_le_bytes());
        corrupt(load(&past), "the head states");
    }
    // Section lengths one too many, one too few, and past a `u64` when added.
    let mut over = good.clone();
    over.push(0);
    corrupt(load(&over), "the sections state");
    corrupt(load(&good[..good.len() - 1]), "the sections state");
    let relength = |blob: serde_json::Value, cell: serde_json::Value| {
        let mut head: serde_json::Value = serde_json::from_slice(&good[8..8 + head_len]).unwrap();
        head["subsystems"][0]["bytes"] = blob;
        head["cells"][0]["bytes"] = cell;
        let head = serde_json::to_vec(&head).unwrap();
        let mut out = (head.len() as u64).to_le_bytes().to_vec();
        out.extend_from_slice(&head);
        out.extend_from_slice(&good[8 + head_len..]);
        out
    };
    assert!(load(&relength(100.into(), 12.into())).is_ok());
    corrupt(load(&relength(u64::MAX.into(), 113.into())), "overflow");
    corrupt(load(&relength((-1).into(), 113.into())), "no length");
    corrupt(load(&relength(100.into(), "12".into())), "no length");
}

#[test]
fn a_data_list_that_is_not_bytes_is_refused() {
    let game = serde_json::to_value(game_with_blob(3)).unwrap();
    for bad in [
        serde_json::json!([1, 256]),
        serde_json::json!([1, -1]),
        serde_json::json!([1.5]),
        serde_json::json!("abc"),
        serde_json::Value::Null,
    ] {
        let mut old = game.clone();
        old["cells"][0]["data"] = bad;
        let old = serde_json::to_vec(&old).unwrap();
        let codec = SaveCodec::default();
        corrupt(codec.decode(&format1(SAVE_SCHEMA, &old)), "list of bytes");
        assert!(codec.encode_payload(SAVE_SCHEMA, &old).is_err());
    }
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
    let good = codec.encode(&noisy_game()).unwrap();
    let (decoded, table, _) = stored(&good);
    assert!(table.len() >= 2);

    // A decoded length past the cap, refused before anything is allocated.
    let mut over = good.clone();
    over[DECODED_AT..DECODED_AT + 8].copy_from_slice(&(MAX_SAVE_PAYLOAD + 1).to_le_bytes());
    reseal(&mut over);
    corrupt(codec.decode(&over), "over the");

    // A decoded length that needs more frames than the table holds bytes for.
    let mut long = codec.encode(&game_with_blob(100_000)).unwrap();
    long[DECODED_AT..DECODED_AT + 8].copy_from_slice(&(200 * 1024 * 1024u64).to_le_bytes());
    reseal(&mut long);
    corrupt(codec.decode(&long), "cut short");

    // A decoded length one chunk shorter: the table then misreads the frames.
    let mut short = good.clone();
    short[DECODED_AT..DECODED_AT + 8].copy_from_slice(&(decoded - SAVE_CHUNK as u64).to_le_bytes());
    reseal(&mut short);
    corrupt(codec.decode(&short), "");

    // A table whose lengths do not add up to the frames.
    let mut sum = good.clone();
    let at = DECODED_AT + 8;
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
    let last = DECODED_AT + 8 + 4 * (table.len() - 1);
    let l = u32::from_le_bytes(cut[last..last + 4].try_into().unwrap());
    cut[last..last + 4].copy_from_slice(&(l - 3).to_le_bytes());
    reseal(&mut cut);
    corrupt(codec.decode(&cut), "frame");

    // A chunk that decodes to less than 64 KiB in front of another.
    let mut small = Vec::new();
    euc_compress::compress_zstd(&[b' '; 100], 3, None, &mut small).unwrap();
    let mut rest = Vec::new();
    euc_compress::compress_zstd(b"{}", 3, None, &mut rest).unwrap();
    let mut bytes = good[..DECODED_AT].to_vec();
    bytes.extend_from_slice(&((SAVE_CHUNK + 2) as u64).to_le_bytes());
    bytes.extend_from_slice(&(small.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&(rest.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&small);
    bytes.extend_from_slice(&rest);
    bytes.extend_from_slice(&[0; HASH_LEN]);
    reseal(&mut bytes);
    corrupt(codec.decode(&bytes), "frame 0");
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
        // Schema 5: a pawn holds items.
        5 => serde_json::json!({
            "header": header,
            "global": {
                "pawns": [
                    {
                        "guid": 4, "transform": transform, "movement": null, "respawn": respawn,
                        "items": {
                            "layout": "pack",
                            "slots": [
                                { "slot": 0, "item": "bolt", "count": 20 },
                                { "slot": 3, "item": "lamp", "count": 1 },
                            ],
                            "unplaced": [{ "item": "old_coin", "count": 7 }],
                        },
                        "carried": { "key.red": 1, "scrap": 40 },
                    },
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

/// The corpus files every build must read: each pair of schema and format that a build wrote.
const CORPUS: [(u32, u16); 7] = [(1, 1), (2, 1), (3, 1), (4, 1), (4, 2), (4, 3), (5, 3)];

fn bless() -> bool {
    std::env::var_os("EUC_BLESS").is_some()
}

#[test]
fn the_corpus_holds_a_file_for_every_schema_and_format() {
    assert_eq!(
        CORPUS.last(),
        Some(&(SAVE_SCHEMA, SAVE_FORMAT)),
        "a rise in SAVE_SCHEMA or SAVE_FORMAT adds a pair to CORPUS"
    );
    for (schema, format) in CORPUS {
        let path = corpus_file(schema, format);
        if !path.exists() && bless() {
            let payload = serde_json::to_vec(&corpus_payload(schema)).unwrap();
            assert_eq!(
                (schema, format),
                (SAVE_SCHEMA, SAVE_FORMAT),
                "only this build's own file can be written: an older one must be in the corpus"
            );
            let bytes = SaveCodec::default()
                .encode_payload(schema, &payload)
                .unwrap();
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
    assert!(files.len() >= CORPUS.len());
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
