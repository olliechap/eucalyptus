//! The audit log: one JSON line per tool call, allowed or not, chained by hash and written in
//! signed segments (EMCP-D5).
//!
//! A segment is a JSON Lines file. Its first line is a header, `{"segment": {..}}`, with the
//! segment's first sequence number, the hash of the line before it (the previous segment's
//! seal) and the public key that seals it. Each entry after it carries `seq` and `prev`, the
//! blake3 hash of the line before it, so an edited, inserted or deleted line breaks the chain.
//! When a segment rolls, a seal line, `{"seal": {..}}`, ends it with its last sequence number,
//! the blake3 hash of every byte before the seal, and an ed25519 signature of that hash, so a
//! closed segment cannot be rewritten with a fresh chain. [`AuditLog::verify`] checks all of it.
//!
//! The segments stay JSON Lines rather than the spec's binary `.mlog`, so the studio and a
//! person with a text editor read them as before; files written before chaining read as
//! unchained legacy segments.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Signer;

/// Prefixed to a segment's content hash before it is signed.
pub const SEAL_DOMAIN: &[u8] = b"eucalyptus audit segment v1\0";

/// How a call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Error,
    Denied,
    /// The call started but its result did not arrive in time; it may still apply (MCP-33).
    Unknown,
}

/// One line of the audit log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Unix time in milliseconds.
    pub at_ms: u64,
    /// The harness or person that made the call, such as `claude-code`.
    pub client: String,
    pub tool: String,
    /// The arguments, or `{"truncated": <bytes>}` when they were large.
    pub args: Value,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub duration_us: u64,
    /// The capability token the call ran under, as hex, when the server needs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The entry's place in the log, counted across segments. The log sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// blake3 of the line before this one, as hex. The log sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<String>,
}

/// Arguments larger than this are recorded by size only.
const MAX_ARGS_BYTES: usize = 2048;
/// Error messages are cut to this many bytes, so every line stays well under [`TAIL_WINDOW`].
const MAX_ERROR_BYTES: usize = 1024;
/// The tool name, client and token id are cut to this many bytes: a client sends the tool
/// name, unknown names included, and over HTTP it may be megabytes long.
const MAX_NAME_BYTES: usize = 256;
/// How much of a segment's end is read first to find its last line; [`last_line`] reads
/// further back when a line is longer.
const TAIL_WINDOW: u64 = 16 * 1024;

impl AuditEntry {
    /// The entry for a call. Every URL in a string argument is recorded with its userinfo
    /// replaced by `REDACTED`, so a credential a tool refuses never lands in the log (MCP-25).
    pub fn new(client: &str, tool: &str, args: &Value) -> Self {
        let mut args = args.clone();
        redact_value(&mut args);
        let size = args.to_string().len();
        let args = if size > MAX_ARGS_BYTES {
            serde_json::json!({ "truncated": size })
        } else {
            args
        };
        Self {
            at_ms: unix_ms(),
            client: client.to_string(),
            tool: tool.to_string(),
            args,
            outcome: Outcome::Ok,
            error: None,
            duration_us: 0,
            token: None,
            seq: None,
            prev: None,
        }
    }
}

/// What replaces a URL's userinfo in the log.
pub const REDACTED: &str = "REDACTED";

/// Every string in `value`, at any depth, with [`redact_urls`] applied.
fn redact_value(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Some(clean) = redact_urls(text) {
                *text = clean;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_value),
        Value::Object(map) => map.values_mut().for_each(redact_value),
        _ => {}
    }
}

