//! Benchmarks the perf gate reads (`cargo test --release -p euc_transport -- --ignored bench_`),
//! and load tests (`-- --ignored load_`).

mod common;

use std::time::{Duration, Instant};

use common::mem::MemNet;
use common::{addr, layout, server_key, token_for, PROTOCOL};
use euc_math::{Rng, StreamId};
use euc_transport::{
    BitReader, BitWriter, ChannelId, ConnectionId, Direction, Endpoint, EndpointDesc, IoBackend,
    Key, NetCodec, NetInstant, PacketKey, TransportConfig, TransportEvents,
};

/// Eight ranged 10-bit values: 125,000 of these are 1,000,000 values.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Packed {
    #[net(range = 0..=1023)]
    a: u16,
    #[net(range = 0..=1023)]
    b: u16,
    #[net(range = 0..=1023)]
    c: u16,
    #[net(range = 0..=1023)]
    d: u16,
    #[net(range = 0..=1023)]
    e: u16,
    #[net(range = 0..=1023)]
    f: u16,
    #[net(range = 0..=1023)]
    g: u16,
    #[net(range = 0..=1023)]
    h: u16,
}

const VALUES: usize = 125_000;

#[test]
#[ignore = "a benchmark"]
fn bench_bitpack() {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_bitpack"));
    let mut v = || rng.range_u32(0..1024) as u16;
    let values: Vec<Packed> = (0..VALUES)
        .map(|_| Packed {
            a: v(),
            b: v(),
            c: v(),
            d: v(),
            e: v(),
            f: v(),
            g: v(),
            h: v(),
        })
        .collect();
    let mut buf = vec![0u8; VALUES * 10 + 16];
    let mut bits = 0;
    euc_verify_harness::bench::measure(concat!(env!("CARGO_PKG_NAME"), "::bench_bitpack"), || {
        let mut w = BitWriter::new(&mut buf);
        for value in &values {
            value.encode(&mut w).unwrap();
        }
        bits = w.bits_written();
        w.finish()
    });
    assert_eq!(bits, 10_000_000);
    let mut r = BitReader::new(&buf);
    for value in values.iter().take(1000) {
        assert_eq!(&Packed::decode(&mut r).unwrap(), value);
    }
}

