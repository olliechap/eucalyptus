//! `io_*`: the IO service's queue, residency by category, recent deadline misses, mounts and
//! the overlay's streaming page (IO-04). Every tool only reads. It lives here behind the `tools`
//! feature (IO-11); `euc_engine_mcp` registers it.
//!
//! Without `session`, a tool reads the server's own IO service, which mounts the project's
//! `content/` folder with the project's `io.*` settings and starts on the first call. Tests and
//! hosts that run their own service hand it in with [`IoSurface::with_io`].
//!
//! With `session`, a tool reads that headless session's IO service (IO-13): the [`SessionIo`]
//! part a host attached with [`attach_session_io`], the service the session's streaming reads
//! through (`world_setup` with `disk: "io"`, `install_partition_with_io`, a game's content). A
//! session with none attached is an error: a read never starts a service. The surface reaches
//! sessions through the host's [`SessionAccess`] ([`IoSurface::with_sessions`]), as the other
//! session surfaces do.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    DeadlineMiss, DirMount, Io, IoOverlay, IoPriority, IoSettings, IoSource, MountKind,
    ResidencyManager, StreamCategory, Vfs,
};
use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

/// The most residents `io_residency` returns.
const MAX_TOP: u64 = 1000;

/// A headless session's IO service, as a part of the session: the service its streaming reads
/// through, which the `io_*` tools read when they are given the session.
pub struct SessionIo(pub Arc<Io>);

/// Makes `io` the service `io_*` reads for `session`. A host that streams a session through
/// its own service (a world partition's `IoBridge`, a game's content) attaches it here.
pub fn attach_session_io(session: &mut dyn SessionMut, io: Arc<Io>) {
    session.insert_part(Box::new(SessionIo(io)));
}

/// The IO service of the project at `root`: its `content/` folder with its `io.*` settings.
fn project_io(root: &Path) -> Result<Arc<Io>, ToolError> {
    let settings = IoSettings::load(root).map_err(|err| ToolError::failed(err.to_string()))?;
    let vfs = Vfs::new();
    vfs.mount(Box::new(DirMount::new(root.join("content"))), 0);
    let residency = ResidencyManager::new(settings.budgets());
    Ok(Arc::new(Io::new(
        Arc::new(vfs),
        Arc::new(residency),
        settings.io_config(),
    )))
}

/// Reads an IO service: the server's own, or a session's.
pub struct IoSurface {
    root: PathBuf,
    io: Option<Arc<Io>>,
    sessions: Option<Arc<dyn SessionAccess>>,
}

impl IoSurface {
    /// The project's IO service over `content/`, started on first use.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            io: None,
            sessions: None,
        }
    }

    /// Reads `io` instead of starting one when a tool is given no `session`; it mounts nothing
    /// of the project's.
    pub fn with_io(io: Arc<Io>) -> Self {
        Self {
            root: PathBuf::new(),
            io: Some(io),
            sessions: None,
        }
    }

    /// Reads a session's attached service when a tool is given `session`. The server's own
    /// service, over the project's `content/` (or the one [`with_io`](Self::with_io) gave),
    /// still answers calls without `session`.
    pub fn with_sessions(mut self, sessions: Arc<dyn SessionAccess>) -> Self {
        self.sessions = Some(sessions);
        self
    }

    fn io(&mut self, args: Args<'_>) -> Result<Arc<Io>, ToolError> {
        if let Some(id) = args.str("session") {
            let sessions = self.sessions.as_ref().ok_or_else(|| {
                ToolError::invalid(
                    "/session",
                    "this server runs no sessions; leave out `session`",
                )
            })?;
            return sessions.with_session(id, |session| {
                session
                    .get::<SessionIo>()
                    .map(|attached| Arc::clone(&attached.0))
                    .ok_or_else(|| {
                        ToolError::not_found(
                            format!("an IO service attached to session `{id}`"),
                            "No IO service is attached to this session: it streams through none. world_setup with disk io streams through one, as does a host that attaches its own.",
                        )
                    })
            });
        }
        if self.io.is_none() {
            self.io = Some(project_io(&self.root)?);
        }
        Ok(Arc::clone(self.io.as_ref().expect("started above")))
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn source(source: &IoSource) -> Value {
    match source {
        IoSource::Asset { id, level } => json!({ "asset": id.to_string(), "level": level }),
        IoSource::AssetRange { id, offset, len } => {
            json!({ "asset": id.to_string(), "offset": offset, "len": len })
        }
        IoSource::Path { path, offset, len } => {
            json!({ "path": path, "offset": offset, "len": len })
        }
    }
}

fn miss(miss: &DeadlineMiss) -> Value {
    json!({
        "source": source(&miss.source),
        "priority": miss.priority.name(),
        "category": miss.category.name(),
        "tag": miss.tag,
        "late_ms": miss.late.as_secs_f64() * 1000.0,
    })
}

fn category_arg(args: Args<'_>) -> Result<Option<StreamCategory>, ToolError> {
    let Some(name) = args.str("category") else {
        return Ok(None);
    };
    StreamCategory::ALL
        .into_iter()
        .find(|c| c.name() == name)
        .map(Some)
        .ok_or_else(|| ToolError::invalid("/category", format!("no category `{name}`")))
}

fn kind_name(kind: MountKind) -> &'static str {
    match kind {
        MountKind::Package => "package",
        MountKind::Loose => "loose",
        MountKind::Memory => "memory",
        MountKind::Mod => "mod",
        MountKind::Custom => "custom",
    }
}

