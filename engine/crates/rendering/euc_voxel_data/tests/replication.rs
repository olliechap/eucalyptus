//! The voxel data a replicated field needs (VOX-08b), tested without the network: edits applied
//! region by region, a region's chunk edits as `MVCE`, a catch-up followed by live batches, the
//! region base hash, and the edit types' reflected paths. The decoder's damage and allocation
//! tests are in `tests/alloc.rs`, which counts allocations.

mod common;

use common::*;
use euc_reflect::{FromReflect, Reflect};
use euc_voxel_data::{
    decode_chunk_edits, encode_chunk_edits, fnv1a64, region_base_hash, ChunkCoord, ChunkEdits,
    ChunkRegion, EditOp, EditReceipt, EditShape, HeightField, PixelImage, VoxelChunks, VoxelEdit,
    CHUNK_EDITS_MAGIC, CHUNK_EDITS_VERSION, MAX_REGION_CHUNK_SIZE,
};

/// A replay or a replicated list names the edit types by these paths (the ruling's V6); they
/// are pinned to the crate root, and `ChunkEdits` keeps its own pin.
#[test]
fn edit_types_reflect_under_their_pinned_paths() {
    assert_eq!(VoxelEdit::type_info().path, "euc_voxel_data::VoxelEdit");
    assert_eq!(EditShape::type_info().path, "euc_voxel_data::EditShape");
    assert_eq!(EditOp::type_info().path, "euc_voxel_data::EditOp");
    assert_eq!(ChunkEdits::type_info().path, "euc_voxel::ChunkEdits");
    let shapes = [
        EditShape::Pixel { x: 3, y: u32::MAX },
        EditShape::Rect {
            rect: [1, 2, 3, u32::MAX],
        },
        EditShape::Disc {
            centre: [u32::MAX, 0],
            radius: 9,
        },
    ];
    let ops = [
        EditOp::Set(Some(u16::MAX)),
        EditOp::Set(None),
        EditOp::Raise(i16::MIN),
        EditOp::Raise(i16::MAX),
        EditOp::Paint([1, 2, 3, 4]),
        EditOp::Blend([255, 0, 9, 160]),
    ];
    for shape in shapes {
        for op in ops {
            let edit = VoxelEdit { shape, op };
            assert_eq!(VoxelEdit::from_value(&edit.to_value()).unwrap(), edit);
        }
    }
}

