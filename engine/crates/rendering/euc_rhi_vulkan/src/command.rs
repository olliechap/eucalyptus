//! Command encoders and lists. Each list records into a command buffer of its own pool, taken
//! from the device's recycler: a pool goes back to the free list when its list is dropped
//! unsubmitted, or when the submit that ran it has completed, and is reset whole then. One pool
//! per list keeps recording free of locks and lets any thread record (a pool is externally
//! synchronised, and a list is used by one thread at a time).
//!
//! The barriers a list records, and the image states it needs and leaves, are in `barriers.rs`
//! (RHI-11a); the copies in `copy.rs` (RHI-10c, RHI-10d); dispatches in `pass.rs` and render passes
//! in `render_pass.rs` (RHI-12). What a list keeps track of lives in buffers that go back to the
//! device with it ([`Scratch`]), so recording a frame like the last allocates nothing.

use std::collections::VecDeque;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ash::vk;
use euc_rhi::lost_core::PassMarks;
use euc_rhi::pipeline_core::next_list;
use euc_rhi::{
    AliasEvent, Buffer, EncoderStats, PassMark, PipelineHandle, Placed, QueueKind, RawHandle,
    Texture, ValidationKind,
};

use crate::barriers::Tracking;
use crate::binding::ListSets;
use crate::breadcrumbs::{Place, BLOCK, BLOCKS};
use crate::device::{Device, Shared};
use crate::labels::takes_labels;
use crate::pass::{KeptGroups, Open, PassState};
use crate::readback::OwedRead;
use crate::render_pass::Op;
use crate::resources::Pin;
use crate::timestamps::Slot;

/// Free pools the recycler keeps; more are destroyed as they come back.
const MAX_FREE_POOLS: usize = 64;

/// A command pool with its one primary command buffer, and the events its split barriers use.
pub(crate) struct PoolEntry {
    family: u32,
    pool: vk::CommandPool,
    pub(crate) buffer: vk::CommandBuffer,
    events: Vec<vk::Event>,
    /// Events the buffer names: the first of `events`. Each is reset by the buffer that sets it.
    events_used: usize,
    /// The descriptor sets of the list's own bind groups (RHI-12a).
    pub(crate) sets: ListSets,
    /// The breadcrumbs' blocks its passes have their places in, and the places used (RHI-12c).
    blocks: Vec<u32>,
    places_used: u32,
}

impl PoolEntry {
    /// An event nothing else in the buffer uses, unsignalled when the buffer runs: `None` when
    /// Vulkan has none to give.
    pub(crate) fn event(&mut self, raw: &ash::Device) -> Option<vk::Event> {
        if self.events_used == self.events.len() {
            let info = vk::EventCreateInfo::default().flags(vk::EventCreateFlags::DEVICE_ONLY);
            // SAFETY: a live device with `synchronization2` on; events need no feature off the
            // portability subset, which this backend does not turn on
            // (VUID-vkCreateEvent-events-04468).
            let event = unsafe { raw.create_event(&info, None) }.ok()?;
            self.events.push(event);
        }
        self.events_used += 1;
        Some(self.events[self.events_used - 1])
    }

    /// A place for a pass's marks, in a block `clear` empties when it is new to this list; `None`
    /// when every block is in use.
    pub(crate) fn place(&mut self, pools: &PoolRecycler, clear: impl FnOnce(u32)) -> Option<u32> {
        let within = self.places_used % BLOCK;
        if within == 0 {
            let block = pools.take_block()?;
            clear(block);
            self.blocks.push(block);
        }
        self.places_used += 1;
        Some(self.blocks.last()? * BLOCK + within)
    }

    /// Whether the buffer names any event.
    pub(crate) fn used_events(&self) -> bool {
        self.events_used > 0
    }

    /// # Safety
    /// No pending submit uses the pool's buffer, which is the only one that names its events, and
    /// `raw` made them all.
    unsafe fn destroy(mut self, raw: &ash::Device) {
        // SAFETY: the caller's contract (VUID-vkDestroyCommandPool-commandPool-00041,
        // VUID-vkDestroyEvent-event-01145); only the pool's buffer binds its sets.
        unsafe {
            self.sets.destroy(raw);
            raw.destroy_command_pool(self.pool, None);
            for event in self.events {
                raw.destroy_event(event, None);
            }
        }
    }
}

