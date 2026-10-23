//! MCP over streamable HTTP (MCP-04): the same tools as stdio, for harnesses that prefer HTTP
//! and for several clients at once.
//!
//! `eucalyptus-mcp serve --http [ADDR]` listens on `ADDR`, else on `mcp.http_bind`, and serves
//! one endpoint, `/mcp`:
//!
//! - `POST` carries a JSON-RPC message or batch. An `initialize` starts a session: the server
//!   makes a registry for it and answers with an `Mcp-Session-Id` header, which every later
//!   request carries (missing: 400, unknown or ended: 404). A reply comes back as
//!   `application/json`; a notification or response gets 202 and no body.
//! - `DELETE` with a session id ends the session.
//! - `GET` is 405: the server sends no messages of its own over HTTP, so a client lists tools
//!   again when it wants a fresh list.
//!
//! Each session has its own registry, so a token one client presents (in `initialize` `_meta`,
//! or as `Authorization: Bearer`) never authorises another. The server binds only loopback
//! addresses unless the registry requires a token; there is no TLS, so use beyond this machine
//! goes through a tunnel the person sets up. A request whose `Origin` is not a loopback host is
//! refused (403), so a web page cannot reach the server through the person's browser.
//!
//! Requests are handled one at a time, one per connection (`Connection: close`), on the
//! thread that calls [`HttpServer::serve`].

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use euc_agent_surface::Registry;
use euc_reflect::settings::Values;
use serde_json::Value;

use crate::mcp::{McpServer, PROTOCOL_VERSIONS};

/// The one endpoint.
pub const HTTP_PATH: &str = "/mcp";

/// Requests larger than this are refused (413).
const MAX_BODY: usize = 8 << 20;

/// Open sessions beyond this are refused (503) until one ends.
const MAX_SESSIONS: usize = 32;

/// How long a connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// `mcp.http_bind` from `config/engine-mcp.ron` under `root`; `None` when unset or empty.
pub fn http_bind(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH)).ok()?;
    let values = Values::from_ron(&text).ok()?;
    let bind = values.get("mcp.http_bind")?.as_str()?.trim().to_string();
    (!bind.is_empty()).then_some(bind)
}

/// The addresses `bind` names, refused when one is not loopback and no token is required.
pub fn check_bind(bind: &str, token_required: bool) -> Result<Vec<SocketAddr>, String> {
    let addrs: Vec<SocketAddr> = bind
        .to_socket_addrs()
        .map_err(|err| format!("HTTP address `{bind}`: {err}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("HTTP address `{bind}` names no address"));
    }
    if !token_required {
        if let Some(open) = addrs.iter().find(|addr| !addr.ip().is_loopback()) {
            return Err(format!(
                "HTTP address {open} is reachable from other machines, so it needs a token: \
                 serve with --token-key, or bind 127.0.0.1"
            ));
        }
    }
    Ok(addrs)
}

/// A parsed request: what the server reads of it.
struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A reply: status, extra headers and a JSON body (or none).
struct Response {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Option<String>,
}

impl Response {
    fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: None,
        }
    }

    /// A JSON-RPC error with no id, for a request the transport refused.
    fn error(status: u16, message: &str) -> Self {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32600, "message": message }
        });
        Self {
            status,
            headers: Vec::new(),
            body: Some(body.to_string()),
        }
    }

    fn json(body: String) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: Some(body),
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

