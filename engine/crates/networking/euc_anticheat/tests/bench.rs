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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
        let datagrams = live.s.server.endpoint.counters().datagrams_received;
        // Wall time measures the tick; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        live.poll();
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        let polled = start.elapsed().as_secs_f64() * 1000.0;
        f.receive(Some(&live.arrivals), flood);
        #[allow(clippy::disallowed_methods)]
        let mid = std::time::Instant::now();
        f.anticheat();
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        let ac = mid.elapsed().as_secs_f64() * 1000.0;
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        let whole = start.elapsed().as_secs_f64() * 1000.0;
        live.finish();
        if flood {
            flooded.push(whole);
            poll_flooded.push(polled);
            ours.push(ac);
            let got = live.s.server.endpoint.counters().datagrams_received - datagrams;
            arrived = arrived.max(got as usize);
        } else {
            clean.push(whole);
            poll_clean.push(polled);
        }
    }
    assert!(
        arrived > FLOOD / 2,
        "the flood reached the server: {arrived} datagrams"
    );
    let shed = live.s.server.endpoint.counters().flood_drops;
    let (c, fl, a) = (median(&mut clean), median(&mut flooded), median(&mut ours));
    let poll = median(&mut poll_flooded) - median(&mut poll_clean);
    let budget = 12.0;
    println!(
        "anticheat bench, 150 clients, one live flooder at the transport cap ({arrived} \
         datagrams a tick, {shed} shed unopened in all): clean tick {c:.4} ms, flooded {fl:.4} ms, the flood adds {:.4} ms \
         = {:.2}% of the 12 ms P6 server tick (gate 2%: 0.240 ms), of which transport's poll \
         {poll:.4} ms; anti-cheat {a:.4} ms of the flooded tick ({:.1}%)",
        fl - c,
        100.0 * (fl - c) / budget,
        100.0 * a / fl
    );
}

/// The production path for the 2% gate (reviews/tran17-plan-review.md): a server endpoint on
/// the batched UDP backend with one network IO thread (so the flooder shares a thread and an
/// inbox with every honest peer), real localhost sockets, a flooding client sending
/// transport's per-poll cap a tick, and `HONEST` real clients sending an input a tick, whose
/// every input must arrive. The 150 clients' netcode and anti-cheat work is the synthetic
/// fixture's, as in `bench_server_tick_150`.
mod udp {
    use std::net::SocketAddr;
    #[allow(clippy::disallowed_types)]
    use std::time::{Duration, Instant};

    use euc_platform::{open_udp, PlatformUdp, UdpOptions};
    use euc_transport::{
        ClientId, ConnectionId, Endpoint, EndpointDesc, IoBackend, Key, NetInstant, TokenMinter,
        TokenParams, TransportEvents, USER_DATA_BYTES,
    };

    pub const HONEST: usize = 8;

    fn token(server: SocketAddr, client: u64, created: u64) -> euc_transport::ConnectToken {
        let mut nonce = [0u8; 24];
        nonce[..8].copy_from_slice(&client.to_le_bytes());
        TokenMinter::new(super::common::PROTOCOL, super::common::server_key())
            .mint(TokenParams {
                client_id: ClientId(client),
                server_addrs: vec![server],
                created,
                expires: created + 30,
                timeout_s: 60,
                user_data: [0; USER_DATA_BYTES],
                client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
                server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
                nonce,
            })
            .unwrap()
    }

    pub struct Net {
        pub server: Endpoint,
        pub sev: TransportEvents,
        /// Client 0 floods; the rest are honest.
        pub clients: Vec<(Endpoint, ConnectionId, TransportEvents)>,
        /// Each client's connection on the server, in client order.
        pub peers: Vec<ConnectionId>,
        pub now: NetInstant,
        pub input: euc_transport::ChannelId,
        /// Raw sockets for the port-rotating flooder.
        pub rotating: Vec<PlatformUdp>,
        /// Raw sockets on 255 loopback IPs (127.1.0.1 to 127.1.0.255), for a distributed flood
        /// (TRAN-18).
        pub spread: Vec<PlatformUdp>,
        /// Datagrams sent to the server since the last poll.
        pub sent: u64,
        /// The number of the next tick the clients send in: each honest input carries it, so
        /// the bench credits an input to the tick it was sent in.
        pub stamp: u32,
    }

