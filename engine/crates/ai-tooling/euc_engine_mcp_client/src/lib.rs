//! Typed calls to the engine's agent tools (MCP-08), for Rust code such as verification, bots and
//! tests.
//!
//! `build.rs` generates the API from `catalogue.json`, the export `eucalyptus-mcp catalogue`
//! writes: a method on [`Client`] per namespace and on that a method per tool, taking the tool's
//! arguments as a struct in [`args`]. `client.ecs().query(&args::EcsQueryArgs { .. })` calls
//! `ecs_query`. A tool's result is its JSON value.
//!
//! The same calls go over three transports with the same results: [`InProcess`] calls a
//! [`Registry`] directly, through the registry's own validation and audit path; [`Stdio`] speaks
//! MCP over a pipe pair, such as a `eucalyptus-mcp serve` child process; [`Http`] speaks MCP
//! streamable HTTP to `eucalyptus-mcp serve --http`. A tool that refuses a call comes back as
//! [`ClientError::Tool`] with the message the tool wrote, whichever transport carried it.
//!
//! A change to any tool's arguments means regenerating `catalogue.json`: `tests/catalogue.rs`
//! fails until it matches the server again, and prints [`REFRESH`], the command that does it.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio as Piped};
use std::time::Duration;

use euc_agent_surface::{CallContext, Registry, ToolError};
use serde::Serialize;
use serde_json::{json, Value};

include!(concat!(env!("OUT_DIR"), "/tools.rs"));

/// Run from the project root, rewrites `catalogue.json` from the server's tools.
pub const REFRESH: &str = "cargo run --manifest-path engine/Cargo.toml -p euc_engine_mcp --bin eucalyptus-mcp -- catalogue --root . --out engine/crates/ai-tooling/euc_engine_mcp_client/catalogue.json";

/// How long a wire transport waits for the server to read or answer one message.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// The protocol revision the wire transports ask for.
pub const PROTOCOL_VERSION: &str = "2025-11-25";

/// Why a call failed.
#[derive(Debug)]
pub enum ClientError {
    /// The tool refused the call or failed: its message, as the model would read it.
    Tool(String),
    /// The server answered with something that is not MCP.
    Protocol(String),
    Io(io::Error),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Tool(message) => f.write_str(message),
            ClientError::Protocol(message) => write!(f, "protocol: {message}"),
            ClientError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        ClientError::Io(error)
    }
}

/// Carries one tool call and brings back its JSON result.
pub trait Transport {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, ClientError>;
}

/// A typed client over a transport.
pub struct Client<T: Transport> {
    transport: T,
}

impl<T: Transport> Client<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    /// Calls a tool by name with JSON arguments, for a tool the catalogue does not have yet.
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, ClientError> {
        self.transport.call(tool, args)
    }

    pub fn transport(&mut self) -> &mut T {
        &mut self.transport
    }

    fn call_with(&mut self, tool: &str, args: &impl Serialize) -> Result<Value, ClientError> {
        let args = serde_json::to_value(args).map_err(|e| ClientError::Protocol(e.to_string()))?;
        self.transport.call(tool, args)
    }
}

/// Calls a registry in this process.
pub struct InProcess {
    registry: Registry,
    ctx: CallContext,
}

impl InProcess {
    /// Calls `registry` as the client `client`, the name its audit log records.
    pub fn new(registry: Registry, client: &str) -> Self {
        Self {
            registry,
            ctx: CallContext::new(client),
        }
    }

    pub fn registry(&mut self) -> &mut Registry {
        &mut self.registry
    }
}

impl Transport for InProcess {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, ClientError> {
        self.registry
            .call(tool, &args, &self.ctx)
            .map(|output| output.value)
            .map_err(|error: ToolError| ClientError::Tool(error.to_string()))
    }
}

/// The result of a `tools/call` response: the tool's JSON, or its refusal.
fn tool_result(response: Value) -> Result<Value, ClientError> {
    if let Some(error) = response.get("error") {
        // The server answers an unknown tool as a protocol error; it is still the tool's "no".
        let message = error["message"].as_str().unwrap_or_default().to_string();
        return Err(ClientError::Tool(message));
    }
    let result = &response["result"];
    let text = result["content"][0]["text"]
        .as_str()
        .ok_or_else(|| ClientError::Protocol(format!("no text content in {response}")))?;
    if result["isError"] == true {
        return Err(ClientError::Tool(text.to_string()));
    }
    serde_json::from_str(text)
        .map_err(|e| ClientError::Protocol(format!("result is not JSON: {e}")))
}

fn initialize(client: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": { "name": client, "version": env!("CARGO_PKG_VERSION") }
    }})
}

const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;

