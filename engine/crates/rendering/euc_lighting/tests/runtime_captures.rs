//! LGT-24's run-time reflection captures on the GPU: a capture rendered at run time as six
//! capture views of the scene and prefiltered on the GPU, held to LGT-17's golden (its
//! off-screen scene and path-traced reference, its bound); the slot read back against the CPU
//! `Prefilter` of its own mip 0 and against the radiance a bake would see; faces under the
//! budget; and nothing changed with run-time captures off. Every test returns early when there
//! is no adapter.
//!
//! The off-screen scene has no light but its emitters, a black sky and a mirror floor, so a
//! capture rendered by the rasteriser sees what the CPU tracer's bake sees: the panels'
//! emission and black.

use std::sync::Arc;

use euc_asset_format::bc6h_decode_block;
use euc_asset_pipeline::{
    bc6h_crossed_channels, bc6h_encode_block, bc6h_encode_block_mode11, bc6h_encode_block_nudges,
    bc6h_encode_block_runtime,
};
use euc_lighting::captures::block_texels;
use euc_lighting::captures::{capture_specular, cube_texel_dir, prefilter_ggx, CAPTURE_FACES};
use euc_lighting::settings::{
    CAPTURE_BC6H, CAPTURE_BC6H_TWO_REGION, CAPTURE_FACES_PER_FRAME, REFLECTION_METHOD,
    RUNTIME_CAPTURES,
};
use euc_lighting::units::luminance;
use euc_lighting::CaptureEncoding;
use euc_lighting::{
    gpu_bc6h_encode, gpu_bc6h_encode_nudging, CaptureBox, CaptureDesc, CaptureId, CaptureRefresh,
    LightingSettings, ReflectionCapture,
};
use euc_math::Vec3;
use euc_reflect::settings::SettingValue;
use euc_rhi::{f16_to_f32, f32_to_f16};
use euc_rhi::{Device, DeviceDesc};
use euc_verify::image::{flip, DEFAULT_PPD};

mod common;

use common::*;

/// The radiance seen from `from` along unit `d` in `setup`: the emission of the first block
/// hit, else 0.
fn scene_radiance(setup: &Setup, from: Vec3, d: Vec3) -> [f32; 3] {
    let mut best = (f32::MAX, [0.0; 3]);
    for b in &setup.blocks {
        if let Some(t) = b.hit(from, d)
            && t < best.0
        {
            best = (t, b.surface.emissive);
        }
    }
    best.1
}

/// LGT-04 test 3's scene, as LGT-17's golden: a mirror floor, a glowing panel A in view and B
/// above the camera, out of view.
fn offscreen_scene() -> Setup {
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(40.0, 1.0, 40.0),
                surface: Surface::new(0.9, 0.05, 1.0),
            },
            Block {
                centre: Vec3::new(0.0, 1.0, -4.0),
                size: Vec3::new(1.0, 1.0, 0.1),
                surface: Surface::glow([4.0; 3]),
            },
            Block {
                centre: Vec3::new(0.0, 5.0, -1.0),
                size: Vec3::new(4.0, 0.1, 4.0),
                surface: Surface::glow([4.0; 3]),
            },
        ],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.0, 2.0, 3.0),
        target: Vec3::new(0.0, 0.0, -1.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    }
}

const POSITION: Vec3 = Vec3::new(0.0, 1.0, -1.0);

/// LGT-17's capture of the off-screen scene: seen from 1 m above the floor, its box from under
/// the floor to B's lower face.
fn offscreen_desc(setup: &Setup, face: u32) -> CaptureDesc {
    let top = setup.blocks[2].min().y;
    CaptureDesc::new(
        at(POSITION),
        CaptureBox::axis_aligned(
            at(Vec3::new(0.0, 0.5 * (top - 1.0), -1.0)),
            Vec3::new(10.0, 0.5 * (top + 1.0), 10.0),
        ),
    )
    .with_face_size(face)
    .with_blend(0.5)
}

/// The capture LGT-17's bake gives for `desc`: rays cast at the scene's blocks.
fn baked(setup: &Setup, desc: CaptureDesc) -> ReflectionCapture {
    let s = desc.face_size;
    let faces = std::array::from_fn(|f| {
        (0..s * s)
            .map(|t| {
                let d = cube_texel_dir(f, t % s, t / s, s).normalize_or_zero();
                scene_radiance(setup, POSITION, d)
            })
            .collect()
    });
    ReflectionCapture::from_faces(desc, faces).expect("capture")
}

fn faces(n: i64) -> (&'static str, SettingValue) {
    (CAPTURE_FACES_PER_FRAME, SettingValue::Int(n))
}

/// LGT-32: run-time captures encoded to BC6H (on, the default) or kept as halves.
fn bc6h(on: bool) -> (&'static str, SettingValue) {
    (CAPTURE_BC6H, SettingValue::Bool(on))
}

/// Floor pixels of a `size` view whose mirror ray hits one of `targets` before `avoid`.
fn mirror_hits(
    setup: &Setup,
    depth: &[f32],
    size: u32,
    targets: &[Block],
    avoid: &[Block],
) -> Vec<(u32, u32)> {
    let view = setup.view(size);
    let mut out = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let d = depth[(y * size + x) as usize];
            if d <= 0.0 {
                continue;
            }
            let p = world_at(&view, x, y, d);
            if p.y.abs() > 0.02 {
                continue;
            }
            let v = (p - setup.eye).normalize_or_zero();
            let r = Vec3::new(v.x, -v.y, v.z);
            let first = |blocks: &[Block]| {
                blocks
                    .iter()
                    .filter_map(|b| b.hit(p, r))
                    .fold(f32::MAX, f32::min)
            };
            let (hit, blocked) = (first(targets), first(avoid));
            if hit < f32::MAX && hit < blocked {
                out.push((x, y));
            }
        }
    }
    out
}

