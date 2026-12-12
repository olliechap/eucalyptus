use euc_math::{Vec2, Vec3};
use euc_reflect::settings::SettingValue;

use crate::frame_tests::hash;
use crate::tests::STRICT;
use crate::{
    bayer_threshold, lightness, Draw, IsoCamera, IsoFrame, IsoProjection, IsoShading, Paint,
    Palette, Prim, Ramp, Sun, DITHER,
};

fn grey_ramp() -> Ramp {
    Ramp::new(vec![
        [20, 20, 20, 255],
        [70, 70, 70, 255],
        [120, 120, 120, 255],
        [170, 170, 170, 255],
        [220, 220, 220, 255],
    ])
    .unwrap()
}

#[test]
fn generated_ramps_are_monotonic_in_lightness() {
    let bases = [
        [200, 40, 40, 255],
        [40, 180, 60, 255],
        [40, 60, 200, 255],
        [230, 200, 60, 255],
        [128, 128, 128, 255],
        [250, 250, 250, 255],
        [10, 10, 10, 255],
        [140, 90, 50, 255],
    ];
    for base in bases {
        for steps in [2, 3, 5, 8, 16] {
            for shift in [0.0, 0.3, 0.8] {
                let ramp = Ramp::generate(base, steps, shift);
                assert_eq!(ramp.steps().len(), steps);
                let l: Vec<f32> = ramp.steps().iter().map(|c| lightness(*c)).collect();
                for w in l.windows(2) {
                    assert!(
                        w[1] > w[0],
                        "{base:?} {steps} {shift}: {l:?} {:?}",
                        ramp.steps()
                    );
                }
            }
        }
    }
}

#[test]
fn generated_ramps_cool_the_shadows_and_warm_the_lights() {
    let ramp = Ramp::generate([140, 140, 140, 255], 5, 0.6);
    let steps = ramp.steps();
    let (dark, light) = (steps[0], steps[4]);
    // Shadows lean blue, lights lean yellow (red and green over blue).
    assert!(dark[2] > dark[0], "{dark:?}");
    assert!(light[0] > light[2] && light[1] > light[2], "{light:?}");
    let flat = Ramp::generate([140, 140, 140, 255], 5, 0.0);
    for c in flat.steps() {
        assert!(c[0].abs_diff(c[2]) <= 2, "{c:?}");
    }
}

#[test]
fn ramps_refuse_no_steps_or_too_many() {
    assert!(Ramp::new(vec![]).is_none());
    assert!(Ramp::new(vec![[0; 4]; 17]).is_none());
    let r = grey_ramp();
    assert_eq!(r.pick(0.0, None), [20, 20, 20, 255]);
    assert_eq!(r.pick(1.0, None), [220, 220, 220, 255]);
    assert_eq!(r.pick(0.6, None), [120, 120, 120, 255]);
    // 0.6 is 2.4 steps: a threshold under 0.4 takes the step above.
    assert_eq!(r.pick(0.6, Some(0.3)), [170, 170, 170, 255]);
    assert_eq!(r.pick(0.6, Some(0.5)), [120, 120, 120, 255]);
}

fn ground(palette_id: u16) -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, -0.5),
            half: Vec3::new(30.0, 30.0, 0.5),
            yaw: 0.0,
        },
        Paint::Ramp(palette_id),
    )
}

fn scene(id: u16) -> Vec<Draw<'static>> {
    vec![
        ground(id),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(0.5, 0.3, 1.0),
                radius: 1.0,
            },
            Paint::Ramp(id),
        ),
        Draw::new(
            Prim::Box {
                center: Vec3::new(-1.5, -1.0, 0.6),
                half: Vec3::new(0.6, 0.6, 0.6),
                yaw: 0.4,
            },
            Paint::Ramp(id),
        ),
    ]
}

fn shaded(cam: &IsoCamera, shading: IsoShading) -> IsoFrame {
    let mut palette = Palette::default();
    let id = palette.add(grey_ramp());
    let proj = cam.view_projection();
    let mut frame = IsoFrame::new(cam.view.x as u32, cam.view.y as u32);
    frame.draw(&proj, &scene(id));
    frame.shade(&proj, &palette, &Sun::default(), &shading);
    frame
}

#[test]
fn dither_stays_fixed_to_the_world_as_the_camera_moves_by_whole_pixels() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(12.0), Vec2::new(96.0, 64.0));
    let a = shaded(&cam, IsoShading::default());
    for (dx, dy) in [(1, 0), (0, 1), (3, -2), (-5, 7)] {
        cam.look_at_px(Vec2::new(dx as f32, dy as f32));
        let b = shaded(&cam, IsoShading::default());
        let mut compared = 0;
        for y in 0..64i32 {
            for x in 0..96i32 {
                let (bx, by) = (x - dx, y - dy);
                if !(0..96).contains(&bx) || !(0..64).contains(&by) {
                    continue;
                }
                let ta = a.texel(x as u32, y as u32).unwrap();
                let tb = b.texel(bx as u32, by as u32).unwrap();
                assert_eq!(ta.color, tb.color, "({x}, {y}) moved by ({dx}, {dy})");
                compared += 1;
            }
        }
        assert!(compared > 3000);
    }
}

