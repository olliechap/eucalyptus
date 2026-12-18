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

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Waker;

use crate::{HeapClass, RhiError};

/// Size of a pooled readback chunk. A larger read gets a dedicated chunk.
pub const READBACK_CHUNK_BYTES: u64 = 256 << 10;
/// Frames a free pooled chunk may sit unused before `end_frame` destroys it (one a frame).
pub const READBACK_TRIM_FRAMES: u64 = 300;
/// Offset alignment of every slice: a texture copy's buffer offset is legal at any of them.
pub(crate) const READBACK_ALIGN: u64 = 256;
/// Dedicated chunks are rounded up to this.
const DEDICATED_ROUND: u64 = 64 << 10;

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

/// `value` rounded up to a multiple of `to`, saturating at `u64::MAX` (RHI-27). Every caller
/// passes a read of one buffer, so at most `max_buffer_size`, far below where it saturates; a
/// saturated size could only fail the chunk's creation, never wrap to a small one.
fn round_up(value: u64, to: u64) -> u64 {
    value.checked_next_multiple_of(to).unwrap_or(u64::MAX)
}

// ---------- Wakers ----------

/// The wakers of reads polled as futures, by read. A chunk's map callback wakes its reads'; a
/// device loss wakes every one. Its lock is held only to insert, remove or collect, never while
/// a waker runs.
#[derive(Default)]
pub(crate) struct Wakers {
    next: AtomicU64,
    /// Read key to (chunk, waker); an in-place read's chunk is [`IN_PLACE`].
    slots: Mutex<HashMap<u64, (u32, Waker)>>,
}

/// The chunk an in-place read registers under: woken by its key, not by a chunk.
pub(crate) const IN_PLACE: u32 = u32::MAX;

