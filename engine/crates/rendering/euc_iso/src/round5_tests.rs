//! The fifth round of feedback (ISO-26 to ISO-29): dither amount and ramp finishes, ramp
//! recipes, and scaled draws. Reduced motion is in `bake_tests.rs` and the baked offset in
//! `round4_tests.rs`, beside the helpers they share.

use euc_math::{Vec2, Vec3};
use euc_reflect::settings::SettingValue;

use crate::frame_tests::hash;
use crate::tests::STRICT;
use crate::{
    dither_threshold, Draw, IsoFrame, IsoImage, IsoProjection, IsoShading, Paint, Palette, Prim,
    Ramp, RampStep, Sun, DITHER_AMOUNT,
};

const GREYS: [[u8; 4]; 5] = [
    [20, 20, 20, 255],
    [70, 70, 70, 255],
    [120, 120, 120, 255],
    [170, 170, 170, 255],
    [220, 220, 220, 255],
];

fn grey_ramp() -> Ramp {
    Ramp::new(GREYS.to_vec()).unwrap()
}

fn floor(id: u16) -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, -0.5),
            half: Vec3::new(30.0, 30.0, 0.5),
            yaw: 0.0,
        },
        Paint::Ramp(id),
    )
}

fn top_down() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(16.0, 16.0),
        ..IsoProjection::top_down(4.0)
    }
}

/// A 32 × 32 floor of `ramp` lit to `level` (the sun to the side, so the level is the
/// ambient), shaded with `shading`: the count of each step's colour.
fn steps_on_a_floor(ramp: Ramp, level: f32, shading: IsoShading) -> [usize; 5] {
    let sun = Sun {
        direction: Vec3::new(1.0, 0.0, 0.0),
        ambient: level,
        ..Sun::default()
    };
    let mut palette = Palette::default();
    let id = palette.add(ramp);
    let proj = top_down();
    let mut frame = IsoFrame::new(32, 32);
    frame.draw(&proj, &[floor(id)]);
    frame.shade(&proj, &palette, &sun, &shading);
    let mut counts = [0; 5];
    for t in frame.texels() {
        let i = GREYS
            .iter()
            .position(|c| *c == t.color)
            .expect("a ramp colour");
        counts[i] += 1;
    }
    counts
}

fn with_amount(amount: f32) -> IsoShading {
    IsoShading {
        dither_amount: amount,
        ..IsoShading::default()
    }
}

#[test]
fn dither_threshold_narrows_round_the_midpoint() {
    assert_eq!(dither_threshold(0.1, 1.0), Some(0.1));
    assert_eq!(dither_threshold(0.1, 3.0), Some(0.1));
    assert_eq!(dither_threshold(0.1, 0.5), Some(0.3));
    assert_eq!(dither_threshold(0.9, 0.5), Some(0.7));
    assert_eq!(dither_threshold(0.1, 0.0), None);
    assert_eq!(dither_threshold(0.1, -1.0), None);
    assert_eq!(dither_threshold(0.1, f32::NAN), None);
    assert_eq!(dither_threshold(0.1, f32::INFINITY), None);
}

#[test]
fn amount_one_is_the_full_dither() {
    // 0.6 of light is 2.4 steps of 5: 6 of every 16 pixels take the upper step, as ISO-03's
    // dither_off_shows_hard_bands counts.
    let counts = steps_on_a_floor(grey_ramp(), 0.6, IsoShading::default());
    assert_eq!(counts, [0, 0, 1024 - 384, 384, 0]);
    assert_eq!(counts, steps_on_a_floor(grey_ramp(), 0.6, with_amount(1.0)));
}

#[test]
fn amount_zero_picks_what_dither_off_picks() {
    for level in [0.1, 0.3, 0.6, 0.62, 0.9] {
        let off = steps_on_a_floor(
            grey_ramp(),
            level,
            IsoShading {
                dither: false,
                ..IsoShading::default()
            },
        );
        assert_eq!(steps_on_a_floor(grey_ramp(), level, with_amount(0.0)), off);
    }
}

#[test]
fn amount_narrows_the_band() {
    // 0.4 of the way to the next step: thresholds 0.5 + (t − 0.5) × amount under 0.4.
    let upper = |amount: f32| steps_on_a_floor(grey_ramp(), 0.6, with_amount(amount))[3];
    assert_eq!(upper(1.0), 1024 * 6 / 16);
    assert_eq!(upper(0.5), 1024 * 5 / 16);
    assert_eq!(upper(0.2), 0);
}

