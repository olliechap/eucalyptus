//! ISO-14: darkness and pools of light.

use euc_kernel::{JobMode, JobSystem};
use euc_math::{Vec2, Vec3};

use crate::frame_tests::WHITE;
use crate::tests::STRICT;
use crate::{
    light_rgba, GroundPaint, IsoFrame, IsoLights, IsoProjection, Paint, PointLight, Texel,
};

const W: u32 = 160;
const H: u32 = 96;

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

fn lit_ground() -> IsoFrame {
    let mut frame = IsoFrame::new(W, H);
    frame.draw_ground(&proj(), 0.0, |_| {
        Some(GroundPaint::still(Paint::Flat(WHITE)))
    });
    frame
}

fn pixel_of(p: Vec3) -> (u32, u32) {
    let s = proj().world_to_screen(p);
    (s.x as u32, s.y as u32)
}

fn night() -> IsoLights {
    let mut lights = IsoLights::new([0.25, 0.3, 0.45]);
    lights.add(PointLight::new(Vec3::new(0.0, 0.0, 1.0), 3.0));
    lights.add(
        PointLight::new(Vec3::new(4.0, -2.0, 0.5), 2.0)
            .with_color([1.0, 0.5, 0.2])
            .with_inner(0.5),
    );
    lights
}

#[test]
fn daylight_changes_nothing() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut frame = lit_ground();
    let before: Vec<Texel> = frame.texels().to_vec();
    let mut day = IsoLights::default();
    assert!(day.is_daylight());
    frame.light(&proj(), &day);
    assert_eq!(frame.texels(), &before[..]);
    // A white light no brighter than daylight changes nothing either.
    day.add(PointLight::new(Vec3::ZERO, 2.0));
    assert!(day.is_daylight());
    frame.light(&proj(), &day);
    assert_eq!(frame.texels(), &before[..]);
}

#[test]
fn a_pool_lights_round_its_light_and_the_rest_darkens_to_the_ambient() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut frame = lit_ground();
    let lights = night();
    frame.light(&proj(), &lights);
    let at = |p: Vec3| {
        let (x, y) = pixel_of(p);
        frame.texel(x, y).unwrap().color
    };
    // Inside the white light's core (a quarter of its 3 m) it is at full strength.
    let core = PointLight::new(Vec3::new(0.0, 0.0, 1.0), 3.0);
    assert_eq!(core.strength(Vec3::new(0.2, 0.0, 0.5)), 1.0);
    assert!(core.strength(Vec3::new(0.0, 0.0, 0.0)) < 1.0);
    // A metre out from the light's foot the ground is partly lit; far away it is ambient.
    let far = at(Vec3::new(-6.0, 5.0, 0.0));
    let scale = |c: u8, k: f32| (f32::from(c) * k).round() as u8;
    assert_eq!(
        far,
        [
            scale(WHITE[0], 0.25),
            scale(WHITE[1], 0.3),
            scale(WHITE[2], 0.45),
            255
        ]
    );
    let near = at(Vec3::new(0.0, 0.0, 0.0));
    assert!(near[0] > far[0] && near[2] > far[2], "{near:?} {far:?}");
    // The orange light keeps blue at the ambient and lifts red and green.
    let warm = at(Vec3::new(4.0, -2.0, 0.0));
    assert_eq!(warm[2], far[2]);
    assert!(warm[0] > warm[1] && warm[1] > far[1], "{warm:?}");
    // Strength falls smoothly from the core to the edge.
    let l = PointLight::new(Vec3::ZERO, 4.0);
    let s: Vec<f32> = (0..10)
        .map(|i| l.strength(Vec3::new(i as f32 * 0.5, 0.0, 0.0)))
        .collect();
    assert!(s.windows(2).all(|w| w[1] <= w[0]), "{s:?}");
    assert_eq!(s[0], 1.0);
    assert_eq!(s[8], 0.0);
    // Empty pixels stay empty.
    let mut empty = IsoFrame::new(W, H);
    empty.light(&proj(), &lights);
    assert!(empty.texels().iter().all(Texel::is_empty));
}

#[test]
fn the_brightest_light_wins_per_channel() {
    let mut lights = IsoLights::new([0.2; 3]);
    lights.add(PointLight::new(Vec3::ZERO, 2.0).with_color([0.9, 0.1, 0.1]));
    lights.add(PointLight::new(Vec3::ZERO, 2.0).with_color([0.1, 0.8, 0.1]));
    let m = lights.at(Vec3::ZERO, None);
    assert_eq!(m, [0.9, 0.8, 0.2]);
    assert_eq!(lights.at(Vec3::new(10.0, 0.0, 0.0), None), [0.2; 3]);
}

#[test]
fn bands_cut_a_pool_into_steps_dithered_at_their_edges() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut lights = IsoLights::new([0.0; 3]).with_bands(3);
    lights.add(PointLight::new(Vec3::new(0.0, 0.0, 0.5), 5.0).with_inner(0.0));
    let mut frame = lit_ground();
    frame.light(&proj(), &lights);
    let mut levels: Vec<u8> = frame.texels().iter().map(|t| t.color[0]).collect();
    levels.sort();
    levels.dedup();
    // 0, a third, two thirds and full: four levels of red, nothing between.
    let want: Vec<u8> = [0.0f32, 1.0 / 3.0, 2.0 / 3.0, 1.0]
        .iter()
        .map(|k| (f32::from(WHITE[0]) * k).round() as u8)
        .collect();
    assert_eq!(levels, want);
    // Between two bands both show, side by side: the edge is dithered, not a hard ring.
    let row = H / 2;
    let reds: Vec<u8> = (0..W)
        .map(|x| frame.texel(x, row).unwrap().color[0])
        .collect();
    let flips = reds.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(flips > 6, "{flips}");
}

#[test]
fn parallel_lighting_equals_lighting_on_one_thread() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let lights = night().with_bands(4);
    let mut serial = lit_ground();
    serial.light(&proj(), &lights);
    for mode in [
        JobMode::Normal,
        JobMode::Deterministic {
            single_thread: true,
        },
        JobMode::Shuffle { seed: 11 },
    ] {
        let jobs = JobSystem::with_mode(4, mode);
        let mut parallel = lit_ground();
        parallel.light_parallel(&jobs, &proj(), &lights);
        assert_eq!(parallel.texels(), serial.texels(), "{mode:?}");
    }
}

#[test]
fn a_picture_without_depth_is_lit_by_the_plane_under_it() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let lights = night();
    let mut frame = lit_ground();
    let mut rgba = frame.rgba().to_vec();
    frame.light(&proj(), &lights);
    light_rgba(&mut rgba, W, &proj(), 0.0, &lights);
    for (t, px) in frame.texels().iter().zip(rgba.as_chunks::<4>().0) {
        for c in 0..3 {
            assert!(t.color[c].abs_diff(px[c]) <= 1, "{:?} {px:?}", t.color);
        }
        assert_eq!(px[3], 255);
    }
    // Transparent pixels are skipped.
    let mut clear = vec![0u8; (W * H * 4) as usize];
    light_rgba(&mut clear, W, &proj(), 0.0, &lights);
    assert!(clear.iter().all(|b| *b == 0));
}
