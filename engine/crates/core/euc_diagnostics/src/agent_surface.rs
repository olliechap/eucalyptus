//! `mem_*`: this process's memory as an agent surface (MEM-05, DIAG-D10, MEMORY-D8), built with
//! the `tools` feature.
//!
//! Memory is the bottom crate and cannot register a surface itself (MEMORY-D8), so diagnostics
//! does it over its own JSON adapters: budgets and tags from `MemorySystem::report`, and leak
//! diffs from `LeakTracker`. The host (`euc_engine_mcp`) only registers it. The tools describe
//! the process that hosts them, which is where headless sessions run; allocated bytes count only
//! when the binary installs `EucAllocator`, as `eucalyptus-mcp` does. Leak sites are return
//! addresses: naming them is still to do. `mem.simulate_pressure`, `mem.frame_arena_stats` and
//! `mem.alloc_guard_violations` wait for the parts they report on.

use crate::{leak_diff_json, memory_report_json, top_tags_json};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_memory::{flush_thread_counters, LeakTracker, MemorySystem};
use serde_json::{json, Value};

/// Most sites `mem_leak_diff` returns.
pub const MAX_LEAK_SITES: u64 = 200;

/// Budgets, tags, pressure and leak sampling of the server process.
pub struct MemorySurface;

fn mark_name() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": 64 })
}

impl AgentSurface for MemorySurface {
    fn namespace(&self) -> &'static str {
        "mem"
    }

    fn summary(&self) -> &'static str {
        "The server process's memory: budget report, top tags, pressure, and sampled leak diffs between marks."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "mem_report",
                "Memory report",
                "Every tag with a budget, a reservation or allocated bytes: reserved, allocated, soft and hard bytes and whether it is over its hard budget, with the total and the pressure level. tags limits it to those names, such as Ecs or Tools.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "tags": { "type": "array", "items": { "type": "string" } } },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mem_top_tags",
                "Top memory tags",
                "The tags with the most allocated (current) or reserved bytes, largest first.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "by": { "enum": ["current", "reserved"], "default": "current" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 256, "default": 10 }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mem_pressure",
                "Memory pressure",
                "The pressure level now: Ok, Soft, Hard or Critical. No history is kept yet.",
                Permission::WorldRead,
            ),
            ToolDesc::new(
                "mem_leak_status",
                "Leak sampling status",
                "The leak sample rate (0 is off), samples live and taken, samples dropped because the table was three quarters full, and the marks so far.",
                Permission::WorldRead,
            ),
            ToolDesc::new(
                "mem_leak_sampling",
                "Set leak sampling",
                "Samples one in rate allocations, and every one of 64 KiB or more, with its call site from now on; 0 stops and clears the samples, so read a diff first. mem.leak_sample_rate for this process.",
                Permission::SessionManage,
            )
            .example("Sample one allocation in 64", serde_json::json!({"rate": 64}))
            .input(json!({
                "type": "object",
                "properties": { "rate": { "type": "integer", "minimum": 0, "maximum": 65536 } },
                "required": ["rate"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mem_leak_mark",
                "Mark the live set",
                "Records a named marker: samples taken after it belong to it. Marking a name again moves it to now.",
                Permission::SessionManage,
            )
            .example("Mark the heap", serde_json::json!({"name": "level-loaded"}))
            .input(json!({
                "type": "object",
                "properties": { "name": mark_name() },
                "required": ["name"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mem_leak_diff",
                "Leak diff",
                "Sampled allocations made between marks from and to (now when to is left out) that are still live, grouped by call site and tag, with estimated live bytes and counts, largest first. Sites are return addresses.",
                Permission::WorldRead,
            )
            .example("Growth since a mark", serde_json::json!({"from": "level-loaded"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "from": mark_name(),
                    "to": mark_name(),
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LEAK_SITES, "default": 20 }
                },
                "required": ["from"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let report = || {
            flush_thread_counters();
            MemorySystem::report()
        };
        let value = match tool {
            "mem_report" => {
                let tags: Option<Vec<String>> =
                    args.get("tags").and_then(Value::as_array).map(|tags| {
                        tags.iter()
                            .filter_map(|t| t.as_str().map(str::to_string))
                            .collect()
                    });
                memory_report_json(&report(), tags.as_deref())
            }
            "mem_top_tags" => {
                let limit = args.u64("limit").unwrap_or(10) as usize;
                top_tags_json(&report(), args.str("by").unwrap_or("current"), limit)
                    .map_err(|err| ToolError::invalid("/by", err))?
            }
            "mem_pressure" => json!({ "level": format!("{:?}", MemorySystem::pressure()) }),
            "mem_leak_status" => {
                let stats = LeakTracker::stats();
                let marks: Vec<Value> = LeakTracker::marks()
                    .into_iter()
                    .map(|(name, epoch)| json!({ "name": name, "epoch": epoch }))
                    .collect();
                json!({
                    "sample_rate": stats.sample_rate,
                    "live_samples": stats.live_samples,
                    "taken": stats.taken,
                    "dropped": stats.dropped,
                    "marks": marks
                })
            }
            "mem_leak_sampling" => {
                let rate = u32::try_from(args.required_u64("rate")?)
                    .map_err(|_| ToolError::invalid("/rate", "too large"))?;
                LeakTracker::set_sample_rate(rate);
                json!({ "ok": true, "sample_rate": rate })
            }
            "mem_leak_mark" => {
                LeakTracker::mark(args.required_str("name")?);
                json!({ "ok": true })
            }
            "mem_leak_diff" => {
                let limit = args.u64("limit").unwrap_or(20).min(MAX_LEAK_SITES) as usize;
                let sites = LeakTracker::diff(args.required_str("from")?, args.str("to"))
                    .map_err(ToolError::failed)?;
                leak_diff_json(&sites, limit, &LeakTracker::stats())
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}
