//! Terrain's payload kinds on world partition's fake IO (TERR-02): cooked tiles, far
//! heightfields and foliage stream in with their cells, become the world's `Terrain` and
//! `FoliageInstances`, and leave with their cells; foliage from the cook's scatter (TERR-08)
//! streams the same way.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    register_payload_kinds, FoliageCellData, FoliageInstance, FoliageInstanceId, FoliageInstances,
    FoliageTier, FoliageType, SamplePrecision, ScatterRule, Terrain, FOLIAGE_KIND,
    TERRAIN_HLOD_KIND, TERRAIN_KIND,
};
use euc_terrain_cook::{FoliageScatter, SourceSet, SourceTile};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, GridDesc, PartitionRole,
    PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const TERRAIN: u64 = payload_kind_hash(TERRAIN_KIND);
const FAR: u64 = payload_kind_hash(TERRAIN_HLOD_KIND);
const FOLIAGE: u64 = payload_kind_hash(FOLIAGE_KIND);

fn grid() -> GridDesc {
    GridDesc::default()
}

/// Leaf cells around the middle of the default world: the world origin is the corner of
/// cell (512, 512).
fn cell(dx: u32, dy: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dy, 0).unwrap()
}

fn ground(x: f64, z: f64) -> f32 {
    (15.0 * ((x * 0.01).sin() + (z * 0.013).cos()) + 40.0) as f32
}

fn sources() -> SourceSet {
    let mut tiles = Vec::new();
    for dy in 0..2 {
        for dx in 0..2 {
            tiles.push(SourceTile::from_fn(cell(dx, dy), 129, |i, j| {
                ground(
                    f64::from(dx * 128) + i as f64,
                    f64::from(dy * 128) + j as f64,
                )
            }));
        }
    }
    SourceSet::new(grid(), tiles).unwrap()
}

