//! The phase 3 loopback demo: a server and two clients exchange input frames and a toy state
//! at 60 Hz for ten simulated seconds, over the conditioned loopback and over real UDP.
//!
//! Clients send each tick's `InputFrame` with the two before it (redundancy against loss) on an
//! unreliable channel. The server simulates two dots from those inputs and sends a quantised
//! snapshot every tick on a sequenced channel, plus a reliable "score" event every second.

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;

use common::*;
use euc_input::{InputFrame, InputSchema, ViewAngles, INPUT_SCHEMA_NAME};
use euc_math::{BitReader, BitWriter, Rng, StreamId};
use euc_platform::DeviceKind;
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const SNAPSHOT: ChannelId = ChannelId(1);
const EVENTS: ChannelId = ChannelId(2);
const TICK_US: u64 = 16_667;
const TICKS: u64 = 600;
const REDUNDANCY: usize = 3;

fn schema() -> InputSchema {
    InputSchema::new(&["fire", "jump", "use"], &[("move_x", 8), ("move_y", 8)]).unwrap()
}

/// `common::layout()`'s channels plus the input schema both ends must agree on (INPUT-09), as
/// netcode builds its layouts. `common::layout()` itself stays as it is: the packet-log golden
/// prints its hash.
fn demo_layout() -> ChannelLayout {
    let mut b = ChannelLayout::builder();
    for c in layout().channels() {
        b = b.desc(c.clone());
    }
    b.schema(INPUT_SCHEMA_NAME, schema().hash())
        .build()
        .unwrap()
}

#[derive(Debug, Default, PartialEq)]
struct Report {
    /// Per client: input ticks sent after connecting, and how many reached the server.
    inputs_sent: Vec<u64>,
    inputs_received: Vec<u64>,
    snapshots_sent: u64,
    snapshots_received: Vec<u64>,
    events_received: Vec<Vec<u32>>,
    /// Per client, UDP payload bytes per second each way over the run.
    up_bytes_per_sec: Vec<f64>,
    down_bytes_per_sec: Vec<f64>,
    srtt_ms: Vec<f32>,
    digest: u64,
}

struct Endpoints {
    server: Endpoint,
    clients: Vec<Endpoint>,
}

fn conditioner(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 40.0,
            jitter: JitterModel::Normal { sigma_ms: 5.0 },
            loss: LossModel::Random { p: 0.02 },
            reorder_p: 0.005,
            ..LinkModel::default()
        },
        seed,
    )
}

fn loopback(seed: u64) -> Endpoints {
    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, demo_layout(), server_key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"demo"));
    sdesc.server_info = 60;
    let server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
    let clients = (0..2)
        .map(|i| {
            let mut desc = EndpointDesc::client(PROTOCOL, demo_layout());
            desc.conditioner = Some(conditioner(seed + i));
            Endpoint::loopback(desc, &net, addr(41_000 + i as u16)).unwrap()
        })
        .collect();
    Endpoints { server, clients }
}

fn udp(seed: u64) -> Endpoints {
    let mut sdesc = EndpointDesc::server(PROTOCOL, demo_layout(), server_key());
    sdesc.server_info = 60;
    // The simulated clock outruns the wall clock, and the IO threads' per-source budget refills
    // by the wall clock (TRAN-17): lift its rate so the demo's clients are never shed.
    sdesc.config.recv_datagrams_per_s = 100_000;
    sdesc.config.recv_burst = 25_000;
    let server = Endpoint::bind_udp(sdesc, addr(0)).unwrap();
    let clients = (0..2)
        .map(|i| {
            let mut desc = EndpointDesc::client(PROTOCOL, demo_layout());
            desc.conditioner = Some(conditioner(seed + i));
            Endpoint::bind_udp(desc, addr(0)).unwrap()
        })
        .collect();
    Endpoints { server, clients }
}

fn frame_for(rng: &mut Rng, tick: u64) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    f.buttons = u64::from(rng.next_u32() & 0b111);
    f.axes = vec![rng.f32() * 2.0 - 1.0, rng.f32() * 2.0 - 1.0];
    f.view = ViewAngles {
        yaw: tick as f32 * 0.01,
        pitch: 0.0,
    };
    f.device_kind = DeviceKind::Gamepad;
    f
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// Over real UDP, waits until the server's IO threads hold every datagram the clients' links
/// handed to their sockets. Five seconds of wall time without them is a datagram the OS lost on
/// localhost, and fails the test.
///
/// TRAN-16: the simulated clock does not wait for the OS. On a loaded machine the server's IO
/// threads were descheduled while the loop ran on, so the last ticks' inputs were still in the
/// socket when the run ended (ticks 568 to 599 of both clients, with `io_dropped` 0 and no
/// conditioner loss beyond its 2%), and the run counted them lost. Inputs reach the server
/// late in wall time, never lost by the transport, so this waits for the OS rather than
/// loosening the count.
fn wait_for_server_io(eps: &Endpoints) {
    let handed: u64 = eps
        .clients
        .iter()
        .map(|c| {
            let up = c.link_stats().map_or(0, |(up, _)| up.delivered);
            up - c.socket_info().map_or(0, |s| s.send_dropped)
        })
        .sum();
    let start = std::time::Instant::now();
    loop {
        let held = eps.server.counters().datagrams_received + eps.server.queued_datagrams() as u64;
        if held >= handed {
            return;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "the server's sockets lost {} of {handed} datagrams sent on localhost",
            handed - held
        );
        std::thread::yield_now();
    }
}

