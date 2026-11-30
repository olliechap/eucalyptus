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

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::caps::BackendKind;
use crate::command::TextureRegion;
use crate::handle::RawHandle;
use crate::types::{Format, TextureDesc, TextureDimension, TextureUsage};
use crate::validation::{RhiValidationError, ValidationKind};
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

/// Dedicated chunks are rounded up to this.
const DEDICATED_ROUND: u64 = 64 << 10;
/// Largest alignment a slice may ask for.
const MAX_ALIGN: u64 = 4096;
/// Most events kept for [`StagingRing::take_events`].
const MAX_EVENTS: usize = 64;
/// Row pitch of texture slices.
const ROW_PITCH: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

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

/// `value` rounded up to a multiple of `to`, saturating at `u64::MAX` (RHI-28): a size near
/// the top can then only fail as too large, never wrap to a small one.
fn round_up(value: u64, to: u64) -> u64 {
    value.checked_next_multiple_of(to).unwrap_or(u64::MAX)
}

fn validation(message: impl Into<String>) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

// ---------- Fill tracking ----------

thread_local! {
    /// Fill closures running on this thread; a submit from inside one is refused.
    static IN_FILL: Cell<u32> = const { Cell::new(0) };
    /// The per-thread scratch fill closures write before the bytes go to their chunk.
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Takes this thread's scratch, at least `bytes` long. A fill that itself uploads takes an
/// empty one and grows its own.
fn take_scratch(bytes: usize) -> Vec<u8> {
    let mut scratch = SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if scratch.len() < bytes {
        scratch.resize(bytes, 0);
    }
    scratch
}

/// Gives the scratch back, unless one large fill grew it past a chunk: that one is freed.
fn return_scratch(scratch: Vec<u8>) {
    if scratch.capacity() <= STAGING_CHUNK_BYTES as usize {
        SCRATCH.with(|s| *s.borrow_mut() = scratch);
    }
}

/// True inside a staging fill closure on this thread.
pub(crate) fn inside_fill() -> bool {
    IN_FILL.with(Cell::get) > 0
}

struct FillGuard;

impl FillGuard {
    fn enter() -> Self {
        IN_FILL.with(|n| n.set(n.get() + 1));
        FillGuard
    }
}

impl Drop for FillGuard {
    fn drop(&mut self) {
        IN_FILL.with(|n| n.set(n.get().saturating_sub(1)));
    }
}

/// Lowers a chunk's writer count when a fill ends, even by unwinding.
struct WriterGuard<'a>(&'a AtomicU32);

impl Drop for WriterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

