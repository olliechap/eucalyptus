//! `bench_frustum_batch`: masked frustum culling of a million boxes in SoA batches (MATH-12).
//! The math spec's budget is a 1.2 ns target and a 2.5 ns hard limit per box on one core; the
//! perf gate judges the samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_math --test bench_frustum_batch -- --ignored --nocapture`.
//!
//! The scene: 1,000,000 boxes of up to 8 m scattered through a 4 km × 400 m × 4 km block,
//! seen by a 60° camera in the middle of it. Five planes are tested (the far plane of an
//! infinite projection holds everything, so a renderer masks it out), and both answers are
//! taken: visible and wholly inside.

// The bench times itself: it reports nanoseconds per box from whole passes over the scene.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_math::query::frustum_classify_batch;
use euc_math::soa::{batches_for, pack_aabbs};
use euc_math::{Aabb, Aabbx8, Containment, Frustum, Mat4, Rng, StreamId, Vec3};

const BOXES: usize = 1_000_000;
const PLANES: u8 = Frustum::ALL_PLANES & !(1 << Frustum::FAR);

fn scene(count: usize) -> Vec<Aabb> {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_frustum_batch"));
    let mut span = |r: f32| (rng.f32() * 2.0 - 1.0) * r;
    (0..count)
        .map(|_| Aabb {
            center: Vec3::new(span(2_000.0), span(200.0), span(2_000.0)),
            half_extents: Vec3::new(
                span(4.0).abs() + 0.1,
                span(4.0).abs() + 0.1,
                span(4.0).abs() + 0.1,
            ),
        })
        .collect()
}

fn camera() -> Frustum {
    Frustum::from_view_proj(
        &(Mat4::perspective_rh_reverse_z(60.0f32.to_radians(), 16.0 / 9.0, 0.1)
            * Mat4::look_to_rh(
                Vec3::new(0.0, 20.0, 0.0),
                Vec3::new(0.3, -0.05, -1.0),
                Vec3::UP,
            )),
    )
}

fn packed(boxes: &[Aabb]) -> Vec<Aabbx8> {
    let mut out = vec![Aabbx8::EMPTY; batches_for(boxes.len())];
    pack_aabbs(boxes, &mut out);
    out
}

#[test]
fn the_bench_scene_has_every_verdict() {
    // What the bench measures is a real cull: most boxes outside, a good share visible, and
    // the batch result equal to the scalar one.
    let boxes = scene(80_000);
    let batches = packed(&boxes);
    let f = camera();
    let mut visible = vec![0u8; batches.len()];
    let mut inside = vec![0u8; batches.len()];
    frustum_classify_batch(&f, PLANES, &batches, &mut visible, &mut inside);
    let mut counts = [0usize; 3];
    for (i, b) in boxes.iter().enumerate() {
        let mut mask = PLANES;
        let verdict = f.test_aabb_masked(b, &mut mask);
        counts[verdict as usize] += 1;
        assert_eq!(
            visible[i / 8] >> (i % 8) & 1 == 1,
            verdict != Containment::Outside
        );
        assert_eq!(
            inside[i / 8] >> (i % 8) & 1 == 1,
            verdict == Containment::Inside
        );
    }
    let [outside, intersecting, inside] = counts;
    assert!(outside > boxes.len() / 2, "{counts:?}");
    assert!(inside > boxes.len() / 20, "{counts:?}");
    assert!(intersecting > 100, "{counts:?}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_frustum_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let batches = packed(&scene(BOXES));
    let f = camera();
    let mut visible = vec![0u8; batches.len()];
    let mut inside = vec![0u8; batches.len()];
    let mut pass = || {
        frustum_classify_batch(
            std::hint::black_box(&f),
            PLANES,
            std::hint::black_box(&batches),
            &mut visible,
            &mut inside,
        );
        std::hint::black_box((&visible, &inside));
    };
    pass();
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let started = Instant::now();
            pass();
            started.elapsed().as_secs_f64() * 1.0e9 / BOXES as f64
        })
        .collect();
    euc_verify_harness::bench::record("euc_math::bench_frustum_batch", "ns", &samples);
}
