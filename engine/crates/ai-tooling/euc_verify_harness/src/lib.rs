//! Test conventions every crate shares (verification, `euc_verify_harness`).
//!
//! - [`euc_test`]: a `#[test]` with tags, an invariant id, a determinism check and a timeout.
//! - [`fixtures`]: a seeded synthetic world that is the same for a seed on every run.
//! - [`assert_within`]: a tolerance check whose failure message is one line of JSON.
//! - [`bench`](mod@bench): benchmarks whose samples the perf gate compares with baselines.
//! - [`scratch_dir`]: a fresh folder per test that no other test shares, removed on drop.
//!
//! ```ignore
//! use euc_verify_harness::euc_test;
//!
//! #[euc_test(tags = ["storage"], invariant = "ECS-INV-3", deterministic, timeout_ms = 2000)]
//! fn entity_generation_never_reused() -> u64 {
//!     // A deterministic test returns a summary; it runs twice and both must be equal.
//!     42
//! }
//! ```
//!
//! With `EUC_VERIFY_TEST_LOG=<file>` set, each `#[euc_test]` appends one JSON line to that file:
//! its name, tags, invariant, options, time and outcome. The gate runner sets it to link tests
//! to the invariants they check.
//!
//! This crate is a dev-dependency of any crate at any layer (VER-D1), so it stays small: the
//! macro is written on `proc_macro` alone, and the fixtures are a default feature that crates
//! below the ECS turn off.

#![forbid(unsafe_code)]

use std::fmt::Debug;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use euc_verify_harness_macros::euc_test;
pub use scratch::{scratch_dir, scratch_dir_in, ScratchDir};

pub mod bench;
#[cfg(feature = "fixtures")]
pub mod fixtures;
pub mod fuzz;
pub mod hidden;
pub mod scratch;

/// The environment variable naming the file test records are appended to.
pub const TEST_LOG_ENV: &str = "EUC_VERIFY_TEST_LOG";

/// What `#[euc_test]` knows about a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestMeta {
    /// `module::path::test_name`.
    pub name: &'static str,
    pub tags: &'static [&'static str],
    /// The spec invariant the test checks, such as `ECS-INV-3`.
    pub invariant: Option<&'static str>,
    /// The body runs twice and both results must be equal.
    pub deterministic: bool,
    /// The body fails when one run takes longer than this.
    pub timeout_ms: Option<u64>,
}

/// Runs a `#[euc_test]` body once, checks its timeout and records it.
pub fn run_test<T>(meta: &TestMeta, body: impl FnOnce() -> T) -> T {
    run_test_logged(meta, test_log(), body)
}

/// [`run_test`], writing the test's line to `log` instead of the file [`TEST_LOG_ENV`] names,
/// so a test of the log needs no write to the process environment.
pub fn run_test_logged<T>(meta: &TestMeta, log: Option<PathBuf>, body: impl FnOnce() -> T) -> T {
    let _running = running(meta);
    let mut record = Record::start(meta, log);
    let started = Instant::now();
    let out = body();
    let elapsed = started.elapsed();
    check_timeout(meta, elapsed);
    record.finish(elapsed);
    out
}

/// Runs a `#[euc_test(deterministic)]` body twice, checks both results are equal and each run
/// meets its timeout, and records it.
pub fn run_deterministic<T: PartialEq + Debug>(meta: &TestMeta, body: impl Fn() -> T) -> T {
    let _running = running(meta);
    let mut record = Record::start(meta, test_log());
    let started = Instant::now();
    let first = body();
    check_timeout(meta, started.elapsed());
    let again = Instant::now();
    let second = body();
    check_timeout(meta, again.elapsed());
    if first != second {
        panic!(
            "euc_verify: {{\"check\":\"deterministic\",\"test\":{},\"first\":{},\"second\":{}}}",
            json_string(meta.name),
            json_string(&short_debug(&first)),
            json_string(&short_debug(&second)),
        );
    }
    record.finish(started.elapsed());
    first
}

/// Records the test as running while its body runs, so a fatal signal names it (VER-59).
#[cfg(feature = "watch")]
fn running(meta: &TestMeta) -> euc_platform::running_test::RunningTest {
    euc_platform::running_test::enter(meta.name)
}

/// Without `watch` nothing is recorded: a guard with nothing to clear.
#[cfg(not(feature = "watch"))]
struct NotRecorded;

