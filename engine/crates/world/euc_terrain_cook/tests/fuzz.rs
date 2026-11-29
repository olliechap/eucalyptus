//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_math::{DVec3, Quat, WorldPos};
use euc_memory::CountingAllocator;
use euc_terrain::{FoliagePlacement, TerrainLayerId, TILE_RESOLUTION};
use euc_terrain_cook::{
    decode_edits, decode_source_tile, encode_edits, encode_source_tile, BrushOp, BrushStroke,
    ScatterExclusion, SourceLayer, SourceMeta, SourceTile, SourceTileFiles, SourceWriteRecord,
    StrokeSample, TerrainEdit, WrittenCell, WrittenSpline,
};
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};
use euc_world::CellId;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// Edit logs of every kind the writer has a simple value for, alone and together.
fn edit_logs() -> Vec<Vec<u8>> {
    let stroke = |op| {
        TerrainEdit::Stroke(BrushStroke {
            op,
            samples: (0..3)
                .map(|i| StrokeSample {
                    x: f64::from(i) * 2.0,
                    z: 1.0,
                    pressure: 0.5,
                })
                .collect(),
            radius_m: 4.0,
            falloff: 0.5,
            strength: 1.0,
        })
    };
    let edits = [
        stroke(BrushOp::Raise),
        stroke(BrushOp::Flatten { height_m: 3.0 }),
        TerrainEdit::RemoveSpline { id: 7 },
        TerrainEdit::PlaceFoliage(vec![FoliagePlacement {
            type_index: 1,
            position: WorldPos(DVec3::new(30.0, 70.0, 40.0)),
            rotation: Quat::IDENTITY,
            scale: 1.5,
        }]),
        TerrainEdit::EraseFoliage(ScatterExclusion {
            min: [0.0, 0.0],
            max: [10.0, 10.0],
        }),
    ];
    let mut logs: Vec<Vec<u8>> = edits
        .iter()
        .map(std::iter::once)
        .map(encode_edits)
        .collect();
    logs.push(encode_edits(&edits));
    logs.push(encode_edits(&[]));
    logs
}

