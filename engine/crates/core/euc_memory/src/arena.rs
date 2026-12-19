//! Bump arenas, fixed or over reserved address space, the frame arena and over-aligned blocks.

use std::alloc::Layout;
#[cfg(debug_assertions)]
use std::cell::RefCell;
use std::cell::{Cell, UnsafeCell};
use std::mem::MaybeUninit;
use std::ptr::NonNull;

use crate::r#virtual::VirtualRange;
use crate::{MemTag, MemoryError, MemorySystem};

/// The bytes a debug build writes just past each arena allocation (MEM-14). A write past an
/// allocation's end changes them, and the arena counts it when it checks: at every reset, and
/// on [`Arena::check_canaries`]. Release builds write none.
#[cfg(debug_assertions)]
pub const CANARY: [u8; 8] = [0xCA, 0xFE, 0xD0, 0x0D, 0xCA, 0xFE, 0xD0, 0x0D];

/// `CANARY`'s length: the bytes after each allocation an arena keeps for it.
#[cfg(debug_assertions)]
pub const CANARY_BYTES: usize = CANARY.len();
#[cfg(not(debug_assertions))]
pub const CANARY_BYTES: usize = 0;

/// Debug builds' record of an arena's canaries: where each is, and how many were found
/// damaged (MEM-14).
#[cfg(debug_assertions)]
#[derive(Default)]
struct Canaries {
    /// Each canary written since the last reset, as its offset into the buffer: a pointer
    /// would dangle once the arena moved, so each check rebuilds it from the buffer's base
    /// with the buffer's provenance.
    at: RefCell<Vec<CanaryAt>>,
    damaged: Cell<u64>,
}

/// A canary's place in an arena's buffer: its offset from the buffer's start.
#[cfg(debug_assertions)]
struct CanaryAt(usize);

#[cfg(debug_assertions)]
impl Canaries {
    /// Writes a canary at `off` bytes into the buffer that starts at `base`.
    ///
    /// # Safety
    /// `base + off..base + off + CANARY_BYTES` lies in that buffer, is writable, and no live
    /// allocation covers it.
    unsafe fn write(&self, base: *mut u8, off: usize) {
        // SAFETY: the caller's contract.
        unsafe { std::ptr::copy_nonoverlapping(CANARY.as_ptr(), base.add(off), CANARY_BYTES) };
        self.at.borrow_mut().push(CanaryAt(off));
    }

    /// Damages canary `n`, as a write one byte past its value would: the tests' stand-in for
    /// an overrun, made through the buffer's own pointer so the test itself stays sound.
    #[cfg(test)]
    fn scribble(&self, base: *mut u8, n: usize) {
        // SAFETY: the offset is inside the buffer `base` starts, as `write` was given it.
        let at = unsafe { base.add(self.at.borrow()[n].0) };
        // SAFETY: canary `n` was written by `write` since the last reset, and its bytes stay
        // the arena's and unallocated until then.
        unsafe { at.write(!CANARY[0]) };
    }

    /// Counts the canaries no longer intact; with `forget`, drops the record, as at a reset.
    fn check(&self, base: *mut u8, forget: bool) -> usize {
        let mut at = self.at.borrow_mut();
        let damaged = at
            .iter()
            .filter(|canary| {
                // SAFETY: each canary was written by `write` since the last reset, and the
                // memory stays mapped and unallocated until then; it is read as bytes.
                let bytes = unsafe {
                    std::slice::from_raw_parts(base.add(canary.0).cast_const(), CANARY_BYTES)
                };
                bytes != CANARY
            })
            .count();
        self.damaged.set(self.damaged.get() + damaged as u64);
        if forget {
            at.clear();
        }
        damaged
    }
}

/// Bump allocator over a fixed heap buffer or a reserved [`VirtualRange`].
///
/// [`Arena::alloc`] takes `&self`, so many allocations can be live at once. [`Arena::reset`]
/// takes `&mut self`, so every allocation has ended before the space is reused. Values are
/// never dropped: use the arena for plain data, or drop values yourself before a reset.
///
/// [`Arena::with_reserve`] holds a fixed buffer, charged to no budget. [`Arena::virtual_backed`]
/// reserves address space once, commits pages as it fills and charges them to its tag, as frame
/// and cell arenas do; [`Arena::trim`] gives pages back (MEM-07).
///
/// A debug build keeps [`CANARY_BYTES`] after each allocation, with alignment padding, and
/// counts them in [`Arena::used_bytes`] and the high-water mark (MEM-14).
pub struct Arena {
    backing: Backing,
    high_water: Cell<usize>,
    tag: MemTag,
    #[cfg(debug_assertions)]
    canaries: Canaries,
}

/// What an [`Arena`] bumps through: one bump core for `Arena` and [`FrameArena`] (MEM-07).
enum Backing {
    Fixed {
        buf: Box<[UnsafeCell<MaybeUninit<u8>>]>,
        cursor: Cell<usize>,
    },
    Virtual(VirtualRange),
}

