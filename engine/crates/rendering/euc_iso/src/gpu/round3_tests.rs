//! ISO-13: the third round's per-pixel features on the GPU against the CPU reference: side
//! paint, the ground pass with animated ground, shadow receivers and keeping passes, ramp grain,
//! and darkness with pools of light. GPU tests run on whatever adapter is present (lavapipe in
//! CI) and return early, saying so, when there is none.

use euc_math::{Noise, Vec2, Vec3};
use euc_rhi::Device;

use crate::frame_tests::{crowd, BLUE, GOLD, GREEN, GREY, RED, WHITE};
use crate::tests::STRICT;
use crate::{
    gpu_instances, Draw, Grain, GroundPaint, GroundPaints, GroundSample, IsoFrame, IsoGpu,
    IsoGpuFrame, IsoGpuPasses, IsoLights, IsoProjection, IsoShading, Paint, Palette, PointLight,
    Prim, Ramp, ShadowPass, ShadowReceivers, Sun, Texel, INSTANCE_BYTES,
};

const W: u32 = 160;
const H: u32 = 96;
// ISO-07a's and ISO-07d's tolerances, as shares of the canvas: on lavapipe no pixel differs in
// any test below unless its comment says otherwise.
const MAX_DRAW: f64 = 0.002;
const MAX_DEPTH: f32 = 1e-3;
const MAX_PASS: f64 = 0.005;
const WATER: [u8; 4] = [30, 90, 200, 255];
const SAND: [u8; 4] = [210, 190, 120, 255];

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

struct Gpu {
    draw: IsoGpu,
    passes: IsoGpuPasses,
}

fn gpu() -> Option<Gpu> {
    let Some(device) = Device::headless_for_test() else {
        eprintln!("no GPU adapter: skipping the ISO-13 GPU comparisons");
        return None;
    };
    Some(Gpu {
        draw: IsoGpu::new(&device).expect("draw pipeline"),
        passes: IsoGpuPasses::new(&device).expect("pass pipelines"),
    })
}

fn read(g: &Gpu, frame: &IsoGpuFrame) -> Vec<Texel> {
    g.draw.read_texels(frame).expect("readback")
}

/// Pixels whose texel differs (coverage, colour, paint or flags), and the largest depth gap
/// where they agree.
fn differ(cpu: &[Texel], gpu: &[Texel]) -> (f64, f32) {
    assert_eq!(cpu.len(), gpu.len());
    let mut n = 0;
    let mut depth = 0.0f32;
    for (c, g) in cpu.iter().zip(gpu) {
        let same = c.is_empty() == g.is_empty()
            && (c.is_empty() || (c.color == g.color && c.paint == g.paint && c.flags == g.flags));
        if !same {
            n += 1;
        } else if !c.is_empty() {
            depth = depth.max((c.depth - g.depth).abs());
        }
    }
    (n as f64 / cpu.len() as f64, depth)
}

/// The share of pixels whose colour differs by more than `slack` in any channel.
fn colour_gap(cpu: &[Texel], gpu: &[Texel], slack: i32) -> f64 {
    let n = cpu
        .iter()
        .zip(gpu)
        .filter(|(c, g)| {
            c.color
                .iter()
                .zip(g.color)
                .any(|(a, b)| (i32::from(*a) - i32::from(b)).abs() > slack)
        })
        .count();
    n as f64 / cpu.len() as f64
}

// ---------------------------------------------------------------- side paint (ISO-15)

fn houses(side: Option<Paint>) -> Vec<Draw<'static>> {
    let mut out = Vec::new();
    for (i, yaw) in [0.3f32, 1.1, 2.4].into_iter().enumerate() {
        let x = i as f32 * 4.0 - 4.0;
        let body = Draw::new(
            Prim::Box {
                center: Vec3::new(x, 0.0, 0.75),
                half: Vec3::new(1.5, 1.0, 0.75),
                yaw,
            },
            Paint::Flat(RED),
        );
        let roof = Draw::new(
            Prim::Roof {
                base: Vec3::new(x, 0.0, 1.5),
                half: Vec2::new(1.5, 1.0),
                height: 1.0,
                yaw,
            },
            Paint::Ramp(0),
        );
        let silo = Draw::new(
            Prim::Cylinder {
                base: Vec3::new(x + 1.0, 2.5, 0.0),
                radius: 0.6,
                height: 2.0,
            },
            Paint::Flat(GOLD),
        );
        let ball = Draw::new(
            Prim::Sphere {
                center: Vec3::new(x - 1.0, -2.5, 0.5),
                radius: 0.5,
            },
            Paint::Flat(BLUE),
        );
        match side {
            Some(s) => out.extend([
                body.with_side_paint(s),
                roof.with_side_paint(s),
                silo.with_side_paint(s),
                ball.with_side_paint(s),
            ]),
            None => out.extend([body, roof, silo, ball]),
        }
    }
    out
}

