//! Capture sessions (DIAG-07): a stretch of frames written into one folder that tools, the
//! studio and the gate runner can list.
//!
//! [`CaptureSession::start`] marks where the stretch begins in the profiler's events and the
//! log; [`CaptureSession::sample`] adds one row of metrics a frame; [`CaptureSession::stop`]
//! writes `<root>/<started unix ms>-<label>/` with [`CAPTURE_TRACE`], [`CAPTURE_METRICS`],
//! [`CAPTURE_LOG`], [`CAPTURE_BREACHES`] and the manifest [`CAPTURE_MANIFEST`] last, all into a
//! partial folder that is renamed into place, so a listing never sees half a capture. Then the
//! root is pruned to [`CaptureSettings::keep`] captures.
//!
//! Every part is bounded and keeps its newest data: rows ([`CaptureSettings::max_frames`]),
//! log lines ([`CaptureSettings::log_lines`]), breaches ([`MAX_CAPTURE_BREACHES`]) and one
//! capture's bytes on disk ([`CaptureSettings::max_bytes`]). The manifest names files by name
//! only; the log tail writes `<redacted>` for fields whose name says they hold a secret or
//! personal data ([`PRIVATE_FIELD_PARTS`], [`PRIVATE_FIELD_WORDS`] and
//! [`PRIVATE_FIELD_PREFIXES`], which a game extends with
//! [`CaptureSession::with_private_fields`]), replaces each IP address and email address found
//! by its shape inside any other field's value with `<redacted>` (DIAG-13), and writes `~` for
//! the user's home folder. Only fields are redacted, never message text: secrets and personal
//! data go in fields.
//!
//! With no session nothing is sampled, kept or written. One capture runs at a time per
//! process; [`capture_active`] is the flag.

use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::{
    log_capture, BudgetMonitor, BudgetStatus, CapturedRecord, LogCapture, LogLevel, MetricKey,
    MetricKind, MetricRegistry, Metrics, TracyProfiler,
};

/// Where captures go when it is set: the gate runner points it into its run folder.
pub const CAPTURE_DIR_ENV: &str = "EUC_DIAG_CAPTURE_DIR";
/// The manifest's schema version.
pub const CAPTURE_SCHEMA: u32 = 1;
pub const CAPTURE_MANIFEST: &str = "capture.json";
pub const CAPTURE_TRACE: &str = "trace.json";
pub const CAPTURE_METRICS: &str = "metrics.csv";
pub const CAPTURE_LOG: &str = "log.txt";
pub const CAPTURE_BREACHES: &str = "breaches.json";
/// Breaches one capture keeps, newest first kept.
pub const MAX_CAPTURE_BREACHES: usize = 1024;

/// `diag.capture_keep`: captures kept in a root.
pub const CAPTURE_KEEP_KEY: &str = "diag.capture_keep";
/// `diag.capture_max_frames`: metric rows one capture holds.
pub const CAPTURE_MAX_FRAMES_KEY: &str = "diag.capture_max_frames";
/// `diag.capture_max_mb`: one capture's bytes on disk, in MiB.
pub const CAPTURE_MAX_MB_KEY: &str = "diag.capture_max_mb";
/// `diag.capture_log_lines`: log lines one capture keeps.
pub const CAPTURE_LOG_LINES_KEY: &str = "diag.capture_log_lines";

/// Bytes held back for the manifest when the other files share the budget.
const MANIFEST_RESERVE: u64 = 4096;
/// The longest label kept in a folder name.
const MAX_LABEL: usize = 64;
/// A partial folder older than this, in milliseconds, was left by a writer that stopped.
const STALE_PARTIAL_MS: u64 = 60 * 60 * 1000;
const PARTIAL_PREFIX: &str = ".partial-";

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether a capture is running in this process: one relaxed load, for hot code that would
/// only do work for a capture.
pub fn capture_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The folder captures go in: [`CAPTURE_DIR_ENV`] when it is set and not empty, else
/// `<base>/captures`.
pub fn capture_root(base: &Path) -> PathBuf {
    match std::env::var_os(CAPTURE_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => base.join("captures"),
    }
}

/// How much a capture keeps (`diag.capture_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureSettings {
    /// Captures kept in a root; the oldest go after each stop.
    pub keep: u32,
    /// Metric rows held, the newest kept.
    pub max_frames: u32,
    /// One capture's bytes on disk.
    pub max_bytes: u64,
    /// Log lines kept, the newest.
    pub log_lines: u32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            keep: 20,
            max_frames: 3600,
            max_bytes: 64 * MIB,
            log_lines: 2000,
        }
    }
}

const MIB: u64 = 1024 * 1024;

impl CaptureSettings {
    /// Reads the four `diag.capture_*` keys through `lookup`. A value out of the setting's range
    /// is clamped into it; a missing or malformed one keeps the default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let read = |key: &str, min: u64, max: u64, default: u64| -> u64 {
            lookup(key)
                .as_ref()
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map_or(default, |v| (v.round().max(0.0) as u64).clamp(min, max))
        };
        let d = Self::default();
        Self {
            keep: read(CAPTURE_KEEP_KEY, 1, 1000, u64::from(d.keep)) as u32,
            max_frames: read(CAPTURE_MAX_FRAMES_KEY, 1, 216_000, u64::from(d.max_frames)) as u32,
            max_bytes: read(CAPTURE_MAX_MB_KEY, 1, 4096, d.max_bytes / MIB) * MIB,
            log_lines: read(CAPTURE_LOG_LINES_KEY, 0, 20_000, u64::from(d.log_lines)) as u32,
        }
    }
}

/// Why a capture could not start or be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// Another capture is running in this process.
    Busy,
    Io(String),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CaptureError::Busy => f.write_str("capture already active"),
            CaptureError::Io(why) => write!(f, "io: {why}"),
        }
    }
}

impl std::error::Error for CaptureError {}

impl From<io::Error> for CaptureError {
    fn from(err: io::Error) -> Self {
        CaptureError::Io(err.to_string())
    }
}

/// One budget monitor that was over, in [`CAPTURE_BREACHES`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptureBreach {
    pub frame: u64,
    pub name: String,
    pub value: f64,
    pub limit: f64,
}

/// A capture's manifest, [`CAPTURE_MANIFEST`]: what is in the folder and what was cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptureInfo {
    pub schema: u32,
    /// The folder's name.
    pub id: String,
    pub label: String,
    /// The crash identity's build id and session.
    pub build_id: String,
    pub session: String,
    pub started_unix_ms: u64,
    pub stopped_unix_ms: u64,
    /// The first and last sampled frames, 0 when none was.
    pub first_frame: u64,
    pub last_frame: u64,
    /// Frames sampled, including rows later dropped.
    pub frames: u64,
    /// Each file by name, with its bytes.
    pub files: Vec<CaptureFile>,
    pub trace_events: u64,
    pub trace_dropped: u64,
    pub metric_columns: u64,
    pub metric_rows: u64,
    pub rows_dropped: u64,
    pub log_lines: u64,
    pub log_dropped: u64,
    pub breaches: u64,
    pub breaches_dropped: u64,
    /// The folder it was read from; not in the file.
    #[serde(skip)]
    pub dir: PathBuf,
}

/// One file of a capture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureFile {
    pub name: String,
    pub bytes: u64,
}

impl CaptureInfo {
    /// Reads the manifest in `dir`. A newer schema than this build's is refused.
    pub fn read(dir: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(dir.join(CAPTURE_MANIFEST))?;
        let mut info: Self = serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if info.schema > CAPTURE_SCHEMA {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "capture schema {} is newer than {CAPTURE_SCHEMA}",
                    info.schema
                ),
            ));
        }
        info.dir = dir.to_path_buf();
        Ok(info)
    }

    /// The path of the file called `name` in this capture.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

/// The captures in `root`, newest first. Folders without a readable manifest, and partial
/// ones, are skipped; a root that does not exist has none.
pub fn list_captures(root: &Path) -> io::Result<Vec<CaptureInfo>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut out = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        if hidden || !path.is_dir() {
            continue;
        }
        if let Ok(info) = CaptureInfo::read(&path) {
            out.push(info);
        }
    }
    out.sort_by(|a, b| (b.started_unix_ms, &b.id).cmp(&(a.started_unix_ms, &a.id)));
    Ok(out)
}

