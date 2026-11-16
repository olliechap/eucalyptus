//! Test-only fault switches and counters (PHYS-22, PHYS-21, ACHT-12's credit rule and PHYS-25's C6). Compiled only with the `test-faults` feature,
//! which no shipped build turns on. Each is per thread: character moves run on the thread that
//! calls them.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Across every thread: the credit rule's final-check zeroings, and the largest allowance it
/// used (as `f32` bits; non-negative floats order as their bits). For the soak's report.
static CREDIT_ZEROED_ALL: AtomicU64 = AtomicU64::new(0);
static ALLOWANCE_MAX_BITS: AtomicU32 = AtomicU32::new(0);

/// Each `set_*` switch returns the thread's previous value, and a test that sets one puts that
/// value back, never `false`: under `EUC_PHYSICS_BEFORE` the thread started with the change off,
/// and with one test thread a later test would otherwise run with it on.
///
/// Whether `EUC_PHYSICS_BEFORE` (a comma list of `phys21`, `phys22`, `credit`, `facenoise`) names `change`: every
/// thread then starts with that change switched off, so a whole test run shows the values main
/// had before it (the pin proof's matrix). The switches below still set it per thread.
fn before(change: &str) -> bool {
    std::env::var("EUC_PHYSICS_BEFORE").is_ok_and(|v| v.split(',').any(|c| c.trim() == change))
}

thread_local! {
    static CAPSULE_PAIR_OFF: Cell<bool> = Cell::new(before("phys22"));
    static STATIC_LAST_OFF: Cell<bool> = Cell::new(before("phys21"));
    static CONTACT_QUERIES: Cell<u64> = const { Cell::new(0) };
    static WALL_CREDIT_OFF: Cell<bool> = Cell::new(before("credit"));
    static CREDIT_ZEROED: Cell<u64> = const { Cell::new(0) };
    static FACE_NOISE_OFF: Cell<bool> = Cell::new(before("facenoise"));
}

/// Restores the behaviour before PHYS-22 on this thread (`true`), or turns it back off: two
/// capsules' contact and sweep go through parry's general path, which is wrong for level pawns.
/// Only for the pin proofs that show what PHYS-22 moved, and the tests that show what it fixed.
pub fn set_capsule_pair_off(off: bool) -> bool {
    CAPSULE_PAIR_OFF.with(|c| c.replace(off))
}

pub(crate) fn capsule_pair_off() -> bool {
    CAPSULE_PAIR_OFF.with(Cell::get)
}

/// Restores the behaviour before PHYS-21 on this thread (`true`), or turns it back off: a
/// character's depenetration takes the first contact under its threshold four times with no
/// second pass over static contacts, so it can end inside a wall. Only for the pin proofs and
/// the tests that show what PHYS-21 fixed.
pub fn set_static_last_off(off: bool) -> bool {
    STATIC_LAST_OFF.with(|c| c.replace(off))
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

/// Restores ACHT-12's credit rule as merged (7ae495fa) on this thread (`true`), or turns it
/// back off: the character push credited is the net's part across it, from the summed static
/// push, which can credit a wall's pop out of its skin. Only for the switch matrix's proof.
pub fn set_wall_credit_off(off: bool) -> bool {
    WALL_CREDIT_OFF.with(|c| c.replace(off))
}

pub(crate) fn wall_credit_off() -> bool {
    WALL_CREDIT_OFF.with(Cell::get)
}

/// Restores the credit rule's final check of the 2026-11-15 addendum on this thread (`true`),
/// or turns it back off: every opposing contact checked, with the tilt allowance, which zeroes
/// legitimate credit on a walkable slope beside an oblique wall and on normal noise between
/// contacts on one face (PHYS-25's C6). Only for the switch matrix's proof.
pub fn set_face_noise_off(off: bool) -> bool {
    FACE_NOISE_OFF.with(|c| c.replace(off))
}

pub(crate) fn face_noise_off() -> bool {
    FACE_NOISE_OFF.with(Cell::get)
}

/// How many times this thread's credit rule zeroed a credit across that still pointed out of a
/// wall it was pressed into (the rule's final check).
pub fn credit_zeroed() -> u64 {
    CREDIT_ZEROED.with(Cell::get)
}

pub(crate) fn count_credit_zeroed() {
    CREDIT_ZEROED.with(|c| c.set(c.get() + 1));
    CREDIT_ZEROED_ALL.fetch_add(1, Ordering::Relaxed);
}

/// The final-check zeroings on every thread since the process started.
pub fn credit_zeroed_all() -> u64 {
    CREDIT_ZEROED_ALL.load(Ordering::Relaxed)
}

/// The largest final-check tolerance (`final_tolerance`, or `tilt_allowance` under `facenoise`; metres) any credit used on any thread
/// since the process started.
pub fn allowance_max() -> f32 {
    f32::from_bits(ALLOWANCE_MAX_BITS.load(Ordering::Relaxed))
}

pub(crate) fn note_allowance(a: f32) {
    if a > 0.0 {
        ALLOWANCE_MAX_BITS.fetch_max(a.to_bits(), Ordering::Relaxed);
    }
}
