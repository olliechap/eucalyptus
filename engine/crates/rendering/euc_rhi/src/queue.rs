//! Queues, the submission timeline and fences.
//!
//! `wgpu` has one queue. [`QueueKind::AsyncCompute`] and [`QueueKind::Copy`] queues are views of
//! it, so work runs in submission order and the render graph can still schedule as if they were
//! separate. Every submit gets the next serial on the device timeline; a [`Fence`] maps its
//! values to those serials, which is how the spec's timeline fences work on this backend.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::command::{CommandList, PassMark};
use crate::lost::LossState;
use crate::readback::{ReadbackRing, RingSlice};

use crate::staging::{self, StagingRing};
use crate::validation::{ErrorLog, RhiValidationError, ValidationKind};
use crate::RhiError;

/// An in-stream readback's size and the copy that fills its slice (the chunk buffer, the
/// slice's offset).
pub(crate) type InStreamRead<'a> = (
    u64,
    &'a mut dyn FnMut(&mut wgpu::CommandEncoder, &wgpu::Buffer, u64),
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QueueKind {
    Graphics,
    AsyncCompute,
    Copy,
}

/// The device's submission counter and what the GPU has finished.
pub(crate) struct Timeline {
    device: wgpu::Device,
    queue: wgpu::Queue,
    errors: Arc<ErrorLog>,
    /// Every upload's staging; each submit closes its open chunks and runs its pending copies
    /// first.
    pub(crate) staging: Arc<StagingRing>,
    /// Every readback's chunks; each submit closes its open chunks and runs its pending copies
    /// right after staging's.
    pub(crate) readback: Arc<ReadbackRing>,
    /// Serial of the newest submit; 0 before any.
    submitted: Mutex<u64>,
    completed: Arc<AtomicU64>,
    indices: Mutex<VecDeque<(u64, wgpu::SubmissionIndex)>>,
    /// Set once the device is lost; from then on nothing is submitted and `completed` stays
    /// where it was.
    pub(crate) loss: Arc<LossState>,
    /// Readback buffers mapped in place by a read not yet taken or dropped (RHI-27).
    pub(crate) in_place: Arc<Mutex<std::collections::HashSet<wgpu::Buffer>>>,
    /// The passes of the last [`BREADCRUMB_SUBMITS`] submits, by serial (RHI-08).
    breadcrumbs: Mutex<VecDeque<(u64, Vec<PassMark>)>>,
    lost_at: Mutex<Option<LostSnapshot>>,
}

/// Submits whose passes the timeline keeps for a device-lost report.
pub const BREADCRUMB_SUBMITS: usize = 64;

/// The timeline when the device was lost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LostSnapshot {
    pub(crate) reason: String,
    pub(crate) completed: u64,
    pub(crate) submitted: u64,
    pub(crate) breadcrumbs: Vec<(u64, Vec<PassMark>)>,
}