/// Every pixel's change made once: applying an edit within each region of a tiling gives the
/// state and the receipt `apply` gives, `Raise` and `Blend` exactly, for every shape and op,
/// edits straddling 4 regions, the field's edges, narrow last chunks and `u32::MAX` shapes; with
/// and without levels, over chunk-aligned regions and over a tiling that cuts chunks.
#[test]
fn apply_within_regions_equals_apply() {
    let mut fixed = Vec::new();
    let shapes = [
        EditShape::Pixel { x: 7, y: 8 },
        EditShape::Pixel { x: 21, y: 12 },
        // Across the regions' corner at (8, 8), and at (16, 8).
        EditShape::Rect { rect: [5, 5, 7, 6] },
        EditShape::Disc {
            centre: [16, 8],
            radius: 3,
        },
        // Past the field's east and south edges, over the narrow chunks.
        EditShape::Rect {
            rect: [14, 6, 100, 100],
        },
        EditShape::Rect {
            rect: [0, 0, u32::MAX, u32::MAX],
        },
        EditShape::Disc {
            centre: [8, 8],
            radius: u32::MAX,
        },
        EditShape::Disc {
            centre: [u32::MAX, u32::MAX],
            radius: 5,
        },
    ];
    let ops = [
        EditOp::Raise(3),
        EditOp::Blend([20, 16, 12, 160]),
        EditOp::Set(Some(9)),
        EditOp::Raise(-2),
        EditOp::Set(None),
        EditOp::Paint([9, 8, 7, 255]),
        EditOp::Blend([200, 100, 50, 77]),
        EditOp::Raise(i16::MAX),
    ];
    for op in ops {
        for shape in shapes {
            fixed.push(VoxelEdit { shape, op });
        }
    }
    let mut rng = Rng(0x08b);
    let seeded: Vec<VoxelEdit> = (0..400).map(|_| random_edit(&mut rng, true)).collect();
    let cut = {
        // Rectangles of 5 by 3 pixels: they cut chunks, which apply_within allows.
        let mut out = Vec::new();
        for y in (0..FIELD[1]).step_by(3) {
            for x in (0..FIELD[0]).step_by(5) {
                out.push([x, y, 5.min(FIELD[0] - x), 3.min(FIELD[1] - y)]);
            }
        }
        out
    };
    for levels in [0, 2] {
        for tiling in [regions(), cut.clone()] {
            let base = || {
                let rgba = texels();
                let image = PixelImage::new(FIELD[0], FIELD[1], &rgba).unwrap();
                let mut c = VoxelChunks::with_lods(ground(), CHUNK, levels)
                    .unwrap()
                    .with_texels(&image)
                    .unwrap();
                c.clear_dirty();
                c
            };
            let (mut whole, mut sliced) = (base(), base());
            for (i, edit) in fixed.iter().chain(&seeded).enumerate() {
                let once = whole.apply(edit);
                let mut sum = EditReceipt::default();
                for &rect in &tiling {
                    let r = sliced.apply_within(edit, rect);
                    sum.changed += r.changed;
                    sum.dirtied += r.dirtied;
                }
                assert_eq!(sum, once, "edit {i} {edit:?}, levels {levels}");
                assert!(whole == sliced, "edit {i} {edit:?}, levels {levels}");
                if i % 37 == 0 {
                    whole.clear_dirty();
                    sliced.clear_dirty();
                }
            }
            assert!(whole.edited_chunks().count() > 10);
        }
    }
    // A rect past the field or of no area changes nothing.
    let mut c = chunks(true);
    let all = VoxelEdit {
        shape: EditShape::Rect {
            rect: [0, 0, u32::MAX, u32::MAX],
        },
        op: EditOp::Raise(1),
    };
    for rect in [
        [22, 0, 5, 5],
        [0, 13, 5, 5],
        [3, 3, 0, 4],
        [u32::MAX, u32::MAX, u32::MAX, 9],
    ] {
        assert_eq!(
            c.apply_within(&all, rect),
            EditReceipt::default(),
            "{rect:?}"
        );
    }
    assert_eq!(c, chunks(true));
}

/// Server-side state for the round-trip tests: seeded height and texel edits.
fn edited(seed: u64, count: usize) -> VoxelChunks {
    let mut c = chunks(true);
    let mut rng = Rng(seed);
    for _ in 0..count {
        c.apply(&random_edit(&mut rng, true));
    }
    c
}

