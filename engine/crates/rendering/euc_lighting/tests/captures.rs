//! LGT-17's reflection captures on the GPU: the resolve's reflections against the CPU twin of
//! the capture blend, SSR's off-screen fallback against the path-traced reference (the
//! golden), translucent surfaces through the forward contract against the opaque resolve,
//! nothing changed without captures, and residency bounded by the slots. LGT-25's BC6H captures
//! (encoded by the texture cook's encoder, as the bake encodes them) are held to the same twin,
//! the same golden, and the same image on a GPU without BC, where they are decoded at upload.
//! LGT-28's roughness correction is held to the twin with it on and off, and to a golden of
//! its own (a rough floor reflecting a strip, against the path-traced reference). LGT-26's
//! per-froxel lists are on in all of these (the default), and are held to their CPU oracle and
//! to a scene of more rooms than LGT-17's most a view, each reading its own capture. Each scene is one
//! list of boxes in the shared rig (`common`); its captures are made on the CPU by casting
//! rays at the same boxes, which is what a bake of these scenes gives (they have no light but
//! their emitters, a black sky and no lit diffuse surface). Every test returns early when
//! there is no adapter.
//!
//! The golden follows POST-03's rule: the bound is the measured FLIP times 1.3, rounded up to
//! three decimals, with the measured value beside it.

use std::sync::Arc;

