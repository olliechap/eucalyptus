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

use crate::{discard, lock, JobDesc, JobSystem, TaskPriority, WaitSpan};

/// The job `parallel_for` and `parallel_chunks_mut` spawn.
const PARALLEL_DESC: JobDesc = JobDesc {
    name: "euc.kernel.parallel",
    priority: TaskPriority::Normal,
    tag: MemTag::Kernel,
};

/// The jobs a scope waits on, and the first panic among them.
#[derive(Default)]
struct ScopeState {
    pending: Mutex<usize>,
    done: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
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
    pub fn spawn(&'scope self, desc: JobDesc, f: impl FnOnce() + Send + 'scope) {
        *lock(&self.state.pending) += 1;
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
                shared.panicked.fetch_add(1, Ordering::Relaxed);
                let mut first = lock(&state.panic);
                if first.is_none() {
                    *first = Some(payload);
                } else {
                    // Outside the lock, and where the payload's own drop cannot unwind past the
                    // count below.
                    drop(first);
                    discard(payload);
                }
            }
            // `f` has run and been dropped, with everything it borrowed. Only owned values are
            // used from here on, so the scope may return as soon as the count reaches zero.
            let mut pending = lock(&state.pending);
            *pending -= 1;
            if *pending == 0 {
                state.done.notify_all();
            }
            drop(pending);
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
        // panic, which aborts. On the normal path the guard finds nothing pending and returns;
        // it cannot unwind on either path, because `finish_scope` only takes `lock`, which
        // recovers a poisoned mutex, and calls `help`, which runs jobs through `Job::run`.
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
        self.jobs.submit(desc, job);
    }
}

impl JobSystem {
    /// Runs `f` with a [`Scope`] whose jobs may borrow local data, then waits for every job it
    /// spawned. While it waits this thread runs queued jobs. If `f` or any job panicked, the
    /// panic is resumed here once all the jobs have finished: `f`'s own first, then a job's.
    pub fn scope<'env, F, R>(&self, f: F) -> R
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> R,
    {
        let scope = Scope {
            jobs: self,
            state: Arc::default(),
            scope: PhantomData,
            env: PhantomData,
        };
        // From here on no path leaves this frame, by return or by unwinding, with a job
        // pending.
        let _wait = WaitForJobs {
            jobs: self,
            state: Arc::clone(&scope.state),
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
        let f = &f;
        self.scope(|scope| {
            let mut start = range.start;
            while start < range.end {
                let end = start.saturating_add(chunk).min(range.end);
                scope.spawn(PARALLEL_DESC, move || (start..end).for_each(f));
                start = end;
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
        let f = &f;
        self.scope(|scope| {
            for (index, part) in slice.chunks_mut(chunk).enumerate() {
                scope.spawn(PARALLEL_DESC, move || f(index * chunk, part));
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
        let f = &f;
        self.scope(|scope| {
            let mut rest = buffers;
            let mut row = 0;
            while rest.row_len() > band {
                let (head, tail) = rest.split_at(band);
                scope.spawn(PARALLEL_DESC, move || f(row, head));
                row += band / width;
                rest = tail;
            }
            scope.spawn(PARALLEL_DESC, move || f(row, rest));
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
/// returned it finds nothing pending and does nothing.
struct WaitForJobs<'a> {
    jobs: &'a JobSystem,
    state: Arc<ScopeState>,
}

impl Drop for WaitForJobs<'_> {
    fn drop(&mut self) {
        self.jobs.finish_scope(&self.state);
    }
}

/// Buffers that [`JobSystem::parallel_rows`] splits into row bands together: a `&mut [T]`, or
/// a tuple of two to four of them with the same length.
pub trait RowBuffers: Send + Sized {
    /// Elements in the first buffer.
    fn row_len(&self) -> usize;
    /// True when every buffer holds `len` elements.
    fn lens_match(&self, len: usize) -> bool;
    /// Every buffer split at element `at`.
    fn split_at(self, at: usize) -> (Self, Self);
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
                *lock(&state.pending) -= 1;
                state.done.notify_all();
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
                state: Arc::clone(&state),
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
}