#[test]
fn side_paint_matches_the_cpu_on_roofs_boxes_and_cylinders() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for side in [Paint::Flat(GREEN), Paint::Ramp(1)] {
        let draws = houses(Some(side));
        let mut cpu = IsoFrame::new(W, H);
        cpu.draw(&proj(), &draws);
        let mut frame = g.draw.frame(W, H).expect("targets");
        g.draw.draw(&mut frame, &proj(), &draws).expect("draw");
        let texels = read(&g, &frame);
        let (share, depth) = differ(cpu.texels(), &texels);
        eprintln!("side paint {side:?}: {share} of pixels differ, depth within {depth}");
        assert!(share <= MAX_DRAW, "{side:?}: {share} of pixels differ");
        assert!(depth <= MAX_DEPTH, "{side:?}: depth off by {depth}");
        let sided = texels.iter().filter(|t| t.paint == side.code()).count();
        assert!(sided > 100, "{side:?}: only {sided} side-painted pixels");
        g.draw.destroy_frame(frame);
    }
}

#[test]
fn a_frame_without_the_new_features_is_unchanged() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // Without a side paint the instance's new words are zero, so the first 144 bytes are
    // ISO-07a's instance.
    let draws = houses(None);
    let built = gpu_instances(&proj().basis(), &draws, W, H);
    let mut bytes = Vec::new();
    for i in &built.instances {
        assert_eq!(i.side, [0; 4]);
        i.write_bytes(&mut bytes);
    }
    for chunk in bytes.chunks(INSTANCE_BYTES) {
        assert!(chunk[144..].iter().all(|b| *b == 0));
    }
    let Some(g) = gpu() else { return };
    let mut cpu = IsoFrame::new(W, H);
    cpu.draw(&proj(), &draws);
    let mut frame = g.draw.frame(W, H).expect("targets");
    g.draw.draw(&mut frame, &proj(), &draws).expect("draw");
    let texels = read(&g, &frame);
    let (share, _) = differ(cpu.texels(), &texels);
    assert!(share <= MAX_DRAW, "{share} of pixels differ");
    assert!(texels.iter().all(|t| t.flags == 0), "no draw sets a flag");
    g.draw.destroy_frame(frame);
}

// ---------------------------------------------------------------- ground (ISO-10)

/// A world-fixed checker of sand and grass with a pond of animated water, and ramp ground in
/// one corner.
fn ground(s: GroundSample) -> Option<GroundPaint> {
    let w = s.world;
    if w.x * w.x + w.y * w.y < 9.0 {
        return Some(GroundPaint::animated(Paint::Flat(WATER)));
    }
    if w.x > 5.0 && w.y > 2.0 {
        return Some(GroundPaint::still(Paint::Ramp(0)));
    }
    if w.y < -6.0 {
        return None;
    }
    let checker = (s.pixel[0].div_euclid(4) + s.pixel[1].div_euclid(4)).rem_euclid(2) == 0;
    Some(GroundPaint::still(Paint::Flat(if checker {
        SAND
    } else {
        GREY
    })))
}

/// Ripples by pixel and step, so both paths ask with the same sample.
fn ripple(step: i32) -> impl FnMut(GroundSample) -> Option<Paint> {
    move |s| {
        let k = (s.pixel[0] + 2 * s.pixel[1] + step).rem_euclid(5);
        (k != 4).then(|| Paint::Flat([30, 90 + 20 * k as u8, 200, 255]))
    }
}

fn on_the_ground() -> Vec<Draw<'static>> {
    vec![
        // A box standing in the pond, hiding water.
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.5, 0.5, 0.5),
                half: Vec3::new(0.8, 0.8, 0.5),
                yaw: 0.2,
            },
            Paint::Flat(RED),
        ),
        // A ball sunk half into the ground.
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(-4.0, 3.0, 0.0),
                radius: 1.0,
            },
            Paint::Flat(GOLD),
        ),
        Draw::new(
            Prim::Cylinder {
                base: Vec3::new(4.0, -3.0, 0.0),
                radius: 0.7,
                height: 1.5,
            },
            Paint::Ramp(0),
        ),
    ]
}