/// LGT-17's golden with the capture rendered at run time: FLIP against the path-traced
/// reference over the image and over the floor that reflects B (off screen, so only the
/// capture shows it), within LGT-17's bound, and beside the baked capture's. The capture is
/// kept as halves (LGT-24) and encoded to BC6H on the GPU (LGT-32).
#[test]
fn runtime_capture_meets_lgt17s_golden() {
    let setup = offscreen_scene();
    let exposure = 1.0 / 4.0;
    let Some(first) = reference(&setup, 1) else {
        return;
    };
    let reference_image = to_image(&first, GOLDEN, exposure);
    let desc = offscreen_desc(&setup, 128);
    let ssr = with(
        base_settings(),
        &[(REFLECTION_METHOD, text("ssr")), faces(6)],
    );
    let shoot = |runtime: bool, bake: Option<Arc<ReflectionCapture>>, encode: bool| {
        let mut rig = Rig::new(&setup, with(ssr, &[bc6h(encode)]), RENDER, None).unwrap();
        if runtime {
            rig.lighting
                .set_runtime_capture(CaptureId(1), Some((desc, CaptureRefresh::OnChange)))
                .unwrap();
        }
        if bake.is_some() {
            rig.lighting
                .set_reflection_capture(CaptureId(1), bake)
                .unwrap();
        }
        let shot = rig.shoot(FRAMES, AVERAGED);
        assert!(rig.r.device().take_validation_errors().is_empty());
        let read = rig.lighting.view_captures(rig.view.id);
        (shot, read)
    };
    let (runtime, read) = shoot(true, None, false);
    assert_eq!(read, [CaptureId(1)]);
    let (encoded, read) = shoot(true, None, true);
    assert_eq!(read, [CaptureId(1)]);
    let bake = Arc::new(baked(&setup, desc));
    let (with_bake, _) = shoot(false, Some(bake.clone()), false);
    let (without, read) = shoot(false, None, false);
    assert!(read.is_empty());

    // Where SSR misses, the floor shows the run-time capture as it shows the baked one.
    let (a, b) = (setup.blocks[1], setup.blocks[2]);
    let r_off = mirror_hits(&setup, &runtime.depth, RENDER, &[b], &[a]);
    assert!(r_off.len() >= 200, "R_off has {}", r_off.len());
    let lum = |shot: &Shot| {
        r_off
            .iter()
            .map(|&(x, y)| luminance(shot.hdr[shot.at(x, y)]))
            .sum::<f32>()
    };
    let (got, want, dark) = (lum(&runtime), lum(&with_bake), lum(&without));
    let ratio = got / want.max(1e-6);
    let bc6h_ratio = lum(&encoded) / got.max(1e-6);
    eprintln!(
        "R_off: {} pixels, run-time {got:.1}, baked {want:.1}, none {dark:.3}, ratio {ratio:.4}; \
         BC6H {bc6h_ratio:.4} of the halves",
        r_off.len()
    );
    assert!((0.95..=1.05).contains(&ratio), "{ratio}");
    assert!((0.97..=1.03).contains(&bc6h_ratio), "{bc6h_ratio}");
    assert!(got > 50.0 * dark.max(1e-6));
    // The twin over the same pixels: the baked capture's blend as the resolve computes it.
    let view = setup.view(RENDER);
    let twin = r_off
        .iter()
        .map(|&(x, y)| {
            let p = world_at(&view, x, y, runtime.depth[runtime.at(x, y)]);
            let v = (p - setup.eye).normalize_or_zero();
            luminance(capture_specular(
                &[bake.as_ref()],
                at(p),
                Vec3::new(v.x, -v.y, v.z),
                0.0,
                [0.0; 3],
                true,
            ))
        })
        .sum::<f32>();
    assert!(
        got > 0.8 * twin && got < 0.95 * twin,
        "{got} against the twin's {twin}"
    );

    // The golden: FLIP against the reference, over the image and over R_off at golden size.
    let golden_depth: Vec<f32> = (0..GOLDEN * GOLDEN)
        .map(|i| {
            let (x, y) = (i % GOLDEN, i / GOLDEN);
            runtime.depth[(2 * y * RENDER + 2 * x) as usize]
        })
        .collect();
    let region = mirror_hits(&setup, &golden_depth, GOLDEN, &[b], &[a]);
    let flip_with = |shot: &Shot| {
        let test = to_image(&shot.half(), GOLDEN, exposure);
        let result = flip(&reference_image, &test, DEFAULT_PPD, &[]).expect("flip");
        let roi = region
            .iter()
            .map(|&(x, y)| result.error[(y * GOLDEN + x) as usize])
            .sum::<f32>()
            / region.len().max(1) as f32;
        (result.mean, roi)
    };
    let (full, roi) = flip_with(&runtime);
    let (bc6h_full, bc6h_roi) = flip_with(&encoded);
    let (baked_full, baked_roi) = flip_with(&with_bake);
    let (plain_full, plain_roi) = flip_with(&without);
    eprintln!(
        "golden: full {full:.4} (BC6H {bc6h_full:.4}, baked {baked_full:.4}, none \
         {plain_full:.4}), ROI {roi:.4} (BC6H {bc6h_roi:.4}, baked {baked_roi:.4}, none \
         {plain_roi:.4}) over {} pixels",
        region.len()
    );
    // LGT-32: the capture encoded on the GPU, within the BC6H bound and beside the halves.
    assert!(bc6h_full <= 0.09, "{bc6h_full}");
    assert!(
        (bc6h_full - full).abs() <= 0.005,
        "{bc6h_full} halves {full}"
    );
    assert!(
        (bc6h_roi - roi).abs() <= 0.02,
        "ROI {bc6h_roi} halves {roi}"
    );
    // LGT-17's bound, measured there on lavapipe: 0.0715 × 1.3.
    let bound = 0.093;
    assert!(full <= bound, "{full}");
    assert!(
        roi <= 0.5 * plain_roi,
        "ROI {roi} without a capture {plain_roi}"
    );
    assert!(
        (full - baked_full).abs() <= 0.005,
        "{full} baked {baked_full}"
    );
    assert!(
        (roi - baked_roi).abs() <= 0.02,
        "ROI {roi} baked {baked_roi}"
    );
}

