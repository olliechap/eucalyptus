//! `bench_tile_activation`: one cell's terrain tile through its payload kind, from bytes to
//! a resident tile of the world's `Terrain` and out again (TERR-02). The terrain spec's
//! budget is 0.15 ms a cell (hard limit 0.3 ms); the perf gate judges the samples this
//! records. Run it by hand optimised:
//! `cargo test --release -p euc_terrain --test bench_activation -- --ignored --nocapture`.

use euc_ecs::{World, WorldDesc};
use euc_math::{OctNormal16, Rng, StreamId, Vec3};
use euc_terrain::{HeightfieldTile, Terrain, TerrainLayerId, TerrainTileKind, TileParts};
use euc_world::{CellId, CellPayloadKind, GridDesc};

fn cell() -> CellId {
    CellId::new(0, 500, 500, 0).unwrap()
}

fn payload() -> Vec<u8> {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_tile_activation"));
    let n = 129usize;
    HeightfieldTile::new(TileParts {
        cell: cell(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -9,
        height_offset_steps: 0,
        heights: (0..n * n).map(|_| rng.next_u32() as u16).collect(),
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: (0..2 * n * n)
            .map(|_| rng.next_u32().to_le_bytes())
            .collect(),
        layer_ids: (0..8).map(TerrainLayerId).collect(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![3; 128 * 128],
    })
    .unwrap()
    .encode()
}

/// Loads, activates, deactivates and unloads the cell once.
fn cycle(kind: &mut TerrainTileKind, world: &mut World, bytes: &[u8]) -> usize {
    kind.on_loaded(cell(), None, bytes, world).unwrap();
    kind.on_activate(cell(), world);
    let resident = world.resource::<Terrain>().map_or(0, Terrain::tile_count);
    kind.on_deactivate(cell(), world);
    kind.on_unloaded(cell(), world);
    resident
}

#[test]
fn the_bench_cycle_makes_the_tile_resident_and_takes_it_out() {
    let mut kind = TerrainTileKind::tiles(GridDesc::default());
    let mut world = World::new(WorldDesc::default());
    assert_eq!(cycle(&mut kind, &mut world, &payload()), 1);
    assert_eq!(world.resource::<Terrain>().unwrap().tile_count(), 0);
    assert_eq!(kind.staged(), 0);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_tile_activation() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut kind = TerrainTileKind::tiles(GridDesc::default());
    let mut world = World::new(WorldDesc::default());
    let bytes = payload();
    euc_verify_harness::bench::measure("euc_terrain::bench_tile_activation", || {
        cycle(&mut kind, &mut world, &bytes)
    });
}
