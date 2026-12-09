//! Grades each shot's full path (NETC-25 PR 1, reported; the delegated review's C2 to C4): the
//! predicted tick, the server's fire tick, the frame the server ran there, the claim's fate,
//! and, for every synthesised or late frame, its cause, sorted from the server's arrivals and
//! the client's send record rather than the buffer's own counters.
//!
//! Cause classes (C3, named by recovery delay after the PR 1 review's M2 and M3):
//! - `one_interval_late` (i): the frame's own message was dropped by the conditioner and the next
//!   message arrived, so redundancy brought the frame one send interval later, too late for the
//!   take; its claims are judged late (NETC-25 PR 2, `LateClaimBar`). A run's last tick is here too: its run membership is
//!   reported beside the counts (`run_membership`);
//! - `two_or_more_intervals_late` (ii): the own message and the next were dropped;
//! - `unaccounted_gap`: no message brought the tick as its newest, and the conditioner dropped
//!   none of that tick's flush (only where the client read its conditioner after every tick);
//! - `client_late` (iii): the client never sent the tick as a message's newest frame (it ran two
//!   ticks or more between sends), or, on a wall-clock run, it sent it after a hitch too late to
//!   arrive by its take at the link's one-way latency;
//! - `margin_drift` (iv): nothing lost, the frame's own message reached the server after its
//!   take: on a wall-clock run, received after the take's frame ended; on loopback, after the
//!   take's poll;
//! - `in_host_before_take`: the own message was received by the server's IO before the poll of
//!   its take's frame and still not read for it (an engine defect, never excused);
//! - `during_take_frame`: received after the poll but before the take's frame ended, so not
//!   provably after the take (wall-clock runs only);
//! - `flood_cap` (v): the frame is attributed, by arrival, to a message the per-tick message cap
//!   discarded (the `k` flooded messages after the newest read carried the `k` ticks after it);
//! - `unknown`: none of these.
//!
//! Class (vi): `dropped_out_of_window`, frames ahead of the server's window, is reported as the
//! buffer counts it. Causes beside unheard shots are compared with C11's bound only at a
//! distance of at most [`NEAR_TICKS`]; the rest are reported by distance.

use std::collections::{BTreeMap, BTreeSet};

use euc_netcode::CLAIM_REDUNDANCY;
use euc_verify_scenes::soak::shot_log::{claim_key, ClientSendLog, ServerShotLog};
use serde::Serialize;

/// Shot paths listed in a report, at most.
pub const MAX_LISTED: usize = 64;
/// A cause this close to an unheard shot, in ticks, is counted beside it (M8).
pub const NEAR_TICKS: u64 = 1;

/// What became of a shot the client predicted, as the soak judged it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotOutcome {
    /// Its verdict was heard in time.
    Heard,
    /// No verdict by the give-up.
    NoVerdict,
    /// A verdict, heard only after the give-up.
    VerdictLate,
}

/// One shot the client predicted: its sequence number, the tick it was predicted on, and what
/// the soak judged of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientShot {
    pub seq: u32,
    pub tick: u64,
    pub outcome: ShotOutcome,
}

/// Counts by cause class.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CauseCounts {
    pub one_interval_late: u64,
    pub two_or_more_intervals_late: u64,
    pub unaccounted_gap: u64,
    pub client_late: u64,
    pub margin_drift: u64,
    pub in_host_before_take: u64,
    pub during_take_frame: u64,
    pub flood_cap: u64,
    pub unknown: u64,
}

impl CauseCounts {
    fn slot(&mut self, cause: Cause) -> &mut u64 {
        match cause {
            Cause::OneIntervalLate => &mut self.one_interval_late,
            Cause::TwoOrMoreIntervalsLate => &mut self.two_or_more_intervals_late,
            Cause::UnaccountedGap => &mut self.unaccounted_gap,
            Cause::ClientLate => &mut self.client_late,
            Cause::MarginDrift => &mut self.margin_drift,
            Cause::InHostBeforeTake => &mut self.in_host_before_take,
            Cause::DuringTakeFrame => &mut self.during_take_frame,
            Cause::FloodCap => &mut self.flood_cap,
            Cause::Unknown => &mut self.unknown,
        }
    }

    fn add(&mut self, cause: Cause) {
        *self.slot(cause) += 1;
    }

    pub fn get(&self, cause: Cause) -> u64 {
        let mut c = *self;
        *c.slot(cause)
    }

    pub fn total(&self) -> u64 {
        Cause::ALL.iter().map(|&c| self.get(c)).sum()
    }

    pub fn merge(&mut self, o: &Self) {
        for c in Cause::ALL {
            *self.slot(c) += o.get(c);
        }
    }

    fn line(&self) -> String {
        Cause::ALL
            .iter()
            .map(|&c| format!("{} {}", c.name().replace('_', " "), self.get(c)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A synthesised or late frame's cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    OneIntervalLate,
    TwoOrMoreIntervalsLate,
    UnaccountedGap,
    ClientLate,
    MarginDrift,
    InHostBeforeTake,
    DuringTakeFrame,
    FloodCap,
    Unknown,
}

impl Cause {
    pub const ALL: [Cause; 9] = [
        Cause::OneIntervalLate,
        Cause::TwoOrMoreIntervalsLate,
        Cause::UnaccountedGap,
        Cause::ClientLate,
        Cause::MarginDrift,
        Cause::InHostBeforeTake,
        Cause::DuringTakeFrame,
        Cause::FloodCap,
        Cause::Unknown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cause::OneIntervalLate => "one_interval_late",
            Cause::TwoOrMoreIntervalsLate => "two_or_more_intervals_late",
            Cause::UnaccountedGap => "unaccounted_gap",
            Cause::ClientLate => "client_late",
            Cause::MarginDrift => "margin_drift",
            Cause::InHostBeforeTake => "in_host_before_take",
            Cause::DuringTakeFrame => "during_take_frame",
            Cause::FloodCap => "flood_cap",
            Cause::Unknown => "unknown",
        }
    }
}

/// The claim's fate (C2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimFate {
    /// Taken with a real frame on the tick the server fired the shot.
    InTime,
    /// Only in a frame that arrived late.
    LateOnly,
    /// The frame arrived real, but only in copies too deep in their message to carry claims.
    DroppedRedundancy,
    /// In no frame the server received.
    NeverReceived,
    /// A claim was there with another shot number, or on another tick than the server fired:
    /// (the claim's shot byte, the predicted shot's byte).
    Mismatch(u32, u32),
}

impl ClaimFate {
    fn name(self) -> &'static str {
        match self {
            ClaimFate::InTime => "in_time",
            ClaimFate::LateOnly => "late_only",
            ClaimFate::DroppedRedundancy => "dropped_redundancy",
            ClaimFate::NeverReceived => "never_received",
            ClaimFate::Mismatch(..) => "mismatch",
        }
    }
}

/// Claim fates over every shot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClaimFates {
    pub in_time: u64,
    pub late_only: u64,
    pub dropped_redundancy: u64,
    pub never_received: u64,
    pub mismatch: u64,
}

/// The split rows (C4): every shot without a verdict heard in time lands in exactly one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ShotRows {
    /// The server never fired the shot.
    pub never_fired: u64,
    /// The server fired it on another tick than the client predicted.
    pub fired_late: u64,
    /// Fired on its tick, on a synthesised frame, so with no claim.
    pub fired_synthesized_no_claim: u64,
    /// Fired on its tick on a real frame whose copy came too deep to carry its claim.
    pub fired_real_no_claim: u64,
    /// Fired with a claim of another shot number.
    pub fired_mismatched_claim: u64,
    /// A verdict, heard after the give-up.
    pub verdict_late: u64,
    /// A server shot the client never claimed, fired on a synthesised frame (a lost release
    /// with fire held), which the client then adopted.
    pub phantom: u64,
    /// First fired in a re-simulation, by the client ledger's flag (NETC-44, H4), within h
    /// ticks after a recorded correction of the weapon: by design it gets no claim. One with no
    /// such correction is `unexplained`.
    pub resim_first: u64,
    /// None of the above.
    pub unexplained: u64,
}

impl ShotRows {
    pub fn merge(&mut self, o: &Self) {
        self.never_fired += o.never_fired;
        self.fired_late += o.fired_late;
        self.fired_synthesized_no_claim += o.fired_synthesized_no_claim;
        self.fired_real_no_claim += o.fired_real_no_claim;
        self.fired_mismatched_claim += o.fired_mismatched_claim;
        self.verdict_late += o.verdict_late;
        self.phantom += o.phantom;
        self.resim_first += o.resim_first;
        self.unexplained += o.unexplained;
    }

