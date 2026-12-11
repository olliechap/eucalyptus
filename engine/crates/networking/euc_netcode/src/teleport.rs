//! The server's teleport stamp (NETC-41, NETC-26; `reviews/netc41-netc26-plan.md`, ruled in
//! `reviews/pr973-netc41-repl25-plan-ruling.md`, Ruling 1).
//!
//! A server that moves a networked entity by something other than its own step (a respawn, an
//! authored warp) bumps the entity's [`NetTeleport`] with [`mark_teleport`]. It is a sequence,
//! not a flag or an event, so a lost snapshot cannot hide it: every later state carries the
//! changed stamp. On the snapshot stream it rides the state of the tick it applies to, and costs
//! no bits a tick while unchanged. Any networked entity can carry it: a pawn, a vehicle, a prop.
//!
//! - The owner's reconcile takes a state whose stamp changed as a teleport, not a misprediction:
//!   it writes the server's values and re-simulates as for any mismatch, but counts no
//!   correction, rollback or snap (`PredictionStats::teleports`; one that lands as a too-old or
//!   ahead state is counted in `teleport_snaps` too), and the drawn pose cuts (NETC-41). The
//!   stamp it judges is the one that came in the same server state as the values it compares,
//!   carried with them through netcode's prediction sink; the stamp it last accepted changes
//!   only when a state is applied, never when one is skipped (ruling A4).
//! - A teleport is a change of the whole stamp, `seq` and `tick` (ruling A3). For two states a
//!   client compares to alias, the server would have to bump exactly 256·k times between them
//!   and land on the same tick modulo 65,536. A bump is at most once a tick, so that takes at
//!   least 256 ticks, longer than any interpolation buffer and than the reconcile ring at
//!   128 Hz: a state that far behind snaps anyway. An alias fails safe: the client counts the
//!   correction or snap and draws the blend it would without the stamp. It never hides one.
//! - The stamp is server-authored. It is refused as a [`crate::PredictedComponent`] (the orphan
//!   rule refuses the impl outside this crate, and nothing here implements it), so it is never
//!   in the rollback set, and no client message carries it. Anti-cheat never reads it: the
//!   movement check reads the server's own [`crate::ServerMotion`].
//!
//! Register it with replication on both sides, as gameplay registers [`crate::SpawnKey`]. The
//! server inserts it on every entity it may teleport when the entity becomes networked, so it is
//! in the entity's `Spawn` and a teleport moves no archetype. A client takes the first stamp it
//! sees for an entity as a baseline, never a teleport: at spawn, at re-entry into relevancy, at
//! ownership gain, at a resync, at a predicted spawn's adoption and at the hand-back from
//! predicted to remote (ruling A5).
//!
//! Which to call: an authored warp, a placement or anything that puts an entity somewhere else is
//! [`mark_teleport`]. A launch pad's impulse, a knockback or anything else the client predicts
//! or smooths as motion is the game net layer's `mark_discontinuity`, which only excuses the move
//! from anti-cheat's movement check and bumps nothing. A respawn needs neither: the game's motion
//! record bumps it where it detects the respawn.

use euc_ecs::{Component, Entity, Resource, World};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

/// The server's teleport stamp on a networked entity: how many times it moved the entity by
/// something other than its step, wrapping, and the tick of the newest.
///
/// It is server-authored and never predicted (ruling A2): it is not a
/// [`PredictedComponent`](crate::PredictedComponent), so registering it as one is refused,
///
/// ```compile_fail,E0277
/// euc_netcode::Prediction::new().register::<euc_netcode::NetTeleport>();
/// ```
///
/// and a game cannot make it one (the orphan rule):
///
/// ```compile_fail,E0117
/// impl euc_netcode::PredictedComponent for euc_netcode::NetTeleport {
///     fn matches(predicted: &Self, server: &Self) -> bool {
///         predicted == server
///     }
/// }
/// ```
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetTeleport {
    /// Teleports so far, wrapping. A change between two states is a teleport between them.
    pub seq: u8,
    /// The server tick of the newest teleport, low 16 bits.
    pub tick: u16,
}

impl Component for NetTeleport {}

/// The entities [`mark_teleport_at`] bumped on the server's current tick, so a second call that
/// tick bumps nothing. Server-only.
#[derive(Clone, Debug, Default)]
struct TeleportsThisTick {
    tick: u64,
    bumped: Vec<Entity>,
}

impl Resource for TeleportsThisTick {}

/// Tells the server that `entity` was teleported this tick (an authored warp, a placement): its
/// clients draw it at the new place at once, its owner counts no correction, and on a pawn
/// anti-cheat's movement check skips the move (it also inserts [`crate::MotionDiscontinuity`]
/// when the entity has a [`crate::ServerMotion`]). The tick is [`crate::ServerInputs::tick`].
/// See [`mark_teleport_at`].
pub fn mark_teleport(world: &mut World, entity: Entity) {
    let tick = world
        .resource::<crate::ServerInputs>()
        .map_or(0, |i| i.tick);
    mark_teleport_at(world, entity, tick);
}

/// [`mark_teleport`] at server tick `tick`. Call it on the server, in the tick of the move.
///
/// It bumps the entity's [`NetTeleport`] at most once a tick, however many times it is called
/// that tick. On a client it does nothing (and asserts in a debug build): the stamp is the
/// server's. An entity without a stamp gets one already bumped, which a client that sees it
/// first takes as its baseline, so the server inserts it when the entity becomes networked.
pub fn mark_teleport_at(world: &mut World, entity: Entity, tick: u64) {
    let client = world.resource::<crate::InterpolationClock>().is_some()
        && world.resource::<crate::ServerInputs>().is_none();
    debug_assert!(!client, "mark_teleport is server-only");
    if client || !world.is_alive(entity) {
        return;
    }
    if world.get::<crate::ServerMotion>(entity).is_some() {
        let _ = world.insert(entity, crate::MotionDiscontinuity);
    }
    let mut this = world
        .remove_resource::<TeleportsThisTick>()
        .unwrap_or_default();
    if this.tick != tick {
        this.tick = tick;
        this.bumped.clear();
    }
    if let Err(k) = this
        .bumped
        .binary_search_by_key(&entity.to_bits(), |e| e.to_bits())
    {
        this.bumped.insert(k, entity);
        let stamp = world.get::<NetTeleport>(entity).copied();
        if stamp.is_none() {
            tracing::debug!(
                "netcode: {entity:?} was teleported without a NetTeleport from its spawn; a client that sees it first takes it as a baseline"
            );
        }
        let _ = world.insert(entity, stamp.unwrap_or_default().bumped(tick));
    }
    world.insert_resource(this);
}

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
