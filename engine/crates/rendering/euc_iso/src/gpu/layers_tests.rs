//! ISO-23: the layers, the fall-through, the anchor-aware mask, cut-away and x-ray on the GPU
//! against the CPU reference. GPU tests run on whatever adapter is present (lavapipe in CI) and
//! return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;
use euc_tilemap::ExploreMask;

use crate::frame_tests::{BLUE, GOLD, GREEN, GREY, RED, WHITE};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, gpu_instances, reveal_anchors, CutAway, Draw, GroundPaint, GroundPaints,
    GroundSample, IsoFrame, IsoGpu, IsoGpuFrame, IsoGpuLayerPasses, IsoGpuLayers, IsoGpuTexels,
    IsoProjection, Paint, Prim, Texel, XRay, INSTANCE_BYTES,
};

const W: u32 = 160;
const H: u32 = 96;
// ISO-07a's tolerances per layer, and ISO-07d's per pass, as shares of the canvas: on lavapipe
// no pixel differs in any test below unless its comment says otherwise.
pub(crate) const MAX_DRAW: f64 = 0.002;
const MAX_DEPTH: f32 = 1e-3;
pub(crate) const MAX_PASS: f64 = 0.005;
pub(crate) const FOG: [u8; 4] = [10, 10, 30, 255];
const PINK: [u8; 4] = [250, 60, 200, 255];
const WATER: [u8; 4] = [30, 90, 200, 255];

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

pub(crate) struct Gpu {
    pub(crate) draw: IsoGpu,
    pub(crate) layers: IsoGpuLayerPasses,
}

pub(crate) fn gpu() -> Option<Gpu> {
    let Some(device) = Device::headless_for_test() else {
        eprintln!("no GPU adapter: skipping the ISO-23 GPU comparisons");
        return None;
    };
    Some(Gpu {
        draw: IsoGpu::new(&device).expect("draw pipeline"),
        layers: IsoGpuLayerPasses::new(&device).expect("layer pipelines"),
    })
}

fn frame(g: &Gpu, layers: IsoGpuLayers) -> IsoGpuFrame {
    g.draw.layered_frame(W, H, layers).expect("layered frame")
}

pub(crate) fn read(g: &Gpu, frame: &IsoGpuFrame) -> IsoGpuTexels {
    g.draw.read_layers(frame).expect("readback")
}

/// The share of pixels whose texel differs (coverage, colour, paint, flags or anchor), and the
/// largest depth gap where they agree.
pub(crate) fn differ(cpu: &[Texel], gpu: &[Texel]) -> (f64, f32) {
    assert_eq!(cpu.len(), gpu.len());
    let mut n = 0;
    let mut depth = 0.0f32;
    for (c, g) in cpu.iter().zip(gpu) {
        let same = c.is_empty() == g.is_empty()
            && (c.is_empty()
                || (c.color == g.color
                    && c.paint == g.paint
                    && c.flags == g.flags
                    && c.anchor == g.anchor));
        if !same {
            n += 1;
        } else if !c.is_empty() {
            depth = depth.max((c.depth - g.depth).abs());
        }
    }
    (n as f64 / cpu.len() as f64, depth)
}

/// Every layer of `gpu` against `cpu`'s within ISO-07a's tolerances.
pub(crate) fn assert_layers(what: &str, cpu: &IsoFrame, gpu: &IsoGpuTexels, share: f64) {
    let layers = [
        ("top", Some(cpu.texels()), Some(&gpu.top[..])),
        ("under", cpu.under(), gpu.under.as_deref()),
        ("ground", cpu.ground(), gpu.ground.as_deref()),
    ];
    for (name, c, g) in layers {
        match (c, g) {
            (Some(c), Some(g)) => {
                let (d, depth) = differ(c, g);
                eprintln!(
                    "{what}, {name}: {:.4}% differ, depth within {depth:e}",
                    d * 100.0
                );
                assert!(
                    d <= share,
                    "{what}, {name}: {:.3}% of pixels differ",
                    d * 100.0
                );
                assert!(depth <= MAX_DEPTH, "{what}, {name}: depth off by {depth}");
            }
            (None, None) => {}
            _ => panic!("{what}: the {name} layer is kept on one side only"),
        }
    }
}

