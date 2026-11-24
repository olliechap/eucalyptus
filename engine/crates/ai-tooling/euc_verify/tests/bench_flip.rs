//! `bench_flip`: the image compare on a 1080p frame that differs everywhere, the worst case.
//! The verification spec's budget is a 150 ms target and a 400 ms hard limit; the perf gate
//! (`gate.perf`) judges the samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_verify --test bench_flip -- --ignored --nocapture`.

use euc_math::{Rng, StreamId};
use euc_verify::{flip, Image};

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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let reference = frame(1);
    let test = frame(2);
    euc_verify_harness::bench::measure("euc_verify::bench_flip", || {
        flip(&reference, &test, euc_verify::image::DEFAULT_PPD, &[]).map(|result| result.mean)
    });
}
