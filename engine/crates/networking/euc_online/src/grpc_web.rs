//! gRPC-Web over HTTP/1.1, sans IO (ONLN-11): one unary request as bytes, and a reader that
//! takes the reply's bytes in any split and yields the message or the gRPC status. It holds no
//! socket and builds for every target; the browser's `fetch` transport (ONLN-26) reuses its
//! headers, its framing and its reply rules through [`read_fetch_reply`]. The HTTP/1.1 under it is `http1`'s.
//!
//! What it accepts, from the de-chunked body: gRPC-Web frames, a `0x00` data frame at most once,
//! then one `0x80` trailer frame, last; the status from the trailer frame, or from the head for
//! a trailers-only reply (whose body must then be empty). A compressed frame, an unknown flag, a
//! second data frame, a frame over its cap (refused on its 5-byte prefix, before buffering), a
//! body that ends mid-frame and every malformed head are [`OnlineError::Transport`] errors with
//! fixed texts that never quote the bytes received.

use std::time::Duration;

use crate::http1::{self, Event, Http1Error, ResponseHead};
use crate::{OnlineError, StatusCode};

pub use crate::http1::{MAX_CHUNK_LINE, MAX_HEADERS, MAX_HEAD_BYTES, MAX_INFORMATIONAL};

/// The most bytes of a request message, and the most a reply's data frame may declare (gRPC's
/// default receive limit).
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// The most a reply's `0x80` trailer frame may declare.
pub const MAX_TRAILER_FRAME_BYTES: usize = 16 * 1024;
/// The most body bytes after the reply head, chunk framing included.
pub const MAX_REPLY_BYTES: usize = MAX_MESSAGE_BYTES + 64 * 1024;
/// The longest `grpc-message` kept, after decoding, cut on a character boundary.
pub const GRPC_MESSAGE_MAX: usize = 512;
/// The most bytes of an auth token sent (v1 tokens are 32).
pub const MAX_AUTH_BYTES: usize = 64;

/// The content type of a request, and the one a reply must carry.
pub const CONTENT_TYPE: &str = "application/grpc-web+proto";

const DATA: u8 = 0x00;
const TRAILERS: u8 = 0x80;
const PREFIX: usize = 5;

fn transport(what: &'static str) -> OnlineError {
    OnlineError::Transport(what.to_string())
}

impl From<Http1Error> for OnlineError {
    fn from(err: Http1Error) -> Self {
        transport(err.text())
    }
}

/// `grpc-timeout`'s value for `timeout`: milliseconds, rounded up and at least 1, in at most
/// eight digits; past that, seconds rounded up and capped at eight digits.
pub fn grpc_timeout(timeout: Duration) -> String {
    let ms = timeout.as_nanos().div_ceil(1_000_000).max(1);
    if ms <= 99_999_999 {
        format!("{ms}m")
    } else {
        let s = timeout.as_nanos().div_ceil(1_000_000_000).min(99_999_999);
        format!("{s}S")
    }
}

/// Whether `host` is a DNS name of LDH labels (1 to 63 bytes each, 253 in all) or an IP literal,
/// with no port, brackets, whitespace or control bytes. This is also what keeps CR and LF out of
/// the `host` line. A name whose last label is a number (`127.1`, `0x7f.1`) is refused, since a
/// resolver would read it as an IPv4 address (WHATWG's "ends in a number").
pub fn host_is_valid(host: &str) -> bool {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    let last = name.rsplit('.').next().unwrap_or_default();
    let numeric = last.bytes().all(|b| b.is_ascii_digit())
        || last
            .strip_prefix("0x")
            .or_else(|| last.strip_prefix("0X"))
            .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
    !name.is_empty()
        && !numeric
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// The `host` header for an endpoint: `:port` unless it is 443, an IPv6 literal in brackets.
pub fn host_header(host: &str, port: u16) -> String {
    let host = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if port == 443 {
        host
    } else {
        format!("{host}:{port}")
    }
}

/// One unary gRPC-Web call as HTTP/1.1 request bytes: the request line, `host`, the gRPC-Web
/// headers, `grpc-timeout`, `authorization: Bearer <lowercase hex>` when there is an auth
/// token (account.proto's rule), and the message in one data frame. `path` comes only from
/// `Method::path()` and `host` from [`host_header`] over a host [`host_is_valid`] passed; the
/// caller checks the message and token caps.
///
/// The bytes hold the account token, so they are written into one buffer of exactly their
/// length and wiped when the [`RequestBytes`] drops (ONLN-28); the `Bearer` header value and the
/// framed message this builds them from are wiped before this returns.
pub fn encode_request(
    path: &str,
    host: &str,
    auth: Option<&[u8]>,
    timeout: Duration,
    message: &[u8],
) -> RequestBytes {
    let mut owned = request_headers(auth, timeout);
    debug_assert!(
        !path.bytes().any(|b| b == b' ' || b == b'\r' || b == b'\n'),
        "a request path holds no SP, CR or LF"
    );
    let mut body = request_body(message);
    let out = {
        let headers: Vec<(&str, &str)> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
        http1::request_with_body("POST", path, host, &headers, &body)
    };
    for (_, value) in &mut owned {
        #[cfg(test)]
        crate::join::wipe_hook::wiping("header", value.as_bytes());
        zeroize::Zeroize::zeroize(value);
    }
    #[cfg(test)]
    crate::join::wipe_hook::wiping("frame", &body);
    zeroize::Zeroize::zeroize(&mut body);
    RequestBytes(out)
}

/// One request's bytes from [`encode_request`], in a buffer of exactly their length. They may
/// hold the account token, so they are wiped when this drops (ONLN-28), through `zeroize`, so
/// the write is not optimised away, and `Debug` never prints them.
#[derive(PartialEq, Eq)]
pub struct RequestBytes(Vec<u8>);

impl std::ops::Deref for RequestBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for RequestBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for RequestBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RequestBytes({} bytes)", self.0.len())
    }
}

impl Drop for RequestBytes {
    fn drop(&mut self) {
        #[cfg(test)]
        crate::join::wipe_hook::wiping("request", &self.0);
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

/// Where a browser build's `fetch` transport sends its calls (ONLN-26): an `https` origin, or
/// plain `http` to a loopback literal or `localhost` for a local cluster, as the socket
/// transport's endpoints allow. The page's own origin is the caller's: the services answer it
/// only when it is on their `online.web_origins` list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchEndpoint {
    origin: String,
}

impl FetchEndpoint {
    /// HTTPS to `host` (a DNS name or an IP literal, [`host_is_valid`]) on `port`.
    pub fn https(host: &str, port: u16) -> Result<Self, OnlineError> {
        if !host_is_valid(host) {
            return Err(transport("bad host"));
        }
        Ok(Self {
            origin: format!("https://{}", host_header(host, port)),
        })
    }

    /// Plain HTTP to a loopback literal (IPv4-mapped included) or `localhost`, on `port`.
    pub fn plain_loopback(host: &str, port: u16) -> Result<Self, OnlineError> {
        let loopback = host.eq_ignore_ascii_case("localhost")
            || match host.parse::<std::net::IpAddr>() {
                Ok(std::net::IpAddr::V4(v4)) => v4.is_loopback(),
                Ok(std::net::IpAddr::V6(v6)) => {
                    v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
                }
                Err(_) => false,
            };
        if !loopback {
            return Err(transport("plain HTTP only to loopback"));
        }
        // `host_header` leaves out 443, HTTPS's port; HTTP's is 80.
        let host = host_header(host, 443);
        let origin = if port == 80 {
            format!("http://{host}")
        } else {
            format!("http://{host}:{port}")
        };
        Ok(Self { origin })
    }

