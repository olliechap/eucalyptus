//! The crowd skinning benchmark (GEOM-04): about 64 LOD0 characters skinned in one dispatch,
//! the `bench_crowd_skinning` row of the module's budgets. `bench_*` tests are ignored; the perf
//! gate runs them with `--ignored bench_` and judges what they record against
//! `verify/baselines/`. On a software rasteriser or an adapter without timestamps they record
//! nothing, so a CPU's timings never pass or fail a GPU budget.

use euc_geometry::{SkinSource, SkinningFeature, SKIN_PASS};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_renderer::{FrameInput, InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId};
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
    let Ok(device) = Device::headless() else {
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
    let Ok(device) = Device::headless() else {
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
