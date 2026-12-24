//! Scoped jobs: [`JobSystem::scope`] and [`JobSystem::join`] run jobs that borrow the caller's
//! data, and return only once every one of them has finished. ECS parallel waves run on it.
//!
//! The soundness argument is the one `std::thread::scope` makes. A scope counts the jobs it
//! spawned and does not return until the count is zero, so nothing a job borrows can end while
//! the job runs. The waiting thread runs queued jobs meanwhile, so a scope inside a job cannot
//! starve a small pool. A panic in any job is kept and resumed in the caller after every job has
//! finished.
//!
//! "Does not return" covers unwinding. The wait calls the installed [`crate::ProfilerHooks`],
//! which are a caller's code and may panic, so two things hold the scope: the pool stops a
//! hook's panic where it happens, and a drop guard in [`JobSystem::scope`] finishes the wait on
//! any unwind that still gets out.

use std::any::Any;
use std::marker::PhantomData;
use std::mem::{ManuallyDrop, MaybeUninit};
use std::ops::Range;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use euc_memory::MemTag;

use crate::{discard, lock, Job, JobDesc, JobSystem, Shared, TaskPriority, WaitSpan, Work};

/// The job `parallel_for` and `parallel_chunks_mut` spawn.
const PARALLEL_DESC: JobDesc = JobDesc {
    name: "euc.kernel.parallel",
    priority: TaskPriority::Normal,
    tag: MemTag::Kernel,
};

/// How many times a scope's caller looks for its jobs' end, and for queued work to run, before
/// it parks (KERN-36), with [`SCOPE_SPIN_PAUSES`] spin-loop hints between looks: at most 8,192
/// hints, about 0.35 ms on recent x86 cores where a hint is about 140 cycles, and less where it
/// is shorter. Only on a pool with workers and more than one CPU ([`scope_spin_rounds`]).
const SCOPE_SPIN_ROUNDS: usize = 256;
const SCOPE_SPIN_PAUSES: usize = 32;

/// The spin rounds a pool of `workers` on `parallelism` CPUs uses: none with no workers (the
/// caller runs every job itself, and nothing else could finish one) or with one CPU (the spin
/// would hold the only core the workers need to finish), [`SCOPE_SPIN_ROUNDS`] otherwise.
pub(crate) fn scope_spin_rounds(workers: usize, parallelism: usize) -> usize {
    if workers == 0 || parallelism <= 1 {
        0
    } else {
        SCOPE_SPIN_ROUNDS
    }
}

/// How many finished scopes' states a pool keeps for reuse (KERN-31). Each nested scope that
/// runs at once takes one, so this is the depth a warm pool serves without allocating.
pub(crate) const SCOPE_STATES_KEPT: usize = 64;

/// The jobs a scope waits on, and the first panic among them.
#[derive(Default)]
pub(crate) struct ScopeState {
    pending: Mutex<usize>,
    done: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

impl ScopeState {
    /// Keeps a job's panic, the first one only, where the scope resumes it.
    fn keep_panic(&self, shared: &Shared, payload: Box<dyn Any + Send>) {
        shared.panicked.fetch_add(1, Ordering::Relaxed);
        let mut first = lock(&self.panic);
        if first.is_none() {
            *first = Some(payload);
        } else {
            // Outside the lock, and where the payload's own drop cannot unwind past the count
            // that is lowered next.
            drop(first);
            discard(payload);
        }
    }

    /// Counts one job of the scope as finished, and wakes the scope when it was the last.
    fn lower(&self) {
        let mut pending = lock(&self.pending);
        *pending -= 1;
        if *pending == 0 {
            self.done.notify_all();
        }
    }
}

impl Shared {
    /// A scope state with nothing pending and no panic: a kept one, or a new one.
    fn take_scope_state(&self) -> Arc<ScopeState> {
        lock(&self.scope_states).pop().unwrap_or_default()
    }

    /// Keeps `state` for the next scope, at most [`SCOPE_STATES_KEPT`]; past that it drops it.
    /// Called once the scope's count is zero. It cannot unwind: `lock` recovers a poisoned
    /// mutex, a panic left in the state is dropped through `discard`, and the push stays within
    /// the capacity the pool made. Its `debug_assert` holds, as nothing is pending by then.
    fn keep_scope_state(&self, state: Arc<ScopeState>) {
        // A job that lowered the count last may still hold its clone: it drops it at the very
        // next step (`Part::run`, `Scope::spawn`'s job), so this waits only for that step,
        // never for the job's code. Kept states are then held by the pool alone, so a warm
        // scope never allocates one (KERN-31).
        //
        // The spin yields rather than parks. That assumes every thread of the pool runs at the
        // same scheduling priority, as they do today: the holder only has to be scheduled for one
        // step. If the kernel ever raises the priority of the main thread or of some workers
        // (MMCSS on Windows, `SCHED_FIFO`), a higher-priority spinner on one core could starve
        // a lower-priority holder; this should then spin a bounded number of times and park.
        while Arc::strong_count(&state) != 1 {
            std::thread::yield_now();
        }
        // Taken first, so the payload's drop runs outside the state's lock.
        let payload = lock(&state.panic).take();
        if let Some(payload) = payload {
            discard(payload);
        }
        debug_assert_eq!(*lock(&state.pending), 0);
        let mut kept = lock(&self.scope_states);
        if kept.len() < SCOPE_STATES_KEPT && kept.len() < kept.capacity() {
            kept.push(state);
        }
    }
}

/// One part of a batch, queued as a job without a box (KERN-31): `call(batch, index)` runs
/// part `index` of the batch that `batch` points at, and the part then lowers its scope's count.
pub(crate) struct Part {
    call: unsafe fn(*const (), usize),
    batch: *const (),
    index: usize,
    state: Arc<ScopeState>,
}

#[allow(unsafe_code)]
// SAFETY: `batch` points at a batch that is `Sync` (`spawn_parts` asks for it), so calling
// `call` on it from another thread is what sharing a `&` of it would allow; the pointer is
// only read through `call`, whose contract `spawn_parts` states.
unsafe impl Send for Part {}

impl Part {
    /// Runs the part, keeps its panic for the scope, and lowers the scope's count. It never
    /// unwinds.
    pub(crate) fn run(self, shared: &Shared) {
        let Self {
            call,
            batch,
            index,
            state,
        } = self;
        #[allow(unsafe_code)]
        // SAFETY: `spawn_parts`'s caller promised that `call(batch, index)` is sound once for
        // each index it queued, and this part is that index's only job. The scope that queued
        // it is still waiting, since this part's count is not yet lowered, so the batch lives.
        let ran = catch_unwind(AssertUnwindSafe(|| unsafe { call(batch, index) }));
        if let Err(payload) = ran {
            state.keep_panic(shared, payload);
        }
        // `call` has returned, and no reference into the batch outlives it: only the raw
        // pointer, which is not used again, and owned values. The scope may return, and free
        // the batch, as soon as the count reaches zero.
        state.lower();
        // At once: the scope's end waits for this clone to go (`keep_scope_state`).
        drop(state);
        #[cfg(test)]
        tests::after_count_lowered(PARALLEL_DESC.name);
    }
}

/// The bytes a scoped closure may take to be held in its job rather than in a box (KERN-34).
/// The ECS wave's closure (a name, two `&mut`, the system's box and the timing function) is
/// about 56.
pub const INLINE_JOB_BYTES: usize = 64;

/// Whether a closure of type `F` goes in an [`InlineJob`]'s slot.
const fn fits_inline<F>() -> bool {
    std::mem::size_of::<F>() <= INLINE_JOB_BYTES && std::mem::align_of::<F>() <= 16
}

/// The slot: bytes, never `u8`s, so moving the job that holds it (the queue moves every job)
/// carries the closure's pointers with their provenance, and so the bytes left after the closure
/// was read out are assumed to hold nothing.
#[repr(C, align(16))]
struct Slot([MaybeUninit<u8>; INLINE_JOB_BYTES]);

/// A scoped job whose closure is held in the job (KERN-34): `Scope::spawn` with no box. Like
/// [`Part`], it holds its scope's state and lowers the count itself once the closure has run.
///
/// The obligations it keeps, each tested in this file's tests (`xtask miri` runs them):
/// - `new` writes the closure into the slot once, for a type that [`fits_inline`]. Its `F: Send`
///   bound is what makes the job `Send`: the job opts out of the automatic `Send` (`not_send`)
///   and states it below, so a later constructor without the bound cannot make it `Send`
///   silently.
/// - `run` reads the closure out once through `call`, which runs it, so it is dropped inside
///   `call`, and only then lowers the count, outside `call`. After that the job touches only
///   owned values, and the slot, being `MaybeUninit`, is not assumed to hold anything, so what
///   the closure borrowed may be freed (the argument `MaybeDangling` makes for the boxed path).
/// - A job dropped unrun drops its closure through `drop`, as the boxed path drops its box: it
///   is dropped while its scope still waits (its count never came down), so what the closure
///   borrows is alive. The pool runs every job, so this is for completeness.
pub(crate) struct InlineJob {
    slot: Slot,
    /// Reads an `F` out of the slot and calls it.
    call: unsafe fn(*mut u8),
    /// Drops the `F` in the slot, for a job that never ran.
    drop: unsafe fn(*mut u8),
    /// True once `call` has taken the closure, so `Drop` leaves the slot alone.
    taken: bool,
    state: Arc<ScopeState>,
    /// Not `Send` by itself: the bytes would be, whatever closure they hold.
    not_send: PhantomData<*mut ()>,
}

#[allow(unsafe_code)]
// SAFETY: the only closure an `InlineJob` holds is the one `new` wrote, and `new` requires `F:
// Send` (as do `Scope::spawn` and `Scope::spawn_inline`, its only callers), so moving the job to
// a worker moves a `Send` closure; the other fields are `Send` (fn pointers, a bool, an `Arc` of
// a `Sync` state). Nothing requires `Sync`: a queue lane owns its jobs.
unsafe impl Send for InlineJob {}

/// Reads the `F` out of `slot` and runs it.
///
/// # Safety
///
/// `slot` holds an initialised `F` that nothing reads again.
#[allow(unsafe_code)]
unsafe fn call_inline<F: FnOnce()>(slot: *mut u8) {
    // SAFETY: the caller's promise; the slot is aligned for `F` (`fits_inline`).
    let f = unsafe { slot.cast::<F>().read() };
    f();
}

/// Drops the `F` in `slot`.
///
/// # Safety
///
/// As [`call_inline`].
#[allow(unsafe_code)]
unsafe fn drop_inline<F>(slot: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { slot.cast::<F>().drop_in_place() };
}

impl InlineJob {
    /// Holds `f` in a new job of the scope whose state is `state`.
    ///
    /// # Safety
    ///
    /// The job forgets `F`'s lifetime. The caller raised the scope's count for it, and the scope
    /// does not return until the count is back to zero, which `run` does only after `f` has run
    /// and been dropped; the job must go to the pool, which runs it.
    #[allow(unsafe_code)]
    pub(crate) unsafe fn new<F: FnOnce() + Send>(f: F, state: Arc<ScopeState>) -> Self {
        // Not a `const` check: `spawn` instantiates this for every closure type and only calls it
        // for one that fits. A constant, so it folds away.
        assert!(fits_inline::<F>(), "an inline job's closure fits its slot");
        let mut slot = Slot([MaybeUninit::uninit(); INLINE_JOB_BYTES]);
        // SAFETY: the slot is at least `size_of::<F>()` bytes and aligned to 16, which is at
        // least `align_of::<F>()` (`fits_inline`); it is written once, here.
        unsafe { slot.0.as_mut_ptr().cast::<F>().write(f) };
        Self {
            slot,
            call: call_inline::<F>,
            drop: drop_inline::<F>,
            taken: false,
            state,
            not_send: PhantomData,
        }
    }

