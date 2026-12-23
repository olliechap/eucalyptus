//! PHYS-09a and PHYS-09b: once its scratch is made, the contact kernel allocates nothing, whatever the
//! pair, and nor do meshes, height fields and compounds once a pair of them has been seen. Its own
//! test binary without libtest's harness, so nothing else allocates while the counting allocator
//! counts. With `EUC_NARROW_BENCH=1` it times each pair as well (run it in release).

// A bench measures wall time.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_memory::CountingAllocator;
use euc_physics::narrow_probe::{every_composite, every_pair, Run};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const COUNT: usize = 100;

fn main() {
    let bench = std::env::var("EUC_NARROW_BENCH").is_ok();
    let (mut pairs, mut touched) = (0, 0);
    let mut measure = |a: &str, b: &str, runs: [Run<'_>; 2], warm: bool| {
        let mut medians = [0.0; 2];
        for (run, median) in runs.into_iter().zip(&mut medians) {
            if warm {
                run();
            }
            let before = GLOBAL.report().allocations;
            touched += run();
            let allocated = GLOBAL.report().allocations - before;
            assert_eq!(allocated, 0, "{a} against {b}");
            if bench {
                *median = median_ns(run);
            }
        }
        pairs += 1;
        if bench {
            let [resting, any] = medians;
            println!("bench_narrow {a} on {b}: resting {resting:.0} ns, any way round {any:.0} ns");
        }
    };
    let (unproven, apart) = every_pair(COUNT, &mut |a, b, runs| measure(a, b, runs, false));
    every_composite(COUNT, &mut |a, b, runs| measure(a, b, runs, true));
    assert!(pairs == 49 + 45 && touched > 10_000, "{pairs} {touched}");
    println!("narrow_alloc: {touched} contacts of {pairs} pairs of shapes allocated nothing");
    println!("narrow_alloc: {unproven} pushes not proven the least, the widest by {apart:.1e} m");
}

/// The median over 21 rounds of a contact's mean time.
fn median_ns(run: &mut dyn FnMut() -> usize) -> f64 {
    let mut rounds: Vec<f64> = (0..21)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e9 / COUNT as f64
        })
        .collect();
    rounds.sort_by(f64::total_cmp);
    rounds[10]
}
