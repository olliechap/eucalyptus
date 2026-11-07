//! Upright sprites on the GPU against the CPU reference (ISO-07b).

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;

use crate::frame_tests::{person, GOLD, GREY, WHITE};
use crate::tests::STRICT;
use crate::{gpu_instances, Draw, IsoFrame, IsoGpu, IsoImage, IsoProjection, Paint, Prim, Texel};

fn device() -> Option<Device> {
    match Device::headless() {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("euc_iso GPU test skipped: no GPU adapter ({e})");
            None
        }
    }
}

fn proj(w: u32, h: u32, ppm: f32) -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(w as f32 * 0.5, h as f32 * 0.5),
        ..IsoProjection::dimetric_2to1(ppm)
    }
}

fn both(
    gpu: &IsoGpu,
    proj: &IsoProjection,
    draws: &[Draw<'_>],
    w: u32,
    h: u32,
) -> (IsoFrame, Vec<Texel>) {
    let mut cpu = IsoFrame::new(w, h);
    cpu.draw(proj, draws);
    let mut frame = gpu.frame(w, h).expect("targets");
    let report = gpu.draw(&mut frame, proj, draws).expect("draw");
    assert_eq!(report.skipped_sprites, 0);
    let texels = gpu.read_texels(&frame).expect("readback");
    gpu.destroy_frame(frame);
    (cpu, texels)
}

/// Pixels where the two disagree on what is drawn, and the largest depth gap where they agree.
fn differences(cpu: &[Texel], gpu: &[Texel]) -> (usize, f32) {
    let mut n = 0;
    let mut depth = 0.0f32;
    for (c, g) in cpu.iter().zip(gpu) {
        if c.is_empty() != g.is_empty() || c.color != g.color || c.paint != g.paint {
            n += 1;
        } else if !c.is_empty() {
            depth = depth.max((c.depth - g.depth).abs());
        }
    }
    (n, depth)
}

/// A second sprite image, a blue 3 x 5 post with a hole in its middle.
fn post() -> IsoImage {
    let mut rgba = Vec::new();
    for y in 0..5 {
        for x in 0..3 {
            let c = if y == 2 && x == 1 {
                [0, 0, 0, 0]
            } else {
                [40, 60, 220, 255]
            };
            rgba.extend_from_slice(&c);
        }
    }
    IsoImage::new(3, 5, rgba).unwrap()
}

#[test]
fn the_atlas_holds_each_image_once() {
    let (a, b) = (person(), post());
    let sprite = |image, x: f32| Draw {
        prim: Prim::Sprite {
            feet: Vec3::new(x, 0.0, 0.0),
            image,
            anchor: [1, 4],
        },
        paint: Paint::Flat(WHITE),
    };
    let draws = [
        sprite(&a, 0.0),
        sprite(&b, 1.0),
        sprite(&a, -1.0),
        sprite(&b, 2.0),
    ];
    let built = gpu_instances(&proj(64, 48, 8.0).basis(), &draws, 64, 48);
    assert_eq!(built.instances.len(), 4);
    assert_eq!([built.atlas.width, built.atlas.height], [4, 8 + 5]);
    // The post sits under the figure; both copies of each read the same rows.
    assert_eq!(built.instances[1].params[0][3], 8.0);
    assert_eq!(
        built.instances[0].params[0][3],
        built.instances[2].params[0][3]
    );
    assert_eq!(
        built.instances[1].params[0][3],
        built.instances[3].params[0][3]
    );
    assert_eq!(
        built.atlas.texels[0], 0,
        "the hole beside the figure's head"
    );
    assert_ne!(
        built.atlas.hash(),
        gpu_instances(&proj(64, 48, 8.0).basis(), &draws[..1], 64, 48)
            .atlas
            .hash()
    );
}

#[test]
fn sprites_draw_on_the_gpu_as_on_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let (a, b) = (person(), post());
    let mut draws = vec![Draw {
        prim: Prim::Box {
            center: Vec3::new(0.0, 0.0, -0.25),
            half: Vec3::new(4.0, 4.0, 0.25),
            yaw: 0.0,
        },
        paint: Paint::Flat(GREY),
    }];
    for i in 0..24 {
        let x = (i % 6) as f32 - 2.5;
        let y = (i / 6) as f32 - 1.5;
        draws.push(Draw {
            prim: Prim::Sprite {
                feet: Vec3::new(x * 1.1, y * 1.3, 0.0),
                image: if i % 2 == 0 { &a } else { &b },
                anchor: if i % 2 == 0 { [2, 7] } else { [1, 4] },
            },
            paint: Paint::Flat(WHITE),
        });
    }
    let (w, h) = (128, 80);
    let p = proj(w, h, 10.0);
    let (cpu, texels) = both(&gpu, &p, &draws, w, h);
    let (n, depth) = differences(cpu.texels(), &texels);
    let drawn_sprite = texels.iter().filter(|t| t.color == GOLD).count();
    eprintln!(
        "sprites {w}x{h}: {n} pixels differ, max depth error {depth:e} m, {drawn_sprite} gold"
    );
    assert!(drawn_sprite > 50);
    assert!(n as f64 <= 0.002 * (w * h) as f64, "{n}");
    assert!(depth <= 1e-3, "{depth}");
    // Drawn again with the same images, the atlas is reused and the frame is the same.
    let (_, again) = both(&gpu, &p, &draws, w, h);
    assert_eq!(again, texels);
}

#[test]
fn a_sprite_behind_a_wall_is_hidden_row_by_row_on_the_gpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let img = person();
    let p = proj(40, 40, 8.0);
    let toward = p.basis().toward_camera();
    let wall_at = Vec3::new(toward.x, toward.y, 0.0).normalize_or_zero() * 0.6;
    let draws = [
        Draw {
            prim: Prim::Sprite {
                feet: Vec3::ZERO,
                image: &img,
                anchor: [2, 7],
            },
            paint: Paint::Flat(WHITE),
        },
        Draw {
            prim: Prim::Box {
                center: wall_at + Vec3::new(0.0, 0.0, 0.15),
                half: Vec3::new(1.0, 1.0, 0.15),
                yaw: p.yaw,
            },
            paint: Paint::Flat(GREY),
        },
    ];
    let (cpu, texels) = both(&gpu, &p, &draws, 40, 40);
    let feet = p.world_to_screen(Vec3::ZERO);
    let row =
        |t: &[Texel], y: usize| -> Vec<[u8; 4]> { (0..40).map(|x| t[y * 40 + x].color).collect() };
    let fy = feet.y as usize;
    // The feet' row is behind the wall and the head shows over it, as on the CPU.
    assert!(!row(&texels, fy).contains(&GOLD));
    assert!(row(&texels, fy - 7).contains(&WHITE));
    for y in 0..40 {
        assert_eq!(row(&texels, y), row(cpu.texels(), y), "row {y}");
    }
}