    impl Net {
        /// `None` when the row forces a buffer and the host refuses (no `CAP_NET_ADMIN`): the
        /// row is printed as skipped, never run on a smaller buffer.
        pub fn new() -> Option<Self> {
            let local = SocketAddr::from(([127, 0, 0, 1], 0));
            let mut desc = EndpointDesc::server(
                super::common::PROTOCOL,
                super::common::layout(),
                super::common::server_key(),
            );
            desc.config.io_backend = IoBackend::Batched;
            desc.config.io_threads = row().io_threads;
            desc.config.max_connections = 150;
            if let Some(kb) = row().socket_kb {
                desc.config.socket_buffer = kb * 1024;
            }
            let mut server = Endpoint::bind_udp(desc, local).unwrap();
            if let Some(kb) = row().force_kb {
                // TRAN-27's forced rows: SO_RCVBUFFORCE, checked, never a silent fallback.
                match server.force_recv_buffer(kb * 1024) {
                    Ok(granted) => assert_eq!(granted, kb * 1024, "forced, not capped"),
                    Err(e) => {
                        println!(
                            "anticheat bench, forced {kb} KB row: skipped, no CAP_NET_ADMIN ({e})"
                        );
                        return None;
                    }
                }
            }
            let to = server.local_addr();
            let mut now = super::common::START;
            let mut clients = Vec::new();
            for i in 0..=HONEST {
                let desc = EndpointDesc::client(super::common::PROTOCOL, super::common::layout());
                let mut c = Endpoint::bind_udp(desc, local).unwrap();
                let id = c
                    .connect(now, token(to, i as u64 + 1, now.as_secs()))
                    .unwrap();
                clients.push((c, id, TransportEvents::default()));
            }
            let mut sev = TransportEvents::default();
            for _ in 0..2000 {
                now = now.add_micros(super::common::TICK_US);
                for (c, _, ev) in &mut clients {
                    c.flush(now).unwrap();
                    c.poll(now, ev).unwrap();
                }
                std::thread::sleep(Duration::from_micros(200));
                server.poll(now, &mut sev).unwrap();
                server.flush(now).unwrap();
                if server.connections().filter(|c| c.is_connected()).count() == HONEST + 1
                    && clients
                        .iter()
                        .all(|(c, id, _)| c.connection(*id).is_some_and(|c| c.is_connected()))
                {
                    break;
                }
            }
            let peers: Vec<ConnectionId> = clients
                .iter()
                .map(|(c, _, _)| {
                    let a = c.local_addr();
                    server
                        .connections()
                        .find(|s| s.remote_addr().port() == a.port())
                        .expect("every client connected")
                        .id()
                })
                .collect();
            let (flooder, fid, _) = &mut clients[0];
            flooder
                .connection_mut(*fid)
                .unwrap()
                .set_send_budget(u32::MAX);
            let rotating = (0..256)
                .map(|_| open_udp(local, UdpOptions::default()).unwrap())
                .collect();
            let spread = (1..=255u8)
                .map(|k| {
                    open_udp(SocketAddr::from(([127, 1, 0, k], 0)), UdpOptions::default()).unwrap()
                })
                .collect();
            let input = server.layout().id("input").unwrap();
            Some(Self {
                server,
                sev,
                clients,
                peers,
                now,
                input,
                rotating,
                spread,
                sent: 0,
                stamp: 0,
            })
        }

        /// The clients' part of a tick (not timed): the flooder sends `flood` input messages,
        /// one datagram each; every honest client sends one input.
        pub fn send(&mut self, flood: usize, bytes: &[u8]) {
            self.now = self.now.add_micros(super::common::TICK_US);
            let now = self.now;
            let input = self.input;
            let stamp = self.next_stamp();
            for (i, (c, id, ev)) in self.clients.iter_mut().enumerate() {
                let (n, payload) = if i == 0 {
                    (flood, bytes)
                } else {
                    (1, &stamp[..])
                };
                for _ in 0..n {
                    let _ = c.connection_mut(*id).unwrap().send(input, payload);
                    c.flush(now).unwrap();
                }
                self.sent += n as u64;
                c.poll(now, ev).unwrap();
            }
        }

