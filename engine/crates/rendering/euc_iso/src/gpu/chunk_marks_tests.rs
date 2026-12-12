//! ISO-25: baked shadows and decals in `GpuChunkCache`, each composed frame against the CPU
//! cache's composed frame with the same options and dynamic draws: colours, paints, flags and
//! anchors within ISO-07a's tolerance, and the shadow marks within ISO-07d's. GPU tests run on
//! whatever adapter is present (lavapipe in CI) and return early, saying so, when there is none.

use std::sync::Arc;

use euc_math::{Vec2, Vec3};

use super::chunk_layers_tests::{
    cpu_cache, cpu_frame, dynamic, gpu_cache, gpu_frame, iso, ripple, seen_disc, shore, town, view,
    VIEWS,
};
use super::layers_tests::{assert_layers, gpu, read, Gpu, MAX_DRAW, MAX_PASS};
use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{BLUE, GOLD};
use crate::tests::STRICT;
use crate::{
    reveal_anchors, ChunkCache, ChunkKey, CutAway, Decal, Draw, GpuChunkCache, IsoFrame,
    IsoGpuFrame, IsoGpuLayers, IsoGpuPasses, IsoGpuTexels, IsoImage, Paint, Prim, ShadowPass,
    ShadowReceivers, Sun, Texel,
};

const PINK: [u8; 4] = [250, 60, 200, 255];

/// A low sun from the south-west, so the houses' and posts' shadows reach the next chunk.
fn sun() -> Sun {
    Sun {
        direction: Vec3::new(0.6, 0.2, 0.5),
        ambient: 0.25,
        ..Sun::default()
    }
}

fn caches(
    g: &Gpu,
    layers: Option<IsoGpuLayers>,
    receivers: &ShadowReceivers,
) -> (ChunkCache, GpuChunkCache) {
    (
        cpu_cache(layers).with_baked_shadows(sun(), receivers.clone()),
        gpu_cache(g, layers).with_baked_shadows(sun(), receivers.clone()),
    )
}

fn bake(g: &Gpu, cpu: &mut ChunkCache, gpu: &mut GpuChunkCache, at: Vec2) {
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
    assert_eq!(
        cpu.keys().collect::<Vec<_>>(),
        gpu.keys().collect::<Vec<_>>()
    );
}

fn compose(
    g: &Gpu,
    cpu: &mut ChunkCache,
    gpu: &mut GpuChunkCache,
    layers: Option<IsoGpuLayers>,
    at: Vec2,
) -> (IsoFrame, IsoGpuFrame) {
    let p = view(at);
    let mut c = cpu_frame(layers);
    cpu.compose(&mut c, &p);
    c.draw(&p, &dynamic());
    let mut f = gpu_frame(g, layers);
    gpu.compose(&g.draw, &mut f, &p, &dynamic())
        .expect("compose");
    (c, f)
}

/// `cpu` with its anchors dropped, for a plain GPU frame.
fn plain(cpu: &IsoFrame) -> IsoFrame {
    let mut f = IsoFrame::new(cpu.width(), cpu.height());
    for (d, s) in f.texels_mut().iter_mut().zip(cpu.texels()) {
        *d = Texel { anchor: None, ..*s };
    }
    f
}

/// The share of drawn pixels whose shadow mark differs, and how many the CPU marks.
fn marks(cpu: &[Texel], gpu: &[Texel]) -> (f64, usize) {
    let n = cpu
        .iter()
        .zip(gpu)
        .filter(|(c, g)| c.shadowed != g.shadowed)
        .count();
    (
        n as f64 / cpu.len() as f64,
        cpu.iter().filter(|c| c.shadowed).count(),
    )
}