    /// The services' origin: `https://host[:port]` or `http://host[:port]`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The URL a call to `path` (from `Method::path()`) is posted to.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }
}

/// One unary call's gRPC-Web headers, the same over a socket and through a browser's `fetch`
/// (ONLN-26): `content-type`, `accept`, `x-grpc-web`, `grpc-timeout`, and
/// `authorization: Bearer <lowercase hex>` when there is an auth token. A browser sends them
/// only after the services' CORS preflight allows them. The `authorization` value holds the
/// token in a `String` of exactly its length: the caller wipes it once sent (ONLN-28).
pub fn request_headers(auth: Option<&[u8]>, timeout: Duration) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("content-type", CONTENT_TYPE.to_string()),
        ("accept", CONTENT_TYPE.to_string()),
        ("x-grpc-web", "1".to_string()),
        ("grpc-timeout", grpc_timeout(timeout)),
    ];
    if let Some(token) = auth {
        headers.push(("authorization", bearer(token)));
    }
    headers
}

/// `Bearer <lowercase hex>` in a `String` of exactly its length, so writing it never moves it
/// and leaves no copy of the token in a buffer it outgrew (ONLN-28). The caller wipes it.
fn bearer(token: &[u8]) -> String {
    use std::fmt::Write;
    let mut value = String::with_capacity("Bearer ".len() + 2 * token.len());
    value.push_str("Bearer ");
    for b in token {
        let _ = write!(value, "{b:02x}");
    }
    debug_assert_eq!(value.len(), value.capacity());
    value
}

/// One unary call's body: the message in one data frame. The caller checks the message cap.
pub fn request_body(message: &[u8]) -> Vec<u8> {
    frame(DATA, message)
}

/// A reply's head as a browser's `fetch` gives it (ONLN-26): the HTTP status and the headers
/// the reader needs. `fetch` joins a repeated header's values with `", "`, so a repeated
/// `grpc-status` is not digits and is refused.
#[derive(Clone, Copy, Debug, Default)]
pub struct FetchHead<'a> {
    pub status: u16,
    pub content_type: Option<&'a str>,
    pub grpc_status: Option<&'a str>,
    pub grpc_message: Option<&'a str>,
}

/// Reads a whole reply that a browser's `fetch` received (ONLN-26), by the same rules as
/// [`ResponseReader`]: a trailers-only reply's status from the head (its body must be empty), a
/// non-200 reply with no status by [`status_from_http`], otherwise the gRPC-Web frames of the
/// body. A body over [`MAX_REPLY_BYTES`] is refused; the fetch driver stops reading there. Every
/// fault is an [`OnlineError::Transport`] with a fixed text.
pub fn read_fetch_reply(head: &FetchHead<'_>, body: &[u8]) -> Result<Vec<u8>, OnlineError> {
    if body.len() > MAX_REPLY_BYTES {
        return Err(transport("reply too large"));
    }
    if let Some(code) = head.grpc_status {
        if !body.is_empty() {
            return Err(transport("a trailers-only reply with a body"));
        }
        return status(grpc_status(code)?, head.grpc_message, None);
    }
    if head.status != 200 {
        return Err(OnlineError::Status {
            code: status_from_http(head.status),
            message: format!("HTTP {}", head.status),
        });
    }
    if !head.content_type.is_some_and(is_grpc_web_type) {
        return Err(transport("the reply is not gRPC-Web"));
    }
    let mut frames = Frames::default();
    frames.push(body)?;
    frames_result(frames)?
}

fn is_grpc_web_type(value: &str) -> bool {
    let t = value.split(';').next().unwrap_or_default().trim();
    t.eq_ignore_ascii_case("application/grpc-web") || t.eq_ignore_ascii_case(CONTENT_TYPE)
}

/// A whole body's frames as the call's outcome: the outer `Err` a reader fault, the inner one
/// a status.
fn frames_result(frames: Frames) -> Result<Result<Vec<u8>, OnlineError>, OnlineError> {
    let no_status = || OnlineError::Status {
        code: StatusCode::Internal,
        message: "no grpc-status".into(),
    };
    let (mut data, trailers) = frames.finish()?;
    let Some(trailers) = trailers else {
        wipe_payload(&mut data);
        return Ok(Err(no_status()));
    };
    let lines = match trailer_lines(&trailers) {
        Ok(lines) => lines,
        Err(err) => {
            wipe_payload(&mut data);
            return Err(err);
        }
    };
    let get = |name: &str, repeated: &'static str| {
        let mut values = lines
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str());
        match (values.next(), values.next()) {
            (_, Some(_)) => Err(transport(repeated)),
            (value, None) => Ok(value),
        }
    };
    let (code, message) = match (
        get("grpc-status", "a repeated grpc-status"),
        get("grpc-message", "a repeated grpc-message"),
    ) {
        (Ok(code), Ok(message)) => (code, message),
        (Err(err), _) | (_, Err(err)) => {
            wipe_payload(&mut data);
            return Err(err);
        }
    };
    Ok(match code {
        Some(code) => match grpc_status(code) {
            Ok(code) => status(code, message, data),
            Err(err) => {
                wipe_payload(&mut data);
                return Err(err);
            }
        },
        None => {
            wipe_payload(&mut data);
            Err(no_status())
        }
    })
}

/// Wipes a data frame's payload that will not reach the caller (ONLN-32): the reply failed, so
/// nothing decodes it, and it may hold a login reply's token.
fn wipe_payload(data: &mut Option<Vec<u8>>) {
    if let Some(bytes) = data.as_mut() {
        #[cfg(test)]
        crate::join::wipe_hook::wiping("payload", bytes);
        zeroize::Zeroize::zeroize(bytes);
    }
}

fn frame(flag: u8, payload: &[u8]) -> Vec<u8> {
    debug_assert!(
        payload.len() <= MAX_MESSAGE_BYTES,
        "callers check the message cap"
    );
    let mut out = Vec::with_capacity(PREFIX + payload.len());
    out.push(flag);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// What a finished reply says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The reply message, or the status the call failed with: an `Err` here is always
    /// [`OnlineError::Status`]. Every transport fault is an `Err` from
    /// [`ResponseReader::feed`] or [`ResponseReader::finish`] instead, and closes the connection.
    pub result: Result<Vec<u8>, OnlineError>,
    /// Whether the connection can carry another call: HTTP/1.1 with no `connection: close`,
    /// framed by length or chunks, and nothing left over.
    pub reusable: bool,
}

/// How the body is read, decided by the head.
#[derive(Debug)]
enum Body {
    /// A gRPC-Web body, split into frames as it arrives.
    Frames(Frames),
    /// The head carried the status: the body must be empty.
    Empty,
    /// No status and not 200: the body is skipped (bounded by [`MAX_REPLY_BYTES`]).
    Skip,
}

/// The data frame's payload and the trailer frame's, each if present.
type FramePayloads = (Option<Vec<u8>>, Option<Vec<u8>>);

/// Splits a body into frames as bytes arrive, checking each declared length on its prefix.
///
/// A login reply's frame holds the player's account token, so the buffer never leaves an
/// unwiped copy behind (ONLN-32): it grows by hand, wiping the old allocation, and its whole
/// capacity is wiped on drop with any payload not handed on.
#[derive(Debug, Default)]
struct Frames {
    buf: Vec<u8>,
    /// The frame being read: its flag and declared length.
    current: Option<(u8, usize)>,
    data: Option<Vec<u8>>,
    trailers: Option<Vec<u8>>,
}