        /// The port-rotating flooder (not timed): `n` datagrams with the flooder's connection id
        /// from 256 source ports in turn.
        pub fn send_rotating(&mut self, n: usize) {
            self.now = self.now.add_micros(super::common::TICK_US);
            self.flood_from(n, false);
            self.sent += n as u64;
            let stamp = self.next_stamp();
            for (c, id, ev) in self.clients.iter_mut().skip(1) {
                let _ = c.connection_mut(*id).unwrap().send(self.input, &stamp);
                c.flush(self.now).unwrap();
                c.poll(self.now, ev).unwrap();
                self.sent += 1;
            }
        }

        /// A distributed flooder (not timed): `n` datagrams with the flooder's connection id from
        /// 255 loopback IPs in turn, which together fill the unconfirmed share (TRAN-18).
        pub fn send_distributed(&mut self, n: usize) {
            self.now = self.now.add_micros(super::common::TICK_US);
            self.flood_from(n, true);
            self.sent += n as u64;
            let stamp = self.next_stamp();
            for (c, id, ev) in self.clients.iter_mut().skip(1) {
                let _ = c.connection_mut(*id).unwrap().send(self.input, &stamp);
                c.flush(self.now).unwrap();
                c.poll(self.now, ev).unwrap();
                self.sent += 1;
            }
        }

        fn next_stamp(&mut self) -> [u8; 4] {
            self.stamp += 1;
            (self.stamp - 1).to_le_bytes()
        }

        fn flood_from(&self, n: usize, spread: bool) {
            let to = self.server.local_addr();
            let id = self.peers[0].0;
            let mut d = [0u8; 48];
            d[0] = 0x80 | (5 << 2);
            d[1..4].copy_from_slice(&id.to_le_bytes()[..3]);
            let from = if spread { &self.spread } else { &self.rotating };
            for k in 0..n {
                d[4..8].copy_from_slice(&(k as u32).to_le_bytes());
                let _ = from[k % from.len()].send_to(&d, to);
            }
        }

        /// Waits (wall time, at most 50 ms) until the server's IO thread has taken what was
        /// sent: queued, or dropped by its source budget or a full inbox. The OS may drop more.
        /// Returns whether the 50 ms ran out first (TRAN-19's bench item: a settle that ends
        /// early leaves datagrams for the next tick, which the report must tell from a loss).
        pub fn settle(&mut self, base: u64) -> bool {
            #[allow(clippy::disallowed_methods)]
            let start = Instant::now();
            let timed_out = loop {
                let info = self.server.socket_info().unwrap();
                let seen = self.server.queued_datagrams() as u64 + drops(&info) - base;
                if seen >= self.sent {
                    break false;
                }
                // A wall-clock wait for loopback packets, outside the simulation.
                #[allow(clippy::disallowed_methods)]
                let waited = start.elapsed() > Duration::from_millis(50);
                if waited {
                    break true;
                }
                std::thread::yield_now();
            };
            self.sent = 0;
            timed_out
        }

        /// The drop counters at each stage a datagram passes on the server, in the order it
        /// passes them (TRAN-19's bench item): the kernel, per socket and summed
        /// (`SocketInfo::os_dropped`, TRAN-27, 0 where unavailable), the IO thread's
        /// per-source burst, the unconfirmed IP's bucket, the unconfirmed share, a full inbox,
        /// then the endpoint's AEAD (or parse) reject; and last, as a cross-check for one
        /// release, Linux's machine-wide UDP `RcvbufErrors`.
        pub fn stages(&self) -> [u64; 7] {
            let info = self.server.socket_info().unwrap();
            [
                info.os_dropped.unwrap_or(0),
                info.io_source_drops,
                info.io_unconfirmed_drops,
                info.io_unconfirmed_cap_drops,
                info.io_dropped,
                self.server.counters().malformed_packets,
                os_rcvbuf_errors().unwrap_or(0),
            ]
        }

