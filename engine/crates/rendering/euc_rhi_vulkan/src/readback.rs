//! Reads on Vulkan (RHI-10d): `euc_rhi`'s [`ReadbackCore`] (the chunk model and RHI-22's serial
//! rule, shared with the `wgpu` ring) over chunks of readback memory that are mapped once, when
//! their memory is allocated, and never unmapped.
//!
//! - **Device path.** `read_buffer`, `read_buffer_async`, `read_texture` and `read_texture_async`
//!   put their copy in the ring's pending list and submit. The next submit on a queue of the
//!   graphics family, usually that one, records the list right after the staging ring's pending
//!   uploads, and waits for whatever the other queues were given before it, so a read sees all
//!   work submitted before the call.
//! - **In stream.** [`crate::CommandEncoder::read_buffer`] records its copy where it is called.
//!   Its chunk is shared with no device-path read, and gets a serial only once every list with a
//!   copy into it has been submitted or dropped.
//! - **In place.** A `MemoryLocation::Readback` buffer is already where the CPU can see it, so a
//!   read of one copies nothing: it waits for the work submitted so far and reads the memory. The
//!   GPU may not write the buffer until the read is taken or dropped: a write recorded meanwhile
//!   is skipped, and a list recorded earlier that writes it is refused at submit, alone.
//!
//! Every write into readback memory is followed, in its list, by a barrier that makes it visible to
//! the host. A read *lands* when [`Device::poll`] (or `end_frame`, `wait_idle` or a wait) finds its
//! serial completed: the bytes are invalidated where the memory is not coherent, and the read's
//! waker runs. Only then does [`Readback::try_take`] give them.
//!
//! Lock order: the submit lock, then the ring's lock or the in-place set's (never both), then the
//! resource tables. No waker runs under any of them but the submit lock, and a waker only
//! schedules its task.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;
use euc_rhi::readback_core::{
    check_buffer_read, FrameEnd, MapState, ReadbackCore, TextureRead, Wakers, IN_PLACE,
    READ_ABANDONED, READ_UNSUBMITTED,
};
use euc_rhi::{
    Buffer, BufferUsage, MemoryLocation, Placed, RawHandle, ReadbackStats, RhiError,
    RhiValidationError, Texture, TextureAspect, TextureData, TextureRegion, ValidationKind,
};

use crate::copy::image_copy;
use crate::device::{Device, Shared};
use crate::mapped::MappedBuffer;
use crate::memory::HostRange;
use crate::resources::Pin;

fn validation(message: impl Into<String>) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

fn refuse_inside_fill() -> Result<(), RhiError> {
    if euc_rhi::staging_core::inside_fill() {
        return Err(validation("readback inside a staging fill closure"));
    }
    Ok(())
}

/// A device-path read's copy, recorded by the next graphics-family submit after the uploads.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PendingRead {
    Buffer {
        src: vk::Buffer,
        copy: vk::BufferCopy,
        dst: vk::Buffer,
    },
    Image {
        src: vk::Image,
        copy: vk::BufferImageCopy,
        dst: vk::Buffer,
    },
}

#[derive(Default)]
struct Inner {
    core: ReadbackCore,
    chunks: Vec<Option<Arc<MappedBuffer>>>,
    pending: Vec<PendingRead>,
    /// The chunks the pending list writes.
    pending_chunks: Vec<u32>,
    /// Buffers and textures the pending list reads. Typed, as a buffer and a texture may have the
    /// same raw handle.
    pending_srcs: HashSet<Placed>,
    /// The buffers among them, for their last-use serial.
    pending_buffers: Vec<RawHandle>,
    /// Lists kept between calls, so submits, polls and frame ends allocate nothing once they have
    /// grown (REND-56).
    ids: Vec<u32>,
    destroyed: Vec<u32>,
    frame_end: FrameEnd,
}

/// The readback buffers in use by the CPU side: read in place, or about to be written by a staged
/// upload (RHI-27, RHI-36 and RHI-38's rules).
#[derive(Default)]
struct InPlace {
    reading: HashMap<RawHandle, InPlaceRead>,
    /// Staged writes between their check and their queued copy, by buffer.
    writing: HashMap<RawHandle, u32>,
}

struct InPlaceRead {
    key: u64,
    /// The newest serial the buffer's bytes may depend on; `u64::MAX` until it is known.
    serial: u64,
    offset: u64,
    size: u64,
    range: HostRange,
    /// The outcome, once `serial` has completed and the bytes are visible to the CPU.
    landed: Option<Result<(), vk::Result>>,
    /// Keeps the memory if the buffer is destroyed before the read is taken.
    _pin: Pin,
}

/// What a submit takes from the ring.
pub(crate) struct Reads {
    pub pending: Vec<PendingRead>,
    /// The buffers the pending list reads.
    pub buffers: Vec<RawHandle>,
    chunks: Vec<u32>,
}

/// The device's readback ring and its in-place reads.
#[derive(Default)]
pub(crate) struct ReadbackRing {
    inner: Mutex<Inner>,
    in_place: Mutex<InPlace>,
    pub wakers: Wakers,
}

/// A read's slice of a chunk.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RingSlice {
    chunk: u32,
    generation: u32,
    pub offset: u64,
    /// The chunk's buffer, and its bytes as the CPU sees them: alive until the slice is released,
    /// and while a submit writes it.
    pub buffer: vk::Buffer,
    range: HostRange,
}

impl ReadbackRing {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn in_place(&self) -> MutexGuard<'_, InPlace> {
        self.in_place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stats(&self) -> ReadbackStats {
        self.lock().core.stats()
    }

    fn place(
        inner: &mut Inner,
        shared: &Shared,
        bytes: u64,
        in_stream: bool,
    ) -> Result<RingSlice, RhiError> {
        let placement = inner.core.alloc(bytes, in_stream);
        let at = placement.chunk as usize;
        if let Some(size) = placement.created {
            let made = MappedBuffer::create(
                shared,
                size,
                vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::Readback,
            );
            match made {
                Ok(chunk) => {
                    if inner.chunks.len() <= at {
                        inner.chunks.resize(at + 1, None);
                    }
                    inner.chunks[at] = Some(Arc::new(chunk));
                }
                Err(err) => {
                    inner.core.abort_created(placement.chunk);
                    return Err(err);
                }
            }
        }
        let Some(chunk) = &inner.chunks[at] else {
            return Err(RhiError::Device("readback chunk missing".into()));
        };
        Ok(RingSlice {
            chunk: placement.chunk,
            generation: placement.generation,
            offset: placement.offset,
            buffer: chunk.buffer,
            range: chunk.range,
        })
    }

    /// A slice for a copy recorded in a command list.
    pub(crate) fn alloc_in_stream(
        &self,
        shared: &Shared,
        bytes: u64,
    ) -> Result<RingSlice, RhiError> {
        Self::place(&mut self.lock(), shared, bytes, true)
    }

    /// A slice for a device-path read of `source`, with the copy `record` makes into it put in
    /// the pending list. `live` says whether the source's handle still resolves: asked under the
    /// ring's lock, which a destroy takes to ask whether the list reads it.
    fn alloc_pending(
        &self,
        shared: &Shared,
        bytes: u64,
        source: Placed,
        live: impl FnOnce() -> bool,
        record: impl FnOnce(&RingSlice) -> PendingRead,
    ) -> Result<RingSlice, RhiError> {
        let mut inner = self.lock();
        if !live() {
            return Err(RhiError::InvalidHandle(match source {
                Placed::Buffer(b) => b.raw(),
                Placed::Texture(t) => t.raw(),
            }));
        }
        let slice = Self::place(&mut inner, shared, bytes, false)?;
        inner.pending.push(record(&slice));
        if inner.pending_srcs.insert(source)
            && let Placed::Buffer(buffer) = source
        {
            inner.pending_buffers.push(buffer.raw());
        }
        if !inner.pending_chunks.contains(&slice.chunk) {
            inner.pending_chunks.push(slice.chunk);
        }
        Ok(slice)
    }

    /// True when the pending list reads `resource`.
    pub(crate) fn is_pending_src(&self, resource: Placed) -> bool {
        self.lock().pending_srcs.contains(&resource)
    }

    /// A read is taken or dropped.
    fn release(&self, slice: &RingSlice) {
        let mut inner = self.lock();
        if inner.core.release(slice.chunk, slice.generation) {
            inner.core.unmapped(slice.chunk);
        }
    }

