//! LGT-37: a generated world's baked lighting, cooked into cell payloads and streamed back.
//! Six 16 m leaf cells in a row (ground tiles; a lightmapped slab and a lamp in one of them)
//! are baked at three times of day by the cell bake (LGT-22) through a scratch cache, written
//! as `baked_lighting` and `baked_lighting_key` payloads into a `ManifestBuilder` world, and
//! streamed through a real `WorldPartition` and `ScriptedIo` into lighting: pages and atlases
//! come and go with their cells, only the keys the sun's pair names are read, and each cell's
//! page holds the volume its bake made. The run time needs a device for the GPU scene (lavapipe
//! in CI) and returns early without one; the cook test needs none.
//!
//! WPART-46: the same world with a room in the lit cell, whose lightmapped slab has an atlas of its
//! own that comes and goes with the room.
//!
//! LGT-66: that world as the two cook commands make it, with nothing added by hand.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{World, WorldDesc};
use euc_lighting::components::{LightCommon, PointLight, SkyLight};
use euc_lighting::time_keys::key_blend;
use euc_lighting::{
    BakedCellLighting, GiMethod, LightDesc, LightKey, LightPlace, LightingFeature, LightingHandle,
    LightingSettings, LightmapReceiver, PagedCell, PagedProbes, ShadowMethod, LIT_HDR,
};
use euc_lighting_bake::{
    baked_cell_payloads, baked_interior_payloads, generate_lightmap_uvs, point_light, BakeContent,
    BakeMaterial, BakeSun, CellBake, CellBakeSettings, CellBaker, CellPayload, InteriorBake,
    InteriorPayload, LightmapMesh, LightmapSettings, StaticLighting, TimeKey, UvSettings,
    STATIC_LIGHTING_KIND,
};
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, MaterialId, MaterialParams, MeshData, QualityTier,
    Renderer, RendererDesc, View, ViewId, FLAG_CAST_SHADOW, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::Device;
use euc_world::{
    CellId, CellState, GridDesc, InteriorId, PartitionRole, PayloadRecord, PlannerConfig,
    PlannerSource, PortalId, PortalKind, PortalRecord, ScriptedIo, SourcePriority, StaticMesh,
    StaticMeshes, StreamConfig, WorldManifest, WorldPartition, STATIC_MESHES_KIND,
};
use euc_world_cook::{InteriorDesc, ManifestBuilder};
use euc_world_render::{
    world_lamp_key, LampId, StaticAssets, WorldBakedLighting, WorldLamps, WorldStatics,
};

#[path = "../../euc_lighting_bake/tests/common/slab.rs"]
mod slab_source;

const GROUND: AssetId = AssetId(0x6_0001);
const SLAB: AssetId = AssetId(0x6_0002);
/// A unit cube round its centre, closed.
const BOX: AssetId = AssetId(0x6_0003);
const WORLD: AssetId = AssetId(0xe0c4_1157);
const FIRST: u32 = 8;
const CELLS: u32 = 6;
/// The cell with the lightmapped slab and the lamp.
const LIT: u32 = 9;

fn grid() -> GridDesc {
    GridDesc::new(16.0, 3, 5, 64.0).unwrap()
}

fn leaf(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

fn corner(cell: CellId) -> WorldPos {
    let b = cell.bounds(&grid());
    WorldPos(DVec3::new(b.min.0.x, 0.0, b.min.0.z))
}

#[derive(Default)]
struct Content {
    payloads: BTreeMap<AssetId, Vec<u8>>,
    meshes: BTreeMap<AssetId, Vec<u8>>,
}

impl BakeContent for Content {
    fn payload(&self, asset: AssetId) -> Result<Vec<u8>, String> {
        self.payloads
            .get(&asset)
            .cloned()
            .ok_or_else(|| "no payload".into())
    }
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.meshes
            .get(&mesh)
            .cloned()
            .ok_or_else(|| "no mesh".into())
    }
    fn material(&self, _material: AssetId) -> Result<BakeMaterial, String> {
        Ok(BakeMaterial::diffuse([0.5; 3]))
    }
}

fn cooked(positions: Vec<[f32; 3]>, indices: Vec<u32>, uv1: Vec<[f32; 2]>) -> Vec<u8> {
    encode_cooked_mesh(&MeshIr {
        name: "m".into(),
        normals: positions.iter().map(|_| [0.0, 1.0, 0.0]).collect(),
        positions,
        indices,
        uv1,
        ..MeshIr::default()
    })
    .unwrap()
}

fn placed(mesh: AssetId, position: WorldPos, scale: Vec3) -> StaticMesh {
    StaticMesh {
        mesh,
        material: AssetId::NONE,
        position,
        rotation: Quat::IDENTITY,
        scale,
        flags: 0,
    }
}

/// The 4 m slab with its lightmap UVs.
fn slab() -> LightmapMesh {
    let slab = LightmapMesh::grid([4.0, 4.0], 2);
    generate_lightmap_uvs(&slab, &UvSettings::default())
        .unwrap()
        .apply(&slab)
}

/// The cooked world before its bake: each cell's statics and the lit cell's lamp.
fn world() -> (ManifestBuilder, Content) {
    let mut content = Content::default();
    content.meshes.insert(
        GROUND,
        cooked(
            vec![
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            ],
            vec![0, 1, 2, 0, 2, 3],
            Vec::new(),
        ),
    );
    let lit = slab();
    content.meshes.insert(
        SLAB,
        cooked(
            lit.positions.clone(),
            lit.indices.clone(),
            lit.uvs.clone().unwrap(),
        ),
    );
    let mut manifest = ManifestBuilder::new(grid());
    let mut next = 0x10_0000u128;
    let mut add = |m: &mut ManifestBuilder, c: &mut Content, cell, kind, bytes: Vec<u8>| {
        next += 1;
        let asset = AssetId(next);
        m.add_payload(
            cell,
            PayloadRecord {
                kind,
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        m.include_height(cell, 0.0, 3.0);
        c.payloads.insert(asset, bytes);
    };
    for x in FIRST..FIRST + CELLS {
        let cell = leaf(x);
        let mut meshes = vec![placed(GROUND, corner(cell), Vec3::new(16.0, 1.0, 16.0))];
        if x == LIT {
            meshes.push(placed(
                SLAB,
                corner(cell).offset(Vec3::new(6.0, 0.01, 6.0)),
                Vec3::ONE,
            ));
            let lamp = point_light(
                corner(cell).offset(Vec3::new(8.0, 2.0, 8.0)),
                &LightCommon::default(),
                &PointLight::default(),
            );
            let bytes = StaticLighting::new(vec![lamp], Vec::new())
                .encode()
                .unwrap();
            add(
                &mut manifest,
                &mut content,
                cell,
                STATIC_LIGHTING_KIND,
                bytes,
            );
        }
        let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
        add(&mut manifest, &mut content, cell, STATIC_MESHES_KIND, bytes);
    }
    (manifest, content)
}

/// Three times of day: morning, noon and evening, each named by its sun.
fn key_suns() -> [Vec3; 3] {
    [
        Vec3::new(0.9, 0.3, 0.1).normalize_or_zero(),
        Vec3::new(0.0, 1.0, 0.2).normalize_or_zero(),
        Vec3::new(-0.9, 0.3, 0.1).normalize_or_zero(),
    ]
}

fn settings() -> CellBakeSettings {
    let keys = key_suns()
        .iter()
        .enumerate()
        .map(|(k, d)| TimeKey {
            sun: Some(BakeSun {
                direction: [d.x, d.y, d.z],
                illuminance: [5.0 + k as f32; 3],
            }),
            sky_upper: [0.3, 0.4, 0.6],
            sky_lower: [0.05; 3],
        })
        .collect();
    let mut s = CellBakeSettings::new(keys);
    s.rays_per_probe = 16;
    s.margin_m = 4.0;
    s.min_spacing_m = 4.0;
    s.lightmap = Some(LightmapSettings::new().with_density(1.0).with_samples(2));
    s.capture_samples = 0;
    s
}

struct Cooked {
    manifest: Vec<u8>,
    payloads: BTreeMap<AssetId, Vec<u8>>,
    bakes: Vec<CellBake>,
    added: Vec<CellPayload>,
    rooms: Vec<InteriorBake>,
    room_added: Vec<InteriorPayload>,
    /// The slab's mesh.
    slab: AssetId,
}

/// Bakes the world on `workers` workers and adds its baked lighting payloads to the manifest.
fn cook(workers: usize) -> Cooked {
    cook_world(world(), workers, |_| {})
}

/// [`cook`] for `world`, its interiors too; `tamper` may change their payloads first.
fn cook_world(
    world: (ManifestBuilder, Content),
    workers: usize,
    tamper: impl FnOnce(&mut Vec<InteriorPayload>),
) -> Cooked {
    cook_with(world, workers, &settings(), &key_suns(), tamper)
}

/// [`cook_world`] with these settings, whose keys are named by `suns`.
fn cook_with(
    (mut manifest, content): (ManifestBuilder, Content),
    workers: usize,
    settings: &CellBakeSettings,
    suns: &[Vec3],
    tamper: impl FnOnce(&mut Vec<InteriorPayload>),
) -> Cooked {
    let before = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    // A cache folder of this call's own: several tests cook at once (VER-35).
    let dir = euc_verify_harness::scratch_dir(&format!("euc-baked-stream-cache{workers}"));
    let runner = StepRunner::new(Arc::new(DerivedDataCache::open(&dir, 1 << 32).unwrap()))
        .with_workers(workers);
    let baker = CellBaker {
        runner: &runner,
        content: &content,
    };
    let bakes = baker.bake_world(&before, settings).unwrap();
    let rooms = baker.bake_interiors(&before, settings).unwrap();
    let mut added = Vec::new();
    for bake in &bakes {
        added.extend(baked_cell_payloads(WORLD, bake, suns).unwrap());
    }
    let mut room_added = Vec::new();
    for room in &rooms {
        room_added.extend(baked_interior_payloads(WORLD, room, suns).unwrap());
    }
    tamper(&mut room_added);
    let mut payloads = content.payloads;
    for p in &room_added {
        manifest.add_interior_payload(p.interior, p.record);
        payloads.insert(p.record.asset, p.bytes.clone());
    }
    for p in &added {
        manifest.add_payload(p.cell, p.record);
        payloads.insert(p.record.asset, p.bytes.clone());
    }
    drop(runner);
    drop(dir);
    Cooked {
        manifest: manifest.finish().unwrap(),
        payloads,
        bakes,
        added,
        rooms,
        room_added,
        slab: SLAB,
    }
}

#[test]
fn the_cook_is_the_same_bytes_on_any_worker_count() {
    let (one, four) = (cook(1), cook(4));
    assert_eq!(one.added, four.added);
    assert_eq!(one.manifest, four.manifest);
    // An index a cell and a payload a key; only the lit cell has an atlas and receivers.
    assert_eq!(one.added.len(), (CELLS * 4) as usize);
    for bake in &one.bakes {
        let index = one
            .added
            .iter()
            .find(|p| {
                p.cell == bake.cell
                    && p.record.kind == euc_world::payload_kind_hash("baked_lighting")
            })
            .unwrap();
        let index = BakedCellLighting::decode(&index.bytes).unwrap();
        assert_eq!(index.keys.len(), 3);
        if bake.cell == leaf(LIT) {
            assert_eq!(index.receivers.len(), 1);
            assert_eq!(index.casters, vec![0]);
            assert_eq!(index.channel_lights.len(), 1);
            assert_eq!(index.channel_lights[0].cell, leaf(LIT).to_bits());
        } else {
            assert!(index.lightmap.is_none() && index.receivers.is_empty());
        }
    }
}

struct Assets {
    cube: GeometryId,
    slab: GeometryId,
    slab_mesh: AssetId,
    /// The world folder's own meshes, drawn instead of the cube (LGT-71); empty in most rigs.
    files: BTreeMap<AssetId, GeometryId>,
    /// A mesh with none of these is drawn with the default material.
    materials: BTreeMap<AssetId, MaterialId>,
}

impl StaticAssets for Assets {
    fn geometry(&mut self, mesh: AssetId) -> Option<GeometryId> {
        if let Some(own) = self.files.get(&mesh) {
            return Some(*own);
        }
        Some(if mesh == self.slab_mesh {
            self.slab
        } else {
            self.cube
        })
    }

    fn material(&mut self, material: AssetId) -> Option<MaterialId> {
        let known = self.materials.get(&material).copied();
        Some(known.unwrap_or(MaterialId::DEFAULT))
    }
}

struct Rig {
    renderer: Renderer,
    lighting: LightingHandle,
    partition: WorldPartition,
    statics: WorldStatics,
    baked: WorldBakedLighting,
    /// With none, the lit cell's lamp is light 7, set by the test.
    lamps: Option<WorldLamps>,
    io: ScriptedIo,
    world: World,
    assets: Assets,
    tick: u64,
    cooked: Cooked,
}

impl Rig {
    fn new(latency: u32) -> Option<Rig> {
        Self::over(latency, || cook(1))
    }

    /// A rig over what `cook` makes, which is not called without a device.
    fn over(latency: u32, cook: impl FnOnce() -> Cooked) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        renderer.add_feature(Box::new(feature)).unwrap();
        let meshes = renderer.scene_mut().meshes_mut();
        let cube = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let cube = meshes.single(cube).unwrap();
        let lit = slab();
        let mut mesh = MeshData::new(lit.positions.clone(), lit.indices.clone());
        mesh.normals = vec![[0.0, 1.0, 0.0]; lit.positions.len()];
        mesh.uvs = vec![[0.0; 2]; lit.positions.len()];
        mesh.uv1 = lit.uvs.clone().unwrap();
        let slab = meshes.upload(&device, &mesh).unwrap();
        let slab = meshes.single(slab).unwrap();
        let cooked = cook();
        let mut io = ScriptedIo::new(5);
        io.set_latency(latency, 0);
        for (asset, bytes) in &cooked.payloads {
            io.insert(*asset, 0, bytes.clone());
        }
        let mut planner = PlannerConfig::default();
        planner.load_radius_m[0] = 4.0;
        planner.keep_margin = 0.0;
        planner.lookahead_s = 0.0;
        let mut partition = WorldPartition::new(
            WorldManifest::open(cooked.manifest.clone()).unwrap(),
            PartitionRole::Client,
            planner,
            StreamConfig::default(),
        );
        let statics = WorldStatics::new();
        partition
            .register_payload_kind(Box::new(statics.payload_kind()))
            .unwrap();
        let baked = WorldBakedLighting::new();
        baked.register(&mut partition).unwrap();
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(0.0, -1.0, 0.0), 10.0).with_shadows(true),
        );
        Some(Rig {
            renderer,
            lighting,
            partition,
            statics,
            baked,
            lamps: None,
            io,
            world: World::new(WorldDesc::default()),
            assets: Assets {
                cube,
                slab,
                slab_mesh: cooked.slab,
                files: BTreeMap::new(),
                materials: BTreeMap::new(),
            },
            tick: 0,
            cooked,
        })
    }

    /// The world file's lamps are streamed from now on; before the first tick.
    fn with_lamps(mut self) -> Rig {
        let lamps = WorldLamps::new();
        lamps.register(&mut self.partition).unwrap();
        self.lamps = Some(lamps);
        self
    }

    /// `ticks` ticks with a source at `x` metres along the row, then a frame each.
    fn run(&mut self, x: f64, ticks: u32) {
        let at = corner(leaf(FIRST)).offset(Vec3::new(x as f32, 1.0, 8.0));
        let source = [PlannerSource::new(at, SourcePriority::Player)];
        let view = View::perspective(ViewId(0), at.offset(Vec3::new(0.0, 4.0, 20.0)), 1.0, 16, 16)
            .looking_at(at);
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            self.partition
                .update_with_sources(self.tick, &source, &mut self.world, &mut self.io);
            self.statics
                .sync(&self.partition, &mut self.renderer, &mut self.assets);
            let lamp_cell = leaf(LIT).to_bits();
            let streamed = self.lamps.is_some();
            if let Some(lamps) = &self.lamps {
                lamps.sync(&self.partition, &self.lighting);
            }
            self.baked.sync(
                &self.partition,
                &mut self.io,
                &self.lighting,
                &self.statics,
                &mut |l| match streamed {
                    true => Some(WorldLamps::light_key(l)),
                    false => (l.cell == lamp_cell).then_some(LightKey::User(7)),
                },
            );
            self.renderer
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
    }

    fn active(&self) -> Vec<CellId> {
        (FIRST..FIRST + CELLS)
            .map(leaf)
            .filter(|c| self.partition.cell_state(*c) == CellState::Active)
            .collect()
    }

    fn bake(&self, cell: CellId) -> &CellBake {
        self.cooked.bakes.iter().find(|b| b.cell == cell).unwrap()
    }

    /// The keys the sun's pair names for the current key sun.
    fn wanted(&self) -> Vec<usize> {
        let sun = self.lighting.time_key_stats().to_sun.unwrap();
        key_blend(&key_suns(), &[true; 3], sun).unwrap().reads()
    }
}

