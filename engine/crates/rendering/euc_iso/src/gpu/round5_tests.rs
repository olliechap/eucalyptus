//! The fifth round's shading on the GPU against the CPU reference (ISO-30 to ISO-33, ISO-35 and
//! ISO-40, and from the sixth round ISO-43 and ISO-45): each test runs the same passes in the same order on both paths. GPU tests run on
//! whatever adapter is present (lavapipe in CI) and return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;

use crate::tests::STRICT;
use crate::{
    Bounce, ContactMark, Draw, EdgeStyle, Gloss, GroundPaint, GroundPaints, GroundSample, IsoFrame,
    IsoGpu, IsoGpuPasses, IsoLights, IsoProjection, IsoShading, Paint, Palette, PointLight, Prim,
    Ramp, SceneGrade, ShadowPass, ShadowReceivers, ShadowTint, Sun, Texel,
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
    /// The ground pass's paint, when the scene has ground.
    ground: Option<fn(GroundSample) -> Option<GroundPaint>>,
    draws: Vec<Draw<'a>>,
    /// The casters and pass of `shadows_with`, when it runs.
    shadows: Option<(Vec<Draw<'a>>, ShadowPass)>,
    palette: Palette,
    sun: Sun,
    shading: IsoShading,
    /// The edge style, when the edge pass runs.
    edges: Option<EdgeStyle>,
    /// Contact marks laid after the shadows (ISO-31).
    contacts: Vec<ContactMark>,
    /// The light pass, run last, when set.
    lights: Option<IsoLights>,
    /// A frame grade without lights (ISO-45), run last, when set.
    grade: Option<SceneGrade>,
}

impl Scene<'_> {
    fn new(proj: IsoProjection, w: u32, h: u32, draws: Vec<Draw<'_>>, sun: Sun) -> Scene<'_> {
        Scene {
            proj,
            w,
            h,
            ground: None,
            draws,
            shadows: None,
            palette: Palette::default(),
            sun,
            shading: IsoShading::default(),
            edges: None,
            contacts: Vec::new(),
            lights: None,
            grade: None,
        }
    }
}

fn cpu_run(s: &Scene<'_>) -> Vec<Texel> {
    let mut frame = IsoFrame::new(s.w, s.h);
    if let Some(ground) = s.ground {
        frame.draw_ground(&s.proj, 0.0, ground);
    }
    frame.draw(&s.proj, &s.draws);
    if let Some((casters, pass)) = &s.shadows {
        frame.shadows_with(&s.proj, &s.sun, casters, pass);
    }
    if !s.contacts.is_empty() {
        frame.contact_marks(&s.proj, &s.contacts);
    }
    frame.shade(&s.proj, &s.palette, &s.sun, &s.shading);
    if let Some(style) = &s.edges {
        frame.edges(&s.shading, style);
    }
    if let Some(lights) = &s.lights {
        frame.light(&s.proj, lights);
    }
    if let Some(grade) = &s.grade {
        frame.grade(grade);
    }
    frame.texels().to_vec()
}

fn gpu_run(g: &Gpu, s: &Scene<'_>) -> Vec<Texel> {
    let mut frame = g.draw.frame(s.w, s.h).expect("targets");
    match s.ground {
        Some(ground) => {
            let paints = GroundPaints::new(&s.proj, s.w, s.h, 0.0, ground);
            g.draw
                .draw_over_ground(&mut frame, &s.proj, &paints, &s.draws)
                .expect("draw");
        }
        None => {
            g.draw.draw(&mut frame, &s.proj, &s.draws).expect("draw");
        }
    }
    let mut light = g.passes.light(&frame).expect("light");
    if let Some((casters, pass)) = &s.shadows {
        g.passes
            .shadows_with(&g.draw, &frame, &mut light, &s.proj, &s.sun, casters, pass)
            .expect("shadows");
    }
    light.set_contact_marks(&s.contacts);
    g.passes
        .shade(&mut frame, &light, &s.proj, &s.palette, &s.sun, &s.shading)
        .expect("shade");
    if let Some(style) = &s.edges {
        g.passes
            .edges(&mut frame, &s.shading, style)
            .expect("edges");
    }
    if let Some(lights) = &s.lights {
        g.passes
            .light_pass(&mut frame, &s.proj, lights)
            .expect("lights");
    }
    if let Some(grade) = &s.grade {
        g.passes.grade(&mut frame, grade).expect("grade");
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

// ---------------------------------------------------------------- ISO-30

fn grey_palette() -> Palette {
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
    p.add(Ramp::generate([150, 130, 110, 255], 6, 0.4));
    p
}

fn sand(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat([200, 180, 140, 255])))
}

/// Ground, a ramp tower, a flat crate and a ball, shadowed under a low sun from the west.
fn tint_scene(sun: Sun) -> Scene<'static> {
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
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(-1.5, 2.0, 0.6),
                radius: 0.6,
            },
            Paint::Ramp(1),
        ),
    ];
    let mut s = Scene::new(dimetric(), 160, 112, draws.clone(), sun);
    s.ground = Some(sand);
    s.shadows = Some((draws, ShadowPass::new(ShadowReceivers::All)));
    s.palette = grey_palette();
    s
}

