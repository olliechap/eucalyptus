//! The GPU shading passes against the CPU reference: `IsoFrame::draw` then the same passes in
//! the same order. GPU tests run on whatever adapter is present (lavapipe in CI) and return
//! early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;

use crate::frame_tests::{crowd, person, scene as frame_scene, GREEN};
use crate::tests::STRICT;
use crate::{
    sun_projection, Draw, EdgeStyle, IsoCamera, IsoFrame, IsoGpu, IsoGpuPasses, IsoGpuSunView,
    IsoProjection, IsoShading, Paint, Palette, Prim, Ramp, Sun, Texel,
};

const AO_RADIUS: u32 = 3;
const AO_RANGE: f32 = 1.0;

// The tolerances, as shares of the canvas. Where a value sits within float error of a rule's
// edge (a shadow-map depth against the bias, a light level against a Bayer threshold, a depth
// jump against the edge threshold) another GPU may go the other way; on lavapipe no pixel
// differs in any scene below. Occlusion counts a pixel when its byte is more than 1 apart.
const MAX_COLOUR: f64 = 0.005;
const MAX_SHADOWED: f64 = 0.005;
const MAX_OCCLUSION: f64 = 0.005;
// Where both sides fed shading the same inputs (paint, normal, shadow, occlusion), the colours,
// and so the ramp steps and the dither thresholds picked, agree to this share.
const MAX_SAME_INPUT_COLOUR: f64 = 0.001;

fn device() -> Option<Device> {
    Device::headless_for_test()
}

struct Gpu {
    draw: IsoGpu,
    passes: IsoGpuPasses,
}

fn gpu() -> Option<Gpu> {
    let device = device()?;
    Some(Gpu {
        draw: IsoGpu::new(&device).expect("draw pipeline"),
        passes: IsoGpuPasses::new(&device).expect("pass pipelines"),
    })
}

#[derive(Clone, Copy, Debug, Default)]
struct Opts {
    shadows: bool,
    ao: bool,
    edges: bool,
    dither: bool,
    /// The scene's dither amount (ISO-26); `None` is the default, 1.
    amount: Option<f32>,
}

impl Opts {
    fn shading(&self) -> IsoShading {
        IsoShading {
            dither: self.dither,
            edge_outlines: self.edges,
            dither_amount: self.amount.unwrap_or(1.0),
        }
    }
}

struct Case<'a> {
    proj: IsoProjection,
    w: u32,
    h: u32,
    draws: Vec<Draw<'a>>,
    palette: Palette,
    sun: Sun,
}

fn cpu_run(c: &Case<'_>, o: Opts) -> IsoFrame {
    let mut frame = IsoFrame::new(c.w, c.h);
    frame.draw(&c.proj, &c.draws);
    if o.shadows {
        frame.shadows(&c.proj, &c.sun, &c.draws);
    }
    if o.ao {
        frame.ambient_occlusion(&c.proj, AO_RADIUS, AO_RANGE);
    }
    frame.shade(&c.proj, &c.palette, &c.sun, &o.shading());
    frame.edges(&o.shading(), &EdgeStyle::default());
    frame
}

fn gpu_run(g: &Gpu, c: &Case<'_>, o: Opts) -> (Vec<Texel>, Option<IsoGpuSunView>) {
    let mut frame = g.draw.frame(c.w, c.h).expect("targets");
    g.draw.draw(&mut frame, &c.proj, &c.draws).expect("draw");
    let mut light = g.passes.light(&frame).expect("light");
    let mut view = None;
    if o.shadows {
        view = g
            .passes
            .shadows(&g.draw, &frame, &mut light, &c.proj, &c.sun, &c.draws)
            .expect("shadows");
    }
    if o.ao {
        g.passes
            .ambient_occlusion(&frame, &mut light, &c.proj, AO_RADIUS, AO_RANGE)
            .expect("ao");
    }
    g.passes
        .shade(
            &mut frame,
            &light,
            &c.proj,
            &c.palette,
            &c.sun,
            &o.shading(),
        )
        .expect("shade");
    g.passes
        .edges(&mut frame, &o.shading(), &EdgeStyle::default())
        .expect("edges");
    let mut texels = g.draw.read_texels(&frame).expect("readback");
    let lights = g.passes.read_light(&light).expect("light readback");
    for (t, (shadowed, occlusion)) in texels.iter_mut().zip(lights) {
        t.shadowed = shadowed;
        t.occlusion = occlusion;
    }
    g.passes.destroy_light(light);
    g.draw.destroy_frame(frame);
    (texels, view)
}