/// The P3 load row (`load_16x60` in the module spec): a batched server and 16 real-UDP clients at
/// 60 Hz. Each tick every client sends two 800-byte unreliable messages and the server sends each
/// client two 1,000-byte ones, so the scheduler makes exactly two datagrams each way per client,
/// even at a 1,452-byte path MTU. Ticks run back to back with the send budgets lifted, so the
/// workload is the same every tick. Records the server's `poll` plus `flush` time per tick against
/// the module spec's 0.05 ms (hard limit 0.1 ms): 120 ticks of warm-up, then 600 measured. Before
/// each measured tick the bench waits, in a bounded loop of yields, until the IO threads hold
/// the tick's 32 datagrams. Clients run on the same thread, untimed.
#[test]
#[ignore = "a benchmark"]
fn bench_load_16x60() {
    const CLIENTS: usize = 16;
    const WARM_UP: usize = 120;
    const MEASURED: usize = 600;
    const UNRELIABLE: ChannelId = ChannelId(0);
    let mut server = Endpoint::bind_udp(
        EndpointDesc {
            config: TransportConfig {
                max_connections: CLIENTS as u32,
                ..TransportConfig::default()
            },
            ..EndpointDesc::server(PROTOCOL, layout(), server_key())
        },
        addr(0),
    )
    .unwrap();
    assert_eq!(server.socket_info().unwrap().backend, IoBackend::Batched);
    let saddr = server.local_addr();
    let start = NetInstant::now();
    let mut clients: Vec<Endpoint> = (0..CLIENTS)
        .map(|_| Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), addr(0)).unwrap())
        .collect();
    // One at a time: handshakes from one address are rate limited.
    let mut ev = TransportEvents::default();
    let mut ids = Vec::new();
    for (i, client) in clients.iter_mut().enumerate() {
        let id = client
            .connect(start, token_for(i as u64 + 1, saddr, start.as_secs(), 30))
            .unwrap();
        let mut steps = 0;
        while !client.connection(id).is_some_and(|c| c.is_connected()) {
            steps += 1;
            assert!(steps < 10_000, "client {i} did not connect");
            let now = NetInstant::now();
            client.flush(now).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            server.poll(now, &mut ev).unwrap();
            server.flush(now).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            client.poll(now, &mut ev).unwrap();
        }
        ids.push(id);
    }
    let peers: Vec<_> = server.connections().map(|c| c.id()).collect();
    assert_eq!(peers.len(), CLIENTS);
    // Ticks run back to back, faster than 60 Hz: lift the send budgets so every message goes.
    for id in &peers {
        server
            .connection_mut(*id)
            .unwrap()
            .set_send_budget(100_000_000);
    }
    for (c, id) in clients.iter_mut().zip(&ids) {
        c.connection_mut(*id).unwrap().set_send_budget(100_000_000);
    }
    let up = [7u8; 800];
    let down = [9u8; 1000];
    let tick = |server: &mut Endpoint, clients: &mut [Endpoint], ev: &mut TransportEvents| {
        let now = NetInstant::now();
        for (c, id) in clients.iter_mut().zip(&ids) {
            let conn = c.connection_mut(*id).unwrap();
            conn.send(UNRELIABLE, &up).unwrap();
            conn.send(UNRELIABLE, &up).unwrap();
            c.flush(now).unwrap();
        }
        let mut spins = 0;
        while server.queued_datagrams() < 2 * CLIENTS {
            spins += 1;
            assert!(spins < 50_000_000, "the tick's datagrams never arrived");
            std::thread::yield_now();
        }
        let before = server.counters();
        let started = Instant::now();
        server.poll(now, ev).unwrap();
        for id in &peers {
            let conn = server.connection_mut(*id).unwrap();
            conn.send(UNRELIABLE, &down).unwrap();
            conn.send(UNRELIABLE, &down).unwrap();
        }
        server.flush(now).unwrap();
        let took = started.elapsed();
        let after = server.counters();
        let received = after.datagrams_received - before.datagrams_received;
        let sent = after.datagrams_sent - before.datagrams_sent;
        // Each client reads its two messages before the next tick.
        let mut got = [0usize; CLIENTS];
        let mut spins = 0;
        while got.iter().any(|&n| n < 2) {
            spins += 1;
            assert!(spins < 50_000_000, "the server's datagrams never arrived");
            for (c, n) in clients.iter_mut().zip(&mut got) {
                c.poll(now, ev).unwrap();
                *n += ev.messages.len();
            }
            std::thread::yield_now();
        }
        (took, received, sent)
    };
    for _ in 0..WARM_UP {
        tick(&mut server, &mut clients, &mut ev);
    }
    let samples: Vec<f64> = (0..MEASURED)
        .map(|_| {
            let (took, received, sent) = tick(&mut server, &mut clients, &mut ev);
            assert!(
                received >= 2 * CLIENTS as u64,
                "received {received} datagrams"
            );
            assert!(sent >= 2 * CLIENTS as u64, "sent {sent} datagrams");
            took.as_secs_f64() * 1000.0
        })
        .collect();
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_load_16x60"),
        "ms",
        &samples,
    );
    let info = server.socket_info().unwrap();
    assert_eq!((info.io_dropped, info.send_dropped), (0, 0));
}

/// The bytes `bench_seal_send` and `bench_recv_open` time, as the module spec's rows say.
const DATAGRAM: usize = 1200;
/// Datagrams sealed or opened per untimed batch: at most the replay window, so every datagram
/// `bench_recv_open` opens is new to it (TRAN-11 review, R3).
const BATCH: usize = 1024;
/// Datagrams each bench times in all.
const TOTAL: usize = 102_400;
const UNRELIABLE: ChannelId = ChannelId(0);

/// A connected server and `clients` clients over [`MemNet`], which allocates nothing per
/// datagram, on a simulated clock. Congestion control is off and the send budgets are lifted,
/// so every queued message leaves at the next flush.
struct MemWorld {
    net: MemNet,
    server: Endpoint,
    clients: Vec<Endpoint>,
    /// Each client's connection, on the client.
    ids: Vec<ConnectionId>,
    /// Each client's connection, on the server, in client order.
    peers: Vec<ConnectionId>,
    now: NetInstant,
    ev: TransportEvents,
}

const SERVER: u16 = 40_000;

/// The median of samples in seconds, in microseconds, for people.
fn micros(samples: &[f64]) -> f64 {
    let mut v = samples.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2] * 1e6
}