/// Relative L1 difference of `a` from `b`.
fn l1(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let (mut d, mut t) = (0.0f32, 0.0f32);
    for (p, q) in a.iter().zip(b) {
        for c in 0..3 {
            d += (p[c] - q[c]).abs();
            t += q[c].abs();
        }
    }
    d / t.max(1e-6)
}

/// The slot read back: its mip 0 is the radiance a bake sees from the capture's position
/// (the faces in the GPU's cube convention), and every other mip is the CPU `Prefilter` of
/// that mip 0 within the importance sampler's error.
#[test]
fn gpu_prefilter_matches_the_cpu_prefilter() {
    let setup = offscreen_scene();
    let settings = with(base_settings(), &[faces(6), bc6h(false)]);
    let Some(mut rig) = Rig::new(&setup, settings, 64, None) else {
        return;
    };
    let desc = offscreen_desc(&setup, 64);
    rig.lighting
        .set_runtime_capture(CaptureId(3), Some((desc, CaptureRefresh::OnChange)))
        .unwrap();
    assert!(rig
        .lighting
        .read_reflection_capture(rig.r.device(), CaptureId(3))
        .is_err());
    rig.render();
    rig.render();
    assert!(rig.r.device().take_validation_errors().is_empty());
    let got = rig
        .lighting
        .read_reflection_capture(rig.r.device(), CaptureId(3))
        .expect("rendered");
    assert_eq!(got.desc, desc);
    assert_eq!(got.mips(), desc.mips());

    // Mip 0 against the bake's rays: texels agree but where a panel's edge crosses them.
    let bake = baked(&setup, desc);
    let (gpu0, cpu0) = (got.level(0), bake.level(0));
    let agree = gpu0
        .iter()
        .zip(&cpu0)
        .filter(|(g, c)| (luminance(**g) - luminance(**c)).abs() <= 0.05 * luminance(**c).max(1.0))
        .count();
    let lit = cpu0.iter().filter(|c| luminance(**c) > 0.0).count();
    eprintln!(
        "mip 0: {agree} of {} texels agree with the bake ({lit} lit), L1 {:.4}",
        gpu0.len(),
        l1(&gpu0, &cpu0)
    );
    assert!(lit > 500, "{lit}");
    assert!(agree * 100 >= gpu0.len() * 98, "{agree}");

    // Every other mip against the CPU prefilter of the GPU's own mip 0.
    let s = desc.face_size as usize;
    let base: [Vec<[f32; 3]>; 6] =
        std::array::from_fn(|f| gpu0[f * s * s..(f + 1) * s * s].to_vec());
    let cpu = prefilter_ggx(desc.face_size, &base);
    for mip in 1..got.mips() {
        let e = l1(&got.level(mip), &cpu[mip as usize]);
        let energy = |l: &[[f32; 3]]| l.iter().map(|t| luminance(*t)).sum::<f32>() / l.len() as f32;
        let (eg, ec) = (energy(&got.level(mip)), energy(&cpu[mip as usize]));
        eprintln!("mip {mip}: L1 {e:.4}, mean {eg:.4} against {ec:.4}");
        // Measured on lavapipe (64² faces, 256 samples): L1 at most 0.0373 and the mean
        // within 3.5%, both at the roughest mip; bounds 1.3 times those.
        assert!(e <= 0.049, "mip {mip}: {e}");
        assert!(
            (eg / ec - 1.0).abs() <= 0.045,
            "mip {mip}: {eg} against {ec}"
        );
    }
}

/// One face a frame: nothing is read until the sixth face is in, and from the frame after it
/// is; a refresh keeps it readable while it renders again; a budget of 0 pauses it.
#[test]
fn faces_follow_the_budget() {
    let setup = offscreen_scene();
    let Some(mut rig) = Rig::new(&setup, with(base_settings(), &[faces(1)]), 32, None) else {
        return;
    };
    let desc = offscreen_desc(&setup, 16);
    rig.lighting
        .set_runtime_capture(CaptureId(5), Some((desc, CaptureRefresh::OnChange)))
        .unwrap();
    let view = rig.view.id;
    // Frames 0 to 5 render one face each; the sixth goes into the slot in frame 5.
    for frame in 0..CAPTURE_FACES {
        rig.render();
        assert!(rig.lighting.view_captures(view).is_empty(), "frame {frame}");
    }
    rig.render();
    assert_eq!(rig.lighting.view_captures(view), [CaptureId(5)]);
    let first = rig
        .lighting
        .read_reflection_capture(rig.r.device(), CaptureId(5))
        .unwrap();
    rig.lighting.refresh_reflection_capture(CaptureId(5));
    for frame in 0..CAPTURE_FACES + 1 {
        rig.render();
        assert_eq!(
            rig.lighting.view_captures(view),
            [CaptureId(5)],
            "frame {frame}"
        );
    }
    // The same scene renders the same capture.
    let again = rig
        .lighting
        .read_reflection_capture(rig.r.device(), CaptureId(5))
        .unwrap();
    assert!(l1(&again.level(0), &first.level(0)) < 1e-6);
    // Replaced, with no budget: nothing renders and nothing is read.
    let mut paused = with(base_settings(), &[faces(0)]);
    rig.lighting.set_settings(paused);
    rig.lighting
        .set_runtime_capture(
            CaptureId(5),
            Some((desc.with_blend(0.25), CaptureRefresh::Always)),
        )
        .unwrap();
    for _ in 0..3 {
        rig.render();
        assert!(rig.lighting.view_captures(view).is_empty());
    }
    paused.capture_faces_per_frame = 6;
    rig.lighting.set_settings(paused);
    rig.render();
    rig.render();
    assert_eq!(rig.lighting.view_captures(view), [CaptureId(5)]);
    assert!(rig.r.device().take_validation_errors().is_empty());
}