    pub fn total(&self) -> u64 {
        self.never_fired
            + self.fired_late
            + self.fired_synthesized_no_claim
            + self.fired_real_no_claim
            + self.fired_mismatched_claim
            + self.verdict_late
            + self.phantom
            + self.resim_first
            + self.unexplained
    }
}

/// One shot's path, listed when its verdict was not heard in time.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShotPath {
    pub client: usize,
    pub seq: u32,
    /// The tick the client predicted it on, and the server's fire tick.
    pub tick: u64,
    pub server_tick: Option<u64>,
    /// `real`, `synthesized` or `synthesized_late` at the server's fire tick.
    pub frame: &'static str,
    pub claim: &'static str,
    /// For a mismatch: (the claim's shot byte, the predicted shot's byte).
    pub mismatch: Option<(u32, u32)>,
    pub row: &'static str,
    /// The cause of the synthesised or late frame beside it, and its distance in ticks.
    pub cause: Option<&'static str>,
    pub distance: Option<u64>,
    /// Both sides' records within [`CONTEXT_TICKS`] of the predicted tick.
    pub context: PathContext,
}

/// Ticks either side of a listed shot's predicted tick that its [`PathContext`] covers.
pub const CONTEXT_TICKS: u64 = 16;

/// Both sides' records near one listed shot, every tick in the server's numbering.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PathContext {
    /// The server's slot-0 shots: (sequence, tick).
    pub server_fires: Vec<(u32, u64)>,
    /// The client's predicted slot-0 shots: (sequence, tick).
    pub client_shots: Vec<(u32, u64)>,
    /// Claims the server took: (tick, slot << 8 | shot byte).
    pub server_claims: Vec<(u64, u32)>,
    /// Claims the client sent with a message's newest frame: (tick, slot << 8 | shot byte).
    pub client_claims: Vec<(u64, u32)>,
    pub synthesized: Vec<u64>,
    /// Late frames: (tick, place, carried claims).
    pub late: Vec<(u64, u8, bool)>,
    /// Newest-frame ticks no message brought, less what the client never sent.
    pub missing: Vec<u64>,
    pub unsent: Vec<u64>,
    pub deep: Vec<u64>,
}

/// One client's graded paths.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShotPaths {
    pub shots: u64,
    pub heard: u64,
    pub rows: ShotRows,
    pub claims: ClaimFates,
    /// Server phantoms: shots it fired on a synthesised frame that the client never claimed.
    pub phantoms: u64,
    /// Of those, the ones on a tick whose sent frame let go of fire (the client's send record
    /// confirms the lost release).
    pub phantoms_confirmed: u64,
    /// NETC-44 (H4, H9): the client's `resim_first` shots, those of them with no correction
    /// within h before (also in `rows.unexplained`), slot-0 claims sent on a tick after the
    /// server fired that shot number (replays; bar 0), and first-time claims the ledger held
    /// back as replays.
    pub resim_first: u64,
    pub resim_first_unexplained: u64,
    pub replayed_claims: u64,
    pub claims_suppressed: u64,
    /// The server's fire tick less the predicted tick, over every shot the server fired:
    /// (difference, shots).
    pub fire_delta: Vec<(i64, u64)>,
    /// Every synthesised tick, by cause.
    pub synthesized: CauseCounts,
    /// Every late frame (one late-bump increment each), by cause. Redundancy covering a loss
    /// in time never makes a late frame; one here with no loss is `margin_drift`.
    pub late: CauseCounts,
    /// The causes beside shots without a verdict heard in time, within [`NEAR_TICKS`], and
    /// further away; and every distance: (cause, distance, shots).
    pub near_shots: CauseCounts,
    pub far_shots: CauseCounts,
    pub distance: Vec<(&'static str, u64, u64)>,
    /// Each synthesised tick in a run of lost messages: (run length, place in the run from 1,
    /// ticks), so a run's last tick is told from a single loss.
    pub run_membership: Vec<(u64, u64, u64)>,
    /// Runs of consecutive lost messages: (length, runs), and the total lost.
    pub loss_runs: Vec<(u64, u64)>,
    pub lost_messages: u64,
    /// The conditioner's own upstream drop count, to check the gaps against.
    pub up_lost: Option<u64>,
    /// Messages the conditioner's drop log says it dropped, and those it may have.
    pub dropped_messages: u64,
    pub maybe_dropped_messages: u64,
    /// Expected shots lost to a drop of two messages in a row (C11's E with k = 1), from the
    /// conditioner's drop log (`e_source` "conditioner") or, without one, from the gaps
    /// ("gaps"); and the bound `E + 3√E + 1`.
    pub burst_expected: f64,
    pub burst_bound: u64,
    pub e_source: &'static str,
    /// The server's input timing for each client at the window's end (M5).
    pub timing: Vec<ClientTiming>,
    pub stale_aim: StaleAim,
    /// The late-claim bar (NETC-25 PR 2, L14).
    pub late_claims: LateClaimBar,
    /// Frames that came after their take in their own message, with their times (at most
    /// [`MAX_LISTED`]).
    pub io_events: Vec<IoEvent>,
    pub listed: Vec<ShotPath>,
}

/// One client's input timing at the server (M5): the buffer's target, `J`, the late bump, the
/// arrival margin's 5th percentile and median (quantised on loopback, where every message is
/// read at a frame's poll), and its counters.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ClientTiming {
    pub client: usize,
    pub target_ticks: f32,
    pub jitter_ticks: f32,
    pub late_bump_ticks: f32,
    pub margin_p5_ticks: f32,
    pub margin_p50_ticks: f32,
    /// The target's median and 99th percentile over the window's takes (P2-8).
    pub target_p50_ticks: f32,
    pub target_p99_ticks: f32,
    /// P2-23: the target's largest value in each of the first 60 s after the client's first
    /// take, its 99th percentile after them (C12's steady state), and its takes at the 3-tick
    /// clamp, all and the longest run.
    pub target_first_seconds: Vec<f32>,
    pub target_steady_p99_ticks: f32,
    pub target_clamp_takes: u64,
    pub target_clamp_longest_ticks: u64,
    pub recovered: u64,
    pub dropped_out_of_window: u64,
}

/// The late-claim bar (NETC-25 PR 2, the ruling's L14), over the shots the client fired with no
/// verdict heard (phantoms, which the client never fired, are their own row): each lands in
/// exactly one count by what became of its claim, and the verdicts late claims got are
/// listed by delay.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LateClaimBar {
    /// No verdict heard although the claim reached the server within `h` (on time, or late
    /// within the window): the bar is 0.
    pub unheard_claim_within_h: u64,
    /// The remainder, listed: no copy carrying the claim reached the server;
    pub claim_never_received: u64,
    /// only copies at place `CLAIM_REDUNDANCY` or deeper in their messages, which carry no
    /// claims. Since NETC-55 every place a message holds carries claims, so this stays 0; the
    /// name keeps the newest-three rule it was made for (P2-12's WP);
    pub claim_past_three: u64,
    /// the claim reached the server after `h`.
    pub claim_expired_by_delay: u64,
    /// Verdicts from late claims: (ticks from the shot, verdicts), the largest delay, and `h`.
    pub late_verdicts: Vec<(u64, u64)>,
    pub late_verdict_max_ticks: u64,
    pub h: u64,
    /// The server's late-claim classes over the run, summed over the clients (the review's Q1,
    /// step 4): every late claim is in exactly one of matched, expired, unmatched and duplicate;
    /// `agreed` and `fire_rate` are of `matched`, and `overflow` of the others.
    pub classes: LateClaimClasses,
}

/// [`euc_netcode::LateClaimCounts`] as the soak reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LateClaimClasses {
    pub matched: u64,
    pub agreed: u64,
    pub fire_rate: u64,
    pub expired: u64,
    pub unmatched: u64,
    pub duplicate: u64,
    pub overflow: u64,
}

impl LateClaimClasses {
    fn from_log(v: &[u64]) -> Self {
        let at = |i: usize| v.get(i).copied().unwrap_or(0);
        Self {
            matched: at(0),
            agreed: at(1),
            fire_rate: at(2),
            expired: at(3),
            unmatched: at(4),
            duplicate: at(5),
            overflow: at(6),
        }
    }

    fn merge(&mut self, o: &Self) {
        self.matched += o.matched;
        self.agreed += o.agreed;
        self.fire_rate += o.fire_rate;
        self.expired += o.expired;
        self.unmatched += o.unmatched;
        self.duplicate += o.duplicate;
        self.overflow += o.overflow;
    }
}

