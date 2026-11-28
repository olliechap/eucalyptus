//! A batch on a reserved pool allocates nothing (KERN-31, KERN-34): `parallel_for`,
//! `parallel_chunks_mut` and `parallel_rows` queue their parts without a box or a completion,
//! `Scope::spawn` holds a closure that fits in the job itself, a scope reuses a kept
//! state, and `JobSystem::reserve` sizes the queue lane and the kept states for the batches'
//! peak queue depth and nesting up front, so no batch allocates however the threads are
//! scheduled, at 0 and 3 workers and in the ordered modes. Exactly one test in its own binary
//! with `harness = false` (`common::alone`). The batches run on job workers, so the test reads
//! the process-wide count (`CountingAllocator::report`), not `CountingAllocator::measure`, and
//! checks around the window that the process holds only the threads it made ([`threads`]).

mod common;

use euc_kernel::{JobDesc, JobMode, JobSystem, Reservation, TaskPriority};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    common::alone::run(
        "a_warm_batch_allocates_nothing",
        a_warm_batch_allocates_nothing,
    );
}

/// The most jobs [`batches`] queues at once: 32 parts of one batch, 32 scoped jobs, or a nested
/// batch's 4 outer parts and the 8 inner parts of each.
const QUEUE_DEPTH: usize = 4 + 4 * 8;
/// The most scopes [`batches`] has at once: the nested batch's outer scope and one per part.
const SCOPE_STATES: usize = 1 + 4;

/// 32 parts of each batch kind, as a physics batch of 2,000 items in 32 jobs makes.
fn batches(jobs: &JobSystem, data: &mut [u32], sums: &[std::sync::atomic::AtomicU32]) {
    jobs.parallel_chunks_mut(data, data.len().div_ceil(32), |offset, part| {
        for (i, value) in part.iter_mut().enumerate() {
            *value = value.wrapping_mul(31).wrapping_add((offset + i) as u32);
        }
    });
    jobs.parallel_for(0..sums.len(), sums.len().div_ceil(32), |i| {
        sums[i].fetch_add(i as u32, std::sync::atomic::Ordering::Relaxed);
    });
    // A nested batch takes a second kept state while the first is in use.
    jobs.parallel_for(0..4, 1, |_| jobs.parallel_for(0..64, 8, |_| {}));
    // KERN-34: 32 row bands of two buffers, and 32 scoped jobs that borrow the caller's data.
    let (colour, rest) = data.split_at_mut(32 * 31);
    let depth = &mut rest[..32 * 31];
    jobs.parallel_rows(31, 1, (colour, depth), |row, (c, d)| {
        c[0] = c[0].wrapping_add(row as u32);
        d[0] = d[0].wrapping_add(1);
    });
    let desc = JobDesc {
        name: "scope_alloc.spawn",
        priority: TaskPriority::Normal,
        tag: euc_memory::MemTag::Kernel,
    };
    jobs.scope(|scope| {
        for (i, sum) in sums.iter().enumerate().step_by(62).take(32) {
            scope.spawn(desc, move || {
                sum.fetch_add(i as u32, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
}

fn a_warm_batch_allocates_nothing() {
    let modes = [
        ("0 workers", 0, JobMode::Normal),
        ("3 workers", 3, JobMode::Normal),
        (
            "deterministic, 3 workers",
            3,
            JobMode::Deterministic {
                single_thread: false,
            },
        ),
        (
            "deterministic, one thread",
            0,
            JobMode::Deterministic {
                single_thread: true,
            },
        ),
        ("shuffle", 0, JobMode::Shuffle { seed: 7 }),
    ];
    let mut report = Vec::new();
    for (name, workers, mode) in modes {
        let jobs = JobSystem::with_mode(workers, mode);
        jobs.reserve(Reservation {
            queue_depth: QUEUE_DEPTH,
            scope_states: SCOPE_STATES,
        });
        let mut data = vec![1u32; 2_000];
        let sums: Vec<_> = (0..2_000)
            .map(|_| std::sync::atomic::AtomicU32::new(0))
            .collect();
        // No warm-up: the reservation sized the lane and the kept states, and every worker
        // has started, so even the first batch allocates nothing.
        threads::wait_for(1 + jobs.worker_count(), name);
        let before = GLOBAL.report().allocations;
        for _ in 0..16 {
            batches(&jobs, &mut data, &sums);
        }
        let made = GLOBAL.report().allocations - before;
        threads::assert(1 + jobs.worker_count(), name);
        report.push((name, made, jobs.stats().boxed_spawns));
    }
    println!(
        "allocations and boxed spawns in 16 rounds on a reserved pool (5 batches each): {report:?}"
    );
    for (name, made, boxed) in report {
        assert_eq!(made, 0, "{name}: a warm batch allocated {made} times");
        assert_eq!(
            boxed, 0,
            "{name}: {boxed} scoped closures did not fit the inline slot"
        );
    }
}

/// The thread guard for a process-wide count: every thread allocates into it, so the test checks,
/// where the platform says, that the process holds exactly the threads the test made. It waits for
/// that before the window, since Tracy's threads name themselves only once they run, and checks
/// it strictly after. (Moved here from `common::alone` when TRAN-30 gave the single-thread tests
/// `CountingAllocator::measure`.)
mod threads {
    /// The process's live threads on Linux, leaving out Tracy's (`Tracy Profiler` and its
    /// workers, started by the profiler client the dev-dependencies link), which allocate through
    /// Tracy's own allocator, never the Rust global one; `None` where the platform does not say.
    fn live() -> Option<usize> {
        #[cfg(target_os = "linux")]
        {
            let tasks = std::fs::read_dir("/proc/self/task").ok()?;
            Some(
                tasks
                    .flatten()
                    .filter(|task| {
                        let name =
                            std::fs::read_to_string(task.path().join("comm")).unwrap_or_default();
                        !name.starts_with("Tracy ")
                    })
                    .count(),
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// Fails unless the process holds `want` threads, where the platform says. Call it outside
    /// the counted window: it allocates.
    pub fn assert(want: usize, when: &str) {
        if let Some(live) = live() {
            assert_eq!(
                live, want,
                "{when}: {live} threads, want {want}; another thread would share the count"
            );
        }
    }

    /// Waits, for at most about 5 s, until the process holds `want` threads, then checks as
    /// [`assert`] does. Call it before the counted window.
    pub fn wait_for(want: usize, when: &str) {
        for _ in 0..500 {
            if live().is_none_or(|live| live == want) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert(want, when);
    }
}
