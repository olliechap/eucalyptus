//! ISO-20 (compose by band, repaint over the job pool), ISO-21 (shade over the job pool) and
//! ISO-22 (shading baked with the chunks).

use std::cell::Cell;

use euc_kernel::{JobMode, JobSystem};
use euc_math::{Vec2, Vec3};

use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{BLUE, GREY};
use crate::tests::STRICT;
use crate::{
    ChunkCache, ChunkKey, Decal, Draw, Grain, GroundPaint, GroundSample, IsoCamera, IsoFrame,
    IsoProjection, IsoShading, Paint, Palette, Prim, Ramp, ShadowPass, ShadowReceivers, Sun, Sway,
    Texel,
};

const PINK: [u8; 4] = [250, 60, 200, 255];
const MAGENTA: [u8; 4] = [255, 0, 255, 255];

const MODES: [JobMode; 4] = [
    JobMode::Normal,
    JobMode::Deterministic {
        single_thread: false,
    },
    JobMode::Deterministic {
        single_thread: true,
    },
    JobMode::Shuffle { seed: 5 },
];

fn sun() -> Sun {
    Sun {
        direction: Vec3::new(-0.5, -0.3, 0.8),
        ambient: 0.2,
        ..Sun::default()
    }
}

/// Three ramps: grained boards, grained leaves and plain stone.
fn palette() -> Palette {
    let mut p = Palette::default();
    p.add(
        Ramp::generate([150, 110, 70, 255], 6, 0.3)
            .with_grain(Grain::new(Vec2::new(1.2, 0.15), 0.7).with_seed(1)),
    );
    p.add(
        Ramp::generate([70, 140, 60, 255], 5, 0.3)
            .with_grain(Grain::new(Vec2::new(0.1, 0.1), 0.6).with_seed(2)),
    );
    p.add(Ramp::generate([130, 130, 140, 255], 4, 0.2));
    p
}

/// Per chunk: a grained hut with a roof, a stone post, and (with `sway`) a crown of swaying
/// leaves, several sways to a chunk.
fn village(key: ChunkKey, out: &mut Vec<Draw<'static>>, sway: bool) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    let c = base + Vec2::new(CHUNK * 0.5, CHUNK * 0.5);
    let hut = c + Vec2::new(-0.6, -0.4);
    out.push(
        Draw::new(
            Prim::Box {
                center: Vec3::new(hut.x, hut.y, 0.6),
                half: Vec3::new(0.8, 0.6, 0.6),
                yaw: 0.3 * key.x as f32,
            },
            Paint::Ramp(0),
        )
        .with_anchor(hut),
    );
    out.push(
        Draw::new(
            Prim::Roof {
                base: Vec3::new(hut.x, hut.y, 1.2),
                half: Vec2::new(0.9, 0.7),
                height: 0.6,
                yaw: 0.3 * key.x as f32,
            },
            Paint::Ramp(0),
        )
        .with_side_paint(Paint::Ramp(2))
        .with_anchor(hut),
    );
    out.push(Draw::new(
        Prim::Cylinder {
            base: Vec3::new(base.x + CHUNK - 0.5, base.y + 0.8, 0.0),
            radius: 0.25,
            height: 1.8,
        },
        Paint::Ramp(2),
    ));
    if sway {
        let tree = c + Vec2::new(1.0, 1.1);
        for k in 0..4u8 {
            let off = Vec2::new((k & 1) as f32 * 0.5 - 0.25, (k >> 1) as f32 * 0.5 - 0.25);
            out.push(
                Draw::new(
                    Prim::Sphere {
                        center: Vec3::new(tree.x + off.x, tree.y + off.y, 1.4 + 0.2 * k as f32),
                        radius: 0.45,
                    },
                    Paint::Ramp(1),
                )
                .with_anchor(tree)
                .with_sway(Sway::new(k * 3 + (key.y & 3) as u8, 1)),
            );
        }
    }
}

