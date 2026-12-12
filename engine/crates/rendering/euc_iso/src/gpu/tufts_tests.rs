//! ISO-36 on the GPU: bending and reaching sway, a gust and grass tufts in `GpuChunkCache`,
//! each composed frame against the CPU cache's. GPU tests run on whatever adapter is present
//! (lavapipe here) and return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};

use super::chunk_layers_tests::{
    check, cpu_cache, cpu_frame, dynamic, gpu_cache, gpu_frame, shore, view, VIEWS,
};
use super::layers_tests::{differ, gpu, read};
use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{BLUE, GOLD, GREEN, RED};
use crate::tests::STRICT;
use crate::tufts_tests::tufts;
use crate::{ChunkKey, Draw, Gust, IsoFrame, IsoGpuLayers, IsoGpuTexels, Paint, Prim, Sway, Texel};

/// Per chunk: a tree whose trunk holds still and whose canopy balls bend or reach, anchored to
/// the trunk, and a loose post that bends.
fn grove(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    let tree = base + Vec2::new(1.5, 2.0);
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
    for k in 0..3u8 {
        let off = Vec2::new(k as f32 * 0.4 - 0.4, (k & 1) as f32 * 0.3);
        let sway = match k {
            0 => Sway::bend(k + (key.x & 3) as u8, 2),
            1 => Sway::reach(k * 2, 3),
            _ => Sway::reach(5, 4),
        };
        out.push(
            Draw::new(
                Prim::Sphere {
                    center: Vec3::new(tree.x + off.x, tree.y + off.y, 1.5 + 0.2 * k as f32),
                    radius: 0.5,
                },
                Paint::Flat(if k == 1 { GOLD } else { GREEN }),
            )
            .with_anchor(tree)
            .with_sway(sway),
        );
    }
    out.push(
        Draw::new(
            Prim::Box {
                center: Vec3::new(base.x + 3.2, base.y + 0.7, 0.9),
                half: Vec3::new(0.15, 0.15, 0.9),
                yaw: 0.2,
            },
            Paint::Flat(BLUE),
        )
        .with_sway(Sway::bend(1, 3)),
    );
}

/// No pixel of any layer differs: blades whose feet share a row tie exactly, and both caches
/// break ties alike.
fn assert_exact(what: &str, layers: Option<IsoGpuLayers>, cpu: &IsoFrame, gpu: &IsoGpuTexels) {
    let strip = |t: &[Texel]| -> Vec<Texel> {
        t.iter()
            .map(|x| Texel {
                anchor: if layers.is_some() { x.anchor } else { None },
                ..*x
            })
            .collect()
    };
    assert_eq!(differ(&strip(cpu.texels()), &gpu.top).0, 0.0, "{what}: top");
    if let (Some(c), Some(g)) = (cpu.under(), gpu.under.as_ref()) {
        assert_eq!(differ(c, g).0, 0.0, "{what}: under");
    }
    if let (Some(c), Some(g)) = (cpu.ground(), gpu.ground.as_ref()) {
        assert_eq!(differ(c, g).0, 0.0, "{what}: ground");
    }
}

const LAYERS: [Option<IsoGpuLayers>; 3] =
    [None, Some(IsoGpuLayers::UNDER), Some(IsoGpuLayers::ALL)];

#[test]
fn bend_and_reach_compose_like_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for (n, layers) in LAYERS.into_iter().take(2).enumerate() {
        for gust in [None, Some(Gust::new(Vec2::new(1.0, 0.5), 3.0))] {
            let mut cpu = cpu_cache(layers);
            let mut gpu = gpu_cache(&g, layers);
            cpu.set_gust(gust);
            gpu.set_gust(gust);
            assert_eq!(gpu.gust(), gust);
            let mut frame = gpu_frame(&g, layers);
            let p = view(VIEWS[n + 1]);
            cpu.update(&p, VIEW, 1, grove);
            gpu.update(&g.draw, &p, VIEW, 1, grove).expect("bake");
            let mut first: Option<Vec<Texel>> = None;
            let mut moved = 0.0f64;
            for step in 0..12 {
                cpu.set_flutter_step(step);
                gpu.set_flutter_step(step);
                let mut c = cpu_frame(layers);
                cpu.compose(&mut c, &p);
                c.draw(&p, &dynamic());
                gpu.compose(&g.draw, &mut frame, &p, &dynamic())
                    .expect("compose");
                let t = read(&g, &frame);
                let what = format!("{layers:?}, {gust:?}, step {step}");
                check(&what, layers, &c, &t);
                assert_exact(&what, layers, &c, &t);
                match &first {
                    None => first = Some(t.top.clone()),
                    Some(f) => moved = moved.max(differ(f, &t.top).0),
                }
            }
            assert!(moved > 0.001, "the canopies never moved");
            g.draw.destroy_frame(frame);
        }
    }
}

#[test]
fn tufts_compose_like_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for (n, layers) in LAYERS.into_iter().enumerate() {
        for gust in [None, Some(Gust::new(Vec2::new(-0.5, 1.0), 2.5))] {
            let grass = tufts(1 + n as u8, [1, 3], 0.25);
            let mut cpu = cpu_cache(layers).with_tufts(grass);
            let mut gpu = gpu_cache(&g, layers).with_tufts(grass);
            assert_eq!(gpu.tufts(), Some(&grass));
            cpu.set_gust(gust);
            gpu.set_gust(gust);
            let mut frame = gpu_frame(&g, layers);
            let p = view(VIEWS[n]);
            cpu.update_with_ground(&p, VIEW, 1, grove, shore);
            gpu.update_with_ground(&g.draw, &p, VIEW, 1, grove, shore)
                .expect("bake");
            let mut first: Option<Vec<Texel>> = None;
            let mut moved = 0.0f64;
            for step in 0..8 {
                cpu.set_flutter_step(step);
                gpu.set_flutter_step(step);
                let mut c = cpu_frame(layers);
                cpu.compose(&mut c, &p);
                c.draw(&p, &dynamic());
                gpu.compose(&g.draw, &mut frame, &p, &dynamic())
                    .expect("compose");
                let t = read(&g, &frame);
                let what = format!("{layers:?}, {gust:?}, step {step}");
                check(&what, layers, &c, &t);
                assert_exact(&what, layers, &c, &t);
                let blades = c.texels().iter().filter(|x| x.color == GREEN).count();
                assert!(blades > 300, "{what}: {blades} blades");
                match &first {
                    None => first = Some(t.top.clone()),
                    Some(f) => moved = moved.max(differ(f, &t.top).0),
                }
            }
            assert!(moved > 0.001, "the grass never moved");
            // Reduced motion holds the grass at rest on the GPU too.
            cpu.set_reduced_motion(true);
            gpu.set_reduced_motion(true);
            let mut c = cpu_frame(layers);
            cpu.compose(&mut c, &p);
            gpu.compose(&g.draw, &mut frame, &p, &[]).expect("compose");
            check(&format!("{layers:?}, held"), layers, &c, &read(&g, &frame));
            g.draw.destroy_frame(frame);
        }
    }
}
