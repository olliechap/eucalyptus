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
            let new = now.saturating_sub(entry.0);
            *entry = (now, run);
            if new == 0 {
                continue;
            }
            self.counters.add_fire_overdraw(new);
            let owner = ctx.world.get::<Owner>(weapon).map(|o| o.0);
            tracing::error!(
                target: "euc_anticheat",
                weapon = weapon.to_bits(),
                overdrawn = new,
                owner = owner.map(|c| c.0),
                "a server shot overdrew its weapon's fire bucket: the server's fire path broke the weapon's rate"
            );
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
