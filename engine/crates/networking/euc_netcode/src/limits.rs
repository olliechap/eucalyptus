//! Bounds on predicted actions the server authorises (GAME-14): how fast a pawn may move in each
//! movement mode, and how often and how widely a weapon may fire. Netcode's own verdicts and the
//! server's anti-cheat validators read them; the game's net layer fills them from the server's
//! own assets.
//!
//! # The scope fence
//!
//! This module holds only per-tick bounds on predicted actions that netcode or a server
//! validator checks: movement envelopes and fire limits (vehicle limits later). It holds no
//! gameplay types, no settings rows, no detection logic and no RPC limits; interaction ranges and
//! other RPC bounds belong with replication's `RpcValidator` data. Anything outside the fence is
//! the trigger to move this module into a contracts crate at L3, which is a `layers.ron` change
//! for a person (`reviews/game14-plan-review.md`).
//!
//! # Authority
//!
//! [`ValidationLimits`] and [`NetValidation`] are server-only. They are filled from the server's
//! own loaded assets and the server's per-pawn movement parameters, never replicated, never read
//! from a client message, and never present in a client world.
//!
//! # Filling them without `euc_gameplay_net`
//!
//! `euc_gameplay_net` fills both for the 3D pawn and weapons. A game with its own movement (a 2D
//! genre crate, say) fills the resource itself, on the server, before its validators run:
//!
//! ```
//! use euc_netcode::{FireLimits, MovementEnvelope, ValidationLimits};
//!
//! let mut limits = ValidationLimits::new(60);
//! let run = MovementEnvelope { max_horizontal_mps: 5.0, max_up_mps: 0.0, max_down_mps: 0.0,
//!     max_accel_mps2: 50.0, step_up_m: 0.0, snap_down_m: 0.0, jump_apex_m: 0.0 };
//! limits.set_movement(&[(0, run)]);
//! limits.set_fire(&[(0, FireLimits::derive(600.0, Some(1), 1, (0.0, 2.0), 1.5, 60))]);
//! assert_eq!(limits.fire(0).unwrap().min_interval_ticks, 6);
//! assert!(limits.check_coverage(&[0], &[0]).is_ok());
//! ```
//!
//! Weapon instances cannot change their own rate or spread today (no attachments or per-instance
//! buffs), so fire limits are per weapon def; the first feature that changes them per instance
//! adds a component on the weapon entity, as [`NetValidation`] is on the pawn.

use euc_ecs::{Component, Resource};

/// How fast a pawn may move in one movement mode, from the movement parameters it steps with.
/// Speeds are in metres a second; acceleration is horizontal, in metres a second squared. The
/// step allowances are displacements a grounded pawn may make in one tick on top of its speed:
/// up a stair, and down onto the ground it snaps to (ACHT-02); 0 for a mode off the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovementEnvelope {
    pub max_horizontal_mps: f32,
    pub max_up_mps: f32,
    pub max_down_mps: f32,
    pub max_accel_mps2: f32,
    /// The highest step a grounded pawn climbs in one tick, in metres.
    pub step_up_m: f32,
    /// The furthest a grounded pawn snaps down to the ground in one tick, in metres.
    pub snap_down_m: f32,
    /// The highest a pawn rises in a jump from this mode, in metres; 0 for a mode it cannot jump
    /// from. A displacement bound: anti-cheat's visibility policy raises the viewer's eye by it
    /// to cover a jump-peek (ACHT-03).
    pub jump_apex_m: f32,
}

impl MovementEnvelope {
    /// No bound: a mode another system drives (an external mover), which a validator checks by
    /// its sweep and not by speed.
    pub const UNBOUNDED: Self = Self {
        max_horizontal_mps: f32::MAX,
        max_up_mps: f32::MAX,
        max_down_mps: f32::MAX,
        max_accel_mps2: f32::MAX,
        step_up_m: f32::MAX,
        snap_down_m: f32::MAX,
        jump_apex_m: f32::MAX,
    };

