//! The fifth round of feedback, shading (ISO-30 to ISO-33, ISO-35 and ISO-40): shadow tints,
//! a shadow direction of its own and contact marks, gloss and bounce, tinted edges, a scene
//! grade, and the slope-scaled shadow bias. The GPU's matches are in `gpu/round5_tests.rs`.

use euc_math::{Vec2, Vec3};

use crate::frame_tests::hash;
use crate::tests::STRICT;
use crate::{
    light_rgba, Bounce, ChunkCache, ChunkKey, ContactMark, Draw, EdgeMode, EdgeStyle, Gloss,
    GroundPaint, GroundSample, IsoCamera, IsoFrame, IsoLights, IsoProjection, IsoShading, Paint,
    Palette, PointLight, Prim, Ramp, SceneGrade, ShadowPass, ShadowReceivers, ShadowTint, Sun,
    Texel,
};

pub(crate) const W: u32 = 160;
pub(crate) const H: u32 = 112;

pub(crate) fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 56.0),
        ..IsoProjection::dimetric_2to1(10.0)
    }
}

pub(crate) fn bx(center: Vec3, half: Vec3, paint: Paint) -> Draw<'static> {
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
pub(crate) fn low_west_sun() -> Sun {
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

// ---------------------------------------------------------------- ISO-30

pub(crate) const SAND: [u8; 4] = [200, 180, 140, 255];
pub(crate) const CAST: [f32; 3] = [0.5, 0.5, 0.75];

pub(crate) fn grey_palette() -> Palette {
    let mut p = Palette::default();
    p.add(
        Ramp::new(vec![
            [20, 20, 20, 255],
            [70, 70, 70, 255],
            [120, 120, 120, 255],
            [170, 170, 170, 255],
            [220, 220, 220, 255],
        ])
        .unwrap(),
    );
    p
}

pub(crate) fn sand(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat(SAND)))
}

/// Flat ground from the ground pass, a ramp tower and a flat crate, shadowed by the tower under
/// a low sun from the west, then shaded with `sun`.
pub(crate) fn tinted_scene(sun: &Sun) -> IsoFrame {
    let draws = vec![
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
    frame.draw_ground(&proj(), 0.0, sand);
    frame.draw(&proj(), &draws);
    frame.shadows_with(&proj(), sun, &draws, &ShadowPass::new(ShadowReceivers::All));
    frame.shade(&proj(), &grey_palette(), sun, &IsoShading::default());
    frame
}

fn tint_sun() -> Sun {
    low_west_sun().with_tint(ShadowTint::new(CAST))
}

#[test]
fn a_tint_darkens_shadowed_flat_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let plain = tinted_scene(&low_west_sun());
    let tinted = tinted_scene(&tint_sun());
    let mut shadowed = 0;
    for (a, b) in plain.texels().iter().zip(tinted.texels()) {
        assert_eq!(a.shadowed, b.shadowed);
        if a.ramp().is_some() {
            // Ramps keep today's shading without a ramp tint.
            assert_eq!(a.color, b.color);
        } else if a.shadowed {
            shadowed += usize::from(a.is_ground());
            assert_eq!(b.color, crate::shade::tinted(a.color, CAST));
            assert!(b.is_shaded());
        } else {
            assert_eq!(a.color, b.color);
        }
    }
    assert!(shadowed > 50, "{shadowed}");
    // Shadowed sand is (100, 90, 105): darker and bluer.
    assert!(tinted
        .texels()
        .iter()
        .any(|t| t.color == [100, 90, 105, 255]));
}

#[test]
fn flat_texels_are_tinted_once() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let once = tinted_scene(&tint_sun());
    let mut twice = tinted_scene(&tint_sun());
    twice.shade(
        &proj(),
        &grey_palette(),
        &tint_sun(),
        &IsoShading::default(),
    );
    assert_eq!(hash(&once), hash(&twice));
    // A live pass that lifts the shadow off a texel clears its flag; drawn again, it is lit.
    let mut lit = tinted_scene(&tint_sun());
    lit.shadows_with(
        &proj(),
        &tint_sun(),
        &[],
        &ShadowPass::new(ShadowReceivers::All),
    );
    assert!(lit.texels().iter().all(|t| !t.shadowed && !t.is_shaded()));
}

