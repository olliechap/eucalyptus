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

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::{
    leak_diff_json, list_captures, memory_report_json, prune_captures, top_tags_json, CaptureError,
    CaptureInfo, CaptureSession, CaptureSettings, MetricRegistry, Metrics,
};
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
            .output(serde_json::json!({"type": "object", "properties": {"level": {"type": "string"}, "platform_limit": {"type": "integer"}, "tags": {"type": "array"}, "total_reserved": {"type": "integer"}}, "required": ["level", "platform_limit", "tags", "total_reserved"]}))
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
            .output(serde_json::json!({"type": "array"}))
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
            )
            .output(serde_json::json!({"type": "object", "properties": {"level": {"type": "string"}}, "required": ["level"]})),
            ToolDesc::new(
                "mem_leak_status",
                "Leak sampling status",
                "The leak sample rate (0 is off), samples live and taken, samples dropped because the table was three quarters full, and the marks so far.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"dropped": {"type": "integer"}, "live_samples": {"type": "integer"}, "marks": {"type": "array", "items": {"type": "object", "properties": {"epoch": {"type": "integer"}, "name": {"type": "string"}}}}, "sample_rate": {"type": "integer"}, "taken": {"type": "integer"}}, "required": ["dropped", "live_samples", "marks", "sample_rate", "taken"]})),
            ToolDesc::new(
                "mem_leak_sampling",
                "Set leak sampling",
                "Samples one in rate allocations, and every one of 64 KiB or more, with its call site from now on; 0 stops and clears the samples, so read a diff first. mem.leak_sample_rate for this process.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "sample_rate": {"type": "integer"}}, "required": ["ok", "sample_rate"]}))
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
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}}, "required": ["ok"]}))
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

/// `diag_*`: capture sessions as agent commands (DIAG-11), built with the `tools` feature.
///
/// `diag_capture_start` starts a [`CaptureSession`] under the surface's root and returns its id;
/// `diag_capture_stop` writes it and returns the files; `diag_captures` lists the captures in
/// the root ([`list_captures`]). Start and stop write into the project, so they take the
/// `diag.write` permission, which `--read-only` refuses, and a stop's files count toward the
/// token's capture quota (DIAG-14); the host's audit log records every call. One capture runs at a time per process, as
/// [`CaptureSession::start`] holds.
///
/// A capture samples metrics only when its host calls [`CaptureSurface::sample`] once a frame,
/// from a clone of the surface it kept: a host with no frame loop or metric registry (the engine
/// tools' headless sessions today) gets the log tail and the manifest, with no metric rows.
#[derive(Clone)]
pub struct CaptureSurface {
    root: PathBuf,
    settings: CaptureSettings,
    active: Arc<Mutex<Active>>,
}

#[derive(Default)]
struct Active {
    capture: Option<(String, CaptureSession)>,
    started: u64,
}

impl CaptureSurface {
    /// Captures go under `root`, such as [`crate::capture_root`] of the project's own folder.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            settings: CaptureSettings::default(),
            active: Arc::default(),
        }
    }

    /// Bounds and retention from the project's `diag.capture_*` settings, in place of the
    /// defaults.
    pub fn with_settings(mut self, settings: CaptureSettings) -> Self {
        self.settings = settings;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Adds a row to the running capture, if there is one: every registered metric's value now.
    pub fn sample(&self, frame: u64, registry: &MetricRegistry, metrics: &Metrics) {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, capture)) = active.capture.as_mut() {
            capture.sample(frame, registry, metrics);
        }
    }

    /// The running capture's id, if any.
    pub fn running(&self) -> Option<String> {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.capture.as_ref().map(|(id, _)| id.clone())
    }
}

fn capture_json(info: &CaptureInfo) -> Value {
    json!({
        "id": info.id,
        "label": info.label,
        "dir": info.dir.display().to_string(),
        "started_unix_ms": info.started_unix_ms,
        "stopped_unix_ms": info.stopped_unix_ms,
        "frames": info.frames,
        "files": info.files.iter().map(|f| json!({
            "name": f.name,
            "path": info.path(&f.name).display().to_string(),
            "bytes": f.bytes
        })).collect::<Vec<_>>()
    })
}