    // ----- the timeline's hooks (inside the submit lock) -----

    /// Before a submit: closes the open chunks it may write and takes the pending list. A submit
    /// off the graphics family (`carries` false) takes none and leaves its chunks open.
    pub(crate) fn before_submit(&self, carries: bool) -> Option<Reads> {
        let mut inner = self.lock();
        if !carries {
            inner.core.begin_submit_in_stream();
            return None;
        }
        inner.core.begin_submit();
        if inner.pending.is_empty() {
            return None;
        }
        inner.pending_srcs.clear();
        Some(Reads {
            pending: std::mem::take(&mut inner.pending),
            buffers: std::mem::take(&mut inner.pending_buffers),
            chunks: std::mem::take(&mut inner.pending_chunks),
        })
    }

    /// After a submit at `serial`, which carried `lists`' reads and the pending list: gives the
    /// reads their serial and tags the closed chunks.
    pub(crate) fn after_submit<'a>(
        &self,
        serial: u64,
        lists: impl Iterator<Item = &'a mut Vec<OwedRead>>,
    ) {
        let mut inner = self.lock();
        for mut read in lists.flat_map(|reads| reads.drain(..)) {
            inner.core.settle(read.chunk, read.generation);
            read.serial.store(serial, Ordering::Release);
            read.settled = true;
        }
        Self::tag(&mut inner, serial);
    }

    /// After a refused submit, or one whose pending list could not be recorded: nothing will write
    /// what the list was to copy, so its reads fail. `serial` is the newest submit's.
    pub(crate) fn reads_dropped(&self, serial: u64, reads: &Reads) {
        let mut inner = self.lock();
        Self::tag(&mut inner, serial);
        for &id in &reads.chunks {
            inner.core.mapped(id, false);
        }
    }

    /// Gives the closed chunks that owe no copy `serial`.
    fn tag(inner: &mut Inner, serial: u64) {
        let mut ids = std::mem::take(&mut inner.ids);
        inner.core.end_submit(serial, &mut ids);
        inner.ids = ids;
    }

    /// At the frame's end: closed chunks whose last list was dropped take `submitted`, one idle
    /// chunk may be trimmed, and the frame advances.
    pub(crate) fn end_frame(&self, shared: &Shared, submitted: u64) {
        let mut inner = self.lock();
        let mut end = std::mem::take(&mut inner.frame_end);
        inner.core.end_frame(submitted, &mut end);
        if let Some(id) = end.trimmed {
            Self::destroy_chunks(shared, &mut inner, &[id]);
        }
        inner.frame_end = end;
    }

    // ----- landing and retiring -----

    /// Lands every read whose serial is at most `completed`, wakes their wakers, and frees the
    /// chunks whose reads are all taken.
    pub(crate) fn collect(&self, shared: &Shared, completed: u64) {
        let mut ids = {
            let mut inner = self.lock();
            let mut ids = std::mem::take(&mut inner.ids);
            inner.core.land(completed, &mut ids);
            for &id in &ids {
                let visible = match &inner.chunks[id as usize] {
                    // SAFETY: the ring holds the chunk, so its memory is alive.
                    Some(chunk) => unsafe {
                        shared
                            .memory
                            .invalidate(&shared.raw, &chunk.range, 0, chunk.range.size)
                    }
                    .is_ok(),
                    None => false,
                };
                if inner.core.mapped(id, visible) {
                    inner.core.unmapped(id);
                }
            }
            let mut destroyed = std::mem::take(&mut inner.destroyed);
            inner.core.retire(completed, &mut destroyed);
            Self::destroy_chunks(shared, &mut inner, &destroyed);
            inner.destroyed = destroyed;
            ids
        };
        for &id in &ids {
            self.wakers.wake_chunk(id);
        }
        ids.clear();
        self.lock().ids = ids;

        let mut woken = Vec::new();
        for read in self.in_place().reading.values_mut() {
            if read.landed.is_none() && read.serial <= completed {
                // SAFETY: the read's pin keeps the buffer and its memory.
                read.landed = Some(unsafe {
                    shared
                        .memory
                        .invalidate(&shared.raw, &read.range, read.offset, read.size)
                });
                woken.push(read.key);
            }
        }
        for key in woken {
            self.wakers.wake_key(key);
        }
    }

    fn destroy_chunks(shared: &Shared, inner: &mut Inner, ids: &[u32]) {
        for &id in ids {
            if let Some(chunk) = inner.chunks.get_mut(id as usize).and_then(Option::take) {
                // SAFETY: the core destroys a chunk only once the serial of the last submit that
                // wrote it has completed and every slice of it is released, or when it is free,
                // so no submit and no read uses it.
                unsafe { chunk.destroy(shared) };
            }
        }
    }

    /// Destroys every chunk, at the device's teardown.
    ///
    /// # Safety
    /// The device is idle or lost, and nothing records, submits or reads any more.
    pub(crate) unsafe fn destroy_all(&self, shared: &Shared) {
        let mut inner = self.lock();
        inner.pending.clear();
        inner.pending_srcs.clear();
        for chunk in inner.chunks.drain(..).flatten() {
            // SAFETY: the caller's contract.
            unsafe { chunk.destroy(shared) };
        }
    }

    // ----- in-place reads -----

    /// Registers a staged write into a readback buffer from its check until its copy is queued;
    /// refused while the buffer is read in place.
    pub(crate) fn begin_staged_write(
        &self,
        buffer: RawHandle,
    ) -> Result<StagedWrite<'_>, RhiError> {
        let mut in_place = self.in_place();
        if in_place.reading.contains_key(&buffer) {
            return Err(validation(
                "the buffer has an in-place read outstanding; take or drop it before writing",
            ));
        }
        *in_place.writing.entry(buffer).or_insert(0) += 1;
        Ok(StagedWrite { ring: self, buffer })
    }

    pub(crate) fn reading_in_place(&self, buffer: RawHandle) -> bool {
        self.in_place().reading.contains_key(&buffer)
    }

    /// Whether any of `buffers` is read in place.
    pub(crate) fn any_read_in_place(&self, buffers: &[RawHandle]) -> bool {
        if buffers.is_empty() {
            return false;
        }
        let in_place = self.in_place();
        buffers.iter().any(|b| in_place.reading.contains_key(b))
    }

    /// `vkMapMemory`-lived chunks alive, for the tests.
    #[cfg(test)]
    pub(crate) fn chunk_mappings(&self) -> Vec<(vk::Buffer, bool)> {
        self.lock()
            .chunks
            .iter()
            .flatten()
            .map(|c| (c.buffer, c.still_mapped()))
            .collect()
    }
}

/// A staged write into a readback buffer whose copy is not queued yet.
pub(crate) struct StagedWrite<'a> {
    ring: &'a ReadbackRing,
    buffer: RawHandle,
}

impl Drop for StagedWrite<'_> {
    fn drop(&mut self) {
        let mut in_place = self.ring.in_place();
        if let Some(count) = in_place.writing.get_mut(&self.buffer) {
            *count -= 1;
            if *count == 0 {
                in_place.writing.remove(&self.buffer);
            }
        }
    }
}

/// An in-stream copy recorded in an encoder or a list. Dropped before its submit settles it, it is
/// abandoned: the read fails at once and its waker runs.
pub(crate) struct OwedRead {
    shared: Arc<Shared>,
    chunk: u32,
    generation: u32,
    serial: Arc<AtomicU64>,
    settled: bool,
}

impl Drop for OwedRead {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let ring = &self.shared.readback;
        self.serial.store(READ_ABANDONED, Ordering::Release);
        ring.lock().core.settle(self.chunk, self.generation);
        ring.wakers.wake_chunk(self.chunk);
    }
}

// ---------- Reads ----------

enum ReadSource {
    Ring(RingSlice),
    /// A `MemoryLocation::Readback` buffer, claimed in the ring's in-place set under this handle.
    InPlace(RawHandle),
}

/// A buffer copy the GPU fills later; take it with [`Readback::try_take`], or await it: it is a
/// [`std::future::Future`] that resolves once its serial has completed and the device has been
/// polled ([`Device::poll`], `end_frame`, `wait_idle` or a wait). Dropping it untaken releases its
/// slice of the readback ring, or its claim on the buffer read in place.
pub struct Readback {
    device: Device,
    source: ReadSource,
    size: u64,
    serial: u64,
    /// For a read recorded in a command list: its list's serial once submitted,
    /// [`READ_UNSUBMITTED`] before, [`READ_ABANDONED`] if it never will be.
    in_stream: Option<Arc<AtomicU64>>,
    /// Its waker's key: always, for a read in place; once polled, for a ring's.
    key: Option<u64>,
    done: bool,
}

