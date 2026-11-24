//! Nav tiles on world partition's fake IO (NAV-07): cooked cells stream in, their tiles
//! enter the world's navmesh stitched to the cells beside them, a data layer's tiles stand
//! in for the base tiles while it is on, and everything leaves with its cell.
//!
//! The cook here is what a world's nav cook does for each cell: gather the ground around
//! the cell, bake the cell's block of tiles from the cell's own corner, write the payload.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::{
    AgentProfile, AreaId, NavLayer, NavLink, NavLinkKind, NavMesh, NavTile, QueryFilter,
};
use euc_nav_build::{bake_block, HeightGrid, NavBuildConfig, NavInput};
use euc_nav_world::{NavCellData, NavCellLayout, NavTileKind, StreamedNavMesh, NAV_KIND};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, DataLayerKind,
    GridDesc, LayerState, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig,
    WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const NAV: u64 = payload_kind_hash(NAV_KIND);
const NIGHT: DataLayerId = DataLayerId(1);
const MISSION: DataLayerId = DataLayerId(2);
const LAYER: NavLayer = NavLayer(0);
const NEAR: Vec3 = Vec3 {
    x: 1.0,
    y: 2.0,
    z: 1.0,
};

fn layout() -> NavCellLayout {
    // 16 leaf cells of 64 m, four 16 m nav tiles along each. Cell (8, 8) starts at the world
    // origin.
    NavCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap(), 16.0).unwrap()
}

/// The cell `dx` cells east of the one at the world origin.
fn cell(dx: u32) -> CellId {
    CellId::new(0, 8 + dx, 8, 0).unwrap()
}

/// Gently rolling ground, the same wherever it is asked from.
fn ground(x: f64, z: f64) -> f32 {
    (0.15 * (x / 9.0).sin() + 0.15 * (z / 7.0).cos()) as f32
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, f64::from(ground(x, z)), z))
}

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.25,
        tile_size_m: layout().tile_size_m(),
        ..NavBuildConfig::default()
    }
}

