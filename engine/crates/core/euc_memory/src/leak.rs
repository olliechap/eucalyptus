//! Leak sampling (MEM-05), built with the `leak-sampling` feature, which only tools builds
//! turn on.
//!
//! With a sample rate N above 0, [`EucAllocator`](crate::EucAllocator) records one in N
//! allocations on each thread, and every allocation of [`LARGE_ALLOCATION`] bytes or more, into
//! a fixed live-set table keyed by address: its size, tag, the mark epoch it was made in and up
//! to [`MAX_FRAMES`] return addresses. A free removes its block from the table. [`LeakTracker::mark`]
//! starts a new epoch under a name; [`LeakTracker::diff`] groups the samples still live that were
//! made between two marks by call site and scales each by its rate, so a slow leak shows as a
//! site whose estimate grows from one diff to the next.
//!
//! With the rate at 0 an allocation costs one relaxed load and a branch, and a free one more
//! while the table is empty. A free while samples are live reads a lock-free count of the
//! samples whose home slot is its address's, and takes the table's lock only when that count is
//! above 0, so frees of unsampled blocks do not contend on it. The table stops taking samples at
//! three quarters full, so probe chains stay short. Setting the rate to 0 clears the table.
//! Nothing here allocates on the allocation path: the table is a static array behind a spin
//! lock, and a backtrace is walked into a stack buffer. Addresses are raw return addresses;
//! diagnostics names them.

use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::{MemTag, LARGE_ALLOCATION};

/// Return addresses kept per sample.
pub const MAX_FRAMES: usize = 16;
/// Slots in the live-set table.
pub const LEAK_CAPACITY: usize = 1 << 13;
/// Samples the table takes before it is full; a new sample past this is dropped and counted.
pub const LEAK_LIMIT: usize = LEAK_CAPACITY / 4 * 3;
/// Spins on the table's lock before a waiter yields its time slice.
const SPINS_BEFORE_YIELD: u32 = 64;

static RATE: AtomicU32 = AtomicU32::new(0);
/// Samples in the table, so a free skips the lock while it is empty.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static TAKEN: AtomicU64 = AtomicU64::new(0);
/// The current mark epoch: 0 before the first mark.
static EPOCH: AtomicU64 = AtomicU64::new(0);
static MARKS: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
/// Samples in the table per home slot, written under the lock and read without it, so a free
/// whose address has no sample at its home skips the lock.
static HOMES: [AtomicU32; LEAK_CAPACITY] = [const { AtomicU32::new(0) }; LEAK_CAPACITY];

#[derive(Clone, Copy)]
struct Sample {
    /// 0 for an empty slot.
    addr: usize,
    size: usize,
    /// How many allocations this sample stands for: the rate, or 1 for a large block.
    weight: u32,
    tag: MemTag,
    depth: u8,
    epoch: u64,
    frames: [usize; MAX_FRAMES],
}

const EMPTY: Sample = Sample {
    addr: 0,
    size: 0,
    weight: 0,
    tag: MemTag::Untagged,
    depth: 0,
    epoch: 0,
    frames: [0; MAX_FRAMES],
};

struct Table {
    lock: AtomicBool,
    slots: UnsafeCell<[Sample; LEAK_CAPACITY]>,
}

// SAFETY: `slots` is only reached through `with_table`, which holds `lock`.
unsafe impl Sync for Table {}

static TABLE: Table = Table {
    lock: AtomicBool::new(false),
    slots: UnsafeCell::new([EMPTY; LEAK_CAPACITY]),
};

/// Releases the table's lock when dropped, so no path out of `with_table` keeps it.
struct Unlock;

impl Drop for Unlock {
    fn drop(&mut self) {
        TABLE.lock.store(false, Ordering::Release);
    }
}

/// Runs `f` on the table with its lock held. `f` must not allocate: an allocation in it could
/// try to sample and spin on the lock forever.
fn with_table<R>(f: impl FnOnce(&mut [Sample; LEAK_CAPACITY]) -> R) -> R {
    let mut spins = 0u32;
    while TABLE
        .lock
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        spins += 1;
        if spins < SPINS_BEFORE_YIELD {
            std::hint::spin_loop();
        } else {
            // The holder may be descheduled; sched_yield and SwitchToThread allocate nothing.
            std::thread::yield_now();
        }
    }
    let _unlock = Unlock;
    // SAFETY: the lock is held, so no other reference to the slots exists.
    f(unsafe { &mut *TABLE.slots.get() })
}

