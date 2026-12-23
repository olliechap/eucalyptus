//! WPART-41: a world's interiors are drawn. An interior's `static_meshes` payload, cooked by
//! `build_interior_static_meshes` or by the world cook command from a world file, streams through
//! a real `WorldPartition` into a set of its own beside its host's, and comes and goes with the
//! interior. The tests need a device for the GPU scene (lavapipe in CI) and return early without
//! an adapter.

use std::collections::BTreeSet;
use std::path::PathBuf;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, LIT_HDR};
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceId, MeshData, Renderer, RendererDesc, View, ViewId,
    FLAG_CAST_SHADOW,
};
use euc_rhi::Device;
use euc_world::{
    CellId, CellState, DataLayerId, DataLayerKind, GridDesc, InteriorId, LayerState, ManifestLayer,
    PartitionRole, PlannerConfig, PlannerSource, PortalId, PortalKind, PortalRecord, ScriptedIo,
    SourcePriority, StaticMeshes, StreamConfig, WorldManifest, WorldPartition,
};
use euc_world_cook::{
    build_interior_static_meshes, build_static_meshes, cook_world_hlod, HlodSettings, InteriorDesc,
    InteriorStaticBuild, InteriorStaticMesh, ManifestBuilder, StaticMeshObject,
};
use euc_world_render::{static_cell_frame, StaticAssets, WorldStatics};

const WORLD: AssetId = AssetId(0xE0C4_1157);
const CRATE: AssetId = AssetId(0x0B0C);
const NIGHT: DataLayerId = DataLayerId(3);
const ROOM: InteriorId = InteriorId(1);
const DOOR: PortalId = PortalId(1);
/// The leaf cells along X and Z of the room's host, 100 km from the world origin.
const HOST: u32 = 1_805;

fn grid() -> GridDesc {
    GridDesc::new(128.0, 8, 11, 64.0).unwrap()
}

fn host() -> CellId {
    CellId::new(0, HOST, HOST, 0).unwrap()
}

/// A point by its offset from the host's low corner.
fn at(x: f64, y: f64, z: f64) -> WorldPos {
    let low = host().bounds(&grid()).min.0;
    WorldPos(DVec3::new(low.x + x, y, low.z + z))
}

/// The room, 10 by 10 m, with its door in the middle of its low z wall.
fn room() -> InteriorDesc {
    InteriorDesc {
        id: ROOM,
        bounds: DAabb {
            min: at(40.0, 0.0, 40.0),
            max: at(50.0, 4.0, 50.0),
        },
    }
}

fn door() -> PortalRecord {
    PortalRecord {
        id: DOOR,
        from: ROOM,
        to: None,
        kind: PortalKind::Door,
        flags: 0,
        door: None,
        centre: at(45.0, 1.1, 40.0),
        normal: [0.0, 0.0, -1.0],
        half_extents: [0.5, 1.1],
    }
}

/// `metres` from the door, straight out of it.
fn out_of_door(metres: f64) -> WorldPos {
    at(45.0, 1.1, 40.0 - metres)
}

fn far() -> WorldPos {
    WorldPos(DVec3::new(-100_000.0, 0.0, -100_000.0))
}

fn object(
    guid: u64,
    layer: Option<DataLayerId>,
    position: WorldPos,
    scale: f32,
) -> StaticMeshObject {
    StaticMeshObject {
        guid,
        cell: host(),
        layer,
        mesh: CRATE,
        material: AssetId::NONE,
        position,
        rotation: Quat::IDENTITY,
        scale: Vec3::new(scale, scale, scale),
        flags: FLAG_CAST_SHADOW,
    }
}

/// The room's crates, on no round step of the frame.
fn furniture() -> Vec<StaticMeshObject> {
    [
        (41.1, 0.507, 42.3, 1.0),
        (44.73, 0.9, 47.77, 1.8),
        (48.019, 0.33, 45.01, 0.66),
        (46.2, 2.01, 44.4, 0.5),
    ]
    .into_iter()
    .zip(101..)
    .map(|((x, y, z, scale), guid)| object(guid, None, at(x, y, z), scale))
    .collect()
}

