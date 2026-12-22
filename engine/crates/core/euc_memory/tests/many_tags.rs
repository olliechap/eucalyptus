//! MEM-24: more tags than can have a span, each first used by several threads at once. In a
//! binary of its own, for the process's spans and its sealed-once tag registry.
#![cfg(not(any(
    miri,
    target_arch = "wasm32",
    euc_web_memory,
    euc_exact_tags,
    not(target_pointer_width = "64")
)))]

use std::sync::Barrier;

use euc_memory::{flush_thread_counters, tag_stats, tagged_spans, with_tag, EucAllocator, MemTag};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

const TAGS: usize = 190;
const THREADS: usize = 8;
const BLOCKS: usize = 20;
/// The most tags that get a span.
const MAX_SPANS: usize = 128;

#[test]
fn tags_past_the_span_limit_are_still_exact() {
    let tags: Vec<MemTag> = (0..TAGS)
        .map(|n| MemTag::register(format!("Many{n}").leak(), None).unwrap())
        .collect();
    let gate = Barrier::new(THREADS);
    let made: Vec<Vec<Box<[u8; 300]>>> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..THREADS)
            .map(|_| {
                s.spawn(|| {
                    let mut made = Vec::with_capacity(TAGS * BLOCKS);
                    for tag in &tags {
                        gate.wait();
                        with_tag(*tag, || {
                            made.extend((0..BLOCKS).map(|_| Box::new([1u8; 300])));
                        });
                    }
                    flush_thread_counters();
                    made
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    assert_eq!(tagged_spans(), MAX_SPANS);
    for tag in &tags {
        let stats = tag_stats(*tag);
        assert_eq!(stats.live_bytes, (THREADS * BLOCKS * 300) as i64);
        assert_eq!(stats.allocations, (THREADS * BLOCKS) as u64);
    }
    drop(made);
    flush_thread_counters();
    for tag in &tags {
        assert_eq!(tag_stats(*tag).live_bytes, 0);
    }
    // The default heap still has arenas for large blocks.
    assert_eq!(vec![1u8; 300 << 20].len(), 300 << 20);
}