#[test]
fn cook_to_runtime_round_trip() {
    let Some(mut rig) = Rig::new(1) else {
        return;
    };
    rig.lighting.set_key_sun(Some(key_suns()[1]));
    rig.run(24.0, 12);
    let active = rig.active();
    assert!(
        !active.is_empty() && active.len() < CELLS as usize,
        "{active:?}"
    );
    assert!(active.contains(&leaf(LIT)));
    let wanted = rig.wanted();
    assert_eq!(wanted, vec![1]);
    for cell in &active {
        let keys = rig.baked.loaded_keys(*cell).unwrap();
        assert_eq!(keys, vec![false, true, false], "{cell}");
        // The page holds the bake's volume for the key, bit for bit.
        let got = rig.lighting.probe_cell_volume(cell.to_bits(), 1).unwrap();
        assert_eq!(got, rig.bake(*cell).probes[1].volume, "{cell}");
    }
    let stats = rig.lighting.probe_page_stats();
    assert_eq!(stats.pages as usize, active.len());
    // The lit cell's atlas is placed with its key, and its slab and ground as receiver and
    // caster.
    let atlas = rig.baked.atlas(leaf(LIT)).expect("atlas");
    let counters = rig.baked.counters();
    assert_eq!(counters.receivers, 2);
    let lightmap_keys = rig.lighting.time_key_stats().lightmap_keys;
    assert!(
        lightmap_keys
            .iter()
            .any(|(id, b)| *id == atlas && b.reads() == vec![1]),
        "{lightmap_keys:?}"
    );
    // Only active cells' wanted keys were read; no key payload of an inactive cell.
    for x in FIRST..FIRST + CELLS {
        let cell = leaf(x);
        for k in 0..3 {
            let asset = euc_lighting_bake::baked_lighting_key_asset(WORLD, cell, k);
            let reads = rig.io.requests_for(asset);
            let expect = usize::from(active.contains(&cell) && k == 1);
            assert_eq!(reads, expect, "{cell} key {k}");
        }
    }
    // The paged twin of the active cells' volumes samples each cell as its bake inside its grid.
    let volumes: Vec<_> = active
        .iter()
        .map(|c| (c, rig.bake(*c).probes[1].volume.clone()))
        .collect();
    let paged = PagedProbes::build(
        &volumes
            .iter()
            .map(|(c, v)| {
                let b = c.bounds(&grid());
                PagedCell {
                    footprint_min: b.min,
                    footprint_max: b.max,
                    volume: v,
                    lights: [0; 4],
                }
            })
            .collect::<Vec<_>>(),
        true,
    )
    .unwrap();
    for (c, v) in &volumes {
        let p = corner(**c).offset(Vec3::new(8.0, 3.0, 8.0));
        let (a, b) = (paged.sample(p).unwrap(), v.sample(p).unwrap());
        assert_eq!(a.coeffs[0], b.coeffs[0]);
    }
    assert_eq!(rig.renderer.device().take_validation_errors().len(), 0);
}

#[test]
fn cells_load_and_unload_their_keys() {
    let Some(mut rig) = Rig::new(1) else {
        return;
    };
    rig.lighting.set_key_sun(Some(key_suns()[0]));
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..12 {
        let x = 4.0 + 7.5 * f64::from(step);
        rig.run(x, 6);
        let active = rig.active();
        for x in FIRST..FIRST + CELLS {
            let cell = leaf(x);
            let placed = rig.baked.loaded_keys(cell);
            if active.contains(&cell) {
                seen.insert(cell);
                assert_eq!(placed, Some(vec![true, false, false]), "{cell} at {x}");
                assert_eq!(
                    rig.lighting.probe_cell_keys(cell.to_bits()),
                    Some(vec![true, false, false])
                );
            } else {
                assert_eq!(placed, None, "{cell} should be gone");
                assert_eq!(rig.lighting.probe_cell_keys(cell.to_bits()), None);
            }
        }
        assert_eq!(rig.lighting.probe_page_stats().pages as usize, active.len());
    }
    // The walk crossed every cell, and the lit cell's receivers left with it.
    assert_eq!(seen.len(), CELLS as usize);
    let counters = rig.baked.counters();
    assert_eq!(counters.read_failed, 0);
    if !rig.active().contains(&leaf(LIT)) {
        assert_eq!(counters.receivers, 0);
        assert!(rig.baked.atlas(leaf(LIT)).is_none());
    }
}

#[test]
fn a_sun_sweep_keeps_two_keys_resident() {
    let Some(mut rig) = Rig::new(2) else {
        return;
    };
    let suns = key_suns();
    rig.lighting.set_key_sun(Some(suns[0]));
    rig.run(24.0, 12);
    let active = rig.active();
    let reads_before: Vec<u64> = vec![rig.baked.counters().reads];
    let mut most_cpu = 0;
    let mut most_gpu = 0;
    // From morning to evening through noon, a little each tick.
    for i in 0..=60 {
        let t = i as f32 / 60.0;
        let a = std::f32::consts::PI * (0.1 + 0.8 * t);
        let sun = Vec3::new(a.cos(), a.sin(), 0.1).normalize_or_zero();
        rig.lighting.set_key_sun(Some(sun));
        rig.run(24.0, 1);
        most_cpu = most_cpu.max(rig.baked.counters().most_keys_a_cell);
        most_gpu = most_gpu.max(rig.lighting.probe_page_stats().resident_keys);
        most_gpu = most_gpu.max(rig.lighting.time_key_stats().resident_keys);
    }
    rig.run(24.0, 6);
    assert_eq!(rig.active(), active);
    assert!(most_gpu <= 2, "{most_gpu} keys on the GPU");
    assert!(most_cpu <= 3, "{most_cpu} keys on the CPU");
    // Each active cell read keys 1 and 2 once each during the sweep (key 0 it had).
    let reads = rig.baked.counters().reads - reads_before[0];
    assert_eq!(reads as usize, 2 * active.len());
    let wanted = rig.wanted();
    assert_eq!(wanted, vec![1, 2]);
    for cell in &active {
        assert_eq!(rig.baked.loaded_keys(*cell), Some(vec![false, true, true]));
    }
    assert_eq!(rig.baked.counters().read_failed, 0);
}

#[test]
fn eviction_mid_read_and_mid_blend_is_safe() {
    let Some(mut rig) = Rig::new(4) else {
        return;
    };
    let suns = key_suns();
    rig.lighting.set_key_sun(Some(suns[0]));
    rig.run(24.0, 12);
    let before = rig.active();
    // The sun jumps to halfway between noon and evening: the cells read keys 1 and 2 (slow IO),
    // and the source leaves before they arrive.
    rig.lighting
        .set_key_sun(Some((suns[1] + suns[2]).normalize_or_zero()));
    // The streamer follows the sun lighting followed last frame: one tick late.
    rig.run(24.0, 2);
    assert!(before
        .iter()
        .any(|c| !rig.baked.reading_keys(*c).is_empty()));
    rig.run(88.0, 10);
    let after = rig.active();
    for cell in before.iter().filter(|c| !after.contains(c)) {
        assert!(rig.baked.loaded_keys(*cell).is_none());
        assert!(rig.lighting.probe_cell_keys(cell.to_bits()).is_none());
    }
    let counters = rig.baked.counters();
    assert!(counters.read_cancelled > 0, "{counters:?}");
    assert_eq!(rig.io.outstanding() as u32, counters.reading);
    // Back again: the cells come back, blending keys 1 and 2, and render.
    rig.run(24.0, 16);
    for cell in rig.active() {
        assert_eq!(rig.baked.loaded_keys(cell), Some(vec![false, true, true]));
    }
    assert!(rig.lighting.probe_page_stats().blends > 0);
    assert_eq!(rig.renderer.device().take_validation_errors().len(), 0);
}

#[test]
fn lookup_at_cell_borders() {
    let cooked = cook(1);
    let cells: Vec<(CellId, &euc_lighting::ProbeVolume)> = cooked
        .bakes
        .iter()
        .map(|b| (b.cell, &b.probes[1].volume))
        .collect();
    let build = |seams| {
        PagedProbes::build(
            &cells
                .iter()
                .map(|(c, v)| {
                    let b = c.bounds(&grid());
                    PagedCell {
                        footprint_min: b.min,
                        footprint_max: b.max,
                        volume: v,
                        lights: [0; 4],
                    }
                })
                .collect::<Vec<_>>(),
            seams,
        )
        .unwrap()
    };
    let (seams, plain) = (build(true), build(false));
    let mut worst = (0.0f32, 0.0f32);
    for x in FIRST + 1..FIRST + CELLS {
        let border = corner(leaf(x));
        for (y, z) in [(0.5f32, 8.0f32), (1.5, 3.0), (2.5, 13.0)] {
            let at = |dx: f32| border.offset(Vec3::new(dx, y, z));
            let irr = |p: &PagedProbes, dx: f32| p.sample(at(dx)).unwrap().irradiance(Vec3::Y)[1];
            let scale = irr(&seams, 0.0).abs().max(1e-3);
            let step = (irr(&seams, 1e-3) - irr(&seams, -1e-3)).abs() / scale;
            let raw = (irr(&plain, 1e-3) - irr(&plain, -1e-3)).abs() / scale;
            assert!(step < 1e-2, "border {x} at {y},{z}: step {step}");
            worst = (worst.0.max(step), worst.1.max(raw));
        }
    }
    println!(
        "measure: the largest step in irradiance across a cell border, relative: {:.5} with the \
         seam blend, {:.5} without",
        worst.0, worst.1
    );
}

