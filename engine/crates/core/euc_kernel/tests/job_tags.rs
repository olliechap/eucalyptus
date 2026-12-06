//! KERN-37: a job's allocations are charged to its `JobDesc::tag`, with `EucAllocator` installed.

use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_memory::{flush_thread_counters, tag_stats, EucAllocator, MemTag};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

fn audio(name: &'static str) -> JobDesc {
    JobDesc {
        name,
        priority: TaskPriority::Normal,
        tag: MemTag::Audio,
    }
}

#[test]
fn a_tagged_job_charges_its_tag_on_every_path() {
    for workers in [0, 2] {
        let jobs = JobSystem::new(workers);
        flush_thread_counters();
        let before = tag_stats(MemTag::Audio);
        // A handle job.
        jobs.spawn(audio("audio.mix"), || {
            let block = vec![1u8; 100_000];
            std::hint::black_box(&block);
            flush_thread_counters();
        })
        .wait();
        flush_thread_counters();
        let after_spawn = tag_stats(MemTag::Audio);
        assert!(
            after_spawn.allocations > before.allocations,
            "{workers} workers: the spawned job's allocation went to Audio"
        );
        // A scoped job, boxed and inline.
        let mut out = Vec::new();
        jobs.scope(|scope| {
            scope.spawn(audio("audio.decode"), || {
                out = vec![2u8; 50_000];
                flush_thread_counters();
            });
        });
        flush_thread_counters();
        let after_scope = tag_stats(MemTag::Audio);
        assert!(
            after_scope.allocations > after_spawn.allocations,
            "{workers} workers: the scoped job's allocation went to Audio"
        );
        assert_eq!(out.len(), 50_000);
    }
}

#[test]
fn the_caller_keeps_its_tag_after_running_a_job_inline() {
    let jobs = JobSystem::new(0);
    euc_memory::with_tag(MemTag::Tools, || {
        jobs.spawn(audio("audio.inline"), || {}).wait();
        flush_thread_counters();
        let before = tag_stats(MemTag::Tools);
        let held = vec![3u8; 10_000];
        flush_thread_counters();
        assert!(tag_stats(MemTag::Tools).allocations > before.allocations);
        drop(held);
    });
}
