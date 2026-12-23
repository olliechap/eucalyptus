//! Command encoders and lists. Each list records into a command buffer of its own pool, taken
//! from the device's recycler: a pool goes back to the free list when its list is dropped
//! unsubmitted, or when the submit that ran it has completed, and is reset whole then. One pool
//! per list keeps recording free of locks and lets any thread record (a pool is externally
//! synchronised, and a list is used by one thread at a time).
//!
//! RHI-10a records no commands of its own: an encoder makes an empty list, which submits as a
//! real command buffer. RHI-10b adds [`CommandEncoder::barriers`], which checks barriers, notes
//! placed resources for the aliasing check and records one conservative memory barrier; RHI-10c
//! adds the copies (`copy.rs`), each with a full memory barrier before it and one at the end of
//! its list, so a copy and whatever reads or writes its bytes before or after it are ordered as
//! `wgpu` orders them. Precise barriers (RHI-11), and passes and draws (RHI-12) record into the
//! same buffers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use ash::vk;
use euc_rhi::{
    AliasEvent, Barrier, Buffer, EncoderStats, Placed, QueueKind, RawHandle, Texture,
    ValidationKind,
};

use crate::device::{Device, Shared};
use crate::readback::OwedRead;
use crate::resources::Pin;

/// Free pools the recycler keeps; more are destroyed as they come back.
const MAX_FREE_POOLS: usize = 64;

/// A command pool with its one primary command buffer.
pub(crate) struct PoolEntry {
    family: u32,
    pool: vk::CommandPool,
    pub(crate) buffer: vk::CommandBuffer,
}

/// The device's command pools: free ones by family, and ones a submit still runs, by serial.
#[derive(Default)]
pub(crate) struct PoolRecycler {
    free: Mutex<Vec<PoolEntry>>,
    in_flight: Mutex<VecDeque<(u64, PoolEntry)>>,
}

impl PoolRecycler {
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
            }),
            Err(err) => {
                // SAFETY: the pool holds no buffers and was never used.
                unsafe { raw.destroy_command_pool(pool, None) };
                Err(err)
            }
        }
    }

    /// Returns a pool whose buffer was never submitted (or whose submit completed).
    fn release(&self, raw: &ash::Device, entry: PoolEntry) {
        // SAFETY: the pool's buffer is not pending on any queue: it was never submitted, or its
        // submit has completed (VUID-vkResetCommandPool-commandPool-00040); the caller owns the
        // pool exclusively.
        let reset =
            unsafe { raw.reset_command_pool(entry.pool, vk::CommandPoolResetFlags::empty()) };
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        if reset.is_ok() && free.len() < MAX_FREE_POOLS {
            free.push(entry);
        } else {
            drop(free);
            // SAFETY: as above, nothing pending uses the pool or its buffer.
            unsafe { raw.destroy_command_pool(entry.pool, None) };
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
            // SAFETY: the caller's contract: nothing pending uses any pool
            // (VUID-vkDestroyCommandPool-commandPool-00041).
            unsafe { raw.destroy_command_pool(entry.pool, None) };
        }
    }
}

/// What the encoder recorded last, for the copies' barriers (RHI-10c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Last {
    /// Nothing yet: earlier submits may still touch a copy's bytes.
    Nothing,
    /// A full memory barrier: the next copy needs none before it.
    Barrier,
    /// A transfer command: a barrier must follow before anything else, or at the list's end.
    Copy,
}

/// Records commands for one queue kind.
pub struct CommandEncoder {
    pub(crate) device: Device,
    queue: QueueKind,
    pub(crate) entry: Option<PoolEntry>,
    pub(crate) stats: EncoderStats,
    /// Uses of placed resources and aliasing barriers, in order, while the device has placed
    /// resources and validation is on (RHI-10b).
    aliases: Vec<AliasEvent>,
    alias_tracking: bool,
    pub(crate) last: Last,
    /// Live buffers and textures this list's commands touch: its submit refuses it if one has
    /// been destroyed since, and sets the buffers' last-use serial (RHI-10c).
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
}

