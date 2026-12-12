//! ISO-15 (side paint and shadow receivers), ISO-16 (baked shadows), ISO-17 (parallel
//! compose), ISO-18 (surface grain) and ISO-19 (the ground layer).

use euc_kernel::{JobMode, JobSystem};
use euc_math::{Vec2, Vec3};
use euc_tilemap::ExploreMask;

use crate::bake_tests::{dynamic, CHUNK, VIEW};
use crate::frame_tests::{hash, BLUE, GOLD, GREEN, GREY, RED};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, reveal_anchors, ChunkCache, ChunkKey, CutAway, Draw, Grain, GroundPaint,
    GroundSample, IsoCamera, IsoFrame, IsoProjection, IsoShading, Paint, Palette, Prim, Ramp,
    ShadowPass, ShadowReceivers, Sun, Sway, Texel,
};

const W: u32 = 160;
const H: u32 = 96;
const FOG: [u8; 4] = [10, 10, 30, 255];
const PINK: [u8; 4] = [250, 60, 200, 255];

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

fn low_sun() -> Sun {
    Sun {
        // Behind the scene from the camera (which looks from +x +y), so shadows fall toward it.
        direction: Vec3::new(-0.6, -0.4, 0.6),
        ambient: 0.25,
        ..Sun::default()
    }
}

fn flat_ground(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat(GREY)))
}

fn colours(frame: &IsoFrame) -> Vec<[u8; 4]> {
    frame.texels().iter().map(|t| t.color).collect()
}

fn count(frame: &IsoFrame, c: [u8; 4]) -> usize {
    frame.texels().iter().filter(|t| t.color == c).count()
}

fn gabled(side: Option<Paint>) -> Vec<Draw<'static>> {
    let body = Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, 0.75),
            half: Vec3::new(1.5, 1.0, 0.75),
            yaw: 0.3,
        },
        Paint::Flat(RED),
    );
    let roof = Draw::new(
        Prim::Roof {
            base: Vec3::new(0.0, 0.0, 1.5),
            half: Vec2::new(1.5, 1.0),
            height: 1.0,
            yaw: 0.3,
        },
        Paint::Flat(BLUE),
    );
    let ball = Draw::new(
        Prim::Sphere {
            center: Vec3::new(3.0, -1.0, 0.5),
            radius: 0.5,
        },
        Paint::Flat(GOLD),
    );
    match side {
        Some(s) => vec![
            body.with_side_paint(s),
            roof.with_side_paint(s),
            ball.with_side_paint(s),
        ],
        None => vec![body, roof, ball],
    }
}

// ---------------------------------------------------------------- ISO-15

#[test]
fn side_paint_colours_upright_faces_only() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut plain = IsoFrame::new(W, H);
    plain.draw(&proj(), &gabled(None));
    let mut sided = IsoFrame::new(W, H);
    sided.draw(&proj(), &gabled(Some(Paint::Flat(GREEN))));
    let mut changed = 0;
    for (p, s) in plain.texels().iter().zip(sided.texels()) {
        assert_eq!(p.depth.to_bits(), s.depth.to_bits());
        assert_eq!(p.normal, s.normal);
        if p.color == s.color {
            continue;
        }
        changed += 1;
        // Only upright faces of the box and roof changed: the walls and the gable ends.
        assert_eq!(s.color, GREEN);
        assert_eq!(p.normal[2], 0, "{p:?}");
        assert!(p.color == RED || p.color == BLUE, "{p:?}");
    }
    let gable_ends = plain
        .texels()
        .iter()
        .zip(sided.texels())
        .filter(|(p, s)| p.color == BLUE && s.color == GREEN)
        .count();
    assert!(gable_ends > 10, "{gable_ends}");
    // The walls changed, the box's top did not exist under the roof, and every slope stayed.
    assert_eq!(count(&sided, RED), 0);
    assert!(count(&sided, BLUE) > 100);
    assert!(changed > 200, "{changed}");
    // The sphere has no upright faces.
    assert_eq!(count(&plain, GOLD), count(&sided, GOLD));
    // A box with a side paint keeps its main paint on top.
    let mut top = IsoFrame::new(W, H);
    top.draw(
        &proj(),
        &[Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, 0.5),
                half: Vec3::new(1.0, 1.0, 0.5),
                yaw: 0.0,
            },
            Paint::Flat(RED),
        )
        .with_side_paint(Paint::Flat(GREEN))],
    );
    assert!(top
        .texels()
        .iter()
        .any(|t| t.color == RED && t.normal[2] == 127));
    assert!(top
        .texels()
        .iter()
        .all(|t| t.color != RED || t.normal[2] == 127));
}

