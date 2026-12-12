//! The fifth round of feedback, shading (ISO-30 to ISO-33, ISO-35 and ISO-40): shadow tints,
//! a shadow direction of its own and contact marks, gloss and bounce, tinted edges, a scene
//! grade, and the slope-scaled shadow bias. The GPU's matches are in `gpu/passes_tests.rs`.

use euc_math::{Vec2, Vec3};

use crate::tests::STRICT;
use crate::{
    ChunkCache, ChunkKey, Draw, IsoCamera, IsoFrame, IsoProjection, Paint, Prim, ShadowPass,
    ShadowReceivers, Sun, Texel,
};

const W: u32 = 160;
const H: u32 = 112;

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 56.0),
        ..IsoProjection::dimetric_2to1(10.0)
    }
}

fn bx(center: Vec3, half: Vec3, paint: Paint) -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center,
            half,
            yaw: 0.0,
        },
        paint,
    )
}

/// A slab of ground and a long wall along x, its broad face toward +y (and the camera).
fn wall_scene(paint: Paint) -> Vec<Draw<'static>> {
    vec![
        bx(Vec3::new(0.0, 0.0, -0.25), Vec3::new(6.0, 6.0, 0.25), paint),
        bx(Vec3::new(0.0, -1.0, 1.0), Vec3::new(3.0, 0.25, 1.0), paint),
    ]
}

/// A sun low in the east, grazing the wall's +y face.
fn grazing_sun() -> Sun {
    Sun {
        direction: Vec3::new(1.0, 0.12, 0.35),
        ambient: 0.25,
        ..Sun::default()
    }
}

/// The wall's +y face texels in shadow, of its +y face texels.
fn wall_face_shadows(sun: &Sun) -> (usize, usize) {
    let draws = wall_scene(Paint::Ramp(0));
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    frame.shadows_with(
        &proj(),
        sun,
        &draws[1..],
        &ShadowPass::new(ShadowReceivers::All),
    );
    let face: Vec<&Texel> = frame
        .texels()
        .iter()
        .filter(|t| t.normal == [0, 127, 0])
        .collect();
    (face.iter().filter(|t| t.shadowed).count(), face.len())
}

// ---------------------------------------------------------------- ISO-40

#[test]
fn a_grazing_wall_takes_no_stripes() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // Only the wall casts, and the sun reaches its +y face: no texel of it is in shadow.
    let (striped, face) = wall_face_shadows(&grazing_sun());
    assert!(face > 500, "{face}");
    assert!(striped > 20, "the fixed bias stripes the face: {striped}");
    for k in [0.5, 1.0, 2.0] {
        let (shadowed, _) = wall_face_shadows(&grazing_sun().with_slope_bias(k));
        assert_eq!(shadowed, 0, "k {k}");
    }
}

#[test]
fn the_slope_bias_keeps_contact_shadows() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // The bias grows with the blocker's slope, and a caster's sunlit face is not steep to the
    // sun, so its shadow still starts at its foot.
    for k in [0.0, 1.0, 4.0] {
        assert_eq!(
            contact_gap(&low_west_sun().with_slope_bias(k)),
            Some(0.0),
            "k {k}"
        );
    }
}

#[test]
fn slope_bias_zero_is_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(Sun::default().slope_bias, 0.0);
    for k in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(grazing_sun().with_slope_bias(k), grazing_sun(), "{k}");
    }
    // A slope bias of 0 marks what the fixed bias marked (the hash goldens hold too).
    let draws = wall_scene(Paint::Ramp(0));
    let marks = |sun: &Sun| {
        let mut frame = IsoFrame::new(W, H);
        frame.draw(&proj(), &draws);
        frame.shadows(&proj(), sun, &draws);
        frame
            .texels()
            .iter()
            .map(|t| t.shadowed)
            .collect::<Vec<_>>()
    };
    let fixed = marks(&grazing_sun());
    assert!(fixed.iter().filter(|s| **s).count() > 100);
    assert_eq!(marks(&grazing_sun().with_slope_bias(0.0)), fixed);
    assert_ne!(marks(&grazing_sun().with_slope_bias(1.0)), fixed);
}

#[test]
fn baked_and_live_shadows_take_the_same_slope_bias() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let scenery = |key: ChunkKey, out: &mut Vec<Draw<'static>>| {
        if key == (ChunkKey { x: 0, y: 0 }) {
            let mut wall = wall_scene(Paint::Ramp(0));
            for d in &mut wall {
                *d = d.translated(Vec3::new(4.0, 4.0, 0.0));
            }
            out.extend(wall);
        }
    };
    let iso = IsoProjection::dimetric_2to1(10.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(W as f32, H as f32));
    cam.look_at_px(iso.world_to_screen(Vec3::new(4.0, 4.0, 0.0)));
    let proj = cam.view_projection();
    for (k, striped) in [(0.0, true), (1.0, false)] {
        let sun = grazing_sun().with_slope_bias(k);
        let mut cache = ChunkCache::new(iso, 16.0, 2.0, usize::MAX)
            .with_baked_shadows(sun, ShadowReceivers::All);
        cache.update(&proj, [W, H], 1, scenery);
        let mut baked = IsoFrame::new(W, H);
        cache.compose(&mut baked, &proj);
        let face = |f: &IsoFrame| {
            f.texels()
                .iter()
                .filter(|t| t.normal == [0, 127, 0] && t.shadowed)
                .count()
        };
        assert_eq!(face(&baked) > 20, striped, "baked, k {k}: {}", face(&baked));
        let mut live = IsoFrame::new(W, H);
        let mut draws = Vec::new();
        scenery(ChunkKey { x: 0, y: 0 }, &mut draws);
        live.draw(&proj, &draws);
        live.shadows_with(&proj, &sun, &draws, &ShadowPass::new(ShadowReceivers::All));
        assert_eq!(face(&live) > 20, striped, "live, k {k}: {}", face(&live));
    }
}

/// A sun low in the west, behind the scene from the camera (which looks from +x +y).
fn low_west_sun() -> Sun {
    Sun {
        direction: Vec3::new(-1.0, -0.3, 0.35),
        ambient: 0.25,
        ..Sun::default()
    }
}

/// How far east of a tower's east face, in metres along the ground, its shadow starts under a
/// low sun from the west: the first shadowed ground texel on the line through its middle.
fn contact_gap(sun: &Sun) -> Option<f32> {
    let tower = bx(
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(0.5, 0.5, 1.0),
        Paint::Ramp(0),
    );
    let draws = vec![wall_scene(Paint::Ramp(0))[0], tower];
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    frame.shadows_with(&proj(), sun, &draws, &ShadowPass::new(ShadowReceivers::All));
    (0..40).map(|i| i as f32 * 0.025).find(|d| {
        let s = proj().world_to_screen(Vec3::new(1.5 + d, 1.0, 0.0));
        frame.texel(s.x as u32, s.y as u32).unwrap().shadowed
    })
}
