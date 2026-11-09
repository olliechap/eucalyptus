//! ACHT-04's tick cost, for the spec's 2% gate (anti-cheat spec, Performance budgets): "a flood
//! does not move the server tick by more than 2%". The deterministic bound and
//! `tests/alloc.rs` are the CI gate; `bench_server_tick_150` is ignored and run by hand in
//! release, and asserts no time: it prints a clean and a flooded tick, their difference against
//! 2% of the server-tick budget (12 ms at 150 players and 60 Hz, the P6 row: 240 us), and
//! anti-cheat's own share.
//!
//! The timed tick is the server's input work for 150 clients up to and through anti-cheat:
//! each client's input message received and decoded, the tick taken and the timing report
//! built, replication's RPC refusals recorded, then the input validator and the RPC counter.
//! In the bench, client 0 is a real transport endpoint on loopback, so its datagrams go through
//! the server endpoint's poll, decryption and per-message dispatch; the 149 honest clients are
//! synthetic. In the flooded tick it sends transport's per-poll cap
//! (`MAX_DATAGRAMS_PER_POLL`, 8192 input messages, one per datagram, of which netcode decodes
//! four) and is rate-limited on an RPC; in the clean tick it sends one message. The flooder's
//! own sending is not timed.

#[path = "../../euc_replication/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use euc_anticheat::{
    AntiCheatServer, CaseBook, InputLimits, InputThresholds, InputValidator, MatchId,
    RpcRejectionCounter, RpcThresholds,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_netcode::{InputBufferConfig, InputHistory, InputSender, ServerInputBuffer, ServerInputs};
use euc_platform::DeviceKind;
use euc_replication::{RpcRejectReason, RpcRejected, RpcRejections};
use euc_transport::{ChannelId, ConnectionId, TransportStats};

const CLIENTS: usize = 150;
/// Transport's per-poll datagram cap.
const FLOOD: usize = 8192;

fn schema() -> InputSchema {
    let buttons = [
        "fire", "aim", "jump", "crouch", "sprint", "reload", "use", "melee", "grenade", "next",
        "prev", "ping",
    ];
    InputSchema::new(&buttons, &[("move.x", 8), ("move.y", 8)]).unwrap()
}

fn frame(tick: u64, client: usize, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    let t = tick as f32 + client as f32;
    f.view.yaw = (t * 0.013).sin() * 3.0;
    f.view.pitch = (t * 0.007).cos() * 0.5;
    f.axes[0] = (t * 0.05).sin() * 0.7;
    f.axes[1] = 0.7;
    f.device_kind = DeviceKind::Gamepad;
    f.set_button(0, (tick / 7).is_multiple_of(3));
    f.quantized(schema)
}

struct Fixture {
    buffers: Vec<ServerInputBuffer>,
    /// messages[tick % len][client]
    messages: Vec<Vec<Vec<u8>>>,
    world: World,
    ac: AntiCheatServer,
    conns: Vec<ConnectionId>,
    tick: u64,
}

impl Fixture {
    fn new(ticks: usize) -> Self {
        let schema = schema();
        let sender = InputSender::new(6);
        let mut messages = vec![Vec::with_capacity(CLIENTS); ticks];
        for client in 0..CLIENTS {
            let mut history = InputHistory::new(64);
            for (i, row) in messages.iter_mut().enumerate() {
                let tick = i as u64 + 1;
                history.push(frame(tick, client, &schema)).unwrap();
                history.ack_through(tick.saturating_sub(6));
                let mut out = Vec::new();
                sender
                    .encode(&history, &TransportStats::default(), &schema, &mut out)
                    .unwrap();
                row.push(out);
            }
        }
        let buffers = (0..CLIENTS)
            .map(|_| ServerInputBuffer::new(InputBufferConfig::default(), &schema).unwrap())
            .collect();
        let limits = InputLimits {
            sticks: vec![("move.x".into(), "move.y".into())],
            max_stick_view_rad_per_s: Some(12.0),
            ..InputLimits::default()
        };
        let mut ac = AntiCheatServer::new(MatchId(1), 60, 1.0, CaseBook::default());
        ac.register_validator(Box::new(
            InputValidator::new(limits, InputThresholds::default(), &schema).unwrap(),
        ));
        ac.register_validator(Box::new(RpcRejectionCounter::new(RpcThresholds::default())));
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(ServerInputs::default());
        world.insert_resource(RpcRejections::default());
        Self {
            buffers,
            messages,
            world,
            ac,
            conns: (1..=CLIENTS as u32).map(ConnectionId).collect(),
            tick: 1,
        }
    }

