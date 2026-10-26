//! `resource_*`: results too large to return inline, read back in pages (MCP-07).
//!
//! The server holds every tool result to `mcp.inline_result_max_bytes`. A larger result goes to
//! the project's resource store ([`Resources`], capped by `mcp.resource_store_max_mb`) and the
//! call returns its `euc://` URI instead. MCP clients read it with `resources/read`; a model
//! whose harness does not show resources pages through it with `resource_read`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use euc_agent_surface::resources::{DEFAULT_INLINE_MAX_BYTES, DEFAULT_STORE_MAX_MB, RESOURCE_DIR};
use euc_agent_surface::{
    agent_tool, AgentSurface, Args, CallContext, ToolDesc, ToolError, ToolOutput,
};
use euc_agent_surface::{ResourceInfo, Resources};
use euc_reflect::settings::{SettingValue, Values};
use euc_reflect::Reflect;
use serde_json::{json, Value};

/// The store's settings from the project's saved values (`config/engine-mcp.ron`). Unset keys
/// keep the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceSettings {
    /// `mcp.inline_result_max_bytes`.
    pub inline_max_bytes: usize,
    /// `mcp.resource_store_max_mb`.
    pub store_max_mb: u64,
}

impl Default for ResourceSettings {
    fn default() -> Self {
        Self {
            inline_max_bytes: DEFAULT_INLINE_MAX_BYTES,
            store_max_mb: DEFAULT_STORE_MAX_MB,
        }
    }
}

impl ResourceSettings {
    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        };
        let mut out = Self::default();
        if let Some(bytes) = int("mcp.inline_result_max_bytes") {
            out.inline_max_bytes = bytes.clamp(1024, 1 << 20) as usize;
        }
        if let Some(mb) = int("mcp.resource_store_max_mb") {
            out.store_max_mb = mb.clamp(256, 1 << 20);
        }
        out
    }

    /// Reads `config/engine-mcp.ron` under the project root; the defaults when it is missing
    /// or does not read.
    pub fn load(root: &Path) -> Self {
        std::fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }
}

/// A new store for one server over the project at `root`, in a directory of its own under
/// [`RESOURCE_DIR`], with the project's limits.
pub fn project_resources(root: &Path) -> Resources {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let settings = ResourceSettings::load(root);
    let max = settings.store_max_mb.saturating_mul(1 << 20);
    let dir = root.join(RESOURCE_DIR);
    let name = format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    Resources::sweep_stale(&dir);
    Resources::on_disk(dir.join(name), max)
        .unwrap_or_else(|_| Resources::in_memory(max))
        .with_inline_max(settings.inline_max_bytes)
}

/// Lists and pages through the resource store.
pub struct ResourceSurface {
    resources: Resources,
}

impl ResourceSurface {
    pub fn new(resources: Resources) -> Self {
        Self { resources }
    }

    /// The most bytes one page carries: half the inline limit, so a page of escaped text or
    /// base64 still fits inline.
    fn page_max(&self) -> u64 {
        self.resources.inline_max_bytes() as u64 / 2
    }
}

fn describe(info: &ResourceInfo) -> Value {
    json!({ "uri": info.uri, "name": info.name, "mimeType": info.mime, "bytes": info.bytes })
}

/// Whether a resource of `mime` reads as text.
pub(crate) fn is_text(mime: &str) -> bool {
    mime.starts_with("text/") || mime == "application/json"
}

#[derive(Reflect)]
struct ListArgs {
    /// Resources to skip, most recent first. Default 0.
    offset: Option<u32>,
    /// At most this many. Default 50.
    limit: Option<u32>,
}

#[derive(Reflect)]
struct ReadArgs {
    /// The resource's `euc://` URI from the result that stored it.
    uri: String,
    /// The byte to start at. Default 0.
    offset: Option<u32>,
    /// At most this many bytes; at most half of `mcp.inline_result_max_bytes`, the default.
    limit: Option<u32>,
}

impl ResourceSurface {
    /// Lists the stored results too large to return inline, most recent first: URI, what made it, type and size, with the store's use against its cap.
    #[agent_tool(name = "resource_list", title = "List stored results", permission = CatalogueRead, version = 1)]
    fn resource_list(&self, args: ListArgs) -> Result<Value, ToolError> {
        let all = self.resources.list();
        let offset = args.offset.unwrap_or(0) as usize;
        let limit = args.limit.unwrap_or(50).clamp(1, 200) as usize;
        let page: Vec<Value> = all.iter().skip(offset).take(limit).map(describe).collect();
        Ok(json!({
            "total": all.len(),
            "offset": offset,
            "resources": page,
            "used_bytes": self.resources.used_bytes(),
            "max_bytes": self.resources.max_bytes()
        }))
    }

    /// Reads a page of a stored result by its euc:// URI: text for JSON and text, base64 otherwise. Call again from `next_offset` until it is null.
    #[agent_tool(name = "resource_read", title = "Read a stored result", permission = CatalogueRead, version = 1, example = r#"{"uri": "euc://result/0123456789abcdef0123456789abcdef", "offset": 0, "limit": 8192}"#)]
    fn resource_read(&self, args: ReadArgs) -> Result<Value, ToolError> {
        let Some(info) = self.resources.info(&args.uri) else {
            return Err(ToolError::not_found(
                format!("resource `{}`", args.uri),
                "Stored results live as long as the server and the store drops the oldest past mcp.resource_store_max_mb; resource_list shows what is there.",
            ));
        };
        let offset = u64::from(args.offset.unwrap_or(0));
        let limit = args
            .limit
            .map_or(u64::MAX, u64::from)
            .clamp(1, self.page_max());
        let Some((mut bytes, total)) = self.resources.read_range(&args.uri, offset, limit as usize)
        else {
            return Err(ToolError::not_found(
                format!("resource `{}`", args.uri),
                "It was dropped while being read; call the tool that made it again.",
            ));
        };
        let text = is_text(&info.mime);
        if text {
            // End the page on a character boundary; the next page starts there.
            while std::str::from_utf8(&bytes).is_err() && !bytes.is_empty() {
                bytes.pop();
            }
        }
        let end = offset.min(total) + bytes.len() as u64;
        let mut page = json!({
            "uri": info.uri,
            "mimeType": info.mime,
            "bytes": total,
            "offset": offset.min(total),
            "next_offset": (end < total).then_some(end)
        });
        if text {
            page["text"] = Value::String(String::from_utf8(bytes).unwrap_or_default());
        } else {
            page["base64"] = Value::String(crate::mcp::base64(&bytes));
        }
        Ok(page)
    }
}

impl AgentSurface for ResourceSurface {
    fn namespace(&self) -> &'static str {
        "resource"
    }

    fn summary(&self) -> &'static str {
        "Results too large to return inline, such as captures and dumps: list them and read them in pages by their euc:// URIs."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![Self::resource_list_tool(), Self::resource_read_tool()]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "resource_list" => self.resource_list_call(args, ctx),
            "resource_read" => self.resource_read_call(args, ctx),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}