        /// IO drops so far, for `settle`'s baseline.
        pub fn io_drops(&self) -> u64 {
            drops(&self.server.socket_info().unwrap())
        }

        /// The server's poll (timed by the caller): returns client 0's input arrivals, and
        /// pushes the send tick of each honest input that arrived onto `honest`.
        pub fn poll(&mut self, flooder: &mut Vec<Vec<u8>>, honest: &mut Vec<u32>) {
            self.server.poll(self.now, &mut self.sev).unwrap();
            flooder.clear();
            for m in &self.sev.messages {
                if m.channel != self.input {
                    continue;
                }
                if m.connection == self.peers[0] {
                    flooder.push(m.payload.to_vec());
                } else if self.peers.contains(&m.connection) {
                    let stamp = <[u8; 4]>::try_from(&m.payload[..]).expect("an honest input");
                    honest.push(u32::from_le_bytes(stamp));
                }
            }
        }

        /// The server's flush (not timed).
        pub fn finish(&mut self) {
            self.server.flush(self.now).unwrap();
        }
    }

    /// Every datagram the server dropped before the endpoint: in the kernel (TRAN-27), by
    /// source, by unconfirmed IP, by the unconfirmed share, and with its inbox full.
    fn drops(info: &euc_transport::SocketInfo) -> u64 {
        info.os_dropped.unwrap_or(0)
            + info.io_source_drops
            + info.io_unconfirmed_drops
            + info.io_unconfirmed_cap_drops
            + info.io_dropped
    }

    /// The bench row (TRAN-27): `EUC_BENCH_IO_THREADS` (default 1), `EUC_BENCH_SOCKET_KB`
    /// (`net.socket_buffer_kb`, default its default), `EUC_BENCH_FORCE_KB` (a receive buffer
    /// forced past `rmem_max`), and `EUC_BENCH_FLOOD` (the flood burst, default 8,192).
    pub struct Row {
        pub io_threads: u32,
        pub socket_kb: Option<usize>,
        pub force_kb: Option<usize>,
        pub flood: usize,
    }

    pub fn row() -> Row {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.parse::<usize>().expect(k));
        Row {
            io_threads: var("EUC_BENCH_IO_THREADS").map_or(1, |n| n as u32),
            socket_kb: var("EUC_BENCH_SOCKET_KB"),
            force_kb: var("EUC_BENCH_FORCE_KB"),
            flood: var("EUC_BENCH_FLOOD").unwrap_or(super::FLOOD),
        }
    }

    /// UDP datagrams the OS dropped with a socket's receive buffer full, machine-wide (Linux),
    /// from `/proc/net/snmp`.
    pub fn os_rcvbuf_errors() -> Option<u64> {
        let snmp = std::fs::read_to_string("/proc/net/snmp").ok()?;
        let mut udp = snmp.lines().filter(|l| l.starts_with("Udp:"));
        let (names, values) = (udp.next()?, udp.next()?);
        let at = names.split_whitespace().position(|n| n == "RcvbufErrors")?;
        values.split_whitespace().nth(at)?.parse().ok()
    }

    /// The network IO threads' CPU time so far, summed (Linux), from `/proc`.
    pub fn io_thread_cpu() -> Option<Duration> {
        let mut total = None;
        for task in std::fs::read_dir("/proc/self/task").ok()? {
            let path = task.ok()?.path();
            let comm = std::fs::read_to_string(path.join("comm")).ok()?;
            if !comm.trim().starts_with("euc-net-io-") {
                continue;
            }
            let stat = std::fs::read_to_string(path.join("stat")).ok()?;
            let fields: Vec<&str> = stat.rsplit(')').next()?.split_whitespace().collect();
            // utime and stime: fields 14 and 15, the 12th and 13th after the name.
            let ticks: u64 =
                fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?;
            *total.get_or_insert(Duration::ZERO) += Duration::from_millis(ticks * 10);
        }
        total
    }
}

