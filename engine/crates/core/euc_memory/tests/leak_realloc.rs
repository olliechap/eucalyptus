//! A sampled block keeps its sample when it is resized (MEM-12): the sample follows the block
//! to its new address and size, and the free at the new address removes it. One test per
//! binary, so no other test's allocations land between its marks.

use euc_memory::{with_tag, EucAllocator, LeakTracker, MemTag, LARGE_ALLOCATION};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

/// The live Tools bytes the samples since `mark` stand for.
fn tools_since(mark: &str) -> Vec<u64> {
    let mut sizes: Vec<u64> = LeakTracker::diff(mark, None)
        .unwrap()
        .iter()
        .filter(|s| s.tag == MemTag::Tools)
        .map(|s| s.live_bytes_estimate)
        .collect();
    sizes.sort();
    sizes
}

#[test]
fn a_resized_sample_follows_its_block() {
    LeakTracker::set_sample_rate(1);
    LeakTracker::mark("start");
    // One small block and one large, each grown in place or moved by the backend.
    let (small, large) = with_tag(MemTag::Tools, || {
        let mut small: Vec<u8> = Vec::with_capacity(100);
        small.reserve_exact(4_000);
        let mut large: Vec<u8> = Vec::with_capacity(LARGE_ALLOCATION);
        large.reserve_exact(4 * LARGE_ALLOCATION);
        (small, large)
    });
    let (small_cap, large_cap) = (small.capacity() as u64, large.capacity() as u64);
    assert!(small_cap >= 4_000 && large_cap >= 4 * LARGE_ALLOCATION as u64);
    assert_eq!(
        tools_since("start"),
        vec![small_cap, large_cap],
        "each sample has its block's new size"
    );
    drop(small);
    drop(large);
    // The frees at the new addresses found the samples: none is left.
    assert_eq!(tools_since("start"), Vec::<u64>::new());
    LeakTracker::set_sample_rate(0);
    assert_eq!(LeakTracker::stats().live_samples, 0);
}
