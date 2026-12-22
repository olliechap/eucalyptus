//! Exact tags for small blocks with no header (MEM-24, MEMORY-D3): each tag has its own span of
//! one reserved stretch of address space, so a block's address says which tag made it.
//!
//! - The space is [`TAGS`] spans of [`SPAN`] bytes, reserved at the first small allocation and
//!   committed by mimalloc as a tag fills. A tag's span becomes an exclusive mimalloc arena, with
//!   a heap that allocates only there, at the tag's first small allocation.
//! - An exclusive arena never takes memory from the OS and mimalloc gives its pages to no other
//!   heap, not even those a finished thread left, so nothing in a tag's span is another tag's.
//! - [`alloc`] gives nothing when the space could not be reserved, when a tag has no span (past
//!   [`MAX_SPANS`] tags in use, or another thread is making it now), when the span is full, and
//!   for an alignment past 64 KiB. The allocator then makes the block with a header, as it does
//!   a large one, so its tag stays exact.
//! - A full span is closed: asking mimalloc again walks every page the thread holds there first,
//!   which can take 100 µs. Its tag's small blocks carry headers until one allocation in
//!   [`RETRY`] opens it again. Frees into a closed span work as always.
//! - Making a span calls only mimalloc's C code, which never calls Rust's global allocator.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};

use libmimalloc_sys as mi;

use crate::MemTag;

/// This build has tagged spans, so a small block with no header is in one.
pub const BUILT: bool = true;

const TAGS: usize = 256;
/// Address space per tag. Past it a tag's small blocks carry headers: slower, still exact.
/// mimalloc's own bookkeeping grows with it, and is paid once per tag in use.
const SPAN: usize = if cfg!(test) { 64 << 20 } else { 1 << 30 };
/// What the first span is aligned to: a huge page of any size mimalloc uses.
const ALIGN: usize = 32 << 20;
/// The largest alignment mimalloc serves from an arena.
const MAX_ALIGN: usize = 64 << 10;
/// A closed span is tried again once in this many of its tag's allocations.
const RETRY: u32 = 4096;
/// The alignment every mimalloc block has, whatever its size.
const WORD: usize = 8;
/// Tags that may have a span. mimalloc holds 160 arenas in all, and its default heap, which
/// backs every large block, needs some of them.
const MAX_SPANS: u32 = 128;

/// The first span's address; [`UNSET`] before the first small allocation, then [`BUSY`] while
/// one thread reserves the space, and [`NONE`] if that failed. The three are not addresses a
/// reservation can have.
static BASE: AtomicUsize = AtomicUsize::new(UNSET);
const UNSET: usize = 0;
const BUSY: usize = 1;
const NONE: usize = 2;

/// What each tag allocates from: null before its first use, [`no_heap`] while its heap is being
/// made, when it cannot be, and while its span is closed.
static HEAPS: [AtomicPtr<mi::mi_heap_t>; TAGS] = [const { AtomicPtr::new(null_mut()) }; TAGS];
/// Each tag's heap once made, open or closed. A heap is never deleted.
static MADE: [AtomicPtr<mi::mi_heap_t>; TAGS] = [const { AtomicPtr::new(null_mut()) }; TAGS];
/// Allocations each tag has asked of its closed span.
static CLOSED: [AtomicU32; TAGS] = [const { AtomicU32::new(0) }; TAGS];
static SPANS: AtomicU32 = AtomicU32::new(0);

/// Marks a tag with no heap to use: never read through.
fn no_heap() -> *mut mi::mi_heap_t {
    std::ptr::without_provenance_mut(1)
}

/// The tag whose span holds `ptr`, or `None` when it is in no span: that block has a header.
#[inline]
pub fn tag_of(ptr: *mut u8) -> Option<MemTag> {
    // A thread that was handed a block sees the base it was made under: whatever handed it over
    // orders the two.
    let base = BASE.load(Ordering::Relaxed);
    if base <= NONE {
        return None;
    }
    let tag = ptr.addr().wrapping_sub(base) / SPAN;
    (tag < TAGS).then_some(MemTag(tag as u8))
}

#[inline]
fn heap(tag: MemTag) -> Option<*mut mi::mi_heap_t> {
    let heap = HEAPS[usize::from(tag.0)].load(Ordering::Acquire);
    if heap.is_null() {
        return make(tag);
    }
    if heap == no_heap() {
        return reopen(tag);
    }
    Some(heap)
}

/// `tag`'s heap when its span is closed and it is time to try it again, which opens it.
#[cold]
fn reopen(tag: MemTag) -> Option<*mut mi::mi_heap_t> {
    let t = usize::from(tag.0);
    let heap = MADE[t].load(Ordering::Acquire);
    if heap.is_null() || CLOSED[t].fetch_add(1, Ordering::Relaxed) % RETRY != RETRY - 1 {
        return None;
    }
    HEAPS[t].store(heap, Ordering::Release);
    Some(heap)
}