/// `text` with the userinfo of every `scheme://userinfo@host` URL in it replaced by
/// [`REDACTED`], or `None` when it has none. The scheme is matched in any case; the authority
/// runs to the first `/`, `?`, `#` or whitespace, and the userinfo to its last `@`, as in
/// RFC 3986.
pub fn redact_urls(text: &str) -> Option<String> {
    let mut out = String::new();
    // The end of the text already copied to `out`.
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = text[search..].find("://") {
        let at = search + found;
        let authority_start = at + 3;
        search = authority_start;
        // A scheme: a letter, then letters, digits, `+`, `-` or `.`, right before `://`.
        let scheme_start = text[..at]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            .last()
            .map(|(i, _)| i);
        let Some(scheme_start) = scheme_start else {
            continue;
        };
        if !text[scheme_start..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let rest = &text[authority_start..];
        let authority_len = rest
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(rest.len());
        let Some(userinfo_len) = rest[..authority_len].rfind('@') else {
            continue;
        };
        out.push_str(&text[copied..authority_start]);
        out.push_str(REDACTED);
        copied = authority_start + userinfo_len;
        search = copied;
    }
    (copied > 0).then(|| {
        out.push_str(&text[copied..]);
        out
    })
}

/// A segment's first line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentHeader {
    pub v: u32,
    pub first_seq: u64,
    /// blake3 of the previous segment's last line, as hex; empty for the first segment.
    pub prev_hash: String,
    pub opened_ms: u64,
    /// The ed25519 public key of the server that opened the segment, as hex; none when it
    /// signs nothing. Another server sharing the log may seal it, with its own key.
    #[serde(default)]
    pub key: Option<String>,
}

/// A closed segment's last line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentSeal {
    pub last_seq: Option<u64>,
    /// blake3 of every byte of the segment before this line, as hex.
    pub content_hash: String,
    /// ed25519 over `SEAL_DOMAIN` and the content hash's 32 bytes, as hex.
    #[serde(default)]
    pub signature: Option<String>,
    /// The public key of the server that sealed the segment, as hex.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Marker {
    Segment(SegmentHeader),
    Seal(SegmentSeal),
}

/// When segments roll and how many stay (`mcp.audit_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditSettings {
    /// `mcp.audit_segment_mb`, in bytes: a segment this large is sealed and a new one begun.
    pub segment_bytes: u64,
    /// `mcp.audit_segment_s`, in milliseconds: a segment this old is sealed too.
    pub segment_ms: u64,
    /// `mcp.audit_keep_segments`: closed segments kept beside the live one.
    pub keep_segments: usize,
    /// `mcp.audit_fsync_ms`: the most time between flushes of the live segment to disk.
    pub fsync_ms: u64,
}

impl Default for AuditSettings {
    /// The spec's defaults.
    fn default() -> Self {
        Self {
            segment_bytes: 64 << 20,
            segment_ms: 3_600_000,
            keep_segments: AuditLog::SEGMENTS,
            fsync_ms: 100,
        }
    }
}

/// Something [`AuditLog::verify`] found wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainProblem {
    /// A line that is neither an entry nor a marker. `line` counts from 1.
    Unreadable { segment: usize, line: usize },
    /// An entry's `prev` is not the hash of the line before it: a line was edited, removed or
    /// added.
    BrokenLink { segment: usize, line: usize },
    /// Sequence numbers skip or repeat: an entry was removed or added.
    SeqGap {
        segment: usize,
        expected: u64,
        found: u64,
    },
    /// A segment's header does not follow the segment before it.
    SegmentGap { segment: usize },
    /// A closed segment has no seal, or lines after it.
    Unsealed { segment: usize },
    /// The seal's hash or signature does not match the segment's content.
    BadSeal { segment: usize },
    /// The segment was sealed with a key other than the one asked for, or with none.
    WrongKey { segment: usize },
}

/// What [`AuditLog::verify`] read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChainReport {
    pub entries: usize,
    pub segments: usize,
    /// Segments written before chaining, read but not checked.
    pub legacy_segments: usize,
    pub problems: Vec<ChainProblem>,
}

impl ChainReport {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }
}

/// An append-only, hash-chained JSON Lines log of tool calls, normally
/// `<project>/.eucalyptus/audit.jsonl`.
///
/// The studio reads it to show what agents are doing. Several servers may append to the same
/// file: each append holds an exclusive lock on `audit.lock` beside it while it reads the last
/// line and writes the next. A segment is sealed and moved to `audit.1.jsonl` when it reaches
/// [`AuditSettings::segment_bytes`] or [`AuditSettings::segment_ms`]; older segments move up
/// one (`audit.2.jsonl` and so on), and the oldest past [`AuditSettings::keep_segments`] is
/// dropped. Exporting it to the provenance index first is still to do.
#[derive(Clone)]
pub struct AuditLog {
    path: PathBuf,
    settings: AuditSettings,
    signer: Option<Arc<dyn Signer + Send + Sync>>,
    clock: fn() -> u64,
    last_sync_ms: Arc<AtomicU64>,
}

