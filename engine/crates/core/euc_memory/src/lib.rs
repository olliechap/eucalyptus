//! Milestone 1 slice of `euc_memory`: tags, a bump arena, a pool, over-aligned blocks and
//! budget reports.
//!
//! The global allocator and virtual-memory commits from the memory spec are not in this
//! skeleton. Callers allocate through [`Arena`], [`Pool`] and [`AlignedBlock`] and record
//! reservations on [`MemorySystem`].

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MemTag(u8);

#[allow(non_upper_case_globals)]
impl MemTag {
    pub const Untagged: Self = Self(0);
    pub const Kernel: Self = Self(1);
    pub const Ecs: Self = Self(2);
    pub const Reflect: Self = Self(3);
    pub const Platform: Self = Self(4);
    pub const Diagnostics: Self = Self(5);
    pub const Editor: Self = Self(6);
    pub const Tools: Self = Self(7);

    pub fn name(self) -> &'static str {
        match self.0 {
            0 => "Untagged",
            1 => "Kernel",
            2 => "Ecs",
            3 => "Reflect",
            4 => "Platform",
            5 => "Diagnostics",
            6 => "Editor",
            7 => "Tools",
            _ => "Dynamic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    OutOfMemory {
        tag: &'static str,
        needed: usize,
        available: usize,
    },
    BadHandle,
    /// A zero size, or an alignment that is not a power of two.
    BadLayout {
        size: usize,
        align: usize,
    },
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfMemory {
                tag,
                needed,
                available,
            } => {
                write!(
                    f,
                    "out of memory for {tag}: need {needed}, have {available}"
                )
            }
            Self::BadHandle => write!(f, "stale pool handle"),
            Self::BadLayout { size, align } => {
                write!(f, "cannot allocate {size} bytes aligned to {align}")
            }
        }
    }
}

impl std::error::Error for MemoryError {}

/// Fixed-capacity bump allocator.
///
/// [`Arena::alloc`] takes `&self`, so many allocations can be live at once. [`Arena::reset`]
/// takes `&mut self`, so every allocation has ended before the space is reused. Values are
/// never dropped: use the arena for plain data, or drop values yourself before a reset.
pub struct Arena {
    buf: Box<[UnsafeCell<MaybeUninit<u8>>]>,
    cursor: Cell<usize>,
    high_water: Cell<usize>,
    tag: MemTag,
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
        let end = offset.and_then(|offset| offset.checked_add(layout.size()));
        let (Some(offset), Some(end)) = (offset, end) else {
            return Err(self.full(usize::MAX));
        };
        if end > self.buf.len() {
            return Err(self.full(end));
        }
        self.cursor.set(end);
        self.high_water.set(self.high_water.get().max(end));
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

    pub fn reset(&mut self) {
        self.cursor.set(0);
    }

    pub fn used_bytes(&self) -> usize {
        self.cursor.get()
    }

    pub fn high_water_bytes(&self) -> usize {
        self.high_water.get()
    }
}

#[derive(PartialEq, Eq, Hash, Debug)]
pub struct PoolHandle<T> {
    slot: u32,
    generation: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Copy for PoolHandle<T> {}
impl<T> Clone for PoolHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

pub struct Pool<T> {
    tag: MemTag,
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    max_capacity: Option<u32>,
}

impl<T> Pool<T> {
    pub fn new(tag: MemTag, initial_capacity: u32, max_capacity: Option<u32>) -> Self {
        Self {
            tag,
            slots: Vec::with_capacity(initial_capacity as usize),
            free: Vec::new(),
            live: 0,
            max_capacity,
        }
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    pub fn acquire(&mut self, value: T) -> Result<PoolHandle<T>, MemoryError> {
        if let Some(max) = self.max_capacity {
            if self.live as u32 >= max && self.free.is_empty() {
                return Err(MemoryError::OutOfMemory {
                    tag: self.tag.name(),
                    needed: self.live + 1,
                    available: max as usize,
                });
            }
        }
        let slot = if let Some(slot) = self.free.pop() {
            let entry = &mut self.slots[slot as usize];
            entry.generation = entry.generation.wrapping_add(1).max(1);
            entry.value = Some(value);
            slot
        } else {
            let slot = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: 1,
                value: Some(value),
            });
            slot
        };
        self.live += 1;
        Ok(PoolHandle {
            slot,
            generation: self.slots[slot as usize].generation,
            _t: PhantomData,
        })
    }