/// A region's chunk edits encode in one way: decoding gives the entries back, re-encoding the
/// bytes, the same state reached in another order gives the same bytes, a client loading them
/// holds the server's chunks, and the layout is as documented, pinned byte for byte.
#[test]
fn mvce_round_trips_and_has_one_encoding() {
    for seed in 1..=40 {
        let server = edited(seed, 30);
        let mut client = chunks(true);
        for rect in regions() {
            let region = server.region(rect).unwrap();
            let edits = server.region_edits(&region);
            let bytes = encode_chunk_edits(&region, &edits).unwrap();
            assert!(bytes.len() <= region.max_encoded_len());
            let decoded = decode_chunk_edits(&bytes, &region).unwrap();
            assert_eq!(decoded, edits, "seed {seed} {rect:?}");
            assert_eq!(encode_chunk_edits(&region, &decoded).unwrap(), bytes);
            client.load_region_edits(&region, &decoded).unwrap();
        }
        for chunk in server.chunks() {
            assert_eq!(server.chunk_bytes(chunk), client.chunk_bytes(chunk));
            assert_eq!(server.chunk_edits(chunk), client.chunk_edits(chunk));
        }
        assert_eq!(
            server.texels().unwrap().rgba,
            client.texels().unwrap().rgba,
            "seed {seed}"
        );
    }

    // The same state by two orders of edits that commute: the same bytes.
    let a = [
        VoxelEdit::set(1, 1, Some(9)),
        VoxelEdit::paint(2, 3, [1, 2, 3, 4]),
    ];
    let (mut one, mut two) = (chunks(true), chunks(true));
    one.apply_all(&a);
    two.apply_all(a.iter().rev());
    let region = one.region([0, 0, 8, 8]).unwrap();
    assert_eq!(
        encode_chunk_edits(&region, &one.region_edits(&region)).unwrap(),
        encode_chunk_edits(&region, &two.region_edits(&region)).unwrap()
    );

    // The layout, byte for byte: one chunk, one column and one texel; and an unedited region.
    let mut c = chunks(true);
    c.apply(&VoxelEdit::set(5, 2, Some(300)));
    c.apply(&VoxelEdit::paint(4, 0, [10, 20, 30, 40]));
    let region = c.region([0, 0, 8, 8]).unwrap();
    let bytes = encode_chunk_edits(&region, &c.region_edits(&region)).unwrap();
    let mut want = b"MVCE".to_vec();
    want.extend(1u16.to_le_bytes()); // version
    want.extend(4u32.to_le_bytes()); // chunk size
    want.extend(1u16.to_le_bytes()); // chunks
    want.extend([1, 0, 0, 0]); // cx 1, cy 0
    want.extend(1u32.to_le_bytes()); // one column
    want.extend(9u16.to_le_bytes()); // index: row 2, column 1
    want.extend(300i32.to_le_bytes());
    want.extend(1u32.to_le_bytes()); // one texel
    want.extend(0u16.to_le_bytes());
    want.extend([10, 20, 30, 40]);
    assert_eq!(bytes, want);
    assert_eq!(CHUNK_EDITS_MAGIC, *b"MVCE");
    assert_eq!(CHUNK_EDITS_VERSION, 1);
    let empty = chunks(true);
    let bytes = encode_chunk_edits(&region, &empty.region_edits(&region)).unwrap();
    assert_eq!(bytes, [b'M', b'V', b'C', b'E', 1, 0, 4, 0, 0, 0, 0, 0]);
    assert!(decode_chunk_edits(&bytes, &region).unwrap().is_empty());

    // A fully edited region encodes to its stated maximum, the narrow corner region included.
    for rect in [[0, 0, 8, 8], [16, 8, 6, 5]] {
        let mut c = chunks(true);
        let [x, y, w, h] = rect;
        for py in y..y + h {
            for px in x..x + w {
                let old = c.field().get(i64::from(px), i64::from(py));
                c.apply(&VoxelEdit::set(px, py, Some(old.map_or(0, |v| v + 1))));
                c.apply(&VoxelEdit::paint(px, py, [1, 1, 1, 1]));
            }
        }
        let region = c.region(rect).unwrap();
        let bytes = encode_chunk_edits(&region, &c.region_edits(&region)).unwrap();
        assert_eq!(bytes.len(), region.max_encoded_len(), "{rect:?}");
    }
}

