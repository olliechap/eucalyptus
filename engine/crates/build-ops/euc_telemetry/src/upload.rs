//! Upload: an HTTPS-shaped transport behind a trait, a local disk spool, and the uploader that
//! drains the sink in batches.
//!
//! [`Transport`] is a request and a response. [`HttpsTransport`] (the `https` feature, on by
//! default) is the shipping transport: HTTP/1.1 over TLS through `euc_tls`, checking the ingest
//! endpoint's certificate against the OS trust store or a studio's PEM roots (TELE-03).
//! [`HttpTransport`] is plain HTTP/1.1 that only talks to a loopback address: the local ingest
//! server ([`crate::IngestServer`]) and tests. Both block, so they run on the upload job, never on
//! the main thread or the sim tick. A batch that cannot be sent is written to the spool and sent
//! first next time, so a crash or a lost connection does not lose it.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use web_time::Instant;

use crate::consent::Consent;
use crate::crash::{CrashUpload, SymbolicatedCrash};
use crate::event::{EventRegistry, TelemetryEvent};
use crate::policy::valid_region;
use crate::sink::BatchingSink;
use crate::TelemetryError;

/// The batch content type: a JSON batch.
pub const BATCH_CONTENT_TYPE: &str = "application/eucalyptus-telemetry+json";
/// A batch as one zstd frame of the same JSON, its content size stated (TELE-09).
pub const BATCH_ZSTD_CONTENT_TYPE: &str = "application/eucalyptus-telemetry+zstd";
/// The zstd level batches are compressed at: the sender's choice (ingest decodes any level), not a setting.
pub const BATCH_ZSTD_LEVEL: u8 = 3;
/// Where batches are posted.
pub const EVENTS_PATH: &str = "/v1/events";
/// Where crash uploads are posted.
pub const CRASH_PATH: &str = "/v1/crash";
/// Where the signed remote config document is fetched.
pub const CONFIG_PATH: &str = "/v1/config";
/// The request header that declares the consent the client was under (`unasked`, `none`,
/// `crashes`, `full`). Ingest drops events beyond it; a missing or unknown value is `none` (TELE-10).
pub const CONSENT_HEADER: &str = "Euc-Telemetry-Consent";
/// The request header that names the session's residency region. Ingest refuses a region it does
/// not serve with 421; without the header a request belongs to the endpoint's home region.
pub const REGION_HEADER: &str = "Euc-Telemetry-Region";
/// The target batch size in bytes.
pub const BATCH_BYTES: usize = 32 * 1024;
/// The largest batch body ingest accepts.
pub const MAX_BATCH_BYTES: usize = 256 * 1024;
/// How long a crash upload keeps retrying.
pub const CRASH_RETRY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long an uploader sends JSON after a 415 to a compressed batch before it tries zstd
/// again, in flush time: a client constant, not a setting.
pub const JSON_FALLBACK_RETRY_S: f64 = 3600.0;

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
    /// Further headers, written after `Content-Type`.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn get(path: &str) -> Self {
        Self {
            method: Method::Get,
            path: path.to_string(),
            content_type: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn post(path: &str, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            method: Method::Post,
            path: path.to_string(),
            content_type: content_type.to_string(),
            headers: Vec::new(),
            body,
        }
    }

    /// Adds a header.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// The consent and region headers ingest checks (TELE-10).
    fn declared(self, consent: Consent, region: Option<&str>) -> Self {
        let r = self.with_header(CONSENT_HEADER, consent.as_str());
        match region {
            Some(region) => r.with_header(REGION_HEADER, region),
            None => r,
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
        let deadline = request_deadline();
        let mut stream = connect(self.addr, self.timeout)?;
        exchange(&mut stream, &self.addr.to_string(), request, deadline)
    }
}

/// How long one request may take in all, however slowly the peer trickles bytes: the socket
/// timeouts bound each read and write, this bounds their sum.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

/// The upload job keeps real time for request deadlines, off the fixed tick.
#[allow(clippy::disallowed_methods)]
fn wall_now() -> Instant {
    Instant::now()
}

fn request_deadline() -> Instant {
    wall_now() + REQUEST_DEADLINE
}

fn io_fail(e: std::io::Error) -> TelemetryError {
    TelemetryError::Transport(e.to_string())
}

/// A TCP connection with the read and write timeouts set.
fn connect(addr: SocketAddr, timeout: Duration) -> Result<TcpStream, TelemetryError> {
    let stream = TcpStream::connect_timeout(&addr, timeout).map_err(io_fail)?;
    stream.set_read_timeout(Some(timeout)).map_err(io_fail)?;
    stream.set_write_timeout(Some(timeout)).map_err(io_fail)?;
    Ok(stream)
}

/// Writes one HTTP/1.1 request with `Connection: close` and reads the response to the end of its
/// `Content-Length` body. A response that ends early, has no `Content-Length`, uses
/// `Transfer-Encoding`, grows past the cap or outlasts `deadline` is an error.
fn exchange(
    stream: &mut (impl Read + Write),
    host: &str,
    request: &Request,
    deadline: Instant,
) -> Result<Response, TelemetryError> {
    // A header that cannot be written as it is fails the request; it is never dropped, since
    // a lost region header would file the data in another region (TELE-10).
    let printable = |t: &str| t.bytes().all(|b| (0x20..=0x7e).contains(&b));
    let headers = (!request.content_type.is_empty())
        .then_some(("Content-Type", request.content_type.as_str()))
        .into_iter()
        .chain(
            request
                .headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str())),
        );
    for (name, value) in headers.clone() {
        if name.is_empty() || name.contains(':') || !printable(name) || !printable(value) {
            return Err(TelemetryError::Transport(format!(
                "the {name:?} header cannot be sent as it is"
            )));
        }
    }
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        request.method.as_str(),
        request.path,
        host,
        request.body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).map_err(io_fail)?;
    stream.write_all(&request.body).map_err(io_fail)?;
    stream.flush().map_err(io_fail)?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if let Some((head, body)) = split_head(&raw)
            && let Some(len) = content_length(head)
            && body.len() >= len
        {
            break;
        }
        if wall_now() >= deadline {
            return Err(TelemetryError::Transport(format!(
                "no full response within {} s",
                REQUEST_DEADLINE.as_secs()
            )));
        }
        match stream.read(&mut buf) {
            // The stream ended before the body did; parse_response says why. A TLS peer that
            // closes TCP without close_notify (UnexpectedEof) is an error here too: only a body
            // read in full, which ends the loop above, counts.
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) => return Err(io_fail(e)),
        }
        if raw.len() > MAX_BATCH_BYTES + 64 * 1024 {
            return Err(TelemetryError::Transport(
                "the response is too large".into(),
            ));
        }
    }
    parse_response(&raw)
}