/// Ground from the ground pass, a box standing on it and a ball floating above it.
fn shadow_scene(frame: &mut IsoFrame) -> (Vec<Draw<'static>>, Vec<Draw<'static>>) {
    frame.draw_ground(&proj(), 0.0, flat_ground);
    let props = vec![Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, 0.5),
            half: Vec3::new(1.0, 1.0, 0.5),
            yaw: 0.0,
        },
        Paint::Flat(RED),
    )];
    let ball = vec![Draw::new(
        Prim::Sphere {
            // Up the sunlight from the box's top, so its shadow falls on it.
            center: Vec3::new(-1.22, -0.98, 1.72),
            radius: 0.4,
        },
        Paint::Flat(GOLD),
    )];
    frame.draw(&proj(), &props);
    frame.draw(&proj(), &ball);
    let mut casters = props;
    casters.extend(ball.iter().copied());
    (casters, ball)
}

fn shadowed(frame: &IsoFrame, pick: impl Fn(&Texel) -> bool) -> usize {
    frame
        .texels()
        .iter()
        .filter(|t| t.shadowed && pick(t))
        .count()
}

#[test]
fn shadow_receivers_keep_to_the_ground_or_to_paints() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = IsoFrame::new(W, H);
    let (casters, _) = shadow_scene(&mut all);
    let n = all.shadows_with(&proj(), &low_sun(), &casters, &ShadowPass::default());
    assert_eq!(n as usize, shadowed(&all, |_| true));
    assert!(shadowed(&all, Texel::is_ground) > 50);
    // The ball shades the box's top.
    assert!(shadowed(&all, |t| t.color == RED) > 5);

    let mut ground = IsoFrame::new(W, H);
    shadow_scene(&mut ground);
    ground.shadows_with(
        &proj(),
        &low_sun(),
        &casters,
        &ShadowPass::new(ShadowReceivers::Ground),
    );
    assert_eq!(shadowed(&ground, |t| !t.is_ground()), 0);
    assert_eq!(
        shadowed(&ground, Texel::is_ground),
        shadowed(&all, Texel::is_ground)
    );

    let mut red = IsoFrame::new(W, H);
    shadow_scene(&mut red);
    red.shadows_with(
        &proj(),
        &low_sun(),
        &casters,
        &ShadowPass::new(ShadowReceivers::Paints(vec![Paint::Flat(RED).code()])),
    );
    // Flat paints share one code, so every flat texel receives: the ground's is flat too.
    assert_eq!(shadowed(&red, |_| true), shadowed(&all, |_| true));
    let none = ShadowReceivers::Paints(vec![Paint::Ramp(9).code()]);
    red.shadows_with(&proj(), &low_sun(), &casters, &ShadowPass::new(none));
    assert_eq!(shadowed(&red, |_| true), 0);
}

