//! LGT-04's screen-space effects: contact shadows and SSR against the path-traced reference by
//! FLIP, the off-screen fallback, the settings that toggle them, and contact shadows under view
//! jitter. Each scene is one list of boxes in the shared rig (`common`), which builds both the
//! renderer's instances and the reference's scene. Every test returns early when there is no adapter.
//!
//! The goldens follow POST-03's rule: a bound is the measured FLIP times 1.3, rounded up to three
//! decimals, with the measured value beside it. The module spec's High ceiling is a golden FLIP
//! mean of 0.05 or less.

use euc_lighting::settings::{
    CONTACT_LENGTH, CONTACT_SHADOWS, CONTACT_STEPS, LOCAL_RESOLUTION, MAX_LOCAL_LIGHTS,
    REFLECTION_METHOD, SHADOW_RESOLUTION,
};
use euc_lighting::units::luminance;
use euc_lighting::{LightDesc, LightingSettings, ProbeVolume};
use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::Mat4Ext;
use euc_verify::image::{flip, Rect, DEFAULT_PPD};

mod common;

use common::*;

/// Test 1's floor and three low occluders, seen from above and in front.
fn contact_scene() -> Setup {
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(20.0, 1.0, 20.0),
                surface: plain(),
            },
            // A plank, a small cube and a low step: all lower than a shadow map resolves.
            Block::on_ground(0.0, 0.0, Vec3::new(0.6, 0.06, 0.15), plain()),
            Block::on_ground(0.5, 0.4, Vec3::new(0.1, 0.1, 0.1), plain()),
            Block::on_ground(-0.6, 0.3, Vec3::new(0.3, 0.08, 0.3), plain()),
        ],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.0, 1.2, 1.6),
        target: Vec3::ZERO,
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    }
}

/// The sun case: 25° up, its shadows falling towards the camera.
fn contact_sun() -> (Setup, LightingSettings, f32) {
    let e = 25f32.to_radians();
    let az = 30f32.to_radians();
    let travel = Vec3::new(az.sin() * e.cos(), -e.sin(), az.cos() * e.cos());
    let setup = Setup {
        sun: Some(LightDesc::directional(travel, 10_000.0)),
        ..contact_scene()
    };
    // A coarse cascade, so its bias visibly lifts the small shadows off their casters.
    let settings = with(
        base_settings(),
        &[(SHADOW_RESOLUTION, SettingValue::Int(256))],
    );
    // The lit floor is 0.5 / π × 10 000 lux × sin 25°, about 670 nits.
    (setup, settings, 1.0 / 800.0)
}

/// The lamp case: a shadowed point light low over the occluders, no sun.
fn contact_lamp() -> (Setup, LightingSettings, f32) {
    // About 3.1 m from the occluders and 29° up, behind them: a 128 cube texel is about 5 cm
    // there and the bias about 12 cm, so the map lifts the small shadows off their casters as
    // the sun case's cascade does (see lgt04-test-deviations.md).
    let setup = Setup {
        lamp: Some(
            LightDesc::point(at(Vec3::new(0.8, 1.5, -2.6)), 10_000.0, 200.0).with_shadows(true),
        ),
        ..contact_scene()
    };
    let settings = with(
        base_settings(),
        &[(LOCAL_RESOLUTION, SettingValue::Int(128))],
    );
    // The floor under the occluders is about 6.3 nits (0.5 / π × 796 cd × cos 61° / 9.65 m²).
    (setup, settings, 1.0 / 8.0)
}

/// The floor rectangle around the occluders, on screen at [`GOLDEN`].
fn contact_roi(setup: &Setup) -> Rect {
    let view = setup.view(GOLDEN);
    screen_box(
        &view,
        &[
            Vec3::new(-0.9, 0.0, -0.5),
            Vec3::new(0.9, 0.0, -0.5),
            Vec3::new(-0.9, 0.0, 0.9),
            Vec3::new(0.9, 0.0, 0.9),
        ],
    )
}

