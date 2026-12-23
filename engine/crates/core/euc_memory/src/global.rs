//! The tagged global allocator.
//!
//! [`EucAllocator`] forwards to mimalloc and charges every allocation to the thread's current
//! [`MemTag`], set with [`with_tag`]. Accounting never allocates.
//!
//! - A free, and a resize, charges the tag that made the block, on whichever thread does it.
//! - An allocation of [`LARGE_ALLOCATION`] bytes or more carries a 16-byte header with its tag.
//! - A smaller one has no header: it comes from its tag's own span of address space, so its
//!   address gives its tag (`segments.rs`, MEM-24). One the span cannot serve carries a header.
//! - A browser, a 32-bit build and Miri have no spans: a small block's free or resize there
//!   charges the thread's current tag, so one made under one tag and freed under another moves
//!   its bytes between the two; the totals over every tag stay exact.
//! - Each thread counts in its own counters and adds them to the process totals when a tag's
//!   count or bytes pass a threshold, so [`tag_stats`] can lag by a few operations per thread.
//!   [`flush_thread_counters`] adds the calling thread's counters now; a thread should call it
//!   before it exits, since what it has not added is not counted. The kernel's job workers call
//!   it as they exit (MEM-10); another thread that exits without it leaves up to 64 KiB, or 127
//!   operations, per tag out of the totals.
//! - Counting reads a `thread_local!`. Linux, Windows and macOS have native TLS; on a target
//!   without it, the first access allocates, which would recurse into this allocator, so a
//!   console port must check that first.
//! - Under Miri the backend is the system allocator, since Miri cannot run mimalloc's C code;
//!   everything above it, the header arithmetic included, is the same code (MEM-10). A browser
//!   build (wasm32) uses the system allocator too.
//! - With a leak sample rate set, it also records sampled blocks for [`crate::LeakTracker`].

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

#[cfg(not(any(miri, target_arch = "wasm32")))]
use mimalloc::MiMalloc;

use crate::{leak, segments, MemTag};

/// Allocations of this many bytes or more carry their tag in a header. Built with
/// `--cfg euc_exact_tags` it is 1, so every block does: MEM-23's test checks small-block tags
/// against that build.
#[cfg(not(euc_exact_tags))]
pub const LARGE_ALLOCATION: usize = 64 * 1024;
/// Allocations of this many bytes or more carry their tag in a header: with
/// `--cfg euc_exact_tags`, 1, the smallest size a `GlobalAlloc` call can ask for, so every
/// block does (MEM-23).
#[cfg(euc_exact_tags)]
pub const LARGE_ALLOCATION: usize = 1;

/// Bytes of header in front of a large allocation, or of a small one its tag's span could not
/// serve: the tag and the requested size.
const HEADER: usize = 16;
/// Marks a header, with the tag in its low byte, so a debug build catches a bad free.
const MAGIC: u64 = 0xE0C_A11C_0000_0000;
/// A thread adds a tag's counters to the totals once this many bytes have moved...
const FLUSH_BYTES: i64 = 64 * 1024;
/// ...or after this many allocations and frees.
const FLUSH_COUNT: u32 = 128;
const TAGS: usize = 256;

#[cfg(not(any(miri, target_arch = "wasm32")))]
static BACKEND: MiMalloc = MiMalloc;
#[cfg(any(miri, target_arch = "wasm32"))]
static BACKEND: System = System;

/// What [`EucAllocator`] has counted for one tag across the process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TagStats {
    /// Bytes allocated minus bytes freed. On a build with no tagged spans (a browser, 32-bit),
    /// a tag can go negative when it frees small blocks another tag made.
    pub live_bytes: i64,
    pub allocations: u64,
    pub frees: u64,
}

struct Totals {
    live: [AtomicI64; TAGS],
    allocations: [AtomicU64; TAGS],
    frees: [AtomicU64; TAGS],
}

static TOTALS: Totals = Totals {
    live: [const { AtomicI64::new(0) }; TAGS],
    allocations: [const { AtomicU64::new(0) }; TAGS],
    frees: [const { AtomicU64::new(0) }; TAGS],
};

/// One thread's tag and counters. It has no destructor, so the thread-local needs no
/// registration that could allocate.
struct Local {
    tag: Cell<MemTag>,
    /// Set while this thread is counting: an allocation that arrives then (from a signal
    /// handler, say) goes straight to the backend, uncounted.
    busy: Cell<bool>,
    live: [Cell<i64>; TAGS],
    allocations: [Cell<u32>; TAGS],
    frees: [Cell<u32>; TAGS],
}

impl Local {
    const fn new() -> Self {
        Self {
            tag: Cell::new(MemTag::Untagged),
            busy: Cell::new(false),
            live: [const { Cell::new(0) }; TAGS],
            allocations: [const { Cell::new(0) }; TAGS],
            frees: [const { Cell::new(0) }; TAGS],
        }
    }