#[test]
fn a_keeping_pass_adds_to_the_marks_already_there() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut frame = IsoFrame::new(W, H);
    let (casters, ball) = shadow_scene(&mut frame);
    // Marks from somewhere else (a bake) on a band of rows.
    for t in &mut frame.texels_mut()[(W * 10) as usize..(W * 12) as usize] {
        t.shadowed = !t.is_empty();
    }
    let before: Vec<bool> = frame.texels().iter().map(|t| t.shadowed).collect();
    let pass = ShadowPass::default().keeping();
    frame.shadows_with(&proj(), &low_sun(), &ball, &pass);
    let mut added = 0;
    for (t, b) in frame.texels().iter().zip(&before) {
        assert!(t.shadowed || !b, "a kept mark was cleared");
        added += usize::from(t.shadowed && !b);
    }
    assert!(added > 20, "{added}");
    // Without keeping, the band's marks go where nothing casts on them.
    frame.shadows_with(
        &proj(),
        &low_sun(),
        &casters,
        &ShadowPass::new(ShadowReceivers::Ground),
    );
    assert!(frame.texels()[(W * 10) as usize..(W * 12) as usize]
        .iter()
        .any(|t| !t.shadowed && !t.is_empty()));
    // No casters at all: a replacing pass clears, a keeping one keeps.
    let marked = shadowed(&frame, |_| true);
    frame.shadows_with(&proj(), &low_sun(), &[], &pass);
    assert_eq!(shadowed(&frame, |_| true), marked);
    frame.shadows_with(&proj(), &low_sun(), &[], &ShadowPass::default());
    assert_eq!(shadowed(&frame, |_| true), 0);
}

#[test]
fn shadows_framed_on_the_casters_match_the_whole_frame_pass() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut a = IsoFrame::new(W, H);
    let (casters, _) = shadow_scene(&mut a);
    let mut b = IsoFrame::new(W, H);
    shadow_scene(&mut b);
    a.shadows(&proj(), &low_sun(), &casters);
    b.shadows_with(&proj(), &low_sun(), &casters, &ShadowPass::default());
    let marked = shadowed(&a, |_| true);
    let differ = a
        .texels()
        .iter()
        .zip(b.texels())
        .filter(|(x, y)| x.shadowed != y.shadowed)
        .count();
    // The sun's view is framed on other bounds, so only texels on a shadow's edge may differ.
    assert!(marked > 100, "{marked}");
    assert!(differ * 10 < marked, "{differ} of {marked}");
}

// ---------------------------------------------------------------- ISO-16

/// Tall posts on a ground of chunks, one per chunk, standing near the chunk's east edge so
/// their shadows (the sun is in the west) reach into the chunk to the east.
fn posts(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    out.push(Draw::new(
        Prim::Cylinder {
            base: Vec3::new(base.x + CHUNK - 0.6, base.y + 1.0 + (key.x & 1) as f32, 0.0),
            radius: 0.35,
            height: 2.0,
        },
        Paint::Flat(RED),
    ));
}

fn shadow_cache() -> ChunkCache {
    ChunkCache::new(IsoProjection::dimetric_2to1(12.0), CHUNK, 2.0, usize::MAX)
        .with_baked_shadows(low_sun(), ShadowReceivers::Ground)
}

#[test]
fn the_shadow_reach_follows_the_sun_and_the_tallest_scenery() {
    let cache = shadow_cache();
    // 2 m high, a sun 0.6 up and 0.76 across: 2.54 m, one 4 m chunk.
    assert_eq!(cache.shadow_reach(), 1);
    let tall = ChunkCache::new(IsoProjection::dimetric_2to1(12.0), CHUNK, 9.0, usize::MAX)
        .with_baked_shadows(low_sun(), ShadowReceivers::All);
    assert_eq!(tall.shadow_reach(), 3);
    let plain = ChunkCache::new(IsoProjection::dimetric_2to1(12.0), CHUNK, 9.0, usize::MAX);
    assert_eq!(plain.shadow_reach(), 0);
    assert!(plain.baked_shadows().is_none());
    assert_eq!(
        cache.baked_shadows().map(|(_, r)| r.clone()),
        Some(ShadowReceivers::Ground)
    );
}