/// Every layer's texels within ISO-07a's tolerance and its marks within ISO-07d's. Returns the
/// CPU's marks in the top layer.
fn check(what: &str, layers: Option<IsoGpuLayers>, cpu: &IsoFrame, gpu: &IsoGpuTexels) -> usize {
    match layers {
        Some(_) => assert_layers(what, cpu, gpu, MAX_DRAW),
        None => assert_layers(what, &plain(cpu), gpu, MAX_DRAW),
    }
    let pairs = [
        ("top", Some(cpu.texels()), Some(&gpu.top[..])),
        ("under", cpu.under(), gpu.under.as_deref()),
        ("ground", cpu.ground(), gpu.ground.as_deref()),
    ];
    let mut top = 0;
    for (name, c, g) in pairs {
        let (Some(c), Some(g)) = (c, g) else { continue };
        let (d, n) = marks(c, g);
        eprintln!(
            "{what}, {name}: {n} marked on the CPU, {:.4}% differ",
            d * 100.0
        );
        assert!(
            d <= MAX_PASS,
            "{what}, {name}: {:.3}% of marks differ",
            d * 100.0
        );
        if name == "top" {
            top = n;
        }
    }
    top
}

#[test]
fn baked_shadows_match_the_cpu_cache_in_every_layer() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in [None, Some(IsoGpuLayers::ALL)] {
        for receivers in [ShadowReceivers::Ground, ShadowReceivers::All] {
            let (mut cpu, mut gpu) = caches(&g, layers, &receivers);
            assert_eq!(gpu.shadow_reach(), cpu.shadow_reach());
            assert!(gpu.shadow_reach() >= 1, "the shadows reach the next chunk");
            assert!(gpu.baked_shadows().is_some());
            for at in [VIEWS[0], VIEWS[1]] {
                bake(&g, &mut cpu, &mut gpu, at);
                let (c, f) = compose(&g, &mut cpu, &mut gpu, layers, at);
                let what = format!("{layers:?}, {receivers:?}, at {at:?}");
                let n = check(&what, layers, &c, &read(&g, &f));
                assert!(n > 300, "{what}: only {n} marked");
                g.draw.destroy_frame(f);
            }
        }
    }
}

#[test]
fn baked_marks_survive_reveal_and_cut() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let layers = Some(IsoGpuLayers::ALL);
    let (mut cpu, mut gpu) = caches(&g, layers, &ShadowReceivers::All);
    let at = VIEWS[1];
    let p = view(at);
    bake(&g, &mut cpu, &mut gpu, at);
    let mask = seen_disc();
    let (mut c, mut f) = compose(&g, &mut cpu, &mut gpu, layers, at);
    let fell = reveal_anchors(&mut c, &p, &mask);
    g.layers.reveal_anchors(&mut f, &p, &mask).expect("reveal");
    assert!(fell > 100, "only {fell} fell");
    check("reveal", layers, &c, &read(&g, &f));
    g.draw.destroy_frame(f);
    let (mut c, mut f) = compose(&g, &mut cpu, &mut gpu, layers, at);
    let cut = CutAway::new(
        Vec2::new(80.0, 48.0),
        Vec2::new(40.0, 28.0),
        f32::NEG_INFINITY,
    );
    assert!(c.cut_away(&p, &cut) > 100);
    g.layers.cut_away(&mut f, &p, &cut).expect("cut");
    check("cut", layers, &c, &read(&g, &f));
    g.draw.destroy_frame(f);
}

