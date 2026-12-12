mod common;

use common::*;
use euc_input::{InputSchema, INPUT_SCHEMA_NAME};
use euc_math::{Rng, StreamId};
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const SNAPSHOT: ChannelId = ChannelId(1);
const EVENTS: ChannelId = ChannelId(2);
const BLOBS: ChannelId = ChannelId(3);

fn connected(clients: usize, conditioner: Option<NetConditioner>) -> World {
    let mut w = World::new(clients, conditioner);
    w.run(3_000, 5);
    assert!(w.all_connected(), "handshake did not finish");
    w
}

#[test]
fn the_handshake_connects_in_two_round_trips() {
    let mut w = World::new(1, Some(lossy(0.0, 25.0, 0.0, 1)));
    let mut connected_at = None;
    for ms in 1..=1000 {
        w.now = START.add_millis(ms);
        w.step();
        if connected_at.is_none() && w.all_connected() {
            connected_at = Some(ms);
        }
    }
    // Request, challenge, response, connected: two round trips of about 50 ms plus jitter.
    let at = connected_at.unwrap();
    assert!((95..=140).contains(&at), "connected after {at} ms");
    let server_side: Vec<_> = w
        .server_events
        .iter()
        .flat_map(|e| e.connected.clone())
        .collect();
    assert_eq!(server_side.len(), 1);
    let client_side: Vec<_> = w.client_events[0]
        .iter()
        .flat_map(|e| e.connected.clone())
        .collect();
    assert_eq!(client_side, vec![w.ids[0]]);
    let s = w.server_conn_of(1);
    assert_eq!(s.client_id(), ClientId(1));
    assert_eq!(s.user_data()[0], 1);
    assert_eq!(w.client_conn(0).server_info(), 60);
    assert_eq!(w.server.counters().challenges_sent, 1);
}

fn send_stream(w: &mut World, rng: &mut Rng, n: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut sent_ordered = Vec::new();
    let mut sent_unordered = Vec::new();
    let mut i = 0;
    while i < n {
        for _ in 0..4 {
            if i >= n {
                break;
            }
            let len = match rng.range_u32(0..10) {
                0 => rng.range_u32(2_000..20_000),
                _ => rng.range_u32(4..300),
            } as usize;
            let mut msg = vec![0u8; len];
            msg[..4].copy_from_slice(&(i as u32).to_le_bytes());
            for b in &mut msg[4..] {
                *b = rng.next_u32() as u8;
            }
            let ch = if i % 3 == 0 { BLOBS } else { EVENTS };
            match w.client_conn(0).send(ch, &msg) {
                Ok(_) => {
                    if ch == EVENTS {
                        sent_ordered.push(msg);
                    } else {
                        sent_unordered.push(msg);
                    }
                    i += 1;
                }
                Err(SendError::WouldBlock) => break,
                Err(e) => panic!("{e}"),
            }
        }
        w.run(16, 16);
    }
    w.run(8_000, 16);
    (sent_ordered, sent_unordered)
}

#[test]
fn reliable_channels_deliver_exactly_once_under_20_percent_loss_and_reordering() {
    let mut w = connected(1, Some(lossy(0.2, 30.0, 0.1, 9)));
    let mut rng = Rng::stream(5, StreamId::from_name("reliable"));
    let (ordered, unordered) = send_stream(&mut w, &mut rng, 600);
    assert_eq!(w.server_messages(EVENTS), ordered, "ordered channel");
    let mut got = w.server_messages(BLOBS);
    let mut want = unordered.clone();
    got.sort();
    want.sort();
    assert_eq!(got, want, "unordered channel");
    let link = w.clients[0].link_stats().unwrap();
    assert!(link.0.lost > 100 && link.0.reordered > 50, "{link:?}");
    let stats = w.client_conn(0).stats().clone();
    assert!(stats.per_channel[2].resends > 0);
    assert_eq!(stats.unacked_reliable_bytes, 0);
    assert!(w.client_conn(0).stats().loss_ratio < 0.5);
}

#[test]
fn sequenced_never_goes_backwards_and_unreliable_never_duplicates() {
    let mut cond = lossy(0.1, 20.0, 0.2, 3);
    cond.upstream.duplicate_p = 0.2;
    cond.downstream.duplicate_p = 0.2;
    let mut w = connected(1, Some(cond));
    for tick in 0u32..600 {
        let conn = w.server_conn_of(1);
        conn.send(SNAPSHOT, &tick.to_le_bytes()).unwrap();
        conn.send(INPUT, &tick.to_le_bytes()).unwrap();
        w.run(16, 16);
    }
    w.run(1_000, 16);
    let snaps: Vec<u32> = w
        .client_messages(0, SNAPSHOT)
        .iter()
        .map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]]))
        .collect();
    assert!(snaps.windows(2).all(|p| p[1] > p[0]));
    // 10% loss each way, and reordered snapshots arrive stale and are dropped.
    assert!(snaps.len() > 400, "{}", snaps.len());
    let mut inputs: Vec<u32> = w
        .client_messages(0, INPUT)
        .iter()
        .map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]]))
        .collect();
    let n = inputs.len();
    inputs.sort();
    inputs.dedup();
    assert_eq!(inputs.len(), n, "a duplicate got through");
    let link = w.clients[0].link_stats().unwrap();
    assert!(link.1.duplicated > 50, "{link:?}");
}

#[test]
fn fragmentation_carries_the_largest_message_and_refuses_larger() {
    let mut w = connected(1, Some(lossy(0.05, 10.0, 0.0, 4)));
    let big: Vec<u8> = (0..MAX_MESSAGE_BYTES)
        .map(|i| (i * 7 % 251) as u8)
        .collect();
    let conn = w.client_conn(0);
    let mtu_limit = conn.max_unreliable_bytes();
    assert!(matches!(
        conn.send(INPUT, &vec![0; mtu_limit + 1]),
        Err(SendError::TooLarge { .. })
    ));
    conn.send(INPUT, &vec![0; mtu_limit]).unwrap();
    assert!(matches!(
        conn.send(BLOBS, &vec![0; MAX_MESSAGE_BYTES + 1]),
        Err(SendError::TooLarge { .. })
    ));
    let id = conn.send(BLOBS, &big).unwrap();
    // Over the 64 KB unacked cap now: further reliable sends back off.
    assert_eq!(conn.send(EVENTS, b"x"), Err(SendError::WouldBlock));
    assert_eq!(conn.is_acked(id), AckState::Pending);
    w.run(10_000, 16);
    assert_eq!(w.server_messages(BLOBS), vec![big]);
    assert_eq!(w.client_conn(0).is_acked(id), AckState::Acked);
    let acked: Vec<_> = w.client_events[0]
        .iter()
        .flat_map(|e| e.acked.clone())
        .collect();
    assert!(acked.contains(&(w.ids[0], id)));
    assert!(w.client_conn(0).send(EVENTS, b"x").is_ok());
}

#[test]
fn silence_times_out_and_keep_alives_prevent_it() {
    let mut w = connected(1, None);
    // Idle for 30 s with both sides still polling and flushing: keep-alives hold it open.
    w.run(30_000, 50);
    assert!(w.all_connected());
    assert!(w.client_conn(0).stats().packets_sent > 100);
    // The server stops answering: the client times out after net.timeout_s (10 s).
    let id = w.ids[0];
    let mut timed_out_at = None;
    for step in 1..=300 {
        w.now = w.now.add_millis(50);
        w.clients[0].flush(w.now).unwrap();
        let mut ev = TransportEvents::default();
        w.clients[0].poll(w.now, &mut ev).unwrap();
        if ev.disconnected.contains(&(id, DisconnectReason::Timeout)) {
            timed_out_at = Some(step * 50);
            break;
        }
    }
    let at = timed_out_at.expect("client never timed out");
    assert!((10_000..=10_200).contains(&at), "{at}");
    // The server, polling again, first reads the keep-alives queued while it was away, then
    // times out the now silent client.
    let mut reasons = Vec::new();
    for _ in 0..240 {
        w.now = w.now.add_millis(50);
        let mut ev = TransportEvents::default();
        w.server.poll(w.now, &mut ev).unwrap();
        w.server.flush(w.now).unwrap();
        reasons.extend(ev.disconnected.iter().map(|d| d.1));
    }
    assert_eq!(reasons, vec![DisconnectReason::Timeout]);
    assert_eq!(w.server.connected_count(), 0);
}

