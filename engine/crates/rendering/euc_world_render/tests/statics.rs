//! REND-31: a streamed world's static meshes reach the renderer's compact scene through
//! `WorldStatics`, and the renderer's origin follows world partition's. Every test streams a
//! cooked manifest through a real `WorldPartition`, 100 km from the world origin. They need a
//! device for the GPU scene (lavapipe in CI) and return early without an adapter.
//!
//! WPART-35: the payloads and the manifest come from the world cook's `build_static_meshes`,
//! and a payload whose header names another cell fails its cell.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceId, MeshData, Renderer, RendererDesc, View, ViewId,
    FLAG_CAST_SHADOW,
};
use euc_rhi::Device;
use euc_world::{
    CellId, CellState, DataLayerId, DataLayerKind, GridDesc, LayerState, ManifestLayer,
    PartitionRole, PlannerConfig, PlannerSource, ScriptedIo, SourcePriority, StaticMesh,
    StreamConfig, WorldManifest, WorldPartition,
};
use euc_world_cook::{build_static_meshes, ManifestBuilder, StaticMeshObject, StaticMeshPayload};
use euc_world_render::{static_cell_frame, StaticAssets, WorldStatics};

const ROCK: AssetId = AssetId(0x0B0C);
const SPIRE: AssetId = AssetId(0x0B0D);
const NIGHT: DataLayerId = DataLayerId(3);
const WORLD: AssetId = AssetId(0xE0C4_1157);
/// Leaf cells per side of the test grid: 2,048 leaves of 128 m, so the world reaches 131 km.
const SIZE_LOG2: u8 = 11;
/// The first cell of the row, about 100 km from the world origin on X and Z.
const FIRST: u32 = 1_805;
const ROW: u32 = 12;
const MESHES_PER_CELL: usize = 20;

fn grid() -> GridDesc {
    GridDesc::new(128.0, 8, SIZE_LOG2, 64.0).unwrap()
}

fn leaf(x: u32) -> CellId {
    CellId::new(0, x, FIRST, 0).unwrap()
}

/// A xorshift stream of values in 0..1.
fn stream(seed: u64) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// `MESHES_PER_CELL` rocks inside `cell`, between 0 and 60 m up, turned and sized at random.
fn rocks(cell: CellId, seed: u64) -> Vec<StaticMesh> {
    let mut next = stream(seed);
    let b = cell.bounds(&grid());
    (0..MESHES_PER_CELL)
        .map(|_| {
            let q = [next() - 0.5, next() - 0.5, next() - 0.5, next() - 0.5];
            let len = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-9);
            let [x, y, z, w] = q.map(|v| (v / len) as f32);
            let s = 0.5 + next() as f32 * 3.0;
            StaticMesh {
                mesh: ROCK,
                material: AssetId::NONE,
                position: WorldPos(DVec3::new(
                    b.min.0.x + next() * 127.9,
                    next() * 60.0,
                    b.min.0.z + next() * 127.9,
                )),
                rotation: Quat { x, y, z, w },
                scale: Vec3::new(s, s, s),
                flags: FLAG_CAST_SHADOW,
            }
        })
        .collect()
}

type Payload = (CellId, Option<DataLayerId>, Vec<StaticMesh>);

struct Rig {
    device: Device,
    renderer: Renderer,
    partition: WorldPartition,
    statics: WorldStatics,
    io: ScriptedIo,
    world: World,
    assets: Assets,
    tick: u64,
    /// The meshes of each set, as cooked.
    cooked: BTreeMap<(CellId, Option<DataLayerId>), Vec<StaticMesh>>,
}

struct Assets {
    rock: GeometryId,
    /// The spire's geometry, once `spire_in` reaches 0.
    spire: GeometryId,
    spire_in: u32,
    asked: u32,
}

impl StaticAssets for Assets {
    fn geometry(&mut self, mesh: AssetId) -> Option<GeometryId> {
        self.asked += 1;
        match mesh {
            ROCK => Some(self.rock),
            SPIRE if self.spire_in == 0 => Some(self.spire),
            _ => None,
        }
    }
}

impl Rig {
    fn new(payloads: &[Payload]) -> Option<Rig> {
        Self::cooked(payloads, |_| {})
    }

