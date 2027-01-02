//! The upload staging ring on Vulkan (RHI-10c): `euc_rhi`'s [`StagingCore`] (the chunk model and
//! RHI-06's serial rule, shared with the `wgpu` ring) over 4 MiB chunks of upload memory that are
//! mapped once, when their memory is allocated, and never unmapped. So nothing maps or unmaps per
//! frame: the `wgpu` ring's "map again" step is gone, and a chunk is writable as soon as the
//! submit that last read it has completed.
//!
//! - **Device path.** `write_buffer`, `write_buffer_with`, `write_texture`, `create_buffer_init`
//!   and `create_texture_with_levels` stage their bytes and add a copy to the ring's pending
//!   list. The next submit on a queue of the graphics family records the list into a command
//!   buffer that runs first in its batch, between full memory barriers, so the uploads land
//!   before anything that submit or a later one runs. A submit on another queue family carries
//!   none of them (resources are owned by the graphics family until RHI-11b moves ownership);
//!   [`crate::Device::flush_uploads`] submits them alone.
//! - **In-stream slices** ([`StagingRing::alloc`], `write`, `write_texture`) are copied where
//!   [`crate::CommandEncoder::copy_from_staging`] records them, and pin their chunk to the end
//!   of the frame, as on `wgpu`.
//! - **Images** are moved to the state the copies need by the submit, as for any list
//!   (`barriers.rs`), and rest in it after.
//!
//! A submit closes every open chunk and tags it with its serial; a chunk holding an in-stream
//! slice is tagged at the frame's end instead. A chunk goes back to the free list only once its
//! serial has completed ([`StagingCore::retire`]). The ring never waits for the GPU: when nothing
//! is free it grows, past the cap (`rhi.staging_ring_mb`) in over-cap chunks destroyed at retire.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use ash::vk;
use euc_rhi::staging_core::{
    self, return_scratch, round_up, take_scratch, AllocError, FillGuard, SliceKind, StagingCore,
    TexelLayout, WriterGuard,
};
use euc_rhi::{
    Buffer, MemoryLocation, Placed, RawHandle, RhiError, RhiValidationError, StagingBacking,
    StagingEvent, StagingSlice, StagingStats, StagingTextureSlice, Texture, ValidationKind,
};

use crate::barriers::ImageStates;
use crate::device::Shared;
use crate::mapped::MappedBuffer;
use crate::resources::Pin;

fn validation(message: impl Into<String>) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

/// One chunk: a `TRANSFER_SRC` buffer over upload memory, mapped for its whole life.
pub(crate) struct Chunk {
    memory: MappedBuffer,
    /// Fills in progress; a submit waits for 0 before the GPU may read the chunk.
    writers: AtomicU32,
    /// Held by the encoders and unsubmitted lists that name the buffer too.
    pin: Pin,
}

/// A copy the next graphics-family submit records first.
#[derive(Clone, Debug)]
pub(crate) enum Pending {
    Buffer {
        src: vk::Buffer,
        src_offset: u64,
        dst: vk::Buffer,
        dst_offset: u64,
        size: u64,
        /// `dst` is in readback memory, which the CPU reads in place.
        host: bool,
    },
    Image {
        src: vk::Buffer,
        copy: vk::BufferImageCopy,
        dst: Arc<ImageStates>,
    },
}

struct Inner {
    /// Chunk ids the last retire destroyed, kept so retiring allocates nothing (REND-56).
    retired: Vec<u32>,
    /// The chunk ids a submit closes, then maps again, kept likewise (REND-56).
    ids: Vec<u32>,
    core: StagingCore,
    chunks: Vec<Option<Arc<Chunk>>>,
    /// Chunks the core is done with that an encoder or an unsubmitted list still names, freed by
    /// the first retire or trim after the last of those is gone. In no statistic of the core's.
    waiting: Vec<Arc<Chunk>>,
    pending: Vec<Pending>,
    /// Buffers and textures the pending list writes. Typed, as a buffer and a texture may have the
    /// same raw handle.
    pending_dsts: HashSet<Placed>,
    /// The buffers among them, for their last-use serial.
    pending_buffers: Vec<RawHandle>,
}

/// What a fill writes.
enum Upload<'a, F> {
    Bytes(&'a [u8]),
    With(F),
    /// Rows of `row` bytes `src_pitch` apart, to rows `dst_pitch` apart.
    Rows {
        data: &'a [u8],
        row: usize,
        src_pitch: usize,
        dst_pitch: usize,
        rows: usize,
    },
}

/// What a submit takes from the ring: the closed chunks' fills to wait for and the pending list.
pub(crate) struct Closing {
    chunks: Vec<Arc<Chunk>>,
    pub pending: Vec<Pending>,
    /// The buffers the pending list writes.
    pub buffers: Vec<RawHandle>,
}

impl Closing {
    /// Waits until no fill writes any closed chunk, so the GPU reads only whole uploads.
    pub(crate) fn wait_for_fills(&self) {
        for chunk in &self.chunks {
            while chunk.writers.load(Ordering::Acquire) != 0 {
                std::hint::spin_loop();
                std::thread::yield_now();
            }
        }
    }
}

/// The device's upload staging. Every method takes `&self` and is thread-safe.
pub struct StagingRing {
    device: Weak<Shared>,
    frame: AtomicU64,
    direct_writes: AtomicU64,
    max_buffer: u64,
    inner: Mutex<Inner>,
}