/// The room of WPART-46's tests, in the lit cell.
const ROOM: InteriorId = InteriorId(3);
/// Where the source stands along the row with the room `Active`, and with it staged only: its
/// host is `Active` at both.
const AT_ROOM: f64 = 29.0;
const AWAY: f64 = 12.5;

/// A point of the room by its offset from its low corner.
fn in_room(x: f32, y: f32, z: f32) -> WorldPos {
    corner(leaf(LIT)).offset(Vec3::new(11.0 + x, y, 10.5 + z))
}

/// [`world`] with a room in the lit cell: a post, then a lightmapped slab.
fn world_with_room() -> (ManifestBuilder, Content) {
    let (mut manifest, mut content) = world();
    manifest.add_interior(InteriorDesc {
        id: ROOM,
        bounds: DAabb {
            min: in_room(0.0, 0.0, 0.0),
            max: in_room(4.5, 3.0, 5.0),
        },
    });
    manifest.add_portal(PortalRecord {
        id: PortalId(1),
        from: ROOM,
        to: None,
        kind: PortalKind::Door,
        flags: 0,
        door: None,
        centre: in_room(2.0, 1.0, 0.0),
        normal: [0.0, 0.0, -1.0],
        half_extents: [0.5, 1.0],
    });
    // The post is an upright tile in the bake and a cube when it is drawn.
    let mut post = placed(GROUND, in_room(1.0, 0.75, 2.0), Vec3::new(0.5, 1.5, 0.5));
    post.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
    let bytes = StaticMeshes {
        cell: leaf(LIT),
        meshes: vec![post, placed(SLAB, in_room(0.25, 0.51, 0.5), Vec3::ONE)],
    }
    .encode()
    .unwrap();
    let asset = AssetId(0x20_0000);
    manifest.add_interior_payload(
        ROOM,
        PayloadRecord {
            kind: STATIC_MESHES_KIND,
            layer: None,
            asset,
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        },
    );
    content.payloads.insert(asset, bytes);
    (manifest, content)
}

fn room_rig(latency: u32) -> Option<Rig> {
    Rig::over(latency, || cook_world(world_with_room(), 1, |_| {}))
}

impl Rig {
    fn room(&self) -> CellState {
        self.partition.interior_state(ROOM)
    }

    /// Nothing of the room is placed: no atlas, no keys and no reads.
    fn assert_no_room(&self) {
        assert_eq!(self.baked.interior_loaded_keys(ROOM), None);
        assert_eq!(self.baked.interior_reading_keys(ROOM), Vec::<usize>::new());
        assert_eq!(self.baked.interior_atlas(ROOM), None);
        assert_eq!(self.baked.counters().live_interiors, 0);
    }

    /// The host's atlas and keys, the pages, and every receiver placed.
    fn host(
        &self,
    ) -> (
        Option<euc_lighting::LightmapId>,
        Option<Vec<bool>>,
        u32,
        u32,
    ) {
        (
            self.baked.atlas(leaf(LIT)),
            self.baked.loaded_keys(leaf(LIT)),
            self.lighting.probe_page_stats().pages,
            self.baked.counters().receivers,
        )
    }

    /// The lit HDR texels of a fresh view into the room, as stored.
    fn hdr(&mut self) -> Vec<u8> {
        let view = View::perspective(ViewId(5), in_room(2.2, 6.0, -1.5), 0.9, 96, 72)
            .looking_at(in_room(2.2, 0.5, 2.5));
        self.lighting.request_capture(&[LIT_HDR]);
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

#[test]
fn a_rooms_atlas_and_probes_come_and_go_with_it() {
    if let Some(rig) = room_rig(1) {
        the_room_comes_and_goes(rig);
    }
}

fn the_room_comes_and_goes(mut rig: Rig) {
    rig.lighting.set_key_sun(Some(key_suns()[1]));
    // Staged: the host is live with its own lighting, and nothing of the room is placed.
    rig.run(AWAY, 16);
    assert_eq!(rig.room(), CellState::Loaded);
    assert_eq!(rig.partition.cell_state(leaf(LIT)), CellState::Active);
    rig.assert_no_room();
    let before = rig.host();
    assert_eq!(before.1, Some(vec![false, true, false]));
    assert_eq!(before.3, 2);

    rig.run(AT_ROOM, 10);
    assert_eq!(rig.room(), CellState::Active);
    let atlas = rig.baked.interior_atlas(ROOM).expect("the room's atlas");
    assert_ne!(Some(atlas), before.0);
    assert_eq!(
        rig.baked.interior_loaded_keys(ROOM),
        Some(vec![false, true, false])
    );
    let blend = rig.lighting.time_key_stats().lightmap_keys;
    assert!(
        blend
            .iter()
            .any(|(id, b)| *id == atlas && b.reads() == vec![1]),
        "{blend:?}"
    );
    // Only the wanted key was asked for.
    for k in 0..3 {
        let asset = euc_lighting_bake::interior_baked_lighting_key_asset(WORLD, ROOM, k);
        assert_eq!(rig.io.requests_for(asset), usize::from(k == 1), "key {k}");
    }
    // The room's slab and post beside the host's slab and ground, and one page of the room's.
    let counters = rig.baked.counters();
    assert_eq!((counters.live_interiors, counters.receivers), (1, 4));
    assert_eq!(counters.live_cells as usize, rig.active().len());
    let stats = rig.lighting.probe_page_stats();
    assert_eq!((stats.cells, stats.rooms), (counters.live_cells, 1));
    assert_eq!(stats.pages as usize, rig.active().len() + 1);
    // A page's one key, of each cell and of the room.
    assert_eq!(stats.loaded_keys, stats.pages);

    // The room goes, and its host is as it was.
    rig.run(AWAY, 16);
    assert_eq!(rig.room(), CellState::Loaded);
    rig.assert_no_room();
    assert_eq!(rig.lighting.probe_page_stats().rooms, 0);
    assert_eq!(rig.host(), before);
    let blend = rig.lighting.time_key_stats().lightmap_keys;
    assert!(blend.iter().all(|(id, _)| *id != atlas), "{blend:?}");
    assert_eq!(rig.baked.counters().read_failed, 0);
    assert_eq!(rig.renderer.device().take_validation_errors().len(), 0);
}

/// A cooked world's folder: its manifest, and each file by the asset id in its name.
fn read_folder(dir: &std::path::Path) -> (Vec<u8>, BTreeMap<AssetId, Vec<u8>>) {
    let manifest = std::fs::read(dir.join(euc_world_cook::manifest_name(WORLD))).unwrap();
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e != "manifest") {
            let id = path.file_stem().unwrap().to_str().unwrap();
            let id = AssetId(u128::from_str_radix(id, 16).unwrap());
            assert!(files.insert(id, std::fs::read(&path).unwrap()).is_none());
        }
    }
    (manifest, files)
}

/// The world of [`world_with_room`], without its lamp, as `eucalyptus-cook world hlod --out` and
/// `eucalyptus-cook light bake --list` cook it from a world file and its content.
fn cooked_by_the_commands() -> Cooked {
    let root = euc_verify_harness::scratch_dir("euc-baked-stream-commands");
    let (content, out) = (root.join("content"), root.join("world"));
    std::fs::create_dir_all(&content).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    write(
        "content/ground.obj",
        "o ground\nv 0 0 0\nv 0 0 1\nv 1 0 1\nv 1 0 0\nf 1 2 3\nf 1 3 4\n",
    );
    write("content/slab.gltf", &slab_source::gltf());
    write(
        "config/lighting-gi.ron",
        "{ \"r.gi.bake_rays_per_probe\": 16, \"r.gi.bake_margin_m\": 4.0, \
         \"r.gi.lightmap_texels_per_m\": 1.0 }",
    );

    let at = |p: WorldPos| format!("({:?}, {:?}, {:?})", p.0.x, p.0.y, p.0.z);
    let mut objects: Vec<String> = (FIRST..FIRST + CELLS)
        .map(|x| {
            format!(
                "(guid: {x}, cell: (0, {x}, 8, 0), mesh: \"ground.obj\", position: {}, \
                 scale: (16.0, 1.0, 16.0))",
                at(corner(leaf(x)))
            )
        })
        .collect();
    let slab_at = corner(leaf(LIT)).offset(Vec3::new(6.0, 0.01, 6.0));
    objects.push(format!(
        "(guid: 100, cell: (0, {LIT}, 8, 0), mesh: \"slab.gltf\", position: {})",
        at(slab_at)
    ));
    // The post is an upright tile in the bake and a cube when it is drawn.
    objects.push(format!(
        "(guid: 101, interior: Some({}), mesh: \"ground.obj\", position: {}, \
         rotation: (0.70710677, 0.0, 0.0, 0.70710677), scale: (0.5, 1.5, 0.5))",
        ROOM.0,
        at(in_room(1.0, 0.75, 2.0))
    ));
    objects.push(format!(
        "(guid: 102, interior: Some({}), mesh: \"slab.gltf\", position: {})",
        ROOM.0,
        at(in_room(0.25, 0.51, 0.5))
    ));
    let world = format!(
        "(world: \"{:x}\", grid: (leaf_size_m: 16.0, levels: 3, size_log2: 5, \
         slab_height_m: 64.0), interiors: [(id: {room}, bounds: ({}, {}))], \
         portals: [(id: 1, from: {room}, kind: Door, centre: {}, normal: (0.0, 0.0, -1.0), \
         half_extents: (0.5, 1.0))], objects: [{}])",
        WORLD.0,
        at(in_room(0.0, 0.0, 0.0)),
        at(in_room(4.5, 3.0, 5.0)),
        at(in_room(2.0, 1.0, 0.0)),
        objects.join(", "),
        room = ROOM.0,
    );
    let world = write("world.ron", &world);
    euc_world_cook::cook_world_hlod(
        &root,
        &content,
        &world,
        Some(&out),
        &euc_world_cook::HlodSettings::default(),
    )
    .unwrap();

    let keys: Vec<String> = key_suns()
        .iter()
        .map(|d| {
            format!(
                "(sun: Some((direction: ({:?}, {:?}, {:?}), illuminance: (5.0, 5.0, 5.0))), \
                 sky_upper: (0.3, 0.4, 0.6), sky_lower: (0.05, 0.05, 0.05))",
                d.x, d.y, d.z
            )
        })
        .collect();
    let bake = write(
        "bake.ron",
        &format!("(keys: [{}], capture_samples: 0)", keys.join(", ")),
    );
    let report = euc_lighting_bake::cook_light_bake(
        &root,
        &content,
        &out,
        &bake,
        &[],
        None,
        euc_lighting_bake::BakePayloads::World,
    )
    .unwrap();

    let (manifest, payloads) = read_folder(&out);
    // The room's two meshes, by guid: the post, then the slab.
    let read = WorldManifest::open(manifest.as_slice()).unwrap();
    let room = read.find_interior(ROOM).unwrap();
    let statics = read
        .interior_payloads(&room)
        .find(|p| p.kind == STATIC_MESHES_KIND)
        .unwrap();
    let slab = StaticMeshes::decode(&payloads[&statics.asset])
        .unwrap()
        .meshes[1]
        .mesh;
    Cooked {
        manifest,
        payloads,
        bakes: report.cells,
        added: Vec::new(),
        rooms: report.interiors,
        room_added: Vec::new(),
        slab,
    }
}

/// LGT-66: a world cooked by the two commands streams its baked lighting, rooms included.
#[test]
fn a_world_cooked_by_the_commands_streams_its_baked_lighting() {
    let cooked = cooked_by_the_commands();
    let read = WorldManifest::open(cooked.manifest.as_slice()).unwrap();
    let mut records = Vec::new();
    for cell in read.cells() {
        records.extend(read.payloads(&cell));
    }
    for room in read.interiors() {
        records.extend(read.interior_payloads(&room));
    }
    let (mut indexes, mut keys) = (0, 0);
    for record in &records {
        let bytes = &cooked.payloads[&record.asset];
        assert_eq!(bytes.len(), record.stored_bytes as usize);
        if record.kind == euc_world::payload_kind_hash(euc_lighting::BAKED_LIGHTING_NAME) {
            let index = BakedCellLighting::decode(bytes).unwrap();
            assert_eq!(index.keys.len(), 3);
            indexes += 1;
        } else if record.kind == euc_world::payload_kind_hash(euc_lighting::BAKED_LIGHTING_KEY_NAME)
        {
            euc_lighting::BakedKeyLighting::decode(bytes).unwrap();
            keys += 1;
        }
    }
    // The cells and the room.
    assert_eq!((indexes, keys), (CELLS + 1, 3 * (CELLS + 1)));

    let Some(mut rig) = Rig::over(1, || cooked) else {
        return;
    };
    rig.lighting.set_key_sun(Some(key_suns()[1]));
    rig.run(AT_ROOM, 16);
    let active = rig.active();
    assert!(active.contains(&leaf(LIT)), "{active:?}");
    for cell in &active {
        let got = rig.lighting.probe_cell_volume(cell.to_bits(), 1).unwrap();
        assert_eq!(got, rig.bake(*cell).probes[1].volume, "{cell}");
    }
    // From the start again, as the world cooked in memory goes.
    let Some(fresh) = Rig::over(1, || rig.cooked) else {
        return;
    };
    the_room_comes_and_goes(fresh);
}

