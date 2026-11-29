//! VOX-09's gates: texel edits (paint and blend) change the chunks' held texels with one byte
//! encoding, rewrite a painted chunk's fine texels and every level's averages in the frame that
//! takes it without meshing it again, persist in `ChunkEdits` beside the heights, and give the
//! same texels, meshes and atlas bytes everywhere.

use std::collections::BTreeMap;

use euc_renderer::MeshData;
use euc_voxel::{
    decode_edits, encode_edits, Atlas, ChunkCoord, ChunkEdits, ChunkLodAtlas, ChunkLods,
    ChunkMeshing, EditOp, EditShape, HeightField, PixelImage, UvMap, VoxelChunks, VoxelEdit,
    VoxelParams, EDITS_VERSION, EDITS_VERSION_HEIGHTS,
};

/// A seeded stream, so the tests are the same on every run and machine.
struct Seq(u64);

impl Seq {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n.max(1))) as u32
    }

    fn rgba(&mut self) -> [u8; 4] {
        self.next().to_le_bytes()[..4].try_into().unwrap()
    }
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

fn mesh_hash_into(h: &mut u64, m: &MeshData) {
    for v in m.positions.iter().chain(&m.normals).flatten() {
        fnv(h, &v.to_bits().to_le_bytes());
    }
    for v in m.uvs.iter().flatten() {
        fnv(h, &v.to_bits().to_le_bytes());
    }
    for i in &m.indices {
        fnv(h, &i.to_le_bytes());
    }
}

/// Uneven ground with holes and steps, 70 by 45: with 16-pixel chunks the east column is 6
/// wide (one level) and the south row 13 tall (none).
fn ground() -> HeightField {
    HeightField::from_fn(70, 45, |x, y| {
        let n = x
            .wrapping_mul(374_761_393)
            .wrapping_add(y.wrapping_mul(668_265_263));
        let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
        let n = n ^ (n >> 16);
        if (x / 7 + y / 5) % 9 == 4 {
            None
        } else {
            Some(((x / 6 + y / 4) % 5) as u16 + u16::from(n % 3 == 0))
        }
    })
}

/// The field's colours: a different texel for every pixel.
fn colours(w: u32, h: u32) -> Vec<u8> {
    (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| [x as u8 * 3, y as u8 * 5, (x ^ y) as u8, 255]))
        .collect()
}

fn params() -> VoxelParams {
    VoxelParams {
        voxel_size: 0.25,
        step: 0.5,
        bottom: true,
        merge_faces: true,
    }
}

/// `field` in 16-pixel chunks with `levels` levels, holding `rgba` as its texels.
fn painted(field: HeightField, rgba: &[u8], levels: u32) -> VoxelChunks {
    let (w, h) = (field.width(), field.height());
    VoxelChunks::with_lods(field, 16, levels)
        .unwrap()
        .with_texels(&PixelImage::new(w, h, rgba).unwrap())
        .unwrap()
}

fn chunks(levels: u32) -> VoxelChunks {
    painted(ground(), &colours(70, 45), levels)
}

/// An atlas with an image the field's size (blank: the held texels fill it) and a blank image
/// per level, and where they are.
fn atlas_for(chunks: &VoxelChunks) -> (Atlas, ChunkLodAtlas) {
    let (w, h) = (chunks.field().width(), chunks.field().height());
    let mut sizes = vec![[w, h]];
    sizes.extend(chunks.lod_image_sizes());
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; *w as usize * *h as usize * 4])
        .collect();
    let images: Vec<PixelImage> = sizes
        .iter()
        .zip(&blanks)
        .map(|([w, h], b)| PixelImage::new(*w, *h, b).unwrap())
        .collect();
    let (atlas, uvs) = Atlas::pack(&images).unwrap();
    let levels: Vec<usize> = (1..images.len()).collect();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &levels, chunks).unwrap();
    assert_eq!(lods.field_image(), Some(0));
    (atlas, lods)
}

