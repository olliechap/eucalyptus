//! NAV-18: a streamed cell's nav tiles keep their bulk arrays in the cell's arena for the
//! cell's life. The world's navmesh reads that one copy; it is charged to `MemTag::World`, goes
//! back when the cells unload, fails a cell the budget refuses, and is shed with the cells under
//! memory pressure (WPART-30). A data layer switched on after its cell is active keeps its tiles
//! on the heap. Paths over the arena's tiles are the paths over the same tiles decoded on the
//! heap. Its own binary, since memory budgets are process-wide; the tests take turns.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::{CellMemory, MemTag, MemoryBudget, MemorySystem, PressureLevel};
use euc_nav::{AgentProfile, AreaId, NavLayer, NavMesh, NavTile, QueryFilter, Waypoint};
use euc_nav_build::{bake_block, HeightGrid, NavBuildConfig, NavInput};
use euc_nav_world::{NavCellData, NavCellLayout, NavTileKind, StreamedNavMesh, NAV_KIND};
use euc_world::{
    payload_kind_hash, CellId, CellState, DataLayerId, DataLayerKind, GridDesc, LayerState,
    ManifestLayer, PartitionRole, PartitionSettings, PayloadRecord, PlannerSource, PressureInput,
    ScriptedIo, SourcePriority, WorldManifest, WorldPartition,
};
use euc_world_cook::ManifestBuilder;

static BUDGETS: Mutex<()> = Mutex::new(());

/// One test at a time, each starting with no budgets and nothing charged to the world tag.
fn alone() -> MutexGuard<'static, ()> {
    let guard = BUDGETS.lock().unwrap_or_else(PoisonError::into_inner);
    MemorySystem::init(Vec::new());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
    guard
}

const NAV: u64 = payload_kind_hash(NAV_KIND);
const MISSION: DataLayerId = DataLayerId(2);
const LAYER: NavLayer = NavLayer(0);
const NEAR: Vec3 = Vec3 {
    x: 1.0,
    y: 2.0,
    z: 1.0,
};
const LOAD_R: f64 = 70.0;
/// Leaf cells `0..SIDE` along x and z from the one at the world origin.
const SIDE: u32 = 4;

fn layout() -> NavCellLayout {
    // 16 leaf cells of 64 m, four 16 m nav tiles along each. Cell (8, 8) starts at the world
    // origin.
    NavCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap(), 16.0).unwrap()
}

fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 8 + dx, 8 + dz, 0).unwrap()
}

/// Gently rolling ground, the same wherever it is asked from.
fn ground(x: f64, z: f64) -> f32 {
    (0.15 * (x / 9.0).sin() + 0.15 * (z / 7.0).cos()) as f32
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, f64::from(ground(x, z)), z))
}

/// Cooks a cell's tiles, as a world's nav cook does. `wall_x`, if any, is the world X at
/// which a 3 m strip with no ground runs across the cell.
fn cook(c: CellId, wall_x: Option<f64>) -> NavCellData {
    let layout = layout();
    let origin = layout.cell_origin(c);
    let (margin, n) = (4usize, 73usize);
    let world = |i: usize| i as f64 - margin as f64;
    let mut heights = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            heights.push(ground(origin.0.x + world(i), origin.0.z + world(j)));
        }
    }
    let mut areas = Vec::with_capacity((n - 1) * (n - 1));
    for _ in 0..n - 1 {
        for i in 0..n - 1 {
            let x = origin.0.x + world(i);
            let walled = wall_x.is_some_and(|wall| x >= wall && x < wall + 3.0);
            areas.push(if walled {
                AreaId::NULL
            } else {
                AreaId::WALKABLE
            });
        }
    }
    let grid = HeightGrid::new(
        Vec3::new(-(margin as f32), 0.0, -(margin as f32)),
        1.0,
        n as u32,
        heights,
        areas,
    )
    .unwrap();
    let input = NavInput::gather(&[&grid], layout.bake_bounds(3.0));
    let config = NavBuildConfig {
        voxel_size_m: 0.5,
        tile_size_m: layout.tile_size_m(),
        ..NavBuildConfig::default()
    };
    let per_cell = layout.tiles_per_cell();
    let tiles = bake_block(
        &input,
        origin,
        layout.key_base(c),
        (per_cell, per_cell),
        &AgentProfile::default(),
        &config,
    )
    .unwrap();
    NavCellData { cell: c, tiles }
}

/// A payload: its cell, its data layer and its bytes.
type Payload = (CellId, Option<DataLayerId>, Vec<u8>);

