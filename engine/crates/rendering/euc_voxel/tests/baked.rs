//! VOX-06's gates on the baked field (`MVXB`): a baked field is exactly what the chunks build at
//! run time, loads with nothing to rebuild and edits as a built one, has one byte encoding that
//! the reader checks without panicking, and does not depend on where its chunks were built. A
//! server's read of the base (VOX-08c, `BakedBase`) gives the field and texels a client decodes.

use std::collections::BTreeMap;

use euc_renderer::MeshData;
use euc_voxel::{
    bake_field, Atlas, BakedBase, BakedVoxels, ChunkCoord, ChunkLodAtlas, ChunkLods, ChunkMeshing,
    EditOp, EditShape, HeightField, PixelImage, VoxelChunks, VoxelEdit, VoxelError, VoxelParams,
    BAKED_VERSION,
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

fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Uneven ground with holes and steps, 70 by 45: with 16-pixel chunks the east column is 6 wide
/// (one level) and the south row 13 tall (none).
fn ground(w: u32, h: u32) -> HeightField {
    HeightField::from_fn(w, h, |x, y| {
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

/// A different texel for every pixel.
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

type Build<'a> = dyn Fn(&ChunkCoord) -> Result<ChunkLods, VoxelError> + Sync + 'a;

fn serial(items: &[ChunkCoord], f: &Build<'_>) -> Vec<Result<ChunkLods, VoxelError>> {
    items.iter().map(f).collect()
}

fn bake(w: u32, h: u32, size: u32, levels: u32) -> BakedVoxels {
    let rgba = colours(w, h);
    let image = PixelImage::new(w, h, &rgba).unwrap();
    bake_field(ground(w, h), &image, size, levels, &params(), serial).unwrap()
}

/// What a game builds at run time without a bake: chunks holding the texels, an atlas of the
/// field's image and blank level images, every chunk rebuilt.
fn built(
    w: u32,
    h: u32,
    size: u32,
    levels: u32,
) -> (
    VoxelChunks,
    Atlas,
    ChunkLodAtlas,
    BTreeMap<ChunkCoord, ChunkLods>,
) {
    let rgba = colours(w, h);
    let image = PixelImage::new(w, h, &rgba).unwrap();
    let mut chunks = VoxelChunks::with_lods(ground(w, h), size, levels)
        .unwrap()
        .with_texels(&image)
        .unwrap();
    let sizes = chunks.lod_image_sizes();
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; *w as usize * *h as usize * 4])
        .collect();
    let mut images = vec![image];
    for ([w, h], b) in sizes.iter().zip(&blanks) {
        images.push(PixelImage::new(*w, *h, b).unwrap());
    }
    let (mut atlas, uvs) = Atlas::pack(&images).unwrap();
    let ids: Vec<usize> = (1..images.len()).collect();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &ids, &chunks).unwrap();
    let mut out = BTreeMap::new();
    drain(&mut chunks, &mut atlas, &lods, &mut out);
    (chunks, atlas, lods, out)
}

fn drain(
    chunks: &mut VoxelChunks,
    atlas: &mut Atlas,
    lods: &ChunkLodAtlas,
    out: &mut BTreeMap<ChunkCoord, ChunkLods>,
) {
    while chunks.dirty_count() > 0 {
        for c in chunks
            .rebuild_lods(4096, Some([20, 20]), atlas, lods, &params())
            .unwrap()
            .chunks
        {
            out.insert(c.chunk, c);
        }
    }
}

/// The parts of a chunk's levels a baked file keeps.
fn meshes(c: &ChunkLods) -> (Vec<MeshData>, Vec<u32>) {
    (
        c.meshes.clone(),
        c.errors.iter().map(|e| e.to_bits()).collect(),
    )
}

fn random_edit(seq: &mut Seq, w: u32, h: u32) -> VoxelEdit {
    let shape = match seq.below(3) {
        0 => EditShape::Pixel {
            x: seq.below(w + 4),
            y: seq.below(h + 4),
        },
        1 => EditShape::Rect {
            rect: [seq.below(w), seq.below(h), seq.below(9), seq.below(9)],
        },
        _ => EditShape::Disc {
            centre: [seq.below(w), seq.below(h)],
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
fn baked_chunks_are_what_the_chunks_build() {
    for levels in 0..=3 {
        let baked = bake(70, 45, 16, levels);
        let (chunks, atlas, _, built) = built(70, 45, 16, levels);
        assert_eq!(baked.atlas, atlas, "{levels} levels: atlas");
        assert_eq!(baked.chunks.len(), chunks.chunks().count());
        assert_eq!(baked.chunk_size, 16);
        assert_eq!(baked.lod_levels, levels);
        for c in &baked.chunks {
            assert!(c.texels.is_empty() && c.fine.is_none());
            assert_eq!(
                meshes(c),
                meshes(&built[&c.chunk]),
                "{levels}: {:?}",
                c.chunk
            );
        }
        // The ragged east column keeps one level at most, the south row none.
        let east = &baked.chunks[4];
        assert_eq!(east.chunk, ChunkCoord::new(4, 0));
        assert!(east.meshes.len() <= 2.min(1 + levels as usize));
        assert_eq!(
            baked.chunks[10].meshes.len(),
            1,
            "a 13-pixel-tall chunk has no level"
        );
    }
}

#[test]
fn a_baked_field_loads_clean_and_edits_as_a_built_one() {
    let baked = BakedVoxels::decode(&bake(70, 45, 16, 2).encode().unwrap()).unwrap();
    let mut loaded = baked.chunks().unwrap();
    assert_eq!(loaded.dirty_count(), 0, "nothing to rebuild after a load");
    let lods_loaded = baked.lod_atlas(&loaded).unwrap();
    assert_eq!(lods_loaded.field_image(), Some(0));
    let mut atlas_loaded = baked.atlas.clone();
    let mut out_loaded: BTreeMap<ChunkCoord, ChunkLods> =
        baked.chunks.iter().map(|c| (c.chunk, c.clone())).collect();

    let (mut built, mut atlas_built, lods_built, mut out_built) = built(70, 45, 16, 2);
    assert_eq!(loaded, built, "the same chunks, heights and texels");

    let mut seq = Seq(6);
    for round in 0..20 {
        for _ in 0..12 {
            let edit = random_edit(&mut seq, 70, 45);
            assert_eq!(loaded.apply(&edit), built.apply(&edit));
        }
        drain(
            &mut loaded,
            &mut atlas_loaded,
            &lods_loaded,
            &mut out_loaded,
        );
        drain(&mut built, &mut atlas_built, &lods_built, &mut out_built);
        assert_eq!(atlas_loaded, atlas_built, "round {round}");
    }
    for c in loaded.chunks() {
        assert_eq!(meshes(&out_loaded[&c]), meshes(&out_built[&c]), "{c:?}");
        assert_eq!(loaded.chunk_edits(c), built.chunk_edits(c), "{c:?}");
    }
    assert!(loaded.edited_chunks().count() > 0);
}

#[test]
fn baked_bytes_round_trip() {
    for (w, h, size, levels) in [(70, 45, 16, 2), (8, 8, 8, 3), (1, 1, 1, 0), (33, 17, 4, 1)] {
        let baked = bake(w, h, size, levels);
        let bytes = baked.encode().unwrap();
        assert_eq!(&bytes[..4], b"MVXB");
        assert_eq!(
            u16::from_le_bytes([bytes[4], bytes[5]]),
            BAKED_VERSION,
            "version"
        );
        let back = BakedVoxels::decode(&bytes).unwrap();
        assert_eq!(back, baked);
        assert_eq!(back.encode().unwrap(), bytes);
    }
}

#[test]
fn the_map_order_does_not_change_the_bytes() {
    let rgba = colours(70, 45);
    let image = PixelImage::new(70, 45, &rgba).unwrap();
    let serial = bake(70, 45, 16, 2).encode().unwrap();
    let reversed = bake_field(ground(70, 45), &image, 16, 2, &params(), |items, f| {
        let mut out: Vec<_> = items.iter().rev().map(f).collect();
        out.reverse();
        out
    })
    .unwrap();
    assert_eq!(reversed.encode().unwrap(), serial);
    let threads = bake_field(ground(70, 45), &image, 16, 2, &params(), |items, f| {
        std::thread::scope(|s| {
            let parts: Vec<_> = items
                .chunks(3)
                .map(|part| s.spawn(move || part.iter().map(f).collect::<Vec<_>>()))
                .collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        })
    })
    .unwrap();
    assert_eq!(threads.encode().unwrap(), serial);
    // A map that drops or reorders chunks is an error, not a wrong file.
    let dropped = bake_field(ground(70, 45), &image, 16, 2, &params(), |items, f| {
        items.iter().skip(1).map(f).collect()
    });
    assert!(dropped.is_err());
    let swapped = bake_field(ground(70, 45), &image, 16, 2, &params(), |items, f| {
        let mut out: Vec<_> = items.iter().map(f).collect();
        out.swap(0, 1);
        out
    });
    assert!(swapped.is_err());
}

#[test]
fn damaged_baked_bytes_never_panic_the_reader() {
    // Small, so every truncation is tried: one 4-pixel chunk with two levels.
    let bytes = bake(4, 4, 4, 2).encode().unwrap();
    for n in 0..bytes.len() {
        assert!(
            BakedVoxels::decode(&bytes[..n]).is_err(),
            "truncated at {n}"
        );
    }
    let mut seq = Seq(11);
    let mut decoded = 0;
    for _ in 0..20_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + seq.below(3) {
            let at = seq.below(damaged.len() as u32) as usize;
            damaged[at] = seq.next() as u8;
        }
        if let Ok(back) = BakedVoxels::decode(&damaged) {
            decoded += 1;
            assert_eq!(back.encode().unwrap(), damaged, "one encoding");
        }
    }
    assert!(decoded > 0, "some damage lands in texels and still decodes");
}

#[test]
fn the_reader_refuses_what_the_writer_never_writes() {
    let baked = bake(20, 12, 8, 2);
    let bytes = baked.encode().unwrap();
    let refused = |what: &str, edit: &dyn Fn(&mut Vec<u8>)| {
        let mut b = bytes.clone();
        edit(&mut b);
        assert!(BakedVoxels::decode(&b).is_err(), "{what}");
    };
    refused("magic", &|b| b[0] = b'X');
    refused("version", &|b| b[4] = 2);
    refused("reserved flag", &|b| b[6] |= 4);
    refused("chunk size the levels do not divide", &|b| b[16] = 6);
    refused("too many levels", &|b| b[20] = 4);
    refused("a non-finite voxel size", &|b| {
        b[24..28].copy_from_slice(&f32::NAN.to_bits().to_le_bytes())
    });
    refused("trailing byte", &|b| b.push(0));
    // A hole with a height: the first hole's height becomes 1.
    let first_hole = (0..20 * 12)
        .find(|&i| {
            baked
                .field
                .get(i64::from(i % 20), i64::from(i / 20))
                .is_none()
        })
        .unwrap() as usize;
    refused("a hole with a height", &|b| b[32 + 2 * first_hole] = 1);
    // Spare hole bits: 240 pixels fill 30 bytes exactly, so use a field that does not.
    let odd = bake(5, 3, 1, 0);
    let mut b = odd.encode().unwrap();
    let holes_end = 32 + 2 * 15 + 2;
    b[holes_end - 1] |= 0x80;
    assert!(BakedVoxels::decode(&b).is_err(), "spare hole bits");

    // The writer refuses what the reader would.
    let mut coloured = baked.clone();
    coloured.chunks[0].meshes[0].colors =
        vec![[1.0; 4]; coloured.chunks[0].meshes[0].positions.len()];
    assert!(coloured.encode().is_err(), "vertex colours");
    let mut short = baked.clone();
    short.chunks.pop();
    assert!(short.encode().is_err(), "a missing chunk");
    let mut bad_index = baked.clone();
    let n = bad_index.chunks[0].meshes[0].positions.len() as u32;
    bad_index.chunks[0].meshes[0].indices[0] = n;
    assert!(bad_index.encode().is_err(), "an index past the mesh");
}

#[test]
fn the_same_field_gives_the_same_bytes() {
    let bytes = bake(70, 45, 16, 2).encode().unwrap();
    assert_eq!(
        (bytes.len(), fnv(&bytes)),
        (GOLDEN_LEN, GOLDEN_BYTES),
        "taken on x86-64 Linux; another platform must match"
    );
}

const GOLDEN_LEN: usize = 786_841;
const GOLDEN_BYTES: u64 = 0x0b64_48b3_56f7_ff09;

#[test]
fn a_servers_read_of_the_base_matches_the_clients_decode() {
    for (w, h, size, levels) in [(70, 45, 16, 2), (8, 8, 8, 3), (1, 1, 1, 0), (33, 17, 4, 1)] {
        let bytes = bake(w, h, size, levels).encode().unwrap();
        let client = BakedVoxels::decode(&bytes).unwrap();
        let server = BakedBase::read(&bytes).unwrap();
        assert_eq!(server.field, client.field, "{w}x{h}");
        assert_eq!(server.chunk_size, client.chunk_size);
        assert_eq!(server.lod_levels, client.lod_levels);
        assert_eq!(
            (
                server.voxel_size,
                server.step,
                server.bottom,
                server.merge_faces
            ),
            (
                client.params.voxel_size,
                client.params.step,
                client.params.bottom,
                client.params.merge_faces
            )
        );
        assert_eq!(server.texels, client.atlas.texels(client.atlas.rects[0]));
        assert_eq!(
            server.chunks().unwrap(),
            client.chunks().unwrap(),
            "{w}x{h}"
        );
    }
}

#[test]
fn damaged_baked_bytes_never_panic_the_servers_read() {
    let bytes = bake(4, 4, 4, 2).encode().unwrap();
    // The base ends where the chunk count starts: every shorter cut is refused.
    let base_end = bytes.len()
        - BakedVoxels::decode(&bytes)
            .unwrap()
            .chunks
            .iter()
            .map(|c| {
                1 + c
                    .meshes
                    .iter()
                    .map(|m| 12 + 32 * m.positions.len() + 4 * m.indices.len())
                    .sum::<usize>()
            })
            .sum::<usize>()
        - 4;
    for n in 0..base_end {
        assert!(BakedBase::read(&bytes[..n]).is_err(), "truncated at {n}");
    }
    assert!(
        BakedBase::read(&bytes[..base_end]).is_ok(),
        "the base alone"
    );
    let mut seq = Seq(12);
    for _ in 0..20_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + seq.below(3) {
            let at = seq.below(damaged.len() as u32) as usize;
            damaged[at] = seq.next() as u8;
        }
        // Whatever the client decodes, the server reads the same base from.
        if let (Ok(client), Ok(server)) = (BakedVoxels::decode(&damaged), BakedBase::read(&damaged))
        {
            assert_eq!(server.field, client.field);
            assert_eq!(server.texels, client.atlas.texels(client.atlas.rects[0]));
        } else if BakedVoxels::decode(&damaged).is_ok() {
            panic!("the client decodes a file whose base the server refuses");
        }
    }
}
