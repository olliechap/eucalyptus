//! Benchmarks the perf gate reads: time a closure a number of times and record the samples.
//!
//! A benchmark is an ignored test named `bench_*` (or `measure_*`) that first takes
//! [`exclusive`], then calls [`measure`] (or [`record`] with samples it took itself). The
//! guard is process-wide and covers the whole bench, set-up and helper threads included, so two
//! benches in one test binary never run at once even when the binary runs its tests in
//! parallel; [`record`] panics on a thread that does not hold it, so a bench cannot forget it
//! (VER-26). With `EUC_VERIFY_BENCH_LOG=<file>` set, as the perf gate sets it,
//! each call appends one JSON line `{"bench", "unit", "samples"}` to that file; the gate
//! compares them with `verify/baselines/` and the module's hard limit. The sample count is
//! `EUC_VERIFY_PERF_SAMPLES` when set (the gate passes `verify.perf_samples`), else 15.
//!
//! ```ignore
//! #[test]
//! #[ignore = "a benchmark"]
//! fn bench_spawn_batch() {
//!     let _alone = euc_verify_harness::bench::exclusive();
//!     euc_verify_harness::bench::measure(
//!         concat!(env!("CARGO_PKG_NAME"), "::bench_spawn_batch"),
//!         || spawn_100k(),
//!     );
//! }
//! ```

use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::json_string;

/// The file samples are appended to.
pub const BENCH_LOG_ENV: &str = "EUC_VERIFY_BENCH_LOG";
/// The number of samples to take.
pub const PERF_SAMPLES_ENV: &str = "EUC_VERIFY_PERF_SAMPLES";
/// Samples per benchmark when the gate does not say.
pub const DEFAULT_SAMPLES: usize = 15;

/// The lock every bench in a process takes for its whole run.
static EXCLUSIVE: Mutex<()> = Mutex::new(());

thread_local! {
    /// How many [`Exclusive`] guards this thread holds: the first takes the lock, the rest
    /// only count, so a bench may call a helper that takes it again.
    static HELD: Cell<u32> = const { Cell::new(0) };
}

/// A bench's hold on the process: no other bench in this process runs until it drops.
#[must_use = "a bench holds the guard for its whole body"]
pub struct Exclusive {
    _lock: Option<MutexGuard<'static, ()>>,
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        HELD.with(|held| held.set(held.get() - 1));
    }
}

/// Takes the process-wide bench lock, waiting for any other bench to finish. Every `bench_*`
/// and `measure_*` test takes it first and holds it to its end. A bench that panicked under
/// it does not poison it for the rest.
pub fn exclusive() -> Exclusive {
    let nested = HELD.with(|held| held.get() > 0);
    let lock = (!nested).then(|| EXCLUSIVE.lock().unwrap_or_else(PoisonError::into_inner));
    HELD.with(|held| held.set(held.get() + 1));
    Exclusive { _lock: lock }
}

/// Whether this thread holds [`exclusive`].
pub fn is_exclusive() -> bool {
    HELD.with(|held| held.get() > 0)
}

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
    assert!(
        is_exclusive(),
        "{bench} recorded without holding euc_verify_harness::bench::exclusive(): take it first, \
         for the whole bench"
    );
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

/// The CPU's family, model and stepping from `/proc/cpuinfo`, as `family 6 model 85 stepping
/// 7`, else `unknown`. A cloud host's model line ("Intel(R) Xeon(R) Processor @ 2.10GHz") does
/// not name the microarchitecture; these numbers do (VER-15).
pub fn cpu_signature() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| signature_of(&info))
        .unwrap_or_else(|| "unknown".into())
}