    pub fn release(&mut self, handle: PoolHandle<T>) -> Result<T, MemoryError> {
        let Some(entry) = self.slots.get_mut(handle.slot as usize) else {
            return Err(MemoryError::BadHandle);
        };
        if entry.generation != handle.generation {
            return Err(MemoryError::BadHandle);
        }
        let value = entry.value.take().ok_or(MemoryError::BadHandle)?;
        self.free.push(handle.slot);
        self.live -= 1;
        Ok(value)
    }

    pub fn get(&self, handle: PoolHandle<T>) -> Option<&T> {
        let entry = self.slots.get(handle.slot as usize)?;
        if entry.generation != handle.generation {
            return None;
        }
        entry.value.as_ref()
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBudget {
    pub tag: MemTag,
    pub soft_bytes: u64,
    pub hard_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagReport {
    pub tag: MemTag,
    pub reserved_bytes: u64,
    pub hard_bytes: u64,
    pub over_hard: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetReport {
    pub tags: Vec<TagReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressureLevel {
    Ok,
    Soft,
    Hard,
}

struct MemoryState {
    budgets: Vec<MemoryBudget>,
    reserved: Vec<u64>,
}

static MEMORY: OnceLock<Mutex<MemoryState>> = OnceLock::new();

/// Process-wide reservations per tag. Works before [`MemorySystem::init`]: with no budgets
/// set, every reservation succeeds and is still counted.
pub struct MemorySystem;

impl MemorySystem {
    fn state() -> MutexGuard<'static, MemoryState> {
        MEMORY
            .get_or_init(|| {
                Mutex::new(MemoryState {
                    budgets: Vec::new(),
                    reserved: vec![0; 256],
                })
            })
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Replace the budgets and clear every reservation.
    pub fn init(budgets: Vec<MemoryBudget>) {
        let mut state = Self::state();
        state.budgets = budgets;
        state.reserved.fill(0);
    }

    pub fn try_reserve(tag: MemTag, bytes: u64) -> Result<(), MemoryError> {
        let mut state = Self::state();
        let hard = state
            .budgets
            .iter()
            .find(|b| b.tag == tag)
            .map_or(u64::MAX, |b| b.hard_bytes);
        let used = state.reserved[usize::from(tag.0)];
        let wanted = used.saturating_add(bytes);
        if wanted > hard {
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: usize::try_from(wanted).unwrap_or(usize::MAX),
                available: usize::try_from(hard).unwrap_or(usize::MAX),
            });
        }
        state.reserved[usize::from(tag.0)] = wanted;
        Ok(())
    }

    pub fn release(tag: MemTag, bytes: u64) {
        let mut state = Self::state();
        let used = &mut state.reserved[usize::from(tag.0)];
        *used = used.saturating_sub(bytes);
    }

    /// Bytes reserved for `tag` now, with or without a budget.
    pub fn reserved_bytes(tag: MemTag) -> u64 {
        Self::state().reserved[usize::from(tag.0)]
    }

    pub fn report() -> BudgetReport {
        let state = Self::state();
        let tags = state
            .budgets
            .iter()
            .map(|b| {
                let reserved_bytes = state.reserved[usize::from(b.tag.0)];
                TagReport {
                    tag: b.tag,
                    reserved_bytes,
                    hard_bytes: b.hard_bytes,
                    over_hard: reserved_bytes > b.hard_bytes,
                }
            })
            .collect();
        BudgetReport { tags }
    }

    pub fn pressure() -> PressureLevel {
        let state = Self::state();
        let mut level = PressureLevel::Ok;
        for b in &state.budgets {
            let used = state.reserved[usize::from(b.tag.0)];
            if used > b.hard_bytes {
                return PressureLevel::Hard;
            }
            if used > b.soft_bytes {
                level = PressureLevel::Soft;
            }
        }
        level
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
pub struct FrameArena {
    arena: Arena,
    generation: u64,
}

impl FrameArena {
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Self, MemoryError> {
        Ok(Self {
            arena: Arena::with_reserve(tag, reserve_bytes)?,
            generation: 0,
        })
    }

    pub fn begin_frame(&mut self) {
        self.arena.reset();
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[allow(clippy::mut_from_ref)]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        self.arena.alloc(value)
    }

    pub fn used_bytes(&self) -> usize {
        self.arena.used_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocReport {
    pub allocations: u64,
    pub frees: u64,
    pub live_bytes: u64,
}

/// Counts bytes while forwarding to the system allocator.
///
/// A game binary can install it with
/// `#[global_allocator] static GLOBAL: CountingAllocator = CountingAllocator::new();`.
/// This crate does not install a process allocator.
pub struct CountingAllocator {
    allocations: AtomicU64,
    frees: AtomicU64,
    live_bytes: AtomicU64,
}

impl CountingAllocator {
    pub const fn new() -> Self {
        Self {
            allocations: AtomicU64::new(0),
            frees: AtomicU64::new(0),
            live_bytes: AtomicU64::new(0),
        }
    }

    pub fn report(&self) -> AllocReport {
        AllocReport {
            allocations: self.allocations.load(Ordering::Relaxed),
            frees: self.frees.load(Ordering::Relaxed),
            live_bytes: self.live_bytes.load(Ordering::Relaxed),
        }
    }
}

impl Default for CountingAllocator {
    fn default() -> Self {
        Self::new()
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.allocations.fetch_add(1, Ordering::Relaxed);
            self.live_bytes
                .fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        self.frees.fetch_add(1, Ordering::Relaxed);
        self.live_bytes
            .fetch_sub(layout.size() as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by tests that read reservations, since `MemorySystem::init` clears every tag.
    static BUDGETS: Mutex<()> = Mutex::new(());

    fn budgets() -> MutexGuard<'static, ()> {
        BUDGETS.lock().unwrap_or_else(PoisonError::into_inner)
    }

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
    fn pool_generation_rejects_stale_handles() {
        let mut pool = Pool::new(MemTag::Editor, 2, Some(2));
        let h = pool.acquire("a".to_string()).unwrap();
        assert_eq!(pool.get(h).map(String::as_str), Some("a"));
        assert_eq!(pool.release(h).unwrap(), "a");
        assert!(pool.get(h).is_none());
        assert!(pool.release(h).is_err());
        let h2 = pool.acquire("b".to_string()).unwrap();
        let h3 = pool.acquire("c".to_string()).unwrap();
        assert!(pool.acquire("d".to_string()).is_err());
        assert_eq!(pool.len(), 2);
        let _ = (h2, h3);
    }

    #[test]
    fn budgets_report_soft_and_hard_pressure() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        MemorySystem::try_reserve(MemTag::Editor, 12).unwrap();
        assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
        assert!(MemorySystem::try_reserve(MemTag::Editor, 20).is_err());
        let report = MemorySystem::report();
        assert_eq!(report.tags[0].reserved_bytes, 12);
        assert!(!report.tags[0].over_hard);
        MemorySystem::release(MemTag::Editor, 12);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    }

    #[test]
    fn aligned_block_alignment_64_and_4096() {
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

    #[test]
    fn counting_allocator_tracks_one_block() {
        let allocator = CountingAllocator::new();
        let layout = Layout::from_size_align(32, 8).unwrap();
        let ptr = unsafe { GlobalAlloc::alloc(&allocator, layout) };
        assert!(!ptr.is_null());
        let mid = allocator.report();
        assert_eq!(mid.allocations, 1);
        assert!(mid.live_bytes >= 32);
        unsafe { GlobalAlloc::dealloc(&allocator, ptr, layout) };
        let end = allocator.report();
        assert_eq!(end.frees, 1);
        assert_eq!(end.live_bytes, 0);
    }
}