impl CommandEncoder {
    pub(crate) fn new(device: Device, queue: QueueKind, _label: &str) -> Self {
        let entry = if device.is_lost() {
            None
        } else {
            begin(&device.shared, queue)
        };
        let alias_tracking = device.shared.resources.has_placed() && device.validation_enabled();
        Self {
            device,
            queue,
            entry,
            stats: EncoderStats::default(),
            aliases: Vec::new(),
            alias_tracking,
            last: Last::Nothing,
            buffer_uses: Vec::new(),
            texture_uses: Vec::new(),
            pins: Vec::new(),
            staging_frame: None,
            host_read: false,
            host_writes: Vec::new(),
            reads: Vec::new(),
        }
    }

    pub(crate) fn report(&mut self, kind: ValidationKind, message: String) {
        self.stats.validation_errors += 1;
        self.device.shared.errors.report(kind, message);
    }

    /// Checks barriers from the render graph and records them. Until RHI-11 issues each one
    /// precisely, a call with any barrier records one full memory barrier (every stage's
    /// writes made visible to every later stage), which orders whatever the list holds; image
    /// layouts are not tracked yet. Barriers on destroyed resources are logged; uses of placed
    /// resources, and `Barrier::Aliasing`, are noted for the aliasing check its submit runs.
    pub fn barriers(&mut self, barriers: &[Barrier]) {
        if barriers.is_empty() {
            return;
        }
        self.stats.barriers += barriers.len() as u32;
        let validate = self.device.validation_enabled();
        for barrier in barriers {
            match *barrier {
                Barrier::Global { .. } => {}
                Barrier::Buffer { buffer, .. } => {
                    if !self.use_buffer(buffer) && validate {
                        self.report(
                            ValidationKind::InvalidHandle,
                            format!("barrier on destroyed buffer {buffer:?}"),
                        );
                    }
                }
                Barrier::Texture { texture, .. } => {
                    if !self.use_texture(texture) && validate {
                        self.report(
                            ValidationKind::InvalidHandle,
                            format!("barrier on destroyed texture {texture:?}"),
                        );
                    }
                }
                Barrier::Aliasing { before, after } => {
                    self.note(AliasEvent::Activate(after));
                    self.keep(after);
                    if validate {
                        for resource in before.into_iter().chain([after]) {
                            let live = match resource {
                                Placed::Buffer(b) => self.device.buffer_desc(b).is_some(),
                                Placed::Texture(t) => self.device.texture_desc(t).is_some(),
                            };
                            if !live {
                                self.report(
                                    ValidationKind::InvalidHandle,
                                    format!("aliasing barrier on destroyed {resource:?}"),
                                );
                            }
                        }
                    }
                }
            }
        }
        // A placed texture made active by an aliasing barrier starts over from `UNDEFINED`: its
        // bytes are another resource's until written.
        let mut images = Vec::new();
        for barrier in barriers {
            if let Barrier::Aliasing {
                after: Placed::Texture(texture),
                ..
            } = *barrier
                && let Some((image, desc)) = self.device.texture_info(texture)
            {
                images.push(
                    vk::ImageMemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_access_mask(
                            vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE,
                        )
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::GENERAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(image)
                        .subresource_range(crate::copy::whole_image(&desc)),
                );
            }
        }
        self.full_barrier(&images);
    }

