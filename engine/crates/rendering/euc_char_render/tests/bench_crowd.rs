//! `bench_crowd_p5` (CHAR-07): the GPU time of the `char.crowd` pass drawing 200 crowd bodies
//! from an animation texture, the LOD2 bone-texture row of the module's budgets (0.20 ms, hard
//! limit 0.40 ms). The bodies stand 25 to 80 m away in one 2560 × 1440 view, all in view: a
//! generated tube of about 2,000 triangles over 16 joints, on an atlas of three 2 s clips at
//! 30 Hz. `bench_*` tests are ignored; the perf gate runs them with `--ignored bench_` and judges
//! what they record against `verify/baselines/`. On a software rasteriser or an adapter without
//! timestamps they record nothing (GEOM-04's rule). `the_crowd_draws_headless` draws the same
//! scene small on any adapter.

use euc_char_render::{
    AnimTexture, CharacterFeature, CrowdClip, CrowdDesc, CROWD_BAKE_HZ, CROWD_PASS,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, Mat4Ext, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

/// Bodies in the crowd, as the budget row names.
const CROWD: usize = 200;
const JOINTS: u16 = 16;
/// Rings and sides of the tube: 2 × 30 × 33 = 1,980 triangles.
const RINGS: usize = 34;
const SIDES: usize = 30;
const CLIP_S: f32 = 2.0;
const WARMUP_FRAMES: usize = 8;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A 1.8 m tube skinned along a chain of 16 joints, two weights a vertex.
fn tube() -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..RINGS {
        let t = ring as f32 / (RINGS - 1) as f32;
        let bone = t * f32::from(JOINTS - 1);
        let j = (bone.floor() as u16).min(JOINTS - 2);
        let w = bone - f32::from(j);
        for side in 0..SIDES {
            let a = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            mesh.positions.push([0.2 * a.cos(), t * 1.8, 0.2 * a.sin()]);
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

/// Three 2 s clips of the chain swaying at different rates, at 30 Hz.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(JOINTS, CROWD_BAKE_HZ).unwrap();
    let frames = (CLIP_S * CROWD_BAKE_HZ) as u16;
    for clip in 0..3u64 {
        let mut rows = Vec::new();
        for f in 0..frames {
            let phase = f32::from(f) / f32::from(frames) * std::f32::consts::TAU;
            for j in 0..JOINTS {
                let pivot = Vec3::new(0.0, f32::from(j) * 1.8 / f32::from(JOINTS - 1), 0.0);
                let angle = 0.08 * (phase * (clip + 1) as f32 + f32::from(j) * 0.4).sin();
                let rotation = Quat::from_axis_angle(Vec3::Z, angle);
                let t = Transform {
                    translation: pivot - rotation.rotate(pivot),
                    rotation,
                    scale: Vec3::ONE,
                };
                rows.push(euc_renderer::math::instance_matrix(&t, Vec3::ZERO).to_affine_rows());
            }
        }
        atlas.add_clip(clip + 1, CLIP_S, frames, &rows).unwrap();
    }
    atlas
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

/// Milliseconds of `char.crowd` a frame over `frames` frames of the crowd in a `width` ×
/// `height` view, and the crowd's last stats.
fn crowd_draw(
    device: &Device,
    width: u32,
    height: u32,
    frames: usize,
) -> (Vec<f64>, euc_char_render::CrowdStats) {
    let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let timings = feature.crowd_timings();
    r.add_feature(Box::new(feature)).unwrap();
    let atlas = crowds.add_atlas(device, atlas()).unwrap();
    let mesh = crowds
        .add_mesh(device, r.scene_mut(), &tube(), atlas)
        .unwrap();
    let material = r.scene_mut().add_material(MaterialParams::default());
    // 200 bodies in a wedge from 25 to 80 m ahead, every one in view.
    let mut members = Vec::new();
    for k in 0..CROWD {
        let row = k / 20;
        let col = (k % 20) as f64;
        let z = -25.0 - row as f64 * 55.0 / 9.0;
        let x = (col - 9.5) * (-z * 0.035);
        let id = crowds
            .spawn(
                r.scene_mut(),
                CrowdDesc::new(mesh, material, at(x, -1.0, z)),
            )
            .unwrap();
        members.push(id);
    }
    let view = View::perspective(ViewId(0), at(0.0, 0.5, 0.0), 1.0, width, height)
        .looking_at(at(0.0, -0.5, -50.0));
    let mut samples = Vec::new();
    for f in 0..WARMUP_FRAMES + frames {
        for (k, id) in members.iter().enumerate() {
            let clip = CrowdClip((k % 3) as u16);
            let phase = (f as f32 / 60.0 / CLIP_S + k as f32 * 0.137).fract();
            crowds.set_frame(*id, Some(clip), phase).unwrap();
        }
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: f as f32 / 60.0,
        })
        .expect("frame");
        if f >= WARMUP_FRAMES
            && let Some((_, ms)) = timings
                .read(device)
                .into_iter()
                .find(|(p, _)| *p == CROWD_PASS)
        {
            samples.push(ms);
        }
    }
    (samples, crowds.stats())
}

#[test]
#[ignore = "a benchmark: the perf gate runs it with --ignored bench_"]
fn bench_crowd_p5() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        println!("euc_char_render::bench_crowd_p5: not measured: no GPU adapter");
        return;
    };
    if let Some(why) = unmeasurable(&device) {
        println!("euc_char_render::bench_crowd_p5: not measured: {why}");
        return;
    }
    let (samples, stats) = crowd_draw(
        &device,
        2560,
        1440,
        euc_verify_harness::bench::sample_count(),
    );
    assert_eq!(stats.drawn as usize, CROWD);
    euc_verify_harness::bench::record("euc_char_render::bench_crowd_p5", "ms", &samples);
}

#[test]
fn the_crowd_draws_headless() {
    // Any adapter, software ones included, draws the crowd; only the budget row needs real
    // hardware.
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (samples, stats) = crowd_draw(&device, 320, 180, 2);
    assert_eq!(stats.members as usize, CROWD);
    assert_eq!(stats.drawn as usize, CROWD, "every body is in view");
    assert_eq!(stats.batches, 1);
    assert_eq!(stats.unbaked, 0);
    if device.caps().timestamp_period_ns > 0.0 && device.caps().timestamps {
        assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));
    }
    println!(
        "lavapipe char.crowd over {CROWD} bodies of {} triangles: {samples:?} ms",
        2 * SIDES * (RINGS - 1)
    );
}
