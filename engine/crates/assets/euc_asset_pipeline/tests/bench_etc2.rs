//! APIPE-50 C9 and C10. `bench_etc2_4k`: `bench_bc7_4k`'s 4096 x 4096 colour texture with every
//! mip cooked for `web-client-etc2` (ETC2 RGB8 sRGB), its blocks spread over a pool with a
//! worker a core, as the cook does. The spec's proposed row is at or below BC7 `balanced`'s (a
//! 1.5 s target and a 4 s hard limit on 16 cores). `measure_bc7_cpu_decode_2k` prints what a
//! page without BC pays for `web-client`'s BC7 instead: the single-thread CPU decode of a
//! 2048 x 2048 BC7 texture with every mip, and the memory of each path.
//! `measure_cook_scaling_4k` is APIPE-52's scaling record for both. Run them by hand
//! optimised:
//! `cargo test --release -p euc_asset_pipeline --test bench_etc2 -- --ignored --nocapture`.

use std::sync::Arc;

use euc_asset_pipeline::{
    cook_texture_with, Compression, Pixels, TextureCookOptions, TextureFormat, TextureIr,
    TextureUsage,
};
use euc_kernel::JobSystem;

/// `bench_bc7_4k`'s texture-like content: smooth shading, hard-edged shapes on a 64-texel
/// grid, and a little noise, from integer arithmetic.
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

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the encode on the wall clock; not sim code.
fn bench_etc2_4k() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let texture = image(4096);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let options = TextureCookOptions {
        jobs: Some(Arc::new(JobSystem::new(workers))),
        ..TextureCookOptions::default()
    };
    let cook = || {
        cook_texture_with(
            &texture,
            TextureUsage::Color,
            Compression::Etc2,
            true,
            &options,
        )
        .unwrap()
    };
    let first = cook();
    assert_eq!(first.format, TextureFormat::Etc2Rgb8Srgb);
    assert_eq!(first.mips.len(), 13);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count().min(5))
        .map(|_| {
            let started = std::time::Instant::now();
            std::hint::black_box(cook());
            started.elapsed().as_secs_f64()
        })
        .collect();
    println!("bench_etc2_4k: {samples:.3?} s on {workers} workers");
    euc_verify_harness::bench::record("euc_asset_pipeline::bench_etc2_4k", "s", &samples);
}

#[test]
#[ignore = "a measurement: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the decode on the wall clock; not sim code.
fn measure_bc7_cpu_decode_2k() {
    let _alone = euc_verify_harness::bench::exclusive();
    let texture = image(2048);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let options = TextureCookOptions {
        jobs: Some(Arc::new(JobSystem::new(workers))),
        ..TextureCookOptions::default()
    };
    let cook = |compression| {
        cook_texture_with(&texture, TextureUsage::Color, compression, true, &options).unwrap()
    };
    let (bc7, etc2) = (cook(Compression::Block), cook(Compression::Etc2));
    let bytes = |t: &euc_asset_pipeline::CookedTexture| t.mips.iter().map(Vec::len).sum::<usize>();
    let mut decode = Vec::new();
    for _ in 0..3 {
        let started = std::time::Instant::now();
        for level in 0..bc7.mips.len() {
            std::hint::black_box(bc7.level_rgba8(level).unwrap());
        }
        decode.push(started.elapsed().as_secs_f64());
    }
    decode.sort_by(f64::total_cmp);
    let rgba8: usize = (0..bc7.mips.len())
        .map(|l| bc7.level_rgba8(l).unwrap().len())
        .sum();
    println!(
        "2048 x 2048 with mips: BC7 {} bytes, ETC2 RGB8 {} bytes, BC7 decoded to RGBA8 {} bytes; \
         single-thread BC7 CPU decode median {:.3} s",
        bytes(&bc7),
        bytes(&etc2),
        rgba8,
        decode[1]
    );
}

/// APIPE-52 (c): the scaling record. Cooks the 4096 x 4096 texture with every mip as
/// `bench_bc7_4k` (BC7 `balanced`), `bench_etc2_4k` (ETC2) and an `Uncompressed` cook (level
/// preparation alone) over pools of 1, 2 and 4 workers, fits `serial + parallel / workers` to
/// the medians by least squares and prints the projection on 16 workers. Run it on a machine
/// with at least 4 idle cores.
#[test]
#[ignore = "a measurement: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the cook on the wall clock; not sim code.
fn measure_cook_scaling_4k() {
    let _alone = euc_verify_harness::bench::exclusive();
    let texture = image(4096);
    let cases = [
        ("uncompressed", Compression::Uncompressed),
        ("bc7 balanced", Compression::Block),
        ("etc2", Compression::Etc2),
    ];
    for (name, compression) in cases {
        let mut points = Vec::new();
        for workers in [1usize, 2, 4] {
            let options = TextureCookOptions {
                bc7: euc_asset_pipeline::Bc7Quality::Balanced,
                jobs: Some(Arc::new(JobSystem::new(workers))),
            };
            let cook = || {
                cook_texture_with(&texture, TextureUsage::Color, compression, true, &options)
                    .unwrap()
            };
            std::hint::black_box(cook());
            let mut samples: Vec<f64> = (0..3)
                .map(|_| {
                    let started = std::time::Instant::now();
                    std::hint::black_box(cook());
                    started.elapsed().as_secs_f64()
                })
                .collect();
            samples.sort_by(f64::total_cmp);
            points.push((workers as f64, samples[1]));
        }
        // Least squares of t = s + p * x, x = 1 / workers.
        let n = points.len() as f64;
        let (sx, sy) = points
            .iter()
            .fold((0.0, 0.0), |(a, b), (w, t)| (a + 1.0 / w, b + t));
        let (sxx, sxy) = points
            .iter()
            .fold((0.0, 0.0), |(a, b), (w, t)| (a + 1.0 / (w * w), b + t / w));
        let p = (n * sxy - sx * sy) / (n * sxx - sx * sx);
        let s = (sy - p * sx) / n;
        let medians: Vec<String> = points
            .iter()
            .map(|(w, t)| format!("{w} workers {t:.3} s"))
            .collect();
        println!(
            "measure_cook_scaling_4k {name}: {}; fit serial {s:.3} s + parallel {p:.3} s; \
             projected on 16 workers {:.3} s",
            medians.join(", "),
            s + p / 16.0
        );
    }
}