#[test]
fn expired_replayed_and_foreign_tokens_are_refused() {
    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.config.token_expiry_s = 30;
    let mut server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
    let mut now = START;
    let client = |port| {
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(port)).unwrap()
    };

    // Expired before connecting: refused locally.
    let mut a = client(41_000);
    let old = token_for(1, addr(40_000), START.as_secs() - 100, 30);
    assert!(matches!(
        a.connect(now, old),
        Err(TransportError::InvalidToken)
    ));

    // A good token connects; the same token from a second address is refused.
    let token = token_for(2, addr(40_000), START.as_secs(), 30);
    let id_a = a.connect(now, token.clone()).unwrap();
    let mut b = client(41_001);
    let id_b = b.connect(now, token).unwrap();
    // Longer than net.token_expiry_s: refused by the server.
    let mut c = client(41_002);
    let id_c = c
        .connect(now, token_for(3, addr(40_000), START.as_secs(), 120))
        .unwrap();
    // Minted for another server address.
    let mut d = client(41_003);
    let id_d = d
        .connect(now, token_for(4, addr(40_999), START.as_secs(), 30))
        .unwrap_or(ConnectionId(0));
    // Sealed with the wrong key.
    let mut e = client(41_004);
    let mut wrong = token_for(5, addr(40_000), START.as_secs(), 30);
    wrong.private_sealed = TokenMinter::new(PROTOCOL, Key::derive("other", b"key"))
        .mint(TokenParams {
            client_id: ClientId(5),
            server_addrs: vec![addr(40_000)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            timeout_s: 0,
            user_data: [0; USER_DATA_BYTES],
            client_to_server_key: wrong.public.client_to_server_key,
            server_to_client_key: wrong.public.server_to_client_key,
            nonce: wrong.public.nonce,
        })
        .unwrap()
        .private_sealed;
    let id_e = e.connect(now, wrong).unwrap();

    let mut sev = TransportEvents::default();
    let mut ev = TransportEvents::default();
    let mut disconnects = Vec::new();
    for _ in 0..400 {
        now = now.add_millis(50);
        // `a` handshakes first so its token is the one in use.
        a.flush(now).unwrap();
        server.poll(now, &mut sev).unwrap();
        server.flush(now).unwrap();
        for (ep, id) in [
            (&mut b, id_b),
            (&mut c, id_c),
            (&mut d, id_d),
            (&mut e, id_e),
        ] {
            ep.flush(now).unwrap();
            ep.poll(now, &mut ev).unwrap();
            disconnects.extend(ev.disconnected.iter().filter(|(i, _)| *i == id).copied());
        }
        server.poll(now, &mut sev).unwrap();
        server.flush(now).unwrap();
        a.poll(now, &mut ev).unwrap();
    }
    assert!(a.connection(id_a).is_some_and(|c| c.is_connected()));
    assert_eq!(server.connected_count(), 1);
    // b, c and e time out after 10 s each; d's address list names another server.
    assert!(disconnects.contains(&(id_b, DisconnectReason::Timeout)));
    assert!(disconnects.contains(&(id_c, DisconnectReason::Timeout)));
    assert!(disconnects.contains(&(id_e, DisconnectReason::Timeout)));
    let counters = server.counters();
    assert!(counters.tokens_refused >= 3, "{counters:?}");
    assert!(counters.connections_opened == 1);
}

#[test]
fn the_rtt_estimate_converges_on_the_link() {
    let cond = NetConditioner::symmetric(
        LinkModel {
            latency_ms: 50.0,
            ..LinkModel::default()
        },
        2,
    );
    let mut w = connected(1, Some(cond));
    for _ in 0..1000 {
        w.client_conn(0).send(INPUT, b"tick").unwrap();
        w.server_conn_of(1).send(SNAPSHOT, b"state").unwrap();
        w.run(4, 2);
    }
    let s = w.client_conn(0).stats().clone();
    // A 100 ms round trip; arrivals are seen at the next 2 ms poll on each side.
    assert!((99.0..=105.0).contains(&s.srtt_ms), "{s:?}");
    assert!(s.rttvar_ms < 3.0);
    assert!((99.0..=105.0).contains(&s.min_rtt_ms));
    assert!(s.jitter_ms < 2.0, "{}", s.jitter_ms);
    assert_eq!(s.congestion_cuts, 0);

    let mut jittery = connected(1, Some(lossy(0.0, 50.0, 0.0, 3)));
    for _ in 0..300 {
        jittery.server_conn_of(1).send(SNAPSHOT, b"state").unwrap();
        jittery.run(16, 4);
    }
    let s = jittery.client_conn(0).stats().clone();
    assert!(s.jitter_ms > 1.0 && s.jitter_ms < 10.0, "{}", s.jitter_ms);
}

#[test]
fn garbage_datagrams_never_panic_or_break_a_connection() {
    let mut w = connected(1, None);
    let mut attacker = w.net.socket(addr(45_000)).unwrap();
    let mut rng = Rng::stream(77, StreamId::from_name("fuzz"));
    for round in 0..3_000 {
        let len = match rng.range_u32(0..4) {
            0 => rng.range_u32(0..9),
            1 => 1200,
            _ => rng.range_u32(9..1500),
        } as usize;
        let mut data: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        if len >= 8 {
            // Plausible headers: every packet type, the live connection's id.
            data[0] = 0x80 | (rng.range_u32(0..9) as u8) << 2 | (rng.next_u32() as u8 & 0x3);
            if rng.chance(0.5) {
                let id = w.server.connections().next().map_or(0, |c| c.id().0);
                data[1..4].copy_from_slice(&id.to_le_bytes()[..3]);
            }
        }
        let target = if round % 2 == 0 {
            addr(40_000)
        } else {
            addr(41_000)
        };
        attacker.send(w.now, target, &data).unwrap();
        if round % 50 == 0 {
            w.client_conn(0)
                .send(EVENTS, &(round as u32).to_le_bytes())
                .unwrap();
            w.run(16, 16);
        }
    }
    w.run(2_000, 16);
    assert!(w.all_connected());
    assert_eq!(w.server_messages(EVENTS).len(), 60);
    let c = w.server.counters();
    assert!(
        c.malformed_packets + c.rate_limited_drops + c.tokens_refused + c.foreign_datagrams > 1_000,
        "{c:?}"
    );
}

#[test]
fn quic_and_stun_shaped_datagrams_are_foreign() {
    let mut w = World::new(0, None);
    let mut other = w.net.socket(addr(45_000)).unwrap();
    // A QUIC long header (Initial, fixed bit set), a QUIC short header, and a STUN binding
    // request, each padded to a connection request's size and sent far past the rate limit.
    let mut quic_long = vec![0xc3, 0, 0, 0, 1];
    quic_long.resize(1200, 0xaa);
    let mut quic_short = vec![0x41, 0x12, 0x34];
    quic_short.resize(1200, 0x55);
    let mut stun = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
    stun.resize(1200, 0);
    let shapes = [quic_long, quic_short, stun, vec![]];
    for _ in 0..100 {
        for d in &shapes {
            other.send(w.now, addr(40_000), d).unwrap();
        }
        w.run(1, 1);
    }
    let c = w.server.counters();
    assert_eq!(c.foreign_datagrams, 400, "{c:?}");
    assert_eq!(c.malformed_packets, 0);
    assert_eq!(c.rate_limited_drops, 0);
    assert_eq!(c.banned_drops, 0);
    assert_eq!(c.tokens_refused, 0);
    assert_eq!(c.challenges_sent, 0);
    assert_eq!(c.datagrams_sent, 0);
    assert_eq!(w.server.connections().count(), 0);
    // A real client still connects from the same address range afterwards.
    let mut client = Endpoint::loopback(
        EndpointDesc::client(PROTOCOL, layout()),
        &w.net,
        addr(41_000),
    )
    .unwrap();
    let id = client
        .connect(w.now, token_for(1, addr(40_000), START.as_secs(), 30))
        .unwrap();
    w.clients.push(client);
    w.ids.push(id);
    w.client_events.push(Vec::new());
    w.run(500, 10);
    assert!(w.all_connected());
}