/// Two rocks by the door and one in the night layer.
fn street() -> Vec<StaticMeshObject> {
    vec![
        object(1, None, at(30.0, 1.0, 20.0), 2.0),
        object(2, None, at(60.0, 1.0, 25.0), 2.0),
        object(3, Some(NIGHT), at(45.0, 3.0, 35.0), 0.4),
    ]
}

struct Assets(GeometryId);

impl StaticAssets for Assets {
    fn geometry(&mut self, _mesh: AssetId) -> Option<GeometryId> {
        Some(self.0)
    }
}

struct Rig {
    renderer: Renderer,
    lighting: LightingHandle,
    partition: WorldPartition,
    statics: WorldStatics,
    io: ScriptedIo,
    world: World,
    assets: Assets,
    tick: u64,
}

impl Rig {
    /// A rig over a cooked world: its manifest and what its disk holds.
    fn open(manifest: Vec<u8>, disk: Vec<(AssetId, Vec<u8>)>) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        renderer.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[LIT_HDR]);
        let sun = Vec3::new(0.3, -1.0, 0.5).normalize_or_zero();
        lighting.set_light(1, LightDesc::directional(sun, 20_000.0));
        let meshes = renderer.scene_mut().meshes_mut();
        let cube = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let cube = meshes.single(cube).unwrap();
        let mut io = ScriptedIo::new(7);
        for (asset, bytes) in disk {
            io.insert(asset, 0, bytes);
        }
        let mut partition = WorldPartition::new(
            WorldManifest::open(manifest).unwrap(),
            PartitionRole::Client,
            PlannerConfig::default(),
            StreamConfig::default(),
        );
        let statics = WorldStatics::new();
        partition
            .register_payload_kind(Box::new(statics.payload_kind()))
            .unwrap();
        Some(Rig {
            renderer,
            lighting,
            partition,
            statics,
            io,
            world: World::new(WorldDesc::default()),
            assets: Assets(cube),
            tick: 0,
        })
    }

    /// A rig over the host with `outside`, and the room with `inside`; `tamper` may change the
    /// room's payload before it reaches the disk.
    fn new(
        outside: &[StaticMeshObject],
        inside: &[StaticMeshObject],
        tamper: impl FnOnce(&mut InteriorStaticBuild),
    ) -> Option<Rig> {
        let mut builder = ManifestBuilder::new(grid());
        builder.add_layer(ManifestLayer {
            id: NIGHT,
            kind: DataLayerKind::TimeOfDay,
            priority: 0,
            replicated: false,
        });
        builder.add_interior(room());
        builder.add_portal(door());
        let cells = build_static_meshes(&grid(), WORLD, outside).unwrap();
        cells.add_to_manifest(&mut builder);
        let inside: Vec<_> = inside
            .iter()
            .map(|mesh| InteriorStaticMesh {
                interior: ROOM,
                mesh: *mesh,
            })
            .collect();
        let mut rooms = build_interior_static_meshes(&grid(), WORLD, &[room()], &inside).unwrap();
        rooms.add_to_manifest(&mut builder);
        tamper(&mut rooms);
        let disk = cells.payloads.into_iter().map(|p| (p.asset, p.bytes));
        let rooms = rooms.payloads.into_iter().map(|p| (p.asset, p.bytes));
        Self::open(builder.finish().unwrap(), disk.chain(rooms).collect())
    }

    /// One tick with one source at `at`, the statics synced after it.
    fn step(&mut self, at: WorldPos) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let source = [PlannerSource::new(at, SourcePriority::Player)];
        self.partition
            .update_with_sources(self.tick, &source, &mut self.world, &mut self.io);
        self.statics
            .sync(&self.partition, &mut self.renderer, &mut self.assets);
    }

    fn run(&mut self, at: WorldPos, ticks: u32) {
        for _ in 0..ticks {
            self.step(at);
        }
    }

    fn state(&self) -> CellState {
        self.partition.interior_state(ROOM)
    }

    fn alive(&self, ids: &[InstanceId]) -> usize {
        ids.iter()
            .filter(|id| self.renderer.scene().is_compact(**id).is_some())
            .count()
    }

    /// The lit HDR texels of a view into the room, as stored.
    fn hdr(&mut self) -> Vec<u8> {
        let view = View::perspective(ViewId(0), at(45.0, 3.0, 36.0), 1.2, 96, 72)
            .looking_at(at(45.0, 0.5, 46.0));
        for _ in 0..2 {
            self.renderer
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.renderer.device().take_validation_errors(), Vec::new());
        self.lighting
            .read_capture(self.renderer.device(), view.id, LIT_HDR)
            .expect("capture")
            .bytes
    }
}

