//! The fire checks (ACHT-02).
//!
//! - **Fire bucket** ([`FireRateValidator`]). Each server shot spends its weapon's
//!   [`FireBucket`] (netcode's `record` module), which refills at the weapon's rate. The
//!   server's weapon step enforces the same cooldown, so an honest server never overdraws it: an
//!   overdraw is a fault in the server's own fire path (a weapon step bug, a mod, a bad def
//!   change). Netcode refuses the shot (`HitRejectReason::FireRate`); this validator reports it
//!   as `FireRate` at `Review`, never `Restrict`, logs an error, and counts it. Both read the one
//!   bucket, so they cannot disagree, and the validator never touches the verdict.
//! - **Unmatched claims** ([`UnmatchedClaimValidator`]). A rapid-fire cheat on a predicting
//!   client fires more shots locally than the server's step allows; its extra hit claims match no
//!   server shot and show up only in netcode's unmatched-claim count per connection
//!   ([`LagCompensator::connection_stats`]). Over each `anticheat.unmatched_window_s`, the share
//!   of a connection's claims that matched nothing, above `anticheat.unmatched_share`, is `Info`
//!   below [`UNMATCHED_MIN_CLAIMS`] claims and `Review` at or above it. Never `Restrict`: honest
//!   unmatched claims come from loss, misprediction and rejected fire.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_netcode::{FireBucket, LagCompensator, ServerRecord};
use euc_replication::Owner;
use euc_transport::ConnectionId;

use crate::motion::CheckCounters;
use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of `FireRate` events.
pub mod fire_codes {
    /// A server shot overdrew its weapon's fire bucket.
    pub const BUCKET_OVERDRAW: u16 = 1;
    /// A connection's share of hit claims that matched no server shot.
    pub const UNMATCHED_CLAIMS: u16 = 2;
}
use fire_codes::*;

/// The fewest claims in a window for the unmatched share to reach `Review`.
pub const UNMATCHED_MIN_CLAIMS: u64 = 30;

fn event(
    tick: u64,
    c: ConnectionId,
    severity: Severity,
    code: u16,
    observed: f32,
    limit: f32,
) -> ViolationEvent {
    ViolationEvent {
        at_tick: tick,
        subject: SubjectId::Connection(c.0),
        kind: ViolationKind::FireRate,
        severity,
        detail: ViolationDetail {
            code,
            observed,
            limit,
            suppressed: 0,
        },
    }
}

/// Reports new fire-bucket overdraws. Register it with
/// [`crate::AntiCheatServer::register_validator`].
#[derive(Debug)]
pub struct FireRateValidator {
    /// Each weapon's overdraw count at the last run, and the run that saw it.
    seen: BTreeMap<u64, (u64, u64)>,
    run: u64,
    counters: Arc<CheckCounters>,
}

impl FireRateValidator {
    pub fn new(counters: Arc<CheckCounters>) -> Self {
        Self {
            seen: BTreeMap::new(),
            run: 0,
            counters,
        }
    }
}

impl ServerValidator for FireRateValidator {
    fn name(&self) -> &'static str {
        "anticheat.fire_rate"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        let Some(record) = ctx.world.resource::<ServerRecord>() else {
            return;
        };
        self.run += 1;
        let run = self.run;
        for &weapon in record.weapons() {
            let Some(bucket) = ctx.world.get::<FireBucket>(weapon) else {
                continue;
            };
            let now = bucket.overdrawn();
            let entry = self.seen.entry(weapon.to_bits()).or_insert((0, run));
            let (before, new) = (entry.0, now.saturating_sub(entry.0));
            *entry = (now, run);
            if new == 0 {
                continue;
            }
            self.counters.add_fire_overdraw(new);
            let owner = ctx.world.get::<Owner>(weapon).map(|o| o.0);
            // An error line for a weapon's first overdraw; after it the counter and the
            // rate-limited events carry the count, so a broken fire path does not flood the log.
            if before == 0 {
                tracing::error!(
                    target: "euc_anticheat",
                    weapon = weapon.to_bits(),
                    overdrawn = new,
                    owner = owner.map(|c| c.0),
                    "a server shot overdrew its weapon's fire bucket: the server's fire path broke the weapon's rate"
                );
            }
            if let Some(c) = owner {
                out.push(event(
                    ctx.tick,
                    c,
                    Severity::Review,
                    BUCKET_OVERDRAW,
                    new as f32,
                    0.0,
                ));
            }
        }
        if self.seen.len() > record.weapons().len() {
            self.seen.retain(|_, (_, r)| *r == run);
        }
    }
}