/// Flips bits in, truncates or replays a share of the datagrams it sends.
struct TamperIo {
    inner: LoopbackIo,
    rng: Rng,
    last: Vec<u8>,
}

impl DatagramIo for TamperIo {
    fn send(
        &mut self,
        now: NetInstant,
        to: std::net::SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        let mut d = data.to_vec();
        match self.rng.range_u32(0..10) {
            0 => {
                let i = self.rng.range_u32(0..d.len() as u32) as usize;
                d[i] ^= 1 << self.rng.range_u32(0..8);
            }
            1 => d.truncate(self.rng.range_u32(0..d.len() as u32) as usize),
            2 if !self.last.is_empty() => self.inner.send(now, to, &self.last.clone())?,
            _ => {}
        }
        self.last = data.to_vec();
        self.inner.send(now, to, &d)
    }
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, std::net::SocketAddr)>, TransportError> {
        self.inner.recv(now, buf)
    }
    fn local_addr(&self) -> std::net::SocketAddr {
        self.inner.local_addr()
    }
}

#[test]
fn tampered_truncated_and_replayed_packets_are_rejected_and_recovered_from() {
    let net = LoopbackNet::new();
    let mut server = Endpoint::loopback(
        EndpointDesc::server(PROTOCOL, layout(), server_key()),
        &net,
        addr(40_000),
    )
    .unwrap();
    let io = TamperIo {
        inner: net.socket(addr(41_000)).unwrap(),
        rng: Rng::stream(8, StreamId::from_name("tamper")),
        last: Vec::new(),
    };
    let mut client = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let id = client
        .connect(START, token_for(1, addr(40_000), START.as_secs(), 30))
        .unwrap();
    let mut ev = TransportEvents::default();
    let mut got = Vec::new();
    let mut now = START;
    for t in 0u32..2_000 {
        now = now.add_millis(10);
        if let Some(c) = client.connection_mut(id).filter(|c| c.is_connected())
            && t % 4 == 0
            && t < 1_600
        {
            c.send(EVENTS, &t.to_le_bytes()).unwrap();
        }
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        got.extend(
            ev.messages.iter().map(|m| {
                u32::from_le_bytes([m.payload[0], m.payload[1], m.payload[2], m.payload[3]])
            }),
        );
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
    }
    let sent: Vec<u32> = got
        .first()
        .map_or(Vec::new(), |first| (*first..1_600).step_by(4).collect());
    assert!(sent.len() > 350);
    assert_eq!(got, sent);
    let conn = server.connections().next().unwrap().stats().clone();
    assert!(conn.malformed_packets > 50, "{conn:?}");
    assert!(conn.replays_rejected > 50, "{conn:?}");
}

/// TRAN-20: the malformed packet every honest connection counted on `cross_continent` was a
/// duplicate. The profile duplicates 0.1% of upstream datagrams; the copy fails the replay
/// window, which counted it as malformed as well as replayed. With seed 7 the first is a
/// keep-alive about 3.8 s in on this loopback link (tick 488 in the soaks, which send more).
/// It counts as a replay only, so the connection is never malformed.
#[test]
fn a_duplicated_datagram_is_a_replay_and_not_malformed() {
    let run = |link: NetConditioner| {
        let mut w = connected(1, Some(link));
        for _ in 0..1_200 {
            w.client_conn(0).send(ChannelId(0), b"input").unwrap();
            w.server_conn_of(1).send(ChannelId(2), b"event").unwrap();
            w.run(16, 4);
        }
        w.server_conn_of(1).stats().clone()
    };
    let s = run(NetConditioner::profile("cross_continent").unwrap());
    assert!(s.replays_rejected >= 1, "the profile duplicated one: {s:?}");
    assert_eq!(s.malformed_packets, 0, "{s:?}");
    // Without upstream duplication there is no replay to count.
    let mut link = NetConditioner::profile("cross_continent").unwrap();
    link.upstream.duplicate_p = 0.0;
    let s = run(link);
    assert_eq!((s.replays_rejected, s.malformed_packets), (0, 0), "{s:?}");
}

#[test]
fn disconnects_carry_their_reason() {
    let mut w = connected(2, None);
    let a = w.ids[0];
    w.clients[0].disconnect(a, DisconnectReason::Closed);
    let kicked = w.server_conn_of(2).id();
    w.server.disconnect(kicked, DisconnectReason::Kicked);
    w.run(200, 10);
    let server_saw: Vec<_> = w
        .server_events
        .iter()
        .flat_map(|e| e.disconnected.clone())
        .collect();
    assert!(server_saw
        .iter()
        .any(|(_, r)| *r == DisconnectReason::Closed));
    assert!(server_saw
        .iter()
        .any(|(_, r)| *r == DisconnectReason::Kicked));
    let b_saw: Vec<_> = w.client_events[1]
        .iter()
        .flat_map(|e| e.disconnected.clone())
        .collect();
    assert_eq!(b_saw, vec![(w.ids[1], DisconnectReason::Kicked)]);
    assert_eq!(w.server.connected_count(), 0);
    assert!(w.clients[1].connection(w.ids[1]).is_none());
}

#[test]
fn a_full_server_and_a_mismatched_layout_are_denied() {
    let mut w = World::with(2, |_| None, |s| s.config.max_connections = 1);
    w.run(2_000, 10);
    let reasons: Vec<_> = w
        .client_events
        .iter()
        .flat_map(|evs| evs.iter().flat_map(|e| e.disconnected.clone()))
        .map(|(_, r)| r)
        .collect();
    assert_eq!(reasons, vec![DisconnectReason::ServerFull]);
    assert_eq!(w.server.connected_count(), 1);

    let net = LoopbackNet::new();
    let mut server = Endpoint::loopback(
        EndpointDesc::server(PROTOCOL, layout(), server_key()),
        &net,
        addr(40_000),
    )
    .unwrap();
    let other = ChannelLayout::builder()
        .channel("only", Channel::Unreliable, 1)
        .build()
        .unwrap();
    let mut client =
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, other), &net, addr(41_000)).unwrap();
    let id = client
        .connect(START, token_for(1, addr(40_000), START.as_secs(), 30))
        .unwrap();
    let mut ev = TransportEvents::default();
    let mut reasons = Vec::new();
    for ms in 0..100 {
        let now = START.add_millis(ms * 10);
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
        reasons.extend(ev.disconnected.clone());
    }
    assert_eq!(reasons, vec![(id, DisconnectReason::LayoutMismatch)]);
}

/// `layout()` with the `euc.input` schema of `schema`.
fn layout_with(schema: &InputSchema) -> ChannelLayout {
    let mut b = ChannelLayout::builder();
    for c in layout().channels() {
        b = b.desc(c.clone());
    }
    b.schema(INPUT_SCHEMA_NAME, schema.hash()).build().unwrap()
}