#[test]
fn a_room_that_leaves_mid_read_cancels_its_reads() {
    let Some(mut rig) = room_rig(8) else {
        return;
    };
    let suns = key_suns();
    rig.lighting.set_key_sun(Some(suns[0]));
    rig.run(AT_ROOM, 40);
    assert_eq!(
        rig.baked.interior_loaded_keys(ROOM),
        Some(vec![true, false, false])
    );
    // The sun jumps between noon and evening; the source leaves with both keys on their way.
    rig.lighting
        .set_key_sun(Some((suns[1] + suns[2]).normalize_or_zero()));
    rig.run(AT_ROOM, 2);
    assert_eq!(rig.baked.interior_reading_keys(ROOM), vec![1, 2]);
    let in_flight = |rig: &Rig, cells: &[CellId]| -> usize {
        cells.iter().map(|c| rig.baked.reading_keys(*c).len()).sum()
    };
    let before = rig.active();
    let of_cells = in_flight(&rig, &before);
    let reads = rig.baked.counters().reads;
    let cancelled = rig.baked.counters().read_cancelled;
    let mut ticks = 0;
    while rig.baked.interior_loaded_keys(ROOM).is_some() {
        rig.run(AWAY, 1);
        ticks += 1;
        assert!(ticks < 6, "the room is still placed");
    }
    rig.assert_no_room();
    // The room's two reads were cancelled, and those of any cell that left with it.
    let left: Vec<CellId> = before
        .iter()
        .copied()
        .filter(|c| rig.baked.loaded_keys(*c).is_none())
        .collect();
    assert!(!left.contains(&leaf(LIT)));
    let counters = rig.baked.counters();
    assert_eq!(counters.reads, reads, "nothing else was asked for");
    let of_cells = (of_cells - in_flight(&rig, &before)) as u64;
    assert_eq!(of_cells, 2 * left.len() as u64);
    assert_eq!(counters.read_cancelled - cancelled, 2 + of_cells);
    assert_eq!(rig.partition.cell_state(leaf(LIT)), CellState::Active);
    // Back again: it blends keys 1 and 2, as its host does.
    rig.run(AT_ROOM, 40);
    let both = Some(vec![false, true, true]);
    assert_eq!(rig.baked.interior_loaded_keys(ROOM), both);
    assert_eq!(rig.baked.loaded_keys(leaf(LIT)), both);
    assert_eq!(rig.baked.counters().read_failed, 0);
    assert_eq!(rig.renderer.device().take_validation_errors().len(), 0);
}

#[test]
fn a_streamed_room_draws_what_a_placed_one_draws() {
    // The baked method, which reads the atlas and its shadow mask.
    let light = |rig: &Rig| {
        rig.lighting.set_settings(LightingSettings {
            gi_method: GiMethod::Baked,
            shadow_method: ShadowMethod::Baked,
            ..LightingSettings::for_tier(QualityTier::High)
        });
        rig.lighting.set_key_sun(Some(key_suns()[1]));
    };
    let Some(mut streamed) = room_rig(1) else {
        return;
    };
    light(&streamed);
    streamed.run(AT_ROOM, 20);
    assert_eq!(streamed.baked.counters().receivers, 4);
    let from_payloads = streamed.hdr();

    // The room without its baked payloads, and its probes, atlas and receivers placed by hand.
    let by_hand = |receivers: bool, probes: bool| {
        let mut rig = Rig::over(1, || cook_world(world_with_room(), 1, Vec::clear)).unwrap();
        light(&rig);
        rig.run(AT_ROOM, 10);
        assert_eq!(rig.room(), CellState::Active);
        rig.assert_no_room();
        let bake = &rig.cooked.rooms[0];
        assert_eq!((bake.interior, bake.host), (ROOM, leaf(LIT)));
        let maps = bake.lightmaps.iter().map(|l| l.lightmap.clone()).collect();
        // The one light in the mask after the sun is the host's lamp, light 7.
        assert_eq!(bake.channel_lights.len(), 1);
        let atlas = rig
            .lighting
            .add_keyed_lightmap(&key_suns(), maps, &[LightKey::User(7)])
            .unwrap();
        if probes {
            let room = euc_lighting::ProbeRoomDesc {
                bounds_min: in_room(0.0, 0.0, 0.0),
                bounds_max: in_room(4.5, 3.0, 5.0),
                keys: key_suns().to_vec(),
                points: vec![LightKey::User(7)],
            };
            rig.lighting.set_probe_room(77, room).unwrap();
            let volume = bake.probes[1].volume.clone();
            rig.lighting
                .set_probe_room_key(77, 1, Some(volume))
                .unwrap();
        }
        if receivers {
            let id = |i| rig.statics.interior_instance(ROOM, i).unwrap().0;
            let slab = LightmapReceiver::new(id(bake.receiver_instances[0]), atlas, 0);
            let post = LightmapReceiver::caster(id(bake.caster_instances[0]), atlas);
            rig.lighting.set_receiver(1, slab);
            rig.lighting.set_receiver(2, post);
        }
        rig.run(AT_ROOM, 10);
        rig.hdr()
    };
    let placed = by_hand(true, true);
    assert!(from_payloads == placed, "the two frames differ");
    assert!(
        by_hand(false, true) != placed,
        "the atlas is not in the frame"
    );
    assert!(
        by_hand(true, false) != placed,
        "the probes are not in the frame"
    );
}

/// LGT-67: a room baked before rooms had probes of their own loads as it did, and its cells' probes
/// light it.
#[test]
fn a_room_baked_without_probes_still_loads() {
    let older = || {
        cook_world(world_with_room(), 1, |payloads| {
            for (i, payload) in payloads.iter_mut().enumerate() {
                payload.bytes = if i == 0 {
                    let mut index = BakedCellLighting::decode(&payload.bytes).unwrap();
                    assert!(index.probes.take().is_some());
                    index.encode()
                } else {
                    let mut key = euc_lighting::BakedKeyLighting::decode(&payload.bytes).unwrap();
                    assert!(key.probes.take().is_some());
                    key.encode()
                };
                payload.record.stored_bytes = payload.bytes.len() as u32;
                payload.record.raw_bytes = payload.bytes.len() as u32;
            }
        })
    };
    let Some(mut rig) = Rig::over(1, older) else {
        return;
    };
    assert_eq!(rig.cooked.room_added.len(), 4);
    rig.lighting.set_key_sun(Some(key_suns()[1]));
    rig.run(AT_ROOM, 20);
    assert_eq!(rig.room(), CellState::Active);
    assert!(rig.baked.interior_atlas(ROOM).is_some());
    let loaded = rig.baked.interior_loaded_keys(ROOM);
    assert_eq!(loaded, Some(vec![false, true, false]));
    let stats = rig.lighting.probe_page_stats();
    assert_eq!((stats.rooms, stats.pages as usize), (0, rig.active().len()));
    assert_eq!(rig.baked.counters().read_failed, 0);
    assert_eq!(rig.renderer.device().take_validation_errors().len(), 0);
}

/// WPART-46's room in the lit cell: 6 m square and 4 m high outside, of slabs of 0.25 m, with a
/// lightmapped floor; with `door`, an opening 1 m wide and 2 m high in the middle of the wall at
/// its low z.
fn sealed_room(door: bool) -> (ManifestBuilder, Content) {
    let mut content = Content::default();
    let tile = MeshData::cube(0.5);
    content
        .meshes
        .insert(BOX, cooked(tile.positions, tile.indices, Vec::new()));
    let lit = slab();
    let slab = cooked(lit.positions, lit.indices, lit.uvs.unwrap());
    content.meshes.insert(SLAB, slab);
    let mut manifest = ManifestBuilder::new(grid());
    let mut next = 0x30_0000u128;
    let mut put = |bytes: Vec<u8>| {
        next += 1;
        let record = PayloadRecord {
            kind: STATIC_MESHES_KIND,
            layer: None,
            asset: AssetId(next),
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        };
        content.payloads.insert(record.asset, bytes);
        record
    };
    for x in FIRST..FIRST + CELLS {
        let cell = leaf(x);
        let ground = corner(cell).offset(Vec3::new(8.0, -0.5, 8.0));
        let meshes = vec![placed(BOX, ground, Vec3::new(16.0, 1.0, 16.0))];
        let record = put(StaticMeshes { cell, meshes }.encode().unwrap());
        manifest.add_payload(cell, record);
        manifest.include_height(cell, 0.0, 4.0);
    }
    manifest.add_interior(InteriorDesc {
        id: ROOM,
        bounds: DAabb {
            min: in_sealed(0.0, 0.0, 0.0),
            max: in_sealed(6.0, 4.0, 6.0),
        },
    });
    manifest.add_portal(PortalRecord {
        id: PortalId(1),
        from: ROOM,
        to: None,
        kind: PortalKind::Door,
        flags: 0,
        door: None,
        centre: in_sealed(3.0, 1.25, 0.0),
        normal: [0.0, 0.0, -1.0],
        half_extents: [0.5, 1.0],
    });
    let (w, h, t) = (6.0, 4.0, 0.25);
    let mut slabs = vec![
        ([0.0, 0.0, 0.0], [w, t, w]),
        ([0.0, h - t, 0.0], [w, h, w]),
        ([0.0, 0.0, 0.0], [t, h, w]),
        ([w - t, 0.0, 0.0], [w, h, w]),
        ([0.0, 0.0, w - t], [w, h, w]),
    ];
    if door {
        slabs.push(([0.0, 0.0, 0.0], [2.5, h, t]));
        slabs.push(([3.5, 0.0, 0.0], [w, h, t]));
        slabs.push(([2.5, 2.25, 0.0], [3.5, h, t]));
    } else {
        slabs.push(([0.0, 0.0, 0.0], [w, h, t]));
    }
    let mut meshes: Vec<StaticMesh> = slabs
        .into_iter()
        .map(|(lo, hi): ([f32; 3], [f32; 3])| {
            let [x, y, z] = [0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a]));
            let size = Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
            placed(BOX, in_sealed(x, y, z), size)
        })
        .collect();
    meshes.push(placed(SLAB, in_sealed(1.0, 0.26, 1.0), Vec3::ONE));
    let cell = leaf(LIT);
    let record = put(StaticMeshes { cell, meshes }.encode().unwrap());
    manifest.add_interior_payload(ROOM, record);
    (manifest, content)
}

/// A point of [`sealed_room`] by its offset from its low corner.
fn in_sealed(x: f32, y: f32, z: f32) -> WorldPos {
    corner(leaf(LIT)).offset(Vec3::new(5.0 + x, y, 5.0 + z))
}

/// A sun at noon, a little to the low z side.
fn noon() -> Vec3 {
    Vec3::new(0.1, 1.0, -0.35).normalize_or_zero()
}

const SKY: ([f32; 3], [f32; 3]) = ([0.6, 0.8, 1.2], [0.1; 3]);

/// The bake of [`sealed_room`] under this sun.
fn sealed_bake(sun: Vec3) -> CellBakeSettings {
    let mut how = CellBakeSettings::new(vec![TimeKey {
        sun: Some(BakeSun {
            direction: [sun.x, sun.y, sun.z],
            illuminance: [10.0; 3],
        }),
        sky_upper: SKY.0,
        sky_lower: SKY.1,
    }]);
    how.rays_per_probe = 256;
    how.lightmap = Some(LightmapSettings::new().with_density(4.0).with_samples(16));
    how.capture_samples = 0;
    how
}

/// The sealed room streamed in under the sun and sky it was baked in, in the baked method.
fn sealed_rig(door: bool, sun: Vec3) -> Option<Rig> {
    let how = sealed_bake(sun);
    let mut rig = Rig::over(1, || cook_with(sealed_room(door), 4, &how, &[sun], |_| {}))?;
    rig.lighting.set_light(
        1,
        LightDesc::directional(sun * -1.0, 10.0).with_shadows(true),
    );
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: SKY.0,
        lower_hemisphere_color: SKY.1,
    });
    rig.lighting.set_settings(LightingSettings {
        gi_method: GiMethod::Baked,
        shadow_method: ShadowMethod::Baked,
        ..LightingSettings::for_tier(QualityTier::High)
    });
    rig.lighting.set_key_sun(Some(sun));
    rig.run(AT_ROOM, 20);
    assert_eq!(rig.room(), CellState::Active);
    assert_eq!(rig.lighting.probe_page_stats().rooms, 1);
    Some(rig)
}

impl Rig {
    /// A white slab with no lightmap UVs, a mesh of the game's own, drawn deferred or forward.
    fn white_slab(&mut self, centre: WorldPos, size: Vec3, forward: bool) {
        let scene = self.renderer.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [1.0; 4],
            ..MaterialParams::default()
        });
        if forward {
            let flag = MATERIAL_FLAG_TRANSLUCENT;
            scene.set_material_flags(material, flag).unwrap();
        }
        let mut slab = InstanceDesc::new(self.assets.cube, centre);
        slab.scale = size;
        slab.material = material;
        slab.flags = FLAG_CAST_SHADOW;
        scene.spawn(slab).unwrap();
    }

    /// The lit HDR texels of a view from `eye` to `to`, `fov` high.
    fn look(&mut self, eye: WorldPos, to: WorldPos, fov: f32) -> Vec<[f32; 4]> {
        self.look_at_size(SHOT, eye, to, fov)
    }

    fn look_at_size(
        &mut self,
        [w, h]: [u32; 2],
        eye: WorldPos,
        to: WorldPos,
        fov: f32,
    ) -> Vec<[f32; 4]> {
        // A view of its own each time: nothing of another is in it.
        self.tick += 1;
        let id = ViewId(100 + self.tick as u32);
        let view = View::perspective(id, eye, fov, w, h).looking_at(to);
        self.lighting.request_capture(&[LIT_HDR]);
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
            .read_capture(self.renderer.device(), id, LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("texels")
    }
}