/// The device's command pools: free ones by family, and ones a submit still runs, by serial.
#[derive(Default)]
pub(crate) struct PoolRecycler {
    free: Mutex<Vec<PoolEntry>>,
    in_flight: Mutex<VecDeque<(u64, PoolEntry)>>,
    scratch: Mutex<Vec<Scratch>>,
    /// The breadcrumbs' blocks given back, and how many were ever given out.
    blocks: Mutex<(Vec<u32>, u32)>,
    /// The next list to finish cannot be ended, as one out of host memory.
    #[cfg(test)]
    pub(crate) fail_next_end: AtomicBool,
}

/// The empty buffers an encoder records into: lists give them back when they are dropped.
#[derive(Default)]
struct Scratch {
    aliases: Vec<AliasEvent>,
    tracking: Tracking,
    buffer_uses: Vec<RawHandle>,
    texture_uses: Vec<RawHandle>,
    pins: Vec<Pin>,
    host_writes: Vec<RawHandle>,
    pass: PassState,
    pipelines: Vec<PipelineHandle>,
    groups: KeptGroups,
    stamps: Vec<Slot>,
    marks: PassMarks,
    places: Vec<Place>,
}

impl Scratch {
    /// Lets go of everything the list held.
    fn clear(&mut self) {
        self.aliases.clear();
        self.tracking.clear();
        self.buffer_uses.clear();
        self.texture_uses.clear();
        self.host_writes.clear();
        self.pass.clear();
        self.pipelines.clear();
        self.groups.clear();
        self.stamps.clear();
        self.marks.clear();
        self.places.clear();
        // Last: what the pins keep may go now.
        self.pins.clear();
    }
}

impl PoolRecycler {
    fn scratch(&self) -> Scratch {
        let mut scratch = self.scratch.lock().unwrap_or_else(PoisonError::into_inner);
        scratch.pop().unwrap_or_default()
    }

    fn take_block(&self) -> Option<u32> {
        let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        let (free, made) = &mut *blocks;
        free.pop().or_else(|| {
            let block = (*made < BLOCKS).then_some(*made)?;
            *made += 1;
            Some(block)
        })
    }

    fn keep_scratch(&self, mut used: Scratch) {
        used.clear();
        let mut scratch = self.scratch.lock().unwrap_or_else(PoisonError::into_inner);
        if scratch.len() < MAX_FREE_POOLS {
            scratch.push(used);
        }
    }

    /// A free pool of `family`, or a new one.
    fn acquire(&self, raw: &ash::Device, family: u32) -> Result<PoolEntry, vk::Result> {
        {
            let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = free.iter().rposition(|e| e.family == family) {
                return Ok(free.swap_remove(at));
            }
        }
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::TRANSIENT)
            .queue_family_index(family);
        // SAFETY: `family` is the family of one of the device's queues (the queue plan's), so a
        // valid index for it (VUID-vkCreateCommandPool-queueFamilyIndex-01937).
        let pool = unsafe { raw.create_command_pool(&info, None) }?;
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: `pool` was just made on this device and no other thread has it.
        match unsafe { raw.allocate_command_buffers(&alloc) } {
            Ok(buffers) => Ok(PoolEntry {
                family,
                pool,
                buffer: buffers[0],
                events: Vec::new(),
                events_used: 0,
                sets: ListSets::default(),
                blocks: Vec::new(),
                places_used: 0,
            }),
            Err(err) => {
                // SAFETY: the pool holds no buffers and was never used.
                unsafe { raw.destroy_command_pool(pool, None) };
                Err(err)
            }
        }
    }

    /// Returns a pool whose buffer was never submitted (or whose submit completed).
    fn release(&self, raw: &ash::Device, mut entry: PoolEntry) {
        // SAFETY: the pool's buffer is not pending on any queue: it was never submitted, or its
        // submit has completed (VUID-vkResetCommandPool-commandPool-00040); the caller owns the
        // pool exclusively.
        let reset =
            unsafe { raw.reset_command_pool(entry.pool, vk::CommandPoolResetFlags::empty()) };
        entry.events_used = 0;
        entry.places_used = 0;
        // The buffer that wrote the marks in them has finished, or never ran.
        self.blocks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .append(&mut entry.blocks);
        // SAFETY: as above: only the pool's buffer, now reset, binds its sets.
        unsafe { entry.sets.reset(raw) };
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        if reset.is_ok() && free.len() < MAX_FREE_POOLS {
            free.push(entry);
        } else {
            drop(free);
            // SAFETY: as above, nothing pending uses the pool or its buffer.
            unsafe { entry.destroy(raw) };
        }
    }

    fn retire(&self, serial: u64, entry: PoolEntry) {
        self.in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back((serial, entry));
    }

    /// Frees the pools of submits that have completed.
    pub(crate) fn collect(&self, raw: &ash::Device, completed: u64) {
        let done: Vec<PoolEntry> = {
            let mut in_flight = self
                .in_flight
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut done = Vec::new();
            // Serials enter in submit order, so the completed ones are at the front.
            while in_flight.front().is_some_and(|(s, _)| *s <= completed) {
                if let Some((_, entry)) = in_flight.pop_front() {
                    done.push(entry);
                }
            }
            done
        };
        for entry in done {
            self.release(raw, entry);
        }
    }

    /// Pools in flight and free, for tests.
    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.in_flight
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            self.free
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
        )
    }

    /// # Safety
    /// The device is idle or lost, and no list holds a pool.
    pub(crate) unsafe fn destroy_all(&self, raw: &ash::Device) {
        let free = std::mem::take(&mut *self.free.lock().unwrap_or_else(PoisonError::into_inner));
        let in_flight = std::mem::take(
            &mut *self
                .in_flight
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for entry in free
            .into_iter()
            .chain(in_flight.into_iter().map(|(_, e)| e))
        {
            // SAFETY: the caller's contract: nothing pending uses any pool.
            unsafe { entry.destroy(raw) };
        }
    }
}