impl Arena {
    /// An arena over a fixed heap buffer of `reserve_bytes`, charged to no budget.
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Self, MemoryError> {
        if reserve_bytes == 0 {
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: 1,
                available: 0,
            });
        }
        Ok(Self::over(
            Backing::Fixed {
                buf: std::iter::repeat_with(|| UnsafeCell::new(MaybeUninit::uninit()))
                    .take(reserve_bytes)
                    .collect(),
                cursor: Cell::new(0),
            },
            tag,
        ))
    }

    /// An arena over `reserve` bytes of address space, committed as it fills and charged to
    /// `tag`. Running past the reservation or the tag's hard budget is an error, never an
    /// abort (MEM-07).
    pub fn virtual_backed(reserve: usize, tag: MemTag) -> Result<Self, MemoryError> {
        Ok(Self::over(
            Backing::Virtual(VirtualRange::reserve_tagged(reserve, tag)?),
            tag,
        ))
    }

    fn over(backing: Backing, tag: MemTag) -> Self {
        Self {
            backing,
            high_water: Cell::new(0),
            tag,
            #[cfg(debug_assertions)]
            canaries: Canaries::default(),
        }
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    // Each call hands out a fresh region that no other borrow covers, so `&mut T` from `&self`
    // is sound here, as in `bumpalo`.
    #[allow(clippy::mut_from_ref)]
    #[inline]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        let ptr = self.alloc_layout(Layout::new::<T>())?.cast::<T>();
        // SAFETY: `ptr` is writable, aligned for `T`, sized for it, and no other live
        // allocation covers it: the cursor only moves forward until `reset` or `trim`, which
        // need `&mut self` and so cannot run while the returned borrow of `self` is live.
        unsafe {
            ptr.as_ptr().write(value);
            Ok(&mut *ptr.as_ptr())
        }
    }

    /// Bumps the cursor past `layout` and its canary, and returns the value's place. No lock
    /// and no atomic: `Cell`s and, past the commit, the range's commit (module rule 2).
    #[inline]
    fn alloc_layout(&self, layout: Layout) -> Result<NonNull<u8>, MemoryError> {
        let (ptr, end) = match &self.backing {
            Backing::Fixed { buf, cursor } => {
                let base = buf.as_ptr() as usize;
                // Align the address, not the offset: the buffer itself is only byte-aligned.
                let offset = (base + cursor.get())
                    .checked_next_multiple_of(layout.align())
                    .map(|start| start - base);
                // A debug build keeps `CANARY_BYTES` after the value for its canary (MEM-14).
                let end = offset.and_then(|offset| {
                    offset.checked_add(layout.size().checked_add(CANARY_BYTES)?)
                });
                let (Some(offset), Some(end)) = (offset, end) else {
                    return Err(self.full(usize::MAX));
                };
                if end > buf.len() {
                    return Err(self.full(end));
                }
                cursor.set(end);
                // SAFETY: `offset <= end <= buf.len()`, so the pointer is inside `buf` or one
                // past its end (a zero-sized value in a release build), and not null. The bytes are `UnsafeCell`, so writing through a pointer derived
                // from `&self` is allowed.
                let ptr = unsafe {
                    NonNull::new_unchecked(
                        UnsafeCell::raw_get(buf.as_ptr().add(offset)).cast::<u8>(),
                    )
                };
                (ptr, end)
            }
            Backing::Virtual(range) => {
                // Room for the debug canary after the value (MEM-14).
                let padded = layout
                    .size()
                    .checked_add(CANARY_BYTES)
                    .and_then(|size| Layout::from_size_align(size, layout.align()).ok())
                    .ok_or_else(|| self.full(usize::MAX))?;
                let ptr = range.alloc(padded)?;
                (ptr, range.used())
            }
        };
        self.high_water.set(self.high_water.get().max(end));
        #[cfg(debug_assertions)]
        // SAFETY: `end - CANARY_BYTES..end` lies inside the backing, writable, past the value,
        // and the cursor has just moved past it, so no other allocation covers it.
        unsafe {
            self.canaries.write(self.base(), end - CANARY_BYTES);
        }
        Ok(ptr)
    }

    fn full(&self, needed: usize) -> MemoryError {
        MemoryError::OutOfMemory {
            tag: self.tag.name(),
            needed,
            available: self.reserved_bytes(),
        }
    }

    /// The backing's start, with its provenance, for the canaries' offsets. A whole-block
    /// (web) range's base is a placeholder until its first commit, which comes before any
    /// canary is written.
    #[cfg(debug_assertions)]
    fn base(&self) -> *mut u8 {
        match &self.backing {
            Backing::Fixed { buf, .. } => UnsafeCell::raw_get(buf.as_ptr()).cast::<u8>(),
            Backing::Virtual(range) => range.base().as_ptr(),
        }
    }

    /// Rewinds the arena. Committed pages stay committed. A debug build first checks every
    /// allocation's canary (MEM-14).
    pub fn reset(&mut self) {
        #[cfg(debug_assertions)]
        self.canaries.check(self.base(), true);
        match &mut self.backing {
            Backing::Fixed { cursor, .. } => cursor.set(0),
            Backing::Virtual(range) => range.reset(),
        }
    }

    /// Gives back committed pages above max(`keep_bytes`, [`used_bytes`](Self::used_bytes)),
    /// rounded up to a page, and releases their charge; returns the bytes given back. A fixed
    /// buffer, a whole-block (web) range and a refused decommit give back 0 (MEM-07).
    pub fn trim(&mut self, keep_bytes: usize) -> usize {
        match &mut self.backing {
            Backing::Fixed { .. } => 0,
            Backing::Virtual(range) => range.decommit_to(keep_bytes),
        }
    }

    /// Checks every live allocation's canary now and counts the damaged ones (MEM-14); the
    /// count is the number found by this check. Always 0 in release builds, which write none.
    pub fn check_canaries(&self) -> usize {
        #[cfg(debug_assertions)]
        return self.canaries.check(self.base(), false);
        #[cfg(not(debug_assertions))]
        0
    }

    /// Canaries found damaged so far: writes past an allocation's end, each counted when a
    /// reset or [`Arena::check_canaries`] saw it. Always 0 in release builds.
    pub fn guard_violations(&self) -> u64 {
        #[cfg(debug_assertions)]
        return self.canaries.damaged.get();
        #[cfg(not(debug_assertions))]
        0
    }

    /// Bytes allocated since the last reset. In a debug build each allocation also holds its
    /// [`CANARY_BYTES`] and their alignment padding, so a debug arena fills sooner than a
    /// release one.
    pub fn used_bytes(&self) -> usize {
        match &self.backing {
            Backing::Fixed { cursor, .. } => cursor.get(),
            Backing::Virtual(range) => range.used(),
        }
    }

    /// The most bytes ever in use at once, canaries included in a debug build.
    pub fn high_water_bytes(&self) -> usize {
        self.high_water.get()
    }

    /// Bytes backing the arena now: the fixed buffer, or the committed pages.
    pub fn committed_bytes(&self) -> usize {
        match &self.backing {
            Backing::Fixed { buf, .. } => buf.len(),
            Backing::Virtual(range) => range.committed(),
        }
    }

    /// The most the arena can hold: the fixed buffer, or the reserved address space.
    pub fn reserved_bytes(&self) -> usize {
        match &self.backing {
            Backing::Fixed { buf, .. } => buf.len(),
            Backing::Virtual(range) => range.reserved(),
        }
    }

    /// What a trim rounds to: the virtual range's commit step, at least a page; 1 for a fixed
    /// buffer, which trims nothing.
    fn trim_step(&self) -> usize {
        match &self.backing {
            Backing::Fixed { .. } => 1,
            Backing::Virtual(range) => range.commit_step().max(range.page_size()),
        }
    }
}