#[test]
fn a_ramps_amount_wins_over_the_scene() {
    let own = steps_on_a_floor(grey_ramp().with_dither(0.5), 0.6, with_amount(1.0));
    assert_eq!(own, steps_on_a_floor(grey_ramp(), 0.6, with_amount(0.5)));
    // With the scene's dither off, a ramp's own amount does not turn it on.
    let off = IsoShading {
        dither: false,
        ..IsoShading::default()
    };
    assert_eq!(
        steps_on_a_floor(grey_ramp().with_dither(1.0), 0.6, off),
        steps_on_a_floor(grey_ramp(), 0.6, off)
    );
    assert_eq!(grey_ramp().with_dither(f32::NAN).dither(), None);
    assert_eq!(grey_ramp().with_dither(4.0).dither(), Some(1.0));
}

#[test]
fn solid_never_takes_the_lowest_step() {
    let solid = grey_ramp().solid();
    assert_eq!((solid.dither(), solid.lowest_step()), (Some(0.0), 1));
    // In full shadow a plain ramp takes the darkest step; a solid one the next.
    assert_eq!(
        steps_on_a_floor(grey_ramp(), 0.0, IsoShading::default())[0],
        1024
    );
    assert_eq!(
        steps_on_a_floor(solid.clone(), 0.0, IsoShading::default())[1],
        1024
    );
    // Lit, it is undithered: one step.
    let lit = steps_on_a_floor(solid, 0.6, IsoShading::default());
    assert_eq!(lit, [0, 0, 1024, 0, 0]);
    // The lowest step is clamped to the top step.
    assert_eq!(grey_ramp().with_lowest_step(99).lowest_step(), 4);
    assert_eq!(grey_ramp().with_lowest_step(99).pick(0.0, None), GREYS[4]);
}

#[test]
fn iso_dither_amount_applies() {
    let mut s = IsoShading::default();
    assert_eq!(s.dither_amount, 1.0);
    assert!(s.apply_setting(DITHER_AMOUNT, &SettingValue::Float(0.7)));
    assert!((s.dither_amount - 0.7).abs() < 1e-6);
    assert!(s.apply_setting(DITHER_AMOUNT, &SettingValue::Float(5.0)));
    assert_eq!(s.dither_amount, 1.0);
    assert!(s.apply_setting(DITHER_AMOUNT, &SettingValue::Int(0)));
    assert_eq!(s.dither_amount, 0.0);
    assert!(!s.apply_setting(DITHER_AMOUNT, &SettingValue::Bool(true)));
    assert!(!s.apply_setting(DITHER_AMOUNT, &SettingValue::Float(f64::NAN)));
}

#[test]
fn a_recipe_step_scales_then_mixes() {
    let shadow = [46, 38, 84, 255];
    let light = [255, 232, 180, 255];
    let recipe = [
        RampStep::new(0.40, shadow, 0.34),
        RampStep::new(0.62, shadow, 0.18),
        RampStep::new(0.84, shadow, 0.05),
        RampStep::new(1.0, shadow, 0.0),
        RampStep::new(1.10, light, 0.22),
    ];
    let base = [100, 150, 200, 200];
    let ramp = Ramp::from_recipe(base, &recipe).unwrap();
    // By hand: 100 × 0.4 = 40, + (46 − 40) × 0.34 = 42.04 → 42; 150 × 0.4 = 60 → 60 + (38 −
    // 60) × 0.34 = 52.52 → 53; 200 × 0.4 = 80 → 80 + (84 − 80) × 0.34 = 81.36 → 81. The last:
    // 110 + (255 − 110) × 0.22 = 141.9 → 142; 165 + 67 × 0.22 = 179.74 → 180; 220 + (180 −
    // 220) × 0.22 = 211.2 → 211.
    assert_eq!(ramp.steps()[0], [42, 53, 81, 200]);
    assert_eq!(ramp.steps()[3], [100, 150, 200, 200]);
    assert_eq!(ramp.steps()[4], [142, 180, 211, 200]);
    assert_eq!(ramp.steps().len(), 5);
    // Bytes clamp.
    assert_eq!(
        RampStep::new(3.0, shadow, 0.0).apply(base),
        [255, 255, 255, 200]
    );
}

#[test]
fn a_recipe_of_scale_one_and_no_mix_is_the_base() {
    let base = [12, 34, 56, 255];
    let ramp = Ramp::from_recipe(base, &[RampStep::new(1.0, [0, 0, 0, 255], 0.0)]).unwrap();
    assert_eq!(ramp.steps(), &[base]);
    // Values that are not finite count as a scale of 1 and no mix.
    let odd = RampStep::new(f32::NAN, [0, 0, 0, 255], f32::INFINITY);
    assert_eq!(odd.apply(base), base);
}