/// With `r.gi.runtime_captures` off a run-time capture is neither rendered nor read: the image
/// is the one without it, bit for bit.
#[test]
fn runtime_captures_off_change_nothing() {
    const SIZE: u32 = 64;
    let setup = offscreen_scene();
    let off = with(
        base_settings(),
        &[(RUNTIME_CAPTURES, SettingValue::Bool(false)), faces(6)],
    );
    let Some(plain) = run(&setup, off, SIZE, 3, 1, None) else {
        return;
    };
    let mut rig = Rig::new(&setup, off, SIZE, None).unwrap();
    rig.lighting
        .set_runtime_capture(
            CaptureId(1),
            Some((offscreen_desc(&setup, 32), CaptureRefresh::Always)),
        )
        .unwrap();
    let shot = rig.shoot(3, 1);
    assert!(rig.lighting.view_captures(rig.view.id).is_empty());
    assert!(rig
        .lighting
        .read_reflection_capture(rig.r.device(), CaptureId(1))
        .is_err());
    let same = plain
        .hdr
        .iter()
        .zip(&shot.hdr)
        .all(|(p, q)| (0..3).all(|k| p[k].to_bits() == q[k].to_bits()));
    assert!(same);
    // On, it is rendered and read.
    let on: LightingSettings = with(off, &[(RUNTIME_CAPTURES, SettingValue::Bool(true))]);
    rig.lighting.set_settings(on);
    rig.shoot(2, 1);
    assert_eq!(rig.lighting.view_captures(rig.view.id), [CaptureId(1)]);
}

/// A sunlit grey floor: an `OnChange` capture is rendered again when the sun turns past
/// `r.gi.capture_relight_deg`, and not when it turns less; the floor it sees follows the
/// sun's height.
#[test]
fn runtime_capture_follows_the_sun() {
    let sun_at = |deg: f32| {
        let r = deg.to_radians();
        euc_lighting::LightDesc::directional(Vec3::new(r.cos(), -r.sin(), 0.0), 10_000.0)
    };
    let setup = Setup {
        blocks: vec![Block {
            centre: Vec3::new(0.0, -0.5, 0.0),
            size: Vec3::new(40.0, 1.0, 40.0),
            surface: Surface::new(0.5, 1.0, 0.0),
        }],
        sun: Some(sun_at(60.0)),
        ..offscreen_scene()
    };
    let Some(mut rig) = Rig::new(&setup, with(base_settings(), &[faces(6)]), 32, None) else {
        return;
    };
    let desc = offscreen_desc(&offscreen_scene(), 16);
    rig.lighting
        .set_runtime_capture(CaptureId(2), Some((desc, CaptureRefresh::OnChange)))
        .unwrap();
    // The floor: the bottom face's mean.
    let floor = |rig: &Rig| {
        let c = rig
            .lighting
            .read_reflection_capture(rig.r.device(), CaptureId(2))
            .unwrap();
        let level = c.level(0);
        let s = (desc.face_size * desc.face_size) as usize;
        level[3 * s..4 * s]
            .iter()
            .map(|t| luminance(*t))
            .sum::<f32>()
            / s as f32
    };
    // The capture renders in the first frame (the sun is known from it on) and again in the
    // second, once the light it was rendered under is known.
    for _ in 0..3 {
        rig.render();
    }
    let high = floor(&rig);
    // 1° is under the 2° step: nothing renders again.
    rig.lighting.set_light(1, sun_at(59.0));
    for _ in 0..3 {
        rig.render();
    }
    assert_eq!(floor(&rig), high);
    // Down to 20°: rendered again, and the floor is darker by about sin 20° / sin 60°.
    rig.lighting.set_light(1, sun_at(20.0));
    for _ in 0..3 {
        rig.render();
    }
    let low = floor(&rig);
    let ratio = low / high;
    let want = 20f32.to_radians().sin() / 60f32.to_radians().sin();
    eprintln!("floor {high:.2} under a sun at 60°, {low:.2} at 20°: {ratio:.3}, want {want:.3}");
    assert!((ratio / want - 1.0).abs() < 0.1, "{ratio} {want}");
    assert!(rig.r.device().take_validation_errors().is_empty());
}

/// LGT-32: texels of several kinds, `size` square, as halves: random HDR colours over six
/// decades, saturated colours, grey ramps, flat blocks, blocks with black, and a smooth
/// painted environment. Each block is one kind.
fn bc6h_test_texels(size: u32) -> Vec<[f32; 3]> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    let across = size / 4;
    let mut out = vec![[0.0f32; 3]; (size * size) as usize];
    for by in 0..across {
        for bx in 0..across {
            let kind = (by * across + bx) % 6;
            let base: [f32; 3] = std::array::from_fn(|_| 10f32.powf(next() * 6.0 - 3.0));
            let hue = (next() * 3.0) as usize % 3;
            for t in 0..16 {
                let (x, y) = (bx * 4 + t % 4, by * 4 + t / 4);
                let c = match kind {
                    0 => std::array::from_fn(|_| 10f32.powf(next() * 6.0 - 3.0)),
                    1 => std::array::from_fn(|c| {
                        let v = base[0] * (0.5 + next());
                        if c == hue {
                            v
                        } else {
                            v * 0.02 * next()
                        }
                    }),
                    2 => [base[1] * (1.0 + t as f32 * 0.2); 3],
                    3 => base,
                    4 => {
                        if next() < 0.4 {
                            [0.0; 3]
                        } else {
                            std::array::from_fn(|c| base[c] * (0.8 + 0.4 * next()))
                        }
                    }
                    _ => {
                        let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
                        [
                            4.0 * (u * 6.0).sin().abs() + 0.05,
                            2.0 * (v * 5.0 + u).cos().abs() + 0.02,
                            8.0 * u * v + 0.01,
                        ]
                    }
                };
                out[(y * size + x) as usize] = c.map(|v| f16_to_f32(f32_to_f16(v.min(65504.0))));
            }
        }
    }
    out
}