/// How far the GPU's shaded frame is from the CPU's.
#[derive(Debug, Default)]
struct Diff {
    pixels: usize,
    colour: usize,
    /// Colours that differ although both fed shading the same inputs.
    same_input_colour: usize,
    shadowed: usize,
    occlusion: usize,
    occlusion_max: i32,
    /// Ramp pixels, and of them the shadowed and occluded ones on the CPU.
    ramp: usize,
    cpu_shadowed: usize,
    cpu_occluded: usize,
}

fn compare(cpu: &[Texel], gpu: &[Texel]) -> Diff {
    assert_eq!(cpu.len(), gpu.len());
    let mut d = Diff {
        pixels: cpu.len(),
        ..Diff::default()
    };
    for (c, g) in cpu.iter().zip(gpu) {
        d.ramp += usize::from(c.ramp().is_some());
        d.cpu_shadowed += usize::from(c.shadowed);
        d.cpu_occluded += usize::from(c.occlusion > 0);
        if c.color != g.color {
            d.colour += 1;
            let same = c.paint == g.paint
                && c.normal == g.normal
                && c.shadowed == g.shadowed
                && c.occlusion == g.occlusion;
            d.same_input_colour += usize::from(same);
        }
        d.shadowed += usize::from(c.shadowed != g.shadowed);
        let o = (i32::from(c.occlusion) - i32::from(g.occlusion)).abs();
        d.occlusion += usize::from(o > 1);
        d.occlusion_max = d.occlusion_max.max(o);
    }
    d
}

fn share(n: usize, d: &Diff) -> f64 {
    n as f64 / d.pixels as f64
}

fn check(name: &str, d: &Diff) {
    eprintln!(
        "{name}: of {} pixels ({} ramp, {} shadowed, {} occluded on the CPU) colour {} \
         ({:.4}%, {} with the same inputs), shadowed {} ({:.4}%), occlusion {} over 1 \
         ({:.4}%, max {})",
        d.pixels,
        d.ramp,
        d.cpu_shadowed,
        d.cpu_occluded,
        d.colour,
        share(d.colour, d) * 100.0,
        d.same_input_colour,
        d.shadowed,
        share(d.shadowed, d) * 100.0,
        d.occlusion,
        share(d.occlusion, d) * 100.0,
        d.occlusion_max,
    );
    assert!(d.ramp > d.pixels / 10, "{name}: the scene is mostly ramps");
    assert!(share(d.colour, d) <= MAX_COLOUR, "{name}: {d:?}");
    assert!(
        share(d.same_input_colour, d) <= MAX_SAME_INPUT_COLOUR,
        "{name}: {d:?}"
    );
    assert!(share(d.shadowed, d) <= MAX_SHADOWED, "{name}: {d:?}");
    assert!(share(d.occlusion, d) <= MAX_OCCLUSION, "{name}: {d:?}");
}