    /// The larger of `self` and `other` in every field.
    pub fn max(self, other: Self) -> Self {
        Self {
            max_horizontal_mps: self.max_horizontal_mps.max(other.max_horizontal_mps),
            max_up_mps: self.max_up_mps.max(other.max_up_mps),
            max_down_mps: self.max_down_mps.max(other.max_down_mps),
            max_accel_mps2: self.max_accel_mps2.max(other.max_accel_mps2),
            step_up_m: self.step_up_m.max(other.step_up_m),
            snap_down_m: self.snap_down_m.max(other.snap_down_m),
            jump_apex_m: self.jump_apex_m.max(other.jump_apex_m),
        }
    }

    /// Whether any field of `self` is below `other`'s: a decrease.
    pub fn any_below(&self, other: &Self) -> bool {
        self.max_horizontal_mps < other.max_horizontal_mps
            || self.max_up_mps < other.max_up_mps
            || self.max_down_mps < other.max_down_mps
            || self.max_accel_mps2 < other.max_accel_mps2
            || self.step_up_m < other.step_up_m
            || self.snap_down_m < other.snap_down_m
            || self.jump_apex_m < other.jump_apex_m
    }
}

/// How often and how widely a weapon may fire, at the server's tick rate. The anti-cheat spec's
/// `WeaponStats` is this type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireLimits {
    /// The rate the shared token bucket refills at: the authoritative fire-rate check.
    pub rounds_per_s: f32,
    /// The fewest ticks between two shots, rounded down so an honest weapon is never flagged
    /// (600 rpm at 128 Hz is 12.8 ticks: 12).
    pub min_interval_ticks: u32,
    /// The most shots one press fires back to back; `None` while held (automatic).
    pub burst: Option<u16>,
    /// Traces or projectiles each shot fires.
    pub pellets: u8,
    /// The narrowest and widest cone a shot may leave in, in degrees, aiming or not.
    pub spread_min_deg: f32,
    pub spread_max_deg: f32,
    /// The fewest ticks a reload takes, rounded down.
    pub reload_ticks: u32,
}

impl FireLimits {
    /// The limits of a weapon firing at `rpm` rounds a minute, `burst` shots a press (`None`
    /// automatic), `pellets` a shot, in a cone of `spread_deg` (narrowest, widest), reloading in
    /// `reload_s` seconds, at `tick_hz`. Every derivation is lenient: tick counts round down.
    pub fn derive(
        rpm: f32,
        burst: Option<u16>,
        pellets: u8,
        spread_deg: (f32, f32),
        reload_s: f32,
        tick_hz: u32,
    ) -> Self {
        let hz = f64::from(tick_hz.max(1));
        let ticks = |s: f64| {
            if s.is_finite() && s > 0.0 {
                (s * hz).floor().min(f64::from(u32::MAX)) as u32
            } else {
                0
            }
        };
        let rpm = if rpm.is_finite() && rpm > 0.0 {
            rpm
        } else {
            0.0
        };
        let interval = if rpm > 0.0 {
            60.0 / f64::from(rpm)
        } else {
            0.0
        };
        Self {
            rounds_per_s: rpm / 60.0,
            min_interval_ticks: ticks(interval),
            burst,
            pellets: pellets.max(1),
            spread_min_deg: spread_deg.0.min(spread_deg.1).max(0.0),
            spread_max_deg: spread_deg.0.max(spread_deg.1).max(0.0),
            reload_ticks: ticks(f64::from(reload_s)),
        }
    }
}

/// What [`ValidationLimits::check_coverage`] found missing: the movement modes and weapon ids a
/// match uses that have no limits. A match start fails closed on it; a check against missing
/// data is an `Info` "no data" finding, never a violation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissingLimits {
    pub modes: Vec<u8>,
    pub weapons: Vec<u32>,
}

impl std::fmt::Display for MissingLimits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "no validation limits for movement modes {:?} and weapons {:?}",
            self.modes, self.weapons
        )
    }
}