/// The only argument most tools take: the session whose service to read, if any.
fn session_only() -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg() },
        "additionalProperties": false
    })
}

fn stats(io: &Io) -> Value {
    let stats = io.stats();
    let config = io.config();
    let misses: serde_json::Map<String, Value> = IoPriority::ALL
        .iter()
        .zip(stats.deadline_misses)
        .map(|(priority, count)| (priority.name().to_string(), json!(count)))
        .collect();
    json!({
        "submitted": stats.submitted,
        "completed": stats.completed,
        "failed": stats.failed,
        "cancelled": stats.cancelled,
        "queued": stats.queued,
        "in_flight": stats.in_flight,
        "threads": config.threads,
        "bytes_read": stats.bytes_read,
        "unclaimed_bytes": stats.unclaimed_bytes,
        "stored_bytes": stats.stored_bytes,
        "max_in_flight_bytes": config.max_in_flight_bytes,
        "decodes": stats.decodes,
        "io_thread_decodes": stats.io_thread_decodes,
        "decode_ns": stats.decode_ns,
        "device_reads": stats.device_reads,
        "coalesced": stats.coalesced,
        "coalesce_gap_bytes": config.coalesce_gap_bytes,
        "prefetch_share_pct": stats.prefetch_share_pct,
        "prefetch_bandwidth_pct": config.prefetch_bandwidth_pct,
        "promotions": stats.promotions,
        "deadline_misses": misses,
    })
}

fn residency(io: &Io, args: Args<'_>) -> Result<Value, ToolError> {
    let category = category_arg(args)?;
    let top = args
        .get("top")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .min(MAX_TOP) as usize;
    let report = io.residency().report();
    let categories: Vec<Value> = report
        .categories
        .iter()
        .filter(|usage| category.is_none_or(|c| usage.category == c))
        .map(|usage| {
            json!({
                "category": usage.category.name(),
                "used": usage.used,
                "budget": usage.budget,
                "items": usage.items,
                "pinned_bytes": usage.pinned_bytes,
                "over_budget": usage.used > usage.budget,
            })
        })
        .collect();
    let residents: Vec<Value> = io
        .residency()
        .residents(category, top)
        .iter()
        .map(|r| {
            json!({
                "id": r.id.to_string(),
                "category": r.category.name(),
                "level": r.level,
                "bytes": r.bytes,
                "score": r.score,
                "pinned": r.pinned,
            })
        })
        .collect();
    Ok(json!({
        "used": report.used,
        "budget": report.budget,
        "evictions": report.evictions,
        "evicted_bytes": report.evicted_bytes,
        "categories": categories,
        "residents": residents,
    }))
}

fn overlay(io: &Io) -> Value {
    let page = IoOverlay::from_io(io);
    let categories: Vec<Value> = page
        .categories
        .iter()
        .map(|row| {
            json!({
                "category": row.category.name(),
                "used_mb": mib(row.used),
                "budget_mb": mib(row.budget),
                "items": row.items,
                "fill_pct": row.fill_pct,
                "over_budget": row.over_budget,
            })
        })
        .collect();
    json!({
        "categories": categories,
        "queued": page.queued,
        "in_flight": page.in_flight,
        "prefetch_share_pct": page.prefetch_share_pct,
        "recent_misses": page.recent_misses.iter().map(miss).collect::<Vec<_>>(),
        "lines": page.lines(),
    })
}

