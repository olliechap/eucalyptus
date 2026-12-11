//! The one crash report format: a JSON [`CrashReport`] in a folder per session,
//! `<base>/crashes/<session>/report.json`. Diagnostics writes it; telemetry and the studio read
//! it with [`CrashReport::read`] and [`by_session`]. Nothing else writes or parses crash files.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use web_time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::symbols::CrashModule;
use crate::LogRecord;

/// What ended the process, or for [`CrashKind::Hang`], what was reported without ending it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrashKind {
    Panic,
    /// A POSIX signal number.
    Signal(i32),
    /// A Windows exception code.
    Exception(u32),
    Hang,
    /// The GPU device was lost; the RHI's `rhi.gpu_crash` attachment says where.
    DeviceLost,
}

/// Structured data a module adds to a report, as JSON text under a dotted name
/// (`rhi.gpu_crash`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashAttachment {
    pub name: String,
    pub json: String,
}

/// One crash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrashReport {
    /// The release that crashed: packaging's release id from the installed manifest (32 hex
    /// digits, PKG-14), or `dev` for a run with no installed manifest, whose binary the
    /// modules' GNU build-ids name. Older reports hold 16 digits.
    pub build_id: String,
    pub session: String,
    pub kind: CrashKind,
    pub message: String,
    pub thread: String,
    /// Innermost first: symbol names, or addresses (`0x...`) to symbolicate.
    pub frames: Vec<String>,
    /// The last log lines before the crash.
    pub tail: Vec<LogRecord>,
    pub time_unix_ms: u64,
    /// The loaded images the frames can fall in (TELE-06): the executable, where the platform's
    /// hook can read it. Empty in reports from other platforms and from older builds, whose
    /// frames then cannot be symbolicated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<CrashModule>,
    /// Modules' structured data; absent from reports that have none, and from older ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<CrashAttachment>,
}

/// The build id and session this process writes into its reports.
static IDENTITY: Mutex<Option<(String, String)>> = Mutex::new(None);

pub(crate) fn identity() -> (String, String) {
    let mut identity = IDENTITY.lock().unwrap_or_else(|p| p.into_inner());
    identity
        .get_or_insert_with(|| {
            // No compile-time stamp (PKG-14): a packaged game sets its release id at start.
            let build = DEV_RELEASE.to_string();
            // A number unlikely to repeat: the start time mixed with the process id.
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            // A page has no process id (`std::process::id` panics on wasm32), so there it is 0
            // (RHI-34: a page's device loss writes a report).
            let pid = if cfg!(target_arch = "wasm32") {
                0
            } else {
                std::process::id()
            };
            let session = euc_math::mix64(nanos ^ (u64::from(pid) << 32));
            (build, session.to_string())
        })
        .clone()
}

/// The release id of a run with no installed manifest (a development build): its binary is
/// named by the GNU build-ids in a report's modules instead.
pub const DEV_RELEASE: &str = "dev";

/// Sets the release id and session this process's reports carry, replacing the defaults:
/// [`DEV_RELEASE`] and a number from the start time and process id. The release id is the
/// installed manifest's (`euc_package::installed_release`, PKG-14); a game with telemetry
/// passes its session id.
pub fn set_crash_identity(build_id: impl Into<String>, session: impl Into<String>) {
    *IDENTITY.lock().unwrap_or_else(|p| p.into_inner()) = Some((build_id.into(), session.into()));
}

/// Sets only the release id this process's reports carry, keeping the session (PKG-14).
pub fn set_release_id(release: impl Into<String>) {
    let session = identity().1;
    set_crash_identity(release, session);
}

/// The release id this process reports: what [`set_release_id`] or [`set_crash_identity`]
/// set, or [`DEV_RELEASE`]. Every module that names the running build reads it here, so
/// diagnostics, telemetry and agent tools agree (PKG-14).
pub fn release_id() -> String {
    identity().0
}