impl Wakers {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, (u32, Waker)>> {
        self.slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A fresh key for a read.
    pub(crate) fn key(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Stores `waker` for the read `key`; the newest waker wins.
    pub(crate) fn register(&self, key: u64, chunk: u32, waker: &Waker) {
        let mut slots = self.lock();
        match slots.get_mut(&key) {
            Some((_, old)) if old.will_wake(waker) => {}
            Some(slot) => *slot = (chunk, waker.clone()),
            None => {
                slots.insert(key, (chunk, waker.clone()));
            }
        }
    }

    pub(crate) fn remove(&self, key: u64) {
        self.lock().remove(&key);
    }

    /// Wakes the reads waiting on `chunk`.
    pub(crate) fn wake_chunk(&self, chunk: u32) {
        let woken: Vec<Waker> = self
            .lock()
            .values()
            .filter(|(c, _)| *c == chunk)
            .map(|(_, w)| w.clone())
            .collect();
        woken.into_iter().for_each(Waker::wake);
    }

    /// Wakes the read `key`.
    pub(crate) fn wake_key(&self, key: u64) {
        let waker = self.lock().get(&key).map(|(_, w)| w.clone());
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Wakes every read once (a device loss). The lock is taken, not tried: it is held only to
    /// insert, remove or collect, never across a driver call, so a loss reported from any call
    /// can wait for it, and a tried lock would lose the wake.
    pub(crate) fn wake_all(&self) {
        let woken: Vec<Waker> = self.lock().values().map(|(_, w)| w.clone()).collect();
        woken.into_iter().for_each(Waker::wake);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().len()
    }
}

// ---------- The CPU model ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkClass {
    Pooled,
    Dedicated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChunkState {
    Free,
    Open,
    Closing,
    ClosedPinned,
    InFlight,
    Dead,
}

/// Where a chunk's mapping is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapState {
    /// Unmapped: copies may write it.
    Idle,
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub chunk: u32,
    pub generation: u32,
    pub offset: u64,
    /// The size of the chunk this allocation created, when it did.
    pub created: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameEnd {
    /// Pinned chunks that now have a serial and must be mapped.
    pub map: Vec<u32>,
    /// The idle chunk destroyed this frame.
    pub trimmed: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
struct Chunk {
    class: ChunkClass,
    size: u64,
    used: u64,
    state: ChunkState,
    generation: u32,
    pinned: bool,
    /// The serial whose completion the chunk's copies need; 0 until it has one.
    serial: u64,
    map: MapState,
    /// Slices handed out and not yet taken or dropped.
    slices: u32,
    /// In-stream copies recorded into it whose list has not been submitted or dropped yet
    /// (RHI-26). It is never mapped while this is above 0.
    unsubmitted: u32,
    last_used_frame: u64,
}

/// The ring's bookkeeping without `wgpu`: placement, chunk life, retire, trim and stats. The
/// glue in [`ReadbackRing`] applies what it returns (create, map, unmap, destroy). No call
/// waits: a serial that has not completed leaves the state as it is.
pub(crate) struct ReadbackCore {
    chunks: Vec<Chunk>,
    dead: Vec<u32>,
    /// LIFO, so the hot set stays hot and the excess idles and trims.
    free: Vec<u32>,
    open: Vec<u32>,
    /// The open pooled chunk device-path slices bump from.
    bump: Option<u32>,
    /// The open pooled chunk in-stream slices bump from; device-path reads never share it.
    pin_bump: Option<u32>,
    closing: Vec<u32>,
    pinned: Vec<u32>,
    in_flight: Vec<u32>,
    frame: u64,
    pooled_chunks: u32,
    pooled_bytes: u64,
    dedicated_chunks: u32,
    dedicated_bytes: u64,
    peak_bytes: u64,
    frame_reads: u32,
    frame_bytes: u64,
    last_frame_reads: u32,
    last_frame_bytes: u64,
    grows: u32,
    trims: u32,
    lost: u32,
}

impl ReadbackCore {
    pub fn new() -> Self {
        Self {
            chunks: Vec::new(),
            dead: Vec::new(),
            free: Vec::new(),
            open: Vec::new(),
            bump: None,
            pin_bump: None,
            closing: Vec::new(),
            pinned: Vec::new(),
            in_flight: Vec::new(),
            frame: 0,
            pooled_chunks: 0,
            pooled_bytes: 0,
            dedicated_chunks: 0,
            dedicated_bytes: 0,
            peak_bytes: 0,
            frame_reads: 0,
            frame_bytes: 0,
            last_frame_reads: 0,
            last_frame_bytes: 0,
            grows: 0,
            trims: 0,
            lost: 0,
        }
    }

    fn live_bytes(&self) -> u64 {
        self.pooled_bytes + self.dedicated_bytes
    }

    fn fits(&self, bump: Option<u32>, padded: u64) -> bool {
        bump.is_some_and(|id| {
            let chunk = &self.chunks[id as usize];
            round_up(chunk.used, READBACK_ALIGN) + padded <= chunk.size
        })
    }

    /// Places a slice of `bytes` (at least 1). `in_stream` pins its chunk to the frame's end;
    /// in-stream and device-path slices bump from different chunks.
    pub fn alloc(&mut self, bytes: u64, in_stream: bool) -> Placement {
        let padded = round_up(bytes.max(1), 4);
        let mut created = None;
        let bump = if in_stream { self.pin_bump } else { self.bump };
        let (id, offset) = if padded > READBACK_CHUNK_BYTES {
            let size = round_up(padded, DEDICATED_ROUND);
            let id = self.create(ChunkClass::Dedicated, size);
            created = Some(size);
            self.open.push(id);
            (id, 0)
        } else if let Some(id) = bump.filter(|_| self.fits(bump, padded)) {
            (id, round_up(self.chunks[id as usize].used, READBACK_ALIGN))
        } else {
            let id = match self.free.pop() {
                Some(id) => {
                    let chunk = &mut self.chunks[id as usize];
                    chunk.state = ChunkState::Open;
                    chunk.used = 0;
                    id
                }
                None => {
                    created = Some(READBACK_CHUNK_BYTES);
                    self.create(ChunkClass::Pooled, READBACK_CHUNK_BYTES)
                }
            };
            self.open.push(id);
            if in_stream {
                self.pin_bump = Some(id);
            } else {
                self.bump = Some(id);
            }
            (id, 0)
        };
        let frame = self.frame;
        let chunk = &mut self.chunks[id as usize];
        chunk.used = offset + padded;
        chunk.pinned |= in_stream;
        chunk.slices += 1;
        chunk.unsubmitted += u32::from(in_stream);
        chunk.last_used_frame = frame;
        let generation = chunk.generation;
        self.frame_reads += 1;
        self.frame_bytes += bytes;
        Placement {
            chunk: id,
            generation,
            offset,
            created,
        }
    }

    fn create(&mut self, class: ChunkClass, size: u64) -> u32 {
        let chunk = Chunk {
            class,
            size,
            used: 0,
            state: ChunkState::Open,
            generation: 0,
            pinned: false,
            serial: 0,
            map: MapState::Idle,
            slices: 0,
            unsubmitted: 0,
            last_used_frame: self.frame,
        };
        let id = match self.dead.pop() {
            Some(id) => {
                let generation = self.chunks[id as usize].generation;
                self.chunks[id as usize] = Chunk {
                    generation,
                    ..chunk
                };
                id
            }
            None => {
                self.chunks.push(chunk);
                self.chunks.len() as u32 - 1
            }
        };
        match class {
            ChunkClass::Pooled => {
                self.pooled_chunks += 1;
                self.pooled_bytes += size;
            }
            ChunkClass::Dedicated => {
                self.dedicated_chunks += 1;
                self.dedicated_bytes += size;
            }
        }
        self.peak_bytes = self.peak_bytes.max(self.live_bytes());
        self.grows += 1;
        id
    }

    fn destroy(&mut self, id: u32) {
        let chunk = &mut self.chunks[id as usize];
        chunk.state = ChunkState::Dead;
        chunk.generation = chunk.generation.wrapping_add(1);
        match chunk.class {
            ChunkClass::Pooled => {
                self.pooled_chunks -= 1;
                self.pooled_bytes -= chunk.size;
            }
            ChunkClass::Dedicated => {
                self.dedicated_chunks -= 1;
                self.dedicated_bytes -= chunk.size;
            }
        }
        self.dead.push(id);
    }

    /// Undoes the chunk an allocation just created, when the GPU buffer could not be made.
    pub fn abort_created(&mut self, id: u32) {
        self.open.retain(|&open| open != id);
        if self.bump == Some(id) {
            self.bump = None;
        }
        if self.pin_bump == Some(id) {
            self.pin_bump = None;
        }
        self.frame_reads = self.frame_reads.saturating_sub(1);
        self.destroy(id);
    }

    pub fn has_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// Closes every open chunk ahead of a submit.
    pub fn begin_submit(&mut self) {
        self.bump = None;
        self.pin_bump = None;
        for &id in &self.open {
            self.chunks[id as usize].state = ChunkState::Closing;
        }
        self.closing.append(&mut self.open);
    }

    /// An in-stream copy into the chunk was submitted, or its list dropped unsubmitted
    /// (RHI-26). A stale generation is ignored.
    pub fn settle(&mut self, id: u32, generation: u32) {
        if let Some(chunk) = self.chunks.get_mut(id as usize)
            && chunk.generation == generation
        {
            chunk.unsubmitted = chunk.unsubmitted.saturating_sub(1);
        }
    }

    /// Whether an in-stream copy into the chunk is still owed by a list not yet submitted or
    /// dropped, so it cannot map yet.
    pub fn owed(&self, id: u32, generation: u32) -> bool {
        self.chunks
            .get(id as usize)
            .is_some_and(|c| c.generation == generation && c.unsubmitted > 0)
    }

    /// Tags the closed chunks with the submit's serial and returns them, to map now. A chunk
    /// with an in-stream copy still unsubmitted waits, pinned, for the submit (or frame end)
    /// after its last copy is settled; this submit maps the waiting ones it now can (RHI-26).
    /// The chunks to map go in `map`, cleared first, a list the caller keeps (REND-56).
    pub fn end_submit(&mut self, serial: u64, map: &mut Vec<u32>) {
        map.clear();
        for at in 0..self.closing.len() {
            let id = self.closing[at];
            self.chunks[id as usize].state = ChunkState::ClosedPinned;
            self.pinned.push(id);
        }
        self.closing.clear();
        self.map_settled(serial, map);
    }

    /// Moves every closed chunk with no unsubmitted copy in flight at `serial`.
    fn map_settled(&mut self, serial: u64, map: &mut Vec<u32>) {
        let mut waiting = std::mem::take(&mut self.pinned);
        waiting.retain(|&id| {
            let chunk = &mut self.chunks[id as usize];
            if chunk.unsubmitted > 0 {
                return true;
            }
            chunk.state = ChunkState::InFlight;
            chunk.serial = serial;
            chunk.map = MapState::Pending;
            self.in_flight.push(id);
            map.push(id);
            false
        });
        self.pinned = waiting;
    }

    /// Ends the frame: closed chunks whose last unsubmitted copy was dropped since the last
    /// submit take `submitted` (the newest serial) and are returned to map, the frame's stats
    /// are kept, at most one idle chunk is trimmed, and the frame advances. A chunk whose copy
    /// is still unsubmitted stays pinned.
    /// `out` is cleared first and kept by the caller, so a frame's end allocates nothing
    /// (REND-56).
    pub fn end_frame(&mut self, submitted: u64, out: &mut FrameEnd) {
        out.map.clear();
        out.trimmed = None;
        self.map_settled(submitted, &mut out.map);
        self.last_frame_reads = std::mem::take(&mut self.frame_reads);
        self.last_frame_bytes = std::mem::take(&mut self.frame_bytes);
        let frame = self.frame;
        let idle = self
            .free
            .iter()
            .enumerate()
            .filter(|&(_, &id)| {
                frame.saturating_sub(self.chunks[id as usize].last_used_frame)
                    >= READBACK_TRIM_FRAMES
            })
            .min_by_key(|&(_, &id)| self.chunks[id as usize].last_used_frame)
            .map(|(at, &id)| (at, id));
        if let Some((at, id)) = idle {
            self.free.remove(at);
            self.destroy(id);
            self.trims += 1;
            out.trimmed = Some(id);
        }
        self.frame += 1;
    }

    /// [`Self::end_frame`] into a new [`FrameEnd`], for tests.
    #[cfg(test)]
    pub(crate) fn end_frame_owned(&mut self, submitted: u64) -> FrameEnd {
        let mut out = FrameEnd::default();
        self.end_frame(submitted, &mut out);
        out
    }

    /// A chunk's map callback came back. True when the chunk must be unmapped now: no slice is
    /// left to read it.
    pub fn mapped(&mut self, id: u32, ok: bool) -> bool {
        let Some(chunk) = self.chunks.get_mut(id as usize) else {
            return false;
        };
        if chunk.state != ChunkState::InFlight || chunk.map != MapState::Pending {
            return false;
        }
        chunk.map = if ok {
            MapState::Ready
        } else {
            MapState::Failed
        };
        ok && chunk.slices == 0
    }

    /// A slice was taken or dropped. True when the chunk must be unmapped now: it was the last
    /// slice and the mapping is back. A stale generation is ignored.
    pub fn release(&mut self, id: u32, generation: u32) -> bool {
        let Some(chunk) = self.chunks.get_mut(id as usize) else {
            return false;
        };
        if chunk.generation != generation || chunk.slices == 0 {
            return false;
        }
        chunk.slices -= 1;
        chunk.slices == 0 && chunk.map == MapState::Ready
    }

    /// The glue unmapped the chunk.
    pub fn unmapped(&mut self, id: u32) {
        if let Some(chunk) = self.chunks.get_mut(id as usize)
            && chunk.map == MapState::Ready
        {
            chunk.map = MapState::Idle;
        }
    }

    /// Frees chunks whose serial is `<= completed`, whose slices are all released and that are
    /// unmapped again: pooled ones go back to the free list, dedicated ones are destroyed (and
    /// returned). A failed mapping destroys the chunk once its slices are released. This is the
    /// only path back to the free list.
    pub fn retire(&mut self, completed: u64, destroyed: &mut Vec<u32>) {
        destroyed.clear();
        let mut waiting = std::mem::take(&mut self.in_flight);
        waiting.retain(|&id| {
            let chunk = self.chunks[id as usize];
            let unmapped = matches!(chunk.map, MapState::Idle | MapState::Failed);
            if chunk.serial > completed || chunk.slices > 0 || !unmapped {
                return true;
            }
            if chunk.map == MapState::Failed {
                self.lost += 1;
                destroyed.push(id);
            } else if chunk.class == ChunkClass::Pooled {
                let c = &mut self.chunks[id as usize];
                c.state = ChunkState::Free;
                c.generation = c.generation.wrapping_add(1);
                c.used = 0;
                c.pinned = false;
                c.serial = 0;
                self.free.push(id);
            } else {
                destroyed.push(id);
            }
            false
        });
        self.in_flight = waiting;
        for &id in destroyed.iter() {
            self.destroy(id);
        }
    }

    pub fn stats(&self) -> ReadbackStats {
        let in_flight_bytes = self
            .closing
            .iter()
            .chain(&self.pinned)
            .chain(&self.in_flight)
            .map(|&id| self.chunks[id as usize].size)
            .sum();
        ReadbackStats {
            pooled_chunks: self.pooled_chunks,
            pooled_bytes: self.pooled_bytes,
            dedicated_chunks: self.dedicated_chunks,
            dedicated_bytes: self.dedicated_bytes,
            free_chunks: self.free.len() as u32,
            in_flight_bytes,
            peak_bytes: self.peak_bytes,
            frame_reads: self.last_frame_reads,
            frame_bytes: self.last_frame_bytes,
            grows: self.grows,
            trims: self.trims,
            lost: self.lost,
        }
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

/// A [`PendingRead`]'s serial before its list is submitted.
pub(crate) const READ_UNSUBMITTED: u64 = 0;
/// A [`PendingRead`]'s serial once its list was dropped or refused unsubmitted.
pub(crate) const READ_ABANDONED: u64 = u64::MAX;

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
impl ReadbackCore {
    /// [`ReadbackCore::retire`] into a new list, for the tests.
    pub(crate) fn retire_list(&mut self, completed: u64) -> Vec<u32> {
        let mut destroyed = Vec::new();
        self.retire(completed, &mut destroyed);
        destroyed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64*, as the staging model's tests use.
    struct Rng(u64);

    impl Rng {
        fn next_u32(&mut self) -> u32 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
        }
    }

    /// Submits with the open chunks closed at `serial`, then maps what it closed.
    fn submit(core: &mut ReadbackCore, serial: u64) -> Vec<u32> {
        submit_carrying(core, serial, &[])
    }

    /// As [`submit`], carrying the lists of these in-stream slices (settled after the queue's
    /// submit, before the ring's `end_submit`, as the timeline does).
    fn submit_carrying(core: &mut ReadbackCore, serial: u64, carried: &[&Placement]) -> Vec<u32> {
        core.begin_submit();
        for p in carried {
            core.settle(p.chunk, p.generation);
        }
        let mut map = Vec::new();
        core.end_submit(serial, &mut map);
        map
    }

    #[test]
    fn readback_chunks_retire_only_when_complete_released_and_unmapped() {
        // Withhold each condition in turn: the chunk stays off the free list.
        for withheld in 0..3 {
            let mut core = ReadbackCore::new();
            let slice = core.alloc(64, false);
            let mapped = submit(&mut core, 1);
            assert_eq!(mapped, vec![slice.chunk]);
            let completed = if withheld == 0 { 0 } else { 1 };
            let unmap_now = core.mapped(slice.chunk, true);
            assert!(!unmap_now, "a slice still holds it");
            if withheld != 1 {
                assert!(core.release(slice.chunk, slice.generation));
                if withheld != 2 {
                    core.unmapped(slice.chunk);
                }
            }
            core.retire_list(completed);
            assert_eq!(core.stats().free_chunks, 0, "withheld condition {withheld}");
        }
        let mut core = ReadbackCore::new();
        let slice = core.alloc(64, false);
        submit(&mut core, 1);
        core.mapped(slice.chunk, true);
        assert!(core.release(slice.chunk, slice.generation));
        core.unmapped(slice.chunk);
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 1);
    }

    #[test]
    fn shared_chunk_frees_after_its_last_slice() {
        let mut core = ReadbackCore::new();
        let a = core.alloc(100, false);
        let b = core.alloc(100, false);
        assert_eq!(a.chunk, b.chunk);
        assert_eq!(b.offset, 256, "slices are 256-byte aligned");
        submit(&mut core, 1);
        assert!(!core.mapped(a.chunk, true));
        // One taken, the other dropped later: free only after both and the unmap.
        assert!(!core.release(a.chunk, a.generation));
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 0);
        assert!(core.release(b.chunk, b.generation));
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 0, "still mapped");
        core.unmapped(b.chunk);
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 1);
        // A release of the old generation after reuse changes nothing.
        let c = core.alloc(8, false);
        assert_eq!(c.chunk, a.chunk);
        assert!(!core.release(a.chunk, a.generation));
    }

    #[test]
    fn a_slice_dropped_before_its_mapping_unmaps_when_it_lands() {
        let mut core = ReadbackCore::new();
        let a = core.alloc(64, false);
        submit(&mut core, 1);
        assert!(
            !core.release(a.chunk, a.generation),
            "the map is still pending"
        );
        assert!(core.mapped(a.chunk, true), "nothing is left to read it");
        core.unmapped(a.chunk);
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 1);
    }

