//! The Model Context Protocol over stdio: JSON-RPC 2.0, one message per line.
//!
//! The server answers `initialize`, `ping`, `tools/list`, `tools/call`, `prompts/list`,
//! `prompts/get`, `resources/list`, `resources/read`, `resources/templates/list`, and, on a
//! server made [`McpServer::with_live_resources`], `resources/subscribe` and
//! `resources/unsubscribe` (MCP-12, [`Subscriptions`]). It never sends requests of its own; its
//! notifications are `notifications/tools/list_changed`, when a studio starts or stops serving
//! its tools, and `notifications/resources/updated`, when a subscribed task changes. Tool
//! failures come back as results with `isError: true` and a message written for the model, so
//! it can correct the call.
//!
//! A client picks a tool profile (MCP-12) with `eucalyptus/profile` in `initialize` `_meta`;
//! `tools/list` then lists that profile's tools and the discovery tools.
//!
//! A tool result carries at most `mcp.inline_result_max_bytes` inline: its JSON text and the
//! base64 of the images it sends whole. A larger value goes to the resource store
//! ([`Resources`]) and the result carries its `euc://` URI, a preview and a hint to read it
//! with `resource_read`; a larger image goes there too, and the result carries a PNG thumbnail
//! that fits, at most 256 px a side. `structuredContent` repeats the same (small) value.

use std::io::{self, BufRead, Write};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_agent_surface::{
    AuditEntry, CallContext, Outcome, Permission, Registry, ResourceInfo, Resources, ToolError,
    ToolOutput,
};
use euc_agents::{ContentAgent, CONTENT_AGENTS};
use serde_json::{json, Value};

use crate::subscriptions::Subscriptions;

/// What a live task resource needs: the permission `tasks_get` needs (MCP-42).
const LIVE_TASK_PERMISSION: Permission = Permission::CatalogueRead;
/// The JSON-RPC error code of a live resource the connection may not read (MCP-42), in the
/// range JSON-RPC leaves to servers.
const PERMISSION_DENIED: i64 = -32003;

/// Protocol revisions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Sent at `initialize`. Harnesses show it to the model before any tool call.
const INSTRUCTIONS: &str = "Tools for the Eucalyptus game engine in this project. Use them to read engine status and module specs (engine_*), inspect and preview assets such as meshes and images (asset_*), run throwaway headless worlds you can step, query, snapshot and restore (session_*, ecs_*), and read or update the project's task board (tasks_*). Start with engine_status. Tool names are <namespace>_<verb>; surface_search finds tools by keyword.

The task board is shared with the people using the Eucalyptus studio. When asked to work on a task: read it with tasks_get, set it to in_progress with tasks_update, add short notes at milestones, and when you finish, set it to review with a note that says what changed and how to check it, write_set with the files you changed, and checks with the gates and tests you ran. A person marks it done after review.

When a person has the Eucalyptus studio open and lets agents drive it, its editor tools appear here too (editor_*): its commands, such as editor_cmd_world_editor_find and editor_invoke with world_editor.place, its history, selection and staged review. Call editor_status first. Your studio changes are staged for the person to accept or reject; name a `run` after your task so they form one group. The placement, dressing, lighting, terrain, foliage and procgen prompts are briefs for suggestions made that way.

engine_spec_search, engine_decision_search and engine_symbol_search find spec sections, design decisions and public symbols. surface_profiles lists tool profiles: sets of tools for one kind of task.

Sessions live in memory and never change the project. Every call is recorded in .eucalyptus/audit.jsonl, which the studio shows.";

/// Sent when the tools a client may call changed: a studio started or stopped serving.
const TOOLS_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;

/// The client name an MCP client may not take: it is the person at the studio, whose changes
/// are never staged.
const RESERVED_CLIENT: &str = "studio";

/// Results the server keeps when the registry has no store of its own.
const FALLBACK_STORE_BYTES: u64 = 256 << 20;
/// Characters of a stored result's text that its inline summary previews.
const PREVIEW_CHARS: usize = 1024;
/// Inline bytes kept back for each stored image's link.
const LINK_BYTES: usize = 512;
/// Sides a thumbnail tries, largest first.
const THUMBNAIL_SIDES: [u32; 4] = [256, 128, 64, 32];
/// Resources per `resources/list` page.
const RESOURCE_PAGE: usize = 50;

/// One MCP connection over a [`Registry`].
pub struct McpServer {
    registry: Registry,
    /// Where results too large to return inline go: the registry's store, or one in memory.
    resources: Resources,
    client: String,
    protocol: &'static str,
    /// `initialize` has been answered, so notifications may be sent.
    initialized: bool,
    /// A second `initialize` is refused: the transport made this connection for one client.
    single_initialize: bool,
    /// `initialize` presents the token in its `_meta`, when the registry needs one.
    meta_token: bool,
    /// Live resources and this connection's subscriptions to them, when the transport can
    /// send notifications.
    subscriptions: Option<Subscriptions>,
}

impl McpServer {
    pub fn new(registry: Registry) -> Self {
        let resources = registry
            .resources()
            .cloned()
            .unwrap_or_else(|| Resources::in_memory(FALLBACK_STORE_BYTES));
        Self {
            registry,
            resources,
            client: "unknown".into(),
            protocol: PROTOCOL_VERSIONS[0],
            initialized: false,
            single_initialize: false,
            meta_token: true,
            subscriptions: None,
        }
    }

    /// Serves the project's tasks at `root` as live resources a client may subscribe to
    /// (MCP-12). Only a transport that can send messages of its own, as stdio can, offers it.
    pub fn with_live_resources(mut self, root: &std::path::Path) -> Self {
        self.subscriptions = Some(Subscriptions::new(root));
        self
    }

    /// The `notifications/resources/updated` lines for subscribed resources that changed
    /// since the last poll ([`Subscriptions::poll`]).
    pub fn poll_updates(&self) -> Vec<String> {
        // A connection that may not read tasks hears of none (MCP-42).
        if !self.registry.permits(LIVE_TASK_PERMISSION) {
            return Vec::new();
        }
        self.subscriptions
            .as_ref()
            .map(|subs| subs.poll().iter().map(Value::to_string).collect())
            .unwrap_or_default()
    }