impl Frames {
    fn push(&mut self, bytes: &[u8]) -> Result<(), OnlineError> {
        let needed = self.buf.len() + bytes.len();
        if needed > self.buf.capacity() {
            // Grow by hand, so the old allocation is wiped rather than freed by a realloc.
            let mut grown = Vec::with_capacity(needed.max(2 * self.buf.capacity()));
            grown.extend_from_slice(&self.buf);
            #[cfg(test)]
            crate::join::wipe_hook::wiping("frames_grown", &self.buf);
            zeroize::Zeroize::zeroize(&mut self.buf);
            self.buf = grown;
        }
        self.buf.extend_from_slice(bytes);
        loop {
            if self.trailers.is_some() {
                return if self.buf.is_empty() {
                    Ok(())
                } else {
                    Err(transport("a frame after the trailers"))
                };
            }
            match self.current {
                None => {
                    let Some(prefix) = self.buf.get(..PREFIX) else {
                        return Ok(());
                    };
                    let flag = prefix[0];
                    let len = u32::from_be_bytes([prefix[1], prefix[2], prefix[3], prefix[4]]);
                    let len = usize::try_from(len).map_err(|_| transport("frame too large"))?;
                    match flag {
                        DATA if self.data.is_some() => {
                            return Err(transport("two data frames in a unary reply"));
                        }
                        DATA if len > MAX_MESSAGE_BYTES => {
                            return Err(transport("reply message too large"));
                        }
                        TRAILERS if len > MAX_TRAILER_FRAME_BYTES => {
                            return Err(transport("reply trailers too large"));
                        }
                        DATA | TRAILERS => {}
                        f if f & 0x01 != 0 => {
                            return Err(transport("compressed frames are refused"));
                        }
                        _ => return Err(transport("unknown frame flag")),
                    }
                    self.buf.drain(..PREFIX);
                    self.current = Some((flag, len));
                }
                Some((flag, len)) => {
                    if self.buf.len() < len {
                        return Ok(());
                    }
                    let payload = self.buf[..len].to_vec();
                    // Wiped where it lay before the rest moves down over it, so no part of
                    // the payload is left in the buffer's spare capacity.
                    #[cfg(test)]
                    crate::join::wipe_hook::wiping("frame_taken", &self.buf[..len]);
                    zeroize::Zeroize::zeroize(&mut self.buf[..len]);
                    self.buf.drain(..len);
                    if flag == DATA {
                        self.data = Some(payload);
                    } else {
                        self.trailers = Some(payload);
                    }
                    self.current = None;
                }
            }
        }
    }

    /// The data frame's and the trailer frame's payloads, once the body ended on a boundary.
    fn finish(mut self) -> Result<FramePayloads, OnlineError> {
        if self.current.is_some() || !self.buf.is_empty() {
            return Err(transport("the reply ends mid-frame"));
        }
        Ok((self.data.take(), self.trailers.take()))
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        // The whole capacity: `drain` moves the bytes after a prefix down and leaves a copy of
        // their tail in the spare capacity.
        #[cfg(test)]
        crate::join::wipe_hook::wiping("frames", &self.buf);
        self.buf.zeroize();
        wipe_payload(&mut self.data);
        if let Some(trailers) = self.trailers.as_mut() {
            trailers.zeroize();
        }
    }
}

/// Reads one reply. Feed it bytes as they arrive; it says when the reply is complete.
#[derive(Debug)]
pub struct ResponseReader {
    http: http1::ResponseReader,
    head: Option<ResponseHead>,
    /// The head's `grpc-status` and `grpc-message`, for a trailers-only reply.
    head_status: Option<(String, Option<String>)>,
    body: Option<Body>,
    done: bool,
    /// The first error, returned again on every later call.
    failed: Option<OnlineError>,
}

impl Default for ResponseReader {
    fn default() -> Self {
        Self::new()
    }
}

impl ResponseReader {
    pub fn new() -> Self {
        Self {
            // A login reply holds the account token (ONLN-32).
            http: http1::ResponseReader::wiping(MAX_REPLY_BYTES),
            head: None,
            head_status: None,
            body: None,
            done: false,
            failed: None,
        }
    }

    /// Takes the next bytes of the reply. `Ok(Some(reply))` once it is complete; bytes after
    /// that are an error. `Err` for a reply that cannot be read: the connection is then not
    /// reusable, and every later call returns the same error. Feed bounded reads (the driver
    /// reads into a fixed buffer): the caps bound what is kept, not what one feed brings.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Option<Reply>, OnlineError> {
        if let Some(err) = &self.failed {
            return Err(err.clone());
        }
        if self.done {
            return if bytes.is_empty() {
                Ok(None)
            } else {
                Err(Http1Error::AfterEnd.into())
            };
        }
        self.http.push(bytes);
        self.pump()
    }

    /// The peer closed the connection; `clean` for an orderly close (`Ok(0)`, after
    /// close_notify on TLS). Completes a close-delimited reply after a clean close; anything
    /// else unfinished is an error.
    pub fn finish(&mut self, clean: bool) -> Result<Reply, OnlineError> {
        if let Some(err) = &self.failed {
            return Err(err.clone());
        }
        if self.done {
            return Err(transport("the reply was already read"));
        }
        self.http.close(clean);
        let reply = self
            .pump()
            .and_then(|r| r.ok_or_else(|| Http1Error::Truncated.into()));
        if let Err(err) = &reply {
            self.failed = Some(err.clone());
        }
        reply
    }

    /// [`Self::pump_events`], keeping its first error.
    fn pump(&mut self) -> Result<Option<Reply>, OnlineError> {
        let out = self.pump_events();
        if let Err(err) = &out {
            self.failed = Some(err.clone());
        }
        out
    }

    /// Handles the HTTP events in byte order, so the first error is the same for every split.
    fn pump_events(&mut self) -> Result<Option<Reply>, OnlineError> {
        while let Some(event) = self.http.next_event()? {
            match event {
                Event::Head(head) => self.on_head(head)?,
                Event::Body(bytes) => {
                    // The wiping HTTP reader leaves the bodies it hands out to its caller.
                    let bytes = zeroize::Zeroizing::new(bytes);
                    #[cfg(test)]
                    crate::join::wipe_hook::wiping("body", &bytes);
                    match &mut self.body {
                        Some(Body::Frames(frames)) => frames.push(&bytes)?,
                        Some(Body::Empty) if !bytes.is_empty() => {
                            return Err(transport("a trailers-only reply with a body"));
                        }
                        _ => {}
                    }
                }
                Event::End { reusable } => {
                    let mut result = self.interpret()?;
                    // Anything already buffered past the end is an error, and the message
                    // read is then never handed on.
                    if let Err(err) = self.http.next_event() {
                        if let Ok(bytes) = &mut result {
                            #[cfg(test)]
                            crate::join::wipe_hook::wiping("payload", bytes);
                            zeroize::Zeroize::zeroize(bytes);
                        }
                        return Err(err.into());
                    }
                    self.done = true;
                    return Ok(Some(Reply { result, reusable }));
                }
            }
        }
        Ok(None)
    }

    fn on_head(&mut self, head: ResponseHead) -> Result<(), OnlineError> {
        if head.all("grpc-status").count() > 1 {
            return Err(transport("a repeated grpc-status"));
        }
        if head.all("grpc-message").count() > 1 {
            return Err(transport("a repeated grpc-message"));
        }
        self.head_status = head.get("grpc-status").map(|code| {
            (
                code.to_string(),
                head.get("grpc-message").map(str::to_string),
            )
        });
        self.body = Some(if self.head_status.is_some() {
            Body::Empty
        } else if head.status != 200 {
            Body::Skip
        } else {
            if !head.get("content-type").is_some_and(is_grpc_web_type) {
                return Err(transport("the reply is not gRPC-Web"));
            }
            Body::Frames(Frames::default())
        });
        self.head = Some(head);
        Ok(())
    }

    fn interpret(&mut self) -> Result<Result<Vec<u8>, OnlineError>, OnlineError> {
        let head = self.head.take().ok_or_else(|| transport("no reply head"))?;
        if let Some((code, message)) = self.head_status.take() {
            return Ok(status(grpc_status(&code)?, message.as_deref(), None));
        }
        match self.body.take() {
            Some(Body::Frames(frames)) => frames_result(frames),
            _ => Ok(Err(OnlineError::Status {
                code: status_from_http(head.status),
                message: format!("HTTP {}", head.status),
            })),
        }
    }
}

