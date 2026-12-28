//! What the collider tests share: a world with physics, and tiles made from a height function.
#![allow(dead_code)]

use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RayHit, RegionGrid, SimJobs};
use euc_terrain::{HeightfieldTile, TerrainLayerId, TileParts};
use euc_world::{CellId, CellPayloadKind, GridDesc};

/// 128 m leaves, 524 km across, so 150 km out is inside.
pub fn grid() -> GridDesc {
    GridDesc::new(128.0, 8, 12, 64.0).unwrap()
}

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The leaf cell `dx`, `dz` cells on from the one 150 km out on both axes.
pub fn cell(dx: u32, dz: u32) -> CellId {
    let at = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 0, &grid());
    CellId::new(0, at.x() + dx, at.y() + dz, 0).unwrap()
}

/// The corner of a cell that its tile's sample (0, 0) is at.
pub fn corner(c: CellId) -> DVec3 {
    c.bounds(&grid()).min.0
}

/// A world with physics on 2,048 m regions of whole cells, and `workers` job threads.
pub fn world(workers: usize, desc: PhysicsWorldDesc) -> World {
    let mut anchor = grid().world_bounds().min;
    anchor.0.y = 0.0;
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(
        PhysicsWorld::new(PhysicsWorldDesc {
            regions: Some(RegionGrid::new(anchor, 2_048.0).unwrap()),
            deterministic: true,
            ..desc
        })
        .unwrap(),
    );
    world.insert_resource(SimJobs::new(workers));
    world
}

/// The parts of a bare tile of `resolution` samples a side, whose height at sample `(i, j)` is
/// `steps(i, j)` steps of `2^scale` m over `offset` steps.
pub fn parts(
    c: CellId,
    resolution: u16,
    scale: i8,
    offset: i32,
    steps: impl Fn(usize, usize) -> u16,
) -> TileParts {
    let n = usize::from(resolution);
    let q = n - 1;
    TileParts {
        cell: c,
        resolution,
        spacing_m: 128.0 / q as f32,
        height_scale_log2: scale,
        height_offset_steps: offset,
        heights: (0..n * n).map(|at| steps(at % n, at / n)).collect(),
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: vec![[0; 4]; 2 * n * n],
        layer_ids: vec![TerrainLayerId(0)],
        holes: vec![0; q * q / 8],
        quad_material: vec![0; q * q],
    }
}

/// Loads and activates a tile through its kind, as a cell of its own does.
pub fn put(kind: &mut impl CellPayloadKind, world: &mut World, tile: &HeightfieldTile) {
    kind.on_loaded(tile.cell(), None, &tile.encode(), world)
        .unwrap();
    while !kind.staged_ready(tile.cell(), None, world).unwrap() {
        std::thread::yield_now();
    }
    kind.on_activate(tile.cell(), world);
}

pub fn physics(world: &World) -> &PhysicsWorld {
    world.resource::<PhysicsWorld>().unwrap()
}

/// What a ray straight down from 200 m up meets.
pub fn down(world: &World, x: f64, z: f64) -> Option<RayHit> {
    let ray = Ray::new(wp(x, 200.0, z), Vec3::new(0.0, -1.0, 0.0), 500.0);
    physics(world)
        .query()
        .raycast(&ray, &QueryFilter::default())
}
