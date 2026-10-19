//! Crash reports: reading the local reports diagnostics writes, the upload record, a
//! symbolication stub keyed by build id, and the crash-free session figure.
//!
//! Diagnostics owns the local report (`euc_diagnostics::write_crash_report`); this module only
//! reads it. The report is text: a header line, the message, `symbols:` and one frame per line.
//! Diagnostics does not write a build id or a session id yet, so a `build: <hex>` or
//! `session: <n>` line before `symbols:` is read when present, and otherwise the reader's build
//! id and the file name stand in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::event::{BuildId, SessionId};
use crate::TelemetryError;

/// The first line of a diagnostics crash report.
pub const REPORT_HEADER: &str = "eucalyptus crash report";
/// The longest message an upload carries, in bytes.
pub const MAX_MESSAGE: usize = 1024;
/// The recent span names an upload carries at most.
pub const MAX_SPANS: usize = 50;

/// A local crash report as diagnostics wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct CrashReport {
    pub path: PathBuf,
    pub message: String,
    /// The frames in the order diagnostics wrote them, innermost first: symbol names, or raw
    /// addresses (`0x...`) for symbolication.
    pub frames: Vec<String>,
    pub build_id: Option<BuildId>,
    pub session: Option<SessionId>,
}

impl CrashReport {
    /// Reads one report. Fails when the file is not a diagnostics crash report.
    pub fn read(path: &Path) -> Result<CrashReport, TelemetryError> {
        let text = std::fs::read_to_string(path).map_err(|e| TelemetryError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        Self::parse(path, &text)
    }

    /// Reads a report's text.
    pub fn parse(path: &Path, text: &str) -> Result<CrashReport, TelemetryError> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(REPORT_HEADER) {
            return Err(TelemetryError::NotACrashReport(path.display().to_string()));
        }
        let mut message = Vec::new();
        let mut build_id = None;
        let mut session = None;
        let mut frames = Vec::new();
        let mut in_symbols = false;
        for line in lines {
            if in_symbols {
                let frame = line.trim();
                if !frame.is_empty() {
                    frames.push(frame.to_string());
                }
            } else if line.trim() == "symbols:" {
                in_symbols = true;
            } else if let Some(b) = line.strip_prefix("build: ") {
                build_id = BuildId::parse(b);
            } else if let Some(s) = line.strip_prefix("session: ") {
                session = s.trim().parse().ok().map(SessionId);
            } else {
                message.push(line);
            }
        }
        Ok(CrashReport {
            path: path.to_path_buf(),
            message: message.join("\n"),
            frames,
            build_id,
            session,
        })
    }

    /// The top frame, or an empty string.
    pub fn top_frame(&self) -> &str {
        self.frames.first().map(String::as_str).unwrap_or("")
    }
}

/// Finds every diagnostics crash report in `dir` (not recursive), oldest name first. Files that
/// are not reports are skipped. Reports without a build id get `build_id`, the build reading
/// them, which is the build whose crash folder this is.
pub fn find_reports(dir: &Path, build_id: BuildId) -> Result<Vec<CrashReport>, TelemetryError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(TelemetryError::Io {
                path: dir.display().to_string(),
                message: e.to_string(),
            })
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        if let Ok(mut report) = CrashReport::read(&path) {
            report.build_id.get_or_insert(build_id);
            out.push(report);
        }
    }
    Ok(out)
}

/// What a crash upload carries. Built from a local report; the dump itself (platform's) is not
/// read yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrashUpload {
    pub build_id: String,
    pub session: Option<u64>,
    pub gpu: String,
    pub message: String,
    pub frames: Vec<String>,
    pub recent_spans: Vec<String>,
}

