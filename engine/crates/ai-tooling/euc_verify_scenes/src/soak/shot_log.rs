//! Each shot's path through the input pipeline, as both sides saw it (NETC-25 PR 1, reported).
//!
//! The server side ([`ServerShotRecorder`]) keeps, per client: every shot the server fired on the
//! client's slot-0 weapon with its tick, every hit claim it took with a frame, the ticks it ran
//! on a synthesised frame, the real frames whose first copy came too deep in its message to
//! carry claims, every late frame, and the gaps in the newest-frame ticks of the input messages
//! that arrived, with the receive and take times of each frame that came after its take. The
//! client side ([`ClientSendRecorder`]) keeps the ticks it never sent as a message's newest
//! frame, the claims each message carried, the messages its conditioner dropped (its own drop
//! count, read after each tick's flush), the send times around a client hitch and the ticks it let
//! go of fire. `euc_verify_bots::shot_path` grades the two.
//!
//! Both are graded from the server's own weapon record and arrivals, never from the soak's
//! verdict count alone. Every list is capped at [`MAX_ROWS`].

use std::collections::{BTreeSet, VecDeque};

use euc_ecs::{Entity, World};
use euc_gameplay_net::{NetWeapon, NetWeaponBinding, NetWeaponOf, PredictedEffects};
use euc_netcode::{
    HitResolved, InputTraceEvent, LagCompensator, NetcodeClient, SentInput, ServerInputs,
    UnclaimedShot, CLAIM_REDUNDANCY,
};
use euc_transport::{ConnectionId, LinkStats};

use super::records::MAX_ROWS;
use crate::wire::wire_struct;

fn push_capped<T>(rows: &mut Vec<T>, row: T) {
    if rows.len() < MAX_ROWS {
        rows.push(row);
    }
}

/// A claim's key in the logs: `slot << 8 | shot`, where `shot` is the low byte of the shot's
/// sequence number, as the wire carries it.
pub fn claim_key(slot: u8, shot: u8) -> u32 {
    u32::from(slot) << 8 | u32::from(shot)
}

/// A late frame's code in [`ServerShotLog::late`]: its place in its message, and 256 when it
/// carried claims.
pub fn late_code(place: u8, claims: bool) -> u32 {
    u32::from(place) | if claims { 256 } else { 0 }
}

