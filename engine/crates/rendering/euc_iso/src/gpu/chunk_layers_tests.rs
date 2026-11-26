//! ISO-24: flutter, baked ground and layers in `GpuChunkCache`, each composed frame against the
//! CPU cache's composed frame with the same layers and dynamic draws. GPU tests run on whatever
//! adapter is present (lavapipe in CI) and return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_tilemap::ExploreMask;

use super::layers_tests::{
    assert_layers, colour_share, differ, gpu, gpu_colours, read, Gpu, FOG, MAX_DRAW, MAX_PASS,
};
use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{BLUE, GOLD, GREEN, GREY, RED, WHITE};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, gpu_baked_texel_bytes, reveal_anchors, ChunkCache, ChunkKey, CutAway, Draw,
    GpuChunkCache, GroundPaint, GroundSample, IsoCamera, IsoFrame, IsoGpuFrame, IsoGpuLayers,
    IsoGpuTexels, IsoProjection, Paint, Prim, Sway, Texel, FLUTTER_FPS,
};

pub(super) const WATER: [u8; 4] = [30, 90, 200, 255];
const SAND: [u8; 4] = [200, 180, 120, 255];

pub(super) fn iso() -> IsoProjection {
    IsoProjection::dimetric_2to1(12.0)
}

pub(super) fn view(at: Vec2) -> IsoProjection {
    let mut cam = IsoCamera::new(iso(), Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    cam.look_at_px(at);
    cam.view_projection()
}

pub(super) const VIEWS: [Vec2; 3] = [
    Vec2::new(0.0, 0.0),
    Vec2::new(37.0, 11.0),
    Vec2::new(-50.0, 63.0),
];

fn block(center: Vec3, half: Vec3, yaw: f32, color: [u8; 4]) -> Draw<'static> {
    Draw::new(Prim::Box { center, half, yaw }, Paint::Flat(color))
}

/// Per chunk: a house anchored at its middle (a body and a roof), a loose post, a fence whose
/// two halves chunks (0, 0) and (1, 0) share one anchor, and with `sway` a tree of swaying
/// leaves anchored to its trunk; with `tile`, the chunk's floor as an unanchored box.
pub(super) fn town(key: ChunkKey, out: &mut Vec<Draw<'static>>, tile: bool, sway: bool) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    let c = base + Vec2::new(CHUNK * 0.5, CHUNK * 0.5);
    if tile {
        let color = if (key.x + key.y) % 2 == 0 {
            GREY
        } else {
            GREEN
        };
        out.push(block(
            Vec3::new(c.x, c.y, -0.25),
            Vec3::new(CHUNK * 0.5, CHUNK * 0.5, 0.25),
            0.0,
            color,
        ));
    }
    let house = c + Vec2::new(-0.5, -0.4);
    let yaw = 0.3 * key.x as f32;
    out.push(
        block(
            Vec3::new(house.x, house.y, 0.6),
            Vec3::new(0.8, 0.6, 0.6),
            yaw,
            RED,
        )
        .with_anchor(house),
    );
    out.push(
        Draw::new(
            Prim::Roof {
                base: Vec3::new(house.x, house.y, 1.2),
                half: Vec2::new(0.9, 0.7),
                height: 0.6,
                yaw,
            },
            Paint::Flat(GOLD),
        )
        .with_side_paint(Paint::Flat(WHITE))
        .with_anchor(house),
    );
    out.push(Draw::new(
        Prim::Cylinder {
            base: Vec3::new(base.x + CHUNK - 0.5, base.y + 0.8, 0.0),
            radius: 0.25,
            height: 1.8,
        },
        Paint::Flat(BLUE),
    ));
    if key.y == 0 && (key.x == 0 || key.x == 1) {
        // One fence across the chunks' edge at x = 4, each half listed in its own chunk.
        let anchor = Vec2::new(CHUNK, 3.2);
        let x = if key.x == 0 { CHUNK - 0.6 } else { CHUNK + 0.6 };
        out.push(
            block(Vec3::new(x, 3.2, 0.4), Vec3::new(0.6, 0.1, 0.4), 0.0, WHITE).with_anchor(anchor),
        );
    }
    if sway {
        let tree = c + Vec2::new(1.0, 1.1);
        out.push(
            Draw::new(
                Prim::Cylinder {
                    base: Vec3::new(tree.x, tree.y, 0.0),
                    radius: 0.15,
                    height: 1.3,
                },
                Paint::Flat(RED),
            )
            .with_anchor(tree),
        );
        for k in 0..4u8 {
            let off = Vec2::new((k & 1) as f32 * 0.5 - 0.25, (k >> 1) as f32 * 0.5 - 0.25);
            out.push(
                Draw::new(
                    Prim::Sphere {
                        center: Vec3::new(tree.x + off.x, tree.y + off.y, 1.4 + 0.2 * k as f32),
                        radius: 0.45,
                    },
                    Paint::Flat(GREEN),
                )
                .with_anchor(tree)
                .with_sway(Sway::new(k * 3 + (key.y & 3) as u8, 1 + (k & 1))),
            );
        }
    }
}