/// Connects a client on `client` to a server on `server` over loopback for a second; returns
/// both ends, the client's disconnect reasons and whether the server saw a connection.
fn connect_layouts(
    server: ChannelLayout,
    client: ChannelLayout,
) -> (Endpoint, Endpoint, Vec<DisconnectReason>, bool) {
    let (mut client, mut server) = loopback_pair(
        EndpointDesc::client(PROTOCOL, client),
        EndpointDesc::server(PROTOCOL, server, server_key()),
    )
    .unwrap();
    client
        .connect(
            START,
            token_for(1, server.local_addr(), START.as_secs(), 30),
        )
        .unwrap();
    let (mut cev, mut sev) = (TransportEvents::default(), TransportEvents::default());
    let (mut reasons, mut server_saw) = (Vec::new(), false);
    for ms in 0..100 {
        let now = START.add_millis(ms * 10);
        client.flush(now).unwrap();
        server.poll(now, &mut sev).unwrap();
        server_saw |= !sev.connected.is_empty() || !sev.messages.is_empty();
        server.flush(now).unwrap();
        client.poll(now, &mut cev).unwrap();
        reasons.extend(cev.disconnected.iter().map(|(_, r)| *r));
        assert!(cev.connected.is_empty(), "the client never sees Connected");
    }
    (client, server, reasons, server_saw)
}

#[test]
fn schema_mismatch_refuses_connect() {
    // INPUT-09: the layouts differ only in the input schema, one button in another order.
    let server_schema =
        InputSchema::new(&["fire", "jump", "use"], &[("move_x", 8), ("move_y", 8)]).unwrap();
    let client_schema =
        InputSchema::new(&["jump", "fire", "use"], &[("move_x", 8), ("move_y", 8)]).unwrap();
    assert_ne!(server_schema.hash(), client_schema.hash());
    let (client, server, reasons, server_saw) =
        connect_layouts(layout_with(&server_schema), layout_with(&client_schema));
    assert_eq!(reasons, vec![DisconnectReason::LayoutMismatch]);
    assert_eq!(client.connected_count(), 0);
    let c = server.counters();
    assert_eq!((c.handshakes_denied, c.layout_mismatch), (1, 1));
    assert_eq!(c.connections_opened, 0);
    assert!(
        !server_saw,
        "no connected event and no message on the server"
    );
}

#[test]
fn same_schema_connects() {
    let schema =
        InputSchema::new(&["fire", "jump", "use"], &[("move_x", 8), ("move_y", 8)]).unwrap();
    let (mut client, mut server) = loopback_pair(
        EndpointDesc::client(PROTOCOL, layout_with(&schema)),
        EndpointDesc::server(PROTOCOL, layout_with(&schema), server_key()),
    )
    .unwrap();
    client
        .connect(
            START,
            token_for(1, server.local_addr(), START.as_secs(), 30),
        )
        .unwrap();
    let mut ev = TransportEvents::default();
    for ms in 0..100 {
        let now = START.add_millis(ms * 10);
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
    }
    assert_eq!((client.connected_count(), server.connected_count()), (1, 1));
    assert_eq!(server.counters().layout_mismatch, 0);
}

#[test]
fn unreliable_messages_report_acks_and_losses() {
    let mut w = connected(1, None);
    let acked = w.client_conn(0).send(INPUT, b"seen").unwrap();
    w.run(100, 10);
    assert_eq!(w.client_conn(0).is_acked(acked), AckState::Acked);
    // A scripted outage from 1.0 s to 1.5 s: what is sent inside it is lost.
    let outage = NetConditioner::symmetric(
        LinkModel {
            outages: vec![Outage {
                start_s: 1.0,
                duration_s: 0.5,
            }],
            ..LinkModel::default()
        },
        1,
    );
    let mut w2 = World::with(1, |_| Some(outage.clone()), |_| {});
    w2.run(900, 10);
    assert!(w2.all_connected());
    w2.run(150, 10);
    let lost = w2.client_conn(0).send(INPUT, b"into the void").unwrap();
    w2.run(400, 10);
    assert_eq!(w2.client_conn(0).is_acked(lost), AckState::Lost);
    let events: Vec<_> = w2.client_events[0]
        .iter()
        .flat_map(|e| e.lost.clone())
        .collect();
    assert!(events.contains(&(w2.ids[0], lost)));
    w2.run(1_000, 10);
    assert!(w2.all_connected(), "a short outage must not disconnect");
}

#[test]
fn the_send_budget_and_congestion_control_hold_the_rate() {
    let mut w = connected(1, None);
    w.server_conn_of(1).set_send_budget(20_000);
    for _ in 0..300 {
        let conn = w.server_conn_of(1);
        for _ in 0..4 {
            let _ = conn.send(SNAPSHOT, &[7; 1000]);
        }
        w.run(16, 16);
    }
    let s = w.server_conn_of(1).stats().clone();
    assert!(
        (16_000..=24_000).contains(&s.send_bytes_per_sec),
        "{}",
        s.send_bytes_per_sec
    );
    assert!(s.per_channel[1].dropped > 0);

    // A 200 kbit/s downstream with a long queue: queuing delay rises and the ceiling falls.
    let mut capped = World::with(
        1,
        |_| {
            Some(NetConditioner {
                upstream: LinkModel::default(),
                downstream: LinkModel {
                    latency_ms: 20.0,
                    bandwidth_bps: Some(200_000),
                    queue_ms: 1_000.0,
                    ..LinkModel::default()
                },
                seed: 3,
            })
        },
        |_| {},
    );
    capped.run(2_000, 10);
    assert!(capped.all_connected());
    capped.server_conn_of(1).set_send_budget(100_000);
    let mut load = |ticks: u32| {
        for _ in 0..ticks {
            let conn = capped.server_conn_of(1);
            let _ = conn.send(SNAPSHOT, &[1; 1100]);
            let _ = conn.send(INPUT, &[1; 1100]);
            capped.client_conn(0).send(INPUT, b"ack me").unwrap();
            capped.run(16, 16);
        }
        capped.server_conn_of(1).stats().clone()
    };
    // TRAN-25, J8: cuts are a round trip apart, so the full 1 s queue takes several seconds to
    // drain, not a cut count; judged on where it settles.
    let warm = load(750);
    let s = load(300);
    println!("bottleneck: {s:?}");
    assert!(s.congestion_cuts > 0, "{s:?}");
    // The ceiling ends below the bottleneck (25,000 B/s of 200 kbit/s).
    assert!(s.available_bandwidth_bytes_per_sec < 25_000, "{s:?}");
    // Queuing delay stays bounded once it has drained.
    assert!(s.srtt_ms - s.min_rtt_ms < 50.0, "{s:?}");
    // Lost packets stop growing.
    assert_eq!(s.packets_lost, warm.packets_lost, "{s:?}");
    // A queue grows, so it is never ruled a route step (TRAN-25).
    assert_eq!(s.route_changes, 0, "{s:?}");
}

#[test]
fn the_same_seed_gives_the_same_trace() {
    let trace = |seed| {
        let mut w = connected(2, Some(lossy(0.1, 30.0, 0.05, seed)));
        let mut rng = Rng::stream(seed, StreamId::from_name("trace"));
        for t in 0u32..300 {
            for i in 0..2 {
                let _ = w.client_conn(i).send(EVENTS, &t.to_le_bytes());
                let _ = w.client_conn(i).send(INPUT, &[rng.next_u32() as u8; 20]);
            }
            w.run(16, 16);
        }
        let mut out = Vec::new();
        for e in &w.server_events {
            for m in &e.messages {
                out.push((
                    m.connection.0,
                    m.channel.0,
                    m.packet.sequence,
                    m.packet.received_at.0,
                    m.payload.clone(),
                ));
            }
        }
        out
    };
    let a = trace(11);
    assert!(a.len() > 1000);
    assert_eq!(a, trace(11));
    assert_ne!(a, trace(12));
}

