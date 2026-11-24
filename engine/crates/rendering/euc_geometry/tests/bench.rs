//! The crowd skinning benchmark (GEOM-04): about 64 LOD0 characters skinned in one dispatch,
//! the `bench_crowd_skinning` row of the module's budgets; and the CPU cost of the culling
//! feature per frame over 10,000 instances under the `visbuffer` pipeline (GEOM-13), the
//! `bench_geometry_cpu` row; and the instance cull with its batching over a million-tree forest
//! (GEOM-15), the `bench_forest` row. `bench_*` tests are ignored; the perf
//! gate runs them with `--ignored bench_` and judges what they record against
//! `verify/baselines/`. On a software rasteriser or an adapter without timestamps they record
//! nothing, so a CPU's timings never pass or fail a GPU budget.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use euc_geometry::{CullingFeature, SkinSource, SkinningFeature, SKIN_PASS};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, InstanceDesc, MeshData, PipelineKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, RendererSettings, ResourceUse, View,
    ViewId,
};
use euc_rhi::Device;

/// Characters in the crowd, as the budget row names.
const CROWD: usize = 64;
/// Rings and sides of each character's stand-in mesh: 12,000 vertices, about a LOD0 hero.
const RINGS: usize = 200;
const SIDES: usize = 60;
const WARMUP_FRAMES: u32 = 8;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A 1.8 m capsule-ish tube skinned to a chain of eight joints, two weights per vertex.
fn tube() -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..RINGS {
        let t = ring as f32 / (RINGS - 1) as f32;
        let y = t * 1.8;
        let bone = t * 7.0;
        let j = (bone.floor() as u16).min(6);
        let w = bone - j as f32;
        for side in 0..SIDES {
            let a = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            mesh.positions.push([0.2 * a.cos(), y, 0.2 * a.sin()]);
            mesh.uvs.push([side as f32 / SIDES as f32, t]);
            mesh.joints.push([j, j + 1, 0, 0]);
            mesh.weights.push([1.0 - w, w, 0.0, 0.0]);
        }
    }
    for ring in 0..RINGS as u32 - 1 {
        for side in 0..SIDES as u32 {
            let a = ring * SIDES as u32 + side;
            let b = ring * SIDES as u32 + (side + 1) % SIDES as u32;
            mesh.indices.extend([
                a,
                a + SIDES as u32,
                b,
                b,
                a + SIDES as u32,
                b + SIDES as u32,
            ]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// Why this machine records nothing, or `None` when it can measure.
fn unmeasurable(device: &Device) -> Option<String> {
    let info = device.info();
    if info.is_software() {
        return Some(format!("{} is a software rasteriser", info.name));
    }
    if device.caps().timestamp_period_ns <= 0.0 {
        return Some(format!("{} has no timestamp queries", info.name));
    }
    None
}

/// Milliseconds of `geo.skin` per frame over `frames` frames of a posed crowd.
fn crowd_skinning(device: &Device, frames: usize) -> Vec<f64> {
    let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
    let feature = SkinningFeature::default();
    let skinning = feature.skinning();
    let timings = skinning.timings();
    r.add_feature(Box::new(feature)).unwrap();
    let mesh = tube();
    let scene = r.scene_mut();
    let handle = scene.meshes_mut().upload(device, &mesh).unwrap();
    let geometry = scene.meshes_mut().single(handle).unwrap();
    let source = SkinSource::new(scene, handle, &mesh).unwrap();
    let mut crowd = Vec::new();
    for k in 0..CROWD {
        let (x, z) = ((k % 8) as f64 - 3.5, -((k / 8) as f64) - 3.0);
        let instance = scene
            .spawn(InstanceDesc::new(geometry, at(x, -1.0, z)))
            .unwrap();
        skinning.add(instance, source);
        crowd.push(instance);
    }
    let view = View::perspective(ViewId(0), at(0.0, 0.5, 4.0), 1.0, 640, 360)
        .looking_at(at(0.0, 0.0, -6.0));
    let mut samples = Vec::new();
    for f in 0..WARMUP_FRAMES as usize + frames {
        for (k, instance) in crowd.iter().enumerate() {
            let phase = f as f32 * 0.1 + k as f32;
            let joints: Vec<_> = (0..8)
                .map(|j| {
                    let pivot = Vec3::new(0.0, j as f32 * 1.8 / 7.0, 0.0);
                    let rotation = Quat::from_axis_angle(Vec3::Z, 0.1 * (phase + j as f32).sin());
                    let t = Transform {
                        translation: pivot - rotation.rotate(pivot),
                        rotation,
                        scale: Vec3::ONE,
                    };
                    euc_renderer::math::instance_matrix(&t, Vec3::ZERO)
                })
                .collect();
            skinning
                .set_pose(r.scene_mut(), *instance, &joints)
                .unwrap();
        }
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: f as f32 / 60.0,
        })
        .expect("frame");
        if f >= WARMUP_FRAMES as usize
            && let Some((_, ms)) = timings
                .read(device)
                .into_iter()
                .find(|(p, _)| *p == SKIN_PASS)
        {
            samples.push(ms);
        }
    }
    assert_eq!(skinning.stats().vertices as usize, CROWD * RINGS * SIDES);
    samples
}

#[test]
#[ignore = "a benchmark"]
fn bench_crowd_skinning() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        println!("euc_geometry::bench_crowd_skinning: not measured: no GPU adapter");
        return;
    };
    if let Some(why) = unmeasurable(&device) {
        println!("euc_geometry::bench_crowd_skinning: not measured: {why}");
        return;
    }
    let samples = crowd_skinning(&device, euc_verify_harness::bench::sample_count());
    euc_verify_harness::bench::record("euc_geometry::bench_crowd_skinning", "ms", &samples);
}