/// The encoder refuses what the decoder refuses, writing nothing.
#[test]
fn the_encoder_refuses_entries_the_decoder_would() {
    let c = edited(7, 20);
    let region = c.region([0, 0, 8, 8]).unwrap();
    let good = c.region_edits(&region);
    assert!(good.len() >= 2);
    let mut cases: Vec<(&str, Vec<ChunkEdits>)> = Vec::new();
    let mut e = good.clone();
    e.swap(0, 1);
    cases.push(("out of order", e));
    let mut e = good.clone();
    e.push(good[good.len() - 1].clone());
    cases.push(("repeated", e));
    let mut e = good.clone();
    e[0].chunk = [2, 0];
    cases.push(("outside the region", e));
    let mut e = good.clone();
    e[0].chunk = [-1, 0];
    cases.push(("negative", e));
    let mut e = good.clone();
    e[0].columns.clear();
    e[0].texels.clear();
    cases.push(("empty", e));
    let mut e = good.clone();
    e[0].chunk_size = 8;
    cases.push(("another chunk size", e));
    let mut e = good.clone();
    e[0].columns = vec![[16, 1]];
    cases.push(("index at the area", e));
    let mut e = good.clone();
    e[0].columns = vec![[2, 1], [1, 1]];
    cases.push(("indices out of order", e));
    let mut e = good.clone();
    e[0].columns = vec![[0, 65_536]];
    cases.push(("height 65,536", e));
    let mut e = good.clone();
    e[0].columns = vec![[0, -2]];
    cases.push(("height -2", e));
    let mut e = good.clone();
    e[0].texels = vec![[0, 256, 0, 0, 0]];
    cases.push(("channel 256", e));
    for (what, edits) in &cases {
        assert!(encode_chunk_edits(&region, edits).is_err(), "{what}");
        let mut client = chunks(true);
        assert!(client.load_region_edits(&region, edits).is_err(), "{what}");
        assert_eq!(
            client,
            chunks(true),
            "{what}: a refused load changes nothing"
        );
    }
    let bare = chunks(false);
    let bare_region = bare.region([0, 0, 8, 8]).unwrap();
    let painted = vec![ChunkEdits {
        chunk: [0, 0],
        columns: Vec::new(),
        texels: vec![[0, 1, 2, 3, 4]],
        chunk_size: 4,
    }];
    assert!(
        encode_chunk_edits(&bare_region, &painted).is_err(),
        "texels on a field with none"
    );
    // A region of other chunks is refused by the load, changing nothing.
    let mut client = chunks(false);
    assert!(client.load_region_edits(&region, &[]).is_err());
    assert!(c.region_edits(&bare_region).is_empty());
}

/// What a region refuses to be.
#[test]
fn a_region_is_whole_chunks_inside_the_field() {
    let ok = |field, size, rect| ChunkRegion::new(field, size, rect, false).is_ok();
    assert!(ok([22, 13], 4, [16, 8, 6, 5]));
    assert!(ok([22, 13], 4, [0, 0, 22, 13]));
    assert!(ok([256, 256], MAX_REGION_CHUNK_SIZE, [0, 0, 256, 256]));
    assert!(!ok([22, 13], 0, [0, 0, 8, 8]), "chunk size 0");
    assert!(
        !ok([512, 512], 257, [0, 0, 257, 257]),
        "chunks past a u16 index"
    );
    assert!(!ok([0, 13], 4, [0, 0, 0, 8]), "a field of no area");
    assert!(!ok([22, 13], 4, [0, 0, 0, 8]), "a rect of no area");
    assert!(!ok([22, 13], 4, [16, 8, 8, 8]), "past the field");
    assert!(
        !ok([22, 13], 4, [u32::MAX, 0, u32::MAX, 8]),
        "past the field, in u64"
    );
    assert!(!ok([22, 13], 4, [2, 0, 8, 8]), "starts inside a chunk");
    assert!(!ok([22, 13], 4, [0, 0, 6, 8]), "ends inside a chunk");
    assert!(
        !ok([u32::MAX, 4], 1, [0, 0, 70_000, 1]),
        "more chunks than a u16 counts"
    );
    assert!(
        !ok([u32::MAX, 4], 1, [65_536, 0, 1, 1]),
        "a chunk column past a u16"
    );
    assert!(ok([u32::MAX, 4], 1, [65_535, 0, 1, 1]));
    let r = ChunkRegion::new([22, 13], 4, [16, 8, 6, 5], true).unwrap();
    let chunks: Vec<ChunkCoord> = r.chunks().collect();
    assert_eq!(
        chunks,
        [
            ChunkCoord::new(4, 2),
            ChunkCoord::new(5, 2),
            ChunkCoord::new(4, 3),
            ChunkCoord::new(5, 3)
        ]
    );
    let areas: Vec<u32> = chunks.iter().map(|&c| r.chunk_area(c).unwrap()).collect();
    assert_eq!(areas, [16, 8, 4, 2]);
    assert_eq!(r.chunk_area(ChunkCoord::new(3, 2)), None);
    assert_eq!(r.max_encoded_len(), 12 + 4 * 12 + 30 * 12);
}

