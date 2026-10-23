//! Leak sampling off (MEM-05): its own binary, since the sample rate is process-wide.

use euc_memory::{EucAllocator, LeakTracker};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

#[test]
fn sample_rate_zero_records_nothing() {
    LeakTracker::set_sample_rate(0);
    LeakTracker::mark("start");
    let small: Vec<Vec<u64>> = (0..10_000).map(|n| vec![n]).collect();
    let big = vec![0u8; 256 * 1024];
    let stats = LeakTracker::stats();
    assert_eq!((stats.taken, stats.live_samples), (0, 0));
    assert!(LeakTracker::diff("start", None).unwrap().is_empty());
    drop((small, big));
}