    #[test]
    fn large_reads_get_a_dedicated_chunk() {
        let mut core = ReadbackCore::new();
        let big = core.alloc(READBACK_CHUNK_BYTES + 4, false);
        assert_eq!(big.created, Some(READBACK_CHUNK_BYTES + DEDICATED_ROUND));
        let stats = core.stats();
        assert_eq!((stats.dedicated_chunks, stats.pooled_chunks), (1, 0));
        submit(&mut core, 1);
        core.mapped(big.chunk, true);
        assert!(core.release(big.chunk, big.generation));
        core.unmapped(big.chunk);
        assert_eq!(core.retire_list(1), vec![big.chunk], "destroyed at retire");
        let stats = core.stats();
        assert_eq!((stats.dedicated_chunks, stats.dedicated_bytes), (0, 0));
        assert_eq!(stats.free_chunks, 0);
    }

    #[test]
    fn in_stream_chunks_map_once_every_copy_is_submitted() {
        let mut core = ReadbackCore::new();
        let a = core.alloc(16, true);
        let b = core.alloc(16, true);
        assert_eq!(a.chunk, b.chunk);
        assert!(
            submit(&mut core, 3).is_empty(),
            "a submit carrying neither list closes the chunk but does not map it"
        );
        assert!(
            core.end_frame_owned(3).map.is_empty(),
            "nor does the frame's end"
        );
        assert!(
            submit_carrying(&mut core, 4, &[&a]).is_empty(),
            "b's copy is still unsubmitted"
        );
        assert_eq!(
            submit_carrying(&mut core, 5, &[&b]),
            vec![a.chunk],
            "mapped by the submit that carried its last copy"
        );
        core.mapped(a.chunk, true);
        assert!(!core.release(a.chunk, a.generation));
        assert!(core.release(b.chunk, b.generation));
        core.unmapped(a.chunk);
        core.retire_list(4);
        assert_eq!(
            core.stats().free_chunks,
            0,
            "it took the last copy's serial"
        );
        core.retire_list(5);
        assert_eq!(core.stats().free_chunks, 1);
    }