#[test]
fn an_empty_or_long_recipe_is_none() {
    let step = RampStep::new(1.0, [0; 4], 0.0);
    assert!(Ramp::from_recipe([1, 2, 3, 255], &[]).is_none());
    assert!(Ramp::from_recipe([1, 2, 3, 255], &[step; 17]).is_none());
    assert!(Ramp::from_recipe([1, 2, 3, 255], &[step; 16]).is_some());
}

fn figure() -> Vec<Draw<'static>> {
    vec![
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, 0.3),
                half: Vec3::new(0.3, 0.2, 0.3),
                yaw: 0.4,
            },
            Paint::Ramp(0),
        )
        .with_anchor(Vec2::new(0.5, 0.5)),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(0.0, 0.0, 0.9),
                radius: 0.25,
            },
            Paint::Flat([200, 100, 50, 255]),
        ),
        Draw::new(
            Prim::Capsule {
                a: Vec3::new(0.3, 0.0, 0.2),
                b: Vec3::new(0.3, 0.0, 0.7),
                radius: 0.08,
            },
            Paint::Ramp(0),
        ),
        Draw::new(
            Prim::Cylinder {
                base: Vec3::new(-0.4, 0.0, 0.0),
                radius: 0.1,
                height: 0.5,
            },
            Paint::Ramp(0),
        ),
        Draw::new(
            Prim::Roof {
                base: Vec3::new(0.0, 0.0, 1.2),
                half: Vec2::new(0.3, 0.2),
                height: 0.3,
                yaw: 0.0,
            },
            Paint::Ramp(0),
        ),
    ]
}

fn drawn(draws: &[Draw<'_>]) -> IsoFrame {
    let proj = IsoProjection {
        origin: Vec2::new(64.0, 80.0),
        ..IsoProjection::dimetric_2to1(24.0)
    };
    let mut frame = IsoFrame::new(128, 128);
    frame.draw(&proj, draws);
    frame
}

#[test]
fn scaling_by_one_changes_nothing() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let pivot = Vec3::new(0.2, -0.1, 0.0);
    let scaled: Vec<Draw<'_>> = figure()
        .into_iter()
        .map(|d| d.scaled_about(pivot, 1.0))
        .collect();
    assert_eq!(scaled, figure());
    assert_eq!(hash(&drawn(&scaled)), hash(&drawn(&figure())));
}

#[test]
fn a_box_scaled_about_its_base_keeps_its_base() {
    let d = figure()[0].scaled_about(Vec3::new(0.0, 0.0, 0.0), 2.0);
    let Prim::Box { center, half, yaw } = d.prim else {
        panic!("a box")
    };
    assert_eq!(
        (center, half, yaw),
        (Vec3::new(0.0, 0.0, 0.6), Vec3::new(0.6, 0.4, 0.6), 0.4)
    );
    // Its bottom stays on the ground, and the anchor moves with the pivot.
    assert_eq!(center.z - half.z, 0.0);
    assert_eq!(d.anchor, Some(Vec2::new(1.0, 1.0)));
    assert_eq!(d.paint, Paint::Ramp(0));
}

#[test]
fn scaled_draws_cover_the_scaled_area() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let sphere = |k: f32| {
        let d = Draw::new(
            Prim::Sphere {
                center: Vec3::new(0.0, 0.0, 0.5),
                radius: 0.5,
            },
            Paint::Flat([255; 4]),
        )
        .scaled_about(Vec3::ZERO, k);
        drawn(&[d])
            .texels()
            .iter()
            .filter(|t| !t.is_empty())
            .count() as f32
    };
    let ratio = sphere(2.0) / sphere(1.0);
    assert!((3.6..4.4).contains(&ratio), "{ratio}");
}

#[test]
fn a_sprite_moves_but_keeps_its_size() {
    let image = IsoImage::new(4, 6, [255u8, 0, 0, 255].repeat(24)).unwrap();
    let d = Draw::new(
        Prim::Sprite {
            feet: Vec3::new(1.0, 0.0, 0.0),
            image: &image,
            anchor: [2, 5],
        },
        Paint::Flat([0; 4]),
    )
    .scaled_about(Vec3::ZERO, 3.0);
    let Prim::Sprite {
        feet,
        image: i,
        anchor,
    } = d.prim
    else {
        panic!("a sprite")
    };
    assert_eq!((feet, anchor), (Vec3::new(3.0, 0.0, 0.0), [2, 5]));
    assert!(std::ptr::eq(i, &image));
}