use euc_asset_pipeline::bc6h_encode_block;
use euc_lighting::captures::{block_texels, capture_specular, cube_texel_dir};
use euc_lighting::cluster::assign_captures;
use euc_lighting::settings::{
    CAPTURES_PER_VIEW, CAPTURE_FROXEL_LISTS, CAPTURE_ROUGHNESS_CORRECTION, CAPTURE_SLOTS,
    REFLECTION_CAPTURES, REFLECTION_METHOD,
};
use euc_lighting::units::luminance;
use euc_lighting::{
    CaptureBox, CaptureDesc, CaptureEncoding, CaptureId, ClusterView, LightingDebug,
    LightingSettings, ReflectionCapture, LIT_HDR,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{InstanceDesc, MaterialParams, MeshData, MATERIAL_FLAG_TRANSLUCENT};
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

/// A capture of `radiance` (a function of direction) for `desc`.
fn capture_of(desc: CaptureDesc, radiance: impl Fn(Vec3) -> [f32; 3]) -> ReflectionCapture {
    let s = desc.face_size;
    let faces = std::array::from_fn(|f| {
        (0..s * s)
            .map(|t| radiance(cube_texel_dir(f, t % s, t / s, s).normalize_or_zero()))
            .collect()
    });
    ReflectionCapture::from_faces(desc, faces).expect("capture")
}

/// `c` stored as BC6H, encoded block by block by the texture cook's encoder, as the capture bake
/// encodes it (LGT-25).
fn bc6h(c: &ReflectionCapture) -> ReflectionCapture {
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

/// A smooth, coloured environment: every direction a different radiance.
fn painted(d: Vec3) -> [f32; 3] {
    [
        1.0 + 0.8 * d.x,
        1.0 + 0.6 * d.y + 0.3 * d.x * d.z,
        1.0 - 0.7 * d.z,
    ]
}

/// A smooth floor, metallic, seen from above and in front; no light, no sky.
fn floor_scene(roughness: f32) -> Setup {
    Setup {
        blocks: vec![Block {
            centre: Vec3::new(0.0, -0.5, 0.0),
            size: Vec3::new(40.0, 1.0, 40.0),
            surface: Surface::new(0.9, roughness, 1.0),
        }],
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

/// A room-sized capture over the floor scene: seen from 1 m above the floor, its box 4 m high.
fn room_desc(face: u32) -> CaptureDesc {
    CaptureDesc::new(
        at(Vec3::new(0.0, 1.0, -1.0)),
        CaptureBox::axis_aligned(at(Vec3::new(0.0, 1.5, -1.0)), Vec3::new(6.0, 2.0, 6.0)),
    )
    .with_face_size(face)
    .with_blend(0.5)
}

fn probes_only() -> LightingSettings {
    with(base_settings(), &[(REFLECTION_METHOD, text("probes"))])
}

/// Floor pixels of a `size` view: the pixel, its world point and its mirror direction.
fn floor_pixels(setup: &Setup, depth: &[f32], size: u32) -> Vec<(u32, u32, Vec3, Vec3)> {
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
            out.push((x, y, p, Vec3::new(v.x, -v.y, v.z)));
        }
    }
    out
}

/// The resolve's reflections of `capture` on the floor scene against the CPU twin, on `rig`
/// (whose settings have the roughness correction `correct`, LGT-28): the image, after the
/// twin's tolerances are checked (`worst_bound` for the worst pixel).
fn check_twin(
    mut rig: Rig,
    setup: &Setup,
    capture: Arc<ReflectionCapture>,
    roughness: f32,
    correct: bool,
    worst_bound: f32,
) -> Shot {
    const SIZE: u32 = 128;
    rig.lighting
        .set_reflection_capture(CaptureId(1), Some(capture.clone()))
        .unwrap();
    rig.lighting.set_debug(LightingDebug::Reflections);
    let shot = rig.shoot(2, 1);
    assert_eq!(rig.lighting.view_captures(rig.view.id), [CaptureId(1)]);
    assert!(rig.r.device().take_validation_errors().is_empty());
    let pixels = floor_pixels(setup, &shot.depth, SIZE);
    assert!(pixels.len() > 4000, "{} floor pixels", pixels.len());
    let (mut sum, mut worst, mut within) = (0.0f32, 0.0f32, 0usize);
    let mut blended = 0;
    for &(x, y, p, r) in &pixels {
        let want = capture_specular(&[capture.as_ref()], at(p), r, roughness, [0.0; 3], correct);
        let got = shot.hdr[shot.at(x, y)];
        let e = (0..3)
            .map(|c| (got[c] - want[c]).abs() / want[c].abs().max(0.05))
            .fold(0.0f32, f32::max);
        sum += e;
        worst = worst.max(e);
        if e <= 0.03 {
            within += 1;
        }
        if capture.weight(at(p)) < 1.0 {
            blended += 1;
        }
    }
    let mean = sum / pixels.len() as f32;
    eprintln!(
        "twin ({}, BC on the device: {}, corrected: {correct}): {} pixels ({blended} in the blend margin or outside), \
         mean error {mean:.4}, worst {worst:.4}, {within} within 3%",
        capture.encoding().as_str(),
        rig.r.device().caps().texture_compression_bc,
        pixels.len()
    );
    assert!(blended > 100, "{blended} pixels test the blend");
    assert!(mean <= 0.01, "{mean}");
    assert!(within * 100 >= pixels.len() * 98, "{within}");
    assert!(worst <= worst_bound, "{worst}");
    shot
}

#[test]
fn captures_match_the_cpu_twin() {
    const SIZE: u32 = 128;
    let roughness = 0.35;
    let setup = floor_scene(roughness);
    let Some(rig) = Rig::new(&setup, probes_only(), SIZE, None) else {
        return;
    };
    let capture = Arc::new(capture_of(room_desc(32), painted));
    // Measured on lavapipe with LGT-28's correction: mean 0.0014, worst 0.0409 (filtering
    // across cube-face edges; LGT-17's uncorrected lookup measured 0.0012 and 0.0378).
    check_twin(rig, &setup, capture, roughness, true, 0.06);
}

/// LGT-28: with `r.gi.capture_roughness_correction` off, LGT-17's lookup against its twin.
#[test]
fn captures_match_the_cpu_twin_uncorrected() {
    const SIZE: u32 = 128;
    let roughness = 0.35;
    let setup = floor_scene(roughness);
    let off = with(
        probes_only(),
        &[(CAPTURE_ROUGHNESS_CORRECTION, SettingValue::Bool(false))],
    );
    let Some(rig) = Rig::new(&setup, off, SIZE, None) else {
        return;
    };
    let capture = Arc::new(capture_of(room_desc(32), painted));
    // Measured on lavapipe: mean 0.0012, worst 0.0378 (LGT-17).
    check_twin(rig, &setup, capture, roughness, false, 0.06);
}

/// LGT-25: a BC6H capture against the twin, which reads the decoded blocks; and on a device
/// made without BC, where the blocks are decoded at upload, the same image.
#[test]
fn bc6h_captures_match_the_cpu_twin() {
    use euc_rhi::{Device, DeviceDesc};

    const SIZE: u32 = 128;
    let roughness = 0.35;
    let setup = floor_scene(roughness);
    let Some(rig) = Rig::new(&setup, probes_only(), SIZE, None) else {
        return;
    };
    let capture = Arc::new(bc6h(&capture_of(room_desc(32), painted)));
    assert_eq!(capture.encoding(), CaptureEncoding::Bc6h);
    // Measured on lavapipe: mean 0.0020, worst 0.0685 (with LGT-28's correction 0.0024 and
    // 0.0712), at cube-face edges as for halves: the blocks either side of an edge are encoded
    // apart, so the step the GPU filters across and the twin clamps at is larger. The worst
    // bound is LGT-25's × 1.3.
    const WORST: f32 = 0.09;
    let with_bc = check_twin(rig, &setup, capture.clone(), roughness, true, WORST);
    let plain = Device::for_test(Device::headless_with(&DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    }))
    .expect("a device without BC");
    assert!(!plain.caps().texture_compression_bc);
    let rig = Rig::on(plain, &setup, probes_only(), SIZE, None);
    let without_bc = check_twin(rig, &setup, capture, roughness, true, WORST);
    let worst = with_bc
        .hdr
        .iter()
        .zip(&without_bc.hdr)
        .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs() / a[c].abs().max(0.05)))
        .fold(0.0f32, f32::max);
    eprintln!("BC6H sampled against decoded at upload: worst {worst:.6}");
    // The decoder is the format's own (bit exact on every GPU): only filtering precision can
    // differ between a BC6H and an `Rgba16Float` texture of the same halves (measured 0 on
    // lavapipe).
    assert!(worst <= 2e-3, "{worst}");
}