#[test]
fn contact_shadows_match_the_reference() {
    // Measured on lavapipe. Sun: full 0.0753 (contact off 0.0980), ROI 0.1200 (off 0.1655),
    // noise floor 0.0064; above the High ceiling of 0.05 because the raster path has no
    // interreflection fill in the shadows (see the PR). Lamp: full 0.0589 (off 0.0800), ROI
    // 0.1024 (off 0.1447), noise floor 0.0052.
    let cases = [
        ("sun", contact_sun(), 0.095_f32),
        ("lamp", contact_lamp(), 0.073_f32),
    ];
    for (name, (setup, settings, exposure), bound) in cases {
        let Some(first) = reference(&setup, 1) else {
            return;
        };
        let reference_image = to_image(&first, GOLDEN, exposure);
        let roi = contact_roi(&setup);
        let floor = noise_floor(&setup, exposure, &first).unwrap();
        let on = golden(&setup, settings, exposure, roi, &reference_image).unwrap();
        let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
        let off = golden(&setup, off_settings, exposure, roi, &reference_image).unwrap();
        eprintln!(
            "{name}: full {:.4} (off {:.4}), ROI {:.4} (off {:.4}), noise floor {floor:.4}, \
             shadowed {:.4} lit {:.4}, roi {roi:?}",
            on.full, off.full, on.roi, off.roi, on.shadowed, on.lit
        );
        assert!(floor < bound / 2.0, "{name}: noise floor {floor}");
        assert!(on.full <= bound, "{name}: {}", on.full);
        assert!(
            on.roi <= 0.8 * off.roi,
            "{name}: ROI {} off {}",
            on.roi,
            off.roi
        );
    }
}

/// LGT-04's wet night street: SSR and lamp contact shadows.
fn wet_street() -> Setup {
    let wet = Surface::new(0.05, 0.12, 0.0);
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(40.0, 1.0, 40.0),
                surface: wet,
            },
            Block {
                centre: Vec3::new(0.0, 3.0, -12.0),
                size: Vec3::new(20.0, 6.0, 1.0),
                surface: Surface::new(0.3, 0.8, 0.0),
            },
            Block {
                centre: Vec3::new(-2.0, 2.0, -11.45),
                size: Vec3::new(3.0, 0.8, 0.1),
                surface: Surface::glow([8.0, 2.0, 1.5]),
            },
            Block {
                centre: Vec3::new(3.0, 1.2, -11.45),
                size: Vec3::new(1.5, 1.5, 0.1),
                surface: Surface::glow([1.0, 4.0, 8.0]),
            },
            Block::on_ground(
                -1.0,
                -4.0,
                Vec3::new(0.3, 0.9, 0.3),
                Surface::new(0.4, 0.6, 0.0),
            ),
        ],
        sun: None,
        lamp: Some(
            LightDesc::point(at(Vec3::new(1.5, 4.0, -6.0)), 4000.0, 200.0).with_shadows(true),
        ),
        sky: 0.005,
        eye: Vec3::new(0.0, 1.7, 4.0),
        target: Vec3::new(0.0, 0.8, -10.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    }
}

/// Ground pixels of a [`GOLDEN`] view whose mirror ray hits one of `targets`, from depth.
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