fn swaying(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    village(key, out, true);
}

fn still(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    village(key, out, false);
}

/// Grass, with a pond of water west of x = -2.
fn meadow(g: GroundSample) -> Option<GroundPaint> {
    Some(if g.world.x < -2.0 {
        GroundPaint::animated(Paint::Flat(BLUE))
    } else {
        GroundPaint::still(Paint::Flat(GREY))
    })
}

fn iso() -> IsoProjection {
    IsoProjection::dimetric_2to1(12.0)
}

fn view(at: Vec2) -> IsoProjection {
    let mut cam = IsoCamera::new(iso(), Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    cam.look_at_px(at);
    cam.view_projection()
}

fn cache(under: bool, ground: bool) -> ChunkCache {
    let mut c = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX)
        .with_baked_shadows(sun(), ShadowReceivers::All);
    if under {
        c = c.with_under_layer();
    }
    if ground {
        c = c.with_ground_layer();
    }
    c
}

fn frame(under: bool, ground: bool) -> IsoFrame {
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
}

fn layers(f: &IsoFrame) -> (Vec<Texel>, Option<Vec<Texel>>, Option<Vec<Texel>>) {
    (
        f.texels().to_vec(),
        f.under().map(<[Texel]>::to_vec),
        f.ground().map(<[Texel]>::to_vec),
    )
}

// ---------------------------------------------------------------- ISO-20

#[test]
fn a_banded_compose_equals_compose_with_many_sways_in_every_layer_and_mode() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view(Vec2::new(-21.0, 9.0));
    for config in 0..4 {
        let (under, ground) = (config & 1 != 0, config & 2 != 0);
        let mut cache = cache(under, ground);
        cache.update_with_ground(&proj, VIEW, 1, swaying, meadow);
        cache.add_decal(Decal::disc(Vec2::new(1.0, 1.0), 1.5, Paint::Flat(PINK)));
        for step in [0, 1, 2, 7] {
            cache.set_flutter_step(step);
            let mut serial = frame(under, ground);
            cache.compose(&mut serial, &proj);
            for mode in MODES {
                let jobs = JobSystem::with_mode(4, mode);
                let mut banded = frame(under, ground);
                // Leftovers from an earlier frame are cleared, in every layer.
                banded.texels_mut()[5].color = PINK;
                cache.compose_parallel(&jobs, &mut banded, &proj);
                assert_eq!(layers(&banded), layers(&serial), "{config} {step} {mode:?}");
            }
            // Composing again over a used frame gives the same frame.
            let before = layers(&serial);
            cache.compose(&mut serial, &proj);
            assert_eq!(layers(&serial), before);
        }
    }
}

#[test]
fn the_ground_layer_is_whole_where_a_neighbours_scenery_covers_it() {
    // Most of a chunk's ground texels are its top texels too, and are stored once; where a
    // prop of another chunk covers them in the frame, the ground layer still holds them.
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view(Vec2::new(5.0, -3.0));
    let mut cache = cache(true, true);
    cache.update_with_ground(&proj, VIEW, 1, still, meadow);
    let mut baked = frame(true, true);
    cache.compose(&mut baked, &proj);

    let mut live = frame(true, true);
    live.draw_ground(&proj, 0.0, |g| {
        cache
            .is_baked(cache.chunk_of(g.world))
            .then(|| meadow(g))
            .flatten()
    });
    let mut all = Vec::new();
    for key in cache.keys() {
        still(key, &mut all);
    }
    live.draw(&proj, &all);
    let depths = |f: &IsoFrame| -> Vec<(f32, [u8; 4])> {
        f.ground()
            .unwrap()
            .iter()
            .map(|t| (t.depth, t.color))
            .collect()
    };
    assert_eq!(depths(&baked), depths(&live));
    let covered = baked
        .texels()
        .iter()
        .zip(baked.ground().unwrap())
        .filter(|(t, g)| !g.is_empty() && !t.is_ground())
        .count();
    assert!(covered > 200, "{covered}");
}

