//! MEM-24: the global allocator's benches, the module spec's `bench_global_small` (64 B, one
//! thread; 12 ns target, 20 ns limit), `bench_tag_overhead` (against the untagged backend; 5%,
//! limit 10%) and `bench_global_mt` (64 B, 14 threads, a fifth of the frees on another thread;
//! 25 ns, limit 50 ns) rows. Release measurements, not tests:
//! `cargo test -p euc_memory --release --test bench_global -- --ignored --nocapture --test-threads 1`.
//! They print their numbers and write no `verify/baselines` samples (the qa-lead's). Their
//! targets are for the reference machine; elsewhere the numbers are a before-and-after
//! comparison only.

// A bench measures wall time; nothing here runs on the fixed tick.
#![allow(clippy::disallowed_methods)]
#![cfg(not(any(miri, target_arch = "wasm32")))]

use std::alloc::{GlobalAlloc, Layout};
use std::hint::black_box;
use std::sync::mpsc;
use std::time::Instant;

use euc_memory::{with_tag, EucAllocator, MemTag};
use mimalloc::MiMalloc;

static TAGGED: EucAllocator = EucAllocator::new();
static UNTAGGED: MiMalloc = MiMalloc;

/// Blocks live at once in a batch: enough to leave the block just freed, few enough to stay in
/// cache.
const BATCH: usize = 256;
const BATCHES: usize = 400;
const SAMPLES: usize = 101;
const THREADS: usize = 14;

fn layout() -> Layout {
    Layout::from_size_align(64, 8).unwrap()
}

/// The median nanoseconds of one allocation and its free, over [`SAMPLES`] samples of
/// [`BATCHES`] batches.
fn pair_ns(allocator: &impl GlobalAlloc) -> f64 {
    let mut blocks = [std::ptr::null_mut::<u8>(); BATCH];
    let mut samples: Vec<f64> = (0..SAMPLES)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..BATCHES {
                for block in &mut blocks {
                    // SAFETY: the layout has a non-zero size.
                    *block = black_box(unsafe { allocator.alloc(layout()) });
                }
                for block in &blocks {
                    // SAFETY: made just above with this layout, freed once.
                    unsafe { allocator.dealloc(black_box(*block), layout()) };
                }
            }
            start.elapsed().as_secs_f64() * 1e9 / (BATCH * BATCHES) as f64
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[SAMPLES / 2]
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_global_small() {
    let _alone = euc_verify_harness::bench::exclusive();
    let ns = with_tag(MemTag::Ecs, || pair_ns(&TAGGED));
    println!("euc_memory::bench_global_small: median {ns:.2} ns");
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_tag_overhead() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut runs: Vec<(f64, f64)> = (0..5)
        .map(|_| {
            (
                pair_ns(&UNTAGGED),
                with_tag(MemTag::Ecs, || pair_ns(&TAGGED)),
            )
        })
        .collect();
    runs.sort_by(|a, b| (a.1 / a.0).total_cmp(&(b.1 / b.0)));
    let (untagged, tagged) = runs[runs.len() / 2];
    println!(
        "euc_memory::bench_tag_overhead: median {:.1}% ({tagged:.2} ns against {untagged:.2} ns)",
        (tagged / untagged - 1.0) * 100.0
    );
}

/// Each thread's own time for a pair, a fifth of the blocks freed by the next thread.
fn contended_ns(allocator: &'static (impl GlobalAlloc + Sync)) -> f64 {
    let (senders, receivers): (Vec<_>, Vec<_>) = (0..THREADS)
        .map(|_| mpsc::sync_channel::<Vec<usize>>(4))
        .unzip();
    let mut samples: Vec<f64> = std::thread::scope(|s| {
        let runs: Vec<_> = receivers
            .into_iter()
            .enumerate()
            .map(|(n, inbox)| {
                let next = senders[(n + 1) % THREADS].clone();
                s.spawn(move || {
                    with_tag(MemTag::Ecs, || {
                        let mut ns = 0.0;
                        let rounds = 200;
                        for _ in 0..rounds {
                            let mut passed = Vec::with_capacity(BATCH * 2);
                            let start = Instant::now();
                            for i in 0..BATCH * 10 {
                                // SAFETY: the layout has a non-zero size; each block is freed
                                // once, here or by the next thread.
                                unsafe {
                                    let block = black_box(allocator.alloc(layout()));
                                    if i % 5 == 0 {
                                        passed.push(block.expose_provenance());
                                    } else {
                                        allocator.dealloc(block, layout());
                                    }
                                }
                            }
                            ns += start.elapsed().as_secs_f64() * 1e9;
                            next.send(passed).unwrap();
                            let theirs = inbox.recv().unwrap();
                            let start = Instant::now();
                            for block in &theirs {
                                // SAFETY: the thread before made it and gave it away.
                                unsafe {
                                    allocator.dealloc(
                                        std::ptr::with_exposed_provenance_mut(*block),
                                        layout(),
                                    );
                                }
                            }
                            ns += start.elapsed().as_secs_f64() * 1e9;
                        }
                        ns / (rounds * BATCH * 10) as f64
                    })
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    samples.sort_by(f64::total_cmp);
    samples[THREADS / 2]
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_global_mt() {
    let _alone = euc_verify_harness::bench::exclusive();
    let median = |mut runs: Vec<f64>| {
        runs.sort_by(f64::total_cmp);
        runs[runs.len() / 2]
    };
    let tagged = median((0..9).map(|_| contended_ns(&TAGGED)).collect());
    let untagged = median((0..9).map(|_| contended_ns(&UNTAGGED)).collect());
    println!(
        "euc_memory::bench_global_mt: median {tagged:.2} ns a pair on {THREADS} threads \
         ({untagged:.2} ns untagged)"
    );
}