impl std::fmt::Debug for AuditLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditLog")
            .field("path", &self.path)
            .field("settings", &self.settings)
            .field("signed", &self.signer.is_some())
            .finish()
    }
}

impl AuditLog {
    pub const FILE: &'static str = ".eucalyptus/audit.jsonl";

    /// Closed segments kept by default ([`AuditSettings::keep_segments`]).
    pub const SEGMENTS: usize = 168;

    pub fn for_project(root: &Path) -> Self {
        Self::at(root.join(Self::FILE))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            settings: AuditSettings::default(),
            signer: None,
            clock: unix_ms,
            last_sync_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn with_settings(mut self, settings: AuditSettings) -> Self {
        self.settings = settings;
        self
    }

    /// Seal segments with `signer`'s key. Without one, seals carry the content hash only.
    pub fn with_signer(mut self, signer: Arc<dyn Signer + Send + Sync>) -> Self {
        self.signer = Some(signer);
        self
    }

    /// Reads time from `clock` (Unix milliseconds) instead of the system clock, for tests.
    pub fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> AuditSettings {
        self.settings
    }

    /// Appends `entry`, setting its `seq` and `prev`. Seals and rolls the live segment first
    /// when it is full or old.
    pub fn append(&self, entry: &AuditEntry) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let result = self.append_locked(entry);
        let _ = lock.unlock();
        result
    }