#[test]
fn a_moving_caster_adds_to_the_seeded_light() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let passes = IsoGpuPasses::new(g.draw.device()).expect("passes");
    for layers in [None, Some(IsoGpuLayers::ALL)] {
        let receivers = ShadowReceivers::Ground;
        let (mut cpu, mut gpu) = caches(&g, layers, &receivers);
        let at = VIEWS[0];
        let p = view(at);
        bake(&g, &mut cpu, &mut gpu, at);
        let (mut c, f) = compose(&g, &mut cpu, &mut gpu, layers, at);
        let mut light = passes.light(&f).expect("light");
        // Seeded alone, the light holds the composed frame's marks.
        gpu.seed_light(&f, &mut light).expect("seed");
        let seeded = passes.read_light(&light).expect("light readback");
        let d = c
            .texels()
            .iter()
            .zip(&seeded)
            .filter(|(t, (s, _))| t.shadowed != *s)
            .count() as f64
            / seeded.len() as f64;
        assert!(d <= MAX_PASS, "{layers:?}: {:.3}% seeded differ", d * 100.0);
        let before = seeded.iter().filter(|(s, _)| *s).count();
        // A tall figure walking by casts a shadow of its own, added to the baked ones.
        let moving = [Draw::new(
            Prim::Capsule {
                a: Vec3::new(1.0, 2.0, 0.3),
                b: Vec3::new(1.0, 2.0, 2.4),
                radius: 0.4,
            },
            Paint::Flat(BLUE),
        )];
        let pass = ShadowPass::new(receivers.clone()).keeping();
        c.shadows_with(&p, &sun(), &moving, &pass);
        passes
            .shadows_with(&g.draw, &f, &mut light, &p, &sun(), &moving, &pass)
            .expect("shadows_with");
        let lit = passes.read_light(&light).expect("light readback");
        let d = c
            .texels()
            .iter()
            .zip(&lit)
            .filter(|(t, (s, _))| t.shadowed != *s)
            .count() as f64
            / lit.len() as f64;
        let after = lit.iter().filter(|(s, _)| *s).count();
        eprintln!(
            "{layers:?}: {before} seeded, {after} after the keeping pass, {:.4}% differ",
            d * 100.0
        );
        assert!(d <= MAX_PASS, "{layers:?}: {:.3}% differ", d * 100.0);
        assert!(after > before + 20, "the moving caster added no shadow");
        passes.destroy_light(light);
        g.draw.destroy_frame(f);
    }
}

/// A 4 by 3 image: a gold frame round a clear middle, its corner texel half clear.
fn stencil() -> Arc<IsoImage> {
    let mut rgba = Vec::new();
    for y in 0..3 {
        for x in 0..4 {
            let edge = x == 0 || y == 0 || x == 3 || y == 2;
            let a = match (x, y) {
                (0, 0) => 100,
                _ if edge => 255,
                _ => 0,
            };
            rgba.extend_from_slice(&[GOLD[0], GOLD[1], GOLD[2], a]);
        }
    }
    Arc::new(IsoImage::new(4, 3, rgba).expect("image"))
}

#[test]
fn decals_match_the_cpu_cache_and_reach_chunks_baked_later() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in [None, Some(IsoGpuLayers::ALL)] {
        let (mut cpu, mut gpu) = caches(&g, layers, &ShadowReceivers::Ground);
        bake(&g, &mut cpu, &mut gpu, VIEWS[0]);
        // A disc across the edge of chunks (0, 0) and (1, 0), and an image laid on the ground.
        let decals = [
            Decal::disc(Vec2::new(CHUNK, 2.0), 1.3, Paint::Flat(PINK)),
            Decal::image(Vec2::new(1.5, 1.0), stencil(), 0.4),
        ];
        for d in decals {
            cpu.add_decal(d.clone());
            let painted = gpu.add_decal(&g.draw, d).expect("decal");
            assert!(painted >= 1, "the decal reached no chunk");
        }
        assert_eq!(gpu.decals(), cpu.decals());
        let what = format!("{layers:?}, decals");
        let (c, f) = compose(&g, &mut cpu, &mut gpu, layers, VIEWS[0]);
        check(&what, layers, &c, &read(&g, &f));
        let pink = c.texels().iter().filter(|t| t.color == PINK).count();
        assert!(pink > 100, "{what}: only {pink} pink pixels");
        g.draw.destroy_frame(f);
        // Baked again, a chunk gets the kept decals back.
        let key = ChunkKey { x: 0, y: 0 };
        cpu.invalidate(key);
        gpu.invalidate(&g.draw, key);
        assert!(!gpu.is_baked(key));
        bake(&g, &mut cpu, &mut gpu, VIEWS[0]);
        let (c, f) = compose(&g, &mut cpu, &mut gpu, layers, VIEWS[0]);
        check(&format!("{what}, baked again"), layers, &c, &read(&g, &f));
        g.draw.destroy_frame(f);
        gpu.clear_decals();
        assert!(gpu.decals().is_empty());
    }
}

