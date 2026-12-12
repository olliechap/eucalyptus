//! The sixth round of feedback (ISO-43 to ISO-46): a shadow tint of its own for the ground, a
//! camera clamp with overscan or on the centre only, a frame grade without lights, and a PNG of
//! any RGBA8 buffer. The GPU's matches are in `gpu/round5_tests.rs`, beside their harness.

use euc_math::{Vec2, Vec3};

use crate::round5_shading_tests::{
    bx, finished, graded, grey_palette, low_west_sun, proj, tinted_scene, CAST, H, NIGHT_ADD,
    NIGHT_MUL, W,
};
use crate::tests::STRICT;
use crate::{
    IsoCamera, IsoFrame, IsoLights, IsoProjection, IsoShading, Paint, SceneGrade, ShadowPass,
    ShadowReceivers, ShadowTint, Sun, Texel, GROUND_NORMAL_Z,
};

// ---------------------------------------------------------------- ISO-43

const RAMPS: [f32; 3] = [0.8, 0.7, 1.1];
const GROUND: [f32; 3] = [0.9, 0.85, 1.2];

/// A ramp floor (box tops: up-facing, not from the ground pass) under a ramp tower and a flat
/// crate, shadowed under a low sun from the west, then shaded with `sun`.
fn ramp_floor_scene(sun: &Sun) -> IsoFrame {
    let draws = vec![
        bx(
            Vec3::new(0.0, 0.0, -0.25),
            Vec3::new(6.0, 6.0, 0.25),
            Paint::Ramp(0),
        ),
        bx(
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.5, 0.5, 1.0),
            Paint::Ramp(0),
        ),
        bx(
            Vec3::new(2.4, 1.6, 0.3),
            Vec3::new(0.3, 0.3, 0.3),
            Paint::Flat([90, 60, 40, 255]),
        ),
    ];
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    frame.shadows_with(&proj(), sun, &draws, &ShadowPass::new(ShadowReceivers::All));
    frame.shade(&proj(), &grey_palette(), sun, &IsoShading::default());
    frame
}

#[test]
fn a_ground_tint_takes_ground_texels_only() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let scenes: [fn(&Sun) -> IsoFrame; 2] = [tinted_scene, ramp_floor_scene];
    let (mut flat_ground, mut ramp_ground, mut other) = (0, 0, 0);
    for scene in scenes {
        let plain = scene(&low_west_sun());
        for tint in [
            ShadowTint::new(CAST).with_ground(GROUND),
            ShadowTint::new(CAST).with_ramps(RAMPS).with_ground(GROUND),
        ] {
            let tinted = scene(&low_west_sun().with_tint(tint));
            for (a, b) in plain.texels().iter().zip(tinted.texels()) {
                assert_eq!(a.shadowed, b.shadowed);
                let want = if !a.shadowed || a.is_empty() {
                    a.color
                } else if ShadowTint::is_ground(a) {
                    if a.ramp().is_some() {
                        ramp_ground += 1;
                    } else {
                        flat_ground += 1;
                    }
                    crate::shade::tinted(a.color, GROUND)
                } else {
                    other += 1;
                    match (a.ramp(), tint.ramps) {
                        (Some(_), Some(r)) => crate::shade::tinted(a.color, r),
                        (Some(_), None) => a.color,
                        (None, _) => crate::shade::tinted(a.color, CAST),
                    }
                };
                assert_eq!(b.color, want);
            }
        }
    }
    assert!(flat_ground > 100, "{flat_ground}");
    assert!(ramp_ground > 100, "{ramp_ground}");
    assert!(other > 10, "{other}");
}

#[test]
fn without_a_ground_tint_nothing_changes() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let tint = ShadowTint::new(CAST).with_ramps(RAMPS);
    assert_eq!(tint.ground, None);
    let literal = ShadowTint {
        flat: CAST,
        ramps: Some(RAMPS),
        ground: None,
    };
    assert_eq!(tint, literal);
    // Ground takes `flat` and `ramps`, as before ISO-43.
    let frame = ramp_floor_scene(&low_west_sun().with_tint(tint));
    let plain = ramp_floor_scene(&low_west_sun());
    let mut ground = 0;
    for (a, b) in plain.texels().iter().zip(frame.texels()) {
        if a.shadowed && a.ramp().is_some() && ShadowTint::is_ground(a) {
            ground += 1;
            assert_eq!(b.color, crate::shade::tinted(a.color, RAMPS));
        }
    }
    assert!(ground > 100, "{ground}");
}