/// Dynamic draws: a door anchored to chunk (0, 0)'s house, so a dynamic draw and a baked one
/// are one object, a loose ball and a capsule.
pub(super) fn dynamic() -> Vec<Draw<'static>> {
    let house = Vec2::new(CHUNK * 0.5 - 0.5, CHUNK * 0.5 - 0.4);
    vec![
        block(
            Vec3::new(house.x + 0.85, house.y, 0.35),
            Vec3::new(0.1, 0.3, 0.35),
            0.0,
            BLUE,
        )
        .with_anchor(house),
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

/// Sand, with water (animated) west of x = -2 and a checker of grey on the sand.
pub(super) fn shore(g: GroundSample) -> Option<GroundPaint> {
    Some(if g.world.x < -2.0 {
        GroundPaint::animated(Paint::Flat(WATER))
    } else if (g.pixel[0].div_euclid(6) + g.pixel[1].div_euclid(6)) % 2 == 0 {
        GroundPaint::still(Paint::Flat(SAND))
    } else {
        GroundPaint::still(Paint::Flat(GREY))
    })
}

/// Water at time `t`: bands across the world that move with `t`.
pub(super) fn ripple(t: u32) -> impl FnMut(GroundSample) -> Option<Paint> {
    move |g| {
        let band = ((g.world.y * 2.0).floor() as i32 + t as i32).rem_euclid(3);
        Some(Paint::Flat([30, 90 + 40 * band as u8, 200, 255]))
    }
}

pub(super) fn cpu_cache(layers: Option<IsoGpuLayers>) -> ChunkCache {
    let mut c = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    if let Some(l) = layers {
        if l.under {
            c = c.with_under_layer();
        }
        if l.ground {
            c = c.with_ground_layer();
        }
    }
    c
}

pub(super) fn gpu_cache(g: &Gpu, layers: Option<IsoGpuLayers>) -> GpuChunkCache {
    let c = GpuChunkCache::new(&g.draw, iso(), CHUNK, 3.0, usize::MAX).expect("cache");
    match layers {
        Some(l) => c.with_layers(l),
        None => c,
    }
}

pub(super) fn cpu_frame(layers: Option<IsoGpuLayers>) -> IsoFrame {
    let l = layers.unwrap_or(IsoGpuLayers::ANCHORS);
    let f = if l.under {
        IsoFrame::with_under_layer(VIEW[0], VIEW[1])
    } else {
        IsoFrame::new(VIEW[0], VIEW[1])
    };
    if l.ground {
        f.with_ground_layer()
    } else {
        f
    }
}

pub(super) fn gpu_frame(g: &Gpu, layers: Option<IsoGpuLayers>) -> IsoGpuFrame {
    match layers {
        Some(l) => g
            .draw
            .layered_frame(VIEW[0], VIEW[1], l)
            .expect("layered frame"),
        None => g.draw.frame(VIEW[0], VIEW[1]).expect("frame"),
    }
}

/// Every layer of `frame`; a plain frame's top compared without anchors, which it does not keep.
fn read_all(g: &Gpu, frame: &IsoGpuFrame) -> IsoGpuTexels {
    read(g, frame)
}

/// `cpu` with its anchors dropped, for a plain GPU frame.
fn without_anchors(cpu: &IsoFrame) -> IsoFrame {
    let mut f = IsoFrame::new(cpu.width(), cpu.height());
    for (d, s) in f.texels_mut().iter_mut().zip(cpu.texels()) {
        *d = Texel { anchor: None, ..*s };
    }
    f
}

pub(super) fn check(what: &str, layers: Option<IsoGpuLayers>, cpu: &IsoFrame, gpu: &IsoGpuTexels) {
    match layers {
        Some(_) => assert_layers(what, cpu, gpu, MAX_DRAW),
        None => assert_layers(what, &without_anchors(cpu), gpu, MAX_DRAW),
    }
}

const SETS: [Option<IsoGpuLayers>; 4] = [
    None,
    Some(IsoGpuLayers::ANCHORS),
    Some(IsoGpuLayers::UNDER),
    Some(IsoGpuLayers::ALL),
];

#[test]
fn layered_compose_matches_the_cpu_cache_in_every_layer() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in SETS {
        let mut cpu = cpu_cache(layers);
        let mut gpu = gpu_cache(&g, layers);
        let mut frame = gpu_frame(&g, layers);
        for (i, at) in VIEWS.into_iter().enumerate() {
            let p = view(at);
            cpu.update(&p, VIEW, 1, |k, out| town(k, out, true, false));
            gpu.update(&g.draw, &p, VIEW, 1, |k, out| town(k, out, true, false))
                .expect("bake");
            assert_eq!(
                cpu.keys().collect::<Vec<_>>(),
                gpu.keys().collect::<Vec<_>>()
            );
            let mut c = cpu_frame(layers);
            cpu.compose(&mut c, &p);
            c.draw(&p, &dynamic());
            let report = gpu
                .compose(&g.draw, &mut frame, &p, &dynamic())
                .expect("compose");
            assert_eq!(report.instances, 3);
            let t = read_all(&g, &frame);
            check(&format!("{layers:?}, view {i}"), layers, &c, &t);
            if let Some(under) = t.under.as_ref().filter(|_| i == 0) {
                // The fence's halves are one object: neither is under the other.
                let fence = |x: &Texel| x.anchor == Some(Vec2::new(CHUNK, 3.2));
                let n = t
                    .top
                    .iter()
                    .zip(under)
                    .filter(|(a, b)| fence(a) && fence(b))
                    .count();
                assert_eq!(n, 0, "the fence's halves peel as two objects");
                assert!(t.top.iter().filter(|x| fence(x)).count() > 20);
                assert!(under.iter().filter(|x| !x.is_empty()).count() > 300);
            }
        }
        g.draw.destroy_frame(frame);
        gpu.clear(&g.draw);
        assert_eq!(gpu.bytes(), 0);
    }
}