#[cfg(not(feature = "watch"))]
fn running(_: &TestMeta) -> NotRecorded {
    NotRecorded
}

fn check_timeout(meta: &TestMeta, elapsed: Duration) {
    if let Some(limit) = meta.timeout_ms {
        let ms = elapsed.as_millis();
        if ms > u128::from(limit) {
            panic!(
                "euc_verify: {{\"check\":\"timeout\",\"test\":{},\"elapsed_ms\":{ms},\"timeout_ms\":{limit}}}",
                json_string(meta.name),
            );
        }
    }
}

/// Fails unless `actual` is within `tolerance` of `expected`. The message is one line of JSON
/// after `euc_verify: `, so a gate can turn it into a finding with the numbers.
#[track_caller]
pub fn assert_within(what: &str, actual: f64, expected: f64, tolerance: f64) {
    let ok = (actual - expected).abs() <= tolerance;
    if !ok {
        panic!(
            "euc_verify: {{\"check\":\"within\",\"what\":{},\"actual\":{},\"expected\":{},\"tolerance\":{}}}",
            json_string(what),
            json_number(actual),
            json_number(expected),
            json_number(tolerance),
        );
    }
}

/// The file [`TEST_LOG_ENV`] names, if it is set.
fn test_log() -> Option<PathBuf> {
    std::env::var_os(TEST_LOG_ENV).map(PathBuf::from)
}

/// Writes the test's line to its log, when it has one, when it ends: as a pass or, while
/// unwinding from a panic, as a fail.
struct Record<'a> {
    meta: &'a TestMeta,
    log: Option<PathBuf>,
    started: Instant,
    elapsed: Option<Duration>,
}

impl<'a> Record<'a> {
    fn start(meta: &'a TestMeta, log: Option<PathBuf>) -> Self {
        Self {
            meta,
            log,
            started: Instant::now(),
            elapsed: None,
        }
    }

    fn finish(&mut self, elapsed: Duration) {
        self.elapsed = Some(elapsed);
    }
}