/// Records commands for one queue kind.
pub struct CommandEncoder {
    pub(crate) device: Device,
    queue: QueueKind,
    pub(crate) entry: Option<PoolEntry>,
    pub(crate) stats: EncoderStats,
    /// Uses of placed resources and aliasing barriers, in order, while the device has placed
    /// resources and validation is on (RHI-10b).
    pub(crate) aliases: Vec<AliasEvent>,
    alias_tracking: bool,
    /// Its barriers, and the images it moves (RHI-11a).
    pub(crate) tracking: Tracking,
    /// Live buffers and textures this list's commands touch: one destroyed since waits for its
    /// submit, which sets the buffers' last-use serial (RHI-10c).
    pub(crate) buffer_uses: Vec<RawHandle>,
    pub(crate) texture_uses: Vec<RawHandle>,
    /// Keeps them from being freed while this records them, or its list waits for its submit.
    pins: Vec<Pin>,
    /// The staging ring frame of the in-stream slices the list copies.
    pub(crate) staging_frame: Option<u64>,
    /// A copy into readback memory was recorded since the last barrier to the host.
    pub(crate) host_read: bool,
    /// The `MemoryLocation::Readback` buffers the list writes: its submit refuses it while one is
    /// read in place.
    pub(crate) host_writes: Vec<RawHandle>,
    /// The in-stream reads it recorded.
    pub(crate) reads: Vec<OwedRead>,
    /// The open pass and what is bound in it (RHI-12a).
    pub(crate) pass: PassState,
    /// The list's number in the pipeline cache, and the pipelines it noted there.
    pub(crate) list: u64,
    pub(crate) pipelines: Vec<PipelineHandle>,
    /// Bind groups the list uses: held, their sets stay.
    pub(crate) groups: KeptGroups,
    /// Timestamps written and not yet copied to their pools' buffers (RHI-12c).
    pub(crate) stamps: Vec<Slot>,
    /// It uses a timestamp pool: its submit waits for the last one that did on another queue, as
    /// neither queries nor their values may be used by two queues at once.
    pub(crate) timed: bool,
    /// Its breadcrumbs, each one's place for the GPU's marks, and that of the one still open.
    pub(crate) marks: PassMarks,
    pub(crate) places: Vec<Place>,
    pub(crate) open_place: Place,
    /// Markers begun outside any pass and not ended (RHI-12b).
    markers: u32,
    /// Not finished yet, so its buffers are still its own.
    recording: bool,
}

