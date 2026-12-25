//! PHYS-09a and PHYS-09b: once its scratch is made, the contact kernel allocates nothing, whatever the
//! pair, and nor do meshes, height fields and compounds once a pair of them has been seen. Its own
//! test binary without libtest's harness, so nothing else allocates while the counting allocator
//! counts. With `EUC_NARROW_BENCH=1` it times each pair as well (run it in release).

// A bench measures wall time.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_memory::CountingAllocator;
use euc_physics::narrow_probe::{every_composite, every_pair, every_wide_body, nested_bodies, Run};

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
                *median = median_ns(run) / COUNT as f64;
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
    // As many contacts at once as a sort that allocates would need memory for.
    every_wide_body(&mut |ground, width, warm, run| {
        // Two of its lists change places as it works, so each needs a turn at being the longer.
        for _ in 0..4 {
            assert!(run() > 0, "{width} m on {ground}");
        }
        let before = GLOBAL.report().allocations;
        run();
        let allocated = GLOBAL.report().allocations - before;
        assert_eq!(allocated, 0, "{width} m on {ground}");
        if bench {
            let us = median_ns(run) / 1e3;
            println!("bench_narrow_wide {width} m box on {ground}, warm {warm}: {us:.0} us");
        }
    });
    let mut steps = Vec::new();
    let early = nested_bodies(40, &mut |step, run| {
        if step == 0 {
            run();
        }
        let before = GLOBAL.report().allocations;
        assert_eq!(run(), 20, "bodies in cylinders");
        assert_eq!(GLOBAL.report().allocations, before, "bodies in cylinders");
        if bench {
            steps.push(median_ns(run) / 1e6);
        }
    });
    if bench {
        steps.sort_by(f64::total_cmp);
        println!(
            "bench_narrow_nested 20 bodies in cylinders: median {:.2}, worst {:.2} ms a step; ended early {early:?}",
            steps[20], steps[39]
        );
    }
    assert!(pairs == 49 + 45 && touched > 10_000, "{pairs} {touched}");
    println!("narrow_alloc: {touched} contacts of {pairs} pairs of shapes allocated nothing");
    println!("narrow_alloc: {unproven} pushes not proven the least, the widest by {apart:.1e} m");
}

/// The median over 21 rounds of a run's time.
fn median_ns(run: &mut dyn FnMut() -> usize) -> f64 {
    let mut rounds: Vec<f64> = (0..21)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e9
        })
        .collect();
    rounds.sort_by(f64::total_cmp);
    rounds[10]
}