    #[test]
    fn a_dropped_in_stream_copy_frees_its_chunk() {
        let mut core = ReadbackCore::new();
        let a = core.alloc(16, true);
        assert!(submit(&mut core, 1).is_empty());
        // Its list is dropped unsubmitted: the frame's end maps the chunk at the newest serial.
        core.settle(a.chunk, a.generation);
        assert_eq!(core.end_frame_owned(1).map, vec![a.chunk]);
        assert!(
            !core.mapped(a.chunk, true),
            "the read still holds its slice"
        );
        assert!(core.release(a.chunk, a.generation));
        core.unmapped(a.chunk);
        core.retire_list(1);
        assert_eq!(core.stats().free_chunks, 1);
        // A settle of the old generation after reuse changes nothing.
        let b = core.alloc(16, true);
        assert_eq!(b.chunk, a.chunk);
        core.settle(a.chunk, a.generation);
        assert!(submit(&mut core, 2).is_empty(), "b's copy still counts");
    }

    #[test]
    fn in_stream_slices_never_share_a_chunk_with_device_path_reads() {
        for in_stream_first in [false, true] {
            let mut core = ReadbackCore::new();
            let (read, timer) = if in_stream_first {
                let timer = core.alloc(16, true);
                (core.alloc(64, false), timer)
            } else {
                let read = core.alloc(64, false);
                (read, core.alloc(16, true))
            };
            assert_ne!(
                read.chunk, timer.chunk,
                "in-stream first: {in_stream_first}"
            );
            assert_eq!(
                submit(&mut core, 1),
                vec![read.chunk],
                "the device-path read maps at its submit (in-stream first: {in_stream_first})"
            );
            assert_eq!(submit_carrying(&mut core, 2, &[&timer]), vec![timer.chunk]);
        }
    }