fn run(mut eps: Endpoints, seed: u64, udp: bool) -> Report {
    let schema = schema();
    let saddr: SocketAddr = eps.server.local_addr();
    let start = START;
    let ids: Vec<ConnectionId> = eps
        .clients
        .iter_mut()
        .enumerate()
        .map(|(i, c)| {
            c.connect(start, token_for(i as u64 + 1, saddr, start.as_secs(), 30))
                .unwrap()
        })
        .collect();
    let mut rngs: Vec<Rng> = (0..2)
        .map(|i| Rng::stream(seed, StreamId(100 + i)))
        .collect();
    let mut history: Vec<Vec<InputFrame>> = vec![Vec::new(); 2];
    // Server side: per client id, the frames received by tick.
    let mut received: BTreeMap<u64, BTreeMap<u64, InputFrame>> = BTreeMap::new();
    let mut positions: BTreeMap<u64, (f32, f32)> = BTreeMap::new();
    let mut last_snapshot: Vec<Option<u32>> = vec![None; 2];
    let mut report = Report {
        inputs_sent: vec![0; 2],
        inputs_received: vec![0; 2],
        snapshots_received: vec![0; 2],
        events_received: vec![Vec::new(); 2],
        ..Report::default()
    };
    let mut digest = 0xcbf2_9ce4_8422_2325u64;
    let mut sev = TransportEvents::default();
    let mut cev = TransportEvents::default();
    let mut score = 0u32;
    let mut connected_at: Option<NetInstant> = None;

    for tick in 0..TICKS + 60 {
        let now = start.add_micros(tick * TICK_US);
        let sending = tick < TICKS;
        // Clients: receive, then produce and send this tick's input.
        for (i, c) in eps.clients.iter_mut().enumerate() {
            if udp {
                // Give the OS a moment to hand over localhost datagrams.
                std::thread::yield_now();
            }
            c.poll(now, &mut cev).unwrap();
            for m in &cev.messages {
                fnv(&mut digest, &m.payload);
                match m.channel {
                    SNAPSHOT => {
                        let t = u32::from_le_bytes([
                            m.payload[0],
                            m.payload[1],
                            m.payload[2],
                            m.payload[3],
                        ]);
                        assert!(
                            last_snapshot[i].is_none_or(|l| t > l),
                            "snapshot went backwards"
                        );
                        last_snapshot[i] = Some(t);
                        report.snapshots_received[i] += 1;
                    }
                    EVENTS => {
                        report.events_received[i].push(u32::from_le_bytes([
                            m.payload[0],
                            m.payload[1],
                            m.payload[2],
                            m.payload[3],
                        ]));
                    }
                    _ => {}
                }
            }
            let Some(conn) = c.connection_mut(ids[i]).filter(|c| c.is_connected()) else {
                continue;
            };
            if sending {
                let frame = frame_for(&mut rngs[i], tick);
                history[i].push(frame);
                report.inputs_sent[i] += 1;
            } else if tick >= TICKS + REDUNDANCY as u64 {
                continue;
            }
            // After the last tick, the final window goes out a few more times, as netcode
            // keeps sending inputs while it runs.
            let h = &history[i];
            if h.is_empty() {
                continue;
            }
            let window = &h[h.len().saturating_sub(REDUNDANCY)..];
            let mut buf = [0u8; 128];
            let mut w = BitWriter::new(&mut buf);
            InputFrame::write_redundant(window, None, &mut w, &schema).unwrap();
            let used = w.finish();
            conn.send(INPUT, &buf[..used]).unwrap();
        }
        for c in eps.clients.iter_mut() {
            c.flush(now).unwrap();
        }

        // Server: receive inputs, simulate, send state.
        if udp {
            wait_for_server_io(&eps);
        }
        eps.server.poll(now, &mut sev).unwrap();
        for m in &sev.messages {
            fnv(&mut digest, &m.payload);
            if m.channel != INPUT {
                continue;
            }
            let client = eps
                .server
                .connection(m.connection)
                .map_or(0, |c| c.client_id().0);
            let mut r = BitReader::new(&m.payload);
            let frames = InputFrame::read_redundant(None, &mut r, &schema).expect("input decodes");
            let store = received.entry(client).or_default();
            for f in frames {
                store.entry(f.tick).or_insert(f);
            }
        }
        if connected_at.is_none() && eps.server.connected_count() == 2 {
            connected_at = Some(now);
        }
        for (&client, frames) in &received {
            let p = positions.entry(client).or_insert((0.0, 0.0));
            if let Some(f) = frames.range(..=tick).next_back().map(|(_, f)| f) {
                p.0 += f.axes[0] * 0.1;
                p.1 += f.axes[1] * 0.1;
            }
        }
        if sending {
            let mut snap = [0u8; 64];
            let mut w = BitWriter::new(&mut snap);
            w.write_bits(tick, 32).unwrap();
            for (&client, &(x, y)) in &positions {
                w.write_bits(client, 8).unwrap();
                w.write_quantized_f32(x, -512.0, 512.0, 18).unwrap();
                w.write_quantized_f32(y, -512.0, 512.0, 18).unwrap();
            }
            let used = w.finish();
            let ids: Vec<ConnectionId> = eps.server.connections().map(|c| c.id()).collect();
            let event = tick % 60 == 30;
            if event {
                score += 1;
            }
            for id in ids {
                let Some(conn) = eps.server.connection_mut(id).filter(|c| c.is_connected()) else {
                    continue;
                };
                conn.send(SNAPSHOT, &snap[..used]).unwrap();
                if event {
                    conn.send(EVENTS, &score.to_le_bytes()).unwrap();
                }
                report.snapshots_sent += 1;
            }
        }
        eps.server.flush(now).unwrap();
    }

    // Every frame the server holds equals what the client sent, after quantisation.
    for (i, sent) in history.iter().enumerate() {
        let store = received.get(&(i as u64 + 1)).cloned().unwrap_or_default();
        for f in sent {
            if let Some(got) = store.get(&f.tick) {
                assert_eq!(*got, f.quantized(&schema), "client {i} tick {}", f.tick);
            }
        }
        report.inputs_received[i] =
            sent.iter().filter(|f| store.contains_key(&f.tick)).count() as u64;
    }
    let secs =
        TICKS.saturating_sub(connected_at.map_or(0, |t| t.since(start) / TICK_US)) as f64 / 60.0;
    for (i, c) in eps.clients.iter().enumerate() {
        let s = c.connection(ids[i]).unwrap().stats();
        report.up_bytes_per_sec.push(s.bytes_sent as f64 / secs);
        report
            .down_bytes_per_sec
            .push(s.bytes_received as f64 / secs);
        report.srtt_ms.push(s.srtt_ms);
        fnv(&mut digest, &s.bytes_sent.to_le_bytes());
        fnv(&mut digest, &s.packets_received.to_le_bytes());
    }
    report.digest = digest;
    report
}