#[test]
#[ignore = "a benchmark"]
fn bench_server_tick_150_udp() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut f = Fixture::new(4096);
    let Some(mut net) = udp::Net::new() else {
        return;
    };
    for _ in 0..400 {
        f.receive(None, true);
        f.anticheat();
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut arrivals = Vec::new();
    let mut honest = Vec::new();
    // Tick times by kind: clean, flooded, port-rotating, distributed (TRAN-18).
    let mut times: [Vec<f64>; 4] = Default::default();
    let (mut honest_sent, mut flood_ticks) = (0u64, 0u64);
    // Honest inputs by the kind of tick they were sent in (R1 of the PR #386 review): arrived
    // the tick they were sent, arrived later, and the most ticks late.
    let mut on_time = [0u64; 4];
    let mut late = [0u64; 4];
    let mut most_late = [0u32; 4];
    // The datagrams the endpoint read per drain, per kind.
    let mut drained = [0u64; 4];
    // Per kind: the drops at each stage (`udp::Net::stages`), and the settles that ran out.
    let mut stages = [[0u64; 7]; 4];
    let row = udp::row();
    let flood = row.flood;
    let mut settle_timeouts = [0u64; 4];
    let cpu_before = udp::io_thread_cpu();
    let received_before = net.server.counters().datagrams_received + net.io_drops();
    let info_before = net.server.socket_info().unwrap();
    for i in 0..2000 {
        // Clean, flooded, port-rotating and distributed ticks interleaved.
        let kind = i % 4;
        let bytes = f.messages[(f.tick as usize + 1) % f.messages.len()][0].clone();
        let base = net.io_drops();
        let stages_before = net.stages();
        match kind {
            0 => net.send(1, &bytes),
            1 => net.send(flood, &bytes),
            2 => net.send_rotating(flood),
            _ => net.send_distributed(flood),
        }
        honest_sent += 1;
        flood_ticks += u64::from(kind == 1);
        settle_timeouts[kind] += u64::from(net.settle(base));
        let read_before = net.server.counters().datagrams_received;
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        honest.clear();
        net.poll(&mut arrivals, &mut honest);
        for &sent in &honest {
            let (k, behind) = (sent as usize % 4, i as u32 - sent);
            if behind == 0 {
                on_time[k] += 1;
            } else {
                late[k] += 1;
                most_late[k] = most_late[k].max(behind);
            }
        }
        f.receive(Some(&arrivals), kind == 1);
        f.anticheat();
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        let whole = start.elapsed().as_secs_f64() * 1000.0;
        drained[kind] += net.server.counters().datagrams_received - read_before;
        for (stage, (after, before)) in net.stages().into_iter().zip(stages_before).enumerate() {
            stages[kind][stage] += after - before;
        }
        net.finish();
        times[kind].push(whole);
    }
    let cpu = udp::io_thread_cpu()
        .zip(cpu_before)
        .map(|(a, b)| a.saturating_sub(b).as_secs_f64());
    let handled = net.server.counters().datagrams_received + net.io_drops() - received_before;
    let info = net.server.socket_info().unwrap();
    let [c, fl, rot, dist] = times.each_mut().map(median);
    let per_kind = (honest_sent / 4) * udp::HONEST as u64;
    let lost: [u64; 4] = std::array::from_fn(|k| per_kind - on_time[k] - late[k]);
    let ticks_per_kind = (honest_sent / 4).max(1);
    println!(
        "anticheat bench, batched UDP, {} IO thread(s), 150 clients, a live flooder at the \
         transport cap, bursts of {flood}: clean tick {c:.4} ms, flooded {fl:.4} ms, the flood adds {:.4} ms \
         = {:.2}% of the 12 ms P6 server tick (gate 2%: 0.240 ms); a port-rotating flooder \
         adds {:.4} ms ({:.2}%), a distributed one (255 IPs) {:.4} ms ({:.2}%). Honest inputs \
         sent in {honest_sent} ticks over {} clients, {per_kind} per kind. By the kind of tick \
         they were sent in (clean, flooded, port-rotating, distributed): on time {on_time:?}, \
         late {late:?} (at most {most_late:?} ticks), lost {lost:?}. \
         Datagrams the endpoint read per drain, by kind: {:?}. IO thread: {handled} datagrams, \
         {} source drops, {} unconfirmed-IP drops, {} unconfirmed-share drops, {} inbox drops, \
         CPU {} ({flood_ticks} flood ticks); endpoint shed {} unopened. Drops by stage, per \
         kind of tick (kernel per socket, per-source burst, unconfirmed-IP bucket, \
         unconfirmed share, inbox full, AEAD or parse reject, machine-wide RcvbufErrors): \
         clean {:?}, flooded {:?}, port-rotating {:?}, distributed {:?}; kernel drops per IO \
         thread {:?}; settles that ran out at 50 ms, per kind: {settle_timeouts:?}; IO slots a \
         thread {} ({:.1} MB); the receive buffer the OS kept {} KB, granted {} KB (row: \
         socket_kb {:?}, forced {:?})",
        info.threads,
        fl - c,
        100.0 * (fl - c) / 12.0,
        rot - c,
        100.0 * (rot - c) / 12.0,
        dist - c,
        100.0 * (dist - c) / 12.0,
        udp::HONEST,
        drained.map(|d| d / ticks_per_kind),
        info.io_source_drops - info_before.io_source_drops,
        info.io_unconfirmed_drops - info_before.io_unconfirmed_drops,
        info.io_unconfirmed_cap_drops - info_before.io_unconfirmed_cap_drops,
        info.io_dropped - info_before.io_dropped,
        cpu.map_or("n/a".to_string(), |s| format!(
            "{s:.3} s, {:.1} ns a datagram",
            s * 1e9 / handled.max(1) as f64
        )),
        net.server.counters().flood_drops,
        stages[0],
        stages[1],
        stages[2],
        stages[3],
        {
            let mut per = [None; 4];
            let n = net.server.os_dropped_per_thread(&mut per);
            per[..n].to_vec()
        },
        info.io_slots,
        (info.io_slots * 1500) as f64 / 1e6,
        info.recv_buffer / 1024,
        info.recv_buffer_granted / 1024,
        row.socket_kb,
        row.force_kb,
    );
}

