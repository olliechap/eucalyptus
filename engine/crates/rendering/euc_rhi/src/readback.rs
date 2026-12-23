//! The device's readback ring (RHI-22).
//!
//! Every copy to the CPU that is not a `MemoryLocation::Readback` buffer read in place lands in
//! one [`ReadbackRing`] the device owns: `read_buffer_async`, `read_buffer`, `read_texture`,
//! `read_timestamps_async` and the pass timer's per-frame resolve. The ring is a pool of
//! 256 KiB `MAP_READ | COPY_DST` chunks; a read larger than that gets a dedicated chunk,
//! destroyed at retire. A read bumps a slice (256-byte aligned) from the newest open chunk.
//!
//! A device-path read records its copy in the ring's pending list, which the next submit runs
//! right after the staging ring's pending uploads, and then submits, so the copy is on the GPU
//! before the call returns. A submit closes every open chunk; an unpinned chunk takes the
//! submit's serial and is mapped once, whole. An in-stream slice (the pass timer's, and
//! `CommandEncoder::read_buffer` and `read_timestamps`, RHI-26) bumps from a chunk of its own,
//! which device-path reads never share, and its copy is recorded in a command list. The chunk
//! counts the in-stream copies recorded into it whose list has not been submitted or dropped;
//! it is mapped by the first submit (or frame end) that finds it closed with that count at 0,
//! at that submit's serial. So no chunk is mapped while a copy into it is still unsubmitted.
//!
//! This is the staging ring's rule with the mapping reversed: a chunk goes back to the free
//! list only when its serial has completed, every slice in it has been taken or dropped, and it
//! has been unmapped again ([`ReadbackCore::retire`]). The last slice released unmaps it. The
//! ring never waits for the GPU: when nothing is free it grows, and the trim gives idle chunks
//! back. It has no cap: every byte is held by a [`crate::Readback`] its caller owns or by a copy
//! in flight, so callers bound it, and [`ReadbackStats::peak_bytes`] and the gauges show it.
//!
//! The ring's lock is never held across `queue.submit`, `map_async`, `unmap`, `destroy` or a
//! poll, and map callbacks take only the [`Wakers`] lock.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::readback_core::{FrameEnd, ReadbackCore, Wakers, READ_ABANDONED, READ_UNSUBMITTED};
use crate::{HeapClass, RhiError};

/// Size of a pooled readback chunk. A larger read gets a dedicated chunk.
pub const READBACK_CHUNK_BYTES: u64 = 256 << 10;
/// Frames a free pooled chunk may sit unused before `end_frame` destroys it (one a frame).
pub const READBACK_TRIM_FRAMES: u64 = 300;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadbackStats {
    pub pooled_chunks: u32,
    pub pooled_bytes: u64,
    pub dedicated_chunks: u32,
    pub dedicated_bytes: u64,
    pub free_chunks: u32,
    /// Closed chunks not yet retired: the GPU may still write them or a slice is untaken.
    pub in_flight_bytes: u64,
    /// The most `pooled_bytes + dedicated_bytes` ever held.
    pub peak_bytes: u64,
    /// Reads and bytes of the frame that last ended.
    pub frame_reads: u32,
    pub frame_bytes: u64,
    pub grows: u32,
    pub trims: u32,
    pub lost: u32,
}

/// The `euc.rhi.readback.*` gauges.
pub const READBACK_METRICS: &[euc_diagnostics::MetricDesc] = &[
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.capacity_bytes",
        "bytes",
        "Pooled plus dedicated readback chunks alive.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.in_flight_bytes",
        "bytes",
        "Readback chunks the GPU may still write or a read has not taken.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.peak_bytes",
        "bytes",
        "The most readback memory ever held.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.frame_bytes",
        "bytes",
        "Bytes read back in the last frame.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.frame_reads",
        "count",
        "Reads started in the last frame.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.grows_total",
        "count",
        "Readback chunks created.",
    ),
    euc_diagnostics::MetricDesc::gauge(
        "euc.rhi.readback.trims_total",
        "count",
        "Idle readback chunks destroyed.",
    ),
];

