//! `bench_tile_activation`: one cell's terrain tile through its payload kind, from bytes to
//! a resident tile of the world's `Terrain` and out again (TERR-02), with its collider made on
//! the spot, put in physics and taken out (TERR-03): a game does that part on a job, so the
//! number is more than its tick thread pays. The terrain spec's budget is 0.15 ms a cell (hard
//! limit 0.3 ms), which PHYS-85 is to meet; the perf gate judges the samples this records. Run it
//! by hand optimised:
//! `cargo test --release -p euc_terrain --test bench_activation -- --ignored --nocapture`.

use std::time::Instant;

use euc_ecs::{World, WorldDesc};
use euc_math::{OctNormal16, Rng, StreamId, Vec3};
use euc_physics::{PhysicsMaterialId, PhysicsWorld, PhysicsWorldDesc, SimJobs};
use euc_terrain::{
    HeightfieldTile, StreamedGround, Terrain, TerrainColliders, TerrainLayerId, TerrainTileKind,
    TileParts, HERO_TILE_RESOLUTION, TILE_RESOLUTION,
};
use euc_world::{CellId, CellPayloadKind, GridDesc};

fn cell() -> CellId {
    CellId::new(0, 500, 500, 0).unwrap()
}

fn payload(resolution: u16) -> Vec<u8> {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_tile_activation"));
    let n = usize::from(resolution);
    HeightfieldTile::new(TileParts {
        cell: cell(),
        resolution,
        spacing_m: 128.0 / (n - 1) as f32,
        height_scale_log2: -9,
        height_offset_steps: 0,
        heights: (0..n * n).map(|_| rng.next_u32() as u16).collect(),
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: (0..2 * n * n)
            .map(|_| rng.next_u32().to_le_bytes())
            .collect(),
        layer_ids: (0..8).map(TerrainLayerId).collect(),
        holes: vec![0; (n - 1) * (n - 1) / 8],
        quad_material: (0..(n - 1) * (n - 1))
            .map(|_| (rng.next_u32() % 8) as u8)
            .collect(),
    })
    .unwrap()
    .encode()
}

/// The kind with a material for every layer, and a world with physics and no job pool.
fn setup() -> (TerrainTileKind, World) {
    let colliders = (0..8).fold(TerrainColliders::new(), |c, i| {
        c.with_material(TerrainLayerId(i), PhysicsMaterialId(i))
    });
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap());
    let kind = TerrainTileKind::tiles(GridDesc::default()).with_colliders(colliders);
    (kind, world)
}

/// Loads, activates, deactivates and unloads the cell once.
fn cycle(kind: &mut TerrainTileKind, world: &mut World, bytes: &[u8]) -> usize {
    kind.on_loaded(cell(), None, bytes, world).unwrap();
    kind.on_activate(cell(), world);
    let ground = world.resource::<StreamedGround>();
    assert!(ground.is_some_and(|g| g.batch(cell()).is_some()));
    let resident = world.resource::<Terrain>().map_or(0, Terrain::tile_count);
    kind.on_deactivate(cell(), world);
    kind.on_unloaded(cell(), world);
    resident
}

#[test]
fn the_bench_cycle_makes_the_tile_resident_and_takes_it_out() {
    let (mut kind, mut world) = setup();
    assert_eq!(cycle(&mut kind, &mut world, &payload(TILE_RESOLUTION)), 1);
    assert_eq!(world.resource::<Terrain>().unwrap().tile_count(), 0);
    assert_eq!(kind.staged(), 0);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
// A bench measures wall time.
#[allow(clippy::disallowed_methods)]
fn bench_tile_activation() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut kind, mut world) = setup();
    let bytes = payload(TILE_RESOLUTION);
    euc_verify_harness::bench::measure("euc_terrain::bench_tile_activation", || {
        cycle(&mut kind, &mut world, &bytes)
    });
    // What the thread that ticks pays of it in a game, whose workers make the collider. Printed
    // for the record: the row is the whole.
    let bytes = payload(TILE_RESOLUTION);
    let (mut kind, mut world) = setup();
    world.insert_resource(SimJobs::new(2));
    let (mut load, mut live) = (Vec::new(), Vec::new());
    for _ in 0..41 {
        let started = Instant::now();
        kind.on_loaded(cell(), None, &bytes, &mut world).unwrap();
        load.push(started.elapsed());
        while !kind.staged_ready(cell(), None, &mut world).unwrap() {
            std::thread::yield_now();
        }
        let started = Instant::now();
        kind.on_activate(cell(), &mut world);
        kind.on_deactivate(cell(), &mut world);
        kind.on_unloaded(cell(), &mut world);
        live.push(started.elapsed());
    }
    load.sort();
    live.sort();
    let (load, live) = (load[20], live[20]);
    println!("with 2 workers, the tick thread: load {load:?}, activate to unload {live:?}");
    // No budget row covers a hero tile: its time, all on the spot, is printed for the record.
    let (mut kind, mut world) = setup();
    let hero = payload(HERO_TILE_RESOLUTION);
    let started = Instant::now();
    for _ in 0..20 {
        cycle(&mut kind, &mut world, &hero);
    }
    println!("a hero tile: {:?}", started.elapsed() / 20);
}
