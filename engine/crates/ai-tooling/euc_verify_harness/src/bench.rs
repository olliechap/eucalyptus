//! Benchmarks the perf gate reads: time a closure a number of times and record the samples.
//!
//! A benchmark is an ignored test named `bench_*` that calls [`measure`] (or [`record`] with
//! samples it took itself). With `EUC_VERIFY_BENCH_LOG=<file>` set, as the perf gate sets it,
//! each call appends one JSON line `{"bench", "unit", "samples"}` to that file; the gate
//! compares them with `verify/baselines/` and the module's hard limit. The sample count is
//! `EUC_VERIFY_PERF_SAMPLES` when set (the gate passes `verify.perf_samples`), else 15.
//!
//! ```ignore
//! #[test]
//! #[ignore = "a benchmark"]
//! fn bench_spawn_batch() {
//!     euc_verify_harness::bench::measure(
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
pub const BENCH_LOG_ENV: &str = "EUC_VERIFY_BENCH_LOG";
/// The number of samples to take.
pub const PERF_SAMPLES_ENV: &str = "EUC_VERIFY_PERF_SAMPLES";
/// Samples per benchmark when the gate does not say.
pub const DEFAULT_SAMPLES: usize = 15;

/// The samples to take: `EUC_VERIFY_PERF_SAMPLES`, else [`DEFAULT_SAMPLES`].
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

/// Rounds of the calibration loop's fixed work.
pub const CALIBRATION_ROUNDS: u64 = 20_000_000;
/// Times the calibration loop runs; [`calibrate`] reports the fastest and the median.
pub const CALIBRATION_RUNS: usize = 5;

/// A fixed pure-CPU loop: [`CALIBRATION_ROUNDS`] rounds of a 64-bit xorshift and a dependent
/// multiply-add, no memory traffic, no allocation and no system calls, so its time tracks the
/// core's speed and how busy the host is. Runs it [`CALIBRATION_RUNS`] times and returns the
/// fastest and the median run in milliseconds.
pub fn calibrate() -> (f64, f64) {
    let mut runs: Vec<f64> = (0..CALIBRATION_RUNS)
        .map(|_| {
            let started = Instant::now();
            let mut x = std::hint::black_box(0x9e37_79b9_7f4a_7c15u64);
            let mut acc = 0u64;
            for _ in 0..CALIBRATION_ROUNDS {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                acc = acc.wrapping_mul(0x2545_f491_4f6c_dd1d).wrapping_add(x);
            }
            std::hint::black_box(acc);
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    (runs[0], runs[runs.len() / 2])
}

/// The CPU's model line from `/proc/cpuinfo` (Linux and Android), else `unknown`.
pub fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".into())
}

/// The header a bench log that backs a budget claim starts with: the CPU model line, the core
/// count and the calibration loop's result, measured now, just before the bench. A budget
/// figure without it is not evidence (TRAN-23's measurement ruling).
pub fn host_header() -> String {
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    let (fastest, median) = calibrate();
    format!(
        "host: cpu {}; {cores} cores; calibration {fastest:.1} ms fastest, {median:.1} ms median \
         of {CALIBRATION_RUNS} runs ({CALIBRATION_ROUNDS} rounds)",
        cpu_model()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_takes_the_configured_samples() {
        let samples = measure("euc_verify_harness::bench_noop", || 1 + 1);
        assert_eq!(samples.len(), sample_count());
        assert!(samples.iter().all(|s| *s >= 0.0));
    }

    #[test]
    fn the_host_header_names_the_cpu_cores_and_calibration() {
        let header = host_header();
        assert!(header.starts_with("host: cpu "), "{header}");
        assert!(header.contains(" cores; calibration "), "{header}");
        let ms: Vec<f64> = header
            .split_whitespace()
            .zip(header.split_whitespace().skip(1))
            .filter(|(_, unit)| *unit == "ms")
            .map(|(v, _)| v.parse().unwrap())
            .collect();
        assert!(ms.len() == 2 && ms[0] > 0.0 && ms[0] <= ms[1], "{header}");
    }
}