    #[test]
    fn idle_readback_chunks_trim_after_300_frames() {
        let mut core = ReadbackCore::new();
        let slice = core.alloc(16, false);
        submit(&mut core, 1);
        core.mapped(slice.chunk, true);
        core.release(slice.chunk, slice.generation);
        core.unmapped(slice.chunk);
        core.retire_list(1);
        for frame in 0..READBACK_TRIM_FRAMES {
            assert_eq!(core.end_frame_owned(1).trimmed, None, "frame {frame}");
        }
        assert_eq!(core.end_frame_owned(1).trimmed, Some(slice.chunk));
        let stats = core.stats();
        assert_eq!((stats.pooled_chunks, stats.trims), (0, 1));
    }

    #[test]
    fn lost_readback_mappings_drop_the_chunk() {
        let mut core = ReadbackCore::new();
        let slice = core.alloc(16, false);
        submit(&mut core, 1);
        assert!(!core.mapped(slice.chunk, false));
        core.retire_list(1);
        assert_eq!(core.stats().pooled_chunks, 1, "a slice still holds it");
        assert!(
            !core.release(slice.chunk, slice.generation),
            "nothing to unmap"
        );
        assert_eq!(core.retire_list(1), vec![slice.chunk]);
        let stats = core.stats();
        assert_eq!(
            (stats.pooled_chunks, stats.lost, stats.free_chunks),
            (0, 1, 0)
        );
    }