impl AgentSurface for IoSurface {
    fn namespace(&self) -> &'static str {
        "io"
    }

    fn summary(&self) -> &'static str {
        "The IO service: queue and read counters, residency by category, recent deadline misses, the mount stack and the overlay's streaming page. Every tool reads the server's own service, or with `session` that headless session's."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "io_stats",
                "IO stats",
                "The IO service's counters: requests submitted, completed, failed and cancelled, the queue and reads in flight, bytes read, unclaimed and stored awaiting decode, decodes (and those on IO threads) with their time, device reads and coalesced requests, the prefetch share against io.prefetch_bandwidth_pct, promotions and deadline misses by priority.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bytes_read": {"type": "integer"}, "cancelled": {"type": "integer"}, "coalesce_gap_bytes": {"type": "integer"}, "coalesced": {"type": "integer"}, "completed": {"type": "integer"}, "deadline_misses": {"type": "object", "properties": {"background": {"type": "integer"}, "critical": {"type": "integer"}, "near": {"type": "integer"}, "prefetch": {"type": "integer"}, "visible": {"type": "integer"}}}, "decode_ns": {"type": "integer"}, "decodes": {"type": "integer"}, "device_reads": {"type": "integer"}, "failed": {"type": "integer"}, "in_flight": {"type": "integer"}, "io_thread_decodes": {"type": "integer"}, "max_in_flight_bytes": {"type": "integer"}, "prefetch_bandwidth_pct": {"type": "integer"}, "prefetch_share_pct": {"type": "integer"}, "promotions": {"type": "integer"}, "queued": {"type": "integer"}, "stored_bytes": {"type": "integer"}, "submitted": {"type": "integer"}, "threads": {"type": "integer"}, "unclaimed_bytes": {"type": "integer"}}, "required": ["bytes_read", "cancelled", "coalesce_gap_bytes", "coalesced", "completed", "deadline_misses", "decode_ns", "decodes", "device_reads", "failed", "in_flight", "io_thread_decodes", "max_in_flight_bytes", "prefetch_bandwidth_pct", "prefetch_share_pct", "promotions", "queued", "stored_bytes", "submitted", "threads", "unclaimed_bytes"]}))
            .input(session_only()),
            ToolDesc::new(
                "io_residency",
                "Residency by category",
                "Each streaming category's budget and use, and the largest resident assets with their finest level, bytes, eviction score (lower goes first) and whether they are pinned. `category` keeps one category; `top` caps the assets (default 50).",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"budget": {"type": "integer"}, "categories": {"type": "array", "items": {"type": "object", "properties": {"budget": {"type": "integer"}, "category": {"type": "string"}, "items": {"type": "integer"}, "over_budget": {"type": "boolean"}, "pinned_bytes": {"type": "integer"}, "used": {"type": "integer"}}}}, "evicted_bytes": {"type": "integer"}, "evictions": {"type": "integer"}, "residents": {"type": "array"}, "used": {"type": "integer"}}, "required": ["budget", "categories", "evicted_bytes", "evictions", "residents", "used"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "category": { "enum": StreamCategory::ALL.iter().map(|c| c.name()).collect::<Vec<_>>() },
                    "top": { "type": "integer", "minimum": 0, "maximum": MAX_TOP }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "io_misses",
                "Recent deadline misses",
                "The most recent requests that finished after their deadline, newest first: what was read, its priority, category and tag, and how late it was.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"misses": {"type": "array"}}, "required": ["misses"]}))
            .input(session_only()),
            ToolDesc::new(
                "io_mounts",
                "Mount stack",
                "The IO service's mounts, highest priority first: id, name, priority, kind (package, loose, memory, mod or custom) and whether it is a verified signed package.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"mounts": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "integer"}, "kind": {"type": "string"}, "name": {"type": "string"}, "priority": {"type": "integer"}, "verified": {"type": "boolean"}}}}}, "required": ["mounts"]}))
            .version(2)
            .input(session_only()),
            ToolDesc::new(
                "io_overlay",
                "Streaming overlay page",
                "The diagnostics overlay's streaming page as data and as text lines: residency per category with fill, the queue, the prefetch share and the newest deadline misses.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"categories": {"type": "array", "items": {"type": "object", "properties": {"budget_mb": {"type": "number"}, "category": {"type": "string"}, "fill_pct": {"type": "integer"}, "items": {"type": "integer"}, "over_budget": {"type": "boolean"}, "used_mb": {"type": "number"}}}}, "in_flight": {"type": "integer"}, "lines": {"type": "array", "items": {"type": "string"}}, "prefetch_share_pct": {"type": "integer"}, "queued": {"type": "integer"}, "recent_misses": {"type": "array"}}, "required": ["categories", "in_flight", "lines", "prefetch_share_pct", "queued", "recent_misses"]}))
            .input(session_only()),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let io = self.io(args)?;
        let value = match tool {
            "io_stats" => stats(&io),
            "io_residency" => residency(&io, args)?,
            "io_misses" => {
                let mut misses = io.recent_misses();
                misses.reverse();
                json!({ "misses": misses.iter().map(miss).collect::<Vec<_>>() })
            }
            "io_mounts" => {
                let mounts: Vec<Value> = io
                    .vfs()
                    .mounts()
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id.raw(),
                            "name": m.name,
                            "priority": m.priority,
                            "kind": kind_name(m.kind),
                            "verified": m.verified,
                        })
                    })
                    .collect();
                json!({ "mounts": mounts })
            }
            "io_overlay" => overlay(&io),
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Deadline, IoConfig, IoRequest, LoadingScope, MemoryMount};
    use euc_agent_surface::{Grants, Registry};
    use euc_asset_db::AssetId;
    use std::time::Instant;

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    /// A service that has read one late texture and one mesh.
    fn service() -> Arc<Io> {
        let vfs = Arc::new(Vfs::new());
        let mount = MemoryMount::new("mem");
        mount.insert_asset(AssetId(1), 0, vec![0u8; 4096]);
        mount.insert_asset(AssetId(2), 0, vec![0u8; 1024]);
        vfs.mount(Box::new(mount), 5);
        let io = Arc::new(Io::new(
            vfs,
            Arc::new(ResidencyManager::new([1 << 20; 7])),
            IoConfig::default(),
        ));
        let scope = LoadingScope::begin("test");
        io.request(
            IoRequest::asset(AssetId(1), 0, IoPriority::Visible)
                .with_category(StreamCategory::Textures)
                .with_deadline(Deadline::By(Instant::now()))
                .with_tag("hero"),
        )
        .wait(&scope)
        .unwrap();
        io.request(
            IoRequest::asset(AssetId(2), 0, IoPriority::Near)
                .with_category(StreamCategory::Geometry),
        )
        .wait(&scope)
        .unwrap();
        io
    }

    fn registry(io: Arc<Io>) -> Registry {
        let mut registry = Registry::new(Grants::all());
        registry.register(IoSurface::with_io(io)).unwrap();
        registry
    }

    #[test]
    fn a_session_needs_a_host_that_runs_sessions() {
        let mut registry = registry(service());
        let err = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap_err();
        assert!(err.to_string().contains("no sessions"), "{err}");
    }

    #[test]
    fn io_stats_counts_reads_and_misses() {
        let mut registry = registry(service());
        let stats = call(&mut registry, "io_stats", json!({})).unwrap();
        assert_eq!(stats["completed"], 2);
        assert_eq!(stats["bytes_read"], 5120);
        assert_eq!(stats["device_reads"], 2);
        assert_eq!(stats["deadline_misses"]["visible"], 1);
        assert_eq!(stats["deadline_misses"]["near"], 0);
        assert_eq!(stats["prefetch_bandwidth_pct"], 30);
    }

    #[test]
    fn io_residency_lists_categories_and_largest_assets() {
        let mut registry = registry(service());
        let all = call(&mut registry, "io_residency", json!({})).unwrap();
        assert_eq!(all["used"], 5120);
        assert_eq!(all["categories"].as_array().unwrap().len(), 7);
        let residents = all["residents"].as_array().unwrap();
        assert_eq!(residents.len(), 2);
        assert_eq!(residents[0]["id"], AssetId(1).to_string(), "largest first");
        assert_eq!(residents[0]["category"], "textures");
        let geometry = call(
            &mut registry,
            "io_residency",
            json!({ "category": "geometry", "top": 5 }),
        )
        .unwrap();
        assert_eq!(geometry["categories"][0]["used"], 1024);
        assert_eq!(geometry["residents"].as_array().unwrap().len(), 1);
        let err = call(
            &mut registry,
            "io_residency",
            json!({ "category": "socks" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("category"), "{err}");
    }

    #[test]
    fn io_misses_and_mounts_and_overlay() {
        let mut registry = registry(service());
        let misses = call(&mut registry, "io_misses", json!({})).unwrap();
        let misses = misses["misses"].as_array().unwrap();
        assert_eq!(misses.len(), 1);
        assert_eq!(misses[0]["tag"], "hero");
        assert_eq!(misses[0]["priority"], "visible");
        assert_eq!(misses[0]["source"]["asset"], AssetId(1).to_string());
        let mounts = call(&mut registry, "io_mounts", json!({})).unwrap();
        assert_eq!(mounts["mounts"][0]["name"], "mem");
        assert_eq!(mounts["mounts"][0]["kind"], "memory");
        assert_eq!(mounts["mounts"][0]["priority"], 5);
        assert_eq!(mounts["mounts"][0]["verified"], false);
        let page = call(&mut registry, "io_overlay", json!({})).unwrap();
        assert_eq!(page["categories"].as_array().unwrap().len(), 7);
        assert_eq!(page["recent_misses"][0]["tag"], "hero");
        assert!(page["lines"].as_array().unwrap().len() >= 10);
    }

    #[test]
    fn the_project_service_mounts_content() {
        let root = std::env::temp_dir().join(format!("euc_io_surface_{}", std::process::id()));
        std::fs::create_dir_all(root.join("content")).unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(IoSurface::new(&root)).unwrap();
        let mounts = call(&mut registry, "io_mounts", json!({})).unwrap();
        assert_eq!(mounts["mounts"][0]["kind"], "loose");
        let stats = call(&mut registry, "io_stats", json!({})).unwrap();
        assert_eq!(stats["submitted"], 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
