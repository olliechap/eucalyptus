//! `bench_voxel_rebuild_frame` and `bench_voxel_chunk_rebuild_32`: the CPU cost of meshing
//! edited chunks again (VOX-05). A frame's default budget (`voxel.rebuild_columns`, 4,096
//! columns) is four 32 × 32 chunks; the voxel spec's budgets hold both rows, and the perf gate
//! judges the samples these record. Run them by hand optimised:
//! `cargo test --release -p euc_voxel --test bench_rebuild -- --ignored --nocapture`.

use euc_voxel::{ChunkCoord, ChunkParams, HeightField, UvMap, VoxelChunks, VoxelEdit, VoxelParams};

/// Uneven ground: a height per pixel from a hash in four levels, terraces, and a ditch of
/// holes. The worst case for merging is one height per pixel; this is rougher than most maps.
fn ground() -> VoxelChunks {
    let field = HeightField::from_fn(256, 256, |x, y| {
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
    });
    VoxelChunks::new(field, ChunkParams::default().chunk_size).unwrap()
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