    /// Refuses every `initialize` after the first. A transport that binds a connection to the
    /// client that opened it, as HTTP binds a session to its token, sets this so the client
    /// cannot start over inside it.
    pub fn single_initialize(mut self) -> Self {
        self.single_initialize = true;
        self
    }

    /// Ignores a token in `initialize` `_meta`: the transport carries the client's token itself
    /// and has already checked it, so nothing in a message body may replace it.
    pub fn without_meta_token(mut self) -> Self {
        self.meta_token = false;
        self
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The store oversized results go to.
    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    /// Presents a token the transport carried, such as an HTTP `Authorization` header, when
    /// the registry needs one. A refused token is logged; calls then fail as unauthorised.
    pub fn present_token(&mut self, token: &str) {
        if self.registry.needs_token()
            && let Err(error) = self.registry.present_token(token)
        {
            eprintln!("eucalyptus-mcp: the client's token was refused: {error}");
        }
    }

    /// The client's name from `initialize`, such as `claude-code`.
    pub fn client(&self) -> &str {
        &self.client
    }

    /// Reads messages from stdin and writes replies to stdout until stdin closes.
    /// Nothing else may write to stdout; logs go to stderr.
    pub fn serve_stdio(&mut self) -> io::Result<()> {
        self.read_stdin(|_| {})
    }

    /// Serves stdio as [`McpServer::serve_stdio`] does, and calls `watch` with the client's
    /// name about once a second on another thread once the client has initialized. When
    /// `watch` returns true, the client is told the tool list changed, so it lists the tools
    /// again. `watch` is dropped when stdin closes.
    pub fn serve_stdio_watching(
        &mut self,
        mut watch: impl FnMut(&str) -> bool + Send + 'static,
    ) -> io::Result<()> {
        let client: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let (stop, stopped) = channel::<()>();
        let subscriptions = self.subscriptions.clone();
        let watcher = {
            let client = Arc::clone(&client);
            euc_platform::spawn_guarded(
                std::thread::Builder::new().name("mcp-watch".into()),
                move || {
                    // Wakes once a second until the read loop ends and drops `stop`.
                    while let Err(RecvTimeoutError::Timeout) =
                        stopped.recv_timeout(Duration::from_secs(1))
                    {
                        let name = client.lock().ok().and_then(|name| name.clone());
                        if let Some(name) = name
                            && watch(&name)
                        {
                            let _ = write_line(TOOLS_CHANGED);
                        }
                        for update in subscriptions.iter().flat_map(Subscriptions::poll) {
                            let _ = write_line(&update.to_string());
                        }
                    }
                },
            )?
        };
        let result = self.read_stdin(|server| {
            if let Ok(mut name) = client.lock() {
                *name = server.initialized.then(|| server.client.clone());
            }
        });
        drop(stop);
        let _ = watcher.join();
        result
    }

    fn read_stdin(&mut self, mut after: impl FnMut(&Self)) -> io::Result<()> {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            if let Some(reply) = self.handle_line(&line?) {
                write_line(&reply)?;
            }
            for update in self.poll_updates() {
                write_line(&update)?;
            }
            after(self);
        }
        Ok(())
    }