#[test]
fn wet_night_street_matches_the_reference() {
    let setup = wet_street();
    // The signs are 8 nits at most; the wet ground reflects a few percent of them.
    let exposure = 1.0 / 8.0;
    let Some(first) = reference(&setup, 1) else {
        return;
    };
    let reference_image = to_image(&first, GOLDEN, exposure);
    let floor = noise_floor(&setup, exposure, &first).unwrap();
    let ssr = with(base_settings(), &[(REFLECTION_METHOD, text("ssr"))]);
    let probes = with(base_settings(), &[(REFLECTION_METHOD, text("probes"))]);
    let shot = run(&setup, ssr, RENDER, FRAMES, AVERAGED, None).unwrap();
    let probe_shot = run(&setup, probes, RENDER, FRAMES, AVERAGED, None).unwrap();
    // The ROI is the ground whose mirror ray reaches a sign, at golden size.
    let golden_depth: Vec<f32> = {
        let s = GOLDEN;
        (0..s * s)
            .map(|i| {
                let (x, y) = (i % s, i / s);
                shot.depth[(2 * y * RENDER + 2 * x) as usize]
            })
            .collect()
    };
    let signs = &setup.blocks[2..4];
    let others = [setup.blocks[1], setup.blocks[4]];
    let region = mirror_hits(&setup, &golden_depth, GOLDEN, signs, &others);
    assert!(region.len() > 50, "{} pixels reflect a sign", region.len());
    let flip_with = |shot: &Shot| {
        let test = to_image(&shot.half(), GOLDEN, exposure);
        let result = flip(&reference_image, &test, DEFAULT_PPD, &[]).expect("flip");
        let roi: f32 = region
            .iter()
            .map(|&(x, y)| result.error[(y * GOLDEN + x) as usize])
            .sum::<f32>()
            / region.len() as f32;
        (result.mean, roi)
    };
    let (full, roi) = flip_with(&shot);
    {
        let test = to_image(&shot.half(), GOLDEN, exposure);
        let error = flip(&reference_image, &test, DEFAULT_PPD, &[])
            .expect("flip")
            .error;
        let (shadowed, lit) = split_by_shadow(&reference_image, &error);
        eprintln!("wet street: shadowed {shadowed:.4}, lit {lit:.4}");
    }
    let (probe_full, probe_roi) = flip_with(&probe_shot);
    eprintln!(
        "wet street: full {full:.4} (probes {probe_full:.4}), ROI {roi:.4} (probes \
         {probe_roi:.4}) over {} pixels, noise floor {floor:.4}",
        region.len()
    );
    // Measured 0.0608: above the High ceiling of 0.05 (see the PR). ROI 0.1952 against 0.7629
    // with probes only; noise floor 0.0183.
    let bound = 0.080;
    assert!(floor < bound / 2.0, "noise floor {floor}");
    assert!(full <= bound, "{full}");
    assert!(roi <= 0.8 * probe_roi, "ROI {roi} probes {probe_roi}");
}

/// Test 3's scene: a mirror floor, a panel in view and one above the camera, out of view.
fn offscreen_scene(probes: bool) -> Setup {
    let volume = probes.then(|| {
        let mut v = ProbeVolume::new(at(Vec3::new(-20.0, -2.0, -20.0)), 4.0, [11, 4, 11]);
        for p in &mut v.probes {
            // 0.5 nits from every direction: the fallback does not depend on the ray.
            p.coeffs[0] = [0.5 / 0.282_095; 3];
        }
        v.valid.fill(true);
        v
    });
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
        probes: volume,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    }
}

fn mean_lum(shot: &Shot, pixels: &[(u32, u32)]) -> f32 {
    pixels
        .iter()
        .map(|&(x, y)| luminance(shot.hdr[shot.at(x, y)]))
        .sum::<f32>()
        / pixels.len().max(1) as f32
}

fn mean_conf(shot: &Shot, pixels: &[(u32, u32)]) -> f32 {
    let trace = shot.trace.as_ref().expect("SSR trace");
    pixels
        .iter()
        .map(|&(x, y)| trace[shot.at(x, y)][3])
        .sum::<f32>()
        / pixels.len().max(1) as f32
}

