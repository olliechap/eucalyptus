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

use crate::command::CommandList;
use crate::staging::{self, StagingRing};
use crate::validation::{ErrorLog, RhiValidationError, ValidationKind};
use crate::RhiError;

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
    /// Serial of the newest submit; 0 before any.
    submitted: Mutex<u64>,
    completed: Arc<AtomicU64>,
    indices: Mutex<VecDeque<(u64, wgpu::SubmissionIndex)>>,
}

impl Timeline {
    /// `completed` is shared with `staging`, which reads it to retire chunks.
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        errors: Arc<ErrorLog>,
        staging: Arc<StagingRing>,
        completed: Arc<AtomicU64>,
    ) -> Self {
        Self {
            device,
            queue,
            errors,
            staging,
            submitted: Mutex::new(0),
            completed,
            indices: Mutex::new(VecDeque::new()),
        }
    }

    pub(crate) fn submitted(&self) -> u64 {
        self.submitted.lock().map(|s| *s).unwrap_or(0)
    }

    pub(crate) fn completed(&self) -> u64 {
        self.completed.load(Ordering::Acquire)
    }

    /// Submits raw command buffers as one serial and returns it, after the staging ring's
    /// pending uploads. Returns 0, and submits nothing, inside a staging fill closure.
    pub(crate) fn submit_raw(&self, buffers: Vec<wgpu::CommandBuffer>) -> u64 {
        if staging::inside_fill() {
            self.errors.report(
                ValidationKind::EncoderState,
                "submit inside a staging fill closure",
            );
            return 0;
        }
        let Ok(mut submitted) = self.submitted.lock() else {
            return 0;
        };
        let index = match self.staging.before_submit() {
            Some(uploads) => self.queue.submit(std::iter::once(uploads).chain(buffers)),
            None => self.queue.submit(buffers),
        };
        *submitted += 1;
        let serial = *submitted;
        self.staging.after_submit(serial);
        let completed = Arc::clone(&self.completed);
        self.queue.on_submitted_work_done(move || {
            completed.fetch_max(serial, Ordering::AcqRel);
        });
        if let Ok(mut indices) = self.indices.lock() {
            indices.push_back((serial, index));
            while indices.len() > 64 {
                indices.pop_front();
            }
        }
        serial
    }

    /// Ends the staging ring's frame at the newest serial, inside the submit lock so no submit
    /// can use a pinned chunk once its map is issued.
    pub(crate) fn end_staging_frame(&self) {
        let Ok(submitted) = self.submitted.lock() else {
            return;
        };
        self.staging.end_frame(*submitted);
    }

    /// Checks for finished work without blocking.
    pub(crate) fn poll(&self) {
        if let Err(err) = self.device.poll(wgpu::PollType::Poll) {
            self.errors
                .report(ValidationKind::Backend, format!("poll: {err}"));
        }
    }

    /// Blocks until `serial` is done, or `timeout` passes.
    pub(crate) fn wait(&self, serial: u64, timeout: Option<Duration>) -> Result<(), RhiError> {
        if serial == 0 || self.completed() >= serial {
            return Ok(());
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
        match self.device.poll(poll) {
            Ok(_) => {
                self.completed.fetch_max(serial, Ordering::AcqRel);
                Ok(())
            }
            Err(wgpu::PollError::Timeout) => Err(RhiError::Timeout),
            Err(err) => Err(RhiError::Device(err.to_string())),
        }
    }

    pub(crate) fn wait_idle(&self) -> Result<(), RhiError> {
        let serial = self.submitted();
        match self.device.poll(wgpu::PollType::wait_indefinitely()) {
            Ok(_) => {
                self.completed.fetch_max(serial, Ordering::AcqRel);
                Ok(())
            }
            Err(err) => Err(RhiError::Device(err.to_string())),
        }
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
        let serial = self
            .timeline
            .submit_raw(lists.into_iter().map(|list| list.raw).collect());
        for (fence, value) in signals {
            if let Err(error) = fence.signal(*value, serial) {
                self.errors.push(error.clone());
                return Err(RhiError::Validation(error));
            }
        }
        Ok(serial)
    }
}