impl Timeline {
    /// `completed` is shared with `staging`, which reads it to retire chunks.
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        errors: Arc<ErrorLog>,
        staging: Arc<StagingRing>,
        readback: Arc<ReadbackRing>,
        completed: Arc<AtomicU64>,
        loss: Arc<LossState>,
    ) -> Self {
        Self {
            device,
            queue,
            errors,
            staging,
            readback,
            submitted: Mutex::new(0),
            completed,
            indices: Mutex::new(VecDeque::new()),
            loss,
            in_place: Arc::default(),
            breadcrumbs: Mutex::new(VecDeque::new()),
            lost_at: Mutex::new(None),
        }
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.loss.is_lost()
    }

    /// Marks the device lost and snapshots the serials and breadcrumbs, so work the dying
    /// device reports done afterwards does not move them. Returns false when it was already
    /// lost.
    pub(crate) fn mark_lost(&self, reason: &str) -> bool {
        if !self.loss.mark(reason) {
            return false;
        }
        self.take_snapshot();
        true
    }

    /// Records the snapshot if none is. The driver may report the loss from inside a submit or
    /// a poll on this thread, so the locks are only tried: a submit in progress lands no
    /// breadcrumbs.
    fn take_snapshot(&self) -> Option<LostSnapshot> {
        let mut lost_at = self.lost_at.try_lock().ok()?;
        if lost_at.is_none() {
            let breadcrumbs: Vec<(u64, Vec<PassMark>)> = self
                .breadcrumbs
                .try_lock()
                .map(|b| b.iter().cloned().collect())
                .unwrap_or_default();
            let submitted = self
                .submitted
                .try_lock()
                .map(|s| *s)
                .unwrap_or_else(|_| breadcrumbs.last().map_or(0, |(serial, _)| *serial));
            *lost_at = Some(LostSnapshot {
                reason: self.loss.reason(),
                completed: self.completed(),
                submitted,
                breadcrumbs,
            });
        }
        lost_at.clone()
    }

    /// The snapshot, taken now if a loss came in (the driver's callback, a caught poll panic)
    /// without one. `Some` whenever the device is lost.
    pub(crate) fn lost_snapshot(&self) -> Option<LostSnapshot> {
        if !self.is_lost() {
            return None;
        }
        self.take_snapshot().or_else(|| {
            Some(LostSnapshot {
                reason: self.loss.reason(),
                completed: self.completed(),
                submitted: self.submitted(),
                breadcrumbs: Vec::new(),
            })
        })
    }

    pub(crate) fn submitted(&self) -> u64 {
        self.submitted.lock().map(|s| *s).unwrap_or(0)
    }

    pub(crate) fn completed(&self) -> u64 {
        self.completed.load(Ordering::Acquire)
    }

    /// Submits raw command buffers as one serial and returns it, after the staging ring's
    /// pending uploads, keeping `passes` as its breadcrumbs. Returns 0, and submits nothing,
    /// inside a staging fill closure or once the device is lost.
    pub(crate) fn submit_raw(&self, buffers: Vec<wgpu::CommandBuffer>) -> u64 {
        self.submit_marked(buffers, Vec::new())
    }

    pub(crate) fn submit_marked(
        &self,
        buffers: Vec<wgpu::CommandBuffer>,
        passes: Vec<PassMark>,
    ) -> u64 {
        self.submit_marked_reading(buffers, passes, None).0
    }

    /// As [`Self::submit_marked`], and when `read` is given, places an in-stream readback slice
    /// of its bytes under the submit lock and records its copy as the submit's last command
    /// buffer, so no other submit or frame end can map the slice's chunk before the copy is
    /// submitted. Returns the slice too, or `None` when nothing was submitted or the slice
    /// could not be placed.
    pub(crate) fn submit_marked_reading(
        &self,
        buffers: Vec<wgpu::CommandBuffer>,
        passes: Vec<PassMark>,
        read: Option<InStreamRead<'_>>,
    ) -> (u64, Option<RingSlice>) {
        if self.is_lost() {
            return (0, None);
        }
        if staging::inside_fill() {
            self.errors.report(
                ValidationKind::EncoderState,
                "submit inside a staging fill closure",
            );
            return (0, None);
        }
        let Ok(mut submitted) = self.submitted.lock() else {
            return (0, None);
        };
        if self.is_lost() {
            return (0, None);
        }
        let (slice, copy) = match read {
            Some((bytes, record)) => match self
                .readback
                .alloc_in_stream(bytes, |e, b, o| record(e, b, o))
            {
                Ok((slice, copy)) => (Some(slice), Some(copy)),
                Err(_) => (None, None),
            },
            None => (None, None),
        };
        let uploads = self.staging.before_submit();
        let reads = self.readback.before_submit();
        let index = self
            .queue
            .submit(uploads.into_iter().chain(reads).chain(buffers).chain(copy));
        *submitted += 1;
        let serial = *submitted;
        self.staging.after_submit(serial);
        self.readback.after_submit(serial);
        let completed = Arc::clone(&self.completed);
        let loss = Arc::clone(&self.loss);
        self.queue.on_submitted_work_done(move || {
            // A dying device runs its pending callbacks; they do not mean the work finished.
            if !loss.is_lost() {
                completed.fetch_max(serial, Ordering::AcqRel);
            }
        });
        if let Ok(mut breadcrumbs) = self.breadcrumbs.lock() {
            breadcrumbs.push_back((serial, passes));
            while breadcrumbs.len() > BREADCRUMB_SUBMITS {
                breadcrumbs.pop_front();
            }
        }
        if let Ok(mut indices) = self.indices.lock() {
            indices.push_back((serial, index));
            while indices.len() > 64 {
                indices.pop_front();
            }
        }
        (serial, slice)
    }

    /// Ends the staging and readback rings' frames at the newest serial, inside the submit lock
    /// so no submit can use a pinned chunk once its map is issued.
    pub(crate) fn end_staging_frame(&self) {
        let Ok(submitted) = self.submitted.lock() else {
            return;
        };
        self.staging.end_frame(*submitted);
        self.readback.end_frame(*submitted);
    }

    /// Checks for finished work without blocking.
    pub(crate) fn poll(&self) {
        if let Some(Err(err)) = self.loss.poll(&self.device, wgpu::PollType::Poll) {
            self.errors
                .report(ValidationKind::Backend, format!("poll: {err}"));
        }
    }

    /// Blocks until `serial` is done, or `timeout` passes.
    pub(crate) fn wait(&self, serial: u64, timeout: Option<Duration>) -> Result<(), RhiError> {
        if serial == 0 || self.completed() >= serial {
            return Ok(());
        }
        if let Some(lost) = self.lost_error() {
            return Err(lost);
        }
        if serial > self.submitted() {
            return Err(RhiError::Validation(RhiValidationError::new(
                ValidationKind::FenceOrder,
                format!("wait for serial {serial}, which was never submitted"),
            )));
        }
        let index = self.indices.lock().ok().and_then(|indices| {
            indices
                .iter()
                .find(|(s, _)| *s >= serial)
                .map(|(_, index)| index.clone())
        });
        let poll = wgpu::PollType::Wait {
            submission_index: index,
            timeout,
        };
        let result = self.loss.poll(&self.device, poll);
        let Some(result) = result else {
            return Err(self
                .lost_error()
                .unwrap_or(RhiError::DeviceLost(String::new())));
        };
        match result {
            Ok(_) => {
                self.completed.fetch_max(serial, Ordering::AcqRel);
                Ok(())
            }
            Err(wgpu::PollError::Timeout) => Err(RhiError::Timeout),
            Err(err) => Err(RhiError::Device(err.to_string())),
        }
    }

    pub(crate) fn wait_idle(&self) -> Result<(), RhiError> {
        if let Some(lost) = self.lost_error() {
            return Err(lost);
        }
        let serial = self.submitted();
        let result = self
            .loss
            .poll(&self.device, wgpu::PollType::wait_indefinitely());
        let Some(result) = result else {
            return Err(self
                .lost_error()
                .unwrap_or(RhiError::DeviceLost(String::new())));
        };
        match result {
            Ok(_) => {
                self.completed.fetch_max(serial, Ordering::AcqRel);
                Ok(())
            }
            Err(err) => Err(RhiError::Device(err.to_string())),
        }
    }

    /// [`RhiError::DeviceLost`] with the loss's reason, once the device is lost.
    pub(crate) fn lost_error(&self) -> Option<RhiError> {
        if !self.is_lost() {
            return None;
        }
        Some(RhiError::DeviceLost(self.loss.reason()))
    }
}