    /// Records one full memory barrier (every stage's writes visible to every later stage's
    /// reads and writes), with `images` moved between layouts in the same dependency. After a
    /// copy into readback memory it makes the bytes visible to the host too, which waiting for the
    /// submit does not.
    pub(crate) fn full_barrier(&mut self, images: &[vk::ImageMemoryBarrier2<'_>]) {
        let Some(entry) = &self.entry else { return };
        let all = vk::PipelineStageFlags2::ALL_COMMANDS;
        let (host_stage, host_access) = if self.host_read {
            (vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ)
        } else {
            (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE)
        };
        let memory = [vk::MemoryBarrier2::default()
            .src_stage_mask(all)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(all | host_stage)
            .dst_access_mask(
                vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE | host_access,
            )];
        let dependency = vk::DependencyInfo::default()
            .memory_barriers(&memory)
            .image_memory_barriers(images);
        // SAFETY: the buffer is recording (begun in `begin`) and only this encoder has it; no
        // render pass is open (none exist before RHI-12); `ALL_COMMANDS`, `HOST` and the memory
        // and host access flags are valid on every queue family with `synchronization2` on
        // (VUID-vkCmdPipelineBarrier2-synchronization2-03848); each image barrier names a live
        // image of this device, a subresource range inside it, and the layout it is in (the
        // callers' contract), with no queue family transfer.
        unsafe {
            self.device
                .shared
                .raw
                .cmd_pipeline_barrier2(entry.buffer, &dependency)
        };
        self.last = Last::Barrier;
        self.host_read = false;
    }

    /// Records that the list uses `resource`, if its handle still resolves; whether it does.
    fn keep(&mut self, resource: Placed) -> bool {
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

    /// Ends recording.
    pub fn finish(mut self) -> CommandList {
        if self.last == Last::Copy || self.host_read {
            self.full_barrier(&[]);
        }
        let shared = &self.device.shared;
        let mut entry = self.entry.take();
        if let Some(recorded) = entry.take() {
            // SAFETY: the buffer is in the recording state (begun in `begin`) and only this
            // encoder has it (VUID-vkEndCommandBuffer-commandBuffer-00059).
            match unsafe { shared.raw.end_command_buffer(recorded.buffer) } {
                Ok(()) => entry = Some(recorded),
                Err(err) => {
                    shared.errors.report(
                        ValidationKind::Backend,
                        format!("vkEndCommandBuffer: {err}"),
                    );
                    shared.pools.release(&shared.raw, recorded);
                }
            }
        }
        let recorded = entry.is_some();
        CommandList {
            device: self.device.clone(),
            queue: self.queue,
            entry,
            stats: self.stats,
            aliases: std::mem::take(&mut self.aliases),
            buffer_uses: std::mem::take(&mut self.buffer_uses),
            texture_uses: std::mem::take(&mut self.texture_uses),
            _pins: std::mem::take(&mut self.pins),
            staging_frame: self.staging_frame,
            host_writes: std::mem::take(&mut self.host_writes),
            // A list that could not be recorded copies nothing: its reads fail now.
            reads: if recorded {
                std::mem::take(&mut self.reads)
            } else {
                Vec::new()
            },
        }
    }
}

impl Drop for CommandEncoder {
    fn drop(&mut self) {
        // An encoder dropped while recording: resetting its pool resets the buffer.
        if let Some(entry) = self.entry.take() {
            self.device
                .shared
                .pools
                .release(&self.device.shared.raw, entry);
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
/// the memory of every buffer and texture it names, destroyed ones included.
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
    _pins: Vec<Pin>,
    pub(crate) staging_frame: Option<u64>,
    /// The readback buffers it writes, and the in-stream reads its submit settles (RHI-10d).
    pub(crate) host_writes: Vec<RawHandle>,
    pub(crate) reads: Vec<OwedRead>,
}

impl CommandList {
    pub fn queue(&self) -> QueueKind {
        self.queue
    }

    pub fn stats(&self) -> EncoderStats {
        self.stats
    }

    pub(crate) fn same_device(&self, shared: &Arc<Shared>) -> bool {
        Arc::ptr_eq(&self.device.shared, shared)
    }

    pub(crate) fn raw(&self) -> Option<vk::CommandBuffer> {
        self.entry.as_ref().map(|e| e.buffer)
    }

    /// The list was submitted at `serial`: its pool waits for that serial to complete.
    pub(crate) fn retire(&mut self, serial: u64) {
        if let Some(entry) = self.entry.take() {
            self.device.shared.pools.retire(serial, entry);
        }
    }
}

impl Drop for CommandList {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            self.device
                .shared
                .pools
                .release(&self.device.shared.raw, entry);
        }
    }
}

impl Device {
    /// Command pools a submit still runs, and free ones kept for the next encoders.
    pub fn command_pools(&self) -> (usize, usize) {
        self.shared.pools.counts()
    }
}
