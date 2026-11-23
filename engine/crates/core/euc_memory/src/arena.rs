//! Bump arenas, the frame arena and over-aligned blocks.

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

/// [`CANARY`]'s length: the bytes after each allocation an arena keeps for it.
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

/// Fixed-capacity bump allocator.
///
/// [`Arena::alloc`] takes `&self`, so many allocations can be live at once. [`Arena::reset`]
/// takes `&mut self`, so every allocation has ended before the space is reused. Values are
/// never dropped: use the arena for plain data, or drop values yourself before a reset.
///
/// A debug build keeps [`CANARY_BYTES`] after each allocation, with alignment padding, and
/// counts them in [`Arena::used_bytes`] and the high-water mark (MEM-14).
pub struct Arena {
    buf: Box<[UnsafeCell<MaybeUninit<u8>>]>,
    cursor: Cell<usize>,
    high_water: Cell<usize>,
    tag: MemTag,
    #[cfg(debug_assertions)]
    canaries: Canaries,
}

impl Arena {
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Self, MemoryError> {
        if reserve_bytes == 0 {
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: 1,
                available: 0,
            });
        }
        Ok(Self {
            buf: std::iter::repeat_with(|| UnsafeCell::new(MaybeUninit::uninit()))
                .take(reserve_bytes)
                .collect(),
            cursor: Cell::new(0),
            high_water: Cell::new(0),
            tag,
            #[cfg(debug_assertions)]
            canaries: Canaries::default(),
        })
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    // Each call hands out a fresh region that no other borrow covers, so `&mut T` from `&self`
    // is sound here, as in `bumpalo`.
    #[allow(clippy::mut_from_ref)]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        let layout = Layout::new::<T>();
        let base = self.buf.as_ptr() as usize;
        // Align the address, not the offset: the buffer itself is only byte-aligned.
        let offset = (base + self.cursor.get())
            .checked_next_multiple_of(layout.align())
            .map(|start| start - base);
        // A debug build keeps `CANARY_BYTES` after the value for its canary (MEM-14).
        let end = offset.and_then(|offset| offset.checked_add(layout.size() + CANARY_BYTES));
        let (Some(offset), Some(end)) = (offset, end) else {
            return Err(self.full(usize::MAX));
        };
        if end > self.buf.len() {
            return Err(self.full(end));
        }
        self.cursor.set(end);
        self.high_water.set(self.high_water.get().max(end));
        #[cfg(debug_assertions)]
        // SAFETY: `end - CANARY_BYTES..end` lies inside `buf`, past the value, and the cursor
        // has just moved past it, so no other allocation covers it.
        unsafe {
            self.canaries.write(self.base(), end - CANARY_BYTES);
        }
        // SAFETY: `offset..end` lies inside `buf`, is aligned for `T`, and no other live
        // allocation covers it: the cursor only moves forward until `reset`, which needs
        // `&mut self` and so cannot run while the returned borrow of `self` is live. The bytes
        // are `UnsafeCell`, so writing through a pointer derived from `&self` is allowed.
        unsafe {
            let ptr = UnsafeCell::raw_get(self.buf.as_ptr().add(offset)).cast::<T>();
            ptr.write(value);
            Ok(&mut *ptr)
        }
    }

    fn full(&self, needed: usize) -> MemoryError {
        MemoryError::OutOfMemory {
            tag: self.tag.name(),
            needed,
            available: self.buf.len(),
        }
    }

    /// The buffer's start, with its provenance, for the canaries' offsets.
    #[cfg(debug_assertions)]
    fn base(&self) -> *mut u8 {
        UnsafeCell::raw_get(self.buf.as_ptr()).cast::<u8>()
    }

    /// Rewinds the arena. A debug build first checks every allocation's canary (MEM-14).
    pub fn reset(&mut self) {
        #[cfg(debug_assertions)]
        self.canaries.check(self.base(), true);
        self.cursor.set(0);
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
        self.cursor.get()
    }

    /// The most bytes ever in use at once, canaries included in a debug build.
    pub fn high_water_bytes(&self) -> usize {
        self.high_water.get()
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

/// Bump arena that a frame resets. Outstanding borrows end before [`FrameArena::begin_frame`].
///
/// [`FrameArena::virtual_backed`] reserves its address space once and commits pages as the
/// frame grows, so a frame never copies or reallocates, and a reset keeps the pages committed.
pub struct FrameArena {
    backing: Backing,
    generation: u64,
}

enum Backing {
    Fixed(Arena),
    Virtual {
        range: VirtualRange,
        tag: MemTag,
        #[cfg(debug_assertions)]
        canaries: Canaries,
    },
}

impl FrameArena {
    /// A frame arena over a fixed heap buffer of `reserve_bytes`.
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Self, MemoryError> {
        Ok(Self {
            backing: Backing::Fixed(Arena::with_reserve(tag, reserve_bytes)?),
            generation: 0,
        })
    }

    /// A frame arena over `reserve` bytes of address space, committed as it grows and charged
    /// to `tag`. Running past the reservation or the tag's hard budget is an error.
    pub fn virtual_backed(reserve: usize, tag: MemTag) -> Result<Self, MemoryError> {
        Ok(Self {
            backing: Backing::Virtual {
                range: VirtualRange::reserve_tagged(reserve, tag)?,
                tag,
                #[cfg(debug_assertions)]
                canaries: Canaries::default(),
            },
            generation: 0,
        })
    }

    /// Starts a frame. A debug build first checks every allocation's canary (MEM-14).
    pub fn begin_frame(&mut self) {
        match &mut self.backing {
            Backing::Fixed(arena) => arena.reset(),
            Backing::Virtual {
                range,
                #[cfg(debug_assertions)]
                canaries,
                ..
            } => {
                #[cfg(debug_assertions)]
                canaries.check(range.base().as_ptr(), true);
                range.reset()
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn tag(&self) -> MemTag {
        match &self.backing {
            Backing::Fixed(arena) => arena.tag(),
            Backing::Virtual { tag, .. } => *tag,
        }
    }

    // As `Arena::alloc`: each call hands out a fresh region no other borrow covers.
    #[allow(clippy::mut_from_ref)]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        match &self.backing {
            Backing::Fixed(arena) => arena.alloc(value),
            Backing::Virtual {
                range,
                #[cfg(debug_assertions)]
                canaries,
                ..
            } => {
                let layout = Layout::new::<T>();
                // Room for the debug canary after the value (MEM-14).
                let padded = Layout::from_size_align(layout.size() + CANARY_BYTES, layout.align())
                    .map_err(|_| MemoryError::OutOfMemory {
                        tag: self.tag().name(),
                        needed: usize::MAX,
                        available: range.committed(),
                    })?;
                let ptr = range.alloc(padded)?.cast::<T>();
                // SAFETY: `ptr` is committed, aligned for `T`, sized for it and its canary, and
                // covered by no other live allocation: the range's cursor only moves forward
                // until `begin_frame`, which needs `&mut self` and so cannot run while the
                // returned borrow of `self` is live.
                unsafe {
                    ptr.as_ptr().write(value);
                    #[cfg(debug_assertions)]
                    canaries.write(
                        range.base().as_ptr(),
                        ptr.as_ptr().cast::<u8>().offset_from(range.base().as_ptr()) as usize
                            + layout.size(),
                    );
                    Ok(&mut *ptr.as_ptr())
                }
            }
        }
    }

    /// As [`Arena::check_canaries`], for this frame's allocations.
    pub fn check_canaries(&self) -> usize {
        match &self.backing {
            Backing::Fixed(arena) => arena.check_canaries(),
            #[cfg(debug_assertions)]
            Backing::Virtual {
                range, canaries, ..
            } => canaries.check(range.base().as_ptr(), false),
            #[cfg(not(debug_assertions))]
            Backing::Virtual { .. } => 0,
        }
    }

    /// As [`Arena::guard_violations`].
    pub fn guard_violations(&self) -> u64 {
        match &self.backing {
            Backing::Fixed(arena) => arena.guard_violations(),
            #[cfg(debug_assertions)]
            Backing::Virtual { canaries, .. } => canaries.damaged.get(),
            #[cfg(not(debug_assertions))]
            Backing::Virtual { .. } => 0,
        }
    }

    pub fn used_bytes(&self) -> usize {
        match &self.backing {
            Backing::Fixed(arena) => arena.used_bytes(),
            Backing::Virtual { range, .. } => range.used(),
        }
    }

    /// Bytes backing the arena now: the fixed buffer, or the committed pages.
    pub fn committed_bytes(&self) -> usize {
        match &self.backing {
            Backing::Fixed(arena) => arena.buf.len(),
            Backing::Virtual { range, .. } => range.committed(),
        }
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
            match &arena.backing {
                Backing::Fixed(fixed) => fixed.canaries.scribble(fixed.base(), 0),
                Backing::Virtual {
                    range, canaries, ..
                } => canaries.scribble(range.base().as_ptr(), 0),
            }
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
