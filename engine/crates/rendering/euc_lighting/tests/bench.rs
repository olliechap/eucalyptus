//! The lighting budget benchmarks (LGT-02). `bench_*` tests are ignored; the perf gate runs them
//! with `--ignored bench_` and judges the samples they record against the module's budget rows
//! in `verify/baselines/`. On a software rasteriser or an adapter without timestamps they record
//! nothing, so a CPU's timings never pass or fail a GPU budget.

use euc_lighting::bench::{bench_device, measurable, CaptureTimes, LightingBench, Unmeasurable};
use euc_lighting::settings::{CONTACT_SHADOWS, REFLECTION_METHOD};
use euc_lighting::LightingSettings;
use euc_reflect::settings::SettingValue;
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = city_day() {
        println!("euc_lighting::bench_city_day: not measured: {why}");
    }
}

/// Street lights in the wet night city.
const NIGHT_LAMPS: u32 = 200;

/// A frame's passes whose names (after the `view0/` prefix) start with one of `prefixes`,
/// summed; every pass when `prefixes` is empty.
fn sum_of(frame: &[(String, f64)], prefixes: &[&str]) -> f64 {
    let pass = |name: &str| name.rsplit('/').next().unwrap_or(name).to_string();
    frame
        .iter()
        .filter(|(name, _)| {
            prefixes.is_empty() || prefixes.iter().any(|p| pass(name).starts_with(p))
        })
        .map(|(_, ms)| ms)
        .sum()
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// Total lighting GPU and reflections GPU, single-player High, the wet city at night: 1440p
/// internal, 200 shadowed street lights.
fn city_night_rain() -> Result<Vec<f64>, Unmeasurable> {
    let device = bench_device()?;
    let settings = LightingSettings::for_tier(QualityTier::High);
    let mut bench = LightingBench::city_night_wet(&device, settings, 2560, 1440, NIGHT_LAMPS)
        .expect("the benchmark scene builds on a real GPU");
    let frames = bench
        .measure_passes(&device, euc_verify_harness::bench::sample_count())
        .expect("the benchmark renders");
    let total: Vec<f64> = frames.iter().map(|f| sum_of(f, &[])).collect();
    let reflections: Vec<f64> = frames
        .iter()
        .map(|f| sum_of(f, &["lighting.ssr", "lighting.reflections"]))
        .collect();
    euc_verify_harness::bench::record("euc_lighting::bench_city_night_rain", "ms", &total);
    // The budget's second row on this bench: "Reflections (High, wet city)".
    euc_verify_harness::bench::record("euc_lighting::bench_city_night_rain#2", "ms", &reflections);
    Ok(total)
}

#[test]
#[ignore = "a benchmark"]
fn bench_city_night_rain() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = city_night_rain() {
        println!("euc_lighting::bench_city_night_rain: not measured: {why}");
    }
}

/// The wet city at 1080p on the Medium tier, which the competitive rules fix, with SSR and
/// contact shadows on and then off: the medians and their difference are printed for a person
/// to judge against the 2.5 ms competitive lighting budget. No budget row names this bench.
fn city_night_rain_competitive() -> Result<Vec<f64>, Unmeasurable> {
    let device = bench_device()?;
    let samples = euc_verify_harness::bench::sample_count();
    let run = |settings: LightingSettings| {
        let mut bench = LightingBench::city_night_wet(&device, settings, 1920, 1080, NIGHT_LAMPS)
            .expect("the benchmark scene builds on a real GPU");
        bench
            .measure(&device, samples)
            .expect("the benchmark renders")
    };
    let medium = LightingSettings::for_tier(QualityTier::Medium);
    let on = run(medium);
    let mut off = medium;
    assert!(off.apply(REFLECTION_METHOD, &SettingValue::Text("probes".into())));
    assert!(off.apply(CONTACT_SHADOWS, &SettingValue::Bool(false)));
    let off = run(off);
    euc_verify_harness::bench::record("euc_lighting::bench_city_night_rain_competitive", "ms", &on);
    let (with, without) = (median(on.clone()), median(off));
    println!(
        "euc_lighting::bench_city_night_rain_competitive: {with:.3} ms with SSR and contact \
         shadows, {without:.3} ms without, {:.3} ms for the two",
        with - without
    );
    Ok(on)
}

#[test]
#[ignore = "a benchmark"]
fn bench_city_night_rain_competitive() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = city_night_rain_competitive() {
        println!("euc_lighting::bench_city_night_rain_competitive: not measured: {why}");
    }
}