impl MemWorld {
    fn new(clients: usize) -> Self {
        let net = MemNet::new(4 * BATCH);
        let config = TransportConfig {
            max_connections: clients as u32,
            cc_enabled: false,
            ..TransportConfig::default()
        };
        let server = Endpoint::new(
            EndpointDesc {
                config: config.clone(),
                ..EndpointDesc::server(PROTOCOL, layout(), server_key())
            },
            Box::new(net.socket(addr(SERVER))),
        )
        .unwrap();
        let start = NetInstant::from_secs(1_000);
        let mut world = Self {
            net,
            server,
            clients: Vec::new(),
            ids: Vec::new(),
            peers: Vec::new(),
            now: start,
            ev: TransportEvents::default(),
        };
        for i in 0..clients {
            let mut client = Endpoint::new(
                EndpointDesc {
                    config: config.clone(),
                    ..EndpointDesc::client(PROTOCOL, layout())
                },
                Box::new(world.net.socket(addr(41_000 + i as u16))),
            )
            .unwrap();
            let id = client
                .connect(
                    start,
                    token_for(i as u64 + 1, addr(SERVER), start.as_secs(), 30),
                )
                .unwrap();
            world.clients.push(client);
            world.ids.push(id);
        }
        // Handshakes from one address are rate limited, so step until all are connected.
        let mut steps = 0;
        while !world
            .clients
            .iter()
            .zip(&world.ids)
            .all(|(c, id)| c.connection(*id).is_some_and(|c| c.is_connected()))
        {
            steps += 1;
            assert!(steps < 100_000, "the clients did not connect");
            world.now = world.now.add_millis(10);
            world.exchange();
        }
        for client in 0..clients {
            let id = world
                .server
                .connections()
                .find(|c| c.client_id() == euc_transport::ClientId(client as u64 + 1))
                .map(|c| c.id())
                .unwrap();
            world.peers.push(id);
            world
                .server
                .connection_mut(id)
                .unwrap()
                .set_send_budget(u32::MAX);
            let cid = world.ids[client];
            world.clients[client]
                .connection_mut(cid)
                .unwrap()
                .set_send_budget(u32::MAX);
        }
        world
    }

    /// One untimed round: clients flush, the server polls and flushes, clients poll.
    fn exchange(&mut self) {
        let now = self.now;
        for c in &mut self.clients {
            c.flush(now).unwrap();
        }
        self.server.poll(now, &mut self.ev).unwrap();
        self.server.flush(now).unwrap();
        for c in &mut self.clients {
            c.poll(now, &mut self.ev).unwrap();
        }
    }

    /// The unreliable message size two of which fill one `DATAGRAM`-byte datagram from the
    /// server, found by sending a pair and reading the length. (One message alone cannot: an
    /// unreliable message is sized for `net.mtu_floor` with room for the IP and UDP headers.)
    fn message_for_datagram(&mut self) -> usize {
        let probe = 500;
        let at = addr(41_000);
        self.net.discard(at);
        self.now = self.now.add_micros(100);
        let peer = self.peers[0];
        self.server
            .connection_mut(peer)
            .unwrap()
            .send(UNRELIABLE, &vec![1u8; probe])
            .unwrap();
        self.server
            .connection_mut(peer)
            .unwrap()
            .send(UNRELIABLE, &vec![1u8; probe])
            .unwrap();
        self.server.flush(self.now).unwrap();
        let mut lengths = Vec::new();
        self.net.lengths(at, &mut lengths);
        let len = *lengths.iter().max().unwrap();
        self.net.discard(at);
        assert_eq!((DATAGRAM - len) % 2, 0);
        probe + (DATAGRAM - len) / 2
    }
}

/// The module spec's "Seal + send one 1,200 B datagram" row (target 1.2 µs, hard limit
/// 2.5 µs), with no syscall (TRAN-11 review, Q1): `Connection::send` and `Endpoint::flush` on
/// a connected server, which schedule, frame (two unreliable messages a datagram), write the
/// header, seal and hand each datagram to an IO that copies it into a preallocated slot. The syscall is a batch's and is reported apart
/// (`load_16x60_sans_io`). Batches of 1,024 datagrams, four per flush with the clock 100 µs on
/// between flushes, 102,400 in all; one sample per batch, in seconds per datagram. Between
/// batches, untimed, the client reads them and acks.
#[test]
#[ignore = "a benchmark"]
fn bench_seal_send() {
    let mut w = MemWorld::new(1);
    let size = w.message_for_datagram();
    let body = vec![5u8; size];
    let peer = w.peers[0];
    let client = addr(41_000);
    let mut lengths = Vec::new();
    let mut samples = Vec::new();
    for batch in 0..(TOTAL / BATCH + 1) {
        let started = Instant::now();
        for _ in 0..BATCH / 4 {
            w.now = w.now.add_micros(100);
            let conn = w.server.connection_mut(peer).unwrap();
            for _ in 0..8 {
                conn.send(UNRELIABLE, &body).unwrap();
            }
            w.server.flush(w.now).unwrap();
        }
        let took = started.elapsed().as_secs_f64();
        w.net.lengths(client, &mut lengths);
        let full = lengths.iter().filter(|&&n| n == DATAGRAM).count();
        assert!(
            full >= BATCH,
            "{full} of {} datagrams were {DATAGRAM} B",
            lengths.len()
        );
        if batch > 0 {
            samples.push(took / lengths.len() as f64);
        }
        w.exchange();
    }
    assert_eq!(w.net.dropped(client), 0);
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_seal_send"),
        "s",
        &samples,
    );
    println!(
        "bench_seal_send: median {:.3} µs a datagram",
        micros(&samples)
    );
}