fn low_west_sun() -> Sun {
    Sun {
        direction: Vec3::new(-1.0, -0.3, 0.45),
        ..Sun::default()
    }
}

#[test]
fn shadow_tints_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let plain = matches(&g, "no tint", &tint_scene(low_west_sun())).1;
    for tint in [
        ShadowTint::new([0.54, 0.52, 0.72]),
        ShadowTint::new([0.5, 0.5, 0.75]).with_ramps([0.8, 0.7, 1.1]),
    ] {
        let (cpu, gpu) = matches(
            &g,
            &format!("{tint:?}"),
            &tint_scene(low_west_sun().with_tint(tint)),
        );
        let changed = gpu
            .iter()
            .zip(&plain)
            .filter(|(a, b)| a.color != b.color)
            .count();
        let flat_shadowed = cpu
            .iter()
            .filter(|t| t.shadowed && t.ramp().is_none() && !t.is_empty())
            .count();
        assert!(flat_shadowed > 100, "{flat_shadowed}");
        assert!(changed >= flat_shadowed, "{changed} of {flat_shadowed}");
    }
}

// ---------------------------------------------------------------- ISO-31

#[test]
fn shadow_offsets_and_contact_marks_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let contact = [0.36, 0.34, 0.56];
    let sun = low_west_sun().with_shadow_offset(Vec2::new(0.5, 1.4));
    for tint in [
        None,
        Some(ShadowTint::new([0.54, 0.52, 0.72]).with_ramps([0.8, 0.8, 0.9])),
    ] {
        let mut s = tint_scene(match tint {
            Some(t) => sun.with_tint(t),
            None => sun,
        });
        // A ramp rug under the ball, so marks cover ramp texels as well as flat ground.
        let rug = bx(
            Vec3::new(-1.5, 2.0, 0.025),
            Vec3::new(1.0, 1.0, 0.025),
            Paint::Ramp(0),
        );
        s.draws.push(rug);
        s.contacts = vec![
            ContactMark::new(Vec3::new(1.0, 1.0, 0.0), Vec2::new(1.2, 1.0), contact),
            ContactMark::new(Vec3::new(-1.5, 2.0, 0.05), Vec2::new(0.7, 0.7), contact),
        ];
        let (cpu, gpu) = matches(&g, &format!("offset and contacts, {tint:?}"), &s);
        let marked = cpu.iter().filter(|t| t.flags & Texel::CONTACT != 0).count();
        assert!(marked > 100, "{marked}");
        let ramps = cpu
            .iter()
            .filter(|t| t.flags & Texel::CONTACT != 0 && t.ramp().is_some())
            .count();
        assert!(ramps > 20, "{ramps}");
        assert_eq!(cpu.len(), gpu.len());
    }
}

// ---------------------------------------------------------------- ISO-32

#[test]
fn gloss_and_bounce_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let glint = [255, 250, 230, 255];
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
            Paint::Ramp(1),
        ),
        Draw::new(
            Prim::Capsule {
                a: Vec3::new(2.0, -1.0, 0.6),
                b: Vec3::new(2.0, 1.0, 0.6),
                radius: 0.5,
            },
            Paint::Ramp(1),
        ),
    ];
    for dither in [false, true] {
        let mut s = Scene::new(dimetric(), 160, 112, draws.clone(), Sun::default());
        s.shadows = Some((draws.clone(), ShadowPass::new(ShadowReceivers::All)));
        s.palette = grey_palette();
        s.palette.ramps[1] = s.palette.ramps[1]
            .clone()
            .with_gloss(Gloss::new(0.95, glint))
            .with_bounce(Bounce::new(0.45, 0.4));
        s.shading.dither = dither;
        let (cpu, _) = matches(&g, &format!("gloss and bounce, dither {dither}"), &s);
        assert!(cpu.iter().filter(|t| t.color == glint).count() > 5);
    }
}

// ---------------------------------------------------------------- ISO-33