wire_struct! {
    /// The server's record of one client's input and shots (NETC-25).
    pub struct ServerShotLog {
        /// Each shot fired on the client's slot-0 weapon: (shot sequence, server tick).
        pub fires: Vec<(u32, u64)>,
        /// Each claim taken with a frame: (server tick, [`claim_key`]).
        pub claims: Vec<(u64, u32)>,
        /// Ticks run on a synthesised frame.
        pub synthesized: Vec<u64>,
        /// Real frames whose first kept copy sat at place `CLAIM_REDUNDANCY` or deeper in its
        /// message, so it carried no claims: (tick, place).
        pub deep: Vec<(u64, u32)>,
        /// Frames counted late: (tick, [`late_code`]).
        pub late: Vec<(u64, u32)>,
        /// Newest-frame ticks no message brought before a newer one: (first, last), inclusive.
        pub gaps: Vec<(u64, u64)>,
        /// Newest-frame ticks whose message arrived after a newer one.
        pub reordered: Vec<u64>,
        /// Frames a message discarded by the per-tick message cap is taken to have carried, by
        /// arrival: the `k` flooded messages after the newest message read so far carried the `k`
        /// ticks after it. (first, last), inclusive.
        pub flooded: Vec<(u64, u64)>,
        /// Each frame that came after its take in its own message (place 0):
        /// [tick, receive time, the poll time of its take's frame, that frame's end], in
        /// microseconds on the server's endpoint clock; the end is 0 where it was not measured.
        pub late_io: Vec<[u64; 4]>,
        /// Messages accepted.
        pub messages: u64,
        /// Frames first kept from a message whose newest frame is newer (the buffer's own count,
        /// at the end). Not a loss measure: a send of two new ticks counts its older one.
        pub recovered: u64,
        /// Frames ahead of the buffer's window, over the window (the buffer's count).
        pub dropped_out_of_window: u64,
        /// Each of the client's slot-0 shots the server traced with no claim: (shot sequence,
        /// 1 when the server's own trace hit a replicated target, else 0).
        pub unclaimed: Vec<(u32, u32)>,
        /// Late frames that carried claims (NETC-25 PR 2): (tick, the server tick whose take
        /// handed the claims over).
        pub late_claim_arrivals: Vec<(u64, u64)>,
        /// Verdicts from late claims on the slot-0 weapon: (shot sequence, ticks from the shot
        /// to the verdict).
        pub late_verdicts: Vec<(u32, u32)>,
        /// The late-claim window `h`, in ticks.
        pub late_claim_ticks: u64,
        /// The server's late-claim classes for the client over the run (the review's Q1, step 4):
        /// matched, agreed, fire_rate, expired, unmatched, duplicate, overflow
        /// (`euc_netcode::LateClaimCounts`).
        pub late_claim_counts: Vec<u64>,
        /// The arrival margin's 5th percentile and median in ticks, and the buffer's target,
        /// jitter and late bump at the end.
        pub margin_p5_ticks: f32,
        pub margin_p50_ticks: f32,
        /// The buffer's target over every take in the window: its median and 99th percentile, in
        /// ticks (P2-8).
        pub target_p50_ticks: f32,
        pub target_p99_ticks: f32,
        /// P2-23: the target's largest value in each second of the first 60 after this client's
        /// first take, its 99th percentile over the takes after those 60 s (the steady state),
        /// and its takes at the 3-tick clamp: all of them, and the longest run.
        pub target_first_seconds: Vec<f32>,
        pub target_steady_p99_ticks: f32,
        pub target_clamp_takes: u64,
        pub target_clamp_longest_ticks: u64,
        pub target_ticks: f32,
        pub jitter_ticks: f32,
        pub late_bump_ticks: f32,
    }
}

wire_struct! {
    /// A client's record of the input messages it sent (NETC-25).
    pub struct ClientSendLog {
        /// Messages sent.
        pub messages: u64,
        /// Ticks never sent as a message's newest frame: the client ran two ticks or more
        /// between sends (a hitch), so their frames went out only behind a newer one.
        pub unsent: Vec<u64>,
        /// Each claim sent, once, with the tick of the frame it rode: (tick, [`claim_key`]).
        pub claims_sent: Vec<(u64, u32)>,
        /// The client's upstream datagrams the conditioner dropped, where it counts them.
        pub up_lost: Option<u64>,
        /// Whether the conditioner's drop count was read after every tick, so `dropped` and
        /// `maybe_dropped` are complete.
        pub drop_log: bool,
        /// Newest ticks of messages whose tick's flush the conditioner dropped whole.
        pub dropped: Vec<u64>,
        /// Newest ticks of messages sent in a tick whose flush lost some datagrams but not all,
        /// or that sent more than one message: which one it dropped is not known.
        pub maybe_dropped: Vec<u64>,
        /// (newest tick, wall send time in microseconds) of each message sent after a wall gap of
        /// [`HITCH_US`] or more since the one before, and of the [`HITCH_FOLLOW`] after it.
        pub hitches: Vec<(u64, u64)>,
        /// Newest ticks of messages that let go of fire, held in the message before.
        pub releases: Vec<u64>,
        /// Each claim sent whose trace hit a replicated target (the client predicted a hit):
        /// (tick, [`claim_key`]).
        pub predicted_hits: Vec<(u64, u32)>,
        /// NETC-44 (H4): the slot-0 shots first fired in a re-simulation that the server's state
        /// confirmed, from the ledger's flag: (tick, shot number). They get no claim.
        pub resim_first: Vec<(u64, u32)>,
        /// The ticks of the slot-0 weapon's server states that did not match the prediction (a
        /// correction or a snap), which a `resim_first` shot must follow.
        pub corrections: Vec<u64>,
        /// First-time claims the ledger held back as replays of a number already fired (H9).
        pub claims_suppressed: u64,
    }
}

