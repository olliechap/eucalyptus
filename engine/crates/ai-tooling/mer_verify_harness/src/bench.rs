//! Benchmarks the perf gate reads: time a closure a number of times and record the samples.
//!
//! A benchmark is an ignored test named `bench_*` that calls [`measure`] (or [`record`] with
//! samples it took itself). With `MER_VERIFY_BENCH_LOG=<file>` set, as the perf gate sets it,
//! each call appends one JSON line `{"bench", "unit", "samples"}` to that file; the gate
//! compares them with `verify/baselines/` and the module's hard limit. The sample count is
//! `MER_VERIFY_PERF_SAMPLES` when set (the gate passes `verify.perf_samples`), else 15.
//!
//! ```ignore
//! #[test]
//! #[ignore = "a benchmark"]
//! fn bench_spawn_batch() {
//!     mer_verify_harness::bench::measure(
//!         concat!(env!("CARGO_PKG_NAME"), "::bench_spawn_batch"),
//!         || spawn_100k(),
//!     );
//! }
//! ```

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Instant;

use crate::json_string;

/// The file samples are appended to.
pub const BENCH_LOG_ENV: &str = "MER_VERIFY_BENCH_LOG";
/// The number of samples to take.
pub const PERF_SAMPLES_ENV: &str = "MER_VERIFY_PERF_SAMPLES";
/// Samples per benchmark when the gate does not say.
pub const DEFAULT_SAMPLES: usize = 15;

/// The samples to take: `MER_VERIFY_PERF_SAMPLES`, else [`DEFAULT_SAMPLES`].
pub fn sample_count() -> usize {
    std::env::var(PERF_SAMPLES_ENV)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .filter(|n: &usize| *n > 0)
        .unwrap_or(DEFAULT_SAMPLES)
}

/// Runs `body` once to warm up, then [`sample_count`] times, recording each run's wall time in
/// milliseconds under `bench` (`crate::bench_name`). Returns the samples.
pub fn measure<T>(bench: &str, mut body: impl FnMut() -> T) -> Vec<f64> {
    std::hint::black_box(body());
    let samples: Vec<f64> = (0..sample_count())
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(body());
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    record(bench, "ms", &samples);
    samples
}

/// Appends `samples` of `bench`, in `unit` (`ns`, `µs`, `ms`, `s`, `B`, `MB`, ...), to the
/// bench log when one is set. Also prints the median for people.
pub fn record(bench: &str, unit: &str, samples: &[f64]) {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    if let Some(median) = sorted.get(sorted.len() / 2) {
        println!(
            "{bench}: median {median:.4} {unit} over {} samples",
            samples.len()
        );
    }
    let Some(path) = std::env::var_os(BENCH_LOG_ENV) else {
        return;
    };
    let values: Vec<String> = samples
        .iter()
        .map(|v| {
            if v.is_finite() {
                format!("{v}")
            } else {
                "null".into()
            }
        })
        .collect();
    let line = format!(
        "{{\"bench\":{},\"unit\":{},\"samples\":[{}]}}\n",
        json_string(bench),
        json_string(unit),
        values.join(",")
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_takes_the_configured_samples() {
        let samples = measure("mer_verify_harness::bench_noop", || 1 + 1);
        assert_eq!(samples.len(), sample_count());
        assert!(samples.iter().all(|s| *s >= 0.0));
    }
}