    /// Runs the closure, keeps its panic for the scope, and lowers the scope's count. It never
    /// unwinds.
    pub(crate) fn run(mut self, shared: &Shared, name: &'static str) {
        let call = self.call;
        // Before the call: once `call` starts, the closure is out of the slot, even if it panics.
        self.taken = true;
        let slot = self.slot.0.as_mut_ptr().cast::<u8>();
        #[allow(unsafe_code)]
        // SAFETY: `new` wrote an `F` that `call` reads, and `taken` (now true, and checked by
        // `Drop`) keeps anything else from reading it. The scope still waits, since the count
        // is not yet lowered, so what `F` borrows lives.
        let ran = catch_unwind(AssertUnwindSafe(|| unsafe { call(slot) }));
        if let Err(payload) = ran {
            self.state.keep_panic(shared, payload);
        }
        // `call` has returned and the closure was dropped in it: no reference it held is in use.
        self.state.lower();
        // At once, with the state's clone: the scope's end waits for it (`keep_scope_state`).
        drop(self);
        #[cfg(test)]
        tests::after_count_lowered(name);
        #[cfg(not(test))]
        let _ = name;
    }
}

impl Drop for InlineJob {
    fn drop(&mut self) {
        if !self.taken {
            #[allow(unsafe_code)]
            // SAFETY: `new` wrote an `F`, and `run` did not take it, or `taken` would be true.
            // A job dropped unrun is dropped while its scope still waits, so what it borrows is
            // alive.
            unsafe {
                (self.drop)(self.slot.0.as_mut_ptr().cast::<u8>());
            }
        }
    }
}

/// Spawns jobs that may borrow anything that outlives the scope. Made by [`JobSystem::scope`].
pub struct Scope<'scope, 'env: 'scope> {
    jobs: &'scope JobSystem,
    state: Arc<ScopeState>,
    // Invariant in both lifetimes, as in `std::thread::Scope`, so neither can be shortened or
    // lengthened to let a job outlive what it borrows.
    scope: PhantomData<&'scope mut &'scope ()>,
    env: PhantomData<&'env mut &'env ()>,
}

impl<'scope> Scope<'scope, '_> {
    /// Runs `f` as a job. It may borrow data the scope's caller owns, and may spawn more jobs on
    /// this scope. With no workers it runs now, on this thread.
    ///
    /// The closure is held in the job itself when it fits the inline slot
    /// ([`INLINE_JOB_BYTES`] bytes, aligned to at most 16), so a warm, reserved pool queues it
    /// without allocating (KERN-34). A larger closure goes in a box, counted in
    /// [`JobStats::boxed_spawns`](crate::JobStats::boxed_spawns); [`Scope::spawn_inline`]
    /// refuses one at compile time instead.
    pub fn spawn<F: FnOnce() + Send + 'scope>(&'scope self, desc: JobDesc, f: F) {
        *lock(&self.state.pending) += 1;
        if fits_inline::<F>() {
            self.enqueue_inline(desc, f);
            return;
        }
        self.jobs
            .shared
            .boxed_spawns
            .fetch_add(1, Ordering::Relaxed);
        let state = Arc::clone(&self.state);
        let shared = Arc::clone(&self.jobs.shared);
        // `f`'s borrows end when the count below reaches zero, which is before this closure
        // returns, so the closure must not hold them as plain references (see `MaybeDangling`).
        let f = MaybeDangling::new(f);
        #[cfg(test)]
        let name = desc.name;
        let job = move || {
            let f = f.into_inner();
            if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
                state.keep_panic(&shared, payload);
            }
            // `f` has run and been dropped, with everything it borrowed. Only owned values are
            // used from here on, so the scope may return as soon as the count reaches zero.
            state.lower();
            // At once: the scope's end waits for this clone to go (`keep_scope_state`).
            drop(state);
            // A test can hold the job here, in the tail the scope no longer waits for.
            #[cfg(test)]
            tests::after_count_lowered(name);
        };
        let job: Box<dyn FnOnce() + Send + 'scope> = Box::new(job);
        #[allow(unsafe_code)]
        // SAFETY: only the trait object's lifetime changes, which leaves its layout alone. The
        // job may borrow data that lives for `'scope`, and `JobSystem::scope` does not return,
        // even by unwinding, until `pending` is back to zero. `pending` went up above, before
        // the job could run, and the job lowers it only after `f` has run and been dropped.
        //
        // Unwinding: `scope` catches a panic in its closure, and each job catches its own. The
        // other code a caller can make panic in there is the installed `ProfilerHooks`, a safe
        // trait: `wait_begin` and `wait_end` around the scope's wait, `job_begin` and `job_end`
        // around every job the waiting thread or a worker runs, and `park` and `unpark` on the
        // workers. The pool calls each through `crate::hook`, which stops the panic there, and
        // drops the hooks and a job's panic payload the same way. Should anything still unwind
        // out of the wait, `scope`'s `WaitForJobs` guard finishes the wait before the unwind
        // leaves `scope`'s frame, and a panic that got out of the guard then would be a double
        // panic, which aborts. On the normal path the guard finds nothing pending, waits for
        // the last job to drop its clone of the state, and keeps the state. It cannot unwind on
        // either path: `finish_scope` only takes `lock`, which recovers a poisoned mutex, and
        // calls `help`, which runs jobs through `Job::run`; `keep_scope_state` only yields,
        // takes `lock`, drops a payload through `discard` and pushes within the capacity the
        // pool made (its one `debug_assert` aside, which holds once nothing is pending).
        //
        // The job's own tail, after the count is lowered, runs while the caller may already be
        // freeing what `f` borrowed. It touches only owned values, and it holds `f` in a
        // `MaybeDangling`, so no reference of `f`'s is an argument of a call still in progress
        // then. Miri found that one (`xtask miri` runs this file's tests).
        //
        // The pool cannot drop the job unrun meanwhile: it is borrowed for `'scope`, so it is
        // not dropped; a queued job is always run (a dropping pool drains its queue first); and
        // `Job::run` runs the job even when `job_begin` panics.
        let job: Box<dyn FnOnce() + Send + 'static> = unsafe { std::mem::transmute(job) };
        // No completion: the scope counts its jobs, so it needs no handle (KERN-31).
        self.jobs.enqueue(Job {
            work: Work::Boxed(job),
            name: desc.name,
            priority: desc.priority,
            tag: desc.tag,
            completion: None,
        });
    }

    /// [`Scope::spawn`] for a closure that must never be boxed: one larger than
    /// [`INLINE_JOB_BYTES`] bytes, or aligned to more than 16, is a compile error, so a capture
    /// that grows past the slot is caught where it is written (KERN-34). The ECS's waves use it.
    pub fn spawn_inline<F: FnOnce() + Send + 'scope>(&'scope self, desc: JobDesc, f: F) {
        const {
            assert!(
                fits_inline::<F>(),
                "the closure is larger than the inline job slot or aligned to more than 16"
            );
        }
        *lock(&self.state.pending) += 1;
        self.enqueue_inline(desc, f);
    }

    /// Queues `f`, which fits the slot, as an inline job of this scope. Its count is raised.
    fn enqueue_inline<F: FnOnce() + Send + 'scope>(&'scope self, desc: JobDesc, f: F) {
        // SAFETY: as `spawn`'s boxed path argues for the transmute there (the scope does not
        // return until the count raised above is back to zero, and the job lowers it only after
        // `f` has run and been dropped); see `InlineJob` for the slot's own obligations.
        #[allow(unsafe_code)]
        let job = unsafe { InlineJob::new(f, Arc::clone(&self.state)) };
        self.jobs.enqueue(Job {
            work: Work::Inline(job),
            name: desc.name,
            priority: desc.priority,
            tag: desc.tag,
            completion: None,
        });
    }

    /// Queues parts `0..count` of `batch` as jobs that allocate nothing: part `i` runs
    /// `call(batch, i)` (KERN-31). They go in the queue in index order, as `count` jobs from
    /// [`Scope::spawn`] would, so every mode orders them as it orders those.
    ///
    /// # Safety
    ///
    /// `call` must be sound to run as `call(ptr::from_ref(batch).cast(), i)` once for each `i`
    /// in `0..count`, on any thread and alongside the others, while `batch` is alive; it must
    /// not keep a reference into `batch` once it returns.
    #[allow(unsafe_code)]
    unsafe fn spawn_parts<B: Sync>(
        &'scope self,
        batch: &'scope B,
        count: usize,
        call: unsafe fn(*const (), usize),
    ) {
        // Raised for every part before any runs: with no workers each runs as it is queued.
        *lock(&self.state.pending) += count;
        let batch = std::ptr::from_ref(batch).cast::<()>();
        self.jobs.enqueue_batch(count, |index| Job {
            work: Work::Part(Part {
                call,
                batch,
                index,
                state: Arc::clone(&self.state),
            }),
            name: PARALLEL_DESC.name,
            priority: PARALLEL_DESC.priority,
            tag: PARALLEL_DESC.tag,
            completion: None,
        });
    }
}

/// The most bytes [`JobSystem::reserve`] reserves for the queue lane (KERN-34): 16 MiB, and
/// 64 KiB under Miri, where filling 16 MiB of job slots takes 20 minutes.
pub const MAX_RESERVED_QUEUE_BYTES: usize = if cfg!(miri) { 64 << 10 } else { 16 << 20 };