/// A wall gap between two sends that the send record keeps the times around (a client hitch).
pub const HITCH_US: u64 = 25_000;
/// Sends kept after a hitch's first.
pub const HITCH_FOLLOW: u32 = 8;
/// The soaks' server tick rate, and the warm-up P2-23 reports the target over, in seconds.
const TICKS_PER_SECOND: u64 = 60;
const WARM_UP_SECONDS: usize = 60;
/// The input buffer's largest target, in ticks (`buffer.rs`'s clamp).
const TARGET_CLAMP_TICKS: f32 = 3.0;

/// Takes whose times the server side remembers, for frames that come after them.
const TAKE_TIMES: usize = 128;

#[derive(Default)]
struct ServerClientState {
    weapon: Option<Entity>,
    seq: Option<u32>,
    newest: Option<u64>,
    margins: Vec<f32>,
    targets: Vec<f32>,
    steady_targets: Vec<f32>,
    first_take: Option<u64>,
    clamp_run: u64,
    out_of_window0: Option<u64>,
    log: ServerShotLog,
}

/// The server's side: call [`ServerShotRecorder::begin`] once the session is up, then
/// [`ServerShotRecorder::tick`] after every server tick.
#[derive(Default)]
pub struct ServerShotRecorder {
    clients: Vec<ServerClientState>,
    /// (tick, poll time, frame end) of the newest takes.
    takes: VecDeque<(u64, u64, u64)>,
    unclaimed: Vec<UnclaimedShot>,
    on: bool,
    /// After [`ServerShotRecorder::end`]: only the server's shots are still recorded, for the
    /// clients' shots fired near the window's end; the input counts stop with the window.
    ended: bool,
}

impl ServerShotRecorder {
    pub fn new(clients: usize) -> Self {
        Self {
            clients: (0..clients).map(|_| ServerClientState::default()).collect(),
            takes: VecDeque::new(),
            unclaimed: Vec::new(),
            on: false,
            ended: false,
        }
    }

    /// Turns the server's arrival trace on; the log starts with the next take.
    pub fn begin(&mut self, world: &mut World) {
        if let Some(inputs) = world.resource_mut::<ServerInputs>() {
            inputs.trace_arrivals = true;
        }
        if let Some(lag) = world.resource_mut::<LagCompensator>() {
            lag.set_unclaimed_record(true);
        }
        self.on = true;
    }

    /// Ends the window for the input counts; shots are still recorded.
    pub fn end(&mut self) {
        self.ended = true;
    }

