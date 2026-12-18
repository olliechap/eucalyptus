//! The device's upload staging ring (RHI-06).
//!
//! Every upload from the CPU goes through one [`StagingRing`] the device owns
//! ([`crate::Device::staging`]): [`crate::Device::write_buffer`], `write_buffer_with`,
//! `write_texture`, `create_buffer_init`, `create_texture_with_levels` and
//! [`crate::CommandEncoder::update_buffer`]. Nothing else in the engine writes through the `wgpu`
//! queue, so two writes to one range always land in the order they were made.
//!
//! The ring is a pool of 4 MiB chunks. On Vulkan, D3D12 and Metal a chunk is a
//! `MAP_WRITE | COPY_SRC` buffer written in place; on WebGPU, GL and Noop it is a CPU arena sent
//! with one queue write per submit into a `COPY_SRC` buffer ([`StagingBacking`]). A slice is
//! bumped from the newest open chunk. Device-path slices are copied by the ring's pending upload
//! list, which runs first in the next submit; in-stream slices ([`StagingRing::alloc`]) are copied
//! where [`crate::CommandEncoder::copy_from_staging`] records them and are valid until the end of
//! the frame they were allocated in.
//!
//! A submit closes every open chunk and tags it with the submit's serial; a chunk holding an
//! in-stream slice is pinned and tagged at the frame's end instead. A chunk goes back to the free
//! list only when its serial has completed **and** it is mapped again ([`StagingCore::retire`]).
//! The ring never waits for the GPU: when nothing is free it grows, past the cap
//! (`rhi.staging_ring_mb`) in over-cap chunks destroyed at retire, and reports it.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::caps::BackendKind;
use crate::command::TextureRegion;
use crate::handle::RawHandle;
pub(crate) use crate::staging_core::{check_texture_upload, inside_fill};
use crate::staging_core::{
    return_scratch, round_up, take_scratch, validation, AllocError, FillGuard, SliceKind,
    StagingCore, TexelLayout, WriterGuard, ROW_PITCH,
};
use crate::types::Format;
use crate::{HeapClass, RhiError};

/// Size of a pooled staging chunk. An upload larger than this gets a chunk of its own.
pub const STAGING_CHUNK_BYTES: u64 = 4 << 20;
/// Frames a free pooled chunk may sit unused before `end_frame` destroys it (one per frame).
pub const STAGING_TRIM_FRAMES: u64 = 300;
/// Offset alignment of every slice (`wgpu::MAP_ALIGNMENT`) and of texture slices.
pub const STAGING_MIN_ALIGN: u64 = 8;
pub const STAGING_TEXTURE_ALIGN: u64 = 512;
/// Default `StagingDesc::cap_bytes`, `rhi.staging_ring_mb`'s default.
pub const STAGING_DEFAULT_CAP_BYTES: u64 = 256 << 20;

/// How staging memory reaches the GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StagingBacking {
    /// `Mapped` on Vulkan, D3D12 and Metal; `WriteThrough` on WebGPU, GL and Noop.
    #[default]
    Auto,
    /// `MAP_WRITE | COPY_SRC` chunks written in place and recalled with `map_async`.
    Mapped,
    /// A CPU arena per chunk sent with one queue write per submit into a `COPY_SRC` buffer.
    WriteThrough,
}