/// Rebuilds everything dirty within `columns` a frame, keeping each chunk's latest levels.
fn drain(
    chunks: &mut VoxelChunks,
    atlas: &mut Atlas,
    lods: &ChunkLodAtlas,
    columns: u32,
    built: &mut BTreeMap<ChunkCoord, ChunkLods>,
) {
    while chunks.dirty_count() > 0 {
        for c in chunks
            .rebuild_lods(columns, None, atlas, lods, &params())
            .unwrap()
            .chunks
        {
            built.insert(c.chunk, c);
        }
    }
}

/// A seeded edit over the 70 by 45 ground: half texel ops, half height ops.
fn random_edit(seq: &mut Seq) -> VoxelEdit {
    let shape = match seq.below(3) {
        0 => EditShape::Pixel {
            x: seq.below(74),
            y: seq.below(49),
        },
        1 => EditShape::Rect {
            rect: [seq.below(74), seq.below(49), seq.below(9), seq.below(9)],
        },
        _ => EditShape::Disc {
            centre: [seq.below(74), seq.below(49)],
            radius: seq.below(6),
        },
    };
    let op = match seq.below(4) {
        0 => EditOp::Paint(seq.rgba()),
        1 => EditOp::Blend(seq.rgba()),
        2 => EditOp::Raise(seq.below(5) as i16 - 2),
        _ => EditOp::Set((seq.below(4) > 0).then(|| seq.below(7) as u16)),
    };
    VoxelEdit { shape, op }
}

#[test]
fn paint_and_blend_are_integer_and_keep_alpha() {
    let mut c = chunks(2);
    let r = c.apply(&VoxelEdit::paint(3, 4, [10, 20, 30, 77]));
    assert_eq!(
        (r.changed, r.dirtied),
        (1, 0),
        "every chunk is dirty at first"
    );
    assert_eq!(c.texel(3, 4), Some([10, 20, 30, 77]));
    // Painting the same colour again changes nothing.
    assert_eq!(
        c.apply(&VoxelEdit::paint(3, 4, [10, 20, 30, 77])).changed,
        0
    );
    c.apply(&VoxelEdit::paint(3, 4, [255, 255, 255, 77]));
    let blend = |c: &mut VoxelChunks, rgba| {
        c.apply(&VoxelEdit {
            shape: EditShape::Pixel { x: 3, y: 4 },
            op: EditOp::Blend(rgba),
        })
    };
    // (255 * 127 + 0 * 128 + 127) / 255 = 127, and the texel's alpha stays.
    blend(&mut c, [0, 100, 255, 128]);
    let mix = |o: u32, s: u32| ((o * 127 + s * 128 + 127) / 255) as u8;
    assert_eq!(c.texel(3, 4), Some([mix(255, 0), mix(255, 100), 255, 77]));
    assert_eq!(c.texel(3, 4).unwrap()[0], 127);
    // Alpha 0 keeps the texel; alpha 255 writes the colour (and still keeps alpha).
    let before = c.texel(3, 4);
    assert_eq!(blend(&mut c, [9, 9, 9, 0]).changed, 0);
    assert_eq!(c.texel(3, 4), before);
    blend(&mut c, [9, 8, 7, 255]);
    assert_eq!(c.texel(3, 4), Some([9, 8, 7, 77]));
    // Texel ops leave heights alone, and height ops texels; holes keep texels too.
    assert_eq!(c.field(), &ground());
    let hole = (0..45)
        .flat_map(|y| (0..70).map(move |x| (x, y)))
        .find(|&(x, y)| ground().get(x, y).is_none())
        .unwrap();
    let (hx, hy) = (hole.0 as u32, hole.1 as u32);
    assert_eq!(c.apply(&VoxelEdit::paint(hx, hy, [1, 2, 3, 4])).changed, 1);
    assert_eq!(c.texel(hx, hy), Some([1, 2, 3, 4]));
    c.apply(&VoxelEdit::set(hx, hy, Some(3)));
    assert_eq!(c.texel(hx, hy), Some([1, 2, 3, 4]));
    // Off the field nothing changes.
    assert_eq!(c.apply(&VoxelEdit::paint(70, 0, [1; 4])).changed, 0);
    assert_eq!(c.texel(70, 0), None);
}