    fn append_locked(&self, entry: &AuditEntry) -> io::Result<()> {
        let now = (self.clock)();
        let mut live = self.live_state()?;
        let roll = match &live {
            Live::Missing => false,
            Live::Legacy => true,
            Live::Chained { header, len, .. } => {
                *len >= self.settings.segment_bytes
                    || now.saturating_sub(header.opened_ms) >= self.settings.segment_ms
            }
        };
        // A last seq with no successor (a damaged or crafted segment) ends the segment too.
        let roll = roll
            || matches!(&live, Live::Chained { last_seq: Some(seq), .. } if seq.checked_add(1).is_none());
        if roll {
            if let Live::Chained { last_seq, .. } = &live {
                self.seal_live(*last_seq)?;
            }
            self.roll()?;
            live = Live::Missing;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let (seq, prev) = match live {
            Live::Chained {
                last_line,
                last_seq,
                header,
                ..
            } => (
                // Not `None`: a last seq of `u64::MAX` rolled the segment above.
                last_seq
                    .map_or(Some(header.first_seq), |s| s.checked_add(1))
                    .unwrap_or(0),
                hash_hex(&last_line),
            ),
            _ => {
                let (first_seq, prev_hash) = self.previous_segment_end();
                let header = SegmentHeader {
                    v: 1,
                    first_seq,
                    prev_hash,
                    opened_ms: now,
                    key: self.signer.as_ref().map(|s| hex(&s.public_key())),
                };
                let line = to_line(&Marker::Segment(header))?;
                file.write_all(line.as_bytes())?;
                file.write_all(b"\n")?;
                (first_seq, hash_hex(line.as_bytes()))
            }
        };
        let mut entry = entry.clone();
        if let Some(error) = &mut entry.error {
            truncate(error, MAX_ERROR_BYTES);
        }
        truncate(&mut entry.tool, MAX_NAME_BYTES);
        truncate(&mut entry.client, MAX_NAME_BYTES);
        if let Some(token) = &mut entry.token {
            truncate(token, MAX_NAME_BYTES);
        }
        entry.seq = Some(seq);
        entry.prev = Some(prev);
        let mut line = to_line(&entry)?;
        line.push('\n');
        file.write_all(line.as_bytes())?;
        let last = self.last_sync_ms.load(Ordering::Relaxed);
        if now.saturating_sub(last) >= self.settings.fsync_ms {
            file.sync_data()?;
            self.last_sync_ms.store(now, Ordering::Relaxed);
        }
        Ok(())
    }

    /// What the live segment holds: its header and its last line.
    fn live_state(&self) -> io::Result<Live> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Live::Missing),
            Err(error) => return Err(error),
        };
        let len = file.metadata()?.len();
        if len == 0 {
            return Ok(Live::Missing);
        }
        let mut head = vec![0u8; len.min(4096) as usize];
        file.read_exact(&mut head)?;
        let Some(header) = head
            .split(|b| *b == b'\n')
            .next()
            .and_then(|line| serde_json::from_slice::<Marker>(line).ok())
            .and_then(|marker| match marker {
                Marker::Segment(header) => Some(header),
                Marker::Seal(_) => None,
            })
        else {
            return Ok(Live::Legacy);
        };
        let Some(last_line) = last_line(&mut file, len)? else {
            return Ok(Live::Legacy);
        };
        let last_seq = serde_json::from_slice::<AuditEntry>(&last_line)
            .ok()
            .and_then(|entry| entry.seq);
        Ok(Live::Chained {
            header,
            len,
            last_line,
            last_seq,
        })
    }

    /// The first sequence number and `prev_hash` of a new segment, from the newest closed one.
    fn previous_segment_end(&self) -> (u64, String) {
        let Ok(mut file) = File::open(self.segment(1)) else {
            return (0, String::new());
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let Ok(Some(line)) = last_line(&mut file, len) else {
            return (0, String::new());
        };
        let next = match serde_json::from_slice::<Marker>(&line) {
            // A sealed last seq of `u64::MAX` has no successor: the chain starts again at 0,
            // which `verify` reports as a gap.
            Ok(Marker::Seal(seal)) => seal
                .last_seq
                .map_or(Some(0), |s| s.checked_add(1))
                .unwrap_or(0),
            _ => 0,
        };
        (next, hash_hex(&line))
    }

    fn seal_live(&self, last_seq: Option<u64>) -> io::Result<()> {
        let content = fs::read(&self.path)?;
        let content_hash = blake3::hash(&content);
        let signature = self.signer.as_ref().map(|signer| {
            let mut message = SEAL_DOMAIN.to_vec();
            message.extend_from_slice(content_hash.as_bytes());
            hex(&signer.sign(&message))
        });
        let seal = SegmentSeal {
            last_seq,
            content_hash: content_hash.to_hex().to_string(),
            signature,
            key: self.signer.as_ref().map(|s| hex(&s.public_key())),
        };
        let mut line = to_line(&Marker::Seal(seal))?;
        line.push('\n');
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(line.as_bytes())?;
        file.sync_data()
    }

    fn roll(&self) -> io::Result<()> {
        for index in (1..self.settings.keep_segments.max(1)).rev() {
            let older = self.segment(index);
            if older.is_file() {
                fs::rename(&older, self.segment(index + 1))?;
            }
        }
        fs::rename(&self.path, self.segment(1))
    }

    /// Segment `index`: 0 is the live file, 1 the newest closed one.
    pub fn segment(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.path.clone()
        } else {
            self.path.with_extension(format!("{index}.jsonl"))
        }
    }

    /// The segments on disk, newest first: the live file, then each closed one until the first
    /// missing.
    fn segments(&self) -> Vec<(usize, PathBuf)> {
        let mut out = Vec::new();
        for index in 0..=self.settings.keep_segments {
            let path = self.segment(index);
            if path.is_file() {
                out.push((index, path));
            } else if index > 0 {
                break;
            }
        }
        out
    }

    /// The last `count` entries across the live file and its closed segments, oldest first.
    /// Headers, seals and lines that do not parse are skipped.
    pub fn tail(&self, count: usize) -> Vec<AuditEntry> {
        let mut entries = Vec::new();
        for (_, path) in self.segments() {
            if entries.len() >= count {
                break;
            }
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            entries.extend(
                text.lines()
                    .rev()
                    .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
                    .take(count - entries.len()),
            );
        }
        entries.reverse();
        entries
    }

    /// How many entries the live file and its segments hold, without parsing them.
    pub fn count(&self) -> usize {
        self.segments()
            .into_iter()
            .filter_map(|(_, path)| fs::read(path).ok())
            .map(|bytes| {
                bytes
                    .split(|b| *b == b'\n')
                    .filter(|line| {
                        !line.is_empty()
                            && !line.starts_with(b"{\"segment\"")
                            && !line.starts_with(b"{\"seal\"")
                    })
                    .count()
            })
            .sum()
    }

    /// Checks every segment on disk, oldest first: each entry's link and sequence number, each
    /// header against the segment before it, and each closed segment's seal. With `key`, every
    /// closed chained segment must be sealed by that key; without one, each seal is checked
    /// against the key it names, which shows the segment is unchanged since that server closed
    /// it.
    pub fn verify(&self, key: Option<&[u8; 32]>) -> ChainReport {
        let mut report = ChainReport::default();
        let segments = self.segments();
        // The previous segment's last line and next sequence number, when it was chained.
        let mut before: Option<(Vec<u8>, u64)> = None;
        for (index, path) in segments.iter().rev() {
            let index = *index;
            report.segments += 1;
            let Ok(bytes) = fs::read(path) else {
                continue;
            };
            let lines: Vec<&[u8]> = bytes
                .split(|b| *b == b'\n')
                .filter(|line| !line.is_empty())
                .collect();
            let header = lines
                .first()
                .and_then(|line| match serde_json::from_slice(line) {
                    Ok(Marker::Segment(header)) => Some(header),
                    _ => None,
                });
            let Some(header) = header else {
                report.legacy_segments += 1;
                report.entries += lines.len();
                before = None;
                continue;
            };
            if let Some((last, next)) = &before
                && (header.prev_hash != hash_hex(last) || header.first_seq != *next)
            {
                report
                    .problems
                    .push(ChainProblem::SegmentGap { segment: index });
            }
            let mut expected = header.first_seq;
            let mut sealed = false;
            for (at, line) in lines.iter().enumerate().skip(1) {
                if sealed {
                    report
                        .problems
                        .push(ChainProblem::Unsealed { segment: index });
                    break;
                }
                if let Ok(Marker::Seal(seal)) = serde_json::from_slice::<Marker>(line) {
                    sealed = true;
                    let offset = line.as_ptr() as usize - bytes.as_ptr() as usize;
                    if !seal_checks(&seal, &bytes[..offset], key, index, &mut report) {
                        report
                            .problems
                            .push(ChainProblem::BadSeal { segment: index });
                    }
                    continue;
                }
                let Ok(entry) = serde_json::from_slice::<AuditEntry>(line) else {
                    report.problems.push(ChainProblem::Unreadable {
                        segment: index,
                        line: at + 1,
                    });
                    continue;
                };
                report.entries += 1;
                if entry.prev.as_deref() != Some(hash_hex(lines[at - 1]).as_str()) {
                    report.problems.push(ChainProblem::BrokenLink {
                        segment: index,
                        line: at + 1,
                    });
                }
                let found = entry.seq.unwrap_or(u64::MAX);
                if found != expected {
                    report.problems.push(ChainProblem::SeqGap {
                        segment: index,
                        expected,
                        found,
                    });
                }
                expected = found.saturating_add(1);
            }
            if index > 0 && !sealed {
                report
                    .problems
                    .push(ChainProblem::Unsealed { segment: index });
            }
            before = lines.last().map(|line| (line.to_vec(), expected));
        }
        report
    }
}