#[test]
fn ground_under_primitives_matches_draw_ground_then_draw() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for height in [0.0f32, 0.4] {
        let draws = on_the_ground();
        let mut cpu = IsoFrame::new(W, H);
        cpu.draw_ground(&proj(), height, ground);
        cpu.draw(&proj(), &draws);
        let paints = GroundPaints::new(&proj(), W, H, height, ground);
        assert!(paints.animated() > 50, "the pond is on screen");
        let mut frame = g.draw.frame(W, H).expect("targets");
        g.draw
            .draw_over_ground(&mut frame, &proj(), &paints, &draws)
            .expect("draw");
        let texels = read(&g, &frame);
        let (share, depth) = differ(cpu.texels(), &texels);
        eprintln!("ground at {height}: {share} of pixels differ, depth within {depth}");
        assert!(
            share <= MAX_DRAW,
            "height {height}: {share} of pixels differ"
        );
        assert!(depth <= MAX_DEPTH, "height {height}: depth off by {depth}");
        let flagged = texels.iter().filter(|t| t.is_ground()).count();
        assert!(flagged > (W * H / 2) as usize, "ground flagged: {flagged}");
        assert!(
            texels.iter().any(|t| t.is_empty()),
            "no ground where the game gave none"
        );
        g.draw.destroy_frame(frame);
    }
}

#[test]
fn animated_ground_repaints_like_the_cpu_and_stays_hidden_under_primitives() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let draws = on_the_ground();
    let mut cpu = IsoFrame::new(W, H);
    cpu.draw_ground(&proj(), 0.0, ground);
    cpu.draw(&proj(), &draws);
    let mut paints = GroundPaints::new(&proj(), W, H, 0.0, ground);
    let mut frame = g.draw.frame(W, H).expect("targets");
    g.draw
        .draw_over_ground(&mut frame, &proj(), &paints, &draws)
        .expect("draw");
    let before = read(&g, &frame);
    for step in 0..3 {
        cpu.repaint_animated(&proj(), ripple(step));
        let asked = paints.repaint(ripple(step));
        assert!(asked > 0 && asked <= paints.animated());
        g.draw
            .repaint_animated(&mut frame, &paints)
            .expect("repaint");
        let texels = read(&g, &frame);
        let (share, _) = differ(cpu.texels(), &texels);
        eprintln!("repaint step {step}: {asked} asked, {share} of pixels differ");
        assert!(share <= MAX_DRAW, "step {step}: {share} of pixels differ");
        // Only animated ground changed; the box over the pond kept its colour.
        for (b, t) in before.iter().zip(&texels) {
            if b.flags & Texel::ANIMATED == 0 {
                assert_eq!(b.color, t.color);
            }
        }
    }
    assert!(before.iter().any(|t| t.color == RED), "the box shows");
    g.draw.destroy_frame(frame);
}

// ---------------------------------------------------------------- receivers (ISO-15)

/// Ground from the ground pass, a ramp box standing on it and a ball floating above it.
fn shadow_scene() -> (Vec<Draw<'static>>, Vec<Draw<'static>>) {
    let props = vec![Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, 0.5),
            half: Vec3::new(1.0, 1.0, 0.5),
            yaw: 0.0,
        },
        Paint::Ramp(0),
    )];
    let ball = vec![Draw::new(
        Prim::Sphere {
            center: Vec3::new(-1.22, -0.98, 1.72),
            radius: 0.4,
        },
        Paint::Ramp(1),
    )];
    (props, ball)
}

fn low_sun() -> Sun {
    Sun {
        direction: Vec3::new(-0.6, -0.4, 0.6),
        ambient: 0.25,
        ..Sun::default()
    }
}

fn flat(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat(GREY)))
}