impl Readback {
    /// The bytes, once the GPU has finished; `None` while it has not, and after the first
    /// `Some`. Call [`Device::poll`] (or [`Device::end_frame`]) between tries. A read recorded in
    /// a list whose chunk another list also copies into, when that other list is then dropped,
    /// lands only after the next submit, `end_frame`, `wait_idle` or [`Readback::wait`]: polling
    /// alone does not finish it. Once the device is lost, a read not yet taken gives
    /// `Err(RhiError::DeviceLost)`.
    pub fn try_take(&mut self) -> Option<Result<Vec<u8>, RhiError>> {
        if self.done {
            return None;
        }
        let shared = &self.device.shared;
        let ready = if let Some(lost) = shared.timeline.lost_error() {
            Err(lost)
        } else if self.abandoned() {
            Err(RhiError::Readback(
                "its command list was dropped or refused before it was submitted".into(),
            ))
        } else {
            self.landed()?
        };
        let result = ready.map(|(range, offset)| {
            let len = self.size as usize;
            // SAFETY: `offset..offset + size` lies inside the range: the ring placed the slice in
            // its chunk, or `check_buffer_read` checked it against the buffer. The memory is
            // mapped and alive: the chunk is kept while the slice is held, and the in-place claim
            // pins the buffer. The bytes are initialised (the GPU wrote them, or they are what
            // fresh memory held) and visible (landed). Nothing writes them now: a chunk is written
            // again only after this slice is released, and no submit writes a claimed buffer.
            unsafe {
                std::slice::from_raw_parts(range.base.as_ptr().add(offset as usize), len).to_vec()
            }
        });
        self.finish();
        Some(result)
    }

    /// Where the bytes are, once they have landed; `None` before.
    fn landed(&self) -> Option<Result<(HostRange, u64), RhiError>> {
        let ring = &self.device.shared.readback;
        match &self.source {
            ReadSource::Ring(slice) => {
                let state = ring.lock().core.state(slice.chunk, slice.generation);
                match state {
                    Some((MapState::Ready, _)) => Some(Ok((slice.range, slice.offset))),
                    Some((MapState::Failed, _)) => Some(Err(RhiError::Readback(
                        "its copy was dropped with a failed submit".into(),
                    ))),
                    _ => None,
                }
            }
            ReadSource::InPlace(buffer) => {
                let in_place = ring.in_place();
                let read = in_place.reading.get(buffer)?;
                Some(match read.landed? {
                    Ok(()) => Ok((read.range, read.offset)),
                    Err(err) => Err(RhiError::Readback(format!(
                        "vkInvalidateMappedMemoryRanges: {err}"
                    ))),
                })
            }
        }
    }

    /// Marks the read taken: releases its slice or its claim, and its waker.
    fn finish(&mut self) {
        self.done = true;
        let ring = &self.device.shared.readback;
        if let Some(key) = self.key.take() {
            ring.wakers.remove(key);
        }
        match &self.source {
            ReadSource::Ring(slice) => ring.release(slice),
            ReadSource::InPlace(buffer) => {
                let claim = ring.in_place().reading.remove(buffer);
                drop(claim);
            }
        }
    }

    /// The timeline serial the copy was submitted with. For a read recorded with
    /// [`crate::CommandEncoder::read_buffer`], 0 until its list is submitted, and 0 if the list
    /// was dropped or refused.
    pub fn serial(&self) -> u64 {
        match &self.in_stream {
            None => self.serial,
            Some(cell) => match cell.load(Ordering::Acquire) {
                READ_ABANDONED => 0,
                serial => serial,
            },
        }
    }

    fn abandoned(&self) -> bool {
        self.in_stream
            .as_ref()
            .is_some_and(|cell| cell.load(Ordering::Acquire) == READ_ABANDONED)
    }

    /// Blocks until the bytes are ready. A read recorded in a command list that has not been
    /// submitted yet is refused with a validation error instead of waiting forever, and so is one
    /// that shares its chunk with a read in such a list.
    pub fn wait(mut self, device: &Device) -> Result<Vec<u8>, RhiError> {
        device.alive()?;
        if self.abandoned() {
            return self.try_take().unwrap_or(Err(RhiError::Timeout));
        }
        let mut serial = self.serial();
        if self.in_stream.is_some() && serial == READ_UNSUBMITTED {
            return Err(validation(
                "wait on a read whose command list has not been submitted",
            ));
        }
        let shared = &self.device.shared;
        if let ReadSource::Ring(slice) = &self.source {
            // The chunk may wait for a serial still: the last other list with a copy into it was
            // dropped since the newest submit.
            let submitted = shared.timeline.lock_submitted();
            let mut inner = shared.readback.lock();
            if inner.core.owed(slice.chunk, slice.generation) {
                return Err(validation(
                    "wait on a read that shares its readback chunk with a read in a list not \
                     submitted yet; submit or drop that list first",
                ));
            }
            let mut ids = std::mem::take(&mut inner.ids);
            ids.clear();
            inner.core.map_settled(*submitted, &mut ids);
            inner.ids = ids;
            if let Some((_, chunk)) = inner.core.state(slice.chunk, slice.generation) {
                serial = serial.max(chunk);
            }
        }
        shared.wait_serial(serial, None)?;
        self.device.poll();
        self.try_take().unwrap_or(Err(RhiError::Timeout))
    }
}

impl Drop for Readback {
    fn drop(&mut self) {
        if !self.done {
            self.finish();
        }
    }
}

impl std::future::Future for Readback {
    type Output = Result<Vec<u8>, RhiError>;

    /// `Pending` until [`Readback::try_take`] would give `Some`; the poll that lands the read (or
    /// a device loss) wakes the newest waker. A poll after `Ready` gives an error. The waker may
    /// run inside a submit, so it must only schedule its task, as every mainstream executor's
    /// does, never poll it inline.
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        if this.done {
            return std::task::Poll::Ready(Err(RhiError::Readback("already taken".into())));
        }
        let wakers = &this.device.shared.readback.wakers;
        let key = *this.key.get_or_insert_with(|| wakers.key());
        let chunk = match &this.source {
            ReadSource::Ring(slice) => slice.chunk,
            ReadSource::InPlace(_) => IN_PLACE,
        };
        // Registered before the check, so a landing between the two still wakes it.
        wakers.register(key, chunk, cx.waker());
        match this.try_take() {
            Some(result) => std::task::Poll::Ready(result),
            None => std::task::Poll::Pending,
        }
    }
}

/// A texture's texels on their way to the CPU ([`Device::read_texture_async`]): a [`Readback`] of
/// its padded rows, which it packs tightly when taken.
pub struct TextureReadback {
    readback: Readback,
    read: TextureRead,
}

impl TextureReadback {
    /// The texels, once the GPU has finished; `None` while it has not, and after the first
    /// `Some`. Once the device is lost, a read not yet taken gives `Err(RhiError::DeviceLost)`.
    pub fn try_take(&mut self) -> Option<Result<TextureData, RhiError>> {
        let mapped = self.readback.try_take()?;
        Some(mapped.map(|mapped| self.read.pack(&mapped)))
    }

    /// The timeline serial the copy was submitted with.
    pub fn serial(&self) -> u64 {
        self.readback.serial()
    }

    /// Blocks until the texels are ready.
    pub fn wait(self, device: &Device) -> Result<TextureData, RhiError> {
        let mapped = self.readback.wait(device)?;
        Ok(self.read.pack(&mapped))
    }
}

impl std::future::Future for TextureReadback {
    type Output = Result<TextureData, RhiError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        std::pin::Pin::new(&mut this.readback)
            .poll(cx)
            .map(|result| result.map(|mapped| this.read.pack(&mapped)))
    }
}

impl Device {
    /// A read of a ring slice, its copy in the pending list: submits it.
    fn submit_read(&self, slice: RingSlice, size: u64) -> Result<Readback, RhiError> {
        // Owns the slice from here, so an error releases it.
        let mut read = self.ring_readback(slice, size, None);
        // The copy rides this submit, right after the uploads queued before this call, or an
        // earlier one another thread made.
        read.serial = self
            .queue(euc_rhi::QueueKind::Graphics)
            .submit(Vec::new(), &[], &[])?;
        Ok(read)
    }

