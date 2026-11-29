//! `bench_voxel_rebuild_frame` and `bench_voxel_chunk_rebuild_32`: the CPU cost of meshing
//! edited chunks again (VOX-05). A frame's default budget (`voxel.rebuild_columns`, 4,096
//! columns) is four 32 × 32 chunks; the voxel spec's budgets hold both rows, and the perf gate
//! judges the samples these record. `bench_voxel_rebuild_frame_lods` is the same frame with
//! VOX-07's two levels per chunk: every level of each chunk taken, and its texels written into
//! the atlas (three chunks, as the default budget charges every level).
//! `bench_voxel_paint_frame` is VOX-09's frame of texel edits: four 32 × 32 chunks scorched,
//! each charged its pixels, their fine texels and both levels' averages rewritten without
//! meshing. Run them by hand
//! optimised:
//! `cargo test --release -p euc_voxel --test bench_rebuild -- --ignored --nocapture`.

use euc_voxel::{
    Atlas, ChunkCoord, ChunkLodAtlas, ChunkMeshing, ChunkParams, HeightField, PixelImage, UvMap,
    VoxelChunks, VoxelEdit, VoxelParams,
};

/// Uneven ground: a height per pixel from a hash in four levels, terraces, and a ditch of
/// holes. The worst case for merging is one height per pixel; this is rougher than most maps.
fn ground() -> VoxelChunks {
    VoxelChunks::new(rough(), ChunkParams::default().chunk_size).unwrap()
}

fn rough() -> HeightField {
    HeightField::from_fn(256, 256, |x, y| {
        let n = x
            .wrapping_mul(374_761_393)
            .wrapping_add(y.wrapping_mul(668_265_263));
        let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
        let n = n ^ (n >> 16);
        if x % 40 == 17 {
            None
        } else {
            Some(((x / 8 + y / 6) % 6) as u16 + u16::from(n % 5 == 0))
        }
    })
}

/// The same ground with the default levels, its texels and level images in one atlas.
fn ground_with_lods() -> (VoxelChunks, Atlas, ChunkLodAtlas) {
    let chunks = VoxelChunks::from_params(rough(), &ChunkParams::default()).unwrap();
    let fine: Vec<u8> = (0..256u32 * 256)
        .flat_map(|i| [(i % 251) as u8, (i / 256) as u8, 40, 255])
        .collect();
    let sizes = chunks.lod_image_sizes();
    let blanks: Vec<Vec<u8>> = sizes
        .iter()
        .map(|[w, h]| vec![0; (*w * *h * 4) as usize])
        .collect();
    let mut images = vec![PixelImage::new(256, 256, &fine).unwrap()];
    for ([w, h], b) in sizes.iter().zip(&blanks) {
        images.push(PixelImage::new(*w, *h, b).unwrap());
    }
    let (atlas, uvs) = Atlas::pack(&images).unwrap();
    let lods = ChunkLodAtlas::new(&atlas, uvs[0], &[1, 2], &chunks).unwrap();
    (chunks, atlas, lods)
}

fn params() -> VoxelParams {
    VoxelParams {
        bottom: true,
        ..VoxelParams::default()
    }
}

/// Four chunks around (100, 100) dirtied by one dig.
fn dig(chunks: &mut VoxelChunks, round: u16) {
    chunks.apply(&VoxelEdit {
        shape: euc_voxel::EditShape::Disc {
            centre: [96, 96],
            radius: 5,
        },
        op: euc_voxel::EditOp::Set(Some(round % 3)),
    });
}

#[test]
fn the_bench_rebuilds_four_chunks_a_frame() {
    let mut chunks = ground();
    let uv = UvMap::whole(256, 256);
    while chunks.dirty_count() > 0 {
        chunks.rebuild(u32::MAX, None, &uv, &params()).unwrap();
    }
    dig(&mut chunks, 1);
    assert_eq!(chunks.dirty_count(), 4);
    let budget = ChunkParams::default().rebuild_columns;
    let built = chunks
        .rebuild(budget, Some([96, 96]), &uv, &params())
        .unwrap();
    assert_eq!(built.len(), 4);
    assert!(built.iter().all(|(_, m)| !m.indices.is_empty()));
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_voxel_rebuild_frame() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut chunks = ground();
    let uv = UvMap::whole(256, 256);
    while chunks.dirty_count() > 0 {
        chunks.next_rebuilds(u32::MAX, None);
    }
    let budget = ChunkParams::default().rebuild_columns;
    let mut round = 0u16;
    euc_verify_harness::bench::measure("euc_voxel::bench_voxel_rebuild_frame", || {
        round = round.wrapping_add(1);
        dig(&mut chunks, round);
        let built = chunks
            .rebuild(budget, Some([96, 96]), &uv, &params())
            .unwrap();
        built.len()
    });
}