#[test]
fn parallel_repaint_equals_repaint_and_asks_once_a_pixel() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view(Vec2::new(-40.0, 12.0));
    for config in 0..4 {
        let (under, ground) = (config & 1 != 0, config & 2 != 0);
        let mut cache = cache(under, ground);
        cache.update_with_ground(&proj, VIEW, 1, still, meadow);
        let mut base = frame(under, ground);
        cache.compose(&mut base, &proj);
        let ripple = |g: GroundSample| {
            let k = (g.pixel[0] + 3 * g.pixel[1]).rem_euclid(5) as u8;
            Some(Paint::Flat([40, 40 + k * 20, 200, 255]))
        };
        let mut serial = frame(under, ground);
        cache.compose(&mut serial, &proj);
        let asked = Cell::new(0u32);
        let n = serial.repaint_animated(&proj, |g| {
            asked.set(asked.get() + 1);
            ripple(g)
        });
        assert!(n > 100, "{n}");
        // One ask a pixel: the ground layer's texel is the top one wherever water shows.
        let pixels = (0..serial.texels().len())
            .filter(|&i| {
                let animated = |t: &Texel| t.flags & Texel::ANIMATED != 0 && !t.is_empty();
                animated(&serial.texels()[i])
                    || serial.under().is_some_and(|u| animated(&u[i]))
                    || serial.ground().is_some_and(|g| animated(&g[i]))
            })
            .count() as u32;
        assert_eq!(asked.get(), pixels, "{config}");
        if ground {
            assert!(n > pixels, "{n} {pixels}");
        }
        for mode in MODES {
            let jobs = JobSystem::with_mode(4, mode);
            let mut parallel = frame(under, ground);
            cache.compose(&mut parallel, &proj);
            assert_eq!(
                parallel.repaint_animated_parallel(&jobs, &proj, ripple),
                n,
                "{config} {mode:?}"
            );
            assert_eq!(layers(&parallel), layers(&serial), "{config} {mode:?}");
        }
        assert_ne!(layers(&serial), layers(&base));
    }
}

// ---------------------------------------------------------------- ISO-21

#[test]
fn parallel_shade_equals_shade_in_every_mode() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view(Vec2::new(7.0, 3.0));
    let mut cache = cache(true, true);
    cache.update_with_ground(&proj, VIEW, 1, swaying, meadow);
    cache.set_flutter_step(2);
    let palette = palette();
    let shading = IsoShading::default();
    let offset = |ramp: u16, p: Vec3, _: Vec3| if ramp == 2 { (p.x * 3.0).sin() } else { 0.0 };
    let mut serial = frame(true, true);
    cache.compose(&mut serial, &proj);
    let mut serial_with = frame(true, true);
    cache.compose(&mut serial_with, &proj);
    serial.shade(&proj, &palette, &sun(), &shading);
    serial_with.shade_with(&proj, &palette, &sun(), &shading, &offset);
    assert_ne!(layers(&serial), layers(&serial_with));
    for mode in MODES {
        let jobs = JobSystem::with_mode(4, mode);
        let mut parallel = frame(true, true);
        cache.compose(&mut parallel, &proj);
        parallel.shade_parallel(&jobs, &proj, &palette, &sun(), &shading);
        assert_eq!(layers(&parallel), layers(&serial), "{mode:?}");
        let mut parallel = frame(true, true);
        cache.compose(&mut parallel, &proj);
        parallel.shade_with_parallel(&jobs, &proj, &palette, &sun(), &shading, &offset);
        assert_eq!(layers(&parallel), layers(&serial_with), "{mode:?}");
    }
}

// ---------------------------------------------------------------- ISO-22

fn colours(f: &IsoFrame) -> Vec<[u8; 4]> {
    f.texels().iter().map(|t| t.color).collect()
}