#[test]
fn ssr_falls_back_offscreen() {
    const SIZE: u32 = 128;
    let setup = offscreen_scene(true);
    let ssr = with(base_settings(), &[(REFLECTION_METHOD, text("ssr"))]);
    let probes = with(base_settings(), &[(REFLECTION_METHOD, text("probes"))]);
    let Some(with_ssr) = run(&setup, ssr, SIZE, 24, 1, None) else {
        return;
    };
    let with_probes = run(&setup, probes, SIZE, 24, 1, None).unwrap();
    let dark = run(&offscreen_scene(false), ssr, SIZE, 24, 1, None).unwrap();

    // 1. B really is off screen: all eight corners fall outside the clip volume.
    let view = setup.view(SIZE);
    let b = setup.blocks[2];
    let vp = view.view_proj(WorldPos::ORIGIN);
    for i in 0..8 {
        let pick = |bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        let (lo, hi) = (b.min(), b.max());
        let corner = Vec3::new(
            pick(1, lo.x, hi.x),
            pick(2, lo.y, hi.y),
            pick(4, lo.z, hi.z),
        );
        let c = vp.clip_point(corner);
        let inside = c[3] > 0.0 && c[0].abs() <= c[3] && c[1].abs() <= c[3];
        assert!(!inside, "corner {corner:?} of B is on screen");
    }

    // 2. The regions: floor pixels whose mirror ray reaches B (and not A), or A.
    let a = setup.blocks[1];
    let r_off = mirror_hits(&setup, &with_ssr.depth, SIZE, &[b], &[a]);
    let r_on = mirror_hits(&setup, &with_ssr.depth, SIZE, &[a], &[]);
    assert!(r_off.len() >= 50, "R_off has {}", r_off.len());
    assert!(r_on.len() >= 50, "R_on has {}", r_on.len());

    // 3. Rays towards B leave the screen and miss.
    let trace = with_ssr.trace.as_ref().expect("SSR trace");
    let missed = r_off
        .iter()
        .filter(|&&(x, y)| trace[with_ssr.at(x, y)][3] == 0.0)
        .count();
    assert!(
        missed as f32 >= 0.99 * r_off.len() as f32,
        "{missed} of {} missed",
        r_off.len()
    );

    // 4. Where they miss, SSR gives exactly what the probes give.
    let (mut sum, mut worst) = (0.0f32, 0.0f32);
    for &(x, y) in &r_off {
        let i = with_ssr.at(x, y);
        let (s, p) = (luminance(with_ssr.hdr[i]), luminance(with_probes.hdr[i]));
        let e = (s - p).abs() / p.max(1e-6);
        sum += e;
        worst = worst.max(e);
    }
    let mean_err = sum / r_off.len() as f32;
    eprintln!(
        "R_off: {} pixels, mean error {mean_err}, worst {worst}",
        r_off.len()
    );
    assert!(mean_err <= 0.005, "{mean_err}");
    assert!(worst <= 0.02, "{worst}");

    // 5. The fallback is the probe, not black.
    let (lit, unlit) = (mean_lum(&with_ssr, &r_off), mean_lum(&dark, &r_off));
    assert!(lit > 10.0 * unlit, "{lit} with probes, {unlit} without");

    // 6. Control: SSR is on, and finds A where it is on screen.
    let conf = mean_conf(&with_ssr, &r_on);
    let (on, off) = (mean_lum(&with_ssr, &r_on), mean_lum(&with_probes, &r_on));
    eprintln!(
        "R_on: {} pixels, confidence {conf}, {on} with SSR, {off} probes",
        r_on.len()
    );
    assert!(conf >= 0.5, "{conf}");
    assert!(on >= 1.5 * off, "{on} {off}");
}

fn same_image(a: &Shot, b: &Shot) -> bool {
    a.hdr.iter().zip(&b.hdr).all(|(p, q)| {
        (0..3).all(|k| (p[k] - q[k]).abs() <= 1e-5 * p[k].abs().max(q[k].abs()).max(1e-3))
    })
}

fn roi_lum(setup: &Setup, shot: &Shot) -> f32 {
    let view = setup.view(shot.size);
    let roi = screen_box(
        &view,
        &[
            Vec3::new(-0.9, 0.0, -0.5),
            Vec3::new(0.9, 0.0, -0.5),
            Vec3::new(-0.9, 0.0, 0.9),
            Vec3::new(0.9, 0.0, 0.9),
        ],
    );
    let mut sum = 0.0;
    for y in roi.y..roi.y + roi.h {
        for x in roi.x..roi.x + roi.w {
            sum += luminance(shot.hdr[shot.at(x, y)]);
        }
    }
    sum / (roi.w * roi.h).max(1) as f32
}

