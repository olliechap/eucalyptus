//! VOX-05's gates: chunked fields mesh as the whole field does, edits rebuild only what they
//! touch within a budget, and the same edits give the same bytes and meshes everywhere.

use std::collections::BTreeMap;

use euc_reflect::settings::SettingValue;
use euc_reflect::{FromReflect, Reflect, Value};
use euc_renderer::MeshData;
use euc_voxel::{
    decode_edits, encode_edits, heightfield_mesh, ChunkCoord, ChunkEdits, ChunkMeshing,
    ChunkParams, EditOp, EditShape, HeightField, UvMap, VoxelChunks, VoxelEdit, VoxelError,
    VoxelParams, CHUNK_SIZE, REBUILD_COLUMNS, UNRECORDED_CHUNK_SIZE,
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

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

fn mesh_hash_into(h: &mut u64, m: &MeshData) {
    for p in &m.positions {
        for v in p {
            fnv(h, &v.to_bits().to_le_bytes());
        }
    }
    for p in &m.normals {
        for v in p {
            fnv(h, &v.to_bits().to_le_bytes());
        }
    }
    for p in &m.uvs {
        for v in p {
            fnv(h, &v.to_bits().to_le_bytes());
        }
    }
    for i in &m.indices {
        fnv(h, &i.to_le_bytes());
    }
}

fn mesh_hash(m: &MeshData) -> u64 {
    let mut h = FNV_START;
    mesh_hash_into(&mut h, m);
    h
}

/// Uneven ground with holes and steps, 70 by 45 so the last chunks are narrow.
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

fn uv() -> UvMap {
    UvMap {
        texture: [128, 64],
        origin: [3, 5],
    }
}

/// Quarter-metre voxels and half-metre steps: powers of two, so moving a chunk's mesh to its
/// corner is exact.
fn params(bottom: bool, merge: bool) -> VoxelParams {
    VoxelParams {
        voxel_size: 0.25,
        step: 0.5,
        bottom,
        merge_faces: merge,
    }
}

/// `mesh` moved by `offset` metres along x and z.
fn moved(mesh: &MeshData, offset: [f32; 2]) -> MeshData {
    let mut out = mesh.clone();
    for p in &mut out.positions {
        p[0] += offset[0];
        p[2] += offset[1];
    }
    out
}

/// Every chunk's mesh, moved to where it is drawn, joined.
fn joined(chunks: &VoxelChunks, p: &VoxelParams) -> MeshData {
    let mut out = MeshData::default();
    for c in chunks.chunks() {
        let [x, y, _, _] = chunks.chunk_rect(c).unwrap();
        let mesh = chunks.chunk_mesh(c, &uv(), p).unwrap();
        let mesh = moved(&mesh, [x as f32 * p.voxel_size, y as f32 * p.voxel_size]);
        euc_voxel::append(&mut out, &mesh);
    }
    out
}

/// Each quad as its corners' positions, UVs and normal, sorted, so meshes compare by faces.
fn quads(mesh: &MeshData) -> Vec<Vec<u32>> {
    let mut out: Vec<Vec<u32>> = mesh
        .indices
        .chunks(6)
        .map(|q| {
            let mut corners: Vec<[u32; 8]> = [q[0], q[1], q[2], q[5]]
                .iter()
                .map(|&i| {
                    let (p, n, t) = (
                        mesh.positions[i as usize],
                        mesh.normals[i as usize],
                        mesh.uvs[i as usize],
                    );
                    [p[0], p[1], p[2], n[0], n[1], n[2], t[0], t[1]].map(f32::to_bits)
                })
                .collect();
            corners.sort_unstable();
            corners.concat()
        })
        .collect();
    out.sort_unstable();
    out
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f64; 3] {
    let (a, b) = (a.map(f64::from), b.map(f64::from));
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The volume a closed mesh holds, by the divergence theorem.
fn volume(mesh: &MeshData) -> f64 {
    mesh.indices
        .chunks(3)
        .map(|t| {
            let p = |i: u32| mesh.positions[i as usize];
            let c = cross(p(t[1]), p(t[2]));
            let a = p(t[0]).map(f64::from);
            (a[0] * c[0] + a[1] * c[1] + a[2] * c[2]) / 6.0
        })
        .sum()
}

/// Face area by normal direction, in square metres times 64 (whole numbers at these sizes).
fn area_by_normal(mesh: &MeshData) -> BTreeMap<[i32; 3], i64> {
    let mut out = BTreeMap::new();
    for t in mesh.indices.chunks(3) {
        let p = |i: u32| mesh.positions[i as usize];
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let n = cross(
            [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
            [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
        );
        let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0;
        let normal = mesh.normals[t[0] as usize].map(|v| v as i32);
        *out.entry(normal).or_insert(0) += (area * 64.0).round() as i64;
    }
    out
}

fn random_edit(seq: &mut Seq, w: u32, h: u32) -> VoxelEdit {
    let shape = match seq.below(3) {
        0 => EditShape::Pixel {
            x: seq.below(w + 4),
            y: seq.below(h + 4),
        },
        1 => EditShape::Rect {
            rect: [seq.below(w), seq.below(h), seq.below(12), seq.below(12)],
        },
        _ => EditShape::Disc {
            centre: [seq.below(w + 2), seq.below(h + 2)],
            radius: seq.below(7),
        },
    };
    let op = match seq.below(4) {
        0 => EditOp::Set(None),
        1 => EditOp::Set(Some(seq.below(9) as u16)),
        _ => EditOp::Raise(seq.below(7) as i16 - 3),
    };
    VoxelEdit { shape, op }
}

fn edits(seed: u64, count: usize, w: u32, h: u32) -> Vec<VoxelEdit> {
    let mut seq = Seq(seed);
    (0..count).map(|_| random_edit(&mut seq, w, h)).collect()
}

/// The whole field's mesh, from before the mesher learned windows (taken at 7054c5a).
#[test]
fn whole_field_mesh_is_unchanged_by_windowing() {
    let field = ground();
    for ((bottom, merge), golden, vertices) in [
        ((false, true), 0xc498_832f_558c_253b_u64, 13_484),
        ((true, true), 0x8543_e7a4_52b7_4b38, 13_534),
        ((true, false), 0x5dcd_5347_6c84_bb83, 34_868),
    ] {
        let p = VoxelParams {
            voxel_size: 0.25,
            step: 0.125,
            bottom,
            merge_faces: merge,
        };
        let mesh = heightfield_mesh(&field, &uv(), &p).unwrap();
        assert_eq!(mesh.positions.len(), vertices);
        assert_eq!(mesh_hash(&mesh), golden, "bottom {bottom}, merge {merge}");
    }
}

#[test]
fn chunk_quads_are_the_whole_fields_quads() {
    for size in [1, 7, 16, 32, 100] {
        let chunks = VoxelChunks::new(ground(), size).unwrap();
        let p = params(true, false);
        let whole = heightfield_mesh(chunks.field(), &uv(), &p).unwrap();
        assert_eq!(
            quads(&joined(&chunks, &p)),
            quads(&whole),
            "chunks of {size}"
        );
    }
}

#[test]
fn merged_chunks_are_watertight_and_hold_the_whole_volume() {
    for size in [5, 16, 32] {
        let chunks = VoxelChunks::new(ground(), size).unwrap();
        let p = params(true, true);
        let whole = heightfield_mesh(chunks.field(), &uv(), &p).unwrap();
        let all = joined(&chunks, &p);
        all.validate().unwrap();
        assert!(volume(&all) > 1.0);
        assert!((volume(&all) - volume(&whole)).abs() < 1e-6);
        // Every face of the whole mesh is covered once, merged or not: the same area facing
        // each way, and up equals down (closed columns).
        assert_eq!(
            area_by_normal(&all),
            area_by_normal(&whole),
            "chunks of {size}"
        );
        // Merging stops at chunk sides, so chunks cost a few more quads than the whole.
        assert!(euc_voxel::quad_count(&all) >= euc_voxel::quad_count(&whole));
    }
}

#[test]
fn an_edit_dirties_its_chunk_and_the_owners_of_its_edges() {
    let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
    while chunks.dirty_count() > 0 {
        chunks.next_rebuilds(u32::MAX, None);
    }
    // Inside a chunk: only that chunk.
    let r = chunks.apply(&VoxelEdit::set(20, 20, Some(40)));
    assert_eq!((r.changed, r.dirtied), (1, 1));
    assert!(chunks.is_dirty(ChunkCoord::new(1, 1)));
    // On a chunk's last column and row: the chunks east and south own those edges.
    chunks.next_rebuilds(u32::MAX, None);
    let r = chunks.apply(&VoxelEdit::set(15, 31, Some(40)));
    assert_eq!(r.dirtied, 3);
    for c in [(0, 1), (1, 1), (0, 2)] {
        assert!(chunks.is_dirty(ChunkCoord::new(c.0, c.1)), "{c:?}");
    }
    // On the first column: its west edge is its own chunk's.
    chunks.next_rebuilds(u32::MAX, None);
    let r = chunks.apply(&VoxelEdit::set(16, 8, Some(40)));
    assert_eq!(r.dirtied, 1);
    assert!(chunks.is_dirty(ChunkCoord::new(1, 0)));
    // The field's last pixel has no chunk past it.
    chunks.next_rebuilds(u32::MAX, None);
    let r = chunks.apply(&VoxelEdit::set(69, 44, Some(40)));
    assert_eq!(r.dirtied, 1);
    // An edit that changes nothing dirties nothing.
    let r = chunks.apply(&VoxelEdit::set(69, 44, Some(40)));
    assert_eq!((r.changed, r.dirtied), (0, 0));
}

#[test]
fn rebuilding_dirty_chunks_matches_meshing_from_scratch() {
    let p = params(true, true);
    for seed in 0..6 {
        let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
        let mut meshes: BTreeMap<ChunkCoord, MeshData> = BTreeMap::new();
        let mut seq = Seq(seed);
        for round in 0..40 {
            for _ in 0..seq.below(5) {
                chunks.apply(&random_edit(&mut seq, 70, 45));
            }
            // A small budget: some rounds leave chunks for the next.
            let focus = [seq.below(70), seq.below(45)];
            for (c, mesh) in chunks.rebuild(600, Some(focus), &uv(), &p).unwrap() {
                meshes.insert(c, mesh);
            }
            if round % 10 == 9 {
                while chunks.dirty_count() > 0 {
                    for (c, mesh) in chunks.rebuild(600, None, &uv(), &p).unwrap() {
                        meshes.insert(c, mesh);
                    }
                }
                let fresh = VoxelChunks::new(chunks.field().clone(), 16).unwrap();
                for c in fresh.chunks() {
                    assert_eq!(
                        meshes[&c],
                        fresh.chunk_mesh(c, &uv(), &p).unwrap(),
                        "seed {seed}, round {round}, chunk {c:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_rebuild_queue_keeps_its_budget_and_takes_the_nearest_first() {
    // 70 by 45 in 16s: 5 by 3 chunks, the last column 6 wide and the last row 13 high.
    let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
    assert_eq!(chunks.chunk_counts(), [5, 3]);
    assert_eq!(chunks.dirty_count(), 15);
    let first = chunks.next_rebuilds(3 * 256, Some([69, 44]));
    assert_eq!(
        first,
        [
            ChunkCoord::new(4, 2),
            ChunkCoord::new(3, 2),
            ChunkCoord::new(4, 1),
            ChunkCoord::new(3, 1)
        ],
        "6x13 + 16x13 + 6x16 + 16x16 = 638 columns of 768"
    );
    // Without a focus, row by row; the budget counts each chunk's own pixels.
    let next = chunks.next_rebuilds(512, None);
    assert_eq!(next, [ChunkCoord::new(0, 0), ChunkCoord::new(1, 0)]);
    assert_eq!(chunks.dirty_count(), 9);
    // Ties in distance go row first, then column.
    let mut chunks = VoxelChunks::new(HeightField::new(64, 64), 32).unwrap();
    let order = chunks.next_rebuilds(u32::MAX, Some([31, 31]));
    // The focus pixel's centre is 0.5 from the middle; (0, 0) is nearest.
    assert_eq!(order[0], ChunkCoord::new(0, 0));
    assert_eq!(&order[1..3], [ChunkCoord::new(1, 0), ChunkCoord::new(0, 1)]);
}

#[test]
fn the_queue_always_drains() {
    let mut chunks = VoxelChunks::new(ground(), 32).unwrap();
    // A budget below one chunk still takes one a call.
    let mut calls = 0;
    while chunks.dirty_count() > 0 {
        assert_eq!(chunks.next_rebuilds(1, Some([5, 5])).len(), 1);
        calls += 1;
    }
    assert_eq!(calls, 6);
    assert!(chunks.next_rebuilds(1_000, None).is_empty());
    chunks.mark_dirty(ChunkCoord::new(9, 9));
    assert_eq!(chunks.dirty_count(), 0, "past the field");
}

/// The bytes and meshes of every chunk after 500 seeded edits, hashed. Another platform must
/// give these numbers.
#[test]
fn the_same_edits_give_the_same_bytes_and_meshes() {
    let list = edits(0x5eed, 500, 70, 45);
    let run = || {
        let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
        chunks.apply_all(&list);
        let (mut bytes, mut meshes) = (FNV_START, FNV_START);
        for c in chunks.chunks() {
            fnv(&mut bytes, &chunks.chunk_bytes(c));
            mesh_hash_into(
                &mut meshes,
                &chunks.chunk_mesh(c, &uv(), &params(true, true)).unwrap(),
            );
        }
        (bytes, meshes)
    };
    let (bytes, meshes) = run();
    assert_eq!((bytes, meshes), run());
    // Through the encoding, in a second field: the same.
    let decoded = decode_edits(&encode_edits(&list)).unwrap();
    let mut again = VoxelChunks::new(ground(), 16).unwrap();
    again.apply_all(&decoded);
    let mut b = FNV_START;
    for c in again.chunks() {
        fnv(&mut b, &again.chunk_bytes(c));
    }
    assert_eq!(b, bytes);
    assert_eq!(bytes, 0x0c23_52bd_c74e_c64a, "chunk bytes golden");
    assert_eq!(meshes, 0x0367_8666_ec21_759f, "chunk meshes golden");
}

#[test]
fn edits_round_trip_through_bytes() {
    let list = edits(7, 300, 1_000, 1_000);
    let mut extremes = vec![
        VoxelEdit::set(u32::MAX, 0, Some(u16::MAX)),
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [u32::MAX; 4],
            },
            op: EditOp::Raise(i16::MIN),
        },
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [u32::MAX, 3],
                radius: u32::MAX,
            },
            op: EditOp::Raise(i16::MAX),
        },
    ];
    extremes.extend(list);
    let bytes = encode_edits(&extremes);
    assert_eq!(&bytes[..4], b"MVED");
    assert_eq!(decode_edits(&bytes).unwrap(), extremes);
    assert_eq!(decode_edits(&encode_edits(&[])).unwrap(), []);
    // One encoding: what a pixel's set to a hole writes, exactly.
    let mut one = Vec::new();
    VoxelEdit::set(1, 2, None).encode(&mut one);
    assert_eq!(one, [1, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]);
}

#[test]
fn damaged_edit_bytes_never_panic_the_reader() {
    let bytes = encode_edits(&edits(11, 40, 64, 64));
    for end in 0..bytes.len() {
        assert!(decode_edits(&bytes[..end]).is_err(), "cut at {end}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode_edits(&longer).is_err(), "trailing byte");
    // A hole with a height, a bad hole flag, unknown tags, a newer version, a huge count.
    let mut hole = encode_edits(&[VoxelEdit::set(1, 2, None)]);
    hole[10 + 11] = 5;
    assert!(decode_edits(&hole).is_err());
    let mut flag = encode_edits(&[VoxelEdit::set(1, 2, None)]);
    flag[10 + 10] = 2;
    assert!(decode_edits(&flag).is_err());
    for (at, value) in [(10, 9u8), (10 + 9, 9), (4, 2)] {
        let mut b = encode_edits(&[VoxelEdit::set(1, 2, None)]);
        b[at] = value;
        assert!(decode_edits(&b).is_err(), "byte {at} = {value}");
    }
    let mut huge = encode_edits(&[]);
    huge[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_edits(&huge).is_err());
    let mut seq = Seq(0xdead);
    for _ in 0..20_000 {
        let mut b = bytes.clone();
        for _ in 0..=seq.below(4) {
            let at = seq.below(b.len() as u32) as usize;
            b[at] = seq.next() as u8;
        }
        if let Ok(decoded) = decode_edits(&b) {
            assert_eq!(encode_edits(&decoded), b, "one encoding per list");
        }
    }
}

#[test]
fn raise_saturates_and_keeps_holes() {
    let mut field = HeightField::from_fn(3, 1, |x, _| match x {
        0 => None,
        1 => Some(2),
        _ => Some(65_000),
    });
    let all = EditShape::Rect { rect: [0, 0, 3, 1] };
    VoxelEdit {
        shape: all,
        op: EditOp::Raise(1_000),
    }
    .apply(&mut field);
    assert_eq!(
        [field.get(0, 0), field.get(1, 0), field.get(2, 0)],
        [None, Some(1_002), Some(u16::MAX)]
    );
    VoxelEdit {
        shape: all,
        op: EditOp::Raise(-2_000),
    }
    .apply(&mut field);
    assert_eq!(
        [field.get(0, 0), field.get(1, 0), field.get(2, 0)],
        [None, Some(0), Some(63_535)]
    );
}

#[test]
fn edits_outside_the_field_change_nothing() {
    let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
    chunks.next_rebuilds(u32::MAX, None);
    let before = chunks.clone();
    for shape in [
        EditShape::Pixel { x: 70, y: 0 },
        EditShape::Pixel {
            x: u32::MAX,
            y: u32::MAX,
        },
        EditShape::Rect {
            rect: [70, 45, 10, 10],
        },
        EditShape::Rect { rect: [3, 3, 0, 9] },
        EditShape::Disc {
            centre: [200, 200],
            radius: 20,
        },
    ] {
        let r = chunks.apply(&VoxelEdit {
            shape,
            op: EditOp::Set(Some(99)),
        });
        assert_eq!(r.changed, 0, "{shape:?}");
    }
    assert_eq!(chunks, before);
    // A disc that reaches in is clipped: radius 2 around (0, 0) touches 6 pixels in the field.
    let mut flat = VoxelChunks::new(HeightField::from_fn(8, 8, |_, _| Some(1)), 8).unwrap();
    let r = flat.apply(&VoxelEdit {
        shape: EditShape::Disc {
            centre: [0, 0],
            radius: 2,
        },
        op: EditOp::Set(Some(4)),
    });
    assert_eq!(r.changed, 6);
    // A whole disc of radius 2 is 13 pixels.
    let r = flat.apply(&VoxelEdit {
        shape: EditShape::Disc {
            centre: [4, 4],
            radius: 2,
        },
        op: EditOp::Set(Some(4)),
    });
    assert_eq!(r.changed, 13);
    // A disc as wide as u32 goes, centred far east on row 0, without overflowing: column 0 is
    // exactly the radius away on row 0 and just past it below, so 64 - 7 pixels change.
    let r = flat.apply(&VoxelEdit {
        shape: EditShape::Disc {
            centre: [u32::MAX, 0],
            radius: u32::MAX,
        },
        op: EditOp::Set(Some(9)),
    });
    assert_eq!(r.changed, 57);
}

#[test]
fn chunk_edits_do_not_depend_on_the_order_of_the_edits() {
    // Edits to separate pixels, in any order, give the same chunk edits.
    let mut seq = Seq(3);
    let mut list: Vec<VoxelEdit> = Vec::new();
    let mut used = std::collections::BTreeSet::new();
    while list.len() < 200 {
        let (x, y) = (seq.below(70), seq.below(45));
        if used.insert((x, y)) {
            list.push(VoxelEdit::set(x, y, Some(seq.below(20) as u16 + 10)));
        }
    }
    let state = |list: &[VoxelEdit]| {
        let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
        chunks.apply_all(list);
        chunks
            .edited_chunks()
            .map(|c| chunks.chunk_edits(c))
            .collect::<Vec<_>>()
    };
    let forward = state(&list);
    list.reverse();
    assert_eq!(state(&list), forward);
    assert_eq!(forward.iter().map(|e| e.columns.len()).sum::<usize>(), 200);
    for e in &forward {
        assert!(e.columns.windows(2).all(|w| w[0][0] < w[1][0]));
    }
    // And the value round-trips through reflection, as a cell delta holds it.
    let value = forward[0].to_value();
    assert_eq!(ChunkEdits::from_value(&value).unwrap(), forward[0]);
    assert_eq!(ChunkEdits::type_info().path, "euc_voxel::ChunkEdits");
}

#[test]
fn loading_chunk_edits_twice_is_loading_them_once() {
    let mut edited = VoxelChunks::new(ground(), 16).unwrap();
    edited.apply_all(&edits(21, 120, 70, 45));
    let saved: Vec<ChunkEdits> = edited
        .edited_chunks()
        .map(|c| edited.chunk_edits(c))
        .collect();
    assert!(saved.len() > 5);

    // A fresh field from the same base, loaded once and twice, matches the edited one.
    let mut loaded = VoxelChunks::new(ground(), 16).unwrap();
    for _ in 0..2 {
        for e in &saved {
            loaded.load_chunk_edits(e).unwrap();
        }
    }
    assert_eq!(loaded.field(), edited.field());
    for c in loaded.chunks() {
        assert_eq!(loaded.chunk_edits(c), edited.chunk_edits(c));
        assert_eq!(loaded.chunk_bytes(c), edited.chunk_bytes(c));
    }
    // Loading an empty list puts a chunk back to its base.
    let c = loaded.edited_chunks().next().unwrap();
    loaded
        .load_chunk_edits(&ChunkEdits {
            chunk: [c.x as i32, c.y as i32],
            columns: Vec::new(),
            chunk_size: 16,
            ..Default::default()
        })
        .unwrap();
    let base = VoxelChunks::new(ground(), 16).unwrap();
    assert_eq!(loaded.chunk_bytes(c), base.chunk_bytes(c));
    assert!(loaded.chunk_edits(c).is_empty());
    // Bad lists are refused and change nothing.
    let before = loaded.clone();
    for bad in [
        ChunkEdits {
            chunk: [5, 0],
            columns: vec![],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [-1, 0],
            columns: vec![],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [0, 0],
            columns: vec![[3, 1], [2, 1]],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [0, 0],
            columns: vec![[256, 1]],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [4, 2],
            columns: vec![[6 * 13, 1]],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [0, 0],
            columns: vec![[0, -2]],
            chunk_size: 16,
            ..Default::default()
        },
        ChunkEdits {
            chunk: [0, 0],
            columns: vec![[0, 65_536]],
            chunk_size: 16,
            ..Default::default()
        },
    ] {
        assert!(loaded.load_chunk_edits(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(loaded, before);
}

#[test]
fn an_edit_put_back_leaves_no_chunk_edits() {
    let mut chunks = VoxelChunks::new(ground(), 16).unwrap();
    let old = chunks.field().get(20, 20);
    chunks.apply(&VoxelEdit::set(20, 20, Some(77)));
    chunks.apply(&VoxelEdit::set(20, 20, None));
    assert_eq!(chunks.edited_chunks().count(), 1);
    chunks.apply(&VoxelEdit::set(20, 20, old));
    assert_eq!(chunks.edited_chunks().count(), 0);
    assert!(chunks.chunk_edits(ChunkCoord::new(1, 1)).is_empty());
}

#[test]
fn chunk_settings_apply() {
    let mut p = ChunkParams::default();
    assert_eq!(
        (p.chunk_size, p.rebuild_columns),
        (32, 4096),
        "the settings' defaults"
    );
    assert!(p.apply_setting(CHUNK_SIZE, &SettingValue::Int(64)));
    assert!(p.apply_setting(REBUILD_COLUMNS, &SettingValue::Int(10_000)));
    assert_eq!((p.chunk_size, p.rebuild_columns), (64, 10_000));
    for (key, value) in [
        (CHUNK_SIZE, SettingValue::Int(7)),
        (CHUNK_SIZE, SettingValue::Int(257)),
        (REBUILD_COLUMNS, SettingValue::Int(63)),
        (REBUILD_COLUMNS, SettingValue::Int((1 << 20) + 1)),
        (CHUNK_SIZE, SettingValue::Bool(true)),
        ("voxel.other", SettingValue::Int(32)),
    ] {
        assert!(!p.apply_setting(key, &value), "{key} {value:?}");
    }
    assert_eq!((p.chunk_size, p.rebuild_columns), (64, 10_000));
    assert!(VoxelChunks::new(ground(), 0).is_err());
}

/// A 128 by 128 field.
fn sized_base() -> HeightField {
    HeightField::from_fn(128, 128, |x, y| Some(((x / 3 + y / 7) % 6) as u16 + 1))
}

/// [`sized_base`] cut at `size`, with a few edits.
fn sized_edits(size: u32) -> VoxelChunks {
    let mut chunks = VoxelChunks::new(sized_base(), size).unwrap();
    chunks.apply_all(&[
        VoxelEdit::set(70, 70, Some(40)),
        VoxelEdit::set(40, 90, None),
        VoxelEdit::set(100, 10, Some(3)),
    ]);
    chunks
}

#[test]
fn chunk_edits_saved_at_one_size_are_refused_at_another() {
    // VOX-11: a save made at 32 does not land on other pixels at 64.
    let at32 = sized_edits(32);
    let saved: Vec<ChunkEdits> = at32.edited_chunks().map(|c| at32.chunk_edits(c)).collect();
    assert!(saved.iter().all(|e| e.chunk_size == 32));
    let mut at64 = VoxelChunks::new(sized_base(), 64).unwrap();
    let before = at64.clone();
    for e in &saved {
        let err = at64.load_chunk_edits(e).unwrap_err();
        assert!(
            matches!(
                err,
                VoxelError::ChunkSize {
                    saved: 32,
                    current: 64,
                    recorded: true,
                    ..
                }
            ),
            "{err:?}"
        );
        let text = err.to_string();
        assert!(text.contains("32") && text.contains("64"), "{text}");
    }
    assert_eq!(at64, before);

    // At the same size the edits round-trip, through reflection as a save holds them, onto the
    // same pixels, and give the same value back.
    let mut again = VoxelChunks::new(sized_base(), 32).unwrap();
    for e in &saved {
        let back = ChunkEdits::from_value(&e.to_value()).unwrap();
        assert_eq!(&back, e);
        again.load_chunk_edits(&back).unwrap();
    }
    assert_eq!(again.field(), at32.field());
    for c in at32.chunks() {
        assert_eq!(again.chunk_edits(c), at32.chunk_edits(c));
    }
    // An unedited chunk records no size, so a cooked chunk is the same value at every size.
    assert_eq!(at32.chunk_edits(ChunkCoord::new(0, 0)).chunk_size, 0);
    assert_eq!(
        at32.chunk_edits(ChunkCoord::new(0, 0)),
        before.chunk_edits(ChunkCoord::new(0, 0))
    );
    // A negative size is refused, not taken as unrecorded.
    let mut bad = saved[0].clone();
    bad.chunk_size = -32;
    assert!(matches!(
        again.load_chunk_edits(&bad),
        Err(VoxelError::Params(_))
    ));
}

#[test]
fn chunk_edits_that_record_no_size_load_only_at_the_old_default() {
    // A value written before VOX-11 has no `chunk_size` field; its edits were taken at 32.
    let at32 = sized_edits(32);
    let c = at32.edited_chunks().next().unwrap();
    let old = match at32.chunk_edits(c).to_value() {
        Value::Struct { name, fields } => Value::Struct {
            name,
            fields: fields
                .into_iter()
                .filter(|(n, _)| n != "chunk_size")
                .collect(),
        },
        other => panic!("{other:?}"),
    };
    let old = ChunkEdits::from_value(&old).unwrap();
    assert_eq!(old.chunk_size, 0);
    assert_eq!(old.saved_chunk_size(), Ok(Some(UNRECORDED_CHUNK_SIZE)));
    let base = sized_base;
    // At the old default it loads as before.
    let mut same = VoxelChunks::new(base(), 32).unwrap();
    same.load_chunk_edits(&old).unwrap();
    assert_eq!(same.chunk_bytes(c), at32.chunk_bytes(c));
    // At any other size it is refused, since it cannot be told from a save made at that size.
    for size in [16, 64] {
        let mut other = VoxelChunks::new(base(), size).unwrap();
        let err = other.load_chunk_edits(&old).unwrap_err();
        assert!(
            matches!(
                err,
                VoxelError::ChunkSize {
                    saved: 32,
                    recorded: false,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("not recorded"), "{err}");
    }
    // Nothing to lay on, recorded size or not, loads at any size: it puts the chunk back to its
    // base, which holds nothing that depends on the size.
    let mut other = VoxelChunks::new(base(), 16).unwrap();
    let empty = ChunkEdits {
        chunk: [1, 1],
        ..Default::default()
    };
    assert_eq!(empty.saved_chunk_size(), Ok(None));
    other.load_chunk_edits(&empty).unwrap();
}
