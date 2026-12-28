//! TERR-03: a data layer's tile and its collider go in together, and one given up, overtaken or
//! refused leaves the ground as it was. On the kind itself, with a held job pool.

mod support;

use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use euc_ecs::World;
use euc_kernel::{JobDesc, TaskPriority};
use euc_memory::{MemTag, MemorySystem};
use euc_math::WorldPos;
use euc_physics::{PhysicsWorld, PhysicsWorldDesc, RegionGrid, SimJobs};
use euc_terrain::{
    HeightfieldTile, StreamedGround, Terrain, TerrainColliders, TerrainTileKind, TileParts,
};
use euc_world::{CellId, CellPayloadKind, DataLayerId, GridDesc, WorldError};
use support::{cell, corner, down, grid, parts, physics, put, world, wp};

const A: DataLayerId = DataLayerId(1);
const B: DataLayerId = DataLayerId(2);

/// The heap charge is the process's, so one test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A level tile at `metres`.
fn level(metres: i32) -> HeightfieldTile {
    HeightfieldTile::new(parts(cell(0, 0), 129, 0, metres, |_, _| 0)).unwrap()
}

/// Keeps both of a pool's workers busy until dropped.
fn hold(world: &World) -> [Sender<()>; 2] {
    let jobs = &world.resource::<SimJobs>().unwrap().0;
    let (started, up) = channel::<()>();
    let go = [(); 2].map(|()| {
        let (go, wait) = channel::<()>();
        let started = started.clone();
        let desc = JobDesc {
            name: "test.hold",
            priority: TaskPriority::High,
            tag: MemTag::Untagged,
        };
        let _ = jobs.spawn(desc, move || {
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        go
    });
    (0..2).for_each(|_| up.recv().unwrap());
    go
}

fn until_ready(kind: &mut TerrainTileKind, layer: DataLayerId, world: &mut World) {
    while !kind.staged_ready(cell(0, 0), Some(layer), world).unwrap() {
        std::thread::yield_now();
    }
}

/// A cell with a level tile at 5 m, live, and 2 workers.
fn live() -> (TerrainTileKind, World) {
    let mut kind = TerrainTileKind::tiles(grid()).with_colliders(TerrainColliders::new());
    let mut world = world(2, PhysicsWorldDesc::default());
    put(&mut kind, &mut world, &level(5));
    assert_eq!(ground(&world), 5.0);
    (kind, world)
}

/// The height of the ground, which `Terrain` and physics agree on, in one batch.
fn ground(world: &World) -> f64 {
    let at = corner(cell(0, 0));
    let (x, z) = (at.x + 60.3, at.z + 70.7);
    let hit = down(world, x, z).expect("ground to stand on");
    let terrain = world.resource::<Terrain>().unwrap();
    let height = terrain.sample(wp(x, 0.0, z)).height_m;
    assert!((hit.position.0.y - height).abs() < 1e-3);
    assert_eq!(physics(world).static_batches(), 1);
    height
}

#[test]
fn a_layer_given_up_before_it_goes_live_leaves_the_ground() {
    let _alone = alone();
    let (mut kind, mut world) = live();
    let c = cell(0, 0);
    let charge = || MemorySystem::reserved_bytes(MemTag::WorldTerrain);
    assert_eq!(charge(), level(5).heap_bytes());
    let go = hold(&world);
    kind.on_loaded(c, Some(A), &level(9).encode(), &mut world)
        .unwrap();
    assert!(!kind.staged_ready(c, Some(A), &mut world).unwrap());
    kind.on_layer_unloaded(c, A, &mut world);
    assert_eq!(kind.staged(), 0);
    drop(go);
    // Whatever goes live next, it is not the tile that was given up.
    kind.on_layer_activate(c, B, &mut world);
    kind.on_activate(c, &mut world);
    assert_eq!(ground(&world), 5.0);
    assert_eq!(charge(), level(5).heap_bytes());
    kind.on_deactivate(c, &mut world);
    kind.on_unloaded(c, &mut world);
    assert_eq!((charge(), physics(&world).static_batches()), (0, 0));
}

#[test]
fn one_layers_activation_does_not_take_anothers_tile() {
    let _alone = alone();
    let (mut kind, mut world) = live();
    let c = cell(0, 0);
    // B's tile is ready, and its entities are spawning when A's is loaded over it.
    kind.on_loaded(c, Some(B), &level(7).encode(), &mut world)
        .unwrap();
    until_ready(&mut kind, B, &mut world);
    let go = hold(&world);
    kind.on_loaded(c, Some(A), &level(9).encode(), &mut world)
        .unwrap();
    assert_eq!(ground(&world), 5.0);
    assert!(kind.staged_ready(c, Some(B), &mut world).unwrap());
    kind.on_layer_activate(c, B, &mut world);
    assert_eq!(ground(&world), 5.0);
    assert!(!kind.staged_ready(c, Some(A), &mut world).unwrap());
    drop(go);
    until_ready(&mut kind, A, &mut world);
    assert_eq!(ground(&world), 5.0);
    kind.on_layer_activate(c, A, &mut world);
    assert_eq!(ground(&world), 9.0);
    assert_eq!(world.resource::<StreamedGround>().unwrap().refused(), 0);
    kind.on_deactivate(c, &mut world);
    kind.on_unloaded(c, &mut world);
}

#[test]
fn a_tile_that_fails_to_load_leaves_no_batch() {
    let _alone = alone();
    let (mut kind, mut world) = live();
    let c = cell(0, 0);
    let gone = world.remove_resource::<PhysicsWorld>().unwrap();
    let err = kind
        .on_loaded(c, Some(A), &level(9).encode(), &mut world)
        .unwrap_err();
    assert!(err.to_string().contains("PhysicsWorld"), "{err}");
    world.insert_resource(gone);
    assert_eq!(kind.staged(), 0);
    kind.on_layer_activate(c, A, &mut world);
    assert_eq!(ground(&world), 5.0);
    let charge = MemorySystem::reserved_bytes(MemTag::WorldTerrain);
    assert_eq!(charge, level(5).heap_bytes());
    // The layer loads as usual the next time.
    kind.on_loaded(c, Some(A), &level(9).encode(), &mut world)
        .unwrap();
    until_ready(&mut kind, A, &mut world);
    kind.on_layer_activate(c, A, &mut world);
    assert_eq!(ground(&world), 9.0);
    kind.on_deactivate(c, &mut world);
    kind.on_unloaded(c, &mut world);
}

/// A physics world on regions of `size` metres from the corner of `grid`'s world.
fn regions(grid: &GridDesc, size: f64) -> PhysicsWorld {
    let min = grid.world_bounds().min.0;
    PhysicsWorld::new(PhysicsWorldDesc {
        regions: Some(RegionGrid::new(wp(min.x, 0.0, min.z), size).unwrap()),
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// Loads a tile whose collider cannot be made, and gives the error: the load's when the job is
/// done on the spot, and otherwise the wait's.
fn refused(
    kind: &mut TerrainTileKind,
    layer: Option<DataLayerId>,
    tile: &HeightfieldTile,
    world: &mut World,
) -> WorldError {
    let workers = world.resource::<SimJobs>().unwrap().0.worker_count();
    let loaded = kind.on_loaded(tile.cell(), layer, &tile.encode(), world);
    assert_eq!(loaded.is_ok(), workers > 0);
    if let Err(err) = loaded {
        return err;
    }
    loop {
        match kind.staged_ready(tile.cell(), layer, world) {
            Ok(false) => std::thread::yield_now(),
            Ok(true) => panic!("the collider was made"),
            Err(err) => return err,
        }
    }
}

#[test]
fn a_tile_whose_collider_cannot_be_made_does_not_go_live() {
    let _alone = alone();
    let charge = || MemorySystem::reserved_bytes(MemTag::WorldTerrain);
    // Cells of 256 m on regions of 300: this one's middle is 40 m past a border, which it
    // crosses by 88 m, more than a region's margin.
    let grid = GridDesc::new(256.0, 8, 12, 64.0).unwrap();
    let c = CellId::new(0, 302, 302, 0).unwrap();
    let level = |metres| {
        let flat = parts(c, 129, 0, metres, |_, _| 0);
        HeightfieldTile::new(TileParts {
            spacing_m: 2.0,
            ..flat
        })
        .unwrap()
    };
    let middle: WorldPos = c.bounds(&grid).center();
    let ground = |world: &World| down(world, middle.0.x, middle.0.z).map(|hit| hit.position.0.y);
    for workers in [0, 2] {
        let mut kind = TerrainTileKind::tiles(grid).with_colliders(TerrainColliders::new());
        let mut world = world(workers, PhysicsWorldDesc::default());
        world.insert_resource(regions(&grid, 2_048.0));
        put(&mut kind, &mut world, &level(5));
        assert_eq!(ground(&world), Some(5.0));

        // A layer's tile over a live one: the ground stays.
        let good = world.remove_resource::<PhysicsWorld>().unwrap();
        world.insert_resource(regions(&grid, 300.0));
        let err = refused(&mut kind, Some(A), &level(9), &mut world).to_string();
        assert!(err.contains("physics.region_size_m"), "{err}");
        assert_eq!(kind.staged(), 0);
        world.insert_resource(good);
        kind.on_layer_activate(c, A, &mut world);
        assert_eq!(ground(&world), Some(5.0));
        let at = world.resource::<Terrain>().unwrap().sample(middle);
        assert_eq!(at.height_m, 5.0);
        assert_eq!(charge(), level(5).heap_bytes());
        kind.on_deactivate(c, &mut world);
        kind.on_unloaded(c, &mut world);

        // A whole cell: it fails, and nothing of it is left.
        world.insert_resource(regions(&grid, 300.0));
        let err = refused(&mut kind, None, &level(5), &mut world).to_string();
        assert!(err.contains("physics.region_size_m"), "{err}");
        assert_eq!(kind.staged(), 0);
        kind.on_unloaded(c, &mut world);
        assert_eq!((charge(), ground(&world)), (0, None));
    }
}
