//! PHYS-34 (`reviews/phys34-plan-review.md`, G6): once warm, PHYS-32's precise query and its
//! face-plane lines allocate nothing, for every class the precise mode covers, compound
//! children and a 255-point hull included. Its own test binary without libtest's harness, so
//! nothing else allocates while the counting allocator counts. The hull buffer not put back
//! (G8's sixth mutant) must show here.
//!
//! Its 18 classes are every branch of `poly_of` once: a mesh triangle and a field triangle (a
//! composite's part), and eight shapes each alone and as a compound's child: a cuboid, a lone
//! triangle, a 255-point hull (the buffer path), a capsule, a ball, a round cuboid, a round hull
//! and a 6-point hull (the buffer path too since PHYS-42: the fixed array holds three points, so
//! the ball, capsule and triangles take it). The golden's 19 (`phys34_golden`) cover the same
//! branches with PHYS-32's 16 shape and placement classes, a lone triangle, a 255-point hull and
//! a compound child of each class; the two lists differ in placement variants, not in branches.

use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PER_CLASS: u32 = 10_000;
const CLASSES: usize = 18;

fn main() {
    let mut queries = euc_physics::faults::precise_queries(PER_CLASS);
    let made = CLASSES * PER_CLASS as usize;
    let (certified, n) = queries();
    assert_eq!((certified, n), (made, made), "every query is certified");
    let before = GLOBAL.report().allocations;
    let got = queries();
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!((got, allocated), ((made, made), 0), "certified, allocated");
    println!("precise_alloc: {made} warm precise queries over {CLASSES} classes allocated nothing");

    // The mutant: the hull buffer not put back allocates on every hull query.
    let was = euc_physics::faults::set_precise_buffer_mutant(2);
    let before = GLOBAL.report().allocations;
    let _ = queries();
    let mutant = GLOBAL.report().allocations - before;
    euc_physics::faults::set_precise_buffer_mutant(was);
    assert!(mutant > 0, "the buffer-not-put-back mutant must allocate");
    println!("precise_alloc: the buffer-not-put-back mutant allocated {mutant} times (caught)");
}
