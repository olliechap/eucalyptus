use euc_math::{HashRng, StreamId, Vec2, Vec3};
use euc_tilemap::ExploreMask;

use crate::frame_tests::{hash, person, BLUE, GOLD, GREEN, GREY, RED};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, sway_offset, ChunkCache, ChunkKey, Decal, Draw, GroundPaint, GroundSample,
    IsoCamera, IsoFrame, IsoImage, IsoProjection, Paint, Prim, Sway, Texel, FLUTTER_FPS,
};

pub(crate) const CHUNK: f32 = 4.0;

/// A chunk's generated scenery: its ground tile and a few props, some crossing its edges.
pub(crate) fn scenery<'a>(key: ChunkKey, img: &'a IsoImage, out: &mut Vec<Draw<'a>>) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    let rng = HashRng::new(7);
    let cell = ((key.x as u32 as u64) << 32) | key.y as u32 as u64;
    let r = |i: u64| rng.f32(cell, i, StreamId::from_name("euc_iso.bake_tests"));
    let c = base + Vec2::new(CHUNK * 0.5, CHUNK * 0.5);
    out.push(Draw::new(
        Prim::Box {
            center: Vec3::new(c.x, c.y, -0.25),
            half: Vec3::new(CHUNK * 0.5, CHUNK * 0.5, 0.25),
            yaw: 0.0,
        },
        Paint::Flat(if (key.x + key.y) % 2 == 0 {
            GREY
        } else {
            GREEN
        }),
    ));
    for i in 0..3u64 {
        // Props anywhere in the chunk, up to a metre past its edge.
        let p = base + Vec2::new(r(i * 4) * (CHUNK + 1.0), r(i * 4 + 1) * (CHUNK + 1.0));
        let s = 0.3 + r(i * 4 + 2) * 0.7;
        let prim = match i % 3 {
            0 => Prim::Box {
                center: Vec3::new(p.x, p.y, s),
                half: Vec3::new(s, s * 0.6, s),
                yaw: r(i * 4 + 3) * 3.0,
            },
            1 => Prim::Cylinder {
                base: Vec3::new(p.x, p.y, 0.0),
                radius: s * 0.5,
                height: s * 3.0,
            },
            _ => Prim::Sprite {
                feet: Vec3::new(p.x, p.y, 0.0),
                image: img,
                anchor: [2, 7],
            },
        };
        out.push(Draw::new(prim, Paint::Flat([RED, BLUE, GOLD][i as usize])));
    }
}

pub(crate) fn dynamic() -> Vec<Draw<'static>> {
    vec![
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(2.0, 3.0, 0.5),
                radius: 0.5,
            },
            Paint::Flat(GOLD),
        ),
        Draw::new(
            Prim::Capsule {
                a: Vec3::new(5.0, 1.0, 0.3),
                b: Vec3::new(6.0, 2.5, 1.2),
                radius: 0.3,
            },
            Paint::Flat(BLUE),
        ),
    ]
}

pub(crate) const VIEW: [u32; 2] = [160, 96];

#[test]
fn a_baked_frame_equals_a_full_redraw_texel_for_texel() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    for (i, center) in [(0.0, 0.0), (37.0, 11.0), (-50.0, 63.0), (120.0, -40.0)]
        .into_iter()
        .enumerate()
    {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        let report = cache.update(&proj, VIEW, 1, |k, out| scenery(k, &img, out));
        if i == 0 {
            assert!(report.baked.len() > 4, "{report:?}");
        }
        let mut baked = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut baked, &proj);
        baked.draw(&proj, &dynamic());

        let mut all = Vec::new();
        for key in cache.keys() {
            scenery(key, &img, &mut all);
        }
        all.extend(dynamic());
        let mut full = IsoFrame::new(VIEW[0], VIEW[1]);
        full.draw(&proj, &all);
        for (n, (a, b)) in baked.texels().iter().zip(full.texels()).enumerate() {
            assert_eq!(a, b, "view {i}, pixel ({}, {})", n % 160, n / 160);
        }
        assert!(baked.texels().iter().filter(|t| !t.is_empty()).count() > 160 * 96 / 2);
    }
    // A second update at the same place bakes nothing new.
    let proj = cam.view_projection();
    assert!(cache
        .update(&proj, VIEW, 1, |k, out| scenery(k, &img, out))
        .baked
        .is_empty());
}