/// A late joiner, by regions: the server applies seeded edits tick by tick and keeps each
/// region's batches with their sequence numbers; at some seq of each region a client that held
/// stale or other edits loads that region's catch-up (encoded once at that seq) and then applies
/// the batches after it with `apply_within`. Its field, chunk edits and texels equal the
/// server's. The pages, the descriptor and the network are VOX-08d's; this is the data they
/// carry.
#[test]
fn catch_up_then_batches_equals_live() {
    let rects = regions();
    for seed in 1..=12u64 {
        let mut rng = Rng(seed * 0x9e37);
        let mut server = chunks(true);
        // Per region: each batch (its edits), seq = its index + 1.
        let mut batches: Vec<Vec<Vec<VoxelEdit>>> = vec![Vec::new(); rects.len()];
        // Per region: the catch-up taken at a seq, as bytes.
        let take_at: Vec<usize> = rects.iter().map(|_| rng.below(25) as usize).collect();
        let mut catch_ups: Vec<Option<Vec<u8>>> = vec![None; rects.len()];
        for _tick in 0..40 {
            for (r, &rect) in rects.iter().enumerate() {
                if catch_ups[r].is_none() && batches[r].len() == take_at[r] {
                    let region = server.region(rect).unwrap();
                    let bytes = encode_chunk_edits(&region, &server.region_edits(&region));
                    catch_ups[r] = Some(bytes.unwrap());
                }
            }
            let edits: Vec<VoxelEdit> = (0..rng.below(4))
                .map(|_| random_edit(&mut rng, true))
                .collect();
            let mut per_region: Vec<Vec<VoxelEdit>> = vec![Vec::new(); rects.len()];
            for edit in &edits {
                server.apply(edit);
                let Some([x0, y0, x1, y1]) = edit.bounds(FIELD[0], FIELD[1]) else {
                    continue;
                };
                for (r, &[rx, ry, rw, rh]) in rects.iter().enumerate() {
                    if x0 < rx + rw && rx < x1 && y0 < ry + rh && ry < y1 {
                        per_region[r].push(*edit);
                    }
                }
            }
            for (r, list) in per_region.into_iter().enumerate() {
                if !list.is_empty() {
                    batches[r].push(list);
                }
            }
            server.clear_dirty();
        }
        // The client held something else before: stale edits everywhere.
        let mut client = chunks(true);
        for _ in 0..20 {
            client.apply(&random_edit(&mut rng, true));
        }
        for (r, &rect) in rects.iter().enumerate() {
            let region = client.region(rect).unwrap();
            let seq = take_at[r].min(batches[r].len());
            let bytes = catch_ups[r].clone().unwrap_or_else(|| {
                // Fewer batches than the seq picked: the catch-up is the final state.
                encode_chunk_edits(&region, &server.region_edits(&region)).unwrap()
            });
            let edits = decode_chunk_edits(&bytes, &region).unwrap();
            client.load_region_edits(&region, &edits).unwrap();
            for batch in &batches[r][seq..] {
                for edit in batch {
                    client.apply_within(edit, rect);
                }
            }
        }
        for chunk in server.chunks() {
            assert_eq!(
                server.chunk_bytes(chunk),
                client.chunk_bytes(chunk),
                "seed {seed}"
            );
            assert_eq!(
                server.chunk_edits(chunk),
                client.chunk_edits(chunk),
                "seed {seed}"
            );
        }
        assert_eq!(server.texels().unwrap().rgba, client.texels().unwrap().rgba);
    }
}

