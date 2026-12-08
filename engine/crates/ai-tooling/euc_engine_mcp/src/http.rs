//! MCP over streamable HTTP (MCP-04): the same tools as stdio, for harnesses that prefer HTTP
//! and for several clients at once.
//!
//! `eucalyptus-mcp serve --http [ADDR]` listens on `ADDR`, else on `mcp.http_bind`, and serves
//! one endpoint, `/mcp`:
//!
//! - `POST` carries a JSON-RPC message or batch. A `POST` with no `Mcp-Session-Id` must be one
//!   `initialize` message, which starts a session: the server makes a registry for it and
//!   answers with an `Mcp-Session-Id` header, which every later request carries (missing: 400,
//!   unknown, ended or expired: 404, and the client initializes again). A reply comes back as
//!   `application/json`; a notification or response gets 202 and no body. A session takes one
//!   `initialize`: another inside it, or one inside a batch, is refused.
//! - `DELETE` with a session id ends the session.
//! - `GET` is 405: the server sends no messages of its own over HTTP, so a client lists tools
//!   again when it wants a fresh list.
//!
//! # Who presents a token ([`HttpAuth`])
//!
//! - **Local** (`serve --http` with no token flags, with `--task`, or with `--token-key` and
//!   `--token`): no client presents anything. Every session runs under the server's grants, or
//!   under the one token the server itself holds. The server binds only loopback addresses in
//!   this mode, and answers only requests whose `Host` and `Origin` name this machine. Anyone
//!   who can reach the port has the server's grants, so never forward it.
//! - **Client tokens** (`--token-key` with no `--token`): every `initialize` must carry the
//!   client's own capability token as `Authorization: Bearer`. The server checks its signature
//!   and time before it reads the body, makes a registry or takes a session slot, and answers
//!   401 otherwise, the same for every cause. The session is bound to that token: a token in
//!   `initialize` `_meta` is ignored, a `Bearer` header on a later request must be the same
//!   token, the registry checks the token's expiry, scopes and quotas on every call, and the
//!   session ends when the token expires. One token holds at most
//!   [`MAX_SESSIONS_PER_TOKEN`] sessions. This is the only mode that may bind an address that
//!   is not loopback.
//!
//! # Limits
//!
//! A request's head is read through a limit (8 KiB a line, 64 KiB in all: 431), and its body
//! only once the head has been accepted: 64 KiB for a request with no session, 8 MiB inside
//! one (413). Reading the request must end within 30 s of the connection (408), and writing the
//! reply within 30 s of the reply being ready, so a client that sends or takes a byte at a
//! time is dropped, while the time a call takes is never charged to the client. A request
//! refused on its head gets its reply, then up to 64 KiB of its body is read and thrown away,
//! within 2 s, before the connection closes: closing with bytes unread would reset it, and the
//! client could lose the reply. A refused body over 64 KiB is left partly unread, and its reply
//! can still be lost that way. At most 32 sessions are open (503); one idle for
//! `mcp.http_session_idle_s` is ended.
//!
//! # What this server does not do
//!
//! There is no TLS. On an address other than loopback, the client's token and every session id
//! cross the network in clear: anyone on the path can take the token and use it, against any
//! server that trusts its key, until it expires (`mcp.token_ttl_s`). Use a tunnel you set up
//! (SSH or WireGuard) to a loopback bind with `--token-key`; bind beyond loopback only on a
//! network you trust, with a short token lifetime.
//!
//! # Threads (MCP-29)
//!
//! [`HttpServer::serve`] keeps every session on the thread that calls it, and runs every call
//! there, one at a time, as before: quotas, caps and the session table see one request at a
//! time. That thread also decides on each head, the token check included. A thread of its own
//! accepts connections, and each connection gets a reader thread, which reads the request under
//! the deadlines above (the head within 10 s of the connection, the whole request within 30 s),
//! asks the serving thread to decide on its head, reads the body, hands the whole request over,
//! and writes the reply. Time spent waiting on the serving thread moves the request deadline
//! out by as much. A client that sends or takes its bytes slowly holds only its own reader.
//!
//! At most 64 connections are open at once, at most 16 from one address (an IPv6 address
//! counts by its /64), and the last 8 places go only to an address that holds none. A
//! connection beyond these is handed to one refusing thread, which writes 503 with
//! `Retry-After`, takes what the client sent (64 KiB, 2 s) and closes; when 16 are already
//! waiting there, it is closed with no reply. Behind a tunnel or proxy every client has the
//! tunnel's address, so they share the 16. Many addresses that trickle heads can still hold
//! every place, 10 s a connection. Each reader holds its request's body until it is answered:
//! up to 64 × 8 MiB from clients that hold sessions.
//!
//! `serve` keeps accepting after an error that belongs to one connection (a peer that reset
//! before it was accepted), and returns on the listener's own errors. However `serve` leaves,
//! a panicking call included, the accept thread stops and lets the port go.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use euc_agent_surface::{Registry, TokenClaims, TokenVerifier};
use euc_reflect::settings::Values;
use serde_json::Value;

use crate::mcp::{McpServer, PROTOCOL_VERSIONS};

/// The one endpoint.
pub const HTTP_PATH: &str = "/mcp";

/// The largest body of a request inside a session (413 beyond it).
const MAX_BODY: usize = 8 << 20;

/// The largest body of a request with no session, which can only be an `initialize`.
const MAX_PRE_SESSION_BODY: usize = 64 << 10;

/// The longest request line or header line (431 beyond it).
const MAX_LINE: u64 = 8 << 10;

/// The largest request head: the request line and every header (431 beyond it).
const MAX_HEAD: u64 = 64 << 10;

/// Open sessions beyond this are refused (503) until one ends.
const MAX_SESSIONS: usize = 32;

/// The most sessions one capability token holds at once (429 beyond it), so one token cannot
/// take every session: enough for one harness run with retries.
pub const MAX_SESSIONS_PER_TOKEN: usize = 4;

/// The most connections open at once, each with its reader thread (503 beyond it).
const MAX_CONNECTIONS: usize = 64;

/// The most connections open at once from one address (503 beyond it), so one client cannot
/// hold every reader. An IPv6 address counts by its /64, which one host usually holds whole.
const MAX_CONNECTIONS_PER_PEER: usize = 16;

/// One place in this many is kept for addresses that hold none: an address that already holds
/// a connection is refused once only these are left.
const KEPT_FOR_NEW_PEERS: usize = 8;

/// The most refused connections waiting for their 503 to be written and their request drained;
/// one beyond it is closed without a reply.
const MAX_REFUSING: usize = 16;

/// How long one read or write on a connection may wait.
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a connection has, from accept, to send its request and take its reply.
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

/// How long a connection has, from accept, to send its request's head: shorter than the whole
/// request's, so a client that trickles heads holds a reader for a third as long.
const HEAD_DEADLINE: Duration = Duration::from_secs(10);

/// How long a client has to take its reply, counted from when the reply is ready, so the time
/// the server spent on the request is not the client's.
const REPLY_DEADLINE: Duration = Duration::from_secs(30);

/// The most of a refused request's unread body the server takes, and throws away, before it
/// closes: no more than it would read of a body with no session.
const MAX_DRAIN: usize = MAX_PRE_SESSION_BODY;

/// How long the server waits for that body once its reply is written.
const DRAIN_WINDOW: Duration = Duration::from_secs(2);

/// `mcp.http_session_idle_s` when the project does not set it.
pub const DEFAULT_SESSION_IDLE_S: u64 = 3600;

/// What every refusal for want of a valid token says, whatever was wrong with it.
const NEEDS_TOKEN: &str = "a valid capability token is required";

/// Who presents a capability token to an HTTP server.
#[derive(Clone, Debug)]
pub enum HttpAuth {
    /// No client presents anything. Every session's registry runs under the server's grants, or
    /// under a token the server itself holds. Loopback only.
    Local,
    /// Every `initialize` must carry the client's own token, checked with this verifier. The
    /// only mode that may bind an address that is not loopback.
    ClientToken(TokenVerifier),
}

/// The system clock, in Unix milliseconds.
fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn project_values(root: &Path) -> Option<Values> {
    let text = fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH)).ok()?;
    Values::from_ron(&text).ok()
}

/// `mcp.http_bind` from `config/engine-mcp.ron` under `root`; `None` when unset or empty.
pub fn http_bind(root: &Path) -> Option<String> {
    let values = project_values(root)?;
    let bind = values.get("mcp.http_bind")?.as_str()?.trim().to_string();
    (!bind.is_empty()).then_some(bind)
}

/// `mcp.http_session_idle_s` from `config/engine-mcp.ron` under `root`, within 60 to 86,400;
/// [`DEFAULT_SESSION_IDLE_S`] when unset.
pub fn http_session_idle_s(root: &Path) -> u64 {
    project_values(root)
        .and_then(|values| values.get("mcp.http_session_idle_s")?.as_f64())
        .filter(|seconds| seconds.is_finite())
        .map_or(DEFAULT_SESSION_IDLE_S, |seconds| {
            (seconds.max(0.0) as u64).clamp(60, 86_400)
        })
}

/// The addresses `bind` names, refused when one is not loopback and clients do not each
/// present their own token.
pub fn check_bind(bind: &str, auth: &HttpAuth) -> Result<Vec<SocketAddr>, String> {
    let addrs: Vec<SocketAddr> = bind
        .to_socket_addrs()
        .map_err(|err| format!("HTTP address `{bind}`: {err}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("HTTP address `{bind}` names no address"));
    }
    if matches!(auth, HttpAuth::Local)
        && let Some(open) = addrs.iter().find(|addr| !addr.ip().is_loopback())
    {
        return Err(format!(
            "HTTP address {open} is reachable from other machines, so every client needs a \
             token of its own: serve with --token-key and no --token, or bind 127.0.0.1"
        ));
    }
    Ok(addrs)
}

/// A request's head: what the server decides on before it reads any body.
#[derive(Clone)]
struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The token of an `Authorization: Bearer` header. `Some(None)` when the header is there
    /// but is not a bearer token.
    fn bearer(&self) -> Option<Option<&str>> {
        let value = self.header("authorization")?;
        let token = value
            .split_once(' ')
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| token.trim());
        Some(token.filter(|token| !token.is_empty()))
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

    /// The one answer to a missing, malformed, foreign, expired or mismatched token: a client
    /// cannot tell which, and nothing of what it sent is repeated.
    fn unauthorized() -> Self {
        let mut response = Self::error(401, NEEDS_TOKEN);
        response.headers.push(("WWW-Authenticate", "Bearer".into()));
        response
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
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

/// Whether a host, with or without a port, names this machine.
fn loopback_host(host: &str) -> bool {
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

/// Whether an `Origin` header names this machine.
fn loopback_origin(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    loopback_host(rest.split('/').next().unwrap_or(""))
}

/// A connection, and how long it has been open. The server reads time for the request
/// deadline only through this, so a test's connection can keep its own.
trait Conn: Read + Write {
    /// Time since the connection was accepted.
    fn elapsed(&self) -> Duration;

    /// The longest the next read or write may wait.
    fn set_timeout(&mut self, timeout: Duration) -> io::Result<()>;

    /// Ends the server's side: the reply is complete.
    fn shutdown_write(&mut self) -> io::Result<()>;
}

/// A TCP connection, timed from when it was accepted.
struct TcpConn {
    stream: TcpStream,
    accepted: Instant,
}

impl Read for TcpConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.read(buf)
    }
}

impl Write for TcpConn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl Conn for TcpConn {
    fn elapsed(&self) -> Duration {
        self.accepted.elapsed()
    }

    fn set_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        self.stream.set_read_timeout(Some(timeout))?;
        self.stream.set_write_timeout(Some(timeout))
    }

    fn shutdown_write(&mut self) -> io::Result<()> {
        self.stream.shutdown(std::net::Shutdown::Write)
    }
}

