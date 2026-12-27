//! PHYS-10a: once its scratch is made, the solver allocates nothing, with joints (PHYS-10c) or without, or in parts (PHYS-65). Its own test binary without libtest's
//! harness, so nothing else allocates while the counting allocator counts. With `EUC_SOLVE_BENCH=1` it times
//! 2,520 boxes in pyramids as well (run it in release).

// A bench measures wall time.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_memory::CountingAllocator;
use euc_physics::solve_probe::Pile;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    for mut pile in [Pile::new(2), Pile::tied(1), Pile::in_parts(9)] {
        pile.step();
        let before = GLOBAL.report().allocations;
        for _ in 0..5 {
            pile.step();
        }
        let allocated = GLOBAL.report().allocations - before;
        assert_eq!(allocated, 0);
    }
    println!("solve_alloc: ok");
    if std::env::var("EUC_SOLVE_BENCH").is_ok() {
        let mut pile = Pile::new(21);
        let [bodies, patches] = pile.step();
        let mut times: Vec<f64> = (0..101)
            .map(|_| {
                let start = Instant::now();
                pile.step();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "bench_solve {bodies} boxes, {patches} patches: median {:.2}, worst {:.2} ms a tick",
            times[50], times[100]
        );
    }
}
