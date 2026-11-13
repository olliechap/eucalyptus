//! A test-only send-fault hook (REPL-06, closing the REPL-20 review's N1): makes the server's
//! next sends of one message kind to one connection fail, so tests reach the reliable path's
//! retries. Compiled only with the `test-faults` feature, which the crate's own tests turn on;
//! without it `put` has no hook at all.

use std::cell::RefCell;

use euc_transport::ConnectionId;

/// How a faulted send fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendFault {
    /// Transport refuses for backpressure (`WouldBlock`).
    Blocked,
    /// Transport refuses the message as too large.
    TooBig,
    /// Transport fails otherwise.
    Failed,
    /// Reported as sent, but never sent: a lost message the server does not know about.
    Swallow,
}

/// A message kind on the wire, as faults match it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    Spawn,
    Despawn,
    EventState,
    Ownership,
}

impl FaultKind {
    fn byte(self) -> u8 {
        match self {
            FaultKind::Spawn => crate::wire::KIND_SPAWN,
            FaultKind::Despawn => crate::wire::KIND_DESPAWN,
            FaultKind::EventState => crate::wire::KIND_EVENT_STATE,
            FaultKind::Ownership => crate::wire::KIND_OWNERSHIP,
        }
    }
}

thread_local! {
    static FAULTS: RefCell<Vec<(ConnectionId, u8, SendFault, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Fails the next `count` sends of `kind` to `connection` on this thread with `fault`.
pub fn inject(connection: ConnectionId, kind: FaultKind, fault: SendFault, count: u32) {
    FAULTS.with(|f| f.borrow_mut().push((connection, kind.byte(), fault, count)));
}

/// Clears every fault on this thread.
pub fn clear() {
    FAULTS.with(|f| f.borrow_mut().clear());
}

/// The fault for a send of `bytes` to `connection`, if one is armed; uses it up.
pub(crate) fn take(connection: ConnectionId, bytes: &[u8]) -> Option<SendFault> {
    let kind = *bytes.first()?;
    FAULTS.with(|f| {
        let mut f = f.borrow_mut();
        let i = f
            .iter()
            .position(|(c, k, _, n)| *c == connection && *k == kind && *n > 0)?;
        f[i].3 -= 1;
        let fault = f[i].2;
        if f[i].3 == 0 {
            f.remove(i);
        }
        Some(fault)
    })
}

thread_local! {
    static DELIVERY_RULE_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns REPL-33's rule off on this thread (`true`) or back on: a snapshot sent before the
/// client was given the entity's `Spawn` then makes a baseline when acked, as before REPL-33.
/// Only for tests that show what the rule changes, and the pin proof.
pub fn set_delivery_rule_off(off: bool) {
    DELIVERY_RULE_OFF.with(|c| c.set(off));
}

pub(crate) fn delivery_rule_off() -> bool {
    DELIVERY_RULE_OFF.with(|c| c.get())
}