impl StagingBacking {
    /// The backing a device on `backend` uses: this one unless it is `Auto`.
    pub(crate) fn resolve(self, backend: BackendKind) -> StagingBacking {
        match self {
            StagingBacking::Auto => match backend {
                BackendKind::Vulkan | BackendKind::Dx12 | BackendKind::Metal => {
                    StagingBacking::Mapped
                }
                BackendKind::Gl | BackendKind::WebGpu | BackendKind::Noop => {
                    StagingBacking::WriteThrough
                }
            },
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StagingDesc {
    /// Most pooled plus dedicated bytes kept. Uploads past it still succeed (over-cap chunks
    /// destroyed at retire) and are reported.
    pub cap_bytes: u64,
    pub backing: StagingBacking,
}

impl Default for StagingDesc {
    fn default() -> Self {
        Self {
            cap_bytes: STAGING_DEFAULT_CAP_BYTES,
            backing: StagingBacking::Auto,
        }
    }
}

/// Bytes in the staging ring for one copy. Valid until the end of the frame it was allocated
/// in; copy it with `CommandEncoder::copy_from_staging`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagingSlice {
    chunk: u32,
    generation: u32,
    offset: u64,
    size: u64,
    frame: u64,
}

impl StagingSlice {
    /// Bytes the caller asked for (copies move them rounded up to 4, the tail zeroed).
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// The bytes a copy moves: the size rounded up to 4.
    pub(crate) fn copy_size(&self) -> u64 {
        round_up(self.size, 4)
    }

    pub(crate) fn from_parts(
        chunk: u32,
        generation: u32,
        offset: u64,
        size: u64,
        frame: u64,
    ) -> Self {
        Self {
            chunk,
            generation,
            offset,
            size,
            frame,
        }
    }

    pub(crate) fn parts(&self) -> (u32, u32) {
        (self.chunk, self.generation)
    }
}

/// A texture region's texels in the ring, rows at a 256-byte pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagingTextureSlice {
    slice: StagingSlice,
    format: Format,
    extent: [u32; 3],
    bytes_per_row: u32,
    rows_per_image: u32,
}

impl StagingTextureSlice {
    pub(crate) fn from_layout(
        slice: StagingSlice,
        format: Format,
        extent: [u32; 3],
        bytes_per_row: u32,
        rows_per_image: u32,
    ) -> Self {
        Self {
            slice,
            format,
            extent,
            bytes_per_row,
            rows_per_image,
        }
    }

    pub fn slice(&self) -> StagingSlice {
        self.slice
    }

    pub fn bytes_per_row(&self) -> u32 {
        self.bytes_per_row
    }

    pub fn rows_per_image(&self) -> u32 {
        self.rows_per_image
    }

    pub fn extent(&self) -> [u32; 3] {
        self.extent
    }