// ACHT-02's validators: the movement check, the fire bucket and the unmatched claims, over a
// server record of `players` pawns, each with its own envelopes (`NetValidation`) and owner, and
// one weapon each, `SHOTS` of them firing a tick. The anti-cheat spec's P3 row: at most 0.15 ms a
// 60 Hz tick for 16 players and up to 40 shots (`bench_ac_16`); the 150-player figure is
// reported against 0.50 ms.

use std::sync::Arc;

use euc_anticheat::{
    CheckCounters, FireRateValidator, MovementValidator, UnmatchedClaimValidator,
    UnmatchedThresholds,
};
use euc_ecs::Entity;
use euc_math::{DVec3, WorldPos};
use euc_netcode::{
    FireBucket, FireLimits, LagCompensationConfig, LagCompensator, MovementEnvelope, NetValidation,
    ServerMotion, ServerRecord, ViewMeasure,
};
use euc_replication::Owner;

/// The most shots a tick, the P3 row's.
const SHOTS: usize = 40;

struct Motion {
    world: World,
    ac: AntiCheatServer,
    counters: Arc<CheckCounters>,
    pawns: Vec<Entity>,
    weapons: Vec<Entity>,
    conns: Vec<ConnectionId>,
    limits: FireLimits,
    tick: u64,
}