/// The squared error of `block` against the halves of `texels`, in half steps.
fn bc6h_block_error(block: &[u8; 16], texels: &[[f32; 3]; 16]) -> u64 {
    let decoded = bc6h_decode_block(block).expect("a BC6H block");
    let mut e = 0u64;
    for (d, t) in decoded.iter().zip(texels) {
        for c in 0..3 {
            let diff = i64::from(d[c]) - i64::from(f32_to_f16(t[c]));
            e += (diff * diff) as u64;
        }
    }
    e
}

/// Whether `device` is a software rasteriser the encoder is held bit for bit on (APIPE-40):
/// llvmpipe or lavapipe, by adapter name, as ci runs.
fn software_adapter(device: &euc_rhi::Device) -> bool {
    let name = device.info().name.to_lowercase();
    name.contains("llvmpipe") || name.contains("lavapipe")
}

/// Which encoder a GPU run is held to (APIPE-40 review C6): mode 11 only (LGT-32), the two-region
/// modes nudging the best block alone (run-time captures' 1/1, LGT-34's choice and cost) or every
/// mode within 5/4 of the best (the cook's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    Mode11,
    Runtime,
    Cook,
}

impl Policy {
    const ALL: [Policy; 3] = [Policy::Mode11, Policy::Runtime, Policy::Cook];

    fn two_region(self) -> bool {
        self != Policy::Mode11
    }

    /// The GPU pipeline variant's nudge ratio.
    fn nudge_within(self) -> (u32, u32) {
        match self {
            Policy::Cook => (5, 4),
            _ => (1, 1),
        }
    }

    /// The CPU oracle the GPU blocks are held to.
    fn cpu(self, block: &[[f32; 3]; 16]) -> [u8; 16] {
        match self {
            Policy::Mode11 => bc6h_encode_block_mode11(block),
            Policy::Runtime => bc6h_encode_block_runtime(block),
            Policy::Cook => bc6h_encode_block(block),
        }
    }

    /// The policy with the two-region modes on or off as run-time captures ship it.
    fn shipping(two_region: bool) -> Policy {
        if two_region {
            Policy::Runtime
        } else {
            Policy::Mode11
        }
    }
}

/// `texels` (`width` × `height`) encoded on the GPU by `policy`'s pipeline variant.
fn gpu_encode(
    device: &euc_rhi::Device,
    shaders: &euc_rhi::ShaderLibrary,
    width: u32,
    height: u32,
    texels: &[[f32; 3]],
    policy: Policy,
) -> Vec<[u8; 16]> {
    gpu_bc6h_encode_nudging(
        device,
        shaders,
        width,
        height,
        texels,
        policy.two_region(),
        policy.nudge_within(),
    )
    .expect("encode")
}

/// The GPU encoder's blocks for `texels` (`width` wide) against the texture cook's on the same
/// halves, by `policy`: `bc6h_encode_block_runtime` (1/1) or `bc6h_encode_block` (5/4) with the
/// two-region modes (LGT-34, APIPE-40), else `bc6h_encode_block_mode11` (LGT-32). LGT-32's test: every block's error within 5% of the CPU block's plus a half step a
/// channel, the total within 1%, and at least 90% of blocks bit for bit (other GPUs may round a
/// division or a `sqrt` differently, or fuse a multiply-add). With `exact_on` (the two-region
/// encoder on llvmpipe or lavapipe, APIPE-40) every block is bit for bit. Returns the blocks bit
/// for bit and the blocks the GPU wrote in a two-region mode.
fn hold_to_the_cpu(
    gpu: &[[u8; 16]],
    texels: &[[f32; 3]],
    width: u32,
    policy: Policy,
    exact_on: bool,
    what: &str,
) -> (usize, usize) {
    let across = width / 4;
    let blocks = gpu.len();
    assert_eq!(blocks as u32 * 16, texels.len() as u32);
    let (mut exact, mut split, mut worst, mut cpu_total, mut gpu_total) =
        (0usize, 0usize, 0.0f64, 0u64, 0u64);
    for (b, g) in gpu.iter().enumerate() {
        let (bx, by) = (b as u32 % across, b as u32 / across);
        let block: [[f32; 3]; 16] = std::array::from_fn(|t| {
            texels[((by * 4 + t as u32 / 4) * width + bx * 4 + t as u32 % 4) as usize]
        });
        let cpu = policy.cpu(&block);
        let (ec, eg) = (bc6h_block_error(&cpu, &block), bc6h_block_error(g, &block));
        cpu_total += ec;
        gpu_total += eg;
        // Mode 11's code is 00011; every two-region mode's is another.
        split += usize::from(g[0] & 0x1f != 0b00011);
        if *g == cpu {
            exact += 1;
        } else {
            worst = worst.max(eg as f64 / ec.max(1) as f64);
        }
        assert!(
            eg as f64 <= 1.05 * ec as f64 + 48.0,
            "{what} block {b}: GPU error {eg}, CPU {ec}"
        );
    }
    eprintln!(
        "{what} ({policy:?}): {exact} of {blocks} blocks bit for bit, {split} \
         two-region; worst other block's error {worst:.3}x the CPU's; total error {gpu_total} \
         against {cpu_total}"
    );
    assert!(gpu_total as f64 <= 1.01 * cpu_total as f64 + 48.0);
    if exact_on {
        assert_eq!(
            exact, blocks,
            "{what}: {exact} of {blocks} blocks bit for bit"
        );
    } else {
        assert!(exact * 10 >= blocks * 9, "{what}: {exact} of {blocks}");
    }
    (exact, split)
}

