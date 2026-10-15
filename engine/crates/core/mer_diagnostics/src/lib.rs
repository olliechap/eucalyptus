//! Milestone 1 slice of `mer_diagnostics`: a tracing subscriber, counters, budget checks,
//! a debug-draw list, and a crash note.
//!
//! Tracy, GPU captures, and crash minidumps are not in this skeleton.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Mutex;

use mer_math::Vec3;
use mer_memory::MemTag;

static INSTALLED: Mutex<bool> = Mutex::new(false);

pub fn init_tracing() {
    let mut installed = INSTALLED.lock().expect("tracing init");
    if *installed {
        return;
    }
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_target(false)
        .try_init();
    *installed = true;
}

#[derive(Default)]
pub struct Metrics {
    counters: Mutex<BTreeMap<&'static str, u64>>,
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

    pub fn write_report(&self, path: &std::path::Path, symbols: &[&str]) -> std::io::Result<()> {
        let message = self.last().unwrap_or_else(|| "no note".to_string());
        write_crash_report(path, &message, symbols)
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

/// Local crash report with the symbol names the caller captured.
/// This does not upload anything and it does not compute a crash rate.
pub fn write_crash_report(
    path: &std::path::Path,
    message: &str,
    symbols: &[&str],
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut body = format!("eucalyptus crash report\n{message}\nsymbols:\n");
    for symbol in symbols {
        body.push_str(symbol);
        body.push('\n');
    }
    std::fs::write(path, body)
}

/// Names a kernel job the way diagnostics expects, without this crate depending upward.
pub fn job_span_name(desc: &mer_kernel::JobDesc) -> &'static str {
    desc.name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_and_budgets() {
        let metrics = Metrics::new();
        metrics.inc("mer.editor.prompts", 1);
        metrics.inc("mer.editor.prompts", 2);
        assert_eq!(metrics.get("mer.editor.prompts"), 3);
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
        let path = std::env::temp_dir().join(format!("mer-crash-{}.txt", std::process::id()));
        crash
            .write_report(&path, &["mer_diagnostics::tests"])
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("studio closed the log"));
        assert!(text.contains("mer_diagnostics::tests"));
        let _ = std::fs::remove_file(&path);
        let zones = ZoneLog::new();
        {
            let _zone = zones.begin("mer.frame");
        }
        assert_eq!(zones.samples().len(), 1);
        assert_eq!(zones.samples()[0].name, "mer.frame");
    }

    #[test]
    fn tracing_init_is_idempotent() {
        init_tracing();
        init_tracing();
        tracing::info!(target: "mer.diagnostics.test", "skeleton");
    }
}