/// The deepest queue [`JobSystem::reserve`] grants: [`MAX_RESERVED_QUEUE_BYTES`] of jobs.
fn max_reserved_depth() -> usize {
    MAX_RESERVED_QUEUE_BYTES / std::mem::size_of::<Job>()
}

/// What [`JobSystem::reserve`] sizes a pool for, with the two counts named so they cannot be
/// swapped (KERN-34).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reservation {
    /// The most jobs queued at once in the `Normal` lane.
    pub queue_depth: usize,
    /// The most scopes that run at once.
    pub scope_states: usize,
}

/// [`JobSystem::parallel_for`]'s batch: `f` over `start..end`, `chunk` indices a part.
struct ForBatch<'f, F> {
    start: usize,
    end: usize,
    chunk: usize,
    f: &'f F,
}

/// Runs part `index` of a [`ForBatch<F>`].
///
/// # Safety
///
/// `batch` points at a live `ForBatch<F>`.
#[allow(unsafe_code)]
unsafe fn run_for_part<F: Fn(usize) + Sync>(batch: *const (), index: usize) {
    // SAFETY: the caller's promise; the reference ends when this returns.
    let batch = unsafe { &*batch.cast::<ForBatch<'_, F>>() };
    let start = batch.start + index * batch.chunk;
    let end = start.saturating_add(batch.chunk).min(batch.end);
    (start..end).for_each(batch.f);
}

/// The part runner for `batch`'s type (its closure's type has no name to write).
fn for_part<F: Fn(usize) + Sync>(_batch: &ForBatch<'_, F>) -> unsafe fn(*const (), usize) {
    run_for_part::<F>
}

/// [`JobSystem::parallel_chunks_mut`]'s batch: a slice in `chunk`-long parts, each given to `f`.
struct ChunksBatch<'f, T, F> {
    base: *mut T,
    len: usize,
    chunk: usize,
    f: &'f F,
}

#[allow(unsafe_code)]
// SAFETY: parts share `f`, which is `Sync`, and each part takes its own disjoint `&mut [T]`
// from `base`, which `T: Send` lets another thread have.
unsafe impl<T: Send, F: Sync> Sync for ChunksBatch<'_, T, F> {}

/// Runs part `index` of a [`ChunksBatch<T, F>`].
///
/// # Safety
///
/// `batch` points at a live `ChunksBatch<T, F>` whose `base..base + len` is a slice borrowed
/// mutably for the batch, `chunk` is at least 1, `index < len.div_ceil(chunk)` (so the part's
/// start is inside the slice and `end - start` cannot wrap), and no other call takes the same
/// `index`.
#[allow(unsafe_code)]
unsafe fn run_chunk_part<T: Send, F: Fn(usize, &mut [T]) + Sync>(batch: *const (), index: usize) {
    // SAFETY: the caller's promise; the reference ends when this returns.
    let batch = unsafe { &*batch.cast::<ChunksBatch<'_, T, F>>() };
    let (base, len, chunk) = (batch.base, batch.len, batch.chunk);
    let start = index * chunk;
    debug_assert!(start < len, "part {index} starts past the slice");
    let end = start.saturating_add(chunk).min(len);
    // SAFETY: `start < len` by the caller's bound, so `start..end` is inside the slice, and only this index's call makes this part, so
    // no two `&mut` overlap; the slice is borrowed for the whole batch.
    let part = unsafe { std::slice::from_raw_parts_mut(base.add(start), end - start) };
    (batch.f)(start, part);
}

/// The part runner for `batch`'s types (its closure's type has no name to write).
fn chunk_part<T: Send, F: Fn(usize, &mut [T]) + Sync>(
    _batch: &ChunksBatch<'_, T, F>,
) -> unsafe fn(*const (), usize) {
    run_chunk_part::<T, F>
}

/// [`JobSystem::parallel_rows`]'s batch: buffers in `band`-element parts (whole rows of
/// `width`), each given to `f` with its first row (KERN-34).
struct RowsBatch<'f, B: RowBuffers, F> {
    base: B::Base,
    len: usize,
    band: usize,
    width: usize,
    f: &'f F,
    /// The buffers given up for `base`, with their lifetime.
    buffers: PhantomData<B>,
}

#[allow(unsafe_code)]
// SAFETY: parts share `f`, which is `Sync`, and each part cuts its own disjoint band from
// `base`, which `B: Send` lets another thread have.
unsafe impl<B: RowBuffers, F: Sync> Sync for RowsBatch<'_, B, F> {}