/// Texels given block by block (16 a block, `width / 4` blocks a row of blocks) laid out as an
/// image `width` wide, row-major, as `hold_to_the_cpu` reads them.
fn blocks_as_rows(texels: &[[f32; 3]], width: u32) -> Vec<[f32; 3]> {
    let across = (width / 4) as usize;
    let mut out = vec![[0.0; 3]; texels.len()];
    for (k, t) in texels.iter().enumerate() {
        let (b, i) = (k / 16, k % 16);
        let (x, y) = ((b % across) * 4 + i % 4, (b / across) * 4 + i / 4);
        out[y * width as usize + x] = *t;
    }
    out
}

/// LGT-32, LGT-34, APIPE-40: the GPU encoder against the texture cook's, three ways: mode 11
/// only against `bc6h_encode_block_mode11`, and with the two-region modes at both nudge ratios
/// (review C6): 1/1, the shipping pipeline, against `bc6h_encode_block_runtime`, and 5/4, a
/// variant built only here, against `bc6h_encode_block`. On LGT-32's test blocks, and on
/// `bc6h_round_trip_error_bound`'s crossed channels (64 x 48, 192 blocks), where at 5/4 more
/// than one mode is nudged and a mode other than the best before nudging wins, the only case
/// APIPE-40's choice changes. On llvmpipe or lavapipe the two-region encoder is held to every
/// block bit for bit at both ratios.
#[test]
fn gpu_bc6h_matches_the_cpu_encoder() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let software = software_adapter(&device);
    eprintln!(
        "adapter: {} (bit for bit asserted: {software})",
        device.info().name
    );
    let crossed: Vec<[f32; 3]> = bc6h_crossed_channels(64, 48)
        .into_iter()
        .map(|t| t.map(|v| f16_to_f32(f32_to_f16(v))))
        .collect();
    let inputs = [
        ("test blocks", 192, 192, bc6h_test_texels(192)),
        ("crossed channels", 64, 48, crossed),
    ];
    for (what, width, height, texels) in &inputs {
        for policy in Policy::ALL {
            let gpu = gpu_encode(&device, r.shaders(), *width, *height, texels, policy);
            assert!(device.take_validation_errors().is_empty());
            assert_eq!(gpu.len(), ((width / 4) * (height / 4)) as usize);
            let (_, split) = hold_to_the_cpu(
                &gpu,
                texels,
                *width,
                policy,
                policy.two_region() && software,
                what,
            );
            if !policy.two_region() {
                assert_eq!(split, 0);
            }
        }
    }
    // The crossed channels exercise APIPE-40's choice at 5/4: blocks where the cook nudged more
    // than one mode and one other than the best before nudging won.
    let (_, _, _, crossed) = &inputs[1];
    let across = 64 / 4;
    let (mut two_region, mut many, mut later) = (0, 0, 0);
    for b in 0..(64 / 4) * (48 / 4) {
        let (bx, by) = (b % across, b / across);
        let block: [[f32; 3]; 16] =
            std::array::from_fn(|t| crossed[(by * 4 + t / 4) * 64 + bx * 4 + t % 4]);
        if let (_, Some(n)) = bc6h_encode_block_nudges(&block) {
            two_region += 1;
            many += usize::from(n.nudged > 1);
            later += usize::from(n.nudged > 1 && n.winner_rank > 0);
        }
    }
    eprintln!(
        "crossed channels (CPU): {two_region} of 192 blocks two-region, {many} with more than \
         one mode nudged, {later} of them won by a mode other than the first"
    );
    assert!(
        later > 0,
        "no crossed block exercises the nudged modes' order"
    );
}

/// LGT-34: texels built to go two-region: two hues a block (a warm and a cold shade beside each
/// other, along each of the partitions' shapes), hard coloured edges and saturated small mips
/// of LGT-25's kind. Each block is one kind.
fn two_region_texels(size: u32) -> Vec<[f32; 3]> {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    let across = size / 4;
    let mut out = vec![[0.0f32; 3]; (size * size) as usize];
    for by in 0..across {
        for bx in 0..across {
            let b = by * across + bx;
            let partition = euc_asset_format::bc::BC6H_PARTITIONS[(b % 32) as usize];
            let scale = 10f32.powf(next() * 4.0 - 2.0);
            let warm = [
                scale * (1.0 + next()),
                scale * 0.3 * next(),
                scale * 0.05 * next(),
            ];
            let cold = [
                scale * 0.05 * next(),
                scale * 0.4 * next(),
                scale * (1.0 + next()),
            ];
            for t in 0..16u32 {
                let (x, y) = (bx * 4 + t % 4, by * 4 + t / 4);
                let side = match (b / 32) % 3 {
                    // Along a partition's own shape.
                    0 => partition >> t & 1 == 1,
                    // A hard vertical edge.
                    1 => t % 4 >= 2,
                    // Along a diagonal, as a small mip of a strongly coloured face.
                    _ => t % 4 + t / 4 >= 3,
                };
                let shade = 0.8 + 0.4 * next();
                let c = if side { cold } else { warm };
                out[(y * size + x) as usize] =
                    c.map(|v| f16_to_f32(f32_to_f16((v * shade).min(65504.0))));
            }
        }
    }
    out
}