/// HTTP/1.1 over TLS to the ingest endpoint, one connection per request (TELE-03). The server's
/// certificate is checked against [`TlsRoots`]: the OS trust store, or a studio's PEM roots. A
/// certificate that fails the check fails the send before any request byte is written.
#[cfg(feature = "https")]
#[derive(Clone, Debug)]
pub struct HttpsTransport {
    target: HttpsTarget,
    /// The name the certificate must carry.
    server_name: String,
    /// The `Host` header: the name, with the port unless it is 443.
    host_header: String,
    tls: euc_tls::TlsClient,
    timeout: Duration,
}

#[cfg(feature = "https")]
#[derive(Clone, Debug)]
enum HttpsTarget {
    /// Resolved again on every send.
    Host(String, u16),
    Addr(SocketAddr),
}

#[cfg(feature = "https")]
impl HttpsTransport {
    /// A transport to `host:port`, resolved on each send, whose certificate must name `host`.
    pub fn new(host: &str, port: u16, roots: &euc_tls::TlsRoots) -> Result<Self, TelemetryError> {
        Ok(Self {
            target: HttpsTarget::Host(host.to_string(), port),
            server_name: host.to_string(),
            host_header: host_header(host, port),
            tls: tls_client(roots)?,
            timeout: Duration::from_secs(10),
        })
    }

    /// A transport to `addr` whose certificate must name `server_name`.
    pub fn to_addr(
        addr: SocketAddr,
        server_name: &str,
        roots: &euc_tls::TlsRoots,
    ) -> Result<Self, TelemetryError> {
        Ok(Self {
            target: HttpsTarget::Addr(addr),
            server_name: server_name.to_string(),
            host_header: host_header(server_name, addr.port()),
            tls: tls_client(roots)?,
            timeout: Duration::from_secs(10),
        })
    }