impl std::error::Error for MissingLimits {}

/// The server's validation limits: the default movement envelope per mode (for a pawn with no
/// [`NetValidation`] of its own) and the fire limits of every weapon in the library, keyed by
/// the weapon id the networked weapon state carries. Server-only; see the module docs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValidationLimits {
    tick_hz: u32,
    generation: u64,
    /// Sorted by mode code.
    movement: Vec<(u8, MovementEnvelope)>,
    /// Sorted by weapon id.
    fire: Vec<(u32, FireLimits)>,
}

impl Resource for ValidationLimits {}

impl ValidationLimits {
    /// Empty limits for a server at `tick_hz`.
    pub fn new(tick_hz: u32) -> Self {
        Self {
            tick_hz,
            ..Self::default()
        }
    }

    /// The tick rate the tick counts were derived at.
    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// Bumps whenever anything here changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Sets the tick rate; the caller refills the tick counts. Bumps the generation on a change.
    pub fn set_tick_hz(&mut self, tick_hz: u32) {
        if self.tick_hz != tick_hz {
            self.tick_hz = tick_hz;
            self.generation += 1;
        }
    }

    /// Replaces the default envelopes; bumps the generation if they changed. Later duplicates of
    /// a mode win.
    pub fn set_movement(&mut self, envelopes: &[(u8, MovementEnvelope)]) {
        let mut next: Vec<(u8, MovementEnvelope)> = Vec::with_capacity(envelopes.len());
        for &(mode, env) in envelopes {
            match next.binary_search_by_key(&mode, |(m, _)| *m) {
                Ok(i) => next[i].1 = env,
                Err(i) => next.insert(i, (mode, env)),
            }
        }
        if next != self.movement {
            self.movement = next;
            self.generation += 1;
        }
    }

    /// Replaces the fire limits; bumps the generation if they changed. Later duplicates of an id
    /// win.
    pub fn set_fire(&mut self, limits: &[(u32, FireLimits)]) {
        if self.fire.len() == limits.len()
            && limits.windows(2).all(|w| w[0].0 < w[1].0)
            && self.fire.as_slice() == limits
        {
            return;
        }
        let mut next: Vec<(u32, FireLimits)> = Vec::with_capacity(limits.len());
        for &(id, l) in limits {
            match next.binary_search_by_key(&id, |(i, _)| *i) {
                Ok(i) => next[i].1 = l,
                Err(i) => next.insert(i, (id, l)),
            }
        }
        if next != self.fire {
            self.fire = next;
            self.generation += 1;
        }
    }

    /// The default envelope of movement mode `mode`.
    pub fn movement(&self, mode: u8) -> Option<&MovementEnvelope> {
        self.movement
            .binary_search_by_key(&mode, |(m, _)| *m)
            .ok()
            .map(|i| &self.movement[i].1)
    }

    /// The fire limits of weapon `weapon`.
    pub fn fire(&self, weapon: u32) -> Option<&FireLimits> {
        self.fire
            .binary_search_by_key(&weapon, |(w, _)| *w)
            .ok()
            .map(|i| &self.fire[i].1)
    }

    /// Every mode with a default envelope, in order.
    pub fn modes(&self) -> impl Iterator<Item = u8> + '_ {
        self.movement.iter().map(|(m, _)| *m)
    }

    /// Every weapon with fire limits, in order.
    pub fn weapons(&self) -> impl Iterator<Item = u32> + '_ {
        self.fire.iter().map(|(w, _)| *w)
    }

    /// Which of `modes` and `weapons` have no limits. A match start fails closed on an error.
    pub fn check_coverage(&self, modes: &[u8], weapons: &[u32]) -> Result<(), MissingLimits> {
        let mut missing = MissingLimits {
            modes: modes
                .iter()
                .copied()
                .filter(|m| self.movement(*m).is_none())
                .collect(),
            weapons: weapons
                .iter()
                .copied()
                .filter(|w| self.fire(*w).is_none())
                .collect(),
        };
        missing.modes.sort_unstable();
        missing.modes.dedup();
        missing.weapons.sort_unstable();
        missing.weapons.dedup();
        if missing.modes.is_empty() && missing.weapons.is_empty() {
            Ok(())
        } else {
            Err(missing)
        }
    }
}