#[test]
fn captures_off_change_nothing() {
    const SIZE: u32 = 64;
    let setup = floor_scene(0.3);
    let Some(plain) = run(&setup, probes_only(), SIZE, 2, 1, None) else {
        return;
    };
    let shoot = |settings: LightingSettings, desc: CaptureDesc| {
        let mut rig = Rig::new(&setup, settings, SIZE, None).unwrap();
        rig.lighting
            .set_reflection_capture(CaptureId(7), Some(Arc::new(capture_of(desc, painted))))
            .unwrap();
        (rig.shoot(2, 1), rig.lighting.view_captures(rig.view.id))
    };
    let off = with(
        probes_only(),
        &[(REFLECTION_CAPTURES, SettingValue::Bool(false))],
    );
    let (shot, read) = shoot(off, room_desc(16));
    assert!(read.is_empty());
    assert!(same_bits(&plain, &shot), "captures off");
    // A capture outside the view's frustum is not picked (LGT-26).
    let far = CaptureDesc::new(
        at(Vec3::new(0.0, 50.0, 0.0)),
        CaptureBox::axis_aligned(at(Vec3::new(0.0, 50.0, 0.0)), Vec3::new(1.0, 1.0, 1.0)),
    )
    .with_face_size(16);
    let (shot, read) = shoot(probes_only(), far);
    assert!(read.is_empty());
    assert!(same_bits(&plain, &shot), "a capture out of view");
    // A capture in view whose box holds no surface is read (its froxels are marked) and gives
    // nothing.
    let floating = CaptureDesc::new(
        at(Vec3::new(0.0, 1.2, 0.0)),
        CaptureBox::axis_aligned(at(Vec3::new(0.0, 1.2, 0.0)), Vec3::new(0.5, 0.3, 0.5)),
    )
    .with_face_size(16);
    let (shot, read) = shoot(probes_only(), floating);
    assert_eq!(read, [CaptureId(7)]);
    assert!(same_bits(&plain, &shot), "a capture that covers nothing");
    // And one that covers the floor changes it.
    let (shot, _) = shoot(probes_only(), room_desc(16));
    assert!(!same_bits(&plain, &shot));
}

fn same_bits(a: &Shot, b: &Shot) -> bool {
    a.hdr
        .iter()
        .zip(&b.hdr)
        .all(|(p, q)| (0..3).all(|k| p[k].to_bits() == q[k].to_bits()))
}

/// LGT-04 test 3's scene: a mirror floor, a glowing panel A in view and B above the camera,
/// out of view.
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

/// The capture a bake of the off-screen scene gives: seen from 1 m above the floor, its box
/// from under the floor to B's lower face, so the parallax correction puts B where it is.
fn offscreen_capture(setup: &Setup) -> ReflectionCapture {
    offscreen_capture_from(setup, Vec3::new(0.0, 1.0, -1.0))
}

/// [`offscreen_capture`] seen from `position`.
fn offscreen_capture_from(setup: &Setup, position: Vec3) -> ReflectionCapture {
    let b = setup.blocks[2];
    let top = b.min().y;
    let desc = CaptureDesc::new(
        at(position),
        CaptureBox::axis_aligned(
            at(Vec3::new(0.0, 0.5 * (top - 1.0), -1.0)),
            Vec3::new(10.0, 0.5 * (top + 1.0), 10.0),
        ),
    )
    .with_face_size(128)
    .with_blend(0.5);
    capture_of(desc, |d| scene_radiance(setup, position, d))
}

/// Ground pixels of a `size` view whose mirror ray hits one of `targets` before `avoid`.
fn mirror_hits(
    setup: &Setup,
    depth: &[f32],
    size: u32,
    targets: &[Block],
    avoid: &[Block],
) -> Vec<(u32, u32)> {
    floor_pixels(setup, depth, size)
        .into_iter()
        .filter(|&(_, _, p, r)| {
            let first = |blocks: &[Block]| {
                blocks
                    .iter()
                    .filter_map(|b| b.hit(p, r))
                    .fold(f32::MAX, f32::min)
            };
            let (hit, blocked) = (first(targets), first(avoid));
            hit < f32::MAX && hit < blocked
        })
        .map(|(x, y, _, _)| (x, y))
        .collect()
}

