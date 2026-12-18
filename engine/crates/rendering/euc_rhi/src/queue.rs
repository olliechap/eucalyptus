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

use crate::command::{CommandList, EncoderScratch, PassMark};
use crate::lost::LossState;
use crate::readback::{PendingRead, ReadbackRing, RingSlice};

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

/// The device's readback buffers in use by an in-place read or a staged write. A read claims its
/// buffer only while no write is between its check and its queued copy, and a write passes its
/// check only while no read holds the buffer, each in one locked step, so a staged copy never
/// lands in a buffer a read has mapped (RHI-38).
#[derive(Default)]
pub(crate) struct InPlace {
    /// Buffers mapped in place by a read not yet taken or dropped (RHI-27).
    pub(crate) reading: std::collections::HashSet<wgpu::Buffer>,
    /// Buffers a staged write has been checked for and not yet queued into, with how many such
    /// writes there are (a fill may write the same buffer again; RHI-38).
    pub(crate) writing: std::collections::HashMap<wgpu::Buffer, u32>,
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
    /// Readback buffers mapped in place, and those a staged write is being queued into, which
    /// exclude each other (RHI-27, RHI-38).
    pub(crate) in_place: Arc<Mutex<InPlace>>,
    /// Where the placed resources sit, for the aliasing check each submit runs (RHI-10b).
    pub(crate) placed: Mutex<crate::AliasTracker>,
    /// Placed resources alive: while 0, encoders note nothing for the check.
    pub(crate) placed_count: std::sync::atomic::AtomicUsize,
    /// The passes of the last [`BREADCRUMB_SUBMITS`] submits, by serial (RHI-08).
    breadcrumbs: Mutex<VecDeque<SubmitMarks>>,
    /// Encoder lists handed back by submitted command lists, for the next encoders (RHI-32).
    scratch: Mutex<Vec<EncoderScratch>>,
    lost_at: Mutex<Option<LostSnapshot>>,
    /// The device's waiting rules: on a page nothing here waits, and `completed` moves only
    /// through the queue's work-done callbacks (RHI-34).
    pub(crate) page: Arc<crate::page::PageWaits>,
}

/// Submits whose passes the timeline keeps for a device-lost report.
pub const BREADCRUMB_SUBMITS: usize = 64;

/// Encoder scratch lists the timeline keeps for reuse; more are dropped.
const SPARE_SCRATCH: usize = 64;

/// One submit's breadcrumbs. Its first `len` marks are the submit's; the rest are kept from an
/// older submit for their memory, so the ring copies a submit's marks in without allocating
/// once it has grown to fit (RHI-32).
#[derive(Default)]
struct SubmitMarks {
    serial: u64,
    len: usize,
    marks: Vec<PassMark>,
}