    fn flush(&self, tag: usize) {
        let live = self.live[tag].replace(0);
        let allocations = self.allocations[tag].replace(0);
        let frees = self.frees[tag].replace(0);
        if live != 0 {
            TOTALS.live[tag].fetch_add(live, Ordering::Relaxed);
        }
        if allocations != 0 {
            TOTALS.allocations[tag].fetch_add(u64::from(allocations), Ordering::Relaxed);
        }
        if frees != 0 {
            TOTALS.frees[tag].fetch_add(u64::from(frees), Ordering::Relaxed);
        }
    }
}

thread_local! {
    static LOCAL: Local = const { Local::new() };
}

/// What one allocator call changed.
#[derive(Clone, Copy)]
enum Event {
    Alloc(usize),
    Free(usize),
    Resize { from: usize, to: usize },
}

/// Charges `event` to `tag` in this thread's counters, or does nothing while this thread is
/// already counting or its thread-local is gone.
fn count(tag: MemTag, event: Event, flush_now: bool) {
    let _ = LOCAL.try_with(|local| {
        if local.busy.replace(true) {
            return;
        }
        let t = usize::from(tag.0);
        let bytes = match event {
            Event::Alloc(size) => {
                local.allocations[t].set(local.allocations[t].get() + 1);
                size as i64
            }
            Event::Free(size) => {
                local.frees[t].set(local.frees[t].get() + 1);
                -(size as i64)
            }
            Event::Resize { from, to } => to as i64 - from as i64,
        };
        let live = local.live[t].get().saturating_add(bytes);
        local.live[t].set(live);
        let pending = local.allocations[t].get() + local.frees[t].get();
        if flush_now || live.abs() >= FLUSH_BYTES || pending >= FLUSH_COUNT {
            local.flush(t);
        }
        local.busy.set(false);
    });
}

/// The calling thread's current tag: [`MemTag::Untagged`] outside [`with_tag`].
pub fn current_tag() -> MemTag {
    LOCAL
        .try_with(|local| local.tag.get())
        .unwrap_or(MemTag::Untagged)
}

/// Runs `f` with `tag` as the thread's current tag, and restores the tag before it, even when
/// `f` panics. Calls nest.
pub fn with_tag<R>(tag: MemTag, f: impl FnOnce() -> R) -> R {
    struct Restore(MemTag);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = LOCAL.try_with(|local| local.tag.set(self.0));
        }
    }
    let before = LOCAL
        .try_with(|local| local.tag.replace(tag))
        .unwrap_or(MemTag::Untagged);
    let _restore = Restore(before);
    f()
}

/// Adds the calling thread's counters to the process totals.
pub fn flush_thread_counters() {
    let _ = LOCAL.try_with(|local| {
        if local.busy.replace(true) {
            return;
        }
        for tag in 0..TAGS {
            local.flush(tag);
        }
        local.busy.set(false);
    });
}

/// What [`EucAllocator`] has counted for `tag` in every thread's flushed counters.
pub fn tag_stats(tag: MemTag) -> TagStats {
    let t = usize::from(tag.0);
    TagStats {
        live_bytes: TOTALS.live[t].load(Ordering::Relaxed),
        allocations: TOTALS.allocations[t].load(Ordering::Relaxed),
        frees: TOTALS.frees[t].load(Ordering::Relaxed),
    }
}

/// How many tags have a span of their own for their small blocks (MEM-24): at most 128, and 0 on
/// a build that has none. A tag without one, and one whose span is full, pays a 16-byte header a
/// block.
pub fn tagged_spans() -> usize {
    segments::count()
}

/// The global allocator: mimalloc with tag accounting.
///
/// Install it in a binary with
/// `#[global_allocator] static GLOBAL: EucAllocator = EucAllocator::new();`.
pub struct EucAllocator;

