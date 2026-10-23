//! Memory's and math's metrics and cvars, which this crate registers on their behalf: memory
//! is the bottom of the graph and math stays free of reflection, so neither can (DIAG-D10).

use euc_memory::{AllocReport, BudgetReport, MemTag};
use euc_reflect::CVarRegistry;

use crate::{MetricDesc, Metrics};

/// Each named tag's reserved-bytes gauge.
const TAG_GAUGES: [(MemTag, &str); 8] = [
    (MemTag::Untagged, "euc.mem.untagged.reserved_bytes"),
    (MemTag::Kernel, "euc.mem.kernel.reserved_bytes"),
    (MemTag::Ecs, "euc.mem.ecs.reserved_bytes"),
    (MemTag::Reflect, "euc.mem.reflect.reserved_bytes"),
    (MemTag::Platform, "euc.mem.platform.reserved_bytes"),
    (MemTag::Diagnostics, "euc.mem.diagnostics.reserved_bytes"),
    (MemTag::Editor, "euc.mem.editor.reserved_bytes"),
    (MemTag::Tools, "euc.mem.tools.reserved_bytes"),
];

/// The `euc.mem.*` gauges: totals over every budgeted tag, each named tag's reserved bytes,
/// and the counting allocator's figures.
pub const MEM_METRICS: [MetricDesc; 14] = [
    MetricDesc::gauge(
        "euc.mem.reserved_bytes",
        "bytes",
        "Reserved, every budgeted tag",
    ),
    MetricDesc::gauge(
        "euc.mem.hard_bytes",
        "bytes",
        "Hard budgets, every budgeted tag",
    ),
    MetricDesc::gauge(
        "euc.mem.tags_over_hard",
        "count",
        "Tags over their hard budget",
    ),
    MetricDesc::gauge(TAG_GAUGES[0].1, "bytes", "Reserved, untagged"),
    MetricDesc::gauge(TAG_GAUGES[1].1, "bytes", "Reserved, kernel"),
    MetricDesc::gauge(TAG_GAUGES[2].1, "bytes", "Reserved, ECS"),
    MetricDesc::gauge(TAG_GAUGES[3].1, "bytes", "Reserved, reflection"),
    MetricDesc::gauge(TAG_GAUGES[4].1, "bytes", "Reserved, platform"),
    MetricDesc::gauge(TAG_GAUGES[5].1, "bytes", "Reserved, diagnostics"),
    MetricDesc::gauge(TAG_GAUGES[6].1, "bytes", "Reserved, editor"),
    MetricDesc::gauge(TAG_GAUGES[7].1, "bytes", "Reserved, tools"),
    MetricDesc::gauge(
        "euc.mem.alloc.live_bytes",
        "bytes",
        "Live bytes, counting allocator",
    ),
    MetricDesc::gauge(
        "euc.mem.alloc.allocations",
        "count",
        "Allocations, counting allocator",
    ),
    MetricDesc::gauge("euc.mem.alloc.frees", "count", "Frees, counting allocator"),
];

/// The `euc.math.*` gauges.
pub const MATH_METRICS: [MetricDesc; 2] = [
    MetricDesc::gauge("euc.math.strict", "bool", "Strict determinism mode is on"),
    MetricDesc::gauge(
        "euc.math.fp_env_ok",
        "bool",
        "This thread rounds to nearest and keeps denormals",
    ),
];

fn gauge(metrics: &Metrics, name: &'static str, value: u64) {
    metrics.set_gauge(name, i64::try_from(value).unwrap_or(i64::MAX));
}

/// Sets the budget gauges from `report` (`MemorySystem::report()`).
pub fn publish_memory(metrics: &Metrics, report: &BudgetReport) {
    gauge(
        metrics,
        "euc.mem.reserved_bytes",
        report.tags.iter().map(|t| t.reserved_bytes).sum(),
    );
    gauge(
        metrics,
        "euc.mem.hard_bytes",
        report.tags.iter().map(|t| t.hard_bytes).sum(),
    );
    gauge(
        metrics,
        "euc.mem.tags_over_hard",
        report.tags.iter().filter(|t| t.over_hard).count() as u64,
    );
    for (tag, name) in TAG_GAUGES {
        if let Some(row) = report.tags.iter().find(|t| t.tag == tag) {
            gauge(metrics, name, row.reserved_bytes);
        }
    }
}