/// Runs part `index` of a [`RowsBatch<B, F>`].
///
/// # Safety
///
/// `batch` points at a live `RowsBatch<B, F>` whose `base` came from `into_base` of buffers of
/// `len` elements each, still borrowed, `band` is at least 1, `index < len.div_ceil(band)`, and
/// no other call takes the same `index`.
#[allow(unsafe_code)]
unsafe fn run_rows_part<B: RowBuffers, F: Fn(usize, B) + Sync>(batch: *const (), index: usize) {
    // SAFETY: the caller's promise; the reference ends when this returns.
    let batch = unsafe { &*batch.cast::<RowsBatch<'_, B, F>>() };
    let start = index * batch.band;
    debug_assert!(start < batch.len, "part {index} starts past the buffers");
    let end = start.saturating_add(batch.band).min(batch.len);
    // SAFETY: `start < len`, so `start..end` is inside every buffer, and only this index's call
    // cuts this band, so no two overlap; the buffers are borrowed for the whole batch.
    let bands = unsafe { B::band(batch.base, start, end - start) };
    (batch.f)(start / batch.width, bands);
}

/// The part runner for `batch`'s types (its closure's type has no name to write).
fn rows_part<B: RowBuffers, F: Fn(usize, B) + Sync>(
    _batch: &RowsBatch<'_, B, F>,
) -> unsafe fn(*const (), usize) {
    run_rows_part::<B, F>
}

impl JobSystem {
    /// Sizes the pool so that batches up to these sizes allocate nothing from the first one on
    /// (KERN-31), however the threads are scheduled: the queue lane that batches use gets room
    /// for `want.queue_depth` jobs at once, and `want.scope_states` scope states (at most
    /// `SCOPE_STATES_KEPT`, 64) are made and kept ready. Returns what it granted, which
    /// [`JobSystem::reserved`] reports too.
    ///
    /// `queue_depth` is the most jobs queued at once in the `Normal` lane: every part that
    /// `parallel_for`, `parallel_chunks_mut` and `parallel_rows` queue while they overlap, and
    /// every other job queued at `Normal` priority meanwhile (`Scope::spawn`, whose closures are
    /// held in the job when they fit its slot, and `spawn`, which boxes each job). It is clamped
    /// so the lane takes at most [`MAX_RESERVED_QUEUE_BYTES`] (16 MiB, about 130,000 jobs).
    /// `scope_states` is the most scopes that run at once, one per batch, so a batch in a
    /// batch's part takes two, and a batch whose `n` parts each run a batch takes up to `n + 1`.
    /// With no workers nothing is queued except in the shuffle mode, where the inner parts of a
    /// nested batch queue beside the outer ones.
    ///
    /// It returns once every worker thread has started: the standard library allocates as a
    /// thread starts (the name its stack-overflow handler keeps), and on a busy machine a
    /// worker can start late, inside what should have been a batch without allocation.
    ///
    /// Without a reservation the lane and the kept states grow to the peaks the pool has met,
    /// and a later batch that queues deeper, or nests wider, than any before it allocates for
    /// the growth. Calling this again only grows; the lane never shrinks.
    ///
    /// # Panics
    ///
    /// Never: the clamps keep any request, `usize::MAX` included, within what the lane can hold.
    /// Failing to allocate the room aborts the process, as any allocation that fails does.
    pub fn reserve(&self, want: Reservation) -> Reservation {
        let granted = Reservation {
            queue_depth: want.queue_depth.min(max_reserved_depth()),
            scope_states: want.scope_states.min(SCOPE_STATES_KEPT),
        };
        self.shared
            .reserved_depth
            .fetch_max(granted.queue_depth, Ordering::Relaxed);
        self.shared
            .reserved_states
            .fetch_max(granted.scope_states, Ordering::Relaxed);
        while self.shared.started.load(Ordering::Acquire) < self.workers.len() {
            std::thread::yield_now();
        }
        if let Some(steal) = &self.shared.steal {
            // The arena holds the records and the injector the tokens; each worker's deques are
            // fixed (KERN-11b).
            steal.reserve(granted.queue_depth);
        } else {
            let mut queue = lock(&self.shared.queue);
            let lane = &mut queue.lanes[TaskPriority::Normal as usize];
            lane.reserve(granted.queue_depth.saturating_sub(lane.len()));
        }
        let mut kept = lock(&self.shared.scope_states);
        let want = granted.scope_states.min(kept.capacity());
        while kept.len() < want {
            kept.push(Arc::default());
        }
        granted
    }

    /// The largest queue depth and scope states [`JobSystem::reserve`] has granted on this pool,
    /// both 0 if it never has: what a caller that keeps a pool reserved can check it did
    /// (BEH-23).
    pub fn reserved(&self) -> Reservation {
        Reservation {
            queue_depth: self.shared.reserved_depth.load(Ordering::Relaxed),
            scope_states: self.shared.reserved_states.load(Ordering::Relaxed),
        }
    }

    /// Runs `f` with a [`Scope`] whose jobs may borrow local data, then waits for every job it
    /// spawned. While it waits this thread runs queued jobs. If `f` or any job panicked, the
    /// panic is resumed here once all the jobs have finished: `f`'s own first, then a job's.
    pub fn scope<'env, F, R>(&self, f: F) -> R
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> R,
    {
        // From here on no path leaves this frame, by return or by unwinding, with a job
        // pending. Declared first, the guard drops last, after `scope`'s clone of the state,
        // and then keeps the state for the next scope (KERN-31).
        let wait = WaitForJobs {
            jobs: self,
            state: Some(self.shared.take_scope_state()),
        };
        let scope = Scope {
            jobs: self,
            state: Arc::clone(wait.state()),
            scope: PhantomData,
            env: PhantomData,
        };
        let result = catch_unwind(AssertUnwindSafe(|| f(&scope)));
        self.wait_scope(&scope.state);
        let job_panic = lock(&scope.state.panic).take();
        match (result, job_panic) {
            (Err(payload), job_panic) => {
                // `f`'s panic wins; a job's goes where its drop cannot start a second unwind.
                if let Some(job_panic) = job_panic {
                    discard(job_panic);
                }
                resume_unwind(payload)
            }
            (Ok(_), Some(payload)) => resume_unwind(payload),
            (Ok(value), None) => value,
        }
    }

    /// Runs `a` on this thread and `b` as a job, and returns both results once both have
    /// finished.
    pub fn join<A, B, RA, RB>(&self, a: A, b: B) -> (RA, RB)
    where
        A: FnOnce() -> RA + Send,
        B: FnOnce() -> RB + Send,
        RA: Send,
        RB: Send,
    {
        let mut rb = None;
        let ra = self.scope(|scope| {
            scope.spawn(
                JobDesc {
                    name: "euc.kernel.join",
                    priority: TaskPriority::Normal,
                    tag: MemTag::Kernel,
                },
                || rb = Some(b()),
            );
            a()
        });
        // The scope returned without a panic, so `b` ran to the end.
        (ra, rb.expect("join's second job finished"))
    }

    /// Calls `f` once for every index in `range`, split into jobs of `chunk` indices (a `chunk`
    /// of 0 counts as 1). Each job runs its indices in order. Returns once every index has been
    /// visited. A panic in any job reaches the caller after the others finish. With no workers,
    /// as in the single-thread deterministic and shuffle modes, the jobs run on this thread.
    pub fn parallel_for(&self, range: Range<usize>, chunk: usize, f: impl Fn(usize) + Sync) {
        let chunk = chunk.max(1);
        if range.len() <= chunk {
            range.for_each(f);
            return;
        }
        let batch = ForBatch {
            start: range.start,
            end: range.end,
            chunk,
            f: &f,
        };
        self.scope(|scope| {
            #[allow(unsafe_code)]
            // SAFETY: `for_part` gives `run_for_part::<F>`, which reads a `ForBatch<F>`, which
            // `batch` is, and keeps no reference once it returns; the parts cover `range` in `chunk`-long pieces, and
            // `scope` outlives them, as `batch` outlives `scope`. `ForBatch` is `Sync` as
            // `F: Sync`.
            unsafe {
                scope.spawn_parts(&batch, range.len().div_ceil(chunk), for_part(&batch));
            }
        });
    }

    /// Calls `f(offset, part)` for each `chunk`-long part of `slice` (the last may be shorter;
    /// a `chunk` of 0 counts as 1), where `offset` is the index of the part's first element in
    /// `slice`. Each part is a job; it returns once all have run, and a panic in any reaches the
    /// caller after the others finish. For an image, a `chunk` of `width × rows` gives each job
    /// whole rows, and `offset / width` is its first row.
    pub fn parallel_chunks_mut<T: Send>(
        &self,
        slice: &mut [T],
        chunk: usize,
        f: impl Fn(usize, &mut [T]) + Sync,
    ) {
        let chunk = chunk.max(1);
        if slice.len() <= chunk {
            if !slice.is_empty() {
                f(0, slice);
            }
            return;
        }
        let len = slice.len();
        let count = len.div_ceil(chunk);
        // `len` is read before the raw pointer is taken, and `slice` is not touched again until
        // the scope returns.
        let batch = ChunksBatch {
            base: slice.as_mut_ptr(),
            len,
            chunk,
            f: &f,
        };
        self.scope(|scope| {
            #[allow(unsafe_code)]
            // SAFETY: `chunk_part` gives `run_chunk_part::<T, F>`, which reads a
            // `ChunksBatch<T, F>`, which `batch` is, and keeps no reference once it returns.
            // `base..base + len` is `slice`, borrowed mutably by this call until the scope
            // returns; `chunk >= 1`, and each of the `count = len.div_ceil(chunk)` indices
            // makes its own part of it, once.
            unsafe {
                scope.spawn_parts(&batch, count, chunk_part(&batch));
            }
        });
    }

    /// Calls `f(first_row, bands)` for each band of `rows_per_job` rows (the last may be
    /// shorter; 0 counts as 1) of several per-pixel buffers split in step: a `&mut [T]`, or a
    /// tuple of two to four of them (colour, depth, kind, ...), each `width` elements a row
    /// (KERN-22). Each band is a job; it returns once all have run, and a panic in any reaches
    /// the caller after the others finish.
    ///
    /// # Panics
    ///
    /// If `width` is 0, or the buffers' lengths differ or are not whole rows.
    pub fn parallel_rows<B: RowBuffers>(
        &self,
        width: usize,
        rows_per_job: usize,
        buffers: B,
        f: impl Fn(usize, B) + Sync,
    ) {
        assert!(width > 0, "parallel_rows needs a width");
        let len = buffers.row_len();
        assert!(
            buffers.lens_match(len),
            "parallel_rows buffers differ in length"
        );
        assert!(
            len.is_multiple_of(width),
            "parallel_rows buffers of {len} elements are not whole rows of {width}"
        );
        let band = rows_per_job.max(1).saturating_mul(width);
        if len <= band {
            if len > 0 {
                f(0, buffers);
            }
            return;
        }
        let count = len.div_ceil(band);
        // `len` is read before the buffers are given up for their base pointers, and they are
        // not touched again: the bands are cut from those pointers (KERN-34).
        let batch = RowsBatch::<B, _> {
            base: buffers.into_base(),
            len,
            band,
            width,
            f: &f,
            buffers: PhantomData,
        };
        self.scope(|scope| {
            #[allow(unsafe_code)]
            // SAFETY: `rows_part` gives `run_rows_part::<B, F>`, which reads a
            // `RowsBatch<B, F>`, which `batch` is, and keeps no reference once it returns.
            // `base` came from `into_base` of buffers of `len` elements each, borrowed by this
            // call (`B` carries their lifetime) until the scope returns; `band >= 1`, and each
            // of the `count = len.div_ceil(band)` indices cuts its own band of them, once.
            unsafe {
                scope.spawn_parts(&batch, count, rows_part(&batch));
            }
        });
    }

    /// Blocks until `state` has no pending jobs, running queued jobs meanwhile. The profiler
    /// sees it as a wait.
    fn wait_scope(&self, state: &ScopeState) {
        if *lock(&state.pending) == 0 {
            return;
        }
        let _span = WaitSpan::begin(&self.shared);
        self.finish_scope(state);
    }

    /// The wait itself, with no profiler span. With nothing pending it returns at once and runs
    /// nothing. While a job is pending it runs queued jobs: with no workers (the shuffle mode)
    /// nothing else would. It cannot unwind: `help` and `lock` do not.
    fn finish_scope(&self, state: &ScopeState) {
        // First spin: the jobs left are usually running on workers and end within microseconds,
        // and a parked thread's wake-up costs far more than that (KERN-36).
        for _ in 0..self.shared.spin_rounds {
            if *lock(&state.pending) == 0 {
                return;
            }
            if !self.shared.help() {
                for _ in 0..SCOPE_SPIN_PAUSES {
                    std::hint::spin_loop();
                }
            }
        }
        loop {
            if *lock(&state.pending) == 0 {
                return;
            }
            let ran = self.shared.help();
            let pending = lock(&state.pending);
            if *pending == 0 {
                return;
            }
            if !ran {
                // Short timeout: new queued work does not signal this condvar.
                let _ = state.done.wait_timeout(pending, Duration::from_micros(200));
            }
        }
    }
}

/// Holds a scoped job's closure inside the job the pool runs, as `std::thread::scope` holds its
/// own. The pool's job outlives the borrows of the closure it wraps: it lowers the scope's count
/// and only then returns, and the scope's caller may free what the closure borrowed in between.
/// A reference a function was passed, directly or in a field of a value it was passed, must stay
/// valid until that function returns, so the job cannot hold the closure as a plain value. Inside
/// a `MaybeUninit` the compiler assumes nothing about the closure's references; the job takes
/// the closure out, runs it and drops it before it touches the count.
struct MaybeDangling<T>(MaybeUninit<T>);

impl<T> MaybeDangling<T> {
    fn new(value: T) -> Self {
        Self(MaybeUninit::new(value))
    }

    fn into_inner(self) -> T {
        let this = ManuallyDrop::new(self);
        #[allow(unsafe_code)]
        // SAFETY: `new` initialised the value, and it is read once: `self` is consumed, and
        // `ManuallyDrop` keeps `Drop` below from reading it again.
        unsafe {
            this.0.assume_init_read()
        }
    }
}

impl<T> Drop for MaybeDangling<T> {
    /// Drops the closure of a job that never ran. The pool runs every job, so this is for
    /// completeness: a value in a `MaybeUninit` is otherwise leaked.
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: `new` initialised the value, and `into_inner` did not take it, or this would
        // not run. A job dropped unrun is dropped while its scope still waits (the count it
        // raised never came down), so what the closure borrows is still alive.
        unsafe {
            self.0.assume_init_drop();
        }
    }
}

/// Finishes a scope's wait when dropped, so [`JobSystem::scope`] cannot be left, even by an
/// unwind out of its wait, while a job that borrows from its caller is pending. After a wait that
/// returned it finds nothing pending, so its wait returns at once; it then waits for the last
/// job's step that drops its clone of the state, and hands the state back to the pool
/// ([`Shared::keep_scope_state`], KERN-31).
struct WaitForJobs<'a> {
    jobs: &'a JobSystem,
    /// `Some` until the drop hands it back to the pool.
    state: Option<Arc<ScopeState>>,
}

impl WaitForJobs<'_> {
    fn state(&self) -> &Arc<ScopeState> {
        // `Some` from construction until `drop`.
        self.state.as_ref().unwrap_or_else(|| unreachable!())
    }
}

impl Drop for WaitForJobs<'_> {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            self.jobs.finish_scope(&state);
            // Nothing is pending now; the state goes back to the pool.
            self.jobs.shared.keep_scope_state(state);
        }
    }
}

mod sealed {
    /// The raw side of [`super::RowBuffers`] (KERN-34): the buffers' base pointers, taken once
    /// by consuming the buffers, and a band cut from them. Private, so no type outside this
    /// crate implements `RowBuffers` and the band's contract stays in this file.
    pub trait RawRows: Send + Sized {
        /// Each buffer's first element, as a raw pointer.
        type Base: Copy;
        /// Gives up the buffers for their base pointers, taken from the `&mut` slices
        /// themselves (`as_mut_ptr`), so each band below is derived from the original borrow.
        fn into_base(self) -> Self::Base;
        /// Elements `start..start + len` of every buffer.
        ///
        /// # Safety
        ///
        /// `base` came from `into_base` of buffers of at least `start + len` elements each,
        /// whose borrow lasts as long as `'a` of the returned bands, and no other band in use at
        /// the same time overlaps `start..start + len`.
        #[allow(unsafe_code)]
        unsafe fn band(base: Self::Base, start: usize, len: usize) -> Self;
    }
}