impl EucAllocator {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for EucAllocator {
    fn default() -> Self {
        Self::new()
    }
}

/// The backend layout of an allocation with a header, and where the caller's bytes start in it. The
/// start is a multiple of both the caller's alignment and the header size, so the header sits
/// aligned just before it.
fn large_layout(layout: Layout) -> Option<(Layout, usize)> {
    let offset = layout.align().max(HEADER);
    let size = layout.size().checked_add(offset)?;
    Layout::from_size_align(size, offset)
        .ok()
        .map(|large| (large, offset))
}

/// Writes the header in front of the caller's bytes and returns where they start.
///
/// # Safety
///
/// `base` is a live backend block of `large_layout(layout)`, whose second value is `offset`.
unsafe fn write_header(base: *mut u8, offset: usize, tag: MemTag, size: usize) -> *mut u8 {
    // SAFETY: the block holds `offset + size` bytes and `offset >= HEADER`, so `ptr` and the
    // `HEADER` bytes before it are inside it. `base` is aligned to `offset`, a multiple of 16,
    // so the header's two `u64`s are aligned.
    unsafe {
        let ptr = base.add(offset);
        let header = ptr.sub(HEADER).cast::<u64>();
        header.write(MAGIC | u64::from(tag.0));
        header.add(1).write(size as u64);
        ptr
    }
}

/// The tag in an allocation's header.
///
/// # Safety
///
/// `ptr` was returned by [`EucAllocator`] and is not freed, and it has a header: its layout is
/// at least [`LARGE_ALLOCATION`] bytes, or this build has tagged spans and it is in none.
unsafe fn header_tag(ptr: *mut u8) -> MemTag {
    // SAFETY: `write_header` put the header in the `HEADER` bytes before `ptr`, aligned.
    let word = unsafe { ptr.sub(HEADER).cast::<u64>().read() };
    // A bad free is already undefined behaviour; a debug build stops on it. It aborts rather
    // than panics: unwinding out of a global allocator is undefined, and a panic message
    // allocates (MEM-10).
    if cfg!(debug_assertions) && word & !0xFF != MAGIC {
        std::process::abort();
    }
    MemTag(word as u8)
}

/// Makes a block of `layout` charged to `tag`.
#[inline]
fn alloc_tagged(tag: MemTag, layout: Layout, zeroed: bool) -> *mut u8 {
    let small = layout.size() < LARGE_ALLOCATION;
    if small {
        let ptr = if segments::BUILT {
            segments::alloc(tag, layout.size(), layout.align(), zeroed)
        } else {
            // SAFETY: the layout has a non-zero size, as `GlobalAlloc`'s contract requires.
            unsafe { backend_alloc(layout, zeroed) }
        };
        if !ptr.is_null() {
            count(tag, Event::Alloc(layout.size()), false);
            leak::on_alloc(ptr, layout.size(), tag);
            return ptr;
        }
        if !segments::BUILT {
            return ptr;
        }
        // The tag's span could not serve it: it carries a header, as a large block does.
    }
    alloc_with_header(tag, layout, zeroed, !small)
}

fn alloc_with_header(tag: MemTag, layout: Layout, zeroed: bool, flush_now: bool) -> *mut u8 {
    let Some((large, offset)) = large_layout(layout) else {
        return std::ptr::null_mut();
    };
    // SAFETY: `large` has a non-zero size.
    let base = unsafe { backend_alloc(large, zeroed) };
    if base.is_null() {
        return base;
    }
    count(tag, Event::Alloc(layout.size()), flush_now);
    // SAFETY: `base` is a live block of `large`, made just now. The header overwrites zeroes
    // before the caller's bytes only.
    let ptr = unsafe { write_header(base, offset, tag, layout.size()) };
    leak::on_alloc(ptr, layout.size(), tag);
    ptr
}

/// # Safety
///
/// `layout` has a non-zero size.
#[inline]
unsafe fn backend_alloc(layout: Layout, zeroed: bool) -> *mut u8 {
    // SAFETY: the caller's contract is the backend's.
    unsafe {
        if zeroed {
            BACKEND.alloc_zeroed(layout)
        } else {
            BACKEND.alloc(layout)
        }
    }
}

// SAFETY: every block comes from mimalloc, which meets `GlobalAlloc`'s contract. A block in its
// tag's span is passed through as it is. A block with a header is a bigger mimalloc block whose
// start is moved forward by an offset that is a multiple of the caller's alignment, and freeing
// or resizing it moves back by the same offset, computed from the same layout. Which of the two
// a small block is follows from its address, since only `segments::alloc` gives out addresses in
// the spans; a build with no spans gives no small block a header. Counting touches only
// thread-local cells and atomics and never allocates, and does nothing on re-entry.
unsafe impl GlobalAlloc for EucAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        alloc_tagged(current_tag(), layout, false)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        alloc_tagged(current_tag(), layout, true)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // Before the free, so a block another thread makes at this address keeps its sample.
        leak::on_free(ptr);
        let small = layout.size() < LARGE_ALLOCATION;
        if small {
            if let Some(tag) = segments::tag_of(ptr) {
                // SAFETY: a block in a span is `segments::alloc`'s, and the caller's to free.
                unsafe { segments::free(ptr) };
                count(tag, Event::Free(layout.size()), false);
                return;
            }
            if !segments::BUILT {
                // SAFETY: the caller passes a block `alloc` made with this layout, unchanged.
                unsafe { BACKEND.dealloc(ptr, layout) };
                count(current_tag(), Event::Free(layout.size()), false);
                return;
            }
        }
        let Some((large, offset)) = large_layout(layout) else {
            // The block was made with this layout, so it is valid. Abort, not panic: a panic
            // here would unwind out of the allocator and allocate its message.
            std::process::abort();
        };
        // SAFETY: `ptr` is a live block with its header in front of it.
        let tag = unsafe { header_tag(ptr) };
        // SAFETY: `alloc_with_header` returned `base + offset` for a block of `large`.
        unsafe { BACKEND.dealloc(ptr.sub(offset), large) };
        count(tag, Event::Free(layout.size()), !small);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = layout.size();
        let (was_small, small) = (old < LARGE_ALLOCATION, new_size < LARGE_ALLOCATION);
        let span = if was_small {
            segments::tag_of(ptr)
        } else {
            None
        };
        // The tag the block keeps. On a build with no spans a small block has none of its own.
        let tag = match span {
            Some(tag) => tag,
            None if segments::BUILT || !(was_small || small) => {
                // SAFETY: a live block in no span has its header in front.
                unsafe { header_tag(ptr) }
            }
            None => current_tag(),
        };
        if was_small && small && (span.is_some() || !segments::BUILT) {
            let sample = leak::begin_move(ptr);
            // SAFETY: the block is a span's or the backend's own, as `alloc_tagged` made it; the
            // caller meets `realloc`'s contract.
            let moved = unsafe {
                if span.is_some() {
                    segments::realloc(tag, ptr, new_size, layout.align())
                } else {
                    BACKEND.realloc(ptr, layout, new_size)
                }
            };
            if !moved.is_null() {
                count(
                    tag,
                    Event::Resize {
                        from: old,
                        to: new_size,
                    },
                    false,
                );
                leak::end_move(sample, moved, new_size);
                return moved;
            }
            leak::end_move(sample, ptr, old);
            if span.is_none() {
                return moved;
            }
            // The span is full: the block moves out of it, below.
        } else if span.is_none() && was_small == small {
            let (Some((large, offset)), Some(grown)) = (
                large_layout(layout),
                new_size.checked_add(layout.align().max(HEADER)),
            ) else {
                return std::ptr::null_mut();
            };
            if Layout::from_size_align(grown, large.align()).is_err() {
                return std::ptr::null_mut();
            }
            let sample = leak::begin_move(ptr);
            // SAFETY: `ptr - offset` is the backend block of `large`, and `grown` rounded up to
            // its alignment does not overflow (checked above). The header moves with the bytes.
            let base = unsafe { BACKEND.realloc(ptr.sub(offset), large, grown) };
            if base.is_null() {
                leak::end_move(sample, ptr, old);
                return base;
            }
            count(
                tag,
                Event::Resize {
                    from: old,
                    to: new_size,
                },
                !small,
            );
            // SAFETY: `base` is a live block of `grown` bytes aligned to `offset`.
            let moved = unsafe { write_header(base, offset, tag, new_size) };
            leak::end_move(sample, moved, new_size);
            return moved;
        }
        // Crossing the threshold, or leaving a full span: allocate, copy, free.
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return std::ptr::null_mut();
        };
        let moved = alloc_tagged(tag, new_layout, false);
        if !moved.is_null() {
            // SAFETY: both blocks are live, distinct, and hold at least the bytes copied.
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, moved, old.min(new_size));
                self.dealloc(ptr, layout);
            }
        }
        moved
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
    largest: AtomicU64,
}