#[test]
fn tinted_edges_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let tint = EdgeStyle {
        outline_tint: [0.68, 0.66, 0.76],
        behind_tint: [0.74, 0.72, 0.82],
        rim_toward: [255, 220, 150, 255],
        rim_mix: [0.3, 0.3, 0.22],
        threshold: 0.28,
        ..EdgeStyle::default()
    };
    let coarse = IsoProjection {
        origin: Vec2::new(80.0, 56.0),
        ..IsoProjection::dimetric_2to1(5.0)
    };
    for (name, proj, style) in [
        ("tint", dimetric(), tint.tinted()),
        (
            "tint, skip ground",
            dimetric(),
            EdgeStyle {
                skip_ground: true,
                ..tint.tinted()
            },
        ),
        (
            "tint, coarse, level ground",
            coarse,
            tint.tinted().with_ground_slope(&coarse),
        ),
        (
            "replace, coarse, level ground, skip ground",
            coarse,
            EdgeStyle {
                skip_ground: true,
                ..tint.with_ground_slope(&coarse)
            },
        ),
    ] {
        let mut s = tint_scene(low_west_sun());
        s.proj = proj;
        s.draws.push(bx(
            Vec3::new(-1.0, -1.5, 1.0),
            Vec3::new(2.0, 0.3, 1.0),
            Paint::Flat([120, 110, 100, 255]),
        ));
        s.shadows = None;
        s.edges = Some(style);
        let (cpu, _) = matches(&g, name, &s);
        let plain = cpu_run(&Scene { edges: None, ..s });
        let changed = cpu
            .iter()
            .zip(&plain)
            .filter(|(a, b)| a.color != b.color)
            .count();
        assert!(changed > 30, "{name}: {changed}");
    }
}

// ---------------------------------------------------------------- ISO-35

#[test]
fn a_scene_grade_matches_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let grade = SceneGrade::new([0.26, 0.30, 0.50], [10.0, 12.0, 30.0]);
    let mut pools = IsoLights::new([0.8, 0.8, 0.9]).with_bands(3);
    pools.add(PointLight::new(Vec3::new(-1.5, 2.0, 0.5), 3.0).with_inner(0.3));
    pools.add(PointLight::new(Vec3::new(2.5, 0.0, 0.5), 2.0).with_color([1.0, 0.7, 0.4]));
    for (name, lights) in [
        ("grade", IsoLights::default().with_grade(grade.clone())),
        (
            "grade keeping a ramp",
            IsoLights::default().with_grade(grade.clone().keeping([Paint::Ramp(1).code()])),
        ),
        ("grade under pools", pools.clone().with_grade(grade.clone())),
        ("pools without a grade", pools.clone()),
    ] {
        let mut s = tint_scene(low_west_sun());
        s.lights = Some(lights);
        matches(&g, name, &s);
    }
}

// ---------------------------------------------------------------- ISO-43

#[test]
fn ground_shadow_tints_match_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    for tint in [
        ShadowTint::new([0.54, 0.52, 0.72]).with_ground([0.9, 0.85, 1.2]),
        ShadowTint::new([0.5, 0.5, 0.75])
            .with_ramps([0.8, 0.7, 1.1])
            .with_ground([0.9, 0.85, 1.2]),
    ] {
        let mut s = tint_scene(low_west_sun().with_tint(tint));
        // A ramp floor east of the tower, in its shadow: up-facing ramp texels the ground pass
        // did not draw.
        let floor = bx(
            Vec3::new(2.5, 0.0, 0.025),
            Vec3::new(1.5, 1.5, 0.025),
            Paint::Ramp(0),
        );
        s.draws.push(floor);
        if let Some((casters, _)) = &mut s.shadows {
            casters.push(floor);
        }
        let (cpu, gpu) = matches(&g, &format!("{tint:?}"), &s);
        let ground = |ramp: bool| {
            cpu.iter()
                .filter(|t| t.shadowed && ShadowTint::is_ground(t) && t.ramp().is_some() == ramp)
                .count()
        };
        assert!(ground(false) > 100, "{}", ground(false));
        assert!(ground(true) > 20, "{}", ground(true));
        assert_eq!(cpu.len(), gpu.len());
    }
}

// ---------------------------------------------------------------- ISO-45

#[test]
fn a_frame_grade_matches_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let grade = SceneGrade::new([0.26, 0.30, 0.50], [10.0, 12.0, 30.0]);
    for (name, grade) in [
        ("frame grade", grade.clone()),
        (
            "frame grade keeping a ramp",
            grade.clone().keeping([Paint::Ramp(1).code()]),
        ),
        ("identity frame grade", SceneGrade::new([1.0; 3], [0.0; 3])),
    ] {
        let mut s = tint_scene(low_west_sun());
        s.grade = Some(grade);
        matches(&g, name, &s);
    }
}
