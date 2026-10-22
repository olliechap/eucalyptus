//! Diagnostics: tracing, a Tracy client, metrics, budgets, debug draw, and crash capture.
//!
//! Tracy types stay inside this crate. Callers see job names, `trace.json`, and plain values.
//! GPU captures and minidumps are not in this tree. The arcade overlay needs the game.

#![forbid(unsafe_code)]

mod adapters;
mod capture;
mod crash;
mod kernel;
mod registry;

use std::collections::BTreeMap;
use std::sync::Mutex;

use euc_math::Vec3;
use euc_memory::MemTag;

pub use adapters::{
    apply_cvars, publish_alloc, publish_math, publish_memory, MemorySetters, MATH_METRICS,
    MEM_METRICS,
};
pub use capture::{log_capture, CapturedRecord, LogCapture};
pub use crash::{
    by_session, crash_dir, find_crash_reports, set_crash_identity, CrashKind, CrashReport,
};
pub use kernel::{publish_latency, TracyProfiler, LATENCY_METRICS};
pub use registry::{
    is_valid_metric_name, MetricDesc, MetricError, MetricKind, MetricRegistry, MetricRow,
    MAX_METRICS,
};

static INSTALLED: Mutex<bool> = Mutex::new(false);

/// Installs the process-wide `tracing` subscriber once: the developer log on stderr at `INFO`,
/// and the structured capture that [`log_capture`] reads.
pub fn init_tracing() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::Layer;

    let mut installed = INSTALLED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *installed {
        return;
    }
    let console = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_writer(std::io::stderr)
        .with_filter(tracing_subscriber::filter::LevelFilter::INFO);
    let _ = tracing_subscriber::registry()
        .with(console)
        .with(capture::layer())
        .try_init();
    *installed = true;
}

#[derive(Default)]
pub struct Metrics {
    counters: Mutex<BTreeMap<&'static str, u64>>,
    gauges: Mutex<BTreeMap<&'static str, i64>>,
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn inc(&self, name: &'static str, by: u64) {
        let mut counters = self.counters.lock().expect("metrics");
        *counters.entry(name).or_insert(0) += by;
    }

    pub fn get(&self, name: &str) -> u64 {
        self.counters
            .lock()
            .expect("metrics")
            .get(name)
            .copied()
            .unwrap_or(0)
    }

    pub fn set_gauge(&self, name: &'static str, value: i64) {
        self.gauges.lock().expect("metrics").insert(name, value);
    }

    pub fn gauge(&self, name: &str) -> i64 {
        self.gauges
            .lock()
            .expect("metrics")
            .get(name)
            .copied()
            .unwrap_or(0)
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LogRecord {
    pub level: LogLevel,
    pub message: String,
}

pub struct LogRing {
    cap: usize,
    items: std::collections::VecDeque<LogRecord>,
}

impl LogRing {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            items: std::collections::VecDeque::new(),
        }
    }

    pub fn push(&mut self, level: LogLevel, message: impl Into<String>) {
        if self.items.len() >= self.cap {
            if let Some(index) = self
                .items
                .iter()
                .position(|item| item.level == LogLevel::Debug)
            {
                self.items.remove(index);
            } else {
                self.items.pop_front();
            }
        }
        self.items.push_back(LogRecord {
            level,
            message: message.into(),
        });
    }

    pub fn records(&self) -> impl Iterator<Item = &LogRecord> {
        self.items.iter()
    }
}

#[derive(Clone, Debug)]
pub struct Histogram {
    bounds: [f64; 4],
    counts: [u64; 5],
}

impl Histogram {
    pub fn new() -> Self {
        Self {
            bounds: [1.0, 4.0, 16.0, 64.0],
            counts: [0; 5],
        }
    }

    pub fn record(&mut self, value: f64) {
        let index = self
            .bounds
            .iter()
            .position(|bound| value < *bound)
            .unwrap_or(self.counts.len() - 1);
        self.counts[index] = self.counts[index].saturating_add(1);
    }

    pub fn count(&self) -> u64 {
        self.counts.iter().copied().sum()
    }
}

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetStatus {
    Within,
    Over,
}

#[derive(Clone, Debug)]
pub struct BudgetMonitor {
    pub name: &'static str,
    pub limit: f64,
    pub value: f64,
    pub tag: MemTag,
}

impl BudgetMonitor {
    pub fn status(&self) -> BudgetStatus {
        if self.value > self.limit {
            BudgetStatus::Over
        } else {
            BudgetStatus::Within
        }
    }