/// Each instance is where the world put it, to half a step of its host's frame.
fn assert_placed(rig: &Rig, interior: InteriorId, host: CellId, wanted: &[WorldPos]) {
    let scene = rig.renderer.scene();
    let cell = rig.statics.interior_static_cell(interior).unwrap();
    let frame = scene.static_cell_frame(cell).unwrap();
    let ids = rig.statics.interior_instances(interior);
    assert_eq!(ids.len(), wanted.len());
    let loose = host.loose_bounds(rig.partition.manifest().grid());
    assert_eq!(frame.origin().0.x, loose.min.0.x);
    assert_eq!(frame.origin().0.z, loose.min.0.z);
    for (id, want) in ids.iter().zip(wanted) {
        let record = scene.static_instance(*id).expect("compact");
        let bound = frame.max_error_m(record.quantized_position().bits);
        let got = record.position(&frame).0;
        assert!(
            (got.x - want.0.x).abs() <= bound.x + 1.0e-9
                && (got.y - want.0.y).abs() <= bound.y + 1.0e-9
                && (got.z - want.0.z).abs() <= bound.z + 1.0e-9,
            "{got:?} against {want:?}"
        );
    }
}

#[test]
fn a_rooms_meshes_come_and_go_with_it_and_leave_its_host_alone() {
    let Some(mut rig) = Rig::new(&street(), &furniture(), |_| {}) else {
        return;
    };
    // 30 m from the closed door: the room is staged, and nothing of it is in the scene.
    rig.run(out_of_door(30.0), 20);
    assert_eq!(rig.state(), CellState::Loaded);
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    assert!(rig.statics.interior_static_cell(ROOM).is_none());
    assert!(rig.statics.interior_instances(ROOM).is_empty());
    let base = rig.statics.instances(host(), None);
    assert_eq!(base.len(), 2);
    assert_eq!(rig.renderer.scene().len(), 2);

    // The door opens. No instance of the room before it is active, and all of them once it is.
    assert!(rig.partition.set_portal_openness(DOOR, 1.0));
    for _ in 0..20 {
        rig.step(out_of_door(30.0));
        let count = rig.statics.interior_instances(ROOM).len();
        assert_eq!(count > 0, rig.state() == CellState::Active);
    }
    assert_eq!(rig.state(), CellState::Active);
    let furniture = furniture();
    let inside = rig.statics.interior_instances(ROOM);
    assert_eq!(inside.len(), furniture.len());
    let counters = rig.statics.counters();
    assert_eq!((counters.live_cells, counters.instances), (2, 6));
    assert_eq!(counters.compact, 6);
    let positions: Vec<WorldPos> = furniture.iter().map(|o| o.position).collect();
    assert_placed(&rig, ROOM, host(), &positions);
    let frame = rig
        .renderer
        .scene()
        .static_cell_frame(rig.statics.interior_static_cell(ROOM).unwrap());
    let meshes: Vec<_> = StaticMeshes::decode(
        &build_interior_static_meshes(
            &grid(),
            WORLD,
            &[room()],
            &furniture
                .iter()
                .map(|mesh| InteriorStaticMesh {
                    interior: ROOM,
                    mesh: *mesh,
                })
                .collect::<Vec<_>>(),
        )
        .unwrap()
        .payloads[0]
            .bytes,
    )
    .unwrap()
    .meshes;
    assert_eq!(frame, Some(static_cell_frame(host(), &grid(), &meshes)));
    // The host's sets are not the room's.
    assert_eq!(rig.statics.instances(host(), None), base);
    assert!(inside.iter().all(|id| !base.contains(id)));

    // A layer switched on and off on the host leaves the room's set as it is.
    for (state, layered) in [(LayerState::Active, 1), (LayerState::Inactive, 0)] {
        rig.partition
            .set_layer_state(NIGHT, state, rig.tick)
            .unwrap();
        rig.run(out_of_door(30.0), 15);
        assert_eq!(rig.statics.instances(host(), Some(NIGHT)).len(), layered);
        assert_eq!(rig.statics.interior_instances(ROOM), inside);
        assert_eq!(rig.alive(&inside), inside.len());
        assert_eq!(rig.statics.instances(host(), None), base);
    }

    // The door closes on a source 30 m off: exactly the room's instances go.
    assert!(rig.partition.set_portal_openness(DOOR, 0.0));
    rig.run(out_of_door(30.0), 20);
    assert_eq!(rig.state(), CellState::Loaded);
    assert!(rig.statics.interior_static_cell(ROOM).is_none());
    assert_eq!(rig.alive(&inside), 0);
    assert_eq!(rig.statics.instances(host(), None), base);
    assert_eq!(rig.alive(&base), 2);
    assert_eq!(rig.renderer.scene().len(), 2);

    // In again, then the host leaves: it takes both.
    rig.run(out_of_door(5.0), 20);
    assert_eq!(rig.state(), CellState::Active);
    assert_eq!(rig.renderer.scene().len(), 6);
    assert_eq!(rig.statics.instances(host(), None), base);
    rig.run(far(), 30);
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
    let counters = rig.statics.counters();
    assert_eq!(
        (counters.live_cells, counters.instances, counters.staged),
        (0, 0, 0)
    );
    assert_eq!(rig.renderer.scene().len(), 0);
    assert_eq!(rig.renderer.scene().static_cell_count(), 0);
}