/// A zeroed heap block with a chosen alignment, charged to a tag on [`MemorySystem`]. Dropping
/// it frees the block and releases the charge. ECS chunks use it for 64-byte alignment.
pub struct AlignedBlock {
    ptr: NonNull<u8>,
    layout: Layout,
    tag: MemTag,
}

// SAFETY: the block owns its allocation outright, like a `Box<[u8]>`: no other value aliases
// `ptr`, and the allocator may free from any thread, so moving the owner to another thread is
// sound.
unsafe impl Send for AlignedBlock {}
// SAFETY: `&AlignedBlock` only reads `ptr`, `len` and `tag`; it never reads or writes the
// bytes. Writing through `as_ptr` is the caller's own `unsafe`, which must synchronise like any
// other shared raw pointer.
unsafe impl Sync for AlignedBlock {}

impl AlignedBlock {
    /// `size` zeroed bytes at an address that is a multiple of `align`. Refuses a zero size, an
    /// alignment that is not a power of two, a layout too large to describe, and a charge over
    /// `tag`'s hard budget.
    pub fn new_zeroed(size: usize, align: usize, tag: MemTag) -> Result<Self, MemoryError> {
        let layout = Layout::from_size_align(size, align)
            .ok()
            .filter(|layout| layout.size() > 0)
            .ok_or(MemoryError::BadLayout { size, align })?;
        MemorySystem::try_reserve(tag, size as u64)?;
        // SAFETY: `layout` has a non-zero size, checked above.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        let Some(ptr) = NonNull::new(ptr) else {
            MemorySystem::release(tag, size as u64);
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: size,
                available: 0,
            });
        };
        Ok(Self { ptr, layout, tag })
    }

    /// The first byte. Valid for [`len`](Self::len) bytes until the block drops.
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    pub fn len(&self) -> usize {
        self.layout.size()
    }

    /// Always false: an empty block is refused.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn align(&self) -> usize {
        self.layout.align()
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }
}