#[test]
fn the_lod_bench_rebuilds_three_chunks_a_frame() {
    let (mut chunks, mut atlas, lods) = ground_with_lods();
    while chunks.dirty_count() > 0 {
        chunks
            .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params())
            .unwrap();
    }
    dig(&mut chunks, 1);
    assert_eq!(chunks.dirty_count(), 4, "closed chunks: the dig's own four");
    let budget = ChunkParams::default().rebuild_columns;
    let built = chunks
        .rebuild_lods(budget, Some([96, 96]), &mut atlas, &lods, &params())
        .unwrap();
    assert_eq!(built.chunks.len(), 3);
    assert!(built.chunks.iter().all(|c| c.meshes.len() == 3));
    assert_eq!(built.rects.len(), 6);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_voxel_rebuild_frame_lods() {
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut chunks, mut atlas, lods) = ground_with_lods();
    while chunks.dirty_count() > 0 {
        chunks.next_rebuilds(u32::MAX, None);
    }
    let budget = ChunkParams::default().rebuild_columns;
    let mut round = 0u16;
    euc_verify_harness::bench::measure("euc_voxel::bench_voxel_rebuild_frame_lods", || {
        round = round.wrapping_add(1);
        dig(&mut chunks, round);
        let built = chunks
            .rebuild_lods(budget, Some([96, 96]), &mut atlas, &lods, &params())
            .unwrap();
        // The fourth chunk waits a frame; take it too so every round starts alike.
        chunks.next_rebuilds(u32::MAX, None);
        built.chunks.len()
    });
}

/// The ground with its levels, holding its colours as texels, drained.
fn painted_ground() -> (VoxelChunks, Atlas, ChunkLodAtlas) {
    let (chunks, mut atlas, lods) = ground_with_lods();
    let rgba = atlas.texels(atlas.rects[0]);
    let mut chunks = chunks
        .with_texels(&PixelImage::new(256, 256, &rgba).unwrap())
        .unwrap();
    while chunks.dirty_count() > 0 {
        chunks
            .rebuild_lods(u32::MAX, None, &mut atlas, &lods, &params())
            .unwrap();
    }
    (chunks, atlas, lods)
}

/// A scorch mark over the four chunks around (96, 96), darker each round.
fn scorch(chunks: &mut VoxelChunks, round: u16) {
    chunks.apply(&VoxelEdit {
        shape: euc_voxel::EditShape::Disc {
            centre: [96, 96],
            radius: 12,
        },
        op: euc_voxel::EditOp::Blend([20, 16, 12, 40 + (round % 100) as u8]),
    });
}

#[test]
fn the_paint_bench_rewrites_four_chunks_a_frame() {
    let (mut chunks, mut atlas, lods) = painted_ground();
    scorch(&mut chunks, 1);
    assert_eq!(chunks.dirty_count(), 4);
    let budget = ChunkParams::default().rebuild_columns;
    let built = chunks
        .rebuild_lods(budget, Some([96, 96]), &mut atlas, &lods, &params())
        .unwrap();
    assert!(built.chunks.is_empty());
    assert_eq!(built.painted.len(), 4);
    assert_eq!(
        built.rects.len(),
        12,
        "fine texels and two levels per chunk"
    );
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_voxel_paint_frame() {
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut chunks, mut atlas, lods) = painted_ground();
    let budget = ChunkParams::default().rebuild_columns;
    let mut round = 0u16;
    euc_verify_harness::bench::measure("euc_voxel::bench_voxel_paint_frame", || {
        round = round.wrapping_add(1);
        scorch(&mut chunks, round);
        let built = chunks
            .rebuild_lods(budget, Some([96, 96]), &mut atlas, &lods, &params())
            .unwrap();
        built.painted.len()
    });
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_voxel_chunk_rebuild_32() {
    let _alone = euc_verify_harness::bench::exclusive();
    let chunks = ground();
    let uv = UvMap::whole(256, 256);
    euc_verify_harness::bench::measure("euc_voxel::bench_voxel_chunk_rebuild_32", || {
        chunks
            .chunk_mesh(ChunkCoord::new(3, 3), &uv, &params())
            .unwrap()
            .indices
            .len()
    });
}