/// Removes the oldest captures in `root` past `keep` (at least one is kept), and partial
/// folders a writer left more than an hour ago. Folders that are not captures are left alone.
/// Returns the names removed.
pub fn prune_captures(root: &Path, keep: u32) -> io::Result<Vec<String>> {
    let mut removed = Vec::new();
    let now = now_unix_ms();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix(PARTIAL_PREFIX) else {
                continue;
            };
            let stopped: Option<u64> = rest.split('-').next().and_then(|ms| ms.parse().ok());
            if stopped.is_some_and(|ms| now.saturating_sub(ms) > STALE_PARTIAL_MS) {
                std::fs::remove_dir_all(entry.path())?;
                removed.push(name);
            }
        }
    }
    let captures = list_captures(root)?;
    for old in captures.iter().skip(keep.max(1) as usize) {
        std::fs::remove_dir_all(&old.dir)?;
        removed.push(old.id.clone());
    }
    Ok(removed)
}

/// One metric column: the registry's description and its interned key.
struct Column {
    name: &'static str,
    kind: MetricKind,
    key: Option<MetricKey>,
}

/// A capture in progress. Hold it, call [`CaptureSession::sample`] once a frame, then
/// [`CaptureSession::stop`]. Dropping it without stopping writes nothing.
pub struct CaptureSession {
    root: PathBuf,
    label: String,
    settings: CaptureSettings,
    started_unix_ms: u64,
    profiler: Option<(Arc<TracyProfiler>, usize)>,
    log: Option<(&'static LogCapture, u64)>,
    /// In the order they were first seen; written sorted by name.
    columns: Vec<Column>,
    /// The registry's length when the columns were last read.
    registry_len: usize,
    /// Each sampled frame's values, one per column seen by then; NaN is not measured.
    rows: VecDeque<(u64, Vec<f64>)>,
    rows_dropped: u64,
    frames: u64,
    first_frame: Option<u64>,
    last_frame: u64,
    breaches: VecDeque<CaptureBreach>,
    breaches_dropped: u64,
    /// The game's own private name parts, lower case, matched anywhere in a field's name.
    private_fields: Vec<String>,
}

impl CaptureSession {
    /// Starts a capture that will be written under `root`, which is made now. The log tail is
    /// the process-wide [`log_capture`] unless [`CaptureSession::with_log`] gives another;
    /// there is no trace until [`CaptureSession::with_profiler`] gives one.
    pub fn start(
        root: &Path,
        label: &str,
        settings: CaptureSettings,
    ) -> Result<Self, CaptureError> {
        if ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return Err(CaptureError::Busy);
        }
        if let Err(err) = std::fs::create_dir_all(root) {
            ACTIVE.store(false, Ordering::Release);
            return Err(err.into());
        }
        let log = log_capture();
        Ok(Self {
            root: root.to_path_buf(),
            label: clean_label(label),
            settings,
            started_unix_ms: now_unix_ms(),
            profiler: None,
            log: Some((log, log.last_seq())),
            columns: Vec::new(),
            registry_len: 0,
            rows: VecDeque::new(),
            rows_dropped: 0,
            frames: 0,
            first_frame: None,
            last_frame: 0,
            breaches: VecDeque::new(),
            breaches_dropped: 0,
            private_fields: Vec::new(),
        })
    }

    /// Takes the trace from `profiler`'s events recorded from now on.
    pub fn with_profiler(mut self, profiler: Arc<TracyProfiler>) -> Self {
        let mark = profiler.trace_mark();
        self.profiler = Some((profiler, mark));
        self
    }

    /// Also redacts fields whose name contains any of `parts` (case does not matter), on top of
    /// the engine's lists: a game's own private names, such as its store's account ids. An
    /// empty part is ignored.
    pub fn with_private_fields<S: AsRef<str>>(
        mut self,
        parts: impl IntoIterator<Item = S>,
    ) -> Self {
        self.private_fields.extend(
            parts
                .into_iter()
                .map(|p| p.as_ref().to_ascii_lowercase())
                .filter(|p| !p.is_empty()),
        );
        self
    }

    /// Takes the log tail from `log`'s records from now on.
    pub fn with_log(mut self, log: &'static LogCapture) -> Self {
        self.log = Some((log, log.last_seq()));
        self
    }

    /// Adds one row: every registered metric's value now. Call it once a frame, after the
    /// frame's metrics are merged and published.
    pub fn sample(&mut self, frame: u64, registry: &MetricRegistry, metrics: &Metrics) {
        if registry.len() != self.registry_len {
            self.registry_len = registry.len();
            for desc in registry.list("") {
                if !self.columns.iter().any(|c| c.name == desc.name) {
                    self.columns.push(Column {
                        name: desc.name,
                        kind: desc.kind,
                        key: registry.key(desc.name),
                    });
                }
            }
        }
        let row = self
            .columns
            .iter()
            .map(|column| {
                let recorded = column.key.map(|key| metrics.recorded(key));
                match column.kind {
                    MetricKind::Counter => {
                        metrics.get(column.name) as f64
                            + recorded.filter(|r| r.count > 0).map_or(0.0, |r| r.sum)
                    }
                    MetricKind::Gauge if metrics.has_gauge(column.name) => {
                        metrics.gauge(column.name) as f64
                    }
                    MetricKind::Gauge => f64::NAN,
                    MetricKind::Histogram => recorded.map_or(0.0, |r| r.count as f64),
                }
            })
            .collect();
        if self.rows.len() >= self.settings.max_frames.max(1) as usize {
            self.rows.pop_front();
            self.rows_dropped += 1;
        }
        self.rows.push_back((frame, row));
        self.frames += 1;
        self.first_frame.get_or_insert(frame);
        self.last_frame = frame;
    }

    /// Notes `monitor` as a breach at `frame` when it is over its limit.
    pub fn breach(&mut self, frame: u64, monitor: &BudgetMonitor) {
        if monitor.status() != BudgetStatus::Over {
            return;
        }
        if self.breaches.len() >= MAX_CAPTURE_BREACHES {
            self.breaches.pop_front();
            self.breaches_dropped += 1;
        }
        self.breaches.push_back(CaptureBreach {
            frame,
            name: monitor.name.to_string(),
            value: monitor.value,
            limit: monitor.limit,
        });
    }

    /// Frames sampled so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Writes the capture's folder, prunes the root to [`CaptureSettings::keep`], and returns
    /// the manifest with the folder it is in.
    pub fn stop(self) -> Result<CaptureInfo, CaptureError> {
        let stopped_unix_ms = now_unix_ms();
        let mut budget = self.settings.max_bytes.saturating_sub(MANIFEST_RESERVE);

        let breaches: Vec<&CaptureBreach> = self.breaches.iter().collect();
        let breaches_json = serde_json::to_string_pretty(&breaches).map_err(io::Error::other)?;
        budget = budget.saturating_sub(breaches_json.len() as u64);

        let (log_text, log_lines, log_dropped) = self.log_tail(budget);
        budget = budget.saturating_sub(log_text.len() as u64);

        let (csv, metric_rows, csv_dropped) = self.metrics_csv(budget / 2);
        budget = budget.saturating_sub(csv.len() as u64);

        let (trace, trace_events, trace_dropped) = match &self.profiler {
            Some((profiler, mark)) => profiler.trace_json_since(*mark, budget),
            None => (crate::kernel::empty_trace_json(), 0, 0),
        };

        let (build_id, session) = crate::crash::identity();
        let base_id = format!("{}-{}", self.started_unix_ms, self.label);
        let mut id = base_id.clone();
        let mut n = 2;
        while self.root.join(&id).exists() {
            id = format!("{base_id}-{n}");
            n += 1;
        }
        let parts = [
            (CAPTURE_TRACE, trace.as_bytes()),
            (CAPTURE_METRICS, csv.as_bytes()),
            (CAPTURE_LOG, log_text.as_bytes()),
            (CAPTURE_BREACHES, breaches_json.as_bytes()),
        ];
        let mut info = CaptureInfo {
            schema: CAPTURE_SCHEMA,
            id: id.clone(),
            label: self.label.clone(),
            build_id,
            session,
            started_unix_ms: self.started_unix_ms,
            stopped_unix_ms,
            first_frame: self.first_frame.unwrap_or(0),
            last_frame: self.last_frame,
            frames: self.frames,
            files: parts
                .iter()
                .map(|(name, bytes)| CaptureFile {
                    name: (*name).to_string(),
                    bytes: bytes.len() as u64,
                })
                .collect(),
            trace_events,
            trace_dropped,
            metric_columns: self.columns.len() as u64,
            metric_rows,
            rows_dropped: self.rows_dropped + csv_dropped,
            log_lines,
            log_dropped,
            breaches: self.breaches.len() as u64,
            breaches_dropped: self.breaches_dropped,
            dir: PathBuf::new(),
        };
        let partial = self
            .root
            .join(format!("{PARTIAL_PREFIX}{stopped_unix_ms}-{id}"));
        let written = (|| -> io::Result<()> {
            std::fs::create_dir_all(&partial)?;
            for (name, bytes) in parts {
                std::fs::write(partial.join(name), bytes)?;
            }
            let manifest = serde_json::to_string_pretty(&info).map_err(io::Error::other)?;
            std::fs::write(partial.join(CAPTURE_MANIFEST), manifest)?;
            std::fs::rename(&partial, self.root.join(&id))
        })();
        if let Err(err) = written {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(err.into());
        }
        info.dir = self.root.join(&id);
        prune_captures(&self.root, self.settings.keep)?;
        Ok(info)
    }

