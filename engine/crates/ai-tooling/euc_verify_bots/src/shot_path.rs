//! Grades each shot's full path (NETC-25 PR 1, reported; the delegated review's C2 to C4): the
//! predicted tick, the server's fire tick, the frame the server ran there, the claim's fate,
//! and, for every synthesised or late frame, its cause, sorted from the server's arrivals and
//! the client's send record rather than the buffer's own counters.
//!
//! Cause classes (C3):
//! - `single_loss` (i): the frame's own message was lost, one datagram, and redundancy brought
//!   the frame a send interval later, too late;
//! - `burst` (ii): two or more consecutive messages lost;
//! - `client_late` (iii): the client never sent the tick as a message's newest frame (it ran two
//!   ticks or more between sends);
//! - `margin_drift` (iv): nothing lost, the frame's own message arrived after its take;
//! - `flood_cap` (v): a message was discarded by the per-tick message cap before the take;
//! - `unknown`: none of these. Class (vi), out of window, is a synthesised tick no listed shot
//!   is near: the totals count every one, the shot rows only those beside a shot.

use std::collections::{BTreeMap, BTreeSet};

use euc_verify_scenes::soak::shot_log::{claim_key, ClientSendLog, ServerShotLog};
use serde::Serialize;

/// Shot paths listed in a report, at most.
pub const MAX_LISTED: usize = 64;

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
    pub single_loss: u64,
    pub burst: u64,
    pub client_late: u64,
    pub margin_drift: u64,
    pub flood_cap: u64,
    pub unknown: u64,
}

impl CauseCounts {
    fn add(&mut self, cause: Cause) {
        *match cause {
            Cause::SingleLoss => &mut self.single_loss,
            Cause::Burst => &mut self.burst,
            Cause::ClientLate => &mut self.client_late,
            Cause::MarginDrift => &mut self.margin_drift,
            Cause::FloodCap => &mut self.flood_cap,
            Cause::Unknown => &mut self.unknown,
        } += 1;
    }

    pub fn total(&self) -> u64 {
        self.single_loss
            + self.burst
            + self.client_late
            + self.margin_drift
            + self.flood_cap
            + self.unknown
    }

    pub fn merge(&mut self, o: &Self) {
        self.single_loss += o.single_loss;
        self.burst += o.burst;
        self.client_late += o.client_late;
        self.margin_drift += o.margin_drift;
        self.flood_cap += o.flood_cap;
        self.unknown += o.unknown;
    }
}

/// A synthesised or late frame's cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    SingleLoss,
    Burst,
    ClientLate,
    MarginDrift,
    FloodCap,
    Unknown,
}