#[test]
fn baked_shadows_match_a_live_pass_and_reach_across_chunks() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = shadow_cache();
    for center in [(0.0, 0.0), (37.0, -21.0)] {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        cache.update_with_ground(&proj, VIEW, 1, posts, flat_ground);
        let mut baked = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut baked, &proj);

        // A live frame of the same chunks, with every post that may cast into them.
        let mut live = IsoFrame::new(VIEW[0], VIEW[1]);
        live.draw_ground(&proj, 0.0, |g| {
            cache
                .is_baked(cache.chunk_of(g.world))
                .then(|| flat_ground(g))
                .flatten()
        });
        let keys: Vec<ChunkKey> = cache.keys().collect();
        let mut drawn = Vec::new();
        for key in &keys {
            posts(*key, &mut drawn);
        }
        live.draw(&proj, &drawn);
        let mut casters = Vec::new();
        let lo = keys
            .iter()
            .fold((i32::MAX, i32::MAX), |a, k| (a.0.min(k.x), a.1.min(k.y)));
        let hi = keys
            .iter()
            .fold((i32::MIN, i32::MIN), |a, k| (a.0.max(k.x), a.1.max(k.y)));
        for y in lo.1 - 1..=hi.1 + 1 {
            for x in lo.0 - 1..=hi.0 + 1 {
                posts(ChunkKey { x, y }, &mut casters);
            }
        }
        live.shadows_with(
            &proj,
            &low_sun(),
            &casters,
            &ShadowPass::new(ShadowReceivers::Ground),
        );
        assert_eq!(colours(&baked), colours(&live), "{center:?}");
        let marked = shadowed(&live, |_| true);
        let differ = baked
            .texels()
            .iter()
            .zip(live.texels())
            .filter(|(a, b)| a.shadowed != b.shadowed)
            .count();
        assert!(marked > 200, "{marked}");
        assert!(differ * 10 < marked, "{differ} of {marked} at {center:?}");
        assert_eq!(shadowed(&baked, |t| !t.is_ground()), 0);
    }
    // A post's shadow falls into the chunk east of it: chunk (1, 0) has shadowed ground near
    // its west edge, from the post of chunk (0, 0).
    let mut one = IsoFrame::new(VIEW[0], VIEW[1]);
    cam.look_at_px(Vec2::ZERO);
    let proj = cam.view_projection();
    cache.update_with_ground(&proj, VIEW, 1, posts, flat_ground);
    cache.compose(&mut one, &proj);
    let basis = proj.basis();
    let near_edge = (0..VIEW[1])
        .flat_map(|y| (0..VIEW[0]).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let t = one.texel(x, y).unwrap();
            let p = one.world_at(&basis, x, y);
            t.shadowed
                && p.is_some_and(|p| p.x > CHUNK && p.x < CHUNK + 1.0 && p.y > 0.0 && p.y < CHUNK)
        })
        .count();
    assert!(near_edge > 0);
}

#[test]
fn a_moving_caster_adds_its_shadow_to_the_baked_ones() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    cam.look_at_px(Vec2::ZERO);
    let proj = cam.view_projection();
    let mut cache = shadow_cache();
    cache.update_with_ground(&proj, VIEW, 1, posts, flat_ground);
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut frame, &proj);
    let baked: Vec<bool> = frame.texels().iter().map(|t| t.shadowed).collect();
    let movers = dynamic();
    frame.draw(&proj, &movers);
    frame.shadows_with(
        &proj,
        &low_sun(),
        &movers,
        &ShadowPass::new(ShadowReceivers::Ground).keeping(),
    );
    let mut added = 0;
    for (t, b) in frame.texels().iter().zip(&baked) {
        if *b && t.is_ground() {
            assert!(t.shadowed, "a baked shadow was lost");
        }
        added += usize::from(t.shadowed && !b);
    }
    assert!(added > 10, "{added}");
}

