//! The device timeline and its queues: every submit, on any queue, takes the next serial of one
//! device-wide counter and signals it on its queue's timeline semaphore; the completed serial is
//! the newest one with every serial before it finished. Timeline [`Fence`]s are timeline
//! semaphores of their own, waited on and signalled by submits with `euc_rhi`'s ordering rules.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ash::vk;
use euc_rhi::{QueueKind, RhiError, RhiValidationError, ValidationKind};

use crate::command::CommandList;
use crate::device::{Device, Shared};

/// A timeout as Vulkan's nanoseconds; `None` waits for ever.
fn timeout_ns(timeout: Option<Duration>) -> u64 {
    timeout.map_or(u64::MAX, |t| {
        u64::try_from(t.as_nanos()).unwrap_or(u64::MAX)
    })
}

/// A timeline semaphore at `initial`.
fn timeline_semaphore(raw: &ash::Device, initial: u64) -> Result<vk::Semaphore, vk::Result> {
    let mut kind = vk::SemaphoreTypeCreateInfo::default()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(initial);
    let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
    // SAFETY: the device has the `timelineSemaphore` feature on (Device::create), which a
    // timeline semaphore needs (VUID-VkSemaphoreTypeCreateInfo-timelineSemaphore-03252).
    unsafe { raw.create_semaphore(&info, None) }
}

/// One Vulkan queue: the handle (externally synchronised, so behind a lock), its timeline
/// semaphore, and the serials submitted to it that the GPU has not finished.
pub(crate) struct PhysQueue {
    raw: Mutex<vk::Queue>,
    pub family: u32,
    semaphore: vk::Semaphore,
    pending: Mutex<VecDeque<u64>>,
}

impl PhysQueue {
    pub(crate) fn new(
        raw: &ash::Device,
        queue: vk::Queue,
        family: u32,
    ) -> Result<Self, vk::Result> {
        Ok(Self {
            raw: Mutex::new(queue),
            family,
            semaphore: timeline_semaphore(raw, 0)?,
            pending: Mutex::new(VecDeque::new()),
        })
    }

    /// # Safety
    /// No submitted batch may still use the semaphore, and `raw` is the device that made it.
    pub(crate) unsafe fn destroy(&self, raw: &ash::Device) {
        // SAFETY: the caller's contract (VUID-vkDestroySemaphore-semaphore-05149).
        unsafe { raw.destroy_semaphore(self.semaphore, None) };
    }
}

/// The device's submission counter, its queues, and its loss state.
pub(crate) struct Timeline {
    pub queues: Vec<PhysQueue>,
    /// Serial of the newest submit; 0 before any. Held across `vkQueueSubmit2`, so serials
    /// reach every queue in order and fence signals stay in serial order.
    submitted: Mutex<u64>,
    /// The newest completed serial seen, never moving back; frozen at a loss.
    completed: AtomicU64,
    lost: AtomicBool,
    lost_reason: Mutex<Option<String>>,
    /// Fence semaphores dropped while a submit may still use them, with that submit's serial.
    retired: Mutex<Vec<(u64, vk::Semaphore)>>,
}

impl Timeline {
    pub(crate) fn new(queues: Vec<PhysQueue>) -> Self {
        Self {
            queues,
            submitted: Mutex::new(0),
            completed: AtomicU64::new(0),
            lost: AtomicBool::new(false),
            lost_reason: Mutex::new(None),
            retired: Mutex::new(Vec::new()),
        }
    }

    /// The submit lock, held by every submit across `vkQueueSubmit2`.
    pub(crate) fn lock_submitted(&self) -> std::sync::MutexGuard<'_, u64> {
        self.submitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The newest completed serial seen, without reading the GPU (or taking the submit lock).
    pub(crate) fn completed_cached(&self) -> u64 {
        self.completed.load(Ordering::Acquire)
    }