/// The slot a block's address starts its probe at: the hash's top bits, as many as index the
/// table, so any capacity that is a power of two stays in range.
fn home(addr: usize) -> usize {
    const BITS: u32 = LEAK_CAPACITY.trailing_zeros();
    const _: () = assert!(LEAK_CAPACITY.is_power_of_two() && BITS > 0);
    ((addr as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - BITS)) as usize
}

/// Stores a sample, unless the table is full. `while_on` drops it instead when the rate is 0,
/// read under the lock: `set_sample_rate(0)` clears the table under the same lock, so a sample
/// taken before the rate changed cannot land after the clear.
fn insert_with(sample: Sample, while_on: bool) {
    let stored = with_table(|slots| {
        if while_on && RATE.load(Ordering::Relaxed) == 0 {
            return Some(false);
        }
        let start = home(sample.addr);
        let mut i = start;
        for _ in 0..LEAK_CAPACITY {
            if slots[i].addr == sample.addr {
                slots[i] = sample;
                return Some(false);
            }
            if slots[i].addr == 0 {
                if LIVE.load(Ordering::Relaxed) >= LEAK_LIMIT {
                    return None;
                }
                slots[i] = sample;
                HOMES[start].fetch_add(1, Ordering::Relaxed);
                LIVE.fetch_add(1, Ordering::Relaxed);
                return Some(true);
            }
            i = (i + 1) % LEAK_CAPACITY;
        }
        None
    });
    if stored.is_none() {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
fn insert(sample: Sample) {
    insert_with(sample, false);
}

/// Removes `addr`'s sample, keeping linear probing's chains whole (backward-shift delete).
fn remove(addr: usize) -> Option<Sample> {
    if HOMES[home(addr)].load(Ordering::Relaxed) == 0 {
        return None;
    }
    with_table(|slots| {
        let mut i = home(addr);
        let mut found = None;
        for _ in 0..LEAK_CAPACITY {
            if slots[i].addr == 0 {
                return None;
            }
            if slots[i].addr == addr {
                found = Some(i);
                break;
            }
            i = (i + 1) % LEAK_CAPACITY;
        }
        let mut hole = found?;
        let sample = slots[hole];
        slots[hole] = EMPTY;
        HOMES[home(addr)].fetch_sub(1, Ordering::Relaxed);
        LIVE.fetch_sub(1, Ordering::Relaxed);
        let mut j = hole;
        loop {
            j = (j + 1) % LEAK_CAPACITY;
            if slots[j].addr == 0 {
                break;
            }
            let k = home(slots[j].addr);
            // Move `j` into the hole unless its home lies cyclically in (hole, j].
            let stays = if hole <= j {
                hole < k && k <= j
            } else {
                hole < k || k <= j
            };
            if !stays {
                slots[hole] = slots[j];
                slots[j] = EMPTY;
                hole = j;
            }
        }
        Some(sample)
    })
}

thread_local! {
    /// Allocations until this thread's next sample.
    static COUNTDOWN: Cell<u32> = const { Cell::new(0) };
    /// Set while this thread records a sample, so what the backtrace allocates is not sampled.
    static SAMPLING: Cell<bool> = const { Cell::new(false) };
}

/// Called by the allocator after it made `addr`.
#[inline]
pub(crate) fn on_alloc(addr: *mut u8, size: usize, tag: MemTag) {
    let rate = RATE.load(Ordering::Relaxed);
    if rate == 0 {
        return;
    }
    sample_alloc(addr as usize, size, tag, rate);
}

#[cold]
fn sample_alloc(addr: usize, size: usize, tag: MemTag, rate: u32) {
    let weight = if size >= LARGE_ALLOCATION {
        1
    } else {
        let due = COUNTDOWN
            .try_with(|left| {
                let n = left.get();
                if n <= 1 {
                    left.set(rate);
                    true
                } else {
                    left.set(n - 1);
                    false
                }
            })
            .unwrap_or(false);
        if !due {
            return;
        }
        rate
    };
    if SAMPLING.try_with(|on| on.replace(true)).unwrap_or(true) {
        return;
    }
    let mut frames = [0; MAX_FRAMES];
    let depth = capture(&mut frames);
    insert_with(
        Sample {
            addr,
            size,
            weight,
            tag,
            depth: depth as u8,
            epoch: EPOCH.load(Ordering::Relaxed),
            frames,
        },
        true,
    );
    TAKEN.fetch_add(1, Ordering::Relaxed);
    let _ = SAMPLING.try_with(|on| on.set(false));
}

/// Called by the allocator before it frees `addr`.
#[inline]
pub(crate) fn on_free(addr: *mut u8) {
    if LIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    remove(addr as usize);
}

/// A sample taken out of the table while its block is resized.
pub(crate) struct Moving(Sample);

/// Called by the allocator before it resizes the block at `from`: takes its sample out, so a
/// block another thread is handed at `from` meanwhile keeps its own sample (MEM-12).
#[inline]
pub(crate) fn begin_move(from: *mut u8) -> Option<Moving> {
    if LIVE.load(Ordering::Relaxed) == 0 {
        return None;
    }
    remove(from as usize).map(Moving)
}

/// Called after the resize with where the block is now and its size: the new address and size,
/// or the old ones if the resize failed.
#[inline]
pub(crate) fn end_move(moving: Option<Moving>, at: *mut u8, size: usize) {
    if let Some(Moving(mut sample)) = moving {
        sample.addr = at as usize;
        sample.size = size;
        insert_with(sample, true);
    }
}

/// Walks the calling thread's stack into `frames`, skipping the sampler's own frames; returns
/// how many it filled. Allocates nothing.
// 32-bit ARM outside Apple unwinds with EHABI, where `_Unwind_GetIP` is a macro, not a symbol,
// so it takes the empty walk below.
#[cfg(all(
    unix,
    not(miri),
    not(target_os = "emscripten"),
    not(all(target_arch = "arm", not(target_vendor = "apple")))
))]
#[inline(never)]
fn capture(frames: &mut [usize; MAX_FRAMES]) -> usize {
    use std::ffi::{c_int, c_void};

    #[allow(non_camel_case_types)]
    type _Unwind_Trace_Fn = extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    // The unwinder std itself links on every Unix target (libgcc_s, or libunwind on Apple).
    unsafe extern "C" {
        fn _Unwind_Backtrace(trace: _Unwind_Trace_Fn, arg: *mut c_void) -> c_int;
        fn _Unwind_GetIP(ctx: *mut c_void) -> usize;
    }
    struct Walk<'a> {
        frames: &'a mut [usize; MAX_FRAMES],
        skip: usize,
        len: usize,
    }
    extern "C" fn step(ctx: *mut c_void, arg: *mut c_void) -> c_int {
        // SAFETY: `arg` is the `Walk` passed below, alive for the whole walk; `ctx` is the
        // unwinder's context for this frame.
        let walk = unsafe { &mut *arg.cast::<Walk>() };
        let ip = unsafe { _Unwind_GetIP(ctx) };
        if walk.skip > 0 {
            walk.skip -= 1;
            return 0;
        }
        if ip == 0 || walk.len == MAX_FRAMES {
            // Any value but _URC_NO_REASON stops the walk.
            return 5;
        }
        walk.frames[walk.len] = ip;
        walk.len += 1;
        0
    }
    let mut walk = Walk {
        frames,
        // `capture`, `sample_alloc` and the allocator's method (`on_alloc` is inlined); the
        // first frame kept is `__rust_alloc`, or the caller where that is inlined.
        skip: 3,
        len: 0,
    };
    // SAFETY: `step` matches the callback the unwinder expects and only touches `walk`.
    unsafe { _Unwind_Backtrace(step, (&raw mut walk).cast()) };
    walk.len
}

