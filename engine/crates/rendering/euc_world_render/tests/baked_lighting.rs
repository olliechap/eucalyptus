//! LGT-37: a generated world's baked lighting, cooked into cell payloads and streamed back.
//! Six 16 m leaf cells in a row (ground tiles; a lightmapped slab and a lamp in one of them)
//! are baked at three times of day by the cell bake (LGT-22) through a scratch cache, written
//! as `baked_lighting` and `baked_lighting_key` payloads into a `ManifestBuilder` world, and
//! streamed through a real `WorldPartition` and `ScriptedIo` into lighting: pages and atlases
//! come and go with their cells, only the keys the sun's pair names are read, and each cell's
//! page holds the volume its bake made. The run time needs a device for the GPU scene (lavapipe
//! in CI) and returns early without one; the cook test needs none.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{World, WorldDesc};
use euc_lighting::components::{LightCommon, PointLight};
use euc_lighting::time_keys::key_blend;
use euc_lighting::{
    BakedCellLighting, LightDesc, LightingFeature, LightingHandle, PagedCell, PagedProbes,
};
use euc_lighting_bake::{
    baked_cell_payloads, generate_lightmap_uvs, BakeContent, BakeMaterial, BakeSun, CellBake,
    CellBakeSettings, CellBaker, CellPayload, LightmapMesh, LightmapSettings, StaticLight,
    StaticLighting, TimeKey, UvSettings, STATIC_LIGHTING_KIND,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{FrameInput, GeometryId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_world::{
    CellId, CellState, GridDesc, PartitionRole, PayloadRecord, PlannerConfig, PlannerSource,
    ScriptedIo, SourcePriority, StaticMesh, StaticMeshes, StreamConfig, WorldManifest,
    WorldPartition, STATIC_MESHES_KIND,
};
use euc_world_cook::ManifestBuilder;
use euc_world_render::{StaticAssets, WorldBakedLighting, WorldStatics};

const GROUND: AssetId = AssetId(0x6_0001);
const SLAB: AssetId = AssetId(0x6_0002);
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

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-baked-stream-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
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
    let slab = LightmapMesh::grid([4.0, 4.0], 2);
    let lit = generate_lightmap_uvs(&slab, &UvSettings::default())
        .unwrap()
        .apply(&slab);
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
            let lamp = StaticLight::point(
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
}

/// Bakes the world on `workers` workers and adds its baked lighting payloads to the manifest.
fn cook(workers: usize) -> Cooked {
    let (mut manifest, content) = world();
    let before = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    let dir = scratch(&format!("cache{workers}"));
    let runner = StepRunner::new(Arc::new(DerivedDataCache::open(&dir, 1 << 32).unwrap()))
        .with_workers(workers);
    let bakes = CellBaker {
        runner: &runner,
        content: &content,
    }
    .bake_world(&before, &settings())
    .unwrap();
    let mut added = Vec::new();
    for bake in &bakes {
        added.extend(baked_cell_payloads(WORLD, bake, &key_suns()).unwrap());
    }
    let mut payloads = content.payloads;
    for p in &added {
        manifest.add_payload(p.cell, p.record);
        payloads.insert(p.record.asset, p.bytes.clone());
    }
    let _ = std::fs::remove_dir_all(dir);
    Cooked {
        manifest: manifest.finish().unwrap(),
        payloads,
        bakes,
        added,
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
}

impl StaticAssets for Assets {
    fn geometry(&mut self, _mesh: AssetId) -> Option<GeometryId> {
        Some(self.cube)
    }
}

struct Rig {
    renderer: Renderer,
    lighting: LightingHandle,
    partition: WorldPartition,
    statics: WorldStatics,
    baked: WorldBakedLighting,
    io: ScriptedIo,
    world: World,
    assets: Assets,
    tick: u64,
    cooked: Cooked,
}

impl Rig {
    fn new(latency: u32) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        renderer.add_feature(Box::new(feature)).unwrap();
        let meshes = renderer.scene_mut().meshes_mut();
        let cube = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let cube = meshes.single(cube).unwrap();
        let cooked = cook(1);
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
            io,
            world: World::new(WorldDesc::default()),
            assets: Assets { cube },
            tick: 0,
            cooked,
        })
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
            // The lamp's run-time light is light 7; every other light is unknown.
            let lamp_cell = leaf(LIT).to_bits();
            self.baked.sync(
                &self.partition,
                &mut self.io,
                &self.lighting,
                &self.statics,
                &mut |l| (l.cell == lamp_cell).then_some(euc_lighting::LightKey::User(7)),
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
