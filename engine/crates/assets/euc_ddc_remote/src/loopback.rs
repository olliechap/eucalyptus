//! A loopback HTTP server for tests (the `loopback` feature): std threads, objects in memory,
//! switches for the ways a real cache fails, and a log of what was asked. It speaks enough of
//! HTTP/1.1 and of S3 for this crate's client: GET, HEAD and PUT with `If-None-Match: *`,
//! keep-alive and pipelining, and an optional SigV4 check against known test keys. Never in a
//! shipping build; it opens no port but 127.0.0.1's.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_tls::{self_signed, TlsServer};

use crate::address::{Credentials, Secret};
use crate::sigv4::{sha256_hex, sign, ToSign};

/// How the server answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// As a cache: 200 and 404, 412 for a conditional put of a key that is there.
    Normal,
    /// Reads requests and never answers.
    Silent,
    /// Answers with bytes that are not HTTP, then closes.
    Garbage,
    /// Answers every request with this status and no body.
    Status(u16),
    /// Answers a GET with a length past any cap, sends a few bytes and closes.
    HugeLength,
    /// Answers a GET with chunks until the client stops reading.
    HugeChunked,
    /// Closes every connection without reading it.
    Hangup,
}

/// One request the server read.
#[derive(Clone, Debug)]
pub struct Logged {
    pub method: String,
    pub path: String,
    /// Names lowercase.
    pub headers: Vec<(String, String)>,
    /// Whether its SigV4 signature checked out (`None` when not checked).
    pub signed_ok: Option<bool>,
}

impl Logged {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

struct SigCheck {
    creds: Credentials,
    region: String,
}

#[derive(Default)]
struct State {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    log: Mutex<Vec<Logged>>,
    logging: AtomicBool,
    mode: Mutex<Option<Mode>>,
    close_every: AtomicUsize,
    connections: AtomicUsize,
    sigv4: Mutex<Option<SigCheck>>,
    stop: AtomicBool,
}

/// The server; it stops when dropped.
pub struct LoopbackServer {
    addr: SocketAddr,
    state: Arc<State>,
    accept: Option<std::thread::JoinHandle<()>>,
    tls: bool,
}

impl LoopbackServer {
    /// A plain HTTP server on a free 127.0.0.1 port.
    pub fn start() -> Self {
        Self::start_with(None)
    }

    /// An HTTPS server with a fresh self-signed certificate for `127.0.0.1`, and that
    /// certificate's PEM for the client's roots.
    pub fn start_tls() -> (Self, Vec<u8>) {
        let cert = self_signed(&["127.0.0.1"]).expect("a self-signed certificate");
        let server = TlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes())
            .expect("a TLS server config");
        (Self::start_with(Some(server)), cert.cert_pem.into_bytes())
    }