/// Cooks a cell's tiles. `wall_x`, if any, is the world X at which a 3 m strip with no
/// ground runs across the whole cell.
fn cook(c: CellId, wall_x: Option<f64>) -> NavCellData {
    let layout = layout();
    let origin = layout.cell_origin(c);
    // Ground at 1 m spacing over the cell and 4 m around it.
    let (margin, n) = (4usize, 73usize);
    let world = |i: usize| i as f64 - margin as f64;
    let mut heights = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            heights.push(ground(origin.0.x + world(i), origin.0.z + world(j)));
        }
    }
    let mut areas = Vec::with_capacity((n - 1) * (n - 1));
    for _j in 0..n - 1 {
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
    let per_cell = layout.tiles_per_cell();
    let tiles = bake_block(
        &input,
        origin,
        layout.key_base(c),
        (per_cell, per_cell),
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    NavCellData { cell: c, tiles }
}

/// The tiles of `data` in the cell's tile columns 1 and 2, where the walls are: what a data
/// layer that changes the middle of a cell carries.
fn middle(data: &NavCellData) -> NavCellData {
    let base = layout().key_base(data.cell).0;
    NavCellData {
        cell: data.cell,
        tiles: data
            .tiles
            .iter()
            .filter(|tile| (1..=2).contains(&(tile.key().x - base)))
            .cloned()
            .collect(),
    }
}

type Payload = (CellId, Option<DataLayerId>, Vec<u8>);

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], role: PartitionRole) -> Rig {
        let layout = layout();
        let mut builder = ManifestBuilder::new(*layout.grid());
        // Mission content outranks night content.
        let layers = [
            (NIGHT, DataLayerKind::TimeOfDay, 10),
            (MISSION, DataLayerKind::Mission, 20),
        ];
        for (id, kind, priority) in layers {
            builder.add_layer(ManifestLayer {
                id,
                kind,
                priority,
                replicated: false,
            });
        }
        let mut io = ScriptedIo::new(3);
        for (c, layer, bytes) in payloads {
            let which = layer.map_or(0, |l| u128::from(l.0) + 1);
            let id = AssetId((which << 80) | (u128::from(c.to_bits()) << 1) | 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: NAV,
                    layer: *layer,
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
        let mut kind = NavTileKind::new(layout);
        for layer in manifest.layers() {
            activation.set_layer_priority(layer.id, layer.priority);
            kind.set_layer_priority(layer.id, layer.priority);
        }
        activation.register_payload_kind(Box::new(kind)).unwrap();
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

    fn nav(&self) -> &StreamedNavMesh {
        self.world.resource::<StreamedNavMesh>().expect("navmesh")
    }

    fn mesh(&self) -> &NavMesh {
        self.nav().mesh()
    }

    /// The length of the path between two points on the ground, if there is one.
    fn path(&self, from: WorldPos, to: WorldPos) -> Option<f64> {
        self.mesh()
            .find_path(LAYER, from, to, NEAR, &QueryFilter::default())
            .ok()
            .map(|corridor| corridor.length_m())
    }

    /// Whether the mesh's tiles at the keys of `tiles` are exactly `tiles`.
    fn has(&self, tiles: &[NavTile]) -> bool {
        tiles.iter().all(|tile| {
            self.mesh()
                .tile(tile.key())
                .is_some_and(|loaded| loaded.content_hash() == tile.content_hash())
        })
    }
}

fn base_world() -> Vec<Payload> {
    vec![
        (cell(0), None, cook(cell(0), None).encode()),
        (cell(1), None, cook(cell(1), None).encode()),
    ]
}

#[test]
fn tiles_arrive_with_their_cell_and_leave_with_it() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    assert_eq!(
        rig.activation.payload_kinds().collect::<Vec<_>>(),
        vec!["nav"]
    );
    let (a, b) = (cell(0), cell(1));
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.nav().cells().collect::<Vec<_>>(), vec![a]);
    let keys = rig.nav().cell_tiles(a);
    assert_eq!(keys.len(), 16);
    assert!(keys.iter().all(|key| layout().cell_of(*key) == Some(a)));
    assert_eq!(rig.mesh().tiles().count(), 16);
    assert!(rig.nav().cell_tiles(b).is_empty());
    // The cell is one piece, and walkable from corner to corner.
    assert_eq!(rig.mesh().component_count(LAYER), 1);
    assert!(rig.path(at(3.0, 3.0), at(61.0, 61.0)).is_some());

    // The neighbour arrives and the first cell goes, taking its tiles with it.
    rig.streamer.set_wanted(b, true, None);
    rig.streamer.set_wanted(a, false, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    assert_eq!(rig.nav().cells().collect::<Vec<_>>(), vec![b]);
    assert_eq!(rig.mesh().tiles().count(), 16);
    assert!(rig.path(at(3.0, 3.0), at(61.0, 61.0)).is_none());
    assert!(rig.path(at(67.0, 3.0), at(125.0, 61.0)).is_some());

    rig.streamer.set_wanted(b, false, None);
    rig.run(12);
    assert_eq!(rig.mesh().tiles().count(), 0);
    assert_eq!(rig.nav().cells().count(), 0);
    assert_eq!(rig.nav().refused_swaps(), 0);
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 0);
}

#[test]
fn a_path_crosses_a_cell_edge() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    let (a, b) = (cell(0), cell(1));
    let (from, to) = (at(20.0, 30.0), at(100.0, 40.0));
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    assert!(rig.path(from, to).is_none(), "the far cell is not there");

    rig.streamer.set_wanted(b, true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    assert_eq!(rig.mesh().tiles().count(), 32);
    // The two cells are one mesh: the tiles on each side of the edge at x = 64 stitched.
    assert_eq!(rig.mesh().component_count(LAYER), 1);
    let length = rig.path(from, to).expect("a path into the next cell");
    let straight = f64::from(to.relative_to(from).length());
    assert!(
        length >= straight * 0.999 && length <= straight * 1.02,
        "{length} m for {straight} m"
    );
    // It works the other way and right along the edge too.
    assert!(rig.path(to, from).is_some());
    assert!(rig.path(at(63.0, 2.0), at(65.0, 62.0)).is_some());

    // The far cell goes: a handle into it stops resolving and the path is gone again.
    let (far, _) = rig
        .mesh()
        .nearest_poly(LAYER, to, NEAR, &QueryFilter::default())
        .unwrap();
    let version = rig.mesh().version();
    rig.streamer.set_wanted(b, false, None);
    rig.run(12);
    assert!(!rig.mesh().is_valid(far));
    assert!(rig.mesh().version() > version);
    assert!(rig.path(from, to).is_none());
    assert!(rig.path(from, at(60.0, 40.0)).is_some());

    // And comes back, in the other order this time: the stitching does not depend on which
    // cell arrived first.
    rig.streamer.set_wanted(a, false, None);
    rig.run(12);
    rig.streamer.set_wanted(b, true, None);
    rig.run(12);
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    let again = rig.path(from, to).expect("a path after both came back");
    assert!((again - length).abs() < 1e-6, "{again} and {length}");
}