    /// Handles one line: a message or a batch. Returns the reply line, if there is one.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if batch.is_empty() => {
                Some(error_reply(Value::Null, -32600, "empty batch".into()))
            }
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch
                    .into_iter()
                    .filter_map(|message| self.handle(message))
                    .collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(message) => self.handle(message),
            Err(err) => Some(error_reply(
                Value::Null,
                -32700,
                format!("parse error: {err}"),
            )),
        };
        reply.map(|reply| reply.to_string())
    }

    /// Handles one JSON-RPC message. Notifications and responses get no reply.
    pub fn handle(&mut self, message: Value) -> Option<Value> {
        if !message.is_object() {
            return Some(error_reply(Value::Null, -32600, "invalid request".into()));
        }
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            let is_response = message.get("result").is_some() || message.get("error").is_some();
            return match id {
                Some(id) if !is_response => {
                    Some(error_reply(id, -32600, "invalid request: no method".into()))
                }
                _ => None,
            };
        };
        let id = id?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" if self.initialized && self.single_initialize => Err((
                -32600,
                "this session is already initialized; start a new one to initialize again".into(),
            )),
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => self.tools_call(&params),
            "prompts/list" => Ok(prompts_list()),
            "prompts/get" => self.prompts_get(&params),
            "resources/list" => Ok(self.resources_list(&params)),
            "resources/read" => self.resources_read(&params),
            "resources/templates/list" => Ok(json!({
                "resourceTemplates": if self.subscriptions.is_some() && self.registry.permits(LIVE_TASK_PERMISSION) {
                    Subscriptions::templates()
                } else {
                    json!([])
                }
            })),
            "resources/subscribe" => self.resources_subscribe(&params, true),
            "resources/unsubscribe" => self.resources_subscribe(&params, false),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => error_reply(id, code, message),
        })
    }

    fn initialize(&mut self, params: &Value) -> Value {
        if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
            self.client = client_name(name);
        }
        if self.meta_token
            && let Some(token) = params
                .pointer("/_meta/eucalyptus~1token")
                .and_then(Value::as_str)
            && self.registry.needs_token()
            && let Err(error) = self.registry.present_token(token)
        {
            eprintln!("eucalyptus-mcp: the client's token was refused: {error}");
        }
        if let Some(profile) = params
            .pointer("/_meta/eucalyptus~1profile")
            .and_then(Value::as_str)
            && let Err(error) = self.registry.use_profile(Some(profile))
        {
            eprintln!("eucalyptus-mcp: listing every tool: {error}");
        }
        self.initialized = true;
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        self.protocol = PROTOCOL_VERSIONS
            .into_iter()
            .find(|version| Some(*version) == asked)
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": self.protocol,
            "capabilities": {
                "tools": { "listChanged": true },
                "prompts": { "listChanged": false },
                "resources": { "subscribe": self.subscriptions.is_some(), "listChanged": false }
            },
            "serverInfo": {
                "name": euc_agents::SERVER_NAME,
                "title": "Eucalyptus engine",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": INSTRUCTIONS
        })
    }

    fn tools_list(&mut self) -> Value {
        self.registry.refresh();
        let tools: Vec<Value> = self
            .registry
            .listed_tools()
            .into_iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "title": tool.title,
                    "description": tool.summary,
                    "inputSchema": tool.input,
                    "annotations": {
                        "title": tool.title,
                        "readOnlyHint": tool.permission.is_read(),
                        "openWorldHint": false
                    }
                })
            })
            .collect();
        json!({ "tools": tools })
    }

    fn tools_call(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err((-32602, "tools/call needs `name`".into()));
        };
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        let ctx = CallContext::new(self.client.clone());
        self.registry.refresh();
        match self.registry.call(name, &args, &ctx) {
            Ok(output) => Ok(self.tool_result(name, output)),
            Err(error @ ToolError::UnknownTool { .. }) => Err((-32602, error.to_string())),
            Err(error) => Ok(json!({
                "content": [{ "type": "text", "text": error.to_string() }],
                "isError": true
            })),
        }
    }

    /// The result of a call to `tool`, held to the inline limit: what does not fit goes to the
    /// resource store.
    fn tool_result(&self, tool: &str, output: ToolOutput) -> Value {
        let max = self.resources.inline_max_bytes();
        let mut value = output.value;
        let mut text = value.to_string();
        let mut stored = Vec::new();
        if text.len() > max {
            value = match self.resources.put(
                "result",
                &format!("result of {tool}"),
                "application/json",
                text.as_bytes(),
            ) {
                Ok(info) => {
                    let summary = stored_summary(&info, &text, max);
                    stored.push(info);
                    summary
                }
                Err(error) => json!({
                    "error": format!("the result was {} bytes, over mcp.inline_result_max_bytes ({max}), and could not be stored: {error}", text.len()),
                    "preview": preview(&text)
                }),
            };
            text = value.to_string();
        }
        let mut budget = max
            .saturating_sub(text.len())
            .saturating_sub(LINK_BYTES * output.images.len());
        let mut content = vec![json!({ "type": "text", "text": text })];
        for image in &output.images {
            let data = base64(&image.bytes);
            if data.len() <= budget {
                budget -= data.len();
                content.push(json!({ "type": "image", "data": data, "mimeType": image.mime }));
                continue;
            }
            if let Ok(info) = self.resources.put(
                "image",
                &format!("image from {tool}"),
                image.mime,
                &image.bytes,
            ) {
                stored.push(info);
            }
            if let Some(thumb) = thumbnail(&image.bytes, budget) {
                budget -= thumb.len();
                content.push(json!({ "type": "image", "data": thumb, "mimeType": "image/png" }));
            }
        }
        for info in &stored {
            content.push(self.link(info));
        }
        let mut result = json!({ "content": content, "isError": false });
        // Structured content arrived in 2025-06-18 and must be an object.
        if self.protocol >= "2025-06-18" && value.is_object() {
            result["structuredContent"] = value;
        }
        result
    }

    /// A content item naming a stored resource: a `resource_link` from 2025-06-18, text before.
    fn link(&self, info: &ResourceInfo) -> Value {
        if self.protocol >= "2025-06-18" {
            json!({
                "type": "resource_link",
                "uri": info.uri,
                "name": info.name,
                "mimeType": info.mime,
                "size": info.bytes
            })
        } else {
            json!({
                "type": "text",
                "text": format!(
                    "Stored as {} ({}, {} bytes); read it with resource_read.",
                    info.uri, info.mime, info.bytes
                )
            })
        }
    }

    fn resources_list(&self, params: &Value) -> Value {
        let all = self.resources.list();
        let start = params
            .get("cursor")
            .and_then(Value::as_str)
            .and_then(|cursor| cursor.parse::<usize>().ok())
            .unwrap_or(0);
        let resources: Vec<Value> = all
            .iter()
            .skip(start)
            .take(RESOURCE_PAGE)
            .map(|info| {
                json!({
                    "uri": info.uri,
                    "name": info.name,
                    "mimeType": info.mime,
                    "size": info.bytes
                })
            })
            .collect();
        let mut reply = json!({ "resources": resources });
        // The cursor is the client's: past the end it gives an empty page, never an overflow.
        let next = start.saturating_add(RESOURCE_PAGE);
        if next < all.len() {
            reply["nextCursor"] = Value::String(next.to_string());
        }
        reply
    }

    fn resources_subscribe(&self, params: &Value, on: bool) -> Result<Value, (i64, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or((-32602, "resources/subscribe needs `uri`".to_string()))?;
        let Some(subs) = self.subscriptions.as_ref() else {
            return Err((
                -32601,
                "this connection sends no notifications, so it takes no subscriptions; use stdio"
                    .into(),
            ));
        };
        if on {
            self.admit_live("resources/subscribe", uri)?;
            subs.subscribe(uri)?;
        } else {
            subs.unsubscribe(uri);
        }
        Ok(json!({}))
    }

    /// Lets a live task read or subscription through when the connection's grants and token
    /// allow what `tasks_get` needs, and writes it to the audit log as a call is written
    /// (MCP-42).
    fn admit_live(&self, method: &str, uri: &str) -> Result<(), (i64, String)> {
        let allowed = self.registry.permits(LIVE_TASK_PERMISSION);
        let refusal = format!(
            "{method} of {uri} needs the `{}` permission, which this connection is not granted",
            LIVE_TASK_PERMISSION.as_str()
        );
        if let Some(audit) = self.registry.audit() {
            let mut entry = AuditEntry::new(&self.client, method, &json!({ "uri": uri }));
            entry.token = self.registry.token().map(|claims| claims.id_hex());
            if !allowed {
                entry.outcome = Outcome::Denied;
                entry.error = Some(refusal.clone());
            }
            if let Err(error) = audit.append(&entry) {
                eprintln!(
                    "eucalyptus-mcp: audit log {} not written: {error}",
                    audit.path().display()
                );
            }
        }
        if allowed {
            Ok(())
        } else {
            Err((PERMISSION_DENIED, refusal))
        }
    }

    fn resources_read(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or((-32602, "resources/read needs `uri`".to_string()))?;
        if let Some(subs) = self.subscriptions.as_ref()
            && Subscriptions::is_live(uri)
        {
            self.admit_live("resources/read", uri)?;
            let text = subs
                .read(uri)
                .ok_or_else(|| (-32002, format!("resource not found: {uri}")))?;
            return Ok(
                json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }] }),
            );
        }
        let (Some(info), Some(bytes)) = (self.resources.info(uri), self.resources.read(uri)) else {
            return Err((-32002, format!("resource not found: {uri}")));
        };
        let mut contents = json!({ "uri": info.uri, "mimeType": info.mime });
        match String::from_utf8(bytes) {
            Ok(text) if crate::resources::is_text(&info.mime) => contents["text"] = text.into(),
            Ok(text) => contents["blob"] = base64(text.as_bytes()).into(),
            Err(err) => contents["blob"] = base64(err.as_bytes()).into(),
        }
        Ok(json!({ "contents": [contents] }))
    }

    fn prompts_get(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let task_id = |key: &str| {
            params
                .pointer(&format!("/arguments/{key}"))
                .and_then(|id| match id {
                    Value::String(text) => text.trim().trim_start_matches('#').parse().ok(),
                    other => other.as_u64(),
                })
        };
        if let Some(agent) = ContentAgent::find(name) {
            let ask = params
                .pointer("/arguments/ask")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return Ok(json!({
                "description": agent.summary,
                "messages": [{
                    "role": "user",
                    "content": { "type": "text", "text": agent.prompt(ask, task_id("task")) }
                }]
            }));
        }
        if name != "task" {
            let names: Vec<&str> = std::iter::once("task")
                .chain(CONTENT_AGENTS.iter().map(|agent| agent.id))
                .collect();
            return Err((
                -32602,
                format!(
                    "unknown prompt `{name}`; the prompts are {}",
                    names.join(", ")
                ),
            ));
        }
        let id = task_id("id").ok_or((
            -32602,
            "the `task` prompt needs an `id`, such as 3".to_string(),
        ))?;
        let ctx = CallContext::new(self.client.clone());
        let task = self
            .registry
            .call("tasks_get", &json!({ "id": id }), &ctx)
            .map_err(|error| (-32602, error.to_string()))?
            .value;
        Ok(json!({
            "description": format!("Work on task {id}"),
            "messages": [{
                "role": "user",
                "content": { "type": "text", "text": task_brief(&task) }
            }]
        }))
    }
}