impl Cause {
    pub fn name(self) -> &'static str {
        match self {
            Cause::SingleLoss => "single_loss",
            Cause::Burst => "burst",
            Cause::ClientLate => "client_late",
            Cause::MarginDrift => "margin_drift",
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
    /// The server's fire tick less the predicted tick, over every shot the server fired:
    /// (difference, shots).
    pub fire_delta: Vec<(i64, u64)>,
    /// Every synthesised tick, by cause.
    pub synthesized: CauseCounts,
    /// Every late frame (one late-bump increment each), by cause. Redundancy covering a loss
    /// in time never makes a late frame; one here with no loss is `margin_drift`.
    pub late: CauseCounts,
    /// The causes beside shots without a verdict heard in time, and their distances:
    /// (cause, distance, shots).
    pub near_shots: CauseCounts,
    pub distance: Vec<(&'static str, u64, u64)>,
    /// Runs of consecutive lost messages: (length, runs), and the total lost.
    pub loss_runs: Vec<(u64, u64)>,
    pub lost_messages: u64,
    /// The conditioner's own upstream drop count, to check the gaps against.
    pub up_lost: Option<u64>,
    /// Expected shots lost to a burst of two at the measured run lengths (C11's E with k = 1),
    /// and the bound `E + 3√E + 1`.
    pub burst_expected: f64,
    pub burst_bound: u64,
    pub listed: Vec<ShotPath>,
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
        merge_hist(&mut self.fire_delta, &o.fire_delta);
        self.synthesized.merge(&o.synthesized);
        self.late.merge(&o.late);
        self.near_shots.merge(&o.near_shots);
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
        let n = |x: &CauseCounts| {
            format!(
                "single loss {}, burst {}, client late {}, margin drift {}, flood cap {}, unknown {}",
                x.single_loss, x.burst, x.client_late, x.margin_drift, x.flood_cap, x.unknown
            )
        };
        format!(
            "  shot paths (NETC-25, reported): {} shots, {} heard in time; never fired {}, fired late {}, fired on a synthesised frame {}, fired on a real frame with no claim {}, mismatched claim {}, verdict late {}, phantom {}, unexplained {}; claims in time {}, late only {}, dropped past the newest three {}, never received {}, mismatched {}; server phantoms {}; fire tick less predicted {:?}\n  \
             input causes (NETC-25): synthesised ticks: {}; late frames (late-bump steps): {}; beside unheard shots: {}; distances {:?}; lost messages {} in runs {:?} (conditioner's upstream drops {:?}); burst E {:.2}, bound {}\n",
            self.shots,
            self.heard,
            r.never_fired,
            r.fired_late,
            r.fired_synthesized_no_claim,
            r.fired_real_no_claim,
            r.fired_mismatched_claim,
            r.verdict_late,
            r.phantom,
            r.unexplained,
            c.in_time,
            c.late_only,
            c.dropped_redundancy,
            c.never_received,
            c.mismatch,
            self.phantoms,
            self.fire_delta,
            n(&self.synthesized),
            n(&self.late),
            n(&self.near_shots),
            self.distance,
            self.lost_messages,
            self.loss_runs,
            self.up_lost,
            self.burst_expected,
            self.burst_bound,
        )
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
}

impl Index {
    fn new(server: &ServerShotLog, client: &ClientSendLog) -> Self {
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
            flooded: server.flooded.iter().copied().collect(),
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
            let run = (t..).take_while(|x| self.missing.contains(x)).count();
            return if run >= 2 {
                Cause::Burst
            } else {
                Cause::SingleLoss
            };
        }
        if self.late.get(&t).is_some_and(|&(place, _)| place == 0) || self.reordered.contains(&t) {
            return Cause::MarginDrift;
        }
        Cause::Unknown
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
/// (the soak's give-up).
pub fn grade(
    client_index: usize,
    shots: &[ClientShot],
    server: &ServerShotLog,
    client: &ClientSendLog,
    window: u64,
) -> ShotPaths {
    let ix = Index::new(server, client);
    let mut out = ShotPaths {
        up_lost: client.up_lost,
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
    for &t in &server.synthesized {
        out.synthesized.add(ix.cause(t));
    }
    for &(t, _) in &server.late {
        out.late.add(ix.cause(t));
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
        // The synthesised or late frame beside it: its own tick, the server's fire tick, else
        // the nearest within the window.
        let beside = [Some(shot.tick), fired]
            .into_iter()
            .flatten()
            .find(|t| ix.synthesized.contains(t) || ix.late.contains_key(t))
            .map(|t| (t, t.abs_diff(shot.tick)))
            .or_else(|| ix.nearest_synthesized(shot.tick, window));
        let cause = beside.map(|(t, _)| ix.cause(t));
        if let Some(c) = cause {
            out.near_shots.add(c);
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
    // E with k = 1: shots fired times the measured chance that a tick and the next are both lost.
    let fired_shots = server.fires.len() as f64;
    let q2 = if server.messages + out.lost_messages > 0 {
        pairs as f64 / (server.messages + out.lost_messages) as f64
    } else {
        0.0
    };
    out.burst_expected = fired_shots * q2;
    out.burst_bound = burst_bound(out.burst_expected);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(seq: u32, tick: u64, outcome: ShotOutcome) -> ClientShot {
        ClientShot { seq, tick, outcome }
    }

    fn client(unsent: &[u64], claims: &[(u64, u32)]) -> ClientSendLog {
        ClientSendLog {
            messages: 1000,
            unsent: unsent.to_vec(),
            claims_sent: claims.to_vec(),
            up_lost: None,
        }
    }

    #[test]
    fn a_shot_heard_in_time_has_its_claim_in_time() {
        let server = ServerShotLog {
            fires: vec![(5, 100)],
            claims: vec![(100, claim_key(0, 5))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = grade(
            0,
            &[shot(5, 100, ShotOutcome::Heard)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
            120,
        );
        assert_eq!((g.heard, g.claims.in_time, g.rows.total()), (1, 1, 0));
        assert_eq!(g.fire_delta, vec![(0, 1)]);
    }

    #[test]
    fn a_single_lost_message_recovered_late_fires_on_a_synthesised_frame_with_no_claim() {
        // Message 100 lost (a gap of one), its frame arrived late at place 1 with its claim.
        let server = ServerShotLog {
            fires: vec![(5, 100)],
            synthesized: vec![100],
            late: vec![(100, euc_verify_scenes::soak::shot_log::late_code(1, true))],
            gaps: vec![(100, 100)],
            messages: 999,
            ..ServerShotLog::default()
        };
        let g = grade(
            0,
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
            120,
        );
        assert_eq!(g.rows.fired_synthesized_no_claim, 1);
        assert_eq!(g.claims.late_only, 1);
        assert_eq!(g.synthesized.single_loss, 1);
        assert_eq!(g.late.single_loss, 1);
        assert_eq!(g.listed[0].cause, Some("single_loss"));
        assert_eq!(g.listed[0].distance, Some(0));
        assert_eq!((g.phantoms, g.lost_messages), (0, 1));
    }

    #[test]
    fn a_run_start_on_a_synthesised_frame_fires_a_tick_late() {
        // Frame 100 (the press, with the claim) late; the server fires at 101 with no claim.
        let server = ServerShotLog {
            fires: vec![(5, 101)],
            synthesized: vec![100],
            late: vec![(100, euc_verify_scenes::soak::shot_log::late_code(0, true))],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = grade(
            0,
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
            120,
        );
        assert_eq!(g.rows.fired_late, 1);
        assert_eq!(g.claims.late_only, 1);
        assert_eq!(g.near_shots.margin_drift, 1);
        assert_eq!(g.fire_delta, vec![(1, 1)]);
    }

    #[test]
    fn a_burst_is_told_from_a_single_loss_and_from_a_client_hitch() {
        let server = ServerShotLog {
            synthesized: vec![100, 200, 300],
            gaps: vec![(100, 102), (200, 200), (300, 300)],
            messages: 1000,
            ..ServerShotLog::default()
        };
        let g = grade(0, &[], &server, &client(&[300], &[]), 120);
        assert_eq!(
            (
                g.synthesized.burst,
                g.synthesized.single_loss,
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
        let g = grade(
            0,
            &[shot(5, 100, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(100, claim_key(0, 5))]),
            120,
        );
        assert_eq!(g.rows.fired_real_no_claim, 1);
        assert_eq!(g.claims.dropped_redundancy, 1);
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
        let g = grade(
            0,
            &[
                shot(8, 388, ShotOutcome::Heard),
                shot(9, 412, ShotOutcome::NoVerdict),
            ],
            &server,
            &client(&[], &[(388, claim_key(0, 8)), (412, claim_key(0, 9))]),
            120,
        );
        assert_eq!(g.phantoms, 1);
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
        let g = grade(
            0,
            &[shot(9, 401, ShotOutcome::NoVerdict)],
            &server,
            &client(&[], &[(388, claim_key(0, 8))]),
            120,
        );
        assert_eq!((g.phantoms, g.rows.phantom), (1, 1));
    }

    #[test]
    fn the_burst_bound_is_e_plus_three_root_e_plus_one() {
        assert_eq!(burst_bound(0.0), 1);
        assert_eq!(burst_bound(2.69), 8);
        assert_eq!(burst_bound(9.0), 19);
    }
}
