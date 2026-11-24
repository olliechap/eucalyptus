//! Test seams (`test-net` only; xtask's `check-test-hooks` keeps the feature out of every
//! session host's build).

use std::cell::Cell;

thread_local! {
    static HIT_CONFIRMS_OFF: Cell<bool> = const { Cell::new(false) };
}

/// NETC-32's pins switch: on this thread, the timing report is written and read as version 1
/// (no hit confirms) and the channel layout declares `euc.netcode.timing` at 1, so every byte
/// pin that includes the report reproduces its value from before NETC-32.
pub fn set_hit_confirms_off(off: bool) {
    HIT_CONFIRMS_OFF.with(|c| c.set(off));
}

pub(crate) fn hit_confirms_off() -> bool {
    HIT_CONFIRMS_OFF.with(Cell::get)
}
