//! A test-only send-fault hook (REPL-06, closing the REPL-20 review's N1): makes the server's
//! next sends of one message kind to one connection fail, so tests reach the reliable path's
//! retries. Compiled only with the `test-faults` feature, which the crate's own tests turn on;
//! without it `put` has no hook at all. Faults belong to the test's thread: sends that a job
//! pool's workers make ([`crate::ReplicationServer::set_jobs`]) never see them.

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
    /// A join's catch-up batch on `blob` (REPL-10).
    SpawnBatch,
}

impl FaultKind {
    fn byte(self) -> u8 {
        match self {
            FaultKind::Spawn => crate::wire::KIND_SPAWN,
            FaultKind::Despawn => crate::wire::KIND_DESPAWN,
            FaultKind::EventState => crate::wire::KIND_EVENT_STATE,
            FaultKind::Ownership => crate::wire::KIND_OWNERSHIP,
            FaultKind::SpawnBatch => crate::wire::KIND_SPAWN_BATCH,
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
    static JOIN_ACKS_FORGOTTEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PRUNED_HEAL_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MASS_ENTER_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns REPL-31's mass-enter pacing off on this thread (`true`) or back on: every `Spawn` then
/// goes on `events` as before REPL-31. Only for tests that show what the pacing changes, and the
/// pin proof.
pub fn set_mass_enter_off(off: bool) {
    MASS_ENTER_OFF.with(|c| c.set(off));
}

pub(crate) fn mass_enter_off() -> bool {
    MASS_ENTER_OFF.with(|c| c.get())
}

/// Turns the client's heal for a pruned buffered state (REPL-23, from REPL-33's N5) off on
/// this thread (`true`) or back on. Only for tests that show what REPL-33's server rule does
/// without the client's defence.
pub fn set_pruned_heal_off(off: bool) {
    PRUNED_HEAL_OFF.with(|c| c.set(off));
}

pub(crate) fn pruned_heal_off() -> bool {
    PRUNED_HEAL_OFF.with(|c| c.get())
}

/// Makes the server read every catch-up batch's ack state as `Unknown` on this thread (`true`),
/// as transport answers once a batch's id has left its ring of 16,384 message states (REPL-10's
/// C3). Only for the test that shows `Unknown` is never taken as acked.
pub fn set_join_acks_forgotten(on: bool) {
    JOIN_ACKS_FORGOTTEN.with(|c| c.set(on));
}

pub(crate) fn join_acks_forgotten() -> bool {
    JOIN_ACKS_FORGOTTEN.with(|c| c.get())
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

/// REPL-10's pin proof: with `EUC_REPL10_BURST_JOIN=1` in the environment a join is sent as it
/// was before REPL-10, one burst of `Spawn`s on `events`, and `Hello` carries wire version 4,
/// so the sessions pinned before REPL-10 can be shown to reproduce.
pub(crate) fn burst_join() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("EUC_REPL10_BURST_JOIN").is_some_and(|v| v == "1"))
}

thread_local! {
    static GATHER_NS: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// REPL-39: where the server's delta gathers on this thread spent their time since the last
/// take, in nanoseconds: reading the ECS's changes and removals, assigning NetEntities, encoding
/// into the history, and the rest (owners and this send's change list). Read by the bench.
pub fn take_gather_ns() -> [u64; 4] {
    GATHER_NS.with(|c| c.replace([0; 4]))
}

pub(crate) fn add_gather_ns(part: usize, ns: u64) {
    GATHER_NS.with(|c| {
        let mut parts = c.get();
        parts[part] += ns;
        c.set(parts);
    });
}

thread_local! {
    static DIGEST_FLIP_TICK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// REPL-47: on this thread, a client digesting a `SnapshotMsg` of `tick` reads its first hashed
/// component's value with the low bit of its first byte flipped, as if that one decoded value
/// were wrong. `None` turns it off. Only for the test that shows a digest names the tick of a
/// single wrong value and no other.
pub fn set_digest_flip_tick(tick: Option<u64>) {
    DIGEST_FLIP_TICK.with(|c| c.set(tick));
}

pub(crate) fn digest_flip_tick() -> Option<u64> {
    DIGEST_FLIP_TICK.with(|c| c.get())
}