/// LGT-34: blocks of two hues go two-region on the GPU as in the cook, with a fraction of mode
/// 11's error, at both nudge ratios (APIPE-40 review C6): the shipping 1/1 pipeline held to
/// `bc6h_encode_block_runtime`, the 5/4 variant to `bc6h_encode_block`, by LGT-32's test (every
/// block bit for bit on llvmpipe or lavapipe).
#[test]
fn gpu_two_region_blocks_are_the_cooks() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let size = 96;
    let texels = two_region_texels(size);
    let error = |gpu: &[[u8; 16]]| -> u64 {
        let across = size / 4;
        gpu.iter()
            .enumerate()
            .map(|(b, g)| {
                let (bx, by) = (b as u32 % across, b as u32 / across);
                let block: [[f32; 3]; 16] = std::array::from_fn(|t| {
                    texels[((by * 4 + t as u32 / 4) * size + bx * 4 + t as u32 % 4) as usize]
                });
                bc6h_block_error(g, &block)
            })
            .sum()
    };
    let software = software_adapter(&device);
    eprintln!(
        "adapter: {} (bit for bit asserted: {software})",
        device.info().name
    );
    let mode11 = gpu_encode(&device, r.shaders(), size, size, &texels, Policy::Mode11);
    let e11 = error(&mode11);
    let mut errors = Vec::new();
    for policy in [Policy::Runtime, Policy::Cook] {
        let two = gpu_encode(&device, r.shaders(), size, size, &texels, policy);
        assert!(device.take_validation_errors().is_empty());
        let (_, split) = hold_to_the_cpu(&two, &texels, size, policy, software, "two-hue blocks");
        let blocks = two.len();
        let e2 = error(&two);
        eprintln!(
            "two-hue blocks ({policy:?}): {split} of {blocks} two-region; error {e2} against \
             mode 11's {e11}"
        );
        // Measured on lavapipe: see the WP's Built paragraph.
        assert!(split * 4 >= blocks * 3, "{split} of {blocks}");
        assert!(e2 * 4 < e11, "{e2} against {e11}");
        errors.push(e2);
    }
    // The cook nudges a superset of the run-time policy's modes: never more error.
    assert!(errors[1] <= errors[0], "{errors:?}");
}

/// LGT-34: the same texels give the same blocks, run after run, on one device.
#[test]
fn gpu_bc6h_encode_is_deterministic() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let size = 64;
    let mut texels = bc6h_test_texels(size);
    texels.extend(two_region_texels(size));
    let first = gpu_bc6h_encode(&device, r.shaders(), size, 2 * size, &texels, true).expect("1");
    for _ in 0..2 {
        let again = gpu_bc6h_encode(&device, r.shaders(), size, 2 * size, &texels, true);
        assert_eq!(again.expect("again"), first);
    }
}

/// LGT-34: LGT-25's painted capture (a smooth environment with a bright warm lobe), every mip
/// encoded on the GPU both ways, against its halves: the two-region encoder brings run-time
/// captures to the baked captures' error (the cook's `bc6h_encode_block`, LGT-33: a mean of
/// 1.07% and a worst of 15.3% of a channel) from mode 11's (1.57% and 34.2%).
#[test]
fn painted_capture_on_the_gpu_keeps_both_hues() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let face = 32;
    let painted = |d: Vec3| -> [f32; 3] {
        let lobe = d.x.max(0.0).powi(8) * 20.0;
        [
            lobe + 1.0 + 0.8 * d.y,
            1.0 + 0.6 * d.z,
            1.0 - 0.7 * d.y + 0.3 * d.x * d.z,
        ]
    };
    let base: [Vec<[f32; 3]>; 6] = std::array::from_fn(|k| {
        (0..face * face)
            .map(|t| {
                let d = cube_texel_dir(k, t % face, t / face, face);
                painted(d * (1.0 / d.dot(d).sqrt().max(1e-30)))
            })
            .collect()
    });
    let levels = prefilter_ggx(face, &base);
    let mut results = [(0.0f64, 0.0f32); 2];
    for two_region in [false, true] {
        let (mut sum, mut worst, mut n) = (0.0f64, 0.0f32, 0usize);
        for (mip, level) in levels.iter().enumerate() {
            let size = face >> mip;
            // The six faces stacked as one image, size wide.
            let halves: Vec<[f32; 3]> = level
                .iter()
                .map(|t| t.map(|v| f16_to_f32(f32_to_f16(v))))
                .collect();
            let gpu = gpu_bc6h_encode(
                &device,
                r.shaders(),
                size,
                size * CAPTURE_FACES,
                &halves,
                two_region,
            )
            .expect("encode");
            hold_to_the_cpu(
                &gpu,
                &halves,
                size,
                Policy::shipping(two_region),
                false,
                &format!("painted mip {mip}"),
            );
            let across = (size / 4) as usize;
            for (b, g) in gpu.iter().enumerate() {
                let decoded = bc6h_decode_block(g).expect("block");
                for (t, d) in decoded.iter().enumerate() {
                    let (x, y) = ((b % across) * 4 + t % 4, (b / across) * 4 + t / 4);
                    let a = halves[y * size as usize + x];
                    for c in 0..3 {
                        let e = (a[c] - f16_to_f32(d[c])).abs() / a[c].max(0.05);
                        sum += f64::from(e);
                        worst = worst.max(e);
                    }
                    n += 3;
                }
            }
        }
        let mean = sum / n as f64;
        eprintln!("painted capture, two-region {two_region}: mean {mean:.5}, worst {worst:.5}");
        results[usize::from(two_region)] = (mean, worst);
    }
    let [(mean11, worst11), (mean2, worst2)] = results;
    assert!(device.take_validation_errors().is_empty());
    // LGT-33's bounds for the cook (the measured values × 1.3), and below mode 11's.
    assert!(mean2 < 0.014 && mean2 < mean11, "{mean2} against {mean11}");
    assert!(
        worst2 < 0.2 && worst2 < worst11,
        "{worst2} against {worst11}"
    );
}