/// The wet city at night with LGT-05's area lights: 32 floodlights and 64 signs (384 parts) on
/// top of the 200 street lights, at High and 1440p. The total is recorded; no budget row names
/// this bench, so it gives no verdict. The medians with and without the area lights, their
/// difference and the resolve's median are printed for a person to judge.
fn city_night_signs() -> Result<Vec<f64>, Unmeasurable> {
    let device = bench_device()?;
    let samples = euc_verify_harness::bench::sample_count();
    let settings = LightingSettings::for_tier(QualityTier::High);
    let run = |signs: bool| {
        let mut bench = LightingBench::city_night_wet(&device, settings, 2560, 1440, NIGHT_LAMPS)
            .expect("the benchmark scene builds on a real GPU");
        if signs {
            bench
                .add_signs_and_floodlights(&device, 32, 64)
                .expect("the signs build");
        }
        bench
            .measure_passes(&device, samples)
            .expect("the benchmark renders")
    };
    let with = run(true);
    let without = run(false);
    let total = |frames: &[Vec<(String, f64)>]| -> Vec<f64> {
        frames.iter().map(|f| sum_of(f, &[])).collect()
    };
    let samples = total(&with);
    euc_verify_harness::bench::record("euc_lighting::bench_city_night_signs", "ms", &samples);
    let resolve: Vec<f64> = with
        .iter()
        .map(|f| sum_of(f, &["lighting.resolve"]))
        .collect();
    let (a, b) = (median(samples.clone()), median(total(&without)));
    println!(
        "euc_lighting::bench_city_night_signs: {a:.3} ms with the signs and floodlights, \
         {b:.3} ms without, {:.3} ms for them; lighting.resolve {:.3} ms",
        a - b,
        median(resolve)
    );
    Ok(samples)
}

#[test]
#[ignore = "a benchmark"]
fn bench_city_night_signs() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = city_night_signs() {
        println!("euc_lighting::bench_city_night_signs: not measured: {why}");
    }
}

/// LGT-31's capture rows: the city day at High (1080p main view) with a 128² run-time capture
/// rendered every frame, all six faces, encoded to BC6H, and a baked capture with seven light
/// terms relit every frame; each frame's [`CaptureTimes`] on `device`.
fn capture_frames(device: &Device, samples: usize) -> Vec<CaptureTimes> {
    let settings = LightingSettings::for_tier(QualityTier::High);
    let mut bench = LightingBench::city(device, settings, 1920, 1080, DAY_LUX, 0)
        .expect("the benchmark scene builds");
    bench.add_runtime_capture().expect("the run-time capture");
    bench.add_relit_capture().expect("the relit capture");
    bench
        .measure_captures(device, samples)
        .expect("the benchmark renders")
}

/// One field of every frame's capture times.
fn column(frames: &[CaptureTimes], field: Field) -> Vec<f64> {
    frames.iter().filter_map(field).collect()
}

/// One field of a frame's capture times.
type Field = fn(&CaptureTimes) -> Option<f64>;

/// The capture rows' bench names and the field each records.
const CAPTURE_ROWS: [(&str, Field); 4] = [
    ("euc_lighting::bench_capture_face", |t| t.face),
    ("euc_lighting::bench_capture_prefilter", |t| t.prefilter),
    ("euc_lighting::bench_capture_encode", |t| t.encode),
    ("euc_lighting::bench_capture_relight", |t| t.relight),
];

/// The capture row `row` of [`CAPTURE_ROWS`], measured on a real GPU and recorded.
fn capture_row(row: usize) -> Result<Vec<f64>, Unmeasurable> {
    let device = bench_device()?;
    let frames = capture_frames(&device, euc_verify_harness::bench::sample_count());
    let (name, field) = CAPTURE_ROWS[row];
    let samples = column(&frames, field);
    euc_verify_harness::bench::record(name, "ms", &samples);
    Ok(samples)
}

fn capture_face() -> Result<Vec<f64>, Unmeasurable> {
    capture_row(0)
}

fn capture_prefilter() -> Result<Vec<f64>, Unmeasurable> {
    capture_row(1)
}

fn capture_encode() -> Result<Vec<f64>, Unmeasurable> {
    capture_row(2)
}

fn capture_relight() -> Result<Vec<f64>, Unmeasurable> {
    capture_row(3)
}

/// "Run-time capture face render (128², High)": one capture view's every pass.
#[test]
#[ignore = "a benchmark"]
fn bench_capture_face() {
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = capture_face() {
        println!("euc_lighting::bench_capture_face: not measured: {why}");
    }
}

/// "Capture prefilter (128², 256 samples)": the box pyramid and the GGX prefilter.
#[test]
#[ignore = "a benchmark"]
fn bench_capture_prefilter() {
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = capture_prefilter() {
        println!("euc_lighting::bench_capture_prefilter: not measured: {why}");
    }
}

/// "Capture BC6H encode (128², 8,190 blocks)": every mip of one capture.
#[test]
#[ignore = "a benchmark"]
fn bench_capture_encode() {
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = capture_encode() {
        println!("euc_lighting::bench_capture_encode: not measured: {why}");
    }
}

/// "Capture relight (128², 7 terms)": the sum of one capture's terms into its slot.
#[test]
#[ignore = "a benchmark"]
fn bench_capture_relight() {
    let _alone = euc_verify_harness::bench::exclusive();
    if let Err(why) = capture_relight() {
        println!("euc_lighting::bench_capture_relight: not measured: {why}");
    }
}