#[test]
fn a_room_draws_what_the_same_meshes_outside_draw() {
    let near = out_of_door(5.0);
    let Some(mut as_room) = Rig::new(&[], &furniture(), |_| {}) else {
        return;
    };
    as_room.run(near, 20);
    assert_eq!(as_room.state(), CellState::Active);
    let room = as_room.hdr();

    let mut as_base = Rig::new(&furniture(), &[], |_| {}).unwrap();
    as_base.run(near, 20);
    assert_eq!(as_base.statics.instances(host(), None).len(), 4);
    let base = as_base.hdr();
    assert!(room == base, "the two frames differ");

    // Control: the same view with the room staged and not active.
    let mut staged = Rig::new(&[], &furniture(), |_| {}).unwrap();
    staged.run(out_of_door(30.0), 20);
    assert_eq!(staged.state(), CellState::Loaded);
    let empty = staged.hdr();
    let texels = room.len() / (96 * 72);
    let moved = room
        .chunks_exact(texels)
        .zip(empty.chunks_exact(texels))
        .filter(|(a, b)| a != b)
        .count();
    assert!(moved > 0, "the room's meshes are not in the frame");
}

#[test]
fn a_room_with_another_cells_payload_fails_and_its_host_does_not() {
    let Some(mut rig) = Rig::new(&street(), &furniture(), |build| {
        let payload = &mut build.payloads[0];
        let mut meshes = StaticMeshes::decode(&payload.bytes).unwrap();
        meshes.cell = CellId::new(0, HOST + 1, HOST, 0).unwrap();
        payload.bytes = meshes.encode().unwrap();
    }) else {
        return;
    };
    rig.run(out_of_door(5.0), 20);
    let why = rig
        .partition
        .streamer()
        .interior_failure(ROOM)
        .expect("the room failed")
        .to_string();
    assert!(
        why.contains("static_meshes") && why.contains("not this cell"),
        "{why}"
    );
    assert_ne!(rig.state(), CellState::Active);
    assert!(rig.statics.interior_static_cell(ROOM).is_none());
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    assert_eq!(rig.statics.instances(host(), None).len(), 2);
    assert_eq!(rig.renderer.scene().len(), 2);
}