    /// After a server tick: `conns[i]` and `pawns[i]` are client `i`'s connection and pawn.
    /// `end_us` is the tick's frame's end on the endpoint's clock where the caller measures it
    /// (a wall-clock session), else `None`.
    pub fn tick(
        &mut self,
        world: &mut World,
        conns: &[Option<ConnectionId>],
        pawns: &[Entity],
        end_us: Option<u64>,
    ) {
        if !self.on {
            return;
        }
        let (now_tick, poll_us) = world
            .resource::<ServerInputs>()
            .map_or((0, 0), |inputs| (inputs.tick, inputs.poll_us));
        self.unclaimed.clear();
        if let Some(lag) = world.resource_mut::<LagCompensator>() {
            lag.drain_unclaimed(&mut self.unclaimed);
        }
        // Verdicts from late claims (NETC-25 PR 2), kept once per shot.
        let late_verdicts: Vec<HitResolved> = world
            .read_events::<HitResolved>()
            .into_iter()
            .filter(|v| v.late_by_ticks > 0)
            .collect();
        let takes = &self.takes;
        let take_of = |t: u64| takes.iter().find(|&&(k, ..)| k == t).copied();
        for (i, c) in self.clients.iter_mut().enumerate() {
            let (Some(conn), Some(&pawn)) = (conns.get(i).copied().flatten(), pawns.get(i)) else {
                continue;
            };
            if c.weapon.is_none() {
                c.weapon = world
                    .query::<(Entity, &NetWeaponOf)>()
                    .iter(world)
                    .find(|(_, of)| of.pawn == pawn && of.slot == 0)
                    .map(|(e, _)| e);
            }
            let seq = c
                .weapon
                .and_then(|w| world.get::<NetWeapon>(w))
                .map(|w| w.shot_seq);
            let Some(inputs) = world.resource::<ServerInputs>() else {
                continue;
            };
            let tick = inputs.tick;
            let log = &mut c.log;
            for u in self.unclaimed.iter().filter(|u| u.conn == conn) {
                push_capped(&mut log.unclaimed, (u.shot_seq, u32::from(u.server_hit)));
            }
            log.late_claim_ticks = inputs.late_claim_ticks;
            if let Some(l) = world
                .resource::<LagCompensator>()
                .and_then(|lag| lag.connection_stats(conn))
                .map(|s| s.late_claims)
            {
                log.late_claim_counts.clear();
                log.late_claim_counts.extend([
                    l.matched,
                    l.agreed,
                    l.fire_rate,
                    l.expired,
                    l.unmatched,
                    l.duplicate,
                    l.overflow,
                ]);
            }
            for v in late_verdicts
                .iter()
                .filter(|v| v.shooter == conn && Some(v.weapon) == c.weapon)
            {
                if !log.late_verdicts.iter().any(|&(s, _)| s == v.shot_seq) {
                    push_capped(&mut log.late_verdicts, (v.shot_seq, v.late_by_ticks));
                }
            }
            if self.ended {
                record_fires(log, &mut c.seq, seq, tick);
                continue;
            }
            if let Some(timing) = inputs.timing.get(&conn) {
                if !timing.real {
                    push_capped(&mut log.synthesized, tick);
                }
                if let Some(place) = timing.first_index
                    && usize::from(place) >= CLAIM_REDUNDANCY
                {
                    push_capped(&mut log.deep, (tick, u32::from(place)));
                }
                if let Some(m) = timing.margin_ticks {
                    push_capped(&mut c.margins, m);
                }
                push_capped(&mut c.targets, timing.target_ticks);
                let first = *c.first_take.get_or_insert(tick);
                let second = ((tick - first) / TICKS_PER_SECOND) as usize;
                if second < WARM_UP_SECONDS {
                    if log.target_first_seconds.len() <= second {
                        log.target_first_seconds.resize(second + 1, 0.0);
                    }
                    let top = &mut log.target_first_seconds[second];
                    *top = top.max(timing.target_ticks);
                } else {
                    push_capped(&mut c.steady_targets, timing.target_ticks);
                }
                if timing.target_ticks >= TARGET_CLAMP_TICKS - 1e-3 {
                    c.clamp_run += 1;
                    log.target_clamp_takes += 1;
                    log.target_clamp_longest_ticks =
                        log.target_clamp_longest_ticks.max(c.clamp_run);
                } else {
                    c.clamp_run = 0;
                }
                log.target_ticks = timing.target_ticks;
                log.jitter_ticks = timing.jitter_ticks;
                log.late_bump_ticks = timing.late_bump_ticks;
            }
            if let Some(claims) = inputs.claims.get(&conn) {
                for claim in claims.as_slice() {
                    push_capped(&mut log.claims, (tick, claim_key(claim.slot, claim.shot)));
                }
            }
            if let Some(stats) = inputs.stats.get(&conn) {
                log.recovered = stats.recovered;
                let base = *c.out_of_window0.get_or_insert(stats.dropped_out_of_window);
                log.dropped_out_of_window = stats.dropped_out_of_window.saturating_sub(base);
            }
            let mut flooded_run = 0u64;
            for event in inputs.arrivals.get(&conn).map_or(&[][..], Vec::as_slice) {
                if !matches!(event, InputTraceEvent::Flooded { .. }) {
                    flooded_run = 0;
                }
                match *event {
                    InputTraceEvent::Message { newest, .. } => {
                        log.messages += 1;
                        match c.newest {
                            Some(last) if newest > last.saturating_add(1) => {
                                push_capped(&mut log.gaps, (last + 1, newest - 1));
                            }
                            Some(last) if newest < last => push_capped(&mut log.reordered, newest),
                            _ => {}
                        }
                        c.newest = Some(c.newest.map_or(newest, |l| l.max(newest)));
                    }
                    InputTraceEvent::Flooded { .. } => {
                        // The run's k-th flooded message carried the k-th tick past the newest
                        // read: the client sends one new tick a message.
                        flooded_run += 1;
                        let at = c.newest.unwrap_or(tick).saturating_add(flooded_run);
                        match log.flooded.last_mut() {
                            Some((_, last)) if flooded_run > 1 && *last + 1 == at => *last = at,
                            _ => push_capped(&mut log.flooded, (at, at)),
                        }
                    }
                    InputTraceEvent::Late {
                        tick: late,
                        index,
                        claims,
                        received_us,
                        ..
                    } => {
                        push_capped(&mut log.late, (late, late_code(index, claims)));
                        if claims {
                            push_capped(&mut log.late_claim_arrivals, (late, tick));
                        }
                        if index == 0 {
                            let (poll, end) = take_of(late).map_or((0, 0), |(_, p, e)| (p, e));
                            push_capped(&mut log.late_io, [late, received_us, poll, end]);
                        }
                    }
                }
            }
            record_fires(log, &mut c.seq, seq, tick);
        }
        if self.takes.len() >= TAKE_TIMES {
            self.takes.pop_front();
        }
        self.takes
            .push_back((now_tick, poll_us, end_us.unwrap_or(0)));
    }