    pub(crate) fn ring_readback(
        &self,
        slice: RingSlice,
        size: u64,
        in_stream: Option<Arc<AtomicU64>>,
    ) -> Readback {
        Readback {
            device: self.clone(),
            source: ReadSource::Ring(slice),
            size,
            serial: 0,
            in_stream,
            key: None,
            done: false,
        }
    }

    /// A read recorded in a command list: its slice's [`Readback`], and what the list owes it.
    pub(crate) fn in_stream_readback(&self, slice: RingSlice, size: u64) -> (Readback, OwedRead) {
        let serial = Arc::new(AtomicU64::new(READ_UNSUBMITTED));
        let owed = OwedRead {
            shared: Arc::clone(&self.shared),
            chunk: slice.chunk,
            generation: slice.generation,
            serial: Arc::clone(&serial),
            settled: false,
        };
        (self.ring_readback(slice, size, Some(serial)), owed)
    }

    /// Copies a buffer range to the CPU. Blocks until the GPU has finished all submitted work.
    pub fn read_buffer(&self, buffer: Buffer, offset: u64, size: u64) -> Result<Vec<u8>, RhiError> {
        self.read_buffer_async(buffer, offset, size)?.wait(self)
    }

    /// Starts copying a buffer range to the CPU without waiting. Take the bytes later with
    /// [`Readback::try_take`]; the GPU writes them after all work submitted before this call.
    /// A `MemoryLocation::Readback` buffer is read in place: do not write it until the read is
    /// taken or dropped.
    pub fn read_buffer_async(
        &self,
        buffer: Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        self.alive()?;
        refuse_inside_fill()?;
        let handle = buffer.raw();
        let info = self
            .buffer_info(buffer)
            .ok_or(RhiError::InvalidHandle(handle))?;
        check_buffer_read(offset, size, info.size)?;
        if info.readback {
            return self.read_in_place(buffer, offset, size);
        }
        if !info.usage.contains(BufferUsage::COPY_SRC) {
            return Err(validation("readback needs a COPY_SRC buffer"));
        }
        let shared = &self.shared;
        let slice = shared.readback.alloc_pending(
            shared,
            size,
            Placed::Buffer(buffer),
            || shared.resources.buffer_live(handle),
            |slice| PendingRead::Buffer {
                src: info.raw,
                copy: vk::BufferCopy {
                    src_offset: offset,
                    dst_offset: slice.offset,
                    size,
                },
                dst: slice.buffer,
            },
        )?;
        self.submit_read(slice, size)
    }

    fn read_in_place(&self, buffer: Buffer, offset: u64, size: u64) -> Result<Readback, RhiError> {
        let handle = buffer.raw();
        let shared = &self.shared;
        let (range, pin) = shared
            .resources
            .host_range(buffer)
            .ok_or(RhiError::InvalidHandle(handle))?;
        let key = shared.readback.wakers.key();
        {
            // One read at a time, checked and claimed in one step (RHI-36), and none while a
            // staged write into the buffer is still being queued (RHI-38): it could otherwise be
            // queued after the flush below and land under the read.
            let mut in_place = shared.readback.in_place();
            if in_place.writing.contains_key(&handle) {
                return Err(validation(
                    "the buffer has a staged write being queued; read it once the write returns",
                ));
            }
            if in_place.reading.contains_key(&handle) {
                return Err(validation(
                    "the buffer already has an in-place read outstanding; take or drop it first",
                ));
            }
            in_place.reading.insert(
                handle,
                InPlaceRead {
                    key,
                    serial: u64::MAX,
                    offset,
                    size,
                    range,
                    landed: None,
                    _pin: pin,
                },
            );
        }
        // Owns the claim from here, so an unwind or an error releases it.
        let mut read = Readback {
            device: self.clone(),
            source: ReadSource::InPlace(handle),
            size,
            serial: 0,
            in_stream: None,
            key: Some(key),
            done: false,
        };
        // Submits check the claim under the submit lock, so every submit that writes the buffer
        // has its serial by now, and any upload into it that waited in the staging ring rides this
        // submit or one before it. If this one is refused the upload is gone, and the buffer's old
        // bytes are not what the caller asked for.
        if shared.staging.has_pending() {
            self.queue(euc_rhi::QueueKind::Graphics)
                .submit(Vec::new(), &[], &[])?;
        }
        read.serial = self.submitted_serial();
        self.alive()?;
        if let Some(claim) = shared.readback.in_place().reading.get_mut(&handle) {
            claim.serial = read.serial;
        }
        Ok(read)
    }

    /// The readback ring's chunks and traffic.
    pub fn readback_stats(&self) -> ReadbackStats {
        self.shared.readback.stats()
    }

    /// Reads one mip and layer of a texture to the CPU. Blocks.
    pub fn read_texture(
        &self,
        texture: Texture,
        mip: u32,
        layer: u32,
    ) -> Result<TextureData, RhiError> {
        self.read_texture_async(texture, mip, layer)?.wait(self)
    }

    /// Starts copying one mip and layer of a texture to the CPU without waiting. The copy is
    /// submitted now, after all work submitted before this call. Take the texels later with
    /// [`TextureReadback::try_take`] after [`Device::poll`] or `end_frame`.
    pub fn read_texture_async(
        &self,
        texture: Texture,
        mip: u32,
        layer: u32,
    ) -> Result<TextureReadback, RhiError> {
        self.alive()?;
        refuse_inside_fill()?;
        let handle = texture.raw();
        let (image, desc) = self
            .texture_info(texture)
            .ok_or(RhiError::InvalidHandle(handle))?;
        let read = TextureRead::new(&desc, mip, layer)?;
        let region = TextureRegion {
            mip,
            origin: [0, 0, layer],
            extent: [read.width, read.height, 1],
            aspect: TextureAspect::All,
        };
        let size = read.size();
        let shared = &self.shared;
        let slice = shared.readback.alloc_pending(
            shared,
            size,
            Placed::Texture(texture),
            || shared.resources.texture_live(handle),
            |slice| PendingRead::Image {
                src: image,
                copy: image_copy(&desc, &region, slice.offset, read.padded, read.height),
                dst: slice.buffer,
            },
        )?;
        Ok(TextureReadback {
            readback: self.submit_read(slice, size)?,
            read,
        })
    }

    /// Mip 0 of a texture as RGBA bytes.
    pub fn read_texture_rgba8(&self, texture: Texture) -> Result<Vec<u8>, RhiError> {
        let data = self.read_texture(texture, 0, 0)?;
        data.to_rgba8()
            .ok_or(RhiError::Unsupported("RGBA8 readback of this format"))
    }