#[test]
fn no_tint_changes_nothing() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(Sun::default().tint, None);
    let plain = tinted_scene(&low_west_sun());
    assert!(plain
        .texels()
        .iter()
        .all(|t| t.ramp().is_some() || !t.is_shaded()));
    // A tint of ones gives the same colours.
    let ones =
        tinted_scene(&low_west_sun().with_tint(ShadowTint::new([1.0; 3]).with_ramps([1.0; 3])));
    let colours = |f: &IsoFrame| f.texels().iter().map(|t| t.color).collect::<Vec<_>>();
    assert_eq!(colours(&plain), colours(&ones));
}

#[test]
fn ramp_tint_multiplies_the_picked_step() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let flat_only = tinted_scene(&tint_sun());
    let ramps = [0.8, 0.7, 1.1];
    let both = tinted_scene(&low_west_sun().with_tint(ShadowTint::new(CAST).with_ramps(ramps)));
    let mut tinted = 0;
    for (a, b) in flat_only.texels().iter().zip(both.texels()) {
        if a.ramp().is_some() && a.shadowed {
            tinted += 1;
            assert_eq!(b.color, crate::shade::tinted(a.color, ramps));
        } else {
            assert_eq!(a.color, b.color);
        }
    }
    assert!(tinted > 20, "{tinted}");
}

#[test]
fn baked_flat_texels_take_the_frames_shadow_once() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(10.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(W as f32, H as f32));
    cam.look_at_px(iso.world_to_screen(Vec3::new(4.0, 4.0, 0.0)));
    let proj = cam.view_projection();
    let tower = |key: ChunkKey, out: &mut Vec<Draw<'static>>| {
        if key == (ChunkKey { x: 0, y: 0 }) {
            out.push(bx(
                Vec3::new(4.0, 4.0, 1.0),
                Vec3::new(0.5, 0.5, 1.0),
                Paint::Ramp(0),
            ));
        }
    };
    let sun = tint_sun();
    let mut cache = ChunkCache::new(iso, 16.0, 2.0, usize::MAX)
        .with_baked_shadows(sun, ShadowReceivers::Ground);
    cache.update_with_ground(&proj, [W, H], 1, tower, sand);
    cache.shade_baked(&grey_palette(), &sun, &IsoShading::default());
    let mut frame = IsoFrame::new(W, H);
    cache.compose(&mut frame, &proj);
    // Baked shading leaves flat texels to the frame's shade.
    assert!(frame
        .texels()
        .iter()
        .all(|t| t.ramp().is_some() || !t.is_shaded()));
    for _ in 0..2 {
        frame.shade(&proj, &grey_palette(), &sun, &IsoShading::default());
    }
    let ground: Vec<&Texel> = frame.texels().iter().filter(|t| t.is_ground()).collect();
    let dark = crate::shade::tinted(SAND, CAST);
    assert!(ground.iter().filter(|t| t.shadowed).count() > 50);
    for t in ground {
        assert_eq!(t.color, if t.shadowed { dark } else { SAND });
    }
}

#[test]
fn repainted_ground_is_tinted_again() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let water = |_: GroundSample| Some(GroundPaint::animated(Paint::Flat(SAND)));
    let tower = [bx(
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(0.5, 0.5, 1.0),
        Paint::Ramp(0),
    )];
    let sun = tint_sun();
    let mut frame = IsoFrame::new(W, H);
    frame.draw_ground(&proj(), 0.0, water);
    frame.draw(&proj(), &tower);
    frame.shadows_with(
        &proj(),
        &sun,
        &tower,
        &ShadowPass::new(ShadowReceivers::All),
    );
    frame.shade(&proj(), &grey_palette(), &sun, &IsoShading::default());
    let first = hash(&frame);
    // The water's next frame: recoloured, so shaded (and tinted) again.
    frame.repaint_animated(&proj(), |_| Some(Paint::Flat(SAND)));
    frame.shade(&proj(), &grey_palette(), &sun, &IsoShading::default());
    assert_eq!(hash(&frame), first);
}