#[test]
fn paint_does_not_mesh_a_chunk_again() {
    for levels in [0, 2] {
        let mut c = chunks(levels);
        let (mut atlas, lods) = atlas_for(&c);
        let mut built = BTreeMap::new();
        drain(&mut c, &mut atlas, &lods, u32::MAX, &mut built);
        let r = c.apply(&VoxelEdit {
            shape: EditShape::Rect {
                rect: [17, 17, 3, 3],
            },
            op: EditOp::Paint([200, 0, 0, 255]),
        });
        assert_eq!((r.changed, r.dirtied), (9, 1));
        let chunk = ChunkCoord::new(1, 1);
        assert!(c.is_dirty(chunk) && !c.needs_mesh(chunk));
        assert_eq!(c.dirty_count(), 1, "paint marks only its own chunk");
        let frame = c
            .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params())
            .unwrap();
        assert!(frame.chunks.is_empty(), "levels {levels}: nothing meshed");
        assert_eq!(frame.painted, vec![chunk]);
        assert_eq!(frame.rects.len(), 1 + levels as usize);
        assert_eq!(c.dirty_count(), 0);

        // A height edit on a painted chunk waits for its meshes; it was dirty already.
        c.apply(&VoxelEdit::paint(18, 18, [0, 200, 0, 255]));
        let r = c.apply(&VoxelEdit::set(18, 18, Some(9)));
        assert_eq!((r.changed, r.dirtied), (1, 0));
        assert!(c.needs_mesh(chunk));
        // And paint on a chunk waiting for its meshes does not demote it.
        c.apply(&VoxelEdit::paint(19, 18, [0, 0, 200, 255]));
        assert!(c.needs_mesh(chunk));
        let frame = c
            .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params())
            .unwrap();
        assert!(frame.chunks.iter().any(|l| l.chunk == chunk));
        assert!(frame.painted.is_empty());
        let fine = frame.chunks.iter().find(|l| l.chunk == chunk).unwrap();
        assert!(
            fine.fine.is_some(),
            "a meshed chunk writes its fine texels too"
        );
    }
}

/// A fresh set of chunks holding `chunks`' field and texels, drained: what every rebuild must
/// match.
fn from_scratch(c: &VoxelChunks) -> (VoxelChunks, Atlas, BTreeMap<ChunkCoord, ChunkLods>) {
    let mut fresh = painted(c.field().clone(), c.texels().unwrap().rgba, c.lod_levels());
    let (mut atlas, lods) = atlas_for(&fresh);
    let mut built = BTreeMap::new();
    drain(&mut fresh, &mut atlas, &lods, u32::MAX, &mut built);
    (fresh, atlas, built)
}

#[test]
fn a_painted_chunk_rewrites_every_level_in_one_frame() {
    let mut c = chunks(2);
    let (mut atlas, lods) = atlas_for(&c);
    let mut built = BTreeMap::new();
    drain(&mut c, &mut atlas, &lods, u32::MAX, &mut built);
    c.apply(&VoxelEdit {
        shape: EditShape::Disc {
            centre: [24, 24],
            radius: 5,
        },
        op: EditOp::Blend([20, 16, 12, 160]),
    });
    assert_eq!(c.dirty_count(), 1);
    // A budget of one painted chunk's pixels takes it whole: fine texels and both levels.
    let budget = c.paint_cost(ChunkCoord::new(1, 1)) as u32;
    let frame = c
        .rebuild_lods(budget, Some([24, 24]), &mut atlas, &lods, &params())
        .unwrap();
    assert_eq!(frame.painted, vec![ChunkCoord::new(1, 1)]);
    assert_eq!(c.dirty_count(), 0);
    let (_, fresh, _) = from_scratch(&c);
    assert_eq!(atlas.rgba, fresh.rgba, "every level's texels are current");
}