/// The module spec's "Receive + open + ack-process one datagram" row (target 1.5 µs, hard
/// limit 3 µs): the server endpoint's whole receive path for `DATAGRAM`-byte datagrams
/// (classification, ban and rate checks, connection lookup, replay check, open, ack processing
/// and delivery), with no syscall. Each batch of 1,024 is sealed by the client untimed, with
/// increasing sequences, so every datagram is new to the replay window (TRAN-11 review, R3),
/// then one timed `poll` opens all of them. 102,400 in all; every one must be delivered. One
/// sample per batch, in seconds per datagram.
#[test]
#[ignore = "a benchmark"]
fn bench_recv_open() {
    let mut w = MemWorld::new(1);
    let size = w.message_for_datagram();
    let body = vec![6u8; size];
    let id = w.ids[0];
    let mut samples = Vec::new();
    let mut lengths = Vec::new();
    let mut delivered = 0usize;
    let mut sent = 0usize;
    for batch in 0..(TOTAL / BATCH + 1) {
        for _ in 0..BATCH / 4 {
            w.now = w.now.add_micros(100);
            let conn = w.clients[0].connection_mut(id).unwrap();
            for _ in 0..8 {
                conn.send(UNRELIABLE, &body).unwrap();
            }
            w.clients[0].flush(w.now).unwrap();
        }
        w.net.lengths(addr(SERVER), &mut lengths);
        let full = lengths.iter().filter(|&&n| n == DATAGRAM).count();
        assert!(
            full >= BATCH,
            "{full} of {} datagrams were {DATAGRAM} B",
            lengths.len()
        );
        let before = w.server.counters().datagrams_received;
        let started = Instant::now();
        w.server.poll(w.now, &mut w.ev).unwrap();
        let took = started.elapsed().as_secs_f64();
        let received = (w.server.counters().datagrams_received - before) as usize;
        assert_eq!(received, lengths.len());
        let messages =
            w.ev.messages
                .iter()
                .filter(|m| m.channel == UNRELIABLE)
                .count();
        assert_eq!(
            messages,
            2 * full,
            "batch {batch}: every message is delivered"
        );
        if batch > 0 {
            samples.push(took / received as f64);
            delivered += messages / 2;
            sent += full;
        }
        w.server.flush(w.now).unwrap();
        w.clients[0].poll(w.now, &mut w.ev).unwrap();
    }
    assert_eq!(delivered, sent);
    assert!(sent >= TOTAL);
    let stats = w.server.connection(w.peers[0]).unwrap().stats();
    assert_eq!((stats.malformed_packets, stats.replays_rejected), (0, 0));
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_recv_open"),
        "s",
        &samples,
    );
    println!(
        "bench_recv_open: median {:.3} µs a datagram",
        micros(&samples)
    );
}