/// This process's crash folder under `base`: `<base>/crashes/<session>/`.
pub fn crash_dir(base: &Path) -> PathBuf {
    base.join("crashes").join(identity().1)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl CrashReport {
    /// A report from this process and thread, now, with no log tail.
    pub fn new(kind: CrashKind, message: impl Into<String>, frames: Vec<String>) -> Self {
        let (build_id, session) = identity();
        Self {
            build_id,
            session,
            kind,
            message: message.into(),
            thread: std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string(),
            frames,
            tail: Vec::new(),
            time_unix_ms: now_unix_ms(),
            modules: Vec::new(),
            attachments: Vec::new(),
        }
    }

    /// Adds `json` under `name`.
    pub fn with_attachment(mut self, name: impl Into<String>, json: impl Into<String>) -> Self {
        self.attachments.push(CrashAttachment {
            name: name.into(),
            json: json.into(),
        });
        self
    }

    /// The attachment called `name`, if the report has one.
    pub fn attachment(&self, name: &str) -> Option<&str> {
        self.attachments
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.json.as_str())
    }

    /// Writes the report into `dir` as `report.json`, or `report-2.json` and on when a report
    /// is already there, and returns its path.
    pub fn write(&self, dir: &Path) -> io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let mut n = 1;
        loop {
            let name = if n == 1 {
                "report.json".to_string()
            } else {
                format!("report-{n}.json")
            };
            let path = dir.join(name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => {
                    use std::io::Write;
                    let mut file = file;
                    file.write_all(json.as_bytes())?;
                    return Ok(path);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e),
            }
        }
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

/// Every report under `dir` (a `crashes` folder: one folder per session, or reports directly
/// in it), with its path, oldest first. Files that are not reports are skipped.
pub fn find_crash_reports(dir: &Path) -> io::Result<Vec<(PathBuf, CrashReport)>> {
    let mut paths = Vec::new();
    for entry in read_dir(dir)? {
        if entry.is_dir() {
            paths.extend(read_dir(&entry)?.into_iter().filter(|p| p.is_file()));
        } else {
            paths.push(entry);
        }
    }
    let mut out: Vec<(PathBuf, CrashReport)> = paths
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| CrashReport::read(&p).ok().map(|r| (p, r)))
        .collect();
    out.sort_by(|a, b| (a.1.time_unix_ms, &a.0).cmp(&(b.1.time_unix_ms, &b.0)));
    Ok(out)
}

fn read_dir(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            let mut paths: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            paths.sort();
            Ok(paths)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The reports under `dir` grouped by the session they name, sessions in order, each one's
/// reports oldest first.
pub fn by_session(dir: &Path) -> io::Result<Vec<(String, Vec<CrashReport>)>> {
    let mut sessions: BTreeMap<String, Vec<CrashReport>> = BTreeMap::new();
    for (_, report) in find_crash_reports(dir)? {
        sessions
            .entry(report.session.clone())
            .or_default()
            .push(report);
    }
    Ok(sessions.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LogLevel;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc_diag_crash_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn report(session: &str, time_unix_ms: u64) -> CrashReport {
        CrashReport {
            build_id: "00000000000000b1".into(),
            session: session.into(),
            kind: CrashKind::Signal(11),
            message: "boom".into(),
            thread: "euc-worker-0".into(),
            frames: vec!["0x2010".into(), "main".into()],
            tail: vec![LogRecord {
                level: LogLevel::Warn,
                message: "low memory".into(),
            }],
            time_unix_ms,
            modules: Vec::new(),
            attachments: Vec::new(),
        }
    }

    #[test]
    fn attachments_round_trip_and_old_reports_still_read() {
        let dir = temp("attachments");
        let mut lost = report("8", 2_000).with_attachment("rhi.gpu_crash", r#"{"frame":3}"#);
        lost.kind = CrashKind::DeviceLost;
        let path = lost.write(&dir).unwrap();
        let read = CrashReport::read(&path).unwrap();
        assert_eq!(read, lost);
        assert_eq!(read.attachment("rhi.gpu_crash"), Some(r#"{"frame":3}"#));
        assert_eq!(read.attachment("other"), None);
        // A report with no attachments writes no field, and one written before the field
        // existed reads with none.
        let plain = serde_json::to_string(&report("8", 3_000)).unwrap();
        assert!(!plain.contains("attachments"), "{plain}");
        let old: CrashReport = serde_json::from_str(&plain).unwrap();
        assert!(old.attachments.is_empty());
    }

    #[test]
    fn crash_report_round_trip() {
        let dir = temp("round_trip");
        let report = report("7", 1_000);
        let path = report.write(&dir).unwrap();
        assert_eq!(path, dir.join("report.json"));
        assert_eq!(CrashReport::read(&path).unwrap(), report);
        assert_eq!(report.write(&dir).unwrap(), dir.join("report-2.json"));
        std::fs::write(dir.join("notes.json"), "{}").unwrap();
        assert!(CrashReport::read(&dir.join("notes.json")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn by_session_groups_reports() {
        let base = temp("by_session");
        let crashes = base.join("crashes");
        report("2", 30).write(&crashes.join("2")).unwrap();
        report("1", 20).write(&crashes.join("1")).unwrap();
        report("1", 10).write(&crashes.join("1")).unwrap();
        std::fs::write(crashes.join("1").join("notes.txt"), "not a report").unwrap();
        let grouped = by_session(&crashes).unwrap();
        let shape: Vec<(String, Vec<u64>)> = grouped
            .iter()
            .map(|(s, r)| (s.clone(), r.iter().map(|r| r.time_unix_ms).collect()))
            .collect();
        assert_eq!(shape, [("1".into(), vec![10, 20]), ("2".into(), vec![30])]);
        assert!(by_session(&base.join("none")).unwrap().is_empty());

        set_crash_identity("00000000000000b2", "42");
        assert_eq!(crash_dir(&base), crashes.join("42"));
        let written = CrashReport::new(CrashKind::Panic, "stopped", vec![]);
        assert_eq!(
            (written.build_id.as_str(), written.session.as_str()),
            ("00000000000000b2", "42")
        );
        let _ = std::fs::remove_dir_all(base);
    }
}