#[test]
fn swaying_chunks_compose_like_the_cpu_at_every_flutter_step() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in [None, Some(IsoGpuLayers::UNDER)] {
        let mut cpu = cpu_cache(layers);
        let mut gpu = gpu_cache(&g, layers);
        let mut frame = gpu_frame(&g, layers);
        let p = view(VIEWS[1]);
        cpu.update(&p, VIEW, 1, |k, out| town(k, out, true, true));
        gpu.update(&g.draw, &p, VIEW, 1, |k, out| town(k, out, true, true))
            .expect("bake");
        let mut moved = 0.0f64;
        let mut first: Option<Vec<Texel>> = None;
        for step in 0..8 {
            cpu.set_flutter_step(step);
            gpu.set_flutter_step(step);
            let mut c = cpu_frame(layers);
            cpu.compose(&mut c, &p);
            c.draw(&p, &dynamic());
            gpu.compose(&g.draw, &mut frame, &p, &dynamic())
                .expect("compose");
            let t = read_all(&g, &frame);
            check(&format!("{layers:?}, step {step}"), layers, &c, &t);
            match &first {
                None => first = Some(t.top.clone()),
                Some(f) => moved = moved.max(differ(f, &t.top).0),
            }
        }
        assert!(moved > 0.001, "the leaves never moved");
        // The flutter step follows the clock and its setting, as on the CPU.
        assert!(gpu.apply_setting(
            FLUTTER_FPS,
            &euc_reflect::settings::SettingValue::Float(4.0)
        ));
        gpu.set_flutter_time(2.6);
        assert_eq!((gpu.flutter_fps(), gpu.flutter_step()), (4.0, 10));
        g.draw.destroy_frame(frame);
    }
}

