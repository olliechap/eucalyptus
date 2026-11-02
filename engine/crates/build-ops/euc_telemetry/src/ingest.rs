//! A local ingest server: enough of the ingest service to run the client end to end on one
//! machine. It listens on a loopback port with std's `TcpListener`, speaks plain HTTP/1.1, checks
//! every event against the registry (unknown names and bad props are dropped and counted),
//! symbolicates crash uploads with a [`SymbolIndex`] and serves the signed remote config
//! document. The column store is a `Vec` per residency region.
//!
//! Consent and region (TELE-10): every request declares the consent the client was under
//! ([`CONSENT_HEADER`]) and its region ([`REGION_HEADER`]). Events the declared consent does not
//! cover are dropped and counted, never stored; a missing or unknown consent is `none`. A region
//! this ingest does not serve is refused with 421 before the body is read, and a request with no
//! region belongs to the home region. A crash upload needs crash consent unless the region's
//! [`RegionPolicy`] keeps crashes without it (403 otherwise). Each region's data is kept apart and
//! [`IngestServer::expire`] removes what is past that region's retention.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::consent::Consent;
use crate::crash::{CrashFree, CrashUpload, SymbolIndex, SymbolicatedCrash};
use crate::event::{EventRegistry, Prop, SessionId, TelemetryEvent};
use crate::policy::{valid_region, RegionPolicies, RegionPolicy};
use crate::upload::{
    content_length, content_type, decompress_batch, header, split_head, BATCH_CONTENT_TYPE,
    BATCH_ZSTD_CONTENT_TYPE, CONFIG_PATH, CONSENT_HEADER, CRASH_PATH, EVENTS_PATH, MAX_BATCH_BYTES,
    REGION_HEADER,
};
use crate::TelemetryError;

/// The largest crash upload the server reads.
const MAX_CRASH_BYTES: usize = 8 * 1024 * 1024;

/// The region [`IngestServer::start`] serves.
pub const LOCAL_REGION: &str = "local";

/// Reads the time in Unix seconds; ingest stamps what it stores with it.
pub type IngestClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The wall clock in Unix seconds. Ingest is a service: its retention runs on real time.
#[allow(clippy::disallowed_methods)]
fn wall_unix_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How an ingest server starts: what it checks against, the regions it serves and its clock.
#[derive(Clone)]
pub struct IngestConfig {
    pub registry: Arc<EventRegistry>,
    pub symbols: SymbolIndex,
    /// The regions served, each with its policy.
    pub policies: RegionPolicies,
    /// The region a request with no region header belongs to. It must be in `policies`.
    pub home: String,
    pub clock: IngestClock,
}

impl IngestConfig {
    /// Serves every region in `policies`, `home` among them, on the wall clock.
    pub fn new(
        registry: Arc<EventRegistry>,
        symbols: SymbolIndex,
        policies: RegionPolicies,
        home: &str,
    ) -> Self {
        Self {
            registry,
            symbols,
            policies,
            home: home.to_string(),
            clock: Arc::new(wall_unix_s),
        }
    }

    /// The same, stamping with `clock` (tests).
    pub fn with_clock(mut self, clock: IngestClock) -> Self {
        self.clock = clock;
        self
    }
}

/// An event as stored, with when it arrived.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredEvent {
    pub event: TelemetryEvent,
    pub received_unix_s: u64,
}

/// A crash as stored, with when it arrived.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredCrash {
    pub crash: SymbolicatedCrash,
    pub received_unix_s: u64,
}

/// One region's data. Nothing moves between regions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionStore {
    pub events: Vec<StoredEvent>,
    pub crashes: Vec<StoredCrash>,
}

/// What the server has stored.
#[derive(Clone, Debug, Default)]
pub struct IngestStore {
    /// Each served region's data, by region id.
    pub regions: BTreeMap<String, RegionStore>,
    /// Events dropped: unknown names, wrong props, personal-looking values.
    pub rejected: u64,
    /// Events dropped because the declared consent does not cover their class.
    pub refused_consent: u64,
    /// Requests refused with 421: a region this ingest does not serve.
    pub misdirected: u64,
    /// Crash uploads refused with 403: no crash consent and the region's policy does not keep
    /// crashes without it.
    pub refused_crashes: u64,
    /// Requests received of any kind.
    pub requests: u64,
    /// Request bytes received (heads and bodies).
    pub bytes: u64,
}

impl IngestStore {
    /// One region's data, empty when nothing arrived for it.
    pub fn region(&self, region: &str) -> RegionStore {
        self.regions.get(region).cloned().unwrap_or_default()
    }

    /// Every stored event, region by region in region order.
    pub fn events(&self) -> Vec<&TelemetryEvent> {
        self.regions
            .values()
            .flat_map(|r| r.events.iter().map(|e| &e.event))
            .collect()
    }

    /// Every stored crash, region by region in region order.
    pub fn crashes(&self) -> Vec<&SymbolicatedCrash> {
        self.regions
            .values()
            .flat_map(|r| r.crashes.iter().map(|c| &c.crash))
            .collect()
    }
}