#[test]
fn screen_space_effects_toggle_by_settings() {
    const SIZE: u32 = 96;
    let (setup, settings, _) = contact_lamp();
    let shoot = |setup: &Setup, settings| run(setup, settings, SIZE, 2, 1, None);

    // SSR's pass is in the graph only with `ssr`.
    let Some(ssr) = shoot(&setup, with(settings, &[(REFLECTION_METHOD, text("ssr"))])) else {
        return;
    };
    assert!(ssr.trace.is_some());
    let probes = shoot(
        &setup,
        with(settings, &[(REFLECTION_METHOD, text("probes"))]),
    )
    .unwrap();
    assert!(probes.trace.is_none());

    // Contact shadows off is the light opting out.
    let lamp = setup.lamp.unwrap();
    let opted_out = Setup {
        lamp: Some(lamp.with_contact_shadows(false)),
        ..setup.clone()
    };
    let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    let off = shoot(&setup, off_settings).unwrap();
    assert!(same_image(&off, &shoot(&opted_out, settings).unwrap()));

    // On, it darkens the floor around the occluders.
    let on = shoot(&setup, settings).unwrap();
    let (on_lum, off_lum) = (roi_lum(&setup, &on), roi_lum(&setup, &off));
    eprintln!("lamp ROI: {on_lum} contact on, {off_lum} off");
    // Measured 0.183 darker (0.246 at LGT-04, 0.208 at LGT-57, 0.190 at LGT-62). At the
    // reference's size the path tracer's floor is 0.161 darker than off, and this
    // 0.197; the path tracer also has light bounced into the shadows, which this lacks.
    assert!(off_lum - on_lum >= 0.181, "{on_lum} {off_lum}");

    // A light without a shadow map traces no contact rays.
    let unmapped = with(settings, &[(MAX_LOCAL_LIGHTS, SettingValue::Int(0))]);
    let unmapped_off = with(unmapped, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    assert!(same_image(
        &shoot(&setup, unmapped).unwrap(),
        &shoot(&setup, unmapped_off).unwrap()
    ));

    // The same for the sun.
    let (sun_setup, sun_settings, _) = contact_sun();
    let sun = sun_setup.sun.unwrap();
    let sun_opted_out = Setup {
        sun: Some(sun.with_contact_shadows(false)),
        ..sun_setup.clone()
    };
    let sun_off = with(
        sun_settings,
        &[(CONTACT_SHADOWS, SettingValue::Bool(false))],
    );
    assert!(same_image(
        &shoot(&sun_setup, sun_off).unwrap(),
        &shoot(&sun_opted_out, sun_settings).unwrap()
    ));
}

#[test]
fn contact_shadows_leave_open_ground_lit_under_jitter() {
    const SIZE: u32 = 96;
    let e = 8f32.to_radians();
    let flat = Setup {
        blocks: vec![contact_scene().blocks[0]],
        sun: Some(LightDesc::directional(
            Vec3::new(0.0, -e.sin(), e.cos()),
            10_000.0,
        )),
        ..contact_scene()
    };
    // The sun travels towards +z, so towards it is -z. Shading normals tilted 10° towards the
    // sun and 5° away (n·l stays positive at 8°): the plane test uses the depth's own facet.
    let tilted = |deg: f32| Setup {
        blocks: Vec::new(),
        tilted_floor: Some(Vec3::new(
            0.0,
            deg.to_radians().cos(),
            -deg.to_radians().sin(),
        )),
        ..flat.clone()
    };
    for (name, setup) in [
        ("flat", flat.clone()),
        ("towards", tilted(10.0)),
        ("away", tilted(-5.0)),
    ] {
        open_ground_ratio(name, &setup, SIZE);
    }
}

/// Asserts contact shadows leave `setup`'s open floor lit under a fixed view jitter.
fn open_ground_ratio(name: &str, setup: &Setup, size: u32) {
    const SIZE: u32 = 96;
    assert_eq!(size, SIZE);
    let settings = with(
        base_settings(),
        &[
            (CONTACT_STEPS, SettingValue::Int(32)),
            (CONTACT_LENGTH, SettingValue::Float(0.5)),
        ],
    );
    let jitter = Some([0.43, -0.31]);
    let Some(on) = run(setup, settings, SIZE, 2, 1, jitter) else {
        return;
    };
    let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    let off = run(setup, off_settings, SIZE, 2, 1, jitter).unwrap();
    let floor: Vec<(u32, u32)> = (0..SIZE * SIZE)
        .map(|i| (i % SIZE, i / SIZE))
        .filter(|&(x, y)| on.depth[on.at(x, y)] > 0.0)
        .collect();
    let ratio = mean_lum(&on, &floor) / mean_lum(&off, &floor);
    eprintln!("{name}: open ground under jitter: contact on / off = {ratio}");
    // Measured 1.000; the bound is that over 1.003, tighter than 0.995.
    assert!(ratio >= 0.997, "{name}: {ratio}");
}

/// A post with a thin sheet hanging 3 cm in front of it, as a hem hangs off a leg.
fn hem_scene(elevation: f32, azimuth: f32) -> Setup {
    let (e, az) = (elevation.to_radians(), azimuth.to_radians());
    let travel = Vec3::new(az.sin() * e.cos(), -e.sin(), -az.cos() * e.cos());
    Setup {
        blocks: vec![
            contact_scene().blocks[0],
            Block::on_ground(0.0, 0.0, Vec3::new(0.3, 1.2, 0.2), plain()),
            Block {
                centre: Vec3::new(0.0, 0.9, 0.13),
                size: Vec3::new(0.4, 0.4, 0.006),
                surface: plain(),
            },
        ],
        sun: Some(LightDesc::directional(travel, 10_000.0)),
        eye: Vec3::new(0.3, 1.0, 1.8),
        target: Vec3::new(0.0, 0.55, 0.0),
        fov: 0.8,
        ..contact_scene()
    }
}

/// How much single pixels stand out of `visible`: each pixel's difference from the nearest of
/// at least three of its four neighbours, summed. An edge adds nothing; a dot adds its depth.
fn speckle(visible: &[f32], size: u32) -> f32 {
    let w = size as usize;
    let mut sum = 0.0;
    for y in 1..w - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let mut d = [i - 1, i + 1, i - w, i + w].map(|n| visible[n] - visible[i]);
            d.sort_by(f32::total_cmp);
            sum += d[1].max(-d[2]).max(0.0);
        }
    }
    sum
}

