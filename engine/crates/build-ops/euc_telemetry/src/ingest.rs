//! A local ingest server: enough of the ingest service to run the client end to end on one
//! machine. It listens on a loopback port with std's `TcpListener`, speaks plain HTTP/1.1, checks
//! every event against the registry (unknown names and bad props are dropped and counted),
//! symbolicates crash uploads with a [`SymbolIndex`] and serves the signed remote config
//! document. The column store is a `Vec`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::crash::{CrashFree, CrashUpload, SymbolIndex, SymbolicatedCrash};
use crate::event::{EventRegistry, Prop, SessionId, TelemetryEvent};
use crate::upload::{
    content_length, content_type, decompress_batch, split_head, BATCH_CONTENT_TYPE,
    BATCH_ZSTD_CONTENT_TYPE, CONFIG_PATH, CRASH_PATH, EVENTS_PATH, MAX_BATCH_BYTES,
};
use crate::TelemetryError;

/// The largest crash upload the server reads.
const MAX_CRASH_BYTES: usize = 8 * 1024 * 1024;

/// What the server has stored.
#[derive(Clone, Debug, Default)]
pub struct IngestStore {
    pub events: Vec<TelemetryEvent>,
    pub crashes: Vec<SymbolicatedCrash>,
    /// Events dropped: unknown names, wrong props, personal-looking values.
    pub rejected: u64,
    /// Requests received of any kind.
    pub requests: u64,
    /// Request bytes received (heads and bodies).
    pub bytes: u64,
}

struct Shared {
    registry: Arc<EventRegistry>,
    symbols: SymbolIndex,
    store: Mutex<IngestStore>,
    config: Mutex<Option<Vec<u8>>>,
    fail_next: AtomicU32,
}

/// The local ingest server. Stops when dropped.
pub struct IngestServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl IngestServer {
    /// Starts a server on a free loopback port.
    pub fn start(
        registry: Arc<EventRegistry>,
        symbols: SymbolIndex,
    ) -> Result<Self, TelemetryError> {
        let fail = |e: std::io::Error| TelemetryError::Transport(e.to_string());
        let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        let addr = listener.local_addr().map_err(fail)?;
        let shared = Arc::new(Shared {
            registry,
            symbols,
            store: Mutex::new(IngestStore::default()),
            config: Mutex::new(None),
            fail_next: AtomicU32::new(0),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (shared.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("euc-telemetry-ingest".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if st.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(stream) = conn {
                        serve(&s, stream);
                    }
                }
            })
            .map_err(fail)?;
        Ok(Self {
            addr,
            shared,
            stop,
            thread: Some(thread),
        })
    }

    /// The address to point an [`crate::HttpTransport`] at.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// A copy of what is stored.
    pub fn store(&self) -> IngestStore {
        self.shared
            .store
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Sets the signed config envelope `GET /v1/config` serves.
    pub fn set_config(&self, envelope: Vec<u8>) {
        if let Ok(mut c) = self.shared.config.lock() {
            *c = Some(envelope);
        }
    }

    /// Answers the next `n` requests with 503, as an outage would.
    pub fn fail_next(&self, n: u32) {
        self.shared.fail_next.store(n, Ordering::Relaxed);
    }

    /// The crash-free figure from what came back: sessions are those with a `session.start`
    /// event; a session crashed when a crash upload names it or its `session.end` says so.
    pub fn crash_free(&self) -> CrashFree {
        let store = self.store();
        let registry = &self.shared.registry;
        let start = registry.id("session.start");
        let end = registry.id("session.end");
        let started = store
            .events
            .iter()
            .filter(|e| Some(e.name) == start)
            .map(|e| e.session);
        let ended_crashed = store
            .events
            .iter()
            .filter(|e| Some(e.name) == end && e.props.get(1) == Some(&Prop::Bool(true)))
            .map(|e| e.session);
        let uploaded = store
            .crashes
            .iter()
            .filter_map(|c| c.upload.session.map(SessionId));
        CrashFree::from_sessions(started, ended_crashed.chain(uploaded))
    }
}

impl Drop for IngestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(shared: &Shared, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let (head, body) = loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
        if let Some((head, body)) = split_head(&raw) {
            let want = content_length(head).unwrap_or(0);
            // A batch's cap holds before its body is read (TELE-09); only crash uploads are larger.
            let batch = head
                .lines()
                .next()
                .is_some_and(|l| l.split_whitespace().nth(1) == Some(EVENTS_PATH));
            let cap = if batch {
                MAX_BATCH_BYTES
            } else {
                MAX_CRASH_BYTES
            };
            if want > cap {
                respond(&mut stream, 413, b"too large");
                return;
            }
            if body.len() >= want {
                break (head.to_string(), body[..want].to_vec());
            }
        }
        if raw.len() > MAX_CRASH_BYTES + 8192 {
            return;
        }
    };
    if let Ok(mut s) = shared.store.lock() {
        s.requests += 1;
        s.bytes += raw.len() as u64;
    }
    if shared
        .fail_next
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
        .is_ok()
    {
        respond(&mut stream, 503, b"unavailable");
        return;
    }
    let mut parts = head.lines().next().unwrap_or("").split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    match (method, path) {
        ("POST", EVENTS_PATH) => {
            if body.len() > MAX_BATCH_BYTES {
                respond(&mut stream, 413, b"batch too large");
                return;
            }
            // JSON, or one zstd frame of it (TELE-09); anything else is 415, which tells a
            // client to fall back to JSON.
            let json = match content_type(&head) {
                Some(t) if t.eq_ignore_ascii_case(BATCH_CONTENT_TYPE) => body,
                Some(t) if t.eq_ignore_ascii_case(BATCH_ZSTD_CONTENT_TYPE) => {
                    match decompress_batch(&body) {
                        Ok(json) => json,
                        Err(status) => {
                            respond(&mut stream, status, b"bad compressed batch");
                            return;
                        }
                    }
                }
                _ => {
                    respond(&mut stream, 415, b"unsupported batch type");
                    return;
                }
            };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&json) else {
                respond(&mut stream, 400, b"not a batch");
                return;
            };
            let items = value
                .get("events")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let (mut ok, mut bad) = (Vec::new(), 0);
            for item in &items {
                match shared.registry.from_json(item) {
                    Ok(e) => ok.push(e),
                    Err(_) => bad += 1,
                }
            }
            let accepted = ok.len();
            if let Ok(mut s) = shared.store.lock() {
                s.events.extend(ok);
                s.rejected += bad;
            }
            respond(
                &mut stream,
                200,
                format!("{{\"accepted\":{accepted},\"rejected\":{bad}}}").as_bytes(),
            );
        }
        ("POST", CRASH_PATH) => match serde_json::from_slice::<CrashUpload>(&body) {
            Ok(upload) => {
                let crash = shared.symbols.symbolicate(&upload);
                let reply = serde_json::to_vec(&crash).unwrap_or_default();
                if let Ok(mut s) = shared.store.lock() {
                    s.crashes.push(crash);
                }
                respond(&mut stream, 200, &reply);
            }
            Err(_) => respond(&mut stream, 400, b"not a crash upload"),
        },
        ("GET", CONFIG_PATH) => {
            let config = shared.config.lock().ok().and_then(|c| c.clone());
            match config {
                Some(bytes) => respond(&mut stream, 200, &bytes),
                None => respond(&mut stream, 404, b"no config"),
            }
        }
        _ => respond(&mut stream, 404, b"not found"),
    }
}

fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        _ => "Service Unavailable",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}
