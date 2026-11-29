//! VOX-07's gates: every chunk keeps distance LODs that close on their own, so neighbours at any
//! two levels show no crack; an edit rebuilds every level of its chunk in one frame within the
//! budget; and the same edits give the same meshes and atlas bytes everywhere.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use euc_reflect::settings::SettingValue;
use euc_renderer::MeshData;
use euc_voxel::{
    heightfield_mesh, quad_count, Atlas, ChunkCoord, ChunkLodAtlas, ChunkLods, ChunkMeshing,
    ChunkParams, EditOp, EditShape, HeightField, PixelImage, UvMap, VoxelChunks, VoxelEdit,
    VoxelLod, VoxelParams, ATLAS_PADDING, CHUNK_LODS, MAX_CHUNK_LODS,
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

/// Quarter-metre voxels and half-metre steps: powers of two, so positions are exact.
fn params(bottom: bool) -> VoxelParams {
    VoxelParams {
        voxel_size: 0.25,
        step: 0.5,
        bottom,
        merge_faces: true,
    }
}

/// An atlas with the field's image and a blank image per level, and where they are.
fn atlas_for(chunks: &VoxelChunks) -> (Atlas, ChunkLodAtlas) {
    let (w, h) = (chunks.field().width(), chunks.field().height());
    let fine = colours(w, h);
    let sizes = chunks.lod_image_sizes();
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; *w as usize * *h as usize * 4])
        .collect();
    let mut images = vec![PixelImage::new(w, h, &fine).unwrap()];
    for ([w, h], blank) in sizes.iter().zip(&blanks) {
        images.push(PixelImage::new(*w, *h, blank).unwrap());
    }
    let (atlas, uvs) = Atlas::pack(&images).unwrap();
    let levels: Vec<usize> = (1..images.len()).collect();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &levels, chunks).unwrap();
    (atlas, lods)
}

/// Rebuilds everything dirty, keeping each chunk's latest levels.
fn drain(
    chunks: &mut VoxelChunks,
    atlas: &mut Atlas,
    lods: &ChunkLodAtlas,
    p: &VoxelParams,
    columns: u32,
    built: &mut BTreeMap<ChunkCoord, ChunkLods>,
) {
    while chunks.dirty_count() > 0 {
        for c in chunks
            .rebuild_lods(columns, None, atlas, lods, p)
            .unwrap()
            .chunks
        {
            built.insert(c.chunk, c);
        }
    }
}

/// `chunk`'s height field at `level` (0 for its pixels), as its level was built.
fn level_field(chunks: &VoxelChunks, chunk: ChunkCoord, level: usize) -> (HeightField, u32) {
    let [x0, y0, w, h] = chunks.chunk_rect(chunk).unwrap();
    let field = HeightField::from_fn(w, h, |x, y| {
        chunks.field().get(i64::from(x0 + x), i64::from(y0 + y))
    });
    if level == 0 {
        return (field, 1);
    }
    let block = chunks.chunk_blocks(chunk)[level - 1];
    let rgba = vec![0; w as usize * h as usize * 4];
    let image = PixelImage::new(w, h, &rgba).unwrap();
    let lod = VoxelLod::build(&field, &image, &UvMap::whole(w, h), block).unwrap();
    (lod.field, block)
}

/// The wall cells of `mesh` on plane `axis` = `at` (metres) facing `normal`, as (along, step)
/// cells of `cell` metres along and `step` up: a quad covers each cell whose centre it holds.
fn wall_cells(
    mesh: &MeshData,
    axis: usize,
    at: f32,
    normal: f32,
    cell: f32,
    step: f32,
) -> BTreeSet<(i64, i64)> {
    let along = 2 - axis;
    let mut out = BTreeSet::new();
    for quad in mesh.indices.chunks(6) {
        let corners: Vec<[f32; 3]> = quad.iter().map(|&i| mesh.positions[i as usize]).collect();
        let n = mesh.normals[quad[0] as usize];
        if n[axis] != normal || corners.iter().any(|p| p[axis] != at) {
            continue;
        }
        let lo = |k: usize| corners.iter().map(|p| p[k]).fold(f32::MAX, f32::min);
        let hi = |k: usize| corners.iter().map(|p| p[k]).fold(f32::MIN, f32::max);
        let (a0, a1, y0, y1) = (lo(along), hi(along), lo(1), hi(1));
        let mut i = (a0 / cell).floor() as i64;
        while (i as f32 + 0.5) * cell < a1 {
            let mut s = (y0 / step).floor() as i64;
            while (s as f32 + 0.5) * step < y1 {
                if (i as f32 + 0.5) * cell > a0 && (s as f32 + 0.5) * step > y0 {
                    out.insert((i, s));
                }
                s += 1;
            }
            i += 1;
        }
    }
    out
}

