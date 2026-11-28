//! `bench_bc7_4k`: a 4096 x 4096 colour texture with every mip cooked to BC7 at the default
//! quality (`balanced`), its blocks spread over a pool with a worker a core, as the cook does.
//! The asset-pipeline spec's budget is a 1.5 s target and a 4 s hard limit on 16 cores; the
//! perf gate judges the samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_asset_pipeline --test bench_bc7 -- --ignored --nocapture`.
//!
//! `measure_bc7_4k_hard` cooks the same size of content made to be the encoder's worst case
//! (APIPE-39): every block's three channels vary independently, with noise, so no block is
//! good enough for mode 6 and every mode is searched. It prints its median for the build spec's
//! record; the budget row is judged on `bench_bc7_4k`.

use std::sync::Arc;

use euc_asset_pipeline::{
    cook_texture_with, Bc7Quality, Compression, Pixels, TextureCookOptions, TextureFormat,
    TextureIr, TextureUsage,
};
use euc_kernel::JobSystem;

/// Texture-like content: smooth shading, hard-edged shapes on a 64-texel grid, and a little
/// noise, from integer arithmetic.
fn image(side: u32) -> TextureIr {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 7) as i32 - 3
    };
    let mut texels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (cx, cy) = ((x % 64) as i32 - 32, (y % 64) as i32 - 32);
            let shade = ((x + y) % 512) as i32 / 4;
            let n = noise();
            let c = |v: i32| (v + n).clamp(0, 255) as u8;
            let texel = if cx * cx + cy * cy < 18 * 18 {
                [c(200 - shade / 2), c(60 + shade / 3), c(40), 255]
            } else if (x / 16 + y / 16) % 5 == 0 {
                [c(30), c(80 + shade / 2), c(190), 255]
            } else {
                [c(70 + shade), c(75 + shade), c(60 + shade / 2), 255]
            };
            texels.extend(texel);
        }
    }
    TextureIr {
        name: "bench".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(texels),
        srgb: true,
    }
}

/// The encoder's worst case: three channels as unrelated triangle waves (as packed masks of
/// occlusion, roughness and metalness are), with noise, so every block needs a search.
fn hard_image(side: u32) -> TextureIr {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 9) as i32 - 4
    };
    let tri = |v: u32, period: u32| -> i32 {
        let p = v % period;
        let half = period / 2;
        let up = if p < half { p } else { period - p };
        (up * 255 / half) as i32
    };
    let mut texels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let c = |v: i32| v.clamp(0, 255) as u8;
            texels.extend([
                c(tri(x * 9, 64) + noise()),
                c(tri(y * 7 + x, 96) + noise()),
                c(tri(x * 5 + y * 11, 80) + noise()),
                255,
            ]);
        }
    }
    TextureIr {
        name: "bench-hard".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(texels),
        srgb: true,
    }
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the encode on the wall clock; not sim code.
fn bench_bc7_4k() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let samples = cook_4k(&image(4096));
    euc_verify_harness::bench::record("euc_asset_pipeline::bench_bc7_4k", "s", &samples);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn measure_bc7_4k_hard() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut samples = cook_4k(&hard_image(4096));
    samples.sort_by(f64::total_cmp);
    println!(
        "measure_bc7_4k_hard: median {:.4} s over {} samples on {} workers",
        samples[samples.len() / 2],
        samples.len(),
        std::thread::available_parallelism().map_or(1, |n| n.get())
    );
}

/// Seconds for each of up to five cooks of `texture` with every mip at `balanced` over a pool
/// with a worker a core, after one cook to warm up.
#[allow(clippy::disallowed_methods)] // Times the encode on the wall clock; not sim code.
fn cook_4k(texture: &TextureIr) -> Vec<f64> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let options = TextureCookOptions {
        bc7: Bc7Quality::Balanced,
        jobs: Some(Arc::new(JobSystem::new(workers))),
    };
    let cook = || {
        cook_texture_with(
            texture,
            TextureUsage::Color,
            Compression::Block,
            true,
            &options,
        )
        .unwrap()
    };
    let first = cook();
    assert_eq!(first.format, TextureFormat::Bc7Srgb);
    assert_eq!(first.mips.len(), 13);
    (0..euc_verify_harness::bench::sample_count().min(5))
        .map(|_| {
            let started = std::time::Instant::now();
            std::hint::black_box(cook());
            started.elapsed().as_secs_f64()
        })
        .collect()
}