    pub fn format(&self) -> Format {
        self.format
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagingStats {
    pub backing: StagingBacking,
    pub cap_bytes: u64,
    pub pooled_chunks: u32,
    pub pooled_bytes: u64,
    /// Dedicated and over-cap chunks alive.
    pub dedicated_bytes: u64,
    /// CPU arenas of the write-through backing.
    pub cpu_bytes: u64,
    /// Chunks closed by a submit and not yet retired.
    pub in_flight_bytes: u64,
    /// The most `pooled_bytes + dedicated_bytes` ever held.
    pub peak_bytes: u64,
    /// Bytes and slices of the frame that last ended.
    pub frame_bytes: u64,
    pub frame_slices: u32,
    /// Since the ring was created.
    pub total_bytes: u64,
    pub total_slices: u64,
    pub grows: u32,
    pub over_cap: u32,
    pub trims: u32,
    pub lost: u32,
    pub events_dropped: u32,
    /// `MemoryLocation::DeviceUpload` writes that went straight into the buffer's memory (ReBAR
    /// or unified memory, on a native backend) instead of through the ring (RHI-10c). Always 0
    /// on `wgpu`, which writes every buffer through the ring.
    pub direct_writes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagingEvent {
    Grew {
        frame: u64,
        chunk_bytes: u64,
        capacity_bytes: u64,
    },
    OverCap {
        frame: u64,
        bytes: u64,
        capacity_bytes: u64,
        cap_bytes: u64,
    },
    Trimmed {
        frame: u64,
        chunk_bytes: u64,
        capacity_bytes: u64,
    },
}

/// The `euc.rhi.staging.*` gauges.
pub const STAGING_METRICS: &[euc_diagnostics::MetricDesc] = &[
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.capacity_bytes",
        "bytes",
        "Pooled plus dedicated upload staging alive.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.in_flight_bytes",
        "bytes",
        "Upload staging the GPU has not finished reading.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.peak_bytes",
        "bytes",
        "The most upload staging ever held.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.frame_bytes",
        "bytes",
        "Bytes uploaded in the last frame.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.grows_total",
        "count",
        "Staging chunks created within the cap.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.over_cap_total",
        "count",
        "Staging chunks created past the cap.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.staging.trims_total",
        "count",
        "Idle staging chunks destroyed.",
    ),
];

/// Sets every [`STAGING_METRICS`] gauge from `stats`.
pub fn publish_staging(metrics: &euc_diagnostics::Metrics, stats: &StagingStats) {
    let gauge = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let values = [
        gauge(stats.pooled_bytes + stats.dedicated_bytes),
        gauge(stats.in_flight_bytes),
        gauge(stats.peak_bytes),
        gauge(stats.frame_bytes),
        i64::from(stats.grows),
        i64::from(stats.over_cap),
        i64::from(stats.trims),
    ];
    for (desc, value) in STAGING_METRICS.iter().zip(values) {
        metrics.set_gauge(desc.name, value);
    }
}

// ---------- The wgpu glue ----------

const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_FAILED: u8 = 2;

struct GpuChunk {
    buffer: wgpu::Buffer,
    /// Fills in progress; a submit waits for 0 before it unmaps or sends the chunk.
    writers: AtomicU32,
    map: Arc<AtomicU8>,
    /// The write-through backing's CPU copy.
    arena: Option<Mutex<Vec<u8>>>,
}

struct Inner {
    /// Chunk ids the last retire destroyed, kept so retiring allocates nothing (REND-56).
    retired: Vec<u32>,
    /// The chunk ids a submit closes, then maps again, kept likewise (REND-56).
    ids: Vec<u32>,
    /// The chunks a submit closes, with their used bytes, kept likewise (REND-56).
    closing: Vec<(Arc<GpuChunk>, u64)>,
    core: StagingCore,
    gpu: Vec<Option<Arc<GpuChunk>>>,
    /// Device-path copies for the next submit.
    pending: Option<wgpu::CommandEncoder>,
    /// Buffers and textures the pending copies write.
    pending_dsts: HashSet<RawHandle>,
    /// Chunks whose map callback has not been seen yet.
    awaiting: Vec<u32>,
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

/// Where a fill writes: the arena, or the mapped (write-only) view.
enum Sink<'a> {
    Arena(&'a mut [u8]),
    Mapped(wgpu::WriteOnly<'a, [u8]>),
}

impl Sink<'_> {
    fn copy(&mut self, at: usize, data: &[u8]) {
        match self {
            Sink::Arena(bytes) => bytes[at..at + data.len()].copy_from_slice(data),
            Sink::Mapped(view) => view.slice(at..at + data.len()).copy_from_slice(data),
        }
    }

    fn zero(&mut self, at: usize, len: usize) {
        if len == 0 {
            return;
        }
        match self {
            Sink::Arena(bytes) => bytes[at..at + len].fill(0),
            Sink::Mapped(view) => view.slice(at..at + len).fill(0),
        }
    }

    fn run<F: FnOnce(&mut [u8])>(&mut self, upload: Upload<'_, F>, bytes: usize, padded: usize) {
        match upload {
            Upload::Bytes(data) => self.copy(0, data),
            Upload::With(_) => unreachable!("`stage` runs fills before it takes a sink"),
            Upload::Rows {
                data,
                row,
                src_pitch,
                dst_pitch,
                rows,
            } => {
                for r in 0..rows {
                    let src = r * src_pitch;
                    self.copy(r * dst_pitch, &data[src..src + row]);
                    self.zero(r * dst_pitch + row, dst_pitch - row);
                }
                self.zero(rows * dst_pitch, bytes.saturating_sub(rows * dst_pitch));
                return self.zero(bytes, padded - bytes);
            }
        }
        self.zero(bytes, padded - bytes);
    }
}

/// The device's upload staging. Every method takes `&self` and is thread-safe.
pub struct StagingRing {
    device: wgpu::Device,
    queue: wgpu::Queue,
    backing: StagingBacking,
    completed: Arc<AtomicU64>,
    /// The device's loss: a poll here must not panic on a lost device either.
    loss: Arc<crate::lost::LossState>,
    /// The device's waiting rules: on a page on WebGPU a chunk pushes no error scope (RHI-34).
    page: Arc<crate::page::PageWaits>,
    frame: AtomicU64,
    inner: Mutex<Inner>,
}

impl StagingRing {
    /// The ring with its device's waiting rules (RHI-34); `new` gives a native device's.
    pub(crate) fn with_page(mut self, page: Arc<crate::page::PageWaits>) -> Self {
        self.page = page;
        self
    }

    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        backend: BackendKind,
        desc: StagingDesc,
        completed: Arc<AtomicU64>,
        loss: Arc<crate::lost::LossState>,
    ) -> Self {
        let backing = desc.backing.resolve(backend);
        Self {
            device,
            queue,
            backing,
            completed,
            loss,
            page: Arc::new(crate::page::PageWaits::new(
                Arc::default(),
                wgpu::Backend::Noop,
            )),
            frame: AtomicU64::new(0),
            inner: Mutex::new(Inner {
                retired: Vec::new(),
                ids: Vec::new(),
                closing: Vec::new(),
                core: StagingCore::new(desc.cap_bytes).with_backing(backing),
                gpu: Vec::new(),
                pending: None,
                pending_dsts: HashSet::new(),
                awaiting: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reserves `bytes` aligned to `align` (a power of two up to 4096; raised to 8) and lets
    /// `fill` write them, exactly `bytes` long. Write every byte and do not read: mapped
    /// staging may be write-combined, and holds old bytes until written. `fill` must not
    /// submit (that is an error) and should be short. It may upload again, but should only write
    /// bytes: a call that takes the device's submit lock (`destroy_buffer`, say) can deadlock
    /// against another thread's submit, which waits for running fills.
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
            |_, _, _| {},
        )
    }

    /// `alloc` that copies `data`.
    pub fn write(&self, data: &[u8], align: u64) -> Result<StagingSlice, RhiError> {
        self.stage::<fn(&mut [u8])>(
            data.len() as u64,
            align,
            SliceKind::InStream,
            Upload::Bytes(data),
            |_, _, _| {},
        )
    }

    /// Texels for one region of a `format` texture, repacked to a 256-byte row pitch.
    /// `data` rows are tightly packed (whole blocks) unless `bytes_per_row` says otherwise.
    pub fn write_texture(
        &self,
        format: Format,
        extent: [u32; 3],
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<StagingTextureSlice, RhiError> {
        let layout = TexelLayout::new(format, extent, data, bytes_per_row)?;
        let slice = self.stage_texture(&layout, data, |_, _, _| {})?;
        Ok(layout.slice(slice))
    }

    /// The resolved backing (never `Auto`).
    pub fn backing(&self) -> StagingBacking {
        self.backing
    }

    /// Advances at `Device::end_frame` and `Device::wait_idle`.
    pub fn frame(&self) -> u64 {
        self.frame.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> StagingStats {
        self.lock().core.stats()
    }

    /// Growth, over-cap and trim events since the last call, oldest first (at most 64 kept).
    pub fn take_events(&self) -> Vec<StagingEvent> {
        self.lock().core.take_events()
    }

    /// Destroys every free pooled chunk now; returns how many.
    pub fn trim(&self) -> u32 {
        let mut inner = self.lock();
        let ids = inner.core.trim();
        Self::destroy_chunks(&mut inner, &ids);
        ids.len() as u32
    }

    // ----- device path -----

    /// Stages `data` (or `fill`'s `size` bytes) for `dst` at `dst_offset`, copied by the pending
    /// upload list in the next submit. The caller checked the destination.
    pub(crate) fn upload_buffer<F: FnOnce(&mut [u8])>(
        &self,
        dst: &wgpu::Buffer,
        handle: RawHandle,
        dst_offset: u64,
        size: u64,
        data: Option<&[u8]>,
        fill: Option<F>,
    ) -> Result<(), RhiError> {
        let upload = match (data, fill) {
            (Some(data), _) => Upload::Bytes(data),
            (None, Some(fill)) => Upload::With(fill),
            (None, None) => return Ok(()),
        };
        let copy = round_up(size, 4);
        self.stage(size, 4, SliceKind::Device, upload, |inner, src, offset| {
            inner
                .encoder(&self.device)
                .copy_buffer_to_buffer(src, offset, dst, dst_offset, copy);
            inner.pending_dsts.insert(handle);
        })
        .map(|_| ())
    }

    /// Stages texels for one region of `dst`, copied by the pending upload list in the next
    /// submit. The caller checked the destination and the region.
    pub(crate) fn upload_texture(
        &self,
        dst: &wgpu::Texture,
        handle: RawHandle,
        region: &TextureRegion,
        format: Format,
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<(), RhiError> {
        let layout = TexelLayout::new(format, region.extent, data, bytes_per_row)?;
        self.stage_texture(&layout, data, |inner, src, offset| {
            inner.encoder(&self.device).copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: src,
                    layout: texel_raw(&layout, offset),
                },
                raw_image(dst, region),
                copy_extent(layout.format, layout.extent),
            );
            inner.pending_dsts.insert(handle);
        })
        .map(|_| ())
    }

    fn stage_texture(
        &self,
        layout: &TexelLayout,
        data: &[u8],
        record: impl FnOnce(&mut Inner, &wgpu::Buffer, u64),
    ) -> Result<StagingSlice, RhiError> {
        self.stage::<fn(&mut [u8])>(
            layout.size,
            STAGING_TEXTURE_ALIGN,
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

    /// Places a slice, lets `record` add its copy under the ring lock, then fills it outside.
    ///
    /// A fill runs into scratch before anything is placed or recorded, and a mapped chunk's
    /// range is mapped before its copy is recorded (RHI-28): a fill that panics, or a map that
    /// fails, records no copy, so no upload ever carries bytes it did not write.
    fn stage<F: FnOnce(&mut [u8])>(
        &self,
        bytes: u64,
        align: u64,
        kind: SliceKind,
        upload: Upload<'_, F>,
        record: impl FnOnce(&mut Inner, &wgpu::Buffer, u64),
    ) -> Result<StagingSlice, RhiError> {
        // Bounded before any scratch is taken (RHI-28): a slice no buffer could hold is an
        // error, not an allocation of `bytes`.
        let max = self.device.limits().max_buffer_size;
        let len = usize::try_from(bytes)
            .ok()
            .filter(|_| bytes <= max)
            .ok_or_else(|| {
                validation(format!(
                    "a staging slice of {bytes} bytes is over the {max}-byte buffer limit"
                ))
            })?;
        // A fill runs into the scratch with no lock held and no view open, so it may upload
        // again on either backing; the arena lock is then held only for the copy.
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
            (None, None) => unreachable!(),
        };
        let (slice, chunk) = {
            let mut inner = self.lock();
            if inner.core.would_grow(bytes, align, kind) {
                let completed = self.completed.load(Ordering::Acquire);
                if completed > inner.core.retired_at() {
                    // A failed poll leaves the retirement to the next frame end.
                    let _ = self.loss.poll(&self.device, wgpu::PollType::Poll);
                    self.retire_locked(&mut inner, self.completed.load(Ordering::Acquire));
                }
            }
            let placement = inner
                .core
                .alloc(bytes, align, kind)
                .map_err(AllocError::into_rhi)?;
            if let Some((_, size)) = placement.created {
                match self.create_chunk(size) {
                    Ok(chunk) => {
                        let at = placement.chunk as usize;
                        if inner.gpu.len() <= at {
                            inner.gpu.resize(at + 1, None);
                        }
                        inner.gpu[at] = Some(Arc::new(chunk));
                    }
                    Err(err) => {
                        inner.core.abort_created(placement.chunk);
                        return Err(err);
                    }
                }
            }
            let Some(chunk) = inner.gpu[placement.chunk as usize].clone() else {
                return Err(RhiError::Device("staging chunk missing".into()));
            };
            if chunk.arena.is_none() {
                // Map before recording: a range that cannot be mapped gets no copy.
                let padded = round_up(bytes, 4);
                let range = placement.offset..placement.offset + padded;
                if let Err(err) = chunk.buffer.slice(range).get_mapped_range_mut() {
                    return Err(RhiError::Device(format!("staging map: {err}")));
                }
            }
            record(&mut inner, &chunk.buffer, placement.offset);
            chunk.writers.fetch_add(1, Ordering::AcqRel);
            let slice = StagingSlice {
                chunk: placement.chunk,
                generation: placement.generation,
                offset: placement.offset,
                size: bytes,
                frame: inner.core.frame(),
            };
            (slice, chunk)
        };
        let _writer = WriterGuard(&chunk.writers);
        let (offset, padded) = (slice.offset, slice.copy_size());
        match &chunk.arena {
            Some(arena) => {
                let mut arena = arena
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let range = offset as usize..(offset + padded) as usize;
                Sink::Arena(&mut arena[range]).run(upload, bytes as usize, padded as usize);
            }
            None => match chunk
                .buffer
                .slice(offset..offset + padded)
                .get_mapped_range_mut()
            {
                Ok(mut view) => {
                    Sink::Mapped(view.slice(..)).run(upload, bytes as usize, padded as usize)
                }
                Err(err) => return Err(RhiError::Device(format!("staging map: {err}"))),
            },
        }
        if let Some(scratch) = scratch {
            return_scratch(scratch);
        }
        Ok(slice)
    }

    fn create_chunk(&self, size: u64) -> Result<GpuChunk, RhiError> {
        let mapped = self.backing == StagingBacking::Mapped;
        let usage = if mapped {
            wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC
        } else {
            wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST
        };
        let (buffer, caught) = self.page.scoped(&self.device, || {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("euc_rhi.staging"),
                size,
                usage,
                mapped_at_creation: mapped,
            })
        });
        if caught.is_some() {
            buffer.destroy();
            return Err(RhiError::OutOfMemory {
                heap: HeapClass::Upload,
                bytes: size,
            });
        }
        Ok(GpuChunk {
            buffer,
            writers: AtomicU32::new(0),
            map: Arc::new(AtomicU8::new(MAP_OK)),
            arena: (!mapped).then(|| Mutex::new(vec![0; size as usize])),
        })
    }

    /// The chunk buffer behind a slice, while the slice is valid.
    pub(crate) fn slice_buffer(&self, slice: &StagingSlice) -> Option<wgpu::Buffer> {
        let inner = self.lock();
        if !inner.core.valid(slice.chunk, slice.generation) {
            return None;
        }
        inner
            .gpu
            .get(slice.chunk as usize)?
            .as_ref()
            .map(|c| c.buffer.clone())
    }

    /// True when the pending upload list copies into `handle`.
    pub(crate) fn is_pending_dst(&self, handle: RawHandle) -> bool {
        self.lock().pending_dsts.contains(&handle)
    }

    /// True when device-path uploads wait for a submit.
    pub(crate) fn has_pending(&self) -> bool {
        self.lock().pending.is_some()
    }

    // ----- the timeline's hooks -----

    /// Inside the submit lock, before `queue.submit`: closes every open chunk, waits for its
    /// fills, unmaps it (or sends it, write-through), and returns the pending upload list.
    pub(crate) fn before_submit(&self) -> Option<wgpu::CommandBuffer> {
        let (mut closing, pending) = {
            let mut guard = self.lock();
            let inner = &mut *guard;
            if !inner.core.has_open() && inner.pending.is_none() {
                return None;
            }
            inner.core.begin_submit(&mut inner.ids);
            let mut closing = std::mem::take(&mut inner.closing);
            closing.extend(inner.ids.iter().filter_map(|&id| {
                let used = inner.core.used(id);
                inner.gpu[id as usize].clone().map(|chunk| (chunk, used))
            }));
            inner.pending_dsts.clear();
            (closing, inner.pending.take())
        };
        for (chunk, used) in &closing {
            while chunk.writers.load(Ordering::Acquire) != 0 {
                std::hint::spin_loop();
                std::thread::yield_now();
            }
            match &chunk.arena {
                Some(arena) => {
                    let arena = arena
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    self.queue
                        .write_buffer(&chunk.buffer, 0, &arena[..*used as usize]);
                }
                None => chunk.buffer.unmap(),
            }
        }
        closing.clear();
        self.lock().closing = closing;
        pending.map(wgpu::CommandEncoder::finish)
    }

    /// Inside the submit lock, after `queue.submit`: tags the closed chunks with `serial` and
    /// maps the unpinned ones again.
    pub(crate) fn after_submit(&self, serial: u64) {
        let mut inner = self.lock();
        let mut ids = std::mem::take(&mut inner.ids);
        inner.core.end_submit(serial, &mut ids);
        for &id in &ids {
            self.map_again(&mut inner, id);
        }
        inner.ids = ids;
    }

    /// At the frame's end (inside the submit lock): pinned chunks take `submitted` and are
    /// mapped again, one idle chunk may be trimmed, and the frame advances.
    pub(crate) fn end_frame(&self, submitted: u64) {
        let mut inner = self.lock();
        let end = inner.core.end_frame(submitted);
        for id in end.map {
            self.map_again(&mut inner, id);
        }
        if let Some(id) = end.trimmed {
            Self::destroy_chunks(&mut inner, &[id]);
        }
        self.frame.store(inner.core.frame(), Ordering::Release);
    }

    /// Returns chunks the GPU has finished with (`completed`) to the free list.
    pub(crate) fn retire(&self, completed: u64) {
        let mut inner = self.lock();
        self.retire_locked(&mut inner, completed);
    }

    fn retire_locked(&self, inner: &mut Inner, completed: u64) {
        let Inner {
            core,
            gpu,
            awaiting,
            ..
        } = inner;
        awaiting.retain(|&id| {
            let state = gpu[id as usize]
                .as_ref()
                .map_or(MAP_FAILED, |c| c.map.load(Ordering::Acquire));
            match state {
                MAP_PENDING => true,
                state => {
                    core.mapped(id, state == MAP_OK);
                    false
                }
            }
        });
        let mut destroyed = std::mem::take(&mut inner.retired);
        inner.core.retire(completed, &mut destroyed);
        Self::destroy_chunks(inner, &destroyed);
        inner.retired = destroyed;
    }

    fn map_again(&self, inner: &mut Inner, id: u32) {
        let Some(chunk) = inner.gpu[id as usize].clone() else {
            return;
        };
        if chunk.arena.is_some() {
            inner.core.mapped(id, true);
            return;
        }
        chunk.map.store(MAP_PENDING, Ordering::Release);
        let flag = Arc::clone(&chunk.map);
        chunk
            .buffer
            .map_async(wgpu::MapMode::Write, .., move |result| {
                flag.store(
                    if result.is_ok() { MAP_OK } else { MAP_FAILED },
                    Ordering::Release,
                );
            });
        inner.awaiting.push(id);
    }

    fn destroy_chunks(inner: &mut Inner, ids: &[u32]) {
        for &id in ids {
            if let Some(chunk) = inner.gpu.get_mut(id as usize).and_then(Option::take) {
                chunk.buffer.destroy();
            }
            inner.awaiting.retain(|&a| a != id);
        }
    }
}

impl Inner {
    fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.pending.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("euc_rhi.staging.uploads"),
            })
        })
    }
}