    /// Netcode's and replication's part of the tick. Client 0's messages are `flooder` when
    /// given (a live endpoint's arrivals), else its own message `FLOOD` times.
    fn receive(&mut self, flooder: Option<&[Vec<u8>]>, rate_limited: bool) {
        let tick = self.tick;
        let row = &self.messages[(tick as usize + 1) % self.messages.len()];
        let inputs = self.world.resource_mut::<ServerInputs>().unwrap();
        inputs.tick = tick;
        for (i, (buffer, bytes)) in self.buffers.iter_mut().zip(row).enumerate() {
            match flooder {
                Some(live) if i == 0 => {
                    for m in live {
                        buffer.receive(m, tick as f64 + 0.5, tick);
                    }
                }
                _ => {
                    let floods = if i == 0 { FLOOD } else { 1 };
                    for _ in 0..floods {
                        buffer.receive(bytes, tick as f64 + 0.5, tick);
                    }
                }
            }
            let taken = buffer.take(tick).unwrap();
            let conn = self.conns[i];
            *inputs
                .by_connection
                .entry(conn)
                .or_insert_with(|| InputFrame::new(0, 2)) = taken.frame().clone();
            std::hint::black_box(buffer.timing_report(tick));
            *inputs.stats.entry(conn).or_default() = *buffer.stats();
        }
        if rate_limited {
            self.world
                .resource_mut::<RpcRejections>()
                .unwrap()
                .record(RpcRejected {
                    from: self.conns[0],
                    rpc: "game::Chat",
                    reason: RpcRejectReason::RateLimited,
                    disconnected: false,
                });
        }
    }

    fn anticheat(&mut self) {
        std::hint::black_box(self.ac.tick(&self.world, self.tick, &self.conns));
        self.tick += 1;
    }
}

/// The deterministic bound: one tick of the validators does work in the number of connections,
/// not in the flood. A flooder at the transport's cap makes four decodes and a counter step,
/// and at most one event per reason a second.
#[test]
fn a_flood_at_the_transport_cap_costs_the_validators_one_connection() {
    let mut f = Fixture::new(64);
    for _ in 0..240 {
        f.receive(None, true);
        f.anticheat();
    }
    let flooder = f.buffers[0].stats();
    assert!(
        flooder.flooded >= 240 * (FLOOD as u64 - 4),
        "{}",
        flooder.flooded
    );
    let events = f.ac.take_events();
    // Four seconds: one flood event and one RPC-rate event a second at most, for one client.
    assert!(!events.is_empty());
    assert!(events.len() <= 2 * 5, "{}", events.len());
    assert!(events
        .iter()
        .all(|e| e.subject == euc_anticheat::SubjectId::Connection(1)));
    let held: u32 = events.iter().map(|e| e.detail.suppressed).sum();
    assert!(held > 0, "the rate limit counted what it held back");
}

/// Client 0 as a live loopback endpoint: the server endpoint it floods and the input channel.
struct Live {
    s: common::Session,
    input: ChannelId,
    /// Client 0's input message for each tick, as the fixture encodes them.
    arrivals: Vec<Vec<u8>>,
}

