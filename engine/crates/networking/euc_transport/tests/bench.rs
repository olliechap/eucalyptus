//! Benchmarks the perf gate reads (`cargo test --release -p euc_transport -- --ignored bench_`),
//! and load tests (`-- --ignored load_`).

mod common;

use std::time::{Duration, Instant};

use common::{addr, layout, server_key, token_for, PROTOCOL};
use euc_math::{Rng, StreamId};
use euc_transport::{
    BitReader, BitWriter, ChannelId, Endpoint, EndpointDesc, IoBackend, NetCodec, NetInstant,
    TransportConfig, TransportEvents,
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