impl CountingAllocator {
    pub const fn new() -> Self {
        Self {
            allocations: AtomicU64::new(0),
            frees: AtomicU64::new(0),
            live_bytes: AtomicU64::new(0),
            largest: AtomicU64::new(0),
        }
    }

    /// The largest single allocation since the last [`CountingAllocator::reset_largest`], in
    /// bytes, so a test can bound what one input makes a parser ask for.
    pub fn largest_allocation(&self) -> u64 {
        self.largest.load(Ordering::Relaxed)
    }

    pub fn reset_largest(&self) {
        self.largest.store(0, Ordering::Relaxed);
    }

    pub fn report(&self) -> AllocReport {
        AllocReport {
            allocations: self.allocations.load(Ordering::Relaxed),
            frees: self.frees.load(Ordering::Relaxed),
            live_bytes: self.live_bytes.load(Ordering::Relaxed),
        }
    }

    /// Runs `f` and returns its result with the allocations the calling thread made through a
    /// `CountingAllocator` while it ran: allocations, reallocations and zeroed allocations, as
    /// [`AllocReport::allocations`] counts them. Other threads are not counted, so a test of code
    /// that runs on the measuring thread needs no guard against the threads around it, on any OS
    /// (TRAN-30). Work that `f` hands to another thread is not counted either: a test of such
    /// work reads [`CountingAllocator::report`] instead. Calls nest; an inner call's allocations
    /// count in the outer one too. The flag is restored if `f` panics.
    pub fn measure<R>(&self, f: impl FnOnce() -> R) -> (R, u64) {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = MEASURING.try_with(|m| m.set(self.0));
            }
        }
        let before = MEASURED.with(Cell::get);
        let _restore = Restore(MEASURING.with(|m| m.replace(true)));
        let result = f();
        let made = MEASURED.with(Cell::get) - before;
        (result, made)
    }
}

thread_local! {
    /// Whether this thread is inside [`CountingAllocator::measure`].
    static MEASURING: Cell<bool> = const { Cell::new(false) };
    /// Allocations this thread made through a `CountingAllocator` while measuring. Both are
    /// const-initialised with no destructor, so reading them never allocates.
    static MEASURED: Cell<u64> = const { Cell::new(0) };
}