/// The CPU passes tests' scene: a slab, a tower, a low block in its shadow and a ball, under a
/// low sun behind them.
fn tower_case() -> Case<'static> {
    let ramp = Paint::Ramp(0);
    let bx = |center: Vec3, half: Vec3| {
        Draw::new(
            Prim::Box {
                center,
                half,
                yaw: 0.0,
            },
            ramp,
        )
    };
    let mut palette = Palette::default();
    palette.add(Ramp::generate([150, 130, 110, 255], 5, 0.4));
    Case {
        proj: IsoProjection {
            origin: Vec2::new(64.0, 56.0),
            ..IsoProjection::dimetric_2to1(10.0)
        },
        w: 128,
        h: 96,
        draws: vec![
            bx(Vec3::new(0.0, 0.0, -0.25), Vec3::new(5.0, 5.0, 0.25)),
            bx(Vec3::new(-1.0, -1.0, 1.25), Vec3::new(0.5, 0.5, 1.25)),
            bx(Vec3::new(0.5, 0.5, 0.2), Vec3::new(0.3, 0.3, 0.2)),
            Draw::new(
                Prim::Sphere {
                    center: Vec3::new(2.0, -2.0, 0.6),
                    radius: 0.6,
                },
                ramp,
            ),
        ],
        palette,
        sun: Sun {
            direction: Vec3::new(-0.5, -0.5, 0.5),
            ambient: 0.25,
            ..Sun::default()
        },
    }
}

fn palette3() -> Palette {
    let mut p = Palette::default();
    p.add(Ramp::generate([150, 130, 110, 255], 5, 0.4));
    p.add(Ramp::generate([60, 140, 80, 255], 8, 0.6));
    p.add(Ramp::generate([90, 90, 200, 255], 3, 0.2));
    p
}

/// Every primitive kind of the frame tests' scene but the sprite, mostly ramps, with a flat
/// paint and a ramp the palette lacks.
fn kinds_case(img: &crate::IsoImage) -> Case<'_> {
    let mut draws = frame_scene(img);
    draws.retain(|d| !matches!(d.prim, Prim::Sprite { .. }));
    for (i, d) in draws.iter_mut().enumerate() {
        d.paint = match i {
            1 => Paint::Flat(GREEN),
            3 => Paint::Ramp(9),
            _ => Paint::Ramp((i % 3) as u16),
        };
    }
    Case {
        proj: IsoProjection {
            origin: Vec2::new(80.0, 45.0),
            ..IsoProjection::dimetric_2to1(12.0)
        },
        w: 160,
        h: 90,
        draws,
        palette: palette3(),
        sun: Sun {
            direction: Vec3::new(0.6, -0.4, 0.55),
            ambient: 0.3,
            ..Sun::default()
        },
    }
}

fn crowd_case() -> Case<'static> {
    let mut draws = crowd(1);
    for (i, d) in draws.iter_mut().enumerate() {
        if i % 5 != 4 {
            d.paint = Paint::Ramp((i % 3) as u16);
        }
    }
    Case {
        proj: IsoProjection {
            yaw: 0.7,
            pitch: 0.9,
            origin: Vec2::new(240.0, 135.0),
            ..IsoProjection::dimetric_2to1(10.0)
        },
        w: 480,
        h: 270,
        draws,
        palette: palette3(),
        sun: Sun {
            direction: Vec3::new(-0.3, 0.7, 0.6),
            ambient: 0.2,
            ..Sun::default()
        },
    }
}

const COMBOS: [(&str, Opts); 6] = [
    (
        "no pass",
        Opts {
            shadows: false,
            ao: false,
            edges: false,
            dither: false,
            amount: None,
        },
    ),
    (
        "dither",
        Opts {
            shadows: false,
            ao: false,
            edges: false,
            dither: true,
            amount: None,
        },
    ),
    (
        "shadows",
        Opts {
            shadows: true,
            ao: false,
            edges: false,
            dither: true,
            amount: None,
        },
    ),
    (
        "edges",
        Opts {
            shadows: false,
            ao: false,
            edges: true,
            dither: true,
            amount: None,
        },
    ),
    (
        "ao",
        Opts {
            shadows: false,
            ao: true,
            edges: false,
            dither: true,
            amount: None,
        },
    ),
    (
        "all",
        Opts {
            shadows: true,
            ao: true,
            edges: true,
            dither: true,
            amount: None,
        },
    ),
];

