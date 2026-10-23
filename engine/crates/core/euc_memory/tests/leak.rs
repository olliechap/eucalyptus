//! Leak sampling with `EucAllocator` installed (MEM-05). One test per binary, so no other
//! test's allocations land between its marks.

use euc_memory::{with_tag, EucAllocator, LeakTracker, MemTag};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

#[inline(never)]
fn leaky(n: usize) -> Vec<Vec<u8>> {
    (0..n).map(|_| vec![1u8; 96]).collect()
}

#[test]
fn leak_sampler_reports_unfreed_sample() {
    // On: one in 8 small blocks, every large one.
    LeakTracker::set_sample_rate(8);
    LeakTracker::mark("a");
    let kept = with_tag(MemTag::Tools, || leaky(4_000));
    let freed = leaky(4_000);
    let large = with_tag(MemTag::Tools, || vec![0u8; 512 * 1024]);
    drop(freed);
    LeakTracker::mark("b");
    let after_b = leaky(800);
    // Sampling stays on (rate 0 would clear the samples), so what the diffs below allocate
    // lands after mark c.
    LeakTracker::mark("c");

    let sites = LeakTracker::diff("a", Some("b")).unwrap();
    let tools: Vec<_> = sites.iter().filter(|s| s.tag == MemTag::Tools).collect();
    let bytes: u64 = tools.iter().map(|s| s.live_bytes_estimate).sum();
    let count: u64 = tools.iter().map(|s| s.live_count_estimate).sum();
    // 4,000 boxes of 96 bytes kept and one 512 KiB block, within sampling noise; the freed
    // boxes are gone from the live set.
    assert!(
        (3_000..=5_000).contains(&(count - 1)),
        "estimated {count} live Tools allocations"
    );
    assert!(bytes >= 512 * 1024 + 3_000 * 96, "{bytes}");
    assert!(
        tools.iter().any(|s| s.live_count_estimate == 1
            && s.samples == 1
            && s.live_bytes_estimate == 512 * 1024),
        "the large block is its own site: {tools:?}"
    );
    #[cfg(any(unix, windows))]
    assert!(tools.iter().all(|s| !s.frames.is_empty()), "{tools:?}");
    let untagged: u64 = sites
        .iter()
        .filter(|s| s.tag == MemTag::Untagged)
        .map(|s| s.live_count_estimate)
        .sum();
    assert!(
        untagged < 1_000,
        "the freed boxes left the live set: {untagged}"
    );

    // From b to c, only what came after b.
    let since: u64 = LeakTracker::diff("b", Some("c"))
        .unwrap()
        .iter()
        .map(|s| s.live_count_estimate)
        .sum();
    assert!((400..=1_400).contains(&since), "{since}");
    assert!(LeakTracker::diff("b", Some("a")).is_err());
    assert!(LeakTracker::diff("nope", None).is_err());

    // Freeing removes samples.
    let live = LeakTracker::stats().live_samples;
    drop((kept, large, after_b));
    assert!(LeakTracker::stats().live_samples < live);
    assert!(LeakTracker::diff("a", Some("b"))
        .unwrap()
        .iter()
        .all(|s| s.tag != MemTag::Tools));
    assert_eq!(LeakTracker::stats().dropped, 0);

    // Rate 0 clears what is left, so frees stop looking.
    let still = leaky(10);
    LeakTracker::set_sample_rate(0);
    assert_eq!(LeakTracker::stats().live_samples, 0);
    assert!(LeakTracker::diff("a", None).unwrap().is_empty());
    drop(still);
}