/// How much of `setup`'s sunlight each pixel gets, with contact shadows and without.
fn sun_visibility(setup: &Setup, size: u32) -> Option<[Vec<f32>; 2]> {
    let settings = base_settings();
    let on = run(setup, settings, size, 1, 1, None)?;
    let off = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    let off = run(setup, off, size, 1, 1, None)?;
    let mut unshadowed = setup.clone();
    unshadowed.sun = setup.sun.map(|sun| sun.with_shadows(false));
    let lit = run(&unshadowed, settings, size, 1, 1, None)?;
    let visible = |shot: &Shot| -> Vec<f32> {
        let ratio = |(c, lit): (&[f32; 3], &[f32; 3])| match lit[0] > 1.0 {
            true => c[0] / lit[0],
            false => 1.0,
        };
        shot.hdr.iter().zip(&lit.hdr).map(ratio).collect()
    };
    Some([visible(&on), visible(&off)])
}

/// The lone dark pixels contact shadows add to `setup`'s sunlight.
fn added_speckle(name: &str, setup: &Setup, size: u32) -> Option<f32> {
    let [on, off] = sun_visibility(setup, size)?.map(|visible| speckle(&visible, size));
    eprintln!("{name}: speckle {on:.1} with contact shadows, {off:.1} without");
    Some(on - off)
}

/// LGT-57: a sheet a pixel or two thin along the ray is hit by some rays' steps and missed by
/// their neighbours', which drew dotted lines along hems under a low sun. The march darkens by
/// how long the ray runs behind a surface, so contact shadows add next to no lone dark pixels.
#[test]
fn contact_shadows_draw_no_dots_around_thin_sheets() {
    for (elevation, azimuth) in [(12.0, 60.0), (20.0, -40.0)] {
        let name = format!("sun {elevation}° up");
        let Some(added) = added_speckle(&name, &hem_scene(elevation, azimuth), 384) else {
            return;
        };
        // Measured on lavapipe: -0.5 and -0.3 added; 17.4 and 6.4 before LGT-57.
        assert!(added <= 4.0, "{name}: {added}");
    }
}

/// A walking shoe with its heel up, in slices, on a leg, filmed from behind as a follow camera
/// would. The view is as many pixels a metre as a 1080p picture from 3 m.
fn raised_shoe_scene(elevation: f32, azimuth: f32, lift: f32) -> Setup {
    let (e, az) = (elevation.to_radians(), azimuth.to_radians());
    let travel = Vec3::new(az.sin() * e.cos(), -e.sin(), -az.cos() * e.cos());
    let mut blocks = vec![contact_scene().blocks[0]];
    // Toe just off the ground at z = -0.14, heel `lift` metres higher at z = 0.14.
    for i in 0..14 {
        let along = i as f32 / 13.0;
        blocks.push(Block {
            centre: Vec3::new(0.0, 0.035 + lift * along, 0.28 * along - 0.14),
            size: Vec3::new(0.09, 0.06, 0.022),
            surface: plain(),
        });
    }
    blocks.push(Block {
        centre: Vec3::new(0.0, 0.5, 0.1),
        size: Vec3::new(0.1, 0.6, 0.1),
        surface: plain(),
    });
    Setup {
        blocks,
        sun: Some(LightDesc::directional(travel, 10_000.0)),
        eye: Vec3::new(0.4, 1.5, 2.8),
        target: Vec3::new(0.0, 0.1, 0.0),
        fov: 0.22,
        ..contact_scene()
    }
}