#[test]
fn real_udp_on_localhost_connects_and_delivers() {
    let any = addr(0);
    let mut server =
        Endpoint::bind_udp(EndpointDesc::server(PROTOCOL, layout(), server_key()), any).unwrap();
    let mut client = Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), any).unwrap();
    let saddr = server.local_addr();
    let start = NetInstant::now();
    let id = client
        .connect(start, token_for(1, saddr, start.as_secs(), 30))
        .unwrap();
    let mut ev = TransportEvents::default();
    let mut got = Vec::new();
    let mut sent = 0u32;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while got.len() < 100 && std::time::Instant::now() < deadline {
        let now = NetInstant::now();
        if client.connection(id).is_some_and(|c| c.is_connected()) && sent < 100 {
            client
                .connection_mut(id)
                .unwrap()
                .send(EVENTS, &sent.to_le_bytes())
                .unwrap();
            sent += 1;
        }
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        got.extend(ev.messages.iter().map(|m| m.payload.clone()));
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let want: Vec<Vec<u8>> = (0..100u32).map(|i| i.to_le_bytes().to_vec()).collect();
    assert_eq!(got, want);
}

#[test]
fn per_packet_cost_is_small() {
    let mut w = connected(1, None);
    w.client_conn(0).set_send_budget(100_000_000);
    let payload = [5u8; 1100];
    let n = 5_000;
    let mut ev = TransportEvents::default();
    let mut delivered = 0;
    let start = std::time::Instant::now();
    for _ in 0..n {
        w.client_conn(0).send(INPUT, &payload).unwrap();
        w.now = w.now.add_millis(1);
        w.clients[0].flush(w.now).unwrap();
        w.server.poll(w.now, &mut ev).unwrap();
        delivered += ev.messages.len();
    }
    assert_eq!(delivered, n as usize);
    let per_packet = start.elapsed().as_secs_f64() * 1e6 / f64::from(n);
    println!("seal + send + receive + open + deliver: {per_packet:.1} us per 1,100-byte packet (debug build)");
    // Debug builds are far slower than the spec's release budget (1.2 + 1.5 us); this bound
    // only catches gross regressions.
    assert!(per_packet < 2_000.0, "{per_packet} us");
}

/// The well-known dev key, derived the way `TokenMinter::insecure_dev` derives it, so a build
/// without `tools` can still seal a token with it.
fn dev_key() -> Key {
    Key::derive("euc.transport insecure dev connect token key v1", b"public")
}

/// Whether a client presenting a token sealed with `minter` connects to a server built from
/// `sdesc` on loopback.
fn dev_token_connects(sdesc: EndpointDesc, minter: &TokenMinter) -> bool {
    let net = LoopbackNet::new();
    let mut server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
    let mut client =
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(41_000)).unwrap();
    let token = minter
        .mint_random(
            ClientId(9),
            &[addr(40_000)],
            START.as_secs(),
            30,
            5,
            [0; USER_DATA_BYTES],
        )
        .unwrap();
    let id = client.connect(START, token).unwrap();
    let mut ev = TransportEvents::default();
    for ms in 0..100 {
        let now = START.add_millis(ms * 10);
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
    }
    client.connection(id).is_some_and(|c| c.is_connected())
}

#[test]
fn insecure_dev_token_refused_without_tools() {
    // Without `tools` there is no `CryptoConfig::insecure_dev` and no dev key in the server, so a
    // token sealed with the well-known key never opens. With `tools`, the same server, built
    // without the parameter, refuses it too.
    let minter = TokenMinter::new(PROTOCOL, dev_key());
    assert!(!dev_token_connects(
        EndpointDesc::server(PROTOCOL, layout(), server_key()),
        &minter
    ));
    // The same path with the real key connects, so the refusal is the key's.
    assert!(dev_token_connects(
        EndpointDesc::server(PROTOCOL, layout(), server_key()),
        &TokenMinter::new(PROTOCOL, server_key())
    ));
}

#[cfg(feature = "tools")]
#[test]
fn insecure_dev_token_needs_the_parameter() {
    // The test's copy of the key is the one the tools minter uses.
    for insecure_dev in [false, true] {
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        sdesc.crypto.insecure_dev = insecure_dev;
        assert_eq!(
            dev_token_connects(sdesc, &TokenMinter::insecure_dev(PROTOCOL)),
            insecure_dev
        );
    }
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.crypto.insecure_dev = true;
    assert!(dev_token_connects(
        sdesc,
        &TokenMinter::new(PROTOCOL, dev_key())
    ));
}

#[test]
fn settings_cannot_enable_insecure_tokens() {
    use euc_reflect::settings::SettingValue;
    // Resolved values (a saved file, a project, remote config or an agent) holding
    // `net.allow_insecure = true` give the same config as none at all.
    let config = TransportConfig::from_settings(|key| {
        (key == "net.allow_insecure").then_some(SettingValue::Bool(true))
    });
    assert_eq!(config, TransportConfig::default());
    #[cfg(feature = "tools")]
    assert_eq!(ALLOW_INSECURE_KEY, "net.allow_insecure");
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.config = config;
    assert!(!dev_token_connects(
        sdesc,
        &TokenMinter::new(PROTOCOL, dev_key())
    ));
}

/// A session's values checked against the transport's own settings file, as `session_open` and
/// Play check them, with `net.allow_insecure` marked live as it will be once a tools session's
/// server calls `apply_session` (TRAN-37: until then the file leaves it not live).
fn session(
    values: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::SessionValues {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SessionValues, Values};
    let mut transport = ModuleSettings::from_ron(TRANSPORT_SETTINGS).unwrap();
    let allow = transport
        .settings
        .iter_mut()
        .find(|s| s.key == "net.allow_insecure")
        .unwrap();
    assert!(
        !allow.live,
        "net.allow_insecure is live: drop this override"
    );
    allow.live = true;
    let catalogue = Catalogue::new(vec![transport]);
    let mut v = Values::new();
    for (key, value) in values {
        v.set((*key).to_string(), value.clone());
    }
    let mut session = SessionValues::from_values(&catalogue, &v).unwrap();
    session.open();
    session
}

#[test]
fn a_tools_session_with_allow_insecure_accepts_a_dev_token() {
    use euc_reflect::settings::SettingValue;
    let on = session(&[("net.allow_insecure", SettingValue::Bool(true))]);
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.apply_session(&on).unwrap();
    // Only a `tools` build maps it; any other build ignores the value.
    assert_eq!(
        dev_token_connects(sdesc, &TokenMinter::new(PROTOCOL, dev_key())),
        cfg!(feature = "tools")
    );
    // Off, or absent, keeps dev tokens refused in every build.
    for values in [
        vec![("net.allow_insecure", SettingValue::Bool(false))],
        vec![],
    ] {
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        sdesc.apply_session(&session(&values)).unwrap();
        assert!(!dev_token_connects(
            sdesc,
            &TokenMinter::new(PROTOCOL, dev_key())
        ));
    }
    // A client endpoint has nothing to accept: the value leaves it as it was.
    let mut cdesc = EndpointDesc::client(PROTOCOL, layout());
    cdesc.apply_session(&on).unwrap();
    #[cfg(feature = "tools")]
    assert!(!cdesc.crypto.insecure_dev);
}