/// The frame of `cache` composed at `proj` with `dynamic` drawn over it and shaded.
fn shaded_frame(
    cache: &mut ChunkCache,
    proj: &IsoProjection,
    dynamic: &[Draw<'_>],
    palette: &Palette,
    sun: &Sun,
) -> IsoFrame {
    let mut f = frame(true, true);
    cache.compose(&mut f, proj);
    f.draw(proj, dynamic);
    f.shade(proj, palette, sun, &IsoShading::default());
    f
}

fn walker() -> Vec<Draw<'static>> {
    vec![Draw::new(
        Prim::Capsule {
            a: Vec3::new(0.3, -0.2, 0.3),
            b: Vec3::new(0.3, -0.2, 1.4),
            radius: 0.3,
        },
        Paint::Ramp(0),
    )]
}

#[test]
fn baked_shading_equals_shading_the_composed_frame() {
    let palette = palette();
    for (at, decal) in [(Vec2::new(0.0, 0.0), false), (Vec2::new(-33.0, 21.0), true)] {
        let proj = view(at);
        let mut plain = cache(true, true);
        let mut baked = cache(true, true);
        for c in [&mut plain, &mut baked] {
            c.update_with_ground(&proj, VIEW, 1, still, meadow);
            if decal {
                c.add_decal(Decal::disc(Vec2::new(-1.0, 2.0), 1.2, Paint::Flat(PINK)));
            }
        }
        assert!(baked.shade_baked(&palette, &sun(), &IsoShading::default()) > 4);
        let want = shaded_frame(&mut plain, &proj, &walker(), &palette, &sun());
        let got = shaded_frame(&mut baked, &proj, &walker(), &palette, &sun());
        assert_eq!(colours(&got), colours(&want), "{at:?}");
        // The baked texels came shaded; the walker was shaded by the frame's pass.
        let flagged = got.texels().iter().filter(|t| t.is_shaded()).count();
        let ramp = got.texels().iter().filter(|t| t.ramp().is_some()).count();
        assert!(flagged > 500 && flagged < ramp, "{flagged} {ramp}");
        // The baked under and ground layers come shaded too, so a fall-through needs no
        // shading.
        let mut scenery = frame(true, true);
        baked.compose(&mut scenery, &proj);
        for t in scenery
            .under()
            .unwrap()
            .iter()
            .chain(scenery.ground().unwrap())
        {
            assert!(t.ramp().is_none() || t.is_shaded());
        }
        assert!(scenery.under().unwrap().iter().any(|t| t.ramp().is_some()));
    }
}

#[test]
fn baked_shading_with_an_offset_equals_shade_with() {
    // ISO-26: the game's own step offset, baked with the chunks, as the frame's shade_with.
    let palette = palette();
    let offset = |ramp: u16, p: Vec3, _n: Vec3| {
        if ramp == 0 {
            0.0
        } else {
            0.6 * ((p.x * 3.0).floor() + (p.y * 2.0).floor()).rem_euclid(2.0) - 0.3
        }
    };
    let shading = IsoShading {
        dither_amount: 0.6,
        ..IsoShading::default()
    };
    let proj = view(Vec2::new(-33.0, 21.0));
    let mut plain = cache(true, true);
    let mut baked = cache(true, true);
    for c in [&mut plain, &mut baked] {
        c.update_with_ground(&proj, VIEW, 1, still, meadow);
    }
    assert!(baked.shade_baked_with(&palette, &sun(), &shading, &offset) > 4);
    let frames = [&mut plain, &mut baked].map(|c| {
        let mut f = frame(true, true);
        c.compose(&mut f, &proj);
        f.draw(&proj, &walker());
        f.shade_with(&proj, &palette, &sun(), &shading, &offset);
        f
    });
    assert_eq!(colours(&frames[1]), colours(&frames[0]));
    // Without the offset the baked colours differ, so the offset reached the bake.
    let mut bare = cache(true, true);
    bare.update_with_ground(&proj, VIEW, 1, still, meadow);
    bare.shade_baked(&palette, &sun(), &shading);
    let mut f = frame(true, true);
    bare.compose(&mut f, &proj);
    f.draw(&proj, &walker());
    f.shade_with(&proj, &palette, &sun(), &shading, &offset);
    assert_ne!(colours(&f), colours(&frames[0]));
    // The parallel form shades the same.
    let jobs = JobSystem::with_mode(4, JobMode::Shuffle { seed: 9 });
    let mut par = cache(true, true);
    par.update_with_ground(&proj, VIEW, 1, still, meadow);
    par.shade_baked_with_parallel(&jobs, &palette, &sun(), &shading, &offset);
    let mut g = frame(true, true);
    par.compose(&mut g, &proj);
    g.draw(&proj, &walker());
    g.shade_with(&proj, &palette, &sun(), &shading, &offset);
    assert_eq!(colours(&g), colours(&frames[0]));
}

