//! Upload: an HTTPS-shaped transport behind a trait, a local disk spool, and the uploader that
//! drains the sink in batches.
//!
//! [`Transport`] is a request and a response; the shipping transport is HTTPS. This crate ships
//! [`HttpTransport`], plain HTTP/1.1 that only talks to a loopback address: the local ingest
//! server ([`crate::IngestServer`]) and tests. A batch that cannot be sent is written to the
//! spool and sent first next time, so a crash or a lost connection does not lose it.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::consent::Consent;
use crate::crash::{CrashUpload, SymbolicatedCrash};
use crate::event::EventRegistry;
use crate::sink::BatchingSink;
use crate::TelemetryError;

/// The batch content type.
pub const BATCH_CONTENT_TYPE: &str = "application/eucalyptus-telemetry+json";
/// Where batches are posted.
pub const EVENTS_PATH: &str = "/v1/events";
/// Where crash uploads are posted.
pub const CRASH_PATH: &str = "/v1/crash";
/// Where the signed remote config document is fetched.
pub const CONFIG_PATH: &str = "/v1/config";
/// The target batch size in bytes.
pub const BATCH_BYTES: usize = 32 * 1024;
/// The largest batch body ingest accepts.
pub const MAX_BATCH_BYTES: usize = 256 * 1024;
/// How long a crash upload keeps retrying.
pub const CRASH_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

/// The request method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

/// One request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Request {
    pub fn get(path: &str) -> Self {
        Self {
            method: Method::Get,
            path: path.to_string(),
            content_type: String::new(),
            body: Vec::new(),
        }
    }

    pub fn post(path: &str, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            method: Method::Post,
            path: path.to_string(),
            content_type: content_type.to_string(),
            body,
        }
    }
}

/// One response.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Carries requests to the ingest service. Shipping builds use HTTPS; UDP is never used.
pub trait Transport: Send {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError>;
}

/// Plain HTTP/1.1 to a loopback address, one connection per request. It refuses any other
/// address, so it cannot send telemetry across a network unencrypted.
#[derive(Clone, Debug)]
pub struct HttpTransport {
    addr: SocketAddr,
    timeout: Duration,
}

impl HttpTransport {
    /// A transport to `addr`, which must be a loopback address.
    pub fn loopback(addr: SocketAddr) -> Result<Self, TelemetryError> {
        if !addr.ip().is_loopback() {
            return Err(TelemetryError::Transport(format!(
                "{addr} is not a loopback address; plain HTTP is for the local ingest only"
            )));
        }
        Ok(Self {
            addr,
            timeout: Duration::from_secs(5),
        })
    }
}

impl Transport for HttpTransport {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        let fail = |e: std::io::Error| TelemetryError::Transport(e.to_string());
        let mut stream = TcpStream::connect_timeout(&self.addr, self.timeout).map_err(fail)?;
        stream.set_read_timeout(Some(self.timeout)).map_err(fail)?;
        stream.set_write_timeout(Some(self.timeout)).map_err(fail)?;
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
            request.method.as_str(),
            request.path,
            self.addr,
            request.body.len()
        );
        if !request.content_type.is_empty() {
            head.push_str(&format!("Content-Type: {}\r\n", request.content_type));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).map_err(fail)?;
        stream.write_all(&request.body).map_err(fail)?;
        stream.flush().map_err(fail)?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(fail)?;
        parse_response(&raw)
    }
}

pub(crate) fn split_head(raw: &[u8]) -> Option<(&str, &[u8])> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    Some((head, &raw[end + 4..]))
}

pub(crate) fn content_length(head: &str) -> Option<usize> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse().ok())
            .flatten()
    })
}

fn parse_response(raw: &[u8]) -> Result<Response, TelemetryError> {
    let bad = || TelemetryError::Transport("the response does not read as HTTP".into());
    let (head, body) = split_head(raw).ok_or_else(bad)?;
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    let len = content_length(head).unwrap_or(body.len()).min(body.len());
    Ok(Response {
        status,
        body: body[..len].to_vec(),
    })
}

/// What a spool file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpoolKind {
    /// An event batch, posted to [`EVENTS_PATH`].
    Events,
    /// A crash upload, posted to [`CRASH_PATH`].
    Crash,
}

impl SpoolKind {
    fn suffix(self) -> &'static str {
        match self {
            SpoolKind::Events => "events",
            SpoolKind::Crash => "crash",
        }
    }

    fn path(self) -> &'static str {
        match self {
            SpoolKind::Events => EVENTS_PATH,
            SpoolKind::Crash => CRASH_PATH,
        }
    }
}