/// The unmatched-claim check's thresholds: `anticheat.*` settings rows, read by
/// [`crate::AntiCheatSettings::unmatched_thresholds`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnmatchedThresholds {
    /// `anticheat.unmatched_window_s`.
    pub window_s: f32,
    /// `anticheat.unmatched_share`.
    pub share: f32,
}

impl Default for UnmatchedThresholds {
    fn default() -> Self {
        crate::AntiCheatSettings::default().unmatched_thresholds()
    }
}

#[derive(Clone, Copy, Debug)]
struct Claims {
    /// The window's start tick, and the connection's totals then.
    start: u64,
    judged: u64,
    unmatched: u64,
}

/// Reports a connection whose hit claims too often match no server shot. Register it with
/// [`crate::AntiCheatServer::register_validator`].
#[derive(Debug)]
pub struct UnmatchedClaimValidator {
    thresholds: UnmatchedThresholds,
    conns: BTreeMap<ConnectionId, Claims>,
    counters: Arc<CheckCounters>,
}

impl UnmatchedClaimValidator {
    pub fn new(thresholds: UnmatchedThresholds, counters: Arc<CheckCounters>) -> Self {
        Self {
            thresholds,
            conns: BTreeMap::new(),
            counters,
        }
    }

    pub fn thresholds(&self) -> &UnmatchedThresholds {
        &self.thresholds
    }
}