impl AgentSurface for CaptureSurface {
    fn namespace(&self) -> &'static str {
        "diag"
    }

    fn summary(&self) -> &'static str {
        "Diagnostics captures of the server process: start one, stop it to write its trace, metrics, log tail and manifest, and list the captures kept."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "diag_capture_start",
                "Start a capture",
                "Starts a diagnostics capture of this process labelled label (cut to a-z, 0-9, - and _) and returns its capture_id. One capture runs at a time; stop it with diag_capture_stop. Refused once the token's capture quota (mcp.quota_capture_mb) is spent.",
                Permission::DiagWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"capture_id": {"type": "string"}}, "required": ["capture_id"]}))
            .example("Capture a level load", json!({"label": "level-load"}))
            .input(json!({
                "type": "object",
                "properties": { "label": { "type": "string", "minLength": 1, "maxLength": 64 } },
                "required": ["label"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "diag_capture_stop",
                "Stop a capture",
                "Stops the capture capture_id and writes its folder: trace.json, metrics.csv, log.txt, breaches.json and the capture.json manifest. Returns the folder and each file's path and bytes, which count toward the token's capture quota. The oldest captures past the project's diag.capture_keep are removed.",
                Permission::DiagWrite,
            )
            .example("Stop the first capture", json!({"capture_id": "capture-1"}))
            .input(json!({
                "type": "object",
                "properties": { "capture_id": { "type": "string", "minLength": 1, "maxLength": 64 } },
                "required": ["capture_id"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "diag_captures",
                "List captures",
                "The captures kept in this process's capture folder, newest first, each with its label, times, frames and files; and the running capture's id, if one is running.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"captures": {"type": "array"}, "running": {}}, "required": ["captures", "running"]})),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        let value = match tool {
            "diag_capture_start" => {
                let label = args.required_str("label")?;
                if active.capture.is_some() {
                    return Err(ToolError::failed(
                        "a capture is already running; stop it with diag_capture_stop first",
                    ));
                }
                let capture = CaptureSession::start(&self.root, label, self.settings).map_err(
                    |err| match err {
                        CaptureError::Busy => ToolError::failed(
                            "another capture is running in this process (the client's or a test's)",
                        ),
                        err => ToolError::failed(err.to_string()),
                    },
                )?;
                active.started += 1;
                let id = format!("capture-{}", active.started);
                active.capture = Some((id.clone(), capture));
                json!({ "capture_id": id })
            }
            "diag_capture_stop" => {
                let id = args.required_str("capture_id")?;
                if active
                    .capture
                    .as_ref()
                    .is_none_or(|(running, _)| running != id)
                {
                    return Err(ToolError::not_found(
                        format!("capture `{id}`"),
                        "No capture with this id is running. Call diag_capture_start first; its answer names the capture.",
                    ));
                }
                let Some((id, capture)) = active.capture.take() else {
                    unreachable!("checked above");
                };
                let info = capture
                    .stop()
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                let removed = prune_captures(&self.root, self.settings.keep)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                let mut out = capture_json(&info);
                out["capture_id"] = json!(id);
                out["removed"] = json!(removed);
                // What it wrote counts toward the token's capture quota (DIAG-14).
                let written = info.files.iter().map(|f| f.bytes).sum();
                return Ok(ToolOutput::new(out).with_written_bytes(written));
            }
            "diag_captures" => {
                let captures =
                    list_captures(&self.root).map_err(|err| ToolError::failed(err.to_string()))?;
                json!({
                    "running": active.capture.as_ref().map(|(id, _)| id.clone()),
                    "captures": captures.iter().map(capture_json).collect::<Vec<_>>()
                })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MetricDesc, CAPTURE_MANIFEST};

    fn call(surface: &mut CaptureSurface, tool: &str, args: Value) -> Result<Value, ToolError> {
        surface
            .call(tool, Args(&args), &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn a_capture_starts_samples_stops_and_is_listed() {
        let _turn = crate::session::tests::turn();
        let root = std::env::temp_dir().join(format!("euc-diag-surface-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut surface = CaptureSurface::new(&root);
        let host = surface.clone();
        let tools: Vec<_> = surface
            .tools()
            .into_iter()
            .map(|t| (t.name, t.permission))
            .collect();
        assert_eq!(
            tools,
            vec![
                ("diag_capture_start", Permission::DiagWrite),
                ("diag_capture_stop", Permission::DiagWrite),
                ("diag_captures", Permission::WorldRead),
            ]
        );

        let started = call(
            &mut surface,
            "diag_capture_start",
            json!({"label": "Level Load"}),
        )
        .unwrap();
        let id = started["capture_id"].as_str().unwrap().to_string();
        assert_eq!(host.running().as_deref(), Some(id.as_str()));
        let again = call(&mut surface, "diag_capture_start", json!({"label": "b"})).unwrap_err();
        assert!(again.to_string().contains("already running"), "{again}");

        // The host samples from its clone, once a frame.
        let registry = MetricRegistry::new();
        registry
            .register_all(&[MetricDesc::gauge("euc.frame.time_us", "us", "")])
            .unwrap();
        let metrics = Metrics::new();
        for frame in 1..=3 {
            metrics.set_gauge("euc.frame.time_us", 16_000 + frame);
            host.sample(frame as u64, &registry, &metrics);
        }

        let wrong = call(
            &mut surface,
            "diag_capture_stop",
            json!({"capture_id": "capture-0"}),
        )
        .unwrap_err();
        assert!(
            wrong.to_string().contains("No capture with this id"),
            "{wrong}"
        );
        let stopped = call(&mut surface, "diag_capture_stop", json!({"capture_id": id})).unwrap();
        assert_eq!(stopped["frames"], 3);
        assert_eq!(stopped["label"], "level-load");
        let files: Vec<&str> = stopped["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(
            files.contains(&"metrics.csv") && files.contains(&"log.txt"),
            "{files:?}"
        );
        for file in stopped["files"].as_array().unwrap() {
            assert!(
                Path::new(file["path"].as_str().unwrap()).is_file(),
                "{file}"
            );
        }
        let dir = PathBuf::from(stopped["dir"].as_str().unwrap());
        assert!(dir.join(CAPTURE_MANIFEST).is_file());
        assert!(host.running().is_none());
        assert!(
            !crate::capture_active(),
            "the process's capture flag is free again"
        );

        let listed = call(&mut surface, "diag_captures", json!({})).unwrap();
        assert_eq!(listed["running"], Value::Null);
        assert_eq!(listed["captures"][0]["id"], stopped["id"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// DIAG-14: start and stop write into the project, so a read-only registry refuses them
    /// and their hint is not read-only; a stop prunes to the surface's `diag.capture_keep`, not
    /// the default 20; its answer charges the bytes it wrote; and a hostile label stays inside
    /// the capture root.
    #[test]
    fn captures_write_keep_the_project_s_count_and_stay_in_their_root() {
        let _turn = crate::session::tests::turn();
        let root = std::env::temp_dir().join(format!("euc-diag-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for tool in CaptureSurface::new(&root).tools() {
            let writes = tool.name != "diag_captures";
            assert_eq!(tool.permission.changes_project(), writes, "{}", tool.name);
            assert_eq!(tool.permission.is_read(), !writes, "{}", tool.name);
            assert_eq!(
                euc_agent_surface::Grants::read_only().allows(tool.permission),
                !writes,
                "{}",
                tool.name
            );
        }
        let settings = CaptureSettings {
            keep: 2,
            ..CaptureSettings::default()
        };
        let mut surface = CaptureSurface::new(&root).with_settings(settings);
        let mut written = Vec::new();
        for label in ["../x", "../../escape", "a/../../b"] {
            let id = call(
                &mut surface,
                "diag_capture_start",
                json!({ "label": label }),
            )
            .unwrap()["capture_id"]
                .as_str()
                .unwrap()
                .to_string();
            let out = surface
                .call(
                    "diag_capture_stop",
                    Args(&json!({ "capture_id": id })),
                    &CallContext::new("test"),
                )
                .unwrap();
            let files: u64 = out.value["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["bytes"].as_u64().unwrap())
                .sum();
            assert!(files > 0);
            assert_eq!(out.written_bytes, files, "the stop charges what it wrote");
            let dir = PathBuf::from(out.value["dir"].as_str().unwrap());
            let canon_root = std::fs::canonicalize(&root).unwrap();
            assert!(
                std::fs::canonicalize(&dir)
                    .unwrap()
                    .starts_with(&canon_root),
                "{label}: {}",
                dir.display()
            );
            assert!(!out.value["label"].as_str().unwrap().contains(['.', '/']));
            written.push(out.value["id"].clone());
            // Captures are ordered by their start in whole milliseconds, then by id; a later
            // start keeps "the oldest" well defined on a fast machine.
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let listed = call(&mut surface, "diag_captures", json!({})).unwrap();
        let kept: Vec<_> = listed["captures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].clone())
            .collect();
        assert_eq!(kept.len(), 2, "pruned to the project's keep of 2");
        assert!(!kept.contains(&written[0]), "the oldest went");
        assert!(!root.parent().unwrap().join("x").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