/// Batches and crash uploads waiting on disk, one file each, sent oldest first.
#[derive(Clone, Debug)]
pub struct Spool {
    dir: PathBuf,
    max_batches: usize,
}

impl Spool {
    /// A spool in `dir` (created when missing) that keeps at most `max_batches` event batches;
    /// the oldest go first. Crash uploads are kept until they expire.
    pub fn open(dir: &Path, max_batches: usize) -> Result<Self, TelemetryError> {
        std::fs::create_dir_all(dir).map_err(|e| TelemetryError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        Ok(Self {
            dir: dir.to_path_buf(),
            max_batches: max_batches.max(1),
        })
    }

    /// The files waiting, oldest first, with their kind.
    pub fn pending(&self) -> Vec<(PathBuf, SpoolKind)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<(PathBuf, SpoolKind)> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter_map(|p| {
                let name = p.file_name()?.to_str()?.to_string();
                let kind = if name.ends_with("-events.json") {
                    SpoolKind::Events
                } else if name.ends_with("-crash.json") {
                    SpoolKind::Crash
                } else {
                    return None;
                };
                Some((p, kind))
            })
            .collect();
        out.sort();
        out
    }

    /// Writes a body to the spool and returns its path.
    pub fn push(&self, kind: SpoolKind, body: &[u8]) -> Result<PathBuf, TelemetryError> {
        let next = self
            .pending()
            .iter()
            .filter_map(|(p, _)| {
                p.file_name()?
                    .to_str()?
                    .split('-')
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .map_or(0, |n| n + 1);
        let path = self.dir.join(format!("{next:020}-{}.json", kind.suffix()));
        let tmp = path.with_extension("tmp");
        let io = |e: std::io::Error| TelemetryError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        };
        std::fs::write(&tmp, body).map_err(io)?;
        std::fs::rename(&tmp, &path).map_err(io)?;
        self.trim();
        Ok(path)
    }

    /// Drops the oldest event batches beyond the cap.
    fn trim(&self) {
        let batches: Vec<PathBuf> = self
            .pending()
            .into_iter()
            .filter(|(_, k)| *k == SpoolKind::Events)
            .map(|(p, _)| p)
            .collect();
        let extra = batches.len().saturating_sub(self.max_batches);
        for p in &batches[..extra] {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Removes crash uploads older than `max_age` (their retry window).
    pub fn expire(&self, max_age: Duration) {
        // Spool files age by the file system's wall clock, outside the fixed tick.
        #[allow(clippy::disallowed_methods)]
        let now = SystemTime::now();
        for (p, kind) in self.pending() {
            if kind != SpoolKind::Crash {
                continue;
            }
            let old = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if old {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    /// Removes the files a consent level no longer covers.
    pub fn forget(&self, consent: Consent) {
        for (p, kind) in self.pending() {
            let keep = match kind {
                SpoolKind::Events => consent == Consent::Full,
                SpoolKind::Crash => consent.allows_crashes(),
            };
            if !keep {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// What one flush did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadReport {
    pub batches_sent: usize,
    pub events_sent: usize,
    /// Spooled files sent from an earlier flush.
    pub spool_sent: usize,
    /// Batches written to the spool because they could not be sent.
    pub spooled: usize,
    pub bytes_sent: usize,
}

/// Drains a sink in batches and posts them, with the spool behind it.
pub struct Uploader {
    transport: Box<dyn Transport>,
    spool: Option<Spool>,
    batch_bytes: usize,
    last_flush_s: Option<f64>,
}

impl Uploader {
    pub fn new(transport: Box<dyn Transport>, spool: Option<Spool>) -> Self {
        Self {
            transport,
            spool,
            batch_bytes: BATCH_BYTES,
            last_flush_s: None,
        }
    }

    /// The target batch size (default [`BATCH_BYTES`]), at most [`MAX_BATCH_BYTES`].
    pub fn with_batch_bytes(mut self, bytes: usize) -> Self {
        self.batch_bytes = bytes.clamp(256, MAX_BATCH_BYTES);
        self
    }

    pub fn spool(&self) -> Option<&Spool> {
        self.spool.as_ref()
    }

    pub fn transport(&mut self) -> &mut dyn Transport {
        self.transport.as_mut()
    }

    /// Whether a flush is due: `interval_s` since the last one, or the ring is half full.
    pub fn due(&self, sink: &BatchingSink, now_s: f64, interval_s: f64) -> bool {
        sink.half_full() || self.last_flush_s.is_none_or(|t| now_s - t >= interval_s)
    }

    /// Sends what the spool holds, then everything in the sink, in batches. Nothing is sent
    /// without consent; files the consent no longer covers are removed from the spool.
    pub fn flush(&mut self, sink: &BatchingSink, now_s: f64) -> UploadReport {
        self.last_flush_s = Some(now_s);
        let consent = sink.consent();
        let mut report = UploadReport::default();
        if let Some(spool) = &self.spool {
            spool.forget(consent);
            spool.expire(CRASH_RETRY);
        }
        if consent == Consent::None {
            return report;
        }
        if !self.send_spool(&mut report) {
            // Still offline: spool what the sink holds rather than send it.
            self.spool_sink(sink, &mut report);
            return report;
        }
        loop {
            let (body, events) = encode_batch(sink, self.batch_bytes);
            if events == 0 {
                break;
            }
            let request = Request::post(EVENTS_PATH, BATCH_CONTENT_TYPE, body);
            match self.transport.send(&request) {
                Ok(r) if r.ok() => {
                    report.batches_sent += 1;
                    report.events_sent += events;
                    report.bytes_sent += request.body.len();
                }
                _ => {
                    if self.spool_body(SpoolKind::Events, &request.body) {
                        report.spooled += 1;
                    }
                    self.spool_sink(sink, &mut report);
                    break;
                }
            }
        }
        report
    }

    /// Posts a crash upload and returns the symbolicated crash. Crash uploads need at least
    /// crash consent; one that cannot be sent is spooled and retried for 24 hours.
    pub fn upload_crash(
        &mut self,
        consent: Consent,
        upload: &CrashUpload,
    ) -> Result<SymbolicatedCrash, TelemetryError> {
        if !consent.allows_crashes() {
            return Err(TelemetryError::NoConsent);
        }
        let body = serde_json::to_vec(upload).map_err(|e| TelemetryError::Batch(e.to_string()))?;
        let request = Request::post(CRASH_PATH, "application/json", body);
        match self.transport.send(&request) {
            Ok(r) if r.ok() => serde_json::from_slice(&r.body)
                .map_err(|e| TelemetryError::Batch(format!("crash reply: {e}"))),
            Ok(r) => {
                self.spool_body(SpoolKind::Crash, &request.body);
                Err(TelemetryError::Transport(format!(
                    "ingest answered {}",
                    r.status
                )))
            }
            Err(e) => {
                self.spool_body(SpoolKind::Crash, &request.body);
                Err(e)
            }
        }
    }

    fn spool_body(&self, kind: SpoolKind, body: &[u8]) -> bool {
        self.spool
            .as_ref()
            .is_some_and(|s| s.push(kind, body).is_ok())
    }

    fn spool_sink(&self, sink: &BatchingSink, report: &mut UploadReport) {
        if self.spool.is_none() {
            return;
        }
        loop {
            let (body, events) = encode_batch(sink, self.batch_bytes);
            if events == 0 || !self.spool_body(SpoolKind::Events, &body) {
                break;
            }
            report.spooled += 1;
        }
    }

    /// Sends spooled files oldest first. False when one fails (the rest wait).
    fn send_spool(&mut self, report: &mut UploadReport) -> bool {
        let Some(spool) = &self.spool else {
            return true;
        };
        for (path, kind) in spool.pending() {
            let Ok(body) = std::fs::read(&path) else {
                continue;
            };
            let content_type = match kind {
                SpoolKind::Events => BATCH_CONTENT_TYPE,
                SpoolKind::Crash => "application/json",
            };
            let request = Request::post(kind.path(), content_type, body);
            match self.transport.send(&request) {
                Ok(r) if r.ok() => {
                    let _ = std::fs::remove_file(&path);
                    report.spool_sent += 1;
                    report.bytes_sent += request.body.len();
                }
                _ => return false,
            }
        }
        true
    }
}

/// Drains up to `target` bytes of events into one batch body. Returns the body and how many
/// events it holds.
pub fn encode_batch(sink: &BatchingSink, target: usize) -> (Vec<u8>, usize) {
    let registry: &EventRegistry = sink.registry();
    let mut items = Vec::new();
    let mut size = 16;
    loop {
        let next = sink.drain(1);
        let Some(event) = next.into_iter().next() else {
            break;
        };
        let Some(json) = registry.to_json(&event) else {
            continue;
        };
        let len = json.to_string().len() + 1;
        if !items.is_empty() && size + len > target {
            sink.requeue(vec![event]);
            break;
        }
        size += len;
        items.push(json);
    }
    let n = items.len();
    let body = serde_json::to_vec(&serde_json::json!({ "events": items })).unwrap_or_default();
    (body, n)
}
