//! Test-only fault switches and counters (PHYS-22, PHYS-21). Compiled only with the `test-faults` feature,
//! which no shipped build turns on. Each is per thread: character moves run on the thread that
//! calls them.

use std::cell::Cell;

/// Whether `EUC_PHYSICS_BEFORE` (a comma list of `phys21`, `phys22`) names `change`: every
/// thread then starts with that change switched off, so a whole test run shows the values main
/// had before it (the pin proof's matrix). The switches below still set it per thread.
fn before(change: &str) -> bool {
    std::env::var("EUC_PHYSICS_BEFORE").is_ok_and(|v| v.split(',').any(|c| c.trim() == change))
}

thread_local! {
    static CAPSULE_PAIR_OFF: Cell<bool> = Cell::new(before("phys22"));
    static STATIC_LAST_OFF: Cell<bool> = Cell::new(before("phys21"));
    static CONTACT_QUERIES: Cell<u64> = const { Cell::new(0) };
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

/// Restores the behaviour before PHYS-21 on this thread (`true`), or turns it back off: a
/// character's depenetration takes the first contact under its threshold four times with no
/// second pass over static contacts, so it can end inside a wall. Only for the pin proofs and
/// the tests that show what PHYS-21 fixed.
pub fn set_static_last_off(off: bool) {
    STATIC_LAST_OFF.with(|c| c.set(off));
}

pub(crate) fn static_last_off() -> bool {
    STATIC_LAST_OFF.with(Cell::get)
}

/// How many contact queries (`SceneQuery`'s set of contacts for one shape) this thread has made.
pub fn contact_queries() -> u64 {
    CONTACT_QUERIES.with(Cell::get)
}

pub(crate) fn count_contact_query() {
    CONTACT_QUERIES.with(|c| c.set(c.get() + 1));
}
