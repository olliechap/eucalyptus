//! The GPU path against the CPU reference. GPU tests run on whatever adapter is present
//! (lavapipe in CI) and return early, saying so, when there is none.

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;

use crate::frame_tests::{crowd, person, scene, BLUE, GREEN};
use crate::tests::STRICT;
use crate::{
    gpu_instances, Draw, IsoFrame, IsoGpu, IsoProjection, Paint, Prim, Texel, INSTANCE_BYTES,
};

fn proj(w: u32, h: u32, ppm: f32) -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(w as f32 * 0.5, h as f32 * 0.5),
        ..IsoProjection::dimetric_2to1(ppm)
    }
}

fn device() -> Option<Device> {
    match Device::headless() {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("euc_iso GPU test skipped: no GPU adapter ({e})");
            None
        }
    }
}

/// How far the GPU frame is from the CPU one.
#[derive(Debug, Default)]
struct Agreement {
    pixels: usize,
    /// Drawn on one side only.
    coverage: usize,
    /// Drawn on both but with another colour or paint (another primitive won).
    winner: usize,
    /// The largest depth and normal differences where both agree on the winner.
    depth: f32,
    normal: i32,
}

impl Agreement {
    fn differing(&self) -> usize {
        self.coverage + self.winner
    }

    fn fraction(&self) -> f64 {
        self.differing() as f64 / self.pixels as f64
    }
}

fn compare(cpu: &[Texel], gpu: &[Texel]) -> Agreement {
    assert_eq!(cpu.len(), gpu.len());
    let mut a = Agreement {
        pixels: cpu.len(),
        ..Agreement::default()
    };
    for (c, g) in cpu.iter().zip(gpu) {
        match (c.is_empty(), g.is_empty()) {
            (true, true) => {}
            (false, false) => {
                if c.color != g.color || c.paint != g.paint {
                    a.winner += 1;
                    continue;
                }
                a.depth = a.depth.max((c.depth - g.depth).abs());
                for (x, y) in c.normal.iter().zip(&g.normal) {
                    a.normal = a.normal.max((i32::from(*x) - i32::from(*y)).abs());
                }
            }
            _ => a.coverage += 1,
        }
    }
    a
}