    pub(crate) fn submitted(&self) -> u64 {
        *self
            .submitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Marks the device lost with `reason`, freezing the completed serial at `completed`; true
    /// the first time.
    pub(crate) fn mark_lost(&self, reason: &str, completed: u64) -> bool {
        let mut slot = self
            .lost_reason
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.is_some() {
            return false;
        }
        *slot = Some(reason.to_owned());
        self.completed.fetch_max(completed, Ordering::AcqRel);
        self.lost.store(true, Ordering::Release);
        true
    }

    pub(crate) fn lost_error(&self) -> Option<RhiError> {
        if !self.is_lost() {
            return None;
        }
        let reason = self
            .lost_reason
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_default();
        Some(RhiError::DeviceLost(reason))
    }

    fn retire_semaphore(&self, serial: u64, semaphore: vk::Semaphore) {
        self.retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((serial, semaphore));
    }

    /// Destroys retired fence semaphores whose last submit has completed.
    pub(crate) fn collect_semaphores(&self, raw: &ash::Device, completed: u64) {
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        retired.retain(|&(serial, semaphore)| {
            if serial > completed {
                return true;
            }
            // SAFETY: every submit that used the semaphore has completed (its serial is at most
            // the completed serial), VUID-vkDestroySemaphore-semaphore-05149.
            unsafe { raw.destroy_semaphore(semaphore, None) };
            false
        });
    }

    /// # Safety
    /// The device is idle (or lost) and `raw` made every semaphore here.
    pub(crate) unsafe fn destroy(&self, raw: &ash::Device) {
        let retired =
            std::mem::take(&mut *self.retired.lock().unwrap_or_else(PoisonError::into_inner));
        for (_, semaphore) in retired {
            // SAFETY: the caller's contract: nothing on the GPU uses it any more.
            unsafe { raw.destroy_semaphore(semaphore, None) };
        }
        for queue in &self.queues {
            // SAFETY: as above.
            unsafe { queue.destroy(raw) };
        }
    }
}

impl Shared {
    fn lose(&self, what: &str) -> RhiError {
        let reason = format!("{what}: VK_ERROR_DEVICE_LOST");
        if self
            .timeline
            .mark_lost(&reason, self.timeline.completed.load(Ordering::Acquire))
        {
            self.errors
                .report(ValidationKind::Backend, format!("device lost: {reason}"));
        }
        self.timeline
            .lost_error()
            .unwrap_or(RhiError::DeviceLost(reason))
    }

    /// The newest serial the GPU has finished with every serial before it. Reads each queue's
    /// semaphore; never waits.
    pub(crate) fn completed(&self) -> u64 {
        let timeline = &self.timeline;
        if timeline.is_lost() {
            return timeline.completed.load(Ordering::Acquire);
        }
        // Held while the pending lists are read, so a submit cannot be counted as submitted
        // before its serial is pending.
        let submitted = timeline
            .submitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut oldest_pending: Option<u64> = None;
        for queue in &timeline.queues {
            let mut pending = queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if pending.is_empty() {
                continue;
            }
            // SAFETY: the semaphore is a live timeline semaphore of this device
            // (VUID-vkGetSemaphoreCounterValue-semaphore-03255).
            match unsafe { self.raw.get_semaphore_counter_value(queue.semaphore) } {
                Ok(value) => {
                    while pending.front().is_some_and(|&s| s <= value) {
                        pending.pop_front();
                    }
                }
                Err(vk::Result::ERROR_DEVICE_LOST) => {
                    drop(pending);
                    drop(submitted);
                    self.lose("vkGetSemaphoreCounterValue");
                    return timeline.completed.load(Ordering::Acquire);
                }
                Err(_) => {}
            }
            if let Some(&front) = pending.front() {
                oldest_pending = Some(oldest_pending.map_or(front, |o| o.min(front)));
            }
        }
        let done = oldest_pending.map_or(*submitted, |o| o - 1);
        drop(submitted);
        timeline.completed.fetch_max(done, Ordering::AcqRel);
        timeline.completed.load(Ordering::Acquire)
    }