// ---------------------------------------------------------------- ISO-31

const CONTACT: [f32; 3] = [0.36, 0.34, 0.56];

/// The tower and crate of [`tinted_scene`] on sand, shadowed with `sun`, with `marks` laid, then
/// shaded.
fn marked_scene(sun: &Sun, marks: &[ContactMark]) -> IsoFrame {
    let draws = vec![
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
    frame.draw_ground(&proj(), 0.0, sand);
    frame.draw(&proj(), &draws);
    frame.shadows_with(&proj(), sun, &draws, &ShadowPass::new(ShadowReceivers::All));
    frame.contact_marks(&proj(), marks);
    frame.shade(&proj(), &grey_palette(), sun, &IsoShading::default());
    frame
}

fn shadowed_at(frame: &IsoFrame, p: Vec3) -> bool {
    let s = proj().world_to_screen(p);
    frame.texel(s.x as u32, s.y as u32).unwrap().shadowed
}

#[test]
fn a_shadow_offset_moves_the_shadow_and_not_the_faces() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let offset = Vec2::new(0.3, 1.2);
    let along = tinted_scene(&low_west_sun());
    let own = tinted_scene(&low_west_sun().with_shadow_offset(offset));
    // The tower (2 m) shadows the ground along the offset, as far as 2 m of it.
    let foot = Vec3::new(1.0, 1.0, 0.0);
    let at = |k: f32| foot + Vec3::new(offset.x, offset.y, 0.0) * k;
    assert!(shadowed_at(&own, at(1.6)));
    assert!(!shadowed_at(&own, at(2.4)));
    assert!(!shadowed_at(&along, at(1.6)));
    // Faces keep the face light: every texel lit in both frames has the same colour.
    let mut lit = 0;
    for (a, b) in along.texels().iter().zip(own.texels()) {
        if !a.shadowed && !b.shadowed {
            lit += 1;
            assert_eq!(a.color, b.color);
        }
    }
    assert!(lit > 1000, "{lit}");
    assert_eq!(Sun::default().shadow, None);
    assert_eq!(
        low_west_sun().with_shadow_offset(Vec2::new(f32::NAN, 0.0)),
        low_west_sun()
    );
    assert_eq!(
        low_west_sun().with_shadow_offset(offset).shadow_direction(),
        Vec3::new(-0.3, -1.2, 1.0)
    );
}