#[test]
fn mixed_lods_leave_no_crack_at_chunk_sides() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(false);
    let mut built = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &p, u32::MAX, &mut built);
    let vs = p.voxel_size;
    let mut pairs = 0;
    let mut gaps = 0;
    for (&a, la) in &built {
        let [_, _, aw, ah] = chunks.chunk_rect(a).unwrap();
        // Nothing of any level lies outside the chunk's rectangle.
        for mesh in &la.meshes {
            for q in &mesh.positions {
                assert!(q[0] >= 0.0 && q[0] <= aw as f32 * vs, "{a:?} {q:?}");
                assert!(q[2] >= 0.0 && q[2] <= ah as f32 * vs, "{a:?} {q:?}");
            }
        }
        // The neighbours east (x is the side's axis) and south (z).
        for (axis, b) in [
            (0, ChunkCoord::new(a.x + 1, a.y)),
            (2, ChunkCoord::new(a.x, a.y + 1)),
        ] {
            let Some(lb) = built.get(&b) else { continue };
            let side = if axis == 0 { aw } else { ah };
            let span = if axis == 0 { ah } else { aw };
            for (i, ma) in la.meshes.iter().enumerate() {
                let (fa, ba) = level_field(&chunks, a, i);
                for (j, mb) in lb.meshes.iter().enumerate() {
                    pairs += 1;
                    let (fb, bb) = level_field(&chunks, b, j);
                    // In fine pixels along the side, both chunks' local frames start together.
                    let at_a = side as f32 * vs;
                    let a_out = wall_cells(ma, axis, at_a, 1.0, vs, p.step);
                    let b_out = wall_cells(mb, axis, 0.0, -1.0, vs, p.step);
                    for t in 0..span {
                        let (hx, hy) = if axis == 0 {
                            ((side / ba - 1, t / ba), (0, t / bb))
                        } else {
                            ((t / ba, side / ba - 1), (t / bb, 0))
                        };
                        let ha = fa.get(i64::from(hx.0), i64::from(hx.1)).unwrap_or(0);
                        let hb = fb.get(i64::from(hy.0), i64::from(hy.1)).unwrap_or(0);
                        let (out, lo, hi) = if ha > hb {
                            (&a_out, hb, ha)
                        } else {
                            (&b_out, ha, hb)
                        };
                        for s in lo..hi {
                            gaps += 1;
                            assert!(
                                out.contains(&(i64::from(t), i64::from(s))),
                                "{a:?} at level {i} against {b:?} at level {j}: a crack at \
                                 {t} along, step {s} ({ha} against {hb})"
                            );
                        }
                    }
                }
            }
        }
    }
    // Interior pairs have three levels a side, so most pairs are mixed.
    assert!(pairs > 60 && gaps > 1000, "{pairs} pairs, {gaps} gap cells");
}