/// True when the seal's hash and signature, by the key the seal names, match `content`. A
/// seal by a key other than `key` is
/// reported as [`ChainProblem::WrongKey`] and counts as checked.
fn seal_checks(
    seal: &SegmentSeal,
    content: &[u8],
    key: Option<&[u8; 32]>,
    segment: usize,
    report: &mut ChainReport,
) -> bool {
    let hash = blake3::hash(content);
    if seal.content_hash != hash.to_hex().as_str() {
        return false;
    }
    let seal_key = seal.key.as_deref().and_then(unhex32);
    if let Some(key) = key
        && seal_key.as_ref() != Some(key)
    {
        report.problems.push(ChainProblem::WrongKey { segment });
        return true;
    }
    let Some(seal_key) = seal_key else {
        return seal.signature.is_none() && seal.key.is_none();
    };
    let Some(signature) = seal.signature.as_deref().and_then(unhex) else {
        return false;
    };
    let Ok(signature) = ed25519_dalek::Signature::from_slice(&signature) else {
        return false;
    };
    let Ok(verifying) = ed25519_dalek::VerifyingKey::from_bytes(&seal_key) else {
        return false;
    };
    let mut message = SEAL_DOMAIN.to_vec();
    message.extend_from_slice(hash.as_bytes());
    verifying.verify_strict(&message, &signature).is_ok()
}