impl Motion {
    fn new(players: usize) -> Self {
        let walk = MovementEnvelope {
            max_horizontal_mps: 6.5,
            max_up_mps: 5.0,
            max_down_mps: 50.0,
            max_accel_mps2: 100.0,
            step_up_m: 0.45,
            snap_down_m: 0.3,
            jump_apex_m: 1.2,
        };
        let fall = MovementEnvelope {
            step_up_m: 0.0,
            snap_down_m: 0.0,
            ..walk
        };
        let mut world = World::new(WorldDesc::default());
        let mut record = ServerRecord::default();
        let mut lag = LagCompensator::new(LagCompensationConfig::default());
        let (mut pawns, mut weapons, mut conns) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..players {
            let conn = ConnectionId(i as u32 + 1);
            let pawn = world.spawn();
            world.insert(pawn, Owner(conn)).unwrap();
            world
                .insert(pawn, NetValidation::new(&[(0, walk), (4, fall)], 0))
                .unwrap();
            let weapon = world.spawn();
            world.insert(weapon, Owner(conn)).unwrap();
            world.insert(weapon, FireBucket::default()).unwrap();
            record.add_pawn(pawn);
            record.add_weapon(weapon);
            lag.observe(conn, 0, None, &ViewMeasure::default(), false);
            pawns.push(pawn);
            weapons.push(weapon);
            conns.push(conn);
        }
        world.insert_resource(record);
        world.insert_resource(lag);
        let counters = Arc::new(CheckCounters::default());
        let mut ac = AntiCheatServer::new(MatchId(3), 60, 1.0, CaseBook::default());
        ac.register_validator(Box::new(MovementValidator::new(
            1.05,
            Arc::clone(&counters),
        )));
        ac.register_validator(Box::new(FireRateValidator::new(Arc::clone(&counters))));
        ac.register_validator(Box::new(UnmatchedClaimValidator::new(
            UnmatchedThresholds::default(),
            Arc::clone(&counters),
        )));
        Self {
            world,
            ac,
            counters,
            pawns,
            weapons,
            conns,
            limits: FireLimits::derive(3600.0, None, 1, (0.0, 0.0), 1.0, 60),
            tick: 0,
        }
    }

    /// Gameplay's part of the tick, not timed: each pawn runs a circle at 6 m/s, and `SHOTS`
    /// weapons (or every one, if fewer) fire a shot and spend their buckets.
    fn simulate(&mut self) {
        self.tick += 1;
        let t = self.tick as f64 / 60.0;
        for (i, &pawn) in self.pawns.iter().enumerate() {
            let a = t * 0.5 + i as f64;
            let r = 12.0;
            let m = ServerMotion {
                tick: self.tick,
                feet: WorldPos(DVec3::new(r * a.cos(), 0.0, r * a.sin() + 30.0 * i as f64)),
                mode: 0,
                eye_height_m: 1.6,
                view_side_m: 0.0,
                noise_radius_m: 0.0,
                discontinuity_tick: None,
                pushed: euc_math::DVec3::default(),
            };
            self.world.insert(pawn, m).unwrap();
        }
        let n = self.weapons.len();
        for k in 0..SHOTS.min(n) {
            let weapon = self.weapons[(self.tick as usize * SHOTS + k) % n];
            let mut b = self.world.get::<FireBucket>(weapon).copied().unwrap();
            b.spend(&self.limits, self.tick, 60);
            self.world.insert(weapon, b).unwrap();
        }
    }

    fn anticheat(&mut self) {
        std::hint::black_box(self.ac.tick(&self.world, self.tick, &self.conns));
    }
}

/// The fixture is honest: 10 s of it raise nothing.
#[test]
fn the_acht02_bench_fixture_is_clean() {
    let mut m = Motion::new(16);
    for _ in 0..600 {
        m.simulate();
        m.anticheat();
    }
    assert!(m.ac.take_events().is_empty());
    assert_eq!(m.counters.movement_excess(), 0);
    assert_eq!(m.counters.fire_overdraw(), 0);
}

fn bench_motion(players: usize, budget_ms: f64, row: &str) {
    let mut m = Motion::new(players);
    for _ in 0..600 {
        m.simulate();
        m.anticheat();
    }
    let mut times = Vec::new();
    for _ in 0..6000 {
        m.simulate();
        // Wall time measures the validators; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        m.anticheat();
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let (median, p99) = (times[times.len() / 2], times[times.len() * 99 / 100]);
    println!(
        "{row}: ACHT-02's movement, fire-bucket and unmatched-claim validators, {players} \
         players, {} shots a tick: median {median:.4} ms, p99 {p99:.4} ms, against {budget_ms} ms \
         ({:.1}% at the median)",
        SHOTS.min(players),
        100.0 * median / budget_ms
    );
    assert!(m.ac.take_events().is_empty());
}

#[test]
#[ignore = "a benchmark"]
fn bench_ac_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_motion(16, 0.15, "bench_ac_16");
}

#[test]
#[ignore = "a benchmark"]
fn bench_ac_150x60() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_motion(150, 0.50, "bench_ac_150x60");
}