    /// Client `i`'s log so far, with its margin percentiles.
    pub fn log(&self, i: usize) -> ServerShotLog {
        let Some(c) = self.clients.get(i) else {
            return ServerShotLog::default();
        };
        let mut log = c.log.clone();
        log.margin_p5_ticks = percentile(&c.margins, 5);
        log.margin_p50_ticks = percentile(&c.margins, 50);
        log.target_p50_ticks = percentile(&c.targets, 50);
        log.target_p99_ticks = percentile(&c.targets, 99);
        log.target_steady_p99_ticks = percentile(&c.steady_targets, 99);
        log
    }
}

/// The `p`th percentile of `values` (nearest rank), 0 when empty.
fn percentile(values: &[f32], p: usize) -> f32 {
    let mut m = values.to_vec();
    m.sort_unstable_by(f32::total_cmp);
    m.get((m.len() * p).div_ceil(100).clamp(1, m.len().max(1)) - 1)
        .copied()
        .unwrap_or(0.0)
}

/// The shots the weapon's count says were fired this tick: shot `s` raised it to `s + 1`.
fn record_fires(log: &mut ServerShotLog, last: &mut Option<u32>, seq: Option<u32>, tick: u64) {
    let Some(seq) = seq else { return };
    if let Some(prev) = *last
        && seq > prev
        && seq - prev < 64
    {
        for s in prev..seq {
            push_capped(&mut log.fires, (s, tick));
        }
    }
    *last = Some(last.map_or(seq, |p| p.max(seq)));
}