/// A scratch project that is removed when the test ends.
struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The whole way: a world file with two rooms and a door between them, cooked by the world
/// command's function, streamed from the files it wrote, and drawn.
#[test]
fn a_world_files_rooms_stream_from_disk_and_the_inner_door_shows_the_far_one() {
    let project =
        Project(std::env::temp_dir().join(format!("euc-world-rooms-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&project.0);
    let content = project.0.join("content");
    std::fs::create_dir_all(content.join("props")).unwrap();
    // A tetrahedron: generated, no content.
    std::fs::write(
        content.join("props/spike.obj"),
        "o spike\nv 0 0 0\nv 1 0 0\nv 0 0 1\nv 0 1 0\nf 1 2 3\nf 1 4 2\nf 1 3 4\nf 2 4 3\n",
    )
    .unwrap();
    // A hall 30 m long with a street door at its low x end, and a store behind its far wall.
    let file = project.0.join("world.ron");
    std::fs::write(
        &file,
        r#"(
            world: "e0c41157",
            interiors: [
                (id: 1, bounds: ((10.0, 0.0, 10.0), (40.0, 4.0, 20.0))),
                (id: 2, bounds: ((40.0, 0.0, 10.0), (50.0, 4.0, 20.0))),
            ],
            portals: [
                (id: 1, from: 1, kind: Door, centre: (10.0, 1.1, 15.0),
                 normal: (-1.0, 0.0, 0.0), half_extents: (0.5, 1.1)),
                (id: 2, from: 1, to: Some(2), kind: Door, door: Some(77),
                 centre: (40.0, 1.1, 15.0), normal: (1.0, 0.0, 0.0), half_extents: (0.5, 1.1)),
            ],
            objects: [
                (guid: 1, cell: (0, 512, 512, 0), mesh: "props/spike.obj",
                 position: (60.0, 0.0, 60.0)),
                (guid: 2, interior: Some(1), mesh: "props/spike.obj",
                 position: (20.3, 0.0, 12.7)),
                (guid: 3, interior: Some(2), mesh: "props/spike.obj",
                 position: (44.4, 0.1, 13.3)),
                (guid: 4, interior: Some(2), mesh: "props/spike.obj",
                 position: (47.123, 1.7, 18.9)),
            ],
        )"#,
    )
    .unwrap();
    let out = project.0.join("out");
    let report = cook_world_hlod(
        &project.0,
        &content,
        &file,
        Some(&out),
        &HlodSettings::default(),
    )
    .unwrap();
    assert_eq!((report.interiors, report.portals), (2, 2));
    let manifest = std::fs::read(report.manifest.unwrap()).unwrap();
    // Every other file is an asset's bytes, named by its id.
    let disk: Vec<(AssetId, Vec<u8>)> = std::fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e != "manifest"))
        .map(|path| {
            let id = path.file_stem().unwrap().to_str().unwrap();
            let id = AssetId(u128::from_str_radix(id, 16).unwrap());
            (id, std::fs::read(&path).unwrap())
        })
        .collect();
    let Some(mut rig) = Rig::open(manifest, disk) else {
        return;
    };
    let (hall, store) = (InteriorId(1), InteriorId(2));
    let host = CellId::new(0, 512, 512, 0).unwrap();
    // In the hall, 25 m from the closed inner door.
    let inside = WorldPos(DVec3::new(15.0, 1.1, 15.0));
    rig.run(inside, 20);
    assert_eq!(rig.partition.interior_state(hall), CellState::Active);
    assert_eq!(rig.partition.interior_state(store), CellState::Loaded);
    let spike = |x, y, z| WorldPos(DVec3::new(x, y, z));
    assert_placed(&rig, hall, host, &[spike(20.3, 0.0, 12.7)]);
    assert!(rig.statics.interior_instances(store).is_empty());

    assert!(rig.partition.set_portal_openness(PortalId(2), 1.0));
    rig.run(inside, 20);
    assert_eq!(rig.partition.interior_state(store), CellState::Active);
    assert_placed(
        &rig,
        store,
        host,
        &[spike(44.4, 0.1, 13.3), spike(47.123, 1.7, 18.9)],
    );
    assert_eq!(rig.partition.stats().interior_pop_ins_now, 0);
    assert_eq!(rig.statics.instances(host, None).len(), 1);
    // Every instance in the scene is one of the three sets'.
    let sets: BTreeSet<u64> = [
        rig.statics.instances(host, None),
        rig.statics.interior_instances(hall),
        rig.statics.interior_instances(store),
    ]
    .concat()
    .iter()
    .map(|id| id.to_bits())
    .collect();
    assert_eq!(sets.len(), 4);
    assert_eq!(rig.renderer.scene().len(), 4);
}