#[test]
fn bad_scales_change_nothing() {
    for k in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let scaled: Vec<Draw<'_>> = figure()
            .into_iter()
            .map(|d| d.scaled_about(Vec3::ONE, k))
            .collect();
        assert_eq!(scaled, figure(), "{k}");
    }
}

// ISO-37, ISO-38 and ISO-39, from the second round of the same notes.

#[test]
fn a_translated_draw_moves_every_point_and_its_anchor() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let up = Vec3::new(0.0, 0.0, 0.4);
    let moved: Vec<Draw<'_>> = figure().into_iter().map(|d| d.translated(up)).collect();
    let Prim::Capsule { a, b, radius } = moved[2].prim else {
        panic!("a capsule")
    };
    assert_eq!(
        (a, b, radius),
        (Vec3::new(0.3, 0.0, 0.6), Vec3::new(0.3, 0.0, 1.1), 0.08)
    );
    // Up only: the anchor, a ground point, stays.
    assert_eq!(moved[0].anchor, Some(Vec2::new(0.5, 0.5)));
    assert_eq!(
        figure()[0].translated(Vec3::new(1.0, -2.0, 0.0)).anchor,
        Some(Vec2::new(1.5, -1.5))
    );
    // Straight up in the world is straight up on the screen: the frame moves by whole rows.
    let still: Vec<Draw<'_>> = figure()
        .into_iter()
        .map(|d| d.translated(Vec3::ZERO))
        .collect();
    assert_eq!(hash(&drawn(&still)), hash(&drawn(&figure())));
    assert_ne!(hash(&drawn(&moved)), hash(&drawn(&figure())));
}

#[test]
fn paper_fills_empty_pixels_and_only_them() {
    let mut frame = drawn(&figure());
    let drawn_px = frame.texels().iter().filter(|t| !t.is_empty()).count();
    assert!(drawn_px > 100);
    assert_eq!(frame.paper(), [0; 4]);
    let before = frame.rgba().to_vec();
    frame.set_paper([250, 248, 240, 255]);
    let after = frame.rgba().to_vec();
    for (i, t) in frame.texels().iter().enumerate() {
        let px = &after[i * 4..i * 4 + 4];
        if t.is_empty() {
            assert_eq!(px, [250, 248, 240, 255]);
            assert_eq!(&before[i * 4..i * 4 + 4], [0, 0, 0, 0]);
        } else {
            assert_eq!(px, t.color);
        }
    }
    // The texels stay empty for every pass.
    assert_eq!(
        frame.texels().iter().filter(|t| !t.is_empty()).count(),
        drawn_px
    );
}

#[test]
fn a_fitted_room_fills_the_view_and_is_centred() {
    use crate::IsoCamera;
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(10.0), Vec2::new(320.0, 180.0));
    let (lo, hi) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 3.0, 2.5));
    let cover = cam.fit_box(lo, hi, 0.7);
    let ppm = cam.projection.pixels_per_metre;
    assert_eq!(ppm, ppm.floor());
    assert!(ppm > 10.0, "{ppm}");
    // Every corner lands inside the view, and the box fills 70% of one axis less a pixel a
    // metre's rounding.
    let proj = cam.view_projection();
    let (mut a, mut b) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
    for i in 0..8 {
        let p = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let s = proj.world_to_screen(p);
        a = a.min(s);
        b = b.max(s);
    }
    assert!(
        a.x >= 0.0 && a.y >= 0.0 && b.x <= 320.0 && b.y <= 180.0,
        "{a:?} {b:?}"
    );
    let size = b - a;
    let tight = (size.x / 320.0).max(size.y / 180.0);
    assert!(tight <= 0.7 && tight > 0.7 * (ppm / (ppm + 1.0)), "{tight}");
    // Centred to a pixel.
    let mid = (a + b) * 0.5;
    assert!(
        (mid.x - 160.0).abs() <= 1.0 && (mid.y - 90.0).abs() <= 1.0,
        "{mid:?}"
    );
    assert!(
        (cover - size.x * size.y / (320.0 * 180.0)).abs() < 1e-3,
        "{cover}"
    );
    // A flat box (no height on screen) and a bad fill still give a usable camera.
    let mut flat = IsoCamera::new(IsoProjection::top_down(8.0), Vec2::new(64.0, 64.0));
    flat.fit_box(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), f32::NAN);
    assert_eq!(flat.projection.pixels_per_metre, 32.0);
}

