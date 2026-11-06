//! Crash reports: finding the local reports diagnostics writes, the upload record, a
//! symbolication stub keyed by build id, and the crash-free session figure.
//!
//! Diagnostics owns the one crash format (`euc_diagnostics::CrashReport`, JSON in a folder per
//! session) and its reader; this module only maps a report to an upload. The build id and
//! session come from the report.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_diagnostics::CrashReport;
use serde::{Deserialize, Serialize};

use crate::event::{looks_personal_value, BuildId, SessionId};
use crate::TelemetryError;

/// The longest message an upload carries, in bytes.
pub const MAX_MESSAGE: usize = 1024;
/// The recent span names an upload carries at most.
pub const MAX_SPANS: usize = 50;

/// Finds every crash report under `dir` (a `crashes` folder, one folder per session), oldest
/// first, with its path. Files that are not reports are skipped.
pub fn find_reports(dir: &Path) -> Result<Vec<(PathBuf, CrashReport)>, TelemetryError> {
    euc_diagnostics::find_crash_reports(dir).map_err(|e| TelemetryError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })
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
            build_id: report.build_id.clone(),
            session: report.session.parse().ok(),
            gpu: gpu.to_string(),
            message,
            frames: report.frames.clone(),
            recent_spans: recent_spans[skip..].iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl CrashUpload {
    /// The minimal upload sent before the player chooses (TELE-14): the build id, the GPU name,
    /// the frames and the recent span names, with no message (the panic note is free text) and
    /// no session (it joins to the session's events). A frame or span name that looks personal
    /// ([`looks_personal_value`]) is dropped. There is never an account id.
    pub fn minimal(report: &CrashReport, gpu: &str, recent_spans: &[&str]) -> CrashUpload {
        let mut upload = CrashUpload::from_report(report, gpu, recent_spans);
        upload.message.clear();
        upload.session = None;
        upload.frames.retain(|f| !looks_personal_value(f));
        upload.recent_spans.retain(|s| !looks_personal_value(s));
        upload
    }

    /// Whether this is a minimal upload: no message, no session, and no frame or span name that
    /// looks personal. Ingest refuses an `unasked` crash that is not one (400).
    pub fn is_minimal(&self) -> bool {
        self.message.is_empty()
            && self.session.is_none()
            && !self
                .frames
                .iter()
                .chain(&self.recent_spans)
                .any(|s| looks_personal_value(s))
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
    fn fixture_report_found_with_build_id() {
        let dir = std::env::temp_dir().join(format!("euc_tele_fixture_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut report = CrashReport::new(
            euc_diagnostics::CrashKind::Exception(0xc000_0005),
            "access violation",
            vec!["0x1004".into()],
        );
        report.build_id = BuildId(0xb1).to_string();
        report.session = "12".into();
        let path = report.write(&dir.join("12")).unwrap();
        let found = find_reports(&dir).unwrap();
        assert_eq!(found, [(path, report.clone())]);
        let upload = CrashUpload::from_report(&found[0].1, "gpu", &[]);
        assert_eq!(BuildId::parse(&upload.build_id), Some(BuildId(0xb1)));
        assert_eq!(upload.session, Some(12));
        assert_eq!(upload.frames, ["0x1004"]);
        let _ = std::fs::remove_dir_all(dir);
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