/// Every directed edge of `mesh` is met once by its reverse.
fn assert_watertight(mesh: &MeshData, what: &str) {
    let key = |p: [f32; 3]| p.map(|v| (v * 1024.0).round() as i64);
    let mut edges: HashMap<([i64; 3], [i64; 3]), i32> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (pa, pb) = (
                key(mesh.positions[a as usize]),
                key(mesh.positions[b as usize]),
            );
            *edges.entry((pa, pb)).or_default() += 1;
        }
    }
    // Merged faces meet T-junctions, so compare edge lengths covered on each line instead of
    // whole edges: split every edge at every vertex lying on it.
    let points: BTreeSet<[i64; 3]> = edges.keys().flat_map(|(a, b)| [*a, *b]).collect();
    let mut split: HashMap<([i64; 3], [i64; 3]), i32> = HashMap::new();
    for ((a, b), n) in &edges {
        let mut on: Vec<[i64; 3]> = points
            .iter()
            .filter(|p| {
                let (d, e) = (sub(**p, *a), sub(*b, *a));
                cross(d, e) == [0, 0, 0] && dot(d, e) > 0 && dot(d, e) < dot(e, e)
            })
            .copied()
            .collect();
        on.sort_by_key(|p| dot(sub(*p, *a), sub(*b, *a)));
        let mut last = *a;
        for p in on.into_iter().chain([*b]) {
            *split.entry((last, p)).or_default() += n;
            last = p;
        }
    }
    for ((a, b), n) in &split {
        assert_eq!(
            split.get(&(*b, *a)),
            Some(n),
            "{what}: edge {a:?}-{b:?} is open"
        );
    }
}

fn sub(a: [i64; 3], b: [i64; 3]) -> [i64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [i64; 3], b: [i64; 3]) -> i64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [i64; 3], b: [i64; 3]) -> [i64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The volume a closed mesh encloses, by the divergence theorem.
fn volume(mesh: &MeshData) -> f64 {
    let p = |i: u32| mesh.positions[i as usize].map(f64::from);
    mesh.indices
        .chunks(3)
        .map(|t| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let x = [
                b[1] * c[2] - b[2] * c[1],
                b[2] * c[0] - b[0] * c[2],
                b[0] * c[1] - b[1] * c[0],
            ];
            (a[0] * x[0] + a[1] * x[1] + a[2] * x[2]) / 6.0
        })
        .sum()
}

#[test]
fn every_chunk_level_is_closed_and_holds_its_volume() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(true);
    let mut built = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &p, u32::MAX, &mut built);
    let mut levels = 0;
    for (&c, l) in &built {
        assert_eq!(l.meshes.len(), l.errors.len());
        for (i, mesh) in l.meshes.iter().enumerate() {
            levels += 1;
            mesh.validate().unwrap();
            assert_watertight(mesh, &format!("{c:?} level {i}"));
            let (field, block) = level_field(&chunks, c, i);
            let cell = f64::from(p.voxel_size) * f64::from(block);
            let expected: f64 = (0..field.height())
                .flat_map(|y| (0..field.width()).map(move |x| (x, y)))
                .filter_map(|(x, y)| field.get(i64::from(x), i64::from(y)))
                .map(|h| f64::from(h) * f64::from(p.step) * cell * cell)
                .sum();
            assert!(
                (volume(mesh) - expected).abs() < 1e-6,
                "{c:?} level {i}: {} against {expected}",
                volume(mesh)
            );
            assert_eq!(
                l.errors[i],
                p.voxel_size * block as f32 * if i == 0 { 0.0 } else { 0.5 }
            );
        }
    }
    assert!(levels > 30, "{levels}");
}

#[test]
fn the_fine_level_is_the_chunks_own_field() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(true);
    let mut built = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &p, u32::MAX, &mut built);
    let field_uv = lods.field_uv();
    for (&c, l) in &built {
        let [x0, y0, _, _] = chunks.chunk_rect(c).unwrap();
        let (field, _) = level_field(&chunks, c, 0);
        let uv = UvMap {
            texture: field_uv.texture,
            origin: [field_uv.origin[0] + x0, field_uv.origin[1] + y0],
        };
        assert_eq!(
            l.meshes[0],
            heightfield_mesh(&field, &uv, &p).unwrap(),
            "{c:?}"
        );
        assert_eq!(
            l.meshes[0],
            chunks.chunk_mesh(c, &field_uv, &p).unwrap(),
            "{c:?}"
        );
    }
}

