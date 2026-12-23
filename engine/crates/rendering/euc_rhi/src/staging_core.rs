//! The upload staging ring's backend-neutral half (RHI-06, moved here by RHI-10c): the chunk
//! model ([`StagingCore`]: placement, the serial rule, pinning, retire, trim, stats and events),
//! texture slice layouts ([`TexelLayout`]) and the checks every upload into a texture makes
//! ([`check_texture_upload`]), and the fill rules (a fill runs into per-thread scratch, and a
//! submit from inside one is refused).
//!
//! Each backend glues it to its own memory: `euc_rhi`'s [`crate::StagingRing`] to `wgpu`
//! buffers mapped with `map_async` (or CPU arenas written through), `euc_rhi_vulkan`'s ring to
//! chunks of upload memory mapped once for their life. Both therefore share one serial rule: a
//! chunk goes back to the free list only when the serial of the submit that last read it has
//! completed and it is writable again. Not used outside the RHI's backends.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::command::TextureRegion;
use crate::staging::{
    StagingBacking, StagingEvent, StagingSlice, StagingStats, StagingTextureSlice,
    STAGING_CHUNK_BYTES, STAGING_MIN_ALIGN, STAGING_TEXTURE_ALIGN, STAGING_TRIM_FRAMES,
};
use crate::types::{Format, TextureDesc, TextureDimension, TextureUsage};
use crate::validation::{RhiValidationError, ValidationKind};
use crate::RhiError;

/// Dedicated chunks are rounded up to this.
const DEDICATED_ROUND: u64 = 64 << 10;
/// Largest alignment a slice may ask for.
pub const MAX_ALIGN: u64 = 4096;
/// Most events kept for `take_events`.
const MAX_EVENTS: usize = 64;
/// Row pitch of texture slices: `wgpu`'s copy row alignment, which every Vulkan, D3D12 and
/// Metal texel block size divides.
pub const ROW_PITCH: u32 = 256;

/// A slice handle for a backend's ring: chunk `chunk` of generation `generation`, `size` bytes
/// at `offset`, made in ring frame `frame`.
pub fn slice(chunk: u32, generation: u32, offset: u64, size: u64, frame: u64) -> StagingSlice {
    StagingSlice::from_parts(chunk, generation, offset, size, frame)
}

/// The chunk and generation a slice names, for its ring's validity check.
pub fn slice_chunk(slice: &StagingSlice) -> (u32, u32) {
    slice.parts()
}

/// `value` rounded up to a multiple of `to`, saturating at `u64::MAX` (RHI-28): a size near
/// the top can then only fail as too large, never wrap to a small one.
pub fn round_up(value: u64, to: u64) -> u64 {
    value.checked_next_multiple_of(to).unwrap_or(u64::MAX)
}