#[test]
fn baked_and_live_shadows_agree_with_an_offset() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    const CHUNK: f32 = 4.0;
    // A post near each chunk's +y edge; the offset throws its shadow into the next chunk.
    let posts = |key: ChunkKey, out: &mut Vec<Draw<'static>>| {
        let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
        out.push(Draw::new(
            Prim::Cylinder {
                base: Vec3::new(base.x + 2.0, base.y + CHUNK - 0.6, 0.0),
                radius: 0.35,
                height: 2.0,
            },
            Paint::Flat([200, 40, 40, 255]),
        ));
    };
    let sun = low_west_sun().with_shadow_offset(Vec2::new(0.4, 1.5));
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX)
        .with_baked_shadows(sun, ShadowReceivers::Ground);
    // 2 m high, 1.55 m a metre: 3.1 m, one chunk; along the sun's own direction, two.
    assert_eq!(cache.shadow_reach(), 1);
    let along = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX)
        .with_baked_shadows(low_west_sun(), ShadowReceivers::Ground);
    assert_eq!(along.shadow_reach(), 2);
    let mut cam = IsoCamera::new(iso, Vec2::new(W as f32, H as f32));
    cam.look_at_px(iso.world_to_screen(Vec3::new(2.0, 4.0, 0.0)));
    let proj = cam.view_projection();
    cache.update_with_ground(&proj, [W, H], 1, posts, sand);
    let mut baked = IsoFrame::new(W, H);
    cache.compose(&mut baked, &proj);
    let keys: Vec<ChunkKey> = cache.keys().collect();
    let mut live = IsoFrame::new(W, H);
    live.draw_ground(&proj, 0.0, |g| {
        cache
            .is_baked(cache.chunk_of(g.world))
            .then(|| sand(g))
            .flatten()
    });
    let mut drawn = Vec::new();
    for key in &keys {
        posts(*key, &mut drawn);
    }
    live.draw(&proj, &drawn);
    let mut casters = Vec::new();
    for key in &keys {
        for dy in -1..=1 {
            for dx in -1..=1 {
                posts(
                    ChunkKey {
                        x: key.x + dx,
                        y: key.y + dy,
                    },
                    &mut casters,
                );
            }
        }
    }
    live.shadows_with(
        &proj,
        &sun,
        &casters,
        &ShadowPass::new(ShadowReceivers::Ground),
    );
    let marked = live.texels().iter().filter(|t| t.shadowed).count();
    let differ = baked
        .texels()
        .iter()
        .zip(live.texels())
        .filter(|(a, b)| a.shadowed != b.shadowed)
        .count();
    assert!(marked > 200, "{marked}");
    assert!(differ * 20 < marked, "{differ} of {marked}");
}

#[test]
fn contact_marks_do_not_stack() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let sun = tint_sun();
    let marks = [
        ContactMark::new(Vec3::new(1.0, 1.0, 0.0), Vec2::new(1.4, 1.1), CONTACT),
        // Overlapping the first, darker: the first mark wins where both cover.
        ContactMark::new(Vec3::new(1.6, 2.1, 0.0), Vec2::new(0.6, 0.6), [0.1; 3]),
    ];
    let frame = marked_scene(&sun, &marks);
    let basis = proj().basis();
    let (mut in_shadow, mut in_light, mut second) = (0, 0, 0);
    for y in 0..H {
        for x in 0..W {
            let t = frame.texel(x, y).unwrap();
            if !t.is_ground() {
                continue;
            }
            let p = frame.world_at(&basis, x, y).unwrap();
            let inside = |m: &ContactMark| {
                let u = (p.x - m.base.x) / m.half.x;
                let v = (p.y - m.base.y) / m.half.y;
                u * u + v * v <= 1.0
            };
            let want = if inside(&marks[0]) {
                in_shadow += usize::from(t.shadowed);
                in_light += usize::from(!t.shadowed);
                crate::shade::tinted(SAND, CONTACT)
            } else if inside(&marks[1]) {
                second += 1;
                crate::shade::tinted(SAND, [0.1; 3])
            } else if t.shadowed {
                crate::shade::tinted(SAND, CAST)
            } else {
                SAND
            };
            assert_eq!(t.color, want, "({x}, {y}) {p:?}");
        }
    }
    assert!(
        in_shadow > 10 && in_light > 10 && second > 5,
        "{in_shadow} {in_light} {second}"
    );
    // Laid and shaded again, nothing darkens twice.
    let mut again = marked_scene(&sun, &marks);
    again.contact_marks(&proj(), &marks);
    again.shade(&proj(), &grey_palette(), &sun, &IsoShading::default());
    assert_eq!(hash(&again), hash(&frame));
    // Without marks the frame is the tinted scene.
    assert_eq!(hash(&marked_scene(&sun, &[])), hash(&tinted_scene(&sun)));
}

// ---------------------------------------------------------------- ISO-32

const GLINT: [u8; 4] = [255, 250, 230, 255];