/// LGT-62: the ground beside a raised shoe's shadow, whose rays pass behind the shoe for less
/// than a step: some steps landed there and their neighbours' did not, a patch of dots.
#[test]
fn contact_shadows_draw_no_dots_behind_a_raised_shoe() {
    // Measured on lavapipe: 0.0 each (16.7 in the last before LGT-63); 30.2, 10.8 and 133.9 on
    // LGT-57's march.
    for (elevation, azimuth, lift, bound) in [
        (14.0, 120.0, 0.14, 4.0),
        (8.0, -60.0, 0.14, 4.0),
        (8.0, 120.0, 0.07, 4.0),
    ] {
        let name = format!("sun {elevation}° up at {azimuth}°, heel {lift} m up");
        let setup = raised_shoe_scene(elevation, azimuth, lift);
        let Some(added) = added_speckle(&name, &setup, 256) else {
            return;
        };
        assert!(added <= bound, "{name}: {added}");
    }
}

/// The raised shoe with a sole that bends at the ball and narrows at heel and toe, and the other
/// foot flat on the ground ahead of it.
fn bent_shoe_scene(elevation: f32, azimuth: f32, lift: f32) -> Setup {
    const SLICES: u32 = 56;
    let mut setup = raised_shoe_scene(elevation, azimuth, lift);
    let leg = *setup.blocks.last().unwrap();
    setup.blocks.truncate(1);
    for i in 0..SLICES {
        let along = i as f32 / (SLICES - 1) as f32;
        let up = lift * (along - 0.25).max(0.0) / 0.75;
        let width = 0.09 - 0.05 * (2.0 * along - 1.0).powi(4);
        setup.blocks.push(Block {
            centre: Vec3::new(0.0, 0.035 + up, 0.28 * along - 0.14),
            size: Vec3::new(width, 0.06, 0.28 / SLICES as f32 + 0.0005),
            surface: plain(),
        });
    }
    setup.blocks.extend([
        leg,
        Block::on_ground(-0.2, -0.35, Vec3::new(0.09, 0.08, 0.28), plain()),
        Block {
            centre: Vec3::new(-0.2, 0.5, -0.28),
            size: Vec3::new(0.1, 0.84, 0.1),
            surface: plain(),
        },
    ]);
    setup
}

/// LGT-63: lit ground whose rays pass about as far behind the shoe as a surface was assumed to
/// be deep: some samples counted as behind it and their neighbours as past it, which drew dashed
/// lines and dots.
#[test]
fn contact_shadows_draw_no_lines_where_light_passes_behind_a_shoe() {
    // Measured on lavapipe: 0.0 each (0.0, 1.5 and 5.4 before LGT-64); 28.2, 17.4 and 11.0
    // before LGT-63.
    for (elevation, azimuth, lift) in [
        (6.0, -50.0, 0.05),
        (16.0, -100.0, 0.12),
        (10.0, -50.0, 0.05),
    ] {
        let name = format!("bent shoe, sun {elevation}° up at {azimuth}°, heel {lift} m up");
        let setup = bent_shoe_scene(elevation, azimuth, lift);
        let Some(added) = added_speckle(&name, &setup, 256) else {
            return;
        };
        assert!(added <= 2.0, "{name}: {added}");
    }
}

/// LGT-64: the strip of light between a raised shoe and its shadow stays whole. The shadow map is
/// right there, a hand from the shoe, and what contact shadows darkened was a guess at how far the
/// shoe reaches behind what the screen shows.
#[test]
fn contact_shadows_leave_the_light_behind_a_raised_shoe() {
    // Measured on lavapipe, in fully dark pixels: 0.0 each; 14.9 and 15.9 before.
    for azimuth in [50.0, -50.0] {
        let setup = bent_shoe_scene(10.0, azimuth, 0.05);
        let Some([on, off]) = sun_visibility(&setup, 256) else {
            return;
        };
        let lit = on.iter().zip(&off).filter(|(_, off)| **off > 0.99);
        let darkened: f32 = lit.map(|(on, off)| off - on).sum();
        eprintln!("light behind a shoe, sun at {azimuth}°: {darkened:.1} pixels darkened");
        assert!(darkened <= 2.0, "{azimuth}: {darkened}");
    }
}

