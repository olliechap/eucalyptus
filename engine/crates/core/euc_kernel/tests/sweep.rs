//! KERN-11b: the `Normal` mode's per-worker deques, injector and priority sweep.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use euc_kernel::{JobDesc, JobHandle, JobSystem, TaskPriority};

fn desc(priority: TaskPriority) -> JobDesc {
    JobDesc {
        name: "sweep.test",
        priority,
        tag: euc_memory::MemTag::Kernel,
    }
}

/// Waits for `handle` without running queued jobs on this thread, for jobs that block until
/// this thread lets them go.
fn wait_idle(handle: &JobHandle) {
    while !handle.is_done() {
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn critical_job_runs_before_queued_normal_work() {
    const WORKERS: usize = 4;
    const NORMAL: usize = 1_000;
    let jobs = Arc::new(JobSystem::new(WORKERS));
    let gate = Arc::new(AtomicBool::new(false));
    let next = Arc::new(AtomicUsize::new(0));
    let handles = Arc::new(Mutex::new(Vec::new()));
    // Each worker's `Normal` deque fills from a job on that worker: the barrier holds the four
    // fillers until each has a worker of its own. What a full deque refuses goes to the injector.
    let barrier = Arc::new(Barrier::new(WORKERS));
    let fillers: Vec<JobHandle> = (0..WORKERS)
        .map(|_| {
            let (jobs2, gate, next, handles, barrier) = (
                Arc::clone(&jobs),
                Arc::clone(&gate),
                Arc::clone(&next),
                Arc::clone(&handles),
                Arc::clone(&barrier),
            );
            jobs.spawn(desc(TaskPriority::Normal), move || {
                barrier.wait();
                for _ in 0..NORMAL / WORKERS {
                    let (gate, next) = (Arc::clone(&gate), Arc::clone(&next));
                    let handle = jobs2.spawn(desc(TaskPriority::Normal), move || {
                        while !gate.load(Ordering::Acquire) {
                            std::thread::yield_now();
                        }
                        next.fetch_add(1, Ordering::SeqCst);
                    });
                    handles.lock().unwrap().push(handle);
                }
            })
        })
        .collect();
    for filler in &fillers {
        wait_idle(filler);
    }
    let started_at = Arc::new(AtomicUsize::new(usize::MAX));
    let critical = {
        let (next, started_at) = (Arc::clone(&next), Arc::clone(&started_at));
        jobs.spawn(desc(TaskPriority::Critical), move || {
            started_at.store(next.load(Ordering::SeqCst), Ordering::SeqCst);
        })
    };
    gate.store(true, Ordering::Release);
    critical.wait();
    for handle in handles.lock().unwrap().iter() {
        handle.wait();
    }
    let at = started_at.load(Ordering::SeqCst);
    // At most the jobs the workers were already in when the gate opened ran before it.
    assert!(
        at < NORMAL,
        "the critical job started after {at} normal jobs"
    );
    assert!(
        at <= WORKERS,
        "the critical job started after {at} normal jobs"
    );
    assert_eq!(next.load(Ordering::SeqCst), NORMAL);
}

#[test]
fn jobs_spawned_on_one_worker_are_stolen_by_the_others() {
    let jobs = Arc::new(JobSystem::new(4));
    let threads = Arc::new(Mutex::new(BTreeSet::new()));
    let parent = {
        let (inner, threads) = (Arc::clone(&jobs), Arc::clone(&threads));
        jobs.spawn(desc(TaskPriority::Normal), move || {
            let handles: Vec<JobHandle> = (0..64)
                .map(|_| {
                    let threads = Arc::clone(&threads);
                    inner.spawn(desc(TaskPriority::Normal), move || {
                        threads
                            .lock()
                            .unwrap()
                            .insert(format!("{:?}", std::thread::current().id()));
                        std::thread::sleep(Duration::from_micros(500));
                    })
                })
                .collect();
            for handle in &handles {
                handle.wait();
            }
        })
    };
    wait_idle(&parent);
    let ran_on = threads.lock().unwrap().len();
    assert!(ran_on >= 2, "64 jobs ran on {ran_on} thread");
    assert!(jobs.stats().stolen > 0, "{:?}", jobs.stats());
}

#[test]
fn full_deque_overflows_to_the_injector() {
    let jobs = Arc::new(JobSystem::new(2));
    let runs: Arc<Vec<AtomicU8>> = Arc::new((0..1_000).map(|_| AtomicU8::new(0)).collect());
    let parent = {
        let (inner, runs) = (Arc::clone(&jobs), Arc::clone(&runs));
        jobs.spawn(desc(TaskPriority::Normal), move || {
            let handles: Vec<JobHandle> = (0..runs.len())
                .map(|i| {
                    let runs = Arc::clone(&runs);
                    inner.spawn(desc(TaskPriority::Normal), move || {
                        runs[i].fetch_add(1, Ordering::SeqCst);
                    })
                })
                .collect();
            for handle in &handles {
                handle.wait();
            }
        })
    };
    parent.wait();
    assert!(runs.iter().all(|r| r.load(Ordering::SeqCst) == 1));
    // One job from this thread, and what the worker's 256-token deque refused.
    let injected = jobs.stats().injected;
    assert!(injected > 1, "{:?}", jobs.stats());
}

#[test]
fn every_job_runs_once_under_contention() {
    const THREADS: usize = 8;
    const SPAWNS: usize = 10_000;
    let jobs = Arc::new(JobSystem::new(4));
    let runs: Arc<Vec<AtomicU8>> = Arc::new(
        (0..THREADS * SPAWNS * 2)
            .map(|_| AtomicU8::new(0))
            .collect(),
    );
    let priorities = [
        TaskPriority::Critical,
        TaskPriority::High,
        TaskPriority::Normal,
        TaskPriority::Background,
    ];
    std::thread::scope(|scope| {
        for t in 0..THREADS {
            let (jobs, runs) = (Arc::clone(&jobs), Arc::clone(&runs));
            scope.spawn(move || {
                for batch in (0..SPAWNS).step_by(100) {
                    let handles: Vec<JobHandle> = (batch..batch + 100)
                        .map(|i| {
                            let slot = (t * SPAWNS + i) * 2;
                            let (inner, runs) = (Arc::clone(&jobs), Arc::clone(&runs));
                            jobs.spawn(desc(priorities[i % 4]), move || {
                                runs[slot].fetch_add(1, Ordering::SeqCst);
                                // Every tenth job spawns one on its worker and waits for it.
                                if i.is_multiple_of(10) {
                                    let runs = Arc::clone(&runs);
                                    inner
                                        .spawn(desc(priorities[(i / 10) % 4]), move || {
                                            runs[slot + 1].fetch_add(1, Ordering::SeqCst);
                                        })
                                        .wait();
                                }
                            })
                        })
                        .collect();
                    for handle in &handles {
                        handle.wait();
                    }
                }
            });
        }
    });
    for (slot, run) in runs.iter().enumerate() {
        let want = u8::from(slot.is_multiple_of(2) || (slot / 2 % SPAWNS).is_multiple_of(10));
        assert_eq!(run.load(Ordering::SeqCst), want, "slot {slot}");
    }
    let stats = jobs.stats();
    assert_eq!(stats.submitted, stats.completed);
}
