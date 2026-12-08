//! A sans-IO HTTP/1.1 client (ONLN-11): it writes a request head and reads a response fed in
//! any split, yielding the head, then the body bytes as they arrive (de-chunked), then the end.
//! It needs nothing from the rest of the crate, holds no socket and knows nothing about gRPC,
//! so it can move to a shared crate as one file (ONLN-05 owns that move;
//! reviews/onln11-expansion-review.md, Q1).
//!
//! What it accepts: `HTTP/1.1` or `HTTP/1.0` with a three-digit status (the reason phrase is
//! ignored); CRLF line ends only; up to `MAX_INFORMATIONAL` 1xx heads before the final one
//! (never `101`); a `Content-Length`, `chunked` or close-delimited body. It refuses
//! `Content-Length` with `Transfer-Encoding`, any coding but `chunked`, `Transfer-Encoding` on
//! HTTP/1.0, differing `Content-Length`s, a repeated `content-type`, obs-fold, and every length
//! past its bound. Errors are fixed texts that never quote the bytes received.

/// The most bytes of one head: status line and headers, counted for each 1xx head and for the
/// chunked trailer section separately.
pub const MAX_HEAD_BYTES: usize = 16 * 1024;
/// The most header lines in one head or trailer section.
pub const MAX_HEADERS: usize = 64;
/// The most 1xx heads skipped before the final one.
pub const MAX_INFORMATIONAL: usize = 4;
/// The longest chunk-size line, extensions and CRLF included.
pub const MAX_CHUNK_LINE: usize = 1024;

/// Why a response could not be read. The texts are fixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Http1Error {
    HeadTooLarge,
    TooManyHeaders,
    BareLineEnd,
    BadStatusLine,
    BadHeader,
    BadContentLength,
    ConflictingFraming,
    UnsupportedCoding,
    SwitchingProtocols,
    TooManyInformational,
    BadChunk,
    BodyTooLarge,
    Truncated,
    AfterEnd,
}

impl Http1Error {
    pub fn text(self) -> &'static str {
        match self {
            Http1Error::HeadTooLarge => "response head too large",
            Http1Error::TooManyHeaders => "too many response headers",
            Http1Error::BareLineEnd => "a line end that is not CRLF",
            Http1Error::BadStatusLine => "bad status line",
            Http1Error::BadHeader => "bad response header",
            Http1Error::BadContentLength => "bad content-length",
            Http1Error::ConflictingFraming => "conflicting body framing",
            Http1Error::UnsupportedCoding => "unsupported transfer-encoding",
            Http1Error::SwitchingProtocols => "switching protocols refused",
            Http1Error::TooManyInformational => "too many informational responses",
            Http1Error::BadChunk => "bad chunked body",
            Http1Error::BodyTooLarge => "response body too large",
            Http1Error::Truncated => "the connection closed mid-response",
            Http1Error::AfterEnd => "bytes after the response",
        }
    }
}

impl std::fmt::Display for Http1Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

/// A final response head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseHead {
    pub status: u16,
    pub http11: bool,
    /// Header names in lowercase, values trimmed, in order.
    pub headers: Vec<(String, String)>,
}

impl ResponseHead {
    /// Every value of a header, by lowercase name.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// A header's value, if it appears.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// What the reader has for the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Head(ResponseHead),
    Body(Vec<u8>),
    /// The response is complete. `reusable`: HTTP/1.1, no `connection: close`, the body framed
    /// by length or chunks, and no bytes left over.
    End {
        reusable: bool,
    },
}

