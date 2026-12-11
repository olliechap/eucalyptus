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