impl ShotPaths {
    /// The unfired bar of a strict run (NETC-25 PR 2, the ruling's L14), or why it fails. The
    /// soak's `unfired` count (shots with no verdict, spike-excused ones included) must be these
    /// paths' unheard shots; each of those is a phantom (NETC-39's row, reported) or in exactly
    /// one late-claim class; none had its claim reach the server within `h`; and with
    /// `zero_loss_loopback` there is no phantom and no remainder either.
    pub fn late_claim_failure(&self, unfired: u64, zero_loss_loopback: bool) -> Option<String> {
        let l = &self.late_claims;
        let unheard = self.shots.saturating_sub(self.heard);
        let phantoms = self.rows.phantom;
        // NETC-44 (H4): a shot first fired in re-simulation stands apart, like a phantom.
        let resim = self.rows.resim_first + self.resim_first_unexplained;
        let remainder = l.claim_never_received + l.claim_past_three + l.claim_expired_by_delay;
        let classed = l.unheard_claim_within_h + remainder;
        if unfired != unheard || unheard != phantoms + resim + classed {
            return Some(format!(
                "{unfired} shots had no verdict and the shot paths have {unheard} unheard: {phantoms} phantoms, {resim} first fired in re-simulation and {classed} in a late-claim class do not account for them"
            ));
        }
        if self.resim_first_unexplained > 0 {
            return Some(format!(
                "{} shots first fired in re-simulation followed no correction of the weapon within h = {} ticks",
                self.resim_first_unexplained, l.h
            ));
        }
        if self.replayed_claims > 0 {
            return Some(format!(
                "{} claims named a shot the server had fired on an earlier tick",
                self.replayed_claims
            ));
        }
        if l.unheard_claim_within_h > 0 {
            return Some(format!(
                "{} shots had no verdict although their claim reached the server within h = {} ticks",
                l.unheard_claim_within_h, l.h
            ));
        }
        if zero_loss_loopback && unheard > 0 {
            return Some(format!(
                "{unheard} shots had no verdict at 0% loss on loopback ({phantoms} phantoms, {resim} first fired in re-simulation, {remainder} in the remainder)"
            ));
        }
        None
    }
}

impl LateClaimBar {
    fn merge(&mut self, o: &Self) {
        self.unheard_claim_within_h += o.unheard_claim_within_h;
        self.claim_never_received += o.claim_never_received;
        self.claim_past_three += o.claim_past_three;
        self.claim_expired_by_delay += o.claim_expired_by_delay;
        let mut d: BTreeMap<u64, u64> = self.late_verdicts.iter().copied().collect();
        for &(k, n) in &o.late_verdicts {
            *d.entry(k).or_default() += n;
        }
        self.late_verdicts = d.into_iter().collect();
        self.late_verdict_max_ticks = self.late_verdict_max_ticks.max(o.late_verdict_max_ticks);
        self.h = self.h.max(o.h);
        self.classes.merge(&o.classes);
    }

    /// Late verdicts in all.
    pub fn late_verdict_count(&self) -> u64 {
        self.late_verdicts.iter().map(|&(_, n)| n).sum()
    }
}

/// The stale-aim cost of what remains (P2-13), reported and never judged: each shot fired on a
/// synthesised frame or late (with no claim, so the server's own trace stood), by whether the
/// server's trace hit a replicated target and whether the client predicted a hit; and the
/// phantoms, by whether the server's trace hit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StaleAim {
    pub both_hit: u64,
    pub server_hit_client_missed: u64,
    pub server_missed_client_hit: u64,
    pub both_missed: u64,
    /// No server trace found for the shot.
    pub unknown: u64,
    pub phantom_hit: u64,
    pub phantom_missed: u64,
}

impl StaleAim {
    fn merge(&mut self, o: &Self) {
        self.both_hit += o.both_hit;
        self.server_hit_client_missed += o.server_hit_client_missed;
        self.server_missed_client_hit += o.server_missed_client_hit;
        self.both_missed += o.both_missed;
        self.unknown += o.unknown;
        self.phantom_hit += o.phantom_hit;
        self.phantom_missed += o.phantom_missed;
    }
}

/// A frame that came after its take in its own message: its times in microseconds against its
/// take's frame (the poll, and the end where measured).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct IoEvent {
    pub client: usize,
    pub tick: u64,
    pub cause: &'static str,
    /// Receive time less the take's poll, and less the take's frame end (`None` unmeasured).
    pub after_poll_us: i64,
    pub after_end_us: Option<i64>,
}