#[test]
fn a_server_session_sets_its_trusted_gateways_and_refuses_a_bad_list() {
    use euc_reflect::settings::SettingValue;
    let text = |t: &str| session(&[("net.trusted_gateways", SettingValue::Text(t.into()))]);
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.apply_session(&text("127.0.0.13, ::1")).unwrap();
    assert_eq!(
        sdesc.trusted_gateways,
        vec![
            "127.0.0.13".parse::<std::net::IpAddr>().unwrap(),
            "::1".parse().unwrap()
        ]
    );
    // A value that does not parse, or is not loopback, refuses to start and names the setting.
    for bad in ["gateway", "127.0.0.13, 10.0.0.2"] {
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        let err = sdesc.apply_session(&text(bad)).unwrap_err().to_string();
        assert!(err.contains("net.trusted_gateways"), "{bad}: {err}");
    }
    // Empty or absent leaves what the game set.
    let set = vec!["127.0.0.7".parse::<std::net::IpAddr>().unwrap()];
    for s in [text(""), session(&[])] {
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        sdesc.trusted_gateways = set.clone();
        sdesc.apply_session(&s).unwrap();
        assert_eq!(sdesc.trusted_gateways, set);
    }
    // A direct client from an address the list leaves out still connects.
    let listed = text("127.0.0.13");
    let mut world = World::with(1, |_| None, |d| d.apply_session(&listed).unwrap());
    world.run(200, 10);
    assert!(world.all_connected());
    // A client has no gateway to trust: even a bad value leaves it as it was.
    let mut cdesc = EndpointDesc::client(PROTOCOL, layout());
    cdesc.apply_session(&text("not an address")).unwrap();
    assert!(cdesc.trusted_gateways.is_empty());
}

#[test]
fn resolved_values_never_reach_allow_insecure() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    // A saved file, a project or remote config holding it: resolved, it is a value like any
    // other, and the session builder reads only the session's own values.
    let catalogue = Catalogue::new(vec![ModuleSettings::from_ron(TRANSPORT_SETTINGS).unwrap()]);
    let mut saved = Values::new();
    saved.set("net.allow_insecure".to_string(), SettingValue::Bool(true));
    let resolved = catalogue.resolve(&saved, None);
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.config = TransportConfig::from_settings(|key| resolved.get(key).cloned());
    sdesc.apply_session(&session(&[])).unwrap();
    assert!(!dev_token_connects(
        sdesc,
        &TokenMinter::new(PROTOCOL, dev_key())
    ));
}

#[test]
fn the_kernel_plugin_polls_before_ticks_and_flushes_after() {
    use std::sync::{Arc, Mutex};
    let w = World::new(1, None);
    let World {
        server,
        mut clients,
        ..
    } = w;
    let server = Arc::new(Mutex::new(server));
    let events = Arc::new(Mutex::new(TransportEvents::default()));
    let mut app = euc_kernel::App::new(euc_kernel::AppDesc {
        tick_rate: 60,
        ..euc_kernel::AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&TransportPlugin::new(
        Arc::clone(&server),
        Arc::clone(&events),
        NetClock::Simulated { start: START },
    ))
    .unwrap();
    let mut client = clients.remove(0);
    let mut cev = TransportEvents::default();
    let mut connected = 0;
    for frame in 0..120u64 {
        let now = START.add_micros(frame * 16_667);
        client.flush(now).unwrap();
        app.step_net_ticks(1);
        connected += events.lock().unwrap().connected.len();
        client.poll(now, &mut cev).unwrap();
    }
    assert_eq!(connected, 1);
    assert_eq!(server.lock().unwrap().connected_count(), 1);
    let log = app.last_step_log();
    assert_eq!(log, &["transport.poll", "transport.flush"]);
}

#[test]
fn transport_registers_its_metrics() {
    let registry = euc_diagnostics::MetricRegistry::new();
    Endpoint::register_metrics(&registry).unwrap();
    let mut w = connected(1, None);
    for _ in 0..30 {
        w.client_conn(0).send(EVENTS, b"m").unwrap();
        w.run(16, 16);
    }
    let metrics = euc_diagnostics::Metrics::new();
    w.server.publish_metrics(&metrics);
    w.server.publish_metrics(&metrics);
    let rows = registry.snapshot(&metrics, "euc.net.");
    assert_eq!(rows.len(), metrics::TRANSPORT_METRICS.len());
    let get = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .map(|r| r.value)
            .unwrap()
    };
    assert_eq!(get(metrics::CONNECTIONS), 1.0);
    assert_eq!(
        get(metrics::PACKETS_RECEIVED),
        w.server.counters().datagrams_received as f64
    );
    assert!(get(metrics::BYTES_SENT) > 0.0);
}

fn capped(max_datagram: Option<u16>, loss: f32, seed: u64) -> NetConditioner {
    let mut c = lossy(loss, 20.0, 0.0, seed);
    c.upstream.max_datagram = max_datagram;
    c.downstream.max_datagram = max_datagram;
    c
}

fn delivers_everything(w: &mut World, seed: u64, n: usize) {
    let mut rng = Rng::stream(seed, StreamId::from_name("pmtu"));
    let (ordered, unordered) = send_stream(w, &mut rng, n);
    assert_eq!(w.server_messages(EVENTS), ordered, "ordered channel");
    let mut got = w.server_messages(BLOBS);
    let mut want = unordered;
    got.sort();
    want.sort();
    assert_eq!(got, want, "unordered channel");
}

#[test]
fn path_mtu_discovery_reaches_the_ceiling_on_a_clean_path() {
    let mut w = connected(1, Some(capped(None, 0.0, 3)));
    w.run(3_000, 10);
    let id = w.ids[0];
    for mtu in [w.client_conn(0).mtu(), w.server_conn_of(1).mtu()] {
        assert_eq!(mtu, 1452, "a clean path reaches net.mtu_max");
    }
    let stats = w.client_conn(0).stats().clone();
    assert_eq!(stats.mtu, w.clients[0].connection(id).unwrap().mtu());
    assert_eq!(stats.pmtu_probes_sent, 1, "the ceiling is probed first");
    assert_eq!(stats.pmtu_probes_lost, 0);
    assert_eq!(stats.packets_lost, 0, "probes are not packet loss");
    delivers_everything(&mut w, 1, 200);
}

#[test]
fn path_mtu_never_exceeds_a_capped_path() {
    let mut w = connected(1, Some(capped(Some(1300), 0.02, 4)));
    w.run(5_000, 10);
    for mtu in [w.client_conn(0).mtu(), w.server_conn_of(1).mtu()] {
        assert!((1293..=1300).contains(&mtu), "mtu {mtu}");
    }
    delivers_everything(&mut w, 2, 300);
    // Only probes were ever larger than the path: no data packet was cut.
    let (up, down) = w.clients[0].link_stats().unwrap();
    let client = w.client_conn(0).stats().clone();
    let server = w.server_conn_of(1).stats().clone();
    assert!(
        up.too_big > 0 && up.too_big <= client.pmtu_probes_lost,
        "{up:?} {client:?}"
    );
    assert!(
        down.too_big <= server.pmtu_probes_lost,
        "{down:?} {server:?}"
    );
    assert_eq!(client.pmtu_fallbacks + server.pmtu_fallbacks, 0);
}

#[test]
fn path_mtu_falls_back_when_the_path_shrinks() {
    let mut w = connected(1, Some(capped(None, 0.0, 5)));
    w.run(3_000, 10);
    assert!(w.client_conn(0).mtu() > 1400);
    assert!(w.clients[0].set_conditioner(&capped(Some(1250), 0.0, 5)));
    delivers_everything(&mut w, 3, 300);
    let client = w.client_conn(0).stats().clone();
    assert!(client.pmtu_fallbacks >= 1, "{client:?}");
    assert!(
        w.client_conn(0).mtu() <= 1250,
        "mtu {}",
        w.client_conn(0).mtu()
    );
    // The server falls back too once it sends packets above the new path.
    // Bursts of messages pack three to a datagram, about 1,400 bytes: above the new path.
    let sent: Vec<Vec<u8>> = (0..200u32)
        .map(|i| {
            let mut m = vec![i as u8; 450];
            m[..4].copy_from_slice(&i.to_le_bytes());
            m
        })
        .collect();
    w.server_conn_of(1).set_send_budget(1_000_000);
    for burst in sent.chunks(10) {
        for m in burst {
            w.server_conn_of(1).send(EVENTS, m).unwrap();
        }
        w.run(20, 10);
    }
    w.run(8_000, 10);
    assert_eq!(w.client_messages(0, EVENTS), sent);
    let server_mtu = w.server_conn_of(1).mtu();
    assert!(server_mtu <= 1250, "server mtu {server_mtu}");
    assert!(w.server_conn_of(1).stats().pmtu_fallbacks >= 1);
}