#[test]
fn painted_lods_match_building_from_scratch() {
    for levels in [0, 1, 2] {
        let mut c = chunks(levels);
        let (mut atlas, lods) = atlas_for(&c);
        let mut built = BTreeMap::new();
        drain(&mut c, &mut atlas, &lods, u32::MAX, &mut built);
        let mut seq = Seq(0x0900 + u64::from(levels));
        for round in 0..60 {
            for _ in 0..1 + seq.below(4) {
                c.apply(&random_edit(&mut seq));
            }
            // Some frames run within the budget, so edits land on chunks still waiting.
            if round % 3 != 0 {
                let focus = [seq.below(70), seq.below(45)];
                let frame = c
                    .rebuild_lods(700, Some(focus), &mut atlas, &lods, &params())
                    .unwrap();
                for l in frame.chunks {
                    built.insert(l.chunk, l);
                }
            }
        }
        drain(&mut c, &mut atlas, &lods, 700, &mut built);
        let (fresh, fresh_atlas, fresh_built) = from_scratch(&c);
        assert_eq!(c.texels().unwrap().rgba, fresh.texels().unwrap().rgba);
        assert_eq!(atlas.rgba, fresh_atlas.rgba, "levels {levels}: atlas bytes");
        for (chunk, l) in &fresh_built {
            let mine = &built[chunk];
            assert_eq!(mine.meshes, l.meshes, "levels {levels}: {chunk:?} meshes");
            assert_eq!(mine.errors, l.errors);
        }
    }
}

#[test]
fn paint_costs_its_pixels_in_the_budget() {
    let mut c = chunks(2);
    let (mut atlas, lods) = atlas_for(&c);
    let mut built = BTreeMap::new();
    drain(&mut c, &mut atlas, &lods, u32::MAX, &mut built);
    let a = ChunkCoord::new(0, 0);
    assert_eq!(c.paint_cost(a), 256);
    assert_eq!(c.chunk_cost(a), 256 + 64 + 16);
    assert_eq!(c.paint_cost(ChunkCoord::new(4, 2)), 6 * 13);
    assert_eq!(c.paint_cost(ChunkCoord::new(5, 0)), 0);
    // Five painted chunks along the top row; three chunks' pixels take three a frame.
    for x in 0..5 {
        c.apply(&VoxelEdit::paint(x * 16 + 1, 1, [1, 2, 3, 255]));
    }
    assert_eq!(c.next_rebuilds(3 * 256, None).len(), 3);
    assert_eq!(c.dirty_count(), 2);
    c.next_rebuilds(u32::MAX, None);
    // A chunk to mesh and a painted one: both fit in their two costs, not in one less.
    c.apply(&VoxelEdit::set(1, 17, Some(9)));
    c.apply(&VoxelEdit::paint(17, 17, [1, 2, 3, 255]));
    let mut d = c.clone();
    assert_eq!(c.next_rebuilds(336 + 256, None).len(), 2);
    assert_eq!(d.next_rebuilds(336 + 255, None).len(), 1);
}