#[cfg(all(windows, not(miri)))]
#[inline(never)]
fn capture(frames: &mut [usize; MAX_FRAMES]) -> usize {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let mut raw = [std::ptr::null_mut(); MAX_FRAMES];
    // SAFETY: `raw` holds `MAX_FRAMES` pointers; the hash output is optional.
    let len = unsafe {
        RtlCaptureStackBackTrace(3, MAX_FRAMES as u32, raw.as_mut_ptr(), std::ptr::null_mut())
    };
    let len = usize::from(len).min(MAX_FRAMES);
    for (out, ip) in frames.iter_mut().zip(&raw[..len]) {
        *out = *ip as usize;
    }
    len
}

/// No walk: on targets with no unwinder this samples, and under Miri, which cannot call the
/// platform's unwinder, so the sampler's other paths can run there (MEM-16).
#[cfg(any(
    miri,
    not(any(
        windows,
        all(
            unix,
            not(target_os = "emscripten"),
            not(all(target_arch = "arm", not(target_vendor = "apple")))
        )
    ))
))]
fn capture(_: &mut [usize; MAX_FRAMES]) -> usize {
    0
}

/// One call site in a [`LeakTracker::diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeakSite {
    /// Return addresses, innermost first.
    pub frames: Vec<usize>,
    pub tag: MemTag,
    /// Live bytes the samples stand for: each sample's size times its weight.
    pub live_bytes_estimate: u64,
    pub live_count_estimate: u64,
    /// Samples behind the estimate.
    pub samples: u32,
}