    #[test]
    fn async_reads_never_wait() {
        // Nothing has completed: every call returns at once and nothing moves.
        let mut core = ReadbackCore::new();
        let slice = core.alloc(64, false);
        submit(&mut core, 7);
        let before = core.stats();
        assert!(core.retire_list(6).is_empty());
        assert!(!core.release(slice.chunk, slice.generation));
        assert!(core.retire_list(6).is_empty());
        let after = core.stats();
        assert_eq!(before.in_flight_bytes, after.in_flight_bytes);
        assert_eq!(after.free_chunks, 0);
    }

    #[test]
    fn readback_alloc_and_retire_hold_their_invariants() {
        for seed in 0..2_000u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let mut core = ReadbackCore::new();
            // Live slices: (chunk, generation, offset, size, in-stream).
            let mut live: Vec<(u32, u32, u64, u64, bool)> = Vec::new();
            // In-stream copies recorded and not yet submitted or dropped.
            let mut unsubmitted: Vec<Placement> = Vec::new();
            let mut unmapped_owed: Vec<u32> = Vec::new();
            let (mut submitted, mut completed) = (0u64, 0u64);
            for _ in 0..60 {
                match rng.next_u32() % 7 {
                    0 | 1 => {
                        let bytes = if rng.next_u32().is_multiple_of(10) {
                            READBACK_CHUNK_BYTES + u64::from(rng.next_u32() % 4096)
                        } else {
                            4 + u64::from(rng.next_u32() % 8192)
                        };
                        let in_stream = rng.next_u32().is_multiple_of(5);
                        let p = core.alloc(bytes, in_stream);
                        for &(c, g, o, s, _) in &live {
                            let overlap = c == p.chunk && o < p.offset + bytes && p.offset < o + s;
                            assert!(!(overlap && g == p.generation), "seed {seed}: slice reused");
                        }
                        live.push((p.chunk, p.generation, p.offset, bytes, in_stream));
                        if in_stream {
                            unsubmitted.push(p);
                        }
                    }
                    2 => {
                        // The submit carries some of the recorded lists; one may be dropped.
                        submitted += 1;
                        let mut carried = Vec::new();
                        unsubmitted.retain(|p| {
                            let carry = rng.next_u32().is_multiple_of(2);
                            if carry {
                                carried.push(*p);
                            }
                            !carry
                        });
                        let carried: Vec<&Placement> = carried.iter().collect();
                        submit_carrying(&mut core, submitted, &carried);
                        if !unsubmitted.is_empty() && rng.next_u32().is_multiple_of(4) {
                            let p = unsubmitted.swap_remove(0);
                            core.settle(p.chunk, p.generation);
                        }
                    }
                    3 => {
                        core.end_frame_owned(submitted);
                    }
                    4 => {
                        completed = submitted.min(completed + 1 + u64::from(rng.next_u32() % 3));
                        // Every map issued for a completed serial lands.
                        for id in 0..core.chunks.len() as u32 {
                            let c = core.chunks[id as usize];
                            if c.state == ChunkState::InFlight
                                && c.map == MapState::Pending
                                && c.serial <= completed
                                && core.mapped(id, true)
                            {
                                unmapped_owed.push(id);
                            }
                        }
                    }
                    5 if !live.is_empty() => {
                        let at = (rng.next_u32() as usize) % live.len();
                        let (c, g, _, _, _) = live.swap_remove(at);
                        if core.release(c, g) {
                            unmapped_owed.push(c);
                        }
                    }
                    _ => {
                        for id in unmapped_owed.drain(..) {
                            core.unmapped(id);
                        }
                        core.retire_list(completed);
                    }
                }
                // A chunk on the free list holds no live slice.
                for &id in &core.free {
                    let c = core.chunks[id as usize];
                    assert!(
                        live.iter()
                            .all(|&(lc, lg, _, _, _)| lc != id || lg != c.generation),
                        "seed {seed}: a held chunk was freed"
                    );
                    assert_eq!(c.map, MapState::Idle, "seed {seed}: freed while mapped");
                }
                // A chunk holding a device-path slice is never pinned.
                for &(lc, lg, _, _, in_stream) in &live {
                    let c = core.chunks[lc as usize];
                    if !in_stream && c.generation == lg {
                        assert!(
                            !c.pinned,
                            "seed {seed}: a device-path read's chunk is pinned"
                        );
                    }
                }
                // No chunk is mapped while an in-stream copy into it is unsubmitted.
                for p in &unsubmitted {
                    let c = core.chunks[p.chunk as usize];
                    assert_eq!(c.map, MapState::Idle, "seed {seed}: mapped before its copy");
                    assert!(
                        matches!(c.state, ChunkState::Open | ChunkState::ClosedPinned),
                        "seed {seed}: in flight before its copy"
                    );
                    assert!(c.unsubmitted > 0, "seed {seed}: copy not counted");
                }
                let stats = core.stats();
                let pooled = core
                    .chunks
                    .iter()
                    .filter(|c| c.class == ChunkClass::Pooled && c.state != ChunkState::Dead)
                    .count() as u32;
                assert_eq!(stats.pooled_chunks, pooled, "seed {seed}");
                assert_eq!(
                    stats.pooled_bytes,
                    u64::from(pooled) * READBACK_CHUNK_BYTES,
                    "seed {seed}"
                );
            }
        }
    }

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

    #[test]
    fn wakers_wake_by_chunk_key_and_all() {
        use std::sync::atomic::AtomicU32;
        use std::task::Wake;
        struct Count(AtomicU32);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let count = Arc::new(Count(AtomicU32::new(0)));
        let waker = Waker::from(Arc::clone(&count));
        let wakers = Wakers::default();
        let (a, b) = (wakers.key(), wakers.key());
        wakers.register(a, 3, &waker);
        wakers.register(b, IN_PLACE, &waker);
        wakers.wake_chunk(3);
        assert_eq!(count.0.load(Ordering::Relaxed), 1);
        wakers.wake_key(b);
        assert_eq!(count.0.load(Ordering::Relaxed), 2);
        wakers.wake_all();
        assert_eq!(count.0.load(Ordering::Relaxed), 4);
        wakers.remove(a);
        wakers.remove(b);
        assert_eq!(wakers.len(), 0);
    }
}