impl StagingRing {
    pub(crate) fn new(device: Weak<Shared>, cap_bytes: u64, max_buffer: u64) -> Self {
        Self {
            device,
            frame: AtomicU64::new(0),
            direct_writes: AtomicU64::new(0),
            max_buffer,
            inner: Mutex::new(Inner {
                retired: Vec::new(),
                ids: Vec::new(),
                core: StagingCore::new(cap_bytes).with_backing(StagingBacking::Mapped),
                chunks: Vec::new(),
                waiting: Vec::new(),
                pending: Vec::new(),
                pending_dsts: HashSet::new(),
                pending_buffers: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn shared(&self) -> Result<Arc<Shared>, RhiError> {
        self.device
            .upgrade()
            .ok_or_else(|| RhiError::DeviceLost("device dropped".into()))
    }

    /// Reserves `bytes` aligned to `align` (a power of two up to 4096; raised to 8) and lets
    /// `fill` write them, exactly `bytes` long. As on `wgpu`: write every byte and do not read
    /// (upload memory may be write-combined), do not submit from `fill`, and keep it short.
    pub fn alloc(
        &self,
        bytes: u64,
        align: u64,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<StagingSlice, RhiError> {
        self.stage(
            bytes,
            align,
            SliceKind::InStream,
            Upload::With(fill),
            |_, _, _, _| {},
        )
    }

    /// `alloc` that copies `data`.
    pub fn write(&self, data: &[u8], align: u64) -> Result<StagingSlice, RhiError> {
        self.stage::<fn(&mut [u8])>(
            data.len() as u64,
            align,
            SliceKind::InStream,
            Upload::Bytes(data),
            |_, _, _, _| {},
        )
    }

    /// Texels for one region of a `format` texture, repacked to a 256-byte row pitch.
    pub fn write_texture(
        &self,
        format: euc_rhi::Format,
        extent: [u32; 3],
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<StagingTextureSlice, RhiError> {
        let layout = TexelLayout::new(format, extent, data, bytes_per_row)?;
        let slice = self.stage_texture(&layout, data, |_, _, _, _| {})?;
        Ok(layout.slice(slice))
    }

    /// Always `Mapped`: every Vulkan chunk is written in place.
    pub fn backing(&self) -> StagingBacking {
        StagingBacking::Mapped
    }

    /// Advances at `Device::end_frame` and `Device::wait_idle`.
    pub fn frame(&self) -> u64 {
        self.frame.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> StagingStats {
        let mut stats = self.lock().core.stats();
        stats.direct_writes = self.direct_writes.load(Ordering::Relaxed);
        stats
    }

    /// Growth, over-cap and trim events since the last call, oldest first (at most 64 kept).
    pub fn take_events(&self) -> Vec<StagingEvent> {
        self.lock().core.take_events()
    }

    /// Destroys every free pooled chunk now; returns how many.
    pub fn trim(&self) -> u32 {
        let Ok(shared) = self.shared() else { return 0 };
        let mut inner = self.lock();
        let ids = inner.core.trim();
        Self::destroy_chunks(&shared, &mut inner, &ids);
        ids.len() as u32
    }

    pub(crate) fn count_direct_write(&self) {
        self.direct_writes.fetch_add(1, Ordering::Relaxed);
    }

    // ----- device path -----

    /// Stages `data` (or `fill`'s `size` bytes) for `dst` at `dst_offset`, copied by the pending
    /// list in the next graphics-family submit. The caller checked the destination; `host` says it
    /// is in readback memory.
    pub(crate) fn upload_buffer<F: FnOnce(&mut [u8])>(
        &self,
        (dst, handle, host): (vk::Buffer, RawHandle, bool),
        dst_offset: u64,
        size: u64,
        upload: Option<&[u8]>,
        fill: Option<F>,
    ) -> Result<(), RhiError> {
        let upload = match (upload, fill) {
            (Some(data), _) => Upload::Bytes(data),
            (None, Some(fill)) => Upload::With(fill),
            (None, None) => return Ok(()),
        };
        let copy = round_up(size, 4);
        let mut live = true;
        self.stage(
            size,
            4,
            SliceKind::Device,
            upload,
            |shared, inner, src, offset| {
                // Checked under the ring's lock, which a destroy takes to ask whether the list
                // writes the buffer.
                live = shared.resources.buffer_live(handle);
                if !live {
                    return;
                }
                inner.pending.push(Pending::Buffer {
                    src,
                    src_offset: offset,
                    dst,
                    dst_offset,
                    size: copy,
                    host,
                });
                if inner
                    .pending_dsts
                    .insert(Placed::Buffer(Buffer::from_raw(handle)))
                {
                    inner.pending_buffers.push(handle);
                }
            },
        )?;
        live.then_some(()).ok_or(RhiError::InvalidHandle(handle))
    }

    /// Stages texels for `copy` (its buffer offset filled in here) into `dst`, copied by the
    /// pending list. The caller checked the destination and the region.
    pub(crate) fn upload_texture(
        &self,
        dst: Arc<ImageStates>,
        handle: RawHandle,
        layout: &TexelLayout,
        data: &[u8],
        copy: vk::BufferImageCopy,
    ) -> Result<(), RhiError> {
        let mut live = true;
        self.stage_texture(layout, data, |shared, inner, src, offset| {
            live = shared.resources.texture_live(handle);
            if !live {
                return;
            }
            inner.pending.push(Pending::Image {
                src,
                copy: copy.buffer_offset(offset),
                dst,
            });
            inner
                .pending_dsts
                .insert(Placed::Texture(Texture::from_raw(handle)));
        })?;
        live.then_some(()).ok_or(RhiError::InvalidHandle(handle))
    }

    fn stage_texture(
        &self,
        layout: &TexelLayout,
        data: &[u8],
        record: impl FnOnce(&Shared, &mut Inner, vk::Buffer, u64),
    ) -> Result<StagingSlice, RhiError> {
        self.stage::<fn(&mut [u8])>(
            layout.size,
            euc_rhi::STAGING_TEXTURE_ALIGN,
            SliceKind::Texture,
            Upload::Rows {
                data,
                row: layout.row as usize,
                src_pitch: layout.src_pitch as usize,
                dst_pitch: layout.pitch as usize,
                rows: layout.rows as usize * layout.depth as usize,
            },
            record,
        )
    }

    /// Places a slice, lets `record` add its copy under the ring lock, then writes the bytes
    /// outside it. A fill runs into scratch before anything is placed or recorded (RHI-28), so a
    /// fill that panics records no copy and no upload carries bytes it did not write.
    fn stage<F: FnOnce(&mut [u8])>(
        &self,
        bytes: u64,
        align: u64,
        kind: SliceKind,
        upload: Upload<'_, F>,
        record: impl FnOnce(&Shared, &mut Inner, vk::Buffer, u64),
    ) -> Result<StagingSlice, RhiError> {
        let max = self.max_buffer;
        let len = usize::try_from(bytes)
            .ok()
            .filter(|_| bytes <= max)
            .ok_or_else(|| {
                validation(format!(
                    "a staging slice of {bytes} bytes is over the {max}-byte buffer limit"
                ))
            })?;
        let (scratch, upload) = match upload {
            Upload::With(fill) => {
                let mut scratch = take_scratch(len);
                let _guard = FillGuard::enter();
                fill(&mut scratch[..len]);
                (Some(scratch), None)
            }
            other => (None, Some(other)),
        };
        let upload = match (&scratch, upload) {
            (_, Some(upload)) => upload,
            (Some(scratch), None) => Upload::Bytes(&scratch[..len]),
            (None, None) => unreachable!("a fill leaves its bytes in the scratch"),
        };
        let shared = self.shared()?;
        let (slice, chunk) = {
            let mut inner = self.lock();
            if inner.core.would_grow(bytes, align, kind) {
                // The GPU may have finished more since the last retire: look before growing. The
                // completed serial is read without the ring lock (a submit takes the two locks
                // the other way round).
                drop(inner);
                let completed = shared.completed();
                inner = self.lock();
                if completed > inner.core.retired_at() {
                    Self::retire_locked(&shared, &mut inner, completed);
                }
            }
            let placement = inner
                .core
                .alloc(bytes, align, kind)
                .map_err(AllocError::into_rhi)?;
            if let Some((_, size)) = placement.created {
                let made = MappedBuffer::create(
                    &shared,
                    size,
                    vk::BufferUsageFlags::TRANSFER_SRC,
                    MemoryLocation::Upload,
                    &[],
                );
                match made {
                    Ok(memory) => {
                        let chunk = Chunk {
                            memory,
                            writers: AtomicU32::new(0),
                            pin: Pin::default(),
                        };
                        let at = placement.chunk as usize;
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
            let Some(chunk) = inner.chunks[placement.chunk as usize].clone() else {
                return Err(RhiError::Device("staging chunk missing".into()));
            };
            record(&shared, &mut inner, chunk.memory.buffer, placement.offset);
            chunk.writers.fetch_add(1, Ordering::AcqRel);
            let slice = staging_core::slice(
                placement.chunk,
                placement.generation,
                placement.offset,
                bytes,
                inner.core.frame(),
            );
            (slice, chunk)
        };
        let _writer = WriterGuard(&chunk.writers);
        let offset = slice.offset();
        let padded = round_up(bytes, 4);
        debug_assert!(offset + padded <= chunk.memory.range.size);
        // SAFETY: the chunk's memory is mapped for the chunk's life (memory.rs maps host-visible
        // memory once, and `vkFreeMemory` runs only when the chunk is destroyed: at retire, once
        // its serial completed and with no writer, or at trim, when it is free). The range
        // `offset..offset + padded` lies inside the chunk (the core placed it there) and belongs
        // to this slice alone until the chunk is retired, and the GPU does not read it before
        // the submit that closes the chunk, which waits for this writer to finish. Upload memory
        // is host-coherent (memory.rs picks only coherent types for it), so no flush is needed.
        let dst = unsafe {
            std::slice::from_raw_parts_mut(
                chunk.memory.range.base.as_ptr().add(offset as usize),
                padded as usize,
            )
        };
        write_upload(dst, upload, bytes as usize);
        if let Some(scratch) = scratch {
            return_scratch(scratch);
        }
        Ok(slice)
    }

    /// The chunk buffer behind a slice, while the slice is valid, and the pin that keeps the buffer
    /// alive: taken under the ring's lock, so before the core can give the chunk up.
    pub(crate) fn slice_buffer(&self, slice: &StagingSlice) -> Option<(vk::Buffer, Pin)> {
        let (chunk, generation) = staging_core::slice_chunk(slice);
        let inner = self.lock();
        if !inner.core.valid(chunk, generation) {
            return None;
        }
        inner
            .chunks
            .get(chunk as usize)?
            .as_ref()
            .map(|c| (c.memory.buffer, c.pin.clone()))
    }

    /// True when the pending list writes `resource`.
    pub(crate) fn is_pending_dst(&self, resource: Placed) -> bool {
        self.lock().pending_dsts.contains(&resource)
    }

    /// True when device-path uploads wait for a submit.
    pub(crate) fn has_pending(&self) -> bool {
        !self.lock().pending.is_empty()
    }

    // ----- the timeline's hooks (inside the submit lock) -----

    /// Before a graphics-family submit: closes every open chunk and takes the pending list.
    /// `None` when there is nothing to close or copy.
    pub(crate) fn before_submit(&self) -> Option<Closing> {
        let mut inner = self.lock();
        if !inner.core.has_open() && inner.pending.is_empty() {
            return None;
        }
        let mut ids = std::mem::take(&mut inner.ids);
        inner.core.begin_submit(&mut ids);
        let chunks = ids
            .iter()
            .filter_map(|&id| inner.chunks[id as usize].clone())
            .collect();
        inner.ids = ids;
        inner.pending_dsts.clear();
        Some(Closing {
            chunks,
            pending: std::mem::take(&mut inner.pending),
            buffers: std::mem::take(&mut inner.pending_buffers),
        })
    }

    /// After the submit (or after a refused one, with the newest serial before it): tags the
    /// closed chunks with `serial`. Chunks stay mapped, so they are writable again as soon as
    /// the serial completes.
    pub(crate) fn after_submit(&self, serial: u64) {
        let mut inner = self.lock();
        let mut ids = std::mem::take(&mut inner.ids);
        inner.core.end_submit(serial, &mut ids);
        for &id in &ids {
            inner.core.mapped(id, true);
        }
        inner.ids = ids;
    }

    /// At the frame's end (inside the submit lock): pinned chunks take `submitted`, one idle
    /// chunk may be trimmed, and the frame advances.
    pub(crate) fn end_frame(&self, submitted: u64) {
        let Ok(shared) = self.shared() else { return };
        let mut inner = self.lock();
        let end = inner.core.end_frame(submitted);
        for id in end.map {
            inner.core.mapped(id, true);
        }
        if let Some(id) = end.trimmed {
            Self::destroy_chunks(&shared, &mut inner, &[id]);
        }
        self.frame.store(inner.core.frame(), Ordering::Release);
    }

    /// Returns chunks the GPU has finished with (`completed`) to the free list.
    pub(crate) fn retire(&self, shared: &Shared, completed: u64) {
        let mut inner = self.lock();
        Self::retire_locked(shared, &mut inner, completed);
    }

    fn retire_locked(shared: &Shared, inner: &mut Inner, completed: u64) {
        let mut destroyed = std::mem::take(&mut inner.retired);
        inner.core.retire(completed, &mut destroyed);
        Self::destroy_chunks(shared, inner, &destroyed);
        inner.retired = destroyed;
    }

    /// Destroys the chunks the core gave up, and those that waited, but for the ones a list still
    /// names.
    fn destroy_chunks(shared: &Shared, inner: &mut Inner, ids: &[u32]) {
        for &id in ids {
            if let Some(chunk) = inner.chunks.get_mut(id as usize).and_then(Option::take) {
                inner.waiting.push(chunk);
            }
        }
        inner.waiting.retain(|chunk| {
            // No new pin can come: only `slice_buffer` gives one, and the chunk left `chunks`.
            let last = chunk.pin.last();
            if last {
                // SAFETY: the core gives a chunk up only once the serial of the last submit that
                // read it has completed, or when no submit ever read it (free, or just made), so
                // nothing pending uses the buffer or its memory
                // (VUID-vkDestroyBuffer-buffer-00922). No encoder or unsubmitted list names it
                // either, as each holds its pin, so no command buffer that may still be recorded
                // or ended is made invalid. The chunk is dropped here, so this runs once.
                unsafe { chunk.memory.destroy(shared) };
            }
            !last
        });
    }

    /// Destroys every chunk, at the device's teardown.
    ///
    /// # Safety
    /// The device is idle or lost, and nothing records or submits any more.
    pub(crate) unsafe fn destroy_all(&self, shared: &Shared) {
        let mut inner = self.lock();
        inner.pending.clear();
        inner.pending_dsts.clear();
        inner.pending_buffers.clear();
        let waiting = std::mem::take(&mut inner.waiting);
        for chunk in inner.chunks.drain(..).flatten().chain(waiting) {
            // SAFETY: the caller's contract.
            unsafe { chunk.memory.destroy(shared) };
        }
    }

    /// Chunks that wait only for a list that names them, for the tests.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }

    /// Chunks alive and whether each is mapped, for the tests.
    #[cfg(test)]
    pub(crate) fn chunk_mappings(&self) -> Vec<(vk::Buffer, bool)> {
        self.lock()
            .chunks
            .iter()
            .flatten()
            .map(|c| (c.memory.buffer, c.memory.still_mapped()))
            .collect()
    }
}

/// While on, a write into mapped memory stops halfway for a moment, so a test that races it
/// against a submit meets the half-written state often enough to fail when nothing excludes it.
#[cfg(test)]
pub(crate) static SLOW_WRITES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Copies `data` to the front of `dst`, a mapped range.
pub(crate) fn copy_in(dst: &mut [u8], data: &[u8]) {
    #[cfg(test)]
    if SLOW_WRITES.load(Ordering::Relaxed) {
        let half = data.len() / 2;
        dst[..half].copy_from_slice(&data[..half]);
        std::thread::sleep(std::time::Duration::from_micros(300));
        dst[half..data.len()].copy_from_slice(&data[half..]);
        return;
    }
    dst[..data.len()].copy_from_slice(data);
}

/// Writes `upload` into `dst` (`bytes` long, then zeroes to `dst`'s padded end).
fn write_upload<F: FnOnce(&mut [u8])>(dst: &mut [u8], upload: Upload<'_, F>, bytes: usize) {
    match upload {
        Upload::Bytes(data) => copy_in(dst, data),
        Upload::With(_) => unreachable!("`stage` runs fills before it writes"),
        Upload::Rows {
            data,
            row,
            src_pitch,
            dst_pitch,
            rows,
        } => {
            for r in 0..rows {
                let src = r * src_pitch;
                let at = r * dst_pitch;
                dst[at..at + row].copy_from_slice(&data[src..src + row]);
                dst[at + row..at + dst_pitch].fill(0);
            }
            let end = rows * dst_pitch;
            if bytes > end {
                dst[end..bytes].fill(0);
            }
        }
    }
    dst[bytes..].fill(0);
}

#[cfg(test)]
mod tests {
    use euc_rhi::{
        BufferDesc, BufferTextureLayout, BufferUsage, DeviceDesc, Format, InstanceDesc,
        MemoryLocation, QueueKind, TextureDesc, TextureDimension, TextureRegion, TextureUsage,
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

    fn no_errors(device: &Device) {
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn chunks_stay_mapped_for_their_life() {
        let Some(device) = device() else { return };
        let target = device
            .create_buffer(&BufferDesc::new("unit", 1 << 20, RW))
            .unwrap();
        let mut warm = None;
        for frame in 0..40u64 {
            for k in 0..4u64 {
                device
                    .write_buffer(target, k * 4096, &[frame as u8; 4096])
                    .unwrap();
            }
            device.staging().write(&[1; 300], 8).unwrap();
            device.submit_with("unit", |_| {});
            device.end_frame(frame);
            device.wait_idle().unwrap();
            if frame == 3 {
                warm = Some((
                    device.shared.memory.map_count(),
                    device.staging().chunk_mappings(),
                ));
            }
        }
        let (maps, chunks) = warm.unwrap();
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|(_, mapped)| *mapped), "{chunks:?}");
        // The same chunks, still mapped at the same address, and no map call since: chunks are
        // reused without being mapped or unmapped again.
        assert_eq!(device.staging().chunk_mappings(), chunks);
        assert_eq!(device.shared.memory.map_count(), maps);
        assert_eq!(device.staging().stats().lost, 0);
        no_errors(&device);
    }

    #[test]
    fn rebar_writes_land_in_place() {
        let Some(device) = device() else { return };
        let desc = BufferDesc::new("unit.rebar", 256, BufferUsage::UNIFORM)
            .with_memory(MemoryLocation::DeviceUpload);
        let buffer = device.create_buffer(&desc).unwrap();
        if device.buffer_info(buffer).unwrap().direct.is_none() {
            // No ReBAR (or unified memory): every write goes through staging. A CPU adapter's
            // memory is all host-visible, so the test always runs on lavapipe.
            assert_ne!(device.info().device_type, euc_rhi::DeviceType::Cpu);
            return;
        }
        let before = device.staging().stats();
        device.write_buffer(buffer, 16, &[7, 8, 9]).unwrap();
        let after = device.staging().stats();
        assert_eq!(after.direct_writes, before.direct_writes + 1);
        assert_eq!(after.total_slices, before.total_slices, "no staging slice");
        assert!(
            !device.staging().has_pending(),
            "no copy waits for a submit"
        );
        // In place before any submit, padded with zeros to 4 bytes.
        assert_eq!(
            device.read_mapped(buffer, 12, 8).unwrap(),
            [0, 0, 0, 0, 7, 8, 9, 0]
        );
        device
            .write_buffer_with(buffer, 64, 8, |bytes| bytes.fill(5))
            .unwrap();
        assert_eq!(
            device.staging().stats().direct_writes,
            before.direct_writes + 2
        );
        assert_eq!(device.read_mapped(buffer, 64, 8).unwrap(), [5; 8]);
        no_errors(&device);
    }

    #[test]
    fn a_write_to_a_range_in_flight_goes_through_staging() {
        let Some(device) = device() else { return };
        let desc = BufferDesc::new("unit.rebar", 256, RW).with_memory(MemoryLocation::DeviceUpload);
        let buffer = device.create_buffer(&desc).unwrap();
        if device.buffer_info(buffer).unwrap().direct.is_none() {
            return;
        }
        // A submit that has not completed uses the buffer (pretended: lavapipe finishes too fast
        // to catch one in flight).
        device.mark_in_flight(buffer, u64::MAX / 2);
        let before = device.staging().stats();
        device.write_buffer(buffer, 0, &[1; 16]).unwrap();
        let after = device.staging().stats();
        assert_eq!(after.direct_writes, before.direct_writes, "not in place");
        assert_eq!(after.total_slices, before.total_slices + 1, "staged");
        assert_eq!(
            device.read_mapped(buffer, 0, 16).unwrap(),
            [0; 16],
            "not yet"
        );
        device.flush_uploads();
        device.wait_idle().unwrap();
        assert_eq!(device.read_mapped(buffer, 0, 16).unwrap(), [1; 16]);
        no_errors(&device);
    }

    #[test]
    fn a_write_after_a_staged_one_waits_for_it() {
        let Some(device) = device() else { return };
        let desc = BufferDesc::new("unit.rebar", 64, RW).with_memory(MemoryLocation::DeviceUpload);
        let buffer = device.create_buffer(&desc).unwrap();
        if device.buffer_info(buffer).unwrap().direct.is_none() {
            return;
        }
        device.mark_in_flight(buffer, u64::MAX / 2);
        device.write_buffer(buffer, 0, &[1; 16]).unwrap();
        // The buffer is no longer in flight, but a staged write into it waits for a submit: the
        // next write must land after it, so it is staged too.
        device.shared.resources.clear_last_use_for_test(buffer);
        let direct = device.staging().stats().direct_writes;
        device.write_buffer(buffer, 0, &[2; 16]).unwrap();
        assert_eq!(device.staging().stats().direct_writes, direct);
        device.wait_idle().unwrap();
        assert_eq!(device.read_mapped(buffer, 0, 16).unwrap(), [2; 16]);
        no_errors(&device);
    }

    /// A frame that ends while a submit waits for its lock takes the submit's slices with it: the
    /// submit is refused, and reads neither a reused chunk nor a destroyed one.
    #[test]
    fn a_submit_a_frame_end_overtakes_is_refused() {
        let Some(device) = device() else { return };
        // A slice of a pooled chunk, which is reused, and one of its own chunk, which is destroyed.
        for bytes in [4096, 5 << 20] {
            let target = device
                .create_buffer(&BufferDesc::new("unit", bytes, RW))
                .unwrap();
            let slice = device
                .staging()
                .alloc(bytes, 8, |mapped| mapped.fill(7))
                .unwrap();
            // Closes the chunk. The wait is not `wait_idle`, which ends the ring's frame.
            let closed = device.submit_with("unit", |_| {});
            device.shared.wait_serial(closed, None).unwrap();
            let mut encoder = device.encoder(QueueKind::Graphics);
            encoder.copy_from_staging(&slice, target, 0);
            let list = encoder.finish();
            assert!(list.staging_frame.is_some(), "the copy is recorded");
            let submitted = device.shared.timeline.lock_submitted();
            let before = *submitted;
            let other = std::thread::spawn({
                let device = device.clone();
                move || {
                    device
                        .queue(QueueKind::Graphics)
                        .submit(vec![list], &[], &[])
                }
            });
            // Long enough for the submit to reach the lock; too short only makes the test easier.
            std::thread::sleep(std::time::Duration::from_millis(100));
            // What `end_frame` does under the lock this holds.
            device.shared.staging.end_frame(before);
            device.shared.staging.retire(&device.shared, before);
            drop(submitted);
            let refused = other.join().unwrap();
            assert!(
                matches!(&refused, Err(euc_rhi::RhiError::Validation(e))
                    if e.kind == euc_rhi::ValidationKind::EncoderState),
                "{bytes} bytes: {refused:?}"
            );
            assert_eq!(device.submitted_serial(), before, "no serial taken");
            assert_eq!(device.take_validation_errors().len(), 1);
        }
    }

    /// A chunk the ring is done with lives as long as a list that names it, recorded or recording.
    #[test]
    fn a_chunk_outlives_the_list_that_names_it() {
        let Some(device) = device() else { return };
        let bytes = 5 << 20;
        let target = device
            .create_buffer(&BufferDesc::new("unit", bytes, RW))
            .unwrap();
        for submit in [true, false] {
            // Too large to share a chunk, so its own is destroyed, not reused.
            let slice = device
                .staging()
                .alloc(bytes, 8, |mapped| mapped.fill(7))
                .unwrap();
            let alive = || device.staging().stats().dedicated_bytes > 0;
            device.submit_with("unit", |_| {});
            let mut encoder = device.encoder(QueueKind::Graphics);
            encoder.copy_from_staging(&slice, target, 0);
            device.end_frame(1);
            device.wait_idle().unwrap();
            device.poll();
            assert!(!alive(), "the ring is done with the chunk");
            assert_eq!(device.staging().waiting(), 1, "while it records");
            encoder.clear_buffer(target, 0, Some(8));
            let list = encoder.finish();
            device.poll();
            assert_eq!(device.staging().waiting(), 1, "while it waits");
            if submit {
                let refused = device
                    .queue(QueueKind::Graphics)
                    .submit(vec![list], &[], &[]);
                assert!(refused.is_err(), "a slice of an earlier frame");
                assert_eq!(device.take_validation_errors().len(), 1);
            } else {
                drop(list);
            }
            device.poll();
            assert_eq!(device.staging().waiting(), 0);
            no_errors(&device);
        }
    }

    /// A trimmed chunk a list names waits as a destroyed one does, its place in the ring taken by
    /// the next; and one that waits at the device's end goes with it, which the layer checks.
    #[test]
    fn a_trimmed_chunk_waits_for_its_list_or_the_devices_end() {
        let Some(device) = device() else { return };
        let target = device
            .create_buffer(&BufferDesc::new("unit", 4096, RW))
            .unwrap();
        for _ in 0..2 {
            let slice = device.staging().write(&[7; 4096], 8).unwrap();
            let mut encoder = device.encoder(QueueKind::Graphics);
            encoder.copy_from_staging(&slice, target, 0);
            let list = encoder.finish();
            device.submit_with("unit", |_| {});
            device.wait_idle().unwrap();
            assert_eq!(device.staging().waiting(), 0, "pooled, so kept");
            assert!(device.staging().trim() > 0);
            assert_eq!(device.staging().waiting(), 1);
            // The next chunk takes the id.
            device.write_buffer(target, 0, &[9; 64]).unwrap();
            device.submit_with("unit", |_| {});
            device.wait_idle().unwrap();
            assert_eq!(device.staging().waiting(), 1);
            assert_eq!(device.read_mapped(target, 0, 4).unwrap(), [9; 4]);
            // The list goes with nothing tried since: the chunk still waits.
            drop(list);
            assert_eq!(device.staging().waiting(), 1);
        }
        no_errors(&device);
        let errors = device.shared.errors.clone();
        drop(device);
        assert!(errors.take().is_empty(), "nothing outlives the device");
    }

    /// The batch that lost the device may still run, so a frame end that waited for its submit
    /// gives up nothing it reads.
    #[test]
    fn a_frame_end_after_a_loss_keeps_what_the_lost_batch_reads() {
        let Some(device) = device() else { return };
        let bytes = 5 << 20;
        let desc = BufferDesc::new("unit", bytes, RW);
        let target = device.create_buffer(&desc).unwrap();
        let slice = device
            .staging()
            .alloc(bytes, 8, |mapped| mapped.fill(7))
            .unwrap();
        let closed = device.submit_with("unit", |_| {});
        device.shared.wait_serial(closed, None).unwrap();
        assert_eq!(
            device.shared.completed(),
            closed,
            "and seen, so a loss leaves it"
        );
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&slice, target, 0);
        let lose = &device.shared.timeline.lose_next_submit;
        lose.store(true, std::sync::atomic::Ordering::Relaxed);
        let lost = device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[]);
        assert!(lost.is_err() && device.is_lost());
        let chunks = device.staging().chunk_mappings();
        // What `end_frame` and `poll` do on a thread that checked for the loss before it.
        device.end_ring_frames();
        device.destroy_buffer(target);
        device.collect_garbage();
        assert_eq!(device.staging().chunk_mappings(), chunks);
        assert_eq!(device.memory_report().pending_destroy, 1);
    }

    #[test]
    fn copies_land_where_they_are_recorded() {
        let Some(device) = device() else { return };
        let a = device
            .create_buffer_init(&BufferDesc::new("unit.a", 64, RW), &[0x11; 64])
            .unwrap();
        let b = device
            .create_buffer(&BufferDesc::new("unit.b", 64, RW))
            .unwrap();
        if device.read_mapped(b, 0, 4).is_none() {
            return;
        }
        let slice = device.staging().write(&[9, 9, 9, 9, 9, 9], 8).unwrap();
        device.submit_with("unit", |encoder| {
            encoder.copy_buffer(a, 0, b, 0, 64);
            encoder.clear_buffer(b, 8, Some(8));
            encoder.update_buffer(b, 32, &[1, 2, 3, 4]);
            encoder.copy_from_staging(&slice, b, 40);
            // Ordered after the writes above: the copy reads what they left.
            encoder.copy_buffer(b, 32, a, 0, 16);
        });
        device.wait_idle().unwrap();
        let mut want = vec![0x11u8; 64];
        want[8..16].fill(0);
        want[32..36].copy_from_slice(&[1, 2, 3, 4]);
        want[40..48].copy_from_slice(&[9, 9, 9, 9, 9, 9, 0, 0]);
        assert_eq!(device.read_mapped(b, 0, 64).unwrap(), want);
        assert_eq!(device.read_mapped(a, 0, 16).unwrap(), want[32..48]);
        no_errors(&device);
    }

    #[test]
    fn uploads_land_before_the_next_submit() {
        let Some(device) = device() else { return };
        let buffer = device
            .create_buffer(&BufferDesc::new("unit", 4096, RW))
            .unwrap();
        if device.read_mapped(buffer, 0, 4).is_none() {
            return;
        }
        assert_eq!(device.flush_uploads(), 0, "nothing pending");
        device.write_buffer(buffer, 0, &[3; 4096]).unwrap();
        let other = device
            .create_buffer(&BufferDesc::new("unit.other", 4096, RW))
            .unwrap();
        // The pending copy runs first in this submit, so the list's copy reads the new bytes.
        device.submit_with("unit", |encoder| {
            encoder.copy_buffer(buffer, 0, other, 0, 4096);
        });
        device.wait_idle().unwrap();
        assert_eq!(device.read_mapped(other, 0, 4096).unwrap(), vec![3; 4096]);
        device.write_buffer(buffer, 4, &[4; 4]).unwrap();
        assert!(device.flush_uploads() > 0);
        device.wait_idle().unwrap();
        assert_eq!(
            device.read_mapped(buffer, 0, 12).unwrap(),
            [3, 3, 3, 3, 4, 4, 4, 4, 3, 3, 3, 3]
        );
        no_errors(&device);
    }

    #[test]
    fn texture_uploads_and_copies_pass_the_validation_layer() {
        let Some(device) = device() else { return };
        let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC;
        let rgba = device
            .create_texture(&TextureDesc::d2(
                "unit.rgba",
                17,
                9,
                Format::Rgba8Unorm,
                usage,
            ))
            .unwrap();
        device
            .write_texture(rgba, &TextureRegion::full(17, 9), &[1; 17 * 9 * 4], None)
            .unwrap();
        let r8 = device
            .create_texture(
                &TextureDesc::d2("unit.r8", 300, 3, Format::R8Unorm, usage).with_mips(3),
            )
            .unwrap();
        for mip in 0..3u32 {
            let (w, h) = ((300 >> mip).max(1), (3 >> mip).max(1));
            let region = TextureRegion {
                mip,
                ..TextureRegion::full(w, h)
            };
            device
                .write_texture(r8, &region, &vec![2; (w * h) as usize], None)
                .unwrap();
        }
        let mips = TextureDesc::d2(
            "unit.levels",
            8,
            8,
            Format::Rgba32Float,
            TextureUsage::SAMPLED,
        )
        .with_mips(4);
        let levels: Vec<Vec<u8>> = (0..4)
            .map(|m| vec![3u8; ((8 >> m) * (8 >> m) * 16) as usize])
            .collect();
        let refs: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
        device.create_texture_with_levels(&mips, &refs).unwrap();
        let cube = TextureDesc {
            dimension: TextureDimension::Cube,
            ..TextureDesc::d2("unit.cube", 4, 4, Format::Rgba8Unorm, usage)
        };
        device
            .create_texture_with_levels(&cube, &[&[4; 4 * 4 * 4 * 6]])
            .unwrap();
        let volume = TextureDesc {
            dimension: TextureDimension::D3,
            extent: [4, 4, 3],
            ..TextureDesc::d2("unit.3d", 4, 4, Format::R32Float, usage)
        };
        device
            .create_texture_with_levels(&volume, &[&[5; 4 * 4 * 3 * 4]])
            .unwrap();
        let depth = device
            .create_texture(&TextureDesc::d2(
                "unit.depth",
                8,
                8,
                Format::Depth16Unorm,
                TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_DST,
            ))
            .unwrap();
        device
            .write_texture(depth, &TextureRegion::full(8, 8), &[6; 8 * 8 * 2], None)
            .unwrap();
        if device.caps().texture_compression_bc {
            let bc = TextureDesc::d2("unit.bc", 8, 8, Format::Bc1RgbaUnorm, TextureUsage::SAMPLED)
                .with_mips(4);
            // 2x2 and 1x1 mips are one block each, copied clamped to the mip's edge.
            device
                .create_texture_with_levels(&bc, &[&[0; 32], &[0; 8], &[0; 8], &[0; 8]])
                .unwrap();
        }
        // In-stream copies: a texture slice and rows from a buffer.
        let slice = device
            .staging()
            .write_texture(Format::Rgba8Unorm, [5, 3, 1], &[7; 5 * 3 * 4], None)
            .unwrap();
        let rows = device
            .create_buffer_init(&BufferDesc::new("unit.rows", 256 * 4, RW), &[8; 256 * 4])
            .unwrap();
        device.submit_with("unit", |encoder| {
            let region = TextureRegion {
                origin: [2, 1, 0],
                ..TextureRegion::full(5, 3)
            };
            encoder.copy_staging_to_texture(&slice, rgba, &region);
            encoder.copy_buffer_to_texture(
                rows,
                &BufferTextureLayout {
                    offset: 0,
                    bytes_per_row: 256,
                    rows_per_image: 4,
                },
                rgba,
                &TextureRegion::full(4, 4),
            );
        });
        device.wait_idle().unwrap();
        no_errors(&device);
        let _ = device.queue(QueueKind::Graphics);
    }

    #[test]
    fn bad_copies_are_logged_and_skipped() {
        let Some(device) = device() else { return };
        let a = device
            .create_buffer(&BufferDesc::new("unit.a", 64, RW))
            .unwrap();
        let texture = device
            .create_texture(&TextureDesc::d2(
                "unit.t",
                4,
                4,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))
            .unwrap();
        let before = device.validation_error_count();
        device.submit_with("unit", |encoder| {
            encoder.copy_buffer(a, 0, a, 0, 16);
            encoder.copy_buffer(a, 60, a, 0, 8);
            encoder.clear_buffer(a, 2, Some(4));
            encoder.update_buffer(a, 0, &[1, 2, 3]);
            encoder.copy_buffer_to_texture(
                a,
                &BufferTextureLayout {
                    offset: 0,
                    bytes_per_row: 16,
                    rows_per_image: 4,
                },
                texture,
                &TextureRegion::full(4, 4),
            );
        });
        device.wait_idle().unwrap();
        assert_eq!(device.validation_error_count() - before, 5);
        let errors = device.take_validation_errors();
        assert!(
            errors
                .iter()
                .all(|e| e.kind == euc_rhi::ValidationKind::EncoderState),
            "only the engine's checks, none from the layer: {errors:?}"
        );
    }

    /// H2 of the 2026-12-23 read: a heap outlives an upload still pending into a resource placed
    /// in it, though both were destroyed before any submit carried the upload.
    #[test]
    fn a_heap_waits_for_a_pending_upload_into_it() {
        let Some(device) = device() else { return };
        let heap = device.create_transient_heap(1 << 20).unwrap();
        let placed = device
            .place_buffer(heap, 0, &BufferDesc::new("placed", 4096, RW))
            .unwrap();
        device.write_buffer(placed, 0, &[5; 4096]).unwrap();
        device.destroy_buffer(placed);
        device.destroy_transient_heap(heap);
        let dedicated = device.memory_stats().dedicated;
        for _ in 0..3 {
            device.poll();
        }
        assert_eq!(device.memory_report().pending_destroy, 2);
        assert_eq!(device.memory_stats().dedicated, dedicated);
        // A submit on another family completes without carrying the upload.
        let compute = device.shared.plan.for_kind(QueueKind::AsyncCompute);
        let foreign = &device.shared.timeline.queues[compute].foreign;
        foreign.store(true, std::sync::atomic::Ordering::Relaxed);
        let empty = device.encoder(QueueKind::AsyncCompute).finish();
        device
            .queue(QueueKind::AsyncCompute)
            .submit(vec![empty], &[], &[])
            .unwrap();
        foreign.store(false, std::sync::atomic::Ordering::Relaxed);
        device
            .shared
            .wait_serial(device.submitted_serial(), None)
            .unwrap();
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 2);
        device.wait_idle().unwrap();
        assert_eq!(device.memory_report().pending_destroy, 0);
        assert_eq!(device.memory_stats().dedicated, dedicated - 1);
        no_errors(&device);
    }

    /// M1: a heap is never destroyed between a placement finding it and recording itself there.
    #[test]
    fn placing_and_destroying_a_heap_on_two_threads_exclude_each_other() {
        let Some(device) = device() else { return };
        for _ in 0..200 {
            let heap = device.create_transient_heap(1 << 16).unwrap();
            let placed = std::thread::scope(|scope| {
                let placer = scope
                    .spawn(|| device.place_buffer(heap, 0, &BufferDesc::new("placed", 256, RW)));
                device.destroy_transient_heap(heap);
                device.poll();
                placer.join().unwrap()
            });
            let refused = device.take_validation_errors();
            match placed {
                // The heap stayed, and its destroy was refused.
                Ok(buffer) => {
                    assert_eq!(refused.len(), 1, "{refused:?}");
                    assert_eq!(refused[0].kind, euc_rhi::ValidationKind::Aliasing);
                    device.destroy_buffer(buffer);
                    device.destroy_transient_heap(heap);
                }
                Err(euc_rhi::RhiError::InvalidHandle(_)) => {
                    assert!(refused.is_empty(), "{refused:?}");
                }
                Err(err) => panic!("{err}"),
            }
            device.poll();
        }
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// M4: another family's list may run before the submit that first moves a new image.
    #[test]
    fn another_familys_list_copies_no_textures() {
        let Some(device) = device() else { return };
        let compute = device.shared.plan.for_kind(QueueKind::AsyncCompute);
        device.shared.timeline.queues[compute]
            .foreign
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let desc = TextureDesc::d2("t", 4, 4, Format::Rgba8Unorm, TextureUsage::COPY_DST);
        let texture = device.create_texture(&desc).unwrap();
        let source = device
            .create_buffer(&BufferDesc::new("unit", 1024, RW))
            .unwrap();
        let layout = BufferTextureLayout {
            offset: 0,
            bytes_per_row: 256,
            rows_per_image: 4,
        };
        let mut encoder = device.encoder(QueueKind::AsyncCompute);
        encoder.copy_buffer_to_texture(source, &layout, texture, &TextureRegion::full(4, 4));
        let slice = device
            .staging()
            .write_texture(Format::Rgba8Unorm, [4, 4, 1], &[1; 64], None)
            .unwrap();
        encoder.copy_staging_to_texture(&slice, texture, &TextureRegion::full(4, 4));
        assert_eq!(encoder.stats().copies, 0);
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    /// M3: a region near `u32::MAX` is refused, never wrapped into the mip.
    #[test]
    fn regions_that_overflow_are_refused() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2("t", 4, 4, Format::Rgba8Unorm, TextureUsage::COPY_DST);
        let texture = device.create_texture(&desc).unwrap();
        let source = device
            .create_buffer(&BufferDesc::new("unit", 1024, RW))
            .unwrap();
        for (origin, extent) in [
            ([u32::MAX, 0, 0], [1, 1, 1]),
            ([0, u32::MAX, 0], [4, 1, 1]),
            ([0, 0, u32::MAX], [4, 4, 1]),
            ([1, 0, 0], [u32::MAX, 1, 1]),
        ] {
            let region = TextureRegion {
                origin,
                extent,
                ..TextureRegion::full(4, 4)
            };
            assert!(
                device
                    .write_texture(texture, &region, &[1; 64], None)
                    .is_err(),
                "{region:?}"
            );
            let layout = BufferTextureLayout {
                offset: 0,
                bytes_per_row: 256,
                rows_per_image: 1,
            };
            device.submit_with("unit", |encoder| {
                encoder.copy_buffer_to_texture(source, &layout, texture, &region);
            });
            assert_eq!(device.take_validation_errors().len(), 1, "{region:?}");
        }
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// M2 and L1: what the driver must not be asked for is refused before the call.
    #[test]
    fn requests_past_the_adapters_rules_never_reach_the_driver() {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .unwrap();
        let Some(device) = instance.create_edited(|adapter| adapter.max_allocations = 3) else {
            return;
        };
        let heap = device.memory_heaps().iter().map(|h| h.size).max().unwrap();
        assert!(matches!(
            device.create_transient_heap(heap + (1 << 20)),
            Err(euc_rhi::RhiError::OutOfMemory { .. })
        ));
        let heaps: Vec<_> = (0..3)
            .map(|_| device.create_transient_heap(1 << 16).unwrap())
            .collect();
        assert!(matches!(
            device.create_transient_heap(1 << 16),
            Err(euc_rhi::RhiError::OutOfMemory { .. })
        ));
        device.destroy_transient_heap(heaps[0]);
        device.wait_idle().unwrap();
        device.create_transient_heap(1 << 16).unwrap();
        let mut desc = TextureDesc::d2("ms", 4, 4, Format::Rgba8Unorm, TextureUsage::STORAGE);
        desc.samples = 4;
        assert!(device.create_texture(&desc).is_err());
        no_errors(&device);
    }

    /// L4: fills on several threads against submits on another. Each upload lands whole: the
    /// submit that takes its copy waits for its writer.
    #[test]
    fn uploads_from_many_threads_land_whole_while_another_submits() {
        let Some(device) = device() else { return };
        const WRITERS: u64 = 3;
        const LEN: u64 = 64 << 10;
        let target = device
            .create_buffer(&BufferDesc::new("unit", WRITERS * LEN, RW))
            .unwrap();
        let running = std::sync::atomic::AtomicU64::new(WRITERS);
        super::SLOW_WRITES.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::scope(|scope| {
            for writer in 0..WRITERS {
                let (device, running) = (&device, &running);
                scope.spawn(move || {
                    for round in 0..120u64 {
                        let value = (round % 250) as u8 + 1;
                        device
                            .write_buffer(target, writer * LEN, &[value; LEN as usize])
                            .unwrap();
                    }
                    running.fetch_sub(1, std::sync::atomic::Ordering::Release);
                });
            }
            let mut frame = 0;
            while running.load(std::sync::atomic::Ordering::Acquire) > 0 {
                device.submit_with("unit", |_| {});
                device.wait_idle().unwrap();
                let Some(bytes) = device.read_mapped(target, 0, (WRITERS * LEN) as usize) else {
                    continue;
                };
                for part in bytes.as_chunks::<{ LEN as usize }>().0 {
                    assert!(part.iter().all(|b| *b == part[0]), "a torn upload");
                }
                device.end_frame(frame);
                frame += 1;
            }
        });
        super::SLOW_WRITES.store(false, std::sync::atomic::Ordering::Relaxed);
        device.wait_idle().unwrap();
        if let Some(bytes) = device.read_mapped(target, 0, (WRITERS * LEN) as usize) {
            assert!(bytes.iter().all(|b| *b == 120));
        }
        no_errors(&device);
    }

    /// L4: in-place writes against submits that copy the buffer. Each copy sees one write whole.
    #[test]
    fn in_place_writes_never_tear_under_a_submit_that_reads_them() {
        let Some(device) = device() else { return };
        const LEN: usize = 64 << 10;
        let source = device
            .create_buffer(
                &BufferDesc::new("unit", LEN as u64, RW).with_memory(MemoryLocation::DeviceUpload),
            )
            .unwrap();
        let copy = device
            .create_buffer(&BufferDesc::new("unit", LEN as u64, RW))
            .unwrap();
        // Cleared ahead of each copy, so the copy starts well after its submit returns.
        let busy = device
            .create_buffer(&BufferDesc::new("unit", 16 << 20, RW))
            .unwrap();
        device.write_buffer(source, 0, &[1; LEN]).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        super::SLOW_WRITES.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for round in 0..200u32 {
                    device
                        .write_buffer(source, 0, &[(round % 250) as u8 + 1; LEN])
                        .unwrap();
                    std::thread::yield_now();
                }
                done.store(true, std::sync::atomic::Ordering::Release);
            });
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                let serial = device.submit_with("unit", |encoder| {
                    encoder.clear_buffer(busy, 0, None);
                    encoder.copy_buffer(source, 0, copy, 0, LEN as u64);
                });
                device.shared.wait_serial(serial, None).unwrap();
                let Some(bytes) = device.read_mapped(copy, 0, LEN) else {
                    continue;
                };
                assert!(bytes.iter().all(|b| *b == bytes[0]), "a torn write");
            }
        });
        super::SLOW_WRITES.store(false, std::sync::atomic::Ordering::Relaxed);
        device.wait_idle().unwrap();
        no_errors(&device);
    }
}
