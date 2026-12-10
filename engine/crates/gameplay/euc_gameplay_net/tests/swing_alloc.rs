//! ECS-34 (the #709 review's N4): reading an open melee swing's impacts allocates nothing on a
//! steady server tick. Before, `World::read_events::<ShotImpact>()` copied the tick's impacts
//! into a new `Vec` once a tick for each weapon with an open swing; the server now reads them in
//! place (`World::events`) and gathers the swing's targets into a buffer its book keeps.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

use euc_gameplay_net::SwingImpactProbe;
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const SWINGS: usize = 32;
const TARGETS: usize = 4;

fn main() {
    let mut probe = SwingImpactProbe::new(SWINGS, TARGETS);
    // The first tick grows the book's buffer.
    probe.prepare();
    probe.run();
    assert_eq!(
        probe.counted(),
        vec![TARGETS; SWINGS],
        "every swing counts each target it hit"
    );
    let ticks = 600;
    let mut allocated = 0;
    for _ in 0..ticks {
        probe.prepare();
        let before = allocations();
        probe.run();
        allocated += allocations() - before;
    }
    assert_eq!(
        probe.counted(),
        vec![TARGETS; SWINGS],
        "a target is counted once a swing"
    );
    assert_eq!(
        allocated, 0,
        "reading {SWINGS} open swings' impacts allocated {allocated} times in {ticks} ticks"
    );
    println!(
        "swing_alloc: {SWINGS} open swings, {TARGETS} targets each, {ticks} ticks: reading the impacts allocated nothing"
    );
}