#[test]
fn the_bayer_pattern_moves_with_the_origin() {
    for (x, y) in [(0, 0), (5, 9), (17, 3)] {
        assert_eq!(
            bayer_threshold(x, y, [0, 0]),
            bayer_threshold(x + 3, y + 2, [3, 2])
        );
    }
    let mut all: Vec<f32> = (0..16)
        .map(|i| bayer_threshold(i % 4, i / 4, [0, 0]))
        .collect();
    all.sort_by(f32::total_cmp);
    for (i, t) in all.iter().enumerate() {
        assert_eq!(*t, (i as f32 + 0.5) / 16.0);
    }
}

#[test]
fn dither_off_shows_hard_bands() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // A flat floor lit to 2.4 steps of 5: dithered it mixes two steps, plain it is one.
    let sun = Sun {
        direction: Vec3::new(0.0, 0.0, 1.0),
        ambient: 0.6,
        ..Sun::default()
    };
    let mut palette = Palette::default();
    let id = palette.add(grey_ramp());
    let proj = IsoProjection {
        origin: Vec2::new(16.0, 16.0),
        ..IsoProjection::top_down(4.0)
    };
    let count = |dither: bool| {
        let mut frame = IsoFrame::new(32, 32);
        frame.draw(&proj, &[ground(id)]);
        frame.shade(
            &proj,
            &palette,
            &sun,
            &IsoShading {
                dither,
                ..IsoShading::default()
            },
        );
        let mut colours: Vec<[u8; 4]> = frame.texels().iter().map(|t| t.color).collect();
        let light = colours.iter().filter(|c| c[0] == 220).count();
        colours.sort();
        colours.dedup();
        (colours, light)
    };
    let (plain, _) = count(false);
    assert_eq!(plain, vec![[220, 220, 220, 255]]);
    // Light 1.0 at ambient 0.6 is the top step; make it 0.6 by facing the sun sideways.
    let sun = Sun {
        direction: Vec3::new(1.0, 0.0, 0.0),
        ambient: 0.6,
        ..Sun::default()
    };
    let count = |dither: bool| {
        let mut frame = IsoFrame::new(32, 32);
        frame.draw(&proj, &[ground(id)]);
        frame.shade(
            &proj,
            &palette,
            &sun,
            &IsoShading {
                dither,
                ..IsoShading::default()
            },
        );
        let mut colours: Vec<[u8; 4]> = frame.texels().iter().map(|t| t.color).collect();
        let upper = colours.iter().filter(|c| c[0] == 170).count();
        colours.sort();
        colours.dedup();
        (colours, upper)
    };
    let (plain, _) = count(false);
    assert_eq!(plain, vec![[120, 120, 120, 255]]);
    let (dithered, upper) = count(true);
    assert_eq!(dithered, vec![[120, 120, 120, 255], [170, 170, 170, 255]]);
    // 0.4 of the way to the next step: 6 of every 16 pixels (thresholds under 0.4).
    assert_eq!(upper, 32 * 32 * 6 / 16);
}

#[test]
fn a_shaded_scene_matches_its_hash_golden() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let was = euc_math::det::is_strict();
    euc_math::det::set_strict(true);
    let cam = IsoCamera::new(IsoProjection::dimetric_2to1(12.0), Vec2::new(96.0, 64.0));
    let on = shaded(&cam, IsoShading::default());
    let off = shaded(
        &cam,
        IsoShading {
            dither: false,
            ..IsoShading::default()
        },
    );
    euc_math::det::set_strict(was);
    assert_ne!(hash(&on), hash(&off));
    assert_eq!(
        [hash(&on), hash(&off)],
        [0x22a09388ecf8cadd, 0xae40506652a5d3ad],
        "{:#x} {:#x}",
        hash(&on),
        hash(&off)
    );
}

#[test]
fn a_missing_ramp_shows_magenta() {
    let proj = IsoProjection::top_down(4.0);
    let mut frame = IsoFrame::new(8, 8);
    frame.draw(&proj, &[ground(3)]);
    frame.shade(
        &proj,
        &Palette::default(),
        &Sun::default(),
        &IsoShading::default(),
    );
    assert!(frame.texels().iter().all(|t| t.color == [255, 0, 255, 255]));
}

#[test]
fn the_dither_setting_applies() {
    let mut s = IsoShading::default();
    assert!(s.dither);
    assert!(s.apply_setting(DITHER, &SettingValue::Bool(false)));
    assert!(!s.dither);
    assert!(!s.apply_setting(DITHER, &SettingValue::Float(1.0)));
    assert!(!s.apply_setting("iso.other", &SettingValue::Bool(true)));
}