#[test]
fn the_crowd_skins_headless() {
    // Any adapter, software ones included, skins the crowd; only the budget row needs real
    // hardware.
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let samples = crowd_skinning(&device, 2);
    if device.caps().timestamp_period_ns > 0.0 && device.caps().timestamps {
        assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));
    }
    println!(
        "lavapipe geo.skin over {} vertices: {samples:?} ms",
        CROWD * RINGS * SIDES
    );
}

/// Instances in the CPU benchmark's scene, as the budget row names.
const INSTANCES: usize = 10_000;

/// [`CullingFeature`], timing the CPU it spends in `prepare` and `build` each frame.
struct Timed {
    inner: CullingFeature,
    spent: Arc<Mutex<f64>>,
}

impl Timed {
    fn time<T>(&mut self, f: impl FnOnce(&mut CullingFeature) -> T) -> T {
        let started = Instant::now();
        let out = f(&mut self.inner);
        *self.spent.lock().unwrap() += started.elapsed().as_secs_f64() * 1000.0;
        out
    }
}

impl RenderFeature for Timed {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn replaces(&self) -> &'static [&'static str] {
        self.inner.replaces()
    }
    fn uses(&self) -> Vec<ResourceUse> {
        self.inner.uses()
    }
    fn settings(&self) -> &'static [&'static str] {
        self.inner.settings()
    }
    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.inner.apply_setting(key, value)
    }
    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.inner.register(ctx)
    }
    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.time(|inner| inner.prepare(ctx))
    }
    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        self.time(|inner| inner.build(view, graph, ctx));
    }
}

/// Milliseconds of CPU the culling feature spends per frame over `frames` frames of
/// [`INSTANCES`] small cubes,, one of them moved each frame.
fn geometry_cpu(device: &Device, frames: usize) -> Vec<f64> {
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::VisBuffer,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(device, desc).expect("renderer");
    let spent = Arc::new(Mutex::new(0.0));
    r.add_feature(Box::new(Timed {
        inner: CullingFeature::new(),
        spent: spent.clone(),
    }))
    .unwrap();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(device, &MeshData::cube(0.05))
        .unwrap();
    let cube = scene.meshes_mut().single(mesh).unwrap();
    let mut instances = Vec::with_capacity(INSTANCES);
    for k in 0..INSTANCES {
        let (x, y, z) = ((k % 100) as f64, ((k / 100) % 10) as f64, (k / 1000) as f64);
        let p = at(x * 0.2 - 10.0, y * 0.2 - 1.0, -z * 0.5 - 4.0);
        instances.push(scene.spawn(InstanceDesc::new(cube, p)).unwrap());
    }
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 320, 180);
    let mut samples = Vec::new();
    for f in 0..WARMUP_FRAMES as usize + frames {
        // Instances move every frame; the slots stay put.
        let k = f % INSTANCES;
        r.scene_mut()
            .set_transform(
                instances[k],
                at(0.0, f as f64 * 1e-3, -4.0),
                Quat::IDENTITY,
                Vec3::ONE,
            )
            .unwrap();
        *spent.lock().unwrap() = 0.0;
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: f as f32 / 60.0,
        })
        .expect("frame");
        if f >= WARMUP_FRAMES as usize {
            samples.push(*spent.lock().unwrap());
        }
    }
    samples
}

