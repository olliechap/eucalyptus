//! A blocking HTTP/1.1 client: keep-alive connections over std `TcpStream` or `euc_tls`, with
//! every read bounded, and pipelined bodiless requests for batched existence checks.
//!
//! It is written here rather than taken from a crate: the small clients (ureq, attohttpc) bring
//! their own TLS stack choices, and this repository's rule is rustls with ring only through
//! `euc_tls`; the online client's sans-IO reader (`euc_online::http1`) lives in a networking
//! crate a game server links, waiting on its move to a shared crate (ONLN-05).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_tls::{TlsClient, TlsStream};

use crate::address::{Endpoint, Scheme};
use crate::deadline::{self, Deadline};

/// The most bytes of one response head (status line and headers), and of a chunked body's
/// trailer section.
pub const MAX_HEAD_BYTES: usize = 16 * 1024;
/// The most header lines in one head.
pub const MAX_HEADERS: usize = 64;
/// 1xx heads skipped before the final one.
const MAX_INFORMATIONAL: usize = 4;
/// The longest chunk-size line.
const MAX_CHUNK_LINE: usize = 1024;
/// Requests written back to back before their answers are read.
pub const PIPELINE_WINDOW: usize = 64;
/// Reconnects in a row without an answer before a pipelined batch gives up.
const MAX_STALLS: usize = 3;
/// The first allocation for a body, whatever length it declares; it grows as bytes arrive.
const FIRST_BODY_ALLOCATION: u64 = 1 << 20;

/// Why a request failed. The texts never quote bytes from the server.
#[derive(Debug)]
pub(crate) enum HttpError {
    /// No connection: the name did not resolve, or every address refused or timed out.
    Connect(String),
    Tls(String),
    /// The socket failed or timed out.
    Io(std::io::Error),
    /// The server closed the connection before any byte of an answer: a stale keep-alive
    /// connection, safe to retry on a fresh one.
    Closed,
    /// The answer broke the protocol.
    Protocol(&'static str),
    /// The answer's body is over the cap.
    TooLarge {
        declared: Option<u64>,
        cap: u64,
    },
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Connect(why) => write!(f, "cannot connect: {why}"),
            HttpError::Tls(why) => write!(f, "TLS: {why}"),
            HttpError::Io(e) if is_timeout(e) => write!(f, "timed out"),
            HttpError::Io(e) => write!(f, "{e}"),
            HttpError::Closed => write!(f, "the server closed the connection"),
            HttpError::Protocol(why) => write!(f, "bad response: {why}"),
            HttpError::TooLarge {
                declared: Some(n),
                cap,
            } => write!(f, "response body of {n} bytes is over the {cap}-byte cap"),
            HttpError::TooLarge {
                declared: None,
                cap,
            } => {
                write!(f, "response body is over the {cap}-byte cap")
            }
        }
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}

impl From<std::io::Error> for HttpError {
    fn from(e: std::io::Error) -> Self {
        HttpError::Io(e)
    }
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<TlsStream>),
}