fn prompts_list() -> Value {
    let mut prompts = vec![json!({
        "name": "task",
        "title": "Work on a task",
        "description": "Pick up a task from the Eucalyptus task board and work on it.",
        "arguments": [{
            "name": "id",
            "description": "The task number, such as 3.",
            "required": true
        }]
    })];
    for agent in CONTENT_AGENTS {
        prompts.push(json!({
            "name": agent.id,
            "title": agent.action,
            "description": format!("{} Works in the person's open studio; needs editor_status to say it is serving.", agent.summary),
            "arguments": [
                {
                    "name": "ask",
                    "description": format!("What to suggest, such as: {}.", agent.ask_hint),
                    "required": true
                },
                {
                    "name": "task",
                    "description": "The task number, when the suggestion is a task on the board.",
                    "required": false
                }
            ]
        }));
    }
    json!({ "prompts": prompts })
}

/// The prompt text for one task, built from a `tasks_get` result.
fn task_brief(task: &Value) -> String {
    let text = |key: &str| task.get(key).and_then(Value::as_str).unwrap_or_default();
    let mut brief = format!(
        "Work on Eucalyptus task {}: {}\n\nKind: {}. State: {}.\n",
        task["id"],
        text("title"),
        text("kind"),
        text("state")
    );
    if !text("intent").is_empty() {
        brief.push_str(&format!("\nWhat done looks like:\n{}\n", text("intent")));
    }
    if let Some(notes) = task.get("notes").and_then(Value::as_array)
        && !notes.is_empty()
    {
        brief.push_str("\nHistory:\n");
        for note in notes {
            let author = note
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or("someone");
            let mut line = format!("- {author}");
            if let Some(state) = note.get("state").and_then(Value::as_str) {
                line.push_str(&format!(" moved it to {state}"));
            }
            if let Some(said) = note.get("text").and_then(Value::as_str) {
                line.push_str(&format!(": {said}"));
            }
            brief.push_str(&line);
            brief.push('\n');
        }
    }
    brief.push_str(
        "\nSet the task to in_progress with tasks_update before you start. Add a note at each milestone. When you finish, set it to review with a note that says what changed and how to check it, write_set with the files you changed, and checks with the gates and tests you ran.",
    );
    brief
}

/// Writes one message line to stdout. Each line takes the lock, so replies and notifications
/// from the watcher never interleave.
fn write_line(line: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()
}