#[test]
#[ignore = "a benchmark"]
fn bench_geometry_cpu() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // CPU time: any adapter that runs the `visbuffer` pipeline measures it.
    let Some(device) = Device::headless_for_test() else {
        println!("euc_geometry::bench_geometry_cpu: not measured: no GPU adapter");
        return;
    };
    if !device.caps().gpu_driven() {
        println!("euc_geometry::bench_geometry_cpu: not measured: no GPU-driven draws");
        return;
    }
    let samples = geometry_cpu(&device, euc_verify_harness::bench::sample_count());
    euc_verify_harness::bench::record("euc_geometry::bench_geometry_cpu", "ms", &samples);
}

/// Trees in the forest benchmark, as the budget row names.
const FOREST: usize = 1_000_000;

/// A seeded forest of `trees` trees of three species of three LODs each, in a square ahead of
/// a camera on the ground, spawned as one batch per species. Returns the renderer, the view and
/// the culling stats.
fn forest(device: &Device, trees: usize) -> (Renderer, View, euc_geometry::CullStatsReader) {
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::VisBuffer,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(device, desc).expect("renderer");
    let culling = CullingFeature::new();
    let stats = culling.stats();
    r.add_feature(Box::new(culling)).unwrap();
    let side = (trees as f64).sqrt().ceil() as usize;
    let mut by_species = vec![Vec::new(); 3];
    let mut state = 0x2545_f491_u32;
    for i in 0..trees {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let (x, z) = ((i % side) as f64, (i / side) as f64);
        let jitter = (state >> 8) as f64 / (1u32 << 24) as f64;
        by_species[state as usize % 3].push(euc_geometry::BatchTransform::at(at(
            (x - side as f64 / 2.0) * 2.0 + jitter,
            -1.7,
            -2.0 - z * 2.0 - jitter,
        )));
    }
    for (k, transforms) in by_species.iter().enumerate() {
        let scene = r.scene_mut();
        let lods: Vec<_> = (0..3)
            .map(|lod| {
                let mesh = MeshData::cube(0.3 + 0.1 * k as f32 - 0.02 * lod as f32);
                scene.meshes_mut().upload(device, &mesh).unwrap()
            })
            .collect();
        let geometry = scene
            .meshes_mut()
            .add_geometry(&[(lods[0], 0.0), (lods[1], 0.02), (lods[2], 0.1)])
            .unwrap();
        euc_geometry::InstanceBatch::spawn(
            scene,
            geometry,
            euc_renderer::MaterialId::DEFAULT,
            euc_renderer::FLAG_CAST_SHADOW,
            transforms,
            None,
        )
        .unwrap();
    }
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 640, 360);
    (r, view, stats)
}

/// GPU milliseconds of the instance cull and its batching (both passes) per frame.
fn forest_cull(device: &Device, trees: usize, frames: usize) -> Vec<f64> {
    let (mut r, view, _) = forest(device, trees);
    r.set_pass_timing(true);
    let mut samples = Vec::new();
    for f in 0..WARMUP_FRAMES as usize + frames {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: f as f32 / 60.0,
        })
        .expect("frame");
        if f >= WARMUP_FRAMES as usize
            && let Some((_, passes)) = r.wait_pass_timings()
        {
            let ms: f64 = passes
                .iter()
                .filter(|(name, _)| {
                    name.ends_with("/geometry.cull") || name.ends_with("/geometry.cull_late")
                })
                .map(|(_, ms)| ms)
                .sum();
            samples.push(ms);
        }
    }
    samples
}

#[test]
#[ignore = "a benchmark"]
fn bench_forest() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        println!("euc_geometry::bench_forest: not measured: no GPU adapter");
        return;
    };
    if let Some(why) = unmeasurable(&device) {
        println!("euc_geometry::bench_forest: not measured: {why}");
        return;
    }
    if !device.caps().timestamps_in_encoders {
        println!("euc_geometry::bench_forest: not measured: no timestamps inside encoders");
        return;
    }
    let samples = forest_cull(&device, FOREST, euc_verify_harness::bench::sample_count());
    euc_verify_harness::bench::record("euc_geometry::bench_forest", "ms", &samples);
}

#[test]
fn the_forest_batches_headless() {
    // Any adapter culls and batches a forest; 40,000 trees keep it quick on a software one.
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    if !device.caps().gpu_driven() {
        return;
    }
    let (mut r, view, stats) = forest(&device, 40_000);
    for f in 0..3 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: f as f32 / 60.0,
        })
        .expect("frame");
    }
    let s = stats.read(&device, view.id).expect("stats");
    // Three species of three LODs, one-sided and static: at most nine draws a pass.
    assert!(s.visible > 1000, "{s:?}");
    assert!(s.draws > 0 && s.draws <= 18, "{s:?}");
    println!("forest of 40,000 trees: {s:?}");
    assert_eq!(device.take_validation_errors(), Vec::new());
}