    /// A rig whose world the world cook cooks from `payloads`' meshes, each set's meshes
    /// given rising guids so the cook keeps their order; `tamper` may change the cooked
    /// payloads before they reach the disk.
    fn cooked(
        payloads: &[Payload],
        tamper: impl FnOnce(&mut Vec<StaticMeshPayload>),
    ) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let meshes = renderer.scene_mut().meshes_mut();
        let rock = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let rock = meshes.single(rock).unwrap();
        let spire = meshes.upload(&device, &MeshData::cube(0.25)).unwrap();
        let spire = meshes.single(spire).unwrap();

        let mut builder = ManifestBuilder::new(grid());
        builder.add_layer(ManifestLayer {
            id: NIGHT,
            kind: DataLayerKind::TimeOfDay,
            priority: 0,
            replicated: false,
        });
        let mut io = ScriptedIo::new(7);
        let mut cooked = BTreeMap::new();
        let mut objects = Vec::new();
        for (cell, layer, meshes) in payloads {
            for mesh in meshes {
                objects.push(StaticMeshObject {
                    guid: objects.len() as u64 + 1,
                    cell: *cell,
                    layer: *layer,
                    mesh: mesh.mesh,
                    material: mesh.material,
                    position: mesh.position,
                    rotation: mesh.rotation,
                    scale: mesh.scale,
                    flags: mesh.flags,
                });
            }
            cooked.insert((*cell, *layer), meshes.clone());
        }
        let mut build = build_static_meshes(&grid(), WORLD, &objects).expect("cooks");
        assert_eq!(build.payloads.len(), payloads.len());
        build.add_to_manifest(&mut builder);
        tamper(&mut build.payloads);
        for payload in build.payloads {
            io.insert(payload.asset, 0, payload.bytes);
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut partition = WorldPartition::new(
            manifest,
            PartitionRole::Client,
            PlannerConfig::default(),
            StreamConfig::default(),
        );
        let statics = WorldStatics::new();
        partition
            .register_payload_kind(Box::new(statics.payload_kind()))
            .unwrap();
        Some(Rig {
            device,
            renderer,
            partition,
            statics,
            io,
            world: World::new(WorldDesc::default()),
            assets: Assets {
                rock,
                spire,
                spire_in: 0,
                asked: 0,
            },
            tick: 0,
            cooked,
        })
    }

    /// Runs `ticks` ticks with one source at `at`, syncing the statics after each.
    fn run(&mut self, at: WorldPos, ticks: u32) {
        let source = [PlannerSource::new(at, SourcePriority::Player)];
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            self.partition
                .update_with_sources(self.tick, &source, &mut self.world, &mut self.io);
            self.assets.spire_in = self.assets.spire_in.saturating_sub(1);
            self.statics
                .sync(&self.partition, &mut self.renderer, &mut self.assets);
        }
    }

    /// The active cells that have a base payload, ascending.
    fn active_with_statics(&self) -> Vec<CellId> {
        self.cooked
            .keys()
            .filter(|(c, l)| l.is_none() && self.partition.cell_state(*c) == CellState::Active)
            .map(|(c, _)| *c)
            .collect()
    }

    /// Checks every live set against its cooked meshes: one static cell with the set's frame,
    /// every mesh spawned in order, compact, and within half a quantisation step (and an `f32`
    /// rounding) of its `f64` position.
    fn check_live(&self, sets: &[(CellId, Option<DataLayerId>)]) {
        let scene = self.renderer.scene();
        for key in sets {
            let meshes = &self.cooked[key];
            let static_cell = self
                .statics
                .static_cell(key.0, key.1)
                .unwrap_or_else(|| panic!("{key:?} has no static cell"));
            let frame = scene.static_cell_frame(static_cell).unwrap();
            assert_eq!(frame, static_cell_frame(key.0, &grid(), meshes));
            let ids: Vec<InstanceId> = self.statics.instances(key.0, key.1);
            assert_eq!(ids.len(), meshes.len());
            let bound = frame.max_error_m(euc_math::QuantBits::U24);
            for (id, mesh) in ids.iter().zip(meshes) {
                assert_eq!(scene.is_compact(*id), Some(true));
                let record = scene.static_instance(*id).unwrap();
                let got = record.position(&frame).0;
                let want = mesh.position.0;
                assert!(
                    (got.x - want.x).abs() <= bound.x + 1.0e-9
                        && (got.y - want.y).abs() <= bound.y + 1.0e-9
                        && (got.z - want.z).abs() <= bound.z + 1.0e-9,
                    "{got:?} against {want:?}"
                );
            }
        }
    }

    fn render(&mut self, at: WorldPos) {
        let target = WorldPos(DVec3::new(at.0.x + 10.0, at.0.y - 2.0, at.0.z + 10.0));
        let view = View::perspective(ViewId(0), at, 1.0, 32, 32).looking_at(target);
        self.renderer
            .render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
    }
}