/// A client's side: call [`ClientSendRecorder::begin`] once, then [`ClientSendRecorder::tick`]
/// after each of its ticks.
#[derive(Default)]
pub struct ClientSendRecorder {
    newest: Option<u64>,
    seen: BTreeSet<(u64, u32)>,
    sent: Vec<SentInput>,
    log: ClientSendLog,
    on: bool,
    /// The conditioner's (offered, dropped) at the last tick, while every tick read it.
    link: Option<(u64, u64)>,
    link_every_tick: bool,
    last_sent_us: Option<u64>,
    hitch_left: u32,
    fire_mask: u64,
    fire_held: bool,
}

/// Datagrams the conditioner did not deliver for any reason of its own.
fn link_drops(s: &LinkStats) -> u64 {
    s.lost + s.outage_drops + s.queue_drops + s.too_big
}

/// The soak's fire button, as a frame's button bit.
fn fire_mask() -> u64 {
    euc_gameplay_net::harness::intent()
        .layout
        .schema()
        .button_index("fire")
        .map_or(0, |b| 1u64 << b)
}

impl ClientSendRecorder {
    /// `link` is the client's conditioner counts now, where it has a conditioner.
    pub fn begin(&mut self, netcode: &NetcodeClient, link: Option<LinkStats>) {
        netcode.set_send_record(true);
        netcode.set_confirm_record(true);
        netcode.inspect(|_, world, _| {
            if let Some(l) = world.resource_mut::<PredictedEffects>() {
                l.record = true;
            }
        });
        self.on = true;
        self.link = link.map(|s| (s.offered, link_drops(&s)));
        self.link_every_tick = link.is_some();
        self.fire_mask = fire_mask();
    }

    /// After each of the client's ticks, once its frame has flushed: `link` is its
    /// conditioner's counts now, and `wall_us` the wall clock in microseconds where the run
    /// measures it (a wall-clock session).
    pub fn tick(&mut self, netcode: &NetcodeClient, link: Option<LinkStats>, wall_us: Option<u64>) {
        if !self.on {
            return;
        }
        self.sent.clear();
        netcode.drain_send_record(&mut self.sent);
        self.ledger(netcode);
        // What the conditioner did with this tick's flush.
        let (offered, dropped) = match (link, self.link) {
            (Some(now), Some((o0, d0))) => {
                let d = link_drops(&now);
                self.link = Some((now.offered, d));
                (now.offered.saturating_sub(o0), d.saturating_sub(d0))
            }
            _ => {
                self.link_every_tick = false;
                (0, 0)
            }
        };
        let whole = dropped > 0 && dropped >= offered && self.sent.len() == 1;
        for s in &self.sent {
            if dropped > 0 {
                if whole {
                    push_capped(&mut self.log.dropped, s.newest);
                } else {
                    push_capped(&mut self.log.maybe_dropped, s.newest);
                }
            }
            if let Some(now) = wall_us {
                if self
                    .last_sent_us
                    .is_some_and(|last| now.saturating_sub(last) >= HITCH_US)
                {
                    self.hitch_left = HITCH_FOLLOW + 1;
                }
                if self.hitch_left > 0 {
                    self.hitch_left -= 1;
                    push_capped(&mut self.log.hitches, (s.newest, now));
                }
                self.last_sent_us = Some(now);
            }
            let held = s.buttons & self.fire_mask != 0;
            if self.fire_held && !held && self.fire_mask != 0 {
                push_capped(&mut self.log.releases, s.newest);
            }
            self.fire_held = held;
            self.log.messages += 1;
            if let Some(last) = self.newest
                && s.newest > last.saturating_add(1)
            {
                for t in last + 1..s.newest {
                    push_capped(&mut self.log.unsent, t);
                }
            }
            self.newest = Some(self.newest.map_or(s.newest, |l| l.max(s.newest)));
            for (tick, claims) in &s.claims {
                for claim in claims.as_slice() {
                    let key = (*tick, claim_key(claim.slot, claim.shot));
                    if self.log.claims_sent.len() < MAX_ROWS && self.seen.insert(key) {
                        self.log.claims_sent.push(key);
                        if claim.target.is_some() {
                            push_capped(&mut self.log.predicted_hits, key);
                        }
                    }
                }
            }
        }
    }