#[test]
fn chunks_bake_once_and_evict_under_the_budget() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    // Measure the cache at one view, then set a budget of about three views' worth.
    let mut probe = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    probe.update(&cam.view_projection(), VIEW, 0, |k, out| {
        scenery(k, &img, out)
    });
    let budget = probe.bytes() * 3;
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, budget);
    let mut bakes = std::collections::BTreeMap::<ChunkKey, u32>::new();
    let mut evicted_total = 0;
    for step in 0..40 {
        cam.look_at_px(Vec2::new(step as f32 * 40.0, 0.0));
        let proj = cam.view_projection();
        let near = cache.chunks_near(&proj, VIEW, 0);
        let report = cache.update(&proj, VIEW, 0, |k, out| scenery(k, &img, out));
        for k in &report.baked {
            *bakes.entry(*k).or_default() += 1;
        }
        for k in &report.evicted {
            assert!(
                near.binary_search(k).is_err(),
                "evicted a chunk in view: {k:?}"
            );
        }
        evicted_total += report.evicted.len();
        assert!(
            report.bytes <= budget,
            "step {step}: {} > {budget}",
            report.bytes
        );
        assert_eq!(report.bytes, cache.bytes());
        for k in near {
            assert!(cache.is_baked(k));
        }
    }
    assert!(evicted_total > 10, "{evicted_total}");
    // Scrolling one way, nothing is baked twice.
    assert!(bakes.values().all(|n| *n == 1), "{bakes:?}");
    // Going back bakes the evicted chunks again.
    cam.look_at_px(Vec2::ZERO);
    let report = cache.update(&cam.view_projection(), VIEW, 0, |k, out| {
        scenery(k, &img, out)
    });
    assert!(!report.baked.is_empty());
}

#[test]
fn an_exploration_mask_hides_unseen_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    };
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    frame.draw(
        &proj,
        &[Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.25),
                half: Vec3::new(20.0, 20.0, 0.25),
                yaw: 0.0,
            },
            Paint::Flat(GREY),
        )],
    );
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, 3.0, 1.0);
    const FOG: [u8; 4] = [10, 10, 30, 255];
    let before = hash(&frame);
    draw_explore_mask(&mut frame, &proj, &mask, FOG);
    assert_ne!(hash(&frame), before);
    let at = |p: Vec2| {
        let s = proj.world_to_screen(Vec3::new(p.x, p.y, 0.0));
        frame.texel(s.x as u32, s.y as u32).unwrap().color
    };
    // Seen ground shows, unseen is fog, and the falloff ring dithers between them.
    assert_eq!(at(Vec2::new(0.3, 0.2)), GREY);
    assert_eq!(at(Vec2::new(1.5, -1.0)), GREY);
    assert_eq!(at(Vec2::new(4.0, 0.0)), FOG);
    assert_eq!(at(Vec2::new(-3.0, -3.0)), FOG);
    let ring: Vec<[u8; 4]> = (0..64)
        .map(|i| {
            let a = i as f32 / 64.0 * std::f32::consts::TAU;
            at(Vec2::new(a.cos(), a.sin()) * 2.5)
        })
        .collect();
    assert!(ring.contains(&GREY) && ring.contains(&FOG), "{ring:?}");
}

const PINK: [u8; 4] = [250, 60, 200, 255];

fn view_proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

/// The generated scenery with every prop anchored to its chunk's centre (ISO-08).
fn anchored_scenery<'a>(key: ChunkKey, img: &'a IsoImage, out: &mut Vec<Draw<'a>>) {
    let start = out.len();
    scenery(key, img, out);
    let c = Vec2::new((key.x as f32 + 0.5) * CHUNK, (key.y as f32 + 0.5) * CHUNK);
    for d in &mut out[start + 1..] {
        *d = d.with_anchor(c);
    }
}

