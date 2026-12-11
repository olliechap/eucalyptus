//! The server's teleport stamp (NETC-41, NETC-26; `reviews/netc41-netc26-plan.md`).
//!
//! A server that moves a networked entity by something other than its own step (a respawn, an
//! authored warp) bumps the entity's [`NetTeleport`]. It is a sequence, not a flag or an event,
//! so a lost snapshot cannot hide it: every later state carries the changed `seq`. On the
//! snapshot stream it rides the state of the tick it applies to, and costs no bits a tick while
//! unchanged.
//!
//! - The owner's reconcile takes a state whose `seq` changed as a teleport, not a misprediction:
//!   it writes the server's values and re-simulates as for any mismatch, but counts no
//!   correction, rollback or snap (`PredictionStats::teleports`), and the drawn pose cuts
//!   (NETC-41).
//!
//! Register it with replication on both sides, as gameplay registers [`crate::SpawnKey`]. Every
//! entity the server may teleport carries it from its first state: a client takes the first
//! `seq` it sees as a baseline, so a stamp added at the first teleport would not be read as one.

use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

/// The server's teleport stamp on a networked entity: how many times it moved the entity by
/// something other than its step, wrapping, and the tick of the newest.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetTeleport {
    /// Teleports so far, wrapping. A change between two states is a teleport between them.
    pub seq: u8,
    /// The server tick of the newest teleport, low 16 bits.
    pub tick: u16,
}

impl Component for NetTeleport {}

impl NetTeleport {
    /// The stamp after one more teleport, at server tick `tick`.
    pub fn bumped(self, tick: u64) -> Self {
        Self {
            seq: self.seq.wrapping_add(1),
            tick: tick as u16,
        }
    }

    /// The full server tick of the newest teleport, from a state at `state_tick` (at or after
    /// it, by less than 2^16 ticks): the newest tick at or before `state_tick` with these low
    /// bits.
    pub fn tick_at_or_before(&self, state_tick: u64) -> u64 {
        let back = (state_tick as u16).wrapping_sub(self.tick);
        state_tick.saturating_sub(u64::from(back))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bump_wraps_and_the_tick_widens_back() {
        let t = NetTeleport { seq: 255, tick: 0 }.bumped(70_000);
        assert_eq!(t.seq, 0);
        assert_eq!(t.tick, (70_000u64 % 65_536) as u16);
        assert_eq!(t.tick_at_or_before(70_000), 70_000);
        assert_eq!(t.tick_at_or_before(70_010), 70_000);
        // Across the low bits' wrap.
        let t = NetTeleport::default().bumped(65_530);
        assert_eq!(t.tick_at_or_before(65_540), 65_530);
        assert_eq!(t.tick_at_or_before(3), 0, "no tick before 0");
    }
}
