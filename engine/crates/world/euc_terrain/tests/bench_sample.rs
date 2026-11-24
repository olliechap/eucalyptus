//! `bench_sample` and `bench_sample_batch`: `Terrain::sample` on a 16 × 16 cell terrain
//! (TERR-01). The terrain spec's budgets are 30 ns (hard limit 60 ns) for one sample and
//! 0.15 ms (hard limit 0.3 ms) for a batch of 10,000; the perf gate judges the samples these
//! record. Run them by hand optimised:
//! `cargo test --release -p euc_terrain --test bench_sample -- --ignored --nocapture`.

use euc_math::{DVec3, OctNormal16, Rng, StreamId, Vec3, WorldPos};
use euc_terrain::{
    HeightfieldTile, SamplePrecision, Terrain, TerrainLayerId, TerrainSample, TileParts,
};
use euc_world::{CellId, GridDesc};

const POINTS: usize = 10_000;

fn terrain() -> Terrain {
    let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let mut terrain = Terrain::new(grid);
    let mut rng = Rng::stream(1, StreamId::from_name("bench_sample"));
    let n = 129usize;
    for y in 0..16 {
        for x in 0..16 {
            let tile = HeightfieldTile::new(TileParts {
                cell: CellId::new(0, x, y, 0).unwrap(),
                resolution: 129,
                spacing_m: 1.0,
                height_scale_log2: -9,
                height_offset_steps: 0,
                heights: (0..n * n).map(|_| rng.next_u32() as u16).collect(),
                normals: vec![OctNormal16::encode(Vec3::Y); n * n],
                weights: vec![[0; 4]; 2 * n * n],
                layer_ids: vec![TerrainLayerId(0)],
                holes: vec![0; 128 * 128 / 8],
                quad_material: vec![0; 128 * 128],
            })
            .unwrap();
            terrain.insert_tile(tile).unwrap();
        }
    }
    terrain
}

/// A path across the world in steps of about a metre: what a cook, a tool or a query that
/// follows something asks for, one position at a time.
fn path_points() -> Vec<WorldPos> {
    let mut rng = Rng::stream(2, StreamId::from_name("bench_sample"));
    let (mut x, mut z) = (-1000.0, -1000.0);
    (0..POINTS)
        .map(|_| {
            x += rng.f64() * 0.4;
            z += rng.f64() * 0.4;
            WorldPos(DVec3::new(x, 0.0, z))
        })
        .collect()
}

/// A 100 × 100 block of positions a metre apart that straddles four tiles: what procedural
/// generation and tools ask for in one batch.
fn block_points() -> Vec<WorldPos> {
    let mut points = Vec::with_capacity(POINTS);
    for j in 0..100 {
        for i in 0..100 {
            points.push(WorldPos(DVec3::new(
                -50.25 + f64::from(i),
                0.0,
                78.5 + f64::from(j),
            )));
        }
    }
    points
}

#[test]
fn the_bench_points_all_land_on_tiles() {
    let terrain = terrain();
    for points in [path_points(), block_points()] {
        assert_eq!(points.len(), POINTS);
        let mut out = vec![TerrainSample::MISSING; POINTS];
        assert_eq!(terrain.sample_batch(&points, &mut out), POINTS);
        assert!(out.iter().all(|s| s.precision == SamplePrecision::Tile));
    }
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_sample() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let terrain = terrain();
    let points = path_points();
    // One sample is too short to time: time 10,000 and record the time of one.
    let per_batch_ms = euc_verify_harness::bench::measure("euc_terrain::sample_x10000", || {
        points
            .iter()
            .map(|p| terrain.sample(*p).height_m)
            .sum::<f64>()
    });
    let per_sample_ns: Vec<f64> = per_batch_ms
        .iter()
        .map(|ms| ms * 1.0e6 / POINTS as f64)
        .collect();
    euc_verify_harness::bench::record("euc_terrain::bench_sample", "ns", &per_sample_ns);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_sample_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let terrain = terrain();
    let points = block_points();
    let mut out = vec![TerrainSample::MISSING; POINTS];
    euc_verify_harness::bench::measure("euc_terrain::bench_sample_batch", || {
        terrain.sample_batch(&points, &mut out)
    });
}
