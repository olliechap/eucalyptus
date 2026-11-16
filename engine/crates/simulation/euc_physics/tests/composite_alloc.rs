//! PHYS-29 (`reviews/phys29-plan-review.md`, D2): once warm, a character capsule's contact
//! query on a triangle mesh, a height field or a compound allocates nothing. The enumerator's
//! leaf list is a reused per-thread scratch and the triangle clip works on fixed arrays. Its
//! own test binary without libtest's harness, so nothing else allocates while the counting
//! allocator counts.

use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let mut queries = euc_physics::faults::composite_queries();
    assert_eq!(queries(), 12, "every query finds its contact");
    let before = GLOBAL.report().allocations;
    let found = queries();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!((found, allocated), (12, 0), "found, allocated");
    println!("composite_alloc: 12 warm composite queries allocated nothing");
}