/// Closes `tag`'s span after its heap refused a block.
#[cold]
fn close(tag: MemTag) {
    HEAPS[usize::from(tag.0)].store(no_heap(), Ordering::Release);
}

/// How many tags have a span.
pub fn count() -> usize {
    MADE.iter()
        .filter(|heap| !heap.load(Ordering::Relaxed).is_null())
        .count()
}

/// A block of `size` bytes in `tag`'s span, zeroed when asked, or null: the caller then makes it
/// another way.
#[inline]
pub fn alloc(tag: MemTag, size: usize, align: usize, zeroed: bool) -> *mut u8 {
    if align > MAX_ALIGN {
        return null_mut();
    }
    let Some(heap) = heap(tag) else {
        return null_mut();
    };
    #[cfg(test)]
    tests::ASKED[usize::from(tag.0)].fetch_add(1, Ordering::Relaxed);
    // SAFETY: `heap` is a live heap (none is ever deleted) that any thread may allocate from,
    // and `align` is a `Layout`'s, a power of two.
    let block = unsafe {
        match (align <= WORD, zeroed) {
            (true, false) => mi::mi_heap_malloc(heap, size),
            (true, true) => mi::mi_heap_zalloc(heap, size),
            (false, false) => mi::mi_heap_malloc_aligned(heap, size, align),
            (false, true) => mi::mi_heap_zalloc_aligned(heap, size, align),
        }
    };
    if block.is_null() {
        close(tag);
    }
    block.cast()
}

/// Frees a block of any span, on any thread.
///
/// # Safety
///
/// `ptr` came from [`alloc`] or [`realloc`] and is not used again.
#[inline]
pub unsafe fn free(ptr: *mut u8) {
    // SAFETY: the caller's contract; mimalloc finds the block's page from its address.
    unsafe { mi::mi_free(ptr.cast()) }
}

/// Resizes a block of `tag`'s span within the span, or returns null and leaves it as it was.
///
/// # Safety
///
/// `ptr` is live, from [`alloc`] or [`realloc`] with this `tag` and `align`, and not used again
/// when the result is not null.
#[inline]
pub unsafe fn realloc(tag: MemTag, ptr: *mut u8, size: usize, align: usize) -> *mut u8 {
    let Some(heap) = heap(tag) else {
        return null_mut();
    };
    #[cfg(test)]
    tests::ASKED[usize::from(tag.0)].fetch_add(1, Ordering::Relaxed);
    // SAFETY: `heap` as in `alloc`; the block is the caller's, live. Its alignment is at most
    // `MAX_ALIGN`, or `alloc` would not have made it.
    let moved = unsafe { mi::mi_heap_realloc_aligned(heap, ptr.cast(), size, align) };
    if moved.is_null() {
        close(tag);
    }
    moved.cast()
}

/// Makes `tag`'s span and heap, or gives `None` while another thread is making them or when they
/// cannot be made. Waits for no one, so an allocation never blocks here.
#[cold]
fn make(tag: MemTag) -> Option<*mut mi::mi_heap_t> {
    let slot = &HEAPS[usize::from(tag.0)];
    let base = match BASE.load(Ordering::Acquire) {
        UNSET => reserve()?,
        BUSY => return None,
        NONE => {
            slot.store(no_heap(), Ordering::Release);
            return None;
        }
        base => base,
    };
    slot.compare_exchange(null_mut(), no_heap(), Ordering::AcqRel, Ordering::Acquire)
        .ok()?;
    if SPANS.fetch_add(1, Ordering::Relaxed) >= MAX_SPANS {
        // The slot keeps `no_heap`: this tag's small blocks carry headers.
        return None;
    }
    let mut arena = null_mut();
    let start =
        std::ptr::with_exposed_provenance::<std::ffi::c_void>(base + usize::from(tag.0) * SPAN);
    // SAFETY: the span is inside our own reservation, aligned to `ALIGN`, reserved and not
    // committed, reads as zero once committed, and only the thread that took the slot hands it
    // over, once. The heap is made in the arena that call made.
    let heap = unsafe {
        if !mi::mi_manage_os_memory_ex(start, SPAN, false, false, true, -1, true, &mut arena) {
            return None;
        }
        mi::mi_heap_new_in_arena(arena)
    };
    if heap.is_null() {
        return None;
    }
    MADE[usize::from(tag.0)].store(heap, Ordering::Release);
    slot.store(heap, Ordering::Release);
    Some(heap)
}