#[test]
fn baked_ground_matches_the_cpu_and_water_repaints() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in [None, Some(IsoGpuLayers::UNDER), Some(IsoGpuLayers::ALL)] {
        let mut cpu = cpu_cache(layers);
        let mut gpu = gpu_cache(&g, layers);
        let mut frame = gpu_frame(&g, layers);
        for (i, at) in [Vec2::new(-60.0, 0.0), Vec2::new(20.0, 30.0)]
            .into_iter()
            .enumerate()
        {
            let p = view(at);
            cpu.update_with_ground(&p, VIEW, 1, |k, out| town(k, out, false, true), shore);
            gpu.update_with_ground(
                &g.draw,
                &p,
                VIEW,
                1,
                |k, out| town(k, out, false, true),
                shore,
            )
            .expect("bake");
            // The rasters keep the last repaint, where the CPU repaints only its frame, so a
            // later view is compared after a repaint.
            for t in (if i == 0 { 0 } else { 1 })..3 {
                let mut c = cpu_frame(layers);
                cpu.compose(&mut c, &p);
                c.draw(&p, &dynamic());
                let mut repainted = 0;
                if t > 0 {
                    repainted = c.repaint_animated(&p, ripple(t));
                    let n = gpu
                        .repaint_animated(&g.draw, &p, VIEW, ripple(t))
                        .expect("repaint");
                    assert!(n > 0);
                }
                gpu.compose(&g.draw, &mut frame, &p, &dynamic())
                    .expect("compose");
                let texels = read_all(&g, &frame);
                check(
                    &format!("{layers:?}, view {i}, time {t}"),
                    layers,
                    &c,
                    &texels,
                );
                let water = texels
                    .top
                    .iter()
                    .filter(|x| x.flags & Texel::ANIMATED != 0)
                    .count();
                if i == 0 {
                    assert!(water > 1000, "{water} water texels");
                    assert!(t == 0 || repainted > 1000);
                }
            }
        }
        g.draw.destroy_frame(frame);
    }
}

pub(super) fn seen_disc() -> ExploreMask {
    let mut mask = ExploreMask::new(0.5, 64).expect("mask");
    mask.reveal_circle(Vec2::new(3.0, 1.0), 3.5, 1.0);
    mask
}

#[test]
fn the_layer_passes_work_on_a_composed_frame() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let mask = seen_disc();
    for layers in [IsoGpuLayers::UNDER, IsoGpuLayers::ALL] {
        let mut cpu = cpu_cache(Some(layers));
        let mut gpu = gpu_cache(&g, Some(layers));
        let p = view(VIEWS[1]);
        cpu.update_with_ground(&p, VIEW, 1, |k, out| town(k, out, false, true), shore);
        gpu.update_with_ground(
            &g.draw,
            &p,
            VIEW,
            1,
            |k, out| town(k, out, false, true),
            shore,
        )
        .expect("bake");
        let mut both = |gpu: &mut GpuChunkCache| {
            let mut c = cpu_frame(Some(layers));
            cpu.compose(&mut c, &p);
            c.draw(&p, &dynamic());
            let mut f = gpu_frame(&g, Some(layers));
            gpu.compose(&g.draw, &mut f, &p, &dynamic())
                .expect("compose");
            (c, f)
        };
        // Reveal, then the mask over it.
        let (mut c, mut f) = both(&mut gpu);
        let fell = reveal_anchors(&mut c, &p, &mask);
        g.layers.reveal_anchors(&mut f, &p, &mask).expect("reveal");
        let what = format!("{layers:?}, reveal");
        assert_layers(&what, &c, &read(&g, &f), MAX_PASS);
        assert!(fell > 100, "{what}: only {fell} fell");
        draw_explore_mask(&mut c, &p, &mask, FOG);
        g.layers
            .draw_explore_mask(&mut f, &p, &mask, FOG)
            .expect("mask");
        let d = colour_share(c.texels(), &gpu_colours(&g, &f));
        assert!(d <= MAX_PASS, "{what}, mask: {:.3}%", d * 100.0);
        g.draw.destroy_frame(f);
        // A cut round the middle of the view.
        let (mut c, mut f) = both(&mut gpu);
        let cut = CutAway::new(
            Vec2::new(80.0, 48.0),
            Vec2::new(40.0, 28.0),
            f32::NEG_INFINITY,
        );
        let n = c.cut_away(&p, &cut);
        g.layers.cut_away(&mut f, &p, &cut).expect("cut");
        assert!(n > 100);
        assert_layers(&format!("{layers:?}, cut"), &c, &read(&g, &f), MAX_PASS);
        g.draw.destroy_frame(f);
    }
}