/// Records every datagram an endpoint sends.
struct Tap {
    inner: LoopbackIo,
    sent: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl DatagramIo for Tap {
    fn send(
        &mut self,
        now: NetInstant,
        to: std::net::SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        self.sent.lock().unwrap().push(data.to_vec());
        self.inner.send(now, to, data)
    }
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, std::net::SocketAddr)>, TransportError> {
        self.inner.recv(now, buf)
    }
    fn local_addr(&self) -> std::net::SocketAddr {
        self.inner.local_addr()
    }
}

#[test]
fn a_path_probe_is_a_flagged_keep_alive_padded_to_its_size() {
    // Pins the wire encoding (TRAN-03 review R3): type KeepAlive, header flag 2, the datagram
    // exactly the size under test, and nothing delivered from the padding.
    assert_eq!(wire::FLAG_PROBE, 2);
    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
    let mut server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let tap = Tap {
        inner: net.socket(addr(41_000)).unwrap(),
        sent: sent.clone(),
    };
    let mut client =
        Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(tap)).unwrap();
    let mut now = START;
    client
        .connect(now, token_for(1, addr(40_000), START.as_secs(), 30))
        .unwrap();
    let mut events = TransportEvents::default();
    for _ in 0..200 {
        now = now.add_millis(10);
        client.flush(now).unwrap();
        server.poll(now, &mut events).unwrap();
        server.flush(now).unwrap();
        client.poll(now, &mut events).unwrap();
    }
    let probes: Vec<(wire::Header, usize)> = sent
        .lock()
        .unwrap()
        .iter()
        .filter_map(|d| wire::Header::read(d).map(|h| (h, d.len())))
        .filter(|(h, _)| h.flags & wire::FLAG_PROBE != 0)
        .collect();
    assert_eq!(probes.len(), 1, "one probe, at the ceiling");
    let (header, len) = probes[0];
    assert_eq!(header.kind, wire::PacketType::KeepAlive);
    assert_eq!(len, 1452);
    assert!(events.messages.is_empty(), "the padding delivers nothing");
    let server_stats = server.connections().next().unwrap().stats().clone();
    assert_eq!(server_stats.malformed_packets, 0);
    assert_eq!(server_stats.per_channel[0].messages_received, 0);
}

#[test]
fn a_saturated_sender_never_probes_and_an_idle_one_does() {
    let mut w = World::new(1, Some(capped(None, 0.0, 6)));
    // The budget is set before the first flush, so the bucket never holds a whole probe while
    // the client sends more than the budget.
    w.client_conn(0).set_send_budget(16_000);
    let id = w.ids[0];
    for tick in 0..300u32 {
        if let Some(c) = w.clients[0].connection_mut(id).filter(|c| c.is_connected()) {
            let _ = c.send(INPUT, &[tick as u8; 300]);
        }
        w.run(16, 16);
    }
    assert!(w.all_connected());
    let stats = w.client_conn(0).stats().clone();
    assert!(stats.send_bytes_per_sec > 12_000, "{stats:?}");
    assert_eq!(stats.pmtu_probes_sent, 0, "{stats:?}");
    assert_eq!(w.client_conn(0).mtu(), 1200);
    // With room to spare the search runs.
    w.run(3_000, 16);
    assert!(w.client_conn(0).stats().pmtu_probes_sent > 0);
    assert_eq!(w.client_conn(0).mtu(), 1452);
}

#[test]
fn an_outage_does_not_pin_the_path_mtu_low() {
    for outage_ms in [3_000, 5_000] {
        let mut w = connected(1, Some(capped(None, 0.0, 7)));
        w.run(2_000, 10);
        assert_eq!(w.client_conn(0).mtu(), 1452);
        assert_eq!(w.server_conn_of(1).mtu(), 1452);
        // Big packets in flight both ways as the path dies.
        for i in 0..3u8 {
            w.client_conn(0).send(EVENTS, &[i; 450]).unwrap();
            w.server_conn_of(1).send(EVENTS, &[i; 450]).unwrap();
        }
        let dead = capped(None, 1.0, 7);
        assert!(w.clients[0].set_conditioner(&dead));
        w.run(outage_ms, 10);
        assert!(w.clients[0].set_conditioner(&capped(None, 0.0, 7)));
        w.run(5_000, 10);
        assert!(w.all_connected(), "outage {outage_ms} ms");
        let (client, server) = (w.client_conn(0).mtu(), w.server_conn_of(1).mtu());
        assert_eq!((client, server), (1452, 1452), "outage {outage_ms} ms");
        // The outage did hit the search: the client fell back or lost probes in it.
        let stats = w.client_conn(0).stats().clone();
        assert!(
            stats.pmtu_fallbacks + stats.pmtu_probes_lost > 0,
            "{stats:?}"
        );
    }
}

// ---------- TRAN-15: each datagram's own receive time ----------

/// Forwards only `recv`, so the endpoint sees the default stamp (the poll's `now`), as before
/// TRAN-15.
struct RecvOnly<I: DatagramIo>(I);

impl<I: DatagramIo> DatagramIo for RecvOnly<I> {
    fn send(
        &mut self,
        now: NetInstant,
        to: std::net::SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        self.0.send(now, to, data)
    }
    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, std::net::SocketAddr)>, TransportError> {
        self.0.recv(now, buf)
    }
    fn local_addr(&self) -> std::net::SocketAddr {
        self.0.local_addr()
    }
    fn pump(&mut self, now: NetInstant) -> Result<(), TransportError> {
        self.0.pump(now)
    }
}

/// Downstream `down`, upstream perfect: each side's arrivals are delayed by its own conditioner.
fn arrivals_only(down: LinkModel, seed: u64) -> NetConditioner {
    NetConditioner {
        upstream: LinkModel::default(),
        downstream: down,
        seed,
    }
}

/// A server and one client on loopback, each IO a `ConditionedIo` with `down` on arrivals;
/// `stamped: false` hides `recv_stamped` behind [`RecvOnly`].
fn conditioned_pair(down: &LinkModel, stamped: bool) -> (Endpoint, Endpoint, ConnectionId) {
    let net = LoopbackNet::new();
    let io = |port: u16, seed: u64| -> Box<dyn DatagramIo> {
        let inner = ConditionedIo::new(
            net.socket(addr(port)).unwrap(),
            &arrivals_only(down.clone(), seed),
        );
        if stamped {
            Box::new(inner)
        } else {
            Box::new(RecvOnly(inner))
        }
    };
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
    let server = Endpoint::new(sdesc, io(40_000, 1)).unwrap();
    let mut client =
        Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), io(41_000, 2)).unwrap();
    let id = client
        .connect(START, token_for(1, addr(40_000), START.as_secs(), 30))
        .unwrap();
    (server, client, id)
}

/// The client's smoothed RTT after 3 s of 16 ms steps, each in the order client flush, server
/// poll, server flush, client poll, with one unreliable message each way every step.
fn steady_srtt(stamped: bool) -> f32 {
    let down = LinkModel {
        latency_ms: 20.0,
        ..LinkModel::default()
    };
    let (mut server, mut client, id) = conditioned_pair(&down, stamped);
    let mut ev = TransportEvents::default();
    let mut now = START;
    for _ in 0..(3_000 / 16) {
        now = now.add_millis(16);
        if let Some(c) = client.connection_mut(id).filter(|c| c.is_connected()) {
            c.send(INPUT, b"c").unwrap();
        }
        client.flush(now).unwrap();
        server.poll(now, &mut ev).unwrap();
        let ids: Vec<ConnectionId> = server.connections().map(|c| c.id()).collect();
        for sid in ids {
            if let Some(c) = server.connection_mut(sid).filter(|c| c.is_connected()) {
                c.send(INPUT, b"s").unwrap();
            }
        }
        server.flush(now).unwrap();
        client.poll(now, &mut ev).unwrap();
    }
    client.connection(id).unwrap().stats().srtt_ms
}