#[test]
fn the_same_paint_gives_the_same_bytes() {
    let mut c = chunks(2);
    let (mut atlas, lods) = atlas_for(&c);
    let mut built = BTreeMap::new();
    let mut seq = Seq(2027);
    let edits: Vec<VoxelEdit> = (0..500).map(|_| random_edit(&mut seq)).collect();
    c.apply_all(&edits);
    drain(&mut c, &mut atlas, &lods, 4096, &mut built);
    let mut t = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut t, c.texels().unwrap().rgba);
    for chunk in c.edited_chunks() {
        let e = c.chunk_edits(chunk);
        for v in e.columns.iter().flatten().chain(e.texels.iter().flatten()) {
            fnv(&mut t, &v.to_le_bytes());
        }
    }
    fnv(&mut t, &encode_edits(&edits));
    let mut m = 0xcbf2_9ce4_8422_2325u64;
    for l in built.values() {
        for mesh in &l.meshes {
            mesh_hash_into(&mut m, mesh);
        }
    }
    let mut a = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut a, &atlas.rgba);
    // Taken on x86-64 Linux; every platform must match them.
    assert_eq!(
        (t, m, a),
        (GOLDEN_TEXELS, GOLDEN_MESHES, GOLDEN_ATLAS),
        "{t:#018x} {m:#018x} {a:#018x}"
    );
}

const GOLDEN_TEXELS: u64 = 0x2833_9604_a72d_8337;
const GOLDEN_MESHES: u64 = 0xe1a5_0e66_7755_2fec;
const GOLDEN_ATLAS: u64 = 0x15be_72ad_50fb_6e2a;

#[test]
fn height_only_lists_still_encode_as_v1() {
    let edits = [
        VoxelEdit::set(1, 2, None),
        VoxelEdit {
            shape: EditShape::Rect { rect: [1, 2, 3, 4] },
            op: EditOp::Raise(-3),
        },
    ];
    let bytes = encode_edits(&edits);
    // VOX-05's bytes, unchanged.
    let mut want = b"MVED".to_vec();
    want.extend(1u16.to_le_bytes());
    want.extend(2u32.to_le_bytes());
    want.push(1);
    want.extend(1u32.to_le_bytes());
    want.extend(2u32.to_le_bytes());
    want.extend([1, 0, 0, 0]);
    want.push(2);
    for v in [1u32, 2, 3, 4] {
        want.extend(v.to_le_bytes());
    }
    want.push(2);
    want.extend((-3i16).to_le_bytes());
    assert_eq!(bytes, want);
    assert_eq!(EDITS_VERSION_HEIGHTS, 1);
    assert_eq!(decode_edits(&bytes).unwrap(), edits);
    assert_eq!(encode_edits(&[])[4..6], 1u16.to_le_bytes());
}

#[test]
fn texel_lists_round_trip_as_v2() {
    let mut seq = Seq(7);
    for _ in 0..200 {
        let edits: Vec<VoxelEdit> = (0..1 + seq.below(6))
            .map(|_| random_edit(&mut seq))
            .collect();
        let bytes = encode_edits(&edits);
        let texel = edits.iter().any(VoxelEdit::touches_texels);
        let version = if texel { EDITS_VERSION } else { 1 };
        assert_eq!(bytes[4..6], version.to_le_bytes());
        assert_eq!(decode_edits(&bytes).unwrap(), edits);
    }
    let one = encode_edits(&[VoxelEdit::paint(5, 6, [1, 2, 3, 4])]);
    let mut want = b"MVED".to_vec();
    want.extend(2u16.to_le_bytes());
    want.extend(1u32.to_le_bytes());
    want.push(1);
    want.extend(5u32.to_le_bytes());
    want.extend(6u32.to_le_bytes());
    want.extend([3, 1, 2, 3, 4]);
    assert_eq!(one, want);
}

#[test]
fn a_v1_list_with_a_texel_op_and_a_v2_list_without_are_refused() {
    let mut texel = encode_edits(&[
        VoxelEdit::set(0, 0, Some(1)),
        VoxelEdit {
            shape: EditShape::Pixel { x: 0, y: 0 },
            op: EditOp::Blend([1, 2, 3, 4]),
        },
    ]);
    texel[4..6].copy_from_slice(&1u16.to_le_bytes());
    assert!(decode_edits(&texel).is_err());
    let mut heights = encode_edits(&[VoxelEdit::set(0, 0, Some(1))]);
    heights[4..6].copy_from_slice(&2u16.to_le_bytes());
    assert!(decode_edits(&heights).is_err());
    let mut empty = encode_edits(&[]);
    empty[4..6].copy_from_slice(&2u16.to_le_bytes());
    assert!(decode_edits(&empty).is_err());
    let mut three = encode_edits(&[VoxelEdit::paint(0, 0, [0; 4])]);
    three[4..6].copy_from_slice(&3u16.to_le_bytes());
    assert!(decode_edits(&three).is_err());
}

