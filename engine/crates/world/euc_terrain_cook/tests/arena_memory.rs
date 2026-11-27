//! TERR-29: terrain's tiles, far tiles and foliage lists stream into their cells' arenas and
//! stay there for the cells' lives. `Terrain` and `FoliageInstances` read that one copy; it is
//! charged to `MemTag::World`, goes back when the cells unload, fails a cell the budget
//! refuses, and is shed with the cells under memory pressure (WPART-30). Its own binary, since
//! memory budgets are process-wide; the tests take turns.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, OctNormal16, Quat, Vec3, WorldPos};
use euc_memory::{CellMemory, MemTag, MemoryBudget, MemorySystem, PressureLevel};
use euc_terrain::{
    FoliageCellData, FoliageInstance, FoliageInstances, FoliageKind, HeightfieldTile, Terrain,
    TerrainLayerId, TerrainSample, TerrainTileKind, TileParts, FOLIAGE_KIND, TERRAIN_HLOD_KIND,
    TERRAIN_KIND,
};
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, PartitionRole, PartitionSettings,
    PayloadRecord, PlannerSource, PressureInput, ScriptedIo, SourcePriority, WorldManifest,
    WorldPartition,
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

const LOAD_R: f64 = 200.0;
/// Leaf cells `-HALF..HALF` either side of the world origin, which is the corner of cell
/// (512, 512).
const HALF: i32 = 3;

fn grid() -> GridDesc {
    GridDesc::default()
}

fn leaf(dx: i32, dy: i32) -> CellId {
    CellId::new(0, (512 + dx) as u32, (512 + dy) as u32, 0).unwrap()
}