#[test]
fn an_edit_dirties_only_its_own_chunk_with_lods() {
    for levels in [0, 2] {
        let mut chunks = VoxelChunks::with_lods(ground(), 16, levels).unwrap();
        while chunks.dirty_count() > 0 {
            chunks.next_rebuilds(u32::MAX, None);
        }
        // The south-east corner pixel of chunk (0, 0): its east and south edges belong to the
        // neighbours when chunks share walls, and to no one else when they close on their own.
        let r = chunks.apply(&VoxelEdit::set(15, 15, Some(40)));
        let expected = if levels == 0 { 3 } else { 1 };
        assert_eq!((r.changed, r.dirtied), (1, expected), "{levels} levels");
        assert!(chunks.is_dirty(ChunkCoord::new(0, 0)));
        assert_eq!(chunks.is_dirty(ChunkCoord::new(1, 0)), levels == 0);
    }
}

#[test]
fn an_edit_rebuilds_every_level_of_its_chunk_in_one_frame() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(true);
    let mut built = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &p, u32::MAX, &mut built);
    // A dig across a 2x2 block of chunk (1, 1) changes its fine mesh and both its levels.
    let before = built[&ChunkCoord::new(1, 1)].clone();
    chunks.apply(&VoxelEdit {
        shape: EditShape::Rect {
            rect: [16, 16, 8, 8],
        },
        op: EditOp::Set(Some(9)),
    });
    assert_eq!(chunks.dirty_count(), 1);
    // One chunk's levels fit the smallest budget: they are all built this frame.
    let frame = chunks
        .rebuild_lods(64, Some([20, 20]), &mut atlas, &lods, &p)
        .unwrap();
    assert_eq!(chunks.dirty_count(), 0);
    assert_eq!(frame.chunks.len(), 1);
    let after = &frame.chunks[0];
    assert_eq!(after.chunk, ChunkCoord::new(1, 1));
    assert_eq!(after.meshes.len(), 3);
    for i in 0..3 {
        assert_ne!(after.meshes[i], before.meshes[i], "level {i} was rebuilt");
    }
    // Both level images took the chunk's new texels, with no padding (it is inside them).
    assert_eq!(after.texels.len(), 2);
    assert_eq!(frame.rects.len(), 2);
    for ((index, rect, rgba), out) in after.texels.iter().zip(&frame.rects) {
        let [ix, iy, _, _] = atlas.rects[*index];
        assert_eq!(*out, [ix + rect[0], iy + rect[1], rect[2], rect[3]]);
        assert_eq!(atlas.texels(*out), *rgba);
    }
}

#[test]
fn rebuilt_lods_match_building_from_scratch() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(true);
    let mut built = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &p, u32::MAX, &mut built);
    let mut seq = Seq(7);
    for round in 0..60 {
        for _ in 0..5 {
            let edit = random_edit(&mut seq);
            chunks.apply(&edit);
        }
        // A tight budget, nearest a wandering focus: chunks wait frames, never half-built.
        let focus = [seq.below(70), seq.below(45)];
        for c in chunks
            .rebuild_lods(400, Some(focus), &mut atlas, &lods, &p)
            .unwrap()
            .chunks
        {
            assert_eq!(c.meshes.len(), c.errors.len());
            built.insert(c.chunk, c);
        }
        let _ = round;
    }
    drain(&mut chunks, &mut atlas, &lods, &p, 400, &mut built);
    let mut fresh = VoxelChunks::with_lods(chunks.field().clone(), 16, 2).unwrap();
    let (mut fresh_atlas, fresh_lods) = atlas_for(&fresh);
    let mut fresh_built = BTreeMap::new();
    drain(
        &mut fresh,
        &mut fresh_atlas,
        &fresh_lods,
        &p,
        u32::MAX,
        &mut fresh_built,
    );
    assert_eq!(built, fresh_built);
    assert!(fresh_atlas.rgba == atlas.rgba, "the atlases differ");
}

fn random_edit(seq: &mut Seq) -> VoxelEdit {
    let shape = match seq.below(3) {
        0 => EditShape::Pixel {
            x: seq.below(75),
            y: seq.below(50),
        },
        1 => EditShape::Rect {
            rect: [seq.below(72), seq.below(47), seq.below(9), seq.below(9)],
        },
        _ => EditShape::Disc {
            centre: [seq.below(72), seq.below(47)],
            radius: seq.below(6),
        },
    };
    let op = match seq.below(3) {
        0 => EditOp::Set(None),
        1 => EditOp::Set(Some(seq.below(8) as u16)),
        _ => EditOp::Raise(seq.below(7) as i16 - 3),
    };
    VoxelEdit { shape, op }
}