// ---------- Texture copies on wgpu ----------

fn texel_raw(layout: &TexelLayout, offset: u64) -> wgpu::TexelCopyBufferLayout {
    wgpu::TexelCopyBufferLayout {
        offset,
        bytes_per_row: Some(layout.pitch),
        rows_per_image: Some(layout.rows),
    }
}

pub(crate) fn copy_extent(format: Format, extent: [u32; 3]) -> wgpu::Extent3d {
    let (bw, bh, _) = format.block_size();
    wgpu::Extent3d {
        width: extent[0].div_ceil(bw) * bw,
        height: extent[1].div_ceil(bh) * bh,
        depth_or_array_layers: extent[2].max(1),
    }
}

pub(crate) fn texel_layout(slice: &StagingTextureSlice) -> wgpu::TexelCopyBufferLayout {
    wgpu::TexelCopyBufferLayout {
        offset: slice.slice.offset,
        bytes_per_row: Some(slice.bytes_per_row),
        rows_per_image: Some(slice.rows_per_image),
    }
}

pub(crate) fn raw_image<'a>(
    texture: &'a wgpu::Texture,
    region: &TextureRegion,
) -> wgpu::TexelCopyTextureInfo<'a> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: region.mip,
        origin: wgpu::Origin3d {
            x: region.origin[0],
            y: region.origin[1],
            z: region.origin[2],
        },
        aspect: wgpu::TextureAspect::All,
    }
}