#[test]
fn damaged_v2_bytes_never_panic_the_reader() {
    let mut seq = Seq(99);
    let edits: Vec<VoxelEdit> = (0..40).map(|_| random_edit(&mut seq)).collect();
    let bytes = encode_edits(&edits);
    assert_eq!(bytes[4..6], 2u16.to_le_bytes());
    for n in 0..bytes.len() {
        assert!(decode_edits(&bytes[..n]).is_err(), "truncated at {n}");
    }
    let mut decoded = 0;
    for _ in 0..20_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + seq.below(3) {
            let i = seq.below(damaged.len() as u32) as usize;
            damaged[i] = seq.next() as u8;
        }
        if let Ok(list) = decode_edits(&damaged) {
            decoded += 1;
            assert_eq!(encode_edits(&list), damaged, "one encoding per list");
        }
    }
    assert!(decoded > 0, "some damage lands in coordinates and colours");
}

#[test]
fn texel_chunk_edits_do_not_depend_on_order() {
    let mut seq = Seq(31);
    let paints: Vec<VoxelEdit> = (0..300)
        .map(|_| VoxelEdit::paint(seq.below(70), seq.below(45), seq.rgba()))
        .collect();
    // Keep the last paint of each pixel, so any order of those reaches one state.
    let mut last = BTreeMap::new();
    for e in &paints {
        if let EditShape::Pixel { x, y } = e.shape {
            last.insert((x, y), *e);
        }
    }
    let mut a = chunks(2);
    a.apply_all(&paints);
    let mut b = chunks(2);
    b.apply_all(last.values().rev());
    assert_eq!(a.texels().unwrap().rgba, b.texels().unwrap().rgba);
    for chunk in a.chunks() {
        assert_eq!(a.chunk_edits(chunk), b.chunk_edits(chunk));
    }
    assert!(a.edited_chunks().count() > 10);
    let e = a.chunk_edits(ChunkCoord::new(0, 0));
    assert!(e.columns.is_empty() && !e.texels.is_empty());
    assert!(e.texels.windows(2).all(|w| w[0][0] < w[1][0]));
}

#[test]
fn paint_put_back_leaves_no_chunk_edits() {
    let mut c = chunks(2);
    let base = c.texel(5, 5).unwrap();
    c.apply(&VoxelEdit::paint(5, 5, [1, 2, 3, 4]));
    c.apply(&VoxelEdit::paint(5, 5, [9, 9, 9, 9]));
    assert_eq!(c.chunk_edits(ChunkCoord::new(0, 0)).texels.len(), 1);
    c.apply(&VoxelEdit::paint(5, 5, base));
    assert!(c.chunk_edits(ChunkCoord::new(0, 0)).is_empty());
    assert_eq!(c.edited_chunks().count(), 0);
}