/// Reserves the address space for every span once. `None` on the threads that lose the race, and
/// when the OS refuses.
fn reserve() -> Option<usize> {
    BASE.compare_exchange(UNSET, BUSY, Ordering::AcqRel, Ordering::Acquire)
        .ok()?;
    let base = crate::r#virtual::reserve_address_space(TAGS * SPAN + ALIGN)
        .map(|ptr| ptr.as_ptr().expose_provenance().next_multiple_of(ALIGN));
    BASE.store(base.unwrap_or(NONE), Ordering::Release);
    base
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// How often each tag's heap was asked for a block.
    pub static ASKED: [AtomicU32; TAGS] = [const { AtomicU32::new(0) }; TAGS];

    /// `tag`, its span made here if no one has. Another test may be reserving the space at this
    /// moment, so the first try can lose.
    pub fn spanned(tag: MemTag) -> MemTag {
        for _ in 0..5_000 {
            let ptr = alloc(tag, 16, 8, false);
            if !ptr.is_null() {
                // SAFETY: made just now, freed once.
                unsafe { free(ptr) };
                return tag;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("no span for a tag: this host refused {TAGS} spans of address space");
    }

    #[cfg(not(euc_exact_tags))]
    pub fn asked(tag: MemTag) -> u32 {
        ASKED[usize::from(tag.0)].load(Ordering::Relaxed)
    }

    #[cfg(not(euc_exact_tags))]
    pub const RETRIED_AFTER: u32 = RETRY;

    /// MEM-24's first gate, on an arena of the smallest size: an exclusive arena that is full
    /// refuses every size and alignment rather than taking memory from the OS, and works again
    /// after a free.
    #[test]
    fn a_full_exclusive_arena_never_falls_back_to_the_os() {
        const BYTES: usize = 64 << 20;
        let space = crate::r#virtual::reserve_address_space(BYTES + ALIGN).unwrap();
        let base = space.as_ptr().expose_provenance().next_multiple_of(ALIGN);
        let inside = |ptr: *mut u8| (base..base + BYTES).contains(&ptr.addr());
        let mut arena = null_mut();
        // SAFETY: as in `make`, for a reservation of this test's own.
        let heap = unsafe {
            assert!(mi::mi_manage_os_memory_ex(
                std::ptr::with_exposed_provenance(base),
                BYTES,
                false,
                false,
                true,
                -1,
                true,
                &mut arena
            ));
            mi::mi_heap_new_in_arena(arena)
        };
        assert!(!heap.is_null());
        // SAFETY: `heap` is live, and every block below is freed at most once.
        let fill = |size: usize, align: usize| -> Vec<*mut u8> {
            std::iter::from_fn(|| {
                let ptr: *mut u8 = unsafe { mi::mi_heap_malloc_aligned(heap, size, align) }.cast();
                (!ptr.is_null()).then_some(ptr)
            })
            .inspect(|ptr| assert!(inside(*ptr), "{size} bytes at {ptr:p}, outside the arena"))
            .collect()
        };
        let big = fill(60_000, 8);
        assert!(big.len() > 500, "{} blocks filled it", big.len());
        for (size, align) in [(16, 8), (1_000, 8), (8_000, 16), (64, 4_096), (65_535, 8)] {
            fill(size, align);
        }
        for align in [8, 64, 4_096, 65_536, 1 << 20] {
            assert!(fill(300, align).is_empty(), "alignment {align}");
        }
        for ptr in big {
            // SAFETY: from `heap`, freed once.
            unsafe { mi::mi_free(ptr.cast()) };
        }
        assert!(!fill(60_000, 8).is_empty(), "the arena is usable again");
    }

    /// MEM-24's second gate: the pages of threads that ended stay their tag's. Their blocks are
    /// freed on other threads, which allocate under both tags as they do, and every block stays
    /// in its own tag's span.
    #[test]
    fn a_finished_threads_pages_stay_in_their_tags_span() {
        const BLOCKS: usize = 4_000;
        let (a, b) = (spanned(MemTag(250)), spanned(MemTag(251)));
        let size = |i: usize| 16 + i * 37 % 3_000;
        let make = move |tag: MemTag| -> Vec<usize> {
            (0..BLOCKS)
                .map(|i| {
                    let ptr = alloc(tag, size(i), 8, false);
                    assert_eq!(tag_of(ptr), Some(tag));
                    ptr.expose_provenance()
                })
                .collect()
        };
        for _ in 0..4 {
            let left: Vec<Vec<usize>> = std::thread::scope(|s| {
                let runs: Vec<_> = (0..4)
                    .map(|n| s.spawn(move || make(if n % 2 == 0 { a } else { b })))
                    .collect();
                runs.into_iter().map(|run| run.join().unwrap()).collect()
            });
            std::thread::scope(|s| {
                for (n, blocks) in left.into_iter().enumerate() {
                    s.spawn(move || {
                        let other = if n % 2 == 0 { b } else { a };
                        for (i, block) in blocks.into_iter().enumerate() {
                            // SAFETY: the block is live and freed once, here.
                            unsafe { free(std::ptr::with_exposed_provenance_mut(block)) };
                            for tag in [a, b, other] {
                                let ptr = alloc(tag, size(i * 7), 8, false);
                                assert_eq!(tag_of(ptr), Some(tag));
                                // SAFETY: made just now, freed once.
                                unsafe { free(ptr) };
                            }
                        }
                    });
                }
            });
        }
    }
}
