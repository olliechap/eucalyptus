//! The server's record of what its own simulation did for a predicted action (ACHT-02): where
//! each pawn's step left it ([`ServerMotion`]) and how much each weapon has fired against its
//! rate ([`FireBucket`]). Netcode's verdicts and the server's anti-cheat validators read it; the
//! game's net layer writes it.
//!
//! # The scope fence
//!
//! This module holds only the server's per-tick record of its own simulation's outcome for
//! predicted actions: a pawn's motion sample (server tick, feet, movement mode code, the last
//! discontinuity tick, the pushes out of overlaps its steps made), the marker that asks for a
//! discontinuity in the next sample ([`MotionDiscontinuity`], NETC-41) and a weapon's fire bucket. It is server-only, never replicated and never
//! written from a client value. It holds no gameplay types, no thresholds and no detection
//! logic. Bounds live in [`crate::ValidationLimits`] (the `limits` fence); anything that fits
//! neither fence is the trigger to move both into a contracts crate at L3, which is a
//! `layers.ron` change for a person (`reviews/acht02-plan-review.md`, Q1).
//!
//! # Ticks
//!
//! Every tick here is the server's simulation tick, `ServerInputs::tick`: the tick the host
//! passes to the anti-cheat server and that violation events carry.

use euc_ecs::{Component, Entity, Resource};
use euc_math::{DVec3, WorldPos};

use crate::FireLimits;

/// The longest a weapon's own cooldown may run early and still fire, in seconds: the weapon
/// step fires at a cooldown of 1e-4 s or less, and its clock is an `f32` sum of tick lengths. A
/// millisecond covers both with room, and is far below any rate a cheat would gain.
pub const FIRE_SLACK_S: f64 = 1e-3;

/// Which entities carry a [`ServerMotion`] and which a [`FireBucket`], each sorted, so a reader
/// on the server walks them without a query or an allocation. The writer keeps it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerRecord {
    pawns: Vec<Entity>,
    weapons: Vec<Entity>,
}

impl Resource for ServerRecord {}

impl ServerRecord {
    /// Pawns with a motion sample, sorted.
    pub fn pawns(&self) -> &[Entity] {
        &self.pawns
    }

    /// Weapons with a fire bucket, sorted.
    pub fn weapons(&self) -> &[Entity] {
        &self.weapons
    }

    /// Lists `pawn` as carrying a motion sample.
    pub fn add_pawn(&mut self, pawn: Entity) {
        insert_sorted(&mut self.pawns, pawn);
    }

    /// Lists `weapon` as carrying a fire bucket.
    pub fn add_weapon(&mut self, weapon: Entity) {
        insert_sorted(&mut self.weapons, weapon);
    }

    /// Keeps only the entities `keep` accepts (the live ones).
    pub fn retain(&mut self, mut keep: impl FnMut(Entity) -> bool) {
        self.pawns.retain(|e| keep(*e));
        self.weapons.retain(|e| keep(*e));
    }
}

fn insert_sorted(v: &mut Vec<Entity>, e: Entity) {
    if let Err(at) = v.binary_search_by_key(&e.to_bits(), |x| x.to_bits()) {
        v.insert(at, e);
    }
}

/// On a server pawn that something other than its movement step moved this tick: the next
/// [`ServerMotion`] the game's net layer writes carries a discontinuity, and the marker goes.
/// Server-only and never replicated. The game's net layer inserts it for its own causes (its
/// `mark_discontinuity`: a launch pad's impulse, a placement), and [`crate::mark_teleport`]
/// inserts it on a pawn, because every teleport is a discontinuity (the reverse is not true).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionDiscontinuity;

impl Component for MotionDiscontinuity {}