/// What the sampler holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeakStats {
    pub sample_rate: u32,
    /// Samples live in the table.
    pub live_samples: usize,
    /// Samples taken since the process started.
    pub taken: u64,
    /// Samples dropped because the table held [`LEAK_LIMIT`] samples.
    pub dropped: u64,
    pub epoch: u64,
}

/// Leak sampling's controls and reports.
pub struct LeakTracker;

impl LeakTracker {
    /// Whether this build has the sampler (the `leak-sampling` feature).
    pub const BUILT: bool = true;

    /// Samples one in `rate` allocations from now on (`mem.leak_sample_rate`); 0 stops
    /// sampling and clears the samples taken, so frees stop looking for them.
    pub fn set_sample_rate(rate: u32) {
        RATE.store(rate, Ordering::Relaxed);
        if rate == 0 {
            Self::clear();
        }
    }

    /// Forgets every sample. The marks and counters stay.
    pub fn clear() {
        with_table(|slots| {
            for (slot, count) in slots.iter_mut().zip(&HOMES) {
                *slot = EMPTY;
                count.store(0, Ordering::Relaxed);
            }
            LIVE.store(0, Ordering::Relaxed);
        });
    }

    pub fn sample_rate() -> u32 {
        RATE.load(Ordering::Relaxed)
    }

    pub fn stats() -> LeakStats {
        LeakStats {
            sample_rate: Self::sample_rate(),
            live_samples: LIVE.load(Ordering::Relaxed),
            taken: TAKEN.load(Ordering::Relaxed),
            dropped: DROPPED.load(Ordering::Relaxed),
            epoch: EPOCH.load(Ordering::Relaxed),
        }
    }

    /// Starts a new epoch named `name`: samples taken from now on belong to it. Marking a name
    /// again moves it to now.
    pub fn mark(name: &str) {
        let mut marks = MARKS.lock().unwrap_or_else(PoisonError::into_inner);
        let epoch = EPOCH.fetch_add(1, Ordering::Relaxed) + 1;
        marks.retain(|(n, _)| n != name);
        marks.push((name.to_string(), epoch));
    }

    /// Every mark, oldest first.
    pub fn marks() -> Vec<(String, u64)> {
        MARKS.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Samples still live that were taken after mark `from` and before mark `to`, grouped by
    /// call site and tag, largest estimate first. `to` of `None` means now.
    pub fn diff(from: &str, to: Option<&str>) -> Result<Vec<LeakSite>, String> {
        let epoch = |name: &str| {
            MARKS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, e)| *e)
                .ok_or_else(|| format!("no leak mark {name}"))
        };
        let start = epoch(from)?;
        let end = match to {
            Some(to) => epoch(to)?,
            None => u64::MAX,
        };
        if end < start {
            return Err(format!("mark {from} is after mark {}", to.unwrap_or("now")));
        }
        // Room for every sample before the lock: nothing may allocate while it is held.
        let mut live: Vec<Sample> = Vec::with_capacity(LEAK_CAPACITY);
        with_table(|slots| {
            for sample in slots.iter() {
                if sample.addr != 0 && sample.epoch >= start && sample.epoch < end {
                    live.push(*sample);
                }
            }
        });
        let mut sites: Vec<LeakSite> = Vec::new();
        live.sort_by_key(|a| (a.frames, a.depth, a.tag.0));
        for sample in live {
            let frames = &sample.frames[..usize::from(sample.depth)];
            let bytes = sample.size as u64 * u64::from(sample.weight);
            match sites.last_mut() {
                Some(site) if site.frames == frames && site.tag == sample.tag => {
                    site.live_bytes_estimate += bytes;
                    site.live_count_estimate += u64::from(sample.weight);
                    site.samples += 1;
                }
                _ => sites.push(LeakSite {
                    frames: frames.to_vec(),
                    tag: sample.tag,
                    live_bytes_estimate: bytes,
                    live_count_estimate: u64::from(sample.weight),
                    samples: 1,
                }),
            }
        }
        sites.sort_by_key(|site| std::cmp::Reverse(site.live_bytes_estimate));
        Ok(sites)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is process-wide: the tests here take turns with it.
    static TURN: Mutex<()> = Mutex::new(());