/// Sets every [`READBACK_METRICS`] gauge from `stats`.
pub fn publish_readback(metrics: &euc_diagnostics::Metrics, stats: &ReadbackStats) {
    let gauge = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let values = [
        gauge(stats.pooled_bytes + stats.dedicated_bytes),
        gauge(stats.in_flight_bytes),
        gauge(stats.peak_bytes),
        gauge(stats.frame_bytes),
        i64::from(stats.frame_reads),
        i64::from(stats.grows),
        i64::from(stats.trims),
    ];
    for (desc, value) in READBACK_METRICS.iter().zip(values) {
        metrics.set_gauge(desc.name, value);
    }
}

// ---------- The wgpu glue ----------

pub(crate) const MAP_IDLE: u8 = 0;
pub(crate) const MAP_PENDING: u8 = 1;
pub(crate) const MAP_OK: u8 = 2;
pub(crate) const MAP_FAILED: u8 = 3;

/// One chunk's buffer and the state of its mapping, which its map callback sets.
pub(crate) struct GpuChunk {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) map: Arc<AtomicU8>,
}

struct Inner {
    /// Chunk ids the last retire destroyed, kept so retiring allocates nothing (REND-56).
    retired: Vec<u32>,
    core: ReadbackCore,
    gpu: Vec<Option<Arc<GpuChunk>>>,
    /// Device-path copies for the next submit.
    pending: Option<wgpu::CommandEncoder>,
    /// Chunks whose map callback has not been seen by the core yet.
    awaiting: Vec<u32>,
    /// In-stream reads of lists handed out with `CommandList::into_wgpu` (RHI-26).
    handed: Vec<PendingRead>,
    /// Lists the ring fills and empties each submit and frame, kept so neither allocates once
    /// warm (REND-56 review): chunk ids from the core, the frame's end, chunks to map, to
    /// unmap and to destroy. One is taken out while its work runs outside the lock and put
    /// back empty; a caller that finds it taken (another thread inside) fills a new one.
    ids: Vec<u32>,
    frame_end: FrameEnd,
    mapping: Vec<(u32, Arc<GpuChunk>)>,
    unmapping: Vec<(u32, Arc<GpuChunk>)>,
    destroying: Vec<Arc<GpuChunk>>,
}

/// An in-stream copy recorded in a command list whose submit has not happened yet (RHI-26).
/// The list's submit settles it with its serial ([`Self::submitted`]), which the read's
/// [`crate::Readback`] sees through the shared cell. Dropped unsettled (the encoder or list
/// dropped, the list refused, the device lost), it settles its chunk's count and marks the read
/// abandoned, so the chunk can map and the read fails at once instead of waiting.
pub(crate) struct PendingRead {
    pub(crate) chunk: u32,
    pub(crate) generation: u32,
    pub(crate) serial: Arc<AtomicU64>,
    /// `None` once handed to the ring ([`Self::hand`]): then only a submit settles it.
    pub(crate) ring: Option<Arc<ReadbackRing>>,
}

impl PendingRead {
    /// Its list went to the GPU in the submit `serial`. Inside the submit lock, after
    /// `queue.submit` and before the ring's `after_submit`.
    pub(crate) fn submitted(&self, ring: &ReadbackRing, serial: u64) {
        if self
            .serial
            .compare_exchange(
                READ_UNSUBMITTED,
                serial,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            ring.settle(self.chunk, self.generation);
        }
    }

    /// Its list was handed to a `wgpu` painter (`CommandList::into_wgpu`), which is to submit
    /// it next: the device's next submit settles it, as RHI-25 settles the list's pipelines.
    pub(crate) fn hand(mut self) {
        if let Some(ring) = self.ring.take() {
            ring.lock().handed.push(self);
        }
    }
}

impl Drop for PendingRead {
    fn drop(&mut self) {
        let Some(ring) = &self.ring else {
            return;
        };
        if self
            .serial
            .compare_exchange(
                READ_UNSUBMITTED,
                READ_ABANDONED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            ring.settle(self.chunk, self.generation);
            // A future waiting on the read resolves to its error now.
            ring.wakers.wake_chunk(self.chunk);
        }
    }
}