#[test]
fn a_shadow_marked_after_the_bake_is_shaded_again() {
    let palette = palette();
    let proj = view(Vec2::new(3.0, 2.0));
    let mut plain = cache(true, true);
    let mut baked = cache(true, true);
    for c in [&mut plain, &mut baked] {
        c.update_with_ground(&proj, VIEW, 1, still, meadow);
    }
    baked.shade_baked(&palette, &sun(), &IsoShading::default());
    // A tall mover whose shadow falls across the huts' walls and roofs.
    let mover = vec![Draw::new(
        Prim::Cylinder {
            base: Vec3::new(0.5, 0.5, 0.0),
            radius: 0.6,
            height: 3.0,
        },
        Paint::Ramp(2),
    )];
    let pass = ShadowPass::new(ShadowReceivers::All).keeping();
    let mut frames = [&mut plain, &mut baked].map(|c| {
        let mut f = frame(true, true);
        c.compose(&mut f, &proj);
        f.draw(&proj, &mover);
        f.shadows_with(&proj, &sun(), &mover, &pass);
        f
    });
    let newly = frames[1]
        .texels()
        .iter()
        .filter(|t| t.shadowed && t.ramp().is_some() && !t.is_shaded())
        .count();
    assert!(newly > 20, "{newly}");
    for f in &mut frames {
        f.shade(&proj, &palette, &sun(), &IsoShading::default());
    }
    assert_eq!(colours(&frames[1]), colours(&frames[0]));
}

#[test]
fn shading_follows_the_sun_and_the_palette() {
    let palette = palette();
    let shading = IsoShading::default();
    let proj = view(Vec2::new(0.0, 0.0));
    let mut c = cache(true, true);
    c.update_with_ground(&proj, VIEW, 1, still, meadow);
    let chunks = c.keys().count() as u32;
    assert_eq!(c.shade_baked(&palette, &sun(), &shading), chunks);
    assert_eq!(c.shade_baked(&palette, &sun(), &shading), 0);

    // A new sun shades every chunk again, as a frame shaded with it would be.
    let noon = Sun {
        direction: Vec3::new(0.1, 0.2, 1.0),
        ambient: 0.4,
        ..Sun::default()
    };
    assert_eq!(c.shade_baked(&palette, &noon, &shading), chunks);
    let mut plain = cache(true, true);
    plain.update_with_ground(&proj, VIEW, 1, still, meadow);
    let want = shaded_frame(&mut plain, &proj, &[], &palette, &noon);
    assert_eq!(
        colours(&shaded_frame(&mut c, &proj, &[], &palette, &noon)),
        colours(&want)
    );

    // A chunk baked later is shaded on the next call; the rest are left.
    let far = view(Vec2::new(90.0, 0.0));
    let report = c.update_with_ground(&far, VIEW, 1, still, meadow);
    assert!(!report.baked.is_empty());
    assert_eq!(
        c.shade_baked(&palette, &noon, &shading),
        report.baked.len() as u32
    );

    // After a ramp changes, every chunk is shaded again with it, with no call to clear or
    // unshade the cache (ISO-42); the same palette again shades nothing.
    let mut warm = palette.clone();
    warm.ramps[2] = Ramp::generate([200, 120, 60, 255], 4, 0.2);
    assert_eq!(
        c.shade_baked(&warm, &noon, &shading),
        c.keys().count() as u32
    );
    let mut plain = cache(true, true);
    plain.update_with_ground(&proj, VIEW, 1, still, meadow);
    let want = shaded_frame(&mut plain, &proj, &[], &warm, &noon);
    assert_eq!(
        colours(&shaded_frame(&mut c, &proj, &[], &warm, &noon)),
        colours(&want)
    );
    assert_eq!(c.shade_baked(&warm, &noon, &shading), 0);
    let jobs = JobSystem::with_mode(2, JobMode::Normal);
    assert_eq!(
        c.shade_baked_parallel(&jobs, &palette, &noon, &shading),
        c.keys().count() as u32
    );
}