/// A run-time capture of the off-screen scene rendered on `device` with `r.gi.capture_bc6h`
/// set to `encode` and `r.gi.capture_bc6h_two_region` to `two_region`, read back from its slot.
fn rendered_capture(
    device: Device,
    face: u32,
    encode: bool,
    two_region: bool,
) -> ReflectionCapture {
    let setup = offscreen_scene();
    let settings = with(
        base_settings(),
        &[
            faces(6),
            bc6h(encode),
            (CAPTURE_BC6H_TWO_REGION, SettingValue::Bool(two_region)),
        ],
    );
    let mut rig = Rig::on(device, &setup, settings, 64, None);
    let desc = offscreen_desc(&setup, face);
    rig.lighting
        .set_runtime_capture(CaptureId(5), Some((desc, CaptureRefresh::OnChange)))
        .unwrap();
    rig.render();
    rig.render();
    assert!(rig.r.device().take_validation_errors().is_empty());
    assert_eq!(rig.lighting.view_captures(rig.view.id), [CaptureId(5)]);
    rig.lighting
        .read_reflection_capture(rig.r.device(), CaptureId(5))
        .expect("rendered")
}

/// LGT-32, LGT-34: the slot of a BC6H pool holds the texture cook's encoding of the capture the
/// halves path writes: every mip's blocks against `bc6h_encode_block_runtime` (run-time
/// captures' 1/1 nudge, APIPE-40 review C6) of the half slot's texels with
/// `r.gi.capture_bc6h_two_region` on (the default; every block bit for bit on llvmpipe or
/// lavapipe), and against `bc6h_encode_block_mode11` with it off, rendered the same way. And on
/// a device without BC the pool stays halves.
#[test]
fn bc6h_slot_is_the_cpu_encoding_of_the_halves() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let face = 64;
    let halves = rendered_capture(device, face, false, true);
    assert_eq!(halves.encoding(), CaptureEncoding::Half);
    for two_region in [true, false] {
        let device = Device::headless_for_test().expect("a second device");
        let has_bc = device.caps().texture_compression_bc;
        let software = software_adapter(&device);
        if two_region {
            eprintln!(
                "adapter: {} (bit for bit asserted: {software})",
                device.info().name
            );
        }
        let encoded = rendered_capture(device, face, true, two_region);
        if !has_bc {
            assert_eq!(encoded.encoding(), CaptureEncoding::Half);
            return;
        }
        assert_eq!(encoded.encoding(), CaptureEncoding::Bc6h);
        assert_eq!(encoded.mips(), halves.mips());
        for mip in 0..halves.mips() {
            let size = face >> mip;
            let level = halves.level(mip);
            let got: Vec<[u8; 16]> = encoded
                .bc6h(mip)
                .expect("blocks")
                .as_chunks::<16>()
                .0
                .to_vec();
            assert_eq!(got.len() as u32, (size / 4) * (size / 4) * CAPTURE_FACES);
            // The slot's blocks are a face's rows, face after face: one image `size` wide.
            let texels: Vec<[f32; 3]> = (0..got.len())
                .flat_map(|b| block_texels(&level, size, b))
                .collect();
            let rows = blocks_as_rows(&texels, size);
            hold_to_the_cpu(
                &got,
                &rows,
                size,
                Policy::shipping(two_region),
                two_region && software,
                &format!("slot mip {mip}"),
            );
        }
    }

    // Without BC the pool is halves, and the capture is the halves path's.
    let plain = Device::for_test(Device::headless_with(&DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    }))
    .expect("a device without BC");
    assert!(!plain.caps().texture_compression_bc);
    let fallback = rendered_capture(plain, face, true, true);
    assert_eq!(fallback.encoding(), CaptureEncoding::Half);
    assert_eq!(fallback.level(0), halves.level(0));
}

/// `c` encoded block by block by the texture cook's encoder, as the capture bake encodes it.
fn encoded_bake(c: &ReflectionCapture) -> ReflectionCapture {
    let blocks = (0..c.mips())
        .map(|m| {
            let level = c.level(m);
            (0..level.len() / 16)
                .flat_map(|b| bc6h_encode_block(&block_texels(&level, c.desc.face_size >> m, b)))
                .collect()
        })
        .collect();
    ReflectionCapture::from_bc6h(c.desc, blocks).expect("BC6H capture")
}

/// LGT-32: a baked BC6H capture and a run-time capture share one BC6H pool: both are read, the
/// run-time one reads back as blocks, and the baked one as placed; with a baked capture of
/// halves the pool is halves.
#[test]
fn baked_bc6h_and_runtime_captures_share_a_bc6h_pool() {
    let setup = offscreen_scene();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    if !device.caps().texture_compression_bc {
        return;
    }
    let desc = offscreen_desc(&setup, 32);
    let mut far = desc;
    far.position = at(POSITION + Vec3::new(1.0, 0.0, 0.0));
    let half_bake = Arc::new(baked(&setup, far));
    let bake = Arc::new(encoded_bake(&half_bake));
    let shared = |device: Device, bake: Arc<ReflectionCapture>| {
        let settings = with(base_settings(), &[faces(6)]);
        let mut rig = Rig::on(device, &setup, settings, 64, None);
        rig.lighting
            .set_reflection_capture(CaptureId(1), Some(bake.clone()))
            .unwrap();
        rig.lighting
            .set_runtime_capture(CaptureId(2), Some((desc, CaptureRefresh::OnChange)))
            .unwrap();
        rig.render();
        rig.render();
        assert!(rig.r.device().take_validation_errors().is_empty());
        let mut read = rig.lighting.view_captures(rig.view.id);
        read.sort();
        assert_eq!(read, [CaptureId(1), CaptureId(2)]);
        let runtime = rig
            .lighting
            .read_reflection_capture(rig.r.device(), CaptureId(2))
            .expect("rendered");
        let baked = rig
            .lighting
            .read_reflection_capture(rig.r.device(), CaptureId(1))
            .expect("placed");
        assert_eq!(baked, *bake);
        runtime.encoding()
    };
    assert_eq!(shared(device, bake), CaptureEncoding::Bc6h);
    let device = Device::headless_for_test().expect("a second device");
    assert_eq!(shared(device, half_bake), CaptureEncoding::Half);
}