    /// Takes the ledger's record since the last tick (NETC-44, H4): the slot-0 weapon's
    /// `resim_first` shots and corrections, and the suppressed claims so far.
    fn ledger(&mut self, netcode: &NetcodeClient) {
        let log = &mut self.log;
        netcode.inspect(|_, world, _| {
            let Some(record) = world.resource_mut::<PredictedEffects>().map(|l| {
                log.claims_suppressed = l.claims_suppressed;
                l.take_record()
            }) else {
                return;
            };
            let slot0 = |w: Entity| {
                world
                    .get::<NetWeaponBinding>(w)
                    .is_some_and(|b| b.slot == 0)
            };
            for s in record.resim_first.iter().filter(|s| slot0(s.weapon)) {
                for n in 0..s.shots {
                    push_capped(&mut log.resim_first, (s.tick, s.shot_seq.wrapping_add(n)));
                }
            }
            for &(_, tick) in record.corrections.iter().filter(|c| slot0(c.0)) {
                if log.corrections.last() != Some(&tick) {
                    push_capped(&mut log.corrections, tick);
                }
            }
        });
    }

    /// The log so far, with the conditioner's upstream drop count where the caller has it.
    pub fn log(&self, up_lost: Option<u64>) -> ClientSendLog {
        ClientSendLog {
            up_lost,
            drop_log: self.link_every_tick,
            ..self.log.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Wire;

    #[test]
    fn the_logs_cross_as_json_and_read_back() {
        let server = ServerShotLog {
            fires: vec![(7, 1000), (8, 1012)],
            claims: vec![(1000, claim_key(0, 7))],
            synthesized: vec![1012],
            deep: vec![(1020, 3)],
            late: vec![(1012, late_code(1, true))],
            gaps: vec![(1012, 1012)],
            reordered: vec![1030],
            flooded: vec![(1040, 1041)],
            late_io: vec![[1050, 17_000_100, 17_000_000, 17_000_400]],
            messages: 3600,
            recovered: 35,
            dropped_out_of_window: 2,
            unclaimed: vec![(8, 1)],
            late_claim_arrivals: vec![(1005, 1007)],
            late_verdicts: vec![(8, 2)],
            late_claim_ticks: 16,
            late_claim_counts: vec![3, 2, 0, 1, 1, 0, 0],
            margin_p5_ticks: 0.5,
            margin_p50_ticks: 1.0,
            target_p50_ticks: 0.625,
            target_p99_ticks: 1.5,
            target_first_seconds: vec![3.0, 2.5],
            target_steady_p99_ticks: 1.25,
            target_clamp_takes: 4,
            target_clamp_longest_ticks: 3,
            target_ticks: 0.75,
            jitter_ticks: 0.125,
            late_bump_ticks: 0.25,
        };
        assert_eq!(ServerShotLog::from_json(&server.to_json()), Some(server));
        let client = ClientSendLog {
            messages: 3600,
            unsent: vec![1013],
            claims_sent: vec![(1000, claim_key(0, 7))],
            up_lost: Some(36),
            drop_log: true,
            dropped: vec![1012],
            maybe_dropped: vec![1013],
            hitches: vec![(1020, 17_000_000)],
            releases: vec![1090],
            predicted_hits: vec![(1000, claim_key(0, 7))],
            resim_first: vec![(1003, 8)],
            corrections: vec![990],
            claims_suppressed: 2,
        };
        assert_eq!(ClientSendLog::from_json(&client.to_json()), Some(client));
        assert_eq!((claim_key(2, 9), late_code(3, true)), (0x209, 259));
    }
}