    fn start_with(tls: Option<TlsServer>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let addr = listener.local_addr().expect("its address");
        let state = Arc::new(State::default());
        state.logging.store(true, Ordering::Relaxed);
        let shared = Arc::clone(&state);
        let is_tls = tls.is_some();
        let accept = std::thread::Builder::new()
            .name("loopback-accept".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if shared.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    shared.connections.fetch_add(1, Ordering::Relaxed);
                    let state = Arc::clone(&shared);
                    let tls = tls.clone();
                    let _ = std::thread::Builder::new()
                        .name("loopback-conn".into())
                        .spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                            let _ = stream.set_nodelay(true);
                            if state.mode() == Mode::Hangup {
                                return;
                            }
                            match tls {
                                Some(tls) => {
                                    if let Ok(stream) = tls.accept(stream) {
                                        serve(&state, BufReader::new(stream));
                                    }
                                }
                                None => serve(&state, BufReader::new(stream)),
                            }
                        });
                }
            })
            .expect("the accept thread");
        Self {
            addr,
            state,
            accept: Some(accept),
            tls: is_tls,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// `http://127.0.0.1:<port><path>` (or `https://` for a TLS server).
    pub fn url(&self, path: &str) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}{path}", self.addr)
    }

    pub fn set_mode(&self, mode: Mode) {
        *self.state.mode.lock().unwrap_or_else(|e| e.into_inner()) = Some(mode);
    }

    /// Closes each connection after `n` answers (`Connection: close`); 0 never does.
    pub fn close_every(&self, n: usize) {
        self.state.close_every.store(n, Ordering::Relaxed);
    }

    /// Checks every request's SigV4 signature against these keys; a request that fails gets
    /// 403. Give it published example keys only.
    pub fn require_sigv4(&self, access_key: &str, secret_key: &str, region: &str) {
        *self.state.sigv4.lock().unwrap_or_else(|e| e.into_inner()) = Some(SigCheck {
            creds: Credentials {
                access_key: Secret::new(access_key),
                secret_key: Secret::new(secret_key),
                session_token: None,
            },
            region: region.into(),
        });
    }

    /// Whether requests are logged (on by default; a bench turns it off).
    pub fn set_logging(&self, on: bool) {
        self.state.logging.store(on, Ordering::Relaxed);
    }

    pub fn objects(&self) -> BTreeMap<String, Vec<u8>> {
        self.state
            .objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn object(&self, path: &str) -> Option<Vec<u8>> {
        self.state
            .objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned()
    }

    pub fn set_object(&self, path: &str, bytes: Vec<u8>) {
        self.state
            .objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.into(), bytes);
    }

    pub fn requests(&self) -> Vec<Logged> {
        self.state
            .log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear_requests(&self) {
        self.state
            .log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Connections accepted so far.
    pub fn connections(&self) -> usize {
        self.state.connections.load(Ordering::Relaxed)
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl State {
    fn mode(&self) -> Mode {
        self.mode
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(Mode::Normal)
    }
}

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
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request<S: Read>(io: &mut BufReader<S>) -> Option<Request> {
    let mut line = String::new();
    if io.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.trim_end().split(' ');
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if io.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
    }
    let len: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    io.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

/// Whether `req` carries a good SigV4 signature for `check`.
fn signature_ok(req: &Request, check: &SigCheck) -> bool {
    let Some(auth) = req.header("authorization") else {
        return false;
    };
    let (Some(date), Some(payload), Some(host)) = (
        req.header("x-amz-date"),
        req.header("x-amz-content-sha256"),
        req.header("host"),
    ) else {
        return false;
    };
    if payload != sha256_hex(&req.body) {
        return false;
    }
    let Some(signed) = auth
        .split("SignedHeaders=")
        .nth(1)
        .and_then(|s| s.split(',').next())
    else {
        return false;
    };
    let added = [
        "host",
        "x-amz-date",
        "x-amz-content-sha256",
        "x-amz-security-token",
    ];
    let headers: Vec<(String, String)> = signed
        .split(';')
        .filter(|n| !added.contains(n))
        .filter_map(|n| req.header(n).map(|v| (n.to_string(), v.to_string())))
        .collect();
    let (path, query) = req.path.split_once('?').unwrap_or((&req.path, ""));
    let expected = sign(
        &ToSign {
            method: &req.method,
            path,
            query,
            host,
            headers: &headers,
            payload_sha256: payload,
            amz_date: date,
            region: &check.region,
        },
        &check.creds,
        &mut None,
    );
    expected.last().is_some_and(|(_, v)| v == auth)
}

fn respond<S: Write>(io: &mut S, status: u16, headers: &[(&str, String)], body: &[u8]) -> bool {
    let mut out = format!("HTTP/1.1 {status} X\r\n");
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    io.write_all(&bytes).and_then(|()| io.flush()).is_ok()
}

fn serve<S: Read + Write>(state: &State, mut io: BufReader<S>) {
    let mut answered = 0usize;
    while let Some(req) = read_request(&mut io) {
        if state.stop.load(Ordering::Relaxed) {
            return;
        }
        let signed_ok = state
            .sigv4
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|check| signature_ok(&req, check));
        if state.logging.load(Ordering::Relaxed) {
            state
                .log
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Logged {
                    method: req.method.clone(),
                    path: req.path.clone(),
                    headers: req.headers.clone(),
                    signed_ok,
                });
        }
        let out = io.get_mut();
        answered += 1;
        let every = state.close_every.load(Ordering::Relaxed);
        let closing = every > 0 && answered.is_multiple_of(every);
        let mut headers: Vec<(&str, String)> = Vec::new();
        if closing {
            headers.push(("Connection", "close".into()));
        }
        let ok = match state.mode() {
            Mode::Silent => continue,
            Mode::Hangup => return,
            Mode::Garbage => {
                let _ = out.write_all(b"SPEAKING NONSENSE\r\n\r\n");
                return;
            }
            Mode::Status(status) => {
                headers.push(("Content-Length", "0".into()));
                respond(out, status, &headers, b"")
            }
            Mode::HugeLength if req.method == "GET" => {
                headers.push(("Content-Length", "99999999999".into()));
                let _ = respond(out, 200, &headers, b"MDDC");
                return;
            }
            Mode::HugeChunked if req.method == "GET" => {
                headers.push(("Transfer-Encoding", "chunked".into()));
                if !respond(out, 200, &headers, b"") {
                    return;
                }
                let chunk = vec![b'x'; 64 * 1024];
                let mut head = format!("{:x}\r\n", chunk.len()).into_bytes();
                head.extend_from_slice(&chunk);
                head.extend_from_slice(b"\r\n");
                // Until the client stops reading, up to 64 MiB.
                for _ in 0..1024 {
                    if out.write_all(&head).is_err() {
                        return;
                    }
                }
                return;
            }
            _ if signed_ok == Some(false) => {
                headers.push(("Content-Length", "0".into()));
                respond(out, 403, &headers, b"")
            }
            _ => {
                let mut objects = state.objects.lock().unwrap_or_else(|e| e.into_inner());
                match req.method.as_str() {
                    "GET" => match objects.get(&req.path) {
                        Some(body) => {
                            let body = body.clone();
                            drop(objects);
                            headers.push(("Content-Length", body.len().to_string()));
                            headers.push(("ETag", format!("\"{}\"", &sha256_hex(&body)[..32])));
                            respond(out, 200, &headers, &body)
                        }
                        None => {
                            drop(objects);
                            headers.push(("Content-Length", "0".into()));
                            respond(out, 404, &headers, b"")
                        }
                    },
                    "HEAD" => {
                        let len = objects.get(&req.path).map(Vec::len);
                        drop(objects);
                        match len {
                            Some(len) => {
                                headers.push(("Content-Length", len.to_string()));
                                respond(out, 200, &headers, b"")
                            }
                            None => respond(out, 404, &headers, b""),
                        }
                    }
                    "PUT" => {
                        let conditional = req.header("if-none-match") == Some("*");
                        let status = if conditional && objects.contains_key(&req.path) {
                            412
                        } else {
                            objects.insert(req.path.clone(), req.body);
                            200
                        };
                        drop(objects);
                        headers.push(("Content-Length", "0".into()));
                        respond(out, status, &headers, b"")
                    }
                    _ => {
                        drop(objects);
                        headers.push(("Content-Length", "0".into()));
                        respond(out, 405, &headers, b"")
                    }
                }
            }
        };
        if !ok || closing {
            return;
        }
    }
}