/// Where the server's step left one pawn on a tick, written after physics' sync-out by the
/// game's net layer. Server-only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerMotion {
    /// The server tick of the sample.
    pub tick: u64,
    /// The pawn's feet.
    pub feet: WorldPos,
    /// Its movement mode's code, as in [`crate::ValidationLimits`].
    pub mode: u8,
    /// Its eye's height above the feet this tick, crouch included: where the visibility policy
    /// looks from and aims at (ACHT-03).
    pub eye_height_m: f32,
    /// How far to either side of its view point the client's view may sit: a third-person
    /// camera's shoulder offset, 0 in first person (ACHT-03).
    pub view_side_m: f32,
    /// How far its own movement is heard this tick: its gait's footstep radius while grounded
    /// and moving faster than 0.1 m/s, else 0 (GAME-42). The visibility policy keeps a moving
    /// pawn heard continuously from it, not only on the ticks a footstep lands.
    pub noise_radius_m: f32,
    /// The last server tick on which something other than the pawn's own movement step moved it
    /// (a respawn, a warp, an impulse, a carrying body, an externally driven mode). A stamp, not
    /// a flag, so a reader that runs less often than every tick cannot miss one.
    pub discontinuity_tick: Option<u64>,
    /// Every push out of an overlap the pawn's own movement steps made (the character
    /// controller's depenetration: another pawn walked into it), summed since its first sample,
    /// in metres. Part of `feet`'s motion that is not the pawn's own: a reader judging speed
    /// takes the difference between two samples off their feet's (ACHT-11).
    pub pushed: DVec3,
}

impl Component for ServerMotion {}

impl ServerMotion {
    /// Whether a discontinuity was stamped after `after` and up to this sample's tick.
    pub fn discontinuity_since(&self, after: u64) -> bool {
        self.discontinuity_tick
            .is_some_and(|t| t > after && t <= self.tick)
    }
}

/// A weapon's fire against its [`FireLimits`]: a token bucket that refills at `rounds_per_s` by
/// server tick and holds its burst (1 for an automatic or single-shot weapon) plus one shot, or plus
/// a tick's shots where the weapon fires more than one a tick. The
/// game's net layer spends one token per server shot (a shotgun's pellets are one shot). An
/// honest weapon step never overdraws it; a shot that does is refused by netcode's verdict
/// (`HitRejectReason::FireRate`) and counted for the anti-cheat validator. Server-only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireBucket {
    tokens: f64,
    /// The server tick of the last spend; `None` before the first.
    refilled_at: Option<u64>,
    /// The server tick of the last shot, spent or only noted.
    last_shot: Option<u64>,
    spent: u64,
    overdrawn: u64,
    last_overdraw_tick: Option<u64>,
}

impl Component for FireBucket {}

impl FireBucket {
    /// The most tokens a bucket under `limits` holds on a server running at `tick_hz`. A held
    /// trigger carries up to a tick into its next shot, which is more than one shot for a weapon
    /// that fires faster than the server ticks (NETC-64).
    pub fn capacity(limits: &FireLimits, tick_hz: u32) -> f64 {
        let in_a_tick = f64::from(limits.rounds_per_s) / f64::from(tick_hz.max(1));
        // 1 for a rate that is no number.
        f64::from(limits.burst.unwrap_or(1).max(1)) + in_a_tick.max(1.0)
    }

    /// Spends one shot at server tick `tick` of a server running at `tick_hz`. Returns whether
    /// the bucket held it; a shot that overdraws it is counted and leaves the bucket empty.
    /// A weapon with no rate (0 rounds a second) is never judged.
    pub fn spend(&mut self, limits: &FireLimits, tick: u64, tick_hz: u32) -> bool {
        let rate = f64::from(limits.rounds_per_s);
        let cap = Self::capacity(limits, tick_hz);
        self.tokens = match self.refilled_at {
            None => cap,
            Some(last) => {
                let dt = tick.saturating_sub(last) as f64 / f64::from(tick_hz.max(1));
                (self.tokens + rate * dt).min(cap)
            }
        };
        self.refilled_at = Some(tick);
        self.last_shot = Some(tick);
        self.spent += 1;
        if !(rate.is_finite() && rate > 0.0) {
            return true;
        }
        let slack = rate * FIRE_SLACK_S;
        if self.tokens + slack >= 1.0 {
            self.tokens = (self.tokens - 1.0).max(0.0);
            true
        } else {
            self.tokens = 0.0;
            self.overdrawn += 1;
            self.last_overdraw_tick = Some(tick);
            false
        }
    }