/// A ball and a capsule on a ramp floor under the default sun, painted with `ramp`, shaded with
/// dither off.
fn round_things(ramp: Ramp) -> IsoFrame {
    let mut palette = Palette::default();
    palette.add(ramp);
    let draws = vec![
        bx(
            Vec3::new(0.0, 0.0, -0.25),
            Vec3::new(6.0, 6.0, 0.25),
            Paint::Ramp(0),
        ),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(0.0, 0.0, 1.5),
                radius: 1.2,
            },
            Paint::Ramp(0),
        ),
        Draw::new(
            Prim::Capsule {
                a: Vec3::new(2.0, -1.0, 0.6),
                b: Vec3::new(2.0, 1.0, 0.6),
                radius: 0.5,
            },
            Paint::Ramp(0),
        ),
    ];
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    let shading = IsoShading {
        dither: false,
        ..IsoShading::default()
    };
    frame.shade(&proj(), &palette, &Sun::default(), &shading);
    frame
}

fn plain_ramp() -> Ramp {
    Ramp::generate([90, 140, 200, 255], 6, 0.4)
}

#[test]
fn gloss_paints_the_brightest_texels() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let above = 0.95;
    let frame = round_things(plain_ramp().with_gloss(Gloss::new(above, GLINT)));
    let plain = round_things(plain_ramp());
    let sun = Sun::default();
    let mut glints = 0;
    for (a, b) in plain.texels().iter().zip(frame.texels()) {
        let level = sun.light(a.normal(), true);
        if level > above {
            glints += 1;
            assert_eq!(b.color, GLINT);
        } else {
            assert_eq!(a.color, b.color);
        }
    }
    assert!(glints > 5, "{glints}");
    // The flat floor faces up, short of the level: no glint on it.
    assert!(sun.light(Vec3::new(0.0, 0.0, 1.0), true) < above);
}

#[test]
fn bounce_lifts_the_underside() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let bounce = Bounce::new(0.45, 0.4);
    let ramp = plain_ramp().with_bounce(bounce);
    let frame = round_things(ramp.clone());
    let plain = round_things(plain_ramp());
    let sun = Sun::default();
    let mut lifted = 0;
    for (a, b) in plain.texels().iter().zip(frame.texels()) {
        let n = a.normal();
        if a.ramp().is_none() || n.z >= 0.0 {
            assert_eq!(a.color, b.color);
            continue;
        }
        let level = sun.light(n, true).max(0.45 + 0.4 * -n.z);
        assert_eq!(b.color, ramp.pick(level, None));
        lifted += usize::from(a.color != b.color);
    }
    assert!(lifted > 30, "{lifted}");
    assert_eq!(bounce.level(Vec3::new(0.0, 0.0, 1.0)), None);
}

#[test]
fn ramps_without_them_are_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let plain = hash(&round_things(plain_ramp()));
    // A gloss no level reaches and a bounce of nothing change nothing; bad values are ignored.
    for ramp in [
        plain_ramp().with_gloss(Gloss::new(2.0, GLINT)),
        plain_ramp().with_bounce(Bounce::new(0.0, 0.0)),
        plain_ramp().with_gloss(Gloss::new(f32::NAN, GLINT)),
        plain_ramp().with_bounce(Bounce::new(f32::INFINITY, 1.0)),
    ] {
        assert_eq!(hash(&round_things(ramp)), plain);
    }
    assert!(plain_ramp().gloss().is_none() && plain_ramp().bounce().is_none());
    assert!(plain_ramp()
        .with_gloss(Gloss::new(f32::NAN, GLINT))
        .gloss()
        .is_none());
}

// ---------------------------------------------------------------- ISO-33

const WALL: [u8; 4] = [120, 110, 100, 255];
const CRATE: [u8; 4] = [160, 120, 60, 255];

/// A wall at the back and a crate in front of it, flat, drawn with `proj` over `ground` when
/// given, then edged with `style`.
fn edged(proj: &IsoProjection, ground: bool, style: &EdgeStyle) -> IsoFrame {
    let draws = [
        bx(
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(2.0, 0.3, 1.0),
            Paint::Flat(WALL),
        ),
        bx(
            Vec3::new(-0.5, 0.2, 0.4),
            Vec3::new(0.4, 0.4, 0.4),
            Paint::Flat(CRATE),
        ),
    ];
    let mut frame = IsoFrame::new(W, H);
    if ground {
        frame.draw_ground(proj, 0.0, sand);
    }
    frame.draw(proj, &draws);
    frame.edges(&IsoShading::default(), style);
    frame
}