fn row() -> Vec<Payload> {
    (0..ROW)
        .map(|x| {
            (
                leaf(FIRST + x),
                None,
                rocks(leaf(FIRST + x), 0x5EED + u64::from(x)),
            )
        })
        .collect()
}

fn centre(cell: CellId) -> WorldPos {
    let c = cell.bounds(&grid()).center();
    WorldPos(DVec3::new(c.0.x, 0.0, c.0.z))
}

#[test]
fn streamed_statics_reach_the_scene() {
    let Some(mut rig) = Rig::new(&row()) else {
        return;
    };
    let mut seen = 0;
    for x in 0..ROW {
        rig.run(centre(leaf(FIRST + x)), 15);
        let active = rig.active_with_statics();
        assert!(!active.is_empty());
        seen = seen.max(active.len());
        let counters = rig.statics.counters();
        assert_eq!(counters.live_cells as usize, active.len(), "at cell {x}");
        assert_eq!(
            rig.renderer.scene().static_cell_count() as usize,
            active.len()
        );
        assert_eq!(counters.instances as usize, active.len() * MESHES_PER_CELL);
        assert_eq!(counters.compact, counters.instances);
        assert_eq!(counters.waiting, 0);
        assert_eq!(rig.renderer.scene().compact_len(), counters.compact);
        assert_eq!(rig.renderer.scene().len(), counters.instances);
        let sets: Vec<_> = active.iter().map(|c| (*c, None)).collect();
        rig.check_live(&sets);
    }
    // The walk loaded and unloaded cells along the way.
    assert!(seen > 1 && seen < ROW as usize, "{seen} cells at once");
    assert_eq!(rig.partition.cell_state(leaf(FIRST)), CellState::Unloaded);
    // Far away from all of it: the scene is empty again.
    rig.run(WorldPos(DVec3::new(-100_000.0, 0.0, -100_000.0)), 20);
    assert!(rig.active_with_statics().is_empty());
    let counters = rig.statics.counters();
    assert_eq!(
        (counters.live_cells, counters.instances, counters.staged),
        (0, 0, 0)
    );
    assert_eq!(rig.renderer.scene().len(), 0);
    assert_eq!(rig.renderer.scene().static_cell_count(), 0);
}