/// Whether an `Origin` header names this machine.
fn loopback_origin(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Response> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let bad = |_| Response::error(400, "could not read the request");
    reader.read_line(&mut line).map_err(bad)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(Response::error(400, "malformed request line"));
    };
    let method = method.to_string();
    let path = target.split('?').next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    let mut header_bytes = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(bad)?;
        header_bytes += n;
        if n == 0 || header_bytes > 64 << 10 {
            return Err(Response::error(400, "headers did not end"));
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    let request = Request {
        method,
        path,
        headers,
        body: Vec::new(),
    };
    if request
        .header("transfer-encoding")
        .is_some_and(|te| !te.eq_ignore_ascii_case("identity"))
    {
        return Err(Response::error(411, "send the body with Content-Length"));
    }
    let length = match request.header("content-length") {
        Some(text) => text
            .parse::<usize>()
            .map_err(|_| Response::error(400, "bad Content-Length"))?,
        None => 0,
    };
    if length > MAX_BODY {
        return Err(Response::error(413, "request too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(bad)?;
    Ok(Request { body, ..request })
}

fn write_response(stream: &mut TcpStream, response: &Response) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
        response.status,
        reason(response.status)
    );
    for (key, value) in &response.headers {
        head.push_str(&format!("{key}: {value}\r\n"));
    }
    let body = response.body.as_deref().unwrap_or("");
    if response.body.is_some() {
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn session_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| format!("no random source: {err}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Serves MCP over HTTP, making a registry for each session with `factory`.
pub struct HttpServer<F> {
    listener: TcpListener,
    factory: F,
    sessions: BTreeMap<String, McpServer>,
}

impl<F: FnMut() -> Result<Registry, String>> HttpServer<F> {
    /// Listens on `bind`, after [`check_bind`]. `token_required` says whether the registries
    /// `factory` makes need a capability token.
    pub fn bind(bind: &str, token_required: bool, factory: F) -> Result<Self, String> {
        let addrs = check_bind(bind, token_required)?;
        let listener = TcpListener::bind(&addrs[..])
            .map_err(|err| format!("could not listen on {bind}: {err}"))?;
        Ok(Self {
            listener,
            factory,
            sessions: BTreeMap::new(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The open sessions.
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Handles connections until the listener fails.
    pub fn serve(&mut self) -> io::Result<()> {
        loop {
            self.serve_one()?;
        }
    }

    /// Accepts one connection and answers its request.
    pub fn serve_one(&mut self) -> io::Result<()> {
        let (mut stream, _) = self.listener.accept()?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        let response = match read_request(&mut stream) {
            Ok(request) => self.respond(&request),
            Err(response) => response,
        };
        // A client that went away is not the server's failure.
        let _ = write_response(&mut stream, &response);
        Ok(())
    }

    fn respond(&mut self, request: &Request) -> Response {
        if request.path != HTTP_PATH {
            return Response::error(404, "the MCP endpoint is /mcp");
        }
        if let Some(origin) = request.header("origin") {
            if !loopback_origin(origin) {
                return Response::error(403, "requests from other origins are refused");
            }
        }
        if let Some(version) = request.header("mcp-protocol-version") {
            if !PROTOCOL_VERSIONS.contains(&version) {
                return Response::error(
                    400,
                    &format!("unsupported MCP-Protocol-Version {version}"),
                );
            }
        }
        let session = request.header("mcp-session-id").map(str::to_string);
        match request.method.as_str() {
            "POST" => self.post(request, session),
            "DELETE" => match session {
                Some(id) if self.sessions.remove(&id).is_some() => Response::empty(200),
                Some(_) => Response::error(404, "no such session"),
                None => Response::error(400, "DELETE needs an Mcp-Session-Id"),
            },
            _ => {
                let mut response =
                    Response::error(405, "POST messages to /mcp; this server does not stream");
                response.headers.push(("Allow", "POST, DELETE".into()));
                response
            }
        }
    }

    fn post(&mut self, request: &Request, session: Option<String>) -> Response {
        let Ok(text) = std::str::from_utf8(&request.body) else {
            return Response::error(400, "the body is not UTF-8");
        };
        let is_initialize = serde_json::from_str::<Value>(text)
            .ok()
            .is_some_and(|message| message.get("method") == Some(&Value::from("initialize")));
        if is_initialize {
            if self.sessions.len() >= MAX_SESSIONS {
                return Response::error(503, "too many open sessions; end one with DELETE");
            }
            let registry = match (self.factory)() {
                Ok(registry) => registry,
                Err(err) => return Response::error(500, &err),
            };
            let mut server = McpServer::new(registry);
            if let Some(token) = request
                .header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
            {
                server.present_token(token.trim());
            }
            let Some(reply) = server.handle_line(text) else {
                return Response::error(400, "initialize needs an id");
            };
            let id = match session_id() {
                Ok(id) => id,
                Err(err) => return Response::error(500, &err),
            };
            self.sessions.insert(id.clone(), server);
            let mut response = Response::json(reply);
            response.headers.push(("Mcp-Session-Id", id));
            return response;
        }
        let Some(id) = session else {
            return Response::error(400, "send the Mcp-Session-Id from initialize");
        };
        let Some(server) = self.sessions.get_mut(&id) else {
            return Response::error(404, "no such session; initialize again");
        };
        match server.handle_line(text) {
            Some(reply) => Response::json(reply),
            None => Response::empty(202),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_without_token_refused() {
        assert!(check_bind("127.0.0.1:0", false).is_ok());
        assert!(check_bind("[::1]:0", false).is_ok());
        let err = check_bind("0.0.0.0:0", false).unwrap_err();
        assert!(err.contains("needs a token"), "{err}");
        assert!(check_bind("0.0.0.0:0", true).is_ok());
        assert!(
            HttpServer::bind("0.0.0.0:0", false, || Err::<Registry, _>("unused".into())).is_err()
        );
    }

    #[test]
    fn origins() {
        for ok in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "https://[::1]:8080/x",
        ] {
            assert!(loopback_origin(ok), "{ok}");
        }
        for bad in [
            "http://example.com",
            "http://localhost.example.com",
            "null",
            "http://10.0.0.1",
        ] {
            assert!(!loopback_origin(bad), "{bad}");
        }
    }

    #[test]
    fn bind_reads_the_setting() {
        let root = std::env::temp_dir().join(format!("euc_mcp_http_bind_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(http_bind(&root), None);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/engine-mcp.ron"),
            r#"{"mcp.http_bind": "127.0.0.1:7321"}"#,
        )
        .unwrap();
        assert_eq!(http_bind(&root).as_deref(), Some("127.0.0.1:7321"));
        fs::remove_dir_all(&root).unwrap();
    }
}
