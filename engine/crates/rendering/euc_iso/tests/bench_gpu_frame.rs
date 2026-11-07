//! `bench_iso_gpu_frame_500_prims`: a 480 × 270 frame on the GPU path (ISO-07e): baked ground
//! chunks composed under 500 generated dynamic primitives, waiting for the GPU to finish. The
//! iso spec's budget is a 2 ms target and an 8 ms hard limit on the reference machine's GPU;
//! the perf gate judges the samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_iso --test bench_gpu_frame -- --ignored --nocapture`.

use euc_iso::{ChunkKey, Draw, GpuChunkCache, IsoGpu, IsoProjection, Paint, Prim};
use euc_math::{Rng, StreamId, Vec2, Vec3};
use euc_rhi::Device;

const CHUNK: f32 = 4.0;

fn ground(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    let c = Vec2::new((key.x as f32 + 0.5) * CHUNK, (key.y as f32 + 0.5) * CHUNK);
    out.push(Draw {
        prim: Prim::Box {
            center: Vec3::new(c.x, c.y, -0.25),
            half: Vec3::new(CHUNK * 0.5, CHUNK * 0.5, 0.25),
            yaw: 0.0,
        },
        paint: Paint::Flat([90, 110, 70, 255]),
    });
}

fn crowd() -> Vec<Draw<'static>> {
    let mut rng = Rng::stream(1, StreamId::from_name("euc_iso.bench_gpu"));
    (0..500)
        .map(|i| {
            let p = Vec3::new(rng.f32() * 30.0 - 15.0, rng.f32() * 30.0 - 15.0, 0.0);
            let s = 0.3 + rng.f32() * 0.9;
            let prim = match i % 4 {
                0 => Prim::Box {
                    center: p + Vec3::new(0.0, 0.0, s),
                    half: Vec3::new(s, s * 0.7, s),
                    yaw: rng.f32() * 3.0,
                },
                1 => Prim::Sphere {
                    center: p + Vec3::new(0.0, 0.0, s),
                    radius: s,
                },
                2 => Prim::Cylinder {
                    base: p,
                    radius: s * 0.6,
                    height: s * 2.5,
                },
                _ => Prim::Capsule {
                    a: p + Vec3::new(0.0, 0.0, s),
                    b: p + Vec3::new(s * 1.5, s, s * 2.0),
                    radius: s * 0.4,
                },
            };
            Draw {
                prim,
                paint: Paint::Flat([(i * 37 % 256) as u8, 120, 80, 255]),
            }
        })
        .collect()
}

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(240.0, 135.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

fn setup() -> Option<(Device, IsoGpu)> {
    let device = match Device::headless() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("euc_iso GPU bench skipped: no GPU adapter ({e})");
            return None;
        }
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    Some((device, gpu))
}

#[test]
fn the_bench_frame_draws() {
    let Some((_device, gpu)) = setup() else {
        return;
    };
    let mut cache = GpuChunkCache::new(&gpu, proj(), CHUNK, 3.0, usize::MAX).expect("cache");
    cache
        .update(&gpu, &proj(), [480, 270], 0, ground)
        .expect("bake");
    let mut frame = gpu.frame(480, 270).expect("targets");
    let report = cache
        .compose(&gpu, &mut frame, &proj(), &crowd())
        .expect("compose");
    assert!(report.instances > 400);
    let drawn = gpu
        .read_texels(&frame)
        .unwrap()
        .iter()
        .filter(|t| !t.is_empty())
        .count();
    assert!(drawn > 480 * 270 / 2, "{drawn}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_iso_gpu_frame_500_prims() {
    let Some((device, gpu)) = setup() else {
        return;
    };
    let mut cache = GpuChunkCache::new(&gpu, proj(), CHUNK, 3.0, usize::MAX).expect("cache");
    cache
        .update(&gpu, &proj(), [480, 270], 0, ground)
        .expect("bake");
    let mut frame = gpu.frame(480, 270).expect("targets");
    let draws = crowd();
    euc_verify_harness::bench::measure("euc_iso::bench_iso_gpu_frame_500_prims", || {
        let report = cache
            .compose(&gpu, &mut frame, &proj(), &draws)
            .expect("compose");
        device.wait_idle().expect("wait");
        report.instances
    });
}