/// Holds the reads on a connection to [`REQUEST_DEADLINE`] from the connection, and the
/// writes to [`REPLY_DEADLINE`] from when the reply is ready, with [`IO_TIMEOUT`] for each, so a
/// client that sends or takes a byte at a time cannot hold the server past either.
struct Deadline<'a, C: Conn> {
    conn: &'a mut C,
    /// When the reply was ready, on the connection's clock.
    reply_ready: Option<Duration>,
    /// When reading a refused request's body to discard it must end.
    drain_until: Option<Duration>,
    /// Time the request spent waiting on the serving thread, which is not the client's: the
    /// request deadline moves out by it.
    waited: Duration,
    /// Whether the head has been read: until then reads are held to [`HEAD_DEADLINE`].
    head_read: bool,
}

impl<'a, C: Conn> Deadline<'a, C> {
    fn new(conn: &'a mut C) -> Self {
        Self {
            conn,
            reply_ready: None,
            drain_until: None,
            waited: Duration::ZERO,
            head_read: false,
        }
    }

    /// The head is in: the rest of the request has until [`REQUEST_DEADLINE`].
    fn head_is_read(&mut self) {
        self.head_read = true;
    }

    /// The connection's clock.
    fn elapsed(&self) -> Duration {
        self.conn.elapsed()
    }

    /// Moves the request deadline out by `wait`, time spent on the server's side.
    fn credit(&mut self, wait: Duration) {
        self.waited += wait;
    }

    /// Ends the reply, and gives the rest of a refused request's body [`DRAIN_WINDOW`] to
    /// arrive.
    fn start_drain(&mut self) -> io::Result<()> {
        self.conn.shutdown_write()?;
        self.drain_until = Some(self.conn.elapsed() + DRAIN_WINDOW);
        Ok(())
    }

    /// Starts the reply's own deadline.
    fn reply_is_ready(&mut self) {
        self.reply_ready = Some(self.conn.elapsed());
    }

    fn arm_write(&mut self) -> io::Result<()> {
        let ready = self.reply_ready.unwrap_or_else(|| self.conn.elapsed());
        self.arm(ready + REPLY_DEADLINE)
    }

    fn arm(&mut self, deadline: Duration) -> io::Result<()> {
        let left = deadline
            .checked_sub(self.conn.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "the request deadline passed")
            })?;
        self.conn.set_timeout(left.min(IO_TIMEOUT))
    }
}

impl<C: Conn> Read for Deadline<'_, C> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = match (self.drain_until, self.head_read) {
            (Some(until), _) => until,
            (None, false) => HEAD_DEADLINE,
            (None, true) => REQUEST_DEADLINE + self.waited,
        };
        self.arm(deadline)?;
        self.conn.read(buf)
    }
}

impl<C: Conn> Write for Deadline<'_, C> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.arm_write()?;
        self.conn.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.arm_write()?;
        self.conn.flush()
    }
}

/// The reply to a request that could not be read.
fn unread(error: &io::Error) -> Response {
    match error.kind() {
        // A socket whose timeout passed reports either, by platform.
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
            Response::error(408, "the request took too long")
        }
        _ => Response::error(400, "could not read the request"),
    }
}

