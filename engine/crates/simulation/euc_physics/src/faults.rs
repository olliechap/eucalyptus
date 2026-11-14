//! Test-only fault switches (PHYS-22, PHYS-21). Compiled only with the `test-faults` feature,
//! which no shipped build turns on. Each is per thread: character moves run on the thread that
//! calls them.

use std::cell::Cell;

thread_local! {
    static CAPSULE_PAIR_OFF: Cell<bool> = const { Cell::new(false) };
}

/// Restores the behaviour before PHYS-22 on this thread (`true`), or turns it back off: two
/// capsules' contact and sweep go through parry's general path, which is wrong for level pawns.
/// Only for the pin proofs that show what PHYS-22 moved, and the tests that show what it fixed.
pub fn set_capsule_pair_off(off: bool) {
    CAPSULE_PAIR_OFF.with(|c| c.set(off));
}

pub(crate) fn capsule_pair_off() -> bool {
    CAPSULE_PAIR_OFF.with(Cell::get)
}
