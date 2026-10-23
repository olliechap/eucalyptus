//! The lighting budget benchmarks (LGT-02). `bench_*` tests are ignored; the perf gate runs them
//! with `--ignored bench_` and judges the samples they record against the module's budget rows
//! in `verify/baselines/`. On a software rasteriser or an adapter without timestamps they record
//! nothing, so a CPU's timings never pass or fail a GPU budget.

use euc_lighting::bench::{bench_device, measurable, LightingBench, Unmeasurable};
use euc_lighting::LightingSettings;
use euc_renderer::QualityTier;
use euc_rhi::Device;

/// Midday sun, in lux.
const DAY_LUX: f32 = 100_000.0;

/// Total lighting GPU, single-player High, city day: 1440p internal, the city block in sun.
fn city_day() -> Result<Vec<f64>, Unmeasurable> {
    let device = bench_device()?;
    let settings = LightingSettings::for_tier(QualityTier::High);
    let mut bench = LightingBench::city(&device, settings, 2560, 1440, DAY_LUX, 0)
        .expect("the benchmark scene builds on a real GPU");
    let samples = bench
        .measure(&device, euc_verify_harness::bench::sample_count())
        .expect("the benchmark renders");
    euc_verify_harness::bench::record("euc_lighting::bench_city_day", "ms", &samples);
    Ok(samples)
}

#[test]
#[ignore = "a benchmark"]
fn bench_city_day() {
    if let Err(why) = city_day() {
        println!("euc_lighting::bench_city_day: not measured: {why}");
    }
}

#[test]
fn benchmarks_skip_cleanly_without_hardware() {
    match Device::headless() {
        Err(_) => assert!(matches!(city_day(), Err(Unmeasurable::NoAdapter(_)))),
        Ok(device) => match measurable(&device) {
            // This machine cannot measure: the benchmark says why and records nothing.
            Err(why) => assert_eq!(city_day(), Err(why)),
            Ok(()) => {
                let samples = city_day().expect("a real GPU measures");
                assert!(!samples.is_empty());
                assert!(samples.iter().all(|ms| ms.is_finite() && *ms > 0.0));
            }
        },
    }
}

#[test]
fn the_bench_scene_runs_headless() {
    // Any adapter, software ones included, renders the scene small; only the budget rows
    // need real hardware.
    let Ok(device) = Device::headless() else {
        return;
    };
    let settings = LightingSettings::for_tier(QualityTier::Medium);
    let mut bench = LightingBench::city(&device, settings, 64, 64, DAY_LUX, 40).unwrap();
    let samples = bench.measure(&device, 2).unwrap();
    // With timestamps the timer reads each frame back; without, there is nothing to sum.
    if device.caps().timestamp_period_ns > 0.0 {
        assert!(!samples.is_empty());
        assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));
    } else {
        assert!(samples.is_empty());
    }
}