/// One pawn's movement envelopes, from its own movement parameters (a class, a buff), on the
/// server's pawn entity. A decrease takes effect only once the movement's stop time has passed,
/// so a pawn slowing down after a buff ends is never over its envelope. Server-only; see the
/// module docs.
///
/// Every tick here is the server's simulation tick, `ServerInputs::tick`: the tick the host
/// passes to the anti-cheat server's `tick`, which its validators see and its events carry in
/// `at_tick` (ACHT-02, C1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetValidation {
    /// The envelopes in force, sorted by mode: the new ones, raised to the previous ones while a
    /// decrease is held.
    effective: Vec<(u8, MovementEnvelope)>,
    /// The envelopes from the pawn's current parameters.
    current: Vec<(u8, MovementEnvelope)>,
    /// The envelopes before the last decrease, held until `hold_until_tick`.
    held: Vec<(u8, MovementEnvelope)>,
    hold_until_tick: u64,
    changed_tick: u64,
}

impl Component for NetValidation {}

impl NetValidation {
    /// Envelopes from `envelopes` (mode, envelope), in force from server tick `tick`.
    pub fn new(envelopes: &[(u8, MovementEnvelope)], tick: u64) -> Self {
        let current = sorted(envelopes);
        Self {
            effective: current.clone(),
            current,
            held: Vec::new(),
            hold_until_tick: 0,
            changed_tick: tick,
        }
    }

    /// The envelope in force for `mode`.
    pub fn envelope(&self, mode: u8) -> Option<&MovementEnvelope> {
        self.effective
            .binary_search_by_key(&mode, |(m, _)| *m)
            .ok()
            .map(|i| &self.effective[i].1)
    }

    /// The server tick the envelopes last changed.
    pub fn changed_tick(&self) -> u64 {
        self.changed_tick
    }

    /// Whether a decrease is still held at server tick `tick`.
    pub fn holding(&self, tick: u64) -> bool {
        !self.held.is_empty() && tick < self.hold_until_tick
    }

    /// Updates to `envelopes` at server tick `tick`. Any decrease keeps the previous envelopes in
    /// force for `hold_ticks` more server ticks (the movement's stop time). Returns whether
    /// anything changed.
    pub fn update(
        &mut self,
        envelopes: &[(u8, MovementEnvelope)],
        tick: u64,
        hold_ticks: u64,
    ) -> bool {
        if self.current.as_slice() == envelopes
            && (self.held.is_empty() || tick < self.hold_until_tick)
        {
            return false;
        }
        let next = sorted(envelopes);
        let mut changed = false;
        if next != self.current {
            let decrease = self
                .current
                .iter()
                .any(|(m, old)| lookup(&next, *m).is_none_or(|new| new.any_below(old)));
            if decrease {
                // Hold what was in force, so a decrease during a hold keeps the highest.
                self.held = self.effective.clone();
                self.hold_until_tick = tick + hold_ticks;
            }
            self.current = next;
            self.changed_tick = tick;
            changed = true;
        }
        if !self.held.is_empty() && tick >= self.hold_until_tick {
            self.held.clear();
            changed = true;
        }
        if changed {
            let mut effective = self.current.clone();
            for (m, old) in &self.held {
                match effective.binary_search_by_key(m, |(e, _)| *e) {
                    Ok(i) => effective[i].1 = effective[i].1.max(*old),
                    Err(i) => effective.insert(i, (*m, *old)),
                }
            }
            changed = effective != self.effective || changed;
            self.effective = effective;
        }
        changed
    }
}

