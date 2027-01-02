//! The device timeline and its queues: every submit, on any queue, takes the next serial of one
//! device-wide counter and signals it on its queue's timeline semaphore; the completed serial is
//! the newest one with every serial before it finished. Timeline [`Fence`]s are timeline
//! semaphores of their own, waited on and signalled by submits with `euc_rhi`'s ordering rules.
//!
//! Vulkan bounds how far apart a timeline semaphore's current value and its outstanding waits and
//! signals may be (`maxTimelineSemaphoreValueDifference`, at least 2^31 - 1). A fence value past
//! the bound refuses the submit; the queues' own semaphores are kept inside it by
//! [`Shared::make_room`] (RHI-37).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ash::vk;
use euc_rhi::{QueueKind, RawHandle, RhiError, RhiValidationError, ValidationKind};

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

/// Each of `families` once, in the order they come.
fn distinct(families: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut out = Vec::new();
    for family in families {
        if !out.contains(&family) {
            out.push(family);
        }
    }
    out
}

/// One Vulkan queue: the handle (externally synchronised, so behind a lock), its timeline
/// semaphore, and the serials submitted to it that the GPU has not finished.
pub(crate) struct PhysQueue {
    raw: Mutex<vk::Queue>,
    pub family: u32,
    /// The pipeline stages its family has, of those the engine uses.
    pub stages: vk::PipelineStageFlags2,
    semaphore: vk::Semaphore,
    state: Mutex<QueueState>,
    /// Treated as a queue of a family other than graphics, which no driver here has.
    #[cfg(test)]
    pub(crate) foreign: AtomicBool,
}

/// What a queue's timeline semaphore has been asked for. Changed under the submit lock, except
/// that a reader may drop finished serials from `pending` and raise `reached`.
#[derive(Default)]
struct QueueState {
    /// Serials submitted to the queue that the GPU had not finished when last looked at.
    pending: VecDeque<u64>,
    /// The semaphore's value when last read: never above its current value.
    reached: u64,
    /// The highest value signalled on the semaphore, by a submit or from the host.
    signalled: u64,
    /// Waits other queues' submits make on the semaphore.
    waits: PendingWaits,
}

impl QueueState {
    /// Takes in a counter read.
    fn note_reached(&mut self, value: u64) {
        self.reached = self.reached.max(value);
        while self.pending.front().is_some_and(|&s| s <= value) {
            self.pending.pop_front();
        }
    }
}

/// `(value, serial)` of the waits on a timeline semaphore whose submit may not have finished, in
/// serial order. Until it has, the wait is outstanding, and the values signalled on the semaphore
/// may not move further than the limit from it.
#[derive(Default)]
struct PendingWaits(VecDeque<(u64, u64)>);

impl PendingWaits {
    fn push(&mut self, value: u64, serial: u64, completed: u64) {
        self.prune(completed);
        self.0.push_back((value, serial));
    }

    fn prune(&mut self, completed: u64) {
        while self.0.front().is_some_and(|&(_, s)| s <= completed) {
            self.0.pop_front();
        }
    }

    /// The lowest of `reached` and every wait's value: what a new signal is measured from.
    fn floor(&self, reached: u64) -> u64 {
        self.0.iter().map(|&(v, _)| v).fold(reached, u64::min)
    }
}

/// The values that take a semaphore from `from` to `to` in signals of at most `step` each.
fn signal_steps(from: u64, to: u64, step: u64) -> impl Iterator<Item = u64> {
    let mut at = from;
    std::iter::from_fn(move || {
        (at < to).then(|| {
            at = at.saturating_add(step.max(1)).min(to);
            at
        })
    })
}

impl PhysQueue {
    pub(crate) fn new(
        raw: &ash::Device,
        queue: vk::Queue,
        family: u32,
        stages: vk::PipelineStageFlags2,
    ) -> Result<Self, vk::Result> {
        Ok(Self {
            raw: Mutex::new(queue),
            family,
            stages,
            semaphore: timeline_semaphore(raw, 0)?,
            state: Mutex::new(QueueState::default()),
            #[cfg(test)]
            foreign: AtomicBool::new(false),
        })
    }