/// Sets the counting allocator's gauges from its report.
pub fn publish_alloc(metrics: &Metrics, report: &AllocReport) {
    gauge(metrics, "euc.mem.alloc.live_bytes", report.live_bytes);
    gauge(metrics, "euc.mem.alloc.allocations", report.allocations);
    gauge(metrics, "euc.mem.alloc.frees", report.frees);
}

/// Sets the `euc.math.*` gauges for the calling thread.
pub fn publish_math(metrics: &Metrics) {
    gauge(
        metrics,
        "euc.math.strict",
        u64::from(euc_math::det::is_strict()),
    );
    gauge(
        metrics,
        "euc.math.fp_env_ok",
        u64::from(euc_math::fp_environment().is_ok()),
    );
}

/// The memory setters the `mem.*` cvars call. Memory builds them (leak sampling is MEM-05);
/// until then a caller passes its own.
pub struct MemorySetters {
    pub leak_sample_rate: Box<dyn Fn(u32) + Send + Sync>,
}

/// Applies the `mem.*` and `math.*` cvars that are set: `mem.leak_sample_rate` calls its
/// setter and `math.strict` turns strict mode on or off. Returns the keys it applied. A cvar of
/// the wrong type or out of range is skipped.
pub fn apply_cvars(cvars: &CVarRegistry, memory: &MemorySetters) -> Vec<&'static str> {
    let mut applied = Vec::new();
    if let Ok(rate) = cvars.get::<i64>("mem.leak_sample_rate") {
        if let Ok(rate) = u32::try_from(rate) {
            (memory.leak_sample_rate)(rate);
            applied.push("mem.leak_sample_rate");
        }
    }
    if let Ok(strict) = cvars.get::<bool>("math.strict") {
        euc_math::apply_settings(strict);
        applied.push("math.strict");
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MetricRegistry;
    use euc_memory::TagReport;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn mem_report_becomes_gauges() {
        let registry = MetricRegistry::new();
        registry.register_all(&MEM_METRICS).unwrap();
        registry.register_all(&MATH_METRICS).unwrap();
        let report = BudgetReport {
            tags: vec![
                TagReport {
                    tag: MemTag::Kernel,
                    reserved_bytes: 300,
                    hard_bytes: 1_000,
                    over_hard: false,
                    ..TagReport::default()
                },
                TagReport {
                    tag: MemTag::Ecs,
                    reserved_bytes: 2_000,
                    hard_bytes: 1_500,
                    over_hard: true,
                    ..TagReport::default()
                },
            ],
            ..BudgetReport::default()
        };
        let metrics = Metrics::new();
        publish_memory(&metrics, &report);
        publish_alloc(
            &metrics,
            &AllocReport {
                allocations: 9,
                frees: 4,
                live_bytes: 512,
            },
        );
        publish_math(&metrics);
        let rows = registry.snapshot(&metrics, "euc.");
        let value = |name: &str| rows.iter().find(|row| row.name == name).unwrap().value;
        assert_eq!(value("euc.mem.reserved_bytes"), 2_300.0);
        assert_eq!(value("euc.mem.hard_bytes"), 2_500.0);
        assert_eq!(value("euc.mem.tags_over_hard"), 1.0);
        assert_eq!(value("euc.mem.ecs.reserved_bytes"), 2_000.0);
        assert_eq!(
            value("euc.mem.tools.reserved_bytes"),
            0.0,
            "no budget, no value"
        );
        assert_eq!(value("euc.mem.alloc.live_bytes"), 512.0);
        assert_eq!(value("euc.math.fp_env_ok"), 1.0);
        assert!(rows
            .iter()
            .all(|row| row.name.starts_with("euc.mem.") || row.name.starts_with("euc.math.")));
    }

    #[test]
    fn setting_mem_leak_sample_rate_calls_setter() {
        let seen = Arc::new(AtomicU32::new(u32::MAX));
        let setter = Arc::clone(&seen);
        let memory = MemorySetters {
            leak_sample_rate: Box::new(move |rate| setter.store(rate, Ordering::Relaxed)),
        };
        let mut cvars = CVarRegistry::new();
        assert!(apply_cvars(&cvars, &memory).is_empty());
        assert_eq!(seen.load(Ordering::Relaxed), u32::MAX, "unset, not called");
        cvars.set("mem.leak_sample_rate", "i64", &256i64).unwrap();
        assert_eq!(apply_cvars(&cvars, &memory), ["mem.leak_sample_rate"]);
        assert_eq!(seen.load(Ordering::Relaxed), 256);
    }
}
