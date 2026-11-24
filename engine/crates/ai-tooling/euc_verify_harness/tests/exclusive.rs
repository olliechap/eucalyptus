//! The process-wide bench guard (VER-26): two benches in one binary never run at once, a
//! record without the guard fails, and a bench that panics under it leaves it usable.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use euc_verify_harness::bench::{exclusive, is_exclusive, record};

#[test]
fn two_benches_in_one_binary_never_overlap() {
    let spans = Arc::new(Mutex::new(Vec::new()));
    let benches: Vec<_> = (0..4)
        .map(|_| {
            let spans = Arc::clone(&spans);
            std::thread::spawn(move || {
                let _alone = exclusive();
                let start = Instant::now();
                std::thread::sleep(Duration::from_millis(20));
                record("euc_verify_harness::bench_overlap", "ms", &[1.0]);
                spans.lock().unwrap().push((start, Instant::now()));
            })
        })
        .collect();
    for bench in benches {
        bench.join().unwrap();
    }
    let mut spans = spans.lock().unwrap().clone();
    spans.sort();
    assert_eq!(spans.len(), 4);
    for pair in spans.windows(2) {
        assert!(pair[0].1 <= pair[1].0, "two benches overlapped: {pair:?}");
    }
}

#[test]
fn a_record_without_the_guard_fails() {
    let unguarded = std::thread::spawn(|| {
        assert!(!is_exclusive());
        record("euc_verify_harness::bench_unguarded", "ms", &[1.0]);
    });
    let message = unguarded
        .join()
        .expect_err("record panics without the guard");
    let message = message
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(message.contains("without holding"), "{message}");
}

#[test]
fn a_bench_that_panics_leaves_the_guard_usable() {
    let panicked = std::thread::spawn(|| {
        let _alone = exclusive();
        panic!("a bench that fails under the guard");
    });
    assert!(panicked.join().is_err());
    let recorded = std::thread::spawn(|| {
        let _alone = exclusive();
        // A helper may take it again on the same thread.
        let _again = exclusive();
        record("euc_verify_harness::bench_after_panic", "ms", &[1.0]);
        is_exclusive()
    });
    assert!(recorded.join().unwrap());
}
