//! PHYS-48: once warm, PHYS-31's band (a capsule core sunk into a cuboid, a hull, a compound
//! at its seam, a mesh sheet and a height field) allocates nothing: its part lists and axes are
//! a reused per-thread scratch. Nor do the pushes out of two colliders at a seam, nor
//! (PHYS-49) the whole contact query a character makes that ends at either. Its own test binary without libtest's harness, so nothing else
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
    let mut seams = euc_physics::faults::seam_queries();
    // The solids are put in order, so each list grows until it holds the largest of them.
    (0..8).for_each(|_| assert_eq!(seams(), 10));
    let before = GLOBAL.report().allocations;
    let found = seams();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!((found, allocated), (10, 0), "answers at a seam, allocated");
    let mut whole = euc_physics::faults::whole_queries();
    // Two boxes stand flush in the last scene: each is asked, and once more past the seam.
    let warm = whole();
    (0..8).for_each(|_| assert_eq!(whole(), warm));
    let before = GLOBAL.report().allocations;
    let (bands, found) = whole();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!((found, allocated), (18, 0), "answers of a scene, allocated");
    assert!(bands >= 18, "{bands} of them by the band");
    // With parry's query asked first, as before PHYS-49, the same scene allocates.
    euc_physics::faults::set_probe_off(true);
    let before = GLOBAL.report().allocations;
    assert_eq!(whole(), warm);
    let parrys = GLOBAL.report().allocations - before;
    assert!(parrys > 100, "{parrys}");
    println!("band_alloc: warm band answers allocated nothing, parry's first {parrys}");
}