impl Drop for AlignedBlock {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `alloc_zeroed` with this `layout` and is freed only here.
        unsafe { std::alloc::dealloc(self.ptr.as_ptr(), self.layout) };
        MemorySystem::release(self.tag, self.layout.size() as u64);
    }
}

impl std::fmt::Debug for AlignedBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlignedBlock")
            .field("len", &self.len())
            .field("align", &self.align())
            .field("tag", &self.tag)
            .finish()
    }
}

/// Frames between a frame arena's automatic trims: the spec's 600 (Frame allocator), the
/// default of `mem.decommit_interval_frames` (MEM-07).
pub const TRIM_INTERVAL_FRAMES: u32 = 600;

/// Buckets in a frame arena's used-bytes histogram: one per power of two a `usize` spans.
const TRIM_BUCKETS: usize = 64;

/// Bump arena that a frame resets: an [`Arena`] plus its generation and trim state. Outstanding
/// borrows end before [`FrameArena::begin_frame`].
///
/// [`FrameArena::virtual_backed`] reserves its address space once and commits pages as the
/// frame grows, so a frame never copies or reallocates, and a reset keeps the pages committed.
/// Every [`TRIM_INTERVAL_FRAMES`] frames it gives back the pages above the 95th percentile of
/// the frames' used bytes, so a spike's pages do not stay committed (MEM-07).
pub struct FrameArena {
    arena: Arena,
    generation: u64,
    trim: TrimState,
}

/// A frame arena's automatic trim: a fixed log2 histogram of each frame's used bytes, so
/// counting a frame allocates nothing.
struct TrimState {
    /// Frames between trims; 0 never trims.
    interval: u32,
    /// Frames counted since the last trim.
    frames: u32,
    /// Bucket 0 counts empty frames; bucket `k` frames that used `2^(k-1)..2^k` bytes, the
    /// last bucket everything above.
    buckets: [u32; TRIM_BUCKETS],
}

impl TrimState {
    fn new() -> Self {
        Self {
            interval: TRIM_INTERVAL_FRAMES,
            frames: 0,
            buckets: [0; TRIM_BUCKETS],
        }
    }

    fn clear(&mut self) {
        self.frames = 0;
        self.buckets = [0; TRIM_BUCKETS];
    }

    /// Counts a frame that used `used` bytes; at the interval, returns the bytes to keep (the
    /// 95th-percentile bucket's upper bound) and starts counting again.
    fn count(&mut self, used: usize) -> Option<usize> {
        if self.interval == 0 {
            return None;
        }
        let bucket = ((usize::BITS - used.leading_zeros()) as usize).min(TRIM_BUCKETS - 1);
        self.buckets[bucket] += 1;
        self.frames += 1;
        if self.frames < self.interval {
            return None;
        }
        // The smallest bucket at or below which 95% of the frames fall.
        let rank = (u64::from(self.frames) * 95).div_ceil(100);
        let mut seen = 0u64;
        let bucket = self
            .buckets
            .iter()
            .position(|count| {
                seen += u64::from(*count);
                seen >= rank
            })
            .unwrap_or(TRIM_BUCKETS - 1);
        self.clear();
        Some(match bucket {
            0 => 0,
            b if b < usize::BITS as usize => 1usize << b,
            _ => usize::MAX,
        })
    }
}

impl FrameArena {
    /// A frame arena over a fixed heap buffer of `reserve_bytes`.
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Self, MemoryError> {
        Ok(Self::over(Arena::with_reserve(tag, reserve_bytes)?))
    }

    /// A frame arena over `reserve` bytes of address space, committed as it grows and charged
    /// to `tag`. Running past the reservation or the tag's hard budget is an error.
    pub fn virtual_backed(reserve: usize, tag: MemTag) -> Result<Self, MemoryError> {
        Ok(Self::over(Arena::virtual_backed(reserve, tag)?))
    }

    fn over(arena: Arena) -> Self {
        Self {
            arena,
            generation: 0,
            trim: TrimState::new(),
        }
    }