#[test]
fn a_baked_under_layer_equals_a_full_redraw_in_both_layers() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX).with_under_layer();
    assert!(cache.has_under_layer());
    for center in [(0.0, 0.0), (37.0, 11.0), (-50.0, 63.0)] {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        cache.update(&proj, VIEW, 1, |k, out| anchored_scenery(k, &img, out));
        let mut baked = IsoFrame::with_under_layer(VIEW[0], VIEW[1]);
        cache.compose(&mut baked, &proj);
        baked.draw(&proj, &dynamic());

        let mut all = Vec::new();
        for key in cache.keys() {
            anchored_scenery(key, &img, &mut all);
        }
        all.extend(dynamic());
        let mut full = IsoFrame::with_under_layer(VIEW[0], VIEW[1]);
        full.draw(&proj, &all);
        assert_eq!(baked.texels(), full.texels(), "{center:?}");
        assert_eq!(baked.under(), full.under(), "{center:?}");
        assert!(full.under().unwrap().iter().any(|t| !t.is_empty()));
        // A frame without the layer takes the top layer only, as before.
        let mut plain = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut plain, &proj);
        plain.draw(&proj, &dynamic());
        assert_eq!(plain.texels(), full.texels());
    }
}

/// One chunk's scenery for the flutter test: a ground slab and a swaying leaf ball.
fn leafy(key: ChunkKey, out: &mut Vec<Draw<'static>>, sway: Option<Sway>) {
    if key != (ChunkKey { x: 0, y: 0 }) {
        return;
    }
    out.push(Draw::new(
        Prim::Box {
            center: Vec3::new(2.0, 2.0, -0.25),
            half: Vec3::new(2.0, 2.0, 0.25),
            yaw: 0.0,
        },
        Paint::Flat(GREY),
    ));
    let leaf = Draw::new(
        Prim::Sphere {
            center: Vec3::new(2.0, 2.0, 1.5),
            radius: 0.8,
        },
        Paint::Flat(GREEN),
    );
    out.push(match sway {
        Some(s) => leaf.with_sway(s),
        None => leaf,
    });
}

#[test]
fn sway_offsets_follow_a_triangle_wave_from_their_phase() {
    let seq: Vec<i32> = (0..10).map(|s| sway_offset(0, s, 2)).collect();
    assert_eq!(seq, [0, 1, 2, 1, 0, -1, -2, -1, 0, 1]);
    let shifted: Vec<i32> = (0..8).map(|s| sway_offset(3, s, 2)).collect();
    assert_eq!(shifted, [1, 0, -1, -2, -1, 0, 1, 2]);
    assert!((0..20).all(|s| sway_offset(5, s, 0) == 0));
    assert_eq!(sway_offset(0, u32::MAX, 1), sway_offset(0, u32::MAX, 1));
}

#[test]
fn flutter_offsets_texels_by_phase_deterministically() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let sway = Sway::new(1, 2);
    let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, Some(sway)));
    // The references: the slab alone, and the leaf alone.
    let mut slab = IsoFrame::new(VIEW[0], VIEW[1]);
    let mut items = Vec::new();
    leafy(ChunkKey { x: 0, y: 0 }, &mut items, None);
    slab.draw(&proj, &items[..1]);
    let mut leaf = IsoFrame::new(VIEW[0], VIEW[1]);
    leaf.draw(&proj, &items[1..]);
    let leaf_pixels = leaf.texels().iter().filter(|t| !t.is_empty()).count();
    assert!(leaf_pixels > 100);
    let mut frames = Vec::new();
    for step in 0..9 {
        cache.set_flutter_step(step);
        let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut frame, &proj);
        let o = sway_offset(sway.phase, step, sway.amplitude);
        let mut want = slab.texels().to_vec();
        let w = VIEW[0] as i32;
        for (i, t) in leaf.texels().iter().enumerate() {
            let (x, y) = (i as i32 % w + o, i as i32 / w);
            if t.is_empty() || x < 0 || x >= w {
                continue;
            }
            let d = &mut want[(y * w + x) as usize];
            if t.depth > d.depth {
                *d = *t;
            }
        }
        assert_eq!(frame.texels(), &want[..], "step {step}, offset {o}");
        frames.push(hash(&frame));
    }
    // The cycle is eight steps long, and the leaf moves within it.
    assert_eq!(frames[0], frames[8]);
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[5]);
    // At no sway the composed frame is a full redraw.
    let mut still = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    still.update(&proj, VIEW, 0, |k, out| {
        leafy(k, out, Some(Sway::new(1, 0)))
    });
    let mut a = IsoFrame::new(VIEW[0], VIEW[1]);
    still.compose(&mut a, &proj);
    let mut b = IsoFrame::new(VIEW[0], VIEW[1]);
    b.draw(&proj, &items);
    assert_eq!(a.texels(), b.texels());
}