/// A `grpc-status` value: ASCII digits that fit a u32. Anything else is a reader error, so the
/// connection is not reused (reviews/onln11-pr294-review.md, B5).
fn grpc_status(code: &str) -> Result<u32, OnlineError> {
    (!code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()))
        .then(|| code.parse::<u32>().ok())
        .flatten()
        .ok_or_else(|| transport("bad grpc-status"))
}

/// The call's outcome for a `grpc-status`, its message and the data frame, if any. Its `Err` is
/// always [`OnlineError::Status`].
fn status(
    code: u32,
    message: Option<&str>,
    mut data: Option<Vec<u8>>,
) -> Result<Vec<u8>, OnlineError> {
    match StatusCode::from_grpc(code) {
        Some(code) => Err({
            wipe_payload(&mut data);
            OnlineError::Status {
                code,
                message: message.map(decode_grpc_message).unwrap_or_default(),
            }
        }),
        None => data.ok_or_else(|| OnlineError::Status {
            code: StatusCode::Internal,
            message: "no reply message".into(),
        }),
    }
}

/// The trailer frame's lines: `name:value` separated by CRLF, names lowercased, values trimmed.
fn trailer_lines(payload: &[u8]) -> Result<Vec<(String, String)>, OnlineError> {
    let bad = || transport("bad trailer frame");
    let text = std::str::from_utf8(payload).map_err(|_| bad())?;
    let text = text.strip_suffix("\r\n").unwrap_or(text);
    // One empty final line is allowed, as in an HTTP/1 header block; anywhere else it is not.
    let text = text.strip_suffix("\r\n").unwrap_or(text);
    let mut out = Vec::new();
    if text.is_empty() {
        return Ok(out);
    }
    for line in text.split("\r\n") {
        if out.len() >= MAX_HEADERS {
            return Err(transport("too many trailers"));
        }
        let (name, value) = line.split_once(':').ok_or_else(bad)?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_graphic())
            || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
        {
            return Err(bad());
        }
        out.push((
            name.to_ascii_lowercase(),
            value.trim_matches([' ', '\t']).to_string(),
        ));
    }
    Ok(out)
}

/// gRPC's mapping of an HTTP status that carries no gRPC status.
pub fn status_from_http(status: u16) -> StatusCode {
    match status {
        400 => StatusCode::Internal,
        401 => StatusCode::Unauthenticated,
        403 => StatusCode::PermissionDenied,
        404 => StatusCode::Unimplemented,
        429 | 502 | 503 | 504 => StatusCode::Unavailable,
        _ => StatusCode::Unknown,
    }
}

/// `grpc-message`'s percent-decoding (a malformed escape is kept as it is), then lossy UTF-8,
/// control characters replaced with U+FFFD, cut to [`GRPC_MESSAGE_MAX`] bytes on a character
/// boundary.
pub fn decode_grpc_message(value: &str) -> String {
    let bytes = value.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    let mut text: String = String::from_utf8_lossy(&out)
        .chars()
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect();
    if text.len() > GRPC_MESSAGE_MAX {
        let mut cut = GRPC_MESSAGE_MAX;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    text
}

/// `grpc-message`'s percent-encoding: everything outside printable ASCII, `%`, and the space
/// (a trailer value is trimmed, so a space at either end would not survive).
#[cfg(any(test, feature = "fuzzing"))]
fn encode_grpc_message(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in text.bytes() {
        if (0x21..0x7f).contains(&b) && b != b'%' {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// A reply as tonic-web 0.14 writes it over HTTP/1.1: chunked, a data frame, then a `0x80`
/// frame of lowercase `grpc-status` lines. For tests and the fuzz seeds.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn encode_reply(result: &Result<Vec<u8>, OnlineError>) -> Vec<u8> {
    let mut body = Vec::new();
    let trailers = match result {
        Ok(message) => {
            body.extend(frame(DATA, message));
            "grpc-status:0\r\n".to_string()
        }
        Err(OnlineError::Status { code, message }) => format!(
            "grpc-status:{}\r\ngrpc-message:{}\r\n",
            *code as u32,
            encode_grpc_message(message)
        ),
        Err(_) => "grpc-status:13\r\n".to_string(),
    };
    body.extend(frame(TRAILERS, trailers.as_bytes()));
    let mut out = b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
    out.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(b"\r\n0\r\n\r\n");
    out
}

/// Reads `bytes` as one reply, then closes cleanly.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn read_whole(bytes: &[u8]) -> Result<Reply, OnlineError> {
    read_split(bytes, &[])
}

/// Reads `bytes` fed in pieces cut at `cuts`, then closes cleanly if the reply is unfinished.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn read_split(bytes: &[u8], cuts: &[usize]) -> Result<Reply, OnlineError> {
    let mut reader = ResponseReader::new();
    let mut at = 0;
    for &cut in cuts.iter().chain([&bytes.len()]) {
        let cut = cut.clamp(at, bytes.len());
        if let Some(reply) = reader.feed(&bytes[at..cut])? {
            return if cut == bytes.len() {
                Ok(reply)
            } else {
                Err(Http1Error::AfterEnd.into())
            };
        }
        at = cut;
    }
    reader.finish(true)
}

/// The fuzz target's entry (ONLN-11, `engine/fuzz`): the first two bytes choose two split
/// points, the rest is a reply. The outcome must not depend on the splits, and a reply that
/// reads must re-encode and read back the same.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_read(bytes: &[u8]) {
    let (splits, reply) = match bytes {
        [a, b, rest @ ..] => ([*a as usize, *a as usize + *b as usize], rest),
        _ => return,
    };
    let whole = read_whole(reply);
    assert_eq!(
        read_split(reply, &splits),
        whole,
        "the outcome depends on the split"
    );
    if let Ok(read) = &whole {
        let again = read_whole(&encode_reply(&read.result)).map(|r| r.result);
        assert_eq!(
            again,
            Ok(read.result.clone()),
            "a reply does not round-trip"
        );
    }
}