impl Rig {
    /// Opens or shuts the sealed room's door, and lets a tick and a frame go by.
    fn open_door(&mut self, open: f32) {
        assert!(self.partition.set_portal_openness(PortalId(1), open));
        self.run(AT_ROOM, 1);
    }

    /// Lays a plank through the door and gives the light along it, a reading a centimetre, from 1.1 m
    /// outside of the room's box to 1.1 m in it.
    fn along_the_plank(&mut self) -> Vec<[f32; 4]> {
        self.white_slab(in_sealed(3.0, 0.27, 0.0), Vec3::new(0.8, 0.04, 2.4), false);
        let eye = in_sealed(3.0, 2.2, 0.0);
        let down = in_sealed(3.0, 0.29, 0.001);
        let fov = 2.0 * (1.1f32 / 1.91).atan();
        let texels = self.look_at_size([64, 220], eye, down, fov);
        let mut row: Vec<[f32; 4]> = (0..220).map(|y| texels[y * 64 + 32]).collect();
        // Up in the picture is towards the inside or the outside: the sun is outside.
        let sum = |part: &[[f32; 4]]| part.iter().map(luminance).sum::<f32>();
        if sum(&row[..20]) < sum(&row[200..]) {
            row.reverse();
        }
        row
    }
}

/// The step in the light at the box's edge, of what is brighter of its sides: from one centimetre to
/// the next, so that the light's own fall towards a wall in the shade is not in it.
fn edge_step(row: &[[f32; 4]]) -> f32 {
    let (outside, inside) = (luminance(&row[109]), luminance(&row[110]));
    (outside - inside).abs() / outside.max(inside)
}

const SHOT: [u32; 2] = [96, 72];

fn luminance(p: &[f32; 4]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// LGT-67, the gate: at noon no daylight is in a sealed room, on slabs that only probes light, close
/// along its walls and in its middle, drawn deferred and forward; every pixel of the walls too. The
/// building's outside is to the bit what it is without the room's probes, and without them the room
/// is not dark.
#[test]
fn a_sealed_room_is_dark_at_noon() {
    // (dark, the walls outside) of a room lit with or without its own probes. A picture's noise is
    // of its frame, so each is a run of its own with the same frames.
    let run = |forward: bool, own: bool| {
        let mut rig = sealed_rig(false, noon())?;
        // The manifest has a door in the wall. It is shut, and once it was open and is sealed.
        assert!(rig.partition.set_portal_sealed(PortalId(1), true));
        rig.open_door(1.0);
        if !own {
            rig.lighting.remove_probe_room(ROOM.0.into());
        }
        for (x, z, size) in [
            (3.0, 0.45, [4.0, 0.3]),
            (3.0, 5.55, [4.0, 0.3]),
            (0.45, 3.0, [0.3, 4.0]),
            (5.55, 3.0, [0.3, 4.0]),
            (3.0, 3.0, [2.0, 0.3]),
        ] {
            let size = Vec3::new(size[0], 0.3, size[1]);
            rig.white_slab(in_sealed(x, 0.45, z), size, forward);
        }
        // The same slab outside, in the sun, its top filling the view.
        let outside = corner(leaf(LIT)).offset(Vec3::new(12.8, 0.15, 2.0));
        rig.white_slab(outside, Vec3::new(4.0, 0.3, 0.3), forward);
        let above = outside.offset(Vec3::new(0.0, 1.15, 0.001));
        let sunlit = rig.look(above, outside, 0.15);
        let mean = sunlit.iter().map(luminance).sum::<f32>() / sunlit.len() as f32;
        assert!(mean > 1.0, "{mean}");
        let mut most = 0.0f32;
        let eye = in_sealed(3.0, 2.4, 3.0);
        for (x, z) in [(3.0, 0.3), (3.0, 5.7), (0.3, 3.0), (5.7, 3.0), (3.0, 3.01)] {
            let texels = rig.look(eye, in_sealed(x, 0.5, z), 1.4);
            let brightest = texels.iter().map(luminance).fold(0.0, f32::max);
            most = most.max(brightest / mean);
        }
        // The outer faces of the two walls in the sun and of a third, and the roof.
        let walls = [(-6.0, -6.0), (12.0, -6.0), (12.0, 12.0)]
            .map(|(x, z)| rig.look(in_sealed(x, 5.5, z), in_sealed(3.0, 1.5, 3.0), 0.8));
        let texels = walls.iter().flatten();
        let bits: Vec<_> = texels.map(|t| t.map(f32::to_bits)).collect();
        Some((most, bits))
    };
    for forward in [false, true] {
        let Some((dark, walls)) = run(forward, true) else {
            return;
        };
        let (leaking, bare) = run(forward, false).unwrap();
        println!(
            "measure: forward {forward}: the brightest pixel in the room is {:.3} % of a slab in \
             the sun, {:.1} % without the room's probes",
            dark * 100.0,
            leaking * 100.0
        );
        assert!(dark <= 0.005, "{dark}");
        assert!(leaking > 0.02, "{leaking}");
        assert!(walls == bare, "the outside changed");
    }
}

/// LGT-69, the gate: along a plank through an open door the light falls without a step, in the sun and
/// in the shade; outside of the room and on the wall beside the door all is as it is with the door
/// shut, to the bit, where the light steps at the room's edge.
#[test]
fn light_goes_through_a_doorway_without_a_step() {
    let (sunny, shady) = (noon(), Vec3::new(noon().x, noon().y, -noon().z));
    let run = |sun: Vec3, open: f32| {
        let mut rig = sealed_rig(true, sun)?;
        rig.open_door(open);
        let row = rig.along_the_plank();
        let size = [160, 120];
        let (eye, to) = (in_sealed(3.0, 1.5, 4.5), in_sealed(3.0, 1.5, 0.25));
        let wall = rig.look_at_size(size, eye, to, 1.0);
        // From 20 cm beside the jambs on: 25.9 texels a metre.
        let beside = (10..88).flat_map(|y| (0..160).map(move |x| (x, y)));
        let beside: Vec<_> = beside
            .filter(|(x, _)| (19.0..66.0).contains(&(*x as f32 + 0.5 - 80.0).abs()))
            .map(|(x, y)| wall[y * 160 + x].map(f32::to_bits))
            .collect();
        Some((row, beside))
    };
    for (side, sun) in [("in the sun", sunny), ("in the shade", shady)] {
        let Some((open, wall)) = run(sun, 1.0) else {
            return;
        };
        let (shut, shut_wall) = run(sun, 0.0).unwrap();
        let outside = |row: &[[f32; 4]]| -> Vec<_> {
            row[..109].iter().map(|t| t.map(f32::to_bits)).collect()
        };
        assert!(
            outside(&open) == outside(&shut),
            "{side}: the outside changed"
        );
        assert!(
            wall == shut_wall,
            "{side}: the wall beside the door changed"
        );
        let light: Vec<f32> = open.iter().map(luminance).collect();
        // Of the light a metre outside.
        let of = light[5];
        let readings: Vec<f32> = light.iter().skip(5).step_by(10).copied().collect();
        let most = readings
            .windows(2)
            .map(|w| (w[0] - w[1]).abs() / of)
            .fold(0.0, f32::max);
        println!(
            "measure: a door {side}: at the edge {:.1} %, shut {:.1} %; from 10 cm to 10 cm at most \
             {:.1} %",
            100.0 * edge_step(&open),
            100.0 * edge_step(&shut),
            100.0 * most
        );
        assert!(edge_step(&open) <= 0.03, "{side}: {}", edge_step(&open));
        assert!(edge_step(&shut) >= 0.4, "{side}: {}", edge_step(&shut));
        assert!(most <= 0.12, "{side}: {most}: {readings:?}");
        let mut least = f32::INFINITY;
        for l in &light[110..] {
            assert!(*l <= least + 0.02 * of, "{side}: up again: {readings:?}");
            least = least.min(*l);
        }
    }
}

/// Writes a picture for review to `EUC_ROOM_SHOTS`, when that names a folder.
fn save(name: &str, texels: &[[f32; 4]], size: [u32; 2], exposure: f32) {
    let Some(dir) = std::env::var_os("EUC_ROOM_SHOTS").map(std::path::PathBuf::from) else {
        return;
    };
    let code = |v: f32| {
        let v = (v * exposure).max(0.0);
        (255.0 * (v / (1.0 + v)).powf(1.0 / 2.2)).round() as u8
    };
    let bytes = texels
        .iter()
        .flat_map(|t| [code(t[0]), code(t[1]), code(t[2]), 255])
        .collect();
    let image = euc_verify::image::Image::new(size[0], size[1], bytes).unwrap();
    image.save_png(&dir.join(format!("{name}.png"))).unwrap();
}

const RED: [f32; 3] = [0.8, 0.05, 0.05];
const WHITE: [f32; 3] = [0.8; 3];

/// A room of a world file by its corners, as offsets for [`in_sealed`].
type RoomBox = ([f32; 3], [f32; 3]);

/// A white room with one red wall and a table in it, 4 m by 3 m by 4 m, from `x` on.
fn paper_room(x: f32, doorways: [bool; 2]) -> (RoomBox, Vec<(&'static str, RoomBox)>) {
    let slabs = [
        ("white", [0.0, 0.0, 0.0], [4.0, 0.2, 4.0]),
        ("white", [0.0, 2.8, 0.0], [4.0, 3.0, 4.0]),
        ("red", [0.0, 0.0, 0.0], [0.2, 3.0, 4.0]),
        ("white", [3.8, 0.0, 0.0], [4.0, 3.0, 4.0]),
        ("white", [0.0, 0.0, 0.0], [4.0, 3.0, 0.2]),
        ("white", [0.0, 0.0, 3.8], [4.0, 3.0, 4.0]),
        ("white", [1.4, 0.2, 1.4], [2.2, 0.9, 2.2]),
    ];
    let along = |[a, y, z]: [f32; 3]| [a + x, y, z];
    let mut all = Vec::new();
    for (i, (paint, lo, hi)) in slabs.into_iter().enumerate() {
        // The two walls along the row, whole or as what is left beside and over a doorway.
        let cut = (i == 2 && doorways[0]) || (i == 3 && doorways[1]);
        let parts = [
            ([0.0, 0.0], [3.0, 0.5]),
            ([0.0, 1.5], [3.0, 4.0]),
            ([2.0, 0.5], [3.0, 1.5]),
        ];
        for ([y, z], [top, end]) in parts.into_iter().filter(|_| cut) {
            all.push((paint, (along([lo[0], y, z]), along([hi[0], top, end]))));
        }
        if !cut {
            all.push((paint, (along(lo), along(hi))));
        }
    }
    let room = (along([0.0; 3]), along([4.0, 3.0, 4.0]));
    (room, all)
}

/// Where the lamp of [`paper_room`] hangs: over the floor, not over the table.
fn paper_lamp() -> WorldPos {
    in_sealed(2.6, 2.3, 2.6)
}

/// How [`paper_rig`] is set up.
#[derive(Clone, Copy, PartialEq)]
enum Paper {
    /// The test sets the lamps.
    ByHand,
    /// The world's lamps are streamed.
    Streamed,
    /// So they are, and an open doorway joins each room to the next.
    Doorways,
}

/// A rig at night over closed rooms side by side ([`paper_room`]), cooked and baked by the two
/// commands from a world file, with a lamp of each of `lumens` in the first ones, and no light set.
/// Streamed in as `how` says.
fn paper_rig(name: &str, rooms: u16, lumens: &[f32], rays: u32, how: Paper) -> Option<Rig> {
    paper_rig_with(name, rooms, lumens, rays, how, None)
}

/// [`paper_rig`]; with `texels_per_m` its two sources ask for lightmap UVs, the bake makes lightmaps
/// of that density, and each object is drawn from the world folder's own mesh (LGT-71).
fn paper_rig_with(
    name: &str,
    rooms: u16,
    lumens: &[f32],
    rays: u32,
    how: Paper,
    texels_per_m: Option<f32>,
) -> Option<Rig> {
    let root = euc_verify_harness::scratch_dir(&format!("euc-paper-{name}"));
    let content = root.join("content");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let cube = MeshData::cube(0.5);
    for (name, [r, g, b]) in [("red", RED), ("white", WHITE)] {
        let mut obj = format!("mtllib {name}.mtl\nusemtl {name}\n");
        for [x, y, z] in &cube.positions {
            obj.push_str(&format!("v {x} {y} {z}\n"));
        }
        for t in cube.indices.as_chunks::<3>().0 {
            obj.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
        }
        write(&format!("content/{name}.obj"), &obj);
        let mtl = format!("newmtl {name}\nKd {r} {g} {b}\n");
        write(&format!("content/{name}.mtl"), &mtl);
        if texels_per_m.is_some() {
            let (_, kind, version) = euc_asset_pipeline::importer_for("a.obj").unwrap();
            let id = AssetId(0x0190_0000_0000_7000_8000_0000_0000_0000 + name.len() as u128);
            let mut importer = euc_asset_db::ImporterMeta {
                name: kind.into(),
                version,
                ..Default::default()
            };
            let on = euc_reflect::settings::SettingValue::Bool(true);
            importer.settings.insert("lightmap_uvs".into(), on);
            euc_asset_db::MetaFile::new(id, euc_asset_db::types::SCENE, importer)
                .write(&content.join(format!("{name}.obj.meta")))
                .unwrap();
        }
    }
    write(
        "config/lighting-gi.ron",
        &format!(
            "{{ \"r.gi.bake_rays_per_probe\": {rays}, \"r.gi.bake_margin_m\": 4.0, \
             \"r.gi.bake_probe_min_spacing_m\": 0.5, \"r.gi.lightmap_texels_per_m\": {:?} }}",
            texels_per_m.unwrap_or(4.0)
        ),
    );
    let night = write(
        "bake.ron",
        "(keys: [(to_sun: Some((0.0, -1.0, 0.0)), sky_upper: (0.0, 0.0, 0.0), \
         sky_lower: (0.0, 0.0, 0.0))])",
    );
    let at = |p: WorldPos| format!("({:?}, {:?}, {:?})", p.0.x, p.0.y, p.0.z);
    let (mut objects, mut interiors, mut portals) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..rooms {
        let x = 4.0 * f32::from(n);
        let id = ROOM.0 + u32::from(n);
        let doorway = |on: bool| on && how == Paper::Doorways;
        let doorways = [doorway(n > 0), doorway(n + 1 < rooms)];
        let ((low, high), slabs) = paper_room(x, doorways);
        let corner = |[x, y, z]: [f32; 3]| at(in_sealed(x, y, z));
        interiors.push(format!(
            "(id: {id}, bounds: ({}, {}))",
            corner(low),
            corner(high)
        ));
        portals.push(format!(
            "(id: {}, from: {id}, kind: Door, centre: {}, normal: (0.0, 0.0, -1.0), \
             half_extents: (0.5, 0.9))",
            n + 1,
            at(in_sealed(x + 2.0, 1.1, 0.0))
        ));
        if doorways[1] {
            portals.push(format!(
                "(id: {}, from: {id}, to: Some({}), kind: Door, starts_open: true, centre: {}, \
                 normal: (1.0, 0.0, 0.0), half_extents: (0.5, 0.9))",
                100 + n,
                id + 1,
                at(in_sealed(x + 4.0, 1.1, 1.0))
            ));
        }
        for (paint, (lo, hi)) in slabs {
            let mid: [f32; 3] = [0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a]));
            objects.push(format!(
                "(guid: {}, interior: Some({id}), mesh: \"{paint}.obj\", \
                 materials: [\"{paint}.obj#material/{paint}\"], position: {}, \
                 scale: ({:?}, {:?}, {:?}))",
                objects.len() + 1,
                corner(mid),
                hi[0] - lo[0],
                hi[1] - lo[1],
                hi[2] - lo[2],
            ));
        }
    }
    let lights: Vec<String> = (0u16..)
        .zip(lumens)
        .map(|(n, lumens)| {
            let p = paper_lamp().offset(Vec3::new(4.0 * f32::from(n), 0.0, 0.0));
            format!("(position: {}, kind: Point(lumens: {lumens:?}))", at(p))
        })
        .collect();
    let world = format!(
        "(world: \"{:x}\", grid: (leaf_size_m: 16.0, levels: 3, size_log2: 5, \
         slab_height_m: 64.0), interiors: [{}], portals: [{}], lights: [{}], objects: [{}])",
        WORLD.0,
        interiors.join(", "),
        portals.join(", "),
        lights.join(", "),
        objects.join(", "),
    );
    let file = write("world.ron", &world);
    let out = root.join("out");
    let report = euc_world_cook::cook_world_hlod(
        &root,
        &content,
        &file,
        Some(&out),
        &euc_world_cook::HlodSettings::default(),
    )
    .unwrap();
    println!("measure: {name}: {}", report.lines()[1]);
    let started = std::time::Instant::now();
    // A fine lightmap is the truth that the others are held to.
    let quality = match texels_per_m {
        _ if name.ends_with("high") => euc_lighting_bake::BakeQuality::High,
        Some(n) if n >= 16.0 => euc_lighting_bake::BakeQuality::High,
        _ => euc_lighting_bake::BakeQuality::Project,
    };
    let bake = euc_lighting_bake::cook_light_bake_at(
        &root,
        &content,
        &out,
        &night,
        &[],
        None,
        euc_lighting_bake::BakePayloads::World,
        quality,
    )
    .unwrap();
    println!("measure: {name}: baked in {:.1?}", started.elapsed());
    if texels_per_m.is_some() {
        for line in bake.lines() {
            println!("measure: {name}: {line}");
        }
    }
    let (manifest, payloads) = read_folder(&out);
    // The two materials, as the folder names them.
    let mut paints = Vec::new();
    for entry in std::fs::read_dir(&out).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "bake_material") {
            let id = path.file_stem().unwrap().to_str().unwrap();
            let id = AssetId(u128::from_str_radix(id, 16).unwrap());
            let red = std::fs::read_to_string(&path).unwrap().contains("0.05");
            paints.push((id, if red { RED } else { WHITE }));
        }
    }
    assert_eq!(paints.len(), 2);
    let cooked = Cooked {
        manifest,
        payloads,
        bakes: bake.cells,
        added: Vec::new(),
        rooms: bake.interiors,
        room_added: Vec::new(),
        slab: SLAB,
    };
    let mut rig = Rig::over(1, || cooked)?;
    // Every room of the row is there, not only those near the source.
    let mut near = *rig.partition.interior_config();
    near.activate_radius_m = near.stream_radius_m;
    rig.partition = rig.partition.with_interiors(near);
    if how != Paper::ByHand {
        rig = rig.with_lamps();
    }
    if texels_per_m.is_some() {
        for (id, bytes) in &rig.cooked.payloads {
            if !bytes.starts_with(b"MSH2") {
                continue;
            }
            let ir = euc_asset_pipeline::decode_cooked_mesh(bytes).unwrap();
            let mut mesh = MeshData::new(ir.positions, ir.indices);
            mesh.normals = ir.normals;
            mesh.uvs = ir.uv0;
            mesh.uv1 = ir.uv1;
            let device = rig.renderer.device().clone();
            let meshes = rig.renderer.scene_mut().meshes_mut();
            let drawn = meshes.upload(&device, &mesh).unwrap();
            let drawn = meshes.single(drawn).unwrap();
            rig.assets.files.insert(*id, drawn);
        }
        assert!(rig.assets.files.len() >= 2);
    }
    for (id, [r, g, b]) in paints {
        let material = rig.renderer.scene_mut().add_material(MaterialParams {
            base_color: [r, g, b, 1.0],
            ..MaterialParams::default()
        });
        rig.assets.materials.insert(id, material);
    }
    rig.lighting.remove_light(1);
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [0.0; 3],
        lower_hemisphere_color: [0.0; 3],
    });
    rig.lighting.set_settings(LightingSettings {
        gi_method: GiMethod::Baked,
        shadow_method: ShadowMethod::Baked,
        ..LightingSettings::for_tier(QualityTier::High)
    });
    rig.lighting.set_key_sun(Some(Vec3::new(0.0, -1.0, 0.0)));
    rig.run(AT_ROOM, 20);
    assert_eq!(rig.lighting.probe_page_stats().rooms, u32::from(rooms));
    Some(rig)
}