#[test]
fn rtt_leaves_out_the_poll_wait() {
    // Each server flush at T acks the client packet sent at T − 32 and stamped T − 12, so the
    // ack delay is 12 ms; the client stamps that ack at T + 20: 20 + 32 − 12 = 40 ms. With the
    // poll's `now` as the stamp, the same run reads 32 + 32 − 0 = 64 ms.
    let stamped = steady_srtt(true);
    let default = steady_srtt(false);
    println!("srtt with stamps {stamped:.3} ms, with the poll's now {default:.3} ms");
    assert!((stamped - 40.0).abs() <= 0.25, "stamped srtt {stamped}");
    assert!((default - 64.0).abs() <= 0.25, "default srtt {default}");
}

#[test]
fn simulated_arrivals_are_stamped_between_polls() {
    let run = || {
        let mut w = World::with(
            2,
            |_| None,
            |sdesc| {
                sdesc.conditioner = Some(arrivals_only(
                    LinkModel {
                        latency_ms: 30.0,
                        jitter: JitterModel::Normal { sigma_ms: 5.0 },
                        ..LinkModel::default()
                    },
                    9,
                ));
            },
        );
        let mut polls = vec![w.now];
        let mut stamps: Vec<(u32, NetInstant, NetInstant, NetInstant)> = Vec::new();
        for t in 0u32..300 {
            for i in 0..2 {
                if w.all_connected() {
                    let _ = w.client_conn(i).send(INPUT, &t.to_le_bytes());
                }
            }
            let previous = *polls.last().unwrap();
            w.now = w.now.add_millis(16);
            w.step();
            polls.push(w.now);
            for m in &w.server_events.last().unwrap().messages {
                stamps.push((m.connection.0, m.packet.received_at, previous, w.now));
            }
        }
        stamps
    };
    let stamps = run();
    assert!(stamps.len() > 400, "{} messages", stamps.len());
    let between = stamps
        .iter()
        .filter(|(_, at, previous, now)| at > previous && at < now)
        .count();
    assert!(
        between > stamps.len() / 2,
        "{between} of {} between polls",
        stamps.len()
    );
    let mut last: std::collections::BTreeMap<u32, NetInstant> = Default::default();
    for (conn, at, previous, now) in &stamps {
        assert!(
            at >= previous && at <= now,
            "{at:?} outside [{previous:?}, {now:?}]"
        );
        let prev = last.insert(*conn, *at);
        assert!(prev.is_none_or(|p| p <= *at), "connection {conn} went back");
    }
    assert_eq!(stamps, run(), "the same seed gives the same stamps");
}

#[test]
fn an_ordered_message_acked_behind_a_missing_one_is_not_delivered() {
    // The client's path drops datagrams over 300 bytes (an MTU black hole): `older` (800 bytes)
    // is lost at every resend, while `newer` (small) behind it arrives and is acked (REPL-33).
    let link = |max_datagram: Option<u16>| NetConditioner {
        upstream: LinkModel {
            latency_ms: 10.0,
            max_datagram,
            ..LinkModel::default()
        },
        downstream: LinkModel {
            latency_ms: 10.0,
            ..LinkModel::default()
        },
        seed: 1,
    };
    let mut w = World::with(1, |_| Some(link(None)), |_| {});
    w.run(1_000, 10);
    assert!(w.all_connected());
    assert!(w.clients[0].set_conditioner(&link(Some(300))));
    let older = w.client_conn(0).send(EVENTS, &[7; 800]).unwrap();
    w.run(10, 10);
    let newer = w.client_conn(0).send(EVENTS, b"newer").unwrap();
    let unordered = w.client_conn(0).send(BLOBS, b"any order").unwrap();
    w.run(500, 10);
    let c = w.client_conn(0);
    assert_eq!(c.is_acked(older), AckState::Pending);
    assert_eq!(c.is_acked(newer), AckState::Acked);
    assert_eq!(
        c.is_delivered(EVENTS, newer),
        AckState::Pending,
        "acked behind `older`"
    );
    assert_eq!(c.is_delivered(EVENTS, older), AckState::Pending);
    assert_eq!(c.delivered_below(EVENTS), Some(older));
    // An unordered channel delivers on arrival: delivered is acked.
    assert_eq!(c.is_delivered(BLOBS, unordered), AckState::Acked);
    assert_eq!(c.delivered_below(BLOBS), None);
    // The wrong channel, or an id never sent, is not an answer.
    assert_eq!(c.is_delivered(BLOBS, newer), AckState::Unknown);
    assert_eq!(c.is_delivered(EVENTS, unordered), AckState::Unknown);
    let unsent = MessageId(unordered.0 + 1);
    assert_eq!(c.is_delivered(EVENTS, unsent), AckState::Unknown);
    assert!(w.server_messages(EVENTS).is_empty());
    assert!(w.clients[0].set_conditioner(&link(None)));
    w.run(2_000, 10);
    let c = w.client_conn(0);
    assert_eq!(c.is_delivered(EVENTS, older), AckState::Acked);
    assert_eq!(c.is_delivered(EVENTS, newer), AckState::Acked);
    assert_eq!(
        w.server_messages(EVENTS),
        vec![vec![7; 800], b"newer".to_vec()]
    );
    // An unreliable message: delivered is acked.
    let input = w.client_conn(0).send(INPUT, b"seen").unwrap();
    w.run(100, 10);
    assert_eq!(w.client_conn(0).is_delivered(INPUT, input), AckState::Acked);
}

#[test]
fn an_ordered_message_out_of_the_ring_is_answered_from_its_channel() {
    // REPL-33's review F1: a reliable ordered message whose state left the 16,384-message ring
    // is still answered exactly from its channel, `Pending` while held and `Acked` once the
    // channel catches up, never `Unknown` and never `Acked` early.
    let link = |max_datagram: Option<u16>| NetConditioner {
        upstream: LinkModel {
            latency_ms: 10.0,
            max_datagram,
            ..LinkModel::default()
        },
        downstream: LinkModel {
            latency_ms: 10.0,
            ..LinkModel::default()
        },
        seed: 1,
    };
    let mut w = World::with(1, |_| Some(link(None)), |_| {});
    w.run(1_000, 10);
    assert!(w.all_connected());
    assert!(w.clients[0].set_conditioner(&link(Some(300))));
    let held = w.client_conn(0).send(EVENTS, &[7; 800]).unwrap();
    let behind = w.client_conn(0).send(EVENTS, b"behind").unwrap();
    // Push both out of the ring with unreliable messages.
    for _ in 0..20_000 / 64 {
        for _ in 0..64 {
            w.client_conn(0).send(INPUT, b"x").unwrap();
        }
        w.run(10, 10);
    }
    let c = w.client_conn(0);
    assert_eq!(c.is_acked(held), AckState::Unknown, "out of the ring");
    assert_eq!(c.is_acked(behind), AckState::Unknown);
    assert_eq!(c.is_delivered(EVENTS, held), AckState::Pending);
    assert_eq!(c.is_delivered(EVENTS, behind), AckState::Pending);
    assert!(w.server_messages(EVENTS).is_empty());
    assert!(w.clients[0].set_conditioner(&link(None)));
    w.run(2_000, 10);
    let c = w.client_conn(0);
    assert_eq!(c.is_delivered(EVENTS, held), AckState::Acked);
    assert_eq!(c.is_delivered(EVENTS, behind), AckState::Acked);
    assert_eq!(
        w.server_messages(EVENTS),
        vec![vec![7; 800], b"behind".to_vec()]
    );
}