#[test]
fn invalidating_a_chunk_drops_the_chunks_its_shadow_reaches() {
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    cam.look_at_px(Vec2::ZERO);
    let proj = cam.view_projection();
    let mut cache = shadow_cache();
    cache.update(&proj, VIEW, 1, posts);
    let key = cache.keys().nth(5).unwrap();
    cache.invalidate(key);
    for y in -1..=1 {
        for x in -1..=1 {
            assert!(!cache.is_baked(ChunkKey {
                x: key.x + x,
                y: key.y + y
            }));
        }
    }
    let far = ChunkKey {
        x: key.x + 2,
        y: key.y,
    };
    assert_eq!(
        cache.is_baked(far),
        cache.chunks_near(&proj, VIEW, 1).contains(&far)
    );
    // The neighbours ask for their scenery again, and so does every chunk within reach.
    let mut asked = Vec::new();
    cache.update(&proj, VIEW, 1, |k, out| {
        asked.push(k);
        posts(k, out);
    });
    assert!(asked.contains(&key));
    assert!(asked.len() > 9, "{}", asked.len());
}

// ---------------------------------------------------------------- ISO-17

fn layered_scenery(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    posts(key, out);
    let c = Vec2::new((key.x as f32 + 0.5) * CHUNK, (key.y as f32 + 0.5) * CHUNK);
    out.push(
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(c.x, c.y, 1.2),
                radius: 0.7,
            },
            Paint::Flat(GREEN),
        )
        .with_anchor(c)
        .with_sway(Sway::new((key.x & 3) as u8, 1)),
    );
}

#[test]
fn parallel_compose_equals_compose_in_every_layer_and_mode() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    cam.look_at_px(Vec2::new(13.0, -7.0));
    let proj = cam.view_projection();
    for layers in 0..4 {
        let (under, ground) = (layers & 1 != 0, layers & 2 != 0);
        let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX)
            .with_baked_shadows(low_sun(), ShadowReceivers::All);
        if under {
            cache = cache.with_under_layer();
        }
        if ground {
            cache = cache.with_ground_layer();
        }
        cache.update_with_ground(&proj, VIEW, 1, layered_scenery, flat_ground);
        cache.set_flutter_step(3);
        let frame = || {
            let f = if under {
                IsoFrame::with_under_layer(VIEW[0], VIEW[1])
            } else {
                IsoFrame::new(VIEW[0], VIEW[1])
            };
            if ground {
                f.with_ground_layer()
            } else {
                f
            }
        };
        let mut serial = frame();
        cache.compose(&mut serial, &proj);
        for mode in [
            JobMode::Normal,
            JobMode::Deterministic {
                single_thread: false,
            },
            JobMode::Deterministic {
                single_thread: true,
            },
            JobMode::Shuffle { seed: 3 },
        ] {
            let jobs = JobSystem::with_mode(4, mode);
            let mut parallel = frame();
            // Leftovers from an earlier frame are cleared.
            parallel.texels_mut()[0].color = PINK;
            cache.compose_parallel(&jobs, &mut parallel, &proj);
            assert_eq!(parallel.texels(), serial.texels(), "{layers} {mode:?}");
            assert_eq!(parallel.under(), serial.under(), "{layers} {mode:?}");
            assert_eq!(parallel.ground(), serial.ground(), "{layers} {mode:?}");
        }
        assert!(serial.texels().iter().any(|t| t.shadowed));
        assert_eq!(serial.has_ground_layer(), ground);
    }
}

// ---------------------------------------------------------------- ISO-18

fn wall_palette(grain: Option<Grain>) -> Palette {
    let ramp = Ramp::generate([150, 110, 70, 255], 6, 0.3);
    let mut palette = Palette::default();
    palette.add(match grain {
        Some(g) => ramp.with_grain(g),
        None => ramp,
    });
    palette
}

fn wall(yaw: f32) -> Vec<Draw<'static>> {
    vec![Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, 1.5),
            half: Vec3::new(3.0, 0.3, 1.5),
            yaw,
        },
        Paint::Ramp(0),
    )]
}