    /// Notes a server shot at `tick` without judging it: a weapon with no fire limits. The
    /// bucket's tokens are untouched; [`Self::last_tick`] reports it.
    pub fn note_shot(&mut self, tick: u64) {
        self.last_shot = Some(tick);
    }

    /// The server tick of the weapon's last server shot, spent or noted.
    pub fn last_tick(&self) -> Option<u64> {
        self.last_shot
    }

    /// Tokens after the last spend.
    pub fn tokens(&self) -> f64 {
        self.tokens
    }

    /// Shots spent, held or not.
    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// Shots that overdrew the bucket.
    pub fn overdrawn(&self) -> u64 {
        self.overdrawn
    }

    /// The server tick of the last overdraw.
    pub fn last_overdraw_tick(&self) -> Option<u64> {
        self.last_overdraw_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(rpm: f32, burst: Option<u16>, hz: u32) -> FireLimits {
        FireLimits::derive(rpm, burst, 1, (0.0, 1.0), 1.0, hz)
    }

    #[test]
    fn the_rate_holds_and_a_double_rate_overdraws() {
        // 600 rpm at 60 Hz: a shot every 6 ticks.
        let l = limits(600.0, None, 60);
        let mut b = FireBucket::default();
        for t in (0..600).step_by(6) {
            assert!(b.spend(&l, t, 60), "tick {t}");
        }
        assert_eq!(b.overdrawn(), 0);
        let mut fast = FireBucket::default();
        for t in (0..600).step_by(3) {
            fast.spend(&l, t, 60);
        }
        // Two tokens at the start, then one every 6 ticks: about half of 200 shots overdraw.
        assert!(fast.overdrawn() >= 95, "{}", fast.overdrawn());
        assert!(fast.last_overdraw_tick().is_some());
    }

    #[test]
    fn a_burst_fits_its_capacity() {
        // A 3-round burst at 900 rpm (a shot every 4 ticks) then a pause.
        let l = limits(900.0, Some(3), 60);
        assert_eq!(FireBucket::capacity(&l, 60), 4.0);
        let mut b = FireBucket::default();
        for start in (0..1200).step_by(30) {
            for k in 0..3 {
                assert!(b.spend(&l, start + 4 * k, 60));
            }
        }
        assert_eq!(b.overdrawn(), 0);
    }

    /// A held trigger that has waited a tick fires that tick's shots too, all at once: two a tick and
    /// one over for 3,600 rpm at 30 Hz.
    #[test]
    fn a_weapon_faster_than_the_server_ticks_fits() {
        let l = limits(3600.0, None, 30);
        assert_eq!(FireBucket::capacity(&l, 60), 2.0);
        assert_eq!(FireBucket::capacity(&l, 30), 3.0);
        let mut b = FireBucket::default();
        for t in 0..300 {
            for _ in 0..if t == 0 { 3 } else { 2 } {
                assert!(b.spend(&l, t, 30), "tick {t}");
            }
        }
        assert!(!b.spend(&l, 299, 30), "one more is too many");
    }

    #[test]
    fn no_rate_is_never_judged() {
        let l = limits(0.0, None, 60);
        let mut b = FireBucket::default();
        for _ in 0..10 {
            assert!(b.spend(&l, 5, 60));
        }
        assert_eq!(b.overdrawn(), 0);
    }

    #[test]
    fn a_stamp_counts_in_its_window() {
        let s = ServerMotion {
            tick: 10,
            feet: WorldPos::default(),
            mode: 0,
            eye_height_m: 1.6,
            view_side_m: 0.0,
            noise_radius_m: 0.0,
            discontinuity_tick: Some(8),
            pushed: DVec3::default(),
        };
        assert!(s.discontinuity_since(7));
        assert!(!s.discontinuity_since(8));
        let none = ServerMotion {
            discontinuity_tick: None,
            ..s
        };
        assert!(!none.discontinuity_since(0));
    }
}
