//! The fifth round's shading on the GPU against the CPU reference (ISO-30 to ISO-33, ISO-35 and
//! ISO-40): each test runs the same passes in the same order on both paths. GPU tests run on
//! whatever adapter is present (lavapipe in CI) and return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;

use crate::tests::STRICT;
use crate::{
    Draw, EdgeStyle, IsoFrame, IsoGpu, IsoGpuPasses, IsoProjection, IsoShading, Paint, Palette,
    Prim, ShadowPass, ShadowReceivers, Sun, Texel,
};

// ISO-07d's tolerance, as a share of the canvas: on lavapipe no pixel differs in any test below
// unless its comment says otherwise.
const MAX_PASS: f64 = 0.005;

struct Gpu {
    draw: IsoGpu,
    passes: IsoGpuPasses,
}

fn gpu() -> Option<Gpu> {
    let Some(device) = Device::headless_for_test() else {
        eprintln!("no GPU adapter: skipping the fifth round's GPU comparisons");
        return None;
    };
    Some(Gpu {
        draw: IsoGpu::new(&device).expect("draw pipeline"),
        passes: IsoGpuPasses::new(&device).expect("pass pipelines"),
    })
}

/// A scene and the passes to run over it, in the CPU's order: draw, shadows, shade, edges.
struct Scene<'a> {
    proj: IsoProjection,
    w: u32,
    h: u32,
    draws: Vec<Draw<'a>>,
    /// The casters and pass of `shadows_with`, when it runs.
    shadows: Option<(Vec<Draw<'a>>, ShadowPass)>,
    palette: Palette,
    sun: Sun,
    shading: IsoShading,
    /// The edge style, when the edge pass runs.
    edges: Option<EdgeStyle>,
}

impl Scene<'_> {
    fn new(proj: IsoProjection, w: u32, h: u32, draws: Vec<Draw<'_>>, sun: Sun) -> Scene<'_> {
        Scene {
            proj,
            w,
            h,
            draws,
            shadows: None,
            palette: Palette::default(),
            sun,
            shading: IsoShading::default(),
            edges: None,
        }
    }
}

fn cpu_run(s: &Scene<'_>) -> Vec<Texel> {
    let mut frame = IsoFrame::new(s.w, s.h);
    frame.draw(&s.proj, &s.draws);
    if let Some((casters, pass)) = &s.shadows {
        frame.shadows_with(&s.proj, &s.sun, casters, pass);
    }
    frame.shade(&s.proj, &s.palette, &s.sun, &s.shading);
    if let Some(style) = &s.edges {
        frame.edges(&s.shading, style);
    }
    frame.texels().to_vec()
}

fn gpu_run(g: &Gpu, s: &Scene<'_>) -> Vec<Texel> {
    let mut frame = g.draw.frame(s.w, s.h).expect("targets");
    g.draw.draw(&mut frame, &s.proj, &s.draws).expect("draw");
    let mut light = g.passes.light(&frame).expect("light");
    if let Some((casters, pass)) = &s.shadows {
        g.passes
            .shadows_with(&g.draw, &frame, &mut light, &s.proj, &s.sun, casters, pass)
            .expect("shadows");
    }
    g.passes
        .shade(&mut frame, &light, &s.proj, &s.palette, &s.sun, &s.shading)
        .expect("shade");
    if let Some(style) = &s.edges {
        g.passes
            .edges(&mut frame, &s.shading, style)
            .expect("edges");
    }
    let mut texels = g.draw.read_texels(&frame).expect("readback");
    let marks = g.passes.read_light(&light).expect("light readback");
    for (t, (shadowed, occlusion)) in texels.iter_mut().zip(marks) {
        t.shadowed = shadowed;
        t.occlusion = occlusion;
    }
    g.passes.destroy_light(light);
    g.draw.destroy_frame(frame);
    texels
}

/// The shares of drawn pixels whose shadow mark and whose colour differ, and the pixels whose
/// colour differs.
fn compare(name: &str, cpu: &[Texel], gpu: &[Texel]) -> (f64, f64) {
    assert_eq!(cpu.len(), gpu.len());
    let n = cpu.len() as f64;
    let marks = cpu
        .iter()
        .zip(gpu)
        .filter(|(c, g)| !c.is_empty() && c.shadowed != g.shadowed)
        .count();
    let colours = cpu
        .iter()
        .zip(gpu)
        .filter(|(c, g)| !c.is_empty() && c.color != g.color)
        .count();
    eprintln!("{name}: {marks} marks and {colours} colours differ of {n} pixels");
    (marks as f64 / n, colours as f64 / n)
}

/// Runs `s` on both paths and checks they agree within ISO-07d's tolerance; the CPU's texels.
fn matches(g: &Gpu, name: &str, s: &Scene<'_>) -> (Vec<Texel>, Vec<Texel>) {
    let cpu = cpu_run(s);
    let gpu = gpu_run(g, s);
    let (marks, colours) = compare(name, &cpu, &gpu);
    assert!(marks <= MAX_PASS, "{name}: {marks} of marks differ");
    assert!(colours <= MAX_PASS, "{name}: {colours} of colours differ");
    (cpu, gpu)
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

fn dimetric() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 56.0),
        ..IsoProjection::dimetric_2to1(10.0)
    }
}

// ---------------------------------------------------------------- ISO-40

#[test]
fn the_slope_bias_matches_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let paint = Paint::Flat([150, 150, 150, 255]);
    let wall = bx(Vec3::new(0.0, -1.0, 1.0), Vec3::new(3.0, 0.25, 1.0), paint);
    let draws = vec![
        bx(Vec3::new(0.0, 0.0, -0.25), Vec3::new(6.0, 6.0, 0.25), paint),
        wall,
        bx(Vec3::new(2.0, 2.0, 0.6), Vec3::new(0.4, 0.4, 0.6), paint),
    ];
    let face = |t: &[Texel]| {
        t.iter()
            .filter(|t| t.normal == [0, 127, 0] && t.shadowed)
            .count()
    };
    for (k, striped) in [(0.0, true), (1.0, false)] {
        let sun = Sun {
            direction: Vec3::new(1.0, 0.12, 0.35),
            ..Sun::default()
        }
        .with_slope_bias(k);
        let mut s = Scene::new(dimetric(), 160, 112, draws.clone(), sun);
        s.shadows = Some((draws.clone(), ShadowPass::new(ShadowReceivers::All)));
        let (cpu, gpu) = matches(&g, &format!("slope bias {k}"), &s);
        assert_eq!(face(&cpu) > 20, striped, "cpu, k {k}");
        assert_eq!(face(&gpu) > 20, striped, "gpu, k {k}");
    }
}