fn shaded(p: &IsoProjection, palette: &Palette, draws: &[Draw<'_>]) -> IsoFrame {
    let mut frame = IsoFrame::new(W, H);
    frame.draw(p, draws);
    frame.shade(p, palette, &Sun::default(), &IsoShading::default());
    frame
}

#[test]
fn grain_lies_along_the_surface_at_any_yaw() {
    let planks = Grain::new(Vec2::new(2.0, 0.2), 1.0).with_seed(5);
    let wall_normal = Vec3::new(0.0, -1.0, 0.0);
    // Along the wall (x) the noise barely moves over 5 cm; up it (z) it moves a cell in 20 cm.
    let (mut along, mut up) = (0.0, 0.0);
    for i in 0..200 {
        let p = Vec3::new(i as f32 * 0.37, -0.3, i as f32 * 0.11);
        let o = planks.offset(p, wall_normal);
        assert!((-1.0..=1.0).contains(&o));
        along += (planks.offset(p + Vec3::new(0.05, 0.0, 0.0), wall_normal) - o).abs();
        up += (planks.offset(p + Vec3::new(0.0, 0.0, 0.05), wall_normal) - o).abs();
    }
    assert!(up > along * 4.0, "{up} {along}");
    // Turning the point and its surface about the vertical keeps the offset.
    for yaw in [0.4f32, 1.3, 2.9] {
        let (c, s) = (yaw.cos(), yaw.sin());
        let turn = |v: Vec3| Vec3::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z);
        for i in 0..50 {
            let p = Vec3::new(i as f32 * 0.21, -0.3, 0.3 + i as f32 * 0.05);
            let a = planks.offset(p, wall_normal);
            let b = planks.offset(turn(p), turn(wall_normal));
            assert!((a - b).abs() < 1e-3, "{yaw} {i} {a} {b}");
        }
    }
    // No cell or no strength is no grain.
    assert_eq!(
        Grain::new(Vec2::new(0.0, 1.0), 1.0).offset(Vec3::ONE, Vec3::Z),
        0.0
    );
    assert_eq!(Grain::new(Vec2::ONE, 0.0).offset(Vec3::ONE, Vec3::Z), 0.0);
}

#[test]
fn a_grained_ramp_varies_its_steps_and_stays_fixed_to_the_world() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let plain = shaded(&proj(), &wall_palette(None), &wall(0.4));
    let none = shaded(
        &proj(),
        &wall_palette(Some(Grain::new(Vec2::new(2.0, 0.2), 0.0))),
        &wall(0.4),
    );
    assert_eq!(hash(&plain), hash(&none));
    let grain = Grain::new(Vec2::new(2.0, 0.2), 1.5).with_seed(9);
    let grained = shaded(&proj(), &wall_palette(Some(grain)), &wall(0.4));
    let differ = plain
        .texels()
        .iter()
        .zip(grained.texels())
        .filter(|(a, b)| a.color != b.color)
        .count();
    assert!(differ > 100, "{differ}");
    // Moving the camera by whole pixels moves the grain with the picture.
    let moved = IsoProjection {
        origin: proj().origin + Vec2::new(8.0, 4.0),
        ..proj()
    };
    let shifted = shaded(&moved, &wall_palette(Some(grain)), &wall(0.4));
    for y in 0..H - 4 {
        for x in 0..W - 8 {
            let a = grained.texel(x, y).unwrap();
            let b = shifted.texel(x + 8, y + 4).unwrap();
            assert_eq!(a.color, b.color, "{x} {y}");
        }
    }
    // A game's own offset: zero changes nothing, a whole step up lightens.
    let mut zero = IsoFrame::new(W, H);
    zero.draw(&proj(), &wall(0.4));
    zero.shade_with(
        &proj(),
        &wall_palette(None),
        &Sun::default(),
        &IsoShading::default(),
        &|_, _, _| 0.0,
    );
    assert_eq!(hash(&zero), hash(&plain));
    let mut up = IsoFrame::new(W, H);
    up.draw(&proj(), &wall(0.4));
    up.shade_with(
        &proj(),
        &wall_palette(None),
        &Sun::default(),
        &IsoShading::default(),
        &|ramp, _, _| if ramp == 0 { 1.0 } else { 0.0 },
    );
    let lighter = plain
        .texels()
        .iter()
        .zip(up.texels())
        .filter(|(a, b)| crate::lightness(b.color) > crate::lightness(a.color))
        .count();
    assert!(lighter > 100, "{lighter}");
}