    pub fn assert_clean(&self) -> Result<(), String> {
        if self.status() == BudgetStatus::Over {
            Err(format!("{} is over its budget", self.name))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetStreak {
    pub over: u32,
}

impl BudgetStreak {
    pub fn observe(&mut self, monitor: &BudgetMonitor) {
        if monitor.status() == BudgetStatus::Over {
            self.over = self.over.saturating_add(1);
        } else {
            self.over = 0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebugLine {
    pub a: Vec3,
    pub b: Vec3,
}

#[derive(Default)]
pub struct DebugDraw {
    lines: Vec<DebugLine>,
}

impl DebugDraw {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn line(&mut self, a: Vec3, b: Vec3) {
        self.lines.push(DebugLine { a, b });
    }

    pub fn lines(&self) -> &[DebugLine] {
        &self.lines
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

#[derive(Default)]
pub struct CrashCapture {
    last: Mutex<Option<String>>,
}

impl CrashCapture {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn note(&self, message: impl Into<String>) {
        *self.last.lock().expect("crash note") = Some(message.into());
    }

    pub fn last(&self) -> Option<String> {
        self.last.lock().expect("crash note").clone()
    }

    /// Writes the last note as a panic report into `dir` and returns the report's path.
    pub fn write_report(
        &self,
        dir: &std::path::Path,
        symbols: &[&str],
    ) -> std::io::Result<std::path::PathBuf> {
        let message = self.last().unwrap_or_else(|| "no note".to_string());
        write_crash_report(dir, &message, symbols)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneSample {
    pub name: &'static str,
    pub nanos: u128,
}

#[derive(Default)]
pub struct ZoneLog {
    samples: Mutex<Vec<ZoneSample>>,
}

pub struct ZoneGuard<'a> {
    name: &'static str,
    start: std::time::Instant,
    log: &'a ZoneLog,
}

impl ZoneLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(&self, name: &'static str) -> ZoneGuard<'_> {
        ZoneGuard {
            name,
            start: std::time::Instant::now(),
            log: self,
        }
    }

    pub fn samples(&self) -> Vec<ZoneSample> {
        self.samples.lock().expect("zones").clone()
    }
}

impl Drop for ZoneGuard<'_> {
    fn drop(&mut self) {
        let nanos = self.start.elapsed().as_nanos();
        self.log.samples.lock().expect("zones").push(ZoneSample {
            name: self.name,
            nanos,
        });
    }
}

/// Writes a panic [`CrashReport`] from this process and thread into `dir` (usually
/// [`crash_dir`]) with the frames the caller captured, and returns its path. It does not upload
/// anything and it does not compute a crash rate.
pub fn write_crash_report(
    dir: &std::path::Path,
    message: &str,
    symbols: &[&str],
) -> std::io::Result<std::path::PathBuf> {
    let frames = symbols.iter().map(|s| s.to_string()).collect();
    CrashReport::new(CrashKind::Panic, message, frames).write(dir)
}

/// Copy a crash tail into `dst` with no allocation.
/// The copy stops at 32 KiB, which is the tail cap.
pub fn copy_crash_tail(src: &[u8], dst: &mut [u8]) -> usize {
    let n = src.len().min(dst.len()).min(32 * 1024);
    dst[..n].copy_from_slice(&src[..n]);
    n
}

/// What one profiled job costs, in nanoseconds: the mean of `samples` empty jobs run through
/// [`TracyProfiler::job`].
pub fn frame_tax_ns(samples: u32) -> u128 {
    let hooks = TracyProfiler::new();
    let start = std::time::Instant::now();
    let samples = samples.max(1);
    for _ in 0..samples {
        hooks.job("euc.frame", || {});
    }
    start.elapsed().as_nanos() / u128::from(samples)
}

/// Failed checks kept for inspection. Older failures are dropped past this many.
const MAX_CHECK_FAILURES: usize = 256;

static CHECKS: Mutex<std::collections::VecDeque<&'static str>> =
    Mutex::new(std::collections::VecDeque::new());

pub fn record_check_failure(message: &'static str) {
    let mut checks = CHECKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if checks.len() == MAX_CHECK_FAILURES {
        checks.pop_front();
    }
    checks.push_back(message);
}

/// The most recent failed checks, oldest first.
pub fn check_failures() -> Vec<&'static str> {
    let checks = CHECKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    checks.iter().copied().collect()
}

#[macro_export]
macro_rules! profile_scope {
    ($zones:expr, $name:literal) => {
        let _euc_zone = $zones.begin($name);
    };
}

#[macro_export]
macro_rules! euc_check {
    ($cond:expr) => {{
        if $cond {
            true
        } else {
            $crate::record_check_failure(stringify!($cond));
            false
        }
    }};
}

#[macro_export]
macro_rules! euc_invariant {
    ($cond:expr) => {{
        if $cond {
            true
        } else {
            $crate::record_check_failure(concat!("invariant ", stringify!($cond)));
            false
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_and_budgets() {
        let metrics = Metrics::new();
        metrics.inc("euc.editor.prompts", 1);
        metrics.inc("euc.editor.prompts", 2);
        assert_eq!(metrics.get("euc.editor.prompts"), 3);
        let ok = BudgetMonitor {
            name: "frame",
            limit: 8.3,
            value: 1.0,
            tag: MemTag::Diagnostics,
        };
        let over = BudgetMonitor {
            name: "frame",
            limit: 1.0,
            value: 2.0,
            tag: MemTag::Diagnostics,
        };
        assert_eq!(ok.status(), BudgetStatus::Within);
        assert_eq!(over.status(), BudgetStatus::Over);
    }

    #[test]
    fn debug_draw_and_crash_note() {
        let mut draw = DebugDraw::new();
        draw.line(Vec3::ZERO, Vec3::X);
        assert_eq!(draw.lines().len(), 1);
        draw.clear();
        assert!(draw.lines().is_empty());
        let crash = CrashCapture::new();
        assert!(crash.last().is_none());
        crash.note("studio closed the log");
        assert_eq!(crash.last().as_deref(), Some("studio closed the log"));
        let dir = std::env::temp_dir().join(format!("euc-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = crash
            .write_report(&dir, &["euc_diagnostics::tests"])
            .unwrap();
        let report = CrashReport::read(&path).unwrap();
        assert_eq!(report.message, "studio closed the log");
        assert_eq!(report.frames, ["euc_diagnostics::tests"]);
        assert_eq!(report.kind, CrashKind::Panic);
        let _ = std::fs::remove_dir_all(&dir);
        let zones = ZoneLog::new();
        {
            let _zone = zones.begin("euc.frame");
        }
        assert_eq!(zones.samples().len(), 1);
        assert_eq!(zones.samples()[0].name, "euc.frame");
    }

    #[test]
    fn tracing_init_is_idempotent() {
        init_tracing();
        init_tracing();
        tracing::info!(target: "euc.diagnostics.test", "skeleton");
    }

    #[test]
    fn ring_drops_debug_before_warn_and_budgets_fail_when_over() {
        let mut ring = LogRing::new(2);
        ring.push(LogLevel::Debug, "a");
        ring.push(LogLevel::Warn, "b");
        ring.push(LogLevel::Debug, "c");
        let levels: Vec<_> = ring.records().map(|record| record.level).collect();
        assert_eq!(levels, vec![LogLevel::Warn, LogLevel::Debug]);
        ring.push(LogLevel::Warn, "d");
        let messages: Vec<_> = ring
            .records()
            .map(|record| record.message.as_str())
            .collect();
        assert_eq!(messages, vec!["b", "d"]);

        let mut hist = Histogram::new();
        hist.record(0.5);
        hist.record(80.0);
        assert_eq!(hist.count(), 2);
        let metrics = Metrics::new();
        metrics.set_gauge("euc.frame", 3);
        assert_eq!(metrics.gauge("euc.frame"), 3);

        let over = BudgetMonitor {
            name: "toy",
            limit: 1.0,
            value: 2.0,
            tag: MemTag::Diagnostics,
        };
        assert!(over.assert_clean().is_err());
        let mut streak = BudgetStreak::default();
        streak.observe(&over);
        streak.observe(&over);
        assert_eq!(streak.over, 2);
        streak.observe(&BudgetMonitor {
            name: "toy",
            limit: 5.0,
            value: 1.0,
            tag: MemTag::Diagnostics,
        });
        assert_eq!(streak.over, 0);

        let before = check_failures().len();
        assert!(euc_check!(1 + 1 == 2));
        assert!(!euc_check!(1 + 1 == 3));
        assert!(!euc_invariant!(false));
        assert!(check_failures().len() >= before + 2);
        let zones = ZoneLog::new();
        {
            profile_scope!(zones, "euc.profile");
        }
        assert_eq!(zones.samples().len(), 1);
    }

    #[test]
    fn profiler_hooks_name_jobs_in_tracy_and_trace_json() {
        let hooks = TracyProfiler::new();
        assert!(hooks.client_running());
        hooks.job("kernel.tick", || {});
        let json = hooks.trace_json();
        assert!(json.contains("kernel.tick"));
        assert!(json.contains("\"ph\":\"B\""));
        assert!(hooks.tracy_capture().contains("kernel.tick"));
        let _ = frame_tax_ns(4);
        let src = b"tail-bytes";
        let mut dst = [0u8; 8];
        assert_eq!(copy_crash_tail(src, &mut dst), 8);
        assert_eq!(&dst, b"tail-byt");
    }
}