#[test]
fn a_layer_swaps_in_its_tiles_and_gives_the_base_back() {
    let a = cell(0);
    let base = cook(a, None);
    // The mission puts a barrier across the cell at x = 30.
    let walled = middle(&cook(a, Some(30.0)));
    assert_eq!(walled.tiles.len(), 8);
    let payloads = vec![
        (a, None, base.encode()),
        (a, Some(MISSION), walled.encode()),
    ];
    let (west, east) = (at(10.0, 30.0), at(55.0, 30.0));

    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    assert!(rig.has(&base.tiles));
    let open = rig.path(west, east).expect("no barrier yet");

    for _ in 0..2 {
        rig.streamer.set_layer_state(MISSION, LayerState::Active);
        rig.run(12);
        assert!(rig.streamer.layers_settled());
        // The layer's eight tiles replaced the base ones; the other eight are the base's.
        assert!(rig.has(&walled.tiles));
        assert_eq!(rig.nav().cell_tiles(a).len(), 16);
        assert_eq!(rig.mesh().tiles().count(), 16);
        assert!(rig.path(west, east).is_none(), "the barrier cuts the cell");
        assert!(rig.path(west, at(10.0, 60.0)).is_some());

        rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
        rig.run(12);
        assert!(rig.streamer.layers_settled());
        assert!(rig.has(&base.tiles));
        assert_eq!(rig.path(west, east), Some(open));
    }
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.streamer.counters().deactivated, 0);

    // With the layer already on when the cell loads, the barrier is there from the start,
    // and the base comes back when the layer goes.
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    assert!(rig.has(&walled.tiles));
    assert!(rig.path(west, east).is_none());
    rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
    rig.run(12);
    assert!(rig.has(&base.tiles));
    // The cell goes with the layer on: nothing is left behind.
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.run(12);
    rig.streamer.set_wanted(a, false, None);
    rig.run(12);
    assert_eq!(rig.mesh().tiles().count(), 0);
    assert_eq!(rig.nav().refused_swaps(), 0);
}

#[test]
fn the_higher_priority_layer_wins() {
    let a = cell(0);
    let base = cook(a, None);
    let mission = middle(&cook(a, Some(30.0)));
    let night = middle(&cook(a, Some(22.0)));
    let payloads = vec![
        (a, None, base.encode()),
        (a, Some(MISSION), mission.encode()),
        (a, Some(NIGHT), night.encode()),
    ];
    // Whichever is switched on first, the mission's tiles are the ones in the mesh.
    for order in [[NIGHT, MISSION], [MISSION, NIGHT]] {
        let mut rig = Rig::new(&payloads, PartitionRole::Client);
        rig.streamer.set_wanted(a, true, None);
        rig.run(12);
        for layer in order {
            rig.streamer.set_layer_state(layer, LayerState::Active);
            rig.run(12);
        }
        assert!(rig.has(&mission.tiles), "{order:?}");
        assert!(!rig.has(&night.tiles));
        // The mission ends: night's tiles take over, then the base.
        rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
        rig.run(12);
        assert!(rig.has(&night.tiles), "{order:?}");
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.run(12);
        assert!(rig.has(&base.tiles), "{order:?}");
    }
}