fn check(report: &Report, label: &str) {
    println!("{label}: {report:#?}");
    for i in 0..2 {
        assert!(
            report.inputs_sent[i] > 500,
            "{label}: client {i} connected late"
        );
        // Three frames per packet against 2% loss: every tick's input arrives. Over real UDP
        // that holds on a loaded machine because the loop waits for the server's IO threads
        // (`wait_for_server_io`, TRAN-16).
        assert_eq!(
            report.inputs_received[i], report.inputs_sent[i],
            "{label}: client {i} lost inputs"
        );
        assert!(
            report.snapshots_received[i] as f64 >= report.inputs_sent[i] as f64 * 0.95,
            "{label}: client {i} saw {} snapshots",
            report.snapshots_received[i]
        );
        let events = &report.events_received[i];
        assert!(events.len() >= 9, "{label}: {events:?}");
        assert!(
            events.windows(2).all(|w| w[1] == w[0] + 1),
            "{label}: events out of order {events:?}"
        );
        // Phase 3 budgets: 8 KB/s up and 24 KB/s down per client.
        assert!(
            report.up_bytes_per_sec[i] < 8.0 * 1024.0,
            "{label}: up {}",
            report.up_bytes_per_sec[i]
        );
        assert!(
            report.down_bytes_per_sec[i] < 24.0 * 1024.0,
            "{label}: down {}",
            report.down_bytes_per_sec[i]
        );
        assert!(
            report.srtt_ms[i] > 70.0 && report.srtt_ms[i] < 150.0,
            "{label}: srtt {}",
            report.srtt_ms[i]
        );
    }
}

#[test]
fn two_clients_and_a_server_over_the_conditioned_loopback() {
    let a = run(loopback(21), 21, false);
    check(&a, "loopback");
    let b = run(loopback(21), 21, false);
    assert_eq!(a, b, "the same seed must give the same run");
    let c = run(loopback(22), 22, false);
    assert_ne!(a.digest, c.digest);
}

#[test]
fn two_clients_and_a_server_over_real_udp() {
    let report = run(udp(31), 31, true);
    check(&report, "udp");
}
