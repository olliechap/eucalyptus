//! PHYS-48: once warm, PHYS-31's band (a capsule core sunk into a cuboid, a hull, a compound
//! at its seam, a mesh sheet and a height field) allocates nothing: its part lists and axes are
//! a reused per-thread scratch. Its own test binary without libtest's harness, so nothing else
//! allocates while the counting allocator counts.

use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let mut queries = euc_physics::faults::band_queries();
    let (bands, found) = queries();
    assert_eq!(
        (bands, found),
        (15, 15),
        "every query is a band answer with a contact"
    );
    let before = GLOBAL.report().allocations;
    let (bands, found) = queries();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(
        (bands, found, allocated),
        (15, 15, 0),
        "bands, found, allocated"
    );
    println!("band_alloc: 15 warm band answers allocated nothing");
}