// ---------------------------------------------------------------- ISO-19

fn tree(at: Vec2, anchor: Vec2) -> Draw<'static> {
    Draw::new(
        Prim::Sphere {
            center: Vec3::new(at.x, at.y, 1.2),
            radius: 1.0,
        },
        Paint::Flat(GREEN),
    )
    .with_anchor(anchor)
}

fn shed(at: Vec2, anchor: Vec2) -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center: Vec3::new(at.x, at.y, 1.0),
            half: Vec3::new(1.2, 1.2, 1.0),
            yaw: 0.0,
        },
        Paint::Flat(RED),
    )
    .with_anchor(anchor)
}

fn seen_disc(radius: f32) -> ExploreMask {
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, radius, 1.0);
    mask
}

/// An unseen tree standing in front of an unseen shed, on seen ground.
fn tree_before_shed(frame: &mut IsoFrame) {
    // Two objects, each anchored to unseen ground of its own.
    let (shed_at, tree_at) = (Vec2::new(14.0, 14.0), Vec2::new(-14.0, 14.0));
    frame.draw_ground(&proj(), 0.0, flat_ground);
    // The tree stands toward the camera from the shed, so it hides part of it.
    let t = proj().basis().toward_camera();
    let toward = Vec2::new(t.x, t.y) * (1.8 / Vec2::new(t.x, t.y).length());
    frame.draw(&proj(), &[shed(Vec2::ZERO, shed_at), tree(toward, tree_at)]);
}

#[test]
fn a_ground_layer_keeps_the_ground_under_everything() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mut frame = IsoFrame::with_under_layer(W, H).with_ground_layer();
    tree_before_shed(&mut frame);
    let mut bare = IsoFrame::new(W, H);
    bare.draw_ground(&proj(), 0.0, flat_ground);
    assert_eq!(frame.ground().unwrap(), bare.texels());
    assert!(frame.texels().iter().all(|t| !t.is_empty()));
    assert!(frame.texels().iter().any(|t| !t.is_ground()));
    // Without the layer nothing changes in the other two.
    let mut two = IsoFrame::with_under_layer(W, H);
    tree_before_shed(&mut two);
    assert_eq!(two.texels(), frame.texels());
    assert_eq!(two.under(), frame.under());
    assert!(two.ground().is_none() && !two.has_ground_layer());
    // Ground texels carry the ground flag.
    assert!(bare.texels().iter().all(Texel::is_ground));
}

#[test]
fn an_unseen_tree_before_an_unseen_shed_falls_through_to_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mask = seen_disc(12.0);
    let mut bare = IsoFrame::new(W, H);
    bare.draw_ground(&proj(), 0.0, flat_ground);
    draw_explore_mask(&mut bare, &proj(), &mask, FOG);

    // One layer: where the tree stands before the shed, the shed's texels fog.
    let mut two = IsoFrame::with_under_layer(W, H);
    tree_before_shed(&mut two);
    let tree_pixels = two.texels().iter().filter(|t| t.color == GREEN).count();
    let both = two
        .texels()
        .iter()
        .zip(two.under().unwrap())
        .filter(|(t, u)| t.color == GREEN && u.color == RED)
        .count();
    assert!(both > 20 && tree_pixels > both, "{both} {tree_pixels}");
    reveal_anchors(&mut two, &proj(), &mask);
    draw_explore_mask(&mut two, &proj(), &mask, FOG);
    assert_ne!(colours(&two), colours(&bare));

    // With a ground layer every pixel ends on the ground.
    let mut three = IsoFrame::with_under_layer(W, H).with_ground_layer();
    tree_before_shed(&mut three);
    reveal_anchors(&mut three, &proj(), &mask);
    draw_explore_mask(&mut three, &proj(), &mask, FOG);
    assert_eq!(colours(&three), colours(&bare));
    assert!(three.texels().iter().all(Texel::is_ground));
}