fn foliage(c: CellId) -> FoliageCellData {
    FoliageCellData {
        cell: c,
        instances: vec![
            FoliageInstance::new(0, [10.0, 41.0, -20.0], Quat::IDENTITY, 1.0),
            FoliageInstance::new(2, [-30.0, 44.0, 5.0], Quat::IDENTITY, 1.5),
        ],
    }
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[(CellId, u64, Vec<u8>)], role: PartitionRole) -> Rig {
        let mut builder = ManifestBuilder::new(grid());
        let mut io = ScriptedIo::new(3);
        for (c, kind, bytes) in payloads {
            let id = AssetId((u128::from(*kind) << 65) | (u128::from(c.to_bits()) << 1) | 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: *kind,
                    layer: None,
                    asset: id,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(id, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(role);
        register_payload_kinds(&mut activation, grid()).unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
        }
    }

    fn terrain(&self) -> &Terrain {
        self.world.resource::<Terrain>().expect("terrain")
    }
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Every payload of the test world: four leaf tiles, the far tile over them, and foliage
/// for one cell.
fn payloads() -> Vec<(CellId, u64, Vec<u8>)> {
    let set = sources();
    let mut out: Vec<(CellId, u64, Vec<u8>)> = set
        .cook_all()
        .unwrap()
        .iter()
        .map(|tile| (tile.cell(), TERRAIN, tile.encode()))
        .collect();
    for tile in set.cook_far(1).unwrap() {
        out.push((tile.cell(), FAR, tile.encode()));
    }
    out.push((cell(0, 0), FOLIAGE, foliage(cell(0, 0)).encode()));
    out
}

#[test]
fn the_three_kinds_are_registered_under_their_names() {
    let rig = Rig::new(&[], PartitionRole::Client);
    assert_eq!(
        rig.activation.payload_kinds().collect::<Vec<_>>(),
        vec!["terrain", "terrain_hlod", "foliage"]
    );
    // A second registration is refused: the names are taken.
    let mut activation = Activation::new(PartitionRole::Client);
    register_payload_kinds(&mut activation, grid()).unwrap();
    assert!(register_payload_kinds(&mut activation, grid()).is_err());
}

#[test]
fn tiles_and_foliage_arrive_with_their_cells_and_leave_with_them() {
    let mut rig = Rig::new(&payloads(), PartitionRole::Client);
    let (a, b) = (cell(0, 0), cell(1, 0));
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    // Cell (0, 0) is sampled from its tile; its neighbour is not resident.
    let sample = rig.terrain().sample(at(30.0, 40.0));
    assert_eq!(sample.precision, SamplePrecision::Tile);
    assert!((sample.height_m - f64::from(ground(30.0, 40.0))).abs() < 0.01);
    assert_eq!(
        rig.terrain().sample(at(150.0, 40.0)).precision,
        SamplePrecision::Missing
    );
    assert_eq!(rig.terrain().tile_count(), 1);
    let instances = rig.world.resource::<FoliageInstances>().expect("foliage");
    assert_eq!(instances.len(), 2);
    let id = FoliageInstanceId { cell: a, index: 1 };
    assert_eq!(instances.instance(id).unwrap().type_index, 2);

    // The neighbour arrives; the first cell goes, and takes its tile and foliage with it.
    rig.streamer.set_wanted(b, true, None);
    rig.streamer.set_wanted(a, false, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    assert_eq!(rig.terrain().resident_cells(), vec![b]);
    assert_eq!(
        rig.terrain().sample(at(30.0, 40.0)).precision,
        SamplePrecision::Missing
    );
    assert_eq!(
        rig.terrain().sample(at(150.0, 40.0)).precision,
        SamplePrecision::Tile
    );
    assert!(rig.world.resource::<FoliageInstances>().unwrap().is_empty());
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 0);
}

#[test]
fn a_far_heightfield_stands_in_until_the_leaf_tile_arrives() {
    let mut rig = Rig::new(&payloads(), PartitionRole::Client);
    let far = CellId::new(1, 256, 256, 0).unwrap();
    rig.streamer.set_wanted(far, true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(far), CellState::Active);
    let coarse = rig.terrain().sample(at(30.0, 40.0));
    assert_eq!(coarse.precision, SamplePrecision::Hlod(2.0));
    assert!((coarse.height_m - f64::from(ground(30.0, 40.0))).abs() < 0.05);
    // The leaf tile takes over where it is resident; the far tile still covers the rest.
    rig.streamer.set_wanted(cell(0, 0), true, None);
    rig.run(12);
    assert_eq!(
        rig.terrain().sample(at(30.0, 40.0)).precision,
        SamplePrecision::Tile
    );
    assert_eq!(
        rig.terrain().sample(at(150.0, 40.0)).precision,
        SamplePrecision::Hlod(2.0)
    );
    rig.streamer.set_wanted(far, false, None);
    rig.run(12);
    assert_eq!(rig.terrain().far_cells().count(), 0);
    assert_eq!(
        rig.terrain().sample(at(150.0, 40.0)).precision,
        SamplePrecision::Missing
    );
}

#[test]
fn a_server_loads_tiles_and_foliage_but_not_far_heightfields() {
    let mut rig = Rig::new(&payloads(), PartitionRole::Server);
    let far = CellId::new(1, 256, 256, 0).unwrap();
    rig.streamer.set_wanted(far, true, None);
    rig.streamer.set_wanted(cell(0, 0), true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(cell(0, 0)), CellState::Active);
    assert_eq!(rig.terrain().tile_count(), 1);
    assert_eq!(rig.terrain().far_cells().count(), 0);
    assert_eq!(rig.world.resource::<FoliageInstances>().unwrap().len(), 2);
    assert_eq!(rig.activation.counters().client_only_payloads, 1);
}

#[test]
fn a_payload_that_is_not_a_tile_of_its_cell_fails_the_cell_and_leaves_nothing() {
    let set = sources();
    let tile = set.cook(cell(0, 0)).unwrap().encode();
    let mut damaged = tile.clone();
    damaged[0] = b'X';
    let far = set.cook_far(1).unwrap().remove(0).encode();
    let cases: Vec<(CellId, u64, Vec<u8>, &str)> = vec![
        (cell(0, 0), TERRAIN, damaged, "not a terrain tile"),
        (cell(1, 0), TERRAIN, tile.clone(), "another cell"),
        (cell(0, 1), TERRAIN, tile[..100].to_vec(), "wrong length"),
        (cell(1, 1), FOLIAGE, tile.clone(), "not foliage"),
        (
            CellId::new(1, 300, 300, 0).unwrap(),
            FAR,
            far,
            "another cell",
        ),
    ];
    let payloads: Vec<(CellId, u64, Vec<u8>)> = cases
        .iter()
        .map(|(c, kind, bytes, _)| (*c, *kind, bytes.clone()))
        .collect();
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    for (c, ..) in &cases {
        rig.streamer.set_wanted(*c, true, None);
    }
    rig.run(16);
    for (c, _, _, why) in &cases {
        assert_eq!(rig.streamer.state(*c), CellState::Unloaded, "{c}");
        let failure = rig.streamer.failure(*c).unwrap_or_default();
        assert!(failure.contains(why), "{c}: {failure}");
    }
    // Nothing reached the world.
    assert!(rig
        .world
        .resource::<Terrain>()
        .is_none_or(|t| t.tile_count() == 0 && t.far_cells().count() == 0));
    assert!(rig
        .world
        .resource::<FoliageInstances>()
        .is_none_or(FoliageInstances::is_empty));
}

#[test]
fn cooked_foliage_streams_in_with_its_cells() {
    // The foliage cook (TERR-08) over the four cooked tiles: each cell's list streams in
    // with its cell, byte for byte the cook's, and a server loads it too.
    let mut ground = Terrain::new(grid());
    for tile in sources().cook_all().unwrap() {
        ground.insert_tile(tile).unwrap();
    }
    let scatter = FoliageScatter::new(
        grid(),
        vec![
            FoliageType::new(0, "tree", FoliageTier::Persistent, 4.0),
            FoliageType::new(1, "bush", FoliageTier::Persistent, 1.5),
        ],
        vec![ScatterRule::new(0, 0.03, 1), ScatterRule::new(1, 0.1, 2)],
        21,
    )
    .unwrap();
    let cooked = scatter.cook_all(&ground).unwrap();
    assert_eq!(cooked.len(), 4);
    let payloads: Vec<(CellId, u64, Vec<u8>)> = cooked
        .iter()
        .map(|d| (d.cell, FOLIAGE, d.encode()))
        .collect();
    for role in [PartitionRole::Client, PartitionRole::Server] {
        let mut rig = Rig::new(&payloads, role);
        rig.streamer.set_wanted(cell(1, 1), true, None);
        rig.streamer.set_wanted(cell(0, 1), true, None);
        rig.run(12);
        let resident = rig.world.resource::<FoliageInstances>().expect("foliage");
        assert_eq!(
            resident.cells().collect::<Vec<_>>(),
            vec![cell(0, 1), cell(1, 1)]
        );
        for d in cooked.iter().filter(|d| d.cell.y() == cell(0, 1).y()) {
            assert_eq!(resident.cell(d.cell), &d.instances[..]);
        }
        let expected: usize = cooked
            .iter()
            .filter(|d| d.cell.y() == cell(0, 1).y())
            .map(|d| d.instances.len())
            .sum();
        assert_eq!(resident.len(), expected);
        assert!(expected > 1_000);
        rig.streamer.set_wanted(cell(1, 1), false, None);
        rig.run(12);
        let resident = rig.world.resource::<FoliageInstances>().unwrap();
        assert_eq!(resident.cells().collect::<Vec<_>>(), vec![cell(0, 1)]);
    }
}
