//! The readback ring's backend-neutral half (RHI-22, moved here by RHI-10d): the chunk model
//! ([`ReadbackCore`]: placement, the serial rule, in-stream copies still owed, retire, trim and
//! stats), the wakers of reads polled as futures ([`Wakers`]), and the checks and layout of a
//! texture read ([`TextureRead`]).
//!
//! Each backend glues it to its own memory: `euc_rhi`'s ring to `wgpu` buffers mapped with
//! `map_async` and unmapped again before they are written, `euc_rhi_vulkan`'s to chunks of
//! readback memory mapped once for their life, where "mapping" a chunk is seeing its serial
//! complete ([`ReadbackCore::land`]) and unmapping it is nothing. Both therefore share one rule:
//! a read's bytes are given out only once the submit that wrote them has completed, and a chunk
//! is written again only once every read of it has been taken or dropped. Not used outside the
//! RHI's backends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::task::Waker;

use crate::readback::{ReadbackStats, READBACK_CHUNK_BYTES, READBACK_TRIM_FRAMES};
use crate::types::{Format, TextureDesc, TextureDimension, TextureUsage};
use crate::validation::{RhiValidationError, ValidationKind};
use crate::{RhiError, TextureData};

/// Offset alignment of every slice: a texture copy's buffer offset is legal at any of them.
pub const READBACK_ALIGN: u64 = 256;
/// Dedicated chunks are rounded up to this.
const DEDICATED_ROUND: u64 = 64 << 10;

/// An in-stream read's serial before its list is submitted.
pub const READ_UNSUBMITTED: u64 = 0;
/// An in-stream read's serial once its list was dropped or refused unsubmitted.
pub const READ_ABANDONED: u64 = u64::MAX;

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
pub struct Wakers {
    next: AtomicU64,
    /// Read key to (chunk, waker); an in-place read's chunk is [`IN_PLACE`].
    slots: Mutex<HashMap<u64, (u32, Waker)>>,
}

/// The chunk an in-place read registers under: woken by its key, not by a chunk.
pub const IN_PLACE: u32 = u32::MAX;

