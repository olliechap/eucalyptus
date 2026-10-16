//! The Model Context Protocol over stdio: JSON-RPC 2.0, one message per line.
//!
//! The server answers `initialize`, `ping`, `tools/list`, `tools/call`, `prompts/list` and
//! `prompts/get`. It never sends requests of its own. Tool failures come back as results with
//! `isError: true` and a message written for the model, so it can correct the call.

use std::io::{self, BufRead, Write};

use mer_agent_surface::{CallContext, Registry, ToolError, ToolOutput};
use serde_json::{json, Value};

/// Protocol revisions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Sent at `initialize`. Harnesses show it to the model before any tool call.
const INSTRUCTIONS: &str = "Tools for the Eucalyptus game engine in this project. Use them to read engine status and module specs (engine_*), inspect and preview assets such as meshes and images (asset_*), run throwaway headless worlds you can step, query, snapshot and restore (session_*, ecs_*), and read or update the project's task board (tasks_*). Start with engine_status. Tool names are <namespace>_<verb>; surface_search finds tools by keyword.

The task board is shared with the people using the Eucalyptus studio. When asked to work on a task: read it with tasks_get, set it to in_progress with tasks_update, add short notes at milestones, and when you finish, set it to review with a note that says what changed and how to check it, write_set with the files you changed, and checks with the gates and tests you ran. A person marks it done after review.

Sessions live in memory and never change the project. Every call is recorded in .eucalyptus/audit.jsonl, which the studio shows.";

/// One MCP connection over a [`Registry`].
pub struct McpServer {
    registry: Registry,
    client: String,
    protocol: &'static str,
}

impl McpServer {
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            client: "unknown".into(),
            protocol: PROTOCOL_VERSIONS[0],
        }
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The client's name from `initialize`, such as `claude-code`.
    pub fn client(&self) -> &str {
        &self.client
    }

    /// Reads messages from stdin and writes replies to stdout until stdin closes.
    /// Nothing else may write to stdout; logs go to stderr.
    pub fn serve_stdio(&mut self) -> io::Result<()> {
        let stdin = io::stdin();
        let mut stdout = io::stdout().lock();
        for line in stdin.lock().lines() {
            if let Some(reply) = self.handle_line(&line?) {
                writeln!(stdout, "{reply}")?;
                stdout.flush()?;
            }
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
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => self.tools_call(&params),
            "prompts/list" => Ok(prompts_list()),
            "prompts/get" => self.prompts_get(&params),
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
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        self.protocol = PROTOCOL_VERSIONS
            .into_iter()
            .find(|version| Some(*version) == asked)
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": self.protocol,
            "capabilities": {
                "tools": { "listChanged": false },
                "prompts": { "listChanged": false }
            },
            "serverInfo": {
                "name": mer_agents::SERVER_NAME,
                "title": "Eucalyptus engine",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": INSTRUCTIONS
        })
    }

    fn tools_list(&self) -> Value {
        let tools: Vec<Value> = self
            .registry
            .allowed_tools()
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
        match self.registry.call(name, &args, &ctx) {
            Ok(output) => Ok(self.tool_result(output)),
            Err(error @ ToolError::UnknownTool { .. }) => Err((-32602, error.to_string())),
            Err(error) => Ok(json!({
                "content": [{ "type": "text", "text": error.to_string() }],
                "isError": true
            })),
        }
    }

    fn tool_result(&self, output: ToolOutput) -> Value {
        let mut content = vec![json!({ "type": "text", "text": output.value.to_string() })];
        for image in &output.images {
            content.push(json!({
                "type": "image",
                "data": base64(&image.bytes),
                "mimeType": image.mime
            }));
        }
        let mut result = json!({ "content": content, "isError": false });
        // Structured content arrived in 2025-06-18 and must be an object.
        if self.protocol >= "2025-06-18" && output.value.is_object() {
            result["structuredContent"] = output.value;
        }
        result
    }

    fn prompts_get(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name != "task" {
            return Err((
                -32602,
                format!("unknown prompt `{name}`; the only prompt is `task`"),
            ));
        }
        let id = params
            .pointer("/arguments/id")
            .and_then(|id| match id {
                Value::String(text) => text.trim().trim_start_matches('#').parse().ok(),
                other => other.as_u64(),
            })
            .ok_or((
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
    json!({
        "prompts": [{
            "name": "task",
            "title": "Work on a task",
            "description": "Pick up a task from the Eucalyptus task board and work on it.",
            "arguments": [{
                "name": "id",
                "description": "The task number, such as 3.",
                "required": true
            }]
        }]
    })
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
    if let Some(notes) = task.get("notes").and_then(Value::as_array) {
        if !notes.is_empty() {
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
    }
    brief.push_str(
        "\nSet the task to in_progress with tasks_update before you start. Add a note at each milestone. When you finish, set it to review with a note that says what changed and how to check it, write_set with the files you changed, and checks with the gates and tests you ran.",
    );
    brief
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
    } else {
        clean
    }
}

/// Standard base64 with padding, which MCP uses for image data.
fn base64(bytes: &[u8]) -> String {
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
    use mer_agent_surface::{AgentSurface, Args, Grants, Image, Permission, ToolDesc};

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
                _ => Err(ToolError::failed("it broke")),
            }
        }
    }

    fn server() -> McpServer {
        let mut registry = Registry::new(Grants::read_only());
        registry.register(Probe).unwrap();
        McpServer::new(registry)
    }

    fn call(server: &mut McpServer, message: Value) -> Value {
        let line = server.handle_line(&message.to_string()).expect("a reply");
        serde_json::from_str(&line).unwrap()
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
            json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list" }),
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