/// Counts one allocation for this thread when it is measuring.
fn count_measured() {
    if MEASURING.try_with(Cell::get).unwrap_or(false) {
        let _ = MEASURED.try_with(|c| c.set(c.get() + 1));
    }
}

impl Default for CountingAllocator {
    fn default() -> Self {
        Self::new()
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // The request counts towards `largest` before the system allocator answers, so a
        // request refused on this machine (and granted on one with more memory) still shows in
        // a test's bound (APIPE-33). A refusal moves nothing else.
        self.largest
            .fetch_max(layout.size() as u64, Ordering::Relaxed);
        // SAFETY: `layout` is the caller's, passed on unchanged; `GlobalAlloc::alloc`'s contract
        // (a non-zero size) is the caller's to keep, as it is for `System`.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.allocations.fetch_add(1, Ordering::Relaxed);
            self.live_bytes
                .fetch_add(layout.size() as u64, Ordering::Relaxed);
            count_measured();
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
        assert_eq!(allocator.largest_allocation(), 32);
        allocator.reset_largest();
        assert_eq!(allocator.largest_allocation(), 0);
    }

    /// APIPE-33: a request the system refuses still raises `largest`, and only `largest`. The
    /// size is near `isize::MAX`, which no host grants (overcommit included). Miri reports
    /// such a request rather than refusing it, so it runs natively only.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_refused_request_still_raises_largest() {
        let allocator = CountingAllocator::new();
        let size = (isize::MAX as usize) & !7;
        let layout = Layout::from_size_align(size, 8).unwrap();
        let before = allocator.report();
        // `black_box`, or an optimised build may assume the unused request succeeded.
        let ptr = std::hint::black_box(unsafe { GlobalAlloc::alloc(&allocator, layout) });
        if !ptr.is_null() {
            unsafe { GlobalAlloc::dealloc(&allocator, ptr, layout) };
            panic!("no host grants {size} bytes");
        }
        assert_eq!(allocator.largest_allocation(), size as u64);
        assert_eq!(allocator.report(), before);
    }

    #[test]
    fn the_measure_window_counts_only_the_calling_thread() {
        let allocator = CountingAllocator::new();
        let layout = Layout::from_size_align(16, 8).unwrap();
        let alloc = || {
            let ptr = unsafe { GlobalAlloc::alloc(&allocator, layout) };
            assert!(!ptr.is_null());
            unsafe { GlobalAlloc::dealloc(&allocator, ptr, layout) };
        };
        let ((), made) = allocator.measure(|| {
            alloc();
            alloc();
            std::thread::scope(|s| {
                s.spawn(alloc);
            });
        });
        assert_eq!(made, 2, "the other thread's allocation is not counted");
        assert_eq!(
            allocator.report().allocations,
            3,
            "the process total counts all three"
        );
        alloc();
        let ((), none) = allocator.measure(|| ());
        assert_eq!(none, 0, "outside the window nothing is counted");
        let ((), outer) = allocator.measure(|| {
            let ((), inner) = allocator.measure(alloc);
            assert_eq!(inner, 1);
            alloc();
        });
        assert_eq!(outer, 2, "an inner window counts in the outer one");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            allocator.measure(|| panic!("inside the window"))
        }));
        assert!(panicked.is_err());
        assert!(!MEASURING.with(Cell::get), "a panic restores the flag");
    }
    static ALLOCATOR: EucAllocator = EucAllocator::new();

    /// The allocator's counts for `tag` with this thread's counters added.
    fn stats(tag: MemTag) -> TagStats {
        flush_thread_counters();
        tag_stats(tag)
    }

    #[test]
    fn with_tag_nests_and_restores() {
        assert_eq!(current_tag(), MemTag::Untagged);
        let inner = with_tag(MemTag::Ecs, || {
            assert_eq!(current_tag(), MemTag::Ecs);
            with_tag(MemTag::Editor, current_tag)
        });
        assert_eq!(inner, MemTag::Editor);
        assert_eq!(current_tag(), MemTag::Untagged);
        let panicked = std::panic::catch_unwind(|| with_tag(MemTag::Tools, || panic!("inside")));
        assert!(panicked.is_err());
        assert_eq!(current_tag(), MemTag::Untagged, "restored after a panic");
    }

    #[test]
    fn free_charges_allocating_tag_across_threads() {
        let tag = MemTag(240);
        let before = stats(tag);
        let layout = Layout::from_size_align(256 * 1024, 64).unwrap();
        let block = std::thread::spawn(move || {
            let ptr = with_tag(tag, || {
                // SAFETY: the layout has a non-zero size.
                unsafe { ALLOCATOR.alloc(layout) }
            });
            assert!(!ptr.is_null());
            flush_thread_counters();
            ptr as usize
        })
        .join()
        .unwrap();
        let held = stats(tag);
        assert_eq!(held.allocations, before.allocations + 1);
        assert_eq!(held.live_bytes, before.live_bytes + 256 * 1024);
        // Freed on this thread, whose current tag is Untagged: the header charges `tag`.
        assert_eq!(current_tag(), MemTag::Untagged);
        // SAFETY: the other thread made this block with `layout` and nothing else frees it.
        unsafe { ALLOCATOR.dealloc(block as *mut u8, layout) };
        let after = stats(tag);
        assert_eq!(after.frees, before.frees + 1);
        assert_eq!(after.live_bytes, before.live_bytes);
    }

    /// MEM-24: the same for blocks with no header, each size and alignment, and for one that is
    /// resized under another tag, across the threshold and back.
    #[test]
    #[cfg_attr(any(miri, euc_web_memory), ignore = "no tagged spans in this build")]
    fn small_frees_and_resizes_charge_the_allocating_tag_across_threads() {
        let tag = MemTag(230);
        let before = stats(tag);
        let untagged = || stats(MemTag(231)).live_bytes;
        let other = untagged();
        let layouts: Vec<Layout> = [1, 8, 24, 100, 1_000, 9_000, 40_000, LARGE_ALLOCATION - 1]
            .into_iter()
            .flat_map(|size| {
                [1, 8, 16, 64, 4_096, 128 * 1024]
                    .map(|align| Layout::from_size_align(size, align).unwrap())
            })
            .filter(|layout| layout.size() != 0)
            .collect();
        let made: Vec<(usize, Layout)> = std::thread::scope(|s| {
            s.spawn(|| {
                let made = with_tag(tag, || {
                    layouts
                        .iter()
                        // SAFETY: the layouts have a non-zero size.
                        .map(|l| (unsafe { ALLOCATOR.alloc_zeroed(*l) }, *l))
                        .map(|(ptr, l)| (ptr.expose_provenance(), l))
                        .collect()
                });
                flush_thread_counters();
                made
            })
            .join()
            .unwrap()
        });
        let bytes: i64 = layouts.iter().map(|l| l.size() as i64).sum();
        assert_eq!(stats(tag).live_bytes, before.live_bytes + bytes);
        with_tag(MemTag(231), || {
            for (n, (address, layout)) in made.into_iter().enumerate() {
                let mut ptr = std::ptr::with_exposed_provenance_mut::<u8>(address);
                let mut layout = layout;
                assert!(
                    !ptr.is_null() && address % layout.align() == 0,
                    "{layout:?}"
                );
                // SAFETY: `ptr` is live with `layout` throughout, and freed once.
                unsafe {
                    assert!((0..layout.size()).all(|i| *ptr.add(i) == 0));
                    *ptr = n as u8;
                    for size in [layout.size() * 2, 3 * LARGE_ALLOCATION, 40, 90] {
                        let held = stats(tag).live_bytes;
                        ptr = ALLOCATOR.realloc(ptr, layout, size);
                        assert!(!ptr.is_null());
                        assert_eq!(ptr.addr() % layout.align(), 0, "{layout:?} to {size}");
                        assert_eq!(*ptr, n as u8);
                        assert_eq!(
                            stats(tag).live_bytes,
                            held + size as i64 - layout.size() as i64,
                            "{layout:?} to {size}"
                        );
                        layout = Layout::from_size_align(size, layout.align()).unwrap();
                    }
                    ALLOCATOR.dealloc(ptr, layout);
                }
            }
        });
        let after = stats(tag);
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(
            after.allocations,
            before.allocations + after.frees - before.frees
        );
        assert_eq!(untagged(), other, "nothing was charged to the freeing tag");
    }

    /// MEM-24: a full span's blocks move out to a header when they grow, new blocks get headers
    /// without asking the span each time, and the span is used again once it has room.
    #[cfg(not(any(
        miri,
        target_arch = "wasm32",
        euc_web_memory,
        euc_exact_tags,
        not(target_pointer_width = "64")
    )))]
    #[test]
    fn a_full_span_falls_back_to_headers_and_is_used_again() {
        use crate::segments::tests::{asked, spanned, RETRIED_AFTER};

        let tag = spanned(MemTag(232));
        let before = stats(tag);
        let layout = Layout::from_size_align(60_000, 8).unwrap();
        // SAFETY, for every call below: the layouts have a non-zero size, and each block is live
        // with the layout it is resized or freed with, once.
        let alloc = |layout| with_tag(tag, || unsafe { ALLOCATOR.alloc(layout) });
        let mut held = Vec::new();
        let first_outside = loop {
            let ptr = alloc(layout);
            assert!(!ptr.is_null());
            if segments::tag_of(ptr).is_none() {
                break ptr;
            }
            held.push(ptr);
        };
        assert!(held.len() > 500, "{} blocks filled it", held.len());
        // SAFETY: a live block in no span has a header.
        assert_eq!(unsafe { header_tag(first_outside) }, tag);

        // Closed: none of these asks the span.
        let asks = asked(tag);
        let small = Layout::from_size_align(200, 8).unwrap();
        let outside: Vec<_> = (0..1_000).map(|_| alloc(small)).collect();
        assert!(outside.iter().all(|p| segments::tag_of(*p).is_none()));
        assert_eq!(asked(tag), asks, "a closed span was asked");

        // A block of the span grows out of it and again, and is freed, all under another tag.
        let other = stats(MemTag(233)).live_bytes;
        with_tag(MemTag(233), || {
            let ptr = held.pop().unwrap();
            // SAFETY: as above.
            unsafe {
                std::slice::from_raw_parts_mut(ptr, 60_000).fill(9);
                let out = ALLOCATOR.realloc(ptr, layout, 61_000);
                assert!(!out.is_null());
                assert_eq!((segments::tag_of(out), header_tag(out)), (None, tag));
                let layout = Layout::from_size_align(61_000, 8).unwrap();
                let again = ALLOCATOR.realloc(out, layout, 62_000);
                assert!(!again.is_null());
                assert_eq!((segments::tag_of(again), header_tag(again)), (None, tag));
                assert!((0..60_000).all(|i| *again.add(i) == 9));
                let live = held.len() * 60_000 + 60_000 + outside.len() * 200 + 62_000;
                assert_eq!(stats(tag).live_bytes, before.live_bytes + live as i64);
                ALLOCATOR.dealloc(again, Layout::from_size_align(62_000, 8).unwrap());
            }
        });
        assert_eq!(stats(MemTag(233)).live_bytes, other);

        // SAFETY: as above.
        unsafe {
            ALLOCATOR.dealloc(first_outside, layout);
            for ptr in outside {
                ALLOCATOR.dealloc(ptr, small);
            }
            for ptr in held {
                ALLOCATOR.dealloc(ptr, layout);
            }
        }
        let back = (0..2 * RETRIED_AFTER).any(|_| {
            let ptr = alloc(small);
            let inside = segments::tag_of(ptr) == Some(tag);
            // SAFETY: as above.
            unsafe { ALLOCATOR.dealloc(ptr, small) };
            inside
        });
        assert!(back, "the span was never used again");
        let after = stats(tag);
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(
            after.allocations - before.allocations,
            after.frees - before.frees
        );
    }

    /// MEM-24: an alignment mimalloc serves from no arena takes a header at once, and leaves the
    /// tag's span open.
    #[cfg(not(any(
        miri,
        target_arch = "wasm32",
        euc_web_memory,
        euc_exact_tags,
        not(target_pointer_width = "64")
    )))]
    #[test]
    fn a_large_alignment_takes_a_header_and_leaves_the_span_open() {
        let tag = crate::segments::tests::spanned(MemTag(235));
        for (align, inside) in [(128 * 1024, None), (8, Some(tag))] {
            let layout = Layout::from_size_align(64, align).unwrap();
            // SAFETY: the layout has a non-zero size, and the block is freed once.
            unsafe {
                let ptr = with_tag(tag, || ALLOCATOR.alloc(layout));
                assert_eq!(segments::tag_of(ptr), inside, "alignment {align}");
                ALLOCATOR.dealloc(ptr, layout);
            }
        }
    }

    /// MEM-24: a zeroed block is zero when its memory held another block before.
    #[test]
    fn a_zeroed_block_is_zero_where_another_block_was() {
        let tag = MemTag(234);
        // Miri walks each byte.
        let blocks = if cfg!(miri) { 3 } else { 200 };
        with_tag(tag, || {
            for (size, align) in [(8, 8), (40, 8), (1_000, 16), (3_000, 64), (9_000, 4_096)] {
                let layout = Layout::from_size_align(size, align).unwrap();
                // SAFETY: the layout has a non-zero size; each block is live and `size` bytes
                // until it is freed, once.
                unsafe {
                    let dirty: Vec<_> = (0..blocks).map(|_| ALLOCATOR.alloc(layout)).collect();
                    for ptr in dirty {
                        ptr.write_bytes(0xAB, size);
                        ALLOCATOR.dealloc(ptr, layout);
                    }
                    let clean: Vec<_> = (0..blocks)
                        .map(|_| ALLOCATOR.alloc_zeroed(layout))
                        .collect();
                    for ptr in clean {
                        let bytes = std::slice::from_raw_parts(ptr, size);
                        assert!(bytes.iter().all(|b| *b == 0), "{size} bytes");
                        ALLOCATOR.dealloc(ptr, layout);
                    }
                }
            }
        });
    }

    #[test]
    fn large_allocation_header_round_trip() {
        let tag = MemTag(241);
        let before = stats(tag);
        for align in [8, 16, 64, 4096] {
            for size in [LARGE_ALLOCATION, 3 * LARGE_ALLOCATION + 5] {
                let layout = Layout::from_size_align(size, align).unwrap();
                let ptr = with_tag(tag, || {
                    // SAFETY: the layout has a non-zero size.
                    unsafe { ALLOCATOR.alloc_zeroed(layout) }
                });
                assert!(!ptr.is_null());
                assert_eq!(ptr as usize % align, 0, "align {align}");
                // SAFETY: `ptr` is a live large block of `size` zeroed bytes.
                unsafe {
                    assert_eq!(header_tag(ptr), tag);
                    let bytes = std::slice::from_raw_parts_mut(ptr, size);
                    assert!(bytes.iter().all(|b| *b == 0));
                    bytes[0] = 1;
                    bytes[size - 1] = 2;
                }
                // Grown on another tag: the block keeps the tag it was made with.
                let grown = with_tag(MemTag::Untagged, || {
                    // SAFETY: `ptr` is live with `layout`; the new size is non-zero.
                    unsafe { ALLOCATOR.realloc(ptr, layout, size * 2) }
                });
                assert!(!grown.is_null());
                assert_eq!(grown as usize % align, 0);
                let grown_layout = Layout::from_size_align(size * 2, align).unwrap();
                // SAFETY: `grown` is the live block of `grown_layout`, its first `size` bytes
                // copied from `ptr`.
                unsafe {
                    assert_eq!(header_tag(grown), tag);
                    assert_eq!((*grown, *grown.add(size - 1)), (1, 2));
                }
                assert_eq!(stats(tag).live_bytes, before.live_bytes + 2 * size as i64);
                // Shrunk below the threshold: no header any more, and the bytes still copied.
                let small = Layout::from_size_align(100, align).unwrap();
                let shrunk = with_tag(tag, || {
                    // SAFETY: `grown` is live with `grown_layout`; 100 is non-zero.
                    unsafe { ALLOCATOR.realloc(grown, grown_layout, 100) }
                });
                assert!(!shrunk.is_null());
                // SAFETY: `shrunk` is a live block of `small`, freed once here.
                unsafe {
                    assert_eq!(*shrunk, 1);
                    with_tag(tag, || ALLOCATOR.dealloc(shrunk, small));
                }
            }
        }
        let after = stats(tag);
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(after.allocations, before.allocations + 16);
        assert_eq!(after.frees, after.allocations);
    }

    #[test]
    fn plain_alloc_at_the_threshold_carries_a_header() {
        let tag = MemTag(244);
        let before = stats(tag);
        // `alloc`, not `alloc_zeroed`: each has its own threshold test.
        let layout = Layout::from_size_align(LARGE_ALLOCATION, 8).unwrap();
        let ptr = with_tag(tag, || {
            // SAFETY: the layout has a non-zero size.
            unsafe { ALLOCATOR.alloc(layout) }
        });
        assert!(!ptr.is_null());
        // SAFETY: `ptr` is a live block of `layout`, freed once on this thread.
        unsafe {
            assert_eq!(
                header_tag(ptr),
                tag,
                "a block of exactly the threshold is large"
            );
            ALLOCATOR.dealloc(ptr, layout);
        }
        let after = stats(tag);
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(
            after.frees,
            before.frees + 1,
            "the free charged the header's tag"
        );
    }

    #[test]
    fn small_allocations_are_counted_and_flushed() {
        let tag = MemTag(242);
        let before = stats(tag);
        let layout = Layout::from_size_align(24, 8).unwrap();
        let blocks: Vec<usize> = with_tag(tag, || {
            (0..300)
                // SAFETY: the layout has a non-zero size.
                .map(|_| unsafe { ALLOCATOR.alloc(layout) } as usize)
                .collect()
        });
        assert!(blocks.iter().all(|ptr| *ptr != 0));
        // Past the flush count, most are in the totals before this thread flushes.
        assert!(tag_stats(tag).allocations >= before.allocations + 256);
        assert_eq!(stats(tag).live_bytes, before.live_bytes + 300 * 24);
        for ptr in blocks {
            // SAFETY: each block was made with `layout` and is freed once.
            with_tag(tag, || unsafe { ALLOCATOR.dealloc(ptr as *mut u8, layout) });
        }
        let after = stats(tag);
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(after.frees, before.frees + 300);
    }

    #[test]
    fn allocation_inside_counting_is_not_counted() {
        let tag = MemTag(243);
        let before = stats(tag);
        let layout = Layout::from_size_align(64, 8).unwrap();
        // As if a signal handler allocated while this thread was counting.
        LOCAL.with(|local| local.busy.set(true));
        with_tag(tag, || {
            // SAFETY: the layout has a non-zero size, and the block is freed once.
            unsafe {
                let ptr = ALLOCATOR.alloc(layout);
                assert!(!ptr.is_null());
                ALLOCATOR.dealloc(ptr, layout);
            }
        });
        LOCAL.with(|local| local.busy.set(false));
        assert_eq!(stats(tag), before, "re-entered counting does nothing");
    }
}