fn error_reply(id: Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Keeps client names short and printable for notes and the audit log.
fn client_name(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        .take(48)
        .collect();
    if clean.is_empty() {
        "unknown".into()
    } else if clean.trim().eq_ignore_ascii_case(RESERVED_CLIENT)
        || clean
            .trim()
            .eq_ignore_ascii_case(crate::net_session::REPLAY_CLIENT)
    {
        // Only the person at the studio is `studio`, and only `replay_calls` is `replay`; a
        // client is always an agent.
        "agent".into()
    } else {
        clean
    }
}

/// What a result stored as `info` returns inline: where it is, its size, and the start of it.
fn stored_summary(info: &ResourceInfo, text: &str, max: usize) -> Value {
    json!({
        "stored": true,
        "resource": info.uri,
        "mimeType": info.mime,
        "bytes": info.bytes,
        "preview": preview(text),
        "hint": format!(
            "The result is {} bytes, over mcp.inline_result_max_bytes ({max}), so it is stored. Read it in pages with resource_read {{\"uri\": \"{}\"}} from offset 0, following next_offset, or with resources/read.",
            info.bytes, info.uri
        )
    })
}

/// The first [`PREVIEW_CHARS`] characters of `text`.
fn preview(text: &str) -> String {
    text.chars().take(PREVIEW_CHARS).collect()
}

/// A PNG thumbnail of the PNG `bytes`, at most 256 px a side, as base64 of at most `budget`
/// bytes; `None` when it does not decode or no size fits.
fn thumbnail(bytes: &[u8], budget: usize) -> Option<String> {
    let image = euc_asset_pipeline::decode_png(bytes).ok()?;
    for side in THUMBNAIL_SIDES {
        let (w, h, rgba) = shrink(&image, side);
        let Ok(png) = euc_asset_pipeline::encode_png(w, h, &rgba) else {
            continue;
        };
        let data = base64(&png);
        if data.len() <= budget {
            return Some(data);
        }
    }
    None
}

/// `image` box-filtered to fit `side` px a side, keeping its aspect.
fn shrink(image: &euc_asset_pipeline::ImageRgba, side: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = (image.width.max(1), image.height.max(1));
    let scale = (side as f64 / w.max(h) as f64).min(1.0);
    let (tw, th) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1));
            let mut sum = [0u64; 4];
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let at = ((y * w + x) * 4) as usize;
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(image.rgba.get(at + c).copied().unwrap_or(0));
                    }
                }
            }
            let n = u64::from((y1.min(h) - y0) * (x1.min(w) - x0)).max(1);
            out.extend(sum.map(|total| (total / n) as u8));
        }
    }
    (tw, th, out)
}