/// Reads one line of the head into `line`, without its line ending. At most [`MAX_LINE`]
/// bytes, and what `head` has left, are taken from the connection.
fn read_head_line<R: BufRead>(head: &mut io::Take<R>, line: &mut Vec<u8>) -> Result<(), Response> {
    line.clear();
    let cap = MAX_LINE.min(head.limit());
    let read = head
        .by_ref()
        .take(cap)
        .read_until(b'\n', line)
        .map_err(|error| unread(&error))?;
    if line.pop() != Some(b'\n') {
        return Err(if read as u64 >= cap {
            Response::error(431, "the request line or headers are too large")
        } else {
            Response::error(400, "the request ended before its headers did")
        });
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(())
}

/// Reads a request's head: at most [`MAX_HEAD`] bytes, and nothing of the body beyond what one
/// buffer holds.
fn read_head(reader: &mut impl BufRead) -> Result<Head, Response> {
    let mut head = reader.take(MAX_HEAD);
    let mut line = Vec::new();
    read_head_line(&mut head, &mut line)?;
    let malformed = || Response::error(400, "malformed request line");
    let text = std::str::from_utf8(&line).map_err(|_| malformed())?;
    let mut parts = text.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(malformed());
    };
    let method = method.to_string();
    let path = target.split('?').next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    loop {
        read_head_line(&mut head, &mut line)?;
        if line.is_empty() {
            break;
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| Response::error(400, "a header is not UTF-8"))?;
        if let Some((key, value)) = text.split_once(':') {
            headers.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    Ok(Head {
        method,
        path,
        headers,
    })
}

/// Reads a body of exactly `length` bytes.
fn read_body(reader: &mut impl BufRead, length: usize) -> Result<Vec<u8>, Response> {
    let mut body = Vec::new();
    reader
        .take(length as u64)
        .read_to_end(&mut body)
        .map_err(|error| unread(&error))?;
    if body.len() != length {
        return Err(Response::error(
            400,
            "the body is shorter than its Content-Length",
        ));
    }
    Ok(body)
}

fn write_response(stream: &mut impl Write, response: &Response) -> io::Result<()> {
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

/// What the sessions map is keyed by: a hash of the session id, never the id. Looking a key up
/// compares bytes one at a time, and the time that takes must say nothing about a secret.
type SessionKey = [u8; 32];

fn session_key(id: &str) -> SessionKey {
    *blake3::hash(id.as_bytes()).as_bytes()
}

/// The token a session was opened with: its id, to hold later requests to it, and when it
/// expires. The token itself is not kept.
#[derive(Clone, Copy)]
struct Bound {
    token_id: [u8; 16],
    expires_s: u64,
}

/// One client's session.
struct Session {
    server: McpServer,
    /// When a request last used it, in the server's Unix milliseconds.
    last_used_ms: u64,
    /// The client's token, in [`HttpAuth::ClientToken`] mode.
    bound: Option<Bound>,
}

/// What to do with a request, decided from its head alone.
enum Plan {
    /// Read a body of `length` and start a session, for the client whose verified token this is.
    Initialize {
        length: usize,
        token: Option<(String, TokenClaims)>,
    },
    /// Read a body of `length` and hand it to the session.
    Message { key: SessionKey, length: usize },
}

/// Serves MCP over HTTP, making a registry for each session with `factory`.
pub struct HttpServer<F> {
    listener: TcpListener,
    factory: F,
    auth: HttpAuth,
    sessions: BTreeMap<SessionKey, Session>,
    /// Unix milliseconds, for idle sessions and token times.
    clock: fn() -> u64,
    idle_ms: u64,
    /// [`MAX_CONNECTIONS`] and [`MAX_CONNECTIONS_PER_PEER`]. Only this file's tests change
    /// them, because every test connection comes from 127.0.0.1; nothing else may.
    max_connections: usize,
    max_per_peer: usize,
}

impl<F: FnMut() -> Result<Registry, String>> HttpServer<F> {
    /// Listens on `bind`, after [`check_bind`]. `auth` says who presents a token. With
    /// [`HttpAuth::ClientToken`], every registry `factory` makes must check tokens with the
    /// same verifier and hold none of its own; a registry that does not is never served.
    pub fn bind(bind: &str, auth: HttpAuth, factory: F) -> Result<Self, String> {
        let addrs = check_bind(bind, &auth)?;
        let listener = TcpListener::bind(&addrs[..])
            .map_err(|err| format!("could not listen on {bind}: {err}"))?;
        Ok(Self {
            listener,
            factory,
            auth,
            sessions: BTreeMap::new(),
            clock: unix_ms,
            idle_ms: DEFAULT_SESSION_IDLE_S * 1000,
            max_connections: MAX_CONNECTIONS,
            max_per_peer: MAX_CONNECTIONS_PER_PEER,
        })
    }

    /// Ends a session no request has used for `seconds` (`mcp.http_session_idle_s`).
    pub fn with_session_idle_s(mut self, seconds: u64) -> Self {
        self.idle_ms = seconds.saturating_mul(1000);
        self
    }

    /// Reads time from `clock` (Unix milliseconds) instead of the system clock, for tests. The
    /// registries `factory` makes need the same clock.
    pub fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The open sessions.
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Serves until the listener fails: this thread holds the sessions and runs every call,
    /// while a thread of its own accepts connections and each connection's reader thread does
    /// its reading and writing (MCP-29).
    pub fn serve(&mut self) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        self.serve_from(move || listener.accept())
    }

    /// [`serve`](Self::serve), with connections from `accept`.
    fn serve_from(
        &mut self,
        accept: impl FnMut() -> io::Result<(TcpStream, SocketAddr)> + Send + 'static,
    ) -> io::Result<()> {
        let (jobs, queue) = mpsc::channel();
        let gate = Gate::new(self.max_connections, self.max_per_peer);
        let (refused, refusing) = mpsc::sync_channel(MAX_REFUSING);
        euc_platform::spawn_guarded(
            std::thread::Builder::new().name("mcp-http-refuse".into()),
            move || refuse_loop(&refusing),
        )?;
        // However this thread leaves, a panicking call included, the accept thread stops and
        // the port is let go.
        let stop = StopAccepting {
            stopped: Arc::new(AtomicBool::new(false)),
            wake: self.listener.local_addr().ok(),
        };
        let stopped = Arc::clone(&stop.stopped);
        euc_platform::spawn_guarded(
            std::thread::Builder::new().name("mcp-http-accept".into()),
            move || accept_loop(accept, &jobs, &gate, &refused, &stopped),
        )?;
        // The accept thread holds a sender for as long as it runs, so the queue ends only
        // after it has sent why it stopped.
        for job in queue {
            match job {
                Job::Decide(head, reply) => {
                    let _ = reply.send(self.decide_head(&head));
                }
                Job::Handle(request, reply) => {
                    let _ = reply.send(self.handle(*request));
                }
                Job::Stop(error) => return Err(error),
            }
        }
        Err(io::Error::other("the accept thread ended"))
    }

    /// Accepts one connection and answers its request, all on this thread.
    pub fn serve_one(&mut self) -> io::Result<()> {
        let (stream, _) = self.listener.accept()?;
        self.exchange(&mut TcpConn {
            stream,
            accepted: Instant::now(),
        });
        Ok(())
    }

    /// Reads one request from `conn` and writes its reply, on this thread.
    fn exchange(&mut self, conn: &mut impl Conn) {
        exchange(self, conn);
    }

    /// Decides on a request's head, after ending the sessions that are due to end.
    fn decide_head(&mut self, head: &Head) -> Result<Plan, Response> {
        self.sweep();
        self.decide(head)
    }

    /// Answers a request whose head [`decide_head`](Self::decide_head) accepted. Time has
    /// passed since: sessions due to end are ended again, so a session whose token expired
    /// meanwhile gets no further call (404).
    fn handle(&mut self, request: Request) -> Response {
        let Request { head, plan, body } = request;
        self.sweep();
        match plan {
            Plan::Initialize { token, .. } => {
                // A token that expired since its head was decided starts nothing.
                if let Some((_, claims)) = &token
                    && (self.clock)() / 1000 >= claims.expires_s
                {
                    return Response::unauthorized();
                }
                // Other requests were served since the head was decided: the session limits
                // are checked again.
                if let Err(refused) = self.room_for(token.as_ref().map(|(_, claims)| claims)) {
                    return refused;
                }
                self.initialize(&head, token, &body)
            }
            Plan::Message { key, .. } => self.message(key, &body),
        }
    }

    /// Ends the sessions that have been idle too long, and the ones whose token has expired.
    fn sweep(&mut self) {
        let now_ms = (self.clock)();
        let idle_ms = self.idle_ms;
        self.sessions.retain(|_, session| {
            now_ms.saturating_sub(session.last_used_ms) <= idle_ms
                && session
                    .bound
                    .is_none_or(|bound| now_ms / 1000 < bound.expires_s)
        });
    }

    /// The reply to a request that needs no body (`Err`), or what to read and do next.
    fn decide(&mut self, head: &Head) -> Result<Plan, Response> {
        if head.path != HTTP_PATH {
            return Err(Response::error(404, "the MCP endpoint is /mcp"));
        }
        // A local server answers only as this machine: a forward that delivers another
        // machine's requests here usually keeps the name they were sent to.
        if matches!(self.auth, HttpAuth::Local)
            && let Some(host) = head.header("host")
            && !loopback_host(host)
        {
            return Err(Response::error(
                403,
                "this server answers only requests made to this machine",
            ));
        }
        if let Some(origin) = head.header("origin")
            && !loopback_origin(origin)
        {
            return Err(Response::error(
                403,
                "requests from other origins are refused",
            ));
        }
        if let Some(version) = head.header("mcp-protocol-version")
            && !PROTOCOL_VERSIONS.contains(&version)
        {
            return Err(Response::error(
                400,
                &format!("unsupported MCP-Protocol-Version {version}"),
            ));
        }
        let session = head.header("mcp-session-id");
        match head.method.as_str() {
            "POST" => {}
            "DELETE" => {
                let Some(id) = session else {
                    return Err(Response::error(400, "DELETE needs an Mcp-Session-Id"));
                };
                let key = self.session(id, head)?;
                self.sessions.remove(&key);
                return Err(Response::empty(200));
            }
            _ => {
                let mut response =
                    Response::error(405, "POST messages to /mcp; this server does not stream");
                response.headers.push(("Allow", "POST, DELETE".into()));
                return Err(response);
            }
        }
        if head
            .header("transfer-encoding")
            .is_some_and(|te| !te.eq_ignore_ascii_case("identity"))
        {
            return Err(Response::error(411, "send the body with Content-Length"));
        }
        let length = match head.header("content-length") {
            Some(text) => text
                .parse::<usize>()
                .map_err(|_| Response::error(400, "bad Content-Length"))?,
            None => 0,
        };
        let too_large = || Response::error(413, "request too large");
        if let Some(id) = session {
            let key = self.session(id, head)?;
            if length > MAX_BODY {
                return Err(too_large());
            }
            return Ok(Plan::Message { key, length });
        }
        // No session: this can only be an `initialize`, which is checked once its body is read.
        let token = match &self.auth {
            HttpAuth::Local => None,
            HttpAuth::ClientToken(verifier) => {
                // Only the header counts. A body is not read to look for a token.
                let token = head.bearer().flatten().ok_or_else(Response::unauthorized)?;
                let claims = verifier
                    .verify(token, (self.clock)() / 1000)
                    .map_err(|_| Response::unauthorized())?;
                Some((token.to_string(), claims))
            }
        };
        if length > MAX_PRE_SESSION_BODY {
            return Err(too_large());
        }
        self.room_for(token.as_ref().map(|(_, claims)| claims))?;
        Ok(Plan::Initialize { length, token })
    }

    /// Whether a new session fits: one more for the token `claims` names, and one more in all.
    fn room_for(&self, claims: Option<&TokenClaims>) -> Result<(), Response> {
        if let Some(claims) = claims {
            let held = self
                .sessions
                .values()
                .filter(|session| {
                    session
                        .bound
                        .is_some_and(|bound| bound.token_id == claims.token_id)
                })
                .count();
            if held >= MAX_SESSIONS_PER_TOKEN {
                return Err(Response::error(
                    429,
                    "this token has too many open sessions; end one with DELETE",
                ));
            }
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(Response::error(
                503,
                "too many open sessions; end one with DELETE",
            ));
        }
        Ok(())
    }

    /// The key of the open session `id`, for a request allowed to use it: in
    /// [`HttpAuth::ClientToken`] mode a `Bearer` header, when there is one, must be the token
    /// the session was opened with. Without the header the session id stands alone.
    fn session(&self, id: &str, head: &Head) -> Result<SessionKey, Response> {
        let key = session_key(id);
        let Some(session) = self.sessions.get(&key) else {
            return Err(Response::error(404, "no such session; initialize again"));
        };
        if let (HttpAuth::ClientToken(verifier), Some(bearer), Some(bound)) =
            (&self.auth, head.bearer(), session.bound)
        {
            let same = bearer
                .and_then(|token| verifier.verify_signature(token).ok())
                .is_some_and(|claims| claims.token_id == bound.token_id);
            if !same {
                return Err(Response::unauthorized());
            }
        }
        Ok(key)
    }

    /// Starts a session from the body of a request that named none.
    fn initialize(
        &mut self,
        head: &Head,
        token: Option<(String, TokenClaims)>,
        body: &[u8],
    ) -> Response {
        let message = std::str::from_utf8(body)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        // One `initialize` message, never a batch that holds one.
        let Some(message) = message.filter(|message| {
            message.is_object() && message.get("method") == Some(&Value::from("initialize"))
        }) else {
            return Response::error(400, "send the Mcp-Session-Id from initialize");
        };
        if message.get("id").is_none() {
            return Response::error(400, "initialize needs an id");
        }
        let registry = match (self.factory)() {
            Ok(registry) => registry,
            Err(err) => return Response::error(500, &err),
        };
        let mut server = McpServer::new(registry).single_initialize();
        let bound = match token {
            Some((token, claims)) => {
                // The client's token is the one the transport checked: nothing in the body
                // replaces it, and the registry must be one that checks it too.
                server = server.without_meta_token();
                server.present_token(&token);
                let held = server.registry().token().map(|held| held.token_id);
                if !server.registry().needs_token() || held != Some(claims.token_id) {
                    return Response::error(
                        500,
                        "this server's registry does not check its clients' tokens",
                    );
                }
                Some(Bound {
                    token_id: claims.token_id,
                    expires_s: claims.expires_s,
                })
            }
            None => {
                // A local server's registry may still take a token, as it does over stdio.
                if let Some(token) = head.bearer().flatten() {
                    server.present_token(token);
                }
                None
            }
        };
        let Some(reply) = server.handle(message) else {
            return Response::error(400, "initialize needs an id");
        };
        let id = match session_id() {
            Ok(id) => id,
            Err(err) => return Response::error(500, &err),
        };
        self.sessions.insert(
            session_key(&id),
            Session {
                server,
                last_used_ms: (self.clock)(),
                bound,
            },
        );
        let mut response = Response::json(reply.to_string());
        response.headers.push(("Mcp-Session-Id", id));
        response
    }

    /// Hands a request's body to its session.
    fn message(&mut self, key: SessionKey, body: &[u8]) -> Response {
        let Ok(text) = std::str::from_utf8(body) else {
            return Response::error(400, "the body is not UTF-8");
        };
        let now_ms = (self.clock)();
        let Some(session) = self.sessions.get_mut(&key) else {
            return Response::error(404, "no such session; initialize again");
        };
        session.last_used_ms = now_ms;
        match session.server.handle_line(text) {
            Some(reply) => Response::json(reply),
            None => Response::empty(202),
        }
    }
}

/// A request whose head was accepted, with its body: what a reader hands the serving thread.
struct Request {
    head: Head,
    plan: Plan,
    body: Vec<u8>,
}

/// The thread that holds the sessions, as a connection's reader sees it: it decides on a head,
/// then answers the whole request.
trait Backend {
    fn decide(&mut self, head: &Head) -> Result<Plan, Response>;
    fn answer(&mut self, request: Request) -> Response;
}

impl<F: FnMut() -> Result<Registry, String>> Backend for HttpServer<F> {
    fn decide(&mut self, head: &Head) -> Result<Plan, Response> {
        self.decide_head(head)
    }

    fn answer(&mut self, request: Request) -> Response {
        self.handle(request)
    }
}

/// What a reader thread, or the accept thread, sends the serving thread.
enum Job {
    Decide(Head, mpsc::Sender<Result<Plan, Response>>),
    Handle(Box<Request>, mpsc::Sender<Response>),
    /// The listener failed, and `serve` returns this.
    Stop(io::Error),
}

/// The serving thread, from a reader thread.
struct Remote {
    jobs: mpsc::Sender<Job>,
}

/// The reply when the serving thread has stopped.
fn stopping() -> Response {
    Response::error(503, "the server is stopping")
}

impl Backend for Remote {
    fn decide(&mut self, head: &Head) -> Result<Plan, Response> {
        let (reply, answer) = mpsc::channel();
        self.jobs
            .send(Job::Decide(head.clone(), reply))
            .map_err(|_| stopping())?;
        answer.recv().unwrap_or_else(|_| Err(stopping()))
    }

    fn answer(&mut self, request: Request) -> Response {
        let (reply, answer) = mpsc::channel();
        if self
            .jobs
            .send(Job::Handle(Box::new(request), reply))
            .is_err()
        {
            return stopping();
        }
        answer.recv().unwrap_or_else(|_| stopping())
    }
}

/// Reads one request from `conn` within the request deadline, and writes its reply within the
/// reply deadline, which starts when the reply is ready.
fn exchange(backend: &mut impl Backend, conn: &mut impl Conn) {
    let mut reader = BufReader::new(Deadline::new(conn));
    let (response, unread) = answer(backend, &mut reader);
    reader.get_mut().reply_is_ready();
    // A client that went away, or will not take its reply, is not the server's failure.
    if write_response(reader.get_mut(), &response).is_err() || unread == 0 {
        return;
    }
    // The request was refused before its body was read. Closing with those bytes unread makes
    // the kernel reset the connection, and a reset can reach the client before it reads the
    // reply, which it then loses. So the reply is ended, and the body taken and thrown away,
    // up to MAX_DRAIN and within DRAIN_WINDOW.
    if reader.get_mut().start_drain().is_ok() {
        let _ = io::copy(
            &mut (&mut reader).take(unread.min(MAX_DRAIN) as u64),
            &mut io::sink(),
        );
    }
}

/// The reply, and how many bytes of the request's body were left unread.
fn answer<C: Conn>(
    backend: &mut impl Backend,
    reader: &mut BufReader<Deadline<'_, C>>,
) -> (Response, usize) {
    let head = match read_head(reader) {
        Ok(head) => head,
        Err(refused) => return (refused, 0),
    };
    reader.get_mut().head_is_read();
    // Everything that can refuse a request without its body does so before the body is read,
    // so a client with no token or session costs the server one head. Time spent waiting for
    // the decision is the server's, not the client's.
    let asked = reader.get_ref().elapsed();
    let decided = backend.decide(&head);
    let waited = reader.get_ref().elapsed().saturating_sub(asked);
    reader.get_mut().credit(waited);
    let plan = match decided {
        Err(reply) => {
            let unread = head
                .header("content-length")
                .and_then(|text| text.parse::<usize>().ok())
                .unwrap_or(0);
            return (reply, unread);
        }
        Ok(plan) => plan,
    };
    let length = match &plan {
        Plan::Initialize { length, .. } | Plan::Message { length, .. } => *length,
    };
    let reply = match read_body(reader, length) {
        Ok(body) => backend.answer(Request { head, plan, body }),
        Err(refused) => refused,
    };
    (reply, 0)
}

/// Whether an `accept` error belongs to one connection, so the server goes on accepting: a
/// peer that reset before it was accepted (`ECONNABORTED` on macOS and the BSDs), or a signal.
fn one_connection(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::Interrupted
    )
}

/// The open connections, in all and by address.
struct Gate {
    open: Mutex<(usize, BTreeMap<IpAddr, usize>)>,
    max: usize,
    max_per_peer: usize,
}

/// One open connection's place at the [`Gate`], given back when it drops.
struct Admitted {
    gate: Arc<Gate>,
    peer: IpAddr,
}

impl Gate {
    fn new(max: usize, max_per_peer: usize) -> Arc<Self> {
        Arc::new(Self {
            open: Mutex::new((0, BTreeMap::new())),
            max,
            max_per_peer,
        })
    }

    /// A place for a connection from `peer`, or `None` when the server or the address holds
    /// all it may. An address that holds a connection already cannot take the last
    /// `max / KEPT_FOR_NEW_PEERS` places, which are kept for addresses that hold none.
    fn admit(self: &Arc<Self>, peer: IpAddr) -> Option<Admitted> {
        let peer = peer_key(peer);
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (total, by_peer) = &mut *open;
        let held = by_peer.entry(peer).or_insert(0);
        let kept = self.max / KEPT_FOR_NEW_PEERS;
        if *total >= self.max
            || *held >= self.max_per_peer
            || (*held > 0 && *total + kept >= self.max)
        {
            if *held == 0 {
                by_peer.remove(&peer);
            }
            return None;
        }
        *held += 1;
        *total += 1;
        Some(Admitted {
            gate: Arc::clone(self),
            peer,
        })
    }
}

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut open = self
            .gate
            .open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (total, by_peer) = &mut *open;
        *total -= 1;
        if let Some(held) = by_peer.get_mut(&self.peer) {
            *held -= 1;
            if *held == 0 {
                by_peer.remove(&self.peer);
            }
        }
    }
}