#[test]
fn is_ground_reads_the_flag_and_the_normal() {
    let t = |normal: [i8; 3], flags: u8| Texel {
        normal,
        flags,
        paint: Texel::FLAT_PAINT,
        ..Texel::EMPTY
    };
    assert!(ShadowTint::is_ground(&t([0, 0, 127], 0)));
    assert!(ShadowTint::is_ground(&t([0, 50, GROUND_NORMAL_Z], 0)));
    assert!(!ShadowTint::is_ground(&t([0, 60, GROUND_NORMAL_Z - 1], 0)));
    assert!(!ShadowTint::is_ground(&t([127, 0, 0], 0)));
    assert!(!ShadowTint::is_ground(&t([0, 0, 0], 0)));
    // The ground pass's texels count whatever their normal.
    assert!(ShadowTint::is_ground(&t([0, 0, 0], Texel::GROUND)));
}

// ---------------------------------------------------------------- ISO-44

fn camera() -> IsoCamera {
    IsoCamera::new(IsoProjection::dimetric_2to1(16.0), Vec2::new(320.0, 180.0))
}

fn corners(cam: &IsoCamera) -> [Vec2; 4] {
    let proj = cam.view_projection();
    [
        Vec2::new(0.0, 0.0),
        Vec2::new(320.0, 0.0),
        Vec2::new(0.0, 180.0),
        Vec2::new(320.0, 180.0),
    ]
    .map(|c| proj.screen_to_plane(c, 0.0))
}

fn walk(i: usize) -> Vec3 {
    let t = i as f32 / 200.0 * std::f32::consts::TAU;
    Vec3::new(20.0 + 30.0 * t.cos(), 15.0 + 25.0 * t.sin(), 0.0)
}

#[test]
fn overscan_lets_the_corners_pass_the_edge_by_the_margin() {
    use crate::ClampMode;
    let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 30.0));
    let o = 3.0;
    // A pixel of slack for the whole-pixel origin.
    let slack = 2.0 / 16.0;
    let mut cam = camera();
    let mut past = 0.0f32;
    for i in 0..200 {
        cam.look_at_px(cam.target_px(walk(i)));
        cam.clamp_to_ground_with(lo, hi, 0.0, ClampMode::Corners { overscan_m: o });
        for g in corners(&cam) {
            assert!(
                g.x >= lo.x - o - slack
                    && g.x <= hi.x + o + slack
                    && g.y >= lo.y - o - slack
                    && g.y <= hi.y + o + slack,
                "{i}: {g:?}"
            );
            past = past
                .max(lo.x - g.x)
                .max(g.x - hi.x)
                .max(lo.y - g.y)
                .max(g.y - hi.y);
        }
    }
    // The walk goes past every edge, so some corner reaches the margin.
    assert!(past > o - 0.5, "{past}");
}

#[test]
fn no_overscan_is_the_old_clamp() {
    use crate::ClampMode;
    let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 30.0));
    let (mut old, mut new, mut bad) = (camera(), camera(), camera());
    for i in 0..200 {
        for cam in [&mut old, &mut new, &mut bad] {
            cam.look_at_px(cam.target_px(walk(i)));
        }
        old.clamp_to_ground(lo, hi, 0.0);
        new.clamp_to_ground_with(lo, hi, 0.0, ClampMode::Corners { overscan_m: 0.0 });
        // An overscan that is not positive and finite counts as 0.
        let overscan_m = [f32::NAN, -2.0, f32::INFINITY][i % 3];
        bad.clamp_to_ground_with(lo, hi, 0.0, ClampMode::Corners { overscan_m });
        assert_eq!(old.center_px, new.center_px, "{i}");
        assert_eq!(old.center_px, bad.center_px, "{i}");
    }
}

#[test]
fn a_small_map_is_followed_with_overscan_or_on_the_centre() {
    use crate::ClampMode;
    // A map far smaller than the view's ground footprint (about 20 by 20 metres).
    let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(4.0, 3.0));
    let centre_of = |cam: &IsoCamera| {
        cam.view_projection()
            .screen_to_plane(Vec2::new(160.0, 90.0), 0.0)
    };
    let at = |mode: ClampMode, target: Vec3| {
        let mut cam = camera();
        cam.look_at_px(cam.target_px(target));
        cam.clamp_to_ground_with(lo, hi, 0.0, mode);
        centre_of(&cam)
    };
    // The plain clamp centres the map whatever the target.
    let still = ClampMode::Corners { overscan_m: 0.0 };
    let (a, b) = (
        at(still, Vec3::new(0.5, 0.5, 0.0)),
        at(still, Vec3::new(3.5, 2.5, 0.0)),
    );
    assert!((a - b).length() < 0.2, "{a:?} {b:?}");
    // With room to spare the view follows the target across the map.
    for mode in [ClampMode::Corners { overscan_m: 20.0 }, ClampMode::Centre] {
        for target in [Vec3::new(0.5, 0.5, 0.0), Vec3::new(3.5, 2.5, 0.0)] {
            let c = at(mode, target);
            assert!(
                (c - Vec2::new(target.x, target.y)).length() < 0.2,
                "{mode:?}: {c:?}"
            );
        }
    }
    // The centre mode stops the view's centre at the map's edge, however far the target goes.
    let c = at(ClampMode::Centre, Vec3::new(30.0, -8.0, 0.0));
    assert!((c - Vec2::new(4.0, 0.0)).length() < 0.2, "{c:?}");
}