fn tint_style() -> EdgeStyle {
    EdgeStyle {
        outline_tint: [0.68, 0.66, 0.76],
        behind_tint: [0.74, 0.72, 0.82],
        rim_toward: [255, 220, 150, 255],
        rim_mix: [0.3, 0.3, 0.22],
        ..EdgeStyle::default()
    }
    .tinted()
}

#[test]
fn replace_is_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let style = EdgeStyle::default();
    assert_eq!(style.mode, EdgeMode::Replace);
    assert!(!style.skip_ground && style.ground_slope == 0.0);
    // The tint fields do nothing in Replace mode (the hash goldens hold too).
    let plain = hash(&edged(&proj(), true, &style));
    let fields = EdgeStyle {
        mode: EdgeMode::Replace,
        ..tint_style()
    };
    assert_eq!(hash(&edged(&proj(), true, &fields)), plain);
}

#[test]
fn tint_multiplies_outlines() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let style = tint_style();
    // On empty paper the silhouettes Replace marks are outlined, tinted.
    let replaced = edged(&proj(), false, &EdgeStyle::default());
    let tinted = edged(&proj(), false, &style);
    let plain = edged(
        &proj(),
        false,
        &EdgeStyle {
            threshold: f32::INFINITY,
            ..EdgeStyle::default()
        },
    );
    let mut outlined = 0;
    for ((r, t), p) in replaced
        .texels()
        .iter()
        .zip(tinted.texels())
        .zip(plain.texels())
    {
        let edge = r.color != p.color;
        let silhouette = edge && t.color == crate::shade::tinted(p.color, style.outline_tint);
        outlined += usize::from(silhouette);
        if !edge {
            // Tint marks no pixel Replace leaves, but those behind a nearer object.
            assert!(
                t.color == p.color || t.color == crate::shade::tinted(p.color, style.behind_tint)
            );
        }
    }
    assert!(outlined > 50, "{outlined}");
    // No pixel took a Replace colour.
    let style_r = EdgeStyle::default();
    assert!(tinted
        .texels()
        .iter()
        .all(|t| t.color != style_r.outline && t.color != style_r.rim));
}

#[test]
fn behind_tint_marks_the_farther_object() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let style = tint_style();
    let frame = edged(&proj(), false, &style);
    let behind = crate::shade::tinted(WALL, style.behind_tint);
    let n = frame.texels().iter().filter(|t| t.color == behind).count();
    assert!(n > 5, "{n}");
    // Only wall pixels beside the crate take it.
    let w = W as i32;
    for (i, t) in frame.texels().iter().enumerate() {
        if t.color != behind {
            continue;
        }
        let (x, y) = (i as i32 % w, i as i32 / w);
        let near_crate = [(0, -1), (-1, 0), (1, 0), (0, 1)].iter().any(|(dx, dy)| {
            frame
                .texel((x + dx) as u32, (y + dy) as u32)
                .is_some_and(|n| n.depth - t.depth > style.threshold)
        });
        assert!(near_crate, "({x}, {y})");
    }
}

#[test]
fn rims_mix_toward_the_colour() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let style = tint_style();
    let frame = edged(&proj(), false, &style);
    let rim = crate::passes::mixed(CRATE, style.rim_toward, style.rim_mix);
    assert_eq!(rim, [189, 150, 80, 255]);
    let n = frame.texels().iter().filter(|t| t.color == rim).count();
    assert!(n > 5, "{n}");
    // The crate's pixels below or right of the wall are not rims.
    let w = W as i32;
    for (i, t) in frame.texels().iter().enumerate() {
        if t.color == rim {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let up = frame.texel(x as u32, (y - 1) as u32).unwrap();
            let left = frame.texel((x - 1) as u32, y as u32).unwrap();
            assert!(up.color == WALL || left.color == WALL || up.depth < t.depth - 0.3);
        }
    }
}