/// The address a connection counts against: IPv4 as it is (an IPv4 client of a dual-stack
/// socket included), IPv6 by its /64.
fn peer_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let bits = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(bits.into())
        }
        v4 => v4,
    }
}

/// Stops the accept thread when `serve` leaves, however it leaves: sets the flag, then makes
/// one connection so a waiting `accept` returns and sees it, and the listener is closed.
struct StopAccepting {
    stopped: Arc<AtomicBool>,
    /// The listener's address, to wake it.
    wake: Option<SocketAddr>,
}

impl Drop for StopAccepting {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(mut addr) = self.wake {
            if addr.ip().is_unspecified() {
                addr.set_ip(match addr {
                    SocketAddr::V4(_) => IpAddr::from([127, 0, 0, 1]),
                    SocketAddr::V6(_) => IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]),
                });
            }
            let _ = TcpStream::connect_timeout(&addr, Duration::from_secs(1));
        }
    }
}

/// Accepts connections and starts a reader thread for each, until the listener fails, when it
/// tells the serving thread why, or `serve` has stopped. A connection the gate turns away goes
/// to the refusing thread, or is closed when that thread is behind.
fn accept_loop(
    mut accept: impl FnMut() -> io::Result<(TcpStream, SocketAddr)>,
    jobs: &mpsc::Sender<Job>,
    gate: &Arc<Gate>,
    refused: &mpsc::SyncSender<TcpStream>,
    stopped: &AtomicBool,
) {
    loop {
        let accepted = accept();
        if stopped.load(Ordering::SeqCst) {
            return;
        }
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) if one_connection(&error) => continue,
            Err(error) => {
                let _ = jobs.send(Job::Stop(error));
                return;
            }
        };
        let accepted = Instant::now();
        let Some(admitted) = gate.admit(peer.ip()) else {
            let _ = refused.try_send(stream);
            continue;
        };
        let mut remote = Remote { jobs: jobs.clone() };
        let spawned = euc_platform::spawn_guarded(
            std::thread::Builder::new().name("mcp-http-read".into()),
            move || {
                let _admitted = admitted;
                exchange(&mut remote, &mut TcpConn { stream, accepted });
            },
        );
        // A thread that could not start drops its connection, and its place, with it.
        drop(spawned);
    }
}

/// Answers the connections the gate turned away, one at a time, until `serve` stops.
fn refuse_loop(refused: &mpsc::Receiver<TcpStream>) {
    for stream in refused {
        refuse_busy(stream);
    }
}