/// Standard base64 with padding, which MCP uses for image data.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * index)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{AgentSurface, Args, Grants, Image, Permission, ToolDesc};

    struct Probe;

    impl AgentSurface for Probe {
        fn namespace(&self) -> &'static str {
            "probe"
        }

        fn summary(&self) -> &'static str {
            "Test tools."
        }

        fn tools(&self) -> Vec<ToolDesc> {
            vec![
                ToolDesc::new(
                    "probe_image",
                    "Image",
                    "Returns a picture.",
                    Permission::Capture,
                ),
                ToolDesc::new(
                    "probe_big",
                    "Big",
                    "Returns a large result.",
                    Permission::CatalogueRead,
                ),
                ToolDesc::new(
                    "probe_photo",
                    "Photo",
                    "Returns a large picture.",
                    Permission::Capture,
                ),
                ToolDesc::new(
                    "probe_fail",
                    "Fail",
                    "Always fails.",
                    Permission::CatalogueRead,
                ),
                ToolDesc::new(
                    "probe_write",
                    "Write",
                    "Needs writes.",
                    Permission::TaskWrite,
                ),
            ]
        }

        fn call(
            &mut self,
            tool: &str,
            _: Args<'_>,
            ctx: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            match tool {
                "probe_image" => Ok(ToolOutput::new(json!({ "by": ctx.client }))
                    .with_image(Image::png(vec![1, 2, 3]))),
                "probe_big" => Ok(ToolOutput::new(big_value())),
                "probe_photo" => Ok(ToolOutput::new(json!({ "frame": 1 })).with_image(photo())),
                _ => Err(ToolError::failed("it broke")),
            }
        }
    }

    fn server() -> McpServer {
        let mut registry = Registry::new(Grants::read_only());
        registry.register(Probe).unwrap();
        McpServer::new(registry)
    }

    /// About 60 KB of JSON, with text that needs escaping and characters of several bytes.
    fn big_value() -> Value {
        let items: Vec<Value> = (0..2000)
            .map(|i| json!({ "i": i, "name": format!("item \"{i}\" é→") }))
            .collect();
        json!({ "items": items })
    }

    /// A 512 px PNG of noise, which compresses badly: about 1 MB.
    fn photo() -> Image {
        let mut state = 0x2545_f491_u32;
        let rgba: Vec<u8> = (0..512 * 512 * 4)
            .map(|i| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                if i % 4 == 3 {
                    255
                } else {
                    state as u8
                }
            })
            .collect();
        Image::png(euc_asset_pipeline::encode_png(512, 512, &rgba).unwrap())
    }

    /// A server whose results stay under `max` bytes inline, with `resource_*` over its store.
    fn small_server(max: usize) -> McpServer {
        let resources = Resources::in_memory(64 << 20).with_inline_max(max);
        let mut registry = Registry::new(Grants::all()).with_resources(resources.clone());
        registry.register(Probe).unwrap();
        registry
            .register(crate::resources::ResourceSurface::new(resources))
            .unwrap();
        let mut server = McpServer::new(registry);
        call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }),
        );
        server
    }

    /// The bytes a result carries inline: its text and image data.
    fn inline_bytes(result: &Value) -> usize {
        result["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| match item["type"].as_str() {
                Some("text") => item["text"].as_str().unwrap().len(),
                Some("image") => item["data"].as_str().unwrap().len(),
                _ => 0,
            })
            .sum()
    }

    fn tool(server: &mut McpServer, name: &str, arguments: Value) -> Value {
        call(
            server,
            json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": arguments } }),
        )["result"]
            .clone()
    }

    #[test]
    fn large_result_becomes_resource() {
        let mut server = small_server(4096);
        let result = tool(&mut server, "probe_big", json!({}));
        assert_eq!(result["isError"], false);
        assert!(inline_bytes(&result) <= 4096, "{}", inline_bytes(&result));
        let summary = &result["structuredContent"];
        assert_eq!(summary["stored"], true);
        let uri = summary["resource"].as_str().unwrap();
        assert!(uri.starts_with("euc://result/"));
        assert!(summary["hint"].as_str().unwrap().contains("resource_read"));
        let link = &result["content"][1];
        assert_eq!(
            (link["type"].as_str(), link["uri"].as_str()),
            (Some("resource_link"), Some(uri))
        );
        // resources/read gives back the whole value.
        let read = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": uri } }),
        );
        let text = read["result"]["contents"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), big_value());
        // A small result stays inline.
        let small = tool(&mut server, "probe_image", json!({}));
        assert_eq!(small["content"][1]["type"], "image");
        assert_eq!(small["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn resource_read_pages_reassemble_the_result() {
        let mut server = small_server(4096);
        let uri = tool(&mut server, "probe_big", json!({}))["structuredContent"]["resource"]
            .as_str()
            .unwrap()
            .to_string();
        let mut text = String::new();
        let mut offset = Some(0u64);
        let mut pages = 0;
        while let Some(at) = offset {
            let page = tool(
                &mut server,
                "resource_read",
                json!({ "uri": uri, "offset": at }),
            );
            assert_eq!(page["isError"], false, "{page}");
            assert!(inline_bytes(&page) <= 4096);
            let body = &page["structuredContent"];
            assert_eq!(body["offset"], at);
            text.push_str(body["text"].as_str().unwrap());
            offset = body["next_offset"].as_u64();
            pages += 1;
        }
        assert!(pages > 20, "{pages} pages");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), big_value());
        // A limit smaller than a page, and a URI that is not there.
        let page = tool(
            &mut server,
            "resource_read",
            json!({ "uri": uri, "limit": 10 }),
        );
        assert_eq!(page["structuredContent"]["text"], "{\"items\":[");
        let missing = tool(
            &mut server,
            "resource_read",
            json!({ "uri": "euc://result/none" }),
        );
        assert_eq!(missing["isError"], true);
        assert!(missing["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("resource_list"));
    }

    #[test]
    fn resource_lists_page_by_cursor_and_offset() {
        let mut server = small_server(4096);
        for i in 0..120u32 {
            server
                .resources()
                .put("t", &format!("r{i}"), "text/plain", &i.to_le_bytes())
                .unwrap();
        }
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let page = call(
                &mut server,
                json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list", "params": params }),
            );
            let resources = page["result"]["resources"].as_array().unwrap();
            seen.extend(
                resources
                    .iter()
                    .map(|r| r["name"].as_str().unwrap().to_string()),
            );
            match page["result"]["nextCursor"].as_str() {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert_eq!(seen.len(), 120);
        assert_eq!(seen[0], "r119", "newest first");
        let listed = tool(
            &mut server,
            "resource_list",
            json!({ "offset": 100, "limit": 50 }),
        );
        let body = &listed["structuredContent"];
        assert_eq!(body["total"], 120);
        assert_eq!(body["resources"].as_array().unwrap().len(), 20);
        assert_eq!(body["used_bytes"], 480);
    }

    /// A cursor is the client's, so one near the end of `usize` gets an empty last page, not
    /// an overflow that would panic a debug server.
    #[test]
    fn a_cursor_past_the_end_gets_an_empty_page() {
        let mut server = small_server(4096);
        for i in 0..3u32 {
            server
                .resources()
                .put("t", &format!("r{i}"), "text/plain", &i.to_le_bytes())
                .unwrap();
        }
        for cursor in [
            usize::MAX.to_string(),
            (usize::MAX - 1).to_string(),
            "3".into(),
        ] {
            let page = call(
                &mut server,
                json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list",
                        "params": { "cursor": cursor } }),
            );
            assert_eq!(page["result"]["resources"], json!([]), "{cursor}: {page}");
            assert!(
                page["result"].get("nextCursor").is_none(),
                "{cursor}: {page}"
            );
        }
    }

    #[test]
    fn a_large_image_is_stored_with_a_thumbnail_inline() {
        let mut server = small_server(16384);
        let result = tool(&mut server, "probe_photo", json!({}));
        assert!(inline_bytes(&result) <= 16384, "{}", inline_bytes(&result));
        let content = result["content"].as_array().unwrap();
        let thumb = content
            .iter()
            .find(|item| item["type"] == "image")
            .expect("a thumbnail");
        let png =
            euc_asset_pipeline::decode_png(&decode64(thumb["data"].as_str().unwrap())).unwrap();
        assert!(
            png.width <= 256 && png.height == png.width,
            "{}x{}",
            png.width,
            png.height
        );
        let link = content
            .iter()
            .find(|item| item["type"] == "resource_link")
            .expect("a link");
        let uri = link["uri"].as_str().unwrap();
        assert!(uri.starts_with("euc://image/"));
        assert_eq!(server.resources().read(uri).unwrap(), photo().bytes);
        // Before 2025-06-18 the link is a line of text.
        call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2024-11-05" } }),
        );
        let old = tool(&mut server, "probe_photo", json!({}));
        let last = old["content"].as_array().unwrap().last().unwrap().clone();
        assert!(last["text"].as_str().unwrap().contains(uri));
        assert!(old.get("structuredContent").is_none());
    }

    fn decode64(text: &str) -> Vec<u8> {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bits = 0u32;
        let mut count = 0;
        let mut out = Vec::new();
        for byte in text.bytes().filter(|b| *b != b'=') {
            bits = (bits << 6) | TABLE.iter().position(|t| *t == byte).unwrap() as u32;
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
            }
        }
        out
    }

    fn call(server: &mut McpServer, message: Value) -> Value {
        let line = server.handle_line(&message.to_string()).expect("a reply");
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn a_token_in_initialize_meta_authorises_calls() {
        let issuer = crate::DevIssuer::generate().unwrap();
        let (token, _) = issuer
            .issue(
                "MCP-02",
                "claude-code",
                Grants::only([Permission::Capture]),
                crate::TokenSettings::default(),
            )
            .unwrap();
        let mut registry =
            Registry::new(Grants::read_only()).with_token_verifier(issuer.verifier());
        registry.register(Probe).unwrap();
        let mut server = McpServer::new(registry);
        let image = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "probe_image" } });
        let refused = call(&mut server, image.clone());
        assert_eq!(refused["result"]["isError"], true, "no token yet");
        call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "clientInfo": { "name": "claude-code" },
                "_meta": { "eucalyptus/token": token }
            }}),
        );
        assert_eq!(call(&mut server, image)["result"]["isError"], false);
        let listed = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        );
        assert_eq!(
            listed["result"]["tools"].as_array().unwrap().len(),
            2,
            "only the token's scope: probe_image and probe_photo"
        );
    }

    #[test]
    fn a_second_initialize_with_the_same_token_keeps_its_quota_use() {
        // The claims' times and the registry's clock are fixed, so no system clock is read.
        let issuer = crate::DevIssuer::generate().unwrap();
        let claims = euc_agent_surface::TokenClaims {
            token_id: [7; 16],
            task: "MCP-02".into(),
            caller: "claude-code".into(),
            scopes: Grants::only([Permission::Capture]),
            quotas: euc_agent_surface::Quotas {
                calls_per_min: 1,
                ..Default::default()
            },
            issued_s: 1_000,
            expires_s: 4_600,
        };
        let token = euc_agent_surface::issue(&claims, &issuer);
        let mut registry = Registry::new(Grants::read_only())
            .with_token_verifier(issuer.verifier())
            .with_clock(|| 2_000_000);
        registry.register(Probe).unwrap();
        let mut server = McpServer::new(registry);
        let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "clientInfo": { "name": "claude-code" },
            "_meta": { "eucalyptus/token": token }
        }});
        let image = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "probe_image" } });
        call(&mut server, initialize.clone());
        assert_eq!(call(&mut server, image.clone())["result"]["isError"], false);
        let refused = call(&mut server, image.clone());
        assert_eq!(refused["result"]["isError"], true, "one call a minute");
        call(&mut server, initialize);
        let again = call(&mut server, image);
        assert_eq!(again["result"]["isError"], true, "{again}");
        assert!(again.to_string().contains("quota_calls_per_min"), "{again}");
    }

    #[test]
    fn initialize_negotiates_and_names_the_client() {
        let mut server = server();
        let reply = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "claude-code", "version": "2" }
            }}),
        );
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(reply["result"]["serverInfo"]["name"], "eucalyptus");
        assert!(reply["result"]["instructions"].as_str().unwrap().len() < 4096);
        assert_eq!(server.client(), "claude-code");
        let newer = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": { "protocolVersion": "2099-01-01" } }),
        );
        assert_eq!(newer["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
        let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(server.handle_line(&initialized.to_string()), None);
        assert_eq!(
            newer["result"]["capabilities"]["tools"]["listChanged"],
            true
        );
    }

    #[test]
    fn a_client_cannot_take_a_reserved_name() {
        assert_eq!(client_name("Studio"), "agent");
        assert_eq!(client_name(" studio "), "agent");
        assert_eq!(client_name("studio-helper"), "studio-helper");
        assert_eq!(client_name(" Replay "), "agent");
        assert_eq!(client_name("!!"), "unknown");
    }

    /// MCP-42: live task reads and subscriptions need what `tasks_get` needs, checked against
    /// the connection's grants, and each is audited like a call.
    #[test]
    fn live_task_resources_answer_to_the_grants() {
        use euc_agent_surface::{AuditLog, Outcome};
        use euc_agents::TaskStore;
        let root = std::env::temp_dir().join(format!("euc_mcp_grants_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let task = TaskStore::for_project(&root)
            .create("Secret plan", "", Default::default(), "Ollie")
            .unwrap();
        let uri = format!("euc://tasks/{}", task.id);
        let connect = |grants: Grants, log: &str| {
            let audit = AuditLog::at(root.join(log));
            let mut registry = Registry::new(grants).with_audit(audit.clone());
            registry.register(Probe).unwrap();
            (McpServer::new(registry).with_live_resources(&root), audit)
        };

        let (mut capture, audit) = connect(Grants::only([Permission::Capture]), "capture.log");
        let read = call(
            &mut capture,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": uri } }),
        );
        assert_eq!(read["error"]["code"], -32003, "{read}");
        let message = read["error"]["message"].as_str().unwrap();
        assert!(message.contains("catalogue.read"), "{message}");
        assert!(!read.to_string().contains("Secret plan"));
        let sub = call(
            &mut capture,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/subscribe", "params": { "uri": uri } }),
        );
        assert_eq!(sub["error"]["code"], -32003, "{sub}");
        let templates = call(
            &mut capture,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/templates/list" }),
        );
        assert_eq!(templates["result"]["resourceTemplates"], json!([]));
        let lines = audit.tail(10);
        let tools: Vec<&str> = lines.iter().map(|e| e.tool.as_str()).collect();
        assert_eq!(tools, ["resources/read", "resources/subscribe"]);
        assert!(lines.iter().all(|e| e.outcome == Outcome::Denied));

        let (mut reader, audit) = connect(Grants::only([Permission::CatalogueRead]), "reader.log");
        let read = call(
            &mut reader,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": uri } }),
        );
        assert!(read.to_string().contains("Secret plan"), "{read}");
        let sub = call(
            &mut reader,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/subscribe", "params": { "uri": uri } }),
        );
        assert_eq!(sub["result"], json!({}), "{sub}");
        let templates = call(
            &mut reader,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/templates/list" }),
        );
        assert_eq!(
            templates["result"]["resourceTemplates"][0]["uriTemplate"],
            "euc://tasks/{id}"
        );
        let lines = audit.tail(10);
        let tools: Vec<&str> = lines.iter().map(|e| e.tool.as_str()).collect();
        assert_eq!(tools, ["resources/read", "resources/subscribe"]);
        assert!(lines.iter().all(|e| e.outcome == Outcome::Ok));
        assert!(lines.iter().all(|e| e.args["uri"] == uri.as_str()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// MCP-12: a server with live resources serves tasks as `euc://tasks/<id>`, takes
    /// subscriptions to them, and sends one update per change after the next message.
    #[test]
    fn subscribed_tasks_send_updates() {
        use euc_agents::{TaskChange, TaskState, TaskStore};
        let root = std::env::temp_dir().join(format!("euc_mcp_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = TaskStore::for_project(&root);
        let task = store
            .create("Watch me", "", Default::default(), "Ollie")
            .unwrap();
        let uri = format!("euc://tasks/{}", task.id);

        // Without live resources (HTTP), subscribing is refused and none are offered.
        let mut plain = server();
        let init = call(
            &mut plain,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        assert_eq!(
            init["result"]["capabilities"]["resources"]["subscribe"],
            false
        );
        let refused = call(
            &mut plain,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/subscribe", "params": { "uri": uri } }),
        );
        assert_eq!(refused["error"]["code"], -32601);

        let mut live = server().with_live_resources(&root);
        let init = call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        assert_eq!(
            init["result"]["capabilities"]["resources"]["subscribe"],
            true
        );
        let templates = call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/templates/list" }),
        );
        assert_eq!(
            templates["result"]["resourceTemplates"][0]["uriTemplate"],
            "euc://tasks/{id}"
        );
        let read = call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": uri } }),
        );
        assert!(read["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Watch me"));
        let stored = call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/subscribe", "params": { "uri": "euc://result/00" } }),
        );
        assert_eq!(stored["error"]["code"], -32602);
        let ok = call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/subscribe", "params": { "uri": uri } }),
        );
        assert_eq!(ok["result"], json!({}));
        assert!(live.poll_updates().is_empty());
        store
            .apply(
                task.id,
                "Ollie",
                TaskChange {
                    note: Some("Look at the east edge".into()),
                    ..TaskChange::default()
                },
            )
            .unwrap();
        let updates = live.poll_updates();
        assert_eq!(updates.len(), 1);
        let update: Value = serde_json::from_str(&updates[0]).unwrap();
        assert_eq!(update["method"], "notifications/resources/updated");
        assert_eq!(update["params"]["uri"], uri);
        assert!(live.poll_updates().is_empty());
        call(
            &mut live,
            json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/unsubscribe", "params": { "uri": uri } }),
        );
        store
            .apply(
                task.id,
                "Ollie",
                TaskChange {
                    state: Some(TaskState::Review),
                    ..TaskChange::default()
                },
            )
            .unwrap();
        assert!(live.poll_updates().is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// MCP-12: `eucalyptus/profile` in `initialize` `_meta` narrows `tools/list`; an unknown
    /// profile lists everything.
    #[test]
    fn a_profile_in_initialize_narrows_the_tool_list() {
        let profile = euc_agent_surface::ToolProfile {
            id: "images".into(),
            summary: "Images".into(),
            include: vec!["probe_image".into()],
            exclude: Vec::new(),
        };
        let make = || {
            let mut registry = Registry::new(Grants::read_only())
                .with_profiles(vec![profile.clone()])
                .unwrap();
            registry.register(Probe).unwrap();
            McpServer::new(registry)
        };
        let names = |server: &mut McpServer| -> Vec<String> {
            let list = call(
                server,
                json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            );
            list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect()
        };
        let mut picked = make();
        call(
            &mut picked,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "_meta": { "eucalyptus/profile": "images" } } }),
        );
        let listed = names(&mut picked);
        assert!(listed.contains(&"probe_image".to_string()));
        assert!(
            listed
                .iter()
                .all(|n| n == "probe_image" || n.starts_with("surface_")),
            "{listed:?}"
        );
        let mut unknown = make();
        call(
            &mut unknown,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "_meta": { "eucalyptus/profile": "nope" } } }),
        );
        assert!(names(&mut unknown).len() > listed.len());
    }

    #[test]
    fn content_prompts_carry_the_brief_and_the_task() {
        let mut server = server();
        let list = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "prompts/list" }),
        );
        let names: Vec<&str> = list["result"]["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|prompt| prompt["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "task",
                "placement",
                "dressing",
                "lighting",
                "terrain",
                "foliage",
                "procgen"
            ]
        );
        let got = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "prompts/get", "params": {
                "name": "lighting", "arguments": { "ask": "a warm lamp", "task": "#4" }
            }}),
        );
        let text = got["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap();
        assert!(text.starts_with("Suggest lighting. The ask: a warm lamp"));
        assert!(text.contains("task-4"));
        assert!(text.contains("editor_status"));
        let unknown = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "prompts/get", "params": { "name": "paint" } }),
        );
        assert!(unknown["error"]["message"]
            .as_str()
            .unwrap()
            .contains("placement"));
    }

    #[test]
    fn lists_only_granted_tools() {
        let mut server = server();
        let reply = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": "a", "method": "tools/list" }),
        );
        let names: Vec<&str> = reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"probe_image"));
        assert!(names.contains(&"surface_search"));
        assert!(
            !names.contains(&"probe_write"),
            "read-only servers hide write tools"
        );
        assert_eq!(reply["id"], "a");
    }

    #[test]
    fn calls_return_content_errors_and_images() {
        let mut server = server();
        let ok = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "probe_image" } }),
        );
        let content = &ok["result"]["content"];
        assert_eq!(content[0]["text"], "{\"by\":\"unknown\"}");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["data"], "AQID");
        assert_eq!(ok["result"]["structuredContent"]["by"], "unknown");
        let failed = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "probe_fail", "arguments": {} } }),
        );
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(failed["result"]["content"][0]["text"], "it broke");
        let denied = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "probe_write" } }),
        );
        assert!(denied["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("task.write"));
        let unknown = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "probe_nope" } }),
        );
        assert_eq!(unknown["error"]["code"], -32602);
    }

    #[test]
    fn protocol_errors_and_batches() {
        let mut server = server();
        let parse = call(&mut server, json!("not json at all"));
        assert_eq!(parse["error"]["code"], -32600);
        let garbage = server.handle_line("{nope").unwrap();
        assert!(garbage.contains("-32700"));
        let missing = call(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 5, "method": "sampling/createMessage" }),
        );
        assert_eq!(missing["error"]["code"], -32601);
        let batch = json!([
            { "jsonrpc": "2.0", "id": 6, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" }
        ]);
        let replies = call(&mut server, batch);
        assert_eq!(replies.as_array().unwrap().len(), 1);
        assert_eq!(replies[0]["result"], json!({}));
        assert_eq!(server.handle_line("   "), None);
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[255, 254, 253]), "//79");
    }

    #[test]
    fn task_briefs_read_the_history() {
        let task = json!({
            "id": 3, "title": "Spin the box", "kind": "feature", "state": "todo",
            "intent": "The box turns.",
            "notes": [{ "author": "studio", "text": "Slowly, please." }]
        });
        let brief = task_brief(&task);
        assert!(brief.starts_with("Work on Eucalyptus task 3: Spin the box"));
        assert!(brief.contains("- studio: Slowly, please."));
        assert!(brief.contains("set it to review"));
    }
}