#[test]
fn loading_texel_edits_twice_is_loading_them_once() {
    let mut edited = chunks(2);
    let mut seq = Seq(5);
    for _ in 0..200 {
        edited.apply(&random_edit(&mut seq));
    }
    let mut loaded = chunks(2);
    for chunk in edited.edited_chunks() {
        let e = edited.chunk_edits(chunk);
        loaded.load_chunk_edits(&e).unwrap();
        loaded.load_chunk_edits(&e).unwrap();
    }
    assert_eq!(loaded.texels().unwrap().rgba, edited.texels().unwrap().rgba);
    assert_eq!(loaded.field(), edited.field());
    for chunk in edited.chunks() {
        assert_eq!(loaded.chunk_edits(chunk), edited.chunk_edits(chunk));
    }
    // An empty list puts a chunk's texels back too.
    let chunk = loaded.edited_chunks().next().unwrap();
    loaded
        .load_chunk_edits(&ChunkEdits {
            chunk: [chunk.x as i32, chunk.y as i32],
            chunk_size: 16,
            ..Default::default()
        })
        .unwrap();
    assert!(loaded.chunk_edits(chunk).is_empty());
    let [x0, y0, ..] = loaded.chunk_rect(chunk).unwrap();
    assert_eq!(loaded.texel(x0, y0), chunks(2).texel(x0, y0));
}

#[test]
fn texel_edits_need_held_texels() {
    let mut bare = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let paint = ChunkEdits {
        chunk: [0, 0],
        columns: vec![],
        texels: vec![[0, 1, 2, 3, 4]],
        chunk_size: 16,
    };
    assert!(bare.load_chunk_edits(&paint).is_err());
    let mut c = chunks(2);
    c.load_chunk_edits(&paint).unwrap();
    assert_eq!(c.texel(0, 0), Some([1, 2, 3, 4]));
    let before = c.clone();
    for texels in [
        vec![[3, 0, 0, 0, 0], [2, 0, 0, 0, 0]],
        vec![[256, 0, 0, 0, 0]],
        vec![[-1, 0, 0, 0, 0]],
        vec![[0, 256, 0, 0, 0]],
        vec![[0, 0, 0, 0, -1]],
    ] {
        let bad = ChunkEdits {
            chunk: [0, 0],
            columns: vec![],
            texels,
            chunk_size: 16,
        };
        assert!(c.load_chunk_edits(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(c, before);
    // The texels must be the field's size.
    let small = vec![0; 4 * 4 * 4];
    assert!(VoxelChunks::new(ground(), 16)
        .unwrap()
        .with_texels(&PixelImage::new(4, 4, &small).unwrap())
        .is_err());
}

#[test]
fn paint_without_held_texels_changes_nothing() {
    let mut bare = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    while bare.dirty_count() > 0 {
        bare.next_rebuilds(u32::MAX, None);
    }
    let r = bare.apply(&VoxelEdit::paint(3, 3, [1, 2, 3, 4]));
    assert_eq!((r.changed, r.dirtied), (0, 0));
    assert_eq!(bare.dirty_count(), 0);
    assert!(bare.texels().is_none() && bare.texel(3, 3).is_none());
    let mut field = ground();
    assert_eq!(VoxelEdit::paint(3, 3, [1, 2, 3, 4]).apply(&mut field), 0);
    assert_eq!(field, ground());
}

#[test]
fn rebuild_refuses_held_texels() {
    let mut c = chunks(0);
    let dirty = c.dirty_count();
    assert!(c
        .rebuild(u32::MAX, None, &UvMap::whole(70, 45), &params())
        .is_err());
    assert_eq!(c.dirty_count(), dirty, "nothing taken");
}

#[test]
fn a_field_that_is_not_one_atlas_image_cannot_hold_texels() {
    let mut c = chunks(2);
    // The field inside a bigger image: no atlas image is exactly the field.
    let mut sizes = vec![[80, 50]];
    sizes.extend(c.lod_image_sizes());
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; *w as usize * *h as usize * 4])
        .collect();
    let images: Vec<PixelImage> = sizes
        .iter()
        .zip(&blanks)
        .map(|([w, h], b)| PixelImage::new(*w, *h, b).unwrap())
        .collect();
    let (mut atlas, uvs) = Atlas::pack(&images).unwrap();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &[1, 2], &c).unwrap();
    assert_eq!(lods.field_image(), None);
    let dirty = c.dirty_count();
    assert!(c
        .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params())
        .is_err());
    assert_eq!(c.dirty_count(), dirty, "the chunks stay dirty");
}