/// Buffers that [`JobSystem::parallel_rows`] splits into row bands together: a `&mut [T]`, or
/// a tuple of two to four of them with the same length. Sealed (KERN-34): it is implemented for
/// those types only.
pub trait RowBuffers: sealed::RawRows {
    /// Elements in the first buffer.
    fn row_len(&self) -> usize;
    /// True when every buffer holds `len` elements.
    fn lens_match(&self, len: usize) -> bool;
    /// Every buffer split at element `at`.
    fn split_at(self, at: usize) -> (Self, Self);
}

impl<T: Send> sealed::RawRows for &mut [T] {
    type Base = *mut T;

    fn into_base(self) -> *mut T {
        self.as_mut_ptr()
    }

    #[allow(unsafe_code)]
    unsafe fn band(base: *mut T, start: usize, len: usize) -> Self {
        // SAFETY: the caller's promise: `start..start + len` is inside the buffer `base` came
        // from, still borrowed, and no other live band overlaps it.
        unsafe { std::slice::from_raw_parts_mut(base.add(start), len) }
    }
}

impl<T: Send> RowBuffers for &mut [T] {
    fn row_len(&self) -> usize {
        self.len()
    }

    fn lens_match(&self, len: usize) -> bool {
        self.len() == len
    }

    fn split_at(self, at: usize) -> (Self, Self) {
        self.split_at_mut(at)
    }
}

macro_rules! row_buffers_tuple {
    ($($name:ident),+) => {
        impl<$($name: RowBuffers),+> sealed::RawRows for ($($name,)+) {
            type Base = ($($name::Base,)+);

            #[allow(non_snake_case)]
            fn into_base(self) -> Self::Base {
                let ($($name,)+) = self;
                ($($name.into_base(),)+)
            }

            #[allow(non_snake_case, unsafe_code)]
            unsafe fn band(base: Self::Base, start: usize, len: usize) -> Self {
                let ($($name,)+) = base;
                // SAFETY: the caller's promise holds for every buffer of the tuple.
                ($(unsafe { $name::band($name, start, len) },)+)
            }
        }

        impl<$($name: RowBuffers),+> RowBuffers for ($($name,)+) {
            fn row_len(&self) -> usize {
                self.0.row_len()
            }

            #[allow(non_snake_case)]
            fn lens_match(&self, len: usize) -> bool {
                let ($($name,)+) = self;
                true $(&& $name.lens_match(len))+
            }

            #[allow(non_snake_case)]
            fn split_at(self, at: usize) -> (Self, Self) {
                let ($($name,)+) = self;
                $(let $name = $name.split_at(at);)+
                (($($name.0,)+), ($($name.1,)+))
            }
        }
    };
}

