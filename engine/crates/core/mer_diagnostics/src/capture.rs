//! Every `tracing` event as a structured record in a fixed ring, for the studio's output log.
//!
//! [`crate::init_tracing`] installs one process-wide subscriber with two layers: the developer
//! `fmt` layer on stderr at `INFO`, and a capture layer that writes [`CapturedRecord`]s into the
//! ring [`log_capture`] returns. Engine targets (`mer…`) are captured from `DEBUG`, everything
//! else (libraries, and `log` records bridged into `tracing`) from `INFO`. The ring keeps the
//! newest [`LogCapture::CAPACITY`] records and counts what it dropped. No subscriber type leaves
//! this crate.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use crate::LogLevel;

/// One captured event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedRecord {
    /// One more than the record before it, from 1.
    pub seq: u64,
    /// Unix time in milliseconds.
    pub time_ms: u64,
    pub level: LogLevel,
    /// Where it came from: `mer.editor.command`, or a library's module path.
    pub target: String,
    pub message: String,
    /// The event's other fields as `(name, value)`, in the order they were written.
    pub fields: Vec<(String, String)>,
}

/// The newest records, oldest first. When full it drops the oldest and counts it.
pub struct LogCapture {
    ring: Mutex<Ring>,
}

struct Ring {
    records: VecDeque<CapturedRecord>,
    cap: usize,
    next: u64,
    dropped: u64,
}

impl LogCapture {
    /// How many records the process-wide capture keeps.
    pub const CAPACITY: usize = 20_000;

    pub fn new(cap: usize) -> Self {
        Self {
            ring: Mutex::new(Ring {
                records: VecDeque::new(),
                cap: cap.max(1),
                next: 1,
                dropped: 0,
            }),
        }
    }

    fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
        // A panic while holding the lock leaves plain data behind, which is still readable.
        self.ring
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Adds a record stamped now. Returns its `seq`.
    pub fn push(
        &self,
        level: LogLevel,
        target: impl Into<String>,
        message: impl Into<String>,
        fields: Vec<(String, String)>,
    ) -> u64 {
        let time_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let mut ring = self.ring();
        let seq = ring.next;
        ring.next += 1;
        if ring.records.len() >= ring.cap {
            ring.records.pop_front();
            ring.dropped += 1;
        }
        ring.records.push_back(CapturedRecord {
            seq,
            time_ms,
            level,
            target: target.into(),
            message: message.into(),
            fields,
        });
        seq
    }

    /// Records newer than `seq`, oldest first. `since(0)` is every record still held.
    pub fn since(&self, seq: u64) -> Vec<CapturedRecord> {
        let ring = self.ring();
        let skip = ring.records.partition_point(|record| record.seq <= seq);
        ring.records.iter().skip(skip).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.ring().records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring().records.is_empty()
    }

    /// Records dropped to make room, since the start.
    pub fn dropped(&self) -> u64 {
        self.ring().dropped
    }

    /// The newest record's `seq`, or 0 before the first.
    pub fn last_seq(&self) -> u64 {
        self.ring().next - 1
    }
}

fn ring() -> &'static LogCapture {
    static CAPTURE: OnceLock<LogCapture> = OnceLock::new();
    CAPTURE.get_or_init(|| LogCapture::new(LogCapture::CAPACITY))
}

/// The process-wide capture. Installs the subscriber the first time, as [`crate::init_tracing`]
/// does.
pub fn log_capture() -> &'static LogCapture {
    crate::init_tracing();
    ring()
}

/// The capture layer, with its filter: engine targets from `DEBUG`, others from `INFO`.
pub(crate) fn layer<S>() -> impl Layer<S>
where
    S: Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    let filter = tracing_subscriber::filter::Targets::new()
        .with_target("mer", Level::DEBUG)
        .with_default(Level::INFO);
    CaptureLayer.with_filter(filter)
}

struct CaptureLayer;

impl<S: Subscriber> Layer<S> for CaptureLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let level = match *meta.level() {
            Level::ERROR => LogLevel::Error,
            Level::WARN => LogLevel::Warn,
            Level::INFO => LogLevel::Info,
            _ => LogLevel::Debug,
        };
        let target = fields
            .log_target
            .take()
            .unwrap_or_else(|| meta.target().to_string());
        ring().push(level, target, fields.message, fields.fields);
    }
}

/// Reads an event's fields: `message` apart, `log.*` bridge fields folded in, the rest kept.
#[derive(Default)]
struct Fields {
    message: String,
    log_target: Option<String>,
    fields: Vec<(String, String)>,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.keep(field, value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.keep(field, format!("{value:?}"));
    }
}

impl Fields {
    fn keep(&mut self, field: &Field, value: String) {
        match field.name() {
            "message" => self.message = value,
            "log.target" => self.log_target = Some(value),
            name if name.starts_with("log.") => {}
            name => self.fields.push((name.to_string(), value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_newest_and_counts_what_it_dropped() {
        let capture = LogCapture::new(3);
        assert!(capture.is_empty());
        for at in 0..5 {
            capture.push(LogLevel::Info, "mer.test", format!("line {at}"), Vec::new());
        }
        assert_eq!(capture.len(), 3);
        assert_eq!(capture.dropped(), 2);
        assert_eq!(capture.last_seq(), 5);
        let all = capture.since(0);
        assert_eq!(
            all.iter().map(|r| r.message.as_str()).collect::<Vec<_>>(),
            ["line 2", "line 3", "line 4"]
        );
        let newer = capture.since(4);
        assert_eq!(newer.len(), 1);
        assert_eq!(newer[0].seq, 5);
        assert!(capture.since(5).is_empty());
    }

    #[test]
    fn tracing_events_arrive_with_their_level_target_and_fields() {
        let capture = log_capture();
        let before = capture.last_seq();
        tracing::warn!(target: "mer.diagnostics.capture", tool = "settings_set", count = 3, "Saved the frame rate cap");
        tracing::debug!(target: "mer.diagnostics.capture", "engine debug is kept");
        tracing::debug!(target: "some_library", "library debug is not");
        let records: Vec<CapturedRecord> = capture
            .since(before)
            .into_iter()
            .filter(|r| r.target == "mer.diagnostics.capture" || r.target == "some_library")
            .collect();
        assert_eq!(records.len(), 2, "{records:?}");
        assert_eq!(records[0].level, LogLevel::Warn);
        assert_eq!(records[0].message, "Saved the frame rate cap");
        assert_eq!(
            records[0].fields,
            vec![
                ("tool".to_string(), "settings_set".to_string()),
                ("count".to_string(), "3".to_string())
            ]
        );
        assert_eq!(records[1].level, LogLevel::Debug);
    }
}
