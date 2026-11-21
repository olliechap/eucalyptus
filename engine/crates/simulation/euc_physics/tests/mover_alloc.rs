//! PHYS-25 PR B (R84(1)): once warm, `move_and_slide` with the mover allocates nothing, in
//! every cost scene (`support/phys25_scenes.rs`), counting the moves alone. Its own test binary
//! without libtest's harness, so nothing else allocates while the counting allocator counts.

use euc_memory::CountingAllocator;
#[cfg(feature = "test-faults")]
use euc_physics::faults;

#[path = "support/phys25_scenes.rs"]
mod phys25_scenes;

use phys25_scenes::{run, scenes};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Allocations inside the moves of a scene's run, after an identical run in a fresh world of
/// its own warmed this thread's buffers (each run's path is the same, bit for bit).
fn warm_allocations(sc: &phys25_scenes::Scene) -> u64 {
    let _ = run(sc, 1, || 0);
    run(sc, 1, || GLOBAL.report().allocations)
        .iter()
        .map(|t| t.probed)
        .sum()
}

fn main() {
    #[cfg(feature = "test-faults")]
    let was = faults::set_mover_off(false);
    let mut total = 0;
    for sc in scenes() {
        let n = warm_allocations(&sc);
        println!(
            "mover_alloc: {} at {} m: {n} allocations in warm moves",
            sc.name, sc.off
        );
        total += n;
    }
    #[cfg(feature = "test-faults")]
    faults::set_mover_off(was);
    assert_eq!(total, 0, "warm moves allocated");
}