    /// Starts a frame. A debug build first checks every allocation's canary (MEM-14). The
    /// frame that ends is counted in the trim histogram, and every trim interval the arena
    /// trims to the 95th percentile's bucket, rounded up to the commit step (MEM-07).
    pub fn begin_frame(&mut self) {
        let used = self.arena.used_bytes();
        self.arena.reset();
        self.generation = self.generation.wrapping_add(1);
        if let Some(keep) = self.trim.count(used) {
            let step = self.arena.trim_step();
            let keep = keep.checked_next_multiple_of(step).unwrap_or(usize::MAX);
            self.arena.trim(keep);
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn tag(&self) -> MemTag {
        self.arena.tag()
    }

    // As `Arena::alloc`: each call hands out a fresh region no other borrow covers.
    #[allow(clippy::mut_from_ref)]
    #[inline]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        self.arena.alloc(value)
    }

    /// As [`Arena::trim`]: gives back the pages above max(`keep_bytes`, the frame's used bytes)
    /// now, whatever the interval.
    pub fn trim(&mut self, keep_bytes: usize) -> usize {
        self.arena.trim(keep_bytes)
    }

    /// Frames between automatic trims, [`TRIM_INTERVAL_FRAMES`] unless set; 0 never trims.
    /// Setting it starts the count again.
    pub fn set_trim_interval(&mut self, frames: u32) {
        self.trim.interval = frames;
        self.trim.clear();
    }

    /// As [`Arena::check_canaries`], for this frame's allocations.
    pub fn check_canaries(&self) -> usize {
        self.arena.check_canaries()
    }

    /// As [`Arena::guard_violations`].
    pub fn guard_violations(&self) -> u64 {
        self.arena.guard_violations()
    }

    pub fn used_bytes(&self) -> usize {
        self.arena.used_bytes()
    }

    /// Bytes backing the arena now: the fixed buffer, or the committed pages.
    pub fn committed_bytes(&self) -> usize {
        self.arena.committed_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::test_budgets as budgets;
    use crate::MemoryBudget;

    #[test]
    fn arena_allocates_resets_and_tracks_high_water() {
        let mut arena = Arena::with_reserve(MemTag::Ecs, 256).unwrap();
        let a = arena.alloc(7u32).unwrap();
        let b = arena.alloc(8u64).unwrap();
        *a += 1;
        assert_eq!((*a, *b), (8, 8));
        assert!(arena.used_bytes() >= 12);
        arena.reset();
        assert_eq!(arena.used_bytes(), 0);
        assert!(arena.high_water_bytes() >= 12);
        assert_eq!(*arena.alloc(9u32).unwrap(), 9);
    }

    /// MEM-14: a write past an allocation's end is caught by its canary.
    #[cfg(debug_assertions)]
    #[test]
    fn a_write_past_an_allocation_is_caught_by_its_canary() {
        let mut arena = Arena::with_reserve(MemTag::Ecs, 256).unwrap();
        let _first = arena.alloc([1u8; 4]).unwrap();
        let _second = arena.alloc(2u32).unwrap();
        assert_eq!(arena.check_canaries(), 0);
        // Overrun `_first` by one byte, into its canary.
        arena.canaries.scribble(arena.base(), 0);
        assert_eq!(arena.check_canaries(), 1);
        arena.reset();
        // The reset checked again and found it too.
        assert_eq!(arena.guard_violations(), 2);
        let _clean = arena.alloc(3u64).unwrap();
        arena.reset();
        assert_eq!(arena.guard_violations(), 2, "a clean frame adds nothing");
    }

    /// MEM-14: the frame arena's canaries, on both backings.
    #[cfg(debug_assertions)]
    #[test]
    fn a_frame_arena_catches_an_overrun_at_the_next_frame() {
        // Reserves bytes, which moves the pressure other tests watch.
        let _budgets = budgets();
        let fixed = FrameArena::with_reserve(MemTag::Kernel, 256).unwrap();
        let arenas = [
            fixed,
            FrameArena::virtual_backed(1 << 20, MemTag(215)).unwrap(),
        ];
        for mut arena in arenas {
            arena.begin_frame();
            let _value = arena.alloc([7u16; 3]).unwrap();
            // One byte past the value, into its canary.
            arena.arena.canaries.scribble(arena.arena.base(), 0);
            assert_eq!(arena.guard_violations(), 0, "not checked yet");
            arena.begin_frame();
            assert_eq!(arena.guard_violations(), 1);
        }
    }

    #[test]
    fn arena_aligns_addresses_for_over_aligned_types() {
        #[repr(align(64))]
        struct Line([u8; 64]);
        let arena = Arena::with_reserve(MemTag::Kernel, 512).unwrap();
        let _byte = arena.alloc(1u8).unwrap();
        for fill in 0..3u8 {
            let line = arena.alloc(Line([fill; 64])).unwrap();
            assert_eq!(line as *const Line as usize % 64, 0);
            assert_eq!(line.0[63], fill);
        }
    }

    #[test]
    fn arena_rejects_when_full() {
        let arena = Arena::with_reserve(MemTag::Kernel, 4).unwrap();
        assert!(arena.alloc(1u64).is_err());
    }

    #[test]
    fn aligned_block_alignment_64_and_4096() {
        // Reserves bytes, which moves the pressure other tests watch.
        let _budgets = budgets();
        for align in [64, 4096] {
            let block = AlignedBlock::new_zeroed(100, align, MemTag(201)).unwrap();
            assert_eq!(block.as_ptr() as usize % align, 0, "align {align}");
            assert_eq!((block.len(), block.align()), (100, align));
            // SAFETY: the block owns `len` initialised (zeroed) bytes and nothing else uses them.
            let bytes = unsafe { std::slice::from_raw_parts_mut(block.as_ptr(), block.len()) };
            assert!(bytes.iter().all(|b| *b == 0));
            bytes[99] = 7;
            assert_eq!(bytes[99], 7);
        }
    }

    #[test]
    // Miri reports an allocation this large as resource exhaustion instead of returning null.
    #[cfg_attr(miri, ignore)]
    #[cfg(target_pointer_width = "64")]
    fn aligned_block_returns_the_charge_when_the_allocation_fails() {
        let _budgets = budgets();
        let tag = MemTag(203);
        let before = MemorySystem::reserved_bytes(tag);
        let err = AlignedBlock::new_zeroed(1 << 62, 64, tag).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before,
            "the charge is returned"
        );
    }

    #[test]
    fn aligned_block_charges_tag() {
        let _budgets = budgets();
        let tag = MemTag(202);
        let before = MemorySystem::reserved_bytes(tag);
        let block = AlignedBlock::new_zeroed(16 * 1024, 64, tag).unwrap();
        assert_eq!(MemorySystem::reserved_bytes(tag), before + 16 * 1024);
        assert_eq!(block.tag(), tag);
        drop(block);
        assert_eq!(MemorySystem::reserved_bytes(tag), before);

        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 512,
            hard_bytes: 1024,
        }]);
        let refused = AlignedBlock::new_zeroed(2048, 64, tag).unwrap_err();
        assert!(
            matches!(refused, MemoryError::OutOfMemory { .. }),
            "{refused}"
        );
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn zero_size_rejected() {
        let err = AlignedBlock::new_zeroed(0, 64, MemTag::Ecs).unwrap_err();
        assert_eq!(err, MemoryError::BadLayout { size: 0, align: 64 });
        let err = AlignedBlock::new_zeroed(64, 48, MemTag::Ecs).unwrap_err();
        assert_eq!(
            err,
            MemoryError::BadLayout {
                size: 64,
                align: 48
            }
        );
    }

    #[test]
    fn frame_arena_resets_each_frame() {
        let mut frame = FrameArena::with_reserve(MemTag::Kernel, 64).unwrap();
        assert_eq!(*frame.alloc(3u32).unwrap(), 3);
        assert!(frame.used_bytes() >= 4);
        frame.begin_frame();
        assert_eq!(frame.generation(), 1);
        assert_eq!(frame.used_bytes(), 0);
        assert_eq!(*frame.alloc(4u32).unwrap(), 4);
    }

    /// Allocations per frame in the frame-arena tests: fewer under Miri, whose heap backend
    /// holds the whole reserve and runs slowly (MEM-15).
    const FRAME_ALLOCS: u32 = if cfg!(miri) { 500 } else { 20_000 };

    #[test]
    fn frame_arena_reset_reuses_pages() {
        // Reserves bytes, which moves the pressure other tests watch.
        let _budgets = budgets();
        let reserve = if cfg!(miri) { 1 << 20 } else { 16 << 20 };
        let mut frame = FrameArena::virtual_backed(reserve, MemTag(211)).unwrap();
        assert_eq!(frame.committed_bytes(), 0);
        let first = frame.alloc([1u64; 64]).unwrap() as *mut [u64; 64];
        for n in 0..FRAME_ALLOCS {
            *frame.alloc(n).unwrap() += 1;
        }
        let committed = frame.committed_bytes();
        assert!(committed >= frame.used_bytes() && committed > 0);
        frame.begin_frame();
        assert_eq!((frame.used_bytes(), frame.generation()), (0, 1));
        let again = frame.alloc([2u64; 64]).unwrap();
        assert_eq!(
            again as *mut [u64; 64], first,
            "the same pages, from the start"
        );
        assert_eq!(again[63], 2);
        for n in 0..FRAME_ALLOCS {
            frame.alloc(n).unwrap();
        }
        assert_eq!(frame.committed_bytes(), committed, "no new commits");
        assert_eq!(frame.tag(), MemTag(211));
    }

    #[test]
    fn virtual_frame_arena_errors_at_its_reserve() {
        // Reserves bytes, which moves the pressure other tests watch.
        let _budgets = budgets();
        let frame = FrameArena::virtual_backed(64 * 1024, MemTag(212)).unwrap();
        let err = loop {
            if let Err(err) = frame.alloc([0u8; 4096]) {
                break err;
            }
        };
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert!(frame.used_bytes() <= 64 * 1024);
    }

    // MEM-07: the virtual-backed `Arena` and trims. Each reserves at most 1 MiB, so it runs
    // under Miri, except the 95th-percentile test, which reserves 64 MiB.

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn virtual_arena_commits_as_it_grows_and_charges_its_tag() {
        let _budgets = budgets();
        let tag = MemTag(204);
        let arena = Arena::virtual_backed(1 << 20, tag).unwrap();
        assert_eq!(
            (arena.committed_bytes(), arena.reserved_bytes()),
            (0, 1 << 20)
        );
        assert_eq!(arena.tag(), tag);
        let first = arena.alloc(7u64).unwrap();
        let step = arena.committed_bytes();
        assert!(step > 0 && step < 1 << 20, "a step, not the reserve");
        assert_eq!(MemorySystem::reserved_bytes(tag), step as u64);
        // Fill past the first step: the arena commits more and charges it.
        while arena.used_bytes() <= step {
            arena.alloc([3u8; 1024]).unwrap();
        }
        assert!(arena.committed_bytes() > step);
        assert!(arena.committed_bytes() >= arena.used_bytes());
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            arena.committed_bytes() as u64
        );
        assert_eq!(*first, 7, "earlier allocations never move");
        assert_eq!(arena.high_water_bytes(), arena.used_bytes());
        drop(arena);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn virtual_arena_errors_past_its_reserve_and_budget() {
        let _budgets = budgets();
        // Past the reserve: an error, never an abort (invariant 4).
        let arena = Arena::virtual_backed(64 << 10, MemTag(205)).unwrap();
        let err = loop {
            if let Err(err) = arena.alloc([0u8; 4096]) {
                break err;
            }
        };
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert!(arena.used_bytes() <= 64 << 10);
        // Past the tag's hard budget, well inside the reserve.
        let tag = MemTag(206);
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 0,
            hard_bytes: 128 << 10,
        }]);
        let arena = Arena::virtual_backed(1 << 20, tag).unwrap();
        let err = loop {
            if let Err(err) = arena.alloc([0u8; 4096]) {
                break err;
            }
        };
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert!(arena.committed_bytes() <= 128 << 10);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            arena.committed_bytes() as u64
        );
        drop(arena);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        MemorySystem::init(Vec::new());
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn virtual_arena_reset_keeps_pages_and_trim_gives_them_back() {
        let _budgets = budgets();
        let tag = MemTag(207);
        let mut arena = Arena::virtual_backed(1 << 20, tag).unwrap();
        for n in 0..200u64 {
            arena.alloc([n; 64]).unwrap();
        }
        let committed = arena.committed_bytes();
        arena.reset();
        assert_eq!(arena.used_bytes(), 0);
        assert_eq!(
            arena.committed_bytes(),
            committed,
            "a reset keeps the pages"
        );
        // A trim with live bytes keeps them.
        let kept = arena.alloc([9u64; 64]).unwrap() as *mut [u64; 64];
        let given = arena.trim(0);
        assert!(given > 0 && given < committed);
        assert_eq!(arena.committed_bytes(), committed - given);
        assert!(
            arena.committed_bytes() >= arena.used_bytes(),
            "never below `used`"
        );
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            arena.committed_bytes() as u64,
            "the charge follows the pages"
        );
        // SAFETY: `kept` is a live allocation below `used`, which a trim never gives back.
        assert_eq!(unsafe { (*kept)[63] }, 9);
        // Empty, a trim gives everything back; the arena commits again as it fills.
        arena.reset();
        assert_eq!(arena.trim(0), committed - given);
        assert_eq!(
            (arena.committed_bytes(), MemorySystem::reserved_bytes(tag)),
            (0, 0)
        );
        assert_eq!(arena.trim(0), 0);
        let again = arena.alloc([5u64; 64]).unwrap();
        assert_eq!(again[0], 5);
        assert!(arena.committed_bytes() > 0);
        drop(arena);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(debug_assertions)]
    fn virtual_arena_catches_an_overrun_with_its_canary() {
        let _budgets = budgets();
        let mut arena = Arena::virtual_backed(1 << 20, MemTag(208)).unwrap();
        let _first = arena.alloc([1u8; 4]).unwrap();
        let _second = arena.alloc(2u32).unwrap();
        assert_eq!(arena.check_canaries(), 0);
        // Overrun `_first` by one byte, into its canary.
        arena.canaries.scribble(arena.base(), 0);
        assert_eq!(arena.check_canaries(), 1);
        arena.reset();
        assert_eq!(arena.guard_violations(), 2, "the reset found it too");
        // A canary written after a trim and a fresh commit is checked as well.
        arena.trim(0);
        let _third = arena.alloc(3u64).unwrap();
        arena.canaries.scribble(arena.base(), 0);
        arena.reset();
        assert_eq!(arena.guard_violations(), 3);
    }

    #[test]
    fn fixed_arena_trims_nothing() {
        let mut arena = Arena::with_reserve(MemTag::Ecs, 4096).unwrap();
        arena.alloc(1u64).unwrap();
        assert_eq!(arena.trim(0), 0);
        arena.reset();
        assert_eq!(arena.trim(0), 0);
        assert_eq!(
            (arena.committed_bytes(), arena.reserved_bytes()),
            (4096, 4096)
        );
        let mut frame = FrameArena::with_reserve(MemTag::Ecs, 4096).unwrap();
        frame.alloc(1u64).unwrap();
        frame.set_trim_interval(1);
        frame.begin_frame();
        assert_eq!(frame.trim(0), 0);
        assert_eq!(frame.committed_bytes(), 4096);
    }

    /// A frame that uses about `bytes`, in 64 KiB values.
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn fill_frame(frame: &FrameArena, bytes: usize) {
        for _ in 0..bytes / (64 << 10) {
            frame.alloc([0u8; 64 << 10]).unwrap();
        }
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    // 64 MiB on Miri's heap backend (MEM-15).
    #[cfg_attr(miri, ignore)]
    fn frame_arena_trims_to_its_95th_percentile_after_a_spike() {
        let _budgets = budgets();
        let tag = MemTag(209);
        let mut frame = FrameArena::virtual_backed(64 << 20, tag).unwrap();
        assert_eq!(TRIM_INTERVAL_FRAMES, 600);
        // 599 frames of 1 MiB and one of 32 MiB, counted by `begin_frame`, not by a clock.
        for n in 1..=TRIM_INTERVAL_FRAMES {
            fill_frame(&frame, if n == 300 { 32 << 20 } else { 1 << 20 });
            let before = frame.committed_bytes();
            frame.begin_frame();
            if n < TRIM_INTERVAL_FRAMES {
                assert_eq!(frame.committed_bytes(), before, "frame {n}: no trim yet");
            }
            if n == 300 {
                assert!(frame.committed_bytes() >= 32 << 20, "the spike committed");
            }
        }
        // 1 MiB and its canaries is in the 1..2 MiB bucket: the arena keeps 2 MiB.
        assert_eq!(frame.committed_bytes(), 2 << 20);
        assert_eq!(MemorySystem::reserved_bytes(tag), 2 << 20);
        // The count starts again: the next interval of 1 MiB frames keeps the same.
        for _ in 0..TRIM_INTERVAL_FRAMES {
            fill_frame(&frame, 1 << 20);
            frame.begin_frame();
        }
        assert_eq!(frame.committed_bytes(), 2 << 20);
        drop(frame);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn a_zero_trim_interval_never_trims() {
        let _budgets = budgets();
        let mut frames = [
            FrameArena::virtual_backed(1 << 20, MemTag(253)).unwrap(),
            FrameArena::virtual_backed(1 << 20, MemTag(254)).unwrap(),
        ];
        frames[0].set_trim_interval(0);
        frames[1].set_trim_interval(8);
        for frame in &mut frames {
            // One spike of 512 KiB, then empty frames.
            fill_frame(frame, 512 << 10);
            frame.begin_frame();
            for _ in 0..2 * 8 {
                frame.begin_frame();
            }
        }
        assert!(
            frames[0].committed_bytes() >= 512 << 10,
            "interval 0 keeps the spike's pages"
        );
        assert_eq!(
            frames[1].committed_bytes(),
            0,
            "interval 8 trims them, so the test bites"
        );
        assert_eq!(MemorySystem::reserved_bytes(MemTag(254)), 0);
    }
}

/// B1 of the #608 review: the canaries are offsets, so an arena moved after an allocation
/// (into a function, into a box) checks the same bytes it wrote. Under Miri a stored pointer
/// failed here.
#[cfg(all(test, debug_assertions))]
mod moved {
    use super::*;

    #[inline(never)]
    fn take(mut arena: Arena) -> u64 {
        arena.reset();
        arena.guard_violations()
    }

    #[test]
    fn an_arena_moved_into_a_function_resets_clean() {
        let arena = Arena::with_reserve(MemTag::Ecs, 256).unwrap();
        let _ = arena.alloc(1u32).unwrap();
        assert_eq!(take(arena), 0);
    }

    #[test]
    fn an_arena_moved_into_a_box_checks_clean_and_still_catches_an_overrun() {
        let arena = Arena::with_reserve(MemTag::Ecs, 256).unwrap();
        let _ = arena.alloc(1u32).unwrap();
        let moved = Box::new(arena);
        assert_eq!(moved.check_canaries(), 0);
        moved.canaries.scribble(moved.base(), 0);
        assert_eq!(moved.check_canaries(), 1);
    }

    #[test]
    fn a_fixed_frame_arena_moved_after_an_allocation_checks_clean() {
        let frame = FrameArena::with_reserve(MemTag::Ecs, 1024).unwrap();
        let _ = frame.alloc(3u64).unwrap();
        let moved = Box::new(frame);
        assert_eq!(moved.check_canaries(), 0);
    }
}