impl CommandEncoder {
    pub(crate) fn new(device: Device, queue: QueueKind, label: &str) -> Self {
        let entry = if device.is_lost() {
            None
        } else {
            begin(&device.shared, queue)
        };
        if let Some(entry) = &entry {
            device.shared.names.set(entry.buffer, label);
        }
        let Scratch {
            aliases,
            tracking,
            buffer_uses,
            texture_uses,
            pins,
            host_writes,
            pass,
            pipelines,
            groups,
            stamps,
            marks,
            places,
        } = device.shared.pools.scratch();
        let alias_tracking = device.shared.resources.has_placed() && device.validation_enabled();
        Self {
            device,
            queue,
            entry,
            stats: EncoderStats::default(),
            aliases,
            alias_tracking,
            tracking,
            buffer_uses,
            texture_uses,
            pins,
            staging_frame: None,
            host_read: false,
            host_writes,
            reads: Vec::new(),
            pass,
            list: next_list(),
            pipelines,
            groups,
            stamps,
            marks,
            places,
            open_place: None,
            timed: false,
            markers: 0,
            recording: true,
        }
    }

    pub(crate) fn report(&mut self, kind: ValidationKind, message: String) {
        self.stats.validation_errors += 1;
        self.device.shared.errors.report(kind, message);
    }

    /// Keeps a staging chunk the list copies from.
    pub(crate) fn keep_chunk(&mut self, pin: Pin) {
        self.pins.push(pin);
    }

    /// Records that the list uses `resource`, if its handle still resolves; whether it does.
    pub(crate) fn keep(&mut self, resource: Placed) -> bool {
        let Some(pin) = self.device.shared.resources.pin(resource) else {
            return false;
        };
        self.pins.push(pin);
        match resource {
            Placed::Buffer(buffer) => self.buffer_uses.push(buffer.raw()),
            Placed::Texture(texture) => self.texture_uses.push(texture.raw()),
        }
        true
    }

    /// Notes a command's use of `buffer`, for the aliasing check and the submit's own; whether
    /// its handle still resolves.
    pub(crate) fn use_buffer(&mut self, buffer: Buffer) -> bool {
        self.note(AliasEvent::Use(buffer.into()));
        self.keep(buffer.into())
    }

    /// As [`Self::use_buffer`], for a texture.
    pub(crate) fn use_texture(&mut self, texture: Texture) -> bool {
        self.note(AliasEvent::Use(texture.into()));
        self.keep(texture.into())
    }