#[test]
fn the_lod_budget_counts_every_level() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    // A whole chunk: 256 columns, 64 blocks of 2x2 and 16 of 4x4.
    assert_eq!(chunks.chunk_cost(ChunkCoord::new(0, 0)), 256 + 64 + 16);
    // The east column is 6 wide: one level. The south row is 13 tall: none.
    assert_eq!(chunks.chunk_cost(ChunkCoord::new(4, 0)), 96 + 24);
    assert_eq!(chunks.chunk_cost(ChunkCoord::new(0, 2)), 208);
    assert_eq!(chunks.chunk_cost(ChunkCoord::new(9, 9)), 0);
    // Two whole chunks fit 672 columns; a third waits.
    let taken = chunks.next_rebuilds(672, None);
    assert_eq!(taken, vec![ChunkCoord::new(0, 0), ChunkCoord::new(1, 0)]);
    let taken = chunks.next_rebuilds(671, None);
    assert_eq!(taken, vec![ChunkCoord::new(2, 0)]);
    // Without levels a chunk costs its pixels, as in VOX-05.
    let flat = VoxelChunks::new(ground(), 16).unwrap();
    assert_eq!(flat.chunk_cost(ChunkCoord::new(0, 0)), 256);
    // The default budget takes three default chunks with two levels each.
    let d = ChunkParams::default();
    let big = VoxelChunks::from_params(HeightField::new(256, 256), &d).unwrap();
    let per = big.chunk_cost(ChunkCoord::new(0, 0));
    assert_eq!(per, 1024 + 256 + 64);
    assert_eq!(u64::from(d.rebuild_columns) / per, 3);
}

#[test]
fn ragged_border_chunks_keep_the_levels_they_divide_by() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    assert_eq!(chunks.chunk_blocks(ChunkCoord::new(0, 0)), vec![2, 4]);
    assert_eq!(chunks.chunk_blocks(ChunkCoord::new(4, 0)), vec![2]);
    assert!(chunks.chunk_blocks(ChunkCoord::new(0, 2)).is_empty());
    assert_eq!(chunks.lod_image_sizes(), vec![[35, 23], [18, 12]]);
    let (mut atlas, lods) = atlas_for(&chunks);
    let mut built = BTreeMap::new();
    drain(
        &mut chunks,
        &mut atlas,
        &lods,
        &params(true),
        u32::MAX,
        &mut built,
    );
    assert_eq!(built[&ChunkCoord::new(4, 0)].texels.len(), 1);
    assert_eq!(built[&ChunkCoord::new(0, 2)].texels.len(), 0);
    assert_eq!(built[&ChunkCoord::new(0, 2)].meshes.len(), 1);
    // A chunk of holes has one empty mesh and no geometry; its level texels are still written.
    chunks.apply(&VoxelEdit {
        shape: EditShape::Rect {
            rect: [0, 0, 16, 16],
        },
        op: EditOp::Set(None),
    });
    let frame = chunks
        .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params(true))
        .unwrap();
    let holes = &frame.chunks[0];
    assert_eq!(holes.meshes.len(), 1);
    assert!(holes.meshes[0].indices.is_empty());
    assert_eq!(holes.texels.len(), 2);
    assert!(holes.texels[0].2.iter().all(|&b| b == 0));
}

#[test]
fn the_same_edits_give_the_same_lods_and_atlas() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let p = params(true);
    let mut built = BTreeMap::new();
    let mut seq = Seq(2026);
    for _ in 0..500 {
        let edit = random_edit(&mut seq);
        chunks.apply(&edit);
    }
    drain(&mut chunks, &mut atlas, &lods, &p, 4096, &mut built);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for l in built.values() {
        for m in &l.meshes {
            mesh_hash_into(&mut h, m);
        }
        for e in &l.errors {
            fnv(&mut h, &e.to_bits().to_le_bytes());
        }
    }
    let meshes = h;
    let mut a = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut a, &atlas.rgba);
    // Taken on x86-64 Linux; every platform must match them.
    assert_eq!(
        (meshes, a),
        (GOLDEN_MESHES, GOLDEN_ATLAS),
        "{meshes:#018x} {a:#018x}"
    );
}