#[test]
fn ssr_falls_back_to_the_capture_offscreen() {
    let setup = offscreen_scene();
    let exposure = 1.0 / 4.0;
    let Some(first) = reference(&setup, 1) else {
        return;
    };
    let reference_image = to_image(&first, GOLDEN, exposure);
    let floor = noise_floor(&setup, exposure, &first).unwrap();
    let capture = Arc::new(offscreen_capture(&setup));
    let ssr = with(base_settings(), &[(REFLECTION_METHOD, text("ssr"))]);
    let shoot = |capture: Option<Arc<ReflectionCapture>>| {
        let mut rig = Rig::new(&setup, ssr, RENDER, None).unwrap();
        if capture.is_some() {
            rig.lighting
                .set_reflection_capture(CaptureId(1), capture)
                .unwrap();
        }
        rig.shoot(FRAMES, AVERAGED)
    };
    let with_capture = shoot(Some(capture.clone()));
    let without = shoot(None);
    // LGT-25: the same capture as BC6H, as the bake stores it by default.
    let encoded = shoot(Some(Arc::new(bc6h(&capture))));

    // R_off at render size: floor pixels whose mirror ray reaches B (off screen) and not A.
    let (a, b) = (setup.blocks[1], setup.blocks[2]);
    let r_off = mirror_hits(&setup, &with_capture.depth, RENDER, &[b], &[a]);
    assert!(r_off.len() >= 200, "R_off has {}", r_off.len());
    // SSR's rays there miss: the fallback is all the floor shows.
    let trace = with_capture.trace.as_ref().expect("SSR trace");
    let missed = r_off
        .iter()
        .filter(|&&(x, y)| trace[with_capture.at(x, y)][3] == 0.0)
        .count();
    assert!(
        missed as f32 >= 0.99 * r_off.len() as f32,
        "{missed} missed"
    );

    // 1. Where SSR misses, the floor shows the capture: its prefiltered radiance along the
    // mirror ray through the parallax correction, times the floor's split-sum reflectance,
    // which is the ratio of the floor to the radiance it reflects. On a 0.05-rough mirror
    // that is close to the base colour; the region's mean is compared.
    let view = setup.view(RENDER);
    let (mut got, mut want) = (0.0f32, 0.0f32);
    for &(x, y) in &r_off {
        let d = with_capture.depth[with_capture.at(x, y)];
        let p = world_at(&view, x, y, d);
        let v = (p - setup.eye).normalize_or_zero();
        let r = Vec3::new(v.x, -v.y, v.z);
        want += luminance(capture_specular(
            &[capture.as_ref()],
            at(p),
            r,
            0.0,
            [0.0; 3],
            true,
        ));
        got += luminance(with_capture.hdr[with_capture.at(x, y)]);
    }
    let reflectance = got / want.max(1e-6);
    eprintln!(
        "R_off: {} pixels, floor {} against capture {}, reflectance {reflectance:.4}",
        r_off.len(),
        got / r_off.len() as f32,
        want / r_off.len() as f32
    );
    // A 0.05-rough metal of base 0.9 (stored) reflects 0.85 to 0.9 of it at these angles.
    assert!((0.8..=0.95).contains(&reflectance), "{reflectance}");
    let dark = r_off
        .iter()
        .map(|&(x, y)| luminance(without.hdr[without.at(x, y)]))
        .sum::<f32>();
    assert!(
        got > 50.0 * dark.max(1e-6),
        "{got} with the capture, {dark} without"
    );

    // 2. The golden: FLIP against the reference, over the image and over R_off at golden size.
    let golden_depth: Vec<f32> = (0..GOLDEN * GOLDEN)
        .map(|i| {
            let (x, y) = (i % GOLDEN, i / GOLDEN);
            with_capture.depth[(2 * y * RENDER + 2 * x) as usize]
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
    let (full, roi) = flip_with(&with_capture);
    let (plain_full, plain_roi) = flip_with(&without);
    let (bc_full, bc_roi) = flip_with(&encoded);
    eprintln!(
        "golden: full {full:.4} (without the capture {plain_full:.4}, BC6H {bc_full:.4}), ROI \
         {roi:.4} (without {plain_roi:.4}, BC6H {bc_roi:.4}) over {} pixels, noise floor \
         {floor:.4}",
        region.len()
    );
    // Measured on lavapipe 0.0715 (0.0887 without the capture; the rest of the image is
    // LGT-04's SSR, above the High ceiling of 0.05 as its wet street is); ROI 0.1052 against
    // 0.9775 without the capture; noise floor 0.0070. POST-03's rule: 0.0715 × 1.3.
    let bound = 0.093;
    assert!(floor < bound / 2.0, "noise floor {floor}");
    assert!(full <= bound, "{full}");
    assert!(
        roi <= 0.5 * plain_roi,
        "ROI {roi} without the capture {plain_roi}"
    );
    // LGT-25: the BC6H capture is held to the same bound, and to the halves within 0.005.
    assert!(bc_full <= bound, "BC6H {bc_full}");
    assert!(
        (bc_full - full).abs() <= 0.005,
        "BC6H {bc_full} halves {full}"
    );
    assert!(
        (bc_roi - roi).abs() <= 0.02,
        "BC6H ROI {bc_roi} halves {roi}"
    );
}

/// LGT-28's golden: LGT-17's off-screen scene with a rough metal floor (roughness 0.3), panel
/// B narrowed to a 0.5 m strip so the width of its reflection shows the lobe's, and the capture
/// seen from 3.5 m up, near B, so a floor point is about three times as far from B as the
/// capture is and its lobe covers that much more of B. Reflections come from the probes path
/// (no SSR), so the floor's reflection of B is the capture's alone. FLIP against the
/// path-traced reference of this scene, with the correction on and off, over the image and
/// over the floor pixels whose mirror ray passes within 1.5 m of the strip (its reflection and
/// the blur around it).
#[test]
fn rough_floor_reads_the_capture_corrected() {
    let mut setup = offscreen_scene();
    setup.blocks[0].surface = Surface::new(0.9, 0.3, 1.0);
    setup.blocks[2].size.x = 0.5;
    let exposure = 1.0 / 4.0;
    let Some(first) = reference(&setup, 1) else {
        return;
    };
    let reference_image = to_image(&first, GOLDEN, exposure);
    let floor = noise_floor(&setup, exposure, &first).unwrap();
    let capture = Arc::new(bc6h(&offscreen_capture_from(
        &setup,
        Vec3::new(0.0, 3.5, -1.0),
    )));
    let shoot = |correct: bool| {
        let settings = with(
            probes_only(),
            &[(CAPTURE_ROUGHNESS_CORRECTION, SettingValue::Bool(correct))],
        );
        let mut rig = Rig::new(&setup, settings, RENDER, None).unwrap();
        rig.lighting
            .set_reflection_capture(CaptureId(1), Some(capture.clone()))
            .unwrap();
        rig.shoot(FRAMES, AVERAGED)
    };
    let corrected = shoot(true);
    let plain = shoot(false);
    assert!(
        corrected.hdr != plain.hdr,
        "the correction changes the floor"
    );

    let a = setup.blocks[1];
    let mut near_b = setup.blocks[2];
    near_b.size.x += 3.0;
    let golden_depth: Vec<f32> = (0..GOLDEN * GOLDEN)
        .map(|i| {
            let (x, y) = (i % GOLDEN, i / GOLDEN);
            corrected.depth[(2 * y * RENDER + 2 * x) as usize]
        })
        .collect();
    let region = mirror_hits(&setup, &golden_depth, GOLDEN, &[near_b], &[a]);
    assert!(region.len() >= 200, "region has {}", region.len());
    let reference_lum: Vec<f32> = first.iter().map(|&c| luminance(c)).collect();
    let flip_with = |shot: &Shot| {
        let half = shot.half();
        let test = to_image(&half, GOLDEN, exposure);
        let result = flip(&reference_image, &test, DEFAULT_PPD, &[]).expect("flip");
        let (mut roi, mut err, mut sum) = (0.0f32, 0.0f32, 0.0f32);
        for &(x, y) in &region {
            let i = (y * GOLDEN + x) as usize;
            roi += result.error[i];
            err += (luminance(half[i]) - reference_lum[i]).abs();
            sum += reference_lum[i];
        }
        (result.mean, roi / region.len() as f32, err / sum.max(1e-6))
    };
    let (full, roi, rel) = flip_with(&corrected);
    let (plain_full, plain_roi, plain_rel) = flip_with(&plain);
    eprintln!(
        "rough floor: full {full:.4} (uncorrected {plain_full:.4}), ROI {roi:.4} (uncorrected \
         {plain_roi:.4}), ROI luminance error {rel:.4} (uncorrected {plain_rel:.4}) over {} \
         pixels, noise floor {floor:.4}",
        region.len()
    );
    // Measured on lavapipe: full 0.1114 (uncorrected 0.1393), ROI 0.0841 (uncorrected
    // 0.3522), ROI luminance error 0.1592 (uncorrected 0.6260) over 776 pixels, noise floor
    // 0.0451. POST-03's rule: 0.1114 × 1.3 and 0.0841 × 1.3, rounded up.
    let (bound, roi_bound) = (0.145, 0.110);
    assert!(floor < bound / 2.0, "noise floor {floor}");
    assert!(full <= bound, "{full}");
    assert!(roi <= roi_bound, "ROI {roi}");
    assert!(full <= plain_full, "{full} uncorrected {plain_full}");
    assert!(roi <= 0.5 * plain_roi, "ROI {roi} uncorrected {plain_roi}");
    assert!(
        rel <= 0.5 * plain_rel,
        "ROI luminance {rel} uncorrected {plain_rel}"
    );
}

#[test]
fn translucent_surfaces_read_captures() {
    use euc_lighting::LightingFeature;
    use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
    use euc_rhi::Device;

    const SIZE: u32 = 96;
    let view = View::perspective(ViewId(0), at(Vec3::new(0.4, 1.0, 2.2)), 1.0, SIZE, SIZE)
        .looking_at(at(Vec3::new(0.0, 1.0, -1.0)));
    let shoot = |translucent: bool, captured: bool| -> Option<Vec<[f32; 4]>> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&[LIT_HDR]);
        lighting.set_settings(probes_only());
        lighting.set_sky(euc_lighting::SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [0.3; 3],
            lower_hemisphere_color: [0.1; 3],
        });
        if captured {
            lighting
                .set_reflection_capture(
                    CaptureId(1),
                    Some(Arc::new(capture_of(room_desc(32), painted))),
                )
                .unwrap();
        }
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let cube = scene.meshes_mut().single(mesh).unwrap();
        // A glossy dielectric pane, opaque or translucent at full opacity, over a dark floor.
        for (centre, scale, params, pane) in [
            (
                Vec3::new(0.0, -0.5, 0.0),
                Vec3::new(20.0, 1.0, 20.0),
                MaterialParams {
                    base_color: [stored(0.1), stored(0.1), stored(0.1), 1.0],
                    roughness: 1.0,
                    ..MaterialParams::default()
                },
                false,
            ),
            (
                Vec3::new(0.0, 1.0, -1.0),
                Vec3::new(2.4, 1.6, 0.02),
                MaterialParams {
                    base_color: [stored(0.6), stored(0.45), stored(0.3), 1.0],
                    roughness: 0.25,
                    metallic: 0.5,
                    ..MaterialParams::default()
                },
                true,
            ),
        ] {
            let material = scene.add_material(params);
            if pane && translucent {
                scene
                    .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
                    .unwrap();
            }
            let mut desc = InstanceDesc::new(cube, at(centre));
            desc.scale = scale;
            desc.material = material;
            scene.spawn(desc).unwrap();
        }
        for _ in 0..2 {
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
        }
        assert!(r.device().take_validation_errors().is_empty());
        Some(
            lighting
                .read_capture(r.device(), view.id, LIT_HDR)
                .unwrap()
                .to_f32()
                .unwrap(),
        )
    };
    let Some(opaque) = shoot(false, true) else {
        return;
    };
    let translucent = shoot(true, true).unwrap();
    let uncaptured = shoot(true, false).unwrap();
    // The pane's front face on screen, two pixels in from its edges.
    let front = 0.01 - 1.0;
    let rect = screen_box(
        &view,
        &[
            Vec3::new(-1.2, 0.2, front),
            Vec3::new(1.2, 0.2, front),
            Vec3::new(-1.2, 1.8, front),
            Vec3::new(1.2, 1.8, front),
        ],
    );
    let pane: Vec<usize> = (rect.y + 2..rect.y + rect.h - 2)
        .flat_map(|y| (rect.x + 2..rect.x + rect.w - 2).map(move |x| (y * SIZE + x) as usize))
        .collect();
    assert!(pane.len() > 1500, "{} pane pixels", pane.len());
    // The capture changes the pane.
    let lum = |c: [f32; 4]| luminance([c[0], c[1], c[2]]);
    let changed = pane
        .iter()
        .filter(|&&i| (lum(translucent[i]) - lum(uncaptured[i])).abs() > 0.05 * lum(translucent[i]))
        .count();
    assert!(
        changed * 10 >= pane.len() * 9,
        "{changed} of {} changed",
        pane.len()
    );
    let mut within = 0;
    for &i in &pane {
        let (o, t) = (opaque[i], translucent[i]);
        if (0..3).all(|c| (o[c] - t[c]).abs() <= 3e-3 + 2e-2 * o[c].abs()) {
            within += 1;
        }
    }
    eprintln!(
        "{within} of {} pane pixels match the opaque resolve",
        pane.len()
    );
    assert!(
        within * 100 >= pane.len() * 98,
        "{within} of {}",
        pane.len()
    );
}