// ---------- The CPU model ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkClass {
    Pooled,
    Dedicated,
    OverCap,
    // Held: reserved for RHI-21 (chunks that stay mapped across an async read).
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SliceKind {
    /// Copied by the ring's pending upload list in the next submit.
    Device,
    /// Copied by an encoder in the stream; pins its chunk to the frame's end.
    InStream,
    /// An in-stream texture slice, on a 512-byte offset.
    Texture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub chunk: u32,
    pub generation: u32,
    pub offset: u64,
    /// The chunk this allocation created, when it did.
    pub created: Option<(ChunkClass, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllocError {
    Empty,
    Align(u64),
}

impl AllocError {
    fn into_rhi(self) -> RhiError {
        match self {
            AllocError::Empty => validation("staging allocation of 0 bytes"),
            AllocError::Align(align) => validation(format!(
                "staging alignment {align} is not a power of two up to {MAX_ALIGN}"
            )),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameEnd {
    /// Pinned chunks that now have a serial and must be mapped again.
    pub map: Vec<u32>,
    /// The idle chunk destroyed this frame.
    pub trimmed: Option<u32>,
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

#[derive(Clone, Copy, Debug)]
struct Chunk {
    class: ChunkClass,
    size: u64,
    used: u64,
    state: ChunkState,
    generation: u32,
    pinned: bool,
    /// The serial that must complete before reuse; 0 until it has one.
    serial: u64,
    /// Writable: fresh, or its map callback succeeded since its last submit.
    mapped: bool,
    lost: bool,
    last_used_frame: u64,
}

/// The ring's bookkeeping without `wgpu`: placement, chunk life, retire, trim and stats. The
/// glue in [`StagingRing`] applies what it returns (create, unmap, write through, map, destroy).
pub(crate) struct StagingCore {
    cap: u64,
    backing: StagingBacking,
    chunks: Vec<Chunk>,
    dead: Vec<u32>,
    /// LIFO, so the hot set stays hot and the excess idles and trims.
    free: Vec<u32>,
    open: Vec<u32>,
    /// The open chunk new slices bump from.
    bump: Option<u32>,
    closing: Vec<u32>,
    pinned: Vec<u32>,
    in_flight: Vec<u32>,
    frame: u64,
    retired_at: u64,
    pooled_chunks: u32,
    pooled_bytes: u64,
    dedicated_bytes: u64,
    peak_bytes: u64,
    frame_bytes: u64,
    frame_slices: u32,
    last_frame_bytes: u64,
    last_frame_slices: u32,
    total_bytes: u64,
    total_slices: u64,
    grows: u32,
    over_cap: u32,
    trims: u32,
    lost: u32,
    events: VecDeque<StagingEvent>,
    events_dropped: u32,
}

impl StagingCore {
    pub fn new(cap_bytes: u64) -> Self {
        Self {
            cap: cap_bytes,
            backing: StagingBacking::Mapped,
            chunks: Vec::new(),
            dead: Vec::new(),
            free: Vec::new(),
            open: Vec::new(),
            bump: None,
            closing: Vec::new(),
            pinned: Vec::new(),
            in_flight: Vec::new(),
            frame: 0,
            retired_at: 0,
            pooled_chunks: 0,
            pooled_bytes: 0,
            dedicated_bytes: 0,
            peak_bytes: 0,
            frame_bytes: 0,
            frame_slices: 0,
            last_frame_bytes: 0,
            last_frame_slices: 0,
            total_bytes: 0,
            total_slices: 0,
            grows: 0,
            over_cap: 0,
            trims: 0,
            lost: 0,
            events: VecDeque::new(),
            events_dropped: 0,
        }
    }

    fn with_backing(mut self, backing: StagingBacking) -> Self {
        self.backing = backing;
        self
    }

    fn live_bytes(&self) -> u64 {
        self.pooled_bytes + self.dedicated_bytes
    }

    fn event(&mut self, event: StagingEvent) {
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
            self.events_dropped += 1;
        }
        self.events.push_back(event);
    }

    fn checked_align(bytes: u64, align: u64, kind: SliceKind) -> Result<u64, AllocError> {
        if bytes == 0 {
            return Err(AllocError::Empty);
        }
        if !align.is_power_of_two() || align > MAX_ALIGN {
            return Err(AllocError::Align(align));
        }
        let align = align.max(STAGING_MIN_ALIGN);
        Ok(match kind {
            SliceKind::Texture => align.max(STAGING_TEXTURE_ALIGN),
            _ => align,
        })
    }

    /// True when `alloc` would have to pop the free list and it is empty: the glue polls and
    /// retires first when the GPU has finished more since the last retire.
    pub fn would_grow(&self, bytes: u64, align: u64, kind: SliceKind) -> bool {
        let Ok(align) = Self::checked_align(bytes, align, kind) else {
            return false;
        };
        let padded = round_up(bytes, 4);
        padded <= STAGING_CHUNK_BYTES && self.free.is_empty() && !self.fits(padded, align)
    }

    /// The newest serial `retire` was called with.
    pub fn retired_at(&self) -> u64 {
        self.retired_at
    }

    fn fits(&self, padded: u64, align: u64) -> bool {
        self.bump.is_some_and(|id| {
            let chunk = &self.chunks[id as usize];
            round_up(chunk.used, align).saturating_add(padded) <= chunk.size
        })
    }

    pub fn alloc(
        &mut self,
        bytes: u64,
        align: u64,
        kind: SliceKind,
    ) -> Result<Placement, AllocError> {
        let align = Self::checked_align(bytes, align, kind)?;
        let padded = round_up(bytes, 4);
        let mut created = None;
        let (id, offset) = if padded > STAGING_CHUNK_BYTES {
            let size = round_up(padded, DEDICATED_ROUND);
            let class = if self.live_bytes().saturating_add(size) <= self.cap {
                ChunkClass::Dedicated
            } else {
                ChunkClass::OverCap
            };
            let id = self.create(class, size, bytes);
            created = Some((class, size));
            self.open.push(id);
            (id, 0)
        } else if let Some(id) = self.bump.filter(|_| self.fits(padded, align)) {
            (id, round_up(self.chunks[id as usize].used, align))
        } else {
            let id = match self.free.pop() {
                Some(id) => {
                    let chunk = &mut self.chunks[id as usize];
                    chunk.state = ChunkState::Open;
                    chunk.used = 0;
                    id
                }
                None => {
                    let class = if self.live_bytes() + STAGING_CHUNK_BYTES <= self.cap {
                        ChunkClass::Pooled
                    } else {
                        ChunkClass::OverCap
                    };
                    created = Some((class, STAGING_CHUNK_BYTES));
                    self.create(class, STAGING_CHUNK_BYTES, bytes)
                }
            };
            self.open.push(id);
            self.bump = Some(id);
            (id, 0)
        };
        let frame = self.frame;
        let chunk = &mut self.chunks[id as usize];
        chunk.used = offset + padded;
        chunk.pinned |= kind != SliceKind::Device;
        chunk.last_used_frame = frame;
        let generation = chunk.generation;
        self.frame_bytes += bytes;
        self.frame_slices += 1;
        self.total_bytes += bytes;
        self.total_slices += 1;
        Ok(Placement {
            chunk: id,
            generation,
            offset,
            created,
        })
    }

    fn create(&mut self, class: ChunkClass, size: u64, bytes: u64) -> u32 {
        let chunk = Chunk {
            class,
            size,
            used: 0,
            state: ChunkState::Open,
            generation: 0,
            pinned: false,
            serial: 0,
            mapped: true,
            lost: false,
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
            ChunkClass::Dedicated | ChunkClass::OverCap => self.dedicated_bytes += size,
        }
        let capacity_bytes = self.live_bytes();
        self.peak_bytes = self.peak_bytes.max(capacity_bytes);
        if class == ChunkClass::OverCap {
            self.over_cap += 1;
            self.event(StagingEvent::OverCap {
                frame: self.frame,
                bytes,
                capacity_bytes,
                cap_bytes: self.cap,
            });
        } else {
            self.grows += 1;
            self.event(StagingEvent::Grew {
                frame: self.frame,
                chunk_bytes: size,
                capacity_bytes,
            });
        }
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
            ChunkClass::Dedicated | ChunkClass::OverCap => self.dedicated_bytes -= chunk.size,
        }
        self.dead.push(id);
    }

    /// Undoes the chunk an allocation just created, when the GPU buffer could not be made.
    pub fn abort_created(&mut self, id: u32) {
        self.open.retain(|&open| open != id);
        if self.bump == Some(id) {
            self.bump = None;
        }
        self.destroy(id);
    }

    /// The bytes of `chunk` slices use (what a write-through submit sends).
    pub fn used(&self, chunk: u32) -> u64 {
        self.chunks[chunk as usize].used
    }

    /// True while `chunk` still holds the slices of `generation`.
    pub fn valid(&self, chunk: u32, generation: u32) -> bool {
        self.chunks.get(chunk as usize).is_some_and(|c| {
            c.generation == generation && !matches!(c.state, ChunkState::Free | ChunkState::Dead)
        })
    }

    pub fn has_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// Closes every open chunk ahead of a submit; returns them.
    pub fn begin_submit(&mut self) -> Vec<u32> {
        self.bump = None;
        for &id in &self.open {
            self.chunks[id as usize].state = ChunkState::Closing;
        }
        self.closing.extend_from_slice(&self.open);
        std::mem::take(&mut self.open)
    }

    /// Tags the closed chunks with the submit's serial. Returns the unpinned ones, to map now;
    /// pinned chunks wait for `end_frame`.
    pub fn end_submit(&mut self, serial: u64) -> Vec<u32> {
        let mut map = Vec::new();
        for id in std::mem::take(&mut self.closing) {
            let chunk = &mut self.chunks[id as usize];
            if chunk.pinned {
                chunk.state = ChunkState::ClosedPinned;
                self.pinned.push(id);
            } else {
                chunk.state = ChunkState::InFlight;
                chunk.serial = serial;
                chunk.mapped = false;
                self.in_flight.push(id);
                map.push(id);
            }
        }
        map
    }

    /// Ends the frame: pinned chunks take `submitted` (the newest serial) and are returned to
    /// map, the frame's stats are kept, at most one idle chunk is trimmed, and the frame advances.
    pub fn end_frame(&mut self, submitted: u64) -> FrameEnd {
        let mut out = FrameEnd::default();
        for id in std::mem::take(&mut self.pinned) {
            let chunk = &mut self.chunks[id as usize];
            chunk.state = ChunkState::InFlight;
            chunk.serial = submitted;
            chunk.mapped = false;
            self.in_flight.push(id);
            out.map.push(id);
        }
        self.last_frame_bytes = std::mem::take(&mut self.frame_bytes);
        self.last_frame_slices = std::mem::take(&mut self.frame_slices);
        let frame = self.frame;
        let idle = self
            .free
            .iter()
            .enumerate()
            .filter(|&(_, &id)| {
                let chunk = &self.chunks[id as usize];
                chunk.class == ChunkClass::Pooled
                    && frame.saturating_sub(chunk.last_used_frame) >= STAGING_TRIM_FRAMES
            })
            .min_by_key(|&(_, &id)| self.chunks[id as usize].last_used_frame)
            .map(|(at, &id)| (at, id));
        if let Some((at, id)) = idle {
            self.free.remove(at);
            self.trim_one(id);
            out.trimmed = Some(id);
        }
        self.frame += 1;
        out
    }

    fn trim_one(&mut self, id: u32) {
        let chunk_bytes = self.chunks[id as usize].size;
        self.destroy(id);
        self.trims += 1;
        self.event(StagingEvent::Trimmed {
            frame: self.frame,
            chunk_bytes,
            capacity_bytes: self.live_bytes(),
        });
    }

    /// A chunk's map callback: writable again, or lost.
    pub fn mapped(&mut self, chunk: u32, ok: bool) {
        if let Some(c) = self.chunks.get_mut(chunk as usize)
            && c.state == ChunkState::InFlight
        {
            if ok {
                c.mapped = true;
            } else {
                c.lost = true;
            }
        }
    }

    /// Frees chunks whose serial is `<= completed` and that are mapped again: pooled ones go
    /// back to the free list, the rest are destroyed (and returned). A lost mapping destroys
    /// the chunk once its serial completes. This is the only path back to the free list.
    pub fn retire(&mut self, completed: u64) -> Vec<u32> {
        self.retired_at = self.retired_at.max(completed);
        let mut destroyed = Vec::new();
        let mut waiting = std::mem::take(&mut self.in_flight);
        waiting.retain(|&id| {
            let chunk = self.chunks[id as usize];
            if chunk.serial > completed || !(chunk.mapped || chunk.lost) {
                return true;
            }
            if chunk.lost {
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
        for &id in &destroyed {
            self.destroy(id);
        }
        destroyed
    }

    /// Destroys every free pooled chunk; returns them.
    pub fn trim(&mut self) -> Vec<u32> {
        let free = std::mem::take(&mut self.free);
        for &id in &free {
            self.trim_one(id);
        }
        free
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn stats(&self) -> StagingStats {
        let in_flight_bytes = self
            .closing
            .iter()
            .chain(&self.pinned)
            .chain(&self.in_flight)
            .map(|&id| self.chunks[id as usize].size)
            .sum();
        StagingStats {
            backing: self.backing,
            cap_bytes: self.cap,
            pooled_chunks: self.pooled_chunks,
            pooled_bytes: self.pooled_bytes,
            dedicated_bytes: self.dedicated_bytes,
            cpu_bytes: if self.backing == StagingBacking::WriteThrough {
                self.live_bytes()
            } else {
                0
            },
            in_flight_bytes,
            peak_bytes: self.peak_bytes,
            frame_bytes: self.last_frame_bytes,
            frame_slices: self.last_frame_slices,
            total_bytes: self.total_bytes,
            total_slices: self.total_slices,
            grows: self.grows,
            over_cap: self.over_cap,
            trims: self.trims,
            lost: self.lost,
            events_dropped: self.events_dropped,
        }
    }

    pub fn take_events(&mut self) -> Vec<StagingEvent> {
        self.events.drain(..).collect()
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
                    layout: layout.raw(offset),
                },
                raw_image(dst, region),
                layout.copy_extent(),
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
        let (closing, pending) = {
            let mut inner = self.lock();
            if !inner.core.has_open() && inner.pending.is_none() {
                return None;
            }
            let ids = inner.core.begin_submit();
            let closing: Vec<(Arc<GpuChunk>, u64)> = ids
                .iter()
                .filter_map(|&id| {
                    let used = inner.core.used(id);
                    inner.gpu[id as usize].clone().map(|chunk| (chunk, used))
                })
                .collect();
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
        pending.map(wgpu::CommandEncoder::finish)
    }

    /// Inside the submit lock, after `queue.submit`: tags the closed chunks with `serial` and
    /// maps the unpinned ones again.
    pub(crate) fn after_submit(&self, serial: u64) {
        let mut inner = self.lock();
        for id in inner.core.end_submit(serial) {
            self.map_again(&mut inner, id);
        }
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
        let destroyed = core.retire(completed);
        Self::destroy_chunks(inner, &destroyed);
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

// ---------- Texture layouts and checks ----------

/// One texture region's texels in the ring: whole block rows at a 256-byte pitch.
struct TexelLayout {
    format: Format,
    extent: [u32; 3],
    /// Bytes of one row of blocks.
    row: u32,
    src_pitch: u32,
    pitch: u32,
    /// Block rows per image.
    rows: u32,
    depth: u32,
    size: u64,
}

impl TexelLayout {
    fn new(
        format: Format,
        extent: [u32; 3],
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<Self, RhiError> {
        if (format.is_depth() || format.has_stencil()) && format != Format::Depth16Unorm {
            return Err(RhiError::Unsupported("buffer copies into this format"));
        }
        let [w, h, d] = extent;
        if w == 0 || h == 0 || d == 0 {
            return Err(validation(format!(
                "texture upload of {w}x{h}x{d} texels has a zero extent"
            )));
        }
        let (bw, bh, block) = format.block_size();
        // Checked (RHI-28): an extent whose rows or size overflow is refused.
        let too_large = || validation(format!("texture upload of {w}x{h}x{d} texels is too large"));
        let row = w.div_ceil(bw).checked_mul(block).ok_or_else(too_large)?;
        let rows = h.div_ceil(bh);
        let src_pitch = bytes_per_row.unwrap_or(row);
        if src_pitch < row {
            return Err(validation(format!(
                "texture upload rows of {src_pitch} bytes are shorter than {row}"
            )));
        }
        let needed = u64::from(src_pitch)
            .checked_mul(u64::from(rows))
            .and_then(|n| n.checked_mul(u64::from(d)))
            .ok_or_else(too_large)?;
        if (data.len() as u64) < needed {
            return Err(validation(format!(
                "texture upload needs {needed} bytes, got {}",
                data.len()
            )));
        }
        let pitch = row
            .checked_next_multiple_of(ROW_PITCH)
            .ok_or_else(too_large)?;
        let size = u64::from(pitch)
            .checked_mul(u64::from(rows))
            .and_then(|n| n.checked_mul(u64::from(d)))
            .ok_or_else(too_large)?;
        Ok(Self {
            format,
            extent,
            row,
            src_pitch,
            pitch,
            rows,
            depth: d,
            size,
        })
    }

    fn raw(&self, offset: u64) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout {
            offset,
            bytes_per_row: Some(self.pitch),
            rows_per_image: Some(self.rows),
        }
    }

    /// The extent rounded up to whole blocks, as `wgpu` copies compressed formats.
    fn copy_extent(&self) -> wgpu::Extent3d {
        copy_extent(self.format, self.extent)
    }

    fn slice(&self, slice: StagingSlice) -> StagingTextureSlice {
        StagingTextureSlice {
            slice,
            format: self.format,
            extent: self.extent,
            bytes_per_row: self.pitch,
            rows_per_image: self.rows,
        }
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

/// The checks every upload into `desc` makes before anything is staged: `COPY_DST`, not
/// multisampled, the mip, the region inside it, whole blocks (except at the mip's edge), and a
/// format buffer copies can write.
pub(crate) fn check_texture_upload(
    desc: &TextureDesc,
    region: &TextureRegion,
) -> Result<(), RhiError> {
    let label = &desc.label;
    if (desc.format.is_depth() || desc.format.has_stencil()) && desc.format != Format::Depth16Unorm
    {
        return Err(RhiError::Unsupported("buffer copies into this format"));
    }
    if !desc.usage.contains(TextureUsage::COPY_DST) {
        return Err(validation(format!("{label} has no COPY_DST usage")));
    }
    if desc.samples > 1 {
        return Err(validation(format!(
            "{label} is multisampled; uploads cannot write it"
        )));
    }
    if region.mip >= u32::from(desc.mip_levels.max(1)) {
        return Err(validation(format!("{label} has no mip {}", region.mip)));
    }
    let [mw, mh] = desc.mip_extent(region.mip);
    let md = match desc.dimension {
        TextureDimension::D3 => (desc.extent[2] >> region.mip).max(1),
        TextureDimension::Cube => u32::from(desc.array_layers.max(6)),
        _ => u32::from(desc.array_layers.max(1)),
    };
    let (bw, bh, _) = desc.format.block_size();
    let [x, y, z] = region.origin;
    let [w, h, d] = region.extent;
    let d = d.max(1);
    if w == 0 || h == 0 {
        return Err(validation(format!("upload into {label} has a zero extent")));
    }
    // Compressed mips are copied in whole blocks: a 2×2 BC mip takes a 4×4 copy.
    let (pw, ph) = (mw.div_ceil(bw) * bw, mh.div_ceil(bh) * bh);
    if x + w > pw || y + h > ph || z + d > md {
        return Err(validation(format!(
            "upload of {w}x{h}x{d} at ({x}, {y}, {z}) overruns mip {} of {label} ({mw}x{mh}x{md})",
            region.mip
        )));
    }
    let whole = |origin: u32, len: u32, block: u32, edge: u32| {
        origin.is_multiple_of(block) && (len.is_multiple_of(block) || origin + len == edge)
    };
    if !whole(x, w, bw, mw) || !whole(y, h, bh, mh) {
        return Err(validation(format!(
            "upload into {label} is not whole {bw}x{bh} blocks"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};

    const MIB: u64 = 1 << 20;

    /// A frame of the build spec's tests: alloc, one submit, the frame's end.
    struct Model {
        core: StagingCore,
        submitted: u64,
        completed: u64,
        to_map: Vec<u32>,
    }

    impl Model {
        fn new(cap: u64) -> Self {
            Self {
                core: StagingCore::new(cap),
                submitted: 0,
                completed: 0,
                to_map: Vec::new(),
            }
        }

        fn submit(&mut self) -> u64 {
            self.core.begin_submit();
            self.submitted += 1;
            let map = self.core.end_submit(self.submitted);
            self.to_map.extend(map);
            self.submitted
        }

        fn end_frame(&mut self) -> FrameEnd {
            let end = self.core.end_frame(self.submitted);
            self.to_map.extend(end.map.iter().copied());
            end
        }

        /// The GPU finishes `serial`; every map issued so far succeeds; retire.
        fn complete(&mut self, serial: u64) -> Vec<u32> {
            self.completed = self.completed.max(serial);
            for id in std::mem::take(&mut self.to_map) {
                self.core.mapped(id, true);
            }
            self.core.retire(self.completed)
        }
    }

    /// The build spec's frame loop: 3 × 1 MiB device slices a frame, one submit, `lag`
    /// serials still on the GPU at each frame's start. Returns the chunk ids each frame used.
    fn wrap(lag: u64) -> (Model, Vec<BTreeSet<u32>>) {
        let mut m = Model::new(64 * MIB);
        let mut used = Vec::new();
        for f in 0..12u64 {
            m.complete(f.saturating_sub(lag));
            let mut ids = BTreeSet::new();
            for _ in 0..3 {
                let p = m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
                // Never in a chunk whose serial has not completed.
                let chunk = m.core.chunks[p.chunk as usize];
                assert!(
                    chunk.serial <= m.completed,
                    "frame {f}: chunk {p:?} still in use"
                );
                ids.insert(p.chunk);
            }
            assert_eq!(m.submit(), f + 1);
            m.end_frame();
            used.push(ids);
        }
        (m, used)
    }

    #[test]
    fn ring_wraps_after_retire() {
        // As the design states the clock: serial f − 1 completes at the start of frame f.
        // Frame f − 2's chunk is then free, so two chunks carry the loop.
        let (m, used) = wrap(1);
        let seen: BTreeSet<u32> = used[..2].iter().flatten().copied().collect();
        for (f, ids) in used.iter().enumerate().skip(2) {
            assert!(ids.is_subset(&seen), "frame {f} made a chunk: {ids:?}");
        }
        let stats = m.core.stats();
        assert_eq!((stats.grows, stats.pooled_chunks), (2, 2));
        assert_eq!(stats.pooled_bytes, 8 * MIB);

        // With frames f − 1 and f − 2 both still on the GPU at frame f (the design's
        // "two frames in flight" and its numbers): three chunks, none made after frame 4.
        let (m, used) = wrap(2);
        let seen: BTreeSet<u32> = used[..=4].iter().flatten().copied().collect();
        for (f, ids) in used.iter().enumerate().skip(5) {
            assert!(ids.is_subset(&seen), "frame {f} made a chunk: {ids:?}");
        }
        let stats = m.core.stats();
        assert_eq!((stats.grows, stats.pooled_chunks), (3, 3));
        assert_eq!(stats.pooled_bytes, 12 * MIB);
    }

    #[test]
    fn ring_grows_when_full_and_reports() {
        let mut m = Model::new(8 * MIB);
        // 2 MiB slices pack two to a chunk: the third grows the second chunk.
        for _ in 0..3 {
            m.core.alloc(2 * MIB, 4, SliceKind::Device).unwrap();
        }
        let stats = m.core.stats();
        assert_eq!((stats.pooled_chunks, stats.grows), (2, 2));
        assert_eq!(
            m.core.take_events(),
            vec![
                StagingEvent::Grew {
                    frame: 0,
                    chunk_bytes: 4 * MIB,
                    capacity_bytes: 4 * MIB
                },
                StagingEvent::Grew {
                    frame: 0,
                    chunk_bytes: 4 * MIB,
                    capacity_bytes: 8 * MIB
                },
            ]
        );
        // Past the cap: still placed, in an over-cap chunk, and reported.
        let p = m.core.alloc(3 * MIB, 4, SliceKind::Device).unwrap();
        assert_eq!(p.created, Some((ChunkClass::OverCap, 4 * MIB)));
        let stats = m.core.stats();
        assert_eq!(stats.over_cap, 1);
        assert_eq!(stats.peak_bytes, 12 * MIB);
        assert_eq!(
            m.core.take_events(),
            vec![StagingEvent::OverCap {
                frame: 0,
                bytes: 3 * MIB,
                capacity_bytes: 12 * MIB,
                cap_bytes: 8 * MIB
            }]
        );
        // Over 4 MiB: a dedicated chunk of its own, here over the cap too.
        let p = m.core.alloc(9 * MIB, 4, SliceKind::Device).unwrap();
        assert_eq!(p.offset, 0);
        assert_eq!(p.created, Some((ChunkClass::OverCap, 9 * MIB)));
        assert_eq!(m.core.stats().over_cap, 2);
        let odd = m.core.alloc(5 * MIB + 3, 4, SliceKind::Device).unwrap();
        assert_eq!(
            m.core.chunks[odd.chunk as usize].size,
            round_up(5 * MIB + 4, 64 << 10)
        );
        // Retiring everything destroys what is past the cap and keeps the pool.
        let serial = m.submit();
        m.end_frame();
        let destroyed = m.complete(serial);
        assert_eq!(destroyed.len(), 3);
        let stats = m.core.stats();
        assert_eq!(stats.pooled_bytes + stats.dedicated_bytes, 8 * MIB);
        assert_eq!(stats.in_flight_bytes, 0);
    }

    /// xorshift64*.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
    }

    /// What the reference model knows of one chunk generation.
    #[derive(Default)]
    struct Epoch {
        ranges: Vec<(u64, u64)>,
        pinned: bool,
        closed_at: Option<u64>,
        /// The serial that must complete before reuse.
        required: Option<u64>,
        mapped: bool,
        lost: bool,
    }

    #[test]
    fn staging_alloc_and_retire_hold_their_invariants() {
        const ALIGNS: [u64; 7] = [1, 4, 8, 16, 256, 512, 4096];
        for seed in 0..2000u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let cap = (1 + rng.below(12)) * 4 * MIB;
            let mut core = StagingCore::new(cap);
            let (mut submitted, mut completed) = (0u64, 0u64);
            let mut epochs: HashMap<(u32, u32), Epoch> = HashMap::new();
            let mut maps: Vec<(u32, u32)> = Vec::new();
            let ops = 1 + rng.below(200);
            for op in 0..ops {
                let at = format!("seed {seed} op {op}");
                match rng.below(8) {
                    0..=2 => {
                        // Log-uniform from 1 B to 6 MiB.
                        let bits = rng.below(23);
                        let bytes = (1u64 << bits) + rng.below(1 << bits);
                        let bytes = bytes.min(6 * MIB);
                        let align = ALIGNS[rng.below(7) as usize];
                        let kind = [SliceKind::Device, SliceKind::InStream, SliceKind::Texture]
                            [rng.below(3) as usize];
                        let p = core.alloc(bytes, align, kind).unwrap();
                        let chunk = core.chunks[p.chunk as usize];
                        // (c) aligned and inside the chunk.
                        let want = match kind {
                            SliceKind::Texture => align.max(512),
                            _ => align.max(8),
                        };
                        assert!(p.offset.is_multiple_of(want), "{at}: offset {p:?}");
                        let end = p.offset + round_up(bytes, 4);
                        assert!(end <= chunk.size, "{at}: {p:?} past {}", chunk.size);
                        // (e) pooled growth stays within the cap.
                        if let Some((ChunkClass::Pooled, _)) = p.created {
                            assert!(core.live_bytes() <= cap, "{at}: grew past the cap");
                        }
                        let epoch = epochs.entry((p.chunk, p.generation)).or_default();
                        // (b) a new epoch of a chunk: the old one fully retired (checked at
                        // retire below); here, the epoch is not closed yet.
                        assert!(epoch.closed_at.is_none(), "{at}: placed in a closed chunk");
                        // (a) no overlap with a live slice.
                        for &(s, e) in &epoch.ranges {
                            assert!(end <= s || p.offset >= e, "{at}: overlap {p:?}");
                        }
                        epoch.ranges.push((p.offset, end));
                        epoch.pinned |= kind != SliceKind::Device;
                    }
                    3 => {
                        core.begin_submit();
                        submitted += 1;
                        for id in core.end_submit(submitted) {
                            maps.push((id, core.chunks[id as usize].generation));
                        }
                        for epoch in epochs.values_mut().filter(|e| e.closed_at.is_none()) {
                            epoch.closed_at = Some(submitted);
                            if !epoch.pinned {
                                epoch.required = Some(submitted);
                            }
                        }
                        // (g) pinned chunks have no serial before the frame's end.
                        for (&(id, generation), epoch) in &epochs {
                            let chunk = core.chunks[id as usize];
                            if epoch.pinned
                                && epoch.required.is_none()
                                && chunk.generation == generation
                            {
                                assert_eq!(chunk.serial, 0, "{at}: pinned chunk {id} tagged");
                            }
                        }
                    }
                    4 => {
                        let end = core.end_frame(submitted);
                        for id in end.map {
                            maps.push((id, core.chunks[id as usize].generation));
                        }
                        for epoch in epochs.values_mut() {
                            if epoch.pinned && epoch.closed_at.is_some() && epoch.required.is_none()
                            {
                                epoch.required = Some(submitted);
                            }
                        }
                        if let Some(id) = end.trimmed {
                            check_gone(&epochs, &core, id, completed, &at);
                        }
                    }
                    5 => {
                        completed = completed.max(completed + rng.below(submitted - completed + 1))
                    }
                    6 if !maps.is_empty() => {
                        let (id, generation) =
                            maps.swap_remove(rng.below(maps.len() as u64) as usize);
                        let ok = rng.below(100) != 0;
                        core.mapped(id, ok);
                        let epoch = epochs.entry((id, generation)).or_default();
                        if ok {
                            epoch.mapped = true;
                        } else {
                            epoch.lost = true;
                        }
                    }
                    6 => {
                        let before: Vec<u32> = core.chunks.iter().map(|c| c.generation).collect();
                        let trimmed = core.trim();
                        for id in trimmed {
                            assert_eq!(
                                before[id as usize] + 1,
                                core.chunks[id as usize].generation
                            );
                            check_gone(&epochs, &core, id, completed, &at);
                        }
                    }
                    _ => {
                        let before: Vec<u32> = core.chunks.iter().map(|c| c.generation).collect();
                        core.retire(completed);
                        // (b), (f): every chunk whose epoch ended had its serial complete and
                        // its mapping back (or lost).
                        for (id, &generation) in before.iter().enumerate() {
                            if core.chunks[id].generation != generation {
                                let epoch = &epochs[&(id as u32, generation)];
                                let required = epoch.required.expect("ended without a serial");
                                assert!(required <= completed, "{at}: chunk {id} reused early");
                                assert!(epoch.mapped || epoch.lost, "{at}: chunk {id} unmapped");
                            }
                        }
                    }
                }
                // (d) the byte totals match the live chunks.
                let live = |class: ChunkClass| -> u64 {
                    core.chunks
                        .iter()
                        .filter(|c| c.state != ChunkState::Dead && c.class == class)
                        .map(|c| c.size)
                        .sum()
                };
                let stats = core.stats();
                assert_eq!(stats.pooled_bytes, live(ChunkClass::Pooled), "{at}");
                assert_eq!(
                    stats.dedicated_bytes,
                    live(ChunkClass::Dedicated) + live(ChunkClass::OverCap),
                    "{at}"
                );
            }
        }
    }

    /// (f) a trimmed chunk held no live or in-flight slice.
    fn check_gone(
        epochs: &HashMap<(u32, u32), Epoch>,
        core: &StagingCore,
        id: u32,
        completed: u64,
        at: &str,
    ) {
        let generation = core.chunks[id as usize].generation;
        for ((chunk, g), epoch) in epochs {
            if *chunk == id && *g < generation && !epoch.ranges.is_empty() {
                let required = epoch.required.expect("trimmed without a serial");
                assert!(required <= completed, "{at}: trimmed chunk {id} in use");
            }
        }
        assert_eq!(core.chunks[id as usize].state, ChunkState::Dead, "{at}");
    }

    #[test]
    fn slices_are_aligned_and_padded() {
        let mut core = StagingCore::new(64 * MIB);
        for align in [1, 2, 4, 8, 16, 64, 256, 512, 4096] {
            core.alloc(3, 1, SliceKind::Device).unwrap();
            let p = core.alloc(13, align, SliceKind::Device).unwrap();
            assert!(
                p.offset.is_multiple_of(align.max(8)),
                "align {align}: {p:?}"
            );
            let p = core.alloc(10, align, SliceKind::Texture).unwrap();
            assert!(p.offset.is_multiple_of(512), "texture: {p:?}");
        }
        let slice = StagingSlice {
            chunk: 0,
            generation: 0,
            offset: 0,
            size: 13,
            frame: 0,
        };
        assert_eq!((slice.size(), slice.copy_size()), (13, 16));
        let layout =
            TexelLayout::new(Format::Rgba8Unorm, [37, 19, 1], &[0; 37 * 4 * 19], None).unwrap();
        assert!(layout.pitch.is_multiple_of(256) && layout.pitch >= 37 * 4);
        assert_eq!(layout.size, u64::from(layout.pitch) * 19);
        assert_eq!(
            core.alloc(4, 3, SliceKind::Device),
            Err(AllocError::Align(3))
        );
        assert_eq!(
            core.alloc(4, 8192, SliceKind::Device),
            Err(AllocError::Align(8192))
        );
        assert_eq!(core.alloc(0, 4, SliceKind::Device), Err(AllocError::Empty));
    }

    #[test]
    fn pinned_chunks_wait_for_the_frame_end() {
        let mut core = StagingCore::new(64 * MIB);
        let a = core.alloc(3 * MIB, 4, SliceKind::Device).unwrap();
        // Too big for A's room: B.
        let b = core.alloc(2 * MIB, 4, SliceKind::InStream).unwrap();
        assert_ne!(a.chunk, b.chunk);
        core.begin_submit();
        assert_eq!(core.end_submit(1), vec![a.chunk]);
        assert_eq!(core.chunks[a.chunk as usize].serial, 1);
        assert_eq!(core.chunks[b.chunk as usize].serial, 0);
        core.begin_submit();
        assert!(core.end_submit(2).is_empty());
        assert_eq!(core.chunks[b.chunk as usize].serial, 0);
        let end = core.end_frame(2);
        assert_eq!(end.map, vec![b.chunk]);
        assert_eq!(core.chunks[b.chunk as usize].serial, 2);
    }

    #[test]
    fn idle_chunks_trim_after_300_frames() {
        let mut m = Model::new(64 * MIB);
        for _ in 0..5 {
            m.core.alloc(3 * MIB, 4, SliceKind::Device).unwrap();
        }
        let serial = m.submit();
        m.end_frame();
        m.complete(serial);
        assert_eq!(m.core.stats().pooled_chunks, 5);
        let burst = 0u64;
        let mut trimmed_at = Vec::new();
        for _ in 0..400 {
            m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
            let serial = m.submit();
            let frame = m.core.frame();
            if m.end_frame().trimmed.is_some() {
                trimmed_at.push(frame);
            }
            m.complete(serial);
        }
        assert_eq!(trimmed_at.len(), 4, "{trimmed_at:?}");
        assert!(trimmed_at[0] >= burst + 300, "{trimmed_at:?}");
        assert_eq!(
            trimmed_at,
            (0..4).map(|k| trimmed_at[0] + k).collect::<Vec<_>>()
        );
        let stats = m.core.stats();
        assert_eq!((stats.trims, stats.pooled_chunks), (4, 1));
        let events = m.core.take_events();
        let trims = events
            .iter()
            .filter(|e| matches!(e, StagingEvent::Trimmed { .. }))
            .count();
        assert_eq!(trims, 4);

        // trim() frees every free chunk at once and leaves one in flight.
        let mut m = Model::new(64 * MIB);
        for _ in 0..4 {
            m.core.alloc(3 * MIB, 4, SliceKind::Device).unwrap();
        }
        let serial = m.submit();
        m.end_frame();
        m.complete(serial);
        m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
        m.submit();
        assert_eq!(m.core.trim().len(), 3);
        let stats = m.core.stats();
        assert_eq!(stats.pooled_chunks, 1);
        assert_eq!(stats.in_flight_bytes, 4 * MIB);
    }

    #[test]
    fn lost_mappings_drop_the_chunk() {
        let mut m = Model::new(64 * MIB);
        let a = m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
        let serial = m.submit();
        m.end_frame();
        m.to_map.clear();
        m.core.mapped(a.chunk, false);
        m.completed = serial;
        assert_eq!(m.core.retire(serial), vec![a.chunk]);
        let stats = m.core.stats();
        assert_eq!((stats.lost, stats.pooled_chunks), (1, 0));
        let b = m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
        assert!(b.created.is_some(), "the next allocation grows");
        assert_ne!(b.generation, a.generation, "the lost chunk is never reused");
    }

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