fn colours(texels: &[Texel]) -> Vec<[u8; 4]> {
    texels.iter().map(|t| t.color).collect()
}

/// The share of pixels whose colour differs.
pub(crate) fn colour_share(cpu: &[Texel], gpu: &[[u8; 4]]) -> f64 {
    let n = cpu.iter().zip(gpu).filter(|(c, g)| c.color != **g).count();
    n as f64 / cpu.len() as f64
}

pub(crate) fn gpu_colours(g: &Gpu, frame: &IsoGpuFrame) -> Vec<[u8; 4]> {
    let bytes = g
        .draw
        .device()
        .read_texture(frame.color(), 0, 0)
        .expect("colour readback")
        .bytes;
    bytes.as_chunks::<4>().0.to_vec()
}

fn block(center: Vec3, half: Vec3, color: [u8; 4]) -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center,
            half,
            yaw: 0.0,
        },
        Paint::Flat(color),
    )
}

/// A house at `at`: a body with gable-coloured ends and a roof, anchored to `anchor` when given.
fn house(at: Vec2, anchor: Option<Vec2>) -> Vec<Draw<'static>> {
    let body = block(Vec3::new(at.x, at.y, 0.75), Vec3::new(1.0, 1.0, 0.75), RED);
    let roof = Draw::new(
        Prim::Roof {
            base: Vec3::new(at.x, at.y, 1.5),
            half: Vec2::new(1.2, 1.2),
            height: 1.0,
            yaw: 0.4,
        },
        Paint::Flat(BLUE),
    )
    .with_side_paint(Paint::Flat(GOLD));
    match anchor {
        Some(a) => vec![body.with_anchor(a), roof.with_anchor(a)],
        None => vec![body, roof],
    }
}

/// A tree at `at`: a trunk and a crown, anchored to `anchor`.
fn tree(at: Vec2, anchor: Vec2) -> Vec<Draw<'static>> {
    vec![
        Draw::new(
            Prim::Cylinder {
                base: Vec3::new(at.x, at.y, 0.0),
                radius: 0.25,
                height: 1.6,
            },
            Paint::Flat(GOLD),
        )
        .with_anchor(anchor),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(at.x, at.y, 2.2),
                radius: 1.0,
            },
            Paint::Flat(GREEN),
        )
        .with_anchor(anchor),
    ]
}

/// Houses on seen, unseen and half-seen ground, a loose house, a tree before a shed whose
/// anchors are both unseen, and a figure that is its own object.
fn scene() -> Vec<Draw<'static>> {
    let mut d = Vec::new();
    d.extend(house(Vec2::new(-1.0, -1.0), Some(Vec2::new(-1.0, -1.0))));
    d.extend(house(Vec2::new(4.0, -3.0), Some(Vec2::new(14.0, -3.0))));
    d.extend(house(Vec2::new(-4.5, 2.5), Some(Vec2::new(-5.3, 2.5))));
    d.extend(house(Vec2::new(3.0, 3.5), None));
    // The shed and the tree before it (toward the camera), each anchored to unseen ground.
    let t = proj().basis().toward_camera();
    let toward = Vec2::new(t.x, t.y) * (1.8 / Vec2::new(t.x, t.y).length());
    let shed_at = Vec2::new(-1.0, 5.5);
    d.extend(house(shed_at, Some(Vec2::new(14.0, 14.0))));
    d.extend(tree(shed_at + toward, Vec2::new(-14.0, 14.0)));
    d.push(Draw::new(
        Prim::Capsule {
            a: Vec3::new(1.5, 0.5, 0.3),
            b: Vec3::new(1.5, 0.5, 1.4),
            radius: 0.3,
        },
        Paint::Flat(WHITE),
    ));
    d
}

/// A box under everything, for frames without the ground pass.
fn floor() -> Draw<'static> {
    block(
        Vec3::new(0.0, 0.0, -0.25),
        Vec3::new(20.0, 20.0, 0.25),
        GREY,
    )
}