#[test]
fn a_ramp_the_palette_lacks_is_left_for_the_frame() {
    let proj = view(Vec2::new(0.0, 0.0));
    let mut short = palette();
    short.ramps.truncate(2);
    let mut c = cache(false, false);
    c.update_with_ground(&proj, VIEW, 1, still, meadow);
    c.shade_baked(&short, &sun(), &IsoShading::default());
    let mut f = frame(false, false);
    c.compose(&mut f, &proj);
    let lacking: Vec<&Texel> = f.texels().iter().filter(|t| t.ramp() == Some(2)).collect();
    assert!(!lacking.is_empty());
    assert!(lacking.iter().all(|t| !t.is_shaded()));
    // The frame's shade shows it missing, and with the full palette, colours it.
    let mut g = frame(false, false);
    c.compose(&mut g, &proj);
    f.shade(&proj, &short, &sun(), &IsoShading::default());
    assert!(f.texels().iter().any(|t| t.color == MAGENTA));
    g.shade(&proj, &palette(), &sun(), &IsoShading::default());
    assert!(!g.texels().iter().any(|t| t.color == MAGENTA));
}

#[test]
fn parallel_baked_shading_equals_baked_shading_and_sways_come_shaded() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let palette = palette();
    let shading = IsoShading::default();
    let proj = view(Vec2::new(-12.0, 4.0));
    let mut serial = cache(true, true);
    serial.update_with_ground(&proj, VIEW, 1, swaying, meadow);
    let chunks = serial.shade_baked(&palette, &sun(), &shading);
    serial.set_flutter_step(5);
    let mut want = frame(true, true);
    serial.compose(&mut want, &proj);
    // Leaves keep the shade of where they rest, so they move whole with their sway.
    let leaves: Vec<&Texel> = want
        .texels()
        .iter()
        .filter(|t| t.ramp() == Some(1))
        .collect();
    assert!(leaves.len() > 50);
    assert!(leaves
        .iter()
        .all(|t| t.is_shaded() && t.color != [0, 0, 0, 255]));
    for mode in MODES {
        let jobs = JobSystem::with_mode(4, mode);
        let mut c = cache(true, true);
        c.update_with_ground(&proj, VIEW, 1, swaying, meadow);
        assert_eq!(
            c.shade_baked_parallel(&jobs, &palette, &sun(), &shading),
            chunks
        );
        assert_eq!(c.shade_baked_parallel(&jobs, &palette, &sun(), &shading), 0);
        c.set_flutter_step(5);
        let mut got = frame(true, true);
        c.compose(&mut got, &proj);
        assert_eq!(layers(&got), layers(&want), "{mode:?}");
    }
}