enum Live {
    Missing,
    /// A file with no segment header: written before chaining, or damaged.
    Legacy,
    Chained {
        header: SegmentHeader,
        len: u64,
        last_line: Vec<u8>,
        last_seq: Option<u64>,
    },
}

/// The last complete line of `file`, which is `len` bytes long. It reads the last
/// [`TAIL_WINDOW`] bytes, and doubles the window until it finds the line's start or reaches the
/// start of the file, so a line of any length is found.
fn last_line(file: &mut File, len: u64) -> io::Result<Option<Vec<u8>>> {
    let mut window = TAIL_WINDOW;
    loop {
        let start = len.saturating_sub(window);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::with_capacity((len - start) as usize);
        file.read_to_end(&mut tail)?;
        let body = tail.strip_suffix(b"\n").unwrap_or(&tail);
        match body.iter().rposition(|b| *b == b'\n') {
            Some(at) => return Ok(Some(body[at + 1..].to_vec())),
            None if start == 0 => return Ok(Some(body.to_vec())),
            None => window = window.saturating_mul(2),
        }
    }
}

fn to_line(value: &impl Serialize) -> io::Result<String> {
    serde_json::to_string(value).map_err(io::Error::other)
}

fn truncate(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

fn hash_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

fn unhex32(text: &str) -> Option<[u8; 32]> {
    unhex(text)?.try_into().ok()
}

/// Audit entries carry the wall-clock time a person reads them by; they are never sim state.
#[allow(clippy::disallowed_methods)]
pub(crate) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_userinfo_is_redacted_wherever_it_is() {
        assert_eq!(
            redact_urls("HTTPS://user:tok@example.com/e").as_deref(),
            Some("HTTPS://REDACTED@example.com/e")
        );
        assert_eq!(
            redact_urls("git+ssh://a@b@host:22?x#y").as_deref(),
            Some("git+ssh://REDACTED@host:22?x#y")
        );
        assert_eq!(
            redact_urls("clone https://t@h/a then file:///tmp/x and http://u:p@h2").as_deref(),
            Some("clone https://REDACTED@h/a then file:///tmp/x and http://REDACTED@h2")
        );
        // No userinfo, an `@` past the authority, no scheme: unchanged.
        for clean in [
            "https://example.com/e",
            "https://example.com/a@b",
            "user@host:path",
            "://x@y",
            "1http://x@y",
            "",
        ] {
            assert_eq!(redact_urls(clean), None, "{clean}");
        }
        let entry = AuditEntry::new(
            "c",
            "t",
            &serde_json::json!({ "a": ["https://k@h/x", 1], "b": { "c": "ssh://u:p@h" }, "d": "plain" }),
        );
        assert_eq!(
            entry.args,
            serde_json::json!({ "a": ["https://REDACTED@h/x", 1], "b": { "c": "ssh://REDACTED@h" }, "d": "plain" })
        );
    }

    #[test]
    fn the_last_line_is_found_however_long_it_is() {
        let dir = std::env::temp_dir().join(format!("euc_audit_last_line_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("segment.jsonl");
        // A line longer than the first window read, as a log written before names were capped
        // may hold.
        let long = "y".repeat(TAIL_WINDOW as usize * 3 + 7);
        fs::write(&path, format!("first\n{long}\n")).unwrap();
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(last_line(&mut file, len).unwrap(), Some(long.into_bytes()));
        let _ = fs::remove_dir_all(&dir);
    }
}