/// Sand with pools of water, flagged animated.
fn ground_colour(s: GroundSample) -> Option<GroundPaint> {
    let w = s.world;
    if (w.x - 2.0).powi(2) + (w.y + 1.0).powi(2) < 4.0 || w.x < -6.0 {
        Some(GroundPaint::animated(Paint::Flat(WATER)))
    } else {
        Some(GroundPaint::still(Paint::Flat(GREY)))
    }
}

/// Water's colour at a step, from the pixel only, so both sides ask the same.
fn ripple(step: u8) -> impl Fn(GroundSample) -> Option<Paint> {
    move |s| {
        let k = (s.pixel[0] + s.pixel[1] + i32::from(step)).rem_euclid(3) as u8;
        Some(Paint::Flat([30, 90 + 40 * k, 200, 255]))
    }
}

/// A mask seen round the origin with a soft edge, so the dither decides some pixels.
fn mask() -> ExploreMask {
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, 6.0, 2.0);
    mask
}

fn cpu_frame(layers: IsoGpuLayers) -> IsoFrame {
    let f = if layers.under {
        IsoFrame::with_under_layer(W, H)
    } else {
        IsoFrame::new(W, H)
    };
    if layers.ground {
        f.with_ground_layer()
    } else {
        f
    }
}

/// The scene drawn into a CPU and a GPU frame with `layers`: over the ground pass when
/// `ground`, else over a floor box.
fn both(g: &Gpu, layers: IsoGpuLayers, ground: bool) -> (IsoFrame, IsoGpuFrame) {
    let p = proj();
    let mut cpu = cpu_frame(layers);
    let mut gpu = frame(g, layers);
    if ground {
        cpu.draw_ground(&p, 0.0, ground_colour);
        cpu.draw(&p, &scene());
        let paints = GroundPaints::new(&p, W, H, 0.0, ground_colour);
        g.draw
            .draw_over_ground(&mut gpu, &p, &paints, &scene())
            .expect("draw over ground");
    } else {
        let mut draws = vec![floor()];
        draws.extend(scene());
        cpu.draw(&p, &draws);
        g.draw.draw(&mut gpu, &p, &draws).expect("draw");
    }
    (cpu, gpu)
}

#[test]
fn anchored_layers_match_the_cpu_in_every_draw_order() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    let mut draws = vec![floor()];
    draws.extend(scene());
    for (order, draws) in [
        ("forward", draws.clone()),
        ("reversed", {
            let mut r = draws.clone();
            r.reverse();
            r
        }),
    ] {
        for layers in [IsoGpuLayers::ANCHORS, IsoGpuLayers::UNDER] {
            let mut cpu = cpu_frame(layers);
            cpu.draw(&p, &draws);
            let mut gpu = frame(&g, layers);
            g.draw.draw(&mut gpu, &p, &draws).expect("draw");
            let read = read(&g, &gpu);
            assert_layers(&format!("{order}, {layers:?}"), &cpu, &read, MAX_DRAW);
            // The scene has anchored texels in the top and the under layer, and both kinds.
            assert!(read.top.iter().filter(|t| t.anchor.is_some()).count() > 200);
            if let Some(u) = &read.under {
                assert!(u.iter().filter(|t| t.anchor.is_some()).count() > 50);
                assert!(u.iter().filter(|t| t.color == GREY).count() > 200);
            }
            g.draw.destroy_frame(gpu);
        }
    }
    // The layers do not depend on the order the draws came in, on either side.
    let mut forward = IsoFrame::with_under_layer(W, H);
    forward.draw(&p, &draws);
    let mut g1 = frame(&g, IsoGpuLayers::UNDER);
    let mut g2 = frame(&g, IsoGpuLayers::UNDER);
    g.draw.draw(&mut g1, &p, &draws).expect("draw");
    let mut reversed = draws.clone();
    reversed.reverse();
    g.draw.draw(&mut g2, &p, &reversed).expect("draw");
    let (a, b) = (read(&g, &g1), read(&g, &g2));
    let (d, _) = differ(a.under.as_deref().unwrap(), b.under.as_deref().unwrap());
    assert!(d <= MAX_DRAW, "{d}");
    g.draw.destroy_frame(g1);
    g.draw.destroy_frame(g2);
}