/// Runs `passes` (casters, pass) on both paths over the shadow scene and returns the share of
/// pixels whose mark differs, and the marks on the CPU.
fn shadow_marks(g: &Gpu, passes: &[(Vec<Draw<'static>>, ShadowPass)]) -> (f64, usize) {
    let (props, ball) = shadow_scene();
    let mut all = props.clone();
    all.extend(ball.iter().copied());
    let mut cpu = IsoFrame::new(W, H);
    cpu.draw_ground(&proj(), 0.0, flat);
    cpu.draw(&proj(), &all);
    let paints = GroundPaints::new(&proj(), W, H, 0.0, flat);
    let mut frame = g.draw.frame(W, H).expect("targets");
    g.draw
        .draw_over_ground(&mut frame, &proj(), &paints, &all)
        .expect("draw");
    let mut light = g.passes.light(&frame).expect("light");
    for (casters, pass) in passes {
        cpu.shadows_with(&proj(), &low_sun(), casters, pass);
        g.passes
            .shadows_with(
                &g.draw,
                &frame,
                &mut light,
                &proj(),
                &low_sun(),
                casters,
                pass,
            )
            .expect("shadows");
    }
    let marks = g.passes.read_light(&light).expect("light readback");
    let texels = read(g, &frame);
    let (share, _) = differ(cpu.texels(), &texels);
    assert!(share <= MAX_DRAW, "{share} of pixels drawn differently");
    let differing = cpu
        .texels()
        .iter()
        .zip(&marks)
        .filter(|(c, (s, _))| !c.is_empty() && c.shadowed != *s)
        .count();
    let marked = cpu.texels().iter().filter(|t| t.shadowed).count();
    g.passes.destroy_light(light);
    g.draw.destroy_frame(frame);
    (differing as f64 / (W * H) as f64, marked)
}

#[test]
fn shadow_receivers_match_the_cpu_for_all_ground_and_paints() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let (props, ball) = shadow_scene();
    let mut casters = props;
    casters.extend(ball);
    let mut marked = Vec::new();
    for receivers in [
        ShadowReceivers::All,
        ShadowReceivers::Ground,
        ShadowReceivers::Paints(vec![Paint::Ramp(0).code()]),
    ] {
        let pass = ShadowPass::new(receivers.clone());
        let (share, n) = shadow_marks(&g, &[(casters.clone(), pass)]);
        eprintln!("receivers {receivers:?}: {n} marked on the CPU, {share} of marks differ");
        assert!(share <= MAX_PASS, "{receivers:?}: {share} of marks differ");
        assert!(n > 0, "{receivers:?} marks something");
        marked.push(n);
    }
    // Ground and the box's paint are each part of everything.
    assert!(marked[1] < marked[0] && marked[2] < marked[0], "{marked:?}");
}

#[test]
fn a_keeping_shadow_pass_adds_to_the_marks_already_there() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let (props, ball) = shadow_scene();
    let first = (ball, ShadowPass::new(ShadowReceivers::All));
    let (alone, n_ball) = shadow_marks(&g, std::slice::from_ref(&first));
    assert!(alone <= MAX_PASS);
    let keeping = (
        props.clone(),
        ShadowPass::new(ShadowReceivers::Ground).keeping(),
    );
    let (both, n_both) = shadow_marks(&g, &[first.clone(), keeping]);
    eprintln!("keeping: {n_ball} then {n_both} marked, {alone} and {both} of marks differ");
    assert!(both <= MAX_PASS, "{both} of marks differ");
    assert!(
        n_both > n_ball,
        "the box's shadow was added: {n_ball} then {n_both}"
    );
    // Without keeping, the second pass clears the ball's marks off the box.
    let replacing = (props, ShadowPass::new(ShadowReceivers::Ground));
    let (share, _) = shadow_marks(&g, &[first, replacing]);
    assert!(share <= MAX_PASS, "{share} of marks differ");
}

// ---------------------------------------------------------------- grain (ISO-18)

/// Noise::value2 at a lattice point from the key the GPU is given, as the shader hashes it.
fn lattice(key: u64, x: i32, y: i32) -> f32 {
    const AXIS: [u64; 2] = [0x9e37_79b9_7f4a_7c15, 0xc2b2_ae3d_27d4_eb4f];
    let h = euc_math::mix64(
        key ^ (x as u32 as u64).wrapping_mul(AXIS[0]) ^ (y as u32 as u64).wrapping_mul(AXIS[1]),
    );
    ((h >> 40) as f32 / (1u32 << 23) as f32 - 1.0).clamp(-1.0, 1.0)
}

#[test]
fn gpu_grain_key_is_the_noise_key() {
    for seed in [0u64, 1, 7, 0xdead_beef, u64::MAX] {
        let grain = Grain::new(Vec2::new(0.5, 0.25), 1.0).with_seed(seed);
        let noise = Noise::new(seed);
        for (x, y) in [(0, 0), (1, 0), (-3, 5), (1000, -77), (-40000, 12345)] {
            let p = Vec2::new(x as f32, y as f32);
            assert_eq!(
                lattice(grain.noise_key(), x, y).to_bits(),
                noise.value2(p).to_bits(),
                "seed {seed} at {x}, {y}"
            );
        }
    }
}

fn palette(grain: Option<Grain>) -> Palette {
    let mut palette = Palette::default();
    for base in [[150, 110, 70, 255], [90, 130, 160, 255]] {
        let ramp = Ramp::generate(base, 6, 0.3);
        palette.add(match grain {
            Some(g) => ramp.with_grain(g),
            None => ramp,
        });
    }
    palette
}