/// A whole request, its head ([`request_head`]'s) then `body`, written into one allocation of
/// exactly its length, so a secret in a header or the body leaves no copy in a buffer that grew
/// (ONLN-20). The caller wipes it once sent.
pub fn request_with_body(
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Vec<u8> {
    let length = body.len().to_string();
    let head = method.len()
        + 1
        + path.len()
        + " HTTP/1.1\r\nhost: ".len()
        + host.len()
        + 2
        + headers
            .iter()
            .map(|(n, v)| n.len() + 2 + v.len() + 2)
            .sum::<usize>()
        + "content-length: ".len()
        + length.len()
        + 4;
    let mut out = Vec::with_capacity(head + body.len());
    for part in [method, " ", path, " HTTP/1.1\r\nhost: ", host, "\r\n"] {
        out.extend_from_slice(part.as_bytes());
    }
    for (name, value) in headers {
        for part in [*name, ": ", *value, "\r\n"] {
            out.extend_from_slice(part.as_bytes());
        }
    }
    for part in ["content-length: ", &length, "\r\n\r\n"] {
        out.extend_from_slice(part.as_bytes());
    }
    out.extend_from_slice(body);
    debug_assert_eq!(out.len(), out.capacity());
    out
}

/// Writes a request head: the request line, `host`, then `headers` and `content-length`.
/// Callers make sure no value holds CR or LF.
pub fn request_head(
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
    content_length: usize,
) -> Vec<u8> {
    let mut out = format!("{method} {path} HTTP/1.1\r\nhost: {host}\r\n");
    for (name, value) in headers {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
    out.push_str(&format!("content-length: {content_length}\r\n\r\n"));
    out.into_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Length { left: usize },
    Chunked,
    UntilClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chunk {
    Size,
    Data(usize),
    DataEnd,
    Trailers { bytes: usize, lines: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Head { informational: usize },
    Body { framing: Framing, chunk: Chunk },
    Done,
}

/// Reads one response, fed in any split: [`push`](Self::push) bytes as they arrive, and
/// [`close`](Self::close) when the peer closes; [`next_event`](Self::next_event) yields what
/// they complete, in byte order, so a caller that stops at its own first error stops at the
/// same place whatever the split. Work is linear in the bytes: a read cursor means consumed
/// bytes are never shifted per event, and a scan cursor means a head or line that arrives a
/// byte at a time is never rescanned from its start. Callers push bounded reads and take the
/// events after each: the caps bound what is kept, not what one push brings.
#[derive(Debug)]
pub struct ResponseReader {
    buf: Vec<u8>,
    /// The read cursor: `buf[..pos]` is consumed.
    pos: usize,
    /// How far past `pos` the current head, trailer line or chunk-size line has been scanned.
    scanned: usize,
    state: State,
    keep_alive: bool,
    max_body: usize,
    body_seen: usize,
    /// `Some(clean)` once the peer closed.
    closed: Option<bool>,
    pending: std::collections::VecDeque<Event>,
    failed: Option<Http1Error>,
    /// Whether the reply may hold a secret (ONLN-20): the buffer then never leaves an unwiped
    /// copy behind when it grows, and is wiped, with any pending body, on drop.
    wipe: bool,
}

impl Drop for ResponseReader {
    fn drop(&mut self) {
        if self.wipe {
            use zeroize::Zeroize;
            #[cfg(test)]
            crate::join::wipe_hook::wiping("reader", &self.buf);
            // The whole capacity, so what a compaction moved left is wiped too.
            self.buf.zeroize();
            for event in &mut self.pending {
                if let Event::Body(bytes) = event {
                    bytes.zeroize();
                }
            }
        }
    }
}

/// A bare CR or LF in `bytes` at or after `from`, ignoring a last CR that the next byte may
/// complete.
fn has_bare_line_end(bytes: &[u8], from: usize) -> bool {
    bytes.iter().enumerate().skip(from).any(|(i, &b)| match b {
        b'\n' => i == 0 || bytes[i - 1] != b'\r',
        b'\r' => bytes.get(i + 1).is_some_and(|&n| n != b'\n'),
        _ => false,
    })
}

impl ResponseReader {
    /// A reader for a body of at most `max_body` bytes, chunk framing included.
    pub fn new(max_body: usize) -> Self {
        Self {
            buf: Vec::new(),
            pos: 0,
            scanned: 0,
            state: State::Head { informational: 0 },
            keep_alive: false,
            max_body,
            body_seen: 0,
            closed: None,
            pending: std::collections::VecDeque::new(),
            failed: None,
            wipe: false,
        }
    }

    /// [`Self::new`] for a reply that may hold a secret, such as a session's join key
    /// (ONLN-20): when the buffer grows, the old one is wiped before it is freed, and the
    /// buffer and any pending body are wiped on drop. The caller wipes the bodies it takes.
    pub fn wiping(max_body: usize) -> Self {
        let mut reader = Self::new(max_body);
        reader.wipe = true;
        reader
    }

    /// Whether the response is complete.
    #[cfg(test)]
    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// Takes the next bytes. Bytes after a close are ignored.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.closed.is_some() {
            return;
        }
        // Compact only once at least half the buffer is consumed, so each byte moves O(1)
        // times on average.
        if self.pos > 0 && self.pos * 2 >= self.buf.len() {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        let needed = self.buf.len() + bytes.len();
        if self.wipe && needed > self.buf.capacity() {
            // Grow by hand, so the old allocation is wiped rather than freed by a realloc.
            let mut grown = Vec::with_capacity(needed.max(2 * self.buf.capacity()).max(4096));
            grown.extend_from_slice(&self.buf);
            #[cfg(test)]
            crate::join::wipe_hook::wiping("reader_grown", &self.buf);
            zeroize::Zeroize::zeroize(&mut self.buf);
            self.buf = grown;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// The peer closed the connection. `clean`: an orderly close (`Ok(0)`; on TLS, after
    /// close_notify). A close-delimited body then ends; any other unfinished response is
    /// [`Http1Error::Truncated`].
    pub fn close(&mut self, clean: bool) {
        self.closed.get_or_insert(clean);
    }

    /// The next thing the bytes so far complete; `Ok(None)` when it needs more. An error is
    /// returned again on every later call. Bytes after a complete response are
    /// [`Http1Error::AfterEnd`].
    pub fn next_event(&mut self) -> Result<Option<Event>, Http1Error> {
        if let Some(err) = self.failed {
            return Err(err);
        }
        if self.pending.is_empty() {
            let mut events = Vec::new();
            if let Err(err) = self.advance(&mut events) {
                self.failed = Some(err);
                return Err(err);
            }
            self.pending.extend(events);
        }
        Ok(self.pending.pop_front())
    }

    /// The bytes not yet consumed.
    fn rest(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    /// Consumes `n` bytes, which ends the current scan.
    fn consume(&mut self, n: usize) {
        self.pos += n;
        self.scanned = 0;
    }

    /// Consumes `n` bytes and returns them.
    fn take(&mut self, n: usize) -> Vec<u8> {
        let bytes = self.rest()[..n].to_vec();
        self.consume(n);
        bytes
    }

    /// Where a head (or trailer line) of at most `allowance` bytes ends, if its terminator has
    /// arrived. Only the bytes the allowance covers are checked for bare line ends, so the
    /// outcome never depends on how much follows; the search resumes where the last one
    /// stopped.
    fn bounded_line_end(
        &mut self,
        terminator: &[u8],
        allowance: usize,
    ) -> Result<Option<usize>, Http1Error> {
        let rest = self.rest();
        let from = self
            .scanned
            .saturating_sub(terminator.len() - 1)
            .min(rest.len());
        let end = rest[from..]
            .windows(terminator.len())
            .position(|w| w == terminator)
            .map(|at| from + at + terminator.len());
        let region = end.unwrap_or(rest.len()).min(allowance);
        let check_from = self.scanned.saturating_sub(1).min(region);
        if has_bare_line_end(&rest[..region], check_from) {
            return Err(Http1Error::BareLineEnd);
        }
        match end {
            Some(end) if end <= allowance => Ok(Some(end)),
            Some(_) => Err(Http1Error::HeadTooLarge),
            None if rest.len() > allowance => Err(Http1Error::HeadTooLarge),
            None => {
                self.scanned = rest.len();
                Ok(None)
            }
        }
    }

    fn body_bytes(&mut self, n: usize) -> Result<(), Http1Error> {
        self.body_seen = self
            .body_seen
            .checked_add(n)
            .filter(|&seen| seen <= self.max_body)
            .ok_or(Http1Error::BodyTooLarge)?;
        Ok(())
    }

    fn end(&mut self, events: &mut Vec<Event>, framed: bool) {
        let reusable = self.keep_alive && framed && self.rest().is_empty();
        self.state = State::Done;
        events.push(Event::End { reusable });
    }

    /// Out of bytes: wait for more, or end on the peer's close.
    fn starved(&mut self, events: &mut Vec<Event>) -> Result<(), Http1Error> {
        match (self.closed, self.state) {
            (None, _) => Ok(()),
            (
                Some(true),
                State::Body {
                    framing: Framing::UntilClose,
                    ..
                },
            ) => {
                self.end(events, false);
                Ok(())
            }
            (Some(_), _) => Err(Http1Error::Truncated),
        }
    }

    /// Steps until at least one event is ready, or the bytes run out.
    fn advance(&mut self, events: &mut Vec<Event>) -> Result<(), Http1Error> {
        while events.is_empty() {
            match self.state {
                State::Done => {
                    return if self.rest().is_empty() {
                        Ok(())
                    } else {
                        Err(Http1Error::AfterEnd)
                    };
                }
                State::Head { informational } => {
                    let Some(end) = self.bounded_line_end(b"\r\n\r\n", MAX_HEAD_BYTES)? else {
                        return self.starved(events);
                    };
                    let head = parse_head(&self.rest()[..end - 4])?;
                    self.consume(end);
                    if (100..200).contains(&head.status) {
                        if head.status == 101 {
                            return Err(Http1Error::SwitchingProtocols);
                        }
                        if informational + 1 > MAX_INFORMATIONAL {
                            return Err(Http1Error::TooManyInformational);
                        }
                        self.state = State::Head {
                            informational: informational + 1,
                        };
                        continue;
                    }
                    let framing = framing(&head, self.max_body)?;
                    self.keep_alive = head.http11
                        && !head
                            .all("connection")
                            .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close")));
                    events.push(Event::Head(head));
                    self.state = State::Body {
                        framing,
                        chunk: Chunk::Size,
                    };
                    if framing == (Framing::Length { left: 0 }) {
                        self.end(events, true);
                    }
                }
                State::Body {
                    framing: Framing::Length { left },
                    chunk,
                } => {
                    let take = left.min(self.rest().len());
                    if take == 0 {
                        return self.starved(events);
                    }
                    self.body_bytes(take)?;
                    let bytes = self.take(take);
                    events.push(Event::Body(bytes));
                    if take == left {
                        self.end(events, true);
                    } else {
                        self.state = State::Body {
                            framing: Framing::Length { left: left - take },
                            chunk,
                        };
                    }
                }
                State::Body {
                    framing: Framing::UntilClose,
                    ..
                } => {
                    if self.rest().is_empty() {
                        return self.starved(events);
                    }
                    // Up to the cap first, so the caller sees those bytes before the error.
                    let take = self.rest().len().min(self.max_body - self.body_seen);
                    if take == 0 {
                        return Err(Http1Error::BodyTooLarge);
                    }
                    self.body_bytes(take)?;
                    let bytes = self.take(take);
                    events.push(Event::Body(bytes));
                }
                State::Body {
                    framing: Framing::Chunked,
                    chunk,
                } => {
                    if !self.advance_chunk(chunk, events)? {
                        return self.starved(events);
                    }
                }
            }
        }
        Ok(())
    }

    /// One step of a chunked body; `false` when it needs more bytes.
    fn advance_chunk(&mut self, chunk: Chunk, events: &mut Vec<Event>) -> Result<bool, Http1Error> {
        let next = match chunk {
            Chunk::Size => {
                let rest = self.rest();
                let from = self.scanned.saturating_sub(1).min(rest.len());
                let line_end = rest[from..]
                    .windows(2)
                    .position(|w| w == b"\r\n")
                    .map(|at| from + at);
                let Some(end) = line_end else {
                    if rest.len() >= MAX_CHUNK_LINE {
                        return Err(Http1Error::BadChunk);
                    }
                    self.scanned = rest.len();
                    return Ok(false);
                };
                if end + 2 > MAX_CHUNK_LINE {
                    return Err(Http1Error::BadChunk);
                }
                let line = &rest[..end];
                // Extensions are ignored, but no control byte but HTAB is allowed anywhere
                // in the line.
                if line.iter().any(|&b| (b < 0x20 && b != b'\t') || b == 0x7f) {
                    return Err(Http1Error::BadChunk);
                }
                let digits = line
                    .iter()
                    .position(|&b| b == b';')
                    .map_or(line, |at| &line[..at]);
                if digits.is_empty() {
                    return Err(Http1Error::BadChunk);
                }
                let mut size: usize = 0;
                for &d in digits {
                    let v = (d as char).to_digit(16).ok_or(Http1Error::BadChunk)? as usize;
                    size = size
                        .checked_mul(16)
                        .and_then(|s| s.checked_add(v))
                        .ok_or(Http1Error::BadChunk)?;
                }
                self.body_bytes(end + 2)?;
                self.consume(end + 2);
                if size == 0 {
                    Chunk::Trailers { bytes: 0, lines: 0 }
                } else {
                    if size > self.max_body - self.body_seen {
                        return Err(Http1Error::BodyTooLarge);
                    }
                    Chunk::Data(size)
                }
            }
            Chunk::Data(left) => {
                let take = left.min(self.rest().len());
                if take == 0 {
                    return Ok(false);
                }
                self.body_bytes(take)?;
                let bytes = self.take(take);
                events.push(Event::Body(bytes));
                if take == left {
                    Chunk::DataEnd
                } else {
                    Chunk::Data(left - take)
                }
            }
            Chunk::DataEnd => {
                let rest = self.rest();
                match rest.get(..2) {
                    Some(b"\r\n") => {}
                    Some(_) => return Err(Http1Error::BadChunk),
                    None if rest.first().is_some_and(|&b| b != b'\r') => {
                        return Err(Http1Error::BadChunk);
                    }
                    None => return Ok(false),
                }
                self.body_bytes(2)?;
                self.consume(2);
                Chunk::Size
            }
            Chunk::Trailers { bytes, lines } => {
                // Trailer fields are parsed to the final CRLF and otherwise ignored.
                let allowance = MAX_HEAD_BYTES.saturating_sub(bytes);
                let Some(end) = self.bounded_line_end(b"\r\n", allowance)? else {
                    return Ok(false);
                };
                if end == 2 {
                    self.consume(2);
                    self.end(events, true);
                    return Ok(true);
                }
                if lines + 1 > MAX_HEADERS {
                    return Err(Http1Error::TooManyHeaders);
                }
                header_line(&self.rest()[..end - 2])?;
                self.consume(end);
                Chunk::Trailers {
                    bytes: bytes + end,
                    lines: lines + 1,
                }
            }
        };
        self.state = State::Body {
            framing: Framing::Chunked,
            chunk: next,
        };
        Ok(true)
    }
}

/// One `name: value` line: no whitespace before the colon, no obs-fold.
fn header_line(line: &[u8]) -> Result<(String, String), Http1Error> {
    let text = std::str::from_utf8(line).map_err(|_| Http1Error::BadHeader)?;
    if text.starts_with([' ', '\t']) {
        return Err(Http1Error::BadHeader);
    }
    let (name, value) = text.split_once(':').ok_or(Http1Error::BadHeader)?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
        return Err(Http1Error::BadHeader);
    }
    if value.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
        return Err(Http1Error::BadHeader);
    }
    Ok((
        name.to_ascii_lowercase(),
        value.trim_matches([' ', '\t']).to_string(),
    ))
}

fn parse_head(bytes: &[u8]) -> Result<ResponseHead, Http1Error> {
    let mut lines = bytes
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let status_line = lines.next().ok_or(Http1Error::BadStatusLine)?;
    let http11 = if status_line.starts_with(b"HTTP/1.1 ") {
        true
    } else if status_line.starts_with(b"HTTP/1.0 ") {
        false
    } else {
        return Err(Http1Error::BadStatusLine);
    };
    let code = status_line.get(9..12).ok_or(Http1Error::BadStatusLine)?;
    if !code.iter().all(u8::is_ascii_digit) || status_line.get(12).is_some_and(|&b| b != b' ') {
        return Err(Http1Error::BadStatusLine);
    }
    let status = code.iter().fold(0u16, |n, d| n * 10 + u16::from(d - b'0'));
    if !(100..=599).contains(&status) {
        return Err(Http1Error::BadStatusLine);
    }
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADERS {
            return Err(Http1Error::TooManyHeaders);
        }
        headers.push(header_line(line)?);
    }
    Ok(ResponseHead {
        status,
        http11,
        headers,
    })
}

fn framing(head: &ResponseHead, max_body: usize) -> Result<Framing, Http1Error> {
    if head.all("content-type").count() > 1 {
        return Err(Http1Error::BadHeader);
    }
    let mut length: Option<usize> = None;
    for value in head.all("content-length") {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Http1Error::BadContentLength);
        }
        let n: usize = value.parse().map_err(|_| Http1Error::BadContentLength)?;
        if length.is_some_and(|l| l != n) {
            return Err(Http1Error::BadContentLength);
        }
        length = Some(n);
    }
    let mut chunked = false;
    for value in head.all("transfer-encoding") {
        if !value.eq_ignore_ascii_case("chunked") || chunked {
            return Err(Http1Error::UnsupportedCoding);
        }
        chunked = true;
    }
    if chunked && (length.is_some() || !head.http11) {
        return Err(Http1Error::ConflictingFraming);
    }
    if head.status == 204 || head.status == 304 {
        return Ok(Framing::Length { left: 0 });
    }
    Ok(match (chunked, length) {
        (true, _) => Framing::Chunked,
        (false, Some(n)) if n > max_body => return Err(Http1Error::BodyTooLarge),
        (false, Some(n)) => Framing::Length { left: n },
        (false, None) => Framing::UntilClose,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `bytes` in pieces cut at `splits`, taking events after each, then closes; the
    /// events, or the first error.
    fn read(bytes: &[u8], splits: &[usize], clean_close: bool) -> Result<Vec<Event>, Http1Error> {
        let mut r = ResponseReader::new(1 << 20);
        let mut events = Vec::new();
        let mut at = 0;
        for &cut in splits.iter().chain([&bytes.len()]) {
            let cut = cut.clamp(at, bytes.len());
            r.push(&bytes[at..cut]);
            while let Some(e) = r.next_event()? {
                events.push(e);
            }
            at = cut;
        }
        if !r.is_done() {
            r.close(clean_close);
            while let Some(e) = r.next_event()? {
                events.push(e);
            }
        }
        Ok(merge(events))
    }

    /// All events of `bytes` fed whole to `r`, or the first error.
    fn drain(r: &mut ResponseReader, bytes: &[u8]) -> Result<Vec<Event>, Http1Error> {
        r.push(bytes);
        let mut events = Vec::new();
        while let Some(e) = r.next_event()? {
            events.push(e);
        }
        Ok(events)
    }

    /// Joins adjacent body events, so splits compare equal.
    fn merge(events: Vec<Event>) -> Vec<Event> {
        let mut out: Vec<Event> = Vec::new();
        for e in events {
            if let (Some(Event::Body(prev)), Event::Body(next)) = (out.last_mut(), &e) {
                prev.extend_from_slice(next);
                continue;
            }
            out.push(e);
        }
        out
    }

    fn head_of(events: &[Event]) -> &ResponseHead {
        match &events[0] {
            Event::Head(h) => h,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_split_reads_the_same() {
        let fixtures: [&[u8]; 4] = [
            b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nx-a: 1\r\n\r\nhello",
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3;ext=1\r\nhel\r\n2\r\nlo\r\n0\r\nx-t: 1\r\n\r\n",
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early\r\nlink: x\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
            b"HTTP/1.0 200 OK\r\n\r\nuntil close",
        ];
        for bytes in fixtures {
            let whole = read(bytes, &[], true);
            for split in 0..=bytes.len() {
                for second in [split, split + 1, split + 7] {
                    assert_eq!(
                        read(bytes, &[split, second], true),
                        whole,
                        "{split}/{second}"
                    );
                }
            }
            let one_by_one: Vec<usize> = (0..bytes.len()).collect();
            assert_eq!(read(bytes, &one_by_one, true), whole);
        }
        let events = read(fixtures[1], &[], true).unwrap();
        assert_eq!(events[1], Event::Body(b"hello".to_vec()));
        assert_eq!(events[2], Event::End { reusable: true });
        let events = read(fixtures[2], &[], true).unwrap();
        assert_eq!(head_of(&events).status, 200);
        let events = read(fixtures[3], &[], true).unwrap();
        assert_eq!(events[2], Event::End { reusable: false });
    }

    #[test]
    fn keep_alive_needs_http11_framing_and_no_close() {
        let end = |bytes: &[u8]| read(bytes, &[], true).unwrap().last().cloned();
        assert_eq!(
            end(b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\n\r\nx"),
            Some(Event::End { reusable: true })
        );
        assert_eq!(
            end(b"HTTP/1.1 200 OK\r\nconnection: keep-alive, Close\r\ncontent-length: 1\r\n\r\nx"),
            Some(Event::End { reusable: false })
        );
        assert_eq!(
            end(b"HTTP/1.0 200 OK\r\ncontent-length: 1\r\n\r\nx"),
            Some(Event::End { reusable: false })
        );
        // Bytes after the response are an error.
        let mut r = ResponseReader::new(100);
        assert_eq!(
            drain(&mut r, b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\n\r\nxy"),
            Err(Http1Error::AfterEnd)
        );
    }

    /// ONLN-20: a whole request is the head [`request_head`] writes then the body, in one
    /// buffer of exactly its length; and a wiping reader reads what a plain one does, in pieces
    /// that make its buffer grow.
    #[test]
    fn a_request_is_one_exact_buffer_and_a_wiping_reader_reads_the_same() {
        let headers = [
            ("authorization", "Bearer t0k"),
            ("accept", "application/json"),
        ];
        let body = br#"{"a":1}"#;
        let whole = request_with_body("POST", "/p", "h:1", &headers, body);
        let mut want = request_head("POST", "/p", "h:1", &headers, body.len());
        want.extend_from_slice(body);
        assert_eq!(whole, want);
        assert_eq!(whole.len(), whole.capacity());
        let empty = request_with_body("GET", "/", "h", &[], b"");
        assert_eq!(empty, request_head("GET", "/", "h", &[], 0));
        assert_eq!(empty.len(), empty.capacity());

        let reply = [
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n".as_slice(),
            &b"5\r\nhello\r\n".repeat(2000),
            b"0\r\n\r\n",
        ]
        .concat();
        let read = |mut r: ResponseReader| {
            let mut out = Vec::new();
            for part in reply.chunks(5000) {
                out.extend(drain(&mut r, part).unwrap());
            }
            out
        };
        assert_eq!(
            read(ResponseReader::wiping(1 << 20)),
            read(ResponseReader::new(1 << 20))
        );
    }

    #[test]
    fn refusals() {
        let cases: [(&[u8], Http1Error); 17] = [
            (
                b"HTTP/1.1 200 OK\ncontent-length: 0\r\n\r\n",
                Http1Error::BareLineEnd,
            ),
            (
                b"HTTP/1.1 200 OK\r\nx: a\rb\r\n\r\n",
                Http1Error::BareLineEnd,
            ),
            (b"HTTP/2 200 OK\r\n\r\n", Http1Error::BadStatusLine),
            (b"HTTP/1.1 2000 OK\r\n\r\n", Http1Error::BadStatusLine),
            (b"HTTP/1.1 600 X\r\n\r\n", Http1Error::BadStatusLine),
            (b"HTTP/1.1 200 OK\r\nnocolon\r\n\r\n", Http1Error::BadHeader),
            (
                b"HTTP/1.1 200 OK\r\nname : v\r\n\r\n",
                Http1Error::BadHeader,
            ),
            (
                b"HTTP/1.1 200 OK\r\na: b\r\n folded\r\n\r\n",
                Http1Error::BadHeader,
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-type: a\r\ncontent-type: a\r\n\r\n",
                Http1Error::BadHeader,
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\ncontent-length: 2\r\n\r\n",
                Http1Error::BadContentLength,
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-length: +1\r\n\r\n",
                Http1Error::BadContentLength,
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-length: 99999999999999999999999\r\n\r\n",
                Http1Error::BadContentLength,
            ),
            (
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ncontent-length: 1\r\n\r\n",
                Http1Error::ConflictingFraming,
            ),
            (
                b"HTTP/1.0 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
                Http1Error::ConflictingFraming,
            ),
            (
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: gzip, chunked\r\n\r\n",
                Http1Error::UnsupportedCoding,
            ),
            (
                b"HTTP/1.1 101 Switching\r\n\r\n",
                Http1Error::SwitchingProtocols,
            ),
            (
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nfffffffffffffffffffff\r\n",
                Http1Error::BadChunk,
            ),
        ];
        for (bytes, err) in cases {
            assert_eq!(
                read(bytes, &[], true),
                Err(err),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        // Identical duplicate lengths are fine.
        assert!(read(
            b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\ncontent-length: 1\r\n\r\nx",
            &[],
            true
        )
        .is_ok());
        // Five 1xx heads are too many.
        let many =
            "HTTP/1.1 100 C\r\n\r\n".repeat(5) + "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(
            read(many.as_bytes(), &[], true),
            Err(Http1Error::TooManyInformational)
        );
        // A chunk line over the cap, chunk data with no CRLF after it, a bad hex digit.
        let long = format!(
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1;{}\r\n",
            "e".repeat(MAX_CHUNK_LINE)
        );
        assert_eq!(read(long.as_bytes(), &[], true), Err(Http1Error::BadChunk));
        assert_eq!(
            read(
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1\r\nxy",
                &[],
                true
            ),
            Err(Http1Error::BadChunk)
        );
        assert_eq!(
            read(
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1g\r\n",
                &[],
                true
            ),
            Err(Http1Error::BadChunk)
        );
        // A control byte anywhere in the chunk-size line, extensions included.
        for line in [
            &b"1;a\nb\r\n"[..],
            b"1;a\x00\r\n",
            b"1;\x7f\r\n",
            b"1\x0b\r\n",
        ] {
            let mut bytes = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
            bytes.extend_from_slice(line);
            assert_eq!(
                read(&bytes, &[], true),
                Err(Http1Error::BadChunk),
                "{line:?}"
            );
        }
        // Heads and headers over their caps.
        let big = format!(
            "HTTP/1.1 200 OK\r\nx: {}\r\n\r\n",
            "a".repeat(MAX_HEAD_BYTES)
        );
        assert_eq!(
            read(big.as_bytes(), &[], true),
            Err(Http1Error::HeadTooLarge)
        );
        let many: String = (0..=MAX_HEADERS).map(|i| format!("x{i}: 1\r\n")).collect();
        let bytes = format!("HTTP/1.1 200 OK\r\n{many}\r\n");
        assert_eq!(
            read(bytes.as_bytes(), &[], true),
            Err(Http1Error::TooManyHeaders)
        );
    }

    #[test]
    fn body_caps_and_truncation() {
        let mut r = ResponseReader::new(10);
        assert_eq!(
            drain(&mut r, b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n"),
            Err(Http1Error::BodyTooLarge)
        );
        let mut r = ResponseReader::new(10);
        drain(
            &mut r,
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
        )
        .unwrap();
        assert_eq!(drain(&mut r, b"b\r\n"), Err(Http1Error::BodyTooLarge));
        // A close-delimited body yields up to the cap, then fails.
        let mut r = ResponseReader::new(10);
        let events = drain(&mut r, b"HTTP/1.1 200 OK\r\n\r\n0123456789").unwrap();
        assert_eq!(events.last(), Some(&Event::Body(b"0123456789".to_vec())));
        assert_eq!(drain(&mut r, b"x"), Err(Http1Error::BodyTooLarge));
        let mut r = ResponseReader::new(10);
        r.push(b"HTTP/1.1 200 OK\r\n\r\n0123456789x");
        assert!(matches!(r.next_event(), Ok(Some(Event::Head(_)))));
        assert_eq!(
            r.next_event(),
            Ok(Some(Event::Body(b"0123456789".to_vec())))
        );
        assert_eq!(r.next_event(), Err(Http1Error::BodyTooLarge));
        assert_eq!(r.next_event(), Err(Http1Error::BodyTooLarge));
        // Truncation: any close mid-length, or an unclean close of a close-delimited body.
        assert_eq!(
            read(b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\nab", &[], true),
            Err(Http1Error::Truncated)
        );
        assert_eq!(
            read(b"HTTP/1.1 200 OK\r\n\r\nab", &[], false),
            Err(Http1Error::Truncated)
        );
        assert_eq!(
            read(b"HTTP/1.1 200 O", &[], true),
            Err(Http1Error::Truncated)
        );
        assert!(read(
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nab",
            &[],
            false
        )
        .is_ok());
        // 204 has no body even with a length.
        let events = read(b"HTTP/1.1 204 No Content\r\n\r\n", &[], false).unwrap();
        assert_eq!(events.last(), Some(&Event::End { reusable: true }));
    }

    #[test]
    fn bare_line_ends_are_checked_only_inside_the_head() {
        // A body byte that looks like a bare LF is body, whatever the split.
        let bytes = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n\n\r";
        for split in 0..=bytes.len() {
            let events = read(bytes, &[split], true).unwrap();
            assert_eq!(events[1], Event::Body(b"\n\r".to_vec()), "{split}");
        }
        // Past the head cap, the outcome is HeadTooLarge whatever follows.
        let mut big = format!("HTTP/1.1 200 OK\r\nx: {}", "a".repeat(MAX_HEAD_BYTES)).into_bytes();
        big.extend_from_slice(b"\n\r\n\r\n");
        for split in [0, 100, MAX_HEAD_BYTES, MAX_HEAD_BYTES + 1, big.len()] {
            assert_eq!(
                read(&big, &[split], true),
                Err(Http1Error::HeadTooLarge),
                "{split}"
            );
        }
    }

    #[test]
    fn the_request_head() {
        let head = request_head("POST", "/a/B", "h:1", &[("x-a", "1")], 7);
        assert_eq!(
            head,
            b"POST /a/B HTTP/1.1\r\nhost: h:1\r\nx-a: 1\r\ncontent-length: 7\r\n\r\n"
        );
    }
}