    #[test]
    fn the_table_keeps_chains_whole_across_removes() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        // Addresses that share a home slot, then removing from the middle of the chain.
        let base = 0x1000_0000usize;
        let same: Vec<usize> = (1..200_000usize)
            .map(|n| base + n * 16)
            .filter(|a| home(*a) == home(base))
            .take(4)
            .collect();
        assert_eq!(same.len(), 4);
        for &addr in &same {
            insert(Sample {
                addr,
                size: 8,
                weight: 1,
                ..EMPTY
            });
        }
        assert!(remove(same[1]).is_some());
        for &addr in [same[0], same[2], same[3]].iter() {
            assert_eq!(remove(addr).map(|s| s.addr), Some(addr));
        }
        assert!(remove(same[1]).is_none());
    }

    /// MEM-16: the sampler's paths through `EucAllocator` at rate 1, on two threads, with the
    /// rate set to 0 part way; the Miri step runs it.
    #[test]
    fn sampled_allocations_reallocs_and_frees_on_two_threads() {
        use std::alloc::{GlobalAlloc, Layout};
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        static ALLOCATOR: crate::EucAllocator = crate::EucAllocator::new();
        let rounds = if cfg!(miri) { 3 } else { 64 };
        let taken = LeakTracker::stats().taken;
        LeakTracker::set_sample_rate(1);
        let stop_at = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for thread in 0..2 {
                let stop_at = &stop_at;
                scope.spawn(move || {
                    let layout = |size| Layout::from_size_align(size, 16).unwrap();
                    let large = LARGE_ALLOCATION + 64;
                    for round in 0..rounds {
                        if round == rounds / 2 {
                            // Both threads reach here; then one turns sampling off mid-run.
                            stop_at.wait();
                            if thread == 0 {
                                LeakTracker::set_sample_rate(0);
                            }
                        }
                        // SAFETY: each pointer comes from the call before with the layout
                        // passed on, and is freed once.
                        unsafe {
                            let p = ALLOCATOR.alloc(layout(64));
                            assert!(!p.is_null());
                            p.write(round as u8);
                            // Small to small, small to large, large to large, large to small.
                            let p = ALLOCATOR.realloc(p, layout(64), 128);
                            let p = ALLOCATOR.realloc(p, layout(128), large);
                            let p = ALLOCATOR.realloc(p, layout(large), 2 * large);
                            let p = ALLOCATOR.realloc(p, layout(2 * large), 96);
                            assert_eq!(p.read(), round as u8);
                            ALLOCATOR.dealloc(p, layout(96));
                        }
                    }
                });
            }
        });
        let stats = LeakTracker::stats();
        assert_eq!(stats.sample_rate, 0);
        assert_eq!(stats.live_samples, 0, "every sample was freed or cleared");
        assert!(stats.taken > taken, "the first rounds were sampled");
    }

    #[test]
    fn the_table_stops_at_its_limit_and_clears() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let base = 0x2000_0000usize;
        let before = DROPPED.load(Ordering::Relaxed);
        for n in 0..LEAK_CAPACITY {
            insert(Sample {
                addr: base + n * 64,
                size: 8,
                weight: 1,
                ..EMPTY
            });
        }
        assert!(LIVE.load(Ordering::Relaxed) <= LEAK_LIMIT);
        assert!(DROPPED.load(Ordering::Relaxed) - before >= (LEAK_CAPACITY - LEAK_LIMIT) as u64);
        // Replacing a live address still works at the limit.
        let live = LIVE.load(Ordering::Relaxed);
        insert(Sample {
            addr: base,
            size: 16,
            weight: 1,
            ..EMPTY
        });
        assert_eq!(LIVE.load(Ordering::Relaxed), live);
        LeakTracker::clear();
        assert_eq!(LIVE.load(Ordering::Relaxed), 0);
        assert!(HOMES.iter().all(|c| c.load(Ordering::Relaxed) == 0));
        assert!(remove(base).is_none());
    }
}