/// The capture rows' medians on any adapter with timestamps, software ones included, printed
/// and never recorded: how LGT-31's lavapipe samples in the build spec were taken, for a person
/// to replace with the `bench_capture_*` rows on the reference GPU.
#[test]
#[ignore = "prints capture timings on any adapter; records nothing"]
fn measure_capture_costs_on_any_adapter() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        println!("no adapter");
        return;
    };
    let frames = capture_frames(&device, euc_verify_harness::bench::sample_count());
    println!("adapter: {}", device.info().name);
    for (name, field) in CAPTURE_ROWS {
        let samples = column(&frames, field);
        println!(
            "{name}: median {:.4} ms over {} frames",
            median(samples.clone()),
            samples.len()
        );
    }
}

/// LGT-34: the BC6H encode of LGT-31's 128² run-time capture (every mip, 8,190 blocks) with
/// `r.gi.capture_bc6h_two_region` off and on, on any adapter with timestamps, printed and never
/// recorded: the cost of the two-region search against LGT-32's mode 11 encoder. The capture
/// alone, without LGT-31's relit capture, so each frame's encode is the run-time capture's.
#[test]
#[ignore = "prints the encode's timings on any adapter; records nothing"]
fn measure_capture_encode_two_region() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        println!("no adapter");
        return;
    };
    println!("adapter: {}", device.info().name);
    let samples = euc_verify_harness::bench::sample_count();
    let mut medians = [0.0; 2];
    for two_region in [false, true] {
        let mut settings = LightingSettings::for_tier(QualityTier::High);
        settings.capture_bc6h_two_region = two_region;
        let mut bench = LightingBench::city(&device, settings, 1920, 1080, DAY_LUX, 0)
            .expect("the benchmark scene builds");
        bench.add_runtime_capture().expect("the run-time capture");
        let frames = bench
            .measure_captures(&device, samples)
            .expect("the benchmark renders");
        let encode = column(&frames, |t| t.encode);
        medians[usize::from(two_region)] = median(encode.clone());
        println!(
            "capture encode, two-region {two_region}: median {:.4} ms over {} frames",
            median(encode.clone()),
            encode.len()
        );
    }
    println!(
        "two-region encode: {:.2}x mode 11's",
        medians[1] / medians[0].max(f64::MIN_POSITIVE)
    );
}

/// A benchmark body: its samples, or why this machine records none.
type Bench = fn() -> Result<Vec<f64>, Unmeasurable>;

#[test]
fn benchmarks_skip_cleanly_without_hardware() {
    let benches: [Bench; 8] = [
        city_day,
        city_night_rain,
        city_night_rain_competitive,
        city_night_signs,
        capture_face,
        capture_prefilter,
        capture_encode,
        capture_relight,
    ];
    for bench in benches {
        match Device::headless() {
            Err(_) => assert!(matches!(bench(), Err(Unmeasurable::NoAdapter(_)))),
            Ok(device) => match measurable(&device) {
                // This machine cannot measure: the benchmark says why and records nothing.
                Err(why) => assert_eq!(bench(), Err(why)),
                Ok(()) => {
                    let samples = bench().expect("a real GPU measures");
                    assert!(!samples.is_empty());
                    assert!(samples.iter().all(|ms| ms.is_finite() && *ms > 0.0));
                }
            },
        }
    }
}

#[test]
fn the_bench_scene_runs_headless() {
    // Any adapter, software ones included, renders the scene small; only the budget rows
    // need real hardware.
    let Some(device) = Device::headless_for_test() else {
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

#[test]
fn the_wet_night_bench_scene_runs_headless() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let settings = LightingSettings::for_tier(QualityTier::High);
    let mut bench = LightingBench::city_night_wet(&device, settings, 64, 64, 40).unwrap();
    let frames = bench.measure_passes(&device, 2).unwrap();
    if device.caps().timestamp_period_ns > 0.0 {
        assert!(!frames.is_empty());
        // SSR runs at High, so its passes are timed.
        assert!(
            frames[0]
                .iter()
                .any(|(name, _)| name.ends_with("/lighting.ssr")),
            "{:?}",
            frames[0]
        );
    } else {
        assert!(frames.is_empty());
    }
}

#[test]
fn the_signs_bench_scene_runs_headless() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let settings = LightingSettings::for_tier(QualityTier::High);
    let mut bench = LightingBench::city_night_wet(&device, settings, 64, 64, 40).unwrap();
    bench.add_signs_and_floodlights(&device, 32, 64).unwrap();
    let frames = bench.measure_passes(&device, 2).unwrap();
    if device.caps().timestamp_period_ns > 0.0 {
        assert!(!frames.is_empty());
    } else {
        assert!(frames.is_empty());
    }
}

#[test]
fn the_capture_bench_scene_runs_headless() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let settings = LightingSettings::for_tier(QualityTier::Medium);
    let mut bench = LightingBench::city(&device, settings, 64, 64, DAY_LUX, 0).unwrap();
    bench.add_runtime_capture().unwrap();
    bench.add_relit_capture().unwrap();
    let frames = bench.measure_captures(&device, 2).unwrap();
    if device.caps().timestamps && device.caps().timestamps_in_encoders {
        assert!(!frames.is_empty());
        let f = frames[0];
        assert!(f.prefilter.is_some() && f.relight.is_some(), "{f:?}");
        assert!(f.face.is_some_and(|ms| ms > 0.0), "{f:?}");
    }
}