#[test]
fn ground_never_edges() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // At 4 pixels a metre the ground falls 0.43 m a row, past the threshold.
    let coarse = IsoProjection {
        origin: Vec2::new(80.0, 56.0),
        ..IsoProjection::dimetric_2to1(4.0)
    };
    // Ground pixels edged, away from the frame's border (past it counts as empty).
    let edged_ground = |f: &IsoFrame| {
        (1..H - 1)
            .flat_map(|y| (1..W - 1).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let t = f.texel(x, y).unwrap();
                t.is_ground() && t.color != SAND
            })
            .count()
    };
    let raw = edged(&coarse, true, &EdgeStyle::default());
    assert!(edged_ground(&raw) > 300, "{}", edged_ground(&raw));
    // With the ground's slope removed, flat ground does not edge; the objects still do.
    let level = EdgeStyle::default().with_ground_slope(&coarse);
    assert!((level.ground_slope - 3f32.sqrt() / 4.0).abs() < 1e-5);
    let flat = edged(&coarse, true, &level);
    assert_eq!(edged_ground(&flat), 0);
    assert!(flat
        .texels()
        .iter()
        .any(|t| !t.is_ground() && t.color == EdgeStyle::default().rim));
    // With skip_ground, no ground texel is an edge, in either mode.
    for style in [EdgeStyle::default(), tint_style()] {
        let skip = EdgeStyle {
            skip_ground: true,
            ..style
        };
        let f = edged(&proj(), true, &skip);
        assert!(f.texels().iter().all(|t| !t.is_ground() || t.color == SAND));
        assert!(f
            .texels()
            .iter()
            .any(|t| !t.is_ground() && t.color != WALL && t.color != CRATE));
    }
}

// ---------------------------------------------------------------- ISO-35

pub(crate) const NIGHT_MUL: [f32; 3] = [0.26, 0.30, 0.50];
pub(crate) const NIGHT_ADD: [f32; 3] = [10.0, 12.0, 30.0];

/// Sand under a ramp tower and a ramp crate, shaded under the default sun: a finished picture
/// for the light pass.
pub(crate) fn finished() -> IsoFrame {
    let mut palette = grey_palette();
    palette.add(Ramp::generate([220, 200, 90, 255], 4, 0.2));
    let draws = vec![
        bx(
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.5, 0.5, 1.0),
            Paint::Ramp(0),
        ),
        bx(
            Vec3::new(-1.5, 1.0, 0.3),
            Vec3::new(0.3, 0.3, 0.3),
            Paint::Ramp(1),
        ),
    ];
    let mut frame = IsoFrame::new(W, H);
    frame.draw_ground(&proj(), 0.0, sand);
    frame.draw(&proj(), &draws);
    frame.shade(&proj(), &palette, &Sun::default(), &IsoShading::default());
    frame
}

pub(crate) fn graded(c: [u8; 4]) -> [u8; 4] {
    let ch = |i: usize| (f32::from(c[i]) * NIGHT_MUL[i] + NIGHT_ADD[i]).round() as u8;
    [ch(0), ch(1), ch(2), c[3]]
}

