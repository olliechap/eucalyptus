//! The engine's own validation records.
//!
//! Recording never panics on a bad handle or a call in the wrong state. The command is skipped
//! and a coded [`RhiValidationError`] goes into the device's log, which agents and tests read with
//! [`crate::Device::take_validation_errors`]. Errors that `wgpu` itself reports outside an error
//! scope land in the same log with [`ValidationKind::Backend`].

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// What kind of rule a call broke. The `code` of each kind is stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValidationKind {
    /// A handle that was never created, or whose resource was destroyed.
    InvalidHandle,
    /// A call made in the wrong encoder state, such as a draw outside a render pass.
    EncoderState,
    /// A barrier whose `before` state is not the state the resource is in.
    BarrierMismatch,
    /// Push constants larger than the pipeline declares or than 128 bytes.
    PushConstants,
    /// A queue wait on a fence value no submit has signalled yet.
    FenceOrder,
    /// A pipeline that is not ready was bound.
    PipelineNotReady,
    /// The backend (`wgpu`) rejected a call.
    Backend,
    /// A feature the adapter does not have was used, or a blocking call was made on a page
    /// (RHI-34).
    Unsupported,
    /// The GPU ran out of memory: on a page, where creation pushes no error scope, the
    /// uncaptured-error handler reports it so (RHI-34).
    OutOfMemory,
    /// Placed resources whose memory overlaps were used in one submit without an aliasing
    /// barrier between them, or a transient heap was misused (RHI-10b).
    Aliasing,
}

impl ValidationKind {
    /// Stable numeric code, listed in the crate docs.
    pub fn code(self) -> u32 {
        match self {
            ValidationKind::InvalidHandle => 1,
            ValidationKind::EncoderState => 2,
            ValidationKind::BarrierMismatch => 3,
            ValidationKind::PushConstants => 4,
            ValidationKind::FenceOrder => 5,
            ValidationKind::PipelineNotReady => 6,
            ValidationKind::Backend => 7,
            ValidationKind::Unsupported => 8,
            ValidationKind::OutOfMemory => 9,
            ValidationKind::Aliasing => 10,
        }
    }
}

/// One broken rule, in words, with a stable code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RhiValidationError {
    pub code: u32,
    pub kind: ValidationKind,
    pub message: String,
}

impl RhiValidationError {
    pub fn new(kind: ValidationKind, message: impl Into<String>) -> Self {
        Self {
            code: kind.code(),
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for RhiValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RHI{:03} {:?}: {}", self.code, self.kind, self.message)
    }
}

/// Most errors the log keeps before it drops the oldest.
const LOG_CAPACITY: usize = 256;

/// Errors a device-lost report carries: the newest ones, whether or not they were taken.
pub const RECENT_ERRORS: usize = 64;

#[derive(Default)]
pub(crate) struct ErrorLog {
    errors: Mutex<Vec<RhiValidationError>>,
    /// The last [`RECENT_ERRORS`], kept when [`ErrorLog::take`] drains `errors`.
    recent: Mutex<std::collections::VecDeque<RhiValidationError>>,
    total: AtomicU64,
}

impl ErrorLog {
    pub(crate) fn push(&self, error: RhiValidationError) {
        self.total.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut recent) = self.recent.lock() {
            if recent.len() >= RECENT_ERRORS {
                recent.pop_front();
            }
            recent.push_back(error.clone());
        }
        if let Ok(mut errors) = self.errors.lock() {
            if errors.len() >= LOG_CAPACITY {
                errors.remove(0);
            }
            errors.push(error);
        }
    }

    pub(crate) fn report(&self, kind: ValidationKind, message: impl Into<String>) {
        self.push(RhiValidationError::new(kind, message));
    }

    pub(crate) fn take(&self) -> Vec<RhiValidationError> {
        self.errors
            .lock()
            .map(|mut errors| std::mem::take(&mut *errors))
            .unwrap_or_default()
    }

    /// The newest errors, oldest first, without taking them.
    pub(crate) fn recent(&self) -> Vec<RhiValidationError> {
        self.recent
            .lock()
            .map(|recent| recent.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }
}
