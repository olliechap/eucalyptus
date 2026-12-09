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
    /// The byte to start at, 0 or more: a 64-bit count, so a resource past 4 GiB pages to its
    /// end. Default 0.
    #[reflect(hint(range(min = 0)))]
    offset: Option<i64>,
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
        let mut offset = match args.offset.unwrap_or(0) {
            offset if offset < 0 => return Err(ToolError::invalid("/offset", "0 or more")),
            offset => offset as u64,
        };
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
            // An offset inside a character starts at the next one.
            let skip = bytes
                .iter()
                .take_while(|&&b| b & 0xC0 == 0x80)
                .count()
                .min(3);
            if skip > 0 {
                bytes.drain(..skip);
                offset += skip as u64;
            }
            // End the page on a character boundary; the next page starts there.
            let valid = match std::str::from_utf8(&bytes) {
                Ok(_) => bytes.len(),
                Err(err) => err.valid_up_to(),
            };
            if valid == 0 && !bytes.is_empty() {
                // A limit shorter than the first character still takes that character whole,
                // so every page advances (MCP-31).
                let width = utf8_width(bytes[0]);
                if let Some((whole, _)) = self.resources.read_range(&args.uri, offset, width) {
                    bytes = whole;
                }
                if std::str::from_utf8(&bytes).is_err() {
                    // Not UTF-8 at all here: one byte, so the read still moves on.
                    bytes.truncate(1);
                }
            } else {
                bytes.truncate(valid);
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
            page["text"] = Value::String(String::from_utf8_lossy(&bytes).into_owned());
        } else {
            page["base64"] = Value::String(crate::mcp::base64(&bytes));
        }
        Ok(page)
    }
}

/// The length of the UTF-8 character `lead` starts: 1 for a byte that starts none.
fn utf8_width(lead: u8) -> usize {
    match lead {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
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
        vec![Self::resource_list_tool().output(serde_json::json!({"type": "object", "properties": {"max_bytes": {"type": "integer"}, "offset": {"type": "integer"}, "resources": {"type": "array"}, "total": {"type": "integer"}, "used_bytes": {"type": "integer"}}, "required": ["max_bytes", "offset", "resources", "total", "used_bytes"]})), Self::resource_read_tool()]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read(surface: &ResourceSurface, uri: &str, offset: u64, limit: u32) -> Value {
        surface
            .resource_read(ReadArgs {
                uri: uri.to_string(),
                offset: Some(offset as i64),
                limit: Some(limit),
            })
            .unwrap()
    }

    #[test]
    fn a_page_cut_inside_a_character_still_advances() {
        let resources = Resources::in_memory(1 << 20);
        let text = "aé€😀b";
        let uri = resources
            .put("result", "t", "text/plain", text.as_bytes())
            .unwrap()
            .uri;
        let surface = ResourceSurface::new(resources);
        for limit in [1, 2, 3] {
            let mut out = String::new();
            let mut offset = Some(0);
            let mut pages = 0;
            while let Some(at) = offset {
                let page = read(&surface, &uri, at, limit);
                out.push_str(page["text"].as_str().unwrap());
                offset = page["next_offset"].as_u64();
                assert!(
                    offset.is_none_or(|next| next > at),
                    "limit {limit}: stuck at {at}"
                );
                pages += 1;
                assert!(pages <= text.len(), "limit {limit}: {pages} pages");
            }
            assert_eq!(out, text, "limit {limit}");
        }
        // An offset inside `€` starts at the next character.
        let page = read(&surface, &uri, 4, 8);
        assert_eq!(page["offset"], 6);
        assert!(page["text"].as_str().unwrap().starts_with('😀'), "{page}");
    }

    #[test]
    fn a_negative_offset_is_refused() {
        let resources = Resources::in_memory(1 << 20);
        let uri = resources
            .put("result", "t", "text/plain", b"short")
            .unwrap()
            .uri;
        let surface = ResourceSurface::new(resources);
        let err = surface
            .resource_read(ReadArgs {
                uri,
                offset: Some(-1),
                limit: Some(8),
            })
            .unwrap_err();
        match err {
            ToolError::InvalidInput { pointer, .. } => assert_eq!(pointer, "/offset"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_offset_past_u32_is_taken() {
        let resources = Resources::in_memory(1 << 20);
        let uri = resources
            .put("result", "t", "text/plain", b"short")
            .unwrap()
            .uri;
        let surface = ResourceSurface::new(resources);
        let page = read(&surface, &uri, u64::from(u32::MAX) + 10, 8);
        assert_eq!(page["offset"], 5);
        assert_eq!(page["text"], "");
        assert!(page["next_offset"].is_null());
    }
}
