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
        self.counters.lock().expect("metrics").get(name).copied().unwrap_or(0)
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
        if self.value > self.limit { BudgetStatus::Over } else { BudgetStatus::Within }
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
        let ok = BudgetMonitor { name: "frame", limit: 8.3, value: 1.0, tag: MemTag::Diagnostics };
        let over = BudgetMonitor { name: "frame", limit: 1.0, value: 2.0, tag: MemTag::Diagnostics };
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
    }

    #[test]
    fn tracing_init_is_idempotent() {
        init_tracing();
        init_tracing();
        tracing::info!(target: "mer.diagnostics.test", "skeleton");
    }
}
