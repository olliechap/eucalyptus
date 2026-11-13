//! A local ingest server: enough of the ingest service to run the client end to end on one
//! machine. It listens on a loopback port with std's `TcpListener`, speaks plain HTTP/1.1, checks
//! every event against the registry (unknown names and bad props are dropped and counted),
//! symbolicates crash uploads with a [`SymbolIndex`] and serves the signed remote config
//! document. What it stores is kept per residency region, in memory.
//!
//! Consent and region (TELE-10): every upload declares the consent the client was under
//! ([`CONSENT_HEADER`]) and the account's residency region ([`REGION_HEADER`]). The declared
//! consent is a ceiling: events whose class (from this registry, not the client) it does not cover
//! are dropped and counted, never stored, and a missing or unknown value is `none`. A crash upload
//! needs crash consent (403), with one exception (TELE-14): a crash declared `unasked` (the player
//! has not chosen yet) is stored only when the request names a served region, not a defaulted
//! one, whose signed policy entry turns `crashes_without_consent` on, and only in the minimal form
//! ([`CrashUpload::is_minimal`], otherwise 400). It is stored marked `unasked`. A crash declared
//! `none` is always 403, and a batch declared `unasked` keeps nothing. A region this ingest does not serve is refused with 421; nothing is
//! decoded, parsed or stored. An invalid region, or either header given twice, is 400. A request
//! with no region is stored in the home region and counted as defaulted. Each region's data is kept
//! apart and [`IngestServer::expire`] removes what is past that region's retention.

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
use crate::policy::{valid_region, RegionPolicies};
use crate::upload::{
    content_length, content_type, decompress_batch, split_head, BATCH_CONTENT_TYPE,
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
    /// The game's signed policy document.
    pub policies: RegionPolicies,
    /// The game this ingest stores for; it must be the document's.
    pub game: String,
    /// The residency regions this ingest serves, each named in `policies`.
    pub serves: Vec<String>,
    /// The region a request with no region header is stored in. It must be served.
    pub home: String,
    pub clock: IngestClock,
}

impl IngestConfig {
    /// Serves `serves` for `game`, filing requests with no region under `home`, on the wall clock.
    pub fn new(
        registry: Arc<EventRegistry>,
        symbols: SymbolIndex,
        policies: RegionPolicies,
        game: &str,
        serves: &[&str],
        home: &str,
    ) -> Self {
        Self {
            registry,
            symbols,
            policies,
            game: game.to_string(),
            serves: serves.iter().map(|r| r.to_string()).collect(),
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
    /// The request named no region, so this is the home region by default.
    pub defaulted: bool,
}

/// A crash as stored, with when it arrived.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredCrash {
    pub crash: SymbolicatedCrash,
    pub received_unix_s: u64,
    /// The request named no region, so this is the home region by default.
    pub defaulted: bool,
    /// Sent before the player chose (declared `unasked`, TELE-14), so erasure can find it.
    pub unasked: bool,
}

/// One region's data. Nothing moves between regions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionStore {
    pub events: Vec<StoredEvent>,
    pub crashes: Vec<StoredCrash>,
    /// Requests stored here because they named no region (the home region only).
    pub defaulted: u64,
    /// Crash reports stored under the region's `crashes_without_consent` switch (TELE-14), so
    /// its use can be audited.
    pub unasked_crashes: u64,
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
    /// Crash uploads refused with 403: the declared consent does not cover crashes.
    pub refused_crashes: u64,
    /// Requests refused with 400 for their headers: an invalid region, or either header twice.
    pub bad_headers: u64,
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
    serves: Vec<String>,
    home: String,
    clock: IngestClock,
    policies: RegionPolicies,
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
    /// Starts a server on a free loopback port that serves one region, [`LOCAL_REGION`], under
    /// [`RegionPolicies::loopback_test`], which is for the loopback ingest and tests only. A
    /// deployment names its own game, regions and signed document with
    /// [`IngestServer::start_with`].
    pub fn start(
        registry: Arc<EventRegistry>,
        symbols: SymbolIndex,
    ) -> Result<Self, TelemetryError> {
        Self::start_with(IngestConfig::new(
            registry,
            symbols,
            RegionPolicies::loopback_test(),
            LOCAL_REGION,
            &[LOCAL_REGION],
            LOCAL_REGION,
        ))
    }