#[test]
fn a_cut_away_falls_to_ground_where_the_under_layer_is_empty() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let block = Draw::new(
        Prim::Box {
            // Floating a little, so none of it is as low as the cut's floor.
            center: Vec3::new(0.0, 0.0, 1.3),
            half: Vec3::new(1.5, 1.5, 1.0),
            yaw: 0.0,
        },
        Paint::Flat(RED),
    );
    let center = proj().world_to_screen(Vec3::new(0.0, 0.0, 1.3));
    let mut cut = CutAway::new(center, Vec2::new(80.0, 80.0), f32::NEG_INFINITY);
    cut.density = 1.0;
    // No under layer: a cut pixel takes the ground layer's texel.
    let mut frame = IsoFrame::new(W, H).with_ground_layer();
    frame.draw_ground(&proj(), 0.0, flat_ground);
    frame.draw(&proj(), &[block]);
    let block_pixels = count(&frame, RED);
    assert!(block_pixels > 100);
    let n = frame.cut_away(&proj(), &cut);
    assert_eq!(n as usize, block_pixels);
    let mut bare = IsoFrame::new(W, H);
    bare.draw_ground(&proj(), 0.0, flat_ground);
    assert_eq!(colours(&frame), colours(&bare));
    // Without the layer the cut pixels empty, as before.
    let mut plain = IsoFrame::new(W, H);
    plain.draw_ground(&proj(), 0.0, flat_ground);
    plain.draw(&proj(), &[block]);
    plain.cut_away(&proj(), &cut);
    assert_eq!(
        plain.texels().iter().filter(|t| t.is_empty()).count(),
        block_pixels
    );
}

#[test]
fn a_baked_ground_layer_equals_a_live_one_and_water_repaints_in_it() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX)
        .with_under_layer()
        .with_ground_layer();
    assert!(cache.has_ground_layer());
    let water = |g: GroundSample| {
        Some(if g.world.x < 0.0 {
            GroundPaint::animated(Paint::Flat(BLUE))
        } else {
            GroundPaint::still(Paint::Flat(GREY))
        })
    };
    for center in [(0.0, 0.0), (-29.0, 17.0)] {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        cache.update_with_ground(&proj, VIEW, 1, posts, water);
        let mut baked = IsoFrame::with_under_layer(VIEW[0], VIEW[1]).with_ground_layer();
        cache.compose(&mut baked, &proj);

        let mut live = IsoFrame::with_under_layer(VIEW[0], VIEW[1]).with_ground_layer();
        live.draw_ground(&proj, 0.0, |g| {
            cache
                .is_baked(cache.chunk_of(g.world))
                .then(|| water(g))
                .flatten()
        });
        let mut all = Vec::new();
        for key in cache.keys() {
            posts(key, &mut all);
        }
        live.draw(&proj, &all);
        assert_eq!(baked.ground(), live.ground(), "{center:?}");
        assert_eq!(baked.texels(), live.texels(), "{center:?}");
        let pink = |_: GroundSample| Some(Paint::Flat(PINK));
        let n = baked.repaint_animated(&proj, pink);
        assert_eq!(n, live.repaint_animated(&proj, pink));
        assert!(baked.ground().unwrap().iter().any(|t| t.color == PINK));
        assert_eq!(baked.ground(), live.ground());
    }
}