#[test]
fn residency_is_bounded_by_the_slots() {
    const SIZE: u32 = 32;
    let setup = floor_scene(0.3);
    let settings = with(
        probes_only(),
        &[
            (CAPTURE_SLOTS, SettingValue::Int(2)),
            (CAPTURES_PER_VIEW, SettingValue::Int(4)),
        ],
    );
    let Some(mut rig) = Rig::new(&setup, settings, SIZE, None) else {
        return;
    };
    for k in 0..6u64 {
        let c = Vec3::new(k as f32 * 3.0 - 7.5, 1.0, -1.0);
        let desc = CaptureDesc::new(
            at(c),
            CaptureBox::axis_aligned(at(c), Vec3::new(1.4, 2.0, 1.4)),
        )
        .with_face_size(8);
        rig.lighting
            .set_reflection_capture(CaptureId(k), Some(Arc::new(capture_of(desc, painted))))
            .unwrap();
    }
    // Another face size is refused.
    let odd = CaptureDesc::new(
        at(Vec3::ZERO),
        CaptureBox::axis_aligned(at(Vec3::ZERO), Vec3::ONE),
    )
    .with_face_size(16);
    assert!(rig
        .lighting
        .set_reflection_capture(CaptureId(99), Some(Arc::new(capture_of(odd, painted))))
        .is_err());
    // So is another encoding (LGT-25): the slots are one texture of one format.
    let same_size = CaptureDesc::new(
        at(Vec3::ZERO),
        CaptureBox::axis_aligned(at(Vec3::ZERO), Vec3::ONE),
    )
    .with_face_size(8);
    assert!(rig
        .lighting
        .set_reflection_capture(
            CaptureId(98),
            Some(Arc::new(bc6h(&capture_of(same_size, painted))))
        )
        .is_err());
    rig.shoot(2, 1);
    let read = rig.lighting.view_captures(rig.view.id);
    assert_eq!(read.len(), 2, "{read:?}");
    assert!(rig.r.device().take_validation_errors().is_empty());
}