// ---------------------------------------------------------------- ISO-45

#[test]
fn a_frame_grade_is_the_light_pass_without_lights() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let keep = Paint::Ramp(1).code();
    for grade in [
        SceneGrade::new(NIGHT_MUL, NIGHT_ADD),
        SceneGrade::new(NIGHT_MUL, NIGHT_ADD).keeping([keep]),
        SceneGrade::new([1.2, f32::NAN, 0.5], [-20.0, 300.0, f32::INFINITY]),
    ] {
        let mut lit = finished();
        lit.light(&proj(), &IsoLights::default().with_grade(grade.clone()));
        let mut graded_frame = finished();
        graded_frame.grade(&grade);
        assert_eq!(lit.texels(), graded_frame.texels(), "{grade:?}");
    }
}

#[test]
fn a_frame_grade_keeps_its_paints() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let before = finished();
    let keep = Paint::Ramp(1).code();
    let mut after = finished();
    after.grade(&SceneGrade::new(NIGHT_MUL, NIGHT_ADD).keeping([keep]));
    let (mut kept, mut changed) = (0, 0);
    for (a, b) in before.texels().iter().zip(after.texels()) {
        if a.is_empty() {
            assert_eq!(a, b);
        } else if a.paint == keep {
            kept += 1;
            assert_eq!(a.color, b.color);
        } else {
            changed += 1;
            assert_eq!(b.color, graded(a.color));
        }
    }
    assert!(kept > 50 && changed > 1000, "{kept} {changed}");
    // An identity grade changes nothing, and nor does a grade of an empty frame.
    let mut same = finished();
    same.grade(&SceneGrade::new([1.0; 3], [0.0; 3]));
    assert_eq!(same.texels(), before.texels());
    IsoFrame::new(0, 0).grade(&SceneGrade::new(NIGHT_MUL, NIGHT_ADD));
}

// ---------------------------------------------------------------- ISO-46

#[cfg(feature = "png")]
#[test]
fn encode_round_trips_any_buffer_and_scales() {
    use crate::png::encode;
    // A 3 by 2 picture of distinct pixels.
    let rgba: Vec<u8> = (0..6u8)
        .flat_map(|i| [i * 40, 255 - i * 40, i * 7, 128 + i])
        .collect();
    for (k, side) in [(0u32, 1u32), (1, 1), (3, 3), (99, crate::png::MAX_SCALE)] {
        let png = encode(&rgba, 3, 2, k).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (3 * side, 2 * side), "{k}");
        for (x, y, px) in img.enumerate_pixels() {
            let i = ((y / side) * 3 + x / side) as usize * 4;
            assert_eq!(px.0, rgba[i..i + 4], "{k} {x} {y}");
        }
    }
}

#[cfg(feature = "png")]
#[test]
fn encode_refuses_empty_and_mismatched_buffers() {
    use crate::png::{encode, PngError};
    assert_eq!(encode(&[], 0, 0, 1), Err(PngError::Empty));
    assert_eq!(encode(&[0; 4], 0, 1, 1), Err(PngError::Empty));
    assert_eq!(encode(&[0; 4], 1, 0, 2), Err(PngError::Empty));
    assert_eq!(
        encode(&[0; 7], 1, 2, 1),
        Err(PngError::Length {
            expected: 8,
            actual: 7
        })
    );
    assert_eq!(
        encode(&[0; 12], 1, 2, 1),
        Err(PngError::Length {
            expected: 8,
            actual: 12
        })
    );
    // A size whose byte count does not fit in memory.
    assert_eq!(encode(&[], u32::MAX, u32::MAX, 1), Err(PngError::TooLarge));
    // A scale whose size does not fit in PNG's 32 bits.
    assert_eq!(
        encode(&[0; 4], u32::MAX / 2, 1, 1).map(|_| ()),
        Err(PngError::Length {
            expected: (u32::MAX / 2) as usize * 4,
            actual: 4
        })
    );
    assert!(!PngError::Empty.to_string().is_empty());
}

#[cfg(feature = "png")]
#[test]
fn a_frames_png_goes_through_encode() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut frame = finished();
    frame.set_paper([255, 255, 255, 255]);
    let rgba = frame.rgba().to_vec();
    assert_eq!(frame.to_png(2), crate::png::encode(&rgba, W, H, 2).unwrap());
    // An empty frame is one pixel of paper.
    let mut empty = IsoFrame::new(0, 0);
    empty.set_paper([1, 2, 3, 4]);
    let img = image::load_from_memory(&empty.to_png(4))
        .unwrap()
        .to_rgba8();
    assert_eq!((img.width(), img.height()), (1, 1));
    assert_eq!(img.get_pixel(0, 0).0, [1, 2, 3, 4]);
}