/// MCP over a line-delimited pipe pair: one JSON-RPC message per line each way.
pub struct Stdio<W: Write, R: BufRead> {
    to_server: W,
    from_server: R,
    next_id: u64,
    child: Option<Child>,
}

impl<W: Write, R: BufRead> Stdio<W, R> {
    /// Speaks to a server already at the other end of `to_server` and `from_server`, as
    /// `client`, and runs the initialize handshake.
    pub fn connect(to_server: W, from_server: R, client: &str) -> Result<Self, ClientError> {
        let mut stdio = Self {
            to_server,
            from_server,
            next_id: 1,
            child: None,
        };
        stdio.request(&initialize(client))?;
        writeln!(stdio.to_server, "{INITIALIZED}")?;
        stdio.to_server.flush()?;
        Ok(stdio)
    }

    fn request(&mut self, message: &Value) -> Result<Value, ClientError> {
        writeln!(self.to_server, "{message}")?;
        self.to_server.flush()?;
        let mut line = String::new();
        if self.from_server.read_line(&mut line)? == 0 {
            return Err(ClientError::Protocol("the server closed the pipe".into()));
        }
        serde_json::from_str(&line).map_err(|e| ClientError::Protocol(e.to_string()))
    }
}

impl Stdio<ChildStdin, BufReader<ChildStdout>> {
    /// Starts `command` (such as `eucalyptus-mcp serve --root DIR`) and speaks to it over its
    /// stdin and stdout. The child is killed when the transport is dropped.
    pub fn spawn(mut command: Command, client: &str) -> Result<Self, ClientError> {
        let mut child = command
            .stdin(Piped::piped())
            .stdout(Piped::piped())
            .stderr(Piped::null())
            .spawn()?;
        let to_server = child.stdin.take().expect("piped stdin");
        let from_server = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut stdio = Self::connect(to_server, from_server, client)?;
        stdio.child = Some(child);
        Ok(stdio)
    }
}

impl<W: Write, R: BufRead> Transport for Stdio<W, R> {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let response = self
            .request(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": tool, "arguments": args } }))?;
        tool_result(response)
    }
}

impl<W: Write, R: BufRead> Drop for Stdio<W, R> {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// MCP streamable HTTP: one POST to `/mcp` per message, in the session `initialize` opened. The
/// session is ended with a `DELETE` when the transport is dropped, since the server keeps a
/// session until then and holds only so many.
pub struct Http {
    addr: String,
    session: String,
    next_id: u64,
}

impl Http {
    /// Opens a session at `addr` (`127.0.0.1:7341`) as `client`.
    pub fn connect(addr: &str, client: &str) -> Result<Self, ClientError> {
        let (headers, _) = send(addr, "POST", None, Some(&initialize(client)))?;
        let session = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
            .map(|(_, v)| v.clone())
            .ok_or_else(|| ClientError::Protocol("initialize gave no Mcp-Session-Id".into()))?;
        let initialized: Value = serde_json::from_str(INITIALIZED).expect("constant");
        send(addr, "POST", Some(&session), Some(&initialized))?;
        Ok(Self {
            addr: addr.to_string(),
            session,
            next_id: 1,
        })
    }

    pub fn session(&self) -> &str {
        &self.session
    }
}

impl Transport for Http {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": tool, "arguments": args } });
        let (_, body) = send(&self.addr, "POST", Some(&self.session), Some(&message))?;
        tool_result(body.ok_or_else(|| ClientError::Protocol("no response body".into()))?)
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        // Best effort: a server that has gone away has no session to free.
        let _ = send(&self.addr, "DELETE", Some(&self.session), None);
    }
}

/// An HTTP response's headers and JSON body, if it has one.
type Reply = (Vec<(String, String)>, Option<Value>);

/// One request to `/mcp`.
fn send(
    addr: &str,
    method: &str,
    session: Option<&str>,
    message: Option<&Value>,
) -> Result<Reply, ClientError> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let body = message.map(Value::to_string).unwrap_or_default();
    let mut head = format!(
        "{method} /mcp HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nMCP-Protocol-Version: {PROTOCOL_VERSION}\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(session) = session {
        head.push_str(&format!("Mcp-Session-Id: {session}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    let mut text = String::new();
    stream.read_to_string(&mut text)?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| ClientError::Protocol("no HTTP head".into()))?;
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| ClientError::Protocol("no HTTP status".into()))?;
    if !(200..300).contains(&status) {
        return Err(ClientError::Protocol(format!("HTTP {status}: {body}")));
    }
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let body = if body.is_empty() {
        None
    } else {
        Some(serde_json::from_str(body).map_err(|e| ClientError::Protocol(e.to_string()))?)
    };
    Ok((headers, body))
}