/// Draws `draws` both ways and measures how far apart they are.
fn both(
    gpu: &IsoGpu,
    proj: &IsoProjection,
    draws: &[Draw<'_>],
    w: u32,
    h: u32,
) -> (Agreement, usize) {
    let mut cpu = IsoFrame::new(w, h);
    cpu.draw(proj, draws);
    let mut frame = gpu.frame(w, h).expect("targets");
    let report = gpu.draw(&mut frame, proj, draws).expect("draw");
    let texels = gpu.read_texels(&frame).expect("readback");
    gpu.destroy_frame(frame);
    let drawn = cpu.texels().iter().filter(|t| !t.is_empty()).count();
    assert_eq!(report.skipped_sprites, 0);
    (compare(cpu.texels(), &texels), drawn)
}

// The tolerances: silhouettes and seams where two surfaces meet within float error may go
// either way (at most 0.2% of the canvas), and where both agree on the winner the depth is
// within a millimetre and each normal axis within 2 of 127.
const MAX_DIFFERING: f64 = 0.002;
const MAX_DEPTH: f32 = 1e-3;
const MAX_NORMAL: i32 = 2;

fn check(name: &str, a: &Agreement, drawn: usize) {
    eprintln!(
        "{name}: {} of {} pixels differ ({:.4}%: {} coverage, {} winner), {} drawn, \
         max depth error {:e} m, max normal error {}",
        a.differing(),
        a.pixels,
        a.fraction() * 100.0,
        a.coverage,
        a.winner,
        drawn,
        a.depth,
        a.normal
    );
    assert!(drawn > a.pixels / 10, "{name}: the scene covers the canvas");
    assert!(a.fraction() <= MAX_DIFFERING, "{name}: {a:?}");
    assert!(a.depth <= MAX_DEPTH, "{name}: {a:?}");
    assert!(a.normal <= MAX_NORMAL, "{name}: {a:?}");
}

#[test]
fn instances_are_laid_out_and_bounded_like_the_cpu_preps() {
    let img = person();
    let draws = scene(&img);
    let (w, h) = (160, 90);
    let built = gpu_instances(&proj(w, h, 12.0).basis(), &draws, w, h);
    // Every primitive lands on the canvas, the sprite too, with its image in the atlas.
    assert_eq!(built.skipped_sprites, 0);
    assert_eq!(built.instances.len(), draws.len());
    assert_eq!(
        [built.atlas.width, built.atlas.height],
        [img.width, img.height]
    );
    let mut bytes = Vec::new();
    for i in &built.instances {
        let [x0, y0, x1, y1] = i.bbox;
        assert!(0.0 <= x0 && x0 < x1 && x1 <= w as f32, "{i:?}");
        assert!(0.0 <= y0 && y0 < y1 && y1 <= h as f32, "{i:?}");
        assert!(i.floor_depth() < i.extra[0]);
        i.write_bytes(&mut bytes);
    }
    assert_eq!(bytes.len(), built.instances.len() * INSTANCE_BYTES);
    // Off the canvas, nothing.
    let away = [Draw {
        prim: Prim::Sphere {
            center: Vec3::new(500.0, 0.0, 0.0),
            radius: 1.0,
        },
        paint: Paint::Flat(GREEN),
    }];
    assert!(gpu_instances(&proj(w, h, 12.0).basis(), &away, w, h)
        .instances
        .is_empty());
}

#[test]
fn the_gpu_draws_the_generated_scene_as_the_cpu_does() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let img = person();
    let mut draws = scene(&img);
    // One ramp paint, so paint codes and the unshaded black travel too.
    draws[2].paint = Paint::Ramp(3);
    let (a, drawn) = both(&gpu, &proj(160, 90, 12.0), &draws, 160, 90);
    check("scene 160x90", &a, drawn);
}

#[test]
fn the_gpu_draws_a_crowd_as_the_cpu_does_from_several_views() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let mut draws = crowd(1);
    for (i, d) in draws.iter_mut().enumerate() {
        if i % 3 == 0 {
            d.paint = Paint::Ramp((i % 7) as u16);
        }
    }
    let (w, h) = (480, 270);
    let views = [
        ("dimetric", proj(w, h, 12.0)),
        (
            "yaw 0.7 pitch 0.9",
            IsoProjection {
                yaw: 0.7,
                pitch: 0.9,
                ..proj(w, h, 10.0)
            },
        ),
        (
            "top down",
            IsoProjection {
                origin: Vec2::new(w as f32 * 0.5, h as f32 * 0.5),
                ..IsoProjection::top_down(8.0)
            },
        ),
    ];
    for (name, view) in views {
        let (a, drawn) = both(&gpu, &view, &draws, w, h);
        check(&format!("crowd 480x270 {name}"), &a, drawn);
    }
}

#[test]
fn an_empty_list_clears_the_targets() {
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let mut frame = gpu.frame(8, 4).expect("targets");
    let p = proj(8, 4, 4.0);
    let ball = [Draw {
        prim: Prim::Sphere {
            center: Vec3::ZERO,
            radius: 2.0,
        },
        paint: Paint::Flat(BLUE),
    }];
    gpu.draw(&mut frame, &p, &ball).expect("draw");
    assert!(gpu
        .read_texels(&frame)
        .unwrap()
        .iter()
        .any(|t| t.color == BLUE));
    let report = gpu.draw(&mut frame, &p, &[]).expect("draw");
    assert_eq!(report.instances, 0);
    assert!(gpu
        .read_texels(&frame)
        .unwrap()
        .iter()
        .all(|t| *t == Texel::EMPTY));
    assert!(gpu.frame(0, 4).is_err());
    gpu.destroy_frame(frame);
}