/// LGT-26's scene: a floor of 24 rooms, 6 across and 4 deep, each a 4 m box over the floor
/// with its own capture of one colour, seen from above; more rooms than LGT-17 let a view read
/// (16). Every other room is turned a little about the vertical, so boxes overlap and blend.
fn rooms_scene() -> (Setup, Vec<Arc<ReflectionCapture>>) {
    let mut setup = floor_scene(0.35);
    setup.eye = Vec3::new(0.0, 16.0, 8.0);
    setup.target = Vec3::new(0.0, 0.0, -9.0);
    setup.fov = 1.1;
    let rooms = (0..24)
        .map(|i| {
            let (col, row) = ((i % 6) as f32, (i / 6) as f32);
            let centre = Vec3::new(-10.0 + 4.0 * col, 1.5, -2.0 - 4.0 * row);
            let mut bounds = CaptureBox::axis_aligned(at(centre), Vec3::new(2.0, 2.0, 2.0));
            if i % 2 == 1 {
                bounds.rotation = Quat::from_axis_angle(Vec3::Y, 0.3);
            }
            let desc = CaptureDesc::new(at(centre + Vec3::new(0.0, 0.5, 0.0)), bounds)
                .with_face_size(16)
                .with_blend(0.3);
            let k = i as f32;
            let colour = [
                0.2 + 0.8 * (k * 0.37).fract(),
                0.2 + 0.8 * (k * 0.61).fract(),
                0.2 + 0.8 * (k * 0.83).fract(),
            ];
            Arc::new(capture_of(desc, move |_| colour))
        })
        .collect();
    (setup, rooms)
}