fn walls(yaw: f32) -> Vec<Draw<'static>> {
    vec![
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, 1.5),
                half: Vec3::new(3.0, 0.3, 1.5),
                yaw,
            },
            Paint::Ramp(0),
        ),
        Draw::new(
            Prim::Roof {
                base: Vec3::new(0.0, -3.0, 0.0),
                half: Vec2::new(2.5, 1.5),
                height: 1.2,
                yaw: yaw + 0.5,
            },
            Paint::Ramp(1),
        ),
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.05),
                half: Vec3::new(8.0, 8.0, 0.05),
                yaw: 0.0,
            },
            Paint::Ramp(1),
        ),
    ]
}

fn shade_both(g: &Gpu, palette: &Palette, draws: &[Draw<'_>]) -> (Vec<Texel>, Vec<Texel>) {
    let shading = IsoShading::default();
    let mut cpu = IsoFrame::new(W, H);
    cpu.draw(&proj(), draws);
    cpu.shade(&proj(), palette, &Sun::default(), &shading);
    let mut frame = g.draw.frame(W, H).expect("targets");
    g.draw.draw(&mut frame, &proj(), draws).expect("draw");
    let light = g.passes.light(&frame).expect("light");
    g.passes
        .shade(
            &mut frame,
            &light,
            &proj(),
            palette,
            &Sun::default(),
            &shading,
        )
        .expect("shade");
    let texels = read(g, &frame);
    g.passes.destroy_light(light);
    g.draw.destroy_frame(frame);
    (cpu.texels().to_vec(), texels)
}

#[test]
fn grained_ramps_shade_like_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let grain = Grain::new(Vec2::new(0.5, 0.125), 1.5).with_seed(42);
    for yaw in [0.0f32, 0.7, 2.0] {
        let draws = walls(yaw);
        let (cpu, gpu) = shade_both(&g, &palette(Some(grain)), &draws);
        let share = colour_gap(&cpu, &gpu, 0);
        eprintln!("grain at yaw {yaw}: {share} of colours differ");
        assert!(share <= MAX_PASS, "yaw {yaw}: {share} of colours differ");
        // The grain moved steps: the plain ramps shade otherwise.
        let (_, plain) = shade_both(&g, &palette(None), &draws);
        let moved = colour_gap(&plain, &gpu, 0);
        assert!(moved > 0.01, "yaw {yaw}: the grain moved only {moved}");
    }
}

// ---------------------------------------------------------------- lights (ISO-14)

fn night(bands: u8) -> IsoLights {
    let mut lights = IsoLights::new([0.25, 0.3, 0.45]).with_bands(bands);
    lights.add(PointLight::new(Vec3::new(0.0, 0.0, 1.0), 3.0));
    lights.add(
        PointLight::new(Vec3::new(4.0, -2.0, 0.5), 2.0)
            .with_color([1.0, 0.5, 0.2])
            .with_inner(0.5),
    );
    lights.add(PointLight::new(Vec3::new(-3.0, 2.0, 2.0), 2.5).with_color([1.4, 1.2, 0.9]));
    lights
}

fn white(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat(WHITE)))
}

#[test]
fn lights_match_the_cpu_with_and_without_bands() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let mut draws = crowd(3);
    draws.truncate(40);
    for lights in [IsoLights::default(), night(0), night(3)] {
        let mut cpu = IsoFrame::new(W, H);
        cpu.draw_ground(&proj(), 0.0, white);
        cpu.draw(&proj(), &draws);
        let unlit = cpu.texels().to_vec();
        cpu.light(&proj(), &lights);
        let paints = GroundPaints::new(&proj(), W, H, 0.0, white);
        let mut frame = g.draw.frame(W, H).expect("targets");
        g.draw
            .draw_over_ground(&mut frame, &proj(), &paints, &draws)
            .expect("draw");
        g.passes
            .light_pass(&mut frame, &proj(), &lights)
            .expect("lights");
        let texels = read(&g, &frame);
        // Off by one where a channel's product sits on a rounding edge; else as the band.
        let share = colour_gap(cpu.texels(), &texels, 1);
        let exact = colour_gap(cpu.texels(), &texels, 0);
        eprintln!(
            "lights, bands {}: {share} of colours off by more than 1, {exact} off at all",
            lights.bands
        );
        assert!(
            share <= MAX_PASS,
            "bands {}: {share} of colours differ",
            lights.bands
        );
        if lights.is_daylight() {
            assert_eq!(
                colour_gap(&unlit, &texels, 0),
                0.0,
                "daylight changes nothing"
            );
        } else {
            let dimmed = colour_gap(&unlit, &texels, 2);
            assert!(dimmed > 0.5, "night dims the frame: {dimmed}");
        }
        g.draw.destroy_frame(frame);
    }
}
