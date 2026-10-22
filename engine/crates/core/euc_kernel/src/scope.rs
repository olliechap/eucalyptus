//! Scoped jobs: [`JobSystem::scope`] and [`JobSystem::join`] run jobs that borrow the caller's
//! data, and return only once every one of them has finished. ECS parallel waves run on it.
//!
//! The soundness argument is the one `std::thread::scope` makes. A scope counts the jobs it
//! spawned and does not return until the count is zero, so nothing a job borrows can end while
//! the job runs. The waiting thread runs queued jobs meanwhile, so a scope inside a job cannot
//! starve a small pool. A panic in any job is kept and resumed in the caller after every job has
//! finished.

use std::any::Any;
use std::marker::PhantomData;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use euc_memory::MemTag;

use crate::{lock, JobDesc, JobSystem, TaskPriority, WaitSpan};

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
        let job = move || {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
                shared.panicked.fetch_add(1, Ordering::Relaxed);
                lock(&state.panic).get_or_insert(payload);
            }
            // `f` has run and been dropped, with everything it borrowed. Only owned values are
            // used from here on, so the scope may return as soon as the count reaches zero.
            let mut pending = lock(&state.pending);
            *pending -= 1;
            if *pending == 0 {
                state.done.notify_all();
            }
        };
        let job: Box<dyn FnOnce() + Send + 'scope> = Box::new(job);
        #[allow(unsafe_code)]
        // SAFETY: only the trait object's lifetime changes, which leaves its layout alone. The
        // job may borrow data that lives for `'scope`, and `JobSystem::scope` does not return,
        // even by unwinding, until `pending` is back to zero. `pending` went up above, before
        // the job could run, and the job lowers it only after `f` has run and been dropped. The
        // pool cannot drop the job unrun meanwhile: it is borrowed for `'scope`, so it is not
        // dropped, and a queued job is always run (a dropping pool drains its queue first).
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
        let result = catch_unwind(AssertUnwindSafe(|| f(&scope)));
        self.wait_scope(&scope.state);
        let job_panic = lock(&scope.state.panic).take();
        match (result, job_panic) {
            (Err(payload), _) | (Ok(_), Some(payload)) => resume_unwind(payload),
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

    /// Blocks until `state` has no pending jobs, running queued jobs meanwhile.
    fn wait_scope(&self, state: &ScopeState) {
        if *lock(&state.pending) == 0 {
            return;
        }
        let _span = WaitSpan::begin(&self.shared);
        loop {
            // Bind first so the queue lock is released before the job runs.
            let job = lock(&self.shared.queue).pop();
            let ran = job.map(|job| job.run(&self.shared)).is_some();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    fn desc() -> JobDesc {
        JobDesc {
            name: "euc.kernel.scope_test",
            priority: TaskPriority::Normal,
            tag: MemTag::Kernel,
        }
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
                    std::thread::sleep(Duration::from_millis(1));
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
        let result = catch_unwind(AssertUnwindSafe(|| {
            jobs.scope(|scope| {
                scope.spawn(desc(), || panic!("scoped boom"));
                scope.spawn(desc(), || {
                    std::thread::sleep(Duration::from_millis(20));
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
}