/// The seed files under `engine/fuzz/seeds/grpc_web_reply/`, by name. Each starts with the two
/// split bytes.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let with_splits = |reply: Vec<u8>| {
        let mut out = vec![17, 40];
        out.extend(reply);
        out
    };
    let mut body = frame(DATA, b"\x0a\x03abc");
    body.extend(frame(TRAILERS, b"grpc-status: 0\r\n\r\n"));
    let mut one_frame = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    one_frame.extend(body);
    let mut informational = b"HTTP/1.1 100 Continue\r\n\r\n".to_vec();
    informational.extend(encode_reply(&Ok(b"\x08\x01".to_vec())));
    vec![
        ("one_frame", with_splits(one_frame)),
        ("chunked", with_splits(encode_reply(&Ok(b"\x0a\x05hello".to_vec())))),
        (
            "trailers_only",
            with_splits(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ngrpc-status: 5\r\ngrpc-message: no%20such%20account\r\ncontent-length: 0\r\n\r\n"
                    .to_vec(),
            ),
        ),
        ("informational", with_splits(informational)),
        (
            "http_error",
            with_splits(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 5\r\n\r\nbusy!".to_vec()),
        ),
        ("empty_message", with_splits(encode_reply(&Ok(Vec::new())))),
        (
            "tonic_web_status",
            with_splits(encode_reply(&Err(OnlineError::Status {
                code: StatusCode::Unauthenticated,
                message: "sign in again ✓".into(),
            }))),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_reply(body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ncontent-length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// A message holding an obviously fake account token, not one the services issued.
    const TOKEN: &[u8] = b"fake-account-3d7a";

    /// The wipe sites that held [`TOKEN`] while `bytes` were read as one reply.
    fn wiped_reading(bytes: &[u8]) -> (Result<Reply, OnlineError>, Vec<&'static str>) {
        crate::join::wipe_hook::watch(TOKEN);
        let read = read_whole(bytes);
        (read, crate::join::wipe_hook::held())
    }

    #[test]
    fn a_failed_reply_wipes_the_message_it_never_hands_on() {
        let data = frame(DATA, &[b"login-reply:".as_slice(), TOKEN].concat());
        let with = |trailers: &[u8]| [data.clone(), frame(TRAILERS, trailers)].concat();
        // A status error, a bad or repeated grpc-status, a bad trailer frame, no trailers:
        // the call fails, so nothing decodes the message, and it is wiped here (ONLN-32).
        let cases: [(&str, Vec<u8>, bool); 5] = [
            ("error status", with(b"grpc-status:5\r\n"), false),
            ("bad grpc-status", with(b"grpc-status:x\r\n"), true),
            (
                "repeated grpc-status",
                with(b"grpc-status:0\r\ngrpc-status:0\r\n"),
                true,
            ),
            ("bad trailer frame", with(&[0xff, b'\r', b'\n']), true),
            ("no trailers", data.clone(), false),
        ];
        for (case, body, transport_fault) in cases {
            let (read, held) = wiped_reading(&ok_reply(&body));
            match read {
                Err(OnlineError::Transport(_)) => assert!(transport_fault, "{case}"),
                Ok(Reply {
                    result: Err(OnlineError::Status { .. }),
                    ..
                }) => {
                    assert!(!transport_fault, "{case}")
                }
                other => panic!("{case}: {other:?}"),
            }
            assert!(held.contains(&"payload"), "{case}: {held:?}");
        }
        // A reply that reads hands the message on, to be wiped by the client (ONLN-30).
        let (read, held) = wiped_reading(&ok_reply(&with(b"grpc-status:0\r\n")));
        assert!(read.unwrap().result.is_ok());
        assert!(!held.contains(&"payload"), "{held:?}");
    }

    #[test]
    fn a_reply_with_bytes_after_its_end_wipes_its_message() {
        let body = [
            frame(DATA, &[b"login-reply:".as_slice(), TOKEN].concat()),
            frame(TRAILERS, b"grpc-status:0\r\n"),
        ]
        .concat();
        let mut bytes = ok_reply(&body);
        bytes.extend_from_slice(b"HTTP/1.1 200 OK\r\n");
        let (read, held) = wiped_reading(&bytes);
        assert!(read.is_err());
        assert!(held.contains(&"payload"), "{held:?}");
    }

    fn status_err(result: Result<Reply, OnlineError>) -> (StatusCode, String) {
        match result.map(|r| r.result) {
            Ok(Err(OnlineError::Status { code, message })) => (code, message),
            other => panic!("{other:?}"),
        }
    }

    fn transport_err(result: Result<Reply, OnlineError>) -> String {
        match result {
            Err(OnlineError::Transport(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    fn fetch_head(status: u16) -> FetchHead<'static> {
        FetchHead {
            status,
            content_type: Some(CONTENT_TYPE),
            grpc_status: None,
            grpc_message: None,
        }
    }

    #[test]
    fn a_fetch_endpoint_is_https_or_plain_loopback() {
        let e = FetchEndpoint::https("online.example.com", 443).unwrap();
        assert_eq!(
            e.url("/euc.online.v1.Accounts/Login"),
            "https://online.example.com/euc.online.v1.Accounts/Login"
        );
        assert_eq!(
            FetchEndpoint::https("::1", 8443).unwrap().origin(),
            "https://[::1]:8443"
        );
        assert_eq!(
            FetchEndpoint::plain_loopback("localhost", 80)
                .unwrap()
                .origin(),
            "http://localhost"
        );
        assert_eq!(
            FetchEndpoint::plain_loopback("127.0.0.1", 443)
                .unwrap()
                .origin(),
            "http://127.0.0.1:443"
        );
        assert_eq!(
            FetchEndpoint::plain_loopback("::ffff:127.0.0.1", 8080)
                .unwrap()
                .origin(),
            "http://[::ffff:127.0.0.1]:8080"
        );
        assert!(FetchEndpoint::plain_loopback("10.0.0.1", 80).is_err());
        assert!(FetchEndpoint::plain_loopback("online.example.com", 80).is_err());
        assert!(FetchEndpoint::https("evil.com/x?", 443).is_err());
        assert!(FetchEndpoint::https("a b", 443).is_err());
    }

    #[test]
    fn fetch_sends_the_socket_requests_headers_and_frame() {
        let headers = request_headers(Some(&[0xab, 0x01]), Duration::from_millis(1500));
        let bytes = encode_request(
            "/p",
            "svc.local",
            Some(&[0xab, 0x01]),
            Duration::from_millis(1500),
            b"hi",
        );
        let text = String::from_utf8_lossy(&bytes);
        for (name, value) in &headers {
            assert!(text.contains(&format!("{name}: {value}\r\n")), "{name}");
        }
        assert_eq!(headers.last().unwrap().1, "Bearer ab01");
        assert!(bytes.ends_with(&request_body(b"hi")));
        assert_eq!(request_body(b"hi"), [0, 0, 0, 0, 2, b'h', b'i']);
        assert!(!request_headers(None, Duration::from_secs(1))
            .iter()
            .any(|(n, _)| *n == "authorization"));
    }

    #[test]
    fn a_fetch_reply_reads_as_the_socket_reply_does() {
        let mut body = frame(DATA, b"profile");
        body.extend(frame(TRAILERS, b"grpc-status: 0\r\n"));
        assert_eq!(
            read_fetch_reply(&fetch_head(200), &body),
            Ok(b"profile".to_vec())
        );
        assert_eq!(
            read_whole(&ok_reply(&body)).unwrap().result,
            Ok(b"profile".to_vec())
        );

        let failed = frame(TRAILERS, b"grpc-status:16\r\ngrpc-message:no%20session\r\n");
        let expected = Err(OnlineError::Status {
            code: StatusCode::Unauthenticated,
            message: "no session".into(),
        });
        assert_eq!(read_fetch_reply(&fetch_head(200), &failed), expected);
        assert_eq!(read_whole(&ok_reply(&failed)).unwrap().result, expected);
    }

    #[test]
    fn a_trailers_only_fetch_reply_takes_its_status_from_the_head() {
        let head = FetchHead {
            grpc_status: Some("7"),
            grpc_message: Some("blocked"),
            ..fetch_head(200)
        };
        assert_eq!(
            read_fetch_reply(&head, b""),
            Err(OnlineError::Status {
                code: StatusCode::PermissionDenied,
                message: "blocked".into()
            })
        );
        assert_eq!(
            read_fetch_reply(&head, b"x"),
            Err(transport("a trailers-only reply with a body"))
        );
        // fetch joins a repeated header with ", ": not digits, so refused.
        let repeated = FetchHead {
            grpc_status: Some("0, 0"),
            ..fetch_head(200)
        };
        assert_eq!(
            read_fetch_reply(&repeated, b""),
            Err(transport("bad grpc-status"))
        );
    }

    #[test]
    fn a_bad_fetch_reply_is_a_transport_error_or_an_http_status() {
        assert_eq!(
            read_fetch_reply(&fetch_head(503), b"<html>busy</html>"),
            Err(OnlineError::Status {
                code: StatusCode::Unavailable,
                message: "HTTP 503".into()
            })
        );
        let html = FetchHead {
            content_type: Some("text/html"),
            ..fetch_head(200)
        };
        assert_eq!(
            read_fetch_reply(&html, b""),
            Err(transport("the reply is not gRPC-Web"))
        );
        let none = FetchHead {
            content_type: None,
            ..fetch_head(200)
        };
        assert_eq!(
            read_fetch_reply(&none, b""),
            Err(transport("the reply is not gRPC-Web"))
        );
        assert_eq!(
            read_fetch_reply(&fetch_head(200), &[0, 0, 0, 0, 9, 1]),
            Err(transport("the reply ends mid-frame"))
        );
        assert_eq!(
            read_fetch_reply(&fetch_head(200), &[1, 0, 0, 0, 0]),
            Err(transport("compressed frames are refused"))
        );
        assert_eq!(
            read_fetch_reply(&fetch_head(200), &vec![0; MAX_REPLY_BYTES + 1]),
            Err(transport("reply too large"))
        );
        assert_eq!(
            read_fetch_reply(&fetch_head(200), &frame(DATA, b"x")),
            Err(OnlineError::Status {
                code: StatusCode::Internal,
                message: "no grpc-status".into()
            })
        );
    }

    #[test]
    fn the_request_is_one_frame_with_its_headers() {
        let bytes = encode_request(
            "/euc.online.v1.Accounts/GetProfile",
            "svc.local",
            Some(&[0xab, 0x01]),
            Duration::from_millis(1500),
            b"hi",
        );
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with(
            "POST /euc.online.v1.Accounts/GetProfile HTTP/1.1\r\nhost: svc.local\r\n"
        ));
        for header in [
            "content-type: application/grpc-web+proto\r\n",
            "accept: application/grpc-web+proto\r\n",
            "x-grpc-web: 1\r\n",
            "grpc-timeout: 1500m\r\n",
            "authorization: Bearer ab01\r\n",
            "content-length: 7\r\n\r\n",
        ] {
            assert!(text.contains(header), "{header}");
        }
        assert!(bytes.ends_with(&[0, 0, 0, 0, 2, b'h', b'i']));
        for absent in ["origin", "connection", "\r\nte:"] {
            assert!(!text.contains(absent), "{absent}");
        }
    }

    #[test]
    fn the_buffers_that_held_the_token_are_wiped() {
        use crate::join::wipe_hook;
        // An obviously fake token, not one the services issued.
        let token = [0xfa, 0x4e, 0x70, 0x4e];
        assert_eq!(bearer(&token), "Bearer fa4e704e");
        let value = bearer(&token);
        assert_eq!(
            value.len(),
            value.capacity(),
            "the header value is exactly sized"
        );
        wipe_hook::watch(b"Bearer fa4e704e");
        let bytes = encode_request(
            "/p",
            "svc.local",
            Some(&token),
            Duration::from_secs(1),
            b"hi",
        );
        assert_eq!(
            bytes.0.len(),
            bytes.0.capacity(),
            "the request is exactly sized"
        );
        // The header value is wiped before encode_request returns; the frame never held it.
        assert_eq!(wipe_hook::held(), ["header"]);
        assert!(
            format!("{bytes:?}").starts_with("RequestBytes("),
            "Debug never prints it"
        );
        drop(bytes);
        assert_eq!(wipe_hook::held(), ["request"]);
        // With no token there is nothing to find.
        drop(encode_request(
            "/p",
            "svc.local",
            None,
            Duration::from_secs(1),
            b"hi",
        ));
        assert!(wipe_hook::held().is_empty());
    }

    #[test]
    fn grpc_timeout_header() {
        assert_eq!(grpc_timeout(Duration::ZERO), "1m");
        assert_eq!(grpc_timeout(Duration::from_micros(1)), "1m");
        assert_eq!(grpc_timeout(Duration::from_micros(1001)), "2m");
        assert_eq!(grpc_timeout(Duration::from_millis(99_999_999)), "99999999m");
        assert_eq!(grpc_timeout(Duration::from_millis(100_000_000)), "100000S");
        assert_eq!(grpc_timeout(Duration::from_millis(100_000_001)), "100001S");
        assert_eq!(grpc_timeout(Duration::MAX), "99999999S");
    }

    #[test]
    fn host_header_port_and_ipv6() {
        assert_eq!(host_header("svc.example", 443), "svc.example");
        assert_eq!(host_header("svc.example", 8443), "svc.example:8443");
        assert_eq!(host_header("::1", 50051), "[::1]:50051");
        assert_eq!(host_header("::1", 443), "[::1]");
        assert_eq!(host_header("127.0.0.1", 80), "127.0.0.1:80");
        for good in [
            "a",
            "svc.example.",
            "x-1.example",
            "127.0.0.1",
            "::1",
            "fe80::1",
        ] {
            assert!(host_is_valid(good), "{good}");
        }
        let long_label = "a".repeat(64);
        let long_name = ["a"; 127].join(".") + ".bb";
        for bad in [
            "",
            ".",
            "a..b",
            "-a",
            "a-",
            "a b",
            "a\r\nx: y",
            "[::1]",
            "svc:443",
            "a_b",
            "127.1",
            "1.2.3",
            "svc.0x7f",
            "01",
            long_label.as_str(),
            long_name.as_str(),
        ] {
            assert!(!host_is_valid(bad), "{bad:?}");
        }
    }

    #[test]
    fn tonic_web_shape_reads() {
        let reply = read_whole(&encode_reply(&Ok(b"abc".to_vec()))).unwrap();
        assert_eq!(
            reply,
            Reply {
                result: Ok(b"abc".to_vec()),
                reusable: true
            }
        );
        let mut one = frame(DATA, b"x");
        one.extend(frame(TRAILERS, b"Grpc-Status: 0\r\n"));
        assert_eq!(
            read_whole(&ok_reply(&one)).unwrap().result,
            Ok(b"x".to_vec())
        );
        // An empty final line is allowed; an empty line before another is not.
        for (trailers, ok) in [
            (&b"grpc-status: 0\r\n\r\n"[..], true),
            (b"grpc-status: 0", true),
            (b"grpc-status: 0\r\n\r\n\r\n", false),
            (b"\r\ngrpc-status: 0\r\n", false),
        ] {
            let mut body = frame(DATA, b"x");
            body.extend(frame(TRAILERS, trailers));
            let read = read_whole(&ok_reply(&body)).map(|r| r.result);
            if ok {
                assert_eq!(read, Ok(Ok(b"x".to_vec())));
            } else {
                assert_eq!(
                    read,
                    Err(OnlineError::Transport("bad trailer frame".into()))
                );
            }
        }
    }

    #[test]
    fn seeds_read_as_intended() {
        let status = |code, message: &str| {
            Err(OnlineError::Status {
                code,
                message: message.into(),
            })
        };
        let expected: [(&str, Result<Vec<u8>, OnlineError>); 7] = [
            ("one_frame", Ok(b"\x0a\x03abc".to_vec())),
            ("chunked", Ok(b"\x0a\x05hello".to_vec())),
            (
                "trailers_only",
                status(StatusCode::NotFound, "no such account"),
            ),
            ("informational", Ok(b"\x08\x01".to_vec())),
            ("http_error", status(StatusCode::Unavailable, "HTTP 503")),
            ("empty_message", Ok(Vec::new())),
            (
                "tonic_web_status",
                status(StatusCode::Unauthenticated, "sign in again ✓"),
            ),
        ];
        let seeds = fuzz_seeds();
        assert_eq!(seeds.len(), expected.len());
        for ((name, bytes), (want_name, want)) in seeds.iter().zip(expected) {
            assert_eq!(*name, want_name);
            let reply = read_whole(&bytes[2..]).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(reply.result, want, "{name}");
        }
        assert!(read_whole(&seeds[0].1[2..]).unwrap().reusable);
    }

    #[test]
    fn errors_are_sticky() {
        // An error from the head: later calls give the same error.
        let mut r = ResponseReader::new();
        let not_grpc = OnlineError::Transport("the reply is not gRPC-Web".into());
        let head = b"HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(r.feed(head), Err(not_grpc.clone()));
        assert_eq!(r.feed(b""), Err(not_grpc.clone()));
        assert_eq!(r.finish(true), Err(not_grpc));
        // Body and end in one push: the end queued behind the error never becomes a reply.
        let mut r = ResponseReader::new();
        let with_body = OnlineError::Transport("a trailers-only reply with a body".into());
        let bytes = b"HTTP/1.1 200 OK\r\ngrpc-status: 5\r\ncontent-length: 1\r\n\r\nx";
        assert_eq!(r.feed(bytes), Err(with_body.clone()));
        assert_eq!(r.feed(b""), Err(with_body.clone()));
        assert_eq!(r.feed(b"more"), Err(with_body.clone()));
        assert_eq!(r.finish(true), Err(with_body));
    }

    #[test]
    fn trickled_and_tiny_chunked_replies_read() {
        // A head near the cap, a byte at a time, then 64 KiB of 1-byte chunks in one feed.
        // Only the outcome is checked; the cursors in `http1` keep both linear.
        let pad = "a".repeat(MAX_HEAD_BYTES - 200);
        let head = format!(
            "HTTP/1.1 200 OK\r\nx-pad: {pad}\r\ncontent-type: application/grpc-web\r\ntransfer-encoding: chunked\r\n\r\n"
        );
        let mut body = frame(DATA, &vec![7u8; 64 * 1024]);
        body.extend(frame(TRAILERS, b"grpc-status:0\r\n"));
        let mut chunks = Vec::new();
        for b in &body {
            chunks.extend_from_slice(b"1\r\n");
            chunks.push(*b);
            chunks.extend_from_slice(b"\r\n");
        }
        chunks.extend_from_slice(b"0\r\n\r\n");
        let mut r = ResponseReader::new();
        for b in head.as_bytes() {
            assert_eq!(r.feed(std::slice::from_ref(b)), Ok(None));
        }
        let reply = r.feed(&chunks).unwrap().unwrap();
        assert_eq!(reply.result, Ok(vec![7u8; 64 * 1024]));
        assert!(reply.reusable);
    }

    #[test]
    fn empty_message_is_ok() {
        assert_eq!(
            read_whole(&encode_reply(&Ok(Vec::new()))).unwrap().result,
            Ok(Vec::new())
        );
    }

    #[test]
    fn ok_without_message_is_internal() {
        let body = frame(TRAILERS, b"grpc-status:0\r\n");
        assert_eq!(
            status_err(read_whole(&ok_reply(&body))),
            (StatusCode::Internal, "no reply message".into())
        );
        // No grpc-status anywhere on a gRPC-Web 200.
        assert_eq!(
            status_err(read_whole(&ok_reply(&frame(DATA, b"x")))),
            (StatusCode::Internal, "no grpc-status".into())
        );
        assert_eq!(
            status_err(read_whole(&ok_reply(&frame(TRAILERS, b"x-other: 1\r\n")))),
            (StatusCode::Internal, "no grpc-status".into())
        );
    }

    #[test]
    fn statuses_and_http_errors() {
        let mut body = frame(DATA, b"dropped");
        body.extend(frame(
            TRAILERS,
            b"grpc-status: 7\r\ngrpc-message: no%20way\r\n",
        ));
        assert_eq!(
            status_err(read_whole(&ok_reply(&body))),
            (StatusCode::PermissionDenied, "no way".into())
        );
        let body = frame(TRAILERS, b"grpc-status: 999\r\n");
        assert_eq!(
            status_err(read_whole(&ok_reply(&body))).0,
            StatusCode::Unknown
        );
        for bad in [
            &b"grpc-status: -1\r\n"[..],
            b"grpc-status: 1x\r\n",
            b"grpc-status: 99999999999\r\n",
            b"grpc-status:\r\n",
        ] {
            // A reader error: the connection is not reused (B5).
            assert_eq!(
                read_whole(&ok_reply(&frame(TRAILERS, bad))),
                Err(OnlineError::Transport("bad grpc-status".into()))
            );
        }
        for (status, code) in [
            (400, StatusCode::Internal),
            (401, StatusCode::Unauthenticated),
            (403, StatusCode::PermissionDenied),
            (404, StatusCode::Unimplemented),
            (429, StatusCode::Unavailable),
            (503, StatusCode::Unavailable),
            (500, StatusCode::Unknown),
        ] {
            let bytes =
                format!("HTTP/1.1 {status} Whatever Reason\r\ncontent-length: 3\r\n\r\nabc");
            let reply = read_whole(bytes.as_bytes());
            assert_eq!(status_err(reply.clone()), (code, format!("HTTP {status}")));
            assert!(reply.unwrap().reusable);
        }
        // A trailers-only reply with an error HTTP status keeps its gRPC status.
        let bytes = b"HTTP/1.1 503 X\r\ngrpc-status: 14\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(status_err(read_whole(bytes)).0, StatusCode::Unavailable);
    }

    #[test]
    fn trailers_only_with_a_body_is_refused() {
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ngrpc-status: 5\r\n";
        let ok = format!("{head}content-length: 0\r\n\r\n");
        assert_eq!(
            status_err(read_whole(ok.as_bytes())).0,
            StatusCode::NotFound
        );
        let bad = format!("{head}content-length: 1\r\n\r\nx");
        assert_eq!(
            transport_err(read_whole(bad.as_bytes())),
            "a trailers-only reply with a body"
        );
        let messages = "HTTP/1.1 200 OK\r\ngrpc-status: 5\r\ngrpc-message: a\r\ngrpc-message: b\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(
            transport_err(read_whole(messages.as_bytes())),
            "a repeated grpc-message"
        );
        let twice =
            "HTTP/1.1 200 OK\r\ngrpc-status: 5\r\ngrpc-status: 0\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(
            transport_err(read_whole(twice.as_bytes())),
            "a repeated grpc-status"
        );
        let mut body = frame(DATA, b"x");
        body.extend(frame(TRAILERS, b"grpc-status: 0\r\ngrpc-status: 0\r\n"));
        assert_eq!(
            transport_err(read_whole(&ok_reply(&body))),
            "a repeated grpc-status"
        );
    }

    #[test]
    fn grpc_message_is_decoded_cleaned_and_cut() {
        assert_eq!(decode_grpc_message("a%20b%zz%4"), "a b%zz%4");
        assert_eq!(decode_grpc_message("%E2%9C%93%ff"), "✓\u{FFFD}");
        assert_eq!(
            decode_grpc_message("line%0d%0aforged: 1\t"),
            "line\u{FFFD}\u{FFFD}forged: 1\u{FFFD}"
        );
        let long = "é".repeat(400);
        let cut = decode_grpc_message(&long);
        assert!(cut.len() <= GRPC_MESSAGE_MAX && cut.len() >= GRPC_MESSAGE_MAX - 1);
        assert!(cut.chars().all(|c| c == 'é'));
        assert_eq!(decode_grpc_message(&encode_grpc_message("a%b ✓")), "a%b ✓");
        // Found by the fuzz target: a decoded space at the end must survive re-encoding.
        let status = Err(OnlineError::Status {
            code: StatusCode::NotFound,
            message: " no such account ".into(),
        });
        assert_eq!(read_whole(&encode_reply(&status)).unwrap().result, status);
    }

    #[test]
    fn content_type_is_checked() {
        let body = frame(TRAILERS, b"grpc-status: 0\r\n");
        for good in [
            "application/grpc-web",
            "Application/GRPC-Web+Proto; charset=x",
        ] {
            let mut bytes = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {good}\r\ncontent-length: {}\r\n\r\n",
                body.len()
            )
            .into_bytes();
            bytes.extend_from_slice(&body);
            assert_eq!(status_err(read_whole(&bytes)).1, "no reply message");
        }
        for bad in ["application/grpc-web-text", "text/html", ""] {
            let bytes =
                format!("HTTP/1.1 200 OK\r\ncontent-type: {bad}\r\ncontent-length: 0\r\n\r\n");
            assert_eq!(
                transport_err(read_whole(bytes.as_bytes())),
                "the reply is not gRPC-Web"
            );
        }
        let none = "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(
            transport_err(read_whole(none.as_bytes())),
            "the reply is not gRPC-Web"
        );
    }

    #[test]
    fn frame_refusals() {
        let cases: [(Vec<u8>, &str); 6] = [
            (
                [frame(DATA, b"a"), frame(DATA, b"b")].concat(),
                "two data frames in a unary reply",
            ),
            (
                [frame(TRAILERS, b"grpc-status: 0\r\n"), frame(DATA, b"b")].concat(),
                "a frame after the trailers",
            ),
            (frame(0x01, b"z"), "compressed frames are refused"),
            (frame(0x81, b"z"), "compressed frames are refused"),
            (frame(0x40, b"z"), "unknown frame flag"),
            (
                frame(DATA, b"abc")[..6].to_vec(),
                "the reply ends mid-frame",
            ),
        ];
        for (body, text) in cases {
            assert_eq!(transport_err(read_whole(&ok_reply(&body))), text);
        }
        assert_eq!(
            transport_err(read_whole(&ok_reply(&frame(TRAILERS, b"no colon\r\n")))),
            "bad trailer frame"
        );
    }

    #[test]
    fn declared_frame_over_the_cap_is_refused_on_its_prefix() {
        let head = b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web\r\ntransfer-encoding: chunked\r\n\r\n5\r\n";
        for (flag, len, text) in [
            (DATA, MAX_MESSAGE_BYTES + 1, "reply message too large"),
            (DATA, u32::MAX as usize, "reply message too large"),
            (
                TRAILERS,
                MAX_TRAILER_FRAME_BYTES + 1,
                "reply trailers too large",
            ),
        ] {
            let mut r = ResponseReader::new();
            assert_eq!(r.feed(head), Ok(None));
            let mut prefix = vec![flag];
            prefix.extend_from_slice(&(len as u32).to_be_bytes());
            assert_eq!(r.feed(&prefix), Err(OnlineError::Transport(text.into())));
        }
        // At the caps, the prefix waits for its payload.
        let mut r = ResponseReader::new();
        r.feed(head).unwrap();
        let mut prefix = vec![DATA];
        prefix.extend_from_slice(&(MAX_MESSAGE_BYTES as u32).to_be_bytes());
        assert_eq!(r.feed(&prefix), Ok(None));
    }

    #[test]
    fn body_over_the_reply_cap_is_refused() {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web\r\ncontent-length: {}\r\n\r\n",
            MAX_REPLY_BYTES + 1
        );
        assert_eq!(
            transport_err(read_whole(head.as_bytes())),
            "response body too large"
        );
    }

    #[test]
    fn close_delimited_body_needs_a_clean_close() {
        let mut bytes = b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web\r\n\r\n".to_vec();
        bytes.extend(frame(DATA, b"x"));
        bytes.extend(frame(TRAILERS, b"grpc-status:0\r\n"));
        let mut r = ResponseReader::new();
        assert_eq!(r.feed(&bytes), Ok(None));
        assert_eq!(
            r.finish(true),
            Ok(Reply {
                result: Ok(b"x".to_vec()),
                reusable: false
            })
        );
        let mut r = ResponseReader::new();
        assert_eq!(r.feed(&bytes), Ok(None));
        assert_eq!(
            r.finish(false),
            Err(OnlineError::Transport(
                "the connection closed mid-response".into()
            ))
        );
    }

    #[test]
    fn http_errors_map_to_transport() {
        let cases: [(&[u8], &str); 4] = [
            (
                b"HTTP/1.1 200 OK\ncontent-length: 0\r\n\r\n",
                "a line end that is not CRLF",
            ),
            (
                b"HTTP/1.1 101 Switching\r\n\r\n",
                "switching protocols refused",
            ),
            (
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ncontent-length: 1\r\n\r\n",
                "conflicting body framing",
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\ncontent-length: 2\r\n\r\n",
                "bad content-length",
            ),
        ];
        for (bytes, text) in cases {
            assert_eq!(transport_err(read_whole(bytes)), text);
        }
    }

    #[test]
    fn every_split_reads_the_same() {
        let mut fixtures: Vec<Vec<u8>> = fuzz_seeds()
            .into_iter()
            .map(|(_, b)| b[2..].to_vec())
            .collect();
        fixtures.push(ok_reply(&[frame(DATA, b"a"), frame(DATA, b"b")].concat()));
        fixtures.push(ok_reply(&frame(DATA, b"abc")[..6]));
        for bytes in &fixtures {
            let whole = read_whole(bytes);
            for a in 0..=bytes.len() {
                for b in [a, a + 1, a + 9] {
                    assert_eq!(read_split(bytes, &[a, b]), whole, "{a}/{b}");
                }
            }
            let each: Vec<usize> = (0..bytes.len()).collect();
            assert_eq!(read_split(bytes, &each), whole);
        }
    }

    /// The checked-in fuzz seeds match what the tests write today. `EUC_FUZZ_BLESS=1` rewrites
    /// them; a plain run never writes into the repository.
    #[test]
    fn fuzz_seeds_are_current() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fuzz/seeds/grpc_web_reply");
        let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
        for (name, bytes) in fuzz_seeds() {
            fuzz_read(&bytes);
            let path = dir.join(name);
            if bless {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &bytes).unwrap();
            }
            let on_disk = std::fs::read(&path).unwrap_or_else(|err| {
                panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display())
            });
            assert!(
                on_disk == bytes,
                "{name} is stale; run with EUC_FUZZ_BLESS=1"
            );
        }
    }

    #[test]
    fn the_fuzz_entry_survives_its_seeds_mutated() {
        let mut rng = 0x2545_f491_4f6c_dd1d_u64;
        let seeds = fuzz_seeds();
        let per_seed = 20_000 / seeds.len() + 1;
        for (_, seed) in seeds {
            for _ in 0..per_seed {
                let mut bytes = seed.clone();
                for _ in 0..1 + (rng % 4) {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let at = (rng as usize) % bytes.len();
                    bytes[at] = (rng >> 32) as u8;
                }
                fuzz_read(&bytes);
                fuzz_read(&bytes[..(rng as usize) % bytes.len()]);
            }
        }
    }
}