impl SubmitMarks {
    fn marks(&self) -> &[PassMark] {
        &self.marks[..self.len]
    }
}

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
            placed: Mutex::default(),
            placed_count: std::sync::atomic::AtomicUsize::new(0),
            breadcrumbs: Mutex::new(VecDeque::with_capacity(BREADCRUMB_SUBMITS)),
            scratch: Mutex::new(Vec::new()),
            lost_at: Mutex::new(None),
            page: Arc::new(crate::page::PageWaits::new(
                Arc::default(),
                wgpu::Backend::Noop,
            )),
        }
    }

    /// The timeline with its device's waiting rules (RHI-34); `new` gives a native device's.
    pub(crate) fn with_page(mut self, page: Arc<crate::page::PageWaits>) -> Self {
        self.page = page;
        self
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
                .map(|b| b.iter().map(|s| (s.serial, s.marks().to_vec())).collect())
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
        self.submit_marked(buffers, &[])
    }

    pub(crate) fn submit_marked<'a>(
        &self,
        buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
        passes: impl IntoIterator<Item = &'a PassMark>,
    ) -> u64 {
        self.submit_marked_reading(buffers, passes, None, []).0
    }

    /// An encoder's lists: a submitted list's, emptied, or new ones (RHI-32).
    pub(crate) fn take_scratch(&self) -> EncoderScratch {
        self.scratch
            .lock()
            .ok()
            .and_then(|mut spare| spare.pop())
            .unwrap_or_default()
    }

    /// Keeps a list's scratch for the next encoder, once the pipelines it bound are settled
    /// against `serial`, its submit (0 when nothing was submitted; RHI-25).
    pub(crate) fn return_scratch(&self, mut scratch: EncoderScratch, serial: u64) {
        scratch
            .pipelines
            .settle(crate::pipeline::ListEnd::Submitted(serial));
        scratch.reset();
        if let Ok(mut spare) = self.scratch.lock()
            && spare.len() < SPARE_SCRATCH
        {
            spare.push(scratch);
        }
    }

    /// As [`Self::submit_marked`], and when `read` is given, places an in-stream readback slice
    /// of its bytes under the submit lock and records its copy as the submit's last command
    /// buffer. Returns the slice too, or `None` when nothing was submitted or the slice could
    /// not be placed. `in_stream` are the in-stream reads the `buffers` record (RHI-26): the submit
    /// settles them, with the slice's and any handed out with `into_wgpu`, before the ring's
    /// `after_submit`, so their chunks map at this submit once nothing else is owed.
    pub(crate) fn submit_marked_reading<'a, 'r>(
        &self,
        buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
        passes: impl IntoIterator<Item = &'a PassMark>,
        read: Option<InStreamRead<'_>>,
        in_stream: impl IntoIterator<Item = &'r PendingRead>,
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
        if let Some(slice) = &slice {
            self.readback.settle(slice.chunk, slice.generation);
        }
        for read in in_stream {
            read.submitted(&self.readback, serial);
        }
        self.readback.settle_handed(serial);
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
            // The oldest submit's slot takes this one's marks, over its own kept memory.
            let mut slot = if breadcrumbs.len() >= BREADCRUMB_SUBMITS {
                breadcrumbs.pop_front().unwrap_or_default()
            } else {
                SubmitMarks::default()
            };
            slot.serial = serial;
            slot.len = 0;
            for pass in passes {
                match slot.marks.get_mut(slot.len) {
                    Some(kept) => kept.copy_from(pass),
                    None => slot.marks.push(pass.clone()),
                }
                slot.len += 1;
            }
            breadcrumbs.push_back(slot);
        }
        // wgpu 31: `None` is a submission that never reached the driver (a lost device), so
        // there is no index to wait on; a wait for its serial polls the device as a whole.
        if let (Some(index), Ok(mut indices)) = (index, self.indices.lock()) {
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
        // On a page WebGPU's poll returns at once whatever it is asked, so a wait would mark
        // work complete that the GPU has not finished (RHI-34).
        if self.page.on_page() {
            return Err(self.page.refuse(
                "a GPU wait",
                "Device::poll, then Fence::completed_value or Device::completed_serial",
            ));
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
        if self.page.on_page() {
            return Err(self.page.refuse(
                "Device::wait_idle",
                "Device::poll, then Device::completed_serial",
            ));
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
        let mut buffers = Vec::with_capacity(lists.len());
        let mut scratches = Vec::with_capacity(lists.len());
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
            if list
                .scratch
                .mapped_writes
                .iter()
                .any(|b| reading.reading.contains(b))
            {
                self.errors.report(
                    ValidationKind::EncoderState,
                    "command list writes a buffer with an in-place read outstanding; it was not \
                     submitted",
                );
                continue;
            }
            buffers.push(list.raw);
            scratches.push(list.scratch);
        }
        if scratches.iter().any(|s| !s.aliases.is_empty()) {
            self.check_aliasing(scratches.iter().flat_map(|s| s.aliases.iter().copied()));
        }
        let (serial, _) = self.timeline.submit_marked_reading(
            buffers,
            scratches.iter().flat_map(EncoderScratch::marks),
            None,
            scratches.iter().flat_map(|s| s.reads.iter()),
        );
        drop(reading);
        for scratch in scratches {
            self.timeline.return_scratch(scratch, serial);
        }
        for (fence, value) in signals {
            if let Err(error) = fence.signal(*value, serial) {
                self.errors.push(error.clone());
                return Err(RhiError::Validation(error));
            }
        }
        Ok(serial)
    }

    /// Runs the aliasing rule over one submit's uses of placed resources, in list order, and
    /// logs each pair used at once without an aliasing barrier (RHI-10b). The submit still runs.
    fn check_aliasing(&self, events: impl Iterator<Item = crate::AliasEvent>) {
        let events: Vec<crate::AliasEvent> = events.collect();
        let placed = self
            .timeline
            .placed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        placed.check(&events, |earlier, later| {
            self.errors.report(
                ValidationKind::Aliasing,
                format!(
                    "{later:?} is used after {earlier:?} in one submit, and their memory \
                     overlaps; record Barrier::Aliasing {{ after: {later:?} }} between them"
                ),
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::PipelineHandle;
    use crate::Device;

    fn mark(name: &str, pipelines: &[u32]) -> PassMark {
        PassMark {
            name: name.into(),
            pipelines: pipelines
                .iter()
                .map(|&p| PipelineHandle(u64::from(p)))
                .collect(),
            dropped: pipelines.len() as u32 / 2,
        }
    }

    /// RHI-32: once the ring is full, a submit's breadcrumbs are copied over the oldest slot's
    /// kept marks, and the snapshot shows exactly that submit's passes, not the slot's old ones.
    #[test]
    fn the_breadcrumb_ring_reuses_its_slots_and_keeps_only_each_submits_passes() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let timeline = &device.shared.timeline;
        let wide = [
            mark("a wide submit's first pass", &[1, 2, 3]),
            mark("second", &[4]),
            mark("third", &[]),
        ];
        let first = timeline.submit_marked([], &wide);
        for _ in 1..BREADCRUMB_SUBMITS {
            timeline.submit_marked([], &wide[..1]);
        }
        // The ring is full: this one lands in the first submit's slot.
        let narrow = [mark("n", &[9])];
        let last = timeline.submit_marked([], &narrow);
        assert_eq!(last, first + BREADCRUMB_SUBMITS as u64);
        {
            let ring = timeline.breadcrumbs.lock().unwrap();
            assert_eq!(ring.len(), BREADCRUMB_SUBMITS);
            let newest = ring.back().unwrap();
            assert_eq!(newest.serial, last);
            assert_eq!(newest.marks(), narrow);
            assert_eq!(
                newest.marks.len(),
                3,
                "the old slot's marks are kept as spares"
            );
            assert!(newest.marks[0].name.capacity() >= wide[0].name.len());
        }
        assert!(timeline.mark_lost("test"));
        let snapshot = timeline.lost_snapshot().unwrap();
        assert_eq!(snapshot.breadcrumbs.len(), BREADCRUMB_SUBMITS);
        assert_eq!(snapshot.breadcrumbs.first().unwrap().0, first + 1);
        assert_eq!(
            snapshot.breadcrumbs.last().unwrap(),
            &(last, narrow.to_vec())
        );
    }
}
