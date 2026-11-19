//! Each shot's path through the input pipeline, as both sides saw it (NETC-25 PR 1, reported).
//!
//! The server side ([`ServerShotRecorder`]) keeps, per client: every shot the server fired on the
//! client's slot-0 weapon with its tick, every hit claim it took with a frame, the ticks it ran
//! on a synthesised frame, the real frames whose first copy came too deep in its message to
//! carry claims, every late frame, and the gaps in the newest-frame ticks of the input messages
//! that arrived. The client side ([`ClientSendRecorder`]) keeps the ticks it never sent as a
//! message's newest frame and the claims it sent. `euc_verify_bots::shot_path` grades the two.
//!
//! Both are graded from the server's own weapon record and arrivals, never from the soak's
//! verdict count alone. Every list is capped at [`MAX_ROWS`].

use std::collections::BTreeSet;

use euc_ecs::{Entity, World};
use euc_gameplay_net::{NetWeapon, NetWeaponOf};
use euc_netcode::{InputTraceEvent, NetcodeClient, SentInput, ServerInputs, CLAIM_REDUNDANCY};
use euc_transport::ConnectionId;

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
        /// Ticks before whose take a message was discarded by the per-tick message cap.
        pub flooded: Vec<u64>,
        /// Messages accepted.
        pub messages: u64,
        /// Frames redundancy delivered first (the buffer's own count, at the end).
        pub recovered: u64,
        /// The arrival margin's 5th percentile and median in ticks, and the buffer's target,
        /// jitter and late bump at the end.
        pub margin_p5_ticks: f32,
        pub margin_p50_ticks: f32,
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
    }
}

#[derive(Default)]
struct ServerClientState {
    weapon: Option<Entity>,
    seq: Option<u32>,
    newest: Option<u64>,
    margins: Vec<f32>,
    log: ServerShotLog,
}

/// The server's side: call [`ServerShotRecorder::begin`] once the session is up, then
/// [`ServerShotRecorder::tick`] after every server tick.
#[derive(Default)]
pub struct ServerShotRecorder {
    clients: Vec<ServerClientState>,
    on: bool,
    /// After [`ServerShotRecorder::end`]: only the server's shots are still recorded, for the
    /// clients' shots fired near the window's end; the input counts stop with the window.
    ended: bool,
}

impl ServerShotRecorder {
    pub fn new(clients: usize) -> Self {
        Self {
            clients: (0..clients).map(|_| ServerClientState::default()).collect(),
            on: false,
            ended: false,
        }
    }

    /// Turns the server's arrival trace on; the log starts with the next take.
    pub fn begin(&mut self, world: &mut World) {
        if let Some(inputs) = world.resource_mut::<ServerInputs>() {
            inputs.trace_arrivals = true;
        }
        self.on = true;
    }

    /// Ends the window for the input counts; shots are still recorded.
    pub fn end(&mut self) {
        self.ended = true;
    }

    /// After a server tick: `conns[i]` and `pawns[i]` are client `i`'s connection and pawn.
    pub fn tick(&mut self, world: &mut World, conns: &[Option<ConnectionId>], pawns: &[Entity]) {
        if !self.on {
            return;
        }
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
            }
            for event in inputs.arrivals.get(&conn).map_or(&[][..], Vec::as_slice) {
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
                    InputTraceEvent::Flooded { .. } => push_capped(&mut log.flooded, tick),
                    InputTraceEvent::Late {
                        tick: late,
                        index,
                        claims,
                        ..
                    } => push_capped(&mut log.late, (late, late_code(index, claims))),
                }
            }
            record_fires(log, &mut c.seq, seq, tick);
        }
    }

    /// Client `i`'s log so far, with its margin percentiles.
    pub fn log(&self, i: usize) -> ServerShotLog {
        let Some(c) = self.clients.get(i) else {
            return ServerShotLog::default();
        };
        let mut log = c.log.clone();
        let mut m = c.margins.clone();
        m.sort_unstable_by(f32::total_cmp);
        let at = |p: usize| {
            m.get((m.len() * p).div_ceil(100).clamp(1, m.len().max(1)) - 1)
                .copied()
                .unwrap_or(0.0)
        };
        log.margin_p5_ticks = at(5);
        log.margin_p50_ticks = at(50);
        log
    }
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
}

impl ClientSendRecorder {
    pub fn begin(&mut self, netcode: &NetcodeClient) {
        netcode.set_send_record(true);
        self.on = true;
    }

    pub fn tick(&mut self, netcode: &NetcodeClient) {
        if !self.on {
            return;
        }
        self.sent.clear();
        netcode.drain_send_record(&mut self.sent);
        for s in &self.sent {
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
                    }
                }
            }
        }
    }

    /// The log so far, with the conditioner's upstream drop count where the caller has it.
    pub fn log(&self, up_lost: Option<u64>) -> ClientSendLog {
        ClientSendLog {
            up_lost,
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
            flooded: vec![1040],
            messages: 3600,
            recovered: 35,
            margin_p5_ticks: 0.5,
            margin_p50_ticks: 1.0,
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
        };
        assert_eq!(ClientSendLog::from_json(&client.to_json()), Some(client));
        assert_eq!((claim_key(2, 9), late_code(3, true)), (0x209, 259));
    }
}