#[test]
fn a_decal_on_water_is_not_repainted() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let layers = Some(IsoGpuLayers::ALL);
    let (mut cpu, mut gpu) = caches(&g, layers, &ShadowReceivers::Ground);
    let at = VIEWS[2];
    let p = view(at);
    bake(&g, &mut cpu, &mut gpu, at);
    // On the water west of x = -2, and on the shore across it.
    for d in [
        Decal::disc(Vec2::new(-3.2, 10.0), 1.2, Paint::Flat(PINK)),
        Decal::disc(Vec2::new(-2.0, 12.0), 1.0, Paint::Flat(PINK)),
    ] {
        cpu.add_decal(d.clone());
        gpu.add_decal(&g.draw, d).expect("decal");
    }
    for t in 1..3 {
        let mut c = cpu_frame(layers);
        cpu.compose(&mut c, &p);
        c.draw(&p, &dynamic());
        let repainted = c.repaint_animated(&p, ripple(t));
        let gpu_repainted = gpu
            .repaint_animated(&g.draw, &p, VIEW, ripple(t))
            .expect("repaint");
        assert!(repainted > 300 && gpu_repainted > 300);
        let mut f = gpu_frame(&g, layers);
        gpu.compose(&g.draw, &mut f, &p, &dynamic())
            .expect("compose");
        let what = format!("water at {t}");
        check(&what, layers, &c, &read(&g, &f));
        let pink = c.texels().iter().filter(|x| x.color == PINK).count();
        assert!(pink > 100, "{what}: only {pink} pink pixels");
        g.draw.destroy_frame(f);
    }
}

#[test]
fn invalidating_drops_the_chunks_a_shadow_reaches() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let (mut cpu, mut gpu) = caches(&g, None, &ShadowReceivers::All);
    bake(&g, &mut cpu, &mut gpu, VIEWS[0]);
    let before = gpu.bytes();
    let key = ChunkKey { x: 0, y: 0 };
    cpu.invalidate(key);
    gpu.invalidate(&g.draw, key);
    assert_eq!(
        cpu.keys().collect::<Vec<_>>(),
        gpu.keys().collect::<Vec<_>>()
    );
    let r = gpu.shadow_reach() as i32;
    for k in gpu.keys() {
        assert!((k.x - key.x).abs() > r || (k.y - key.y).abs() > r);
    }
    assert!(gpu.bytes() < before);
    // Without baked shadows only the chunk itself drops.
    let mut plain = gpu_cache(&g, None);
    let p = view(VIEWS[0]);
    plain
        .update(&g.draw, &p, VIEW, 1, |k, out| town(k, out, false, false))
        .expect("bake");
    let n = plain.keys().count();
    plain.invalidate(&g.draw, key);
    assert_eq!(plain.keys().count(), n - 1);
}

#[test]
fn a_cache_without_marks_is_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for layers in [None, Some(IsoGpuLayers::ALL)] {
        let mut cpu = cpu_cache(layers);
        let mut gpu = gpu_cache(&g, layers);
        assert!(gpu.baked_shadows().is_none());
        assert_eq!(gpu.shadow_reach(), 0);
        bake(&g, &mut cpu, &mut gpu, VIEWS[1]);
        let (c, f) = compose(&g, &mut cpu, &mut gpu, layers, VIEWS[1]);
        let t = read(&g, &f);
        check(&format!("{layers:?}, no marks"), layers, &c, &t);
        let marked = t
            .top
            .iter()
            .chain(t.under.iter().flatten())
            .chain(t.ground.iter().flatten())
            .filter(|x| x.shadowed)
            .count();
        assert_eq!(marked, 0);
        g.draw.destroy_frame(f);
    }
    let _ = iso();
}