/// One tile's files as one input: each of meta, heights and weights as a `u32` length and its
/// bytes, then the holes file the same way if there is one.
fn pack_files(files: &SourceTileFiles) -> Vec<u8> {
    let mut out = Vec::new();
    let parts = [
        Some(files.meta.as_bytes()),
        Some(files.height.as_slice()),
        Some(files.weights.as_slice()),
        files.holes.as_deref(),
    ];
    for part in parts.into_iter().flatten() {
        out.extend_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// [`pack_files`] read back; `None` for bytes that do not frame (or a meta that is not UTF-8).
fn unpack_files(mut bytes: &[u8]) -> Option<SourceTileFiles> {
    let mut parts = Vec::new();
    while !bytes.is_empty() && parts.len() < 4 {
        let len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let part = bytes.get(4..4usize.checked_add(len)?)?;
        parts.push(part.to_vec());
        bytes = &bytes[4 + len..];
    }
    if !bytes.is_empty() || parts.len() < 3 {
        return None;
    }
    let mut parts = parts.into_iter();
    Some(SourceTileFiles {
        meta: String::from_utf8(parts.next()?).ok()?,
        height: parts.next()?,
        weights: parts.next()?,
        holes: parts.next(),
    })
}

/// Sets the meta's file hashes to the files' own, so that a mutated file reaches its decoder
/// instead of stopping at the torn-save check (TERR-31).
fn restamp(bytes: &mut Vec<u8>) {
    let Some(mut files) = unpack_files(bytes) else {
        return;
    };
    let hex = |bytes: &[u8]| blake3::hash(bytes).to_hex().to_string();
    let mut meta = String::with_capacity(files.meta.len());
    for line in files.meta.split_inclusive('\n') {
        if line.starts_with("    height_blake3: ") {
            meta.push_str(&format!("    height_blake3: \"{}\",\n", hex(&files.height)));
        } else if line.starts_with("    weights_blake3: ") {
            meta.push_str(&format!(
                "    weights_blake3: \"{}\",\n",
                hex(&files.weights)
            ));
        } else if line.starts_with("    holes_blake3: ") {
            match &files.holes {
                Some(holes) => {
                    meta.push_str(&format!("    holes_blake3: Some(\"{}\"),\n", hex(holes)))
                }
                None => meta.push_str("    holes_blake3: None,\n"),
            }
        } else {
            meta.push_str(line);
        }
    }
    files.meta = meta;
    *bytes = pack_files(&files);
}

/// Source tiles of 129² with no layers and no holes, and with two layers, holes and a meta.
fn source_tiles() -> Vec<Vec<u8>> {
    let n = usize::from(TILE_RESOLUTION);
    let cell = CellId::new(0, 5, 9, 0).unwrap();
    let bare = SourceTile::from_fn(cell, TILE_RESOLUTION, |_, _| 0.0);
    // Planes that compress well keep the files small, and with them the hashing and the
    // mutation of every input: a debug build hashes about 20 MB/s.
    let mut rich = SourceTile::from_fn(cell, TILE_RESOLUTION, |i, j| {
        ((i / 16) as f32 - (j / 32) as f32) * 2.5
    });
    for id in [1u16, 4] {
        rich.layers.push(SourceLayer {
            id: TerrainLayerId(id),
            weights: (0..n * n)
                .map(|i| (i / 64 * usize::from(id)) as u8)
                .collect(),
        });
    }
    rich.holes = (0..(n - 1) * (n - 1)).map(|i| i % 13 == 0).collect();
    let meta = SourceMeta {
        procgen_source: Some("zone \"a\"".to_string()),
        last_stroke_hash: Some("ab".repeat(32)),
    };
    vec![
        pack_files(&encode_source_tile(&bare, &SourceMeta::default()).unwrap()),
        pack_files(&encode_source_tile(&rich, &meta).unwrap()),
    ]
}

fn decode_packed(bytes: &[u8]) -> Result<(SourceTile, SourceMeta), String> {
    let files = unpack_files(bytes).ok_or("does not frame")?;
    decode_source_tile(&files).map_err(|err| err.to_string())
}

fn encode_packed((tile, meta): &(SourceTile, SourceMeta)) -> Vec<u8> {
    pack_files(&encode_source_tile(tile, meta).expect("a decoded tile encodes"))
}

/// The same tile and meta, comparing heights by their bits.
fn same_tile(a: &(SourceTile, SourceMeta), b: &(SourceTile, SourceMeta)) -> bool {
    let bits = |t: &SourceTile| t.heights.iter().map(|h| h.to_bits()).collect::<Vec<_>>();
    a.0.cell == b.0.cell
        && a.0.resolution == b.0.resolution
        && bits(&a.0) == bits(&b.0)
        && a.0.layers == b.0.layers
        && a.0.holes == b.0.holes
        && a.1 == b.1
}

/// Write records: empty, and with cells, layers and splines.
fn write_records() -> Vec<Vec<u8>> {
    let hash = |c: char| c.to_string().repeat(64);
    let mut rich = SourceWriteRecord::empty("zone_a");
    rich.cells = vec![
        WrittenCell {
            cell: CellId::new(0, 1, 2, 0).unwrap(),
            heights: Some(hash('a')),
            layers: vec![
                (TerrainLayerId(1), hash('b')),
                (TerrainLayerId(7), hash('c')),
            ],
        },
        WrittenCell {
            cell: CellId::new(0, 3, 2, 0).unwrap(),
            heights: None,
            layers: Vec::new(),
        },
    ];
    rich.splines = vec![
        WrittenSpline {
            key: "main_road".to_string(),
            id: 4,
            hash: hash('d'),
        },
        WrittenSpline {
            key: "side".to_string(),
            id: 9,
            hash: hash('e'),
        },
    ];
    vec![
        SourceWriteRecord::empty("bake").to_ron().into_bytes(),
        rich.to_ron().into_bytes(),
    ]
}

fn decode_record(bytes: &[u8]) -> Result<SourceWriteRecord, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    SourceWriteRecord::from_ron(text).map_err(|err| err.to_string())
}

#[test]
fn fuzz_decoders() {
    let tiles = source_tiles();
    for seed in &tiles {
        assert!(decode_packed(seed).is_ok());
    }
    let records = write_records();
    for seed in &records {
        assert!(decode_record(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("terrain_edit_log", edit_logs(), |bytes| {
            round_trip(bytes, decode_edits, |edits| encode_edits(edits));
        }))
        .target(
            Target::new("terrain_source_tile", tiles, |bytes| {
                // `round_trip`'s property with one encode fewer (a debug build takes about 9 ms
                // to write a tile): what is written from a decoded tile decodes to the same
                // tile, bit for bit.
                let Ok(value) = decode_packed(bytes) else {
                    return;
                };
                let again = decode_packed(&encode_packed(&value)).expect("a written tile decodes");
                assert!(
                    same_tile(&value, &again),
                    "a tile changed through a write and read"
                );
            })
            .fixup(restamp)
            // The height and weights files are zstd blocks: a 64 KiB block of one value is a
            // frame of about 20 bytes, so a valid file of a few hundred bytes decodes to the
            // tile's planes. The largest is a hero tile's weights, 8 layers x 513² = 2.1 MB.
            .alloc_bound(AllocBound {
                floor: 4 << 20,
                per_byte: 16,
            }),
        )
        .target(Target::new("terrain_source_record", records, |bytes| {
            round_trip(bytes, decode_record, |record| record.to_ron().into_bytes());
        }))
        .run_or_panic();
}