/// Every cell's base tiles, and the mission's wall across cell (1, 1) at x = 100. Baked once
/// for the binary.
fn town() -> &'static [Payload] {
    static TOWN: OnceLock<Vec<Payload>> = OnceLock::new();
    TOWN.get_or_init(|| {
        let mut payloads = Vec::new();
        for dz in 0..SIDE {
            for dx in 0..SIDE {
                let c = cell(dx, dz);
                payloads.push((c, None, cook(c, None).encode()));
            }
        }
        let walled = cell(1, 1);
        payloads.push((walled, Some(MISSION), cook(walled, Some(100.0)).encode()));
        payloads
    })
}

/// The tiles a payload decodes to, on the heap.
fn decoded(cell: CellId, layer: Option<DataLayerId>) -> Vec<NavTile> {
    let (_, _, bytes) = town()
        .iter()
        .find(|(c, l, _)| *c == cell && *l == layer)
        .expect("the town has the payload");
    NavCellData::decode(bytes).unwrap().tiles
}

/// The least a tile's arrays take in its cell's arena.
fn tile_bytes(tile: &NavTile) -> u64 {
    (std::mem::size_of_val(tile.verts())
        + std::mem::size_of_val(tile.polys())
        + std::mem::size_of_val(tile.bv_tree())
        + tile.detail_tri_count() * 4) as u64
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new() -> Rig {
        let layout = layout();
        let mut builder = ManifestBuilder::new(*layout.grid());
        builder.add_layer(ManifestLayer {
            id: MISSION,
            kind: DataLayerKind::Mission,
            priority: 20,
            replicated: false,
        });
        let mut io = ScriptedIo::new(3);
        for (c, layer, bytes) in town() {
            let which = layer.map_or(0, |l| u128::from(l.0) + 1);
            let asset = AssetId((which << 80) | (u128::from(c.to_bits()) << 1) | 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: NAV,
                    layer: *layer,
                    asset,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(asset, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut settings = PartitionSettings::defaults(PartitionRole::Client);
        settings.planner.load_radius_m = [-1.0; 16];
        settings.planner.load_radius_m[0] = LOAD_R as f32;
        settings.planner.keep_margin = 1.0;
        settings.planner.lookahead_s = 0.0;
        settings.hlod.radius_m = [-1.0; 16];
        let mut kind = NavTileKind::new(layout);
        kind.set_layer_priority(MISSION, 20);
        let mut partition = WorldPartition::with_settings(manifest, &settings).unwrap();
        partition.register_payload_kind(Box::new(kind)).unwrap();
        Rig {
            partition,
            io,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    fn run(&mut self, x: f64, z: f64, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let source =
                PlannerSource::new(WorldPos(DVec3::new(x, 0.0, z)), SourcePriority::Player);
            self.partition
                .update_with_sources(self.tick, &[source], &mut self.world, &mut self.io);
        }
    }

    fn set_mission(&mut self, state: LayerState) {
        self.partition
            .set_layer_state(MISSION, state, self.tick)
            .unwrap();
    }

    fn nav(&self) -> Option<&StreamedNavMesh> {
        self.world.resource::<StreamedNavMesh>()
    }

    fn mesh(&self) -> &NavMesh {
        self.nav().expect("navmesh").mesh()
    }

    fn active(&self) -> BTreeSet<CellId> {
        self.partition.cells_in_state(CellState::Active).collect()
    }

    fn rows(&self) -> Vec<CellMemory> {
        let mut rows = Vec::new();
        self.partition.cell_memory(&mut rows);
        rows
    }

    /// The mesh's tile at `tile`'s key.
    fn resident(&self, tile: &NavTile) -> &NavTile {
        self.mesh()
            .tile(tile.key())
            .unwrap_or_else(|| panic!("a resident tile at {:?}", tile.key()))
    }
}

/// Points over the four cells around (128, 128), to path between.
fn trips() -> Vec<(WorldPos, WorldPos)> {
    let points: Vec<WorldPos> = (0..6)
        .map(|i| {
            let f = f64::from(i);
            at(70.0 + f * 21.7, 186.0 - f * 19.3)
        })
        .collect();
    points
        .iter()
        .flat_map(|a| points.iter().map(move |b| (*a, *b)))
        .filter(|(a, b)| a != b)
        .collect()
}

/// Each trip's waypoints and length in bits, or `None` where there is no path.
fn paths(mesh: &NavMesh) -> Vec<Option<(Vec<Waypoint>, u64)>> {
    trips()
        .into_iter()
        .map(|(from, to)| {
            mesh.find_path(LAYER, from, to, NEAR, &QueryFilter::default())
                .ok()
                .map(|corridor| (corridor.waypoints().to_vec(), corridor.length_m().to_bits()))
        })
        .collect()
}

#[test]
fn streamed_tiles_live_in_their_cells_arenas_and_go_back_with_them() {
    let _alone = alone();
    let mut rig = Rig::new();
    rig.run(128.0, 128.0, 30);
    let active = rig.active();
    assert!(active.len() >= 4, "{active:?}");
    let nav = rig.nav().expect("navmesh");
    assert_eq!(nav.cells().collect::<BTreeSet<_>>(), active);

    let rows = rig.rows();
    for &c in &active {
        let tiles = decoded(c, None);
        assert_eq!(nav.cell_tiles(c).len(), tiles.len());
        let mut bytes = 0;
        for tile in &tiles {
            assert!(!tile.in_cell_arena());
            let resident = rig.resident(tile);
            assert!(resident.in_cell_arena(), "{c} {:?}", tile.key());
            // The arena's copy is the tile, value for value, and saves to the same bytes.
            assert_eq!(resident, tile);
            assert_eq!(resident.content_hash(), tile.content_hash());
            bytes += tile_bytes(tile);
        }
        // The cell's row holds its tiles.
        let row = rows.iter().find(|r| r.cell == c.to_bits()).expect("a row");
        assert!(
            row.used_bytes >= bytes,
            "{row:?} for {bytes} bytes of tiles"
        );
        assert_eq!(row.tag, MemTag::World);
    }
    // The world tag is charged exactly what the arenas committed.
    assert_eq!(
        MemorySystem::reserved_bytes(MemTag::World),
        rig.partition.stats().cell_arena_committed_bytes
    );
    assert!(MemorySystem::reserved_bytes(MemTag::World) > 0);

    // Far away, every cell unloads: the tiles leave the mesh and the charge is all back.
    rig.run(50_000.0, 50_000.0, 40);
    assert!(rig.active().is_empty());
    assert_eq!(rig.mesh().tiles().count(), 0);
    assert_eq!(rig.nav().map_or(0, |nav| nav.cells().count()), 0);
    assert_eq!(rig.nav().map_or(0, StreamedNavMesh::refused_swaps), 0);
    assert!(rig.rows().is_empty());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
}

#[test]
fn paths_over_the_arena_are_the_paths_over_the_heap_and_runs_repeat() {
    let _alone = alone();
    let run = || {
        let mut rig = Rig::new();
        rig.run(128.0, 128.0, 30);
        let paths = paths(rig.mesh());
        let timeline: Vec<_> = rig.partition.timeline().collect();
        (paths, timeline, rig)
    };
    let (first, first_timeline, rig) = run();
    let (second, second_timeline, _) = run();
    assert_eq!(first, second);
    assert_eq!(first_timeline, second_timeline);
    assert!(
        first.iter().filter(|p| p.is_some()).count() > 20,
        "{first:?}"
    );

    // The same tiles decoded on the heap give the same paths, bit for bit.
    let mut heap = NavMesh::new();
    for c in rig.active() {
        for tile in decoded(c, None) {
            heap.add_tile(Arc::new(tile)).unwrap();
        }
    }
    assert!(heap.tiles().all(|tile| !tile.in_cell_arena()));
    assert_eq!(paths(&heap), first);
}

#[test]
fn a_layer_with_its_cell_stages_in_the_arena_and_a_later_one_on_the_heap() {
    let _alone = alone();
    let walled = cell(1, 1);
    let mission = decoded(walled, Some(MISSION));
    let base = decoded(walled, None);
    let (west, east) = (at(80.0, 96.0), at(120.0, 96.0));
    let crosses = |rig: &Rig| {
        rig.mesh()
            .find_path(LAYER, west, east, NEAR, &QueryFilter::default())
            .is_ok_and(|corridor| corridor.length_m() < 45.0)
    };

    // Switched on after the cell is active: the layer's tiles are on the heap, the base
    // tiles they stand in for stay in the arena.
    let mut rig = Rig::new();
    rig.run(96.0, 96.0, 30);
    assert_eq!(rig.partition.cell_state(walled), CellState::Active);
    assert!(crosses(&rig));
    rig.set_mission(LayerState::Active);
    rig.run(96.0, 96.0, 20);
    assert!(rig.partition.layers_settled());
    for tile in &mission {
        let resident = rig.resident(tile);
        assert!(!resident.in_cell_arena(), "{:?}", tile.key());
        assert_eq!(resident, tile);
    }
    let keys: BTreeSet<_> = mission.iter().map(NavTile::key).collect();
    for tile in base.iter().filter(|tile| !keys.contains(&tile.key())) {
        assert!(rig.resident(tile).in_cell_arena(), "{:?}", tile.key());
    }
    assert!(!crosses(&rig), "the wall cuts the cell");
    // Off again: the base tiles come back from the arena.
    rig.set_mission(LayerState::Inactive);
    rig.run(96.0, 96.0, 20);
    for tile in &base {
        assert!(rig.resident(tile).in_cell_arena(), "{:?}", tile.key());
    }
    assert!(crosses(&rig));
    rig.run(50_000.0, 50_000.0, 40);
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);

    // On when the cell loads: the layer comes with the cell, so its tiles are in the arena.
    let mut rig = Rig::new();
    rig.set_mission(LayerState::Active);
    rig.run(96.0, 96.0, 30);
    assert_eq!(rig.partition.cell_state(walled), CellState::Active);
    for tile in &mission {
        let resident = rig.resident(tile);
        assert!(resident.in_cell_arena(), "{:?}", tile.key());
        assert_eq!(resident, tile);
    }
    assert!(!crosses(&rig));
    rig.run(50_000.0, 50_000.0, 40);
    assert_eq!(rig.mesh().tiles().count(), 0);
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
}

#[test]
fn a_store_the_world_budget_refuses_fails_the_cell_and_leaves_nothing() {
    let _alone = alone();
    // The world tag can hold less than one cell's tiles.
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::World,
        soft_bytes: 0,
        hard_bytes: 8 << 10,
    }]);
    let mut rig = Rig::new();
    rig.partition
        .set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
    rig.run(128.0, 128.0, 30);
    let c = cell(1, 1);
    assert_ne!(rig.partition.cell_state(c), CellState::Active);
    let failure = rig.partition.streamer().failure(c).map(str::to_string);
    assert!(
        failure
            .as_deref()
            .is_some_and(|f| f.contains("could not stage its nav tiles in its arena")),
        "{failure:?}"
    );
    // Nothing of a failed cell is in the mesh.
    assert!(rig.nav().is_none_or(|nav| nav.cell_tiles(c).is_empty()));
    // Whatever is in the mesh is an active cell's, in its arena.
    let active = rig.active();
    assert!(!active.contains(&c));
    assert!(rig.nav().is_none_or(|nav| nav.mesh().tiles().all(|tile| {
        tile.in_cell_arena()
            && layout()
                .cell_of(tile.key())
                .is_some_and(|c| active.contains(&c))
    })));
    // Undone: whatever the failed cells staged went back with their arenas.
    rig.run(50_000.0, 50_000.0, 40);
    assert!(rig.rows().is_empty());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
    MemorySystem::init(Vec::new());
}