#[test]
fn a_bad_payload_fails_its_cell_and_leaves_nothing() {
    let good = cook(cell(0), None).encode();
    let mut damaged = good.clone();
    damaged[0] = b'X';
    let mut newer = good.clone();
    newer[4] = 9;
    // A tile that belongs to the cell next door, under this cell's name.
    let mut stray = cook(cell(3), None);
    stray.tiles.push(cook(cell(4), None).tiles.remove(0));
    let cases: Vec<(CellId, Vec<u8>, &str)> = vec![
        (cell(0), damaged, "not a nav cell payload"),
        (cell(1), good.clone(), "another cell"),
        (cell(2), good[..good.len() / 2].to_vec(), "ends early"),
        (cell(3), stray.encode(), "not a tile of cell"),
        (cell(4), newer, "newer than this build"),
    ];
    let payloads: Vec<Payload> = cases
        .iter()
        .map(|(c, bytes, _)| (*c, None, bytes.clone()))
        .collect();
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    for (c, ..) in &cases {
        rig.streamer.set_wanted(*c, true, None);
    }
    rig.run(16);
    for (c, _, why) in &cases {
        assert_eq!(rig.streamer.state(*c), CellState::Unloaded, "{c}");
        let failure = rig.streamer.failure(*c).unwrap_or_default();
        assert!(failure.contains(why), "{c}: {failure}");
    }
    assert!(rig
        .world
        .resource::<StreamedNavMesh>()
        .is_none_or(|nav| nav.mesh().tiles().count() == 0 && nav.cells().count() == 0));
}

#[test]
fn a_server_loads_nav() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Server);
    rig.streamer.set_wanted(cell(0), true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Active);
    assert_eq!(rig.mesh().tiles().count(), 16);
    assert_eq!(rig.activation.counters().client_only_payloads, 0);
}

#[test]
fn cooking_a_cell_twice_gives_the_same_bytes() {
    let first = cook(cell(1), Some(90.0)).encode();
    assert_eq!(first, cook(cell(1), Some(90.0)).encode());
    // Each cell is baked from its own corner, so two cells with the same ground relative to
    // their corners differ only in where their tiles are: here the ground differs, and so
    // do the bytes.
    assert_ne!(first, cook(cell(0), Some(26.0)).encode());
    let data = NavCellData::decode(&first).unwrap();
    assert_eq!(data.cell, cell(1));
    data.check(&layout()).unwrap();
    // Tiles are in block order, Z rows, and all are the cell's.
    let base = layout().key_base(cell(1));
    let keys: Vec<(i32, i32)> = data
        .tiles
        .iter()
        .map(|tile| (tile.key().x - base.0, tile.key().z - base.1))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort_by_key(|(x, z)| (*z, *x));
    assert_eq!(keys, sorted);
    assert_eq!(keys.len(), 16);
}

/// `data` with a one-way jump baked into each of its tiles, across the tile.
fn with_jumps(mut data: NavCellData) -> NavCellData {
    for tile in &mut data.tiles {
        let mut parts = tile.to_parts();
        let o = parts.origin.0;
        let size = f64::from(parts.size_m);
        let y = ground(o.x, o.z) as f64;
        parts.links.push(NavLink::new(
            NavLinkKind::Jump,
            at(o.x + 1.0, o.z + 1.0),
            WorldPos(DVec3::new(o.x + size - 1.0, y, o.z + size - 1.0)),
            false,
        ));
        *tile = NavTile::from_parts(parts).unwrap();
    }
    data
}

#[test]
fn streamed_cells_keep_links_bounded() {
    // NAV-15: a cell that streams in and out leaves no link entries behind, so the mesh's
    // links (and the work of each refresh) follow the loaded tiles, not the session.
    let payloads = vec![
        (cell(0), None, with_jumps(cook(cell(0), None)).encode()),
        (cell(1), None, with_jumps(cook(cell(1), None)).encode()),
    ];
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    let (a, b) = (cell(0), cell(1));
    rig.streamer.set_wanted(a, true, None);
    rig.run(12);
    let baked = |rig: &Rig| rig.mesh().tiles().map(|t| t.links().len()).sum::<usize>();
    assert_eq!(baked(&rig), 16);
    assert_eq!(rig.mesh().link_count(), 16);
    for _ in 0..40 {
        rig.streamer.set_wanted(b, true, None);
        rig.run(12);
        assert_eq!(rig.streamer.state(b), CellState::Active);
        assert_eq!(rig.mesh().link_count(), 32);
        assert_eq!(baked(&rig), 32);
        rig.streamer.set_wanted(b, false, None);
        rig.run(12);
        assert_eq!(rig.streamer.state(b), CellState::Unloaded);
        assert_eq!(rig.mesh().link_count(), 16);
    }
    // The links of the cell that stayed still join their polygons.
    assert_eq!(
        rig.mesh().links().filter(|(_, _, joined)| *joined).count(),
        16
    );
    assert_eq!(rig.nav().refused_swaps(), 0);
}