#[test]
fn a_layered_frame_needs_a_cache_with_layers() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let mut plain = gpu_cache(&g, None);
    let p = view(VIEWS[0]);
    plain
        .update(&g.draw, &p, VIEW, 0, |k, out| town(k, out, true, false))
        .expect("bake");
    let mut frame = gpu_frame(&g, Some(IsoGpuLayers::UNDER));
    assert!(plain.compose(&g.draw, &mut frame, &p, &[]).is_err());
    g.draw.destroy_frame(frame);
    // A layered cache composes into a plain frame too: its tops, as a plain cache's.
    let mut layered = gpu_cache(&g, Some(IsoGpuLayers::ALL));
    layered
        .update(&g.draw, &p, VIEW, 0, |k, out| town(k, out, true, false))
        .expect("bake");
    let (mut a, mut b) = (gpu_frame(&g, None), gpu_frame(&g, None));
    plain
        .compose(&g.draw, &mut a, &p, &dynamic())
        .expect("compose");
    layered
        .compose(&g.draw, &mut b, &p, &dynamic())
        .expect("compose");
    assert_eq!(
        g.draw.read_texels(&a).expect("read"),
        g.draw.read_texels(&b).expect("read")
    );
    g.draw.destroy_frame(a);
    g.draw.destroy_frame(b);
}

#[test]
fn layered_chunks_evict_under_the_budget() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let layers = Some(IsoGpuLayers::ALL);
    assert_eq!(gpu_baked_texel_bytes(None), 24);
    assert_eq!(gpu_baked_texel_bytes(layers), 24 + 4 + 28 + 16);
    let mut probe = gpu_cache(&g, layers);
    let p0 = view(VIEWS[0]);
    probe
        .update(&g.draw, &p0, VIEW, 0, |k, out| town(k, out, true, true))
        .expect("bake");
    let budget = probe.bytes() * 3;
    assert_eq!(probe.bytes() % gpu_baked_texel_bytes(layers), 0);
    drop(probe);
    let mut cache = GpuChunkCache::new(&g.draw, iso(), CHUNK, 3.0, budget)
        .expect("cache")
        .with_layers(IsoGpuLayers::ALL);
    let mut evicted = 0;
    for step in 0..20 {
        let p = view(Vec2::new(step as f32 * 40.0, 0.0));
        let near = cache.chunks_near(&p, VIEW, 0);
        let report = cache
            .update(&g.draw, &p, VIEW, 0, |k, out| town(k, out, true, true))
            .expect("bake");
        for k in &report.evicted {
            assert!(
                near.binary_search(k).is_err(),
                "evicted a chunk in view: {k:?}"
            );
        }
        evicted += report.evicted.len();
        assert!(
            report.bytes <= budget,
            "step {step}: {} > {budget}",
            report.bytes
        );
        assert_eq!(report.bytes, cache.bytes());
    }
    assert!(evicted > 10, "{evicted}");
}