#[test]
fn under_pressure_the_margin_cells_go_and_their_tiles_with_them() {
    let _alone = alone();
    let mut rig = Rig::new();
    rig.run(96.0, 96.0, 30);
    rig.run(160.0, 160.0, 30);
    let before = rig.active();
    let charged = MemorySystem::reserved_bytes(MemTag::World);
    assert_eq!(charged, rig.partition.stats().cell_arena_committed_bytes);

    // The world's budget is what its cells hold now: the tag reads Hard and the partition
    // gives up the cells only the keep margin holds.
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::World,
        soft_bytes: 0,
        hard_bytes: charged,
    }]);
    rig.run(160.0, 160.0, 10);
    let stats = rig.partition.stats();
    assert!(stats.cells_shed_on_pressure > 0);
    let after = rig.active();
    assert!(after.is_subset(&before));
    let shed: Vec<CellId> = before.difference(&after).copied().collect();
    assert!(!shed.is_empty());
    let nav = rig.nav().expect("navmesh");
    for c in &shed {
        assert!(nav.cell_tiles(*c).is_empty(), "{c}");
        for tile in decoded(*c, None) {
            assert!(nav.mesh().tile(tile.key()).is_none(), "{c}");
        }
    }
    for c in &after {
        for tile in decoded(*c, None) {
            assert!(rig.resident(&tile).in_cell_arena(), "{c}");
        }
    }
    // The tiles went back to the tag with their arenas, and the level fell.
    assert!(MemorySystem::reserved_bytes(MemTag::World) < charged);
    assert_eq!(
        MemorySystem::reserved_bytes(MemTag::World),
        stats.cell_arena_committed_bytes
    );
    assert_eq!(stats.pressure, PressureLevel::Ok);
    MemorySystem::init(Vec::new());
}