    pub(crate) fn note(&mut self, event: AliasEvent) {
        if self.alias_tracking {
            self.aliases.push(event);
        }
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn queue(&self) -> QueueKind {
        self.queue
    }

    pub fn stats(&self) -> EncoderStats {
        self.stats
    }

    // ---------- Markers (RHI-12b) ----------

    /// The command buffer, where its queue takes labels: markers on one that only copies are counted
    /// and go nowhere.
    fn label_cmd(&self) -> Option<vk::CommandBuffer> {
        self.cmd().filter(|_| takes_labels(self.stages()))
    }

    /// Opens a named span of the commands that follow, for captures; a pass's own end with it.
    pub fn begin_marker(&mut self, name: &str) {
        match self.pass.open {
            Open::SkippedRender => return,
            Open::Render => {
                self.pass.render.begin_marker(name);
                self.pass.markers += 1;
                return;
            }
            Open::Compute => self.pass.markers += 1,
            Open::No => self.markers += 1,
        }
        if let Some(cmd) = self.label_cmd() {
            // SAFETY: the buffer is recording, only this encoder has it, and it takes labels.
            unsafe { self.device.shared.names.begin(cmd, name) };
        }
    }

    pub fn end_marker(&mut self) {
        let open = match self.pass.open {
            Open::SkippedRender => return,
            Open::Render | Open::Compute => &mut self.pass.markers,
            Open::No => &mut self.markers,
        };
        if *open == 0 {
            self.report(
                ValidationKind::EncoderState,
                "end_marker without begin_marker".into(),
            );
            return;
        }
        *open -= 1;
        if self.pass.open == Open::Render {
            self.pass.render.push(Op::EndMarker);
        } else if let Some(cmd) = self.label_cmd() {
            // SAFETY: as in `begin_marker`, which opened one that is counted.
            unsafe { self.device.shared.names.end(cmd) };
        }
    }

    pub fn insert_marker(&mut self, name: &str) {
        match self.pass.open {
            Open::SkippedRender => {}
            Open::Render => self.pass.render.insert_marker(name),
            Open::Compute | Open::No => {
                if let Some(cmd) = self.label_cmd() {
                    // SAFETY: as in `begin_marker`.
                    unsafe { self.device.shared.names.insert(cmd, name) };
                }
            }
        }
    }

    /// The buffers to give back, with what they hold.
    fn take_scratch(&mut self) -> Scratch {
        Scratch {
            aliases: std::mem::take(&mut self.aliases),
            tracking: std::mem::take(&mut self.tracking),
            buffer_uses: std::mem::take(&mut self.buffer_uses),
            texture_uses: std::mem::take(&mut self.texture_uses),
            pins: std::mem::take(&mut self.pins),
            host_writes: std::mem::take(&mut self.host_writes),
            pass: std::mem::take(&mut self.pass),
            pipelines: std::mem::take(&mut self.pipelines),
            groups: std::mem::take(&mut self.groups),
            stamps: std::mem::take(&mut self.stamps),
            marks: std::mem::take(&mut self.marks),
            places: std::mem::take(&mut self.places),
        }
    }

    /// Ends recording. An open pass is ended and open markers closed, each with an error.
    pub fn finish(mut self) -> CommandList {
        self.close_pass();
        while self.markers > 0 {
            self.end_marker();
            self.report(
                ValidationKind::EncoderState,
                "marker left open at finish".into(),
            );
        }
        self.land_timestamps();
        self.end_breadcrumb();
        self.close_barriers();
        let shared = &self.device.shared;
        let mut entry = self.entry.take();
        if let Some(recorded) = entry.take() {
            // SAFETY: the buffer is in the recording state (begun in `begin`) and only this
            // encoder has it (VUID-vkEndCommandBuffer-commandBuffer-00059).
            let ended = unsafe { shared.raw.end_command_buffer(recorded.buffer) };
            #[cfg(test)]
            let ended = if shared.pools.fail_next_end.swap(false, Ordering::Relaxed) {
                Err(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
            } else {
                ended
            };
            match ended {
                Ok(()) => entry = Some(recorded),
                Err(err) => {
                    shared.errors.report(
                        ValidationKind::Backend,
                        format!("vkEndCommandBuffer: {err}"),
                    );
                    shared.pools.release(&shared.raw, recorded);
                    // The places went with it, to other lists.
                    self.places.fill(None);
                }
            }
        }
        // A list that could not be recorded copies nothing: its reads fail now.
        let reads = if entry.is_some() {
            std::mem::take(&mut self.reads)
        } else {
            Vec::new()
        };
        let Scratch {
            aliases,
            tracking,
            buffer_uses,
            texture_uses,
            pins,
            host_writes,
            pass,
            pipelines,
            groups,
            stamps,
            marks,
            places,
        } = self.take_scratch();
        self.recording = false;
        CommandList {
            device: self.device.clone(),
            queue: self.queue,
            entry,
            stats: self.stats,
            aliases,
            buffer_uses,
            texture_uses,
            tracking,
            pins,
            staging_frame: self.staging_frame,
            host_writes,
            reads,
            pipelines,
            groups,
            stamps,
            marks,
            places,
            pass,
            timed: self.timed,
        }
    }
}

impl Drop for CommandEncoder {
    fn drop(&mut self) {
        let shared = &self.device.shared;
        // An encoder dropped while recording: resetting its pool resets the buffer.
        shared.pipelines.settle(&self.pipelines, None);
        if let Some(entry) = self.entry.take() {
            shared.pools.release(&shared.raw, entry);
        }
        // Emptied while this encoder's handle still keeps the device: the pipeline an open pass has
        // bound may be the last hold on it. After `finish` there is nothing left to give back.
        if self.recording {
            let used = self.take_scratch();
            self.device.shared.pools.keep_scratch(used);
        }
    }
}

/// A pool and a begun command buffer for `queue`'s family; `None`, with the error logged, when
/// Vulkan refuses.
fn begin(shared: &Arc<Shared>, queue: QueueKind) -> Option<PoolEntry> {
    let family = shared.timeline.queues[shared.plan.for_kind(queue)].family;
    let entry = match shared.pools.acquire(&shared.raw, family) {
        Ok(entry) => entry,
        Err(err) => {
            shared
                .errors
                .report(ValidationKind::Backend, format!("command pool: {err}"));
            return None;
        }
    };
    let info =
        vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    // SAFETY: the buffer is in the initial state (new, or its pool was reset on release) and
    // this thread alone holds its pool (VUID-vkBeginCommandBuffer-commandBuffer-00049).
    match unsafe { shared.raw.begin_command_buffer(entry.buffer, &info) } {
        Ok(()) => Some(entry),
        Err(err) => {
            shared.errors.report(
                ValidationKind::Backend,
                format!("vkBeginCommandBuffer: {err}"),
            );
            shared.pools.release(&shared.raw, entry);
            None
        }
    }
}

/// A finished list, ready for [`crate::Queue::submit`]. Dropped unsubmitted, its pool goes back
/// to the free list and the reads recorded in it fail. Until it is submitted or dropped it keeps
/// the memory of every buffer and texture it names, destroyed ones included, and of every staging
/// chunk it copies from; one the ring is done with is then in no statistic or report.
pub struct CommandList {
    device: Device,
    queue: QueueKind,
    entry: Option<PoolEntry>,
    stats: EncoderStats,
    /// What the aliasing check reads at submit (RHI-10b).
    pub(crate) aliases: Vec<AliasEvent>,
    /// Buffers and textures its commands touch, and the staging frame of the slices it copies
    /// (RHI-10c).
    pub(crate) buffer_uses: Vec<RawHandle>,
    pub(crate) texture_uses: Vec<RawHandle>,
    /// The states it needs its images in and leaves them in (RHI-11a).
    pub(crate) tracking: Tracking,
    pins: Vec<Pin>,
    pub(crate) staging_frame: Option<u64>,
    /// The readback buffers it writes, and the in-stream reads its submit settles (RHI-10d).
    pub(crate) host_writes: Vec<RawHandle>,
    pub(crate) reads: Vec<OwedRead>,
    /// The pipelines it noted in the cache until it is submitted or dropped, and its groups.
    pipelines: Vec<PipelineHandle>,
    groups: KeptGroups,
    /// Its breadcrumbs, and where the GPU marks them (RHI-12c).
    marks: PassMarks,
    places: Vec<Place>,
    /// Empty, on its way back to the device.
    pass: PassState,
    /// As [`CommandEncoder::timed`].
    pub(crate) timed: bool,
    /// Empty, as `pass` is.
    stamps: Vec<Slot>,
}

impl CommandList {
    pub fn queue(&self) -> QueueKind {
        self.queue
    }

    pub fn stats(&self) -> EncoderStats {
        self.stats
    }

    /// The passes it recorded, in order.
    pub fn passes(&self) -> &[PassMark] {
        self.marks.list()
    }

    /// The passes, each with its place.
    pub(crate) fn breadcrumbs(&self) -> impl Iterator<Item = (&PassMark, Place)> {
        self.marks.list().iter().zip(self.places.iter().copied())
    }

    pub(crate) fn same_device(&self, shared: &Arc<Shared>) -> bool {
        Arc::ptr_eq(&self.device.shared, shared)
    }

    pub(crate) fn raw(&self) -> Option<vk::CommandBuffer> {
        self.entry.as_ref().map(|e| e.buffer)
    }

    /// The list was submitted at `serial`: its pool, and what it bound, wait for that serial to
    /// complete.
    pub(crate) fn retire(&mut self, serial: u64) {
        for group in &self.groups.list {
            group.used_at(serial);
        }
        self.device
            .shared
            .pipelines
            .settle(&self.pipelines, Some(serial));
        self.pipelines.clear();
        if let Some(entry) = self.entry.take() {
            self.device.shared.pools.retire(serial, entry);
        }
    }
}

impl Drop for CommandList {
    fn drop(&mut self) {
        let shared = &self.device.shared;
        shared.pipelines.settle(&self.pipelines, None);
        if let Some(entry) = self.entry.take() {
            shared.pools.release(&shared.raw, entry);
        }
        shared.pools.keep_scratch(Scratch {
            aliases: std::mem::take(&mut self.aliases),
            tracking: std::mem::take(&mut self.tracking),
            buffer_uses: std::mem::take(&mut self.buffer_uses),
            texture_uses: std::mem::take(&mut self.texture_uses),
            pins: std::mem::take(&mut self.pins),
            host_writes: std::mem::take(&mut self.host_writes),
            pass: std::mem::take(&mut self.pass),
            pipelines: std::mem::take(&mut self.pipelines),
            groups: std::mem::take(&mut self.groups),
            stamps: std::mem::take(&mut self.stamps),
            marks: std::mem::take(&mut self.marks),
            places: std::mem::take(&mut self.places),
        });
    }
}

impl Device {
    /// Command pools a submit still runs, and free ones kept for the next encoders.
    pub fn command_pools(&self) -> (usize, usize) {
        self.shared.pools.counts()
    }
}