struct Shared {
    registry: Arc<EventRegistry>,
    symbols: SymbolIndex,
    policies: RegionPolicies,
    home: String,
    clock: IngestClock,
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
    /// Starts a server on a free loopback port that serves one region, [`LOCAL_REGION`], under a
    /// local-run policy (no crashes without consent; a day's retention). This is not a policy
    /// for any real region: a deployment names its own with [`IngestServer::start_with`].
    pub fn start(
        registry: Arc<EventRegistry>,
        symbols: SymbolIndex,
    ) -> Result<Self, TelemetryError> {
        let policies = RegionPolicies::new(vec![RegionPolicy {
            region: LOCAL_REGION.into(),
            crashes_without_consent: false,
            crash_retention_days: 1,
            event_retention_days: 1,
            approved_by: String::new(),
            approved_on: String::new(),
        }])?;
        Self::start_with(IngestConfig::new(registry, symbols, policies, LOCAL_REGION))
    }

    /// Starts a server on a free loopback port for the regions `config` names. Refuses a home
    /// region that is not a region id or has no policy, and a policy document with no regions.
    pub fn start_with(config: IngestConfig) -> Result<Self, TelemetryError> {
        if !valid_region(&config.home) || config.policies.get(&config.home).is_none() {
            return Err(TelemetryError::Policy(format!(
                "the home region {:?} has no entry in the policy document",
                config.home
            )));
        }
        let fail = |e: std::io::Error| TelemetryError::Transport(e.to_string());
        let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        let addr = listener.local_addr().map_err(fail)?;
        let shared = Arc::new(Shared {
            registry: config.registry,
            symbols: config.symbols,
            policies: config.policies,
            home: config.home,
            clock: config.clock,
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

    /// Removes every event and crash past its region's retention at `now_unix_s`. Returns how
    /// many events and crashes went. The local server has no background job; whoever runs it
    /// calls this (a service runs it on a timer).
    pub fn expire(&self, now_unix_s: u64) -> (usize, usize) {
        let Ok(mut store) = self.shared.store.lock() else {
            return (0, 0);
        };
        let (mut events, mut crashes) = (0, 0);
        for (region, data) in store.regions.iter_mut() {
            let Some(policy) = self.shared.policies.get(region) else {
                continue;
            };
            let keep = |at: u64, for_s: u64| now_unix_s.saturating_sub(at) < for_s;
            let (e, c) = (data.events.len(), data.crashes.len());
            data.events
                .retain(|x| keep(x.received_unix_s, policy.event_retention_s()));
            data.crashes
                .retain(|x| keep(x.received_unix_s, policy.crash_retention_s()));
            events += e - data.events.len();
            crashes += c - data.crashes.len();
        }
        (events, crashes)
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
        let events = store.events();
        let started = events
            .iter()
            .filter(|e| Some(e.name) == start)
            .map(|e| e.session);
        let ended_crashed = events
            .iter()
            .filter(|e| Some(e.name) == end && e.props.get(1) == Some(&Prop::Bool(true)))
            .map(|e| e.session);
        let crashes = store.crashes();
        let uploaded = crashes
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
            // Residency first: a region this ingest does not serve is refused before its body is
            // read, so none of it is held here (TELE-10).
            if route(shared, head).is_none() {
                if let Ok(mut s) = shared.store.lock() {
                    s.requests += 1;
                    s.misdirected += 1;
                }
                respond(&mut stream, 421, b"region not served here");
                return;
            }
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
    let region = route(shared, &head).unwrap_or_else(|| shared.home.clone());
    let consent = header(&head, CONSENT_HEADER).map_or(Consent::None, Consent::parse);
    let now = (shared.clock)();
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
            let (mut ok, mut bad, mut refused) = (Vec::new(), 0, 0);
            for item in &items {
                match shared.registry.from_json(item) {
                    Ok(e) => {
                        let class = shared.registry.schema(e.name).map(|s| s.class);
                        if class.is_some_and(|c| consent.allows(c)) {
                            ok.push(StoredEvent {
                                event: e,
                                received_unix_s: now,
                            });
                        } else {
                            refused += 1;
                        }
                    }
                    Err(_) => bad += 1,
                }
            }
            let accepted = ok.len();
            if let Ok(mut s) = shared.store.lock() {
                s.regions.entry(region).or_default().events.extend(ok);
                s.rejected += bad;
                s.refused_consent += refused;
            }
            // 200 even when consent refused events: resending the batch cannot change that.
            respond(
                &mut stream,
                200,
                format!("{{\"accepted\":{accepted},\"rejected\":{bad},\"refused\":{refused}}}")
                    .as_bytes(),
            );
        }
        ("POST", CRASH_PATH) => {
            let without_consent = shared
                .policies
                .get(&region)
                .is_some_and(|p| p.crashes_without_consent);
            if !consent.allows_crashes() && !without_consent {
                if let Ok(mut s) = shared.store.lock() {
                    s.refused_crashes += 1;
                }
                respond(&mut stream, 403, b"no crash consent");
                return;
            }
            match serde_json::from_slice::<CrashUpload>(&body) {
                Ok(upload) => {
                    let crash = shared.symbols.symbolicate(&upload);
                    let reply = serde_json::to_vec(&crash).unwrap_or_default();
                    if let Ok(mut s) = shared.store.lock() {
                        s.regions
                            .entry(region)
                            .or_default()
                            .crashes
                            .push(StoredCrash {
                                crash,
                                received_unix_s: now,
                            });
                    }
                    respond(&mut stream, 200, &reply);
                }
                Err(_) => respond(&mut stream, 400, b"not a crash upload"),
            }
        }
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
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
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

/// The region a request belongs to: its region header, or the home region without one. `None`
/// when the header names a region this ingest does not serve (or is not a region id).
fn route(shared: &Shared, head: &str) -> Option<String> {
    match header(head, REGION_HEADER) {
        None => Some(shared.home.clone()),
        Some(r) => shared.policies.get(r).map(|p| p.region.clone()),
    }
}