const _: () = assert!(ROW_PITCH == wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backing_follows_the_backend() {
        use BackendKind::*;
        for backend in [Vulkan, Dx12, Metal] {
            assert_eq!(
                StagingBacking::Auto.resolve(backend),
                StagingBacking::Mapped
            );
        }
        for backend in [Gl, WebGpu, Noop] {
            assert_eq!(
                StagingBacking::Auto.resolve(backend),
                StagingBacking::WriteThrough
            );
        }
        for backend in [Vulkan, Dx12, Metal, Gl, WebGpu, Noop] {
            for backing in [StagingBacking::Mapped, StagingBacking::WriteThrough] {
                assert_eq!(backing.resolve(backend), backing);
            }
        }
    }

    #[test]
    fn staging_metrics_publish_every_gauge() {
        let metrics = euc_diagnostics::Metrics::new();
        let stats = StagingStats {
            pooled_bytes: 100,
            dedicated_bytes: 20,
            in_flight_bytes: 7,
            peak_bytes: 300,
            frame_bytes: 40,
            grows: 5,
            over_cap: 6,
            trims: 8,
            ..StagingStats::default()
        };
        publish_staging(&metrics, &stats);
        let want = [120, 7, 300, 40, 5, 6, 8];
        assert_eq!(STAGING_METRICS.len(), 7);
        for (desc, want) in STAGING_METRICS.iter().zip(want) {
            assert!(desc.name.starts_with("euc.rhi.staging."), "{}", desc.name);
            assert_eq!(metrics.gauge(desc.name), want, "{}", desc.name);
        }
    }
}