impl Rig {
    /// The mean colour of a small view from `eye` to `to`, both as [`in_sealed`] takes them.
    fn mean(&mut self, eye: [f32; 3], to: [f32; 3], fov: f32) -> [f32; 3] {
        let at = |[x, y, z]: [f32; 3]| in_sealed(x, y, z);
        let texels = self.look(at(eye), at(to), fov);
        [0, 1, 2].map(|i| {
            let sum: f64 = texels.iter().map(|t| f64::from(t[i])).sum();
            (sum / texels.len() as f64) as f32
        })
    }

    /// The table's low z side, which the lamp does not reach.
    fn table_shade(&mut self) -> [f32; 3] {
        self.mean([1.8, 0.6, 0.5], [1.8, 0.5, 1.4], 0.3)
    }

    /// The floor right under the lamp, seen from the side.
    fn under_the_lamp(&mut self) -> f32 {
        self.mean([2.6, 1.2, 3.6], [2.6, 0.2, 2.6], 0.03)[0]
    }
}

/// LGT-68's picture and figures: the closed white room with one red wall, with and without the lamp
/// in the world file; the test sets the same lamp itself. With `EUC_ROOM_SHOTS=<dir>` it writes the
/// pictures.
#[test]
#[ignore = "a measurement"]
fn measure_a_room_lit_from_a_world_file() {
    let _alone = euc_verify_harness::bench::exclusive();
    let size = [640, 480];
    for (name, listed) in [("before", &[][..]), ("after", &[800.0][..])] {
        let Some(mut rig) = paper_rig(name, 1, listed, 1024, Paper::ByHand) else {
            return;
        };
        let lamp = LightDesc::point(paper_lamp(), 800.0, 12.0).with_shadows(true);
        rig.lighting.set_light(7, lamp);
        rig.run(AT_ROOM, 1);
        let (eye, to) = (in_sealed(3.6, 1.9, 3.6), in_sealed(0.9, 0.8, 0.9));
        let texels = rig.look_at_size(size, eye, to, 1.3);
        save(&format!("file-lamp-{name}"), &texels, size, 0.04);
        let shade = rig.table_shade();
        println!("measure: {name}: in the table's shade {shade:.4?} nits");
    }
}

/// LGT-72, the gate: the room is lit by the lamp of its world file, and the test sets no light. On
/// the floor under the lamp is the light that the lamp's lumens give, and with the lamp out what the
/// bake holds of it stays.
#[test]
fn a_room_is_lit_by_its_listed_lamp() {
    let Some(mut rig) = paper_rig("gate", 1, &[800.0], 64, Paper::Streamed) else {
        return;
    };
    let lamps = rig.lamps.clone().unwrap();
    let id = lamps.nearest(paper_lamp(), 0.1).expect("the lamp");
    assert_eq!(lamps.lamps()[0].room, Some(ROOM));
    let size = [640, 480];
    let (eye, to) = (in_sealed(3.6, 1.9, 3.6), in_sealed(0.9, 0.8, 0.9));
    let texels = rig.look_at_size(size, eye, to, 1.3);
    save("world-lamp-on", &texels, size, 0.04);
    let (lit, shade) = (rig.under_the_lamp(), rig.table_shade());
    assert!(lamps.set_scale(id, 0.0));
    rig.run(AT_ROOM, 1);
    let texels = rig.look_at_size(size, eye, to, 1.3);
    save("world-lamp-out", &texels, size, 0.04);
    let out = rig.under_the_lamp();
    assert!(lamps.set_scale(id, 1.0));
    rig.run(AT_ROOM, 1);
    // Without the bake: the lamp alone.
    rig.lighting.remove_probe_room(ROOM.0.into());
    for cell in rig.active() {
        rig.lighting.remove_probe_cell(cell.to_bits());
    }
    let direct = rig.under_the_lamp();
    let candela = 800.0 / (4.0 * std::f32::consts::PI);
    let (away, end) = (2.1f32, (candela / 0.5).sqrt());
    let window = (1.0 - (away / end).powi(4)).powi(2);
    let want = candela / (away * away) * window * WHITE[0] / std::f32::consts::PI;
    println!(
        "measure: under the lamp {direct:.4} nits without the bake, {want:.4} by its lumens; with \
         the bake {lit:.4}, the lamp out {out:.4}; in the table's shade {shade:.4?}"
    );
    assert!((direct / want - 1.0).abs() < 0.05, "{direct} for {want}");
    assert!(shade.iter().all(|c| *c > 0.0), "{shade:?}");
    // Out, it takes its own light with it and leaves what the walls send back.
    let taken = lit - out;
    assert!(out > 0.0 && (taken / want - 1.0).abs() < 0.05, "{taken}");
}

/// LGT-72: what a lamp without a shadow map throws through a wall. Two closed rooms side by side, a
/// lamp in one of them; the far wall of the dark one, with and without shadow maps.
#[test]
#[ignore = "a measurement"]
fn measure_lamps_through_a_wall() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(mut rig) = paper_rig("wall", 2, &[800.0], 256, Paper::Streamed) else {
        return;
    };
    for method in [ShadowMethod::Baked, ShadowMethod::Cascaded] {
        for maps in [0, 4] {
            let mut settings = rig.lighting.settings();
            settings.shadow_method = method;
            settings.max_local_lights = maps;
            rig.lighting.set_settings(settings);
            let dark = rig.mean([4.6, 1.5, 2.0], [7.8, 1.5, 2.0], 0.6);
            let lit = rig.mean([0.6, 1.5, 2.0], [3.8, 1.5, 2.0], 0.6);
            let texels = rig.look_at_size(
                [640, 480],
                in_sealed(4.5, 1.9, 0.6),
                in_sealed(7.2, 0.8, 3.0),
                1.3,
            );
            save(
                &format!("wall-{method:?}-{maps}"),
                &texels,
                [640, 480],
                0.04,
            );
            println!(
                "measure: {method:?}, {maps} shadow maps: the dark room's far wall {dark:.4?} nits, \
                 the lit room's {lit:.4?}"
            );
        }
    }
}

