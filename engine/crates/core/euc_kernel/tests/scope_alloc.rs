//! A batch on a reserved pool allocates nothing (KERN-31): `parallel_for` and
//! `parallel_chunks_mut` queue their parts without a box or a completion, a scope reuses a kept
//! state, and `JobSystem::reserve` sizes the queue lane and the kept states for the batches'
//! peak queue depth and nesting up front, so no batch allocates however the threads are
//! scheduled, at 0 and 3 workers and in the ordered modes. Exactly one test in its own binary
//! with `harness = false`: the counting allocator counts every thread (`common::alone`).

mod common;

use euc_kernel::{JobMode, JobSystem};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    common::alone::run(
        "a_warm_batch_allocates_nothing",
        a_warm_batch_allocates_nothing,
    );
}

/// The most jobs [`batches`] queues at once: 32 parts of one batch, or a nested batch's 4 outer
/// parts and the 8 inner parts of each.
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
        jobs.reserve(QUEUE_DEPTH, SCOPE_STATES);
        let mut data = vec![1u32; 2_000];
        let sums: Vec<_> = (0..2_000)
            .map(|_| std::sync::atomic::AtomicU32::new(0))
            .collect();
        // No warm-up: the reservation sized the lane and the kept states, and every worker
        // has started, so even the first batch allocates nothing.
        common::alone::wait_for_threads(1 + jobs.worker_count(), name);
        let before = GLOBAL.report().allocations;
        for _ in 0..16 {
            batches(&jobs, &mut data, &sums);
        }
        let made = GLOBAL.report().allocations - before;
        common::alone::assert_threads(1 + jobs.worker_count(), name);
        report.push((name, made));
    }
    println!("allocations in 16 rounds on a reserved pool (3 batches each): {report:?}");
    for (name, made) in report {
        assert_eq!(made, 0, "{name}: a warm batch allocated {made} times");
    }
}
