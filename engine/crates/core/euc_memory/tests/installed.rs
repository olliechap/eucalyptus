//! `EucAllocator` installed as this test binary's global allocator.

use euc_memory::{flush_thread_counters, tag_stats, with_tag, EucAllocator, MemTag};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

#[test]
fn boxes_and_vecs_are_charged_to_the_current_tag() {
    flush_thread_counters();
    let before = tag_stats(MemTag::Tools);
    let (big, small) = with_tag(MemTag::Tools, || {
        let big = vec![7u8; 200_000];
        let small: Vec<String> = (0..10).map(|n| n.to_string()).collect();
        (big, small)
    });
    flush_thread_counters();
    let held = tag_stats(MemTag::Tools);
    assert!(held.live_bytes >= before.live_bytes + 200_000);
    assert!(held.allocations >= before.allocations + 12);
    // Freed outside the tag: the large block still frees against Tools.
    drop(big);
    flush_thread_counters();
    assert!(tag_stats(MemTag::Tools).live_bytes <= held.live_bytes - 200_000);
    assert_eq!(small.len(), 10);
}