    /// The log records since the start, newest kept within the line count and `max_bytes`:
    /// the text, the lines written and the lines left out.
    fn log_tail(&self, max_bytes: u64) -> (String, u64, u64) {
        let Some((log, seq)) = self.log else {
            return (String::new(), 0, 0);
        };
        let records = log.since(seq);
        let home = home_dir();
        let mut kept: Vec<String> = Vec::new();
        let mut bytes = 0u64;
        for record in records.iter().rev().take(self.settings.log_lines as usize) {
            let line = log_line(record, home.as_deref(), &self.private_fields);
            let cost = line.len() as u64 + 1;
            if bytes + cost > max_bytes {
                break;
            }
            bytes += cost;
            kept.push(line);
        }
        let written = kept.len() as u64;
        kept.reverse();
        let mut text = String::new();
        for line in kept {
            text.push_str(&line);
            text.push('\n');
        }
        (text, written, records.len() as u64 - written)
    }

    /// The CSV within `max_bytes` (the header always), newest rows kept: the text, the rows
    /// written and the rows left out.
    fn metrics_csv(&self, max_bytes: u64) -> (String, u64, u64) {
        let mut order: Vec<usize> = (0..self.columns.len()).collect();
        order.sort_by_key(|&i| self.columns[i].name);
        let mut header = String::from("frame");
        for &i in &order {
            header.push(',');
            header.push_str(self.columns[i].name);
        }
        header.push('\n');
        let mut budget = max_bytes.saturating_sub(header.len() as u64);
        let mut lines: Vec<String> = Vec::new();
        for (frame, row) in self.rows.iter().rev() {
            let mut line = frame.to_string();
            for &i in &order {
                line.push(',');
                if let Some(value) = row.get(i).filter(|v| !v.is_nan()) {
                    line.push_str(&number(*value));
                }
            }
            line.push('\n');
            if line.len() as u64 > budget {
                break;
            }
            budget -= line.len() as u64;
            lines.push(line);
        }
        let written = lines.len() as u64;
        let dropped = self.rows.len() as u64 - written;
        lines.reverse();
        header.extend(lines);
        (header, written, dropped)
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A label fit for a folder name: lower case `a-z 0-9 - _`, others as `-`, at most 64
/// characters, `capture` when empty.
fn clean_label(label: &str) -> String {
    let cleaned: String = label
        .chars()
        .take(MAX_LABEL)
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "capture".into()
    } else {
        cleaned
    }
}

/// A value as the CSV writes it: whole numbers without a fraction.
fn number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The user's home folder, when the environment names one that is more than a root: what a
/// capture's log and [`redact_text`] write as `~` on this device.
pub fn home_dir() -> Option<String> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|home| home.trim_end_matches(['/', '\\']).to_string())
        .find(|home| home.len() > 1)
}

/// Field-name parts that mark a secret or personal data wherever they appear in the name, case
/// aside (DIAG-07, widened by DIAG-12): `username`, `user_email`, `ipaddr`, `clientIPv4`,
/// `session_id` and `private_key_path` all match.
pub const PRIVATE_FIELD_PARTS: &[&str] = &[
    "token",
    "secret",
    "passw",
    "credential",
    "auth",
    "cookie",
    "apikey",
    "jwt",
    "bearer",
    "ipv4",
    "ipv6",
    "email",
    "user",
    "account",
    "addr",
    "session",
    "ticket",
    "phone",
    "private",
    "signature",
];

/// Field-name words that mark a secret or personal data only as a whole word, since they occur
/// inside ordinary names (`keyframes`, `ship`). Words split at `_ . -` and other punctuation and
/// at camelCase boundaries: `api_key`, `peer_ip`, `clientIp`, `peerIP`, `accessKey` and
/// `keyId` match. (`ipv4` and `ipv6` are parts, since `IPv4` splits as `i pv4`.)
pub const PRIVATE_FIELD_WORDS: &[&str] = &["key", "ip"];

/// Platform id prefixes: a word of the field name that starts with one holds a player's id on
/// that platform (`steam_id`, `xuid`, `player_steam_id`, `ownerXuid`).
pub const PRIVATE_FIELD_PREFIXES: &[&str] = &[
    "steam", "epic", "psn", "xbl", "xbox", "xuid", "gog", "nintendo", "discord", "oculus",
];

/// The words of a field name, lower case: split at every character that is not a letter or
/// digit, and before an upper-case letter that follows a lower-case letter or digit or that
/// starts a word after an acronym (`peerIP` is `peer ip`, `IPAddr` is `ip addr`).
fn name_words(name: &str) -> impl Iterator<Item = String> + '_ {
    let chars: Vec<char> = name.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        if c.is_uppercase() && !word.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                words.push(std::mem::take(&mut word));
            }
        }
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words.into_iter()
}

/// Whether a field's value is written as `<redacted>`: its name says it holds a secret, or
/// personal data the spec keeps out of logs. `extra` is the game's own parts, lower case,
/// matched anywhere.
fn is_private_field(name: &str, extra: &[String]) -> bool {
    let lower = name.to_lowercase();
    PRIVATE_FIELD_PARTS.iter().any(|part| lower.contains(part))
        || extra.iter().any(|part| lower.contains(part.as_str()))
        || name_words(name).any(|word| {
            // A digit suffix is still the word: `ip2`, `key2`.
            PRIVATE_FIELD_WORDS.contains(&word.trim_end_matches(|c: char| c.is_ascii_digit()))
                || PRIVATE_FIELD_PREFIXES
                    .iter()
                    .any(|prefix| word.starts_with(prefix))
        })
}

/// Whether a value names a private member: an identifier or a quoted string followed by `:` or
/// `=` (not `::` or `==`) whose name [`is_private_field`]. That is the shape of a
/// Debug-formatted struct or map (`Req { token: "…" }`, `{"email": …}`) and of `key=value`
/// text, so a field logged as `?request` does not carry its private members out (DIAG-12).
fn value_names_private(value: &str, extra: &[String]) -> bool {
    let b = value.as_bytes();
    let is_ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    // A key's separator at `j`: one `:` or `=`, not doubled, after optional spaces, tabs and
    // closing quotes, escaped or not (`"token":`, `\"token\":`).
    let separated = |mut j: usize| {
        while j < b.len() && matches!(b[j], b' ' | b'\t' | b'"' | b'\\') {
            j += 1;
        }
        j < b.len()
            && (b[j] == b':' || b[j] == b'=')
            && b.get(j + 1) != Some(&b[j])
            && (j == 0 || b[j - 1] != b[j])
    };
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' {
            let mut k = i + 1;
            while k < b.len() && b[k] != b'"' {
                k += if b[k] == b'\\' { 2 } else { 1 };
            }
            let end = k.min(b.len());
            if k < b.len() && separated(k + 1) && is_private_field(&value[i + 1..end], extra) {
                return true;
            }
            // A string's text is scanned too: it may hold JSON or `key=value` text.
            i += 1;
        } else if (c.is_ascii_alphabetic() || c == b'_') && (i == 0 || !is_ident(b[i - 1])) {
            let mut k = i;
            while k < b.len() && is_ident(b[k]) {
                k += 1;
            }
            if separated(k) && is_private_field(&value[i..k], extra) {
                return true;
            }
            i = k;
        } else {
            i += 1;
        }
    }
    false
}