impl ShotPaths {
    /// Adds `o`'s counts (not its list beyond [`MAX_LISTED`]).
    pub fn merge(&mut self, o: &Self) {
        self.shots += o.shots;
        self.heard += o.heard;
        self.rows.merge(&o.rows);
        self.claims.in_time += o.claims.in_time;
        self.claims.late_only += o.claims.late_only;
        self.claims.dropped_redundancy += o.claims.dropped_redundancy;
        self.claims.never_received += o.claims.never_received;
        self.claims.mismatch += o.claims.mismatch;
        self.phantoms += o.phantoms;
        self.phantoms_confirmed += o.phantoms_confirmed;
        self.resim_first += o.resim_first;
        self.resim_first_unexplained += o.resim_first_unexplained;
        self.replayed_claims += o.replayed_claims;
        self.claims_suppressed += o.claims_suppressed;
        merge_hist(&mut self.fire_delta, &o.fire_delta);
        self.synthesized.merge(&o.synthesized);
        self.late.merge(&o.late);
        self.near_shots.merge(&o.near_shots);
        self.far_shots.merge(&o.far_shots);
        let mut m: BTreeMap<(u64, u64), u64> = self
            .run_membership
            .iter()
            .map(|&(l, p, n)| ((l, p), n))
            .collect();
        for &(l, p, n) in &o.run_membership {
            *m.entry((l, p)).or_default() += n;
        }
        self.run_membership = m.into_iter().map(|((l, p), n)| (l, p, n)).collect();
        self.dropped_messages += o.dropped_messages;
        self.maybe_dropped_messages += o.maybe_dropped_messages;
        self.e_source = match (self.e_source, o.e_source) {
            ("", b) => b,
            (a, b) if a == b => a,
            _ => "mixed",
        };
        self.timing.extend_from_slice(&o.timing);
        self.stale_aim.merge(&o.stale_aim);
        self.late_claims.merge(&o.late_claims);
        for e in &o.io_events {
            if self.io_events.len() < MAX_LISTED {
                self.io_events.push(*e);
            }
        }
        let mut d: BTreeMap<(&'static str, u64), u64> =
            self.distance.iter().map(|&(c, d, n)| ((c, d), n)).collect();
        for &(c, dist, n) in &o.distance {
            *d.entry((c, dist)).or_default() += n;
        }
        self.distance = d.into_iter().map(|((c, dist), n)| (c, dist, n)).collect();
        merge_hist(&mut self.loss_runs, &o.loss_runs);
        self.lost_messages += o.lost_messages;
        self.up_lost = match (self.up_lost, o.up_lost) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
        self.burst_expected += o.burst_expected;
        self.burst_bound = burst_bound(self.burst_expected);
        for p in &o.listed {
            if self.listed.len() < MAX_LISTED {
                self.listed.push(p.clone());
            }
        }
    }
}

impl ShotPaths {
    /// Two lines for a soak's summary.
    pub fn summary(&self) -> String {
        let r = &self.rows;
        let c = &self.claims;
        let n = CauseCounts::line;
        let mut out = format!(
            "  shot paths (NETC-25, reported): {} shots, {} heard in time; never fired {}, fired late {}, fired on a synthesised frame {}, fired on a real frame with no claim {}, mismatched claim {}, verdict late {}, phantom {}, first fired in re-simulation {}, unexplained {}; claims in time {}, late only {}, too deep in their message for claims {}, never received {}, mismatched {}; server phantoms {} ({} confirmed by a sent release); fire tick less predicted {:?}\n  \
             input causes (NETC-25): synthesised ticks: {}; late frames (late-bump steps): {}; beside unheard shots within {} tick: {}; further: {}; distances {:?}; synthesised ticks by (run length, place) {:?}; lost messages {} in runs {:?} (conditioner's upstream drops {:?}, its drop log {} dropped and {} maybe); burst E {:.2} from the {}, bound {}\n",
            self.shots,
            self.heard,
            r.never_fired,
            r.fired_late,
            r.fired_synthesized_no_claim,
            r.fired_real_no_claim,
            r.fired_mismatched_claim,
            r.verdict_late,
            r.phantom,
            r.resim_first,
            r.unexplained,
            c.in_time,
            c.late_only,
            c.dropped_redundancy,
            c.never_received,
            c.mismatch,
            self.phantoms,
            self.phantoms_confirmed,
            self.fire_delta,
            n(&self.synthesized),
            n(&self.late),
            NEAR_TICKS,
            n(&self.near_shots),
            n(&self.far_shots),
            self.distance,
            self.run_membership,
            self.lost_messages,
            self.loss_runs,
            self.up_lost,
            self.dropped_messages,
            self.maybe_dropped_messages,
            self.burst_expected,
            if self.e_source == "conditioner" {
                "conditioner's drop log"
            } else {
                "server's gaps"
            },
            self.burst_bound,
        );
        for t in &self.timing {
            out += &format!(
                "  input timing, client {}: target {:.3} (p50 {:.3}, p99 {:.3}, p99 after the first 60 s {:.3}; at the 3-tick clamp {} takes, longest {} ticks), J {:.3}, late bump {:.3}, margin p5 {:.3} p50 {:.3} (ticks), recovered {}, ahead of the window {}\n",
                t.client,
                t.target_ticks,
                t.target_p50_ticks,
                t.target_p99_ticks,
                t.target_steady_p99_ticks,
                t.target_clamp_takes,
                t.target_clamp_longest_ticks,
                t.jitter_ticks,
                t.late_bump_ticks,
                t.margin_p5_ticks,
                t.margin_p50_ticks,
                t.recovered,
                t.dropped_out_of_window,
            );
        }
        let l = &self.late_claims;
        out += &format!(
            "  late claims (NETC-25 PR 2, L14): unheard with the claim at the server within h = {} ticks {} (bar 0); remainder: claim never received {}, too deep for claims {}, expired by delay {}; late verdicts {} (by delay {:?}, max {} ticks)\n",
            l.h,
            l.unheard_claim_within_h,
            l.claim_never_received,
            l.claim_past_three,
            l.claim_expired_by_delay,
            l.late_verdict_count(),
            l.late_verdicts,
            l.late_verdict_max_ticks,
        );
        out += &format!(
            "  claims around corrections (NETC-44): first fired in re-simulation {} ({} after no correction within h, bar 0; 0 on loopback at 0% loss); claims re-sent for a shot the server fired earlier {} (bar 0); first-time claims held back as replays {}\n",
            self.resim_first,
            self.resim_first_unexplained,
            self.replayed_claims,
            self.claims_suppressed,
        );
        let c = &l.classes;
        out += &format!(
            "  late-claim classes at the server (reported): matched {} (agreed {}, fire rate {}), expired {}, unmatched {} (also in ACHT-01's unmatched), duplicate {}, let go by a full queue {}\n",
            c.matched, c.agreed, c.fire_rate, c.expired, c.unmatched, c.duplicate, c.overflow,
        );
        let a = &self.stale_aim;
        out += &format!(
            "  stale aim (P2-13, reported): shots fired on a synthesised frame or late: both hit {}, the server's trace hit and the client's missed {}, the client's hit and the server's missed {}, both missed {}, no trace found {}; phantoms the server's trace hit {}, missed {}\n",
            a.both_hit,
            a.server_hit_client_missed,
            a.server_missed_client_hit,
            a.both_missed,
            a.unknown,
            a.phantom_hit,
            a.phantom_missed,
        );
        for e in &self.io_events {
            out += &format!(
                "  after its take, client {} tick {}: {}, received {} us after the take's poll{}\n",
                e.client,
                e.tick,
                e.cause,
                e.after_poll_us,
                e.after_end_us
                    .map_or(String::new(), |d| format!(", {d} us after its frame's end")),
            );
        }
        out
    }
}

fn merge_hist<K: Ord + Copy>(into: &mut Vec<(K, u64)>, from: &[(K, u64)]) {
    let mut m: BTreeMap<K, u64> = into.iter().copied().collect();
    for &(k, n) in from {
        *m.entry(k).or_default() += n;
    }
    *into = m.into_iter().collect();
}

/// C11's bound on burst losses: `E + 3√E + 1`, rounded down.
pub fn burst_bound(expected: f64) -> u64 {
    (expected + 3.0 * expected.max(0.0).sqrt() + 1.0).floor() as u64
}

struct Index {
    synthesized: BTreeSet<u64>,
    late: BTreeMap<u64, (u8, bool)>,
    deep: BTreeSet<u64>,
    claims: BTreeMap<u64, Vec<u32>>,
    missing: BTreeSet<u64>,
    reordered: BTreeSet<u64>,
    unsent: BTreeSet<u64>,
    flooded: BTreeSet<u64>,
    /// The conditioner's drop log (dropped and maybe dropped), where the client kept one.
    dropped: Option<BTreeSet<u64>>,
    /// tick → (receive, take poll, take frame end) for a frame late in its own message.
    late_io: BTreeMap<u64, (u64, u64, u64)>,
    /// tick → wall send time, around client hitches.
    hitches: BTreeMap<u64, u64>,
    one_way_us: Option<u64>,
}

impl Index {
    fn new(server: &ServerShotLog, client: &ClientSendLog, one_way_us: Option<u64>) -> Self {
        let unsent: BTreeSet<u64> = client.unsent.iter().copied().collect();
        let reordered: BTreeSet<u64> = server.reordered.iter().copied().collect();
        let mut missing = BTreeSet::new();
        for &(a, b) in &server.gaps {
            for t in a..=b.min(a.saturating_add(4096)) {
                if !unsent.contains(&t) && !reordered.contains(&t) {
                    missing.insert(t);
                }
            }
        }
        let mut claims: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        for &(t, k) in &server.claims {
            claims.entry(t).or_default().push(k);
        }
        Self {
            synthesized: server.synthesized.iter().copied().collect(),
            late: server
                .late
                .iter()
                .map(|&(t, code)| (t, ((code & 255) as u8, code & 256 != 0)))
                .collect(),
            deep: server.deep.iter().map(|&(t, _)| t).collect(),
            claims,
            missing,
            reordered,
            unsent,
            flooded: server
                .flooded
                .iter()
                .flat_map(|&(a, b)| a..=b.min(a.saturating_add(64)))
                .collect(),
            dropped: client.drop_log.then(|| {
                client
                    .dropped
                    .iter()
                    .chain(&client.maybe_dropped)
                    .copied()
                    .collect()
            }),
            late_io: server
                .late_io
                .iter()
                .map(|&[t, r, p, e]| (t, (r, p, e)))
                .collect(),
            hitches: client.hitches.iter().copied().collect(),
            one_way_us,
        }
    }

    /// The cause of tick `t`'s synthesised or late frame.
    fn cause(&self, t: u64) -> Cause {
        if self.unsent.contains(&t) {
            return Cause::ClientLate;
        }
        if self.flooded.contains(&t) {
            return Cause::FloodCap;
        }
        if self.missing.contains(&t) {
            if self.dropped.as_ref().is_some_and(|d| !d.contains(&t)) {
                return Cause::UnaccountedGap;
            }
            // Recovery delay: the next message that arrived brought it.
            let run = (t..).take_while(|x| self.missing.contains(x)).count();
            return if run >= 2 {
                Cause::TwoOrMoreIntervalsLate
            } else {
                Cause::OneIntervalLate
            };
        }
        if self.late.get(&t).is_some_and(|&(place, _)| place == 0) {
            return match self.late_io.get(&t) {
                Some(&(received, poll, end)) => {
                    let sent_late = self
                        .hitches
                        .get(&t)
                        .zip(self.one_way_us)
                        .is_some_and(|(&sent, ow)| sent.saturating_add(ow) > poll);
                    if sent_late {
                        Cause::ClientLate
                    } else if received <= poll {
                        Cause::InHostBeforeTake
                    } else if end > 0 && received <= end {
                        Cause::DuringTakeFrame
                    } else {
                        Cause::MarginDrift
                    }
                }
                None => Cause::MarginDrift,
            };
        }
        if self.reordered.contains(&t) {
            return Cause::MarginDrift;
        }
        Cause::Unknown
    }

    /// The run of missing ticks `t` is in: (length, place from 1).
    fn run_of(&self, t: u64) -> (u64, u64) {
        let before = (0..t)
            .rev()
            .take_while(|x| self.missing.contains(x))
            .count() as u64;
        let after = (t..).take_while(|x| self.missing.contains(x)).count() as u64;
        (before + after, before + 1)
    }

    /// `server` is the server's shot on the predicted tick, if it fired one there.
    fn claim_fate(&self, seq: u32, tick: u64, server: Option<u32>) -> ClaimFate {
        let want = claim_key(0, seq as u8);
        let at = self.claims.get(&tick).map_or(&[][..], Vec::as_slice);
        if at.contains(&want) {
            return match server {
                Some(q) if q == seq => ClaimFate::InTime,
                // The claim reached the server, but the server's shot there has another number,
                // or it fired none there.
                Some(q) => ClaimFate::Mismatch(want & 255, q & 255),
                None => ClaimFate::Mismatch(want & 255, want & 255),
            };
        }
        if self.synthesized.contains(&tick) {
            return match self.late.get(&tick) {
                Some(&(_, true)) => ClaimFate::LateOnly,
                _ => ClaimFate::NeverReceived,
            };
        }
        if self.deep.contains(&tick) {
            return ClaimFate::DroppedRedundancy;
        }
        match at.iter().find(|k| **k >> 8 == 0) {
            Some(k) => ClaimFate::Mismatch(k & 255, want & 255),
            None => ClaimFate::NeverReceived,
        }
    }