impl CrashUpload {
    /// The upload for a report, with the GPU name and the recent span names the game kept.
    pub fn from_report(report: &CrashReport, gpu: &str, recent_spans: &[&str]) -> CrashUpload {
        let mut message = report.message.clone();
        if message.len() > MAX_MESSAGE {
            let mut cut = MAX_MESSAGE;
            while !message.is_char_boundary(cut) {
                cut -= 1;
            }
            message.truncate(cut);
        }
        let skip = recent_spans.len().saturating_sub(MAX_SPANS);
        CrashUpload {
            build_id: report.build_id.unwrap_or_default().to_string(),
            session: report.session.map(|s| s.0),
            gpu: gpu.to_string(),
            message,
            frames: report.frames.clone(),
            recent_spans: recent_spans[skip..].iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// A crash after the ingest side symbolicated it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolicatedCrash {
    pub upload: CrashUpload,
    /// The frames with addresses replaced by symbol names where the build's index has them.
    pub frames: Vec<String>,
    /// False when no symbols were published for the build.
    pub symbolicated: bool,
}

/// A stand-in for the symbol server: per build id, a sorted table of function start addresses
/// and names. A frame written as an address (`0x1a2b`) resolves to the function that contains
/// it, written `name+0xoffset`. Packaging publishes one table per shipped build.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SymbolIndex {
    builds: BTreeMap<BuildId, Vec<(u64, String)>>,
}

impl SymbolIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a build's table from text: one `<hex address> <name>` per line.
    pub fn add_build(&mut self, build: BuildId, table: &str) -> Result<(), TelemetryError> {
        let mut rows = Vec::new();
        for (n, line) in table.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (addr, name) = line.split_once(char::is_whitespace).ok_or_else(|| {
                TelemetryError::Symbols(format!("line {}: expected `<address> <name>`", n + 1))
            })?;
            let addr = parse_addr(addr)
                .ok_or_else(|| TelemetryError::Symbols(format!("line {}: bad address", n + 1)))?;
            rows.push((addr, name.trim().to_string()));
        }
        rows.sort_by_key(|r| r.0);
        self.builds.insert(build, rows);
        Ok(())
    }

    /// Whether symbols exist for a build.
    pub fn has(&self, build: BuildId) -> bool {
        self.builds.contains_key(&build)
    }

    /// Symbolicates an upload's frames.
    pub fn symbolicate(&self, upload: &CrashUpload) -> SymbolicatedCrash {
        let table = BuildId::parse(&upload.build_id).and_then(|b| self.builds.get(&b));
        let frames = upload
            .frames
            .iter()
            .map(|f| match (table, parse_addr(f)) {
                (Some(t), Some(addr)) => {
                    let i = t.partition_point(|(start, _)| *start <= addr);
                    match i.checked_sub(1).and_then(|i| t.get(i)) {
                        Some((start, name)) => format!("{name}+0x{:x}", addr - start),
                        None => f.clone(),
                    }
                }
                _ => f.clone(),
            })
            .collect();
        SymbolicatedCrash {
            upload: upload.clone(),
            frames,
            symbolicated: table.is_some(),
        }
    }
}

fn parse_addr(text: &str) -> Option<u64> {
    let t = text.trim();
    let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?;
    u64::from_str_radix(hex, 16).ok()
}

/// The share of sessions that did not crash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrashFree {
    pub sessions: u64,
    pub crashed: u64,
}

impl CrashFree {
    /// From the sessions that started and the sessions a returned crash report names. A crashed
    /// session with no start record still counts as a session.
    pub fn from_sessions(
        started: impl IntoIterator<Item = SessionId>,
        crashed: impl IntoIterator<Item = SessionId>,
    ) -> CrashFree {
        let mut sessions: BTreeSet<SessionId> = started.into_iter().collect();
        let crashed: BTreeSet<SessionId> = crashed.into_iter().collect();
        sessions.extend(crashed.iter().copied());
        CrashFree {
            sessions: sessions.len() as u64,
            crashed: crashed.len() as u64,
        }
    }

    /// From a closed playtest: the number of sessions played and the local reports the players
    /// returned (one report per crashed session).
    pub fn from_reports(sessions: u64, reports: &[CrashReport]) -> CrashFree {
        let crashed = reports.len() as u64;
        CrashFree {
            sessions: sessions.max(crashed),
            crashed,
        }
    }

    /// Crash-free sessions as a fraction, or `None` with no sessions.
    pub fn rate(&self) -> Option<f64> {
        (self.sessions > 0).then(|| 1.0 - self.crashed as f64 / self.sessions as f64)
    }

    /// Crash-free sessions as a percentage, or `None` with no sessions.
    pub fn percent(&self) -> Option<f64> {
        self.rate().map(|r| r * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbolication_resolves_addresses_by_build() {
        let mut index = SymbolIndex::new();
        index
            .add_build(
                BuildId(0xb1),
                "0x1000 euc_kernel::step\n0x2000 game::tick\n",
            )
            .unwrap();
        assert!(index.add_build(BuildId(2), "nonsense").is_err());
        let upload = CrashUpload {
            build_id: BuildId(0xb1).to_string(),
            session: None,
            gpu: "test".into(),
            message: "stopped".into(),
            frames: vec![
                "0x2010".into(),
                "0x1004".into(),
                "main".into(),
                "0x10".into(),
            ],
            recent_spans: vec![],
        };
        let s = index.symbolicate(&upload);
        assert!(s.symbolicated);
        assert_eq!(
            s.frames,
            ["game::tick+0x10", "euc_kernel::step+0x4", "main", "0x10"]
        );
        let other = CrashUpload {
            build_id: BuildId(0xb2).to_string(),
            ..upload
        };
        let s = index.symbolicate(&other);
        assert!(!s.symbolicated);
        assert_eq!(s.frames[0], "0x2010");
    }

    #[test]
    fn crash_free_counts_sessions() {
        let cf = CrashFree::from_sessions(
            (1..=200).map(SessionId),
            [SessionId(3), SessionId(3), SessionId(500)],
        );
        assert_eq!(
            cf,
            CrashFree {
                sessions: 201,
                crashed: 2
            }
        );
        assert!((cf.percent().unwrap() - (199.0 / 201.0 * 100.0)).abs() < 1e-9);
        assert_eq!(CrashFree::default().rate(), None);
    }
}