/// `PacketKey` seal and open alone at 64, 1,000 and 1,200 B, next to RustCrypto's
/// ChaCha20-Poly1305 (the backend before TRAN-11) on the same bytes. Printed for the PR and the
/// row proposal, not recorded: no row reads it.
#[test]
#[ignore = "a benchmark"]
fn bench_packet_key_alone() {
    use chacha20poly1305::aead::inout::InOutBuf;
    use chacha20poly1305::{AeadInOut, ChaCha20Poly1305, KeyInit};
    const ROUNDS: usize = 200_000;
    let key = Key::derive("euc bench", b"packet key");
    let ours = PacketKey::new(&key);
    let raw = Key::derive("euc bench", b"packet key");
    let theirs = ChaCha20Poly1305::new(&chacha20poly1305::Key::from(raw.0));
    let aad = [3u8; 18];
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2] * 1e6
    };
    for len in [64usize, 1000, 1200] {
        let mut body = vec![7u8; len];
        let time = |f: &mut dyn FnMut(u64)| {
            (0..15)
                .map(|_| {
                    let started = Instant::now();
                    for seq in 0..ROUNDS as u64 {
                        f(seq);
                    }
                    started.elapsed().as_secs_f64() / ROUNDS as f64
                })
                .collect::<Vec<_>>()
        };
        let seal = median(time(&mut |seq| {
            std::hint::black_box(ours.seal(seq, 5, Direction::ServerToClient, &aad, &mut body));
        }));
        let tag = ours
            .seal(9, 5, Direction::ServerToClient, &aad, &mut body)
            .unwrap();
        let sealed = body.clone();
        let open = median(time(&mut |_| {
            body.copy_from_slice(&sealed);
            std::hint::black_box(ours.open(9, 5, Direction::ServerToClient, &aad, &mut body, &tag));
        }));
        let copy = median(time(&mut |_| {
            body.copy_from_slice(&sealed);
            std::hint::black_box(&body);
        }));
        let old = median(time(&mut |seq| {
            let mut n = [0u8; 12];
            n[..8].copy_from_slice(&seq.to_le_bytes());
            let _ = std::hint::black_box(theirs.encrypt_inout_detached(
                &chacha20poly1305::Nonce::from(n),
                &aad,
                InOutBuf::from(&mut body[..]),
            ));
        }));
        let old_tag = theirs
            .encrypt_inout_detached(
                &chacha20poly1305::Nonce::from([9u8; 12]),
                &aad,
                InOutBuf::from(&mut body[..]),
            )
            .unwrap();
        let old_sealed = body.clone();
        let old_open = median(time(&mut |_| {
            body.copy_from_slice(&old_sealed);
            let _ = std::hint::black_box(theirs.decrypt_inout_detached(
                &chacha20poly1305::Nonce::from([9u8; 12]),
                &aad,
                InOutBuf::from(&mut body[..]),
                &old_tag,
            ));
        }));
        println!(
            "PacketKey {len} B: ring seal {seal:.3} µs, open {:.3} µs; RustCrypto seal {old:.3} µs, open {:.3} µs",
            open - copy,
            old_open - copy
        );
    }
}

/// `bench_load_16x60`'s workload over [`MemNet`], with no syscalls (TRAN-11 review, R4): the
/// server's `poll` and `flush` per tick apart. Its difference from `bench_load_16x60`'s real-UDP
/// tick is the syscall share. Printed for the row proposal, not recorded.
#[test]
#[ignore = "a benchmark"]
fn bench_load_16x60_sans_io() {
    const CLIENTS: usize = 16;
    let mut w = MemWorld::new(CLIENTS);
    let up = [7u8; 800];
    let down = [9u8; 1000];
    let (mut polls, mut flushes) = (Vec::new(), Vec::new());
    for tick in 0..720 {
        w.now = w.now.add_micros(16_667);
        let now = w.now;
        for (c, id) in w.clients.iter_mut().zip(&w.ids) {
            let conn = c.connection_mut(*id).unwrap();
            conn.send(UNRELIABLE, &up).unwrap();
            conn.send(UNRELIABLE, &up).unwrap();
            c.flush(now).unwrap();
        }
        assert!(w.net.queued(addr(SERVER)) >= 2 * CLIENTS);
        let started = Instant::now();
        w.server.poll(now, &mut w.ev).unwrap();
        let polled = started.elapsed();
        assert!(w.ev.messages.len() >= 2 * CLIENTS);
        let started = Instant::now();
        for id in &w.peers {
            let conn = w.server.connection_mut(*id).unwrap();
            conn.send(UNRELIABLE, &down).unwrap();
            conn.send(UNRELIABLE, &down).unwrap();
        }
        w.server.flush(now).unwrap();
        let flushed = started.elapsed();
        for c in &mut w.clients {
            c.poll(now, &mut w.ev).unwrap();
            assert!(w.ev.messages.len() >= 2);
        }
        if tick >= 120 {
            polls.push(polled.as_secs_f64() * 1000.0);
            flushes.push(flushed.as_secs_f64() * 1000.0);
        }
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (p, f) = (median(polls), median(flushes));
    println!(
        "load_16x60 sans-IO: poll {p:.4} ms, flush {f:.4} ms, tick {:.4} ms (median of 600)",
        p + f
    );
}