#[test]
fn layers_over_the_ground_pass_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    for layers in [
        IsoGpuLayers::ALL,
        IsoGpuLayers::UNDER,
        IsoGpuLayers {
            under: false,
            ground: true,
        },
    ] {
        let (mut cpu, mut gpu) = both(&g, layers, true);
        assert_layers(&format!("{layers:?}"), &cpu, &read(&g, &gpu), MAX_DRAW);
        // Water repaints in every layer, staying hidden under primitives.
        let mut paints = GroundPaints::new(&p, W, H, 0.0, ground_colour);
        for step in 1..3 {
            cpu.repaint_animated(&p, ripple(step));
            paints.repaint(ripple(step));
            g.draw.repaint_animated(&mut gpu, &paints).expect("repaint");
            let read = read(&g, &gpu);
            assert_layers(&format!("{layers:?}, step {step}"), &cpu, &read, MAX_DRAW);
        }
        g.draw.destroy_frame(gpu);
    }
    // Drawn without the ground pass, the ground layer holds nothing, as on the CPU.
    let (cpu, gpu) = both(&g, IsoGpuLayers::ALL, false);
    let read = read(&g, &gpu);
    assert!(read.ground.as_ref().unwrap().iter().all(Texel::is_empty));
    assert_layers("ALL without the ground pass", &cpu, &read, MAX_DRAW);
    g.draw.destroy_frame(gpu);
}

#[test]
fn reveal_anchors_matches_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    let mask = mask();
    for (layers, ground) in [
        (IsoGpuLayers::UNDER, false),
        (IsoGpuLayers::UNDER, true),
        (IsoGpuLayers::ALL, true),
        (IsoGpuLayers::ANCHORS, false),
    ] {
        let (mut cpu, mut gpu) = both(&g, layers, ground);
        let before = cpu.texels().to_vec();
        let fell = reveal_anchors(&mut cpu, &p, &mask);
        g.layers
            .reveal_anchors(&mut gpu, &p, &mask)
            .expect("reveal");
        let what = format!("reveal, {layers:?}, ground pass {ground}");
        let revealed = read(&g, &gpu);
        assert_layers(&what, &cpu, &revealed, MAX_PASS);
        if layers.under {
            assert!(fell > 100, "{what}: only {fell} pixels fell");
        } else {
            // Without an under layer nothing falls, on either side (checked above).
            assert_eq!(fell, 0);
            assert_eq!(cpu.texels(), &before[..]);
        }
        if layers.ground {
            // The tree before the shed falls through to ground: no shed or tree is left
            // where both anchors are unseen.
            assert!(revealed.top.iter().filter(|t| t.color == GREEN).count() < 10);
        }
        // Water still repaints after the fall-through.
        if ground {
            let mut paints = GroundPaints::new(&p, W, H, 0.0, ground_colour);
            cpu.repaint_animated(&p, ripple(1));
            paints.repaint(ripple(1));
            g.draw.repaint_animated(&mut gpu, &paints).expect("repaint");
            assert_layers(
                &format!("{what}, repainted"),
                &cpu,
                &read(&g, &gpu),
                MAX_PASS,
            );
        }
        // Then the mask, anchored objects fogging whole.
        draw_explore_mask(&mut cpu, &p, &mask, FOG);
        g.layers
            .draw_explore_mask(&mut gpu, &p, &mask, FOG)
            .expect("mask");
        let d = colour_share(cpu.texels(), &gpu_colours(&g, &gpu));
        eprintln!("{what}, mask: {:.4}% differ", d * 100.0);
        assert!(d <= MAX_PASS, "{what}, mask: {:.3}%", d * 100.0);
        g.draw.destroy_frame(gpu);
    }
}

