//! `bench_flip`: the image compare on a 1080p frame, against the verification spec's budget
//! (target 150 ms, hard limit 400 ms). Run it optimised:
//! `cargo test --release -p mer_verify --test bench_flip -- --ignored --nocapture`.
//! An unoptimised build prints the time and checks nothing.

use std::time::Instant;

use mer_math::{Rng, StreamId};
use mer_verify::{flip, Image};

const HARD_LIMIT_MS: f64 = 400.0;

fn frame(seed: u64) -> Image {
    let (w, h) = (1920u32, 1080u32);
    let mut rng = Rng::stream(seed, StreamId::from_name("bench_flip"));
    let mut image = Image::filled(w, h, [0, 0, 0, 255]);
    for y in 0..h {
        for x in 0..w {
            let noise = rng.range_u32(0..8) as u8;
            image.set_pixel(
                x,
                y,
                [
                    (x * 255 / w) as u8 ^ noise,
                    (y * 255 / h) as u8,
                    ((x / 64 + y / 64) % 2 * 200) as u8 + noise,
                    255,
                ],
            );
        }
    }
    image
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_flip() {
    let reference = frame(1);
    let test = frame(2);
    let mut samples = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let result = flip(&reference, &test, mer_verify::image::DEFAULT_PPD, &[]).unwrap();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(result.mean > 0.0);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    println!(
        "bench_flip 1920x1080: median {median:.1} ms over {} runs",
        samples.len()
    );
    if !cfg!(debug_assertions) {
        assert!(
            median <= HARD_LIMIT_MS,
            "FLIP on a 1080p frame took {median:.1} ms, over the {HARD_LIMIT_MS} ms hard limit"
        );
    }
}
