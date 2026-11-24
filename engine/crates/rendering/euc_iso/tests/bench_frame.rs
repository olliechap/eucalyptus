//! `bench_iso_frame_500_prims`: a 480 × 270 frame of 500 generated primitives (boxes, spheres,
//! cylinders, capsules and roofs) drawn with the rows split over a four-worker job pool
//! (ISO-02). The iso spec's budget is a 4 ms target and a 12 ms hard limit; the perf gate judges
//! the samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_iso --test bench_frame -- --ignored --nocapture`.

use euc_iso::{Draw, IsoFrame, IsoProjection, Paint, Prim};
use euc_kernel::JobSystem;
use euc_math::{Rng, StreamId, Vec2, Vec3};

fn crowd() -> Vec<Draw<'static>> {
    let mut rng = Rng::stream(1, StreamId::from_name("euc_iso.bench"));
    (0..500)
        .map(|i| {
            let p = Vec3::new(rng.f32() * 30.0 - 15.0, rng.f32() * 30.0 - 15.0, 0.0);
            let s = 0.3 + rng.f32() * 0.9;
            let prim = match i % 5 {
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
                3 => Prim::Capsule {
                    a: p + Vec3::new(0.0, 0.0, s),
                    b: p + Vec3::new(s * 1.5, s, s * 2.0),
                    radius: s * 0.4,
                },
                _ => Prim::Roof {
                    base: p,
                    half: Vec2::new(s, s * 0.8),
                    height: s,
                    yaw: rng.f32() * 3.0,
                },
            };
            Draw::new(prim, Paint::Flat([(i * 37 % 256) as u8, 120, 80, 255]))
        })
        .collect()
}

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(240.0, 135.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

#[test]
fn the_bench_frame_covers_the_canvas() {
    let mut frame = IsoFrame::new(480, 270);
    frame.draw(&proj(), &crowd());
    let drawn = frame.texels().iter().filter(|t| !t.is_empty()).count();
    assert!(drawn > 480 * 270 / 3, "{drawn}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_iso_frame_500_prims() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(4);
    let draws = crowd();
    let proj = proj();
    let mut frame = IsoFrame::new(480, 270);
    euc_verify_harness::bench::measure("euc_iso::bench_iso_frame_500_prims", || {
        frame.clear();
        frame.draw_parallel(&jobs, &proj, &draws);
        frame.texels()[480 * 135 + 240].depth
    });
}