#[test]
fn the_scene_origin_follows_the_partition() {
    let Some(mut rig) = Rig::new(&row()) else {
        return;
    };
    let here = centre(leaf(FIRST + 3));
    rig.run(here, 15);
    let origin = rig.partition.local_origin();
    // The partition moved its origin to a grid point near the source.
    assert!(origin.0.x > 99_000.0 && (origin.0.x - here.0.x).abs() <= 2_000.0);
    assert_eq!(rig.renderer.external_origin(), Some(origin));
    rig.render(WorldPos(DVec3::new(here.0.x, 20.0, here.0.z)));
    assert_eq!(rig.renderer.scene().origin(), origin);
    rig.check_live(
        &rig.active_with_statics()
            .iter()
            .map(|c| (*c, None))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn a_mesh_waits_for_its_assets() {
    let cell = leaf(FIRST);
    let mut meshes = rocks(cell, 9);
    meshes[4].mesh = SPIRE;
    meshes[11].mesh = SPIRE;
    let Some(mut rig) = Rig::new(&[(cell, None, meshes)]) else {
        return;
    };
    rig.assets.spire_in = 1_000;
    rig.run(centre(cell), 15);
    assert_eq!(rig.partition.cell_state(cell), CellState::Active);
    let counters = rig.statics.counters();
    assert_eq!(counters.instances as usize, MESHES_PER_CELL - 2);
    assert_eq!(counters.waiting, 2);
    // Asked again on every tick, and only for what waits.
    let asked = rig.assets.asked;
    rig.run(centre(cell), 1);
    assert_eq!(rig.assets.asked, asked + 2);
    rig.assets.spire_in = 3;
    rig.run(centre(cell), 2);
    assert_eq!(rig.statics.counters().waiting, 2);
    rig.run(centre(cell), 1);
    let counters = rig.statics.counters();
    assert_eq!(counters.waiting, 0);
    assert_eq!(counters.instances as usize, MESHES_PER_CELL);
    assert_eq!(counters.compact, counters.instances);
}

#[test]
fn what_does_not_fit_is_stored_full() {
    let cell = leaf(FIRST + 1);
    let mut meshes = rocks(cell, 11);
    // Stretched, and mirrored: the compact record holds one positive scale.
    meshes[2].scale = Vec3::new(1.0, 4.0, 1.0);
    meshes[7].scale = Vec3::new(-1.0, 1.0, 1.0);
    let Some(mut rig) = Rig::new(&[(cell, None, meshes)]) else {
        return;
    };
    rig.run(centre(cell), 15);
    let counters = rig.statics.counters();
    assert_eq!(counters.instances as usize, MESHES_PER_CELL);
    assert_eq!(counters.compact as usize, MESHES_PER_CELL - 2);
    let ids = rig.statics.instances(cell, None);
    assert_eq!(rig.renderer.scene().is_compact(ids[2]), Some(false));
    assert_eq!(rig.renderer.scene().is_compact(ids[7]), Some(false));
    assert_eq!(
        rig.renderer
            .scene()
            .static_cell_len(rig.statics.static_cell(cell, None).unwrap()),
        Some(MESHES_PER_CELL as u32)
    );
    // They leave with their cell.
    rig.run(WorldPos(DVec3::new(-100_000.0, 0.0, -100_000.0)), 20);
    assert_eq!(rig.renderer.scene().len(), 0);
}

#[test]
fn a_layer_brings_its_statics_and_takes_them_away() {
    let cell = leaf(FIRST + 2);
    let lamps: Vec<StaticMesh> = rocks(cell, 21).into_iter().take(5).collect();
    let Some(mut rig) = Rig::new(&[(cell, None, rocks(cell, 20)), (cell, Some(NIGHT), lamps)])
    else {
        return;
    };
    rig.run(centre(cell), 15);
    assert_eq!(rig.statics.counters().instances as usize, MESHES_PER_CELL);
    assert!(rig.statics.static_cell(cell, Some(NIGHT)).is_none());

    rig.partition
        .set_layer_state(NIGHT, LayerState::Active, rig.tick)
        .unwrap();
    rig.run(centre(cell), 15);
    assert_eq!(
        rig.statics.counters().instances as usize,
        MESHES_PER_CELL + 5
    );
    assert_eq!(rig.renderer.scene().static_cell_count(), 2);
    rig.check_live(&[(cell, None), (cell, Some(NIGHT))]);

    rig.partition
        .set_layer_state(NIGHT, LayerState::Inactive, rig.tick)
        .unwrap();
    rig.run(centre(cell), 15);
    assert_eq!(rig.statics.counters().instances as usize, MESHES_PER_CELL);
    assert!(rig.statics.static_cell(cell, Some(NIGHT)).is_none());
    assert_eq!(rig.renderer.scene().static_cell_count(), 1);
    rig.check_live(&[(cell, None)]);
    let _ = &rig.device;
}

/// WPART-35: a payload whose header names another cell, as a cook or packaging mistake would
/// give, fails the cell it was loaded for with `PayloadDecode`, and draws nothing; the cell
/// beside it, with its own payload, streams as before.
#[test]
fn a_payload_with_another_cells_header_fails_its_cell() {
    let (a, b) = (leaf(FIRST + 2), leaf(FIRST + 3));
    let Some(mut rig) = Rig::cooked(&[(a, None, rocks(a, 30)), (b, None, rocks(b, 31))], |p| {
        // Cell a's asset gets cell b's bytes.
        let b_bytes = p.iter().find(|p| p.cell == b).unwrap().bytes.clone();
        p.iter_mut().find(|p| p.cell == a).unwrap().bytes = b_bytes;
    }) else {
        return;
    };
    rig.run(centre(a), 15);
    let why = rig
        .partition
        .streamer()
        .failure(a)
        .expect("cell a failed")
        .to_string();
    assert!(why.contains("static_meshes"), "{why}");
    assert!(why.contains("not this cell"), "{why}");
    assert!(rig.statics.static_cell(a, None).is_none());
    assert_eq!(rig.partition.cell_state(b), CellState::Active);
    rig.check_live(&[(b, None)]);
    let _ = &rig.device;
}