impl Drop for Record<'_> {
    fn drop(&mut self) {
        let Some(path) = &self.log else {
            return;
        };
        let outcome = if std::thread::panicking() || self.elapsed.is_none() {
            "fail"
        } else {
            "pass"
        };
        let elapsed = self.elapsed.unwrap_or_else(|| self.started.elapsed());
        let line = record_line(self.meta, elapsed, outcome);
        // A test log that cannot be written must not fail the test it describes.
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

fn record_line(meta: &TestMeta, elapsed: Duration, outcome: &str) -> String {
    let tags: Vec<String> = meta.tags.iter().map(|tag| json_string(tag)).collect();
    let invariant = meta
        .invariant
        .map(json_string)
        .unwrap_or_else(|| "null".into());
    let timeout = meta
        .timeout_ms
        .map(|ms| ms.to_string())
        .unwrap_or_else(|| "null".into());
    format!(
        "{{\"test\":{},\"tags\":[{}],\"invariant\":{invariant},\"deterministic\":{},\"timeout_ms\":{timeout},\"elapsed_ms\":{},\"outcome\":\"{outcome}\"}}\n",
        json_string(meta.name),
        tags.join(","),
        meta.deterministic,
        elapsed.as_millis(),
    )
}

fn short_debug<T: Debug>(value: &T) -> String {
    let text = format!("{value:?}");
    if text.chars().count() > 400 {
        let cut: String = text.chars().take(400).collect();
        format!("{cut}...")
    } else {
        text
    }
}

fn json_number(value: f64) -> String {
    if value.is_finite() {
        value.to_string()
    } else {
        json_string(&value.to_string())
    }
}

/// `text` as a JSON string literal.
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const META: TestMeta = TestMeta {
        name: "crate::t",
        tags: &["a", "b\"c"],
        invariant: Some("X-1"),
        deterministic: true,
        timeout_ms: Some(5),
    };

    #[test]
    fn record_lines_are_json() {
        let line = record_line(&META, Duration::from_millis(3), "pass");
        assert_eq!(
            line,
            "{\"test\":\"crate::t\",\"tags\":[\"a\",\"b\\\"c\"],\"invariant\":\"X-1\",\"deterministic\":true,\"timeout_ms\":5,\"elapsed_ms\":3,\"outcome\":\"pass\"}\n"
        );
    }

    #[test]
    #[should_panic(expected = "\"check\":\"timeout\"")]
    fn a_slow_body_fails_its_timeout() {
        run_test(&META, || std::thread::sleep(Duration::from_millis(20)));
    }

    #[test]
    #[should_panic(expected = "\"check\":\"deterministic\"")]
    fn two_different_results_fail_a_deterministic_test() {
        let calls = std::sync::atomic::AtomicU32::new(0);
        let meta = TestMeta {
            timeout_ms: None,
            ..META
        };
        run_deterministic(&meta, || {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        });
    }

    #[test]
    fn json_strings_escape_quotes_slashes_and_control_characters() {
        assert_eq!(json_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(json_string("\n\r\t"), "\"\\n\\r\\t\"");
        assert_eq!(json_string("\u{1}\u{1f} é"), "\"\\u0001\\u001f é\"");
        assert_eq!(json_number(1.5), "1.5");
        assert_eq!(json_number(f64::INFINITY), "\"inf\"");
        assert_eq!(json_number(f64::NAN), "\"NaN\"");
    }

    #[test]
    fn long_debug_values_are_cut_at_400_characters() {
        assert_eq!(
            short_debug(&"x".repeat(398)),
            format!("\"{}\"", "x".repeat(398))
        );
        let long = short_debug(&"x".repeat(399));
        assert_eq!(long, format!("\"{}...", "x".repeat(399)));
        assert_eq!(long.chars().count(), 403);
    }

    #[test]
    fn a_record_without_a_finish_or_in_a_panic_is_a_fail() {
        let dir = crate::scratch_dir("record_outcomes");
        let log = dir.join("t.jsonl");
        let meta = TestMeta {
            timeout_ms: None,
            ..META
        };
        assert_eq!(run_test_logged(&meta, Some(log.clone()), || 1), 1);
        let panicked = std::panic::catch_unwind(|| {
            run_test_logged(&meta, Some(log.clone()), || panic!("a failing test"))
        });
        assert!(panicked.is_err());
        drop(Record::start(&meta, Some(log.clone())));
        let text = std::fs::read_to_string(&log).unwrap();
        let outcomes: Vec<&str> = text
            .lines()
            .map(|l| l.rsplit("\"outcome\":").next().unwrap())
            .collect();
        assert_eq!(outcomes, ["\"pass\"}", "\"fail\"}", "\"fail\"}"]);
        // A log that cannot be opened does not fail the test.
        assert_eq!(
            run_test_logged(&meta, Some(dir.path().to_path_buf()), || 2),
            2
        );
        assert_eq!(run_test_logged(&meta, None, || 3), 3);
    }

    #[test]
    fn the_timeout_is_a_limit_not_a_target() {
        let meta = TestMeta {
            timeout_ms: Some(50),
            ..META
        };
        check_timeout(&meta, Duration::from_millis(50));
        check_timeout(
            &TestMeta {
                timeout_ms: None,
                ..META
            },
            Duration::from_secs(60),
        );
        assert!(
            std::panic::catch_unwind(|| check_timeout(&meta, Duration::from_millis(51))).is_err()
        );
        // Each of a deterministic test's runs is held to it.
        let calls = std::sync::atomic::AtomicU32::new(0);
        let second_slow = std::panic::catch_unwind(|| {
            run_deterministic(&meta, || {
                if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                    std::thread::sleep(Duration::from_millis(80));
                }
            })
        });
        assert!(second_slow.is_err(), "the second run was over its time");
        let calls = std::sync::atomic::AtomicU32::new(0);
        let first_slow = std::panic::catch_unwind(|| {
            run_deterministic(&meta, || {
                if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    std::thread::sleep(Duration::from_millis(80));
                }
            })
        });
        assert!(first_slow.is_err(), "the first run was over its time");
        assert_eq!(run_deterministic(&meta, || 9), 9);
    }

    #[test]
    fn a_value_inside_its_tolerance_passes() {
        assert_within("speed", 1.5, 1.0, 0.5);
        assert_within("speed", 0.5, 1.0, 0.5);
        assert!(std::panic::catch_unwind(|| assert_within("speed", 0.4, 1.0, 0.5)).is_err());
    }

    #[test]
    #[should_panic(expected = "\"what\":\"speed\",\"actual\":2,\"expected\":1")]
    fn assert_within_reports_the_numbers() {
        assert_within("speed", 2.0, 1.0, 0.5);
    }
}