/// POST-30: the resolve stores only what a half float holds. A floor lit far past 65504 nits
/// (a sunlit specular core on the 3D web smoke) is stored as 65504, not as +Inf as SwiftShader
/// stores an over-range half, in both the lit HDR and the GI source the reflection and GI
/// filters read; so nothing over-range or non-finite comes back through the next frame's
/// indirect light, and every channel keeps its order.
#[test]
fn the_resolve_stores_only_what_a_half_float_holds() {
    let setup = Setup {
        // 2e7 lux straight down on a 0.5 grey floor: about 3.2 million nits.
        sun: Some(LightDesc::directional(Vec3::new(0.0, -1.0, 0.0), 2.0e7)),
        eye: Vec3::new(0.0, 3.0, 0.5),
        ..contact_scene()
    };
    let Some(mut rig) = Rig::new(&setup, base_settings(), 32, None) else {
        return;
    };
    for _ in 0..4 {
        rig.render();
    }
    for name in [euc_lighting::LIT_HDR, euc_lighting::GI_SOURCE] {
        let texels = rig.read(name).expect(name);
        let mut at_top = 0;
        for (i, c) in texels.iter().enumerate() {
            for v in &c[..3] {
                assert!(
                    v.is_finite() && v.abs() <= 65504.0,
                    "{name}: texel {i} holds {c:?}"
                );
            }
            at_top += usize::from(c[..3].contains(&65504.0));
        }
        assert!(
            at_top > texels.len() / 4,
            "{name}: only {at_top} texels at 65504"
        );
    }
}

/// POST-30, pinned to the cause: the resolve's store rule itself, on the GPU. lavapipe already
/// stores an over-range half as 65504, so the test above cannot fail there; this one runs the
/// rule on a storage buffer of f32s, where +Inf and NaN survive, and checks each comes out as a
/// value a half float holds: NaN as 0, an infinity or anything past 65504 as 65504 with its
/// sign, the rest unchanged. The resolve's source must start with it and return through it.
#[test]
fn the_resolve_store_rule_sends_inf_and_nan_to_halves() {
    use euc_rhi::{
        BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
        BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
        ShaderLibrary, ShaderStages,
    };
    let shaders = euc_lighting::shaders::RESOLVE_WGSL;
    assert!(shaders.contains("return ResolveOut(lit_store(sky), lit_store(sky));"));
    assert!(shaders.contains(
        "return ResolveOut(lit_store(vec4<f32>(hdr, 1.0)), lit_store(vec4<f32>(gi, 1.0)));"
    ));
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let values = [
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        1.0e7,
        65504.0,
        65519.0,
        1234.5,
        0.0,
        -2.0,
        f32::MAX,
    ];
    let want = [
        65504.0, -65504.0, 0.0, 65504.0, 65504.0, 65504.0, 1234.5, 0.0, -2.0, 65504.0,
    ];
    let source = format!(
        "{}
@group(0) @binding(0) var<storage, read_write> data: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    data[id.x] = lit_store(data[id.x]);
}}
",
        euc_lighting::shaders::LIT_STORE_WGSL
    );
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "lit store",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "lit store".into(),
            shader: library.stage(&source, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|v| [*v, *v, *v, 1.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    let size = bytes.len() as u64;
    let data = device
        .create_buffer_init(
            &BufferDesc::new(
                "lit store data",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
            ),
            &bytes,
        )
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "lit store",
            layout,
            vec![BindingResource::buffer(data)],
        ))
        .unwrap();
    device.submit_with("lit store", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("lit store"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(values.len() as u32, 1, 1);
        encoder.end_compute_pass();
    });
    let out: Vec<f32> = device
        .read_buffer(data, 0, size)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    for (i, (v, w)) in values.iter().zip(want).enumerate() {
        let got = &out[i * 4..i * 4 + 4];
        assert_eq!(got, [w, w, w, 1.0], "{v}: {got:?}");
    }
}