    /// The nearest synthesised tick to `t` within `within`, with its distance.
    fn nearest_synthesized(&self, t: u64, within: u64) -> Option<(u64, u64)> {
        let after = self.synthesized.range(t..).next().map(|&s| (s, s - t));
        let before = self.synthesized.range(..t).next_back().map(|&s| (s, t - s));
        [after, before]
            .into_iter()
            .flatten()
            .filter(|&(_, d)| d <= within)
            .min_by_key(|&(_, d)| d)
    }

    fn context(
        &self,
        tick: u64,
        server: &ServerShotLog,
        client: &ClientSendLog,
        shots: &[ClientShot],
    ) -> PathContext {
        let lo = tick.saturating_sub(CONTEXT_TICKS);
        let hi = tick.saturating_add(CONTEXT_TICKS);
        let near = |t: u64| (lo..=hi).contains(&t);
        PathContext {
            server_fires: server
                .fires
                .iter()
                .copied()
                .filter(|&(_, t)| near(t))
                .collect(),
            client_shots: shots
                .iter()
                .filter(|s| near(s.tick))
                .map(|s| (s.seq, s.tick))
                .collect(),
            server_claims: server
                .claims
                .iter()
                .copied()
                .filter(|&(t, _)| near(t))
                .collect(),
            client_claims: client
                .claims_sent
                .iter()
                .copied()
                .filter(|&(t, _)| near(t))
                .collect(),
            synthesized: self.synthesized.range(lo..=hi).copied().collect(),
            late: self
                .late
                .range(lo..=hi)
                .map(|(&t, &(place, claims))| (t, place, claims))
                .collect(),
            missing: self.missing.range(lo..=hi).copied().collect(),
            unsent: self.unsent.range(lo..=hi).copied().collect(),
            deep: self.deep.range(lo..=hi).copied().collect(),
        }
    }

    fn frame(&self, t: u64) -> &'static str {
        if !self.synthesized.contains(&t) {
            "real"
        } else if self.late.contains_key(&t) {
            "synthesized_late"
        } else {
            "synthesized"
        }
    }
}