impl Wakers {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, (u32, Waker)>> {
        self.slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A fresh key for a read.
    pub fn key(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Stores `waker` for the read `key`; the newest waker wins.
    pub fn register(&self, key: u64, chunk: u32, waker: &Waker) {
        let mut slots = self.lock();
        if slots.get(&key).is_some_and(|(_, old)| old.will_wake(waker)) {
            return;
        }
        let old = slots.insert(key, (chunk, waker.clone()));
        // A waker may own the last hold on a task that holds another read, whose drop comes back
        // here: no waker is dropped under the lock.
        drop(slots);
        drop(old);
    }

    pub fn remove(&self, key: u64) {
        let gone = self.lock().remove(&key);
        drop(gone);
    }

    /// Wakes the reads waiting on `chunk`.
    pub fn wake_chunk(&self, chunk: u32) {
        let woken: Vec<Waker> = self
            .lock()
            .values()
            .filter(|(c, _)| *c == chunk)
            .map(|(_, w)| w.clone())
            .collect();
        woken.into_iter().for_each(Waker::wake);
    }

    /// Wakes the read `key`.
    pub fn wake_key(&self, key: u64) {
        let waker = self.lock().get(&key).map(|(_, w)| w.clone());
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Wakes every read once (a device loss). The lock is taken, not tried: it is held only to
    /// insert, remove or collect, never across a driver call, so a loss reported from any call
    /// can wait for it, and a tried lock would lose the wake.
    pub fn wake_all(&self) {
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
pub enum ChunkClass {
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
pub enum MapState {
    /// Unmapped: copies may write it.
    Idle,
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub chunk: u32,
    pub generation: u32,
    pub offset: u64,
    /// The size of the chunk this allocation created, when it did.
    pub created: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FrameEnd {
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
/// glue in a backend's ring applies what it returns (create, map, unmap, destroy). No call
/// waits: a serial that has not completed leaves the state as it is.
#[derive(Default)]
pub struct ReadbackCore {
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
        Self::default()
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

    /// [`Self::begin_submit`] for a submit that carries no device-path copies (a native
    /// backend's queue of another family, RHI-10d): closes only the chunks in-stream slices went
    /// to, so a device-path chunk is never tagged by a submit that does not write it.
    pub fn begin_submit_in_stream(&mut self) {
        self.pin_bump = None;
        let Self {
            chunks,
            open,
            closing,
            ..
        } = self;
        open.retain(|&id| {
            let chunk = &mut chunks[id as usize];
            if chunk.pinned {
                chunk.state = ChunkState::Closing;
                closing.push(id);
            }
            !chunk.pinned
        });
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

    /// Moves every closed chunk with no unsubmitted copy in flight at `serial`, and adds it to
    /// `map`.
    pub fn map_settled(&mut self, serial: u64, map: &mut Vec<u32>) {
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
    pub fn end_frame_owned(&mut self, submitted: u64) -> FrameEnd {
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

    /// For a backend whose chunks stay mapped (RHI-10d): fills `landed` (cleared first) with the
    /// in-flight chunks whose serial is `<= completed` and that [`Self::mapped`] has not been told
    /// of. The caller makes their bytes visible to the CPU, then tells it.
    pub fn land(&self, completed: u64, landed: &mut Vec<u32>) {
        landed.clear();
        landed.extend(self.in_flight.iter().copied().filter(|&id| {
            let chunk = &self.chunks[id as usize];
            chunk.map == MapState::Pending && chunk.serial <= completed
        }));
    }

    /// Where the chunk's mapping is and the serial it waits for (0 until a submit or frame end
    /// has tagged it), or `None` for a stale generation.
    pub fn state(&self, id: u32, generation: u32) -> Option<(MapState, u64)> {
        self.chunks
            .get(id as usize)
            .filter(|c| c.generation == generation)
            .map(|c| (c.map, c.serial))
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

// ---------- Texture reads ----------

fn validation(message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

/// Refuses a read of `size` bytes at `offset` that is empty, off 4 bytes, or outside a
/// `len`-byte buffer. Checked (RHI-27): a range whose end overflows is refused, never wrapped.
pub fn check_buffer_read(offset: u64, size: u64, len: u64) -> Result<(), RhiError> {
    if !offset.is_multiple_of(4)
        || !size.is_multiple_of(4)
        || size == 0
        || offset.checked_add(size).is_none_or(|end| end > len)
    {
        return Err(validation(format!(
            "readback of {size} bytes at {offset} from a {len}-byte buffer (4-byte aligned)"
        )));
    }
    Ok(())
}

/// One mip and layer of a texture on its way to the CPU: its size, and its rows in the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRead {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// Bytes per row in the copy (a multiple of 256), and of texels in each row.
    pub padded: u32,
    pub unpadded: u32,
}

impl TextureRead {
    /// Checks a read of `mip` and `layer` of a texture of `desc` and lays its rows out.
    pub fn new(desc: &TextureDesc, mip: u32, layer: u32) -> Result<Self, RhiError> {
        if !desc.usage.contains(TextureUsage::COPY_SRC) {
            return Err(validation(format!(
                "{} cannot be read back without COPY_SRC",
                desc.label
            )));
        }
        if desc.samples > 1 {
            return Err(validation(format!(
                "{} is multisampled; resolve it to read it back",
                desc.label
            )));
        }
        if desc.format == Format::Depth24PlusStencil8 {
            return Err(RhiError::Unsupported("reading back Depth24PlusStencil8"));
        }
        if desc.format.is_compressed() {
            return Err(RhiError::Unsupported("reading back compressed textures"));
        }
        if mip >= u32::from(desc.mip_levels.max(1)) {
            return Err(validation(format!("{} has no mip {mip}", desc.label)));
        }
        let layers = match desc.dimension {
            TextureDimension::D3 => (desc.extent[2] >> mip).max(1),
            _ => u32::from(desc.array_layers.max(1)),
        };
        if layer >= layers {
            return Err(validation(format!("{} has no layer {layer}", desc.label)));
        }
        let [width, height] = desc.mip_extent(mip);
        let unpadded = width * desc.format.block_bytes();
        Ok(Self {
            width,
            height,
            format: desc.format,
            padded: unpadded.next_multiple_of(READBACK_ALIGN as u32),
            unpadded,
        })
    }

    /// Bytes the copy takes.
    pub fn size(&self) -> u64 {
        u64::from(self.padded) * u64::from(self.height)
    }

    /// The copy's rows, packed tightly.
    pub fn pack(&self, mapped: &[u8]) -> TextureData {
        let mut bytes = Vec::with_capacity(self.unpadded as usize * self.height as usize);
        for row in 0..self.height as usize {
            let start = row * self.padded as usize;
            bytes.extend_from_slice(&mapped[start..start + self.unpadded as usize]);
        }
        TextureData {
            width: self.width,
            height: self.height,
            format: self.format,
            bytes,
        }
    }
}

#[cfg(test)]
impl ReadbackCore {
    /// [`ReadbackCore::retire`] into a new list, for the tests.
    pub fn retire_list(&mut self, completed: u64) -> Vec<u32> {
        let mut destroyed = Vec::new();
        self.retire(completed, &mut destroyed);
        destroyed
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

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
    fn a_submit_without_device_path_copies_leaves_their_chunk_open() {
        let mut core = ReadbackCore::new();
        let device_path = core.alloc(64, false);
        let in_stream = core.alloc(64, true);
        core.begin_submit_in_stream();
        core.settle(in_stream.chunk, in_stream.generation);
        let mut map = Vec::new();
        core.end_submit(1, &mut map);
        assert_eq!(map, [in_stream.chunk]);
        assert_eq!(
            core.state(device_path.chunk, device_path.generation),
            Some((MapState::Idle, 0)),
            "not tagged by a submit that does not write it"
        );
        // Its chunk still takes reads, and the submit that carries the copies tags it.
        assert_eq!(core.alloc(64, false).chunk, device_path.chunk);
        assert_eq!(submit(&mut core, 2), [device_path.chunk]);
    }

    #[test]
    fn chunks_land_once_their_serial_completes() {
        let mut core = ReadbackCore::new();
        let first = core.alloc(64, false);
        submit(&mut core, 1);
        let second = core.alloc(64, false);
        submit(&mut core, 2);
        let mut landed = vec![99];
        core.land(0, &mut landed);
        assert!(landed.is_empty(), "nothing has completed");
        core.land(1, &mut landed);
        assert_eq!(landed, [first.chunk]);
        assert!(!core.mapped(first.chunk, true));
        core.land(2, &mut landed);
        assert_eq!(landed, [second.chunk], "a landed chunk is told once");
        assert_eq!(
            core.state(first.chunk, first.generation),
            Some((MapState::Ready, 1))
        );
        assert_eq!(core.state(first.chunk, first.generation + 1), None);
    }

    #[test]
    fn texture_reads_pad_rows_and_pack_them() {
        let desc = TextureDesc::d2("t", 3, 2, Format::Rgba8Unorm, TextureUsage::COPY_SRC);
        let read = TextureRead::new(&desc, 0, 0).unwrap();
        assert_eq!((read.unpadded, read.padded, read.size()), (12, 256, 512));
        let mut mapped = vec![0xee; 512];
        mapped[..12].fill(1);
        mapped[256..268].fill(2);
        assert_eq!(read.pack(&mapped).bytes, [[1; 12], [2; 12]].concat());
        assert!(TextureRead::new(&desc, 1, 0).is_err(), "no such mip");
        assert!(TextureRead::new(&desc, 0, 1).is_err(), "no such layer");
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