    /// Runs `f` with the Vulkan queue, which nothing else uses meanwhile.
    pub(crate) fn with_raw<R>(&self, f: impl FnOnce(vk::Queue) -> R) -> R {
        f(*self.raw.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// The adapter's `maxTimelineSemaphoreValueDifference`.
    max_difference: u64,
    /// The next submit fails as a lost device's would, since no driver here loses one.
    #[cfg(test)]
    pub(crate) lose_next_submit: AtomicBool,
    /// The next submit is refused before the driver sees it, as one out of host memory is.
    #[cfg(test)]
    pub(crate) refuse_next_submit: AtomicBool,
    /// The next submit finds no command buffer for its pending uploads.
    #[cfg(test)]
    pub(crate) unrecorded_next_submit: AtomicBool,
    /// And that is because another thread lost the device meanwhile.
    #[cfg(test)]
    pub(crate) lose_while_recording: AtomicBool,
}

impl Timeline {
    pub(crate) fn new(queues: Vec<PhysQueue>, max_difference: u64) -> Self {
        Self {
            queues,
            submitted: Mutex::new(0),
            completed: AtomicU64::new(0),
            lost: AtomicBool::new(false),
            lost_reason: Mutex::new(None),
            retired: Mutex::new(Vec::new()),
            max_difference,
            #[cfg(test)]
            lose_next_submit: AtomicBool::new(false),
            #[cfg(test)]
            refuse_next_submit: AtomicBool::new(false),
            #[cfg(test)]
            unrecorded_next_submit: AtomicBool::new(false),
            #[cfg(test)]
            lose_while_recording: AtomicBool::new(false),
        }
    }

    /// The distinct families of the device's queues.
    pub(crate) fn families(&self) -> Vec<u32> {
        distinct(self.queues.iter().map(|queue| queue.family))
    }

    /// The other queues, each with the value on its semaphore, that a submit on queue `index`
    /// waits for, so uploads and device-path reads land as if there were one queue. A submit that
    /// carries them (`after_all`), or takes timestamps over from another queue, waits for the newest
    /// work of every other queue, which was all given to it before; any other waits for the newest
    /// submit that carried some (`carried_at`), while that runs. Called under the submit lock.
    fn queue_waits(
        &self,
        index: usize,
        after_all: bool,
        carried_at: Option<(usize, u64)>,
    ) -> Vec<(usize, u64)> {
        let others = self
            .queues
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != index);
        if after_all {
            return others
                .filter_map(|(at, queue)| Some((at, *queue.state().pending.back()?)))
                .collect();
        }
        match carried_at {
            Some((at, serial)) if at != index && serial > self.completed_cached() => {
                // A later value of that queue covers the carrier too, and stays within the value
                // difference of the newest one signalled on it.
                let signalled = self.queues[at].state().signalled;
                vec![(
                    at,
                    serial.max(signalled.saturating_sub(self.max_difference)),
                )]
            }
            _ => Vec::new(),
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
    /// Whether the queue at `index` is of the graphics family, which carries the staging ring's
    /// pending uploads and layout moves.
    pub(crate) fn on_graphics_family(&self, index: usize) -> bool {
        let queue = &self.timeline.queues[index];
        #[cfg(test)]
        if queue.foreign.load(Ordering::Relaxed) {
            return false;
        }
        queue.family == self.timeline.queues[self.plan.graphics].family
    }

    pub(crate) fn lose(&self, what: &str) -> RhiError {
        let reason = format!("{what}: VK_ERROR_DEVICE_LOST");
        if self
            .timeline
            .mark_lost(&reason, self.timeline.completed.load(Ordering::Acquire))
        {
            self.loss();
            self.errors
                .report(ValidationKind::Backend, format!("device lost: {reason}"));
            // Reads awaited as futures now give `DeviceLost`.
            self.readback.wakers.wake_all();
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
        let submitted = timeline.lock_submitted();
        self.completed_at(*submitted)
    }

    /// [`Shared::completed`] for a caller that holds the submit lock, at `submitted`.
    fn completed_at(&self, submitted: u64) -> u64 {
        let timeline = &self.timeline;
        let mut oldest_pending: Option<u64> = None;
        for queue in &timeline.queues {
            let mut state = queue.state();
            if state.pending.is_empty() {
                continue;
            }
            // SAFETY: the semaphore is a live timeline semaphore of this device
            // (VUID-vkGetSemaphoreCounterValue-semaphore-03255).
            match unsafe { self.raw.get_semaphore_counter_value(queue.semaphore) } {
                Ok(value) => state.note_reached(value),
                Err(vk::Result::ERROR_DEVICE_LOST) => {
                    drop(state);
                    self.lose("vkGetSemaphoreCounterValue");
                    return timeline.completed.load(Ordering::Acquire);
                }
                Err(_) => {}
            }
            if let Some(&front) = state.pending.front() {
                oldest_pending = Some(oldest_pending.map_or(front, |o| o.min(front)));
            }
        }
        let done = oldest_pending.map_or(submitted, |o| o - 1);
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
        self.wait_pending(&self.timeline.queues, serial, timeout)?;
        self.completed();
        Ok(())
    }

    /// Blocks until each of `queues` has finished its serials at or before `serial`. Takes no
    /// submit lock, so a submit may call it. What it waited for counts as finished from then on,
    /// even if the driver's counter still reads an older value (lavapipe's can).
    fn wait_pending(
        &self,
        queues: &[PhysQueue],
        serial: u64,
        timeout: Option<Duration>,
    ) -> Result<(), RhiError> {
        // Per queue, the newest of its pending serials at or before `serial`: waiting for a
        // later one would wait for work `serial` does not need.
        let mut semaphores = Vec::new();
        let mut values = Vec::new();
        let mut waited = Vec::new();
        for queue in queues {
            let state = queue.state();
            if let Some(&last) = state.pending.iter().rev().find(|&&s| s <= serial) {
                semaphores.push(queue.semaphore);
                values.push(last);
                waited.push(queue);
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
                for (queue, value) in waited.into_iter().zip(values) {
                    queue.state().note_reached(value);
                }
                Ok(())
            }
            Err(vk::Result::TIMEOUT) => Err(RhiError::Timeout),
            Err(vk::Result::ERROR_DEVICE_LOST) => Err(self.lose("vkWaitSemaphores")),
            Err(err) => Err(RhiError::Device(format!("vkWaitSemaphores: {err}"))),
        }
    }

    /// Makes sure `queue`'s semaphore may be signalled with the serial after `submitted`: that
    /// serial is within the driver's value difference of the semaphore's current value and of
    /// every wait and signal outstanding on it. The caller holds the submit lock at `submitted`.
    ///
    /// A queue that sat idle while others submitted falls behind the device's serial. Once it is
    /// more than half the difference behind, with nothing outstanding on its semaphore, the
    /// semaphore is raised from the host to `submitted`: every serial up to there that the queue
    /// ran has finished, and nobody waits for the ones it never ran. If something outstanding
    /// still holds the semaphore back by the whole difference, it is waited for first: the
    /// queue's own work, and every queue's when a submit elsewhere waits on this one. That takes
    /// 2^31 submits during one batch, so no real frame meets it.
    fn make_room(&self, queue: &PhysQueue, submitted: u64) -> Result<(), RhiError> {
        let limit = self.timeline.max_difference;
        let serial = submitted + 1;
        let near = |state: &QueueState| serial - state.waits.floor(state.reached) <= limit / 2;
        if near(&queue.state()) {
            return Ok(());
        }
        let refresh = || -> Result<(), RhiError> {
            let done = self.completed_at(submitted);
            if let Some(lost) = self.timeline.lost_error() {
                return Err(lost);
            }
            queue.state().waits.prune(done);
            Ok(())
        };
        refresh()?;
        {
            let state = queue.state();
            let outstanding = !state.pending.is_empty() || !state.waits.0.is_empty();
            if near(&state) || (outstanding && serial - state.waits.floor(state.reached) <= limit) {
                return Ok(());
            }
            if outstanding {
                let queues = if state.waits.0.is_empty() {
                    std::slice::from_ref(queue)
                } else {
                    &self.timeline.queues[..]
                };
                drop(state);
                self.wait_pending(queues, submitted, None)?;
                refresh()?;
            }
        }
        let mut state = queue.state();
        debug_assert!(
            state.pending.is_empty() && state.waits.0.is_empty(),
            "raised a semaphore something still waits on or signals"
        );
        for value in signal_steps(state.reached, submitted, limit) {
            let info = vk::SemaphoreSignalInfo::default()
                .semaphore(queue.semaphore)
                .value(value);
            // SAFETY: a live timeline semaphore of this device
            // (VUID-VkSemaphoreSignalInfo-semaphore-03257) with no signal or wait outstanding:
            // `pending` and `waits` are empty, and only a submit, which needs the lock the caller
            // holds, adds to them. So its value is exactly `reached` or the last step, which
            // `value` is above (VUID-VkSemaphoreSignalInfo-value-03258) by at most
            // `maxTimelineSemaphoreValueDifference` (-value-03260), and no pending signal is at
            // or below it (-value-03259).
            match unsafe { self.raw.signal_semaphore(&info) } {
                Ok(()) => {
                    state.reached = value;
                    state.signalled = value;
                }
                Err(vk::Result::ERROR_DEVICE_LOST) => {
                    drop(state);
                    return Err(self.lose("vkSignalSemaphore"));
                }
                Err(err) => return Err(RhiError::Device(format!("vkSignalSemaphore: {err}"))),
            }
        }
        Ok(())
    }

    /// Checks a batch's waits and signals against the semaphores as Vulkan's value-difference
    /// rules read, since the driver here has too large a limit for the layer to report one. That
    /// the current value has come within the limit is asked with a wait that does not block: a
    /// counter read on lavapipe can lag behind a wait that has already returned.
    #[cfg(test)]
    fn assert_in_range(&self, infos: &[vk::SemaphoreSubmitInfo<'_>]) {
        let limit = self.timeline.max_difference;
        for info in infos {
            let (semaphores, values) = ([info.semaphore], [info.value.saturating_sub(limit)]);
            let wait = vk::SemaphoreWaitInfo::default()
                .semaphores(&semaphores)
                .values(&values);
            // SAFETY: a live timeline semaphore of this device, about to be submitted.
            let (near, now) = unsafe {
                (
                    self.raw.wait_semaphores(&wait, 0),
                    self.raw.get_semaphore_counter_value(info.semaphore),
                )
            };
            assert!(
                near.is_ok() && now.is_ok_and(|now| now.saturating_sub(info.value) <= limit),
                "value {} is more than {limit} from the semaphore's {now:?} ({near:?})",
                info.value
            );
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
    /// The queue (an index into the timeline's) that signals the newest promised value.
    signalled_by: usize,
    /// The highest value known reached, from the semaphore or because its submit finished.
    reached: u64,
    /// The highest value the semaphore itself was read at or waited for: never above its current
    /// value. A finished serial does not prove its submit's fence values, as Vulkan signals a
    /// batch's semaphores in no set order, so the value-difference check measures from here.
    seen: u64,
    /// Waits submits make on the semaphore.
    waits: PendingWaits,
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
                    signalled_by: 0,
                    pending: VecDeque::new(),
                    reached: initial,
                    seen: initial,
                    waits: PendingWaits::default(),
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

    /// Reads the semaphore's current value; `None` on a lost device or a failed read. Takes no
    /// submit lock.
    fn read_reached(&self) -> Option<u64> {
        let shared = &self.inner.device.shared;
        if shared.timeline.is_lost() {
            return None;
        }
        // SAFETY: a live timeline semaphore of this device
        // (VUID-vkGetSemaphoreCounterValue-semaphore-03255).
        match unsafe { shared.raw.get_semaphore_counter_value(self.inner.semaphore) } {
            Ok(value) => {
                let mut state = self.state();
                state.reached = state.reached.max(value);
                state.seen = state.seen.max(value);
                while state.pending.front().is_some_and(|&(v, _)| v <= value) {
                    state.pending.pop_front();
                }
                Some(state.reached)
            }
            Err(vk::Result::ERROR_DEVICE_LOST) => {
                shared.lose("vkGetSemaphoreCounterValue");
                None
            }
            Err(_) => None,
        }
    }

    /// The highest value whose submit has finished on the GPU.
    pub fn completed_value(&self) -> u64 {
        if self.read_reached().is_some() {
            // A submit known finished reached its values, even if the counter read lags.
            return self.fold_finished(self.inner.device.shared.timeline.completed_cached());
        }
        // Lost: what the frozen completed serial says was reached.
        self.fold_finished(self.inner.device.shared.completed())
    }

    /// Counts the values of submits at or before serial `done` as reached; the highest reached.
    fn fold_finished(&self, done: u64) -> u64 {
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
                state.seen = state.seen.max(value);
                Ok(())
            }
            Err(vk::Result::TIMEOUT) => Err(RhiError::Timeout),
            Err(vk::Result::ERROR_DEVICE_LOST) => Err(shared.lose("vkWaitSemaphores")),
            Err(err) => Err(RhiError::Device(format!("vkWaitSemaphores: {err}"))),
        }
    }

    /// Whether `value` is more than `limit` from the fence's current value or from a wait
    /// outstanding on it. Called under the submit lock, with `value` above every value signalled.
    fn signal_too_far(&self, value: u64, limit: u64) -> bool {
        let far = |state: &FenceState| value - state.waits.floor(state.seen) > limit;
        // `seen` is at or below the current value, so the driver is asked only when it is too old
        // to tell.
        if !far(&self.state()) {
            return false;
        }
        self.read_reached();
        let completed = self.inner.device.shared.timeline.completed_cached();
        let finished = self.fold_finished(completed);
        let needed = value - limit.min(value);
        {
            let mut state = self.state();
            state.waits.prune(completed);
            if !far(&state) {
                return false;
            }
            if finished < needed || value - state.waits.floor(value) > limit {
                return true;
            }
        }
        // The submit that signals `needed` has finished, but the semaphore was not seen there:
        // its signal is landing, or the counter read lags. The wait ends at once and proves it.
        self.wait(needed, Duration::MAX).is_err()
    }

    /// Whether the newest promised value may still be on its way from a queue other than `queue`.
    /// Two queues run in no set order, so `queue` could then raise the semaphore first and the
    /// older signal would lower it. Called under the submit lock.
    fn signal_outstanding_elsewhere(&self, queue: usize) -> bool {
        let landed = {
            let state = self.state();
            if state.signalled_by == queue || state.seen >= state.signalled {
                return false;
            }
            state.signalled
        };
        self.read_reached();
        // A finished submit does not prove its fence signal landed (`seen`), but it proves the
        // wait for it ends at once.
        let finished = self.fold_finished(self.inner.device.shared.timeline.completed_cached());
        self.state().seen < landed
            && (finished < landed || self.wait(landed, Duration::MAX).is_err())
    }

    fn same_device(&self, shared: &Arc<Shared>) -> bool {
        Arc::ptr_eq(&self.inner.device.shared, shared)
    }

    fn key(&self) -> *const FenceInner {
        Arc::as_ptr(&self.inner)
    }
}

/// What a present adds to the submit that ends its frame (RHI-12f).
#[derive(Clone, Copy)]
pub(crate) struct PresentSubmit {
    /// The image's handle, which stops resolving with this submit, made or refused.
    pub image: RawHandle,
    /// Signalled when the submit, and everything before it on its queue, is done.
    pub done: vk::Semaphore,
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

    /// Submits command lists in order. Each wait must be on a value an earlier submit signals.
    /// Each signal must raise its fence, a fence may be signalled once in a submit, and a fence
    /// another queue is still to signal needs a wait on that value in this submit, so the
    /// signals land in value order. A buffer or texture destroyed since a list recorded it is
    /// freed after this submit, as on `wgpu`; a placed one, whose memory may be another's by now,
    /// refuses the whole submit (`InvalidHandle`). A value may be at most the driver's
    /// `maxTimelineSemaphoreValueDifference` (at least 2^31 - 1) from its fence's current value
    /// and from the waits and signals still outstanding on it. Returns the timeline serial of
    /// this submit. A refused submit changes no fence and takes no serial.
    pub fn submit(
        &self,
        lists: Vec<CommandList>,
        waits: &[(Fence, u64)],
        signals: &[(Fence, u64)],
    ) -> Result<u64, RhiError> {
        self.submit_for(lists, waits, signals, None)
    }

    /// [`Queue::submit`], and for a present: the last submit to use its image.
    pub(crate) fn submit_for(
        &self,
        mut lists: Vec<CommandList>,
        waits: &[(Fence, u64)],
        signals: &[(Fence, u64)],
        present: Option<PresentSubmit>,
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
        // Declared before the lock is taken, so dropped after it.
        let mut skipped: Vec<CommandList> = Vec::new();
        let mut submitted = shared
            .timeline
            .submitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Another thread's submit may have lost the device while this one waited for the lock; its
        // serial must not be taken twice.
        if let Some(lost) = shared.timeline.lost_error() {
            return Err(lost);
        }
        // Under the submit lock, which `end_frame` advances the frame under: a slice valid here stays
        // so until this submit has its serial, and the frame's end tags the chunk with that or a
        // newer one.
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
        // Under the submit lock: a destroy tags its resource with a serial read through this lock,
        // so one that comes after this check waits for this submit.
        let mut destroyed = false;
        for list in &lists {
            let uses = self.device.destroyed_uses(list);
            if let Some(gone) = uses.placed {
                return refuse(
                    ValidationKind::InvalidHandle,
                    format!(
                        "submit of a command list that uses {gone:?}, a placed resource destroyed \
                         since it was recorded"
                    ),
                );
            }
            if let Some(gone) = uses.presented {
                return refuse(
                    ValidationKind::InvalidHandle,
                    format!(
                        "submit of a command list that uses {gone:?}, a swapchain image presented \
                         since it was recorded"
                    ),
                );
            }
            destroyed |= uses.any;
        }
        // A list recorded before an in-place read of a buffer it writes is refused, alone: the read
        // relies on every submit after its claim leaving the buffer be. Kept until the submit lock
        // is let go, as dropping a list wakes its reads.
        for list in lists.extract_if(.., |list| {
            shared.readback.any_read_in_place(&list.host_writes)
        }) {
            shared.errors.report(
                ValidationKind::EncoderState,
                "command list writes a buffer with an in-place read outstanding; it was not \
                 submitted",
            );
            skipped.push(list);
        }
        let limit = shared.timeline.max_difference;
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
            // The newest signal is outstanding or is the current value, so it is the furthest
            // of them from a wait.
            if signalled - *value > limit {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!(
                        "submit waits for fence value {value}, more than the driver's {limit} \
                         behind {signalled}"
                    ),
                );
            }
        }
        // Waits retired by a completed submit no longer bound a signal; reading what completed
        // costs a driver call per busy queue, so only when a signal looks too far.
        let mut refreshed = false;
        for (at, (fence, value)) in signals.iter().enumerate() {
            // Vulkan signals a batch's semaphores in no set order, so the lower value could land
            // last (VUID-VkSubmitInfo2-semaphore-03882).
            if signals[..at].iter().any(|(f, _)| f.key() == fence.key()) {
                return refuse(
                    ValidationKind::FenceOrder,
                    "submit signals one fence twice".into(),
                );
            }
            let last = fence.signalled_value();
            if *value <= last {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!("fence signalled with {value}, not above {last}"),
                );
            }
            let ordered = waits
                .iter()
                .any(|(f, v)| f.key() == fence.key() && *v == last);
            if !ordered && fence.signal_outstanding_elsewhere(index) {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!(
                        "fence signalled with {value} while another queue is still to signal \
                         {last}; wait for {last} in the same submit"
                    ),
                );
            }
            // A wait in this same submit is outstanding on the fence too.
            let waited = waits
                .iter()
                .filter(|(f, v)| f.key() == fence.key() && value - v > limit)
                .map(|(_, v)| *v)
                .min();
            let mut far = waited.is_some() || fence.signal_too_far(*value, limit);
            if far && waited.is_none() && !refreshed {
                refreshed = true;
                shared.completed_at(*submitted);
                far = fence.signal_too_far(*value, limit);
            }
            if far {
                return refuse(
                    ValidationKind::FenceOrder,
                    format!(
                        "fence signalled with {value}, more than the driver's {limit} from its \
                         current value or a wait on it"
                    ),
                );
            }
        }
        shared.make_room(queue, *submitted)?;
        let serial = *submitted + 1;
        // The staging ring's pending uploads ride the first submit on a queue of the graphics
        // family, recorded first in its batch (RHI-10c); its open chunks close with it. The
        // readback ring's pending reads follow them (RHI-10d), and are taken first: an upload
        // queued before a read is then in this submit if the read is.
        let carries = shared.on_graphics_family(index);
        if let Some(present) = &present {
            // Before the reads are taken: one of this image asked for on another thread is among them,
            // and runs before the image is moved, or finds the handle gone. Under the submit lock, so
            // no later submit uses the image either.
            shared.resources.hide_image(present.image);
        }
        let reads = shared.readback.before_submit(carries);
        #[cfg(test)]
        if let Some(present) = &present {
            assert!(!shared.resources.texture_live(present.image));
        }
        let closing = if carries {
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
        let mut read_list = reads
            .as_ref()
            .map(|reads| crate::copy::record_reads(&self.device, self.kind, &reads.pending));
        // Images a list needs in another state than they will be in are moved right before it.
        let mut moves = crate::barriers::plan_moves(
            &self.device,
            self.kind,
            uploads.iter().chain(read_list.iter()).chain(lists.iter()),
        );
        let mut wait_pairs: Vec<(vk::Semaphore, u64)> = waits
            .iter()
            .map(|(fence, value)| (fence.inner.semaphore, *value))
            .collect();
        // The swapchain images it uses: the first submit after an acquire waits for the acquire
        // (RHI-12f).
        let images = crate::barriers::presentables(
            uploads.iter().chain(read_list.iter()).chain(lists.iter()),
        );
        // Waits on other queues' semaphores, noted on them once the submit is made.
        let carries_work = uploads.is_some() || reads.is_some();
        let carried_at = *shared
            .carried_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Timestamps move to another queue only once it has finished with them.
        let timed = lists.iter().any(|list| list.timed);
        let mut timed_on = shared
            .timed_on
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let after_all = carries_work
            || (timed && timed_on.is_some_and(|last| last != index))
            // A present comes after whatever drew its image, on any queue.
            || (present.is_some() && images.iter().any(|image| image.elsewhere()));
        let queue_waits = shared.timeline.queue_waits(index, after_all, carried_at);
        wait_pairs.extend(
            queue_waits
                .iter()
                .map(|&(at, value)| (shared.timeline.queues[at].semaphore, value)),
        );
        let mut wait_infos: Vec<vk::SemaphoreSubmitInfo> = wait_pairs
            .iter()
            .map(|&(semaphore, value)| {
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(semaphore)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            })
            .collect();
        let buffer_infos: Vec<vk::CommandBufferSubmitInfo> = moves
            .buffers(uploads.iter().chain(read_list.iter()).chain(lists.iter()))
            .into_iter()
            .map(|buffer| vk::CommandBufferSubmitInfo::default().command_buffer(buffer))
            .collect();
        let mut signal_infos: Vec<vk::SemaphoreSubmitInfo> =
            std::iter::once((queue.semaphore, serial))
                .chain(signals.iter().map(|(f, v)| (f.inner.semaphore, *v)))
                .map(|(semaphore, value)| {
                    vk::SemaphoreSubmitInfo::default()
                        .semaphore(semaphore)
                        .value(value)
                        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                })
                .collect();
        #[cfg(test)]
        {
            shared.assert_in_range(&wait_infos);
            shared.assert_in_range(&signal_infos);
        }
        // Binary semaphores, whose value Vulkan ignores.
        let binary = |semaphore| {
            vk::SemaphoreSubmitInfo::default()
                .semaphore(semaphore)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        };
        wait_infos.extend(
            images
                .iter()
                .filter_map(|image| image.acquire())
                .map(binary),
        );
        signal_infos.extend(present.map(|present| binary(present.done)));
        let submit = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&wait_infos)
            .command_buffer_infos(&buffer_infos)
            .signal_semaphore_infos(&signal_infos);
        // Before the GPU can begin any of it, so a loss in the call below names its passes.
        let passes = lists.iter().flat_map(CommandList::breadcrumbs);
        shared.breadcrumbs.submitting(serial, passes);
        let submit_now = || {
            let raw_queue = queue.raw.lock().unwrap_or_else(PoisonError::into_inner);
            // SAFETY: the queue is externally synchronised by its lock
            // (VUID-vkQueueSubmit2-queue-parameter's host sync rule). Every command buffer is in
            // the executable state (ended by `finish`), was allocated from a pool of this queue's
            // family (checked above) and is submitted once (the list gives it up below). A buffer
            // or texture it uses that was destroyed before this submit is still there, as the list
            // pins it, and then waits for this submit's serial (`used_after_destroy`), as one
            // destroyed later does; no placed one was destroyed before it (checked above). The
            // staging ring's pending list, then the readback ring's, come first in the batch: both
            // were just recorded from pools of this queue's family, and every chunk the uploads read
            // was closed with no fill still writing it. A list of
            // layout moves, recorded just now likewise, runs before each list that needs its
            // images in other states, so each image is in the layout every barrier and copy names
            // when it runs (VUID-VkImageMemoryBarrier2-oldLayout-01197,
            // VUID-vkCmdCopyImage-srcImageLayout-00128 and the rules like it). That holds for
            // lists on one queue, or on queues of the graphics family the caller ordered with a
            // fence: states follow the order of submits, and `queue_waits` does not yet order two
            // queues whose lists only read one image but in different states (RHI-11b).
            //
            // Each signalled value is above the semaphore's current value and lands after every
            // value pending on it (VUID-VkSubmitInfo2-semaphore-03882): a queue's serials rise
            // under the submit lock, and a fence is signalled once here, above every promised
            // value, with the newest of them known landed, or signalled earlier on this same queue
            // (whose signals land in submission order), or waited for by this batch. Each wait is
            // on a value a submit already made signals (a fence's promised value, the serial of
            // the newest submit that carried uploads or reads, or another queue's newest:
            // `queue_waits`), so no wait precedes its signal.
            //
            // No value is more than `maxTimelineSemaphoreValueDifference` from its semaphore's
            // current value or from a wait or signal outstanding on it
            // (VUID-VkSubmitInfo2-semaphore-03883 for signals, -03884 for waits): fence values
            // were checked above under the submit lock, which every submit needs, and a current
            // value only rises towards the newest signalled one, which the checks count;
            // `make_room` kept this queue's semaphore near enough to `serial`; and a wait on
            // another queue is on its newest signal, or was moved up to within the difference of
            // it.
            //
            // A swapchain image's acquire semaphore is waited for once, by the first submit after
            // the acquire (`Presentable`), whose signal the acquire made pending
            // (VUID-vkQueueSubmit2-semaphore-03873, -03871); the wait covers every stage, so the
            // image's first layout move comes after it. A present's semaphore is unsignalled, with
            // nothing pending on it, when this signals it (VUID-vkQueueSubmit2-semaphore-03868):
            // the present before, if any, waited for it, and this signal comes after the wait for
            // the image's newest acquire, which the presentation engine signals once it is done with
            // that present. That wait is in this batch, earlier on this queue, or behind the wait for
            // the queue that used the image.
            unsafe {
                shared
                    .raw
                    .queue_submit2(*raw_queue, &[submit], vk::Fence::null())
            }
        };
        // A batch goes without its pending uploads or its layout moves only if there are none.
        // A present's own list is the one that moves its image.
        let unmoved = present.is_some() && lists.iter().any(|list| list.raw().is_none());
        let unrecorded = unmoved
            || moves.unrecorded
            || uploads.as_ref().is_some_and(|list| list.raw().is_none());
        #[cfg(test)]
        let unrecorded = {
            if shared.timeline.lose_while_recording.load(Ordering::Relaxed) {
                shared.lose("another thread");
            }
            let flag = &shared.timeline.unrecorded_next_submit;
            unrecorded || flag.swap(false, Ordering::Relaxed)
        };
        let submit_now = || match shared.timeline.lost_error() {
            _ if !unrecorded => submit_now(),
            // Lost by another thread since the check above: why there is no command buffer.
            Some(_) => Err(vk::Result::ERROR_DEVICE_LOST),
            None => Err(vk::Result::ERROR_OUT_OF_HOST_MEMORY),
        };
        #[cfg(not(test))]
        let result = submit_now();
        #[cfg(test)]
        let result = if shared
            .timeline
            .refuse_next_submit
            .swap(false, Ordering::Relaxed)
        {
            Err(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
        } else {
            submit_now()
        };
        #[cfg(test)]
        let result = if shared.timeline.lose_next_submit.load(Ordering::Relaxed) {
            Err(vk::Result::ERROR_DEVICE_LOST)
        } else {
            result
        };
        if let Err(err) = result {
            if err == vk::Result::ERROR_DEVICE_LOST {
                // The GPU may have started the batch, so its command pools must not be reset
                // (VUID-vkResetCommandPool-commandPool-00040). They retire at the serial it
                // would have taken, which a lost device never completes, and go with the device.
                // Lost before the submit lock is let go, so no other submit takes that serial.
                let lost = shared.lose("vkQueueSubmit2");
                if destroyed {
                    shared.resources.used_after_destroy(serial);
                }
                for list in lists
                    .iter_mut()
                    .chain(uploads.as_mut())
                    .chain(read_list.as_mut())
                {
                    list.retire(serial);
                }
                moves.retire(serial);
                if closing.is_some() {
                    shared.staging.after_submit(serial);
                }
                return Err(lost);
            }
            shared.breadcrumbs.refused();
            // Nothing ran: the closed chunks take the newest serial before this one, the pending
            // uploads are dropped (and said so), and every image rests in the state it did. Their
            // own list goes first, as it names the chunks and holds no pin.
            drop(uploads.take());
            if closing.is_some() {
                shared.staging.after_submit(*submitted);
            }
            if closing.is_some() || reads.is_some() {
                shared.resources.pending_carried(*submitted);
            }
            match &reads {
                Some(reads) => shared.readback.reads_dropped(*submitted, reads),
                None => shared.readback.after_submit(*submitted, std::iter::empty()),
            }
            if closing.as_ref().is_some_and(|c| !c.pending.is_empty()) {
                shared.errors.report(
                    ValidationKind::Backend,
                    "pending uploads were dropped with a failed submit",
                );
            }
            let what = if unrecorded {
                "no command buffer for the uploads, layout moves or present, so the submit was not \
                 made"
            } else {
                "vkQueueSubmit2"
            };
            return refuse(ValidationKind::Backend, format!("{what}: {err}"));
        }
        *submitted = serial;
        if destroyed {
            shared.resources.used_after_destroy(serial);
        }
        for image in &images {
            image.used(serial, index != shared.plan.graphics);
        }
        moves.commit();
        moves.retire(serial);
        if closing.is_some() || reads.is_some() {
            shared.resources.pending_carried(serial);
        }
        shared
            .readback
            .after_submit(serial, lists.iter_mut().map(|list| &mut list.reads));
        if let Some(reads) = &reads
            && read_list.as_ref().is_none_or(|list| list.raw().is_none())
        {
            // No command buffer could be had for the copies (the log says why).
            shared.readback.reads_dropped(serial, reads);
        }
        if let Some(list) = &mut read_list {
            list.retire(serial);
        }
        if let Some(closing) = &closing {
            shared.staging.after_submit(serial);
            self.device.note_buffer_uses(&closing.buffers, serial);
        }
        if let Some(reads) = &reads {
            self.device.note_buffer_uses(&reads.buffers, serial);
        }
        if carries_work {
            *shared
                .carried_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some((index, serial));
        }
        if timed {
            *timed_on = Some(index);
        }
        if let Some(list) = &mut uploads {
            list.retire(serial);
        }
        for list in &lists {
            self.device.note_buffer_uses(&list.buffer_uses, serial);
        }
        {
            let mut state = queue.state();
            state.pending.push_back(serial);
            state.signalled = serial;
        }
        let done = shared.timeline.completed.load(Ordering::Acquire);
        for (at, value) in queue_waits {
            let mut state = shared.timeline.queues[at].state();
            state.waits.push(value, serial, done);
        }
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
            state.signalled_by = index;
            state.pending.push_back((*value, serial));
            state.last_use = serial;
        }
        for (fence, value) in waits {
            let mut state = fence.state();
            state.waits.push(*value, serial, done);
            state.last_use = serial;
        }
        drop(submitted);
        for list in &mut lists {
            list.retire(serial);
        }
        Ok(serial)
    }
}

#[cfg(test)]
mod tests {
    use euc_rhi::{BufferDesc, BufferUsage, InstanceDesc};