/// A timeline fence: a counter the GPU raises as submits that signal it finish.
#[derive(Clone)]
pub struct Fence {
    inner: Arc<FenceInner>,
}

struct FenceInner {
    initial: u64,
    /// `(value, serial)` pairs in signal order.
    signals: Mutex<Vec<(u64, u64)>>,
    timeline: Arc<Timeline>,
}

impl Fence {
    pub(crate) fn new(initial: u64, timeline: Arc<Timeline>) -> Self {
        Self {
            inner: Arc::new(FenceInner {
                initial,
                signals: Mutex::new(Vec::new()),
                timeline,
            }),
        }
    }

    /// The highest value a submit has promised to signal.
    pub fn signalled_value(&self) -> u64 {
        self.inner
            .signals
            .lock()
            .ok()
            .and_then(|s| s.last().map(|(v, _)| *v))
            .unwrap_or(self.inner.initial)
    }

    /// The highest value whose submit has finished on the GPU.
    pub fn completed_value(&self) -> u64 {
        self.inner.timeline.poll();
        let done = self.inner.timeline.completed();
        let Ok(signals) = self.inner.signals.lock() else {
            return self.inner.initial;
        };
        signals
            .iter()
            .filter(|(_, serial)| *serial <= done)
            .map(|(value, _)| *value)
            .max()
            .unwrap_or(self.inner.initial)
            .max(self.inner.initial)
    }