row_buffers_tuple!(A, B);
row_buffers_tuple!(A, B, C);
row_buffers_tuple!(A, B, C, D);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{JobMode, ProfilerHooks};
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::mpsc;

    fn desc() -> JobDesc {
        JobDesc {
            name: "euc.kernel.scope_test",
            priority: TaskPriority::Normal,
            tag: MemTag::Kernel,
        }
    }

    /// The name of the one scoped job `after_count_lowered` holds.
    const HELD_JOB: &str = "euc.kernel.scope_test.held";

    /// Set by `scope_job_tail_outlives_its_borrows`: where the held job reports that it has
    /// lowered its scope's count, and where it then waits to be let go.
    static HOLD: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> = Mutex::new(None);

    /// Called by every scoped job in this crate's tests after it has lowered its scope's count
    /// and before it returns. It holds the job named `HELD_JOB`, once, and no other.
    pub(super) fn after_count_lowered(name: &'static str) {
        if name != HELD_JOB {
            return;
        }
        let Some((lowered, resume)) = lock(&HOLD).take() else {
            return;
        };
        lowered.send(()).unwrap();
        resume.recv().unwrap();
    }

    #[test]
    fn reserved_reports_the_largest_reservation() {
        let jobs = JobSystem::new(1);
        let r = |queue_depth, scope_states| Reservation {
            queue_depth,
            scope_states,
        };
        assert_eq!(jobs.reserved(), Reservation::default());
        assert_eq!(jobs.reserve(r(5, 2)), r(5, 2));
        jobs.reserve(r(3, 1));
        assert_eq!(jobs.reserved(), r(5, 2));
        jobs.reserve(r(4, 3));
        assert_eq!(jobs.reserved(), r(5, 3));
    }

    #[test]
    fn scope_job_tail_outlives_its_borrows() {
        // What Miri checks here, on every run: a scoped job is still returning after its scope
        // has come back, and the data it borrowed is freed in that window. Nothing the job's
        // closure borrowed may still be an argument of a call in progress then. Without
        // `MaybeDangling`, Miri reports the `drop(data)` below as undefined behaviour; outside
        // Miri the test only shows that the scope does not wait for the job's tail.
        let (lowered_tx, lowered) = mpsc::channel::<()>();
        let (resume, resume_rx) = mpsc::channel::<()>();
        *lock(&HOLD) = Some((lowered_tx, resume_rx));
        let jobs = JobSystem::new(1);
        let data = Box::new(41u64);
        let borrowed: &u64 = &data;
        let (read_tx, read) = mpsc::channel::<u64>();
        jobs.scope(|scope| {
            scope.spawn(
                JobDesc {
                    name: HELD_JOB,
                    ..desc()
                },
                move || read_tx.send(*borrowed + 1).unwrap(),
            );
            // Not a wait, so this thread cannot run the job itself: the worker has, by the
            // time this returns.
            assert_eq!(read.recv().unwrap(), 42);
        });
        // The scope is back, and the job is held just after lowering the count.
        lowered.recv().unwrap();
        drop(data);
        resume.send(()).unwrap();
        // The pool joins its worker, so the job's tail has run by the end of the test.
        drop(jobs);
        assert!(lock(&HOLD).is_none());
    }

    #[test]
    fn scope_jobs_can_borrow_stack_data() {
        for workers in [0, 1, 4] {
            let jobs = JobSystem::new(workers);
            let input: Vec<u64> = (1..=1_000).collect();
            let mut sums = [0u64; 10];
            jobs.scope(|scope| {
                for (part, sum) in input.chunks(100).zip(sums.iter_mut()) {
                    scope.spawn(desc(), move || *sum = part.iter().sum());
                }
            });
            assert_eq!(sums.iter().sum::<u64>(), 500_500, "{workers} workers");
            assert_eq!(sums[0], 5_050);
        }
    }

    #[test]
    fn scope_waits_for_all_jobs() {
        let jobs = JobSystem::new(2);
        let finished = AtomicUsize::new(0);
        jobs.scope(|scope| {
            for _ in 0..32 {
                scope.spawn(desc(), || {
                    finished.fetch_add(1, Ordering::SeqCst);
                });
            }
            // A job may spawn more jobs on the same scope.
            scope.spawn(desc(), || {
                scope.spawn(desc(), || {
                    finished.fetch_add(1, Ordering::SeqCst);
                });
            });
        });
        assert_eq!(finished.load(Ordering::SeqCst), 33);
    }

    #[test]
    fn scope_propagates_panic_after_joining() {
        let jobs = JobSystem::new(2);
        let slow_finished = AtomicBool::new(false);
        let slow_finished = &slow_finished;
        // The slow job cannot finish until the other is about to panic.
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let result = catch_unwind(AssertUnwindSafe(|| {
            jobs.scope(|scope| {
                scope.spawn(desc(), move || {
                    release_tx.send(()).unwrap();
                    panic!("scoped boom");
                });
                scope.spawn(desc(), move || {
                    release_rx.recv().unwrap();
                    slow_finished.store(true, Ordering::SeqCst);
                });
            })
        }));
        let payload = result.unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"scoped boom"));
        // The panic came back only after the slow job had finished with its borrow.
        assert!(slow_finished.load(Ordering::SeqCst));
        assert_eq!(jobs.stats().panicked, 1);
        // The pool still works.
        assert_eq!(jobs.join(|| 1, || 2), (1, 2));
    }

    /// Counts the pool's calls to each hook around a job, a wait and a park, and panics in
    /// every one of them.
    #[derive(Default)]
    struct Panicking {
        job_begins: AtomicUsize,
        job_ends: AtomicUsize,
        wait_begins: AtomicUsize,
        wait_ends: AtomicUsize,
    }

    impl ProfilerHooks for Panicking {
        fn job_begin(&self, _name: &'static str, _priority: TaskPriority) {
            self.job_begins.fetch_add(1, Ordering::SeqCst);
            panic!("job_begin hook");
        }
        fn job_end(&self, _name: &'static str) {
            self.job_ends.fetch_add(1, Ordering::SeqCst);
            panic!("job_end hook");
        }
        fn wait_begin(&self) {
            self.wait_begins.fetch_add(1, Ordering::SeqCst);
            panic!("wait_begin hook");
        }
        fn wait_end(&self) {
            self.wait_ends.fetch_add(1, Ordering::SeqCst);
            panic!("wait_end hook");
        }
        fn park(&self) {
            panic!("park hook");
        }
        fn unpark(&self) {
            panic!("unpark hook");
        }
    }

    #[test]
    fn scope_survives_a_panicking_profiler() {
        // Declared before the pool, so it outlives the worker even when an assert below fails.
        let mut value = 0u32;
        let jobs = JobSystem::new(1);
        let hooks = Arc::new(Panicking::default());
        jobs.set_profiler(hooks.clone());
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let value = &mut value;
            jobs.scope(|scope| {
                // The one worker takes this job and holds it, and its borrow of `value`, until
                // it is released.
                scope.spawn(desc(), move || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    *value = 7;
                });
                started_rx.recv().unwrap();
                // The worker is busy, so this job stays queued until the scope's wait runs it
                // on this thread, which is after `wait_begin` has panicked. Nothing else
                // releases the first job, so a scope that left its wait at that panic would
                // come back with `value` unwritten and still borrowed.
                scope.spawn(desc(), move || release_tx.send(()).unwrap());
            });
        }));
        // The scope came back only after the write, and by returning: no hook's panic got out.
        assert_eq!(value, 7);
        assert!(result.is_ok());
        assert_eq!(hooks.wait_begins.load(Ordering::SeqCst), 1);
        assert_eq!(hooks.wait_ends.load(Ordering::SeqCst), 1);
        assert_eq!(hooks.job_begins.load(Ordering::SeqCst), 2);
        // The worker calls `job_end` after its job has lowered the scope's count, so the scope
        // can return first: wait for it (at most about 5 s) rather than race it.
        for _ in 0..5_000 {
            if hooks.job_ends.load(Ordering::SeqCst) == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(hooks.job_ends.load(Ordering::SeqCst), 2);
        // A hook's panic is not a job's.
        assert_eq!(jobs.stats().panicked, 0);

        // The pool still runs jobs, and its worker is alive: nothing here helps the queue, so
        // only the worker can run this one.
        let (name_tx, name_rx) = mpsc::channel();
        jobs.spawn(desc(), move || {
            let name = std::thread::current().name().map(str::to_string);
            name_tx.send(name).unwrap();
        });
        assert_eq!(name_rx.recv().unwrap().as_deref(), Some("euc-worker-0"));
        assert_eq!(jobs.join(|| 1, || 2), (1, 2));
        // A job's own panic still reaches the scope's caller through the hooks' panics.
        let result = catch_unwind(AssertUnwindSafe(|| {
            jobs.scope(|scope| scope.spawn(desc(), || panic!("scoped boom")));
        }));
        assert_eq!(
            result.unwrap_err().downcast_ref::<&str>(),
            Some(&"scoped boom")
        );
    }

    #[test]
    fn scope_guard_finishes_the_wait_on_an_unwind() {
        let jobs = JobSystem::new(1);
        // A scope with one job pending, built by hand so that the unwind below can start in
        // its wait.
        let state = Arc::<ScopeState>::default();
        *lock(&state.pending) = 1;
        let wrote = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        jobs.spawn(desc(), {
            let (state, wrote) = (Arc::clone(&state), Arc::clone(&wrote));
            move || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                wrote.store(true, Ordering::SeqCst);
                state.lower();
                // As a scoped job does: the guard keeps the state only once this clone goes.
                drop(state);
            }
        });
        started_rx.recv().unwrap();
        // Queued behind the busy worker: only the guard's wait can run it. It panics too, so
        // the guard runs a panicking job in the middle of an unwind.
        let queued = jobs.spawn(desc(), move || {
            release_tx.send(()).unwrap();
            panic!("queued job");
        });
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _wait = WaitForJobs {
                jobs: &jobs,
                state: Some(state),
            };
            panic!("the wait unwound");
        }));
        // The unwind left the guard's frame only after the pending job had finished.
        assert!(wrote.load(Ordering::SeqCst));
        assert!(queued.panicked());
        assert_eq!(
            result.unwrap_err().downcast_ref::<&str>(),
            Some(&"the wait unwound")
        );
    }

    #[test]
    fn scope_guard_runs_nothing_when_nothing_is_pending() {
        // The shuffle mode has no workers: a queued job runs only on a thread that waits or
        // helps, so the flag shows whether a scope with nothing pending ran somebody's job.
        let jobs = JobSystem::with_mode(0, JobMode::Shuffle { seed: 7 });
        let ran = Arc::new(AtomicBool::new(false));
        jobs.spawn(desc(), {
            let ran = Arc::clone(&ran);
            move || ran.store(true, Ordering::SeqCst)
        });
        jobs.scope(|_| ());
        assert!(!ran.load(Ordering::SeqCst));
        assert_eq!(jobs.join(|| 1, || 2), (1, 2));
        // `join`'s wait may run it, as any wait may; an empty scope after it still runs nothing.
        let later = Arc::new(AtomicBool::new(false));
        jobs.spawn(desc(), {
            let later = Arc::clone(&later);
            move || later.store(true, Ordering::SeqCst)
        });
        jobs.scope(|_| ());
        assert!(!later.load(Ordering::SeqCst));
        // A job nobody waits for runs when the pool drops.
        drop(jobs);
        assert!(ran.load(Ordering::SeqCst));
        assert!(later.load(Ordering::SeqCst));
    }

    #[test]
    fn a_panicking_job_hook_still_runs_the_job() {
        // No workers: `spawn` runs the job, and both hooks, on this thread before it returns.
        let jobs = JobSystem::new(0);
        let hooks = Arc::new(Panicking::default());
        jobs.set_profiler(hooks.clone());
        let ran = Arc::new(AtomicBool::new(false));
        let spawned = catch_unwind(AssertUnwindSafe(|| {
            let ran = Arc::clone(&ran);
            jobs.spawn(desc(), move || ran.store(true, Ordering::SeqCst))
        }));
        // Neither hook's panic came out of `spawn`, and the job ran and told its waiters.
        let handle = spawned.expect("a hook's panic stays in the pool");
        assert!(ran.load(Ordering::SeqCst));
        assert!(handle.is_done());
        assert!(!handle.panicked());
        assert_eq!(hooks.job_begins.load(Ordering::SeqCst), 1);
        assert_eq!(hooks.job_ends.load(Ordering::SeqCst), 1);
        assert_eq!(jobs.stats().completed, 1);
        assert_eq!(jobs.stats().panicked, 0);
    }

    /// What `ParkPanics` saw, in order.
    #[derive(Debug, PartialEq)]
    enum WorkerEvent {
        Parked,
        Ran(Option<String>),
        Ended,
    }

    /// Reports that its thread ended, from the thread's own teardown.
    struct ThreadEnd(mpsc::Sender<WorkerEvent>);

    impl Drop for ThreadEnd {
        fn drop(&mut self) {
            let _ = self.0.send(WorkerEvent::Ended);
        }
    }

    thread_local! {
        static THREAD_END: std::cell::RefCell<Option<ThreadEnd>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Panics in `park` and `unpark`, after reporting each park. A worker that parks reports
    /// its own end too.
    struct ParkPanics(mpsc::Sender<WorkerEvent>);

    impl ProfilerHooks for ParkPanics {
        fn park(&self) {
            THREAD_END.with(|end| {
                end.borrow_mut()
                    .get_or_insert_with(|| ThreadEnd(self.0.clone()));
            });
            let _ = self.0.send(WorkerEvent::Parked);
            panic!("park hook");
        }
        fn unpark(&self) {
            panic!("unpark hook");
        }
    }

    #[test]
    fn a_panicking_park_hook_leaves_the_worker_alive() {
        let (events_tx, events) = mpsc::channel();
        let jobs = JobSystem::new(1);
        jobs.set_profiler(Arc::new(ParkPanics(events_tx.clone())));
        // A first job wakes the worker, so its next park is one the profiler sees.
        jobs.spawn(desc(), || {}).wait();
        assert_eq!(events.recv().unwrap(), WorkerEvent::Parked);
        // Nothing here helps the queue, so only the worker can run this job: it has to come
        // through the panic in `park` and, on waking, the one in `unpark`. A worker that either
        // panic ended reports `Ended` instead.
        jobs.spawn(desc(), move || {
            let name = std::thread::current().name().map(str::to_string);
            let _ = events_tx.send(WorkerEvent::Ran(name));
        });
        let next = loop {
            match events.recv().unwrap() {
                // A spurious wake parks again.
                WorkerEvent::Parked => {}
                other => break other,
            }
        };
        assert_eq!(next, WorkerEvent::Ran(Some("euc-worker-0".into())));
    }

    #[test]
    fn nested_scopes_do_not_deadlock() {
        fn nest(jobs: &JobSystem, depth: u32, leaves: &AtomicUsize) {
            if depth == 0 {
                leaves.fetch_add(1, Ordering::SeqCst);
                return;
            }
            jobs.scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(desc(), || nest(jobs, depth - 1, leaves));
                }
            });
        }
        let jobs = JobSystem::new(2);
        let leaves = AtomicUsize::new(0);
        nest(&jobs, 4, &leaves);
        assert_eq!(leaves.load(Ordering::SeqCst), 16);
    }

    #[test]
    fn join_returns_both() {
        for workers in [0, 2] {
            let jobs = JobSystem::new(workers);
            let left = [1, 2, 3];
            let mut right = String::from("a");
            let (sum, len) = jobs.join(
                || left.iter().sum::<i32>(),
                || {
                    right.push('b');
                    right.len()
                },
            );
            assert_eq!((sum, len), (6, 2));
            assert_eq!(right, "ab");
        }
    }

    /// Every mode the kernel has, with workers where the mode takes them.
    fn every_mode() -> Vec<JobSystem> {
        vec![
            JobSystem::new(0),
            JobSystem::new(3),
            JobSystem::with_mode(
                3,
                JobMode::Deterministic {
                    single_thread: false,
                },
            ),
            JobSystem::with_mode(
                3,
                JobMode::Deterministic {
                    single_thread: true,
                },
            ),
            JobSystem::with_mode(0, JobMode::Shuffle { seed: 7 }),
        ]
    }

    #[test]
    fn parallel_for_visits_every_index_once() {
        for jobs in every_mode() {
            for (range, chunk) in [(0..0, 4), (3..4, 4), (5..1000, 7), (0..64, 64), (0..10, 0)] {
                let visits: Vec<AtomicUsize> = (0..1000).map(|_| AtomicUsize::new(0)).collect();
                jobs.parallel_for(range.clone(), chunk, |i| {
                    visits[i].fetch_add(1, Ordering::Relaxed);
                });
                for (i, v) in visits.iter().enumerate() {
                    let want = usize::from(range.contains(&i));
                    assert_eq!(
                        v.load(Ordering::Relaxed),
                        want,
                        "{:?} {range:?} {i}",
                        jobs.mode()
                    );
                }
            }
        }
    }

    #[test]
    fn parallel_chunks_mut_gives_the_same_image_in_every_mode() {
        const W: usize = 37;
        const H: usize = 23;
        let draw = |jobs: &JobSystem, rows: usize| {
            let mut image = vec![0u32; W * H];
            jobs.parallel_chunks_mut(&mut image, W * rows, |offset, part| {
                for (i, px) in part.iter_mut().enumerate() {
                    let (x, y) = ((offset + i) % W, (offset + i) / W);
                    *px = (x as u32).wrapping_mul(2_654_435_761) ^ (y as u32 * 40_503);
                }
            });
            image
        };
        let reference = draw(&JobSystem::new(0), H);
        for jobs in every_mode() {
            for rows in [0, 1, 4, H, H + 5] {
                assert_eq!(
                    draw(&jobs, rows),
                    reference,
                    "{:?} rows {rows}",
                    jobs.mode()
                );
            }
        }
        // An empty slice calls nothing.
        JobSystem::new(2).parallel_chunks_mut(&mut [0u8; 0], 4, |_, _| panic!("called"));
    }

    #[test]
    fn parallel_rows_splits_several_buffers_in_step() {
        const W: usize = 19;
        const H: usize = 13;
        type Frame = (Vec<u32>, Vec<f32>, Vec<u8>, Vec<bool>);
        let draw = |jobs: &JobSystem, rows: usize| -> Frame {
            let mut colour = vec![0u32; W * H];
            let mut depth = vec![0f32; W * H];
            let mut kind = vec![0u8; W * H];
            let mut lit = vec![false; W * H];
            jobs.parallel_rows(
                W,
                rows,
                (&mut colour[..], &mut depth[..], &mut kind[..], &mut lit[..]),
                |row, (c, d, k, l)| {
                    assert_eq!(c.len(), d.len());
                    assert_eq!(c.len() % W, 0);
                    for i in 0..c.len() {
                        let (x, y) = (i % W, row + i / W);
                        c[i] = (x * 1000 + y) as u32;
                        d[i] = y as f32;
                        k[i] = (x % 7) as u8;
                        l[i] = (x + y) % 2 == 0;
                    }
                },
            );
            (colour, depth, kind, lit)
        };
        let reference = draw(&JobSystem::new(0), H);
        assert_eq!(reference.0[W * 5 + 3], 3005);
        for jobs in every_mode() {
            for rows in [0, 1, 4, H, H + 5] {
                assert!(
                    draw(&jobs, rows) == reference,
                    "{:?} rows {rows}",
                    jobs.mode()
                );
            }
        }
        // One buffer and two work too; empty buffers call nothing.
        let mut one = [0u16; W * 4];
        JobSystem::new(2).parallel_rows(W, 1, &mut one[..], |row, band| band.fill(row as u16));
        assert_eq!(one[W * 3], 3);
        let (mut a, mut b) = (vec![0u8; W * 2], vec![0u8; W * 2]);
        JobSystem::new(2).parallel_rows(W, 1, (&mut a[..], &mut b[..]), |row, (a, b)| {
            a.fill(row as u8);
            b.fill(row as u8 + 1);
        });
        assert_eq!((a[W], b[W]), (1, 2));
        JobSystem::new(2).parallel_rows(W, 1, &mut [0u8; 0][..], |_, _| panic!("called"));
    }

    #[test]
    #[should_panic(expected = "differ in length")]
    fn parallel_rows_rejects_buffers_of_different_lengths() {
        let (mut a, mut b) = (vec![0u8; 8], vec![0u8; 12]);
        JobSystem::new(0).parallel_rows(4, 1, (&mut a[..], &mut b[..]), |_, _| {});
    }

    #[test]
    fn a_panicking_chunk_reaches_the_caller() {
        for jobs in every_mode() {
            let visited = AtomicUsize::new(0);
            let result = catch_unwind(AssertUnwindSafe(|| {
                jobs.parallel_for(0..100, 10, |i| {
                    if i == 42 {
                        panic!("chunk four");
                    }
                    visited.fetch_add(1, Ordering::Relaxed);
                });
            }));
            let payload = result.expect_err("the panic reaches the caller");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"chunk four"));
            // The other nine chunks all ran, and chunk four up to index 42.
            assert_eq!(visited.load(Ordering::Relaxed), 92, "{:?}", jobs.mode());

            let mut data = [0u8; 50];
            let result = catch_unwind(AssertUnwindSafe(|| {
                jobs.parallel_chunks_mut(&mut data, 5, |offset, _| assert_ne!(offset, 25));
            }));
            assert!(result.is_err(), "{:?}", jobs.mode());
        }
    }

    /// KERN-31: a panicking part still lowers its count, the scope waits for every other part
    /// before it returns (and before the batch's closure is dropped), and the panic reaches the
    /// caller; the kept state is clean for the next scope.
    #[test]
    fn a_panicking_part_is_counted_waited_for_and_resumed() {
        for jobs in every_mode() {
            let finished = AtomicUsize::new(0);
            let alive = AtomicBool::new(true);
            struct DropFlag<'a>(&'a AtomicBool);
            impl Drop for DropFlag<'_> {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::SeqCst);
                }
            }
            let result = catch_unwind(AssertUnwindSafe(|| {
                // The closure owns the flag, so it drops with the closure, as `parallel_for`
                // leaves: a part that ran after that would see the flag down (and under Miri,
                // read a dead closure).
                let flag = DropFlag(&alive);
                let finished = &finished;
                jobs.parallel_for(0..64, 1, move |i| {
                    assert!(
                        flag.0.load(Ordering::SeqCst),
                        "the closure outlived its drop"
                    );
                    if i == 3 {
                        panic!("part three");
                    }
                    std::thread::sleep(Duration::from_micros(50));
                    finished.fetch_add(1, Ordering::SeqCst);
                });
            }));
            // Every other part finished before the scope returned the panic.
            assert_eq!(finished.load(Ordering::SeqCst), 63, "{:?}", jobs.mode());
            let payload = result.expect_err("the panic reaches the caller");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"part three"));
            assert!(!alive.load(Ordering::SeqCst), "the closure was dropped");
            // The state the panicking scope used is reused clean: nothing pending, no panic.
            let after = AtomicUsize::new(0);
            jobs.parallel_for(0..64, 1, |_| {
                after.fetch_add(1, Ordering::SeqCst);
            });
            assert_eq!(after.load(Ordering::SeqCst), 64, "{:?}", jobs.mode());
            let kept = lock(&jobs.shared.scope_states);
            assert!(kept.iter().all(|state| *lock(&state.pending) == 0
                && lock(&state.panic).is_none()
                && Arc::strong_count(state) == 1));
        }
    }

    /// KERN-31: many scopes reuse kept states; the pool never keeps more than
    /// `SCOPE_STATES_KEPT`, and every kept state is idle (nothing pending, no other holder).
    #[test]
    fn scope_states_are_reused_and_the_pool_stays_bounded() {
        for jobs in every_mode() {
            for round in 0..if cfg!(miri) { 20 } else { 2_000usize } {
                let mut data = [0u8; 40];
                jobs.parallel_chunks_mut(&mut data, 4, |offset, part| {
                    part.fill((offset + round) as u8);
                });
                assert!(data
                    .iter()
                    .enumerate()
                    .all(|(i, v)| *v == ((i / 4 * 4 + round) as u8)));
            }
            // Nested deeper than the pool keeps: the extra states are dropped, not kept.
            fn nest(jobs: &JobSystem, depth: usize) {
                if depth > 0 {
                    jobs.scope(|scope| scope.spawn(desc(), || nest(jobs, depth - 1)));
                }
            }
            nest(&jobs, SCOPE_STATES_KEPT + 8);
            let kept = lock(&jobs.shared.scope_states);
            assert!(kept.len() <= SCOPE_STATES_KEPT, "{} kept", kept.len());
            assert!(!kept.is_empty());
            for state in kept.iter() {
                assert_eq!(*lock(&state.pending), 0);
                assert!(lock(&state.panic).is_none());
                assert_eq!(Arc::strong_count(state), 1);
            }
        }
    }

    /// KERN-31: a batch inside a batch's part, on the same pool, finishes in every mode.
    #[test]
    fn nested_batches_on_one_pool_finish() {
        for jobs in every_mode() {
            let total = AtomicUsize::new(0);
            jobs.parallel_for(0..8, 1, |outer| {
                let mut data = vec![0usize; 33];
                jobs.parallel_chunks_mut(&mut data, 5, |offset, part| {
                    for (i, v) in part.iter_mut().enumerate() {
                        *v = outer * 100 + offset + i;
                    }
                });
                assert!(data.iter().enumerate().all(|(i, v)| *v == outer * 100 + i));
                jobs.parallel_for(0..16, 3, |_| {
                    total.fetch_add(1, Ordering::Relaxed);
                });
            });
            assert_eq!(total.load(Ordering::Relaxed), 8 * 16, "{:?}", jobs.mode());
        }
    }

    /// KERN-31: under a fixed shuffle seed a batch's parts run in the order they ran on main
    /// before KERN-31, when each part was a job spawned with `Scope::spawn`. The orders are
    /// recorded from main at `cc2126031e49` (`ci-logs/p4m/kern31-shuffle-golden-main-cc21260.log`),
    /// so a change to `enqueue` or `Queue::pop` that moved both ways together still fails here.
    #[test]
    fn batch_parts_run_in_the_order_main_ran_them() {
        const MAIN: [(u64, [usize; 10]); 4] = [
            (1, [8, 3, 4, 1, 2, 7, 5, 6, 9, 0]),
            (7, [3, 0, 4, 5, 1, 2, 9, 6, 8, 7]),
            (42, [8, 4, 6, 7, 9, 5, 2, 1, 0, 3]),
            (9_001, [4, 5, 0, 2, 8, 1, 9, 6, 3, 7]),
        ];
        for (seed, order) in MAIN {
            let by_for = Mutex::new(Vec::new());
            JobSystem::with_mode(0, JobMode::Shuffle { seed }).parallel_for(0..40, 4, |i| {
                if i % 4 == 0 {
                    lock(&by_for).push(i / 4);
                }
            });
            let by_chunks = Mutex::new(Vec::new());
            let mut data = [0u8; 40];
            JobSystem::with_mode(0, JobMode::Shuffle { seed }).parallel_chunks_mut(
                &mut data,
                4,
                |offset, _| lock(&by_chunks).push(offset / 4),
            );
            assert_eq!(
                by_for.into_inner().unwrap(),
                order,
                "parallel_for, seed {seed}"
            );
            assert_eq!(
                by_chunks.into_inner().unwrap(),
                order,
                "parallel_chunks_mut, seed {seed}"
            );
            // KERN-34: on main these were boxed `Scope::spawn` jobs too (`parallel_rows` spawned
            // one a band), so the same orders hold for inline jobs and row bands.
            let by_spawn = Mutex::new(Vec::new());
            JobSystem::with_mode(0, JobMode::Shuffle { seed }).scope(|scope| {
                for i in 0..10 {
                    let by_spawn = &by_spawn;
                    scope.spawn(desc(), move || lock(by_spawn).push(i));
                }
            });
            let by_rows = Mutex::new(Vec::new());
            let mut rows = [0u8; 40];
            JobSystem::with_mode(0, JobMode::Shuffle { seed }).parallel_rows(
                4,
                1,
                &mut rows[..],
                |row, _| lock(&by_rows).push(row),
            );
            assert_eq!(by_spawn.into_inner().unwrap(), order, "spawn, seed {seed}");
            assert_eq!(
                by_rows.into_inner().unwrap(),
                order,
                "parallel_rows, seed {seed}"
            );
        }
    }

    /// KERN-34: in the deterministic modes inline jobs and row bands run in spawn order, at any
    /// worker count, as boxed jobs did.
    #[test]
    fn deterministic_inline_jobs_and_bands_run_in_order() {
        for (workers, single_thread) in [(0, true), (3, false)] {
            let jobs = JobSystem::with_mode(workers, JobMode::Deterministic { single_thread });
            let spawned = Mutex::new(Vec::new());
            jobs.scope(|scope| {
                for i in 0..10 {
                    let spawned = &spawned;
                    scope.spawn(desc(), move || lock(spawned).push(i));
                }
            });
            let banded = Mutex::new(Vec::new());
            let mut rows = [0u8; 40];
            jobs.parallel_rows(4, 1, &mut rows[..], |row, _| lock(&banded).push(row));
            let want: Vec<usize> = (0..10).collect();
            assert_eq!(spawned.into_inner().unwrap(), want, "{workers} workers");
            assert_eq!(banded.into_inner().unwrap(), want, "{workers} workers");
            assert_eq!(jobs.stats().boxed_spawns, 0);
        }
    }

    /// KERN-34: a closure that fits the slot is held inline, borrows the caller's data, and
    /// runs once; nothing is boxed.
    #[test]
    fn a_small_scoped_closure_is_held_inline() {
        for jobs in every_mode() {
            let mut hits = [0u32; 6];
            jobs.scope(|scope| {
                for (i, hit) in hits.iter_mut().enumerate() {
                    scope.spawn(desc(), move || *hit += i as u32 + 1);
                }
            });
            assert_eq!(hits, [1, 2, 3, 4, 5, 6], "{:?}", jobs.mode());
            assert_eq!(jobs.stats().boxed_spawns, 0, "{:?}", jobs.mode());
        }
    }

    /// KERN-34: a closure larger than the slot, or aligned to more than 16, goes in a box and is
    /// counted; it still runs once and drops what it owns.
    #[test]
    fn a_large_or_overaligned_closure_is_boxed_and_counted() {
        #[repr(align(32))]
        struct Wide(u8);
        for jobs in every_mode() {
            let big = [7u8; 128];
            let wide = Wide(3);
            let owned = Arc::new(());
            let sum = AtomicUsize::new(0);
            jobs.scope(|scope| {
                let (sum, held) = (&sum, Arc::clone(&owned));
                scope.spawn(desc(), move || {
                    sum.fetch_add(big.iter().map(|b| *b as usize).sum(), Ordering::Relaxed);
                    drop(held);
                });
                scope.spawn(desc(), move || {
                    // The whole `Wide`, not only its field (a closure captures the field alone).
                    let wide = wide;
                    sum.fetch_add(usize::from(wide.0), Ordering::Relaxed);
                });
            });
            assert_eq!(sum.load(Ordering::Relaxed), 7 * 128 + 3);
            assert_eq!(jobs.stats().boxed_spawns, 2, "{:?}", jobs.mode());
            assert_eq!(
                Arc::strong_count(&owned),
                1,
                "the boxed closure's capture was dropped"
            );
        }
    }

    /// KERN-34: a panic in an inline job reaches the scope after the others finish, and the
    /// closure's captures are dropped once.
    #[test]
    fn an_inline_jobs_panic_reaches_the_scope() {
        for jobs in every_mode() {
            let owned = Arc::new(());
            let ran = AtomicUsize::new(0);
            let caught = catch_unwind(AssertUnwindSafe(|| {
                jobs.scope(|scope| {
                    let held = Arc::clone(&owned);
                    scope.spawn(desc(), move || {
                        let _held = held;
                        panic!("inline job panics");
                    });
                    for _ in 0..4 {
                        let ran = &ran;
                        scope.spawn(desc(), move || {
                            ran.fetch_add(1, Ordering::Relaxed);
                        });
                    }
                });
            }));
            assert!(caught.is_err(), "{:?}", jobs.mode());
            assert_eq!(ran.load(Ordering::Relaxed), 4, "{:?}", jobs.mode());
            assert_eq!(Arc::strong_count(&owned), 1, "{:?}", jobs.mode());
        }
    }

    /// KERN-34: an inline job spawns more inline jobs on its own scope.
    #[test]
    fn an_inline_job_spawns_on_its_scope() {
        for jobs in every_mode() {
            let total = AtomicUsize::new(0);
            jobs.scope(|scope| {
                for _ in 0..3 {
                    let total = &total;
                    scope.spawn(desc(), move || {
                        for _ in 0..3 {
                            scope.spawn(desc(), move || {
                                total.fetch_add(1, Ordering::Relaxed);
                            });
                        }
                    });
                }
            });
            assert_eq!(total.load(Ordering::Relaxed), 9, "{:?}", jobs.mode());
            assert_eq!(jobs.stats().boxed_spawns, 0, "{:?}", jobs.mode());
        }
    }

    /// KERN-34: an inline job dropped without running drops its closure, once, and a run job's
    /// drop leaves the slot alone.
    #[test]
    fn an_unrun_inline_job_drops_its_closure() {
        let owned = Arc::new(());
        let state = Arc::new(ScopeState::default());
        let held = Arc::clone(&owned);
        #[allow(unsafe_code)]
        // SAFETY: `held` is owned, so nothing the closure holds can end before it.
        let job = unsafe { InlineJob::new(move || drop(held), Arc::clone(&state)) };
        assert_eq!(Arc::strong_count(&owned), 2);
        drop(job);
        assert_eq!(
            Arc::strong_count(&owned),
            1,
            "the unrun closure was dropped"
        );

        let jobs = JobSystem::new(0);
        let held = Arc::clone(&owned);
        *lock(&state.pending) += 1;
        #[allow(unsafe_code)]
        // SAFETY: as above.
        let job = unsafe { InlineJob::new(move || drop(held), Arc::clone(&state)) };
        job.run(&jobs.shared, desc().name);
        assert_eq!(*lock(&state.pending), 0, "the job lowered its count");
        assert_eq!(
            Arc::strong_count(&owned),
            1,
            "the closure ran and dropped once"
        );
    }

    /// KERN-34: `parallel_rows` cuts every band once, from one, two and four buffers, with the
    /// last band shorter, in every mode.
    #[test]
    fn parallel_rows_cuts_every_band_once() {
        for jobs in every_mode() {
            let (width, rows) = (3, 11);
            let mut a = vec![0u32; width * rows];
            let mut b = vec![0u8; width * rows];
            let mut c = vec![0u16; width * rows];
            let mut d = vec![0i64; width * rows];
            jobs.parallel_rows(width, 4, &mut a[..], |row, band| {
                for (i, v) in band.iter_mut().enumerate() {
                    *v = (row * width + i) as u32;
                }
            });
            jobs.parallel_rows(width, 2, (&mut b[..], &mut c[..]), |row, (b, c)| {
                assert_eq!(b.len(), c.len());
                b.iter_mut().for_each(|v| *v += 1 + row as u8);
                c.iter_mut().for_each(|v| *v += 1);
            });
            jobs.parallel_rows(
                width,
                3,
                (&mut a[..], &mut b[..], &mut c[..], &mut d[..]),
                |row, (_, _, c, d)| {
                    for (i, v) in d.iter_mut().enumerate() {
                        *v = (row * width + i) as i64;
                    }
                    c.iter_mut().for_each(|v| *v += 1);
                },
            );
            assert!(a.iter().enumerate().all(|(i, v)| *v == i as u32));
            assert!(b
                .iter()
                .enumerate()
                .all(|(i, v)| *v == 1 + (i / width / 2 * 2) as u8));
            assert!(c.iter().all(|v| *v == 2), "{:?}", jobs.mode());
            assert!(d.iter().enumerate().all(|(i, v)| *v == i as i64));
            assert_eq!(jobs.stats().boxed_spawns, 0, "{:?}", jobs.mode());
        }
    }

    /// KERN-34: `reserve` clamps a request it could not hold to [`MAX_RESERVED_QUEUE_BYTES`] of
    /// jobs and [`SCOPE_STATES_KEPT`] states, never panics, and reports what it granted.
    #[test]
    fn reserve_clamps_an_impossible_request() {
        let jobs = JobSystem::new(1);
        let granted = jobs.reserve(Reservation {
            queue_depth: usize::MAX,
            scope_states: usize::MAX,
        });
        let depth = MAX_RESERVED_QUEUE_BYTES / std::mem::size_of::<Job>();
        assert_eq!(
            granted,
            Reservation {
                queue_depth: depth,
                scope_states: SCOPE_STATES_KEPT,
            }
        );
        assert_eq!(jobs.reserved(), granted);
        println!(
            "Job is {} bytes; the clamp grants {depth} jobs",
            std::mem::size_of::<Job>()
        );
    }

    /// KERN-36: the caller spins only where a worker can finish a job meanwhile: never on a
    /// pool with no workers or on one CPU.
    #[test]
    fn a_scope_spins_only_with_workers_on_more_than_one_cpu() {
        assert_eq!(scope_spin_rounds(0, 8), 0);
        assert_eq!(scope_spin_rounds(3, 1), 0);
        assert_eq!(scope_spin_rounds(3, 0), 0);
        assert_eq!(scope_spin_rounds(1, 2), SCOPE_SPIN_ROUNDS);
        assert_eq!(JobSystem::new(0).shared.spin_rounds, 0);
        assert_eq!(
            JobSystem::with_mode(3, JobMode::Shuffle { seed: 1 })
                .shared
                .spin_rounds,
            0
        );
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        assert_eq!(
            JobSystem::new(2).shared.spin_rounds,
            scope_spin_rounds(2, cpus)
        );
    }

    /// KERN-36: batches queued under one lock and the parked-worker count, back to back on a
    /// pool with workers, with scoped spawns between them: every part and job runs once, and
    /// the pool parks and wakes its workers through it all (small enough for Miri).
    #[test]
    fn batched_parts_and_parked_wakes_run_every_job_once() {
        use std::sync::atomic::AtomicUsize;
        let jobs = JobSystem::new(2);
        let hits: Vec<AtomicUsize> = (0..16).map(|_| AtomicUsize::new(0)).collect();
        for round in 0..6 {
            jobs.parallel_for(0..hits.len(), 1, |i| {
                hits[i].fetch_add(1, Ordering::Relaxed);
            });
            jobs.scope(|scope| {
                for hit in hits.iter().take(4) {
                    scope.spawn(PARALLEL_DESC, move || {
                        hit.fetch_add(1, Ordering::Relaxed);
                    });
                }
            });
            if round % 2 == 1 {
                // Let the workers park, so the next batch wakes them from the count.
                std::thread::yield_now();
            }
        }
        let counts: Vec<usize> = hits.iter().map(|h| h.load(Ordering::Relaxed)).collect();
        assert_eq!(&counts[..4], &[12; 4]);
        assert!(counts[4..].iter().all(|c| *c == 6), "{counts:?}");
    }
}