fn each_combo(g: &Gpu, name: &str, c: &Case<'_>) {
    for (combo, o) in COMBOS {
        let cpu = cpu_run(c, o);
        let (gpu, _) = gpu_run(g, c, o);
        let d = compare(cpu.texels(), &gpu);
        check(&format!("{name}, {combo}"), &d);
        if o.shadows {
            assert!(d.cpu_shadowed > d.pixels / 50, "{name}: shadows fall");
        }
        if o.ao {
            assert!(d.cpu_occluded > d.pixels / 100, "{name}: corners occlude");
        }
    }
}

#[test]
fn each_pass_on_and_off_matches_the_cpu_on_the_tower_scene() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    each_combo(&g, "tower 128x96", &tower_case());
}

#[test]
fn each_pass_on_and_off_matches_the_cpu_on_every_primitive_kind() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let img = person();
    let c = kinds_case(&img);
    each_combo(&g, "kinds 160x90", &c);
    // The missing ramp is magenta and the flat paint keeps its colour, on both.
    let (gpu, _) = gpu_run(&g, &c, COMBOS[1].1);
    assert!(gpu.iter().any(|t| t.color == [255, 0, 255, 255]));
    assert!(gpu
        .iter()
        .filter(|t| t.paint == Texel::FLAT_PAINT)
        .all(|t| t.color == GREEN));
}

#[test]
fn every_pass_matches_the_cpu_on_a_crowd() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let c = crowd_case();
    for (combo, o) in [COMBOS[0], COMBOS[5]] {
        let d = compare(cpu_run(&c, o).texels(), &gpu_run(&g, &c, o).0);
        check(&format!("crowd 480x270, {combo}"), &d);
    }
}

#[test]
fn the_sun_view_lands_on_the_cpu_grid() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let c = tower_case();
    let (_, view) = gpu_run(&g, &c, COMBOS[2].1);
    let view = view.expect("a sun above the horizon");
    let mut cpu = IsoFrame::new(c.w, c.h);
    cpu.draw(&c.proj, &c.draws);
    let basis = c.proj.basis();
    let points = (0..c.h)
        .flat_map(|y| (0..c.w).map(move |x| (x, y)))
        .filter_map(|(x, y)| cpu.world_at(&basis, x, y));
    let (sp, sw, sh) = sun_projection(&c.sun, c.proj.pixels_per_metre, points).unwrap();
    // The same scale, whole pixels apart, and a frame that holds the CPU's.
    assert_eq!(view.projection.pixels_per_metre, sp.pixels_per_metre);
    assert_eq!(view.projection.yaw, sp.yaw);
    assert_eq!(view.projection.pitch, sp.pitch);
    let shift = view.projection.origin - sp.origin;
    assert_eq!(shift, Vec2::new(shift.x.round(), shift.y.round()));
    assert!(shift.x >= 0.0 && shift.y >= 0.0, "{shift:?}");
    assert!(view.width >= sw + shift.x as u32 && view.height >= sh + shift.y as u32);
    // A sun at the horizon casts nothing.
    let flat = Case {
        sun: Sun {
            direction: Vec3::new(1.0, 0.0, 0.0),
            ambient: 0.2,
            ..Sun::default()
        },
        ..tower_case()
    };
    let (texels, view) = gpu_run(&g, &flat, COMBOS[2].1);
    assert!(view.is_none());
    assert!(texels.iter().all(|t| !t.shadowed));
}

/// A flat floor lit 2.4 steps up a five-step grey ramp: away from every threshold, so the GPU
/// must pick exactly the CPU's steps.
fn floor_case(proj: IsoProjection, w: u32, h: u32) -> Case<'static> {
    let mut palette = Palette::default();
    palette.add(
        Ramp::new(vec![
            [20, 20, 20, 255],
            [70, 70, 70, 255],
            [120, 120, 120, 255],
            [170, 170, 170, 255],
            [220, 220, 220, 255],
        ])
        .unwrap(),
    );
    Case {
        proj,
        w,
        h,
        draws: vec![Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.5),
                half: Vec3::new(30.0, 30.0, 0.5),
                yaw: 0.0,
            },
            Paint::Ramp(0),
        )],
        palette,
        sun: Sun {
            direction: Vec3::new(1.0, 0.0, 0.0),
            ambient: 0.6,
            ..Sun::default()
        },
    }
}