/// `value` with every IP address and email address in it replaced by `<redacted>`, found by
/// shape rather than by a name (DIAG-13): a value logged under an ordinary name (`%from`), or
/// an address formatted into a value's text, is caught in place and the rest of the value
/// kept.
///
/// - IPv6: a run of hex digits, `:` and `.` that std parses as an address, holds a digit and
///   stands alone (no letter, digit or `_` touching it), with a `%zone` after it and, in
///   brackets, a `:port`. When a word touches the run (`src:2001:db8::1`), the address may
///   start after any of the run's `:`. So `::1`, `fe80::1%eth0`, `[2001:db8::1]:443`,
///   `::ffff:10.0.0.1` and `peer:fe80::1` go; a time (`12:30:05`, too few groups), a path
///   (`a::b`, no digit; `euc_net::Peer`, not hex; `f32::EPSILON`, nothing after `::` parses)
///   and a hash (no `:`) do not.
/// - IPv4: four dotted numbers of 0 to 255, standing alone, with an optional `:port`. A version
///   (`1.2.3`, or `1.2.3.4.5`) does not match; a four-part version whose parts are all 255 or
///   less does.
/// - Email: `local@domain`, a local part of RFC 5322 atext (letters, digits and
///   ``!#$%&'*+/=?^_`{|}~.-``) and non-ASCII, and a domain of letters, digits, `.`, `-` and
///   non-ASCII with a dot, whose last label is two letters or more, `xn--…`, or holds
///   non-ASCII; or `local@[address literal]`, redacted whole. A quoted local part
///   (`"jo doe"@example.com`) is not caught.
///
/// Before those passes, a URL's userinfo goes (DIAG-15): see [`redact_url_userinfo`].
fn redact_shapes(value: &str) -> String {
    redact_emails(&redact_ipv4(&redact_ipv6(&redact_url_userinfo(value))))
}

/// `value` with the userinfo of every `scheme://userinfo@host` in it replaced by `<redacted>`,
/// the rule engine-mcp's audit applies (MCP-25): a scheme is a letter, then letters, digits,
/// `+`, `-` or `.`, right before `://`, matched in any case; the authority runs to the first
/// `/`, `?`, `#` or whitespace, and the userinfo to its last `@` (RFC 3986). So
/// `https://user:pw@host/x` is written `https://<redacted>@host/x`, while a URL with no
/// userinfo, an `@` in its path or query, and text with no scheme (`user@host:path`) are left
/// to the address passes. Each `://` looks back only to the `:` before it and forward only to
/// the next `/`, so the pass is linear in the value's length.
fn redact_url_userinfo(value: &str) -> String {
    let b = value.as_bytes();
    let scheme = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.');
    let mut out = String::with_capacity(value.len());
    // The end of the value already copied to `out`.
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = value[search..].find("://") {
        let at = search + found;
        let authority = at + 3;
        search = authority;
        let mut start = at;
        while start > copied && scheme(b[start - 1]) {
            start -= 1;
        }
        if start == at || !b[start].is_ascii_alphabetic() {
            continue;
        }
        let len = value[authority..]
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(b.len() - authority);
        let Some(userinfo) = b[authority..authority + len]
            .iter()
            .rposition(|&c| c == b'@')
        else {
            continue;
        };
        out.push_str(&value[copied..authority]);
        out.push_str(REDACTED);
        copied = authority + userinfo;
        search = copied;
    }
    out.push_str(&value[copied..]);
    out
}

/// Free text reduced to its shape before it leaves the device (PLAT-30): every `home` folder
/// in it written `~` (whole names only: `/home/jo` is not taken out of `/home/joan`), then every
/// IP and email address replaced as the session upload does. A crash upload's message goes
/// through it before it is cut to length, so a cut never leaves part of an address.
pub fn redact_text(value: &str, home: Option<&str>) -> String {
    redact_shapes(&home_to_tilde(value, home))
}

/// `value` with each `home` that stands as a whole folder name written `~`. On Windows the
/// match ignores ASCII case. Platform's crash reports do the same pass when they are written.
fn home_to_tilde(value: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return value.to_string();
    };
    let same = |a: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(home)
        } else {
            a == home
        }
    };
    let mut out = String::with_capacity(value.len());
    let mut last = 0;
    let mut i = 0;
    while i + home.len() <= value.len() {
        let end = i + home.len();
        if value.is_char_boundary(i)
            && value.is_char_boundary(end)
            && same(&value[i..end])
            && value[end..]
                .chars()
                .next()
                .is_none_or(|c| matches!(c, '/' | '\\' | '"' | '\'' | ' ' | ':' | ')' | ']'))
        {
            out.push_str(&value[last..i]);
            out.push('~');
            last = end;
            i = end;
        } else {
            i += 1;
        }
    }
    out.push_str(&value[last..]);
    out
}

const REDACTED: &str = "<redacted>";