/// The rooms scene's reflections under `settings`, with the captures the view read.
fn shoot_rooms(
    setup: &Setup,
    rooms: &[Arc<ReflectionCapture>],
    settings: LightingSettings,
    size: u32,
) -> Option<(Shot, Vec<CaptureId>, Rig)> {
    let mut rig = Rig::new(setup, settings, size, None)?;
    for (i, c) in rooms.iter().enumerate() {
        rig.lighting
            .set_reflection_capture(CaptureId(i as u64), Some(c.clone()))
            .unwrap();
    }
    rig.lighting.set_debug(LightingDebug::Reflections);
    let shot = rig.shoot(2, 1);
    assert!(rig.r.device().take_validation_errors().is_empty());
    let read = rig.lighting.view_captures(rig.view.id);
    Some((shot, read, rig))
}

/// LGT-26: with more rooms than LGT-17's most a view, every room's floor reads its own capture
/// (the twin over all 24, which is what each pixel should see), and with the lists off and
/// LGT-17's 16 a view the rooms past the 16 fall back to the probes (black here).
#[test]
fn many_rooms_read_their_own_captures() {
    const SIZE: u32 = 160;
    let (setup, rooms) = rooms_scene();
    let lists = with(probes_only(), &[(CAPTURES_PER_VIEW, SettingValue::Int(32))]);
    let Some((shot, read, _)) = shoot_rooms(&setup, &rooms, lists, SIZE) else {
        return;
    };
    assert_eq!(read.len(), 24, "{read:?}");
    let all: Vec<&ReflectionCapture> = rooms.iter().map(|c| c.as_ref()).collect();
    let pixels = floor_pixels(&setup, &shot.depth, SIZE);
    // The room that alone holds `p`, deep in its box.
    let only = |p: Vec3| {
        let mut holding = rooms
            .iter()
            .enumerate()
            .filter(|(_, c)| c.weight(at(p)) > 0.0);
        match (holding.next(), holding.next()) {
            (Some((i, c)), None) if c.weight(at(p)) >= 1.0 => Some(i),
            _ => None,
        }
    };
    // Each room's pixels: those deep in its box, where it alone holds the point.
    let mut per_room = [0usize; 24];
    let (mut sum, mut worst, mut counted) = (0.0f32, 0.0f32, 0usize);
    for &(x, y, p, r) in &pixels {
        let want = capture_specular(&all, at(p), r, 0.35, [0.0; 3], true);
        let got = shot.hdr[shot.at(x, y)];
        let e = (0..3)
            .map(|c| (got[c] - want[c]).abs() / want[c].abs().max(0.05))
            .fold(0.0f32, f32::max);
        sum += e;
        worst = worst.max(e);
        counted += 1;
        if let Some(i) = only(p) {
            per_room[i] += 1;
        }
    }
    let mean = sum / counted.max(1) as f32;
    eprintln!(
        "rooms: {counted} floor pixels, mean error {mean:.5}, worst {worst:.5}; pixels a room: \
         {per_room:?}"
    );
    assert!(per_room.iter().all(|n| *n >= 20), "{per_room:?}");
    // Constant captures: only filtering at the blend changes a pixel.
    assert!(mean <= 0.002, "{mean}");
    assert!(worst <= 0.02, "{worst}");

    // LGT-17's limit: the lists off and 16 a view. Rooms past the 16 show nothing.
    let lgt17 = with(
        probes_only(),
        &[
            (CAPTURES_PER_VIEW, SettingValue::Int(16)),
            (CAPTURE_FROXEL_LISTS, SettingValue::Bool(false)),
        ],
    );
    let (old, old_read, _) = shoot_rooms(&setup, &rooms, lgt17, SIZE).unwrap();
    assert_eq!(old_read.len(), 16);
    let mut dark_rooms = 0;
    for i in 0..rooms.len() {
        let inside: Vec<_> = pixels
            .iter()
            .filter(|(_, _, p, _)| only(*p) == Some(i))
            .collect();
        let dark = inside
            .iter()
            .filter(|&&&(x, y, _, _)| luminance(old.hdr[old.at(x, y)]) < 1e-3)
            .count();
        let lit = inside
            .iter()
            .filter(|&&&(x, y, _, _)| luminance(shot.hdr[shot.at(x, y)]) > 0.1)
            .count();
        assert_eq!(lit, inside.len(), "room {i} with the lists");
        if old_read.contains(&CaptureId(i as u64)) {
            assert_eq!(dark, 0, "room {i} was read");
        } else {
            assert_eq!(dark, inside.len(), "room {i} was not read");
            dark_rooms += 1;
        }
    }
    eprintln!("without the lists, 16 a view: {dark_rooms} rooms fall back");
    assert_eq!(dark_rooms, 8);
}