/// Writes 503 to a connection the gate turned away, ends the reply, and takes what the client
/// sends (at most [`MAX_DRAIN`] within [`DRAIN_WINDOW`]) before closing: closing with its
/// request unread would reset the connection, and the client would lose the reply.
fn refuse_busy(mut stream: TcpStream) {
    let started = Instant::now();
    let mut response = Response::error(503, "too many open connections; try again");
    response.headers.push(("Retry-After", "1".into()));
    if stream.set_write_timeout(Some(DRAIN_WINDOW)).is_err()
        || write_response(&mut stream, &response).is_err()
        || stream.shutdown(std::net::Shutdown::Write).is_err()
    {
        return;
    }
    let mut buf = [0u8; 4096];
    let mut taken = 0;
    while taken < MAX_DRAIN {
        let Some(left) = DRAIN_WINDOW
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
        else {
            return;
        };
        if stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(read) => taken += read,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use euc_agent_surface::{
        issue, AgentSurface, Args, CallContext, Grants, Permission, Quotas, TokenLedger, ToolDesc,
        ToolError, ToolOutput,
    };
    use serde_json::json;

    use super::*;
    use crate::DevIssuer;

    thread_local! {
        /// The test's clock, in Unix milliseconds. Each test runs on its own thread.
        static NOW_MS: Cell<u64> = const { Cell::new(2_000_000) };
        /// The time the server has spent handling requests, which every connection's clock
        /// sees, as a socket's would.
        static WORK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    fn now() -> u64 {
        NOW_MS.with(Cell::get)
    }

    fn advance_s(seconds: u64) {
        NOW_MS.with(|now| now.set(now.get() + seconds * 1000));
    }

    /// One tool that reads, so a call counts against a token's quotas.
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
                ToolDesc::new("probe_read", "Read", "Reads.", Permission::CatalogueRead),
                ToolDesc::new(
                    "probe_slow",
                    "Read slowly",
                    "Reads for 40 s of the connection's time.",
                    Permission::CatalogueRead,
                ),
            ]
        }

        fn call(
            &mut self,
            tool: &str,
            _: Args<'_>,
            _: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            if tool == "probe_slow" {
                WORK.with(|work| work.set(work.get() + Duration::from_secs(40)));
            }
            Ok(ToolOutput::new(json!({ "tool": tool })))
        }
    }

    /// A connection that is a script: the chunks a client sends, one a read, and its own time,
    /// which moves only when the test's client is slow.
    struct Fake {
        input: VecDeque<Vec<u8>>,
        output: Vec<u8>,
        elapsed: Duration,
        /// The server's work when the connection was made.
        work_at_start: Duration,
        /// Time each read and each write takes.
        slow: Duration,
        /// The most bytes one write takes.
        write_chunk: usize,
        reads: usize,
        read_bytes: usize,
        writes: usize,
        timeouts: Vec<Duration>,
        /// Whether the server ended its side.
        shut: bool,
        /// How many reads came before the first write: what the server read to decide.
        reads_before_reply: Option<usize>,
    }

    impl Fake {
        fn new(chunks: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                input: chunks.into_iter().collect(),
                output: Vec::new(),
                elapsed: Duration::ZERO,
                work_at_start: WORK.with(Cell::get),
                slow: Duration::ZERO,
                write_chunk: usize::MAX,
                reads: 0,
                read_bytes: 0,
                writes: 0,
                timeouts: Vec::new(),
                shut: false,
                reads_before_reply: None,
            }
        }

        fn reply(&self) -> Reply {
            let text = String::from_utf8(self.output.clone()).unwrap();
            let (head, body) = text.split_once("\r\n\r\n").expect("a whole reply");
            let mut lines = head.lines();
            let status = lines
                .next()
                .unwrap()
                .split(' ')
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            Reply {
                status,
                headers: lines
                    .filter_map(|line| line.split_once(':'))
                    .map(|(key, value)| (key.trim().to_lowercase(), value.trim().to_string()))
                    .collect(),
                body: body.to_string(),
            }
        }
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            self.elapsed += self.slow;
            let Some(mut chunk) = self.input.pop_front() else {
                return Ok(0);
            };
            let n = chunk.len().min(buf.len());
            buf[..n].copy_from_slice(&chunk[..n]);
            if n < chunk.len() {
                self.input.push_front(chunk.split_off(n));
            }
            self.read_bytes += n;
            Ok(n)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.reads_before_reply.get_or_insert(self.reads);
            self.writes += 1;
            self.elapsed += self.slow;
            let n = buf.len().min(self.write_chunk);
            self.output.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Conn for Fake {
        fn elapsed(&self) -> Duration {
            self.elapsed + (WORK.with(Cell::get) - self.work_at_start)
        }

        fn set_timeout(&mut self, timeout: Duration) -> io::Result<()> {
            self.timeouts.push(timeout);
            Ok(())
        }

        fn shutdown_write(&mut self) -> io::Result<()> {
            self.shut = true;
            Ok(())
        }
    }

    struct Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl Reply {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }

        fn json(&self) -> Value {
            serde_json::from_str(&self.body).unwrap()
        }

        fn session(&self) -> String {
            assert_eq!(self.status, 200, "{}", self.body);
            self.header("mcp-session-id").unwrap().to_string()
        }
    }

    fn head(method: &str, headers: &[(&str, &str)], length: usize) -> Vec<u8> {
        let mut head = format!("{method} /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        for (key, value) in headers {
            head.push_str(&format!("{key}: {value}\r\n"));
        }
        head.push_str(&format!("Content-Length: {length}\r\n\r\n"));
        head.into_bytes()
    }

    type Factory = Box<dyn FnMut() -> Result<Registry, String>>;

    /// A server on a loopback port nothing connects to: the tests hand it connections.
    struct Harness {
        server: HttpServer<Factory>,
        /// How many registries the factory has made.
        made: Rc<Cell<usize>>,
    }

    impl Harness {
        fn new(auth: HttpAuth, mut registry: impl FnMut() -> Registry + 'static) -> Self {
            let made = Rc::new(Cell::new(0));
            let count = Rc::clone(&made);
            let factory: Factory = Box::new(move || {
                count.set(count.get() + 1);
                let mut registry = registry().with_clock(now);
                registry.register(Probe).map_err(|err| err.to_string())?;
                Ok(registry)
            });
            let server = HttpServer::bind("127.0.0.1:0", auth, factory)
                .unwrap()
                .with_clock(now);
            Self { server, made }
        }

        /// A server no client presents a token to, with every grant.
        fn local() -> Self {
            Self::new(HttpAuth::Local, || Registry::new(Grants::all()))
        }

        /// A server whose clients each present a token from `issuer`, with one quota ledger.
        fn client_tokens(issuer: &DevIssuer) -> Self {
            let verifier = issuer.verifier();
            let ledger = TokenLedger::new();
            Self::new(HttpAuth::ClientToken(verifier.clone()), move || {
                Registry::new(Grants::all())
                    .with_token_verifier(verifier.clone())
                    .with_token_ledger(ledger.clone())
            })
        }

        fn exchange(&mut self, conn: &mut Fake) -> Reply {
            self.server.exchange(conn);
            conn.reply()
        }

        fn send(&mut self, method: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Reply {
            let body = body.map(Value::to_string).unwrap_or_default();
            let mut request = head(method, headers, body.len());
            request.extend_from_slice(body.as_bytes());
            self.exchange(&mut Fake::new([request]))
        }

        fn post(&mut self, headers: &[(&str, &str)], body: &Value) -> Reply {
            self.send("POST", headers, Some(body))
        }

        /// `initialize` with `token` as the `Authorization: Bearer` header.
        fn initialize(&mut self, token: Option<&str>) -> Reply {
            let bearer = token.map(|token| format!("Bearer {token}"));
            let headers: Vec<(&str, &str)> = bearer
                .iter()
                .map(|bearer| ("Authorization", bearer.as_str()))
                .collect();
            self.post(&headers, &initialize())
        }

        /// Calls the probe tool in `session`; whether it ran, and the reply.
        fn call(&mut self, session: &str) -> (bool, Value) {
            let reply = self.post(&[("Mcp-Session-Id", session)], &call());
            assert_eq!(reply.status, 200, "{}", reply.body);
            let reply = reply.json();
            (reply["result"]["isError"] == false, reply)
        }
    }

    fn initialize() -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" }
        }})
    }

    fn call() -> Value {
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "probe_read"
        }})
    }

    fn ping() -> Value {
        json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" })
    }

    /// Claims valid at the test clock's start (2,000 s) and for an hour after.
    fn claims(id: u8) -> TokenClaims {
        TokenClaims {
            token_id: [id; 16],
            task: "MCP-04".into(),
            caller: "test".into(),
            scopes: Grants::all(),
            quotas: Quotas::default(),
            issued_s: 1_000,
            expires_s: 4_600,
        }
    }

    fn token(issuer: &DevIssuer, id: u8) -> String {
        issue(&claims(id), issuer)
    }

    #[test]
    fn non_loopback_without_token_refused() {
        let issuer = DevIssuer::generate().unwrap();
        let clients = HttpAuth::ClientToken(issuer.verifier());
        for loopback in ["127.0.0.1:0", "[::1]:0"] {
            assert!(check_bind(loopback, &HttpAuth::Local).is_ok());
            assert!(check_bind(loopback, &clients).is_ok());
        }
        for open in ["0.0.0.0:0", "[::]:0", "[::ffff:127.0.0.1]:0"] {
            let err = check_bind(open, &HttpAuth::Local).unwrap_err();
            assert!(err.contains("token of its own"), "{err}");
            assert!(check_bind(open, &clients).is_ok(), "{open}");
        }
        assert!(
            HttpServer::bind("0.0.0.0:0", HttpAuth::Local, || Err::<Registry, _>(
                "unused".into()
            ))
            .is_err()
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

    /// The saved `mcp.http_session_idle_s` reaches the server, within the setting's range.
    #[test]
    fn idle_setting_is_read() {
        let root = std::env::temp_dir().join(format!("euc_mcp_http_idle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(http_session_idle_s(&root), DEFAULT_SESSION_IDLE_S);
        fs::create_dir_all(root.join("config")).unwrap();
        let save = |text: &str| fs::write(root.join("config/engine-mcp.ron"), text).unwrap();
        save(r#"{"mcp.http_session_idle_s": 120}"#);
        assert_eq!(http_session_idle_s(&root), 120);
        save(r#"{"mcp.http_session_idle_s": 5}"#);
        assert_eq!(http_session_idle_s(&root), 60);
        save(r#"{"mcp.http_session_idle_s": 999999}"#);
        assert_eq!(http_session_idle_s(&root), 86_400);
        fs::remove_dir_all(&root).unwrap();

        // The value the binary passes on is the one sessions are held to.
        let mut harness = Harness::local();
        harness.server = harness.server.with_session_idle_s(120);
        let session = harness.initialize(None).session();
        advance_s(120);
        assert_eq!(
            harness
                .post(&[("Mcp-Session-Id", &session)], &ping())
                .status,
            200
        );
        advance_s(121);
        assert_eq!(
            harness
                .post(&[("Mcp-Session-Id", &session)], &ping())
                .status,
            404
        );
    }

    #[test]
    fn client_token_mode_refuses_initialize_without_a_valid_token() {
        let issuer = DevIssuer::generate().unwrap();
        let stranger = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let expired = issue(
            &TokenClaims {
                expires_s: 1_500,
                ..claims(1)
            },
            &issuer,
        );
        let early = issue(
            &TokenClaims {
                issued_s: 3_000,
                ..claims(1)
            },
            &issuer,
        );
        let foreign = token(&stranger, 1);
        let good = token(&issuer, 1);
        let cut = &good[..good.len() - 4];
        let mut bodies = Vec::new();
        for (case, bearer) in [
            ("no token", None),
            ("not a token", Some("hello")),
            ("another issuer's", Some(foreign.as_str())),
            ("expired", Some(expired.as_str())),
            ("not yet valid", Some(early.as_str())),
            ("cut short", Some(cut)),
        ] {
            let reply = harness.initialize(bearer);
            assert_eq!(reply.status, 401, "{case}");
            assert_eq!(reply.header("www-authenticate"), Some("Bearer"), "{case}");
            assert_eq!(reply.header("mcp-session-id"), None, "{case}");
            bodies.push(reply.body);
        }
        // A header that is not a bearer token is no token.
        let basic = harness.post(&[("Authorization", "Basic aGVsbG8=")], &initialize());
        assert_eq!(basic.status, 401);
        bodies.push(basic.body);
        // One answer for every cause, with nothing of what was sent in it.
        assert!(bodies.iter().all(|body| body == &bodies[0]), "{bodies:?}");
        assert!(bodies[0].contains(NEEDS_TOKEN));
        assert_eq!(harness.server.session_count(), 0);
        assert_eq!(
            harness.made.get(),
            0,
            "no registry is made for a refused client"
        );

        let session = harness.initialize(Some(&good)).session();
        assert_eq!(harness.made.get(), 1);
        assert!(harness.call(&session).0);
    }

    #[test]
    fn tokenless_clients_cannot_fill_the_sessions() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        for _ in 0..100 {
            assert_eq!(harness.initialize(None).status, 401);
        }
        assert_eq!(harness.server.session_count(), 0);
        harness.initialize(Some(&token(&issuer, 1))).session();
    }

    #[test]
    fn an_unauthenticated_body_is_never_read() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        // No token and a body as large as a session's may be: the reply is decided and written
        // from the head alone. Only then is the body taken, to be thrown away, and no more of
        // it than a request with no session may send.
        let mut conn = Fake::new(
            std::iter::once(head("POST", &[], MAX_BODY)).chain((0..64).map(|_| vec![b'x'; 4096])),
        );
        let head_len = conn.input[0].len();
        let reply = harness.exchange(&mut conn);
        assert_eq!(reply.status, 401);
        assert_eq!(conn.reads_before_reply, Some(1), "one read, for the head");
        assert!(conn.shut, "the reply was ended before the body was taken");
        assert_eq!(
            conn.read_bytes - head_len,
            MAX_DRAIN,
            "the drain stops at its cap"
        );
        assert_eq!(
            conn.input.len(),
            64 - MAX_DRAIN / 4096,
            "the rest was left unread"
        );
        // Nor is the body of a request for a session that does not exist.
        let mut conn = Fake::new([
            head("POST", &[("Mcp-Session-Id", "nope")], MAX_BODY),
            vec![b'x'; 4096],
        ]);
        assert_eq!(harness.exchange(&mut conn).status, 404);
        assert_eq!(conn.reads_before_reply, Some(1));
        // A client with a token may send an `initialize`, which is small.
        let bearer = format!("Bearer {}", token(&issuer, 1));
        let mut conn = Fake::new([
            head(
                "POST",
                &[("Authorization", &bearer)],
                MAX_PRE_SESSION_BODY + 1,
            ),
            vec![b'x'; 4096],
        ]);
        assert_eq!(harness.exchange(&mut conn).status, 413);
        assert_eq!(conn.reads_before_reply, Some(1));
        // Inside a session the larger limit holds, and is checked before the body too.
        let session = harness.initialize(Some(&token(&issuer, 1))).session();
        let mut conn = Fake::new([
            head("POST", &[("Mcp-Session-Id", &session)], MAX_BODY + 1),
            vec![b'x'; 4096],
        ]);
        assert_eq!(harness.exchange(&mut conn).status, 413);
        assert_eq!(conn.reads_before_reply, Some(1));
        assert_eq!(harness.made.get(), 1);
        // A client that sends its refused body a byte a second is not waited for past the
        // drain window.
        let mut conn =
            Fake::new(std::iter::once(head("POST", &[], 100)).chain((0..100).map(|_| vec![b'x'])));
        conn.slow = Duration::from_secs(1);
        assert_eq!(harness.exchange(&mut conn).status, 401);
        assert!(conn.reads <= 1 + 3, "{} reads", conn.reads);
        // A request whose body was read leaves nothing to drain, and its reply is not cut
        // short.
        let mut conn = Fake::new([head("POST", &[("Mcp-Session-Id", &session)], 0)]);
        harness.exchange(&mut conn);
        assert!(!conn.shut);
    }

    #[test]
    fn meta_token_is_ignored_over_http_client_token_mode() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let with_meta = |meta: &str| {
            let mut message = initialize();
            message["params"]["_meta"] = json!({ "eucalyptus/token": meta });
            message
        };
        // A valid token in `_meta` alone opens nothing: the header is the only place.
        let good = token(&issuer, 1);
        let reply = harness.post(&[], &with_meta(&good));
        assert_eq!(reply.status, 401);
        assert_eq!(harness.server.session_count(), 0);
        // With a valid header, whatever `_meta` holds changes nothing: not a bad token, and not
        // another valid one, which would otherwise take the session over.
        let bearer = format!("Bearer {good}");
        let narrow = issue(
            &TokenClaims {
                scopes: Grants::only([Permission::Capture]),
                ..claims(2)
            },
            &issuer,
        );
        for meta in ["not a token", narrow.as_str()] {
            let session = harness
                .post(&[("Authorization", &bearer)], &with_meta(meta))
                .session();
            let (ran, reply) = harness.call(&session);
            assert!(ran, "the header's token still stands: {reply}");
        }
    }

    #[test]
    fn initialize_inside_a_session_or_batch_is_refused() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let good = token(&issuer, 1);
        let bearer = format!("Bearer {good}");
        let auth = [("Authorization", bearer.as_str())];
        // A batch cannot open a session, with `initialize` in it or not.
        for batch in [json!([initialize()]), json!([initialize(), ping()])] {
            assert_eq!(harness.post(&auth, &batch).status, 400);
        }
        assert_eq!((harness.server.session_count(), harness.made.get()), (0, 0));

        let session = harness.initialize(Some(&good)).session();
        let inside = [("Mcp-Session-Id", session.as_str())];
        // A second `initialize` in the session, alone or in a batch, naming another token.
        let narrow = issue(
            &TokenClaims {
                scopes: Grants::only([Permission::Capture]),
                ..claims(2)
            },
            &issuer,
        );
        let mut again = initialize();
        again["params"]["_meta"] = json!({ "eucalyptus/token": narrow });
        let alone = harness.post(&inside, &again).json();
        assert!(
            alone["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("already initialized")),
            "{alone}"
        );
        let batch = harness.post(&inside, &json!([again, ping()])).json();
        assert!(batch[0]["error"].is_object(), "{batch}");
        assert!(
            batch[1]["result"].is_object(),
            "the rest of the batch runs: {batch}"
        );
        // The session still runs under the token it was opened with.
        assert!(harness.call(&session).0);
        assert_eq!(harness.server.session_count(), 1);

        // The same holds on a local server.
        let mut local = Harness::local();
        let session = local.initialize(None).session();
        let again = local
            .post(&[("Mcp-Session-Id", &session)], &initialize())
            .json();
        assert!(again["error"].is_object(), "{again}");
        assert_eq!(local.post(&[], &json!([initialize()])).status, 400);
    }

    #[test]
    fn a_bearer_that_differs_from_the_sessions_token_is_refused() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let (mine, other) = (token(&issuer, 1), token(&issuer, 2));
        let session = harness.initialize(Some(&mine)).session();
        let with = |bearer: &str| format!("Bearer {bearer}");
        for (case, bearer, status) in [
            ("the session's own token", with(&mine), 200),
            ("another valid token", with(&other), 401),
            ("not a token", with("hello"), 401),
            ("another scheme", "Basic aGVsbG8=".to_string(), 401),
        ] {
            let headers = [
                ("Mcp-Session-Id", session.as_str()),
                ("Authorization", bearer.as_str()),
            ];
            let reply = harness.post(&headers, &ping());
            assert_eq!(reply.status, status, "{case}");
            if status == 401 {
                assert!(!reply.body.contains(&session) && reply.body.contains(NEEDS_TOKEN));
                // Nor may it end the session.
                assert_eq!(harness.send("DELETE", &headers, None).status, 401, "{case}");
            }
        }
        // Without the header, the session id stands alone.
        assert_eq!(
            harness
                .post(&[("Mcp-Session-Id", &session)], &ping())
                .status,
            200
        );
        assert_eq!(harness.server.session_count(), 1);
    }

    #[test]
    fn one_token_cannot_take_every_session() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let (greedy, other) = (token(&issuer, 1), token(&issuer, 2));
        let mut sessions = Vec::new();
        for _ in 0..MAX_SESSIONS_PER_TOKEN {
            sessions.push(harness.initialize(Some(&greedy)).session());
        }
        let refused = harness.initialize(Some(&greedy));
        assert_eq!(refused.status, 429, "{}", refused.body);
        assert_eq!(harness.made.get(), MAX_SESSIONS_PER_TOKEN);
        // Another token is not held up, and ending a session makes room for the first again.
        harness.initialize(Some(&other)).session();
        let ended = harness.send("DELETE", &[("Mcp-Session-Id", &sessions[0])], None);
        assert_eq!(ended.status, 200);
        harness.initialize(Some(&greedy)).session();
        assert_eq!(harness.initialize(Some(&greedy)).status, 429);
    }

    #[test]
    fn idle_sessions_are_evicted() {
        let mut harness = Harness::local();
        let mut sessions = Vec::new();
        for _ in 0..MAX_SESSIONS {
            sessions.push(harness.initialize(None).session());
        }
        assert_eq!(harness.initialize(None).status, 503, "every slot is taken");
        // Half an hour on, one client is still at work.
        advance_s(1_800);
        let busy = sessions.pop().unwrap();
        assert_eq!(
            harness.post(&[("Mcp-Session-Id", &busy)], &ping()).status,
            200
        );
        assert_eq!(
            harness.initialize(None).status,
            503,
            "none has been idle an hour"
        );
        // Past the hour the abandoned sessions go, and the one in use stays.
        advance_s(1_801);
        let fresh = harness.initialize(None).session();
        assert_eq!(harness.server.session_count(), 2);
        assert_eq!(
            harness
                .post(&[("Mcp-Session-Id", &sessions[0])], &ping())
                .status,
            404,
            "an evicted session tells its client to initialize again"
        );
        for kept in [&busy, &fresh] {
            assert_eq!(
                harness.post(&[("Mcp-Session-Id", kept)], &ping()).status,
                200
            );
        }
    }

    #[test]
    fn a_session_ends_when_its_token_expires() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        // One token expires in ten minutes, the other in an hour.
        let short = issue(
            &TokenClaims {
                expires_s: 2_600,
                ..claims(1)
            },
            &issuer,
        );
        let brief = harness.initialize(Some(&short)).session();
        let long = harness.initialize(Some(&token(&issuer, 2))).session();
        advance_s(599);
        assert!(harness.call(&brief).0);
        advance_s(1);
        let gone = harness.post(&[("Mcp-Session-Id", &brief)], &ping());
        assert_eq!(gone.status, 404);
        assert_eq!(harness.server.session_count(), 1);
        assert!(harness.call(&long).0);
        // The expired token opens no new session either.
        assert_eq!(harness.initialize(Some(&short)).status, 401);
    }

    #[test]
    fn two_sessions_with_one_token_share_the_minute_quota() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let limited = |id: u8| {
            issue(
                &TokenClaims {
                    quotas: Quotas {
                        calls_per_min: 3,
                        ..Quotas::default()
                    },
                    ..claims(id)
                },
                &issuer,
            )
        };
        let shared = limited(1);
        let (first, second) = (
            harness.initialize(Some(&shared)).session(),
            harness.initialize(Some(&shared)).session(),
        );
        assert!(harness.call(&first).0);
        assert!(harness.call(&second).0);
        assert!(harness.call(&first).0);
        for session in [&second, &first] {
            let (ran, reply) = harness.call(session);
            assert!(!ran, "three calls a minute between the two: {reply}");
            assert!(reply.to_string().contains("quota_calls_per_min"), "{reply}");
        }
        // Another token's sessions have their own count.
        let other = harness.initialize(Some(&limited(2))).session();
        assert!(harness.call(&other).0);
    }

    #[test]
    fn delete_then_initialize_keeps_quota_use() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let limited = issue(
            &TokenClaims {
                quotas: Quotas {
                    calls_per_min: 2,
                    ..Quotas::default()
                },
                ..claims(1)
            },
            &issuer,
        );
        let session = harness.initialize(Some(&limited)).session();
        assert!(harness.call(&session).0);
        assert!(harness.call(&session).0);
        assert!(!harness.call(&session).0);
        let ended = harness.send("DELETE", &[("Mcp-Session-Id", &session)], None);
        assert_eq!(ended.status, 200);
        let again = harness.initialize(Some(&limited)).session();
        assert_ne!(again, session);
        let (ran, reply) = harness.call(&again);
        assert!(!ran, "a new session gives nothing back: {reply}");
        // The minute passing does.
        advance_s(60);
        assert!(harness.call(&again).0);
    }

    #[test]
    fn an_endless_header_line_is_refused_early() {
        let mut harness = Harness::local();
        let megabyte = || vec![b'a'; 1 << 20];
        // A request line that never ends.
        let mut conn = Fake::new([megabyte()]);
        assert_eq!(harness.exchange(&mut conn).status, 431);
        assert!(
            conn.read_bytes <= 2 * MAX_LINE as usize,
            "{}",
            conn.read_bytes
        );
        // A header line that never ends.
        let mut conn = Fake::new([b"POST /mcp HTTP/1.1\r\nX-Long: ".to_vec(), megabyte()]);
        assert_eq!(harness.exchange(&mut conn).status, 431);
        assert!(
            conn.read_bytes <= 3 * MAX_LINE as usize,
            "{}",
            conn.read_bytes
        );
        // Headers that never end, each of them short.
        let mut many = b"POST /mcp HTTP/1.1\r\n".to_vec();
        while many.len() < 1 << 20 {
            many.extend_from_slice(b"X-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n");
        }
        let mut conn = Fake::new([many]);
        assert_eq!(harness.exchange(&mut conn).status, 431);
        assert!(
            conn.read_bytes <= MAX_HEAD as usize + MAX_LINE as usize,
            "{}",
            conn.read_bytes
        );
        // A head that stops short is not too large, only incomplete.
        let mut conn = Fake::new([b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n".to_vec()]);
        assert_eq!(harness.exchange(&mut conn).status, 400);
        assert_eq!(harness.server.session_count(), 0);
    }

    #[test]
    fn a_trickling_request_meets_the_deadline() {
        let mut harness = Harness::local();
        let body = initialize().to_string();
        let mut request = head("POST", &[], body.len());
        request.extend_from_slice(body.as_bytes());
        assert!(request.len() > 100);
        // A byte a second, by the connection's own clock: no timer runs. The head has 10 s.
        let mut conn = Fake::new(request.iter().map(|byte| vec![*byte]));
        conn.slow = Duration::from_secs(1);
        let reply = harness.exchange(&mut conn);
        assert_eq!(reply.status, 408);
        assert_eq!(
            conn.reads, 10,
            "one read a second until the 10 s head deadline"
        );
        assert_eq!(harness.server.session_count(), 0);
        // Each read waits no longer than the time that is left.
        assert_eq!(conn.timeouts[0], IO_TIMEOUT);
        assert_eq!(conn.timeouts[9], Duration::from_secs(1));

        // A whole head, then the body a byte a second: the request has 30 s.
        let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let mut chunks = vec![request[..split].to_vec()];
        chunks.extend(request[split..].iter().map(|byte| vec![*byte]));
        let mut conn = Fake::new(chunks);
        conn.slow = Duration::from_secs(1);
        let reply = harness.exchange(&mut conn);
        assert_eq!(reply.status, 408);
        assert_eq!(conn.reads, 30, "one read a second until the 30 s deadline");
        assert_eq!(harness.server.session_count(), 0);

        // The same request sent at once is served.
        let mut conn = Fake::new([request.clone()]);
        assert_eq!(harness.exchange(&mut conn).status, 200);

        // A client that takes its reply a byte a second is dropped too: one second for its
        // request, then a write a second until 30 s after the reply was ready.
        let mut conn = Fake::new([request]);
        conn.slow = Duration::from_secs(1);
        conn.write_chunk = 1;
        harness.server.exchange(&mut conn);
        assert_eq!(conn.writes, 30);
        assert_eq!(conn.output.len(), 30, "the reply was cut off");
    }

    /// The time a call takes is the server's, not the client's: a reply that is ready 40 s
    /// after the connection is still written whole, and a slow reader of it still meets the
    /// reply's own deadline.
    #[test]
    fn a_slow_call_still_gets_its_reply() {
        let mut harness = Harness::local();
        let session = harness.initialize(None).session();
        let slow = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "probe_slow"
        }});
        let body = slow.to_string();
        let mut request = head("POST", &[("Mcp-Session-Id", &session)], body.len());
        request.extend_from_slice(body.as_bytes());

        let mut conn = Fake::new([request.clone()]);
        conn.write_chunk = 64;
        let reply = harness.exchange(&mut conn);
        assert!(conn.elapsed() >= Duration::from_secs(40));
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.json()["result"]["isError"], false, "{}", reply.body);
        assert!(reply.body.contains("probe_slow"), "{}", reply.body);

        // A reader that takes a byte a second still gets 30 s, from when the reply was ready.
        let mut conn = Fake::new([request]);
        conn.slow = Duration::from_secs(1);
        conn.write_chunk = 1;
        harness.server.exchange(&mut conn);
        assert_eq!(conn.writes, 30);
        assert_eq!(conn.output.len(), 30, "the reply was cut off");
    }

    #[test]
    fn a_foreign_host_is_refused_in_local_mode() {
        let mut harness = Harness::local();
        let request = |host: &str| {
            let body = initialize().to_string();
            let mut request = format!(
                "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .into_bytes();
            request.extend_from_slice(body.as_bytes());
            request
        };
        for foreign in [
            "build.example.com",
            "10.0.0.7:7860",
            "localhost.example.com",
        ] {
            let reply = harness.exchange(&mut Fake::new([request(foreign)]));
            assert_eq!(reply.status, 403, "{foreign}");
        }
        assert_eq!((harness.server.session_count(), harness.made.get()), (0, 0));
        for local in ["localhost:7860", "127.0.0.1", "[::1]:7860"] {
            let reply = harness.exchange(&mut Fake::new([request(local)]));
            assert_eq!(reply.status, 200, "{local}");
        }
        // A server whose clients present tokens may be reached by any name.
        let issuer = DevIssuer::generate().unwrap();
        let mut clients = Harness::client_tokens(&issuer);
        let bearer = format!("Bearer {}", token(&issuer, 1));
        let body = initialize().to_string();
        let mut named = format!(
            "POST /mcp HTTP/1.1\r\nHost: build.example.com\r\nAuthorization: {bearer}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        named.extend_from_slice(body.as_bytes());
        assert_eq!(clients.exchange(&mut Fake::new([named])).status, 200);
    }

    /// The guard behind `HttpAuth::ClientToken`: a factory wired wrongly, whose registries do
    /// not check tokens or check another issuer's, is never served.
    #[test]
    fn a_registry_that_does_not_check_the_token_is_never_served() {
        let issuer = DevIssuer::generate().unwrap();
        let good = token(&issuer, 1);
        let auth = || HttpAuth::ClientToken(issuer.verifier());
        let mut open = Harness::new(auth(), || Registry::new(Grants::all()));
        let other = DevIssuer::generate().unwrap().verifier();
        let mut wrong = Harness::new(auth(), move || {
            Registry::new(Grants::all()).with_token_verifier(other.clone())
        });
        for harness in [&mut open, &mut wrong] {
            let reply = harness.initialize(Some(&good));
            assert_eq!(reply.status, 500, "{}", reply.body);
            assert_eq!(reply.header("mcp-session-id"), None);
            assert_eq!(harness.server.session_count(), 0);
        }
    }

    /// A token that passes the check but expires before its registry takes it gets no use:
    /// presenting checks only the signature, so the session is made, but the next request
    /// finds it ended with its token (404), and no call could run in it meanwhile.
    #[test]
    fn a_token_that_expires_while_its_session_is_made_gets_no_use() {
        let issuer = DevIssuer::generate().unwrap();
        let verifier = issuer.verifier();
        // Valid from 1,000 s to 4,600 s; the factory takes the clock past the end.
        let token = token(&issuer, 1);
        let mut harness = Harness::new(HttpAuth::ClientToken(verifier.clone()), move || {
            advance_s(4_601 - now() / 1000);
            Registry::new(Grants::all()).with_token_verifier(verifier.clone())
        });
        let session = harness.initialize(Some(&token)).session();
        let reply = harness.post(&[("Mcp-Session-Id", &session)], &call());
        assert_eq!(reply.status, 404, "{}", reply.body);
        assert_eq!(harness.server.session_count(), 0);
    }

    /// Sends `request` to `harness`'s port, lets the server answer it in full (it accepts,
    /// replies and closes before the client reads a byte), then reads the reply.
    fn over_tcp(harness: &mut Harness, request: &[u8]) -> io::Result<String> {
        let addr = harness.server.local_addr()?;
        let request = request.to_vec();
        // The client sends from its own thread, so a request larger than the loopback buffers
        // cannot leave both sides waiting on each other.
        let client = std::thread::spawn(move || -> io::Result<TcpStream> {
            let mut client = TcpStream::connect(addr)?;
            client.write_all(&request)?;
            Ok(client)
        });
        harness.server.serve_one()?;
        let mut client = client.join().expect("the client thread")?;
        let mut text = String::new();
        client.read_to_string(&mut text)?;
        Ok(text)
    }

    /// A request refused on its head still gets its whole reply over a real socket. The server
    /// takes the unread body (up to the cap) before it closes: closing with bytes unread makes
    /// the kernel reset the connection, and the client loses the reply.
    #[test]
    fn a_refused_request_with_a_body_still_gets_its_reply() {
        let issuer = DevIssuer::generate().unwrap();
        let body = vec![b' '; MAX_PRE_SESSION_BODY];
        let request = |headers: &[(&str, &str)]| {
            let mut request = head("POST", headers, body.len());
            request.extend_from_slice(&body);
            request
        };
        // No token: 401, with the body it always has.
        let mut harness = Harness::client_tokens(&issuer);
        let text = over_tcp(&mut harness, &request(&[])).expect("the reply, not a reset");
        assert!(text.starts_with("HTTP/1.1 401 "), "{text}");
        assert!(text.contains(NEEDS_TOKEN), "{text}");
        assert!(text.contains("WWW-Authenticate: Bearer"), "{text}");
        // A foreign origin, and a session that does not exist.
        let mut harness = Harness::local();
        let text = over_tcp(&mut harness, &request(&[("Origin", "http://evil.example")]))
            .expect("the reply, not a reset");
        assert!(text.starts_with("HTTP/1.1 403 "), "{text}");
        let text = over_tcp(&mut harness, &request(&[("Mcp-Session-Id", "nope")]))
            .expect("the reply, not a reset");
        assert!(text.starts_with("HTTP/1.1 404 "), "{text}");
    }

    /// Serves `harness` as `serve` does, with an accept thread and reader threads, until
    /// `done` is set and one more connection arrives; what `serve` returned.
    fn serve_until(harness: &mut Harness, done: &Arc<AtomicBool>) -> io::Error {
        let listener = harness.server.listener.try_clone().unwrap();
        let done = Arc::clone(done);
        harness
            .server
            .serve_from(move || {
                let accepted = listener.accept()?;
                if done.load(Ordering::SeqCst) {
                    return Err(io::Error::other("the test is over"));
                }
                Ok(accepted)
            })
            .unwrap_err()
    }

    /// Connects to `addr` and sends the start of a head, then a byte every 100 ms until `stop`.
    fn trickle(addr: SocketAddr, stop: &Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
        let stop = Arc::clone(stop);
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            let _ = stream.write_all(b"POST /mcp HTTP/1.1\r\nX-Slow: ");
            while !stop.load(Ordering::SeqCst) {
                if stream.write_all(b"a").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    }

    /// Sends `request` to `addr` and reads the whole reply; a failure comes back as text, so
    /// the client thread still stops the server and the test fails on its assertion.
    fn request_over_tcp(addr: SocketAddr, request: &[u8]) -> String {
        let exchange = || -> io::Result<String> {
            let mut client = TcpStream::connect(addr)?;
            client.set_read_timeout(Some(Duration::from_secs(60)))?;
            client.write_all(request)?;
            let mut text = String::new();
            client.read_to_string(&mut text)?;
            Ok(text)
        };
        exchange().unwrap_or_else(|error| format!("no reply: {error}"))
    }

    /// A whole `initialize` request.
    fn whole_initialize() -> Vec<u8> {
        let body = initialize().to_string();
        let mut request = head("POST", &[], body.len());
        request.extend_from_slice(body.as_bytes());
        request
    }

    /// A request's head, parsed as the server reads it.
    fn parsed(request: &[u8]) -> Head {
        read_head(&mut &request[..]).unwrap_or_else(|_| panic!("a head"))
    }

    /// The body after a request's head.
    fn body_of(request: &[u8]) -> Vec<u8> {
        let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        request[split..].to_vec()
    }

    /// Ends `serve_until` from a client thread: sets `done` and makes the one connection that
    /// lets the accept thread see it.
    fn stop_serving(addr: SocketAddr, done: &AtomicBool) {
        done.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(addr);
    }

    /// MCP-29: 32 clients that send their heads a byte at a time hold only their own readers.
    /// A client with a whole request is served at once, where one serving thread would have
    /// waited out each trickler's 30 s deadline in turn. The limit for one address is raised
    /// so all 32 reach a reader: every connection here comes from 127.0.0.1.
    #[test]
    fn trickling_connections_do_not_delay_a_whole_request() {
        let mut harness = Harness::local();
        harness.server.max_per_peer = MAX_CONNECTIONS;
        let addr = harness.server.local_addr().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let client = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let stop = Arc::new(AtomicBool::new(false));
                let tricklers: Vec<_> = (0..32).map(|_| trickle(addr, &stop)).collect();
                std::thread::sleep(Duration::from_millis(500));
                let body = initialize().to_string();
                let mut request = head("POST", &[], body.len());
                request.extend_from_slice(body.as_bytes());
                let started = Instant::now();
                let text = request_over_tcp(addr, &request);
                let took = started.elapsed();
                stop.store(true, Ordering::SeqCst);
                for trickler in tricklers {
                    trickler.join().unwrap();
                }
                stop_serving(addr, &done);
                (text, took)
            })
        };
        let stopped = serve_until(&mut harness, &done);
        assert_eq!(stopped.to_string(), "the test is over");
        let (text, took) = client.join().unwrap();
        assert!(text.starts_with("HTTP/1.1 200 "), "{text}");
        assert!(text.contains("Mcp-Session-Id"), "{text}");
        assert!(took < Duration::from_secs(5), "the request waited {took:?}");
        assert_eq!(harness.server.session_count(), 1);
    }

    /// One address holds at most its share of the readers: beyond it a connection gets 503 at
    /// once, and its place comes back when one of its connections closes.
    #[test]
    fn one_address_holds_at_most_its_share_of_readers() {
        let mut harness = Harness::local();
        harness.server.max_per_peer = 2;
        let addr = harness.server.local_addr().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let client = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let stop = Arc::new(AtomicBool::new(false));
                let tricklers: Vec<_> = (0..2).map(|_| trickle(addr, &stop)).collect();
                std::thread::sleep(Duration::from_millis(500));
                // A refused client that has sent its whole request still reads its 503.
                let refused = request_over_tcp(addr, &whole_initialize());
                stop.store(true, Ordering::SeqCst);
                for trickler in tricklers {
                    trickler.join().unwrap();
                }
                // The tricklers' readers see them close and give their places back.
                let mut served = String::new();
                for _ in 0..50 {
                    std::thread::sleep(Duration::from_millis(100));
                    served =
                        request_over_tcp(addr, b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
                    if !served.starts_with("HTTP/1.1 503 ") {
                        break;
                    }
                }
                stop_serving(addr, &done);
                (refused, served)
            })
        };
        serve_until(&mut harness, &done);
        let (refused, served) = client.join().unwrap();
        assert!(refused.starts_with("HTTP/1.1 503 "), "{refused}");
        assert!(refused.contains("Retry-After: 1"), "{refused}");
        assert!(served.starts_with("HTTP/1.1 405 "), "{served}");
    }

    /// An `accept` error that belongs to one connection leaves `serve` serving; the listener's
    /// own error stops it, and `serve` returns it.
    #[test]
    fn a_connection_error_keeps_serving_and_a_listener_error_stops() {
        let mut harness = Harness::local();
        let real = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = real.local_addr().unwrap();
        let (answered, wait) = mpsc::channel::<()>();
        let client = std::thread::spawn(move || {
            let text = request_over_tcp(addr, b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
            answered.send(()).unwrap();
            text
        });
        let mut step = 0;
        let error = harness
            .server
            .serve_from(move || {
                step += 1;
                match step {
                    1 => Err(io::ErrorKind::ConnectionAborted.into()),
                    2 => Err(io::ErrorKind::ConnectionReset.into()),
                    3 => real.accept(),
                    _ => {
                        // The client has its reply before the listener fails.
                        wait.recv().unwrap();
                        Err(io::Error::other("the listener failed"))
                    }
                }
            })
            .unwrap_err();
        assert_eq!(error.to_string(), "the listener failed");
        let text = client.join().unwrap();
        assert!(text.starts_with("HTTP/1.1 405 "), "{text}");
    }

    /// The total limit holds whatever the address: with 4 places, 4 tricklers hold them all
    /// and a fifth connection, with its whole request sent, reads 503.
    #[test]
    fn the_total_connection_limit_holds() {
        let mut harness = Harness::local();
        harness.server.max_connections = 4;
        harness.server.max_per_peer = 64;
        let addr = harness.server.local_addr().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let client = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let stop = Arc::new(AtomicBool::new(false));
                let tricklers: Vec<_> = (0..4).map(|_| trickle(addr, &stop)).collect();
                std::thread::sleep(Duration::from_millis(500));
                let refused = request_over_tcp(addr, &whole_initialize());
                stop.store(true, Ordering::SeqCst);
                for trickler in tricklers {
                    trickler.join().unwrap();
                }
                stop_serving(addr, &done);
                refused
            })
        };
        serve_until(&mut harness, &done);
        let refused = client.join().unwrap();
        assert!(refused.starts_with("HTTP/1.1 503 "), "{refused}");
        assert!(refused.contains("Retry-After: 1"), "{refused}");
        assert_eq!(harness.server.session_count(), 0);
    }

    /// An IPv6 address counts by its /64, an IPv4 client of a dual-stack socket as its IPv4
    /// address, and the last places are kept for addresses that hold none.
    #[test]
    fn the_gate_counts_by_address_and_keeps_places_for_new_ones() {
        let v6 = |text: &str| text.parse::<IpAddr>().unwrap();
        assert_eq!(
            peer_key(v6("2001:db8:1:2::1")),
            peer_key(v6("2001:db8:1:2:ffff::9"))
        );
        assert_ne!(
            peer_key(v6("2001:db8:1:2::1")),
            peer_key(v6("2001:db8:1:3::1"))
        );
        assert_eq!(peer_key(v6("::ffff:192.0.2.7")), v6("192.0.2.7"));

        // 16 places, 2 kept for new addresses, 16 a peer.
        let gate = Gate::new(16, 16);
        let one = v6("2001:db8::1");
        let mut held: Vec<_> = (0..14).map(|_| gate.admit(one).expect("a place")).collect();
        assert!(
            gate.admit(v6("2001:db8::2")).is_none(),
            "the same /64 takes no kept place"
        );
        let other = gate
            .admit(v6("192.0.2.1"))
            .expect("a kept place for a new address");
        let third = gate.admit(v6("192.0.2.2")).expect("the last place");
        assert!(
            gate.admit(v6("192.0.2.3")).is_none(),
            "every place is taken"
        );
        // Places come back when their connections close.
        drop((other, third));
        held.pop();
        assert!(gate.admit(one).is_some());

        // One address holds at most its share.
        let gate = Gate::new(64, 16);
        let held: Vec<_> = (0..16).map(|_| gate.admit(one).expect("a place")).collect();
        assert!(gate.admit(one).is_none());
        drop(held);
        assert!(gate.admit(one).is_some());
    }

    /// Two `initialize` heads decided while one session is left for their token: the second
    /// is refused when it is served, because the first took the place meanwhile.
    #[test]
    fn an_initialize_rechecks_the_session_limits_when_it_is_served() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let token = token(&issuer, 1);
        for _ in 1..MAX_SESSIONS_PER_TOKEN {
            harness.initialize(Some(&token)).session();
        }
        let bearer = format!("Bearer {token}");
        let body = initialize().to_string();
        let mut request = head("POST", &[("Authorization", &bearer)], body.len());
        request.extend_from_slice(body.as_bytes());
        let head = parsed(&request);
        let first = Backend::decide(&mut harness.server, &head).unwrap_or_else(|_| panic!("room"));
        let second = Backend::decide(&mut harness.server, &head).unwrap_or_else(|_| panic!("room"));
        let reply = |plan| Request {
            head: head.clone(),
            plan,
            body: body_of(&request),
        };
        assert_eq!(
            Backend::answer(&mut harness.server, reply(first)).status,
            200
        );
        let refused = Backend::answer(&mut harness.server, reply(second));
        assert_eq!(refused.status, 429);
        assert_eq!(harness.server.session_count(), MAX_SESSIONS_PER_TOKEN);
    }

    /// A token that expires between its head's decision and its handling gets nothing: an
    /// `initialize` starts no session (401), and a call in its session is not run (404).
    #[test]
    fn a_token_that_expires_while_its_request_waits_gets_nothing() {
        let issuer = DevIssuer::generate().unwrap();
        let mut harness = Harness::client_tokens(&issuer);
        let token = token(&issuer, 1);
        let session = harness.initialize(Some(&token)).session();
        let bearer = format!("Bearer {token}");

        let init = initialize().to_string();
        let mut opening = head("POST", &[("Authorization", &bearer)], init.len());
        opening.extend_from_slice(init.as_bytes());
        let opening_head = parsed(&opening);
        let open_plan = Backend::decide(&mut harness.server, &opening_head)
            .unwrap_or_else(|_| panic!("decided"));

        let call = call().to_string();
        let mut calling = head("POST", &[("Mcp-Session-Id", &session)], call.len());
        calling.extend_from_slice(call.as_bytes());
        let calling_head = parsed(&calling);
        let call_plan = Backend::decide(&mut harness.server, &calling_head)
            .unwrap_or_else(|_| panic!("decided"));

        // The token was valid to 4,600 s.
        advance_s(4_600 - now() / 1000);
        let opened = Backend::answer(
            &mut harness.server,
            Request {
                head: opening_head,
                plan: open_plan,
                body: body_of(&opening),
            },
        );
        assert_eq!(opened.status, 401);
        let called = Backend::answer(
            &mut harness.server,
            Request {
                head: calling_head,
                plan: call_plan,
                body: body_of(&calling),
            },
        );
        assert_eq!(called.status, 404);
        assert_eq!(harness.server.session_count(), 0);
    }

    /// The serving thread, slow to decide: every decision takes it 40 s.
    struct SlowToDecide<'a>(&'a mut HttpServer<Factory>);

    impl Backend for SlowToDecide<'_> {
        fn decide(&mut self, head: &Head) -> Result<Plan, Response> {
            WORK.with(|work| work.set(work.get() + Duration::from_secs(40)));
            Backend::decide(self.0, head)
        }

        fn answer(&mut self, request: Request) -> Response {
            Backend::answer(self.0, request)
        }
    }

    /// Time a head waits for its decision is not the client's: a body that arrives after a
    /// 40 s wait is still read, where the request's own 30 s would have passed.
    #[test]
    fn waiting_for_a_decision_moves_the_request_deadline_out() {
        let mut harness = Harness::local();
        let request = whole_initialize();
        let split = request.len() - body_of(&request).len();
        let mut conn = Fake::new([request[..split].to_vec(), request[split..].to_vec()]);
        exchange(&mut SlowToDecide(&mut harness.server), &mut conn);
        assert!(conn.elapsed() >= Duration::from_secs(40));
        let reply = conn.reply();
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(harness.server.session_count(), 1);
    }

    /// A call that panics on the serving thread stops the accept thread, and the port is let
    /// go once the server is dropped.
    #[test]
    fn a_panicking_serving_thread_lets_the_port_go() {
        let mut harness = Harness::new(HttpAuth::Local, || panic!("a registry that panics"));
        let addr = harness.server.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut client = TcpStream::connect(addr).unwrap();
            let _ = client.write_all(&whole_initialize());
            let mut text = String::new();
            let _ = client.read_to_string(&mut text);
        });
        let served =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| harness.server.serve()));
        assert!(served.is_err(), "the call panicked");
        client.join().unwrap();
        drop(harness);
        // The accept thread held a clone of the listener; once it has gone, the port is free.
        let mut bound = None;
        for _ in 0..50 {
            bound = TcpListener::bind(addr).ok();
            if bound.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(bound.is_some(), "the port is still held");
    }
}