    fn open(&self) -> Result<euc_tls::TlsStream, TelemetryError> {
        let addrs: Vec<SocketAddr> = match &self.target {
            HttpsTarget::Addr(addr) => vec![*addr],
            HttpsTarget::Host(host, port) => {
                use std::net::ToSocketAddrs;
                (host.as_str(), *port)
                    .to_socket_addrs()
                    .map_err(io_fail)?
                    .collect()
            }
        };
        let mut last =
            TelemetryError::Transport(format!("{} resolved to nothing", self.server_name));
        for addr in addrs {
            match connect(addr, self.timeout) {
                Ok(tcp) => {
                    return self
                        .tls
                        .connect(&self.server_name, tcp)
                        .map_err(|e| TelemetryError::Transport(e.to_string()));
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// A `Host` header value (RFC 9110 §7.2): the name, an IPv6 literal in brackets, and the port
/// unless it is HTTPS's 443.
#[cfg(feature = "https")]
fn host_header(name: &str, port: u16) -> String {
    let name = if name.contains(':') && !name.starts_with('[') {
        format!("[{name}]")
    } else {
        name.to_string()
    };
    if port == 443 {
        name
    } else {
        format!("{name}:{port}")
    }
}

#[cfg(feature = "https")]
fn tls_client(roots: &euc_tls::TlsRoots) -> Result<euc_tls::TlsClient, TelemetryError> {
    euc_tls::TlsClient::new(roots).map_err(|e| TelemetryError::Transport(e.to_string()))
}

#[cfg(feature = "https")]
impl Transport for HttpsTransport {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        let deadline = request_deadline();
        let mut stream = self.open()?;
        let response = exchange(&mut stream, &self.host_header, request, deadline)?;
        let _ = stream.close();
        Ok(response)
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
    if head.lines().any(|l| {
        l.split_once(':')
            .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("transfer-encoding"))
    }) {
        return Err(TelemetryError::Transport(
            "the response uses Transfer-Encoding; only Content-Length is read".into(),
        ));
    }
    let len = content_length(head)
        .ok_or_else(|| TelemetryError::Transport("the response has no Content-Length".into()))?;
    if body.len() < len {
        return Err(TelemetryError::Transport(format!(
            "the response ended after {} of {len} body bytes",
            body.len()
        )));
    }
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
    /// A minimal crash upload made before the player chose (TELE-14), posted to [`CRASH_PATH`].
    /// Its file (`{seq:020}-{region}-unasked.json`) always names a region, and builds before
    /// TELE-14 do not list it, so a downgrade never sends it.
    UnaskedCrash,
}

impl SpoolKind {
    fn suffix(self) -> &'static str {
        match self {
            SpoolKind::Events => "events",
            SpoolKind::Crash => "crash",
            SpoolKind::UnaskedCrash => "unasked",
        }
    }

    fn path(self) -> &'static str {
        match self {
            SpoolKind::Events => EVENTS_PATH,
            SpoolKind::Crash | SpoolKind::UnaskedCrash => CRASH_PATH,
        }
    }

    fn is_crash(self) -> bool {
        matches!(self, SpoolKind::Crash | SpoolKind::UnaskedCrash)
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
    /// the oldest go first. Crash uploads are kept until they expire. A `.tmp` file left by a
    /// write that was interrupted is removed.
    pub fn open(dir: &Path, max_batches: usize) -> Result<Self, TelemetryError> {
        std::fs::create_dir_all(dir).map_err(|e| TelemetryError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let spool = Self {
            dir: dir.to_path_buf(),
            max_batches: max_batches.max(1),
        };
        spool.remove_tmp();
        Ok(spool)
    }

    /// Removes every `*.tmp` file: only an interrupted write leaves one, it is never sent, and
    /// it may hold a body the player has since withdrawn.
    fn remove_tmp(&self) {
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for p in entries.filter_map(|e| e.ok()).map(|e| e.path()) {
                if p.extension().is_some_and(|x| x == "tmp") {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }

    /// The files waiting, oldest first, with their kind. [`Spool::region_of`] reads a file's
    /// region.
    pub fn pending(&self) -> Vec<(PathBuf, SpoolKind)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<(PathBuf, SpoolKind)> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter_map(|p| {
                let (kind, region) = parse_spool_name(p.file_name()?.to_str()?)?;
                if region.is_none() {
                    // A spool name whose region is not a region id is never sent anywhere.
                    let _ = std::fs::remove_file(&p);
                    return None;
                }
                Some((p, kind))
            })
            .collect();
        out.sort();
        out
    }

    /// The region a spooled file was written under, from its name (`{seq}-{region}-{kind}.json`).
    /// `None` for a file written with no region (`{seq}-{kind}.json`, as builds before TELE-10
    /// wrote every file), and for a name [`Spool::pending`] does not list.
    pub fn region_of(path: &Path) -> Option<String> {
        parse_spool_name(path.file_name()?.to_str()?)?.1.flatten()
    }

    /// Writes a body to the spool with no region and returns its path.
    pub fn push(&self, kind: SpoolKind, body: &[u8]) -> Result<PathBuf, TelemetryError> {
        self.push_in(kind, None, body)
    }

    /// Writes a body to the spool under `region`, which is sent with it, and returns its path.
    /// A region that is not a region id is written as none, except for
    /// [`SpoolKind::UnaskedCrash`], which is refused with [`TelemetryError::BadRegion`] without
    /// a region id.
    pub fn push_in(
        &self,
        kind: SpoolKind,
        region: Option<&str>,
        body: &[u8],
    ) -> Result<PathBuf, TelemetryError> {
        if kind == SpoolKind::UnaskedCrash && !region.is_some_and(valid_region) {
            return Err(TelemetryError::BadRegion(
                region.unwrap_or_default().to_string(),
            ));
        }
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
        let name = match region.filter(|r| valid_region(r)) {
            Some(r) => format!("{next:020}-{r}-{}.json", kind.suffix()),
            None => format!("{next:020}-{}.json", kind.suffix()),
        };
        let path = self.dir.join(name);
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
        // Spool files age by the file system's wall clock, outside the fixed tick; there are
        // no files in a browser build, so this is std's clock.
        #[allow(clippy::disallowed_methods)]
        let now = SystemTime::now();
        for (p, kind) in self.pending() {
            if !kind.is_crash() {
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
}

/// A spool file name: `{seq:020}-{kind}.json` or `{seq:020}-{region}-{kind}.json`. Returns the
/// kind and `Some(region)`, where the region is `None` for a name without one; `Some((kind,
/// None))` for a name whose region part is not a region id, and for an unasked crash without a
/// region; `None` for anything else.
fn parse_spool_name(name: &str) -> Option<(SpoolKind, Option<Option<String>>)> {
    let seq = name.get(..20)?;
    if !seq.bytes().all(|b| b.is_ascii_digit()) || name.as_bytes().get(20) != Some(&b'-') {
        return None;
    }
    let rest = &name[21..];
    let (kind, mid) = if let Some(mid) = rest.strip_suffix("events.json") {
        (SpoolKind::Events, mid)
    } else if let Some(mid) = rest.strip_suffix("unasked.json") {
        (SpoolKind::UnaskedCrash, mid)
    } else {
        (SpoolKind::Crash, rest.strip_suffix("crash.json")?)
    };
    let region = match mid {
        "" if kind == SpoolKind::UnaskedCrash => None,
        "" => Some(None),
        _ => mid
            .strip_suffix('-')
            .filter(|r| valid_region(r))
            .map(|r| Some(r.to_string())),
    };
    Some((kind, region))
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
    /// Bytes on the wire: compressed bodies count at their compressed size.
    pub bytes_sent: usize,
    /// Ingest answered 415 to a compressed batch in this flush, so this uploader sends JSON for
    /// the next [`JSON_FALLBACK_RETRY_S`].
    pub json_fallback: bool,
    /// Events ingest took the batch but refused for consent (its 200 reply's `refused`). Always 0
    /// from a correct client: anything else is a bug in what the client kept (TELE-10).
    pub refused: usize,
    /// Events held across a region change that were dropped because the held events passed
    /// their byte cap ([`HELD_BYTES`]), since the last flush.
    pub held_dropped: usize,
    /// Batches ingest refused with 400 or 413: they can never succeed, so they were dropped,
    /// not spooled or resent (TELE-21). At most one a flush: after a refusal nothing more is
    /// sent until the next flush (TELE-22).
    pub rejected: usize,
}

/// What ingest did with one batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Posted {
    Taken,
    /// 400 or 413: resending the same bytes cannot succeed, so the batch is dropped.
    Rejected,
    /// A transport error or another status: the batch is kept to send again.
    Failed,
}

/// A status that says this batch itself is wrong, not that ingest is unreachable.
fn rejects_batch(status: u16) -> bool {
    matches!(status, 400 | 413)
}

/// The most bytes of events [`Uploader::hold`] keeps in memory, the ring's byte bound.
pub const HELD_BYTES: usize = 1024 * 1024;

/// Events from an earlier region, waiting to be sent under it.
#[derive(Clone, Debug)]
struct Held {
    region: Option<String>,
    events: VecDeque<TelemetryEvent>,
}

/// Drains a sink in batches and posts them, with the spool behind it.
pub struct Uploader {
    transport: Box<dyn Transport>,
    spool: Option<Spool>,
    batch_bytes: usize,
    last_flush_s: Option<f64>,
    /// Set to the flush time of a 415 to a compressed batch; batches go as JSON until
    /// [`JSON_FALLBACK_RETRY_S`] after it.
    json_since_s: Option<f64>,
    /// The account's residency region, sent with every request (TELE-10).
    region: Option<String>,
    /// Events from earlier regions, oldest first, sent first at the next flush.
    held: VecDeque<Held>,
    held_bytes: usize,
    held_dropped: usize,
    /// The client's sink, whose consent every send and spool write reads again (TELE-15).
    live: Option<Arc<BatchingSink>>,
    /// The regions a minimal crash may go to before the player chooses (TELE-14): the client
    /// sets it from the signed config's list, the upload switch, the kill switch and pause.
    unasked_regions: Vec<String>,
}

/// How a run of sends ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// Everything went.
    All,
    /// A request failed: the rest waits.
    Failed,
    /// Ingest refused a batch (400 or 413): that batch is dropped, and nothing more is sent in
    /// this flush, so an ingest or proxy that wrongly refuses everything costs at most one batch
    /// a flush (TELE-22). The rest waits, as after a failure.
    Refused,
    /// Consent changed: nothing more is sent or spooled in this flush.
    Stopped,
}

impl Uploader {
    pub fn new(transport: Box<dyn Transport>, spool: Option<Spool>) -> Self {
        Self {
            transport,
            spool,
            batch_bytes: BATCH_BYTES,
            last_flush_s: None,
            json_since_s: None,
            region: None,
            held: VecDeque::new(),
            held_bytes: 0,
            held_dropped: 0,
            live: None,
            unasked_regions: Vec::new(),
        }
    }

    /// The regions a minimal crash report may go to before the player chooses (TELE-14).
    /// [`crate::TelemetryClient`] sets it before each send: the signed config's
    /// `crashes_without_consent` while `telemetry.upload` is on, the kill switch is off and
    /// uploads are not paused, and otherwise empty. Each unasked crash goes only under a region
    /// in it, a spooled one under the region it was spooled in. Empty by default.
    pub fn allow_unasked(&mut self, regions: Vec<String>) {
        self.unasked_regions = regions;
        self.unasked_regions.retain(|r| !r.is_empty());
    }

    /// Whether an unasked crash may go under `region`.
    fn unasked_allowed_in(&self, region: Option<&str>) -> bool {
        region.is_some_and(|r| self.unasked_regions.iter().any(|a| a == r))
    }

    /// The attached sink's consent read now, or `consent` with no sink attached.
    fn live_consent(&self, consent: Consent) -> Consent {
        self.live.as_ref().map_or(consent, |s| s.consent())
    }

    /// Attaches the client's sink: every send and spool write then checks its consent again,
    /// so a consent change on another thread takes effect between requests.
    pub fn attach(&mut self, sink: Arc<BatchingSink>) {
        self.live = Some(sink);
    }

    /// Whether crash reports may still go: under `consent`, and under the attached sink's
    /// consent read now.
    fn crashes_allowed(&self, consent: Consent) -> bool {
        consent.allows_crashes()
            && self
                .live
                .as_ref()
                .is_none_or(|s| s.consent().allows_crashes())
    }

    /// Whether batches are compressed: until ingest answers 415, and again
    /// [`JSON_FALLBACK_RETRY_S`] after it.
    pub fn compresses(&self) -> bool {
        self.json_since_s.is_none()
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

    /// The region requests are sent under.
    pub fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }

    /// Sets the account's residency region, already checked with [`crate::valid_region`]
    /// ([`crate::TelemetryClient::set_account`] does that). `None` sends no region header.
    /// Events still in `sink` were emitted under the old region: when there was one and it
    /// changes, they are taken from the ring and held in memory under it, and the next flush
    /// sends them first, under that region. Nothing is written to disk here and nothing is
    /// dropped below the byte cap. Events emitted before any region was set go with the new one.
    pub fn set_region(&mut self, region: Option<&str>, sink: &BatchingSink) {
        let region = region.map(str::to_string);
        if region == self.region {
            return;
        }
        if self.region.is_some() {
            let events = sink.drain(usize::MAX);
            let old = self.region.clone();
            self.hold(old, events, sink.registry());
        }
        self.region = region;
    }

    /// Holds `events` in memory under `region` until the next flush. The held events together
    /// stay under [`HELD_BYTES`] of JSON; past it the oldest are dropped and counted in
    /// [`UploadReport::held_dropped`].
    pub fn hold(
        &mut self,
        region: Option<String>,
        events: Vec<TelemetryEvent>,
        registry: &EventRegistry,
    ) {
        if events.is_empty() {
            return;
        }
        self.held_bytes += events
            .iter()
            .map(|e| event_bytes(registry, e))
            .sum::<usize>();
        self.held.push_back(Held {
            region,
            events: events.into(),
        });
        while self.held_bytes > HELD_BYTES {
            let Some(front) = self.held.front_mut() else {
                break;
            };
            match front.events.pop_front() {
                Some(e) => {
                    self.held_bytes = self.held_bytes.saturating_sub(event_bytes(registry, &e));
                    self.held_dropped += 1;
                }
                None => {
                    self.held.pop_front();
                }
            }
        }
        self.held.retain(|h| !h.events.is_empty());
    }

    /// Events held across a region change, not yet sent.
    pub fn held_events(&self) -> usize {
        self.held.iter().map(|h| h.events.len()).sum()
    }

    /// Applies a consent level at once: drops held events it does not cover, as
    /// [`BatchingSink::set_consent`] does for the ring, and applies the spool rule (TELE-15): a
    /// crash file needs crash consent, an event file keeps only the events whose class is
    /// allowed, and every `*.tmp` file is removed.
    pub fn set_consent(&mut self, consent: Consent, registry: &EventRegistry) {
        if let Some(spool) = &self.spool {
            forget(spool, consent, registry);
        }
        for h in &mut self.held {
            h.events.retain(|e| {
                registry
                    .schema(e.name)
                    .is_some_and(|s| consent.allows(s.class))
            });
        }
        self.held.retain(|h| !h.events.is_empty());
        self.held_bytes = self
            .held
            .iter()
            .flat_map(|h| &h.events)
            .map(|e| event_bytes(registry, e))
            .sum();
    }

    /// Whether a flush is due: `interval_s` since the last one, or the ring is half full.
    pub fn due(&self, sink: &BatchingSink, now_s: f64, interval_s: f64) -> bool {
        sink.half_full() || self.last_flush_s.is_none_or(|t| now_s - t >= interval_s)
    }

    /// Sends what is held from earlier regions, then what the spool holds, then everything in
    /// the sink, in batches. Nothing is sent without consent; held events and spool files the
    /// consent no longer covers are removed. Every request declares the consent in force and its
    /// region.
    pub fn flush(&mut self, sink: &BatchingSink, now_s: f64) -> UploadReport {
        self.last_flush_s = Some(now_s);
        if self
            .json_since_s
            .is_some_and(|t| now_s - t >= JSON_FALLBACK_RETRY_S)
        {
            self.json_since_s = None;
        }
        let consent = sink.consent();
        let registry = sink.registry();
        let mut report = UploadReport {
            held_dropped: std::mem::take(&mut self.held_dropped),
            ..UploadReport::default()
        };
        self.set_consent(consent, registry);
        if let Some(spool) = &self.spool {
            spool.expire(CRASH_RETRY);
        }
        // Before the player chooses, the only thing sent is a spooled minimal crash, and only
        // while the signed config allows it (TELE-14). No batch goes.
        if consent.allows_unasked_crash() {
            if !self.unasked_regions.is_empty() {
                let _ = self.send_spool(sink, consent, &mut report);
            }
            return report;
        }
        if consent.allows_nothing() {
            return report;
        }
        let mut sent = self.send_held(sink, consent, &mut report);
        if sent == Sent::All {
            sent = self.send_spool(sink, consent, &mut report);
        }
        match sent {
            Sent::Stopped => return report,
            Sent::Failed | Sent::Refused => {
                // Still offline, or a batch was refused: spool what is held and what the sink
                // holds rather than send it. Without a spool, held events stay in memory for the
                // next flush, as the ring does.
                if self.spool.is_some() {
                    self.spool_held(sink, &mut report);
                }
                self.spool_sink(sink, &mut report);
                return report;
            }
            Sent::All => {}
        }
        let region = self.region.clone();
        loop {
            // Consent is read again before each request (TELE-15).
            if sink.consent() != consent {
                break;
            }
            let (body, events) = encode_batch(sink, self.batch_bytes);
            if events == 0 {
                break;
            }
            let posted = self.post_batch(sink, &body, consent, region.as_deref(), &mut report);
            if posted == Posted::Taken {
                report.batches_sent += 1;
                report.events_sent += events;
            } else if posted == Posted::Rejected {
                // One refusal a flush (TELE-22): the rest waits for the next one.
                report.rejected += 1;
                self.spool_sink(sink, &mut report);
                break;
            } else {
                if self.spool_body(region.as_deref(), &body, sink) {
                    report.spooled += 1;
                }
                self.spool_sink(sink, &mut report);
                break;
            }
        }
        report
    }

    /// Posts a crash upload and returns the symbolicated crash. Crash uploads need at least
    /// crash consent, under `consent` and under the attached sink's consent read again before
    /// the send and before any spool write. One that cannot be sent is spooled and retried for
    /// 24 hours, and the error is then [`TelemetryError::Transport`]; only then, or on success,
    /// was the upload kept. Ingest refusing it for consent (403), or consent dropping before it
    /// could be spooled, is [`TelemetryError::NoConsent`]; a failed spool write is
    /// [`TelemetryError::Io`]. With no spool a failed send is `Transport` and nothing is kept.
    pub fn upload_crash(
        &mut self,
        consent: Consent,
        upload: &CrashUpload,
    ) -> Result<SymbolicatedCrash, TelemetryError> {
        if !self.crashes_allowed(consent) {
            return Err(TelemetryError::NoConsent);
        }
        let body = serde_json::to_vec(upload).map_err(|e| TelemetryError::Batch(e.to_string()))?;
        let region = self.region.clone();
        let request = Request::post(CRASH_PATH, "application/json", body)
            .declared(consent, region.as_deref());
        match self.transport.send(&request) {
            Ok(r) if r.ok() => serde_json::from_slice(&r.body)
                .map_err(|e| TelemetryError::Batch(format!("crash reply: {e}"))),
            Ok(r) if r.status == 403 => Err(TelemetryError::NoConsent),
            Ok(r) => self.spool_crash(
                consent,
                region.as_deref(),
                &request.body,
                TelemetryError::Transport(format!("ingest answered {}", r.status)),
            ),
            Err(e) => self.spool_crash(consent, region.as_deref(), &request.body, e),
        }
    }

    /// Posts a minimal crash upload made before the player chose (TELE-14), declared `unasked`
    /// under the account's region. It goes only while [`Uploader::allow_unasked`] lists that region, the
    /// attached sink's consent read now is still `Unasked`, a region is set and the upload is
    /// minimal ([`CrashUpload::is_minimal`]); otherwise [`TelemetryError::NoConsent`]. One that
    /// cannot be sent is spooled as [`SpoolKind::UnaskedCrash`] if consent read again at that
    /// moment still keeps it, and the error is then [`TelemetryError::Transport`]. Ingest refusing
    /// it (403) is `NoConsent`.
    pub fn upload_unasked_crash(
        &mut self,
        upload: &CrashUpload,
    ) -> Result<SymbolicatedCrash, TelemetryError> {
        let region = self.region.clone();
        let Some(region) = region.filter(|r| {
            self.unasked_allowed_in(Some(r))
                && self.live_consent(Consent::Unasked).allows_unasked_crash()
                && upload.is_minimal()
        }) else {
            return Err(TelemetryError::NoConsent);
        };
        let body = serde_json::to_vec(upload).map_err(|e| TelemetryError::Batch(e.to_string()))?;
        let request = Request::post(CRASH_PATH, "application/json", body)
            .declared(Consent::Unasked, Some(&region));
        let failed = match self.transport.send(&request) {
            Ok(r) if r.ok() => {
                return serde_json::from_slice(&r.body)
                    .map_err(|e| TelemetryError::Batch(format!("crash reply: {e}")));
            }
            Ok(r) if r.status == 403 => return Err(TelemetryError::NoConsent),
            Ok(r) => TelemetryError::Transport(format!("ingest answered {}", r.status)),
            Err(e) => e,
        };
        // Consent is read again before the spool write: an objection while the request was in
        // flight means nothing is kept (TELE-14 RC5).
        if !self.live_consent(Consent::Unasked).keeps_unasked_crashes() {
            return Err(TelemetryError::NoConsent);
        }
        match &self.spool {
            None => Err(failed),
            Some(s) => {
                s.push_in(SpoolKind::UnaskedCrash, Some(&region), &request.body)?;
                Err(failed)
            }
        }
    }

    /// Spools a crash body that could not be sent, if consent read now still covers it.
    fn spool_crash(
        &self,
        consent: Consent,
        region: Option<&str>,
        body: &[u8],
        failed: TelemetryError,
    ) -> Result<SymbolicatedCrash, TelemetryError> {
        if !self.crashes_allowed(consent) {
            return Err(TelemetryError::NoConsent);
        }
        match &self.spool {
            None => Err(failed),
            Some(s) => {
                s.push_in(SpoolKind::Crash, region, body)?;
                Err(failed)
            }
        }
    }

    /// Spools an event batch under `region`, keeping only the events whose class the sink's
    /// consent, read at this moment, allows; nothing is written when none remain (TELE-15).
    fn spool_body(&self, region: Option<&str>, body: &[u8], sink: &BatchingSink) -> bool {
        let Some(spool) = &self.spool else {
            return false;
        };
        let filtered;
        let body = match allowed_events(sink.registry(), sink.consent(), body) {
            Allowed::All => body,
            Allowed::None => return false,
            Allowed::Some(b) => {
                filtered = b;
                &filtered
            }
        };
        spool.push_in(SpoolKind::Events, region, body).is_ok()
    }

    /// Spools what the sink holds under the current region.
    fn spool_sink(&self, sink: &BatchingSink, report: &mut UploadReport) {
        if self.spool.is_none() {
            return;
        }
        loop {
            let (body, events) = encode_batch(sink, self.batch_bytes);
            if events == 0 || !self.spool_body(self.region.as_deref(), &body, sink) {
                break;
            }
            report.spooled += 1;
        }
    }

    /// Spools what is held, each under its own region. Without a spool it is lost, as any batch
    /// that cannot be sent is.
    fn spool_held(&mut self, sink: &BatchingSink, report: &mut UploadReport) {
        let registry = sink.registry();
        while let Some(mut h) = self.held.pop_front() {
            while !h.events.is_empty() {
                let (body, _) = encode_events(registry, &mut h.events, self.batch_bytes);
                if self.spool_body(h.region.as_deref(), &body, sink) {
                    report.spooled += 1;
                }
            }
        }
        self.held_bytes = 0;
    }

    /// Sends held events oldest first, each group under its own region. On a failure that batch
    /// goes back to the front of its group. Stops, sending nothing more, once the sink's consent
    /// is no longer `consent`.
    fn send_held(
        &mut self,
        sink: &BatchingSink,
        consent: Consent,
        report: &mut UploadReport,
    ) -> Sent {
        let registry = sink.registry();
        while let Some(mut h) = self.held.pop_front() {
            while !h.events.is_empty() {
                if sink.consent() != consent {
                    self.held.push_front(h);
                    return Sent::Stopped;
                }
                let mut batch = VecDeque::new();
                let (body, n) = encode_events(registry, &mut h.events, self.batch_bytes);
                match self.post_batch(sink, &body, consent, h.region.as_deref(), report) {
                    Posted::Taken => {
                        report.batches_sent += 1;
                        report.events_sent += n;
                        continue;
                    }
                    Posted::Rejected => {
                        // One refusal a flush (TELE-22): the rest of the group waits.
                        report.rejected += 1;
                        if !h.events.is_empty() {
                            self.held.push_front(h);
                        }
                        // The dropped batch no longer counts toward the held bytes.
                        self.held_bytes = self
                            .held
                            .iter()
                            .flat_map(|h| &h.events)
                            .map(|e| event_bytes(registry, e))
                            .sum();
                        return Sent::Refused;
                    }
                    Posted::Failed => {}
                }
                // Put the batch back: it is spooled with the rest of its group.
                batch.extend(decode_events(registry, &body));
                batch.append(&mut h.events);
                h.events = batch;
                self.held.push_front(h);
                return Sent::Failed;
            }
        }
        self.held_bytes = 0;
        Sent::All
    }

    /// Sends spooled files oldest first, each under the region it was spooled in and the consent
    /// in force now (which `forget` has already applied). Stops when one fails or is refused (the
    /// rest wait), or once the sink's consent is no longer `consent`. A crash ingest refuses for
    /// consent is removed and the next file goes.
    fn send_spool(
        &mut self,
        sink: &BatchingSink,
        consent: Consent,
        report: &mut UploadReport,
    ) -> Sent {
        let Some(spool) = self.spool.clone() else {
            return Sent::All;
        };
        for (path, kind) in spool.pending() {
            if sink.consent() != consent {
                return Sent::Stopped;
            }
            // A crash spooled before the player chose goes with the consent in force once crash
            // reports are allowed, as `unasked` only while that is allowed, and otherwise waits.
            // At `Unasked` nothing else goes.
            let region = Spool::region_of(&path);
            let declared = match kind {
                SpoolKind::UnaskedCrash if consent.allows_crashes() => consent,
                // Only under a region the signed list names now: the file's own, never the
                // account's current one (#310 review, F1).
                SpoolKind::UnaskedCrash
                    if consent.allows_unasked_crash()
                        && self.unasked_allowed_in(region.as_deref()) =>
                {
                    consent
                }
                SpoolKind::UnaskedCrash => continue,
                _ if consent.allows_unasked_crash() => continue,
                _ => consent,
            };
            let Ok(body) = std::fs::read(&path) else {
                continue;
            };
            let sent = match kind {
                // The spool keeps JSON; a batch is compressed as it is sent. One ingest refuses
                // with 400 or 413 is removed, so it cannot block the spool (TELE-21), and the
                // rest wait for the next flush, so a wrong refusal cannot drain it (TELE-22).
                SpoolKind::Events => {
                    match self.post_batch(sink, &body, consent, region.as_deref(), report) {
                        Posted::Taken => true,
                        Posted::Rejected => {
                            report.rejected += 1;
                            let _ = std::fs::remove_file(&path);
                            return Sent::Refused;
                        }
                        Posted::Failed => false,
                    }
                }
                SpoolKind::Crash | SpoolKind::UnaskedCrash => {
                    let request = Request::post(kind.path(), "application/json", body)
                        .declared(declared, region.as_deref());
                    match self.transport.send(&request) {
                        Ok(r) if r.ok() => {
                            report.bytes_sent += request.body.len();
                            true
                        }
                        Ok(r) if r.status == 403 => true,
                        _ => false,
                    }
                }
            };
            if !sent {
                return Sent::Failed;
            }
            let _ = std::fs::remove_file(&path);
            report.spool_sent += 1;
        }
        Sent::All
    }
}

impl Uploader {
    /// Posts one JSON batch, compressed while this uploader compresses. A 415 to a compressed
    /// batch sends the same batch again as JSON and keeps to JSON for
    /// [`JSON_FALLBACK_RETRY_S`]. [`Posted::Taken`] when ingest took it, with its reply's
    /// `refused` count added to the report; [`Posted::Rejected`] on 400 or 413.
    fn post_batch(
        &mut self,
        sink: &BatchingSink,
        json: &[u8],
        consent: Consent,
        region: Option<&str>,
        report: &mut UploadReport,
    ) -> Posted {
        if self.json_since_s.is_none()
            && let Some(frame) = compress_batch(json)
        {
            let request = Request::post(EVENTS_PATH, BATCH_ZSTD_CONTENT_TYPE, frame)
                .declared(consent, region);
            match self.transport.send(&request) {
                Ok(r) if r.ok() => {
                    report.bytes_sent += request.body.len();
                    report.refused += refused_in(&r);
                    return Posted::Taken;
                }
                Ok(r) if r.status == 415 => {
                    self.json_since_s = Some(self.last_flush_s.unwrap_or(0.0));
                    report.json_fallback = true;
                }
                Ok(r) if rejects_batch(r.status) => return Posted::Rejected,
                _ => return Posted::Failed,
            }
            // The JSON resend is a new request: consent is read again first (TELE-15).
            if sink.consent() != consent {
                return Posted::Failed;
            }
        }
        let request =
            Request::post(EVENTS_PATH, BATCH_CONTENT_TYPE, json.to_vec()).declared(consent, region);
        match self.transport.send(&request) {
            Ok(r) if r.ok() => {
                report.bytes_sent += request.body.len();
                report.refused += refused_in(&r);
                Posted::Taken
            }
            Ok(r) if rejects_batch(r.status) => Posted::Rejected,
            _ => Posted::Failed,
        }
    }
}

/// The `refused` count in a batch reply; 0 when it has none.
fn refused_in(response: &Response) -> usize {
    serde_json::from_slice::<serde_json::Value>(&response.body)
        .ok()
        .and_then(|v| v.get("refused")?.as_u64())
        .map_or(0, |n| n as usize)
}

/// One event's size as batch JSON, the measure the held cap uses.
fn event_bytes(registry: &EventRegistry, event: &TelemetryEvent) -> usize {
    registry
        .to_json(event)
        .map_or(0, |j| j.to_string().len() + 1)
}

/// Takes up to `target` bytes of `events` from the front into one batch body.
fn encode_events(
    registry: &EventRegistry,
    events: &mut VecDeque<TelemetryEvent>,
    target: usize,
) -> (Vec<u8>, usize) {
    let mut items = Vec::new();
    let mut size = 16;
    while let Some(event) = events.pop_front() {
        let Some(json) = registry.to_json(&event) else {
            continue;
        };
        let len = json.to_string().len() + 1;
        if !items.is_empty() && size + len > target {
            events.push_front(event);
            break;
        }
        size += len;
        items.push(json);
    }
    let n = items.len();
    let body = serde_json::to_vec(&serde_json::json!({ "events": items })).unwrap_or_default();
    (body, n)
}

/// The events of a batch body this client wrote.
fn decode_events(registry: &EventRegistry, body: &[u8]) -> Vec<TelemetryEvent> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("events")?.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|e| registry.from_json(e).ok())
        .collect()
}

/// The one spool rule (TELE-15): removes what `consent` no longer covers. A crash file is kept
/// when `consent.allows_crashes()`. A crash spooled before the player chose is kept when
/// `consent.keeps_unasked_crashes()`, so choosing Nothing removes it (TELE-14). An event file is kept whole when every class is allowed,
/// removed without being read when none is, and otherwise rewritten (temporary file, then
/// rename) to the events whose class is allowed, or removed if none remain. Removes every
/// `*.tmp` file: only an interrupted write leaves one, it is never sent, and it may hold a body
/// the player has since withdrawn.
fn forget(spool: &Spool, consent: Consent, registry: &EventRegistry) {
    spool.remove_tmp();
    for (path, kind) in spool.pending() {
        match kind {
            SpoolKind::Crash => {
                if !consent.allows_crashes() {
                    let _ = std::fs::remove_file(&path);
                }
            }
            SpoolKind::UnaskedCrash => {
                if !consent.keeps_unasked_crashes() {
                    let _ = std::fs::remove_file(&path);
                }
            }
            SpoolKind::Events if consent.allows_every_class() => {}
            SpoolKind::Events if consent.allows_no_class() => {
                let _ = std::fs::remove_file(&path);
            }
            SpoolKind::Events => {
                let Ok(body) = std::fs::read(&path) else {
                    continue;
                };
                match allowed_events(registry, consent, &body) {
                    Allowed::All => {}
                    Allowed::None => {
                        let _ = std::fs::remove_file(&path);
                    }
                    Allowed::Some(body) => {
                        let tmp = path.with_extension("tmp");
                        if std::fs::write(&tmp, &body).is_err()
                            || std::fs::rename(&tmp, &path).is_err()
                        {
                            // A file that cannot be rewritten must not be sent as it is.
                            let _ = std::fs::remove_file(&tmp);
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
            }
        }
    }
}

/// What a batch body keeps under a consent level.
enum Allowed {
    All,
    None,
    Some(Vec<u8>),
}

/// The events of `body` that `consent` allows: all of them, none, or a new body.
fn allowed_events(registry: &EventRegistry, consent: Consent, body: &[u8]) -> Allowed {
    if consent.allows_every_class() {
        return Allowed::All;
    }
    if consent.allows_no_class() {
        return Allowed::None;
    }
    let all = decode_events(registry, body);
    let mut kept: VecDeque<TelemetryEvent> = all
        .iter()
        .filter(|e| {
            registry
                .schema(e.name)
                .is_some_and(|s| consent.allows(s.class))
        })
        .cloned()
        .collect();
    if kept.is_empty() {
        return Allowed::None;
    }
    if kept.len() == all.len() {
        return Allowed::All;
    }
    let (body, _) = encode_events(registry, &mut kept, usize::MAX);
    Allowed::Some(body)
}

/// One zstd frame of `json` at [`BATCH_ZSTD_LEVEL`], or `None` when compressing fails (the
/// batch then goes as JSON).
fn compress_batch(json: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    euc_compress::compress_zstd(json, BATCH_ZSTD_LEVEL, None, &mut out).ok()?;
    Some(out)
}

/// Reads a compressed batch body back to its JSON. `Err(413)` when the frame states more than
/// [`MAX_BATCH_BYTES`], before anything is allocated for it; `Err(400)` for anything malformed.
pub(crate) fn decompress_batch(body: &[u8]) -> Result<Vec<u8>, u16> {
    let size = euc_compress::zstd_frame_content_size(body).map_err(|_| 400u16)?;
    if size > MAX_BATCH_BYTES as u64 {
        return Err(413);
    }
    let mut out = vec![0u8; size as usize];
    let mut decoder = euc_compress::BlockDecoder::new().map_err(|_| 400u16)?;
    decoder
        .decompress_zstd(body, &mut out, None)
        .map_err(|_| 400u16)?;
    Ok(out)
}

pub(crate) fn content_type(head: &str) -> Option<&str> {
    header(head, "content-type")
}

/// The value of the first header called `name` (any case) in a request or response head.
pub(crate) fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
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

#[cfg(test)]
mod http_tests {
    use super::*;

    /// A peer that answers with fixed bytes, then ends the stream or fails as asked.
    struct Peer {
        reply: std::io::Cursor<Vec<u8>>,
        end: Option<std::io::ErrorKind>,
    }

    impl Read for Peer {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.reply.read(buf)?;
            match (n, self.end) {
                (0, Some(kind)) => Err(kind.into()),
                _ => Ok(n),
            }
        }
    }

    impl Write for Peer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn send(reply: &[u8], end: Option<std::io::ErrorKind>) -> Result<Response, TelemetryError> {
        let mut peer = Peer {
            reply: std::io::Cursor::new(reply.to_vec()),
            end,
        };
        let request = Request {
            method: Method::Post,
            path: EVENTS_PATH.into(),
            content_type: String::new(),
            headers: Vec::new(),
            body: b"{}".to_vec(),
        };
        exchange(&mut peer, "ingest", &request, request_deadline())
    }

    fn refused(result: Result<Response, TelemetryError>, why: &str) {
        match result {
            Err(TelemetryError::Transport(msg)) => assert!(msg.contains(why), "{msg}"),
            other => panic!("expected a refusal ({why}), got {other:?}"),
        }
    }

    #[test]
    fn a_full_response_reads() {
        let ok = send(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", None).unwrap();
        assert_eq!((ok.status, ok.body.as_slice()), (200, &b"ok"[..]));
        // A peer that drops TCP without close_notify after a whole body is fine: the body ended
        // the read.
        let ok = send(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
            Some(std::io::ErrorKind::UnexpectedEof),
        )
        .unwrap();
        assert_eq!(ok.body, b"ok");
    }

    #[test]
    fn a_truncated_response_is_refused() {
        let short = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nonly-part";
        refused(send(short, None), "ended after 9 of 100");
        // The same, with TLS's missing close_notify.
        refused(
            send(short, Some(std::io::ErrorKind::UnexpectedEof)),
            "unexpected end of file",
        );
        // Cut inside the head.
        refused(
            send(b"HTTP/1.1 200 OK\r\nContent-Le", None),
            "does not read as HTTP",
        );
    }

    #[test]
    fn a_response_without_content_length_is_refused() {
        refused(
            send(b"HTTP/1.1 200 OK\r\n\r\nanything at all", None),
            "no Content-Length",
        );
    }

    #[test]
    fn transfer_encoding_is_refused() {
        refused(
            send(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\nok",
                None,
            ),
            "Transfer-Encoding",
        );
    }

    #[test]
    fn a_request_past_its_deadline_stops() {
        let mut peer = Peer {
            reply: std::io::Cursor::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()),
            end: None,
        };
        let request = Request {
            method: Method::Post,
            path: EVENTS_PATH.into(),
            content_type: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        refused(
            exchange(&mut peer, "ingest", &request, wall_now()),
            "no full response within 30 s",
        );
    }

    #[cfg(feature = "https")]
    #[test]
    fn the_host_header_carries_the_port() {
        assert_eq!(host_header("ingest.example", 443), "ingest.example");
        assert_eq!(host_header("ingest.example", 8443), "ingest.example:8443");
        assert_eq!(host_header("::1", 8443), "[::1]:8443");
        assert_eq!(host_header("127.0.0.1", 443), "127.0.0.1");
    }
}