/// A letter, digit or `_`: a character that makes a match part of a longer word.
fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The end of the digits from `i`, when there are 1 to `max` of them.
fn digits(b: &[u8], i: usize, max: usize) -> Option<usize> {
    let n = b[i.min(b.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    (1..=max).contains(&n).then_some(i + n)
}

/// The end of an optional `:port` at `i` (1 to 5 digits, not followed by another).
fn port_end(b: &[u8], i: usize) -> usize {
    if b.get(i) == Some(&b':')
        && let Some(end) = digits(b, i + 1, 5)
        && !b.get(end).is_some_and(|&c| word_byte(c))
    {
        return end;
    }
    i
}

/// The longest text an IPv6 address can have: six groups and a dotted IPv4 tail,
/// `ffff:ffff:ffff:ffff:ffff:ffff:255.255.255.255`.
const MAX_IPV6_TEXT: usize = 45;

fn redact_ipv6(value: &str) -> String {
    let b = value.as_bytes();
    let in_run = |c: u8| c.is_ascii_hexdigit() || c == b':' || c == b'.';
    let mut out = String::with_capacity(value.len());
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        if !in_run(b[i]) || (i > 0 && in_run(b[i - 1])) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < b.len() && in_run(b[end]) {
            end += 1;
        }
        // Punctuation after an address (`::1.`, `fe80::1:`) is not part of it, unless the
        // address ends in `::`.
        let mut addr_end = end;
        while addr_end > i
            && (b[addr_end - 1] == b'.'
                || (b[addr_end - 1] == b':' && !value[i..addr_end].ends_with("::")))
        {
            addr_end -= 1;
        }
        let found = if i > 0 && word_byte(b[i - 1]) {
            // A word touches the run, as in `src:2001:db8::1` or `Peer{addr:fe80::1}`: the
            // address may start after one of the run's `:`. A path (`f32::EPSILON`,
            // `std::fmt::Debug`) has nothing there that parses.
            (i..addr_end)
                .filter(|&j| b[j] == b':' && b.get(j + 1).is_some_and(u8::is_ascii_hexdigit))
                .find_map(|j| ipv6_at(value, j + 1, addr_end))
        } else {
            ipv6_at(value, i, addr_end)
        };
        match found {
            Some((from, to)) => {
                out.push_str(&value[copied..from]);
                out.push_str(REDACTED);
                copied = to;
                i = to;
            }
            None => i = end,
        }
    }
    out.push_str(&value[copied..]);
    out
}

/// The span to redact when `value[start..addr_end]` is an IPv6 address: it parses, holds a
/// digit and no letter, digit or `_` follows it (after a `%zone`), widened to `[…]:port` when
/// bracketed.
fn ipv6_at(value: &str, start: usize, addr_end: usize) -> Option<(usize, usize)> {
    let b = value.as_bytes();
    if start >= addr_end || addr_end - start > MAX_IPV6_TEXT {
        return None;
    }
    let text = &value[start..addr_end];
    let is_addr = text.contains(':')
        && text.bytes().any(|c| c.is_ascii_digit())
        && text.parse::<std::net::Ipv6Addr>().is_ok();
    if !is_addr {
        return None;
    }
    let mut to = addr_end;
    if b.get(to) == Some(&b'%') {
        to += 1;
        while to < b.len() && (word_byte(b[to]) || b[to] == b'-' || b[to] == b'.') {
            to += 1;
        }
    }
    if b.get(to).is_some_and(|&c| word_byte(c)) {
        return None;
    }
    let mut from = start;
    if start > 0 && b[start - 1] == b'[' && b.get(to) == Some(&b']') {
        from = start - 1;
        to = port_end(b, to + 1);
    }
    Some((from, to))
}

fn redact_ipv4(value: &str) -> String {
    let b = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        let starts =
            b[i].is_ascii_digit() && (i == 0 || !(word_byte(b[i - 1]) || b[i - 1] == b'.'));
        let found = starts.then(|| ipv4_end(b, i)).flatten();
        match found {
            Some(end) => {
                out.push_str(&value[copied..i]);
                out.push_str(REDACTED);
                copied = end;
                i = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&value[copied..]);
    out
}

/// The end of an IPv4 address (and its port) that starts at `i`.
fn ipv4_end(b: &[u8], i: usize) -> Option<usize> {
    let mut at = i;
    for part in 0..4 {
        if part > 0 {
            if b.get(at) != Some(&b'.') {
                return None;
            }
            at += 1;
        }
        let end = digits(b, at, 3)?;
        if std::str::from_utf8(&b[at..end]).ok()?.parse::<u16>().ok()? > 255 {
            return None;
        }
        at = end;
    }
    // A fifth dotted number makes it a version, and a letter or `_` a longer word.
    if b.get(at).is_some_and(|&c| word_byte(c))
        || (b.get(at) == Some(&b'.') && b.get(at + 1).is_some_and(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(port_end(b, at))
}

fn redact_emails(value: &str) -> String {
    let b = value.as_bytes();
    // RFC 5322 atext and any byte of a non-ASCII character. Every scan stops at an ASCII
    // byte or an end, so each span starts and ends on a character boundary.
    let local =
        |c: u8| c.is_ascii_alphanumeric() || c >= 0x80 || b"!#$%&'*+/=?^_`{|}~.-".contains(&c);
    let domain = |c: u8| c.is_ascii_alphanumeric() || c >= 0x80 || c == b'.' || c == b'-';
    let mut out = String::with_capacity(value.len());
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'@' {
            i += 1;
            continue;
        }
        let mut from = i;
        while from > copied && local(b[from - 1]) {
            from -= 1;
        }
        let found = if from == i {
            None
        } else if b.get(i + 1) == Some(&b'[') {
            address_literal_end(b, i + 2)
        } else {
            let mut to = i + 1;
            while to < b.len() && domain(b[to]) {
                to += 1;
            }
            while to > i + 1 && matches!(b[to - 1], b'.' | b'-') {
                to -= 1;
            }
            let host = &value[i + 1..to];
            let tld = host.rsplit('.').next().unwrap_or("");
            let tld_ok = (tld.len() >= 2 && tld.bytes().all(|c| c.is_ascii_alphabetic()))
                || (tld.len() > 4
                    && tld.as_bytes()[..4].eq_ignore_ascii_case(b"xn--")
                    && tld.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
                || (tld.bytes().any(|c| c >= 0x80)
                    && tld
                        .bytes()
                        .all(|c| c >= 0x80 || c.is_ascii_alphanumeric() || c == b'-'));
            (host.contains('.') && !host.starts_with(['.', '-']) && !host.contains("..") && tld_ok)
                .then_some(to)
        };
        match found {
            Some(to) => {
                out.push_str(&value[copied..from]);
                out.push_str(REDACTED);
                copied = to;
                i = to;
            }
            None => i += 1,
        }
    }
    out.push_str(&value[copied..]);
    out
}

/// The end, past its `]`, of an address literal whose text starts at `i` after `@[`: an
/// address the IP passes already redacted, or digits, hex, `.` and `:`, either one after an
/// optional `IPv6:` tag.
fn address_literal_end(b: &[u8], i: usize) -> Option<usize> {
    let mut at = i;
    if b.len() >= at + 5 && b[at..at + 5].eq_ignore_ascii_case(b"IPv6:") {
        at += 5;
    }
    let close = if b[at.min(b.len())..].starts_with(REDACTED.as_bytes()) {
        at + REDACTED.len()
    } else {
        let mut end = at;
        while end < b.len() && (b[end].is_ascii_hexdigit() || b[end] == b'.' || b[end] == b':') {
            end += 1;
        }
        if !b[at..end].iter().any(u8::is_ascii_digit) {
            return None;
        }
        end
    };
    (b.get(close) == Some(&b']')).then_some(close + 1)
}

/// One record in the spec's log export form, on one line:
/// `time_ms level target message {name=value …}`.
fn log_line(record: &CapturedRecord, home: Option<&str>, extra: &[String]) -> String {
    let clean = |text: &str| {
        let text = match home {
            Some(home) => text.replace(home, "~"),
            None => text.to_string(),
        };
        text.replace('\r', "\\r").replace('\n', "\\n")
    };
    let level = match record.level {
        LogLevel::Debug => "debug",
        LogLevel::Info => "info",
        LogLevel::Warn => "warn",
        LogLevel::Error => "error",
    };
    let mut line = format!(
        "{} {level} {} {}",
        record.time_ms,
        clean(&record.target),
        clean(&record.message)
    );
    if !record.fields.is_empty() {
        let fields: Vec<String> = record
            .fields
            .iter()
            .map(|(name, value)| {
                if is_private_field(name, extra) || value_names_private(value, extra) {
                    format!("{}=<redacted>", clean(name))
                } else {
                    format!("{}={}", clean(name), clean(&redact_shapes(value)))
                }
            })
            .collect();
        line.push_str(&format!(" {{{}}}", fields.join(" ")));
    }
    line
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::MetricDesc;
    use euc_kernel::ProfilerHooks;
    use euc_memory::MemTag;
    use std::sync::{Mutex, MutexGuard};

    /// One capture per process: the tests take turns, the capture surface's too.
    pub(crate) static TURN: Mutex<()> = Mutex::new(());

    pub(crate) fn turn() -> MutexGuard<'static, ()> {
        TURN.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-diag-capture-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn registry() -> MetricRegistry {
        let registry = MetricRegistry::new();
        registry
            .register_all(&[
                MetricDesc::gauge("euc.frame.time_us", "us", ""),
                MetricDesc::counter("euc.test.events", "count", ""),
                MetricDesc::gauge("euc.frame.gpu_us", "us", ""),
            ])
            .unwrap();
        registry
    }

    #[test]
    fn a_capture_writes_the_folder_and_its_manifest() {
        let _turn = turn();
        let root = temp("folder");
        let profiler = Arc::new(TracyProfiler::new());
        profiler.job("euc.test.before", || {});
        let registry = registry();
        let metrics = Metrics::new();
        let mut session = CaptureSession::start(&root, "Perf Gate!", CaptureSettings::default())
            .unwrap()
            .with_profiler(Arc::clone(&profiler));
        assert!(capture_active());
        tracing::warn!(target: "euc.diagnostics.capture", "inside the capture");
        for frame in 10..13 {
            profiler.job("euc.test.during", || {});
            profiler.frame_mark(frame);
            metrics.set_gauge("euc.frame.time_us", 16_000 + frame as i64);
            metrics.inc("euc.test.events", 2);
            session.sample(frame, &registry, &metrics);
        }
        session.breach(
            12,
            &BudgetMonitor {
                name: "frame",
                limit: 8.3,
                value: 9.0,
                tag: MemTag::Diagnostics,
            },
        );
        session.breach(
            12,
            &BudgetMonitor {
                name: "fine",
                limit: 8.3,
                value: 1.0,
                tag: MemTag::Diagnostics,
            },
        );
        assert_eq!(session.frames(), 3);
        let info = session.stop().unwrap();
        assert!(!capture_active());
        assert!(info.id.ends_with("-perf-gate-"), "{}", info.id);
        assert_eq!(info.dir, root.join(&info.id));
        assert_eq!(
            (info.first_frame, info.last_frame, info.frames),
            (10, 12, 3)
        );
        assert_eq!(
            (info.metric_columns, info.metric_rows, info.rows_dropped),
            (3, 3, 0)
        );
        assert_eq!((info.breaches, info.breaches_dropped), (1, 0));
        assert_eq!(
            info.trace_events, 9,
            "three jobs' begin and end, three frames"
        );
        assert_eq!(info.trace_dropped, 0);
        for name in [
            CAPTURE_MANIFEST,
            CAPTURE_TRACE,
            CAPTURE_METRICS,
            CAPTURE_LOG,
            CAPTURE_BREACHES,
        ] {
            assert!(info.path(name).is_file(), "{name}");
        }
        for file in &info.files {
            let len = std::fs::metadata(info.path(&file.name)).unwrap().len();
            assert_eq!(len, file.bytes, "{}", file.name);
        }
        let trace = std::fs::read_to_string(info.path(CAPTURE_TRACE)).unwrap();
        assert!(trace.contains("euc.test.during"));
        assert!(
            !trace.contains("euc.test.before"),
            "only events after the start"
        );
        let _: serde_json::Value = serde_json::from_str(&trace).unwrap();
        let csv = std::fs::read_to_string(info.path(CAPTURE_METRICS)).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines,
            [
                "frame,euc.frame.gpu_us,euc.frame.time_us,euc.test.events",
                "10,,16010,2",
                "11,,16011,4",
                "12,,16012,6",
            ]
        );
        let log = std::fs::read_to_string(info.path(CAPTURE_LOG)).unwrap();
        assert!(
            log.lines()
                .any(|l| l.contains(" warn euc.diagnostics.capture inside the capture")),
            "{log}"
        );
        let breaches: Vec<CaptureBreach> =
            serde_json::from_str(&std::fs::read_to_string(info.path(CAPTURE_BREACHES)).unwrap())
                .unwrap();
        assert_eq!(breaches[0].name, "frame");
        let read = CaptureInfo::read(&info.dir).unwrap();
        assert_eq!(read, info);
        let manifest = std::fs::read_to_string(info.path(CAPTURE_MANIFEST)).unwrap();
        assert!(!manifest.contains(&*root.to_string_lossy()), "no path");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_capture_is_busy_until_the_first_stops() {
        let _turn = turn();
        let root = temp("busy");
        let first = CaptureSession::start(&root, "a", CaptureSettings::default()).unwrap();
        assert_eq!(
            CaptureSession::start(&root, "b", CaptureSettings::default()).err(),
            Some(CaptureError::Busy)
        );
        drop(first);
        assert!(!capture_active());
        assert!(
            list_captures(&root).unwrap().is_empty(),
            "a dropped session writes nothing"
        );
        let second = CaptureSession::start(&root, "b", CaptureSettings::default()).unwrap();
        second.stop().unwrap();
        assert_eq!(list_captures(&root).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn captures_cost_nothing_when_off() {
        let _turn = turn();
        let root = temp("off");
        assert!(!capture_active());
        let profiler = TracyProfiler::new();
        profiler.job("euc.test.off", || {});
        assert!(!root.exists(), "nothing is made without a session");
        assert!(list_captures(&root).unwrap().is_empty());
    }

    #[test]
    fn the_newest_rows_and_lines_are_kept_within_the_bounds() {
        let _turn = turn();
        let root = temp("bounds");
        let log: &'static LogCapture = Box::leak(Box::new(LogCapture::new(100)));
        let settings = CaptureSettings {
            max_frames: 4,
            log_lines: 2,
            ..CaptureSettings::default()
        };
        let registry = registry();
        let metrics = Metrics::new();
        let mut session = CaptureSession::start(&root, "bounds", settings)
            .unwrap()
            .with_log(log);
        for frame in 0..10 {
            log.push(
                LogLevel::Info,
                "euc.test",
                format!("line {frame}"),
                Vec::new(),
            );
            session.sample(frame, &registry, &metrics);
        }
        for _ in 0..(MAX_CAPTURE_BREACHES + 5) {
            session.breach(
                9,
                &BudgetMonitor {
                    name: "over",
                    limit: 1.0,
                    value: 2.0,
                    tag: MemTag::Diagnostics,
                },
            );
        }
        let info = session.stop().unwrap();
        assert_eq!(
            (info.frames, info.metric_rows, info.rows_dropped),
            (10, 4, 6)
        );
        assert_eq!((info.log_lines, info.log_dropped), (2, 8));
        assert_eq!(
            (info.breaches, info.breaches_dropped),
            (MAX_CAPTURE_BREACHES as u64, 5)
        );
        let csv = std::fs::read_to_string(info.path(CAPTURE_METRICS)).unwrap();
        let frames: Vec<&str> = csv
            .lines()
            .skip(1)
            .map(|l| l.split(',').next().unwrap())
            .collect();
        assert_eq!(frames, ["6", "7", "8", "9"]);
        let text = std::fs::read_to_string(info.path(CAPTURE_LOG)).unwrap();
        assert!(text.contains("line 8") && text.contains("line 9") && !text.contains("line 7"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn camel_case_words_ip_versions_and_inner_platform_prefixes_are_redacted() {
        // #896 review C1.
        for name in [
            "clientIp",
            "remoteIp",
            "peerIP",
            "IPAddr",
            "accessKey",
            "signingKey",
            "keyId",
            "apiKey",
            "ipv4",
            "peer_ipv6",
            "clientIPv4",
            "ip2",
            "key2",
            "HTTPServerIP",
            "player_steam_id",
            "owner_xuid",
            "ownerXuid",
            "linked.psn_id",
            "friend_discord_id",
            "jwt",
            "bearerHeader",
        ] {
            assert!(is_private_field(name, &[]), "{name} should be redacted");
        }
        for name in [
            "keyframeIndex",
            "keyframes",
            "shipId",
            "tileX",
            "stepCount",
            "epochMs",
            "scriptName",
            "frameTimeUs",
            "HTTPStatus",
            "keyboard",
            "skip",
            "tip",
            "monkey",
        ] {
            assert!(!is_private_field(name, &[]), "{name} should be kept");
        }
        let words: Vec<String> = name_words("peerIPAddress_keyId.x2Y").collect();
        assert_eq!(words, ["peer", "ip", "address", "key", "id", "x2", "y"]);
    }

    #[test]
    fn a_value_that_names_a_private_member_is_redacted() {
        // #896 review C2: a Debug-formatted struct or map, or key=value text, in a field whose
        // own name is ordinary.
        for value in [
            r#"Req { id: 3, token: "abc" }"#,
            r#"Req { id: 3, peer: Peer { ip: "10.0.0.1" } }"#,
            r#"Hello { clientIp: "10.0.0.1" }"#,
            r#"{"email": "a@b.c", "n": 1}"#,
            r#"{"email" : "a@b.c"}"#,
            "user=bob level=3",
            "Login { steam_id: 7656 }",
            r#"Msg { text: "user: none" }"#,
            r#"Req { body: "{\"token\":\"abc\"}" }"#,
            r#""token=abc""#,
            "Peer { ip2: 3 }",
            "token\t: x",
            "token => x",
        ] {
            assert!(
                value_names_private(value, &[]),
                "{value} should be redacted"
            );
        }
        for value in [
            "Frame { index: 4, time_ms: 16 }",
            "loaded at 12:30",
            "euc_net::session::open",
            "a == b",
            r#""token""#,
            "token",
            "",
        ] {
            assert!(!value_names_private(value, &[]), "{value} should be kept");
        }
        assert!(value_names_private("Guild { tag: 3 }", &["tag".into()]));
        let record = CapturedRecord {
            seq: 1,
            time_ms: 9,
            level: LogLevel::Info,
            target: "game.net".into(),
            message: "hello".into(),
            fields: vec![
                ("request".into(), r#"Req { id: 3, token: "abc" }"#.into()),
                ("frame".into(), "Frame { index: 4 }".into()),
            ],
        };
        assert_eq!(
            log_line(&record, None, &[]),
            "9 info game.net hello {request=<redacted> frame=Frame { index: 4 }}"
        );
    }

    #[test]
    fn a_capture_log_redacts_the_wider_names_and_a_games_own() {
        let _turn = turn();
        let root = temp("redact");
        let log: &'static LogCapture = Box::leak(Box::new(LogCapture::new(100)));
        let session = CaptureSession::start(&root, "redact", CaptureSettings::default())
            .unwrap()
            .with_log(log)
            .with_private_fields(["Guild_Tag", ""]);
        let names = [
            "username",
            "session_id",
            "ticket",
            "ipaddr",
            "phone",
            "private_key_path",
            "signature",
            "steam_id",
            "guild_tag",
            "frames",
        ];
        log.push(
            LogLevel::Info,
            "game.net",
            "joined",
            names
                .iter()
                .map(|n| ((*n).to_string(), "SEEN".to_string()))
                .collect(),
        );
        let info = session.stop().unwrap();
        let text = std::fs::read_to_string(info.path(CAPTURE_LOG)).unwrap();
        assert_eq!(
            text.matches("<redacted>").count(),
            names.len() - 1,
            "{text}"
        );
        assert_eq!(text.matches("=SEEN").count(), 1, "{text}");
        assert!(text.contains("frames=SEEN"), "{text}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn addresses_and_emails_are_redacted_by_their_shape() {
        let redacted = [
            ("10.0.0.1", "<redacted>"),
            ("10.0.0.1:7777", "<redacted>"),
            (
                "Peer { remote: 10.0.0.1:7777 }",
                "Peer { remote: <redacted> }",
            ),
            ("from 192.168.1.20.", "from <redacted>."),
            ("peer:255.255.255.255,x", "peer:<redacted>,x"),
            ("::1", "<redacted>"),
            ("fe80::1%eth0 up", "<redacted> up"),
            ("2001:db8:85a3::8a2e:370:7334", "<redacted>"),
            ("2001:0db8:0000:0000:0000:ff00:0042:8329", "<redacted>"),
            ("[2001:db8::1]:443", "<redacted>"),
            ("remote=[::1]", "remote=<redacted>"),
            ("::ffff:10.0.0.1", "<redacted>"),
            ("fe80::", "<redacted>"),
            ("src:2001:db8::1", "src:<redacted>"),
            ("peer:fe80::1%eth0", "peer:<redacted>"),
            ("Peer{addr:2001:db8::1}", "Peer{addr:<redacted>}"),
            ("mail jo.doe+x@mail.example.org now", "mail <redacted> now"),
            ("jöe@example.com", "<redacted>"),
            ("o'brien@example.com", "<redacted>"),
            ("a&b@example.com", "<redacted>"),
            ("jo@[192.0.2.1]", "<redacted>"),
            ("jo@[IPv6:2001:db8::1]", "<redacted>"),
            ("jo@exämple.test", "<redacted>"),
            // xn--zckzah and испытание (xn--80akhbyknj4f) are IANA's reserved IDN test TLDs.
            ("jo@example.xn--zckzah", "<redacted>"),
            ("to jo@пример.испытание.", "to <redacted>."),
            ("<a@b.example>", "<<redacted>>"),
            (
                "10.0.0.1 and ::1 and a@b.test",
                "<redacted> and <redacted> and <redacted>",
            ),
        ];
        for (value, shown) in redacted {
            assert_eq!(redact_shapes(value), shown, "{value}");
        }
        let kept = [
            "1.2.3",
            "v1.2.3.4",
            "1.2.3.4.5",
            "0.25",
            "256.1.1.1",
            "12:30:05",
            "12:30:05.250",
            "2026-12-05T12:30:05Z",
            "a::b",
            "euc_net::Peer",
            "f32::EPSILON",
            "std::fmt::Debug",
            "<a as b>::c",
            "::",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "sha256:e3b0c44298fc1c149afbf4c8996fb924",
            "00:1a:2b:3c:4d:5e",
            "deadbeef:cafe",
            "@handle",
            "user@localhost",
            "a@b.c",
            "x@1.2",
            "a@[derive]",
            "time:12:30:05",
            "sha256:e3b0c44298fc1c149afbf4c8996fb924:1",
            "Frame { index: 4 }",
            "",
        ];
        for value in kept {
            assert_eq!(redact_shapes(value), value, "{value} should be kept");
        }
        // Non-ASCII next to every delimiter: no span may end inside a character.
        for value in [
            "ö@xn--ö",
            "@ö",
            "ö@",
            "ö@[ö]",
            "ö@[IPv6:ö",
            "ö:ö::1",
            "ö@ö.",
            "€@€.€",
        ] {
            let _ = redact_shapes(value);
        }
    }

    #[test]
    fn a_capture_log_redacts_addresses_and_emails_in_values() {
        let _turn = turn();
        let root = temp("shapes");
        let log: &'static LogCapture = Box::leak(Box::new(LogCapture::new(100)));
        let session = CaptureSession::start(&root, "shapes", CaptureSettings::default())
            .unwrap()
            .with_log(log);
        let fields = [
            ("from", "10.0.0.1:7777"),
            ("to", "[2001:db8::7]:443"),
            ("reply", "sent to jo@example.com"),
            ("link", "Link { local: 192.168.0.2, remote: fe80::1%eth0 }"),
            ("version", "1.2.3"),
            ("at", "12:30:05"),
            ("system", "euc_net::Peer"),
            (
                "hash",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
        ];
        log.push(
            LogLevel::Info,
            "game.net",
            "joined",
            fields
                .iter()
                .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
                .collect(),
        );
        let info = session.stop().unwrap();
        let text = std::fs::read_to_string(info.path(CAPTURE_LOG)).unwrap();
        for shown in [
            "from=<redacted> ",
            "to=<redacted> ",
            "reply=sent to <redacted> ",
            "link=Link { local: <redacted>, remote: <redacted> } ",
            "version=1.2.3 ",
            "at=12:30:05 ",
            "system=euc_net::Peer ",
            "hash=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855}",
        ] {
            assert!(text.contains(shown), "{shown} in {text}");
        }
        for private in [
            "10.0.0",
            "2001",
            "jo@",
            "example.com",
            "192.168",
            "fe80",
            "eth0",
        ] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn url_userinfo_is_redacted_before_the_address_passes() {
        let redacted = [
            (
                "https://user:pw@example.com/e",
                "https://<redacted>@example.com/e",
            ),
            ("HTTPS://user@example.com", "HTTPS://<redacted>@example.com"),
            // A host with no dot: the email pass alone kept `pw@db` (DIAG-13's Still open).
            ("url=http://user:pw@db/app", "url=http://<redacted>@db/app"),
            (
                "git+ssh://a@b@host.test:22?x#y",
                "git+ssh://<redacted>@host.test:22?x#y",
            ),
            (
                "clone https://t@h/a then file:///tmp/x and http://u:p@h2",
                "clone https://<redacted>@h/a then file:///tmp/x and http://<redacted>@h2",
            ),
            // The userinfo goes first; the address passes still take the host.
            ("http://u:p@10.0.0.1:80/", "http://<redacted>@<redacted>/"),
            ("ws://u:p@[::1]:9/", "ws://<redacted>@<redacted>/"),
            // Userinfo that is itself an address or an email is taken whole.
            (
                "https://jo@example.com:pw@example.org",
                "https://<redacted>@example.org",
            ),
            (
                "Db { url: \"pg://a:b@h\" }",
                "Db { url: \"pg://<redacted>@h\" }",
            ),
            ("https://ö:ü@h.test", "https://<redacted>@h.test"),
        ];
        for (value, shown) in redacted {
            assert_eq!(redact_shapes(value), shown, "{value}");
        }
        // No userinfo, an `@` past the authority, no scheme: the userinfo pass leaves them,
        // and the address passes do what DIAG-13 does.
        for (value, shown) in [
            ("https://example.com/e", "https://example.com/e"),
            ("https://example.com/a@b", "https://example.com/a@b"),
            // DIAG-13's email pass takes `/`, `?` and `=` as atext, so the local part runs
            // back to the scheme's `:`; more is hidden, nothing private is kept.
            ("https://example.com/?to=jo@example.org", "https:<redacted>"),
            ("https://example.com#jo@h", "https://example.com#jo@h"),
            ("user@host:path", "user@host:path"),
            ("jo@example.com", "<redacted>"),
            ("://x@y", "://x@y"),
            ("1http://x@y", "1http://x@y"),
            ("a://", "a://"),
            ("ö://x@y", "ö://x@y"),
            ("", ""),
        ] {
            assert_eq!(redact_url_userinfo(value), value, "{value}");
            assert_eq!(redact_shapes(value), shown, "{value}");
        }
    }

    #[test]
    fn the_userinfo_pass_is_linear() {
        // Shapes that would make a backtracking scan quadratic: many `://` with no `@`, a long
        // scheme before each, and one long authority with no end. Each value is several MiB, so
        // a pass that rescans would not finish in the test's time.
        let n = if cfg!(miri) { 64 } else { 1 << 20 };
        let values = [
            "a://".repeat(n),
            format!("{}://", "a".repeat(n)).repeat(4),
            format!("a://{}", "b:".repeat(n)),
            format!("a://{}@", ":".repeat(n)).repeat(4),
            "x://@".repeat(n),
        ];
        for value in values {
            let out = redact_url_userinfo(&value);
            assert!(
                out.len() <= value.len() + n * REDACTED.len(),
                "{}",
                value.len()
            );
        }
        assert_eq!(
            redact_url_userinfo(&"x://@".repeat(3)),
            "x://<redacted>@".repeat(3)
        );
    }

    #[test]
    fn a_capture_log_writes_no_url_credentials() {
        let _turn = turn();
        let root = temp("userinfo");
        let log: &'static LogCapture = Box::leak(Box::new(LogCapture::new(100)));
        let session = CaptureSession::start(&root, "userinfo", CaptureSettings::default())
            .unwrap()
            .with_log(log);
        let fields = [
            ("db", "postgres://admin:not-a-pw@db:5432/app"),
            ("hook", "https://only-a-user@hooks.example/x"),
            ("page", "https://example.com/a@b?q=1"),
            ("reply", "sent to jo@example.com"),
        ];
        log.push(
            LogLevel::Info,
            "game.net",
            "joined",
            fields
                .iter()
                .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
                .collect(),
        );
        let info = session.stop().unwrap();
        let text = std::fs::read_to_string(info.path(CAPTURE_LOG)).unwrap();
        for shown in [
            "db=postgres://<redacted>@db:5432/app ",
            "hook=https://<redacted>@hooks.example/x ",
            "page=https://example.com/a@b?q=1 ",
            "reply=sent to <redacted>}",
        ] {
            assert!(text.contains(shown), "{shown} in {text}");
        }
        for private in ["admin", "not-a-pw", "only-a-user", "jo@"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_trace_is_cut_to_the_byte_budget() {
        let _turn = turn();
        let root = temp("trace");
        let profiler = Arc::new(TracyProfiler::new());
        let mark = profiler.trace_mark();
        for frame in 0..50_000u64 {
            profiler.frame_mark(frame);
        }
        // The empty trace's frame plus about ten events.
        let (text, written, dropped) = profiler.trace_json_since(mark, 700);
        assert!(text.len() <= 700, "{}", text.len());
        assert!(written > 0 && written + dropped == 50_000);
        assert!(text.contains("\"frame\":49999"), "the newest are kept");
        let _: serde_json::Value = serde_json::from_str(&text).unwrap();

        let settings = CaptureSettings {
            max_bytes: MIB,
            ..CaptureSettings::default()
        };
        let session = CaptureSession::start(&root, "cut", settings)
            .unwrap()
            .with_profiler(Arc::clone(&profiler));
        for frame in 0..50_000u64 {
            profiler.frame_mark(frame);
        }
        let info = session.stop().unwrap();
        assert!(info.trace_dropped > 0);
        let total: u64 = info.files.iter().map(|f| f.bytes).sum::<u64>()
            + std::fs::metadata(info.path(CAPTURE_MANIFEST))
                .unwrap()
                .len();
        assert!(total <= MIB, "{total}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_root_keeps_the_newest_captures() {
        let _turn = turn();
        let root = temp("keep");
        std::fs::create_dir_all(root.join(".partial-1000-old")).unwrap();
        std::fs::create_dir_all(root.join("not-a-capture")).unwrap();
        let settings = CaptureSettings {
            keep: 2,
            ..CaptureSettings::default()
        };
        let mut ids = Vec::new();
        for n in 0..4 {
            let session = CaptureSession::start(&root, &format!("run{n}"), settings).unwrap();
            ids.push(session.stop().unwrap().id);
        }
        let listed: Vec<String> = list_captures(&root)
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(listed.len(), 2);
        assert!(
            listed.contains(&ids[3]) && listed.contains(&ids[2]),
            "{listed:?}"
        );
        assert!(
            !root.join(".partial-1000-old").exists(),
            "a stale partial goes"
        );
        assert!(root.join("not-a-capture").exists(), "other folders stay");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn secrets_and_the_home_folder_are_not_written() {
        let record = CapturedRecord {
            seq: 1,
            time_ms: 5,
            level: LogLevel::Info,
            target: "euc.online".into(),
            message: "loaded /home/someone/game/save.bin\nnext".into(),
            fields: vec![
                ("auth_token".into(), "abc123".into()),
                ("api_key".into(), "k-1".into()),
                ("email".into(), "a@b.c".into()),
                ("peer_ip".into(), "10.0.0.1".into()),
                ("path".into(), "/home/someone/x".into()),
                ("frames".into(), "3".into()),
            ],
        };
        let line = log_line(&record, Some("/home/someone"), &[]);
        assert_eq!(
            line,
            "5 info euc.online loaded ~/game/save.bin\\nnext {auth_token=<redacted> \
             api_key=<redacted> email=<redacted> peer_ip=<redacted> path=~/x frames=3}"
        );
        assert!(!is_private_field("keyframes", &[]));
        assert!(is_private_field("Password", &[]));
    }

    #[test]
    fn the_wider_private_names_are_redacted() {
        let private = [
            "username",
            "useremail",
            "user_email",
            "ipaddr",
            "session_id",
            "ticket",
            "addr",
            "address",
            "phone",
            "private_key_path",
            "signature",
            "my_account_id",
            "steam_id",
            "SteamId",
            "epic_name",
            "psn_id",
            "xuid",
            "xbl_gamertag",
            "gog_user",
            "nintendo_account",
            "discord_handle",
        ];
        let ordinary = [
            "frames",
            "keyframes",
            "ship",
            "script",
            "tile",
            "speed",
            "level",
            "path",
            "epoch",
            "nsamples",
        ];
        for name in private {
            assert!(is_private_field(name, &[]), "{name} should be redacted");
        }
        for name in ordinary {
            assert!(!is_private_field(name, &[]), "{name} should be kept");
        }
        let record = CapturedRecord {
            seq: 1,
            time_ms: 7,
            level: LogLevel::Info,
            target: "game.store".into(),
            message: "bought".into(),
            fields: private
                .iter()
                .chain(&ordinary)
                .chain(&["store_handle", "item"])
                .map(|n| ((*n).to_string(), "v".to_string()))
                .collect(),
        };
        let extra = ["Store_Handle".to_ascii_lowercase()];
        // Each field follows a space, the first one the opening brace.
        let line = log_line(&record, None, &extra).replace('{', " ");
        for name in private.iter().chain(&["store_handle"]) {
            assert!(
                line.contains(&format!(" {name}=<redacted>")),
                "{name}: {line}"
            );
        }
        for name in ordinary.iter().chain(&["item"]) {
            assert!(line.contains(&format!(" {name}=v")), "{name}: {line}");
        }
        assert!(
            log_line(&record, None, &[]).contains(" store_handle=v"),
            "a game's part applies only when given"
        );
    }

    #[test]
    fn the_label_is_cleaned() {
        assert_eq!(clean_label("Perf Gate/../x"), "perf-gate----x");
        assert_eq!(clean_label(""), "capture");
        assert_eq!(clean_label(&"a".repeat(100)).len(), MAX_LABEL);
        assert_eq!(clean_label("soak_1-b"), "soak_1-b");
    }

    #[test]
    fn list_captures_skips_what_is_not_a_capture() {
        let root = temp("list");
        assert!(
            list_captures(&root).unwrap().is_empty(),
            "no root, no captures"
        );
        std::fs::create_dir_all(root.join("broken")).unwrap();
        std::fs::write(root.join("broken").join(CAPTURE_MANIFEST), "{").unwrap();
        std::fs::write(root.join("file.txt"), "x").unwrap();
        std::fs::create_dir_all(root.join("newer")).unwrap();
        std::fs::write(
            root.join("newer").join(CAPTURE_MANIFEST),
            r#"{"schema":99,"id":"newer"}"#,
        )
        .unwrap();
        assert!(list_captures(&root).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_read_and_clamp() {
        assert_eq!(
            CaptureSettings::from_lookup(&|_| None),
            CaptureSettings::default()
        );
        let settings = CaptureSettings::from_lookup(&|key| match key {
            CAPTURE_KEEP_KEY => Some(SettingValue::Int(0)),
            CAPTURE_MAX_FRAMES_KEY => Some(SettingValue::Int(600)),
            CAPTURE_MAX_MB_KEY => Some(SettingValue::Int(1_000_000)),
            CAPTURE_LOG_LINES_KEY => Some(SettingValue::Text("lots".into())),
            _ => None,
        });
        assert_eq!(
            settings,
            CaptureSettings {
                keep: 1,
                max_frames: 600,
                max_bytes: 4096 * MIB,
                log_lines: 2000,
            }
        );
    }

    #[test]
    fn a_late_metric_gets_a_column() {
        let _turn = turn();
        let root = temp("late");
        let registry = registry();
        let metrics = Metrics::new();
        let mut session = CaptureSession::start(&root, "late", CaptureSettings::default()).unwrap();
        session.sample(1, &registry, &metrics);
        registry
            .register(MetricDesc::gauge("euc.audio.voices", "count", ""))
            .unwrap();
        metrics.set_gauge("euc.audio.voices", 7);
        session.sample(2, &registry, &metrics);
        let info = session.stop().unwrap();
        let csv = std::fs::read_to_string(info.path(CAPTURE_METRICS)).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "frame,euc.audio.voices,euc.frame.gpu_us,euc.frame.time_us,euc.test.events"
        );
        assert_eq!(lines[1], "1,,,,0");
        assert_eq!(lines[2], "2,7,,,0");
        let _ = std::fs::remove_dir_all(&root);
    }
}