#[test]
fn the_flutter_step_follows_the_clock_and_its_setting() {
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    assert_eq!(cache.flutter_fps(), ChunkCache::DEFAULT_FLUTTER_FPS);
    cache.set_flutter_time(1.0);
    assert_eq!(cache.flutter_step(), 8);
    cache.set_flutter_time(1.124);
    assert_eq!(cache.flutter_step(), 8);
    cache.set_flutter_time(-3.0);
    assert_eq!(cache.flutter_step(), 0);
    use euc_reflect::settings::SettingValue;
    assert!(cache.apply_setting(FLUTTER_FPS, &SettingValue::Float(12.0)));
    assert!(cache.apply_setting(FLUTTER_FPS, &SettingValue::Int(10)));
    assert!(!cache.apply_setting(FLUTTER_FPS, &SettingValue::Float(-1.0)));
    assert!(!cache.apply_setting("iso.dither", &SettingValue::Bool(true)));
    cache.set_flutter_time(0.5);
    assert_eq!(cache.flutter_step(), 5);
}

#[test]
fn reduced_motion_holds_the_flutter_still() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let sway = Sway::new(1, 2);
    let composed = |reduced: bool| {
        let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
        cache.set_reduced_motion(reduced);
        cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, Some(sway)));
        [0.0, 0.25, 0.5]
            .map(|t| {
                cache.set_flutter_time(t);
                let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
                cache.compose(&mut frame, &proj);
                hash(&frame)
            })
            .to_vec()
    };
    let moving = composed(false);
    assert!(
        moving[0] != moving[1] || moving[1] != moving[2],
        "{moving:?}"
    );
    let held = composed(true);
    // At rest: the frame of the same scene baked without a sway, whatever the phase.
    let mut rest = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    rest.update(&proj, VIEW, 0, |k, out| leafy(k, out, None));
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    rest.compose(&mut frame, &proj);
    let rest = hash(&frame);
    assert!(held.iter().all(|h| *h == rest), "{held:?} {rest:#x}");
    // Phase 1 sits off its rest position at step 0, so the clock's first frame is not at rest.
    assert_ne!(moving[0], rest);
}

#[test]
fn reduced_motion_applies_from_the_setting() {
    use euc_reflect::settings::SettingValue;
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    cache.set_flutter_step(5);
    assert!(cache.apply_setting(crate::REDUCED_MOTION, &SettingValue::Bool(true)));
    assert!(cache.reduced_motion());
    assert_eq!(cache.flutter_step(), 0);
    cache.set_flutter_step(3);
    cache.set_flutter_time(2.0);
    assert_eq!(cache.flutter_step(), 0);
    assert!(!cache.apply_setting(crate::REDUCED_MOTION, &SettingValue::Float(1.0)));
    assert!(cache.apply_setting(crate::REDUCED_MOTION, &SettingValue::Bool(false)));
    cache.set_flutter_time(1.0);
    assert_eq!(cache.flutter_step(), 8);
}

/// A seen ground pixel near `p` in `frame`, with its index.
fn ground_pixel(frame: &IsoFrame, proj: &IsoProjection, p: Vec2) -> usize {
    let s = proj.world_to_screen(Vec3::new(p.x, p.y, 0.0));
    (s.y as u32 * frame.width() + s.x as u32) as usize
}