    use super::*;
    use crate::caps::QueuePlan;
    use crate::instance::Instance;

    const WAIT: Duration = Duration::from_secs(60);

    /// A made-up batch running on queue `at`: nothing that waits for the queue's newest work
    /// finishes, and no serial from this one on counts as completed, until it is dropped (by a
    /// failed test too, whose device waits for its work).
    struct Held {
        device: Device,
        at: usize,
        serial: u64,
    }

    impl Held {
        fn new(device: &Device, at: usize) -> Self {
            let timeline = &device.shared.timeline;
            let mut submitted = timeline.lock_submitted();
            *submitted += 1;
            let mut state = timeline.queues[at].state();
            state.pending.push_back(*submitted);
            state.signalled = *submitted;
            Self {
                device: device.clone(),
                at,
                serial: *submitted,
            }
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            let shared = &self.device.shared;
            let info = vk::SemaphoreSignalInfo::default()
                .semaphore(shared.timeline.queues[self.at].semaphore)
                .value(self.serial);
            // SAFETY: a live timeline semaphore below `serial`, which only `new` promised; every
            // signal pending on it is higher.
            let signalled = unsafe { shared.raw.signal_semaphore(&info) };
            if !std::thread::panicking() {
                signalled.unwrap();
            }
        }
    }