#[test]
fn a_grade_maps_each_channel() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let before = finished();
    let mut after = finished();
    let night = IsoLights::default().with_grade(SceneGrade::new(NIGHT_MUL, NIGHT_ADD));
    assert!(!night.is_daylight());
    after.light(&proj(), &night);
    for (a, b) in before.texels().iter().zip(after.texels()) {
        assert_eq!(
            b.color,
            if a.is_empty() {
                a.color
            } else {
                graded(a.color)
            }
        );
    }
    // Sand: 200 × 0.26 + 10 = 62, 180 × 0.3 + 12 = 66, 140 × 0.5 + 30 = 100.
    assert_eq!(graded(SAND), [62, 66, 100, 255]);
    // It stacks after the ambient: the ambient's multiply, then the grade.
    let mut dusk = finished();
    let mut lights =
        IsoLights::new([0.5, 0.5, 0.5]).with_grade(SceneGrade::new(NIGHT_MUL, NIGHT_ADD));
    dusk.light(&proj(), &lights);
    let sand_at = |f: &IsoFrame| f.texels().iter().find(|t| t.is_ground()).unwrap().color;
    assert_eq!(sand_at(&dusk), [36, 39, 65, 255]);
    // A picture without depth is graded too.
    let mut rgba = [SAND, [0, 0, 0, 0]].concat();
    lights.ambient = [1.0; 3];
    light_rgba(&mut rgba, 2, &proj(), 0.0, &lights);
    assert_eq!(rgba, [[62, 66, 100, 255], [0, 0, 0, 0]].concat());
}

#[test]
fn kept_paints_are_not_graded() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let before = finished();
    let mut after = finished();
    let keep = Paint::Ramp(1).code();
    let night =
        IsoLights::default().with_grade(SceneGrade::new(NIGHT_MUL, NIGHT_ADD).keeping([keep]));
    after.light(&proj(), &night);
    let mut kept = 0;
    for (a, b) in before.texels().iter().zip(after.texels()) {
        if a.paint == keep {
            kept += 1;
            assert_eq!(a.color, b.color);
        } else if !a.is_empty() {
            assert_eq!(b.color, graded(a.color));
        }
    }
    assert!(kept > 50, "{kept}");
}

#[test]
fn pools_lift_toward_the_ungraded_colour() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let before = finished();
    let mut after = finished();
    let centre = Vec3::new(-2.0, 2.0, 0.0);
    let mut night = IsoLights::default()
        .with_grade(SceneGrade::new(NIGHT_MUL, NIGHT_ADD))
        .with_bands(3);
    night.add(PointLight::new(centre, 3.0).with_inner(0.3));
    after.light(&proj(), &night);
    let basis = proj().basis();
    let (mut inner, mut outer, mut between) = (0, 0, 0);
    for y in 0..H {
        for x in 0..W {
            let (a, b) = (before.texel(x, y).unwrap(), after.texel(x, y).unwrap());
            if !a.is_ground() {
                continue;
            }
            let d = (before.world_at(&basis, x, y).unwrap() - centre).length();
            if d <= 0.9 {
                // Full strength: the ungraded colour.
                inner += 1;
                assert_eq!(b.color, a.color);
            } else if d >= 3.0 {
                outer += 1;
                assert_eq!(b.color, graded(a.color));
            } else {
                // Between the graded and the ungraded colour, channel by channel.
                between += 1;
                let g = graded(a.color);
                for ((gc, ac), bc) in g.iter().zip(a.color).zip(b.color).take(3) {
                    let (lo, hi) = (*gc.min(&ac), *gc.max(&ac));
                    assert!((lo..=hi).contains(&bc), "{:?} {:?}", a.color, b.color);
                }
            }
        }
    }
    assert!(
        inner > 20 && outer > 1000 && between > 100,
        "{inner} {outer} {between}"
    );
}

#[test]
fn an_identity_grade_changes_nothing() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut lights = IsoLights::new([0.4, 0.45, 0.6]).with_bands(4);
    lights.add(PointLight::new(Vec3::new(0.0, 1.0, 0.5), 2.5));
    let mut plain = finished();
    plain.light(&proj(), &lights);
    let mut graded = finished();
    graded.light(
        &proj(),
        &lights
            .clone()
            .with_grade(SceneGrade::new([1.0; 3], [0.0; 3])),
    );
    assert_eq!(hash(&plain), hash(&graded));
    assert!(IsoLights::default()
        .with_grade(SceneGrade::new([1.0; 3], [0.0; 3]))
        .is_daylight());
}
