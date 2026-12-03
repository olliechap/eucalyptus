//! KERN-36: the wake and wait floor of a small scope. A scope of 32 jobs that do almost nothing,
//! and a 32-part `parallel_for`, on a 3-worker pool, timed back to back and after an idle gap
//! (the workers parked, as between two frames). A release measurement, not a test:
//! `cargo test -p euc_kernel --release --test scope_wake -- --ignored --nocapture`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use euc_kernel::{JobDesc, JobSystem, TaskPriority};

const DESC: JobDesc = JobDesc {
    name: "scope_wake.spawn",
    priority: TaskPriority::Normal,
    tag: euc_memory::MemTag::Kernel,
};

fn scope32(jobs: &JobSystem, sums: &[AtomicU32]) {
    jobs.scope(|scope| {
        for (i, sum) in sums.iter().enumerate().take(32) {
            scope.spawn(DESC, move || {
                sum.fetch_add(i as u32, Ordering::Relaxed);
            });
        }
    });
}

fn for32(jobs: &JobSystem, sums: &[AtomicU32]) {
    jobs.parallel_for(0..sums.len(), sums.len().div_ceil(32), |i| {
        sums[i].fetch_add(i as u32, Ordering::Relaxed);
    });
}

/// Median and 90th percentile, in µs, of `runs` calls of `f`, each after `gap`.
fn time(runs: usize, gap: Duration, mut f: impl FnMut()) -> (f64, f64) {
    let mut us = Vec::with_capacity(runs);
    for _ in 0..runs {
        if !gap.is_zero() {
            std::thread::sleep(gap);
        }
        let started = Instant::now();
        f();
        us.push(started.elapsed().as_secs_f64() * 1e6);
    }
    us.sort_by(f64::total_cmp);
    (us[runs / 2], us[runs * 9 / 10])
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_scope_wake() {
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(3);
    let sums: Vec<AtomicU32> = (0..32).map(|_| AtomicU32::new(0)).collect();
    for _ in 0..200 {
        scope32(&jobs, &sums);
        for32(&jobs, &sums);
    }
    for (name, gap) in [
        ("back to back", Duration::ZERO),
        ("after 1 ms idle", Duration::from_millis(1)),
    ] {
        let (m, p) = time(2_000, gap, || scope32(&jobs, &sums));
        println!("32 spawns, {name}: median {m:.1} µs, p90 {p:.1} µs");
        let (m, p) = time(2_000, gap, || for32(&jobs, &sums));
        println!("32-part parallel_for, {name}: median {m:.1} µs, p90 {p:.1} µs");
    }
}