/// Grades one client's shots against the server's log for it and its own send log. `window`
/// is how far, in ticks, a synthesised frame may sit from a shot and still be named beside it
/// (the soak's give-up); `one_way_us` is the link's one-way latency on a wall-clock run, to
/// tell a client's late send from a late delivery.
pub fn grade(
    client_index: usize,
    shots: &[ClientShot],
    server: &ServerShotLog,
    client: &ClientSendLog,
    window: u64,
    one_way_us: Option<u64>,
) -> ShotPaths {
    let ix = Index::new(server, client, one_way_us);
    let mut out = ShotPaths {
        up_lost: client.up_lost,
        dropped_messages: client.dropped.len() as u64,
        maybe_dropped_messages: client.maybe_dropped.len() as u64,
        timing: vec![ClientTiming {
            client: client_index,
            target_ticks: server.target_ticks,
            jitter_ticks: server.jitter_ticks,
            late_bump_ticks: server.late_bump_ticks,
            margin_p5_ticks: server.margin_p5_ticks,
            margin_p50_ticks: server.margin_p50_ticks,
            target_p50_ticks: server.target_p50_ticks,
            target_p99_ticks: server.target_p99_ticks,
            target_first_seconds: server.target_first_seconds.clone(),
            target_steady_p99_ticks: server.target_steady_p99_ticks,
            target_clamp_takes: server.target_clamp_takes,
            target_clamp_longest_ticks: server.target_clamp_longest_ticks,
            recovered: server.recovered,
            dropped_out_of_window: server.dropped_out_of_window,
        }],
        ..ShotPaths::default()
    };
    let fires: BTreeMap<u32, u64> = server.fires.iter().copied().collect();
    let mut by_tick: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
    for &(seq, at) in &server.fires {
        by_tick.entry(at).or_default().push(seq);
    }
    // The ticks the client predicted a slot-0 shot on, by the claims it sent.
    let claimed: BTreeSet<u64> = client
        .claims_sent
        .iter()
        .filter(|&&(_, k)| k >> 8 == 0)
        .map(|&(t, _)| t)
        .collect();
    // Phantoms: server shots on a synthesised frame on a tick the client predicted no shot on
    // (a lost release with fire held). Without a send record there is nothing to tell by.
    let phantoms: BTreeSet<u32> = if client.messages == 0 {
        BTreeSet::new()
    } else {
        server
            .fires
            .iter()
            .filter(|&&(_, at)| ix.synthesized.contains(&at) && !claimed.contains(&at))
            .map(|&(seq, _)| seq)
            .collect()
    };
    out.phantoms = phantoms.len() as u64;
    let h = server.late_claim_ticks;
    // NETC-44 (H4, H11): `resim_first` is read only from the ledger's flag, never inferred.
    let resim_first: BTreeSet<(u64, u32)> = client.resim_first.iter().copied().collect();
    let corrected = |tick: u64| {
        client
            .corrections
            .iter()
            .any(|&c| c < tick && tick <= c.saturating_add(h))
    };
    out.claims_suppressed = client.claims_suppressed;
    // Replays (H9): a slot-0 claim of a shot number the client already claimed on an earlier
    // tick, which the server fired before this claim's tick. A corrected misprediction claims its
    // number again on the server's own fire tick, so it is not one; nor is a claim offset by a
    // phantom, which names its number once.
    let mut claimed_at: BTreeMap<u8, BTreeSet<u64>> = BTreeMap::new();
    for &(t, k) in client.claims_sent.iter().filter(|&&(_, k)| k >> 8 == 0) {
        claimed_at.entry(k as u8).or_default().insert(t);
    }
    let mut fired_at: BTreeMap<u8, BTreeSet<u64>> = BTreeMap::new();
    for &(seq, at) in &server.fires {
        fired_at.entry(seq as u8).or_default().insert(at);
    }
    let before = |set: Option<&BTreeSet<u64>>, t: u64| {
        set.is_some_and(|s| s.range(t.saturating_sub(window)..t).next().is_some())
    };
    out.replayed_claims = claimed_at
        .iter()
        .map(|(b, ticks)| {
            ticks
                .iter()
                .filter(|&&t| before(Some(ticks), t) && before(fired_at.get(b), t))
                .count() as u64
        })
        .sum();
    out.late_claims.h = h;
    out.late_claims.classes = LateClaimClasses::from_log(&server.late_claim_counts);
    let late_arrival: BTreeMap<u64, u64> = server.late_claim_arrivals.iter().copied().collect();
    let mut delays: BTreeMap<u64, u64> = BTreeMap::new();
    for &(_, d) in &server.late_verdicts {
        *delays.entry(u64::from(d)).or_default() += 1;
        out.late_claims.late_verdict_max_ticks =
            out.late_claims.late_verdict_max_ticks.max(u64::from(d));
    }
    out.late_claims.late_verdicts = delays.into_iter().collect();
    let releases: BTreeSet<u64> = client.releases.iter().copied().collect();
    out.phantoms_confirmed = server
        .fires
        .iter()
        .filter(|(seq, at)| phantoms.contains(seq) && releases.contains(at))
        .count() as u64;
    let mut membership: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    for &t in &server.synthesized {
        out.synthesized.add(ix.cause(t));
        if ix.missing.contains(&t) {
            *membership.entry(ix.run_of(t)).or_default() += 1;
        }
    }
    out.run_membership = membership
        .into_iter()
        .map(|((l, p), n)| (l, p, n))
        .collect();
    for &(t, _) in &server.late {
        let cause = ix.cause(t);
        out.late.add(cause);
        if let Some(&(received, poll, end)) = ix.late_io.get(&t)
            && out.io_events.len() < MAX_LISTED
        {
            out.io_events.push(IoEvent {
                client: client_index,
                tick: t,
                cause: cause.name(),
                after_poll_us: received as i64 - poll as i64,
                after_end_us: (end > 0).then(|| received as i64 - end as i64),
            });
        }
    }
    let server_hit: BTreeMap<u32, bool> = server
        .unclaimed
        .iter()
        .map(|&(seq, hit)| (seq, hit != 0))
        .collect();
    let predicted_hits: BTreeSet<(u64, u32)> = client.predicted_hits.iter().copied().collect();
    for seq in &phantoms {
        match server_hit.get(seq) {
            Some(true) => out.stale_aim.phantom_hit += 1,
            Some(false) => out.stale_aim.phantom_missed += 1,
            None => out.stale_aim.unknown += 1,
        }
    }
    let mut delta: BTreeMap<i64, u64> = BTreeMap::new();
    let mut distance: BTreeMap<(&'static str, u64), u64> = BTreeMap::new();
    for shot in shots {
        out.shots += 1;
        // The server's shot on the predicted tick, else the shot with its number nearby.
        let there = by_tick.get(&shot.tick).and_then(|seqs| {
            seqs.iter()
                .copied()
                .find(|&q| q == shot.seq)
                .or(seqs.first().copied())
        });
        let fired = match there {
            Some(_) => Some(shot.tick),
            None => fires
                .get(&shot.seq)
                .copied()
                .filter(|f| f.abs_diff(shot.tick) <= window),
        };
        let server_seq = there.or(fired.map(|_| shot.seq));
        if let Some(f) = fired {
            *delta.entry(f as i64 - shot.tick as i64).or_default() += 1;
        }
        let fate = ix.claim_fate(shot.seq, shot.tick, there);
        match fate {
            ClaimFate::InTime => out.claims.in_time += 1,
            ClaimFate::LateOnly => out.claims.late_only += 1,
            ClaimFate::DroppedRedundancy => out.claims.dropped_redundancy += 1,
            ClaimFate::NeverReceived => out.claims.never_received += 1,
            ClaimFate::Mismatch(..) => out.claims.mismatch += 1,
        }
        if shot.outcome == ShotOutcome::Heard {
            out.heard += 1;
            continue;
        }
        let row = if shot.outcome == ShotOutcome::VerdictLate {
            out.rows.verdict_late += 1;
            "verdict_late"
        } else if resim_first.contains(&(shot.tick, shot.seq)) {
            out.resim_first += 1;
            if corrected(shot.tick) {
                out.rows.resim_first += 1;
                "resim_first"
            } else {
                out.resim_first_unexplained += 1;
                out.rows.unexplained += 1;
                "resim_first_unexplained"
            }
        } else if server_seq.is_some_and(|q| phantoms.contains(&q)) {
            out.rows.phantom += 1;
            "phantom"
        } else if there.is_some_and(|q| q != shot.seq) {
            out.rows.fired_mismatched_claim += 1;
            "fired_mismatched_claim"
        } else {
            match fired {
                None => {
                    out.rows.never_fired += 1;
                    "never_fired"
                }
                Some(f) if f != shot.tick => {
                    out.rows.fired_late += 1;
                    "fired_late"
                }
                Some(f) if ix.synthesized.contains(&f) => {
                    out.rows.fired_synthesized_no_claim += 1;
                    "fired_synthesized_no_claim"
                }
                Some(_) => match fate {
                    ClaimFate::DroppedRedundancy => {
                        out.rows.fired_real_no_claim += 1;
                        "fired_real_no_claim"
                    }
                    ClaimFate::Mismatch(..) => {
                        out.rows.fired_mismatched_claim += 1;
                        "fired_mismatched_claim"
                    }
                    _ => {
                        out.rows.unexplained += 1;
                        "unexplained"
                    }
                },
            }
        };
        // The late-claim bar: every client-fired shot with no verdict, by its claim's fate.
        if shot.outcome == ShotOutcome::NoVerdict
            && !matches!(row, "phantom" | "resim_first" | "resim_first_unexplained")
        {
            let b = &mut out.late_claims;
            match fate {
                ClaimFate::LateOnly => match late_arrival.get(&shot.tick) {
                    Some(&at) if at > shot.tick.saturating_add(h) => {
                        b.claim_expired_by_delay += 1;
                    }
                    _ => b.unheard_claim_within_h += 1,
                },
                ClaimFate::DroppedRedundancy => b.claim_past_three += 1,
                ClaimFate::NeverReceived => match ix.late.get(&shot.tick) {
                    Some(&(place, false)) if usize::from(place) >= CLAIM_REDUNDANCY => {
                        b.claim_past_three += 1;
                    }
                    _ => b.claim_never_received += 1,
                },
                ClaimFate::InTime | ClaimFate::Mismatch(..) => b.unheard_claim_within_h += 1,
            }
        }
        if matches!(row, "fired_late" | "fired_synthesized_no_claim") {
            let client_hit = predicted_hits.contains(&(shot.tick, claim_key(0, shot.seq as u8)));
            let a = &mut out.stale_aim;
            match (server_seq.and_then(|q| server_hit.get(&q)), client_hit) {
                (Some(true), true) => a.both_hit += 1,
                (Some(true), false) => a.server_hit_client_missed += 1,
                (Some(false), true) => a.server_missed_client_hit += 1,
                (Some(false), false) => a.both_missed += 1,
                (None, _) => a.unknown += 1,
            }
        }
        // The synthesised or late frame beside it: its own tick, the server's fire tick, else
        // the nearest within the window.
        let beside = [Some(shot.tick), fired]
            .into_iter()
            .flatten()
            .find(|t| ix.synthesized.contains(t) || ix.late.contains_key(t))
            .map(|t| (t, t.abs_diff(shot.tick)))
            .or_else(|| ix.nearest_synthesized(shot.tick, window));
        let cause = beside.map(|(t, _)| ix.cause(t));
        if let (Some(c), Some((_, d))) = (cause, beside) {
            if d <= NEAR_TICKS {
                out.near_shots.add(c);
            } else {
                out.far_shots.add(c);
            }
        }
        if let (Some(c), Some((_, d))) = (cause, beside) {
            *distance.entry((c.name(), d)).or_default() += 1;
        }
        if out.listed.len() < MAX_LISTED {
            out.listed.push(ShotPath {
                client: client_index,
                seq: shot.seq,
                tick: shot.tick,
                server_tick: fired,
                frame: fired.map_or("none", |f| ix.frame(f)),
                claim: fate.name(),
                mismatch: match fate {
                    ClaimFate::Mismatch(a, b) => Some((a, b)),
                    _ => None,
                },
                row,
                cause: cause.map(Cause::name),
                distance: beside.map(|(_, d)| d),
                context: ix.context(shot.tick, server, client, shots),
            });
        }
    }
    out.fire_delta = delta.into_iter().collect();
    out.distance = distance.into_iter().map(|((c, d), n)| (c, d, n)).collect();
    // Loss runs, from the server's gaps less what the client never sent or that came later.
    let mut runs: BTreeMap<u64, u64> = BTreeMap::new();
    let mut pairs = 0u64;
    let mut it = ix.missing.iter().peekable();
    while let Some(&start) = it.next() {
        let mut len = 1;
        while it.peek().is_some_and(|&&n| n == start + len) {
            it.next();
            len += 1;
        }
        *runs.entry(len).or_default() += 1;
        out.lost_messages += len;
        pairs += len - 1;
    }
    out.loss_runs = runs.into_iter().collect();
    // E with k = 1: shots fired times the measured chance that a message and the next are both
    // dropped, from the conditioner's own drop log where there is one.
    let fired_shots = server.fires.len() as f64;
    let q2 = match &ix.dropped {
        Some(d) => {
            out.e_source = "conditioner";
            let both = d.iter().filter(|&&t| d.contains(&(t + 1))).count();
            if client.messages > 0 {
                both as f64 / client.messages as f64
            } else {
                0.0
            }
        }
        None => {
            out.e_source = "gaps";
            if server.messages + out.lost_messages > 0 {
                pairs as f64 / (server.messages + out.lost_messages) as f64
            } else {
                0.0
            }
        }
    };
    out.burst_expected = fired_shots * q2;
    out.burst_bound = burst_bound(out.burst_expected);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_verify_scenes::soak::shot_log::late_code;

    #[test]
    fn the_unfired_bar_takes_phantoms_and_the_remainder_but_not_a_claim_in_time() {
        let mut p = ShotPaths {
            shots: 100,
            heard: 96,
            ..ShotPaths::default()
        };
        p.rows.phantom = 2;
        p.late_claims.claim_never_received = 1;
        p.late_claims.claim_expired_by_delay = 1;
        p.late_claims.h = 16;
        assert_eq!(p.late_claim_failure(4, false), None);
        // At 0% loss on loopback nothing may stay unheard.
        assert!(p.late_claim_failure(4, true).is_some());
        // The soak's count and the paths disagree.
        assert!(p.late_claim_failure(5, false).is_some());
        // A shot whose claim reached the server within h and got no verdict.
        p.late_claims.claim_expired_by_delay = 0;
        p.late_claims.unheard_claim_within_h = 1;
        let why = p.late_claim_failure(4, false).unwrap();
        assert!(why.contains("within h = 16"), "{why}");
        // A shot in no class.
        p.late_claims.unheard_claim_within_h = 0;
        assert!(p.late_claim_failure(4, false).is_some());
    }

    fn shot(seq: u32, tick: u64, outcome: ShotOutcome) -> ClientShot {
        ClientShot { seq, tick, outcome }
    }

    fn client(unsent: &[u64], claims: &[(u64, u32)]) -> ClientSendLog {
        ClientSendLog {
            messages: 1000,
            unsent: unsent.to_vec(),
            claims_sent: claims.to_vec(),
            ..ClientSendLog::default()
        }
    }

    /// A client whose conditioner drop log names `dropped`.
    fn logged(dropped: &[u64], claims: &[(u64, u32)]) -> ClientSendLog {
        ClientSendLog {
            drop_log: true,
            dropped: dropped.to_vec(),
            ..client(&[], claims)
        }
    }

    fn one(shots: &[ClientShot], server: &ServerShotLog, client: &ClientSendLog) -> ShotPaths {
        grade(0, shots, server, client, 120, None)
    }

    #[test]
    fn a_shot_heard_in_time_has_its_claim_in_time() {
        let server = ServerShotLog {
            fires: vec![(5, 100)],
            claims: vec![(100, claim_key(0, 5))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(5, 100, ShotOutcome::Heard)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
        );
        assert_eq!((g.heard, g.claims.in_time, g.rows.total()), (1, 1, 0));
        assert_eq!(g.fire_delta, vec![(0, 1)]);
    }

    #[test]
    fn a_single_dropped_message_recovered_late_fires_on_a_synthesised_frame_with_no_claim() {
        // Message 100 dropped by the conditioner, its frame arrived late at place 1 with its
        // claim: one interval late.
        let server = ServerShotLog {
            fires: vec![(5, 100)],
            synthesized: vec![100],
            late: vec![(100, late_code(1, true))],
            gaps: vec![(100, 100)],
            messages: 999,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &logged(&[100], &[(100, claim_key(0, 5))]),
        );
        assert_eq!(g.rows.fired_synthesized_no_claim, 1);
        assert_eq!(g.claims.late_only, 1);
        assert_eq!(g.synthesized.one_interval_late, 1);
        assert_eq!(g.late.one_interval_late, 1);
        assert_eq!(g.near_shots.one_interval_late, 1);
        assert_eq!(g.listed[0].cause, Some("one_interval_late"));
        assert_eq!(g.listed[0].distance, Some(0));
        assert_eq!((g.phantoms, g.lost_messages), (0, 1));
        assert_eq!(g.run_membership, vec![(1, 1, 1)]);
        assert_eq!((g.e_source, g.dropped_messages), ("conditioner", 1));
    }

    #[test]
    fn a_runs_middle_tick_is_two_intervals_late_and_its_last_one_interval_late() {
        // Messages 100 to 102 dropped: frame 100 comes 3 intervals late, 101 two, 102 one. By
        // delay the last tick is one interval late; its run membership says it was a run's end.
        let server = ServerShotLog {
            synthesized: vec![100, 101, 102],
            gaps: vec![(100, 102)],
            messages: 997,
            ..ServerShotLog::default()
        };
        let g = one(&[], &server, &logged(&[100, 101, 102], &[]));
        assert_eq!(
            (
                g.synthesized.two_or_more_intervals_late,
                g.synthesized.one_interval_late
            ),
            (2, 1)
        );
        assert_eq!(g.run_membership, vec![(3, 1, 1), (3, 2, 1), (3, 3, 1)]);
        assert_eq!(g.loss_runs, vec![(3, 1)]);
    }

    #[test]
    fn a_gap_the_conditioner_did_not_drop_is_unaccounted_and_not_in_e() {
        let server = ServerShotLog {
            fires: (0..100).map(|s| (s, 1000 + 12 * u64::from(s))).collect(),
            synthesized: vec![200, 201, 300],
            gaps: vec![(200, 201), (300, 300)],
            messages: 997,
            ..ServerShotLog::default()
        };
        // The drop log has only 300 (and a pair at 500, 501 with no gap seen: E counts it).
        let g = one(&[], &server, &logged(&[300, 500, 501], &[]));
        assert_eq!(g.synthesized.unaccounted_gap, 2);
        assert_eq!(g.synthesized.one_interval_late, 1);
        // E = 100 shots × one pair in 1000 messages.
        assert!(
            (g.burst_expected - 0.1).abs() < 1e-9,
            "{}",
            g.burst_expected
        );
        assert_eq!(g.e_source, "conditioner");
        // Without a drop log the gaps are taken as loss, and E comes from them.
        let g = one(&[], &server, &client(&[], &[]));
        assert_eq!(g.synthesized.unaccounted_gap, 0);
        assert_eq!(g.synthesized.two_or_more_intervals_late, 1);
        assert_eq!(g.e_source, "gaps");
    }

    #[test]
    fn a_flooded_message_is_attributed_to_the_ticks_after_the_newest_read() {
        let server = ServerShotLog {
            synthesized: vec![401, 402],
            flooded: vec![(401, 402)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(&[], &server, &client(&[], &[]));
        assert_eq!(g.synthesized.flood_cap, 2);
    }

    #[test]
    fn a_frame_late_in_its_own_message_is_told_by_its_receive_time() {
        // Ticks 100 to 103, each late at place 0, received: before the take's poll; after the
        // poll but before the frame's end; after the end; and 104 sent after a client hitch.
        let late = |t| (t, late_code(0, false));
        let server = ServerShotLog {
            synthesized: vec![100, 101, 102, 104],
            late: vec![late(100), late(101), late(102), late(104)],
            late_io: vec![
                [100, 1_000, 1_100, 1_500],
                [101, 1_200, 1_100, 1_500],
                [102, 1_600, 1_100, 1_500],
                [104, 9_000, 8_000, 8_500],
            ],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let mut c = client(&[], &[]);
        c.hitches = vec![(104, 7_000)];
        let g = grade(0, &[], &server, &c, 120, Some(2_000));
        assert_eq!(
            (
                g.late.in_host_before_take,
                g.late.during_take_frame,
                g.late.margin_drift,
                g.late.client_late
            ),
            (1, 1, 1, 1)
        );
        assert_eq!(g.io_events.len(), 4);
        assert_eq!(
            (g.io_events[0].after_poll_us, g.io_events[0].after_end_us),
            (-100, Some(-500))
        );
        // On loopback (no frame end), after the poll is a late delivery.
        let mut lo = server.clone();
        lo.late_io = vec![[101, 1_200, 1_100, 0]];
        lo.synthesized = vec![101];
        lo.late = vec![late(101)];
        let g = one(&[], &lo, &client(&[], &[]));
        assert_eq!(g.late.margin_drift, 1);
    }

    #[test]
    fn a_run_start_on_a_synthesised_frame_fires_a_tick_late() {
        // Frame 100 (the press, with the claim) late; the server fires at 101 with no claim.
        let server = ServerShotLog {
            fires: vec![(5, 101)],
            synthesized: vec![100],
            late: vec![(100, late_code(0, true))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
        );
        assert_eq!(g.rows.fired_late, 1);
        assert_eq!(g.claims.late_only, 1);
        assert_eq!(g.near_shots.margin_drift, 1);
        assert_eq!(g.fire_delta, vec![(1, 1)]);
    }

    #[test]
    fn a_dropped_message_is_told_from_a_client_hitch() {
        let server = ServerShotLog {
            synthesized: vec![100, 200, 300],
            gaps: vec![(100, 102), (200, 200), (300, 300)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(&[], &server, &client(&[300], &[]));
        assert_eq!(
            (
                g.synthesized.two_or_more_intervals_late,
                g.synthesized.one_interval_late,
                g.synthesized.client_late
            ),
            (1, 1, 1)
        );
        assert_eq!(g.loss_runs, vec![(1, 1), (3, 1)]);
        assert_eq!(g.lost_messages, 4);
    }

    #[test]
    fn a_claim_too_deep_in_its_message_is_dropped_while_the_frame_is_real() {
        let server = ServerShotLog {
            fires: vec![(5, 100)],
            deep: vec![(100, 3)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
        );
        assert_eq!(g.rows.fired_real_no_claim, 1);
        assert_eq!(g.claims.dropped_redundancy, 1);
    }

    /// NETC-44 (H4, H11): a shot the ledger flagged first fired in re-simulation, within h
    /// after a correction of the weapon, is `resim_first`, outside the late-claim bar; with no
    /// correction before it, it is unexplained and fails the bar.
    #[test]
    fn a_resim_first_shot_stands_apart_only_after_a_correction() {
        let server = ServerShotLog {
            fires: vec![(5, 100), (6, 112)],
            claims: vec![(100, claim_key(0, 5))],
            messages: 1000,
            late_claim_ticks: 16,
            ..ServerShotLog::default()
        };
        let mut c = client(&[], &[(100, claim_key(0, 5))]);
        c.resim_first = vec![(112, 6)];
        let shots = [
            shot(5, 100, ShotOutcome::Heard),
            shot(6, 112, ShotOutcome::NoVerdict),
        ];
        c.corrections = vec![105];
        let g = one(&shots, &server, &c);
        assert_eq!((g.resim_first, g.rows.resim_first), (1, 1));
        assert_eq!((g.rows.unexplained, g.rows.total()), (0, 1));
        assert_eq!(g.listed[0].row, "resim_first");
        assert_eq!(
            g.late_claims.claim_never_received, 0,
            "outside the late-claim bar"
        );
        assert_eq!(g.late_claim_failure(1, false), None);
        assert!(
            g.late_claim_failure(1, true).is_some(),
            "0 on loopback at 0%"
        );
        // The correction too long before, or after the shot: unexplained.
        for at in [90, 112, 120] {
            c.corrections = vec![at];
            let g = one(&shots, &server, &c);
            assert_eq!((g.rows.resim_first, g.rows.unexplained), (0, 1), "{at}");
            assert_eq!(g.resim_first_unexplained, 1);
            let why = g.late_claim_failure(1, false).unwrap();
            assert!(why.contains("no correction"), "{why}");
        }
    }

    /// H11: a shot first fired on a first prediction whose claim names another number is a
    /// mismatch with its cause, never `resim_first`, which is read only from the ledger's flag.
    #[test]
    fn a_first_time_mismatched_shot_is_a_mismatch_not_resim_first() {
        let server = ServerShotLog {
            fires: vec![(22, 500), (23, 516)],
            claims: vec![(500, claim_key(0, 22)), (523, claim_key(0, 23))],
            messages: 1000,
            late_claim_ticks: 16,
            ..ServerShotLog::default()
        };
        let mut c = client(&[], &[(500, claim_key(0, 22)), (523, claim_key(0, 23))]);
        c.corrections = vec![517];
        let g = one(
            &[
                shot(22, 500, ShotOutcome::Heard),
                shot(23, 523, ShotOutcome::NoVerdict),
            ],
            &server,
            &c,
        );
        assert_eq!((g.resim_first, g.rows.resim_first), (0, 0));
        assert_ne!(g.listed[0].row, "resim_first");
        assert_eq!(g.listed[0].row, "fired_late");
        assert_eq!(g.replayed_claims, 0, "claimed once");
    }

    /// H9: a claim of a number the client claimed on an earlier tick, which the server fired
    /// before it, is a replay; a corrected misprediction's second claim, on the server's own
    /// fire tick, is not.
    #[test]
    fn a_replayed_claim_is_counted_and_a_corrected_one_is_not() {
        let server = ServerShotLog {
            fires: vec![(5, 100), (6, 130)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let c = client(
            &[],
            &[
                (100, claim_key(0, 5)),
                (104, claim_key(0, 5)),
                (120, claim_key(0, 6)),
                (130, claim_key(0, 6)),
                (131, claim_key(1, 5)),
            ],
        );
        let g = one(&[], &server, &c);
        assert_eq!(g.replayed_claims, 1);
        let mut p = g.clone();
        p.shots = 0;
        let why = p.late_claim_failure(0, false).unwrap();
        assert!(why.contains("earlier tick"), "{why}");
    }

    #[test]
    fn a_server_shot_the_client_never_claimed_is_a_phantom_and_offsets_the_next_claim() {
        // A lost release on a shot tick: the server fires seq 9 at 400 on a synthesised frame,
        // where the client predicted no shot. The client's own next shot is its seq 9 at 412,
        // claimed as 9, but the server's shot there is its seq 10: a mismatch, both numbers kept.
        let server = ServerShotLog {
            fires: vec![(8, 388), (9, 400), (10, 412)],
            synthesized: vec![400],
            claims: vec![(388, claim_key(0, 8)), (412, claim_key(0, 9))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let mut c = client(&[], &[(388, claim_key(0, 8)), (412, claim_key(0, 9))]);
        c.releases = vec![400];
        let g = one(
            &[
                shot(8, 388, ShotOutcome::Heard),
                shot(9, 412, ShotOutcome::NoVerdict),
            ],
            &server,
            &c,
        );
        assert_eq!((g.phantoms, g.phantoms_confirmed), (1, 1));
        assert_eq!(g.rows.fired_mismatched_claim, 1);
        assert_eq!(g.claims.mismatch, 1);
        assert_eq!(g.listed[0].mismatch, Some((9, 10)));
    }

    #[test]
    fn an_adopted_phantom_lands_in_the_phantom_row() {
        // The client adopts the server's seq 9 (fired at 400 on a synthesised frame, where it
        // predicted none) and counts it as a shot of its own at 401.
        let server = ServerShotLog {
            fires: vec![(9, 400)],
            synthesized: vec![400],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(9, 401, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(388, claim_key(0, 8))]),
        );
        assert_eq!(
            (g.phantoms, g.rows.phantom, g.phantoms_confirmed),
            (1, 1, 0)
        );
    }

    #[test]
    fn every_row_is_reached() {
        // One shot for each row: never fired (100), fired late (200 → 203), fired on a
        // synthesised frame (300), on a real frame past the newest three (400), with another
        // shot's claim (500), a verdict after the give-up (600), and a real frame with its
        // claim in time yet no verdict (700, unexplained).
        let server = ServerShotLog {
            fires: vec![(2, 203), (3, 300), (4, 400), (9, 500), (6, 600), (7, 700)],
            synthesized: vec![300],
            deep: vec![(400, 3)],
            claims: vec![(500, claim_key(0, 5)), (700, claim_key(0, 7))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let shots = [
            shot(1, 100, ShotOutcome::NoVerdict),
            shot(2, 200, ShotOutcome::NoVerdict),
            shot(3, 300, ShotOutcome::NoVerdict),
            shot(4, 400, ShotOutcome::NoVerdict),
            shot(5, 500, ShotOutcome::NoVerdict),
            shot(6, 600, ShotOutcome::VerdictLate),
            shot(7, 700, ShotOutcome::NoVerdict),
        ];
        let c = client(&[], &[(300, claim_key(0, 3)), (500, claim_key(0, 5))]);
        let g = one(&shots, &server, &c);
        let r = g.rows;
        assert_eq!(
            [
                r.never_fired,
                r.fired_late,
                r.fired_synthesized_no_claim,
                r.fired_real_no_claim,
                r.fired_mismatched_claim,
                r.verdict_late,
                r.unexplained,
            ],
            [1; 7],
            "{r:?}"
        );
        let rows: Vec<&str> = g.listed.iter().map(|p| p.row).collect();
        assert_eq!(
            rows,
            [
                "never_fired",
                "fired_late",
                "fired_synthesized_no_claim",
                "fired_real_no_claim",
                "fired_mismatched_claim",
                "verdict_late",
                "unexplained"
            ]
        );
        assert_eq!(r.total(), 7);
    }

    #[test]
    fn a_cause_further_than_one_tick_is_reported_by_distance_only() {
        let server = ServerShotLog {
            synthesized: vec![110],
            gaps: vec![(110, 110)],
            messages: 999,
            ..ServerShotLog::default()
        };
        let g = one(
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &logged(&[110], &[]),
        );
        assert_eq!(g.near_shots.total(), 0);
        assert_eq!(g.far_shots.one_interval_late, 1);
        assert_eq!(g.distance, vec![("one_interval_late", 10, 1)]);
    }

    #[test]
    fn stale_aim_is_reported_for_shots_fired_on_a_synthesised_frame_or_late() {
        let server = ServerShotLog {
            fires: vec![(2, 203), (3, 300), (9, 400)],
            synthesized: vec![300, 400],
            unclaimed: vec![(2, 1), (3, 0), (9, 1)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let mut c = client(&[], &[(200, claim_key(0, 2)), (300, claim_key(0, 3))]);
        c.predicted_hits = vec![(300, claim_key(0, 3))];
        let g = one(
            &[
                shot(2, 200, ShotOutcome::NoVerdict),
                shot(3, 300, ShotOutcome::NoVerdict),
            ],
            &server,
            &c,
        );
        let a = g.stale_aim;
        assert_eq!(
            (a.server_hit_client_missed, a.server_missed_client_hit),
            (1, 1)
        );
        assert_eq!((a.phantom_hit, a.phantom_missed, a.unknown), (1, 0, 0));
    }

    #[test]
    fn the_burst_bound_is_e_plus_three_root_e_plus_one() {
        assert_eq!(burst_bound(0.0), 1);
        assert_eq!(burst_bound(2.69), 8);
        assert_eq!(burst_bound(9.0), 19);
    }
}