fn sorted(envelopes: &[(u8, MovementEnvelope)]) -> Vec<(u8, MovementEnvelope)> {
    let mut v: Vec<(u8, MovementEnvelope)> = Vec::with_capacity(envelopes.len());
    for &(m, e) in envelopes {
        match v.binary_search_by_key(&m, |(k, _)| *k) {
            Ok(i) => v[i].1 = e,
            Err(i) => v.insert(i, (m, e)),
        }
    }
    v
}

fn lookup(v: &[(u8, MovementEnvelope)], mode: u8) -> Option<&MovementEnvelope> {
    v.binary_search_by_key(&mode, |(m, _)| *m)
        .ok()
        .map(|i| &v[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(speed: f32) -> MovementEnvelope {
        MovementEnvelope {
            max_horizontal_mps: speed,
            max_up_mps: 1.0,
            max_down_mps: 50.0,
            max_accel_mps2: speed * 10.0,
            step_up_m: 0.45,
            snap_down_m: 0.3,
            jump_apex_m: 1.2,
        }
    }

    #[test]
    fn six_hundred_rpm_rounds_the_interval_down() {
        let at = |hz| FireLimits::derive(600.0, None, 1, (0.0, 1.0), 2.0, hz);
        assert_eq!(at(60).min_interval_ticks, 6);
        assert_eq!(at(128).min_interval_ticks, 12, "12.8 ticks rounds down");
        assert_eq!(at(128).rounds_per_s, 10.0);
        assert_eq!(at(60).reload_ticks, 120);
        assert_eq!(at(128).reload_ticks, 256);
    }

    #[test]
    fn bad_numbers_derive_no_interval() {
        let l = FireLimits::derive(f32::NAN, Some(3), 0, (2.0, 1.0), -1.0, 0);
        assert_eq!(l.min_interval_ticks, 0);
        assert_eq!(l.rounds_per_s, 0.0);
        assert_eq!(l.pellets, 1);
        assert_eq!((l.spread_min_deg, l.spread_max_deg), (1.0, 2.0));
        assert_eq!(l.reload_ticks, 0);
    }

    #[test]
    fn the_generation_bumps_only_on_a_change() {
        let mut l = ValidationLimits::new(60);
        let fire = FireLimits::derive(600.0, None, 1, (0.0, 1.0), 2.0, 60);
        l.set_fire(&[(3, fire), (1, fire)]);
        assert_eq!(l.generation(), 1);
        assert_eq!(l.weapons().collect::<Vec<_>>(), vec![1, 3]);
        l.set_fire(&[(1, fire), (3, fire)]);
        assert_eq!(l.generation(), 1);
        l.set_movement(&[(0, env(4.0))]);
        l.set_movement(&[(0, env(4.0))]);
        assert_eq!(l.generation(), 2);
        l.set_tick_hz(128);
        assert_eq!(l.generation(), 3);
    }

    #[test]
    fn coverage_names_what_is_missing() {
        let mut l = ValidationLimits::new(60);
        l.set_movement(&[(0, env(4.0))]);
        assert_eq!(
            l.check_coverage(&[1, 0, 1], &[7]),
            Err(MissingLimits {
                modes: vec![1],
                weapons: vec![7]
            })
        );
        assert!(l.check_coverage(&[0], &[]).is_ok());
    }

    #[test]
    fn a_decrease_is_held_for_the_stop_time() {
        let mut v = NetValidation::new(&[(1, env(9.0))], 10);
        assert!(v.update(&[(1, env(6.5))], 20, 5));
        assert!(v.holding(24));
        assert_eq!(v.envelope(1).unwrap().max_horizontal_mps, 9.0);
        assert!(v.update(&[(1, env(6.5))], 25, 5));
        assert!(!v.holding(25));
        assert_eq!(v.envelope(1).unwrap().max_horizontal_mps, 6.5);
        // An increase takes effect at once.
        assert!(v.update(&[(1, env(12.0))], 26, 5));
        assert_eq!(v.envelope(1).unwrap().max_horizontal_mps, 12.0);
        assert!(!v.update(&[(1, env(12.0))], 27, 5));
    }
}