#[test]
fn cut_away_matches_the_cpu_with_and_without_layers() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    let center = p.world_to_screen(Vec3::new(1.5, 0.5, 0.8));
    let figure_depth = p.depth(Vec3::new(1.5, 0.5, 0.8));
    let mut dense = CutAway::new(center, Vec2::new(40.0, 30.0), figure_depth);
    dense.density = 1.0;
    let mut deep = CutAway::new(center, Vec2::new(70.0, 45.0), f32::NEG_INFINITY);
    deep.density = 0.75;
    let cuts = [
        CutAway::new(center, Vec2::new(30.0, 22.0), figure_depth),
        dense,
        deep,
    ];
    for cut in cuts {
        for (layers, ground) in [
            (IsoGpuLayers::UNDER, false),
            (IsoGpuLayers::ALL, true),
            (
                IsoGpuLayers {
                    under: false,
                    ground: true,
                },
                true,
            ),
            (IsoGpuLayers::ANCHORS, false),
        ] {
            let (mut cpu, mut gpu) = both(&g, layers, ground);
            let n = cpu.cut_away(&p, &cut);
            g.layers.cut_away(&mut gpu, &p, &cut).expect("cut");
            let what = format!("cut {:?} {}, {layers:?}", cut.radii, cut.density);
            assert!(n > 30, "{what}: only {n} cut");
            assert_layers(&what, &cpu, &read(&g, &gpu), MAX_PASS);
            g.draw.destroy_frame(gpu);
        }
        // A plain frame: the cut pixels empty.
        let mut draws = vec![floor()];
        draws.extend(scene());
        let mut cpu = IsoFrame::new(W, H);
        cpu.draw(&p, &draws);
        let mut gpu = g.draw.frame(W, H).expect("frame");
        g.draw.draw(&mut gpu, &p, &draws).expect("draw");
        let n = cpu.cut_away(&p, &cut);
        g.layers.cut_away(&mut gpu, &p, &cut).expect("cut");
        let read = g.draw.read_texels(&gpu).expect("readback");
        assert!(n > 30);
        assert!(read.iter().filter(|t| t.is_empty()).count() >= n as usize / 2);
        let cpu_plain: Vec<Texel> = cpu
            .texels()
            .iter()
            .map(|t| Texel { anchor: None, ..*t })
            .collect();
        let (d, depth) = differ(&cpu_plain, &read);
        assert!(
            d <= MAX_PASS && depth <= MAX_DEPTH,
            "plain cut: {d} {depth}"
        );
        g.draw.destroy_frame(gpu);
    }
}

#[test]
fn the_explore_mask_fogs_anchored_objects_whole_like_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    let mask = mask();
    let mut draws = vec![floor()];
    draws.extend(scene());
    // A plain frame fogs by world points; an anchors-only frame by anchors, as a plain CPU
    // frame whose texels carry them.
    let mut plain_cpu = IsoFrame::new(W, H);
    plain_cpu.draw(&p, &draws);
    let unanchored: Vec<Draw> = draws.iter().map(|d| Draw { anchor: None, ..*d }).collect();
    let mut loose_cpu = IsoFrame::new(W, H);
    loose_cpu.draw(&p, &unanchored);
    draw_explore_mask(&mut plain_cpu, &p, &mask, FOG);
    draw_explore_mask(&mut loose_cpu, &p, &mask, FOG);
    let mut plain = g.draw.frame(W, H).expect("frame");
    g.draw.draw(&mut plain, &p, &draws).expect("draw");
    g.layers
        .draw_explore_mask(&mut plain, &p, &mask, FOG)
        .expect("mask");
    let d = colour_share(loose_cpu.texels(), &gpu_colours(&g, &plain));
    eprintln!("plain mask: {:.4}% differ", d * 100.0);
    assert!(d <= MAX_PASS);
    let mut anchored = frame(&g, IsoGpuLayers::ANCHORS);
    g.draw.draw(&mut anchored, &p, &draws).expect("draw");
    g.layers
        .draw_explore_mask(&mut anchored, &p, &mask, FOG)
        .expect("mask");
    let got = gpu_colours(&g, &anchored);
    let d = colour_share(plain_cpu.texels(), &got);
    eprintln!("anchored mask: {:.4}% differ", d * 100.0);
    assert!(d <= MAX_PASS);
    // The house on half-seen ground fogs whole or not at all, never in slices.
    assert_ne!(colours(plain_cpu.texels()), colours(loose_cpu.texels()));
    g.draw.destroy_frame(plain);
    g.draw.destroy_frame(anchored);
}