    /// Blocks until the fence reaches `value`. Do not call on the main thread in shipping
    /// builds.
    pub fn wait(&self, value: u64, timeout: Duration) -> Result<(), RhiError> {
        if value <= self.inner.initial {
            return Ok(());
        }
        let serial = {
            let Ok(signals) = self.inner.signals.lock() else {
                return Err(RhiError::Device("fence lock poisoned".into()));
            };
            signals.iter().find(|(v, _)| *v >= value).map(|(_, s)| *s)
        };
        match serial {
            Some(serial) => self.inner.timeline.wait(serial, Some(timeout)),
            None => Err(RhiError::Validation(RhiValidationError::new(
                ValidationKind::FenceOrder,
                format!("wait for fence value {value}, which no submit signals"),
            ))),
        }
    }

    fn signal(&self, value: u64, serial: u64) -> Result<(), RhiValidationError> {
        let Ok(mut signals) = self.inner.signals.lock() else {
            return Err(RhiValidationError::new(
                ValidationKind::FenceOrder,
                "fence lock poisoned",
            ));
        };
        let last = signals.last().map_or(self.inner.initial, |(v, _)| *v);
        if value <= last {
            return Err(RhiValidationError::new(
                ValidationKind::FenceOrder,
                format!("fence signalled with {value}, not above {last}"),
            ));
        }
        signals.push((value, serial));
        Ok(())
    }
}

/// A queue to submit command lists to.
#[derive(Clone)]
pub struct Queue {
    kind: QueueKind,
    timeline: Arc<Timeline>,
    errors: Arc<ErrorLog>,
}

impl Queue {
    pub(crate) fn new(kind: QueueKind, timeline: Arc<Timeline>, errors: Arc<ErrorLog>) -> Self {
        Self {
            kind,
            timeline,
            errors,
        }
    }

    pub fn kind(&self) -> QueueKind {
        self.kind
    }

    /// Submits command lists in order. Each wait must be on a value an earlier submit signals;
    /// each signal must raise its fence. Returns the timeline serial of this submit.
    pub fn submit(
        &self,
        lists: Vec<CommandList>,
        waits: &[(Fence, u64)],
        signals: &[(Fence, u64)],
    ) -> Result<u64, RhiError> {
        let refuse = |message: String| {
            let error = RhiValidationError::new(ValidationKind::EncoderState, message);
            self.errors.push(error.clone());
            Err(RhiError::Validation(error))
        };
        if let Some(lost) = self.timeline.lost_error() {
            return Err(lost);
        }
        if staging::inside_fill() {
            return refuse("submit inside a staging fill closure".into());
        }
        let frame = self.timeline.staging.frame();
        for list in &lists {
            if let Some(copied) = list.staging_frame
                && copied != frame
            {
                return refuse(format!(
                    "command list copies a staging slice from frame {copied}; the ring is at \
                     frame {frame}"
                ));
            }
        }
        for (fence, value) in waits {
            if fence.signalled_value() < *value {
                let error = RhiValidationError::new(
                    ValidationKind::FenceOrder,
                    format!(
                        "submit waits for fence value {value}, but only {} is signalled",
                        fence.signalled_value()
                    ),
                );
                self.errors.push(error.clone());
                return Err(RhiError::Validation(error));
            }
        }
        for list in &lists {
            if list.queue != self.kind {
                self.errors.report(
                    ValidationKind::EncoderState,
                    format!(
                        "command list recorded for {:?} submitted to {:?}",
                        list.queue, self.kind
                    ),
                );
            }
        }
        let mut passes = Vec::new();
        let mut buffers = Vec::with_capacity(lists.len());
        // Held until wgpu has the submit, so no in-place read can start on another thread
        // between the check and the submit (RHI-27 review). Starting a read takes this lock,
        // and nothing wgpu runs inside a submit does.
        let reading = self
            .timeline
            .in_place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for list in lists {
            // A list that writes a buffer read in place since it was recorded would fail the
            // whole submit in wgpu: it alone is refused, and the rest runs (RHI-27).
            if list.mapped_writes.iter().any(|b| reading.contains(b)) {
                self.errors.report(
                    ValidationKind::EncoderState,
                    "command list writes a buffer with an in-place read outstanding; it was not \
                     submitted",
                );
                continue;
            }
            passes.extend(list.passes);
            buffers.push(list.raw);
        }
        let serial = self.timeline.submit_marked(buffers, passes);
        drop(reading);
        for (fence, value) in signals {
            if let Err(error) = fence.signal(*value, serial) {
                self.errors.push(error.clone());
                return Err(RhiError::Validation(error));
            }
        }
        Ok(serial)
    }
}