const GOLDEN_MESHES: u64 = 0x6476_1ee7_6d45_6ad2;
const GOLDEN_ATLAS: u64 = 0x5de6_2f7b_26a0_0b2f;

#[test]
fn lod_texels_land_in_their_rects_with_padding() {
    let mut chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (mut atlas, lods) = atlas_for(&chunks);
    let mut built = BTreeMap::new();
    drain(
        &mut chunks,
        &mut atlas,
        &lods,
        &params(true),
        u32::MAX,
        &mut built,
    );
    let pad = ATLAS_PADDING;
    for level in 1..=2u32 {
        let (index, uv) = lods.level(level).unwrap();
        let [ix, iy, iw, ih] = atlas.rects[index];
        assert_eq!(uv.origin, [ix, iy]);
        let image = atlas.image();
        for l in built.values() {
            let Some((_, rect, rgba)) = l.texels.get(level as usize - 1) else {
                continue;
            };
            let [x, y, w, h] = *rect;
            assert_eq!(atlas.texels([ix + x, iy + y, w, h]), *rgba);
            // Each level texel is its block's average over the fine texels under columns.
            let block = 1 << level;
            let [cx, cy, _, _] = chunks.chunk_rect(l.chunk).unwrap();
            assert_eq!([x, y], [cx / block, cy / block]);
        }
        // The padding repeats the image's edge, corners included.
        for (px, py) in [
            (0, 0),
            (iw - 1, 0),
            (0, ih - 1),
            (iw - 1, ih - 1),
            (5, 0),
            (0, 7),
        ] {
            let edge = image.pixel(ix + px, iy + py);
            let out_x = if px == 0 {
                ix - pad
            } else if px == iw - 1 {
                ix + iw + pad - 1
            } else {
                ix + px
            };
            let out_y = if py == 0 {
                iy - pad
            } else if py == ih - 1 {
                iy + ih + pad - 1
            } else {
                iy + py
            };
            assert_eq!(
                image.pixel(out_x, out_y),
                edge,
                "level {level} at {px}, {py}"
            );
        }
    }
    // The first level's first texel is the average of the four fine texels at the corner, all
    // under columns there.
    let (index, _) = lods.level(1).unwrap();
    let [ix, iy, _, _] = atlas.rects[index];
    let fine = colours(70, 45);
    let at = |x: usize, y: usize, k: usize| u32::from(fine[(y * 70 + x) * 4 + k]);
    let avg: Vec<u8> = (0..4)
        .map(|k| ((at(0, 0, k) + at(1, 0, k) + at(0, 1, k) + at(1, 1, k) + 2) / 4) as u8)
        .collect();
    assert!((0..2).all(|x| (0..2).all(|y| chunks.field().get(x, y).is_some())));
    assert_eq!(atlas.image().pixel(ix, iy).to_vec(), avg);
}

#[test]
fn write_region_repeats_the_edge_only_where_it_reaches_it() {
    let rgba = vec![9u8; 6 * 4 * 4];
    let other = vec![1u8; 3 * 3 * 4];
    let images = [
        PixelImage::new(6, 4, &rgba).unwrap(),
        PixelImage::new(3, 3, &other).unwrap(),
    ];
    let (mut atlas, _) = Atlas::pack(&images).unwrap();
    let before = atlas.clone();
    let [ix, iy, _, _] = atlas.rects[0];
    let pad = ATLAS_PADDING;
    // Inside: no padding moves.
    let r = atlas.write_region(0, [1, 1, 2, 2], &[50; 16]).unwrap();
    assert_eq!(r, [ix + 1, iy + 1, 2, 2]);
    // The top-right corner: the padding above and to the right, and the corner, move.
    let r = atlas.write_region(0, [4, 0, 2, 1], &[70; 8]).unwrap();
    assert_eq!(r, [ix + 4, iy - pad, 2 + pad, 1 + pad]);
    let image = atlas.image();
    assert_eq!(image.pixel(ix + 5 + pad, iy - pad), [70; 4]);
    assert_eq!(image.pixel(ix + 4, iy - 1), [70; 4]);
    assert_eq!(
        image.pixel(ix + 3, iy - 1),
        [9; 4],
        "beside the region: unchanged"
    );
    assert_eq!(
        image.pixel(ix + 6, iy + 1),
        [9; 4],
        "below the region: unchanged"
    );
    // Nothing outside the returned rectangles changed.
    let mut changed = Vec::new();
    for y in 0..atlas.height {
        for x in 0..atlas.width {
            if atlas.image().pixel(x, y) != before.image().pixel(x, y) {
                changed.push((x, y));
            }
        }
    }
    let inside = |(x, y): (u32, u32), [rx, ry, rw, rh]: [u32; 4]| {
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    };
    assert!(changed
        .iter()
        .all(|&p| inside(p, [ix + 1, iy + 1, 2, 2]) || inside(p, r)));
    assert!(atlas.write_region(0, [5, 0, 2, 1], &[0; 8]).is_err());
    assert!(atlas.write_region(0, [0, 0, 1, 1], &[0; 8]).is_err());
    assert!(atlas.write_region(2, [0, 0, 1, 1], &[0; 4]).is_err());
}

