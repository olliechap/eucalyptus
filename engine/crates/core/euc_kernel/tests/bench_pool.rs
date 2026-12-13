//! KERN-11b: the pool's benches, rows in `verify/baselines/reference/euc_kernel.json`. Release
//! measurements, not tests:
//! `cargo test -p euc_kernel --release --test bench_pool -- --ignored --nocapture --test-threads 1`.
//! Their targets are for the 16-core reference machine; on a smaller machine the numbers are a
//! before-and-after comparison only.

use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_kernel::{JobDesc, JobSystem, TaskPriority};

const DESC: JobDesc = JobDesc {
    name: "bench_pool",
    priority: TaskPriority::Normal,
    tag: euc_memory::MemTag::Kernel,
};

/// Workers for the parallel benches: the spec's 14, or what the machine has less one.
fn workers() -> usize {
    std::thread::available_parallelism()
        .map_or(2, usize::from)
        .saturating_sub(1)
        .clamp(1, 14)
}

/// The median of `runs` calls of `f`, each returning its own measure.
fn median(runs: usize, mut f: impl FnMut() -> f64) -> f64 {
    let mut values: Vec<f64> = (0..runs).map(|_| f()).collect();
    values.sort_by(f64::total_cmp);
    values[runs / 2]
}

/// Busy work for about `ns` nanoseconds.
fn spin_for(ns: u64) {
    let until = Instant::now() + Duration::from_nanos(ns);
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_spawn_empty() {
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(1);
    const N: usize = 10_000;
    let ns = median(51, || {
        let started = Instant::now();
        jobs.scope(|scope| {
            for _ in 0..N {
                scope.spawn(DESC, || {
                    black_box(());
                });
            }
        });
        started.elapsed().as_secs_f64() * 1e9 / N as f64
    });
    println!("bench_spawn_empty: {ns:.1} ns a job (1 worker)");
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_steal_latency() {
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = Arc::new(JobSystem::new(2));
    let origin = Instant::now();
    let ns = median(1_001, || {
        let pushed = Arc::new(AtomicU64::new(0));
        let started = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let (inner, p, s, d) = (
            Arc::clone(&jobs),
            Arc::clone(&pushed),
            Arc::clone(&started),
            Arc::clone(&done),
        );
        // The victim pushes one job on its deque and then stays busy, so only the other worker
        // can start it.
        let victim = jobs.spawn(DESC, move || {
            let (s2, d2) = (Arc::clone(&s), Arc::clone(&d));
            p.store(origin.elapsed().as_nanos() as u64, Ordering::SeqCst);
            let _ = inner.spawn(DESC, move || {
                s2.store(origin.elapsed().as_nanos() as u64, Ordering::SeqCst);
                d2.store(true, Ordering::SeqCst);
            });
            while !d.load(Ordering::SeqCst) {
                std::hint::spin_loop();
            }
        });
        victim.wait();
        started
            .load(Ordering::SeqCst)
            .saturating_sub(pushed.load(Ordering::SeqCst)) as f64
    });
    println!(
        "bench_steal_latency: median {ns:.0} ns push to start (2 workers, the thief may be parked)"
    );
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_par_for() {
    let _alone = euc_verify_harness::bench::exclusive();
    let workers = workers();
    let jobs = JobSystem::new(workers);
    let items: Vec<AtomicU64> = (0..1_000_000).map(|_| AtomicU64::new(0)).collect();
    let us = median(101, || {
        let started = Instant::now();
        jobs.parallel_for(0..items.len(), 4096, |i| {
            items[i].fetch_add(1, Ordering::Relaxed);
        });
        started.elapsed().as_secs_f64() * 1e6
    });
    println!("bench_par_for: {us:.1} µs over 1M items, chunk 4096, {workers} workers");
}

fn fork(jobs: &JobSystem, leaves: usize) -> usize {
    if leaves <= 1 {
        return black_box(1);
    }
    let half = leaves / 2;
    let (a, b) = jobs.join(|| fork(jobs, half), || fork(jobs, leaves - half));
    a + b
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_fork_join() {
    let _alone = euc_verify_harness::bench::exclusive();
    let workers = workers();
    let jobs = JobSystem::new(workers);
    let ms = median(21, || {
        let started = Instant::now();
        assert_eq!(fork(&jobs, 100_000), 100_000);
        started.elapsed().as_secs_f64() * 1e3
    });
    println!("bench_fork_join: {ms:.2} ms for 100k leaves, {workers} workers");
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_frame_sim() {
    let _alone = euc_verify_harness::bench::exclusive();
    let workers = workers();
    // 5 ms of work a thread in 1,000 tasks of 5 µs, for each worker.
    let tasks = 1_000 * workers;
    let serial = Duration::from_micros(5) * tasks as u32;
    let jobs = JobSystem::new(workers);
    let ms = median(21, || {
        let started = Instant::now();
        jobs.parallel_for(0..tasks, 8, |_| spin_for(5_000));
        started.elapsed().as_secs_f64() * 1e3
    });
    // The caller helps while it waits, so `workers + 1` threads run the frame.
    let ideal = serial.as_secs_f64() * 1e3 / (workers + 1) as f64;
    println!(
        "bench_frame_sim: {ms:.2} ms, {:.1}% of linear speed-up on {} threads",
        ideal / ms * 100.0,
        workers + 1
    );
}
