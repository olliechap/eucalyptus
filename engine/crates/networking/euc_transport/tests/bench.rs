//! Benchmarks the perf gate reads (`cargo test --release -p euc_transport -- --ignored bench_`),
//! and load tests (`-- --ignored load_`).

mod common;

use std::time::{Duration, Instant};

use common::mem::{MemWorld, DATAGRAM, SERVER};
use common::{addr, layout, server_key, token_for, PROTOCOL};
use euc_math::{Rng, StreamId};
use euc_transport::{
    BitReader, BitWriter, ChannelId, Direction, Endpoint, EndpointDesc, IoBackend, Key, NetCodec,
    NetInstant, PacketKey, TransportConfig, TransportEvents,
};

/// UDP datagrams the OS dropped with a socket's receive buffer full, machine-wide (Linux), from
/// `/proc/net/snmp`.
fn os_rcvbuf_errors() -> Option<u64> {
    let snmp = std::fs::read_to_string("/proc/net/snmp").ok()?;
    let mut udp = snmp.lines().filter(|l| l.starts_with("Udp:"));
    let (names, values) = (udp.next()?, udp.next()?);
    let at = names.split_whitespace().position(|n| n == "RcvbufErrors")?;
    values.split_whitespace().nth(at)?.parse().ok()
}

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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    const CLIENTS: usize = 16;
    const WARM_UP: usize = 120;
    const MEASURED: usize = 600;
    const UNRELIABLE: ChannelId = ChannelId(0);
    let mut server = Endpoint::bind_udp(
        EndpointDesc {
            config: TransportConfig {
                max_connections: CLIENTS as u32,
                // Ticks run back to back, faster than 60 Hz: lift the receive budgets too
                // (TRAN-17), so no datagram is shed.
                recv_datagrams_per_s: 100_000,
                recv_burst: 25_000,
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

/// Datagrams sealed or opened per untimed batch: at most the replay window, so every datagram
/// `bench_recv_open` opens is new to it (TRAN-11 review, R3).
const BATCH: usize = 1024;
/// Datagrams each bench times in all.
const TOTAL: usize = 102_400;
const UNRELIABLE: ChannelId = ChannelId(0);

/// The median of samples in seconds, in microseconds, for people.
fn micros(samples: &[f64]) -> f64 {
    let mut v = samples.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2] * 1e6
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // Each batch arrives in 25.6 ms of simulated time (40,000 a second), over the default
    // per-connection receive budget (TRAN-17), which would drop half of it unopened. The budget
    // is set to `net.recv_datagrams_per_s`' maximum, with the burst the setting derives from
    // it, and is still checked for every datagram; the bench asserts nothing was dropped.
    let mut w = MemWorld::with_config(1, |c| {
        c.recv_datagrams_per_s = 100_000;
        c.recv_burst = 25_000;
    });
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
        let counters = w.server.counters();
        assert_eq!(
            (counters.rate_limited_drops, counters.flood_drops),
            (0, 0),
            "batch {batch}: nothing is dropped over the receive budget"
        );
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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

/// A connect token for 30 s whose connection times out after 60 s of silence, not the tests' 0.
fn long_token(
    client: u64,
    server: std::net::SocketAddr,
    created: u64,
) -> euc_transport::ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    euc_transport::TokenMinter::new(PROTOCOL, server_key())
        .mint(euc_transport::TokenParams {
            client_id: euc_transport::ClientId(client),
            server_addrs: vec![server],
            created,
            expires: created + 30,
            timeout_s: 60,
            user_data: [0; euc_transport::USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// TRAN-19 review F6: the endpoint's cost a 60 Hz tick when connected traffic fills the larger
/// inbox. One IO thread (every platform but Linux and Android), the default 150 connections, each
/// sending 33 input datagrams a tick (1,980 a second, just under `net.recv_datagrams_per_s`), so
/// about 4,950 datagrams a tick reach the endpoint and are opened. Reports the server's poll and
/// flush per tick (median, p99, worst) against the 12 ms P6 server tick, and every drop stage.
#[test]
#[ignore = "a benchmark"]
fn bench_full_inbox_150_udp() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    const CLIENTS: usize = 150;
    const PER_TICK: usize = 33;
    const TICK_US: u64 = 16_667;
    let local = addr(0);
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    desc.config.io_backend = IoBackend::Batched;
    desc.config.io_threads = 1;
    desc.config.max_connections = CLIENTS as u32;
    let mut server = Endpoint::bind_udp(desc, local).unwrap();
    let to = server.local_addr();
    let mut now = common::START;
    let mut clients: Vec<(Endpoint, euc_transport::ConnectionId, TransportEvents)> = (0..CLIENTS)
        .map(|i| {
            let mut c =
                Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), local).unwrap();
            let id = c
                .connect(now, long_token(i as u64 + 1, to, now.as_secs()))
                .unwrap();
            (c, id, TransportEvents::default())
        })
        .collect();
    let mut sev = TransportEvents::default();
    for _ in 0..4000 {
        now = now.add_micros(TICK_US);
        for (c, _, ev) in &mut clients {
            c.flush(now).unwrap();
            c.poll(now, ev).unwrap();
        }
        std::thread::sleep(Duration::from_micros(500));
        server.poll(now, &mut sev).unwrap();
        server.flush(now).unwrap();
        if server.connected_count() == CLIENTS
            && clients
                .iter()
                .all(|(c, id, _)| c.connection(*id).is_some_and(|c| c.is_connected()))
        {
            break;
        }
    }
    assert_eq!(
        server.connected_count(),
        CLIENTS,
        "every client connected: {:?}",
        server.counters()
    );
    for (c, id, _) in &mut clients {
        c.connection_mut(*id).unwrap().set_send_budget(u32::MAX);
    }
    let input = ChannelId(0);
    let info = server.socket_info().unwrap();
    let os_before = os_rcvbuf_errors();
    let counters_before = server.counters();
    let (mut times, mut messages, mut late_settles) = (Vec::new(), 0u64, 0u32);
    let mut queued_at_poll = Vec::new();
    for tick in 0..660u32 {
        now = now.add_micros(TICK_US);
        let payload = tick.to_le_bytes();
        let mut sent = 0u64;
        for (c, id, ev) in &mut clients {
            for _ in 0..PER_TICK {
                let _ = c.connection_mut(*id).unwrap().send(input, &payload);
                c.flush(now).unwrap();
                sent += 1;
            }
            c.poll(now, ev).unwrap();
        }
        // Waits (wall time, at most 100 ms) for the IO thread to queue what was sent.
        #[allow(clippy::disallowed_methods)]
        let start = Instant::now();
        while (server.queued_datagrams() as u64) < sent {
            if start.elapsed() > Duration::from_millis(100) {
                late_settles += 1;
                break;
            }
            std::thread::yield_now();
        }
        queued_at_poll.push(server.queued_datagrams());
        #[allow(clippy::disallowed_methods)]
        let start = Instant::now();
        server.poll(now, &mut sev).unwrap();
        server.flush(now).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        // The first 60 ticks warm up.
        if tick >= 60 {
            times.push(ms);
            messages += sev.messages.iter().filter(|m| m.channel == input).count() as u64;
        }
    }
    let after = server.socket_info().unwrap();
    let counters = server.counters();
    times.sort_by(f64::total_cmp);
    let pick = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    queued_at_poll.sort_unstable();
    println!(
        "full inbox bench, batched UDP, one IO thread of {} slots ({:.1} MB), {CLIENTS} connected \
         clients x {PER_TICK} datagrams a 60 Hz tick: server poll and flush median {:.3} ms, p99 \
         {:.3} ms, worst {:.3} ms over {} ticks (the P6 server tick is 12 ms); {:.0} input \
         messages a tick; datagrams queued at the poll median {}, most {}; settles that ran out \
         at 100 ms: {late_settles}. Drops: OS receive buffer {} (machine-wide), per-source {}, \
         unconfirmed IP {}, unconfirmed share {}, inbox full {}, endpoint over the per-connection \
         budget {}, AEAD or parse {}; the receive buffer the OS kept {} KB",
        info.io_slots,
        (info.io_slots * 1500) as f64 / 1e6,
        pick(0.5),
        pick(0.99),
        times[times.len() - 1],
        times.len(),
        messages as f64 / times.len() as f64,
        queued_at_poll[queued_at_poll.len() / 2],
        queued_at_poll[queued_at_poll.len() - 1],
        os_rcvbuf_errors()
            .zip(os_before)
            .map_or("n/a".into(), |(a, b)| (a - b).to_string()),
        after.io_source_drops - info.io_source_drops,
        after.io_unconfirmed_drops - info.io_unconfirmed_drops,
        after.io_unconfirmed_cap_drops - info.io_unconfirmed_cap_drops,
        after.io_dropped - info.io_dropped,
        counters.flood_drops - counters_before.flood_drops,
        counters.malformed_packets - counters_before.malformed_packets,
        info.recv_buffer / 1024,
    );
}