impl Stream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Stream::Plain(s) => s,
            Stream::Tls(s) => s.tcp(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// One open connection.
pub(crate) struct Conn {
    io: BufReader<Stream>,
    /// Taken from the idle pool, so it may have gone stale.
    reused: bool,
}

/// A response: status, headers (names lowercase), body.
#[derive(Debug)]
pub(crate) struct Response {
    pub status: u16,
    /// Read for diagnostics and tests; an ETag is never used for integrity, since every entry
    /// carries its own hash.
    #[allow(dead_code)]
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The connection may carry another request.
    pub keep_alive: bool,
}

impl Response {
    #[cfg(test)]
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A client for one endpoint: connection settings and a pool of idle keep-alive connections.
pub(crate) struct Client {
    endpoint: Endpoint,
    tls: Option<Arc<TlsClient>>,
    timeout: Duration,
    max_body: u64,
    idle: Mutex<Vec<Conn>>,
    max_idle: usize,
}

/// A request already written out, with whether its answer has a body.
pub(crate) struct Wire {
    pub bytes: Vec<u8>,
    pub head: bool,
}

/// Writes a request: the request line, `Host`, the headers, `Content-Length` when there is a
/// body or the method is PUT, and the body.
pub(crate) fn write_request(
    method: &str,
    target: &str,
    host: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Wire {
    let mut out = Vec::with_capacity(256 + body.len());
    out.extend_from_slice(format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n").as_bytes());
    for (name, value) in headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    if !body.is_empty() || method == "PUT" || method == "POST" {
        out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    out.extend_from_slice(b"Connection: keep-alive\r\n\r\n");
    out.extend_from_slice(body);
    Wire {
        bytes: out,
        head: method == "HEAD",
    }
}

impl Client {
    pub(crate) fn new(
        endpoint: Endpoint,
        tls: Option<Arc<TlsClient>>,
        timeout: Duration,
        max_body: u64,
        max_idle: usize,
    ) -> Self {
        Self {
            endpoint,
            tls,
            timeout,
            max_body,
            idle: Mutex::new(Vec::new()),
            max_idle: max_idle.max(1),
        }
    }

    pub(crate) fn host_header(&self) -> String {
        self.endpoint.host_header()
    }

    /// A new connection, within `deadline`: the name lookup, the connect and the TLS handshake.
    fn connect(&self, deadline: &mut Deadline) -> Result<Conn, HttpError> {
        let left = deadline.remaining().ok_or_else(deadline::timed_out)?;
        let addrs = deadline::resolve(&self.endpoint.host, self.endpoint.port, left)
            .map_err(HttpError::Connect)?;
        let mut last = format!("{} has no address", self.endpoint.host);
        for addr in addrs {
            let left = deadline.remaining().ok_or_else(deadline::timed_out)?;
            match TcpStream::connect_timeout(&addr, left.min(self.timeout)) {
                Ok(tcp) => {
                    tcp.set_read_timeout(Some(self.timeout))?;
                    tcp.set_write_timeout(Some(self.timeout))?;
                    deadline.watch(&tcp);
                    let _ = tcp.set_nodelay(true);
                    let stream = match (&self.endpoint.scheme, &self.tls) {
                        (Scheme::Https, Some(tls)) => Stream::Tls(Box::new(
                            tls.connect(&self.endpoint.host, tcp)
                                .map_err(|e| HttpError::Tls(e.to_string()))?,
                        )),
                        (Scheme::Https, None) => {
                            return Err(HttpError::Tls("no TLS client".into()));
                        }
                        (Scheme::Http, _) => Stream::Plain(tcp),
                    };
                    return Ok(Conn {
                        io: BufReader::with_capacity(64 * 1024, stream),
                        reused: false,
                    });
                }
                Err(e) => last = format!("{addr}: {e}"),
            }
        }
        Err(HttpError::Connect(last))
    }

    fn take(&self, deadline: &mut Deadline) -> Result<Conn, HttpError> {
        let idle = self.idle.lock().unwrap_or_else(|e| e.into_inner()).pop();
        match idle {
            Some(mut conn) => {
                conn.reused = true;
                deadline.watch(conn.io.get_ref().tcp());
                Ok(conn)
            }
            None => self.connect(deadline),
        }
    }

    fn give_back(&self, conn: Conn) {
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        if idle.len() < self.max_idle {
            idle.push(conn);
        }
    }

    /// Sends one request and reads its answer, all within the timeout (APIPE-44). A reused
    /// connection the server had closed is retried once on a fresh one, in the same time.
    pub(crate) fn send(&self, wire: &Wire) -> Result<Response, HttpError> {
        let mut deadline = Deadline::new(self.timeout);
        let result = self.send_within(wire, &mut deadline);
        let fired = deadline.finish();
        match result {
            // The connection was shut down under the request: whatever it failed with, it ran
            // out of time.
            Err(_) if fired => Err(HttpError::Io(deadline::timed_out())),
            Ok((response, conn)) => {
                if let (false, Some(mut conn)) = (fired, conn) {
                    conn.reused = false;
                    self.give_back(conn);
                }
                Ok(response)
            }
            Err(e) => Err(e),
        }
    }

    /// [`Client::send`]'s answer, and its connection when it may carry another request.
    fn send_within(
        &self,
        wire: &Wire,
        deadline: &mut Deadline,
    ) -> Result<(Response, Option<Conn>), HttpError> {
        let mut conn = self.take(deadline)?;
        let result = exchange(&mut conn, wire, self.max_body);
        let (conn, result) = match result {
            // A stale keep-alive connection, never a timeout: that would double the wait.
            Err(HttpError::Closed) if conn.reused && deadline.remaining().is_some() => {
                let mut fresh = self.connect(deadline)?;
                let result = exchange(&mut fresh, wire, self.max_body);
                (fresh, result)
            }
            Err(HttpError::Io(ref e))
                if conn.reused && !is_timeout(e) && deadline.remaining().is_some() =>
            {
                let mut fresh = self.connect(deadline)?;
                let result = exchange(&mut fresh, wire, self.max_body);
                (fresh, result)
            }
            other => (conn, other),
        };
        let response = result?;
        let keep = response.keep_alive.then_some(conn);
        Ok((response, keep))
    }

    /// Sends bodiless-answer requests (HEAD) back to back on one connection, in windows of
    /// [`PIPELINE_WINDOW`], and returns their statuses in order. If the server closes the
    /// connection, the unanswered requests go again on a new one. Each window, its connection
    /// included, has the timeout as its deadline (APIPE-44).
    pub(crate) fn pipeline(&self, wires: &[Wire]) -> Result<Vec<u16>, HttpError> {
        debug_assert!(wires.iter().all(|w| w.head));
        let mut statuses = Vec::with_capacity(wires.len());
        let mut stalls = 0;
        let mut conn: Option<Conn> = None;
        while statuses.len() < wires.len() {
            let mut deadline = Deadline::new(self.timeout);
            let window = self.pipeline_window(
                wires,
                &mut statuses,
                &mut stalls,
                conn.take(),
                &mut deadline,
            );
            let fired = deadline.finish();
            conn = match window {
                Err(_) if fired => return Err(HttpError::Io(deadline::timed_out())),
                Err(e) => return Err(e),
                // A connection shut down just as its window finished is not kept.
                Ok(next) => next.filter(|_| !fired),
            };
        }
        if let Some(open) = conn {
            self.give_back(open);
        }
        Ok(statuses)
    }

    /// One window of [`Client::pipeline`]: the connection to go on with, if any.
    fn pipeline_window(
        &self,
        wires: &[Wire],
        statuses: &mut Vec<u16>,
        stalls: &mut usize,
        conn: Option<Conn>,
        deadline: &mut Deadline,
    ) -> Result<Option<Conn>, HttpError> {
        let mut open = match conn {
            Some(open) => {
                deadline.watch(open.io.get_ref().tcp());
                open
            }
            None => self.take(deadline)?,
        };
        let start = statuses.len();
        let end = (start + PIPELINE_WINDOW).min(wires.len());
        let mut batch = Vec::new();
        for wire in &wires[start..end] {
            batch.extend_from_slice(&wire.bytes);
        }
        let written = open
            .io
            .get_mut()
            .write_all(&batch)
            .and_then(|()| open.io.get_mut().flush());
        let mut closed = written.is_err();
        if !closed {
            for _ in start..end {
                match read_response(&mut open.io, true, self.max_body) {
                    Ok(response) => {
                        statuses.push(response.status);
                        if !response.keep_alive {
                            closed = true;
                            break;
                        }
                    }
                    Err(HttpError::Closed) => {
                        closed = true;
                        break;
                    }
                    Err(HttpError::Io(ref e))
                        if open.reused && statuses.len() == start && !is_timeout(e) =>
                    {
                        closed = true;
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        if closed && deadline.remaining().is_none() {
            return Err(HttpError::Io(deadline::timed_out()));
        }
        if statuses.len() == start {
            *stalls += 1;
            if *stalls > MAX_STALLS {
                return Err(match written {
                    Err(e) => HttpError::Io(e),
                    Ok(()) => HttpError::Closed,
                });
            }
        } else {
            *stalls = 0;
        }
        if !closed {
            open.reused = false;
            Ok(Some(open))
        } else if statuses.len() < wires.len() {
            // A fresh connection for the rest, never a stale pooled one; it gets its own
            // window's time.
            Ok(Some(self.connect(&mut Deadline::new(self.timeout))?))
        } else {
            Ok(None)
        }
    }
}

fn exchange(conn: &mut Conn, wire: &Wire, max_body: u64) -> Result<Response, HttpError> {
    let stream = conn.io.get_mut();
    stream.write_all(&wire.bytes)?;
    stream.flush()?;
    read_response(&mut conn.io, wire.head, max_body)
}

/// Reads one line ending in CRLF, at most `budget` bytes (which it lowers). `Ok(None)` at a
/// clean end of stream before any byte.
fn read_line(
    reader: &mut impl BufRead,
    budget: &mut usize,
    too_long: &'static str,
) -> Result<Option<Vec<u8>>, HttpError> {
    let mut line = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(HttpError::Protocol("truncated"))
            };
        }
        let (take, done) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (available.len(), false),
        };
        if take > *budget {
            return Err(HttpError::Protocol(too_long));
        }
        *budget -= take;
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if done {
            if line.len() < 2 || line[line.len() - 2] != b'\r' {
                return Err(HttpError::Protocol("a line does not end in CRLF"));
            }
            line.truncate(line.len() - 2);
            return Ok(Some(line));
        }
    }
}

fn token_ok(name: &[u8]) -> bool {
    !name.is_empty()
        && name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b))
}

/// Reads one response. `head` says the request was HEAD, whose answer has no body.
pub(crate) fn read_response(
    reader: &mut impl BufRead,
    head: bool,
    max_body: u64,
) -> Result<Response, HttpError> {
    let mut informational = 0;
    let (status, minor, headers) = loop {
        let mut budget = MAX_HEAD_BYTES;
        let line = match read_line(reader, &mut budget, "the head is too long") {
            Ok(Some(line)) => line,
            Ok(None) => return Err(HttpError::Closed),
            Err(HttpError::Io(e))
                if informational == 0
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) =>
            {
                return Err(HttpError::Closed)
            }
            Err(e) => return Err(e),
        };
        let (minor, status) = parse_status(&line)?;
        let mut headers = Vec::new();
        loop {
            let line = read_line(reader, &mut budget, "the head is too long")?
                .ok_or(HttpError::Protocol("truncated"))?;
            if line.is_empty() {
                break;
            }
            if headers.len() == MAX_HEADERS {
                return Err(HttpError::Protocol("too many headers"));
            }
            if line[0] == b' ' || line[0] == b'\t' {
                return Err(HttpError::Protocol("a folded header"));
            }
            let colon = line
                .iter()
                .position(|&b| b == b':')
                .ok_or(HttpError::Protocol("a header without a colon"))?;
            let (name, value) = (&line[..colon], &line[colon + 1..]);
            if !token_ok(name) {
                return Err(HttpError::Protocol("a bad header name"));
            }
            let value = std::str::from_utf8(value)
                .map_err(|_| HttpError::Protocol("a header that is not text"))?;
            headers.push((
                String::from_utf8_lossy(name).to_ascii_lowercase(),
                value.trim_matches([' ', '\t']).to_string(),
            ));
        }
        if (100..200).contains(&status) {
            if status == 101 {
                return Err(HttpError::Protocol("switching protocols"));
            }
            informational += 1;
            if informational > MAX_INFORMATIONAL {
                return Err(HttpError::Protocol("too many informational answers"));
            }
            continue;
        }
        break (status, minor, headers);
    };
    let values = |name: &str| -> Vec<&str> {
        headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    };
    let close = values("connection")
        .iter()
        .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close")));
    let mut keep_alive = minor == 1 && !close;
    let no_body = head || status == 204 || status == 304;
    let lengths = values("content-length");
    let codings = values("transfer-encoding");
    let body = if no_body {
        Vec::new()
    } else if !codings.is_empty() {
        if !lengths.is_empty() {
            return Err(HttpError::Protocol("Content-Length with Transfer-Encoding"));
        }
        if minor == 0 || codings.len() != 1 || !codings[0].eq_ignore_ascii_case("chunked") {
            return Err(HttpError::Protocol("a transfer coding other than chunked"));
        }
        read_chunked(reader, max_body)?
    } else if let Some(first) = lengths.first() {
        let parse = |v: &str| -> Option<u64> {
            (!v.is_empty() && v.len() <= 19 && v.bytes().all(|b| b.is_ascii_digit()))
                .then(|| v.parse().ok())
                .flatten()
        };
        let declared = parse(first).ok_or(HttpError::Protocol("a bad Content-Length"))?;
        if lengths.iter().any(|v| parse(v) != Some(declared)) {
            return Err(HttpError::Protocol("differing Content-Lengths"));
        }
        if declared > max_body {
            return Err(HttpError::TooLarge {
                declared: Some(declared),
                cap: max_body,
            });
        }
        read_exact_bounded(reader, declared)?
    } else {
        // Delimited by the end of the stream.
        keep_alive = false;
        let mut body = Vec::new();
        reader.take(max_body + 1).read_to_end(&mut body)?;
        if body.len() as u64 > max_body {
            return Err(HttpError::TooLarge {
                declared: None,
                cap: max_body,
            });
        }
        body
    };
    Ok(Response {
        status,
        headers,
        body,
        keep_alive,
    })
}

fn parse_status(line: &[u8]) -> Result<(u8, u16), HttpError> {
    let bad = HttpError::Protocol("a bad status line");
    let minor = match line.get(..9) {
        Some(b"HTTP/1.1 ") => 1,
        Some(b"HTTP/1.0 ") => 0,
        _ => return Err(bad),
    };
    let code = line
        .get(9..12)
        .ok_or(HttpError::Protocol("a bad status line"))?;
    if !code.iter().all(u8::is_ascii_digit) || !matches!(line.get(12), None | Some(b' ')) {
        return Err(bad);
    }
    let status = code.iter().fold(0u16, |n, d| n * 10 + u16::from(d - b'0'));
    if !(100..600).contains(&status) {
        return Err(bad);
    }
    Ok((minor, status))
}

/// Exactly `len` bytes; the buffer grows with what arrives and never past `len`.
fn read_exact_bounded(reader: &mut impl BufRead, len: u64) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::with_capacity(len.min(FIRST_BODY_ALLOCATION) as usize);
    reader.take(len).read_to_end(&mut body)?;
    if (body.len() as u64) < len {
        return Err(HttpError::Protocol("the body ended early"));
    }
    Ok(body)
}

fn read_chunked(reader: &mut impl BufRead, max_body: u64) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    loop {
        let mut budget = MAX_CHUNK_LINE;
        let line = read_line(reader, &mut budget, "a chunk line is too long")?
            .ok_or(HttpError::Protocol("truncated"))?;
        let size = line.split(|&b| b == b';').next().unwrap_or_default();
        let size = std::str::from_utf8(size)
            .ok()
            .map(|s| s.trim_matches([' ', '\t']))
            .filter(|s| !s.is_empty() && s.len() <= 15 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or(HttpError::Protocol("a bad chunk size"))?;
        if size == 0 {
            let mut budget = MAX_HEAD_BYTES;
            loop {
                let line = read_line(reader, &mut budget, "the trailer is too long")?
                    .ok_or(HttpError::Protocol("truncated"))?;
                if line.is_empty() {
                    return Ok(body);
                }
            }
        }
        let total = body.len() as u64 + size;
        if total > max_body {
            return Err(HttpError::TooLarge {
                declared: None,
                cap: max_body,
            });
        }
        let chunk = read_exact_bounded(reader, size)?;
        body.extend_from_slice(&chunk);
        let mut budget = 2;
        let end = read_line(reader, &mut budget, "a chunk is longer than its size")?
            .ok_or(HttpError::Protocol("truncated"))?;
        if !end.is_empty() {
            return Err(HttpError::Protocol("a chunk is longer than its size"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8], head: bool, cap: u64) -> Result<Response, HttpError> {
        read_response(&mut BufReader::new(bytes), head, cap)
    }

    #[test]
    fn lengths_chunks_and_bodiless_answers() {
        let r = read(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nETag: \"x\"\r\n\r\nabc",
            false,
            10,
        )
        .unwrap();
        assert_eq!(
            (r.status, r.body.as_slice(), r.keep_alive),
            (200, b"abc".as_slice(), true)
        );
        assert_eq!(r.header("etag"), Some("\"x\""));
        let r = read(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
              3;x=y\r\nabc\r\n2\r\nde\r\n0\r\nT: 1\r\n\r\n",
            false,
            10,
        )
        .unwrap();
        assert_eq!(r.body, b"abcde");
        // A HEAD answer declares the length but carries no body.
        let r = read(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n", true, 10).unwrap();
        assert!(r.body.is_empty() && r.keep_alive);
        let r = read(
            b"HTTP/1.1 304 Not Modified\r\nContent-Length: 5\r\n\r\n",
            false,
            10,
        )
        .unwrap();
        assert!(r.body.is_empty());
        let r = read(b"HTTP/1.0 200 OK\r\n\r\nto the end", false, 100).unwrap();
        assert_eq!(
            (r.body.as_slice(), r.keep_alive),
            (b"to the end".as_slice(), false)
        );
        let r = read(
            b"HTTP/1.1 404 NF\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            false,
            1,
        )
        .unwrap();
        assert_eq!((r.status, r.keep_alive), (404, false));
    }

    #[test]
    fn hostile_answers_are_refused() {
        let cases: &[&[u8]] = &[
            b"garbage\r\n\r\n",
            b"HTTP/1.1 2000 OK\r\n\r\n",
            b"HTTP/1.1 099 x\r\n\r\n",
            b"HTTP/1.1 200 OK\n\n",
            b"HTTP/1.1 200 OK\r\nBad Name: x\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nA: b\r\n folded\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\nabcd",
            b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n0\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab",
            b"HTTP/1.1 101 Switching\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 1",
        ];
        for case in cases {
            assert!(
                read(case, false, 100).is_err(),
                "{}",
                String::from_utf8_lossy(case)
            );
        }
        let mut long = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_HEAD_BYTES));
        long.extend(b"\r\n\r\n");
        assert!(read(&long, false, 100).is_err());
        let mut many = b"HTTP/1.1 200 OK\r\n".to_vec();
        for n in 0..=MAX_HEADERS {
            many.extend(format!("X{n}: y\r\n").as_bytes());
        }
        many.extend(b"\r\n");
        assert!(read(&many, false, 100).is_err());
        assert!(matches!(read(b"", false, 1), Err(HttpError::Closed)));
    }

    #[test]
    fn bodies_over_the_cap_are_refused_before_they_are_read() {
        let err = read(
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\nab",
            false,
            1000,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            HttpError::TooLarge {
                declared: Some(99_999_999_999),
                ..
            }
        ));
        assert!(err.to_string().contains("cap"));
        let err = read(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nfffffffff\r\n",
            false,
            1000,
        )
        .unwrap_err();
        assert!(matches!(err, HttpError::TooLarge { declared: None, .. }));
        let err = read(b"HTTP/1.0 200 OK\r\n\r\n0123456789", false, 5).unwrap_err();
        assert!(matches!(err, HttpError::TooLarge { .. }));
    }

    #[test]
    fn requests_are_written_with_their_length() {
        let wire = write_request("PUT", "/a/b", "h:1", &[("X".into(), "y".into())], b"body");
        assert_eq!(
            wire.bytes,
            b"PUT /a/b HTTP/1.1\r\nHost: h:1\r\nX: y\r\nContent-Length: 4\r\n\
              Connection: keep-alive\r\n\r\nbody"
        );
        let wire = write_request("HEAD", "/a", "h", &[], b"");
        assert!(
            wire.head
                && !String::from_utf8(wire.bytes)
                    .unwrap()
                    .contains("Content-Length")
        );
    }
}