    /// Mip 0 of a texture as four floats per texel.
    pub fn read_texture_f32(&self, texture: Texture) -> Result<Vec<[f32; 4]>, RhiError> {
        let data = self.read_texture(texture, 0, 0)?;
        data.to_f32()
            .ok_or(RhiError::Unsupported("float readback of this format"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;

    use euc_rhi::{
        BufferDesc, BufferTextureLayout, BufferUsage, DeviceDesc, Format, InstanceDesc,
        MemoryLocation, QueueKind, RhiError, TextureAspect, TextureDesc, TextureDimension,
        TextureRegion, TextureUsage, ValidationKind,
    };

    use crate::{Device, Instance};

    fn device() -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .ok()?;
        let best = instance.best_adapter()?;
        instance.create_device(best, &DeviceDesc::for_test()).ok()
    }

    const RW: BufferUsage = BufferUsage::STORAGE
        .union(BufferUsage::COPY_SRC)
        .union(BufferUsage::COPY_DST);

    const TEXELS: TextureUsage = TextureUsage::SAMPLED
        .union(TextureUsage::COPY_DST)
        .union(TextureUsage::COPY_SRC);

    fn no_errors(device: &Device) {
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    fn init(device: &Device, bytes: &[u8]) -> euc_rhi::Buffer {
        device
            .create_buffer_init(&BufferDesc::new("unit", bytes.len() as u64, RW), bytes)
            .unwrap()
    }

    /// A readback buffer holding `bytes`.
    fn in_place(device: &Device, bytes: &[u8]) -> euc_rhi::Buffer {
        let source = init(device, bytes);
        let desc = BufferDesc::new("unit.in_place", bytes.len() as u64, BufferUsage::COPY_DST)
            .with_memory(MemoryLocation::Readback);
        let buffer = device.create_buffer(&desc).unwrap();
        device.submit_with("unit", |encoder| {
            encoder.copy_buffer(source, 0, buffer, 0, bytes.len() as u64);
        });
        buffer
    }

    /// Whether the graphics queue counts as another family's, so its submits carry no pending
    /// list.
    fn set_foreign(device: &Device, on: bool) {
        let shared = &device.shared;
        shared.timeline.queues[shared.plan.graphics]
            .foreign
            .store(on, Ordering::Relaxed);
    }

    struct Wakes(AtomicU32);

    impl std::task::Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn chunks_stay_mapped_and_are_read_whole() {
        let Some(device) = device() else { return };
        let bytes: Vec<u8> = (0..1 << 20).map(|i| (i * 7 / 3) as u8).collect();
        let buffer = init(&device, &bytes);
        // Warm: one pooled chunk, and a dedicated one that goes again.
        device.read_buffer(buffer, 0, 1 << 20).unwrap();
        device.read_buffer(buffer, 0, 64).unwrap();
        device.poll();
        let warm = device.shared.memory.map_count();
        for k in 0..200u64 {
            let at = k * 4100 / 4 * 4;
            let got = device.read_buffer(buffer, at, 1024).unwrap();
            assert_eq!(got, bytes[at as usize..at as usize + 1024]);
        }
        assert_eq!(device.shared.memory.map_count(), warm, "nothing was mapped");
        let chunks = device.shared.readback.chunk_mappings();
        assert!(!chunks.is_empty() && chunks.iter().all(|(_, mapped)| *mapped));
        no_errors(&device);
    }

    #[test]
    fn reads_of_non_coherent_memory_are_invalidated() {
        let Some(device) = device() else { return };
        let memory = &device.shared.memory;
        let bytes: Vec<u8> = (0..=255).collect();
        let (buffer, direct) = (init(&device, &bytes), in_place(&device, &bytes));
        assert_eq!(device.read_buffer(buffer, 4, 8).unwrap(), bytes[4..12]);
        assert_eq!(memory.invalidate_count(), 0, "coherent memory needs none");
        memory.pretend_non_coherent.store(true, Ordering::Relaxed);
        // The ring's chunk, whole, once however many reads share it; the layer checks the range.
        let mut a = device.read_buffer_async(buffer, 4, 8).unwrap();
        device.wait_idle().unwrap();
        assert_eq!(memory.invalidate_count(), 1);
        assert_eq!(a.try_take().unwrap().unwrap(), bytes[4..12]);
        // In place: ranges that start and end off an atom, and at the buffer's end.
        for (n, (at, len)) in [(4, 8), (252, 4), (0, 256)].into_iter().enumerate() {
            let got = device.read_buffer(direct, at, len).unwrap();
            assert_eq!(got, bytes[at as usize..(at + len) as usize]);
            assert_eq!(memory.invalidate_count(), 2 + n as u64);
        }
        // A dedicated allocation, whose last atom may be cut short by its end.
        let size = 200 << 20;
        let desc = BufferDesc::new("unit.big", size, BufferUsage::COPY_DST)
            .with_memory(MemoryLocation::Readback);
        if let Ok(big) = device.create_buffer(&desc) {
            device.submit_with("unit", |encoder| {
                encoder.clear_buffer(big, size - 16, Some(16));
            });
            assert_eq!(device.read_buffer(big, size - 12, 12).unwrap(), [0; 12]);
        }
        no_errors(&device);
    }

    /// Each command that writes readback memory asks for a barrier to the host, which only a full
    /// barrier after it satisfies. No driver here has caches that would show one missing.
    #[test]
    fn writes_into_readback_memory_end_with_a_host_barrier() {
        let Some(device) = device() else { return };
        let source = init(&device, &[1; 1024]);
        let direct = in_place(&device, &[0; 1024]);
        let texture = device
            .create_texture(&TextureDesc::d2("unit", 1, 1, Format::Rgba8Unorm, TEXELS))
            .unwrap();
        let rows = BufferTextureLayout {
            offset: 0,
            bytes_per_row: 256,
            rows_per_image: 1,
        };
        let whole = TextureRegion::full(1, 1);
        type Record<'a> = &'a dyn Fn(&mut crate::CommandEncoder);
        let writes: [Record; 5] = [
            &|e| e.copy_buffer(source, 0, direct, 0, 16),
            &|e| e.clear_buffer(direct, 0, None),
            &|e| e.update_buffer(direct, 0, &[1; 16]),
            &|e| e.copy_texture_to_buffer(texture, &whole, direct, &rows),
            &|e| drop(e.read_buffer(source, 0, 16).unwrap()),
        ];
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_buffer_to_texture(source, &rows, texture, &whole);
        assert!(!encoder.host_read, "device memory needs none");
        for (n, write) in writes.iter().enumerate() {
            write(&mut encoder);
            assert!(encoder.host_read, "write {n}");
            encoder.full_barrier(&[]);
            assert!(!encoder.host_read);
        }
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        no_errors(&device);
    }

    #[test]
    fn a_source_destroyed_after_the_read_is_still_read() {
        let Some(device) = device() else { return };
        let bytes: Vec<u8> = (0..=255).collect();
        // Submitted, then destroyed.
        let buffer = init(&device, &bytes);
        let read = device.read_buffer_async(buffer, 0, 256).unwrap();
        device.destroy_buffer(buffer);
        assert_eq!(read.wait(&device).unwrap(), bytes);
        // Destroyed while the copy waits in the pending list, with every submit so far finished
        // and collected.
        let buffer = init(&device, &bytes);
        let texture = device
            .create_texture(&TextureDesc::d2("unit", 4, 4, Format::R32Uint, TEXELS))
            .unwrap();
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[9; 64], None)
            .unwrap();
        device.wait_idle().unwrap();
        set_foreign(&device, true);
        let mut read = device.read_buffer_async(buffer, 0, 256).unwrap();
        let mut texels = device.read_texture_async(texture, 0, 0).unwrap();
        device.destroy_buffer(buffer);
        device.destroy_texture(texture);
        device.wait_idle().unwrap();
        assert_eq!(device.memory_report().pending_destroy, 2, "both kept");
        assert!(read.try_take().is_none(), "not copied yet");
        set_foreign(&device, false);
        device.submit_with("unit", |_| {});
        device.wait_idle().unwrap();
        assert_eq!(read.try_take().unwrap().unwrap(), bytes);
        assert_eq!(texels.try_take().unwrap().unwrap().bytes, [9; 64]);
        assert_eq!(device.memory_report().pending_destroy, 0);
        // Read in place: the claim keeps the memory, and nothing new is placed over it.
        let direct = in_place(&device, &bytes);
        let mut read = device.read_buffer_async(direct, 0, 256).unwrap();
        device.destroy_buffer(direct);
        device.wait_idle().unwrap();
        assert_eq!(device.memory_report().pending_destroy, 1);
        let other = in_place(&device, &[0xee; 256]);
        device.wait_idle().unwrap();
        assert_eq!(read.try_take().unwrap().unwrap(), bytes);
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        assert_eq!(device.read_buffer(other, 0, 256).unwrap(), [0xee; 256]);
        no_errors(&device);
    }

    #[test]
    fn a_refused_submit_fails_its_reads_and_spares_the_ring() {
        let Some(device) = device() else { return };
        let buffer = init(&device, &[5; 64]);
        device.wait_idle().unwrap();
        // A read whose copy waits, then a submit that takes it and is refused.
        set_foreign(&device, true);
        let mut waiting = device.read_buffer_async(buffer, 0, 64).unwrap();
        set_foreign(&device, false);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut in_stream = encoder.read_buffer(buffer, 0, 64).unwrap();
        let refuse = &device.shared.timeline.refuse_next_submit;
        refuse.store(true, Ordering::Relaxed);
        assert!(device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .is_err());
        device.wait_idle().unwrap();
        for read in [&mut waiting, &mut in_stream] {
            assert!(matches!(read.try_take(), Some(Err(RhiError::Readback(_)))));
        }
        // A read whose own submit is refused says so at once.
        refuse.store(true, Ordering::Relaxed);
        assert!(device.read_buffer_async(buffer, 0, 64).is_err());
        assert!(!device.take_validation_errors().is_empty());
        assert_eq!(device.read_buffer(buffer, 0, 64).unwrap(), [5; 64]);
        device.end_frame(0);
        device.wait_idle().unwrap();
        assert_eq!(device.readback_stats().in_flight_bytes, 0);
        assert!(device.readback_stats().lost >= 1);
        no_errors(&device);
    }

    #[test]
    fn a_lost_device_wakes_and_fails_every_read() {
        use std::future::Future;
        let Some(device) = device() else { return };
        let buffer = init(&device, &[5; 64]);
        let direct = in_place(&device, &[6; 64]);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut reads = vec![
            device.read_buffer_async(buffer, 0, 64).unwrap(),
            device.read_buffer_async(direct, 0, 64).unwrap(),
            encoder.read_buffer(buffer, 0, 64).unwrap(),
        ];
        let wakes = Arc::new(Wakes(AtomicU32::new(0)));
        let waker = std::task::Waker::from(Arc::clone(&wakes));
        let mut cx = std::task::Context::from_waker(&waker);
        for read in &mut reads {
            assert!(std::pin::Pin::new(read).poll(&mut cx).is_pending());
        }
        device.simulate_loss("unit");
        assert_eq!(wakes.0.load(Ordering::Relaxed), 3);
        for read in &mut reads {
            assert!(matches!(
                std::pin::Pin::new(read).poll(&mut cx),
                std::task::Poll::Ready(Err(RhiError::DeviceLost(_)))
            ));
        }
        assert!(matches!(
            device.read_buffer(buffer, 0, 4),
            Err(RhiError::DeviceLost(_))
        ));
        assert!(matches!(
            encoder.read_buffer(buffer, 0, 4),
            Err(RhiError::DeviceLost(_))
        ));
    }

    #[test]
    fn a_pending_read_runs_before_the_lists_of_the_submit_that_carries_it() {
        let Some(device) = device() else { return };
        let buffer = init(&device, &[3; 64]);
        device.wait_idle().unwrap();
        set_foreign(&device, true);
        // An upload queued before the read, a clear submitted after it.
        device.write_buffer(buffer, 0, &[4; 64]).unwrap();
        let mut read = device.read_buffer_async(buffer, 0, 64).unwrap();
        set_foreign(&device, false);
        device.submit_with("unit", |encoder| encoder.clear_buffer(buffer, 0, None));
        device.wait_idle().unwrap();
        assert_eq!(read.try_take().unwrap().unwrap(), [4; 64]);
        assert_eq!(device.read_buffer(buffer, 0, 64).unwrap(), [0; 64]);
        no_errors(&device);
    }

    #[test]
    fn an_in_place_read_lands_only_after_the_work_before_it() {
        const LEN: u64 = 32 << 20;
        let Some(device) = device() else { return };
        let direct = in_place(&device, &vec![7; LEN as usize]);
        for _ in 0..3 {
            device.submit_with("unit", |encoder| encoder.clear_buffer(direct, 0, None));
        }
        // Long enough that a read given out before the clears finish would hold old bytes.
        let mut read = device.read_buffer_async(direct, LEN - 4096, 4096).unwrap();
        let bytes = loop {
            device.poll();
            match read.try_take() {
                Some(bytes) => break bytes.unwrap(),
                None => std::thread::yield_now(),
            }
        };
        assert_eq!(bytes, [0; 4096]);
        assert!(device.completed_serial() >= read.serial());
        no_errors(&device);
    }

    #[test]
    fn a_write_after_a_read_in_flight_does_not_change_its_bytes() {
        const LEN: u64 = 32 << 20;
        let Some(device) = device() else { return };
        let busy = init(&device, &vec![0; LEN as usize]);
        let desc =
            BufferDesc::new("unit.upload", 4096, RW).with_memory(MemoryLocation::DeviceUpload);
        let buffer = device.create_buffer(&desc).unwrap();
        for round in 0..5u8 {
            device.wait_idle().unwrap();
            let direct = device.staging().stats().direct_writes;
            device.write_buffer(buffer, 0, &[round; 4096]).unwrap();
            if device.staging().stats().direct_writes == direct {
                return; // No memory here that the CPU writes in place.
            }
            device.submit_with("unit", |encoder| encoder.clear_buffer(busy, 0, None));
            let read = device.read_buffer_async(buffer, 0, 4096).unwrap();
            device.write_buffer(buffer, 0, &[0xee; 4096]).unwrap();
            assert_eq!(read.wait(&device).unwrap(), [round; 4096]);
            assert_eq!(device.read_buffer(buffer, 0, 4096).unwrap(), [0xee; 4096]);
        }
        no_errors(&device);
    }

    /// A buffer and a texture of one number are two resources, to each ring's pending list and to
    /// the in-place writes that ask it.
    #[test]
    fn a_texture_with_a_buffers_number_does_not_hide_its_use() {
        const LEN: u64 = 32 << 20;
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(&TextureDesc::d2("unit", 4, 4, Format::R32Uint, TEXELS))
            .unwrap();
        let desc =
            BufferDesc::new("unit.upload", 4096, RW).with_memory(MemoryLocation::DeviceUpload);
        let buffer = device.create_buffer(&desc).unwrap();
        assert_eq!(buffer.raw(), texture.raw(), "the first of each");
        let busy = init(&device, &vec![0; LEN as usize]);
        let clear = || {
            device.submit_with("unit", |encoder| encoder.clear_buffer(busy, 0, None));
        };
        // The upload: its copy waits beside the texture's, and a write after its submit is ordered.
        // The device copies into the buffer whether or not it could be written in place.
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[9; 64], None)
            .unwrap();
        let info = device.buffer_info(buffer).unwrap();
        device
            .shared
            .staging
            .upload_buffer::<fn(&mut [u8])>(
                (info.raw, buffer.raw(), false),
                0,
                4096,
                Some(&[1; 4096]),
                None,
            )
            .unwrap();
        clear();
        assert_eq!(
            device.buffer_info(buffer).unwrap().last_use,
            device.submitted_serial()
        );
        device.write_buffer(buffer, 0, &[2; 4096]).unwrap();
        assert_eq!(device.read_buffer(buffer, 0, 4096).unwrap(), [2; 4096]);
        // The read, in one pending list with one of the texture.
        device.wait_idle().unwrap();
        set_foreign(&device, true);
        let texels = device.read_texture_async(texture, 0, 0).unwrap();
        let mut read = device.read_buffer_async(buffer, 0, 4096).unwrap();
        set_foreign(&device, false);
        clear();
        assert_eq!(
            device.buffer_info(buffer).unwrap().last_use,
            device.submitted_serial()
        );
        device.write_buffer(buffer, 0, &[3; 4096]).unwrap();
        device.wait_idle().unwrap();
        assert_eq!(read.try_take().unwrap().unwrap(), [2; 4096]);
        assert_eq!(texels.wait(&device).unwrap().bytes, [9; 64]);
        no_errors(&device);
    }

    /// A texture written or read, then destroyed, by another thread while a submit is refused: its
    /// copy still runs, so its first layout move must too. The layer reports it if not.
    #[test]
    fn a_refused_move_goes_back_for_a_copy_queued_since() {
        let Some(device) = device() else { return };
        let shared = &device.shared;
        // Leaves a free chunk in the staging ring: making one takes the submit lock, held below.
        init(&device, &[0; 1024]);
        device.submit_with("unit", |_| {});
        device.wait_idle().unwrap();
        for reads in [false, true] {
            let texture = device
                .create_texture(&TextureDesc::d2("unit", 4, 4, Format::R32Uint, TEXELS))
                .unwrap();
            // A submit's steps, with the other thread's between them.
            let submitted = shared.timeline.lock_submitted();
            let closing = shared.staging.before_submit().unwrap();
            let (image, desc) = device.texture_info(texture).unwrap();
            let region = TextureRegion::full(4, 4);
            let read = reads.then(|| {
                let copy = |slice: &super::RingSlice| super::PendingRead::Image {
                    src: image,
                    copy: super::image_copy(&desc, &region, slice.offset, 256, 4),
                    dst: slice.buffer,
                };
                let source = texture.into();
                let slice = shared
                    .readback
                    .alloc_pending(shared, 1024, source, || true, copy)
                    .unwrap();
                device.ring_readback(slice, 1024, None)
            });
            if !reads {
                device
                    .write_texture(texture, &region, &[9; 64], None)
                    .unwrap();
            }
            std::thread::scope(|scope| {
                scope.spawn(|| device.destroy_texture(texture));
                while shared.resources.texture_live(texture.raw()) {
                    std::thread::yield_now();
                }
                shared.staging.after_submit(*submitted);
                shared.resources.pending_carried(*submitted);
                shared.staging.put_back_inits(shared, &closing.pending);
                drop(submitted);
            });
            device.poll();
            assert_eq!(device.memory_report().pending_destroy, 1);
            device.submit_with("unit", |_| {});
            device.wait_idle().unwrap();
            assert_eq!(device.memory_report().pending_destroy, 0);
            drop(read);
            no_errors(&device);
        }
    }

    #[test]
    fn a_batch_whose_pending_list_is_not_recorded_is_refused_whole() {
        let Some(device) = device() else { return };
        let buffer = init(&device, &[5; 64]);
        device.wait_idle().unwrap();
        let texture = device
            .create_texture(&TextureDesc::d2("unit", 4, 4, Format::R32Uint, TEXELS))
            .unwrap();
        let unrecorded = &device.shared.timeline.unrecorded_next_submit;
        unrecorded.store(true, Ordering::Relaxed);
        let before = device.submitted_serial();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.clear_buffer(buffer, 0, None);
        let refused = device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[]);
        assert!(
            matches!(refused, Err(RhiError::Validation(_))),
            "{refused:?}"
        );
        assert_eq!(device.submitted_serial(), before);
        assert_eq!(device.take_validation_errors().len(), 1);
        assert_eq!(device.read_buffer(buffer, 0, 64).unwrap(), [5; 64]);
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[9; 64], None)
            .unwrap();
        assert_eq!(device.read_texture(texture, 0, 0).unwrap().bytes, [9; 64]);
        no_errors(&device);
        // Unrecorded because another thread lost the device: that is what the caller is told.
        device.write_buffer(buffer, 0, &[6; 64]).unwrap();
        unrecorded.store(true, Ordering::Relaxed);
        let lose = &device.shared.timeline.lose_while_recording;
        lose.store(true, Ordering::Relaxed);
        let lost = device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[]);
        assert!(matches!(lost, Err(RhiError::DeviceLost(_))), "{lost:?}");
    }

    #[test]
    fn an_in_place_read_whose_flush_is_refused_says_so() {
        let Some(device) = device() else { return };
        let direct = in_place(&device, &[1; 64]);
        device.wait_idle().unwrap();
        device.write_buffer(direct, 0, &[2; 64]).unwrap();
        let refuse = &device.shared.timeline.refuse_next_submit;
        refuse.store(true, Ordering::Relaxed);
        assert!(device.read_buffer_async(direct, 0, 64).is_err());
        assert!(!device.take_validation_errors().is_empty());
        // The claim is gone: the buffer can be written and read again.
        device.write_buffer(direct, 0, &[3; 64]).unwrap();
        assert_eq!(device.read_buffer(direct, 0, 64).unwrap(), [3; 64]);
        no_errors(&device);
    }

    /// The layer reports a copy that names a layout the image is not in.
    #[test]
    fn a_new_texture_keeps_its_first_layout_move_through_a_refused_submit() {
        let Some(device) = device() else { return };
        let make = || {
            device
                .create_texture(&TextureDesc::d2("unit", 4, 4, Format::R32Uint, TEXELS))
                .unwrap()
        };
        let (texture, gone) = (make(), make());
        device
            .shared
            .timeline
            .refuse_next_submit
            .store(true, Ordering::Relaxed);
        assert!(device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[])
            .is_err());
        assert_eq!(
            device.take_validation_errors().len(),
            1,
            "no upload was lost"
        );
        // Put back, a move still holds its image if that is destroyed before it runs.
        device.destroy_texture(gone);
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 1);
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[9; 64], None)
            .unwrap();
        assert_eq!(device.read_texture(texture, 0, 0).unwrap().bytes, [9; 64]);
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        // Destroyed before the refusal, its image is freed and its move is not put back.
        let dead = make();
        device.destroy_texture(dead);
        device
            .shared
            .timeline
            .refuse_next_submit
            .store(true, Ordering::Relaxed);
        assert!(device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[])
            .is_err());
        device.take_validation_errors();
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        device.submit_with("unit", |_| {});
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    #[test]
    fn a_wait_after_the_chunks_other_list_was_dropped_returns_the_bytes() {
        let Some(device) = device() else { return };
        let buffer = init(&device, &[8; 16]);
        let mut a = device.encoder(QueueKind::Graphics);
        let mut b = device.encoder(QueueKind::Graphics);
        let read = a.read_buffer(buffer, 0, 8).unwrap();
        let other = b.read_buffer(buffer, 8, 8).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(vec![a.finish()], &[], &[])
            .unwrap();
        // The chunk has no serial yet, and no later submit or frame end gives it one.
        drop(b);
        assert_eq!(read.wait(&device).unwrap(), [8; 8]);
        drop(other);
        no_errors(&device);
    }

    #[test]
    fn a_submit_off_the_graphics_family_carries_its_own_reads_only() {
        let Some(device) = device() else { return };
        let buffer = init(&device, &[3; 64]);
        device.wait_idle().unwrap();
        set_foreign(&device, true);
        let mut waiting = device.read_buffer_async(buffer, 0, 32).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut own = encoder.read_buffer(buffer, 32, 32).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        device.wait_idle().unwrap();
        assert_eq!(own.try_take().unwrap().unwrap(), [3; 32]);
        assert!(waiting.try_take().is_none());
        set_foreign(&device, false);
        device.submit_with("unit", |_| {});
        device.wait_idle().unwrap();
        assert_eq!(waiting.try_take().unwrap().unwrap(), [3; 32]);
        no_errors(&device);
    }

    /// Threads that upload, read back on every path and drop reads, while another submits, polls
    /// and ends frames: each read gives the bytes its own thread wrote last.
    #[test]
    fn reads_from_many_threads_each_see_their_own_writes() {
        const ROUNDS: u32 = 150;
        let Some(device) = device() else { return };
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..3u32)
                .map(|thread| {
                    let device = &device;
                    scope.spawn(move || {
                        let buffer = init(device, &[0; 4096]);
                        let direct = in_place(device, &[0; 4096]);
                        for round in 0..ROUNDS {
                            let byte = (round * 3 + thread) as u8;
                            device.write_buffer(buffer, 0, &[byte; 4096]).unwrap();
                            let read = device.read_buffer_async(buffer, 0, 4096).unwrap();
                            let late = device.read_buffer_async(buffer, 64, 64).unwrap();
                            device.write_buffer(buffer, 0, &[!byte; 4096]).unwrap();
                            let mut encoder = device.encoder(QueueKind::Graphics);
                            encoder.copy_buffer(buffer, 0, direct, 0, 4096);
                            let mut own = encoder.read_buffer(buffer, 0, 256).unwrap();
                            device
                                .queue(QueueKind::Graphics)
                                .submit(vec![encoder.finish()], &[], &[])
                                .unwrap();
                            if round % 2 == 0 {
                                drop(late);
                            }
                            assert_eq!(read.wait(device).unwrap(), [byte; 4096]);
                            let copied = device.read_buffer(direct, 0, 4096).unwrap();
                            assert_eq!(copied, [!byte; 4096]);
                            let own = loop {
                                device.poll();
                                match own.try_take() {
                                    Some(bytes) => break bytes.unwrap(),
                                    None => std::thread::yield_now(),
                                }
                            };
                            assert_eq!(own, [!byte; 256]);
                        }
                    })
                })
                .collect();
            let (device, stop) = (&device, &done);
            scope.spawn(move || {
                let mut frame = 0;
                while !stop.load(Ordering::Acquire) {
                    device.submit_with("unit", |_| {});
                    device.end_frame(frame);
                    frame += 1;
                }
            });
            let results: Vec<_> = readers.into_iter().map(|r| r.join()).collect();
            done.store(true, Ordering::Release);
            assert!(results.iter().all(Result::is_ok));
        });
        no_errors(&device);
    }

    fn region(mip: u32, origin: [u32; 3], extent: [u32; 3]) -> TextureRegion {
        TextureRegion {
            mip,
            origin,
            extent,
            aspect: TextureAspect::All,
        }
    }

    #[test]
    fn copy_texture_moves_slices_layers_and_edge_blocks() {
        let Some(device) = device() else { return };
        let mut volume = TextureDesc::d2("unit.3d", 4, 4, Format::R32Uint, TEXELS);
        volume.dimension = TextureDimension::D3;
        volume.extent = [4, 4, 4];
        let slices: Vec<u8> = (0..4u32)
            .flat_map(|z| [z + 1; 16])
            .flat_map(u32::to_le_bytes)
            .collect();
        let volume_texture = device
            .create_texture_with_levels(&volume, &[&slices])
            .unwrap();
        let array = device
            .create_texture_with_levels(
                &TextureDesc::d2("unit.array", 4, 4, Format::R32Uint, TEXELS).with_layers(3),
                &[&[0; 192]],
            )
            .unwrap();
        let other = device
            .create_texture_with_levels(&volume, &[&[0; 256]])
            .unwrap();
        device.submit_with("unit", |encoder| {
            // Slices 1 and 2 to layers 1 and 2, then those layers to slices 2 and 3 of another
            // volume, then a layer onto another of the same texture.
            let two = [4, 4, 2];
            encoder.copy_texture(
                volume_texture,
                &region(0, [0, 0, 1], two),
                array,
                &region(0, [0, 0, 1], two),
            );
            encoder.copy_texture(
                array,
                &region(0, [0, 0, 1], two),
                other,
                &region(0, [0, 0, 2], two),
            );
            encoder.copy_texture(
                array,
                &region(0, [0, 0, 2], [4, 4, 1]),
                array,
                &region(0, [0, 0, 0], [4, 4, 1]),
            );
        });
        for (texture, want) in [(array, vec![3, 2, 3]), (other, vec![0, 0, 2, 3])] {
            for (layer, value) in want.into_iter().enumerate() {
                let texels = device.read_texture(texture, 0, layer as u32).unwrap();
                assert_eq!(texels.to_u32().unwrap(), [value; 16], "layer {layer}");
            }
        }
        no_errors(&device);
        if !device.caps().texture_compression_bc {
            return;
        }
        // Blocks at the edge of a mip smaller than one: whole on both sides or refused.
        let bc = |label: &str, side: u32, mips: u16| {
            device
                .create_texture(
                    &TextureDesc::d2(label, side, side, Format::Bc1RgbaUnorm, TEXELS)
                        .with_mips(mips),
                )
                .unwrap()
        };
        let (from, to) = (bc("unit.bc.a", 8, 3), bc("unit.bc.b", 8, 3));
        device
            .write_texture(from, &region(2, [0; 3], [4, 4, 1]), &[7; 8], None)
            .unwrap();
        let out = init(&device, &[0; 256]);
        let rows = BufferTextureLayout {
            offset: 0,
            bytes_per_row: 256,
            rows_per_image: 1,
        };
        device.submit_with("unit", |encoder| {
            encoder.copy_texture(
                from,
                &region(2, [0; 3], [4, 4, 1]),
                to,
                &region(2, [0; 3], [4, 4, 1]),
            );
            encoder.copy_texture_to_buffer(to, &region(2, [0; 3], [2, 2, 1]), out, &rows);
        });
        assert_eq!(device.read_buffer(out, 0, 8).unwrap(), [7; 8]);
        no_errors(&device);
        device.submit_with("unit", |encoder| {
            encoder.copy_texture(
                from,
                &region(2, [0; 3], [4, 4, 1]),
                to,
                &region(1, [0; 3], [4, 4, 1]),
            );
        });
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ValidationKind::EncoderState);
    }

    #[test]
    fn bad_texture_copies_never_reach_the_driver() {
        let Some(device) = device() else { return };
        let make = |desc: TextureDesc| device.create_texture(&desc).unwrap();
        let base = |usage| TextureDesc::d2("unit", 8, 8, Format::Rgba8Unorm, usage).with_layers(4);
        let a = make(base(TEXELS));
        let b = make(base(TEXELS));
        let no_src = make(base(TextureUsage::COPY_DST | TextureUsage::SAMPLED));
        let no_dst = make(base(TextureUsage::COPY_SRC | TextureUsage::SAMPLED));
        let mut msaa = TextureDesc::d2(
            "unit.msaa",
            8,
            8,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        );
        msaa.samples = 4;
        let msaa = make(msaa);
        let stencil = make(TextureDesc::d2(
            "unit.stencil",
            8,
            8,
            Format::Depth24PlusStencil8,
            TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_SRC,
        ));
        let out = init(&device, &[1; 4096]);
        let sampled_only = device
            .create_buffer(&BufferDesc::new("unit", 4096, RW))
            .unwrap();
        let full = region(0, [0; 3], [8, 8, 1]);
        let rows = |offset, bytes_per_row| BufferTextureLayout {
            offset,
            bytes_per_row,
            rows_per_image: 8,
        };
        let mut line = TextureDesc::d2("unit.line", 64, 4, Format::Rgba8Unorm, TEXELS);
        line.dimension = TextureDimension::D1;
        assert!(
            device.create_texture(&line).is_err(),
            "a 1D texture has one row"
        );
        line.extent = [64, 1, 1];
        let line = make(line);
        let one = region(0, [0; 3], [8, 1, 1]);
        type Record<'a> = &'a dyn Fn(&mut crate::CommandEncoder);
        let bad: [Record; 17] = [
            &|e| e.copy_texture(line, &one, b, &one),
            &|e| e.copy_texture(a, &one, line, &one),
            &|e| e.copy_texture(no_src, &full, b, &full),
            &|e| e.copy_texture(a, &full, no_dst, &full),
            &|e| e.copy_texture(msaa, &full, b, &full),
            &|e| e.copy_texture(a, &region(0, [4, 0, 0], [8, 8, 1]), b, &full),
            &|e| e.copy_texture(a, &full, b, &region(0, [0, 4, 0], [1, 1, 1])),
            &|e| e.copy_texture(a, &full, b, &region(0, [u32::MAX, 0, 0], [1, 1, 1])),
            &|e| e.copy_texture(a, &full, b, &region(1, [0; 3], [1, 1, 1])),
            // Layers 0 and 1 onto 1 and 2 of one texture.
            &|e| {
                let two = [8, 8, 2];
                e.copy_texture(a, &region(0, [0; 3], two), a, &region(0, [0, 0, 1], two));
            },
            &|e| e.copy_texture_to_buffer(no_src, &full, out, &rows(0, 256)),
            &|e| e.copy_texture_to_buffer(msaa, &full, out, &rows(0, 256)),
            &|e| e.copy_texture_to_buffer(stencil, &full, out, &rows(0, 256)),
            &|e| e.copy_texture_to_buffer(a, &full, out, &rows(0, 128)),
            &|e| e.copy_texture_to_buffer(a, &full, out, &rows(2, 256)),
            &|e| e.copy_texture_to_buffer(a, &full, out, &rows(2304, 256)),
            &|e| e.copy_texture_to_buffer(a, &full, sampled_only, &rows(u64::MAX - 3, 256)),
        ];
        for (n, record) in bad.iter().enumerate() {
            let mut encoder = device.encoder(QueueKind::Graphics);
            record(&mut encoder);
            assert_eq!(encoder.stats().copies, 0, "copy {n}");
            device
                .queue(QueueKind::Graphics)
                .submit(vec![encoder.finish()], &[], &[])
                .unwrap();
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), 1, "copy {n}: {errors:?}");
            assert_eq!(errors[0].kind, ValidationKind::EncoderState, "copy {n}");
        }
        if device.caps().texture_compression_bc {
            // More rows to an image than Vulkan can say in texels.
            let usage = TEXELS;
            let bc = make(TextureDesc::d2(
                "unit.bc",
                8,
                8,
                Format::Bc1RgbaUnorm,
                usage,
            ));
            let rows = BufferTextureLayout {
                offset: 0,
                bytes_per_row: 256,
                rows_per_image: (1 << 30) + 1,
            };
            device.submit_with("unit", |e| {
                e.copy_texture_to_buffer(bc, &full, out, &rows);
                e.copy_buffer_to_texture(out, &rows, bc, &full);
            });
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), 2, "{errors:?}");
            assert!(errors
                .iter()
                .all(|e| e.kind == ValidationKind::EncoderState));
        }
        // A row longer than Vulkan can say in bytes, which one row never reaches the end of.
        let long = rows(0, 1 << 31);
        device.submit_with("unit", |e| {
            e.copy_texture_to_buffer(a, &one, out, &long);
            e.copy_buffer_to_texture(out, &long, a, &one);
        });
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors
            .iter()
            .all(|e| e.kind == ValidationKind::EncoderState));
        for texture in [msaa, stencil, no_src] {
            assert!(device.read_texture(texture, 0, 0).is_err());
        }
        assert_eq!(device.read_buffer(out, 0, 4096).unwrap(), [1; 4096]);
        no_errors(&device);
    }
}