/// FNV-1a-64's own vectors, and the region base hash's (each pin checked against an independent
/// implementation when it was written): pinned values over the fixture, the
/// same from the chunks' base after edits as from the base field, and changed by one height, by
/// one texel, by holding texels at all and by the rect.
#[test]
fn region_base_hash_vectors() {
    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);

    // A 1 by 1 hole with no texels: the bytes are the rect, a 0 and -1.
    let hole = HeightField::new(1, 1);
    let mut bytes = Vec::new();
    for v in [0u32, 0, 1, 1] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend((-1i32).to_le_bytes());
    let h = region_base_hash(&hole, None, [0, 0, 1, 1]).unwrap();
    assert_eq!(h, fnv1a64(&bytes));
    assert_eq!(h, 0xa071_e6e4_c897_3bbb);
    // A 2 by 1 field with texels.
    let field = HeightField::from_fn(2, 1, |x, _| Some(x as u16 * 300));
    let rgba = [1, 2, 3, 4, 5, 6, 7, 8];
    let image = PixelImage::new(2, 1, &rgba).unwrap();
    let mut bytes = Vec::new();
    for v in [0u32, 0, 2, 1] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend(0i32.to_le_bytes());
    bytes.extend(300i32.to_le_bytes());
    bytes.extend(rgba);
    let h = region_base_hash(&field, Some(&image), [0, 0, 2, 1]).unwrap();
    assert_eq!(h, fnv1a64(&bytes));
    assert_eq!(h, 0x866a_09c1_b700_f16e);

    // The fixture's regions, pinned, and the same from edited chunks.
    let rgba = texels();
    let image = PixelImage::new(FIELD[0], FIELD[1], &rgba).unwrap();
    let pinned: Vec<u64> = regions()
        .iter()
        .map(|&r| region_base_hash(&ground(), Some(&image), r).unwrap())
        .collect();
    assert_eq!(
        pinned,
        [
            0x16aa_acb0_157c_36cf,
            0x720c_1916_00d8_6190,
            0x7a30_ff45_bfd8_74ef,
            0xf032_7285_75a6_09d3,
            0xd6e1_d39e_7b62_078e,
            0xf89d_b72e_7223_3c5d,
        ]
    );
    let server = edited(3, 60);
    assert!(server.edited_chunks().count() > 10);
    for (i, &r) in regions().iter().enumerate() {
        assert_eq!(server.region_base_hash(r).unwrap(), pinned[i], "{r:?}");
    }
    let plain: Vec<u64> = regions()
        .iter()
        .map(|&r| chunks(false).region_base_hash(r).unwrap())
        .collect();
    assert_eq!(
        plain[0],
        region_base_hash(&ground(), None, regions()[0]).unwrap()
    );
    assert!(
        plain.iter().zip(&pinned).all(|(a, b)| a != b),
        "texels or none"
    );

    let mut other = ground();
    other.set(3, 3, Some(40));
    assert_ne!(
        region_base_hash(&other, Some(&image), regions()[0]).unwrap(),
        pinned[0]
    );
    assert_eq!(
        region_base_hash(&other, Some(&image), regions()[1]).unwrap(),
        pinned[1]
    );
    let mut rgba2 = rgba.clone();
    rgba2[0] ^= 1;
    let image2 = PixelImage::new(FIELD[0], FIELD[1], &rgba2).unwrap();
    assert_ne!(
        region_base_hash(&ground(), Some(&image2), regions()[0]).unwrap(),
        pinned[0]
    );
    assert_ne!(
        region_base_hash(&ground(), Some(&image), [0, 0, 8, 7]).unwrap(),
        pinned[0]
    );
    // Refusals: no area, past the field, texels of another size.
    assert!(region_base_hash(&ground(), None, [0, 0, 0, 1]).is_err());
    assert!(region_base_hash(&ground(), None, [16, 8, 7, 5]).is_err());
    assert!(region_base_hash(&ground(), None, [u32::MAX, 0, 2, 1]).is_err());
    let small = PixelImage::new(2, 1, &[0; 8]).unwrap();
    assert!(region_base_hash(&ground(), Some(&small), [0, 0, 1, 1]).is_err());
}