/// LGT-72: a lamp that the world streams draws what the same light set by hand draws, to the bit,
/// with the shadow of its baked channel, whether it is there before its cell's bake or after it.
#[test]
fn a_world_lamp_draws_what_a_hand_set_one_draws() {
    let run = |streamed: bool, late: bool| {
        let mut rig = room_rig(1)?;
        rig.lighting.remove_light(1);
        rig.lighting.set_settings(LightingSettings {
            gi_method: GiMethod::Baked,
            shadow_method: ShadowMethod::Baked,
            ..LightingSettings::for_tier(QualityTier::High)
        });
        rig.lighting.set_key_sun(Some(key_suns()[1]));
        let id = LampId {
            cell: leaf(LIT),
            index: 0,
        };
        let lamp = point_light(
            corner(leaf(LIT)).offset(Vec3::new(8.0, 2.0, 8.0)),
            &LightCommon::default(),
            &PointLight::default(),
        );
        let end = (euc_lighting::units::point_intensity_cd(lamp.intensity) / 0.5).sqrt();
        let mut desc = LightDesc::point(lamp.position, lamp.intensity, end.clamp(1.0, 64.0));
        desc.color = lamp.color;
        desc.casts_shadows = true;
        if streamed {
            rig = rig.with_lamps();
            if late {
                assert!(rig.lamps.as_ref().unwrap().set_scale(id, 0.0));
            }
        } else if !late {
            rig.lighting.set_light(7, desc);
        }
        rig.run(AT_ROOM, 20);
        assert_eq!(rig.room(), CellState::Active);
        if late {
            match &rig.lamps {
                Some(lamps) => assert!(lamps.set_scale(id, 1.0)),
                None => rig.lighting.set_light(7, desc),
            }
        }
        rig.run(AT_ROOM, 2);
        if streamed {
            let desc = desc.with_place(LightPlace::Outside);
            assert_eq!(rig.lighting.light(world_lamp_key(id)), Some(desc));
        }
        Some(rig.hdr())
    };
    let Some(by_hand) = run(false, false) else {
        return;
    };
    assert!(by_hand.iter().any(|b| *b != 0));
    for (streamed, late) in [(false, true), (true, false), (true, true)] {
        let drawn = run(streamed, late).unwrap();
        assert!(drawn == by_hand, "streamed {streamed}, late {late}");
    }
}

/// LGT-73: a lamp that has the shadow map draws the same to the bit whether its place is known or
/// not, under both shadow methods, and `cascaded` as if the bake held nothing of it. A speck of a
/// lamp beside it has no map, so the probes' channels are read.
#[test]
fn a_lamp_with_a_map_is_as_before() {
    let run = |method, key, place| {
        let mut rig = room_rig(1)?;
        rig.lighting.remove_light(1);
        rig.lighting.set_settings(LightingSettings {
            gi_method: GiMethod::Baked,
            shadow_method: method,
            max_local_lights: 1,
            ..LightingSettings::for_tier(QualityTier::High)
        });
        rig.lighting.set_key_sun(Some(key_suns()[1]));
        let at = corner(leaf(LIT)).offset(Vec3::new(8.0, 2.0, 8.0));
        let lamp = LightDesc::point(at, 800.0, 12.0).with_shadows(true);
        rig.lighting.set_light(key, lamp.with_place(place));
        let mut speck = LightDesc::point(in_room(2.2, 1.5, 2.0), 0.01, 0.1);
        speck.casts_shadows = true;
        let speck = speck.with_place(LightPlace::Outside);
        rig.lighting.set_light(9, speck);
        rig.run(AT_ROOM, 22);
        assert_eq!(rig.room(), CellState::Active);
        Some(rig.hdr())
    };
    // The bake's light is the one under key 7.
    for (method, key) in [(ShadowMethod::Baked, 7), (ShadowMethod::Cascaded, 8)] {
        let Some(before) = run(method, key, LightPlace::Unknown) else {
            return;
        };
        assert!(before.iter().any(|b| *b != 0));
        let after = run(method, 7, LightPlace::Outside).unwrap();
        assert!(after == before, "{method:?}");
    }
}

impl Rig {
    fn with_maps(&mut self, method: ShadowMethod, maps: u32) {
        let mut settings = self.lighting.settings();
        settings.shadow_method = method;
        settings.max_local_lights = maps;
        self.lighting.set_settings(settings);
    }

    /// The far wall of the `n`th of the [`paper_room`]s, seen from the near one.
    fn far_wall(&mut self, n: u16) -> f32 {
        let x = 4.0 * f32::from(n);
        let light = self.mean([x + 0.6, 1.5, 2.0], [x + 3.8, 1.5, 2.0], 0.6);
        light.into_iter().fold(0.0, f32::max)
    }
}

/// LGT-73, the gate: with no shadow map at all, a lamp of the world lights its own room as it does
/// with maps, its table still has a shadow, and the closed room next door stays dark.
#[test]
fn a_lamp_without_a_map_stops_at_the_wall() {
    let Some(mut rig) = paper_rig("bare", 2, &[800.0], 64, Paper::Streamed) else {
        return;
    };
    let lamps = rig.lamps.clone().unwrap();
    let id = lamps.nearest(paper_lamp(), 0.1).expect("the lamp");
    for method in [ShadowMethod::Baked, ShadowMethod::Cascaded] {
        rig.with_maps(method, 4);
        let mapped = rig.far_wall(0);
        rig.with_maps(method, 0);
        let (lit, dark) = (rig.far_wall(0), rig.far_wall(1));
        // On the floor, behind the table as the lamp sees it, and as far from the lamp beside it:
        // what the lamp itself gives, without what the walls send back.
        let floor = |rig: &mut Rig, z| rig.mean([1.0, 1.9, z], [1.0, 0.2, z], 0.1)[0];
        let with = [1.9, 3.3].map(|z| floor(&mut rig, z));
        assert!(lamps.set_scale(id, 0.0));
        rig.run(AT_ROOM, 1);
        let without = [1.9, 3.3].map(|z| floor(&mut rig, z));
        assert!(lamps.set_scale(id, 1.0));
        rig.run(AT_ROOM, 1);
        let [shade, open] = [0, 1].map(|i| with[i] - without[i]);
        println!(
            "measure: {method:?}: no maps: the lit wall {lit:.4} nits ({mapped:.4} with maps), the \
             dark room's {dark:.4}; its own light on the floor {shade:.4} in the table's shadow, {open:.4} beside it"
        );
        assert!(dark <= 0.01, "{method:?}: {dark}");
        assert!((lit / mapped - 1.0).abs() < 0.03, "{method:?}: {lit}");
        assert!(shade < 0.7 * open, "{method:?}: {shade} against {open}");
    }
}

/// LGT-73: a room without probes of its own, as in a world baked before LGT-67 or while they are
/// read, has its lamp's light without a map too, and a room beside it with probes stays dark.
#[test]
fn a_lamp_lights_a_room_without_probes() {
    let Some(mut rig) = paper_rig("bare-room", 2, &[], 64, Paper::ByHand) else {
        return;
    };
    // The bake does not know it, so no channel of the cell's page says that the wall sees it.
    let lamp = LightDesc::point(paper_lamp(), 800.0, 12.0).with_shadows(true);
    let lamp = lamp.with_place(LightPlace::Room(ROOM.0.into()));
    rig.lighting.set_light(7, lamp);
    rig.lighting.remove_probe_room(ROOM.0.into());
    for method in [ShadowMethod::Baked, ShadowMethod::Cascaded] {
        rig.with_maps(method, 4);
        let mapped = rig.far_wall(0);
        rig.with_maps(method, 0);
        let (lit, dark) = (rig.far_wall(0), rig.far_wall(1));
        assert_eq!(rig.lighting.probe_page_stats().rooms, 1);
        println!("measure: B {method:?}: {lit:.4} nits, {mapped:.4} with maps, dark {dark:.4}");
        assert!(
            mapped > 1.0 && lit >= 0.9 * mapped,
            "{method:?}: {lit} for {mapped}"
        );
        assert!(dark <= 0.01, "{method:?}: {dark}");
    }
}

/// LGT-73's pictures: from a dark room through an open doorway into the lit one, and the lit room,
/// with four shadow maps and with none. With `EUC_ROOM_SHOTS=<dir>` it writes them.
#[test]
#[ignore = "a measurement"]
fn measure_a_lamp_without_a_map() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(mut rig) = paper_rig("shots", 2, &[800.0], 1024, Paper::Doorways) else {
        return;
    };
    let size = [640, 480];
    for maps in [4, 0] {
        rig.with_maps(ShadowMethod::Baked, maps);
        for (name, eye, to) in [
            ("doorway", [7.4, 1.9, 3.4], [4.4, 0.8, 0.8]),
            ("lit", [3.6, 1.9, 3.6], [0.9, 0.8, 0.9]),
        ] {
            let at = |[x, y, z]: [f32; 3]| in_sealed(x, y, z);
            let texels = rig.look_at_size(size, at(eye), at(to), 1.3);
            save(&format!("bare-{name}-{maps}"), &texels, size, 0.04);
        }
        let floor = |rig: &mut Rig, x| rig.mean([x, 1.9, 1.0], [x, 0.2, 1.0], 0.1)[0];
        let row: Vec<String> = (0..12u8)
            .map(|i| format!("{:.2}", floor(&mut rig, 3.0 + 0.4 * f32::from(i))))
            .collect();
        println!(
            "measure: D {maps} maps: the floor from 3 m on through the door: {}",
            row.join(" ")
        );
    }
}

/// LGT-73: the last of six closed rooms in a row has no lamp and stays dark, whichever of the others'
/// lamps the bake has given its page: the near ones, or, where they are so much brighter, the far
/// ones, as bakes had it before.
#[test]
fn a_dark_room_past_many_lamps_stays_dark() {
    let gently = [1600.0, 1400.0, 1200.0, 1000.0, 800.0];
    let steeply = [40_000.0, 16_000.0, 5_000.0, 1_000.0, 50.0];
    for (name, lumens) in [("near", gently), ("far", steeply)] {
        let Some(mut rig) = paper_rig(name, 6, &lumens, 16, Paper::Streamed) else {
            return;
        };
        for method in [ShadowMethod::Baked, ShadowMethod::Cascaded] {
            rig.with_maps(method, 0);
            let (dark, beside) = (rig.far_wall(5), rig.far_wall(4));
            println!(
                "measure: {name}, {method:?}: the dark room {dark:.4} nits, the one beside it \
                 {beside:.4}"
            );
            assert!(dark <= 0.01 && beside > 0.1, "{name}, {method:?}: {dark}");
        }
    }
}

/// LGT-67's figures and pictures: the light along a plank through an open door, from 1 m outside to
/// 1 m inside, and the step where the room's probes begin, for a door that faces the sun and one that
/// does not; and what a room's probes take. With `EUC_ROOM_SHOTS=<dir>` it writes the
/// pictures for review there.
#[test]
#[ignore = "a measurement"]
fn measure_a_room_with_an_open_door() {
    let _alone = euc_verify_harness::bench::exclusive();
    let size = [640, 480];
    let (sunny, shady) = (noon(), Vec3::new(noon().x, noon().y, -noon().z));
    for (door, sun, own) in [
        (None, sunny, false),
        (None, sunny, true),
        (Some("sunny"), sunny, false),
        (Some("sunny"), sunny, true),
        (Some("shady"), shady, false),
        (Some("shady"), shady, true),
        (Some("sunny-blended"), sunny, true),
        (Some("shady-blended"), shady, true),
    ] {
        let Some(mut rig) = sealed_rig(door.is_some(), sun) else {
            return;
        };
        if !own {
            rig.lighting.remove_probe_room(ROOM.0.into());
        }
        let blended = door.is_some_and(|door| door.ends_with("blended"));
        rig.open_door(if blended { 1.0 } else { 0.0 });
        let probes = if own { "own" } else { "cells" };
        // Things that only probes light: a post, a crate and a plank through the doorway.
        rig.white_slab(in_sealed(1.2, 1.1, 4.6), Vec3::new(0.4, 1.7, 0.4), false);
        rig.white_slab(in_sealed(4.5, 0.65, 4.2), Vec3::new(0.8, 0.8, 0.8), false);
        if let Some(side) = door {
            let row = rig.along_the_plank();
            let line: Vec<String> = row
                .iter()
                .step_by(10)
                .map(|l| format!("{:.3}", luminance(l)))
                .collect();
            println!(
                "measure: {side} door, probes {probes}: along the plank, from 1.1 m outside, every 10 cm: {}",
                line.join(" ")
            );
            println!(
                "measure: at the box's edge a step of {:.1} %",
                100.0 * edge_step(&row)
            );
            // Somebody stands in the doorway.
            rig.white_slab(in_sealed(3.0, 1.19, 0.0), Vec3::new(0.4, 1.8, 0.4), false);
            let (eye, to) = (in_sealed(4.6, 2.2, -4.5), in_sealed(2.8, 0.8, 1.5));
            let texels = rig.look_at_size(size, eye, to, 0.9);
            save(&format!("{side}-door-outside-{probes}"), &texels, size, 0.6);
        }
        let name = door.map_or("sealed".into(), |side| format!("{side}-door-inside"));
        let (eye, to) = (in_sealed(5.2, 2.6, 5.4), in_sealed(2.4, 0.6, 1.0));
        let texels = rig.look_at_size(size, eye, to, 1.3);
        save(&format!("{name}-{probes}"), &texels, size, 0.6);
        let (eye, to) = (in_sealed(4.6, 2.4, 0.6), in_sealed(2.4, 0.7, 4.4));
        let texels = rig.look_at_size(size, eye, to, 1.3);
        save(&format!("{name}-far-end-{probes}"), &texels, size, 0.6);
    }
    // One key at the shipping quality, on four workers.
    let (manifest, content) = sealed_room(true);
    let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    let mut how = sealed_bake(sunny);
    how.rays_per_probe = 1024;
    how.lightmap = None;
    let dir = euc_verify_harness::scratch_dir("euc-room-bake-time");
    let cache = Arc::new(DerivedDataCache::open(&dir, 1 << 32).unwrap());
    let runner = StepRunner::new(cache).with_workers(4);
    let baker = CellBaker {
        runner: &runner,
        content: &content,
    };
    let started = std::time::Instant::now();
    let bake = baker.bake_interior(&manifest, ROOM, &how).unwrap();
    let volume = &bake.probes[0].volume;
    let entries = 3 + volume.gpu_coefficients().len();
    println!(
        "measure: a room of 6 by 4 by 6 m: {} probes in {:.2} s, a page of {} bytes, {} a key on disk",
        volume.len(),
        started.elapsed().as_secs_f64(),
        entries * 16,
        bake.probes[0].bytes.len()
    );
}

