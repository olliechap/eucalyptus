//! ACHT-04's tick cost, for the spec's 2% gate (anti-cheat spec, Performance budgets). The
//! deterministic bound and `tests/alloc.rs` are the CI gate; `bench_server_tick_150` is ignored
//! and run by hand in release, and asserts no time: it prints the server tick it times and the
//! anti-cheat's share of it.
//!
//! The timed tick is the server's input work for 150 clients that netcode and replication do
//! before anti-cheat reads their results: each client's input message received and decoded, the
//! tick taken and the timing report built, replication's RPC refusals recorded, then the input
//! validator and the RPC counter. One client floods at transport's per-poll cap
//! (`MAX_DATAGRAMS_PER_POLL`, 8192 input messages in a tick, of which netcode decodes four) and
//! is rate-limited on an RPC every tick. Transport's own poll and decryption are not in it:
//! they need a live endpoint per client, and they only add to the tick, so the share printed is
//! an upper bound.

use euc_anticheat::{
    AntiCheatServer, CaseBook, InputLimits, InputThresholds, InputValidator, MatchId,
    RpcRejectionCounter, RpcThresholds,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_netcode::{InputBufferConfig, InputHistory, InputSender, ServerInputBuffer, ServerInputs};
use euc_platform::DeviceKind;
use euc_replication::{RpcRejectReason, RpcRejected, RpcRejections};
use euc_transport::{ConnectionId, TransportStats};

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

    /// Netcode's and replication's part of the tick.
    fn receive(&mut self) {
        let tick = self.tick;
        let row = &self.messages[(tick as usize + 1) % self.messages.len()];
        let inputs = self.world.resource_mut::<ServerInputs>().unwrap();
        inputs.tick = tick;
        for (i, (buffer, bytes)) in self.buffers.iter_mut().zip(row).enumerate() {
            let floods = if i == 0 { FLOOD } else { 1 };
            for _ in 0..floods {
                buffer.receive(bytes, tick as f64 + 0.5, tick);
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
        f.receive();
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

#[test]
#[ignore = "a benchmark"]
fn bench_server_tick_150() {
    let mut f = Fixture::new(4096);
    for _ in 0..400 {
        f.receive();
        f.anticheat();
    }
    let (mut whole, mut ours) = (Vec::new(), Vec::new());
    for _ in 0..2000 {
        // Wall time measures the tick; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        f.receive();
        #[allow(clippy::disallowed_methods)]
        let mid = std::time::Instant::now();
        f.anticheat();
        let end = mid.elapsed().as_secs_f64() * 1000.0;
        whole.push(start.elapsed().as_secs_f64() * 1000.0);
        ours.push(end);
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (w, a) = (median(&mut whole), median(&mut ours));
    println!(
        "anticheat bench: server input tick, 150 clients and a flooder at the transport cap: \
         {w:.4} ms; anti-cheat {a:.4} ms ({:.1}%)",
        100.0 * a / w
    );
}