/// A tile for `cell` whose heights and weights depend on the cell, so no two tiles are alike.
fn tile(cell: CellId, spacing_m: f32) -> HeightfieldTile {
    let n = 129usize;
    let seed = cell.to_bits();
    let wave = |i: usize| ((seed.wrapping_mul(2_654_435_761) as usize + i * 37) % 4093) as u16;
    HeightfieldTile::new(TileParts {
        cell,
        resolution: 129,
        spacing_m,
        height_scale_log2: -6,
        height_offset_steps: 0,
        heights: (0..n * n).map(wave).collect(),
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: (0..2 * n * n)
            .map(|i| (u32::from(wave(i)).wrapping_mul(2_246_822_519)).to_le_bytes())
            .collect(),
        layer_ids: (0..4).map(TerrainLayerId).collect(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: (0..128 * 128).map(|i| (i % 4) as u8).collect(),
    })
    .unwrap()
}

/// The bytes a tile's arrays take: what its cell's arena must hold at least.
fn tile_bytes() -> u64 {
    let (n, q) = (129u64 * 129, 128u64 * 128);
    n * 2 + n * std::mem::size_of::<OctNormal16>() as u64 + 2 * n * 4 + q / 8 + q
}

fn foliage(cell: CellId) -> FoliageCellData {
    FoliageCellData {
        cell,
        instances: (0..500)
            .map(|i| {
                let f = i as f32;
                FoliageInstance::new(
                    i / 200,
                    [f * 0.2 - 50.0, 40.0, 50.0 - f * 0.1],
                    Quat::IDENTITY,
                    1.0,
                )
            })
            .collect(),
    }
}

struct Town {
    manifest: WorldManifest,
    io: ScriptedIo,
    /// Every payload by cell and kind, to decode on the heap and compare.
    payloads: Vec<(CellId, &'static str, Vec<u8>)>,
}

/// Leaf tiles over `-HALF..HALF` cells, foliage on every leaf cell, and far tiles on the
/// level-1 cells over them.
fn town() -> Town {
    let mut payloads = Vec::new();
    let mut far = BTreeSet::new();
    for dy in -HALF..HALF {
        for dx in -HALF..HALF {
            let c = leaf(dx, dy);
            payloads.push((c, TERRAIN_KIND, tile(c, 1.0).encode()));
            payloads.push((c, FOLIAGE_KIND, foliage(c).encode()));
            far.insert(c.parent().unwrap());
        }
    }
    for c in far {
        payloads.push((c, TERRAIN_HLOD_KIND, tile(c, 2.0).encode()));
    }
    let mut builder = ManifestBuilder::new(grid());
    let mut io = ScriptedIo::new(3);
    for (c, kind, bytes) in &payloads {
        let hash = payload_kind_hash(kind);
        let asset = AssetId((u128::from(hash) << 65) | (u128::from(c.to_bits()) << 1) | 1);
        builder.add_payload(
            *c,
            PayloadRecord {
                kind: hash,
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(asset, 0, bytes.clone());
    }
    Town {
        manifest: WorldManifest::open(builder.finish().unwrap()).unwrap(),
        io,
        payloads,
    }
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
    payloads: Vec<(CellId, &'static str, Vec<u8>)>,
}

impl Rig {
    fn new() -> Rig {
        let mut settings = PartitionSettings::defaults(PartitionRole::Client);
        settings.planner.load_radius_m = [-1.0; 16];
        settings.planner.load_radius_m[0] = LOAD_R as f32;
        settings.planner.load_radius_m[1] = (2.0 * LOAD_R) as f32;
        settings.planner.keep_margin = 1.0;
        settings.planner.lookahead_s = 0.0;
        settings.hlod.radius_m = [-1.0; 16];
        let town = town();
        let mut partition = WorldPartition::with_settings(town.manifest, &settings).unwrap();
        partition
            .register_payload_kind(Box::new(TerrainTileKind::tiles(grid())))
            .unwrap();
        partition
            .register_payload_kind(Box::new(TerrainTileKind::far_tiles(grid())))
            .unwrap();
        partition
            .register_payload_kind(Box::new(FoliageKind::new()))
            .unwrap();
        Rig {
            partition,
            io: town.io,
            world: World::new(WorldDesc::default()),
            tick: 0,
            payloads: town.payloads,
        }
    }

    fn run(&mut self, x: f64, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let source =
                PlannerSource::new(WorldPos(DVec3::new(x, 0.0, 64.0)), SourcePriority::Player);
            self.partition
                .update_with_sources(self.tick, &[source], &mut self.world, &mut self.io);
        }
    }

    fn terrain(&self) -> Option<&Terrain> {
        self.world.resource::<Terrain>()
    }

    fn foliage(&self) -> Option<&FoliageInstances> {
        self.world.resource::<FoliageInstances>()
    }

    fn active(&self) -> BTreeSet<CellId> {
        self.partition.cells_in_state(CellState::Active).collect()
    }

    fn rows(&self) -> Vec<CellMemory> {
        let mut rows = Vec::new();
        self.partition.cell_memory(&mut rows);
        rows
    }

    fn payload(&self, cell: CellId, kind: &str) -> &[u8] {
        &self
            .payloads
            .iter()
            .find(|(c, k, _)| *c == cell && *k == kind)
            .expect("the town has the payload")
            .2
    }

    /// The ground under a lattice of points over the town.
    fn samples(&self) -> Vec<TerrainSample> {
        let terrain = self.terrain().expect("terrain");
        (-12..12)
            .flat_map(|i| (-12..12).map(move |j| (i, j)))
            .map(|(i, j)| {
                let pos = DVec3::new(f64::from(i) * 31.7 + 0.3, 0.0, f64::from(j) * 29.3 + 0.7);
                terrain.sample(WorldPos(pos))
            })
            .collect()
    }
}

#[test]
fn streamed_terrain_lives_in_its_cells_arenas_and_goes_back_with_them() {
    let _alone = alone();
    let mut rig = Rig::new();
    rig.run(64.0, 30);
    let active = rig.active();
    let leaves: Vec<CellId> = active.iter().copied().filter(|c| c.level() == 0).collect();
    let fars: Vec<CellId> = active.iter().copied().filter(|c| c.level() == 1).collect();
    assert!(leaves.len() >= 9, "{leaves:?}");
    assert!(!fars.is_empty(), "{active:?}");

    let terrain = rig.terrain().expect("terrain");
    let instances = rig.foliage().expect("foliage");
    for &c in &leaves {
        let resident = terrain.tile(c).expect("a resident tile");
        assert!(resident.in_cell_arena(), "{c}");
        // The arena's copy is the tile, bit for bit.
        let decoded = HeightfieldTile::decode(rig.payload(c, TERRAIN_KIND)).unwrap();
        assert!(!decoded.in_cell_arena());
        assert_eq!(*resident, decoded);
        assert!(instances.in_cell_arena(c));
        let list = FoliageCellData::decode(rig.payload(c, FOLIAGE_KIND)).unwrap();
        assert_eq!(instances.cell(c), &list.instances[..]);
    }
    for &c in &fars {
        let far = terrain.far_tile(c).expect("a resident far tile");
        assert!(far.in_cell_arena(), "{c}");
        assert_eq!(
            *far,
            HeightfieldTile::decode(rig.payload(c, TERRAIN_HLOD_KIND)).unwrap()
        );
    }

    // Every active cell's row holds its tile, and the world tag is charged exactly what the
    // arenas committed.
    let rows = rig.rows();
    for &c in &leaves {
        let row = rows.iter().find(|r| r.cell == c.to_bits()).expect("a row");
        assert!(row.used_bytes >= tile_bytes() + 500 * 20, "{row:?}");
        assert_eq!(row.tag, MemTag::World);
    }
    let stats = rig.partition.stats();
    assert!(stats.cell_arena_used_bytes >= (leaves.len() + fars.len()) as u64 * tile_bytes());
    assert_eq!(
        MemorySystem::reserved_bytes(MemTag::World),
        stats.cell_arena_committed_bytes
    );

    // Far away, every cell unloads: the tiles and lists leave the resources and the charge
    // is all back.
    rig.run(50_000.0, 40);
    assert!(rig.active().is_empty());
    assert_eq!(rig.terrain().map_or(0, Terrain::tile_count), 0);
    assert!(rig.foliage().is_none_or(FoliageInstances::is_empty));
    assert!(rig.rows().is_empty());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
}

#[test]
fn the_same_payloads_give_the_same_ground_wherever_it_lives() {
    let _alone = alone();
    let run = || {
        let mut rig = Rig::new();
        rig.run(64.0, 30);
        let samples = rig.samples();
        let timeline: Vec<_> = rig.partition.timeline().collect();
        (samples, timeline, rig)
    };
    let (first, first_timeline, rig) = run();
    let (second, second_timeline, _) = run();
    assert_eq!(first, second);
    assert_eq!(first_timeline, second_timeline);

    // The same tiles decoded on the heap give the same samples, bit for bit.
    let mut heap = Terrain::new(grid());
    for c in rig.active() {
        if c.level() == 0 {
            heap.insert_tile(HeightfieldTile::decode(rig.payload(c, TERRAIN_KIND)).unwrap())
                .unwrap();
        } else {
            heap.insert_far_tile(
                HeightfieldTile::decode(rig.payload(c, TERRAIN_HLOD_KIND)).unwrap(),
            )
            .unwrap();
        }
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(heap);
    let on_heap = Rig {
        world,
        ..Rig::new()
    }
    .samples();
    assert_eq!(first, on_heap);
    assert!(first.iter().any(|s| s.height_m != 0.0));
}

#[test]
fn a_store_the_world_budget_refuses_fails_the_cell_and_leaves_nothing() {
    let _alone = alone();
    // The world tag can hold less than one tile.
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::World,
        soft_bytes: 0,
        hard_bytes: 64 << 10,
    }]);
    let mut rig = Rig::new();
    rig.partition
        .set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
    rig.run(64.0, 30);
    let c = leaf(0, 0);
    assert_ne!(rig.partition.cell_state(c), CellState::Active);
    let failure = rig.partition.streamer().failure(c).map(str::to_string);
    assert!(
        failure
            .as_deref()
            .is_some_and(|f| f.contains("could not stage") && f.contains("in its arena")),
        "{failure:?}"
    );
    assert!(rig.terrain().is_none_or(|t| t.tile(c).is_none()));
    assert!(rig.foliage().is_none_or(|f| f.cell(c).is_empty()));
    // Undone: whatever the failed cells staged went back with their arenas.
    rig.run(50_000.0, 40);
    assert!(rig.rows().is_empty());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), 0);
    MemorySystem::init(Vec::new());
}

#[test]
fn under_pressure_the_margin_cells_go_and_their_terrain_with_them() {
    let _alone = alone();
    let mut rig = Rig::new();
    rig.run(64.0, 30);
    rig.run(260.0, 30);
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
    rig.run(260.0, 10);
    let stats = rig.partition.stats();
    assert!(stats.cells_shed_on_pressure > 0);
    let after = rig.active();
    assert!(after.is_subset(&before));
    let shed: Vec<CellId> = before.difference(&after).copied().collect();
    assert!(!shed.is_empty());
    let terrain = rig.terrain().expect("terrain");
    for c in &shed {
        assert!(
            terrain.tile(*c).is_none() && terrain.far_tile(*c).is_none(),
            "{c}"
        );
        assert!(rig.foliage().is_none_or(|f| f.cell(*c).is_empty()), "{c}");
    }
    for c in &after {
        if c.level() == 0 {
            assert!(
                terrain.tile(*c).is_some_and(HeightfieldTile::in_cell_arena),
                "{c}"
            );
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
