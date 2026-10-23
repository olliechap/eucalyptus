//! The audit log: one JSON line per tool call, allowed or not.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Error,
    Denied,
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
}

/// Arguments larger than this are recorded by size only.
const MAX_ARGS_BYTES: usize = 2048;

impl AuditEntry {
    pub fn new(client: &str, tool: &str, args: &Value) -> Self {
        let size = args.to_string().len();
        let args = if size > MAX_ARGS_BYTES {
            serde_json::json!({ "truncated": size })
        } else {
            args.clone()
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
        }
    }
}

/// An append-only JSON Lines file of tool calls, normally `<project>/.eucalyptus/audit.jsonl`.
///
/// The studio reads it to show what agents are doing. Several servers may append to the same
/// file; each entry is one `write` of one line. At 4 MiB the file moves to `audit.1.jsonl`,
/// the older segments move up one (`audit.2.jsonl` and so on), and the oldest past
/// [`AuditLog::SEGMENTS`] is dropped, so about 32 MiB of history stays readable.
///
/// The log is a record, not tamper evidence. Hash chaining and signed segments (EMCP-D5)
/// are still to do.
#[derive(Clone, Debug)]
pub struct AuditLog {
    path: PathBuf,
    max_bytes: u64,
}

impl AuditLog {
    pub const FILE: &'static str = ".eucalyptus/audit.jsonl";

    /// Older segments kept beside the live file.
    pub const SEGMENTS: usize = 7;

    pub fn for_project(root: &Path) -> Self {
        Self::at(root.join(Self::FILE))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            max_bytes: 4 * 1024 * 1024,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, entry: &AuditEntry) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::metadata(&self.path).is_ok_and(|meta| meta.len() >= self.max_bytes) {
            for index in (1..Self::SEGMENTS).rev() {
                let older = self.segment(index);
                if older.is_file() {
                    fs::rename(&older, self.segment(index + 1))?;
                }
            }
            fs::rename(&self.path, self.segment(1))?;
        }
        let mut line = serde_json::to_string(entry).map_err(io::Error::other)?;
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?
            .write_all(line.as_bytes())
    }

    /// Segment `index`: 0 is the live file, 1 the newest rolled one.
    pub fn segment(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.path.clone()
        } else {
            self.path.with_extension(format!("{index}.jsonl"))
        }
    }

    /// The last `count` entries across the live file and its rolled segments, oldest first.
    /// Lines that do not parse are skipped.
    pub fn tail(&self, count: usize) -> Vec<AuditEntry> {
        let mut entries = Vec::new();
        for index in 0..=Self::SEGMENTS {
            if entries.len() >= count {
                break;
            }
            let Ok(text) = fs::read_to_string(self.segment(index)) else {
                if index == 0 {
                    continue;
                }
                break;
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

    /// How many lines the live file and its segments hold, without parsing them.
    pub fn count(&self) -> usize {
        (0..=Self::SEGMENTS)
            .filter_map(|index| fs::read(self.segment(index)).ok())
            .map(|bytes| bytes.iter().filter(|byte| **byte == b'\n').count())
            .sum()
    }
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
    fn appends_reads_back_and_rolls_over() {
        let dir = std::env::temp_dir().join(format!("euc_audit_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut log = AuditLog::at(dir.join("audit.jsonl"));
        log.max_bytes = 150;
        for index in 0..6 {
            let mut entry =
                AuditEntry::new("test", "asset_list", &serde_json::json!({ "n": index }));
            if index == 5 {
                entry.outcome = Outcome::Denied;
                entry.error = Some("no".into());
            }
            log.append(&entry).unwrap();
        }
        let tail = log.tail(2);
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[1].args["n"], 5);
        assert_eq!(tail[1].outcome, Outcome::Denied);
        assert!(dir.join("audit.1.jsonl").is_file());
        assert!(
            dir.join("audit.2.jsonl").is_file(),
            "older segments are kept"
        );
        let all = log.tail(100);
        assert_eq!(all.len(), 6, "the tail reads back through the segments");
        assert_eq!(all[0].args["n"], 0);
        assert_eq!(log.count(), 6);
        let big = "x".repeat(MAX_ARGS_BYTES + 1);
        let entry = AuditEntry::new("test", "t", &serde_json::json!({ "big": big }));
        assert!(entry.args["truncated"].as_u64().unwrap() > MAX_ARGS_BYTES as u64);
        fs::remove_dir_all(&dir).unwrap();
    }
}