    /// Starts a server on a free loopback port for the regions `config` serves. Refuses a game
    /// that is not the document's, a served region the document does not name, and a home region
    /// that is not served.
    pub fn start_with(config: IngestConfig) -> Result<Self, TelemetryError> {
        let refuse = |m: String| Err(TelemetryError::Policy(m));
        if config.game != config.policies.game() {
            return refuse(format!(
                "this ingest is for {:?} but the policy document is for {:?}",
                config.game,
                config.policies.game()
            ));
        }
        if config.serves.is_empty() {
            return refuse("the ingest serves no region".into());
        }
        if let Some(r) = config
            .serves
            .iter()
            .find(|r| config.policies.get(r).is_none())
        {
            return refuse(format!(
                "the served region {r:?} has no entry in the policy document"
            ));
        }
        if !config.serves.contains(&config.home) {
            return refuse(format!("the home region {:?} is not served", config.home));
        }
        let fail = |e: std::io::Error| TelemetryError::Transport(e.to_string());
        let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        let addr = listener.local_addr().map_err(fail)?;
        let shared = Arc::new(Shared {
            registry: config.registry,
            symbols: config.symbols,
            serves: config.serves,
            home: config.home,
            clock: config.clock,
            policies: config.policies,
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

/// Where a request is filed, from its head (TELE-10).
enum Route {
    /// A region this ingest serves; `defaulted` when the request named none.
    Region { region: String, defaulted: bool },
    /// Refused: 400 for an invalid region or a repeated header, 421 for a region not served.
    Refused(u16),
}

/// The region and consent of an upload. Header names are matched without regard to case and
/// values exactly; either header given twice, or a region that is not a region id, is 400.
fn route(shared: &Shared, head: &str) -> (Route, Consent) {
    let regions = header_values(head, REGION_HEADER);
    let consents = header_values(head, CONSENT_HEADER);
    if regions.len() > 1 || consents.len() > 1 {
        return (Route::Refused(400), Consent::None);
    }
    let consent = consents
        .first()
        .map_or(Consent::None, |v| Consent::parse(v));
    let route = match regions.first() {
        None => Route::Region {
            region: shared.home.clone(),
            defaulted: true,
        },
        Some(r) if !valid_region(r) => Route::Refused(400),
        Some(r) if shared.serves.iter().any(|s| s == r) => Route::Region {
            region: (*r).to_string(),
            defaulted: false,
        },
        Some(_) => Route::Refused(421),
    };
    (route, consent)
}

/// Every value of the header `name` (any case) in a request head.
fn header_values<'a>(head: &'a str, name: &str) -> Vec<&'a str> {
    head.lines()
        .skip(1)
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
        })
        .collect()
}

/// Reads one request and answers it. The order of checks: method and path (404); region and the
/// two headers (400, 421); `Content-Length` over the path's cap (413, before the body); then the
/// body is read, within that cap, before any other refusal is sent, so the client receives it
/// rather than a reset; content type (415); decoding (400, 413); consent (drop and count for
/// batches, 403 for crashes). A refused request is never decoded, parsed or stored.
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
                // Its region is still judged first: an unserved or invalid region answers as
                // such, an oversize body to a served one is 413.
                let upload = head.starts_with("POST ")
                    && (batch
                        || head
                            .lines()
                            .next()
                            .is_some_and(|l| l.split_whitespace().nth(1) == Some(CRASH_PATH)));
                // The body is not read: it is past the cap. A correct client never sends one.
                let (status, why): (u16, &[u8]) = match upload.then(|| route(shared, head).0) {
                    Some(Route::Refused(421)) => (421, b"region not served here"),
                    Some(Route::Refused(status)) => (status, b"bad region or consent header"),
                    _ => (413, b"too large"),
                };
                respond(&mut stream, status, why);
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
    let upload = matches!((method, path), ("POST", EVENTS_PATH) | ("POST", CRASH_PATH));
    let (region, defaulted, consent) = if upload {
        match route(shared, &head) {
            (Route::Region { region, defaulted }, consent) => (region, defaulted, consent),
            (Route::Refused(status), _) => {
                if let Ok(mut s) = shared.store.lock() {
                    match status {
                        421 => s.misdirected += 1,
                        _ => s.bad_headers += 1,
                    }
                }
                let why: &[u8] = if status == 421 {
                    b"region not served here"
                } else {
                    b"bad region or consent header"
                };
                respond(&mut stream, status, why);
                return;
            }
        }
    } else {
        (String::new(), false, Consent::None)
    };
    let now = (shared.clock)();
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
                        // The class comes from this registry, never from the client.
                        let class = shared.registry.schema(e.name).map(|s| s.class);
                        if class.is_some_and(|c| consent.allows(c)) {
                            ok.push(StoredEvent {
                                event: e,
                                received_unix_s: now,
                                defaulted,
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
                let r = s.regions.entry(region).or_default();
                r.events.extend(ok);
                r.defaulted += u64::from(defaulted);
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
            // Before the player chooses, only a named region whose signed entry has the switch
            // on (TELE-14); `none` and a defaulted region never qualify.
            let unasked = consent.allows_unasked_crash();
            let switch_on = !defaulted
                && shared
                    .policies
                    .get(&region)
                    .is_some_and(|p| p.crashes_without_consent);
            if !(consent.allows_crashes() || unasked && switch_on) {
                if let Ok(mut s) = shared.store.lock() {
                    s.refused_crashes += 1;
                }
                respond(&mut stream, 403, b"no crash consent");
                return;
            }
            match serde_json::from_slice::<CrashUpload>(&body) {
                Ok(upload) if unasked && !upload.is_minimal() => {
                    respond(&mut stream, 400, b"not a minimal crash upload");
                }
                Ok(upload) if !upload.modules_are_valid() => {
                    respond(
                        &mut stream,
                        400,
                        b"a frame names a module the upload does not list",
                    );
                }
                Ok(upload) => {
                    let crash = shared.symbols.symbolicate(&upload);
                    let reply = serde_json::to_vec(&crash).unwrap_or_default();
                    if let Ok(mut s) = shared.store.lock() {
                        let r = s.regions.entry(region).or_default();
                        r.crashes.push(StoredCrash {
                            crash,
                            received_unix_s: now,
                            defaulted,
                            unasked,
                        });
                        r.defaulted += u64::from(defaulted);
                        r.unasked_crashes += u64::from(unasked);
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