pub(crate) fn validation(message: impl Into<String>) -> RhiError {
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
pub fn take_scratch(bytes: usize) -> Vec<u8> {
    let mut scratch = SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if scratch.len() < bytes {
        scratch.resize(bytes, 0);
    }
    scratch
}

/// Gives the scratch back, unless one large fill grew it past a chunk: that one is freed.
pub fn return_scratch(scratch: Vec<u8>) {
    if scratch.capacity() <= STAGING_CHUNK_BYTES as usize {
        SCRATCH.with(|s| *s.borrow_mut() = scratch);
    }
}

/// True inside a staging fill closure on this thread.
pub fn inside_fill() -> bool {
    IN_FILL.with(Cell::get) > 0
}

/// Marks this thread as inside a fill while alive (a submit from a fill is refused).
pub struct FillGuard;

impl FillGuard {
    pub fn enter() -> Self {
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
pub struct WriterGuard<'a>(pub &'a AtomicU32);

impl Drop for WriterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

// ---------- The CPU model ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkClass {
    Pooled,
    Dedicated,
    OverCap,
    // Held: reserved for RHI-21 (chunks that stay mapped across an async read).
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceKind {
    /// Copied by the ring's pending upload list in the next submit.
    Device,
    /// Copied by an encoder in the stream; pins its chunk to the frame's end.
    InStream,
    /// An in-stream texture slice, on a 512-byte offset.
    Texture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlicePlacement {
    pub chunk: u32,
    pub generation: u32,
    pub offset: u64,
    /// The chunk this allocation created, when it did.
    pub created: Option<(ChunkClass, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocError {
    Empty,
    Align(u64),
}

impl AllocError {
    pub fn into_rhi(self) -> RhiError {
        match self {
            AllocError::Empty => validation("staging allocation of 0 bytes"),
            AllocError::Align(align) => validation(format!(
                "staging alignment {align} is not a power of two up to {MAX_ALIGN}"
            )),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FrameEnd {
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

/// The ring's bookkeeping without a GPU API: placement, chunk life, retire, trim and stats. The
/// backend glue (`euc_rhi`'s [`crate::StagingRing`] on `wgpu`, `euc_rhi_vulkan`'s ring) applies
/// what it returns (create, unmap, write through, map, destroy).
pub struct StagingCore {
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

    pub fn with_backing(mut self, backing: StagingBacking) -> Self {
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
    ) -> Result<SlicePlacement, AllocError> {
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
        Ok(SlicePlacement {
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

    /// Closes every open chunk ahead of a submit; `closed` (cleared first) gets them. The
    /// lists keep their memory, so a steady submit allocates nothing (REND-56).
    pub fn begin_submit(&mut self, closed: &mut Vec<u32>) {
        self.bump = None;
        for &id in &self.open {
            self.chunks[id as usize].state = ChunkState::Closing;
        }
        self.closing.extend_from_slice(&self.open);
        closed.clear();
        closed.extend_from_slice(&self.open);
        self.open.clear();
    }

    /// Tags the closed chunks with the submit's serial. Returns the unpinned ones, to map now;
    /// pinned chunks wait for `end_frame`.
    ///
    /// `map` is cleared first and filled, as [`Self::begin_submit`]'s list is (REND-56).
    pub fn end_submit(&mut self, serial: u64, map: &mut Vec<u32>) {
        map.clear();
        for index in 0..self.closing.len() {
            let id = self.closing[index];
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
        self.closing.clear();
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
    /// back to the free list, the rest are destroyed (and listed in `destroyed`, which is cleared first and kept by the caller, so a steady
    /// frame's retiring allocates nothing: REND-56). A lost mapping destroys
    /// the chunk once its serial completes. This is the only path back to the free list.
    pub fn retire(&mut self, completed: u64, destroyed: &mut Vec<u32>) {
        self.retired_at = self.retired_at.max(completed);
        destroyed.clear();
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
        for &id in destroyed.iter() {
            self.destroy(id);
        }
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
            direct_writes: 0,
        }
    }

    pub fn take_events(&mut self) -> Vec<StagingEvent> {
        self.events.drain(..).collect()
    }
}

// ---------- Texture layouts and checks ----------

/// One texture region's texels in the ring: whole block rows at a 256-byte pitch.
pub struct TexelLayout {
    pub format: Format,
    pub extent: [u32; 3],
    /// Bytes of one row of blocks.
    pub row: u32,
    pub src_pitch: u32,
    pub pitch: u32,
    /// Block rows per image.
    pub rows: u32,
    pub depth: u32,
    pub size: u64,
}

impl TexelLayout {
    pub fn new(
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

    pub fn slice(&self, slice: StagingSlice) -> StagingTextureSlice {
        StagingTextureSlice::from_layout(slice, self.format, self.extent, self.pitch, self.rows)
    }
}

/// The checks every upload into `desc` makes before anything is staged: `COPY_DST`, not
/// multisampled, the mip, the region inside it, whole blocks (except at the mip's edge), and a
/// format buffer copies can write.
pub fn check_texture_upload(desc: &TextureDesc, region: &TextureRegion) -> Result<(), RhiError> {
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
    check_texture_region(desc, region, "upload into")
}

/// The checks of every copy to or from `region` of a `desc` texture (`what` says which): the
/// mip, the region inside it, and whole blocks except at the mip's edge.
pub fn check_texture_region(
    desc: &TextureDesc,
    region: &TextureRegion,
    what: &str,
) -> Result<(), RhiError> {
    let label = &desc.label;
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
        return Err(validation(format!("{what} {label} has a zero extent")));
    }
    // Compressed mips are copied in whole blocks: a 2×2 BC mip takes a 4×4 copy.
    let (pw, ph) = (mw.div_ceil(bw) * bw, mh.div_ceil(bh) * bh);
    // Checked: an origin or extent near `u32::MAX` is refused, not wrapped past the test.
    let outside =
        |origin: u32, len: u32, edge: u32| origin.checked_add(len).is_none_or(|end| end > edge);
    if outside(x, w, pw) || outside(y, h, ph) || outside(z, d, md) {
        return Err(validation(format!(
            "{what} {label} of {w}x{h}x{d} at ({x}, {y}, {z}) overruns mip {} ({mw}x{mh}x{md})",
            region.mip
        )));
    }
    let whole = |origin: u32, len: u32, block: u32, edge: u32| {
        origin.is_multiple_of(block) && (len.is_multiple_of(block) || origin + len == edge)
    };
    if !whole(x, w, bw, mw) || !whole(y, h, bh, mh) {
        return Err(validation(format!(
            "{what} {label} is not whole {bw}x{bh} blocks"
        )));
    }
    Ok(())
}

#[cfg(test)]
impl StagingCore {
    /// [`StagingCore::begin_submit`] into a new list, for the tests.
    pub(crate) fn begin_submit_list(&mut self) -> Vec<u32> {
        let mut closed = Vec::new();
        self.begin_submit(&mut closed);
        closed
    }

    /// [`StagingCore::end_submit`] into a new list, for the tests.
    pub(crate) fn end_submit_list(&mut self, serial: u64) -> Vec<u32> {
        let mut map = Vec::new();
        self.end_submit(serial, &mut map);
        map
    }

    /// [`StagingCore::retire`] into a new list, for the tests.
    pub(crate) fn retire_list(&mut self, completed: u64) -> Vec<u32> {
        let mut destroyed = Vec::new();
        self.retire(completed, &mut destroyed);
        destroyed
    }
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
            self.core.begin_submit_list();
            self.submitted += 1;
            let map = self.core.end_submit_list(self.submitted);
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
            self.core.retire_list(self.completed)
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
                        core.begin_submit_list();
                        submitted += 1;
                        for id in core.end_submit_list(submitted) {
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
                        core.retire_list(completed);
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
        let slice = StagingSlice::from_parts(0, 0, 0, 13, 0);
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
        core.begin_submit_list();
        assert_eq!(core.end_submit_list(1), vec![a.chunk]);
        assert_eq!(core.chunks[a.chunk as usize].serial, 1);
        assert_eq!(core.chunks[b.chunk as usize].serial, 0);
        core.begin_submit_list();
        assert!(core.end_submit_list(2).is_empty());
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
        assert_eq!(m.core.retire_list(serial), vec![a.chunk]);
        let stats = m.core.stats();
        assert_eq!((stats.lost, stats.pooled_chunks), (1, 0));
        let b = m.core.alloc(MIB, 4, SliceKind::Device).unwrap();
        assert!(b.created.is_some(), "the next allocation grows");
        assert_ne!(b.generation, a.generation, "the lost chunk is never reused");
    }
}