    /// A present comes after whatever drew its image, so it waits for the other queues when one of them
    /// did, and only then. The draw there is the one that waits for the acquire.
    #[test]
    fn a_present_waits_for_the_queue_that_used_its_image() {
        use euc_rhi::{Barrier, SplitPhase, SubresourceRange, SwapchainDesc, TextureState};
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .unwrap();
        let Some(device) = instance.create_edited(three_timelines) else {
            assert!(!euc_rhi::gpu_required());
            return;
        };
        let surface = instance.create_headless_surface().unwrap();
        let mut swapchain = device
            .create_swapchain(surface, &SwapchainDesc::new([8, 8]))
            .unwrap();
        let waits = |device: &Device| {
            let queues = &device.shared.timeline.queues;
            queues[1].state().waits.0.len()
        };
        for kind in [QueueKind::Graphics, QueueKind::AsyncCompute] {
            let image = swapchain.acquire().unwrap().unwrap();
            // Work on the other queue that has nothing to do with the image.
            let other = submit(&device, QueueKind::AsyncCompute, &[], &[]).unwrap();
            let mut encoder = device.encoder(kind);
            encoder.barriers(&[Barrier::Texture {
                texture: image.texture(),
                range: SubresourceRange::ALL,
                before: TextureState::Undefined,
                after: TextureState::ColorTarget,
                split: SplitPhase::Full,
                queue_transfer: None,
            }]);
            let list = encoder.finish();
            let drawn = device.queue(kind).submit(vec![list], &[], &[]).unwrap();
            assert!(drawn > other);
            let before = waits(&device);
            swapchain.present(image);
            let waited = waits(&device) > before;
            assert_eq!(waited, kind == QueueKind::AsyncCompute, "{kind:?}");
        }
        drop(swapchain);
        device.wait_idle().unwrap();
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// A read sees work submitted before it on any queue, so its submit waits for each other
    /// queue's newest. One Vulkan queue runs them all here, so the wait itself is looked at.
    #[test]
    fn a_read_waits_for_every_other_queue() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let desc = BufferDesc::new("unit", 16, BufferUsage::COPY_SRC | BufferUsage::COPY_DST);
        let buffer = device.create_buffer_init(&desc, &[1; 16]).unwrap();
        device.wait_idle().unwrap();
        let mut encoder = device.encoder(QueueKind::Copy);
        encoder.update_buffer(buffer, 0, &[2; 16]);
        device
            .queue(QueueKind::Copy)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        // Done, so that a held batch's signal is the only one pending on its queue.
        device.wait_idle().unwrap();
        let held = [1, 2].map(|at| Held::new(&device, at));
        let read = device.read_buffer_async(buffer, 0, 16).unwrap();
        for batch in &held {
            let state = device.shared.timeline.queues[batch.at].state();
            assert_eq!(state.waits.0.back(), Some(&(batch.serial, read.serial())));
        }
        // Work given to another queue after the read waits for its copy, which nothing else the
        // caller has can order it after.
        let graphics = || device.shared.timeline.queues[0].state().waits.0.clone();
        let mut encoder = device.encoder(QueueKind::Copy);
        encoder.update_buffer(buffer, 0, &[3; 16]);
        let later = device
            .queue(QueueKind::Copy)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(graphics().back(), Some(&(read.serial(), later)));
        drop(held);
        assert_eq!(read.wait(&device).unwrap(), [2; 16]);
        no_errors(&device);
    }

