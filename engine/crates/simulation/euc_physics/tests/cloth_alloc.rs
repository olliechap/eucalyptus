//! PHYS-12a: a warm cloth step allocates nothing: not with moving colliders, not when the
//! origin follows the frame, not when the quality changes. Its own test binary without
//! libtest's harness, so nothing else allocates while the counting allocator counts.

#[allow(dead_code)]
#[path = "support/cloth_scenes.rs"]
mod cloth_scenes;

use cloth_scenes::{cape, gallery, step_one, wp, DT};
use euc_memory::CountingAllocator;
use euc_physics::{ClothQuality, ClothSim};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let mut sim = ClothSim::new(&cape()).unwrap();
    let start = wp(0.0, 0.0, 0.0);
    step_one(&mut sim, start, 0, 0);
    let first_origin = sim.positions().0;

    let before = GLOBAL.report().allocations;
    for tick in 1..900 {
        if tick == 300 {
            sim.set_quality(ClothQuality::Low);
        }
        step_one(&mut sim, start, 0, tick);
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_ne!(sim.positions().0, first_origin, "the origin followed");
    assert_eq!(allocated, 0, "allocations in 899 warm steps");

    // A sheet folding over itself on a box; its own colliders are a list a tick.
    let mut sheet = gallery().pop().unwrap();
    let mut own = 0;
    for tick in 0..sheet.ticks {
        let (wind, colliders) = (sheet.drive)(&mut sheet.sim, tick);
        let before = GLOBAL.report().allocations;
        sheet.sim.step(DT, wind, &colliders).unwrap();
        own += GLOBAL.report().allocations - before;
    }
    assert_eq!(own, 0, "allocations of a sheet that keeps out of itself");
    println!("cloth_alloc: 899 warm steps of a 600-particle cape allocated nothing");
}