/// LGT-70: the ground lies half a spacing under the lowest probes to the bit, and what is read back
/// from the depth buffer falls on both sides of that. No row of pixels may miss the probes and with
/// them the building's shade.
#[test]
fn flat_ground_in_the_shade_has_no_bright_rows() {
    let sun = Vec3::new(noon().x, noon().y, -noon().z);
    let Some(mut rig) = sealed_rig(false, sun) else {
        return;
    };
    let [w, h] = [640, 480];
    let (eye, to) = (in_sealed(4.6, 2.2, -4.5), in_sealed(2.8, 0.8, 1.5));
    let texels = rig.look_at_size([w, h], eye, to, 0.9);
    let column = |x: u32| -> Vec<f32> {
        (0..h)
            .map(|y| luminance(&texels[(y * w + x) as usize]))
            .collect()
    };
    for x in [100, 500, 620] {
        let rows = column(x);
        let shade = rows.iter().copied().fold(f32::MAX, f32::min);
        let light = rows.iter().copied().fold(0.0, f32::max);
        assert!(
            shade < 0.8 * light,
            "no shade in the picture: {shade} {light}"
        );
        for y in 2..rows.len() - 2 {
            let beside = rows[y - 2].max(rows[y + 2]);
            assert!(
                rows[y] < 1.05 * beside,
                "column {x}, row {y}: {} by {beside}",
                rows[y]
            );
        }
    }
}

impl Rig {
    /// The share of a view's pixels that read a lightmap.
    fn lightmapped(&mut self, eye: [f32; 3], to: [f32; 3], fov: f32) -> f32 {
        self.lighting
            .request_capture(&[euc_lighting::LIGHTMAP_TARGET]);
        let at = |[x, y, z]: [f32; 3]| in_sealed(x, y, z);
        self.look(at(eye), at(to), fov);
        let id = ViewId(100 + self.tick as u32);
        let device = self.renderer.device();
        let read = self
            .lighting
            .read_capture(device, id, euc_lighting::LIGHTMAP_TARGET)
            .expect("the lightmap target");
        let texels = read.bytes.as_chunks::<16>().0;
        assert_eq!(texels.len(), (SHOT[0] * SHOT[1]) as usize);
        let lit = texels
            .iter()
            .filter(|t| {
                let word = |k: usize| u32::from_le_bytes(std::array::from_fn(|b| t[4 * k + b]));
                let words = [0, 1, 2, 3].map(word);
                euc_lighting::lightmap::LightmapTexel::from_words(words)
                    .lightmap
                    .is_some()
            })
            .count();
        lit as f32 / texels.len() as f32
    }

    /// The light of the lit room's far wall, floor and ceiling, a mean over the three.
    fn bounced(&mut self) -> f32 {
        let wall = self.far_wall(0);
        let floor = self.mean([0.8, 2.4, 3.2], [0.8, 0.2, 3.0], 0.5);
        let ceiling = self.mean([1.0, 0.6, 3.0], [1.0, 2.8, 2.9], 0.6);
        let brightest = |c: [f32; 3]| c.into_iter().fold(0.0, f32::max);
        (wall + brightest(floor) + brightest(ceiling)) / 3.0
    }
}

/// LGT-71, the gate: two closed rooms whose meshes ask for lightmap UVs, cooked and baked by the two
/// commands and drawn from the world folder's own mesh files. Every object has a lightmap, the dark
/// room stays dark, and the light is what the probes give and counted once.
#[test]
fn a_listed_room_has_a_lightmap() {
    let lit = |name, uvs| paper_rig_with(name, 2, &[800.0], 64, Paper::Streamed, uvs);
    let Some(mut rig) = lit("lightmapped", Some(4.0)) else {
        return;
    };
    for room in &rig.cooked.rooms {
        assert_eq!(room.receiver_instances.len(), 7, "{:?}", room.interior);
        assert!(room.caster_instances.is_empty(), "{:?}", room.interior);
    }
    rig.with_maps(ShadowMethod::Cascaded, 4);
    for (what, eye, to) in [
        ("floor", [0.8, 2.4, 3.2], [0.8, 0.2, 3.0]),
        ("far wall", [0.6, 1.5, 2.0], [3.8, 1.5, 2.0]),
    ] {
        let share = rig.lightmapped(eye, to, 0.6);
        println!("measure: {what}: {share:.4} of its pixels read a lightmap");
        assert!(share >= 0.99, "{what}: {share}");
    }
    let lamps = rig.lamps.clone().unwrap();
    let id = lamps.nearest(paper_lamp(), 0.1).expect("the lamp");
    let (under, dark) = (rig.under_the_lamp(), rig.far_wall(1));
    let shadow = |rig: &mut Rig| [1.9, 3.3].map(|z| rig.mean([1.0, 1.9, z], [1.0, 0.2, z], 0.1)[0]);
    rig.with_maps(ShadowMethod::Baked, 4);
    let (baked_dark, [shade, open]) = (rig.far_wall(1), shadow(&mut rig));
    rig.with_maps(ShadowMethod::Cascaded, 4);
    assert!(lamps.set_scale(id, 0.0));
    rig.run(AT_ROOM, 1);
    let bounced = rig.bounced();
    let direct = under - rig.under_the_lamp();

    let mut probes = lit("probed", None).unwrap();
    probes.with_maps(ShadowMethod::Cascaded, 4);
    assert_eq!(probes.cooked.rooms[0].receiver_instances.len(), 0);
    let probed_under = probes.under_the_lamp();
    let lamps = probes.lamps.clone().unwrap();
    let id = lamps.nearest(paper_lamp(), 0.1).expect("the lamp");
    assert!(lamps.set_scale(id, 0.0));
    probes.run(AT_ROOM, 1);
    let probed = probes.bounced();
    let probed_direct = probed_under - probes.under_the_lamp();
    println!(
        "measure: the dark room's wall {dark:.4} nits ({baked_dark:.4} baked); bounced light \
         {bounced:.4}, {probed:.4} by probes; under the lamp {direct:.4} of its own, \
         {probed_direct:.4} with probes; baked, {shade:.4} in the table's shadow, {open:.4} beside it"
    );
    assert!(dark <= 0.01 && baked_dark <= 0.01, "{dark} {baked_dark}");
    assert!((bounced / probed - 1.0).abs() < 0.1, "{bounced} {probed}");
    // Its own light, without what the walls send back: a lightmap does not hold it, so it is there
    // once.
    assert!((direct / probed_direct - 1.0).abs() < 0.05, "{direct}");
    assert!(shade < open, "{shade} against {open}");
}

/// LGT-71's pictures and figures: [`paper_room`]s lit by probes and by lightmaps of two densities. How
/// even the bounced light of the far wall is, against a fine lightmap; what the bake and the frame
/// cost. With `EUC_ROOM_SHOTS=<dir>` it writes the pictures.
#[test]
#[ignore = "a measurement"]
fn measure_a_room_with_lightmaps() {
    let _alone = euc_verify_harness::bench::exclusive();
    let size = [640, 480];
    let mut walls: Vec<(&str, Vec<f32>)> = Vec::new();
    for (name, uvs) in [
        ("truth", Some(16.0)),
        ("probes", None),
        ("lightmaps-4", Some(4.0)),
        ("lightmaps-8", Some(8.0)),
        ("probes-high", None),
        ("lightmaps-4-high", Some(4.0)),
        ("lightmaps-8-high", Some(8.0)),
    ] {
        let lumens = [800.0];
        let rig = paper_rig_with(name, 1, &lumens, 1024, Paper::Streamed, uvs);
        let Some(mut rig) = rig else {
            return;
        };
        let bytes: usize = rig.cooked.payloads.values().map(Vec::len).sum();
        println!("measure: {name}: {bytes} bytes in the world's folder");
        for method in [ShadowMethod::Cascaded, ShadowMethod::Baked] {
            rig.with_maps(method, 4);
            let (eye, to) = (in_sealed(3.6, 1.9, 3.6), in_sealed(0.9, 0.8, 0.9));
            let texels = rig.look_at_size(size, eye, to, 1.3);
            save(&format!("{name}-{method:?}"), &texels, size, 0.04);
            let view = [View::perspective(ViewId(7), eye, 1.3, 640, 480).looking_at(to)];
            let mut times: BTreeMap<String, Vec<f64>> = BTreeMap::new();
            for frame in 0..24 {
                let input = FrameInput {
                    views: &view,
                    time: 0.0,
                };
                rig.renderer.render(&input).unwrap();
                rig.renderer.device().wait_idle().unwrap();
                let passes = rig.lighting.pass_timings(rig.renderer.device());
                for (pass, ms) in passes.iter().filter(|_| frame >= 4) {
                    times.entry(pass.to_string()).or_default().push(*ms);
                }
            }
            for pass in ["lighting.resolve", "lighting.lightmap"] {
                for ms in times
                    .iter_mut()
                    .filter(|(n, _)| n.ends_with(pass))
                    .map(|t| t.1)
                {
                    ms.sort_by(f64::total_cmp);
                    println!(
                        "measure: {name}, {method:?}: {pass} {:.3} ms",
                        ms[ms.len() / 2]
                    );
                }
            }
        }
        rig.with_maps(ShadowMethod::Cascaded, 4);
        let lamps = rig.lamps.clone().unwrap();
        let id = lamps.nearest(paper_lamp(), 0.1).expect("the lamp");
        assert!(lamps.set_scale(id, 0.0));
        rig.run(AT_ROOM, 1);
        let (eye, to) = (in_sealed(0.6, 1.5, 2.0), in_sealed(3.8, 1.5, 2.0));
        let texels = rig.look_at_size([128, 128], eye, to, 0.7);
        let patch = |n: usize| {
            let (px, py) = (n % 8 * 16, n / 8 * 16);
            let block = (0..256).map(|i| luminance(&texels[(py + i / 16) * 128 + px + i % 16]));
            block.sum::<f32>() / 256.0
        };
        walls.push((name, (0..64).map(patch).collect()));
    }
    let truth = walls.remove(0).1;
    for (name, wall) in walls {
        let off: Vec<f32> = wall
            .iter()
            .zip(&truth)
            .map(|(a, b)| 100.0 * (a / b - 1.0).abs())
            .collect();
        let mean = off.iter().sum::<f32>() / 64.0;
        let most = off.iter().fold(0.0f32, |a, b| a.max(*b));
        let both = wall.iter().sum::<f32>() / truth.iter().sum::<f32>();
        println!("measure: {name}: the far wall as a whole {both:.4} of the truth's");
        println!("measure: {name}: the far wall {mean:.2} % off in the mean, {most:.2} % at most");
    }
}

/// LGT-71's look at a doorway: the joints of the wall's pieces show no lines.
#[test]
#[ignore = "a picture"]
fn draw_a_doorway_with_lightmaps() {
    let size = [640, 480];
    for (name, uvs) in [("probes", None), ("lightmaps-4", Some(4.0))] {
        let name = format!("doorway-{name}");
        let Some(mut rig) = paper_rig_with(&name, 2, &[800.0], 1024, Paper::Doorways, uvs) else {
            return;
        };
        rig.with_maps(ShadowMethod::Cascaded, 4);
        let (eye, to) = (in_sealed(0.8, 1.9, 2.6), in_sealed(5.5, 0.6, 0.9));
        let texels = rig.look_at_size(size, eye, to, 1.2);
        save(&name, &texels, size, 0.04);
    }
}