#[test]
fn chunk_sizes_that_do_not_divide_are_refused() {
    assert!(VoxelChunks::with_lods(ground(), 18, 2).is_err());
    assert!(VoxelChunks::with_lods(ground(), 18, 1).is_ok());
    assert!(VoxelChunks::with_lods(ground(), 16, MAX_CHUNK_LODS + 1).is_err());
    assert!(VoxelChunks::with_lods(ground(), 16, MAX_CHUNK_LODS).is_ok());
    let chunks = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let (atlas, lods) = atlas_for(&chunks);
    let uv = lods.field_uv();
    // Level images missing, swapped or the field outside the atlas.
    assert!(ChunkLodAtlas::new(&atlas, uv, &[1], &chunks).is_err());
    assert!(ChunkLodAtlas::new(&atlas, uv, &[2, 1], &chunks).is_err());
    assert!(ChunkLodAtlas::new(&atlas, uv, &[1, 7], &chunks).is_err());
    let off = UvMap {
        origin: [atlas.width - 10, 0],
        ..uv
    };
    assert!(ChunkLodAtlas::new(&atlas, off, &[1, 2], &chunks).is_err());
    assert!(ChunkLodAtlas::new(&atlas, UvMap::whole(70, 45), &[1, 2], &chunks).is_err());
}

#[test]
fn hidden_walls_cost() {
    // Closed chunks stand a wall on every side where shared ones have one between two columns of
    // different heights: what that costs in quads at the fine level.
    let p = params(true);
    let shared = VoxelChunks::new(ground(), 16).unwrap();
    let closed = VoxelChunks::with_lods(ground(), 16, 2).unwrap();
    let uv = UvMap::whole(70, 45);
    let count = |chunks: &VoxelChunks| -> usize {
        chunks
            .chunks()
            .map(|c| quad_count(&chunks.chunk_mesh(c, &uv, &p).unwrap()))
            .sum()
    };
    let (s, c) = (count(&shared), count(&closed));
    println!("16-pixel chunks of rough ground: {s} quads shared, {c} closed");
    assert!(c > s && c * 100 <= s * 125, "{s} -> {c}");
}

#[test]
fn chunk_lod_settings_apply() {
    let mut p = ChunkParams::default();
    assert_eq!(p.lod_levels, 2, "the setting's default");
    assert!(p.apply_setting(CHUNK_LODS, &SettingValue::Int(0)));
    assert!(p.apply_setting(CHUNK_LODS, &SettingValue::Int(3)));
    assert_eq!(p.lod_levels, 3);
    assert!(!p.apply_setting(CHUNK_LODS, &SettingValue::Int(4)));
    assert!(!p.apply_setting(CHUNK_LODS, &SettingValue::Int(-1)));
    assert!(!p.apply_setting(CHUNK_LODS, &SettingValue::Bool(true)));
    assert_eq!(p.lod_levels, 3);
    let chunks = VoxelChunks::from_params(ground(), &p).unwrap();
    assert_eq!((chunks.chunk_size(), chunks.lod_levels()), (32, 3));
}