/// The first processor's family, model and stepping in `/proc/cpuinfo` text.
fn signature_of(info: &str) -> Option<String> {
    let field = |key: &str| {
        info.lines()
            .take_while(|l| !l.trim().is_empty())
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    Some(format!(
        "family {} model {} stepping {}",
        field("cpu family")?,
        field("model")?,
        field("stepping")?
    ))
}

/// The share of CPU time the hypervisor gave other guests while a bench ran, read from the
/// first line of `/proc/stat` when it starts and when it ends (VER-15). A run whose steal is
/// high measured the host, not the code (TRAN-23's measurement ruling).
#[derive(Clone, Copy, Debug)]
pub struct StealMeter {
    start: Option<(u64, u64)>,
}

impl StealMeter {
    /// Reads the counters now.
    pub fn start() -> Self {
        Self {
            start: read_cpu_times(),
        }
    }

    /// Steal since [`start`](Self::start) as a percentage of all CPU time, or `None` where
    /// `/proc/stat` cannot be read or no time passed.
    pub fn percent(&self) -> Option<f64> {
        steal_between(self.start?, read_cpu_times()?)
    }

    /// `steal 0.4%`, or `steal n/a`.
    pub fn report(&self) -> String {
        match self.percent() {
            Some(p) => format!("steal {p:.1}%"),
            None => "steal n/a".into(),
        }
    }
}

/// (total, steal) jiffies from `/proc/stat`'s first line.
fn read_cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    cpu_times_of(stat.lines().next()?)
}

/// (total, steal) from a `cpu  user nice system idle iowait irq softirq steal …` line. Guest
/// time is already counted in user and nice, so the total is the first eight fields.
fn cpu_times_of(line: &str) -> Option<(u64, u64)> {
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = fields
        .take(8)
        .map(|f| f.parse().ok())
        .collect::<Option<_>>()?;
    (values.len() == 8).then(|| (values.iter().sum(), values[7]))
}

fn steal_between(start: (u64, u64), end: (u64, u64)) -> Option<f64> {
    let total = end.0.checked_sub(start.0)?;
    let steal = end.1.checked_sub(start.1)?;
    (total > 0).then(|| (steal as f64 / total as f64 * 100.0).min(100.0))
}

/// The header a bench log that backs a budget claim starts with: the CPU model line, its
/// family, model and stepping, the core count and the calibration loop's result, measured now,
/// just before the bench. A budget figure without it is not evidence (TRAN-23's measurement
/// ruling). Steal over the bench comes from a [`StealMeter`].
pub fn host_header() -> String {
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    let (fastest, median) = calibrate();
    format!(
        "host: cpu {} ({}); {cores} cores; calibration {fastest:.1} ms fastest, {median:.1} ms \
         median of {CALIBRATION_RUNS} runs ({CALIBRATION_ROUNDS} rounds)",
        cpu_model(),
        cpu_signature()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_takes_the_configured_samples() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = exclusive();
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

    #[test]
    fn the_header_names_family_model_and_stepping_on_linux() {
        let header = host_header();
        if cfg!(target_os = "linux") && cpu_signature() != "unknown" {
            assert!(
                header.contains("family ") && header.contains(" stepping "),
                "{header}"
            );
        } else {
            assert!(header.contains("(unknown)"), "{header}");
        }
        let info = "processor\t: 0\nvendor_id\t: GenuineIntel\ncpu family\t: 6\nmodel\t\t: 85\n\
                    model name\t: Intel(R) Xeon(R) Processor @ 2.10GHz\nstepping\t: 7\n\n\
                    processor\t: 1\ncpu family\t: 9\n";
        assert_eq!(signature_of(info).unwrap(), "family 6 model 85 stepping 7");
        assert_eq!(signature_of("model name\t: x\n"), None);
    }

    #[test]
    fn steal_over_a_busy_loop_is_a_share() {
        assert_eq!(cpu_times_of("cpu  10 0 5 80 1 0 0 4 0 0"), Some((100, 4)));
        assert_eq!(cpu_times_of("cpu0 1 2 3 4 5 6 7 8"), None);
        assert_eq!(cpu_times_of("cpu  1 2 3"), None);
        assert_eq!(steal_between((100, 4), (200, 9)), Some(5.0));
        assert_eq!(steal_between((100, 4), (100, 4)), None);
        let meter = StealMeter::start();
        let mut x = std::hint::black_box(1u64);
        let started = Instant::now();
        while started.elapsed().as_millis() < 50 {
            x = std::hint::black_box(x.wrapping_mul(3).wrapping_add(1));
        }
        let report = meter.report();
        match meter.percent() {
            Some(p) => assert!((0.0..=100.0).contains(&p), "{report}"),
            None => assert_eq!(report, "steal n/a"),
        }
    }
}