impl ServerValidator for UnmatchedClaimValidator {
    fn name(&self) -> &'static str {
        "anticheat.unmatched_claims"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        for c in ctx.left {
            self.conns.remove(c);
        }
        let Some(lag) = ctx.world.resource::<LagCompensator>() else {
            return;
        };
        let window = ctx.ticks(self.thresholds.window_s);
        let share = f64::from(self.thresholds.share);
        for &c in ctx.connected {
            let Some(stats) = lag.connection_stats(c) else {
                continue;
            };
            let v = stats.verdicts;
            let (judged, unmatched) = (v.claims() + v.unmatched, v.unmatched);
            let Some(w) = self.conns.get_mut(&c) else {
                self.conns.insert(
                    c,
                    Claims {
                        start: ctx.tick,
                        judged,
                        unmatched,
                    },
                );
                continue;
            };
            if ctx.tick < w.start.saturating_add(window) {
                continue;
            }
            let n = judged.saturating_sub(w.judged);
            let bad = unmatched.saturating_sub(w.unmatched);
            *w = Claims {
                start: ctx.tick,
                judged,
                unmatched,
            };
            if n == 0 {
                continue;
            }
            let ratio = bad as f64 / n as f64;
            if ratio <= share {
                continue;
            }
            let severity = if n >= UNMATCHED_MIN_CLAIMS {
                self.counters.add_unmatched_review();
                Severity::Review
            } else {
                Severity::Info
            };
            out.push(event(
                ctx.tick,
                c,
                severity,
                UNMATCHED_CLAIMS,
                ratio as f32,
                share as f32,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ecs::{World, WorldDesc};
    use euc_netcode::{HitRejectReason, HitVerdict, LagCompensationConfig, ViewCheck, ViewMeasure};

    const C: ConnectionId = ConnectionId(3);
    const HZ: u32 = 60;

    /// A one-second window at a 25 % share, one connection known to the lag compensator.
    struct Rig {
        world: World,
        v: UnmatchedClaimValidator,
        tick: u64,
        events: Vec<ViolationEvent>,
    }

    impl Rig {
        fn new() -> Self {
            let mut world = World::new(WorldDesc::default());
            let mut lag = LagCompensator::new(LagCompensationConfig::default());
            lag.observe(C, 0, None, &ViewMeasure::default(), false);
            world.insert_resource(lag);
            let thresholds = UnmatchedThresholds {
                window_s: 1.0,
                share: 0.25,
            };
            let mut rig = Self {
                world,
                v: UnmatchedClaimValidator::new(thresholds, Arc::default()),
                tick: 0,
                events: Vec::new(),
            };
            rig.inspect(&[]);
            rig
        }

        fn inspect(&mut self, left: &[ConnectionId]) {
            let conns = [C];
            let connected: &[ConnectionId] = if left.is_empty() { &conns } else { &[] };
            let ctx = InspectCtx::new(&self.world, self.tick, HZ, connected, left, &[]);
            self.v.inspect(&ctx, &mut self.events);
        }

        /// Notes `verdicts` judged claims (`fire_rate` of them refused as `FireRate`) and
        /// `unmatched` claims, then runs one window to its end.
        fn window(&mut self, verdicts: u64, fire_rate: u64, unmatched: u64) {
            {
                let lag = self.world.resource_mut::<LagCompensator>().unwrap();
                for i in 0..verdicts {
                    let v = if i < fire_rate {
                        HitVerdict::Rejected(HitRejectReason::FireRate)
                    } else {
                        HitVerdict::Miss
                    };
                    lag.note_verdict(C, &v, ViewCheck::Accepted);
                }
                lag.note_unmatched(C, unmatched);
            }
            // Nothing is judged before the window ends.
            for _ in 1..u64::from(HZ) {
                self.tick += 1;
                let before = self.events.len();
                self.inspect(&[]);
                assert_eq!(self.events.len(), before);
            }
            self.tick += 1;
            self.inspect(&[]);
        }

        fn last(&mut self) -> Option<ViolationEvent> {
            let last = self.events.pop();
            self.events.clear();
            last
        }
    }

    #[test]
    fn a_share_equal_to_the_threshold_is_clean() {
        let mut r = Rig::new();
        r.window(30, 0, 10);
        assert_eq!(r.last(), None);
    }

    #[test]
    fn just_above_the_share_is_info_under_30_claims_and_review_at_30() {
        let mut r = Rig::new();
        r.window(21, 0, 8);
        let e = r.last().expect("29 claims, 8 unmatched");
        assert_eq!(
            (e.severity, e.detail.code),
            (Severity::Info, UNMATCHED_CLAIMS)
        );
        r.window(22, 0, 8);
        let e = r.last().expect("30 claims, 8 unmatched");
        assert_eq!(
            (e.severity, e.detail.code),
            (Severity::Review, UNMATCHED_CLAIMS)
        );
        assert!((e.detail.observed - 8.0 / 30.0).abs() < 1e-6);
        assert_eq!(r.v.counters.unmatched_reviews(), 1);
    }

    #[test]
    fn each_window_is_judged_on_its_own_claims() {
        let mut r = Rig::new();
        // A clean window, then a burst: 10 of 30 unmatched is Review although the two windows
        // together (10 of 66) are under the share.
        r.window(36, 0, 0);
        assert_eq!(r.last(), None);
        r.window(20, 0, 10);
        assert_eq!(r.last().map(|e| e.severity), Some(Severity::Review));
        // A burst split across two windows is judged per window: 5 of 35 in each is clean.
        r.window(30, 0, 5);
        r.window(30, 0, 5);
        assert_eq!(r.last(), None);
    }

    #[test]
    fn claims_refused_as_fire_rate_count_and_are_never_unmatched() {
        let mut r = Rig::new();
        // 10 of 40 unmatched is at the share; without the 10 FireRate claims it would be 10 of
        // 30, over it.
        r.window(30, 10, 10);
        assert_eq!(r.last(), None);
        let stats = r
            .world
            .resource::<LagCompensator>()
            .unwrap()
            .connection_stats(C)
            .unwrap();
        assert_eq!(
            (stats.verdicts.fire_rate, stats.verdicts.unmatched),
            (10, 10)
        );
    }

    #[test]
    fn a_connection_that_left_is_forgotten() {
        let mut r = Rig::new();
        assert!(r.v.conns.contains_key(&C));
        r.tick += 1;
        r.inspect(&[C]);
        assert!(r.v.conns.is_empty());
    }

    #[test]
    fn no_lag_compensator_is_no_event() {
        let mut r = Rig::new();
        r.world.remove_resource::<LagCompensator>();
        r.tick += 2 * u64::from(HZ);
        r.inspect(&[]);
        assert!(r.events.is_empty());
    }
}