#[test]
fn dither_thresholds_are_exact_and_the_setting_off_shows_hard_bands() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let proj = IsoProjection {
        origin: Vec2::new(16.0, 16.0),
        ..IsoProjection::top_down(4.0)
    };
    let c = floor_case(proj, 32, 32);
    for dither in [true, false] {
        let o = Opts {
            dither,
            ..Opts::default()
        };
        let cpu = cpu_run(&c, o);
        let (gpu, _) = gpu_run(&g, &c, o);
        let cpu_colours: Vec<_> = cpu.texels().iter().map(|t| t.color).collect();
        let gpu_colours: Vec<_> = gpu.iter().map(|t| t.color).collect();
        assert_eq!(cpu_colours, gpu_colours, "dither {dither}");
        let upper = gpu_colours.iter().filter(|c| c[0] == 170).count();
        // 0.4 of the way to the next step: 6 of every 16 pixels dithered, none plain.
        assert_eq!(upper, if dither { 32 * 32 * 6 / 16 } else { 0 });
        assert!(gpu_colours.iter().all(|c| c[0] == 120 || c[0] == 170));
    }
}

#[test]
fn dither_amounts_and_ramp_finishes_match_the_cpu_exactly() {
    // ISO-26: the scene's amount, a ramp's own amount and a solid ramp, on the floor away from
    // every threshold.
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let proj = IsoProjection {
        origin: Vec2::new(16.0, 16.0),
        ..IsoProjection::top_down(4.0)
    };
    let colours = |c: &Case<'_>, o: Opts| {
        let cpu: Vec<_> = cpu_run(c, o).texels().iter().map(|t| t.color).collect();
        let (gpu, _) = gpu_run(&g, c, o);
        let gpu: Vec<_> = gpu.iter().map(|t| t.color).collect();
        assert_eq!(cpu, gpu, "{o:?}");
        gpu.iter().filter(|c| c[0] == 170).count()
    };
    let plain = floor_case(proj, 32, 32);
    for (amount, upper) in [(1.0, 6), (0.5, 5), (0.2, 0), (0.0, 0)] {
        let o = Opts {
            dither: true,
            amount: Some(amount),
            ..Opts::default()
        };
        assert_eq!(colours(&plain, o), 32 * 32 * upper / 16, "amount {amount}");
    }
    let dithered = Opts {
        dither: true,
        ..Opts::default()
    };
    let mut own = floor_case(proj, 32, 32);
    own.palette.ramps[0] = own.palette.ramps[0].clone().with_dither(0.5);
    assert_eq!(colours(&own, dithered), 32 * 32 * 5 / 16);
    // A solid ramp in full shadow takes its second step, undithered.
    let mut solid = floor_case(proj, 32, 32);
    solid.palette.ramps[0] = solid.palette.ramps[0].clone().solid();
    solid.sun.ambient = 0.0;
    colours(&solid, dithered);
    let (gpu, _) = gpu_run(&g, &solid, dithered);
    assert!(gpu.iter().all(|t| t.color == [70, 70, 70, 255]));
}