impl Live {
    fn new() -> Self {
        let mut s = common::Session::with_builder(1, |_| None, &common::builder());
        s.connect_all();
        let input = s.server.endpoint.layout().id("input").unwrap();
        // A flooder ignores its own send budget.
        let c = &mut s.clients[0];
        c.endpoint
            .connections_mut()
            .next()
            .unwrap()
            .set_send_budget(u32::MAX);
        Self {
            s,
            input,
            arrivals: Vec::new(),
        }
    }

    /// The flooder sends `n` copies of `bytes`, one datagram each (not timed).
    fn send(&mut self, bytes: &[u8], n: usize) {
        let s = &mut self.s;
        s.now = s.now.add_micros(common::TICK_US);
        let now = s.now;
        let c = &mut s.clients[0];
        for _ in 0..n {
            let conn = c.endpoint.connections_mut().next().unwrap();
            conn.send(self.input, bytes).unwrap();
            c.endpoint.flush(now).unwrap();
        }
    }

    /// The server endpoint's poll and its input-channel arrivals (timed).
    fn poll(&mut self) {
        let s = &mut self.s;
        s.server.endpoint.poll(s.now, &mut s.server.events).unwrap();
        self.arrivals.clear();
        for m in &s.server.events.messages {
            if m.channel == self.input {
                self.arrivals.push(m.payload.to_vec());
            }
        }
    }

    /// The server's and the client's flush and the client's poll (not timed).
    fn finish(&mut self) {
        let s = &mut self.s;
        let now = s.now;
        s.server.endpoint.flush(now).unwrap();
        let c = &mut s.clients[0];
        c.endpoint.poll(now, &mut c.events).unwrap();
    }
}

#[test]
#[ignore = "a benchmark"]
fn bench_server_tick_150() {
    let mut f = Fixture::new(4096);
    let mut live = Live::new();
    for _ in 0..400 {
        f.receive(None, true);
        f.anticheat();
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    // Clean and flooded ticks interleaved, so drift and cache state hit both alike.
    let (mut clean, mut flooded, mut ours, mut arrived) = (Vec::new(), Vec::new(), Vec::new(), 0);
    let (mut poll_clean, mut poll_flooded) = (Vec::new(), Vec::new());
    for i in 0..1200 {
        let flood = i % 2 == 1;
        let bytes = f.messages[(f.tick as usize + 1) % f.messages.len()][0].clone();
        live.send(&bytes, if flood { FLOOD } else { 1 });
        // Wall time measures the tick; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        live.poll();
        let polled = start.elapsed().as_secs_f64() * 1000.0;
        f.receive(Some(&live.arrivals), flood);
        #[allow(clippy::disallowed_methods)]
        let mid = std::time::Instant::now();
        f.anticheat();
        let ac = mid.elapsed().as_secs_f64() * 1000.0;
        let whole = start.elapsed().as_secs_f64() * 1000.0;
        live.finish();
        if flood {
            flooded.push(whole);
            poll_flooded.push(polled);
            ours.push(ac);
            arrived = arrived.max(live.arrivals.len());
        } else {
            clean.push(whole);
            poll_clean.push(polled);
        }
    }
    assert!(
        arrived > FLOOD / 2,
        "the flood reached the server: {arrived}"
    );
    let (c, fl, a) = (median(&mut clean), median(&mut flooded), median(&mut ours));
    let poll = median(&mut poll_flooded) - median(&mut poll_clean);
    let budget = 12.0;
    println!(
        "anticheat bench, 150 clients, one live flooder at the transport cap ({arrived} \
         messages a tick): clean tick {c:.4} ms, flooded {fl:.4} ms, the flood adds {:.4} ms \
         = {:.2}% of the 12 ms P6 server tick (gate 2%: 0.240 ms), of which transport's poll \
         {poll:.4} ms; anti-cheat {a:.4} ms of the flooded tick ({:.1}%)",
        fl - c,
        100.0 * (fl - c) / budget,
        100.0 * a / fl
    );
}
