//! Memory's and math's metrics and cvars, which this crate registers on their behalf: memory
//! is the bottom of the graph and math stays free of reflection, so neither can (DIAG-D10).

use euc_memory::{AllocReport, BudgetReport, LeakSite, LeakStats, LeakTracker, MemTag, TagReport};
use euc_reflect::CVarRegistry;
use serde_json::{json, Value};

use crate::{MetricDesc, Metrics};

/// Each fixed tag's reserved-bytes gauge, by tag id (MEM-13 added the tags after `Tools`).
const TAG_GAUGES: [(MemTag, &str); 25] = [
    (MemTag::Untagged, "euc.mem.untagged.reserved_bytes"),
    (MemTag::Kernel, "euc.mem.kernel.reserved_bytes"),
    (MemTag::Ecs, "euc.mem.ecs.reserved_bytes"),
    (MemTag::Reflect, "euc.mem.reflect.reserved_bytes"),
    (MemTag::Platform, "euc.mem.platform.reserved_bytes"),
    (MemTag::Diagnostics, "euc.mem.diagnostics.reserved_bytes"),
    (MemTag::Editor, "euc.mem.editor.reserved_bytes"),
    (MemTag::Tools, "euc.mem.tools.reserved_bytes"),
    (MemTag::World, "euc.mem.world.reserved_bytes"),
    (MemTag::Streaming, "euc.mem.streaming.reserved_bytes"),
    (MemTag::Assets, "euc.mem.assets.reserved_bytes"),
    (MemTag::Renderer, "euc.mem.renderer.reserved_bytes"),
    (
        MemTag::RendererTextures,
        "euc.mem.renderer_textures.reserved_bytes",
    ),
    (
        MemTag::RendererGeometry,
        "euc.mem.renderer_geometry.reserved_bytes",
    ),
    (MemTag::GpuStaging, "euc.mem.gpu_staging.reserved_bytes"),
    (MemTag::Physics, "euc.mem.physics.reserved_bytes"),
    (MemTag::Animation, "euc.mem.animation.reserved_bytes"),
    (MemTag::Audio, "euc.mem.audio.reserved_bytes"),
    (MemTag::Ai, "euc.mem.ai.reserved_bytes"),
    (MemTag::Network, "euc.mem.network.reserved_bytes"),
    (MemTag::Gameplay, "euc.mem.gameplay.reserved_bytes"),
    (MemTag::Script, "euc.mem.script.reserved_bytes"),
    (MemTag::Ui, "euc.mem.ui.reserved_bytes"),
    (MemTag::WorldTerrain, "euc.mem.world_terrain.reserved_bytes"),
    (MemTag::WorldNav, "euc.mem.world_nav.reserved_bytes"),
];

/// The wasm module's linear memory, set only in a browser build (MEM-18).
const LINEAR_GAUGE: &str = "euc.mem.linear_bytes";