#[test]
fn the_dither_stays_fixed_as_the_camera_scrolls_by_whole_pixels() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let (w, h) = (96u32, 64u32);
    let mut img_cam = IsoCamera::new(IsoProjection::dimetric_2to1(12.0), Vec2::new(96.0, 64.0));
    let o = Opts {
        dither: true,
        ..Opts::default()
    };
    // The floor alone, then the CPU shading tests' sphere and turned box on it.
    let shaded = |cam: &IsoCamera, props: bool| {
        let mut c = floor_case(cam.view_projection(), w, h);
        if props {
            c.sun = Sun::default();
            c.draws.push(Draw::new(
                Prim::Sphere {
                    center: Vec3::new(0.5, 0.3, 1.0),
                    radius: 1.0,
                },
                Paint::Ramp(0),
            ));
            c.draws.push(Draw::new(
                Prim::Box {
                    center: Vec3::new(-1.5, -1.0, 0.6),
                    half: Vec3::new(0.6, 0.6, 0.6),
                    yaw: 0.4,
                },
                Paint::Ramp(0),
            ));
        }
        gpu_run(&g, &c, o).0
    };
    for props in [false, true] {
        img_cam.look_at_px(Vec2::ZERO);
        let a = shaded(&img_cam, props);
        for (dx, dy) in [(1, 0), (0, 1), (3, -2), (-5, 7)] {
            img_cam.look_at_px(Vec2::new(dx as f32, dy as f32));
            let b = shaded(&img_cam, props);
            let (mut compared, mut differing) = (0, 0);
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let (bx, by) = (x - dx, y - dy);
                    if !(0..w as i32).contains(&bx) || !(0..h as i32).contains(&by) {
                        continue;
                    }
                    let ta = a[(y as u32 * w + x as u32) as usize];
                    let tb = b[(by as u32 * w + bx as u32) as usize];
                    compared += 1;
                    differing += usize::from(ta.color != tb.color);
                }
            }
            eprintln!(
                "scroll ({dx}, {dy}), props {props}: {differing} of {compared} pixels differ"
            );
            assert!(compared > 3000);
            if props {
                // Silhouettes traced from a moved origin may round the other way.
                assert!(differing * 500 <= compared, "({dx}, {dy}): {differing}");
            } else {
                assert_eq!(differing, 0, "({dx}, {dy})");
            }
        }
    }
}

#[test]
fn edge_outlines_off_leave_the_shaded_colours() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = gpu() else { return };
    let c = tower_case();
    let style = EdgeStyle::default();
    let on = Opts {
        edges: true,
        dither: true,
        ..Opts::default()
    };
    let off = Opts { edges: false, ..on };
    let (with, _) = gpu_run(&g, &c, on);
    let (without, _) = gpu_run(&g, &c, off);
    let marked = |t: &[Texel]| {
        t.iter()
            .filter(|t| t.color == style.outline || t.color == style.rim)
            .count()
    };
    assert!(marked(&with) > 100, "{}", marked(&with));
    assert_eq!(marked(&without), 0);
    // Off, the edges pass is a no-op: the frame is what shading alone leaves.
    let (shaded, _) = gpu_run(
        &g,
        &c,
        Opts {
            dither: true,
            ..Opts::default()
        },
    );
    assert_eq!(without, shaded);
    // On, only the marked pixels changed.
    for (a, b) in with.iter().zip(&without) {
        assert!(a.color == b.color || a.color == style.outline || a.color == style.rim);
    }
}

#[test]
fn a_light_target_must_match_its_frame() {
    let Some(g) = gpu() else { return };
    let small = g.draw.frame(8, 8).unwrap();
    let mut big = g.draw.frame(16, 8).unwrap();
    let light = g.passes.light(&small).unwrap();
    assert_eq!((light.width(), light.height()), (8, 8));
    let p = IsoProjection::top_down(4.0);
    assert!(g
        .passes
        .shade(
            &mut big,
            &light,
            &p,
            &Palette::default(),
            &Sun::default(),
            &IsoShading::default()
        )
        .is_err());
    // A new light target is lit and open.
    assert!(g
        .passes
        .read_light(&light)
        .unwrap()
        .iter()
        .all(|l| *l == (false, 0)));
    g.passes.destroy_light(light);
    g.draw.destroy_frame(small);
    g.draw.destroy_frame(big);
}