#[test]
fn xray_matches_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let p = proj();
    // A figure behind a wall, toward the camera from it.
    let figure = [Draw::new(
        Prim::Capsule {
            a: Vec3::new(0.0, 0.0, 0.4),
            b: Vec3::new(0.0, 0.0, 1.5),
            radius: 0.4,
        },
        Paint::Flat(WHITE),
    )];
    let t = p.basis().toward_camera();
    let toward = Vec2::new(t.x, t.y) * (1.5 / Vec2::new(t.x, t.y).length());
    let wall = block(
        Vec3::new(toward.x, toward.y, 1.0),
        Vec3::new(1.5, 1.5, 1.0),
        RED,
    );
    let draws = [floor(), wall, figure[0]];
    for xray in [
        XRay::new(PINK),
        XRay {
            density: 1.0,
            ..XRay::new(PINK)
        },
    ] {
        let mut cpu = IsoFrame::new(W, H);
        cpu.draw(&p, &draws);
        let n = cpu.xray(&p, &figure, &xray);
        assert!(n > 20, "{n}");
        for layers in [None, Some(IsoGpuLayers::ALL)] {
            let mut gpu = match layers {
                Some(l) => frame(&g, l),
                None => g.draw.frame(W, H).expect("frame"),
            };
            g.draw.draw(&mut gpu, &p, &draws).expect("draw");
            // Twice: the second reuses the scratch frame and changes nothing more.
            for _ in 0..2 {
                g.layers
                    .xray(&g.draw, &mut gpu, &p, &figure, &xray)
                    .expect("xray");
            }
            let got = gpu_colours(&g, &gpu);
            let d = colour_share(cpu.texels(), &got);
            eprintln!(
                "xray {}, {layers:?}: {:.4}% differ",
                xray.density,
                d * 100.0
            );
            assert!(d <= MAX_PASS);
            assert!(got.iter().filter(|c| **c == PINK).count() > 20);
            g.draw.destroy_frame(gpu);
        }
    }
}

#[test]
fn a_frame_without_layers_is_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // A plain frame's instances keep the side word 0, so their bytes are as before.
    let p = proj();
    let mut draws = vec![floor()];
    draws.extend(scene());
    let built = gpu_instances(&p.basis(), &draws, W, H);
    assert!(built.instances.iter().all(|i| i.side[3] == 0));
    let mut bytes = Vec::new();
    built.instances[0].write_bytes(&mut bytes);
    assert_eq!(bytes.len(), INSTANCE_BYTES);
    let Some(g) = gpu() else { return };
    // The top of a layered frame is the plain frame's, and the plain frame the CPU's.
    let mut plain = g.draw.frame(W, H).expect("frame");
    g.draw.draw(&mut plain, &p, &draws).expect("draw");
    assert!(plain.layers().is_none() && plain.object().is_none());
    let mut layered = frame(&g, IsoGpuLayers::ALL);
    g.draw.draw(&mut layered, &p, &draws).expect("draw");
    let top: Vec<Texel> = read(&g, &layered)
        .top
        .into_iter()
        .map(|t| Texel { anchor: None, ..t })
        .collect();
    assert_eq!(top, g.draw.read_texels(&plain).expect("readback"));
    let mut cpu = IsoFrame::new(W, H);
    cpu.draw(&p, &draws);
    let cpu: Vec<Texel> = cpu
        .texels()
        .iter()
        .map(|t| Texel { anchor: None, ..*t })
        .collect();
    let (d, depth) = differ(&cpu, &top);
    assert!(d <= MAX_DRAW && depth <= MAX_DEPTH);
    // A plain frame's read_layers is its top alone.
    let r = read(&g, &plain);
    assert!(r.under.is_none() && r.ground.is_none());
    g.draw.destroy_frame(plain);
    g.draw.destroy_frame(layered);
}