/// The `euc.mem.*` gauges: totals over every budgeted tag, each fixed tag's reserved bytes,
/// the counting allocator's figures and, in a browser, the wasm module's linear memory.
pub const MEM_METRICS: [MetricDesc; 32] = [
    MetricDesc::gauge(
        "euc.mem.reserved_bytes",
        "bytes",
        "Reserved, every budgeted tag",
    ),
    MetricDesc::gauge(
        "euc.mem.hard_bytes",
        "bytes",
        "Hard budgets, every top-level tag",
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
    MetricDesc::gauge(TAG_GAUGES[8].1, "bytes", "Reserved, world partition"),
    MetricDesc::gauge(TAG_GAUGES[9].1, "bytes", "Reserved, streaming"),
    MetricDesc::gauge(TAG_GAUGES[10].1, "bytes", "Reserved, assets"),
    MetricDesc::gauge(
        TAG_GAUGES[11].1,
        "bytes",
        "Reserved, renderer and its children",
    ),
    MetricDesc::gauge(TAG_GAUGES[12].1, "bytes", "Reserved, renderer textures"),
    MetricDesc::gauge(TAG_GAUGES[13].1, "bytes", "Reserved, renderer geometry"),
    MetricDesc::gauge(TAG_GAUGES[14].1, "bytes", "Reserved, GPU staging"),
    MetricDesc::gauge(TAG_GAUGES[15].1, "bytes", "Reserved, physics"),
    MetricDesc::gauge(TAG_GAUGES[16].1, "bytes", "Reserved, animation"),
    MetricDesc::gauge(TAG_GAUGES[17].1, "bytes", "Reserved, audio"),
    MetricDesc::gauge(TAG_GAUGES[18].1, "bytes", "Reserved, AI"),
    MetricDesc::gauge(TAG_GAUGES[19].1, "bytes", "Reserved, network"),
    MetricDesc::gauge(TAG_GAUGES[20].1, "bytes", "Reserved, gameplay"),
    MetricDesc::gauge(TAG_GAUGES[21].1, "bytes", "Reserved, script"),
    MetricDesc::gauge(TAG_GAUGES[22].1, "bytes", "Reserved, UI"),
    MetricDesc::gauge(
        TAG_GAUGES[23].1,
        "bytes",
        "Reserved, terrain outside cell arenas",
    ),
    MetricDesc::gauge(
        TAG_GAUGES[24].1,
        "bytes",
        "Reserved, navigation outside cell arenas",
    ),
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
    MetricDesc::gauge(LINEAR_GAUGE, "bytes", "Wasm linear memory, browser builds"),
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
    // A parent's budget covers its children's, so only top-level tags add up.
    gauge(
        metrics,
        "euc.mem.hard_bytes",
        report
            .tags
            .iter()
            .filter(|t| t.parent.is_none())
            .map(|t| t.hard_bytes)
            .sum(),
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

/// Sets the budget gauges from the process's [`euc_memory::MemorySystem`] now, and in a browser
/// the linear memory's size. The report walks every tag, so a caller does this a few times a
/// second at most.
pub fn publish_memory_system(metrics: &Metrics) {
    publish_memory(metrics, &euc_memory::MemorySystem::report());
    publish_linear_memory(metrics, euc_memory::linear_memory_bytes());
}

/// Sets `euc.mem.linear_bytes` when `bytes` is known ([`euc_memory::linear_memory_bytes`]);
/// otherwise leaves it unset, so its row shows as not measured.
pub fn publish_linear_memory(metrics: &Metrics, bytes: Option<u64>) {
    if let Some(bytes) = bytes {
        gauge(metrics, LINEAR_GAUGE, bytes);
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

/// The memory setters the `mem.*` cvars call.
pub struct MemorySetters {
    pub leak_sample_rate: Box<dyn Fn(u32) + Send + Sync>,
}

impl MemorySetters {
    /// The process's own: `mem.leak_sample_rate` sets [`LeakTracker`]'s rate (MEM-05).
    pub fn process() -> Self {
        Self {
            leak_sample_rate: Box::new(LeakTracker::set_sample_rate),
        }
    }
}

fn tag_json(row: &TagReport) -> Value {
    json!({
        "name": row.tag.name(),
        "parent": row.parent.map(|p| p.name()),
        "reserved": row.reserved_bytes,
        "subtree": row.subtree_bytes,
        "allocated": row.allocated_bytes,
        "soft": row.soft_bytes,
        "hard": row.hard_bytes,
        "over_hard": row.over_hard,
        "level": format!("{:?}", row.level),
    })
}

/// The budget report as the `mem_report` tool returns it (memory spec, "Budget report"), only
/// the named tags when `tags` is given. Allocation rates and live counts are not kept yet.
pub fn memory_report_json(report: &BudgetReport, tags: Option<&[String]>) -> Value {
    let rows: Vec<Value> = report
        .tags
        .iter()
        .filter(|row| tags.is_none_or(|names| names.iter().any(|n| n == row.tag.name())))
        .map(tag_json)
        .collect();
    json!({
        "total_reserved": report.total_reserved_bytes,
        "platform_limit": report.platform_limit_bytes,
        "level": format!("{:?}", report.level),
        "tags": rows,
    })
}

/// The `limit` tags with the most `by` bytes: `"current"` (allocated) or `"reserved"`.
pub fn top_tags_json(report: &BudgetReport, by: &str, limit: usize) -> Result<Value, String> {
    let key: fn(&TagReport) -> i64 = match by {
        "current" => |row| row.allocated_bytes,
        "reserved" => |row| i64::try_from(row.reserved_bytes).unwrap_or(i64::MAX),
        other => return Err(format!("by is current or reserved, not {other}")),
    };
    let mut rows: Vec<&TagReport> = report.tags.iter().collect();
    rows.sort_by_key(|row| std::cmp::Reverse(key(row)));
    Ok(Value::Array(
        rows.into_iter().take(limit).map(tag_json).collect(),
    ))
}

/// A leak diff as the `mem_leak_diff` tool returns it (memory spec, "Leak diff"): the first
/// `limit` sites, largest first, with return addresses in hex. Naming them is still to do.
pub fn leak_diff_json(sites: &[LeakSite], limit: usize, stats: &LeakStats) -> Value {
    let rows: Vec<Value> = sites
        .iter()
        .take(limit)
        .map(|site| {
            json!({
                "site": site.frames.iter().map(|ip| format!("{ip:#x}")).collect::<Vec<_>>(),
                "live_bytes_estimate": site.live_bytes_estimate,
                "live_count_estimate": site.live_count_estimate,
                "samples": site.samples,
                "tag": site.tag.name(),
            })
        })
        .collect();
    json!({
        "sites": rows,
        "total_sites": sites.len(),
        "sample_rate": stats.sample_rate,
        "live_samples": stats.live_samples,
        "dropped_samples": stats.dropped,
    })
}

/// Applies the `mem.*` and `math.*` cvars that are set: `mem.leak_sample_rate` calls its
/// setter and `math.strict` turns strict mode on or off. Returns the keys it applied. A cvar of
/// the wrong type or out of range is skipped.
pub fn apply_cvars(cvars: &CVarRegistry, memory: &MemorySetters) -> Vec<&'static str> {
    let mut applied = Vec::new();
    if let Ok(rate) = cvars.get::<i64>("mem.leak_sample_rate")
        && let Ok(rate) = u32::try_from(rate)
    {
        (memory.leak_sample_rate)(rate);
        applied.push("mem.leak_sample_rate");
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
    fn reports_become_json() {
        let report = BudgetReport {
            tags: vec![
                TagReport {
                    tag: MemTag::Kernel,
                    reserved_bytes: 300,
                    allocated_bytes: 50,
                    ..TagReport::default()
                },
                TagReport {
                    tag: MemTag::Ecs,
                    reserved_bytes: 100,
                    allocated_bytes: 900,
                    ..TagReport::default()
                },
            ],
            total_reserved_bytes: 400,
            ..BudgetReport::default()
        };
        let all = memory_report_json(&report, None);
        assert_eq!(all["tags"].as_array().unwrap().len(), 2);
        assert_eq!(all["level"], "Ok");
        let ecs = memory_report_json(&report, Some(&["Ecs".to_string()]));
        assert_eq!(ecs["tags"][0]["allocated"], 900);
        assert_eq!(ecs["tags"].as_array().unwrap().len(), 1);
        assert_eq!(
            top_tags_json(&report, "current", 1).unwrap()[0]["name"],
            "Ecs"
        );
        assert_eq!(
            top_tags_json(&report, "reserved", 5).unwrap()[0]["name"],
            "Kernel"
        );
        assert!(top_tags_json(&report, "peak", 5).is_err());
        let sites = [LeakSite {
            frames: vec![0x1000, 0x2abc],
            tag: MemTag::Tools,
            live_bytes_estimate: 4096,
            live_count_estimate: 16,
            samples: 2,
        }];
        let diff = leak_diff_json(&sites, 10, &LeakStats::default());
        assert_eq!(diff["sites"][0]["site"][1], "0x2abc");
        assert_eq!(diff["sites"][0]["tag"], "Tools");
        assert_eq!(
            leak_diff_json(&sites, 0, &LeakStats::default())["total_sites"],
            1
        );
    }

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
    fn every_fixed_tag_has_a_gauge() {
        assert_eq!(TAG_GAUGES.len(), MemTag::FIXED.len());
        for (at, (tag, name)) in TAG_GAUGES.iter().enumerate() {
            assert_eq!(*tag, MemTag::FIXED[at]);
            // `Renderer.Textures` is `renderer_textures`, `GpuStaging` is `gpu_staging`.
            let mut leaf = String::new();
            for (i, c) in tag.name().replace('.', "").chars().enumerate() {
                if c.is_ascii_uppercase() && i > 0 {
                    leaf.push('_');
                }
                leaf.push(c.to_ascii_lowercase());
            }
            assert_eq!(*name, format!("euc.mem.{leaf}.reserved_bytes"));
            assert!(MEM_METRICS.iter().any(|m| m.name == *name), "{name}");
        }
        // A child's hard budget is inside its parent's, so the total counts the parent's only.
        let report = BudgetReport {
            tags: vec![
                TagReport {
                    tag: MemTag::Renderer,
                    hard_bytes: 1_000,
                    ..TagReport::default()
                },
                TagReport {
                    tag: MemTag::RendererTextures,
                    parent: Some(MemTag::Renderer),
                    hard_bytes: 600,
                    ..TagReport::default()
                },
            ],
            ..BudgetReport::default()
        };
        let registry = MetricRegistry::new();
        registry.register_all(&MEM_METRICS).unwrap();
        let metrics = Metrics::new();
        publish_memory(&metrics, &report);
        let rows = registry.snapshot(&metrics, "euc.mem.");
        let hard = rows
            .iter()
            .find(|r| r.name == "euc.mem.hard_bytes")
            .unwrap();
        assert_eq!(hard.value, 1_000.0);
        assert_eq!(
            memory_report_json(&report, None)["tags"][1]["parent"],
            "Renderer"
        );
    }

    #[test]
    fn the_memory_page_shows_the_linear_memory() {
        use crate::{OverlayPageId, OverlayPages};
        let registry = MetricRegistry::new();
        registry.register_all(&MEM_METRICS).unwrap();
        let row = |metrics: &Metrics| {
            let mut pages = OverlayPages::new();
            pages.sample(&registry, metrics);
            let view = pages.view(OverlayPageId::Memory);
            let row = view.rows.iter().find(|r| r.label == LINEAR_GAUGE).cloned();
            row.map(|r| (r.measured, r.value, r.unit))
        };

        // Off wasm32 nothing sets it: the row keeps its place, not measured.
        let metrics = Metrics::new();
        publish_linear_memory(&metrics, None);
        assert_eq!(row(&metrics), Some((false, 0.0, "bytes")));
        publish_memory_system(&metrics);
        assert_eq!(
            row(&metrics).map(|r| r.0),
            Some(cfg!(target_arch = "wasm32"))
        );

        // In a browser: the module's size in bytes.
        let metrics = Metrics::new();
        publish_linear_memory(&metrics, Some(48 << 20));
        assert_eq!(row(&metrics), Some((true, f64::from(48u32 << 20), "bytes")));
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