    /// Blocks until `serial` (at most the newest submit) and every serial before it have
    /// finished, or `timeout` passes.
    pub(crate) fn wait_serial(
        &self,
        serial: u64,
        timeout: Option<Duration>,
    ) -> Result<(), RhiError> {
        if let Some(lost) = self.timeline.lost_error() {
            return Err(lost);
        }
        if serial <= self.completed() {
            return Ok(());
        }
        // Per queue, the newest of its pending serials at or before `serial`: waiting for a
        // later one would wait for work `serial` does not need.
        let mut semaphores = Vec::new();
        let mut values = Vec::new();
        for queue in &self.timeline.queues {
            let pending = queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&last) = pending.iter().rev().find(|&&s| s <= serial) {
                semaphores.push(queue.semaphore);
                values.push(last);
            }
        }
        if semaphores.is_empty() {
            return Ok(());
        }
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: every semaphore is a live timeline semaphore of this device
        // (VUID-VkSemaphoreWaitInfo-pSemaphores-03256), and each value was signalled by a
        // submit already made, so the wait can end.
        match unsafe { self.raw.wait_semaphores(&info, timeout_ns(timeout)) } {
            Ok(()) => {
                self.completed();
                Ok(())
            }
            Err(vk::Result::TIMEOUT) => Err(RhiError::Timeout),
            Err(vk::Result::ERROR_DEVICE_LOST) => Err(self.lose("vkWaitSemaphores")),
            Err(err) => Err(RhiError::Device(format!("vkWaitSemaphores: {err}"))),
        }
    }
}

/// A timeline fence: a counter the GPU raises as submits that signal it finish. A wait must be
/// on a value some submit has promised, and each signal must raise the fence, so no queue can
/// wait for ever.
#[derive(Clone)]
pub struct Fence {
    inner: Arc<FenceInner>,
}

struct FenceInner {
    device: Device,
    semaphore: vk::Semaphore,
    initial: u64,
    state: Mutex<FenceState>,
}

struct FenceState {
    /// The highest value a submit has promised to signal.
    signalled: u64,
    /// Promised `(value, serial)` pairs whose submit had not finished when last looked at.
    pending: VecDeque<(u64, u64)>,
    /// The highest value known reached.
    reached: u64,
    /// The newest submit that waits on or signals the semaphore.
    last_use: u64,
}

impl Drop for FenceInner {
    fn drop(&mut self) {
        let last_use = self
            .state
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .last_use;
        let shared = &self.device.shared;
        if !shared.timeline.is_lost() && last_use <= shared.completed() {
            // SAFETY: every submit that used the semaphore has completed
            // (VUID-vkDestroySemaphore-semaphore-05149).
            unsafe { shared.raw.destroy_semaphore(self.semaphore, None) };
        } else {
            // Destroyed once that submit completes, or when the device goes.
            shared.timeline.retire_semaphore(last_use, self.semaphore);
        }
    }
}

