//! The device's validation log, with `euc_rhi`'s rules: it keeps the newest 256 errors, counts
//! every one, and drains on take. The Khronos layer's errors land here too, as
//! `ValidationKind::Backend`.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError, Weak};

use euc_rhi::{RhiValidationError, ValidationKind};

/// Most errors the log keeps before it drops the oldest (`euc_rhi`'s capacity).
pub(crate) const LOG_CAPACITY: usize = 256;
/// The newest errors a loss report carries.
const REPORTED: usize = 64;

#[derive(Default)]
pub(crate) struct ValidationLog {
    inner: Mutex<LogInner>,
}

#[derive(Default)]
struct LogInner {
    kept: VecDeque<RhiValidationError>,
    total: u64,
}

impl ValidationLog {
    pub(crate) fn push(&self, error: RhiValidationError) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.kept.len() == LOG_CAPACITY {
            inner.kept.pop_front();
        }
        inner.kept.push_back(error);
        inner.total += 1;
    }

    pub(crate) fn report(&self, kind: ValidationKind, message: impl Into<String>) {
        self.push(RhiValidationError::new(kind, message));
    }

    pub(crate) fn take(&self) -> Vec<RhiValidationError> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.kept.drain(..).collect()
    }

    /// The errors kept, oldest first, for a loss report; they stay in the log.
    pub(crate) fn recent(&self) -> Vec<RhiValidationError> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let old = inner.kept.len().saturating_sub(REPORTED);
        inner.kept.range(old..).cloned().collect()
    }

    pub(crate) fn total(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .total
    }
}

/// Where the validation layer's messages go: the logs of every live device made from the
/// instance. The layer's callback names no device, so each device's log gets each error; a
/// process with one device per instance, as every engine path has, sees exactly its own.
#[derive(Default)]
pub(crate) struct LayerSink {
    logs: Mutex<Vec<Weak<ValidationLog>>>,
}

impl LayerSink {
    pub(crate) fn attach(&self, log: Weak<ValidationLog>) {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        logs.retain(|l| l.strong_count() > 0);
        logs.push(log);
    }

    pub(crate) fn error(&self, message: &str) {
        let logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        for log in logs.iter().filter_map(Weak::upgrade) {
            log.report(
                ValidationKind::Backend,
                format!("vulkan validation: {message}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn the_log_keeps_the_newest_256_and_counts_all() {
        let log = ValidationLog::default();
        for i in 0..300 {
            log.report(ValidationKind::EncoderState, format!("{i}"));
        }
        let kept = log.take();
        assert_eq!(kept.len(), LOG_CAPACITY);
        assert_eq!(kept[0].message, "44");
        assert_eq!(log.total(), 300);
        assert!(log.take().is_empty());
    }

    #[test]
    fn the_layer_sink_reaches_live_logs_only() {
        let sink = LayerSink::default();
        let kept = Arc::new(ValidationLog::default());
        let dropped = Arc::new(ValidationLog::default());
        sink.attach(Arc::downgrade(&kept));
        sink.attach(Arc::downgrade(&dropped));
        drop(dropped);
        sink.error("bad");
        let errors = kept.take();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].kind, ValidationKind::Backend);
        assert!(errors[0].message.contains("bad"));
    }
}