/// LGT-26: the masks the cluster pass writes are the CPU oracle's (`assign_captures` over the
/// view's block), and turning the lists off (every pixel walks every capture) changes no pixel.
#[test]
fn capture_masks_match_the_cpu_oracle() {
    const SIZE: u32 = 256;
    let (setup, rooms) = rooms_scene();
    let on = with(probes_only(), &[(CAPTURES_PER_VIEW, SettingValue::Int(32))]);
    let Some((shot, read, rig)) = shoot_rooms(&setup, &rooms, on, SIZE) else {
        return;
    };
    let (grid, masks) = rig
        .lighting
        .read_capture_masks(rig.r.device(), rig.view.id)
        .unwrap();
    let block: Vec<_> = read
        .iter()
        .map(|id| rooms[id.0 as usize].desc.gpu(WorldPos::ORIGIN, 0))
        .collect();
    let cv = ClusterView::new(&rig.view, WorldPos::ORIGIN);
    let (cpu_grid, cpu) = assign_captures(&cv, &rig.lighting.cluster_config(), &block);
    assert_eq!(grid, cpu_grid);
    let differ = masks.iter().zip(&cpu).filter(|(a, b)| a != b).count();
    let marked = cpu.iter().filter(|m| **m != 0).count();
    let bits: u32 = cpu.iter().map(|m| m.count_ones()).sum();
    eprintln!(
        "masks: {} froxels, {marked} with a capture, {bits} bits; {differ} differ from the oracle",
        cpu.len()
    );
    assert!(marked >= 20 && bits as usize > 2 * marked);
    // Float rounding may flip a froxel that only grazes a box; none is seen on lavapipe.
    assert!(differ * 1000 <= cpu.len(), "{differ} froxels differ");

    let off = with(on, &[(CAPTURE_FROXEL_LISTS, SettingValue::Bool(false))]);
    let (walked, _, _) = shoot_rooms(&setup, &rooms, off, SIZE).unwrap();
    let changed = (0..shot.hdr.len())
        .filter(|&i| shot.hdr[i] != walked.hdr[i])
        .count();
    eprintln!("lists off against on: {changed} pixels differ");
    assert_eq!(changed, 0);
}