    /// An upload carried by another queue of the family lands after what the first queue was
    /// given before it, and before what it is given next.
    #[test]
    fn a_submit_that_carries_uploads_is_ordered_against_every_queue() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let timeline = &device.shared.timeline;
        let desc = BufferDesc::new("unit", 16, BufferUsage::COPY_SRC | BufferUsage::COPY_DST);
        let buffer = device.create_buffer_init(&desc, &[1; 16]).unwrap();
        device.wait_idle().unwrap();
        let held = Held::new(&device, 1);
        let read = device.read_buffer_async(buffer, 0, 16).unwrap();
        let earlier = read.serial();
        device.write_buffer(buffer, 0, &[2; 16]).unwrap();
        let carrier = submit(&device, QueueKind::Copy, &[], &[]).unwrap();
        assert_eq!(
            timeline.queues[0].state().waits.0.back(),
            Some(&(earlier, carrier))
        );
        // Queue 0 has work of its own running, and still waits for the carrier.
        let next = submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        assert_eq!(
            timeline.queues[2].state().waits.0.back(),
            Some(&(carrier, next))
        );
        // Neither carries nor follows a carrier still running: no wait.
        assert!(timeline.queue_waits(1, false, None).is_empty());
        assert!(timeline
            .queue_waits(2, false, Some((2, carrier)))
            .is_empty());
        drop(held);
        assert_eq!(read.wait(&device).unwrap(), [1; 16]);
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), [2; 16]);
        no_errors(&device);
    }

    /// Gives each queue kind a timeline of its own over one Vulkan queue.
    fn three_timelines(adapter: &mut crate::caps::Adapter) {
        let first = adapter.plan.queues[adapter.plan.graphics];
        adapter.plan = QueuePlan {
            queues: vec![first; 3],
            graphics: 0,
            compute: 1,
            copy: 2,
        };
    }

    /// A device whose driver allows timeline values `limit` apart, with each queue kind
    /// on a timeline of its own whatever the adapter has: three timelines over one Vulkan queue.
    /// Every submit holds the submit lock, so the queue is still used by one thread at a time.
    fn device(limit: u64) -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .unwrap();
        let device = instance.create_edited(|adapter| {
            assert!(adapter.max_timeline_difference >= (1 << 31) - 1);
            adapter.max_timeline_difference = limit;
            three_timelines(adapter);
        });
        assert!(device.is_some() || !euc_rhi::gpu_required());
        device
    }

    fn submit(
        device: &Device,
        kind: QueueKind,
        waits: &[(Fence, u64)],
        signals: &[(Fence, u64)],
    ) -> Result<u64, RhiError> {
        let list = device.encoder(kind).finish();
        device.queue(kind).submit(vec![list], waits, signals)
    }

    fn refused_for_order(result: Result<u64, RhiError>) {
        assert!(
            matches!(&result, Err(RhiError::Validation(e)) if e.kind == ValidationKind::FenceOrder),
            "{result:?}"
        );
    }

    fn counter(device: &Device, queue: usize) -> u64 {
        let semaphore = device.shared.timeline.queues[queue].semaphore;
        // SAFETY: a live timeline semaphore of this device.
        unsafe { device.shared.raw.get_semaphore_counter_value(semaphore) }.unwrap()
    }

    fn no_errors(device: &Device) {
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn signal_steps_never_pass_the_limit_and_end_at_the_target() {
        assert_eq!(signal_steps(3, 20, 8).collect::<Vec<_>>(), [11, 19, 20]);
        assert_eq!(signal_steps(3, 11, 8).collect::<Vec<_>>(), [11]);
        assert_eq!(signal_steps(5, 5, 8).count(), 0);
        let end = signal_steps(u64::MAX - 3, u64::MAX, 2).collect::<Vec<_>>();
        assert_eq!(end, [u64::MAX - 1, u64::MAX]);
    }

    #[test]
    fn an_outstanding_wait_holds_the_floor_until_its_submit_completes() {
        let mut waits = PendingWaits::default();
        assert_eq!(waits.floor(9), 9);
        waits.push(4, 10, 0);
        waits.push(7, 11, 0);
        assert_eq!(waits.floor(9), 4);
        waits.prune(10);
        assert_eq!(waits.floor(9), 7);
        waits.push(12, 12, 11);
        assert_eq!(waits.floor(9), 9);
    }

    #[test]
    fn a_signal_past_the_value_difference_is_refused() {
        let Some(device) = device(8) else { return };
        let fence = device.create_fence(5).unwrap();
        let before = device.submitted_serial();
        let signal = |value| submit(&device, QueueKind::Graphics, &[], &[(fence.clone(), value)]);
        refused_for_order(signal(14));
        refused_for_order(signal(1 << 40));
        assert_eq!(device.submitted_serial(), before);
        assert_eq!((fence.signalled_value(), fence.completed_value()), (5, 5));
        assert_eq!(device.take_validation_errors().len(), 2);
        // The limit itself is allowed, and the next one is measured from the value reached.
        signal(13).unwrap();
        fence.wait(13, WAIT).unwrap();
        signal(21).unwrap();
        fence.wait(21, WAIT).unwrap();
        assert_eq!(fence.completed_value(), 21);
        no_errors(&device);
    }

    #[test]
    fn a_wait_past_the_value_difference_is_refused() {
        let Some(device) = device(8) else { return };
        let fence = device.create_fence(0).unwrap();
        for value in [8, 16] {
            submit(&device, QueueKind::Graphics, &[], &[(fence.clone(), value)]).unwrap();
            fence.wait(value, WAIT).unwrap();
        }
        let before = device.submitted_serial();
        let wait = |value| submit(&device, QueueKind::Graphics, &[(fence.clone(), value)], &[]);
        refused_for_order(wait(7));
        assert_eq!(device.submitted_serial(), before);
        assert_eq!(device.take_validation_errors().len(), 1);
        wait(8).unwrap();
        // A wait in the same submit bounds its signals as well.
        refused_for_order(submit(
            &device,
            QueueKind::Graphics,
            &[(fence.clone(), 9)],
            &[(fence.clone(), 18)],
        ));
        device.take_validation_errors();
        device.wait_idle().unwrap();
        submit(
            &device,
            QueueKind::Graphics,
            &[(fence.clone(), 9)],
            &[(fence.clone(), 17)],
        )
        .unwrap();
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    #[test]
    fn an_idle_queue_is_raised_before_a_far_signal() {
        let Some(device) = device(8) else { return };
        for _ in 0..50 {
            submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        }
        assert_eq!(counter(&device, 1), 0);
        let queue = &device.shared.timeline.queues[1];
        {
            let submitted = device.shared.timeline.lock_submitted();
            device.shared.make_room(queue, *submitted).unwrap();
        }
        assert_eq!(counter(&device, 1), 50);
        let serial = submit(&device, QueueKind::AsyncCompute, &[], &[]).unwrap();
        assert_eq!(serial, 51);
        device.wait_idle().unwrap();
        assert_eq!(counter(&device, 1), 51);
        assert_eq!(device.completed_serial(), 51);
        no_errors(&device);
    }

    #[test]
    fn a_queue_held_back_by_its_own_work_is_waited_for() {
        let Some(device) = device(8) else { return };
        for _ in 0..50 {
            submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        }
        // Stands in for a batch at serial 3 still running on the compute queue: the thread
        // below finishes it.
        let queue = &device.shared.timeline.queues[1];
        queue.state().pending.push_back(3);
        std::thread::scope(|scope| {
            let finish = scope.spawn(|| {
                std::thread::yield_now();
                let info = vk::SemaphoreSignalInfo::default()
                    .semaphore(queue.semaphore)
                    .value(3);
                // SAFETY: a live timeline semaphore at 0, with nothing on the GPU using it.
                unsafe { device.shared.raw.signal_semaphore(&info) }.unwrap();
            });
            let submitted = device.shared.timeline.lock_submitted();
            device.shared.make_room(queue, *submitted).unwrap();
            finish.join().unwrap();
        });
        assert!(queue.state().pending.is_empty());
        assert_eq!(counter(&device, 1), 50);
        no_errors(&device);
    }

    #[test]
    fn a_submit_that_waited_while_the_device_was_lost_takes_no_serial() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        let held = device.shared.timeline.lock_submitted();
        let late = {
            let device = device.clone();
            std::thread::spawn(move || submit(&device, QueueKind::Graphics, &[], &[]))
        };
        // Time for the other thread to pass its first check and wait for the lock.
        std::thread::sleep(Duration::from_millis(100));
        assert!(device.shared.timeline.mark_lost("test", 0));
        assert_eq!(*held, 1);
        drop(held);
        assert!(matches!(late.join().unwrap(), Err(RhiError::DeviceLost(_))));
        assert_eq!(device.submitted_serial(), 1);
    }

    #[test]
    fn one_submit_cannot_signal_a_fence_twice() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let fence = device.create_fence(0).unwrap();
        let twice = [(fence.clone(), 1), (fence.clone(), 2)];
        refused_for_order(submit(&device, QueueKind::Graphics, &[], &twice));
        assert_eq!((fence.signalled_value(), device.submitted_serial()), (0, 0));
        submit(&device, QueueKind::Graphics, &[], &twice[1..]).unwrap();
        fence.wait(2, WAIT).unwrap();
        assert_eq!(device.take_validation_errors().len(), 1);
    }

    #[test]
    fn a_fence_another_queue_still_signals_needs_a_wait() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let (gate, fence) = (
            device.create_fence(0).unwrap(),
            device.create_fence(0).unwrap(),
        );
        // Holds the copy queue's submit until the test lets it go: a wait on a value no submit
        // promised is refused, so the gate's promise is made by hand and kept from the host.
        gate.state().signalled = 1;
        let hold = [(gate.clone(), 1)];
        submit(&device, QueueKind::Copy, &hold, &[(fence.clone(), 1)]).unwrap();
        let next = [(fence.clone(), 2)];
        refused_for_order(submit(&device, QueueKind::Graphics, &[], &next));
        assert_eq!(device.submitted_serial(), 1);
        // The same queue lands its signals in order, so it needs no wait.
        submit(&device, QueueKind::Copy, &[], &next).unwrap();
        // Another queue does, and with one it is accepted.
        refused_for_order(submit(
            &device,
            QueueKind::Graphics,
            &[],
            &[(fence.clone(), 3)],
        ));
        // The one Vulkan queue under these timelines runs batches in order, so let it go first.
        let info = vk::SemaphoreSignalInfo::default()
            .semaphore(gate.inner.semaphore)
            .value(1);
        // SAFETY: a live timeline semaphore at 0 that no submit signals.
        unsafe { device.shared.raw.signal_semaphore(&info) }.unwrap();
        submit(
            &device,
            QueueKind::Graphics,
            &[(fence.clone(), 2)],
            &[(fence.clone(), 3)],
        )
        .unwrap();
        fence.wait(3, WAIT).unwrap();
        // Landed, so any queue may go on without a wait.
        submit(&device, QueueKind::AsyncCompute, &[], &[(fence.clone(), 4)]).unwrap();
        fence.wait(4, WAIT).unwrap();
        assert_eq!(device.take_validation_errors().len(), 2, "the two refusals");
    }

    /// A list still runs when what it uses was destroyed after it was recorded, as on `wgpu`:
    /// `euc_rhi`'s sprites destroy a frame's atlas and vertices before the frame is submitted.
    /// The resources wait for that submit, not only for the work before the destroy.
    #[test]
    fn a_list_runs_with_what_was_destroyed_since_it_was_recorded() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
        let make = |bytes: [u8; 256]| {
            device
                .create_buffer_init(&BufferDesc::new("gone", 256, usage), &bytes)
                .unwrap()
        };
        let texture = device
            .create_texture(&euc_rhi::TextureDesc::d2(
                "gone",
                4,
                4,
                euc_rhi::Format::Rgba8Unorm,
                euc_rhi::TextureUsage::COPY_SRC | euc_rhi::TextureUsage::COPY_DST,
            ))
            .unwrap();
        let (gone, kept) = (make([7; 256]), make([0; 256]));
        let layout = euc_rhi::BufferTextureLayout {
            offset: 0,
            bytes_per_row: 256,
            rows_per_image: 1,
        };
        let region = euc_rhi::TextureRegion::full(4, 1);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_buffer_to_texture(gone, &layout, texture, &region);
        encoder.copy_texture_to_buffer(texture, &region, kept, &layout);
        device.destroy_buffer(gone);
        device.destroy_texture(texture);
        device.wait_idle().unwrap();
        assert_eq!(
            device.memory_report().pending_destroy,
            2,
            "what a list records is not freed under it"
        );
        let list = encoder.finish();
        let serial = device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
        // Nothing pins them now, and all the work submitted before the destroys is finished; the
        // submit that used them is not known to be.
        device.collect_resources(serial - 1);
        assert_eq!(device.memory_report().pending_destroy, 2);
        assert_eq!(device.read_buffer(kept, 0, 16).unwrap(), [7; 16]);
        device.wait_idle().unwrap();
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        assert_eq!(device.take_validation_errors().len(), 0);
    }

    /// A placed resource's memory may be another's once it is destroyed, so a list that still uses
    /// it is refused; and a heap outlives a list whose placed resource went first.
    #[test]
    fn a_list_whose_placed_resource_was_destroyed_is_refused() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let desc = BufferDesc::new("placed", 256, BufferUsage::COPY_SRC | BufferUsage::COPY_DST);
        let heap = device.create_transient_heap(1 << 16).unwrap();
        let placed = device.place_buffer(heap, 0, &desc).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.clear_buffer(placed, 0, None);
        device.destroy_buffer(placed);
        device.destroy_transient_heap(heap);
        device.wait_idle().unwrap();
        assert_eq!(device.memory_report().pending_destroy, 2);
        let before = device.submitted_serial();
        let refused = device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[]);
        assert!(
            matches!(&refused, Err(RhiError::Validation(e)) if e.kind == ValidationKind::InvalidHandle),
            "{refused:?}"
        );
        assert_eq!(device.submitted_serial(), before);
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        // Only the refusal: the layer saw nothing.
        assert_eq!(device.take_validation_errors().len(), 1);
    }

    /// RHI-12c: what every queue writes is shared between their families, when they have several.
    #[test]
    fn a_buffer_of_several_families_is_concurrent() {
        let info = |families: &[u32]| {
            let families = distinct(families.iter().copied());
            let info =
                crate::resources::buffer_info(64, vk::BufferUsageFlags::TRANSFER_DST, &families);
            (info.sharing_mode, info.queue_family_index_count, families)
        };
        let (concurrent, exclusive) = (vk::SharingMode::CONCURRENT, vk::SharingMode::EXCLUSIVE);
        assert_eq!(info(&[0, 2, 1]), (concurrent, 3, vec![0, 2, 1]));
        assert_eq!(info(&[0, 2, 0]), (concurrent, 2, vec![0, 2]));
        assert_eq!(info(&[3, 3, 3]), (exclusive, 0, vec![3]));
        assert_eq!(info(&[]), (exclusive, 0, vec![]));
    }

    /// RHI-12c: two queues never use a timestamp pool at once, and only a queue that takes one over
    /// waits.
    #[test]
    fn timestamps_move_between_queues_in_order() {
        let Some(device) = device(1 << 31) else {
            return;
        };
        let pool = device.create_timestamp_pool(2).unwrap();
        // A batch still running on the copy queue, which a wait for every queue would take in.
        let copy = &device.shared.timeline.queues[2];
        submit(&device, QueueKind::Copy, &[], &[]).unwrap();
        let mut waits = Vec::new();
        for (kind, timed) in [
            (QueueKind::Graphics, true),
            (QueueKind::Graphics, true),
            (QueueKind::AsyncCompute, false),
            (QueueKind::AsyncCompute, true),
            (QueueKind::AsyncCompute, true),
            (QueueKind::Graphics, true),
        ] {
            let mut encoder = device.encoder(kind);
            if timed {
                encoder.write_timestamp(pool.at(0));
            }
            copy.state().pending = [1].into();
            copy.state().waits = PendingWaits::default();
            let list = encoder.finish();
            device.queue(kind).submit(vec![list], &[], &[]).unwrap();
            waits.push(!copy.state().waits.0.is_empty());
        }
        assert_eq!(waits, [false, false, false, true, false, true]);
        copy.state().pending.clear();
        device.wait_idle().unwrap();
        assert_eq!(device.take_validation_errors(), []);
    }

    #[test]
    fn a_far_wait_for_uploads_moves_up_to_a_later_value() {
        let Some(device) = device(8) else { return };
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "far.upload",
                256,
                BufferUsage::COPY_DST | BufferUsage::STORAGE,
            ))
            .unwrap();
        device.write_buffer(buffer, 0, &[7; 256]).unwrap();
        submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        // Stands in for a batch at serial 1 still running on the copy queue, so no serial counts
        // as completed and the uploads' submit is still waited for. Made up after that submit,
        // which would wait for it.
        let copy = &device.shared.timeline.queues[2];
        copy.state().pending.push_back(1);
        for _ in 1..30 {
            submit(&device, QueueKind::Graphics, &[], &[]).unwrap();
        }
        assert_eq!(*device.shared.carried_at.lock().unwrap(), Some((0, 1)));
        assert_eq!(device.completed_serial(), 0);
        let serial = submit(&device, QueueKind::AsyncCompute, &[], &[]).unwrap();
        // 8 behind the graphics queue's newest signal, not the uploads' own serial.
        let waits: Vec<_> = device.shared.timeline.queues[0]
            .state()
            .waits
            .0
            .iter()
            .copied()
            .collect();
        assert_eq!(waits, [(22, serial)]);
        let info = vk::SemaphoreSignalInfo::default()
            .semaphore(copy.semaphore)
            .value(1);
        // SAFETY: a live timeline semaphore at 0, with nothing on the GPU using it.
        unsafe { device.shared.raw.signal_semaphore(&info) }.unwrap();
        device.wait_idle().unwrap();
        assert_eq!(device.completed_serial(), serial);
        no_errors(&device);
    }

    #[test]
    fn every_value_stays_in_range_under_a_tiny_limit() {
        // `submit` itself checks each batch's values in this build (`assert_in_range`).
        for limit in [1, 2, 5] {
            let Some(device) = device(limit) else { return };
            let fence = device.create_fence(0).unwrap();
            let mut value = 0;
            for step in 0..200u64 {
                let kind = if step % 7 == 3 {
                    QueueKind::AsyncCompute
                } else {
                    QueueKind::Graphics
                };
                let waits = [(fence.clone(), value)];
                // A signal the GPU has not caught up with is refused; the fence then stays.
                match submit(&device, kind, &waits, &[(fence.clone(), value + 1)]) {
                    Ok(_) => value += 1,
                    Err(err) => {
                        refused_for_order(Err(err));
                        fence.wait(value, WAIT).unwrap();
                        device.poll();
                    }
                }
            }
            device.wait_idle().unwrap();
            assert_eq!(fence.completed_value(), value);
            assert_eq!(device.completed_serial(), device.submitted_serial());
            let errors = device.take_validation_errors();
            assert!(
                errors.iter().all(|e| e.kind == ValidationKind::FenceOrder),
                "{errors:?}"
            );
        }
    }

    #[test]
    fn a_submit_that_loses_the_device_keeps_its_command_pools() {
        let Some(device) = device(8) else { return };
        device.wait_idle().unwrap();
        let (_, free) = device.command_pools();
        let list = device.encoder(QueueKind::Graphics).finish();
        let timeline = &device.shared.timeline;
        timeline.lose_next_submit.store(true, Ordering::Relaxed);
        let submitted = device.submitted_serial();
        let result = device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[]);
        assert!(matches!(result, Err(RhiError::DeviceLost(_))), "{result:?}");
        assert!(device.is_lost());
        assert_eq!(device.submitted_serial(), submitted);
        // The batch's pool waits for a serial that never completes; it is not reset.
        device.collect_garbage();
        assert_eq!(device.command_pools(), (1, free.saturating_sub(1)));
    }

    /// The batch may have begun when the device was lost, so what it uses is never freed, though
    /// it was destroyed when all the work before it had finished.
    #[test]
    fn a_submit_that_loses_the_device_keeps_what_was_destroyed_under_it() {
        let Some(device) = device(8) else { return };
        let buffer = device
            .create_buffer(&BufferDesc::new("lost", 256, BufferUsage::COPY_DST))
            .unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.clear_buffer(buffer, 0, None);
        let list = encoder.finish();
        device.destroy_buffer(buffer);
        device.wait_idle().unwrap();
        let timeline = &device.shared.timeline;
        timeline.lose_next_submit.store(true, Ordering::Relaxed);
        let queue = device.queue(QueueKind::Graphics);
        assert!(queue.submit(vec![list], &[], &[]).is_err());
        device.collect_garbage();
        assert_eq!(device.memory_report().pending_destroy, 1);
    }
}