#[test]
fn a_decal_changes_baked_colour_without_rebaking() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, None));
    let mut before = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut before, &proj);
    // A stain on the slab beside the leaf ball's foot.
    let at = Vec2::new(0.8, 3.0);
    let painted = cache.add_decal(Decal::disc(at, 0.5, Paint::Flat(PINK)));
    assert!(painted > 10, "{painted}");
    let report = cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, None));
    assert!(report.baked.is_empty(), "{report:?}");
    let mut after = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut after, &proj);
    assert_eq!(after.texels()[ground_pixel(&after, &proj, at)].color, PINK);
    let basis = proj.basis();
    let mut changed = 0;
    for (i, (a, b)) in before.texels().iter().zip(after.texels()).enumerate() {
        if a == b {
            continue;
        }
        changed += 1;
        let (x, y) = (i as u32 % VIEW[0], i as u32 / VIEW[0]);
        let p = before.world_at(&basis, x, y).unwrap();
        assert!(p.z <= Decal::DEFAULT_MAX_HEIGHT);
        assert!((Vec2::new(p.x, p.y) - at).length() <= 0.5 + 1e-4);
        assert_eq!(b.color, PINK);
        assert_eq!(b.paint, Texel::FLAT_PAINT);
        assert_eq!((a.depth, a.normal), (b.depth, b.normal));
    }
    assert!(changed > 10 && changed <= painted, "{changed} of {painted}");
    // A chunk baked again gets its decals back.
    cache.invalidate(ChunkKey { x: 0, y: 0 });
    let report = cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, None));
    assert_eq!(report.baked, [ChunkKey { x: 0, y: 0 }]);
    let mut rebaked = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut rebaked, &proj);
    assert_eq!(rebaked.texels(), after.texels());
    assert_eq!(cache.decals().len(), 1);
    cache.clear_decals();
    assert!(cache.decals().is_empty());
}

#[test]
fn an_image_decal_paints_its_opaque_texels_flat_on_the_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = ChunkCache::new(iso, CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, |k, out| leafy(k, out, None));
    // A 2 x 2 stain, its right column clear, 0.5 m a texel, centred at `at`.
    let rgba = [PINK, [0, 0, 0, 0], PINK, [0, 0, 0, 0]].concat();
    let image = std::sync::Arc::new(IsoImage::new(2, 2, rgba).unwrap());
    let at = Vec2::new(1.0, 3.0);
    assert!(cache.add_decal(Decal::image(at, image, 0.5)) > 0);
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut frame, &proj);
    let left = ground_pixel(&frame, &proj, at + Vec2::new(-0.25, 0.0));
    let right = ground_pixel(&frame, &proj, at + Vec2::new(0.25, 0.0));
    assert_eq!(frame.texels()[left].color, PINK);
    assert_eq!(frame.texels()[right].color, GREY);
}

/// Grass and dirt in metre squares, and animated water west of x = -2.
fn terrain(g: GroundSample) -> Option<GroundPaint> {
    if g.world.x < -2.0 {
        return Some(GroundPaint::animated(Paint::Flat(BLUE)));
    }
    let cell = g.world.x.floor() as i32 + g.world.y.floor() as i32;
    Some(GroundPaint::still(Paint::Flat(if cell % 2 == 0 {
        GREEN
    } else {
        GOLD
    })))
}

/// Props standing a little above the ground, so none touches it.
fn floating(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    let c = Vec2::new((key.x as f32 + 0.5) * CHUNK, (key.y as f32 + 0.5) * CHUNK);
    out.push(Draw::new(
        Prim::Box {
            center: Vec3::new(c.x, c.y, 0.6),
            half: Vec3::new(0.4, 0.4, 0.5),
            yaw: 0.2,
        },
        Paint::Flat(RED),
    ));
}

#[test]
fn baked_ground_equals_a_live_ground_pass_and_water_repaints() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    let ripple = |g: GroundSample| {
        Some(Paint::Flat(if (g.world.y * 3.0).floor() as i32 % 2 == 0 {
            PINK
        } else {
            BLUE
        }))
    };
    for center in [(0.0, 0.0), (-37.0, 11.0)] {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        cache.update_with_ground(&proj, VIEW, 1, floating, terrain);
        let mut baked = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut baked, &proj);
        baked.draw(&proj, &dynamic());

        let mut full = IsoFrame::new(VIEW[0], VIEW[1]);
        full.draw_ground(&proj, 0.0, |g| {
            cache
                .is_baked(cache.chunk_of(g.world))
                .then(|| terrain(g))
                .flatten()
        });
        let mut all = Vec::new();
        for key in cache.keys() {
            floating(key, &mut all);
        }
        all.extend(dynamic());
        full.draw(&proj, &all);
        assert_eq!(baked.texels(), full.texels(), "{center:?}");
        assert!(baked.texels().iter().all(|t| !t.is_empty()));
        let water = baked
            .texels()
            .iter()
            .filter(|t| t.flags & Texel::ANIMATED != 0)
            .count();
        assert!(water > 100, "{water}");
        assert_eq!(
            baked.repaint_animated(&proj, ripple),
            full.repaint_animated(&proj, ripple)
        );
        assert_eq!(baked.texels(), full.texels());
    }
}