/// A slice of the ring a read holds until it is taken or dropped.
pub(crate) struct RingSlice {
    pub(crate) chunk: u32,
    pub(crate) generation: u32,
    pub(crate) offset: u64,
    pub(crate) gpu: Arc<GpuChunk>,
}

/// The device's readback chunks. Every method takes `&self` and is thread-safe.
pub(crate) struct ReadbackRing {
    device: wgpu::Device,
    wakers: Arc<Wakers>,
    /// The device's waiting rules: on a page on WebGPU a chunk pushes no error scope (RHI-34).
    page: Arc<crate::page::PageWaits>,
    inner: Mutex<Inner>,
}

impl ReadbackRing {
    /// The ring with its device's waiting rules (RHI-34); `new` gives a native device's.
    pub(crate) fn with_page(mut self, page: Arc<crate::page::PageWaits>) -> Self {
        self.page = page;
        self
    }

    pub(crate) fn new(device: wgpu::Device, wakers: Arc<Wakers>) -> Self {
        Self {
            device,
            wakers,
            page: Arc::new(crate::page::PageWaits::new(
                Arc::default(),
                wgpu::Backend::Noop,
            )),
            inner: Mutex::new(Inner {
                retired: Vec::new(),
                core: ReadbackCore::new(),
                gpu: Vec::new(),
                pending: None,
                awaiting: Vec::new(),
                handed: Vec::new(),
                ids: Vec::new(),
                frame_end: FrameEnd::default(),
                mapping: Vec::new(),
                unmapping: Vec::new(),
                destroying: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn stats(&self) -> ReadbackStats {
        self.lock().core.stats()
    }

    /// Places a `bytes` slice and lets `record` copy into it (the chunk buffer, the slice's
    /// offset) under the ring lock: into the ring's pending list (`encoder` `None`), which the
    /// next submit runs, or into the caller's encoder, which pins the chunk to the frame's end.
    /// An in-stream caller holds the submit lock and submits `encoder` in that same submit
    /// (`Timeline::submit_marked_reading`), so no frame end maps the chunk first.
    pub(crate) fn alloc(
        &self,
        bytes: u64,
        encoder: Option<&mut wgpu::CommandEncoder>,
        record: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer, u64),
    ) -> Result<RingSlice, RhiError> {
        let mut inner = self.lock();
        let placement = inner.core.alloc(bytes, encoder.is_some());
        if let Some(size) = placement.created {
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
        let Some(gpu) = inner.gpu[placement.chunk as usize].clone() else {
            return Err(RhiError::Device("readback chunk missing".into()));
        };
        match encoder {
            Some(encoder) => record(encoder, &gpu.buffer, placement.offset),
            None => {
                let pending = inner.pending.get_or_insert_with(|| {
                    self.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("euc_rhi.readback"),
                        })
                });
                record(pending, &gpu.buffer, placement.offset);
            }
        }
        Ok(RingSlice {
            chunk: placement.chunk,
            generation: placement.generation,
            offset: placement.offset,
            gpu,
        })
    }

    /// Places an in-stream slice and records `record`'s copy into it in a command buffer of its
    /// own. Called only by the timeline under the submit lock, which submits the buffer at once.
    pub(crate) fn alloc_in_stream(
        &self,
        bytes: u64,
        record: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer, u64),
    ) -> Result<(RingSlice, wgpu::CommandBuffer), RhiError> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("euc_rhi.readback.in_stream"),
            });
        let slice = self.alloc(bytes, Some(&mut encoder), record)?;
        Ok((slice, encoder.finish()))
    }

    fn create_chunk(&self, size: u64) -> Result<GpuChunk, RhiError> {
        let (buffer, caught) = self.page.scoped(&self.device, || {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("euc_rhi.readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        if caught.is_some() {
            buffer.destroy();
            return Err(RhiError::OutOfMemory {
                heap: HeapClass::Readback,
                bytes: size,
            });
        }
        Ok(GpuChunk {
            buffer,
            map: Arc::new(AtomicU8::new(MAP_IDLE)),
        })
    }

    /// An in-stream copy into `chunk` was submitted (inside the submit lock, before
    /// [`Self::after_submit`]) or its list dropped (RHI-26).
    pub(crate) fn settle(&self, chunk: u32, generation: u32) {
        self.lock().core.settle(chunk, generation);
    }

    /// Whether the chunk waits on an in-stream copy whose list is not submitted yet.
    pub(crate) fn owed(&self, chunk: u32, generation: u32) -> bool {
        self.lock().core.owed(chunk, generation)
    }

    /// Settles the reads handed out with `into_wgpu` at the submit `serial` (inside the submit
    /// lock, before [`Self::after_submit`]).
    pub(crate) fn settle_handed(&self, serial: u64) {
        let mut inner = self.lock();
        if inner.handed.is_empty() {
            return;
        }
        for read in std::mem::take(&mut inner.handed) {
            if read
                .serial
                .compare_exchange(
                    READ_UNSUBMITTED,
                    serial,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                inner.core.settle(read.chunk, read.generation);
            }
        }
    }

    /// A read took or dropped its slice. The last slice of a mapped chunk unmaps it.
    pub(crate) fn release(&self, chunk: u32, generation: u32) {
        let unmap = {
            let mut inner = self.lock();
            let mut unmap = std::mem::take(&mut inner.unmapping);
            Self::sync_maps(&mut inner, &mut unmap);
            if inner.core.release(chunk, generation)
                && let Some(gpu) = inner.gpu[chunk as usize].clone()
            {
                unmap.push((chunk, gpu));
            }
            unmap
        };
        self.unmap(unmap);
    }

    /// Hands the core the map callbacks that came back; adds the chunks to unmap to `unmap`.
    fn sync_maps(inner: &mut Inner, unmap: &mut Vec<(u32, Arc<GpuChunk>)>) {
        let Inner {
            core,
            gpu,
            awaiting,
            ..
        } = inner;
        awaiting.retain(|&id| {
            let Some(chunk) = gpu[id as usize].as_ref() else {
                return false;
            };
            match chunk.map.load(Ordering::Acquire) {
                MAP_PENDING => true,
                state => {
                    if core.mapped(id, state == MAP_OK) {
                        unmap.push((id, Arc::clone(chunk)));
                    }
                    false
                }
            }
        });
    }

    /// Unmaps outside the ring lock, then tells the core and keeps the emptied list.
    fn unmap(&self, mut chunks: Vec<(u32, Arc<GpuChunk>)>) {
        if chunks.capacity() == 0 {
            return;
        }
        for (_, chunk) in &chunks {
            chunk.buffer.unmap();
            chunk.map.store(MAP_IDLE, Ordering::Release);
        }
        let mut inner = self.lock();
        for (id, _) in &chunks {
            inner.core.unmapped(*id);
        }
        chunks.clear();
        if chunks.capacity() > inner.unmapping.capacity() {
            inner.unmapping = chunks;
        }
    }

    /// Destroys chunks outside the ring lock and keeps the emptied list.
    fn destroy_chunks(&self, mut chunks: Vec<Arc<GpuChunk>>) {
        if chunks.is_empty() {
            return;
        }
        chunks.iter().for_each(|c| c.buffer.destroy());
        chunks.clear();
        let mut inner = self.lock();
        if chunks.capacity() > inner.destroying.capacity() {
            inner.destroying = chunks;
        }
    }

    /// Returns chunks the GPU has finished with (`completed`) and every read has released to
    /// the free list.
    pub(crate) fn retire(&self, completed: u64) {
        let unmap = {
            let mut inner = self.lock();
            let mut unmap = std::mem::take(&mut inner.unmapping);
            Self::sync_maps(&mut inner, &mut unmap);
            unmap
        };
        self.unmap(unmap);
        let destroyed = {
            let mut inner = self.lock();
            let mut ids = std::mem::take(&mut inner.retired);
            inner.core.retire(completed, &mut ids);
            let mut chunks = std::mem::take(&mut inner.destroying);
            Self::take_chunks(&mut inner, &ids, &mut chunks);
            inner.retired = ids;
            chunks
        };
        self.destroy_chunks(destroyed);
    }

    /// Takes the chunks `ids` names out of the ring into `out`.
    fn take_chunks(inner: &mut Inner, ids: &[u32], out: &mut Vec<Arc<GpuChunk>>) {
        for &id in ids {
            if let Some(chunk) = inner.gpu.get_mut(id as usize).and_then(Option::take) {
                out.push(chunk);
            }
            inner.awaiting.retain(|&a| a != id);
        }
    }

    // ----- the timeline's hooks -----

    /// Inside the submit lock, before `queue.submit`: closes every open chunk and returns the
    /// pending copies.
    pub(crate) fn before_submit(&self) -> Option<wgpu::CommandBuffer> {
        let mut inner = self.lock();
        if !inner.core.has_open() && inner.pending.is_none() {
            return None;
        }
        inner.core.begin_submit();
        inner.pending.take().map(wgpu::CommandEncoder::finish)
    }

    /// Inside the submit lock, after `queue.submit`: tags the closed chunks with `serial` and
    /// maps the unpinned ones.
    pub(crate) fn after_submit(&self, serial: u64) {
        let map = {
            let mut inner = self.lock();
            let mut ids = std::mem::take(&mut inner.ids);
            inner.core.end_submit(serial, &mut ids);
            let mut map = std::mem::take(&mut inner.mapping);
            Self::start_maps(&mut inner, &ids, &mut map);
            inner.ids = ids;
            map
        };
        self.map(map);
    }

    /// At the frame's end (inside the submit lock): pinned chunks take `submitted` and are
    /// mapped, one idle chunk may be trimmed, and the frame advances.
    pub(crate) fn end_frame(&self, submitted: u64) {
        let (map, trimmed) = {
            let mut inner = self.lock();
            let mut end = std::mem::take(&mut inner.frame_end);
            inner.core.end_frame(submitted, &mut end);
            let mut map = std::mem::take(&mut inner.mapping);
            Self::start_maps(&mut inner, &end.map, &mut map);
            let mut trimmed = std::mem::take(&mut inner.destroying);
            Self::take_chunks(&mut inner, end.trimmed.as_slice(), &mut trimmed);
            inner.frame_end = end;
            (map, trimmed)
        };
        self.map(map);
        self.destroy_chunks(trimmed);
    }

    /// Marks the chunks `ids` names as mapping and adds them to `out`.
    fn start_maps(inner: &mut Inner, ids: &[u32], out: &mut Vec<(u32, Arc<GpuChunk>)>) {
        for &id in ids {
            if let Some(chunk) = inner.gpu[id as usize].clone() {
                chunk.map.store(MAP_PENDING, Ordering::Release);
                inner.awaiting.push(id);
                out.push((id, chunk));
            }
        }
    }

    /// Maps each chunk whole, outside the ring lock. Its callback runs inside a poll and
    /// takes only the wakers' lock.
    /// Keeps the emptied list.
    fn map(&self, mut chunks: Vec<(u32, Arc<GpuChunk>)>) {
        if chunks.is_empty() && chunks.capacity() == 0 {
            return;
        }
        for (id, chunk) in chunks.drain(..) {
            let flag = Arc::clone(&chunk.map);
            let wakers = Arc::clone(&self.wakers);
            chunk
                .buffer
                .map_async(wgpu::MapMode::Read, .., move |result| {
                    flag.store(
                        if result.is_ok() { MAP_OK } else { MAP_FAILED },
                        Ordering::Release,
                    );
                    wakers.wake_chunk(id);
                });
        }
        let mut inner = self.lock();
        if chunks.capacity() > inner.mapping.capacity() {
            inner.mapping = chunks;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_metrics_publish_every_gauge() {
        let metrics = euc_diagnostics::Metrics::new();
        let stats = ReadbackStats {
            pooled_bytes: 1,
            dedicated_bytes: 2,
            in_flight_bytes: 4,
            peak_bytes: 5,
            frame_bytes: 6,
            frame_reads: 7,
            grows: 8,
            trims: 9,
            ..ReadbackStats::default()
        };
        publish_readback(&metrics, &stats);
        let got: Vec<i64> = READBACK_METRICS
            .iter()
            .map(|d| metrics.gauge(d.name))
            .collect();
        assert_eq!(got, [3, 4, 5, 6, 7, 8, 9]);
    }
}