impl Fence {
    pub(crate) fn new(device: Device, initial: u64) -> Result<Fence, RhiError> {
        let semaphore = timeline_semaphore(&device.shared.raw, initial)
            .map_err(|err| RhiError::Device(format!("vkCreateSemaphore: {err}")))?;
        Ok(Fence {
            inner: Arc::new(FenceInner {
                device,
                semaphore,
                initial,
                state: Mutex::new(FenceState {
                    signalled: initial,
                    pending: VecDeque::new(),
                    reached: initial,
                    last_use: 0,
                }),
            }),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FenceState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The highest value a submit has promised to signal.
    pub fn signalled_value(&self) -> u64 {
        self.state().signalled
    }

    /// The highest value whose submit has finished on the GPU.
    pub fn completed_value(&self) -> u64 {
        let shared = &self.inner.device.shared;
        if !shared.timeline.is_lost() {
            // SAFETY: a live timeline semaphore of this device
            // (VUID-vkGetSemaphoreCounterValue-semaphore-03255).
            match unsafe { shared.raw.get_semaphore_counter_value(self.inner.semaphore) } {
                Ok(value) => {
                    let mut state = self.state();
                    state.reached = state.reached.max(value);
                    while state.pending.front().is_some_and(|&(v, _)| v <= value) {
                        state.pending.pop_front();
                    }
                    return state.reached;
                }
                Err(vk::Result::ERROR_DEVICE_LOST) => {
                    shared.lose("vkGetSemaphoreCounterValue");
                }
                Err(_) => {}
            }
        }
        // Lost: what the frozen completed serial says was reached.
        let done = shared.completed();
        let mut state = self.state();
        while let Some(&(value, serial)) = state.pending.front() {
            if serial > done {
                break;
            }
            state.reached = state.reached.max(value);
            state.pending.pop_front();
        }
        state.reached
    }

    /// Blocks until the fence reaches `value`, or `timeout` passes. A value no submit has
    /// promised is an error, not a hang. Do not call on the main thread in shipping builds.
    pub fn wait(&self, value: u64, timeout: Duration) -> Result<(), RhiError> {
        if value <= self.inner.initial {
            return Ok(());
        }
        let shared = &self.inner.device.shared;
        if let Some(lost) = shared.timeline.lost_error() {
            return Err(lost);
        }
        let signalled = self.signalled_value();
        if value > signalled {
            return Err(RhiError::Validation(RhiValidationError::new(
                ValidationKind::FenceOrder,
                format!("wait for fence value {value}, which no submit signals (at {signalled})"),
            )));
        }
        let semaphores = [self.inner.semaphore];
        let values = [value];
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: a live timeline semaphore of this device, and a submit already made signals
        // `value` or more, so the wait can end.
        match unsafe { shared.raw.wait_semaphores(&info, timeout_ns(Some(timeout))) } {
            Ok(()) => {
                let mut state = self.state();
                state.reached = state.reached.max(value);
                Ok(())
            }
            Err(vk::Result::TIMEOUT) => Err(RhiError::Timeout),
            Err(vk::Result::ERROR_DEVICE_LOST) => Err(shared.lose("vkWaitSemaphores")),
            Err(err) => Err(RhiError::Device(format!("vkWaitSemaphores: {err}"))),
        }
    }

    fn same_device(&self, shared: &Arc<Shared>) -> bool {
        Arc::ptr_eq(&self.inner.device.shared, shared)
    }

    fn key(&self) -> *const FenceInner {
        Arc::as_ptr(&self.inner)
    }
}

/// A queue to submit command lists to.
#[derive(Clone)]
pub struct Queue {
    kind: QueueKind,
    device: Device,
}

impl Queue {
    pub(crate) fn new(kind: QueueKind, device: Device) -> Self {
        Self { kind, device }
    }

    pub fn kind(&self) -> QueueKind {
        self.kind
    }

    /// Submits command lists in order. Each wait must be on a value an earlier submit signals;
    /// each signal must raise its fence. Returns the timeline serial of this submit. A refused
    /// submit changes no fence and takes no serial.
    pub fn submit(
        &self,
        mut lists: Vec<CommandList>,
        waits: &[(Fence, u64)],
        signals: &[(Fence, u64)],
    ) -> Result<u64, RhiError> {
        let shared = &self.device.shared;
        let refuse = |kind: ValidationKind, message: String| {
            let error = RhiValidationError::new(kind, message);
            shared.errors.push(error.clone());
            Err(RhiError::Validation(error))
        };
        if let Some(lost) = shared.timeline.lost_error() {
            return Err(lost);
        }
        if euc_rhi::staging_core::inside_fill() {
            return refuse(
                ValidationKind::EncoderState,
                "submit inside a staging fill closure".into(),
            );
        }
        let frame = shared.staging.frame();
        for list in &lists {
            if let Some(copied) = list.staging_frame
                && copied != frame
            {
                return refuse(
                    ValidationKind::EncoderState,
                    format!(
                        "command list copies a staging slice from frame {copied}; the ring is at \
                         frame {frame}"
                    ),
                );
            }
        }
        if waits
            .iter()
            .chain(signals)
            .any(|(fence, _)| !fence.same_device(shared))
        {
            return refuse(
                ValidationKind::InvalidHandle,
                "submit uses a fence of another device".into(),
            );
        }
        if lists.iter().any(|list| !list.same_device(shared)) {
            return refuse(
                ValidationKind::InvalidHandle,
                "submit of a command list recorded on another device".into(),
            );
        }
        let index = shared.plan.for_kind(self.kind);
        let queue = &shared.timeline.queues[index];
        // A list recorded for another kind runs here when both kinds share the queue family;
        // a command buffer from another family's pool cannot run on this queue at all
        // (VUID-vkQueueSubmit2-commandBuffer-03878), so it is dropped and reported.
        lists.retain(|list| {
            if list.queue() == self.kind {
                return true;
            }
            let family = shared.timeline.queues[shared.plan.for_kind(list.queue())].family;
            let runs = family == queue.family;
            shared.errors.report(
                ValidationKind::EncoderState,
                format!(
                    "command list recorded for {:?} submitted to {:?}{}",
                    list.queue(),
                    self.kind,
                    if runs { "" } else { "; it was not submitted" }
                ),
            );
            runs
        });
        if lists.iter().any(|list| !list.aliases.is_empty()) {
            let events: Vec<euc_rhi::AliasEvent> = lists
                .iter()
                .flat_map(|list| list.aliases.iter().copied())
                .collect();
            shared.resources.placed().check(&events, |earlier, later| {
                shared.errors.report(
                    ValidationKind::Aliasing,
                    format!(
                        "{later:?} is used after {earlier:?} in one submit, and their memory \
                         overlaps; record Barrier::Aliasing {{ after: {later:?} }} between them"
                    ),
                );
            });
        }
        let mut submitted = shared
            .timeline
            .submitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (fence, value) in waits {
            let signalled = fence.signalled_value();
            if signalled < *value {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!(
                        "submit waits for fence value {value}, but only {signalled} is signalled"
                    ),
                );
            }
        }
        let mut raised: Vec<(*const FenceInner, u64)> = Vec::with_capacity(signals.len());
        for (fence, value) in signals {
            let last = raised
                .iter()
                .rev()
                .find(|(key, _)| *key == fence.key())
                .map_or_else(|| fence.signalled_value(), |(_, v)| *v);
            if *value <= last {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!("fence signalled with {value}, not above {last}"),
                );
            }
            raised.push((fence.key(), *value));
        }
        let serial = *submitted + 1;
        // The staging ring's pending uploads ride the first submit on a queue of the graphics
        // family, recorded first in its batch (RHI-10c); its open chunks close with it.
        let graphics_family =
            shared.timeline.queues[shared.plan.for_kind(QueueKind::Graphics)].family;
        let closing = if queue.family == graphics_family {
            shared.staging.before_submit()
        } else {
            None
        };
        let mut uploads = closing
            .as_ref()
            .filter(|c| !c.pending.is_empty())
            .map(|c| crate::copy::record_pending(&self.device, self.kind, &c.pending));
        if let Some(closing) = &closing {
            closing.wait_for_fills();
        }
        let mut wait_pairs: Vec<(vk::Semaphore, u64)> = waits
            .iter()
            .map(|(fence, value)| (fence.inner.semaphore, *value))
            .collect();
        // A submit on another queue than the one that carried the newest uploads waits for them
        // while they run, so they land before it as on one queue.
        let uploads_at = *shared
            .uploads_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((at, upload_serial)) = uploads_at
            && at != index
            && upload_serial > shared.timeline.completed_cached()
        {
            wait_pairs.push((shared.timeline.queues[at].semaphore, upload_serial));
        }
        let wait_infos: Vec<vk::SemaphoreSubmitInfo> = wait_pairs
            .iter()
            .map(|&(semaphore, value)| {
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(semaphore)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            })
            .collect();
        let buffer_infos: Vec<vk::CommandBufferSubmitInfo> = uploads
            .iter()
            .chain(lists.iter())
            .filter_map(CommandList::raw)
            .map(|buffer| vk::CommandBufferSubmitInfo::default().command_buffer(buffer))
            .collect();
        let signal_infos: Vec<vk::SemaphoreSubmitInfo> = std::iter::once((queue.semaphore, serial))
            .chain(signals.iter().map(|(f, v)| (f.inner.semaphore, *v)))
            .map(|(semaphore, value)| {
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(semaphore)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            })
            .collect();
        let submit = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&wait_infos)
            .command_buffer_infos(&buffer_infos)
            .signal_semaphore_infos(&signal_infos);
        let result = {
            let raw_queue = queue.raw.lock().unwrap_or_else(PoisonError::into_inner);
            // SAFETY: the queue is externally synchronised by its lock
            // (VUID-vkQueueSubmit2-queue-parameter's host sync rule); every command buffer is
            // in the executable state (ended by `finish`), was allocated from a pool of this
            // queue's family (checked above) and is submitted once (the list gives it up
            // below); each signalled value is above the semaphore's current and pending values
            // (serials rise under the submit lock; fence signals were checked to raise their
            // fence, VUID-VkSubmitInfo2-semaphore-03882); each wait is on a value a submit
            // already made signals (a fence's promised value, or the serial of the submit that
            // carried the newest uploads), so no wait precedes its signal. The staging ring's
            // pending list, first in the batch, was just recorded from a pool of this queue's
            // family, and every chunk it reads was closed with no fill still writing it.
            unsafe {
                shared
                    .raw
                    .queue_submit2(*raw_queue, &[submit], vk::Fence::null())
            }
        };
        if let Err(err) = result {
            // Nothing ran: the closed chunks take the newest serial before this one, and the
            // pending uploads are dropped (and said so).
            if closing.is_some() {
                shared.staging.after_submit(*submitted);
            }
            if uploads.is_some() {
                shared.errors.report(
                    ValidationKind::Backend,
                    "pending uploads were dropped with a failed submit",
                );
            }
            if err == vk::Result::ERROR_DEVICE_LOST {
                drop(submitted);
                return Err(shared.lose("vkQueueSubmit2"));
            }
            return refuse(ValidationKind::Backend, format!("vkQueueSubmit2: {err}"));
        }
        *submitted = serial;
        if let Some(closing) = &closing {
            shared.staging.after_submit(serial);
            self.device.note_buffer_uses(&closing.buffers, serial);
        }
        if let Some(list) = &mut uploads {
            *shared
                .uploads_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some((index, serial));
            list.retire(serial);
        }
        for list in &lists {
            self.device.note_buffer_uses(&list.buffer_uses, serial);
        }
        queue
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(serial);
        let done = shared.timeline.completed.load(Ordering::Acquire);
        for (fence, value) in signals {
            let mut state = fence.state();
            // Signals whose submit is known finished are folded into `reached`, so the list
            // stays as short as the work in flight.
            while let Some(&(reached, at)) = state.pending.front() {
                if at > done {
                    break;
                }
                state.reached = state.reached.max(reached);
                state.pending.pop_front();
            }
            state.signalled = *value;
            state.pending.push_back((*value, serial));
            state.last_use = serial;
        }
        for (fence, _) in waits {
            fence.state().last_use = serial;
        }
        drop(submitted);
        for list in &mut lists {
            list.retire(serial);
        }
        Ok(serial)
    }
}
