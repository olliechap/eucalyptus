//! Test-only fault switches (TRAN-21). Compiled only with the `test-faults` feature, which no
//! shipped build turns on.

use std::cell::Cell;

thread_local! {
    static LATE_ACK_OFF: Cell<bool> = const { Cell::new(false) };
    static HANDSHAKE_SEED_OFF: Cell<bool> = const { Cell::new(false) };
    static ACK_DELAY_ALLOWANCE_OFF: Cell<bool> = const { Cell::new(false) };
    static ROUTE_RULE_OFF: Cell<bool> = const { Cell::new(false) };
    static SEED_DOUBT_OFF: Cell<bool> = const { Cell::new(false) };
    static SEED_CAP_OFF: Cell<bool> = const { Cell::new(false) };
    static CONNECTED_ACK_OFF: Cell<bool> = const { Cell::new(false) };
    static PROBE_GATE_OFF: Cell<bool> = const { Cell::new(false) };
    static RESPONSE_ACK_OFF: Cell<bool> = const { Cell::new(false) };
}

/// Restores transport's behaviour before TRAN-21 on this thread (`true`), or turns it back off:
/// a packet declared lost by its timeout is ended then, its units cleared, so a late ack of it
/// is ignored and takes nothing back from the loss ratio. Only for the pin proofs that show
/// what TRAN-21 moved, and the tests that show what it fixed.
pub fn set_late_ack_off(off: bool) {
    LATE_ACK_OFF.with(|c| c.set(off));
}

pub(crate) fn late_ack_off() -> bool {
    LATE_ACK_OFF.with(Cell::get)
}

/// Restores transport's behaviour before TRAN-24 on this thread (`true`), or turns it back off:
/// the handshake seeds no round-trip sample, so a connection's first sample is its first acked
/// data packet. Only for the pin proofs that show what TRAN-24 moved.
pub fn set_handshake_seed_off(off: bool) {
    HANDSHAKE_SEED_OFF.with(|c| c.set(off));
}

pub(crate) fn handshake_seed_off() -> bool {
    HANDSHAKE_SEED_OFF.with(Cell::get)
}

/// Restores transport's behaviour before TRAN-26 on this thread (`true`), or turns it back off:
/// the peer's claimed ack delay is subtracted unclamped, and neither the unit resend timeout nor
/// the loss limit allows for it. Only for the pin proofs that show what TRAN-26 moved.
pub fn set_ack_delay_allowance_off(off: bool) {
    ACK_DELAY_ALLOWANCE_OFF.with(|c| c.set(off));
}

pub(crate) fn ack_delay_allowance_off() -> bool {
    ACK_DELAY_ALLOWANCE_OFF.with(Cell::get)
}

/// Restores transport's behaviour before TRAN-25 on this thread (`true`), or turns it back off:
/// no route step is ruled, cuts are not spaced a round trip apart, and a late ack takes nothing
/// back from path MTU discovery's black-hole count. Only for the pin proofs that show what
/// TRAN-25 moved.
pub fn set_route_rule_off(off: bool) {
    ROUTE_RULE_OFF.with(|c| c.set(off));
}

pub(crate) fn route_rule_off() -> bool {
    ROUTE_RULE_OFF.with(Cell::get)
}

/// Restores the handshake seed as J7 first had it on this thread (`true`), or turns it back
/// off: after a resend, the bound from the first send is taken as an ordinary first sample
/// (`rttvar = U / 2`) instead of `rttvar` from the gap to the last send (J9). Only for the pin
/// proofs that show what J9 moved.
pub fn set_seed_doubt_off(off: bool) {
    SEED_DOUBT_OFF.with(|c| c.set(off));
}

pub(crate) fn seed_doubt_off() -> bool {
    SEED_DOUBT_OFF.with(Cell::get)
}

/// Restores the seed in doubt as J9 had it on this thread (`true`), or turns it back off: the
/// unit RTO is not capped at `max(3 L, 200 ms)` before the first data sample, and that sample
/// is smoothed with the seed instead of replacing it (J10, J13). Only for the pin proofs that
/// show what J10 moved.
pub fn set_seed_cap_off(off: bool) {
    SEED_CAP_OFF.with(|c| c.set(off));
}

pub(crate) fn seed_cap_off() -> bool {
    SEED_CAP_OFF.with(Cell::get)
}

/// Restores the handshake before TRAN-31 on this thread (`true`), or turns it back off: the
/// client does not ack `Connected` and the server keeps no ring of its `Connected` sends, so a
/// resent `Connected` seeds a bound again. Only for the pin proofs that show what TRAN-31
/// moved.
pub fn set_connected_ack_off(off: bool) {
    CONNECTED_ACK_OFF.with(|c| c.set(off));
}

pub(crate) fn connected_ack_off() -> bool {
    CONNECTED_ACK_OFF.with(Cell::get)
}

/// Restores path MTU probing before TRAN-31 on this thread (`true`), or turns it back off: a
/// probe may go out in a connection's first flush, before its first data sample. Only for the
/// pin proofs that show what TRAN-31 moved; with [`set_connected_ack_off`] too, the handshake
/// is main's before TRAN-31.
pub fn set_probe_gate_off(off: bool) {
    PROBE_GATE_OFF.with(|c| c.set(off));
}

pub(crate) fn probe_gate_off() -> bool {
    PROBE_GATE_OFF.with(Cell::get)
}

/// Restores the client's handshake seed before TRAN-33 on this thread (`true`), or turns it
/// back off: the server does not ack the response it accepted or record repeated ones, and the
/// client keeps no ring of its responses, so after a resent response it seeds TRAN-24's bound
/// at `Connected` again. The replay check on a repeated response stays: it has no timing
/// effect (ruling C8). Only for the pin proofs that show what TRAN-33 moved; with
/// [`set_connected_ack_off`] and [`set_probe_gate_off`] too, the handshake is main's before
/// TRAN-31.
pub fn set_response_ack_off(off: bool) {
    RESPONSE_ACK_OFF.with(|c| c.set(off));
}

pub(crate) fn response_ack_off() -> bool {
    RESPONSE_ACK_OFF.with(Cell::get)
}