#[cfg(feature = "png")]
#[test]
fn a_png_round_trips_the_frame_and_scaling_repeats_pixels() {
    let mut frame = drawn(&figure());
    frame.set_paper([255, 255, 255, 255]);
    let rgba = frame.rgba().to_vec();
    for k in [1u32, 3] {
        let png = frame.to_png(k);
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (128 * k, 128 * k));
        for (x, y, px) in img.enumerate_pixels() {
            let i = ((y / k) * 128 + x / k) as usize * 4;
            assert_eq!(px.0, rgba[i..i + 4], "{k} {x} {y}");
        }
    }
}

// ISO-34: the follow camera clamped to the projected map.

#[test]
fn a_clamped_view_never_shows_past_the_map() {
    use crate::IsoCamera;
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(16.0), Vec2::new(320.0, 180.0));
    let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 30.0));
    // Walk the target round the map's edge and past it; every corner stays on the map.
    let mut steps = 0;
    for i in 0..200 {
        let t = i as f32 / 200.0 * std::f32::consts::TAU;
        let target = Vec3::new(20.0 + 30.0 * t.cos(), 15.0 + 25.0 * t.sin(), 0.0);
        cam.look_at_px(cam.target_px(target));
        cam.clamp_to_ground(lo, hi, 0.0);
        let proj = cam.view_projection();
        for c in [
            Vec2::new(0.0, 0.0),
            Vec2::new(320.0, 0.0),
            Vec2::new(0.0, 180.0),
            Vec2::new(320.0, 180.0),
        ] {
            let g = proj.screen_to_plane(c, 0.0);
            // A pixel of slack for the whole-pixel origin.
            let slack = 2.0 / 16.0;
            assert!(
                g.x >= lo.x - slack
                    && g.x <= hi.x + slack
                    && g.y >= lo.y - slack
                    && g.y <= hi.y + slack,
                "{i}: {g:?}"
            );
        }
        steps += 1;
    }
    assert_eq!(steps, 200);
    // Inside the map, away from its edges, the clamp leaves the camera alone.
    cam.look_at_px(cam.target_px(Vec3::new(20.0, 15.0, 0.0)));
    let before = cam.center_px;
    cam.clamp_to_ground(lo, hi, 0.0);
    assert_eq!(cam.center_px, before);
}

#[test]
fn a_view_wider_than_the_map_centres() {
    use crate::IsoCamera;
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(16.0), Vec2::new(320.0, 180.0));
    let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(4.0, 3.0));
    cam.look_at_px(cam.target_px(Vec3::new(30.0, -8.0, 0.0)));
    cam.clamp_to_ground(lo, hi, 0.0);
    let mid = cam
        .view_projection()
        .screen_to_plane(Vec2::new(160.0, 90.0), 0.0);
    assert!((mid - Vec2::new(2.0, 1.5)).length() < 0.2, "{mid:?}");
    // The diamond's corners are the map's corners on screen.
    let px = cam.ground_bounds_px(lo, hi, 0.0);
    assert_eq!(px[0], cam.target_px(Vec3::ZERO));
    assert_eq!(px[2], cam.target_px(Vec3::new(4.0, 3.0, 0.0)));
}

#[test]
fn the_clamp_keeps_whole_pixel_origins() {
    use crate::IsoCamera;
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(16.0), Vec2::new(320.0, 180.0));
    cam.look_at_px(cam.target_px(Vec3::new(-5.0, 3.3, 0.0)));
    cam.clamp_to_ground(Vec2::ZERO, Vec2::new(40.0, 30.0), 0.0);
    let o = cam.view_projection().origin;
    assert_eq!((o.x.fract(), o.y.fract()), (0.0, 0.0));
}

#[test]
fn builders_make_the_same_sun_and_shading_as_literals() {
    use euc_math::Vec3;
    let dir = Vec3::new(0.2, 0.5, 0.9);
    let sun = Sun::new(dir).with_ambient(0.4).with_slope_bias(1.0);
    assert_eq!(
        sun,
        Sun {
            direction: dir,
            ambient: 0.4,
            slope_bias: 1.0,
            ..Sun::default()
        }
    );
    let shading = IsoShading::default()
        .with_dither(false)
        .with_edge_outlines(false)
        .with_dither_amount(0.5);
    assert_eq!(
        shading,
        IsoShading {
            dither: false,
            edge_outlines: false,
            dither_amount: 0.5,
        }
    );
    // A NaN amount keeps the one there, so baked shading still compares equal.
    assert_eq!(shading.with_dither_amount(f32::NAN), shading);
    assert_eq!(shading.with_dither_amount(3.0).dither_amount, 1.0);
}
