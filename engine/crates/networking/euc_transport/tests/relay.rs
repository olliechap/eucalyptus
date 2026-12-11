//! Players relayed by a WebTransport gateway (TRAN-35): the server keys its per-address
//! defences on the address the gateway's frame names, and reads frames only from a gateway it
//! trusts.

mod common;

use std::net::{IpAddr, SocketAddr};

use common::*;
use euc_transport::relay::{self, write_relay_frame, MAX_RELAY_FRAME, RELAY_TAG};
use euc_transport::*;

const SERVER: u16 = 40_000;

/// What the gateway does for one browser session, folded into the client's IO: the session's own
/// loopback port, a frame naming the player in front of every datagram to the server, and the
/// server's unframed replies handed back as if from the server.
struct RelayedIo {
    port: LoopbackIo,
    player: SocketAddr,
    claim: std::sync::Arc<std::sync::Mutex<SocketAddr>>,
    /// The largest datagram the server sent this player.
    largest_down: std::sync::Arc<std::sync::Mutex<usize>>,
}

impl DatagramIo for RelayedIo {
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError> {
        let mut framed = vec![0u8; MAX_RELAY_FRAME + data.len()];
        let claim = *self.claim.lock().unwrap();
        let n = write_relay_frame(claim, &mut framed).unwrap();
        framed.truncate(n + data.len());
        framed[n..].copy_from_slice(data);
        self.port.send(now, to, &framed)
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        let got = self.port.recv(now, buf)?;
        if let Some((n, _)) = got {
            let mut largest = self.largest_down.lock().unwrap();
            *largest = (*largest).max(n);
        }
        Ok(got)
    }

    fn local_addr(&self) -> SocketAddr {
        self.player
    }
}

struct Relayed {
    world: World,
    claims: Vec<std::sync::Arc<std::sync::Mutex<SocketAddr>>>,
    largest_down: Vec<std::sync::Arc<std::sync::Mutex<usize>>>,
}

fn player(i: u8) -> SocketAddr {
    SocketAddr::new(IpAddr::from([203, 0, 113, i]), 50_000 + u16::from(i))
}

/// A server trusting `trusted`, with `players` browser players relayed through the gateway on
/// 127.0.0.1, each on its own session port (42,000 up) and with its own token.
fn relayed(players: &[SocketAddr], trusted: &[IpAddr]) -> Relayed {
    let trusted = trusted.to_vec();
    let mut world = World::with(0, |_| None, move |d| d.trusted_gateways = trusted);
    let mut claims = Vec::new();
    let mut largest_down = Vec::new();
    for (i, p) in players.iter().enumerate() {
        let claim = std::sync::Arc::new(std::sync::Mutex::new(*p));
        let largest = std::sync::Arc::new(std::sync::Mutex::new(0));
        let io = RelayedIo {
            port: world.net.socket(addr(42_000 + i as u16)).unwrap(),
            player: *p,
            claim: claim.clone(),
            largest_down: largest.clone(),
        };
        largest_down.push(largest);
        let mut client =
            Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
        let id = client
            .connect(
                world.now,
                token_for(i as u64 + 1, addr(SERVER), START.as_secs(), 30),
            )
            .unwrap();
        world.clients.push(client);
        world.ids.push(id);
        world.client_events.push(Vec::new());
        claims.push(claim);
    }
    Relayed {
        world,
        claims,
        largest_down,
    }
}

const LOCALHOST: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

#[test]
fn relayed_players_connect_and_the_server_sees_their_addresses() {
    let players = [player(7), "[2001:db8::9]:443".parse().unwrap()];
    let mut r = relayed(&players, &[LOCALHOST]);
    r.world.run(200, 10);
    assert!(r.world.all_connected());
    for (i, p) in players.iter().enumerate() {
        let conn = r.world.server_conn_of(i as u64 + 1);
        assert_eq!(conn.peer_addr(), *p);
        assert_eq!(conn.remote_addr(), addr(42_000 + i as u16));
    }
    // Both ways through the relay.
    let events = ChannelId(2);
    let id = r.world.ids[0];
    r.world.clients[0]
        .connection_mut(id)
        .unwrap()
        .send(events, b"up")
        .unwrap();
    let sid = r.world.server_conn_of(1).id();
    r.world
        .server
        .connection_mut(sid)
        .unwrap()
        .send(events, b"down")
        .unwrap();
    r.world.run(100, 10);
    assert_eq!(r.world.server_messages(events), vec![b"up".to_vec()]);
    assert_eq!(r.world.client_messages(0, events), vec![b"down".to_vec()]);
    let c = r.world.server.counters();
    assert!(c.relay_frames > 0);
    assert_eq!(
        (
            c.relay_untrusted,
            c.relay_malformed,
            c.relay_peer_changed,
            c.malformed_packets
        ),
        (0, 0, 0, 0)
    );
}

/// A relayed player is a browser whose WebTransport session carries datagrams up to its
/// `maxDatagramSize` (about 1,200 bytes), and the gateway drops a larger one: the server never
/// probes path MTU past `net.mtu_floor` for it, where a direct client on the same clean path
/// reaches `net.mtu_max` (KERN-45, found by `xtask web-net`).
#[test]
fn the_server_never_probes_past_the_floor_for_a_relayed_player() {
    let mut r = relayed(&[player(7)], &[LOCALHOST]);
    r.world.run(3_000, 10);
    assert!(r.world.all_connected());
    let floor = TransportConfig::default().mtu;
    let conn = r.world.server_conn_of(1);
    assert_eq!(conn.mtu(), floor);
    assert_eq!(conn.stats().pmtu_probes_sent, 0, "{:?}", conn.stats());
    let largest = *r.largest_down[0].lock().unwrap();
    assert!(
        largest > 0 && largest <= usize::from(floor),
        "the server sent a {largest}-byte datagram to a relayed player"
    );
}

#[test]
fn a_frame_from_an_untrusted_address_is_foreign() {
    // The gateway trusted is 127.0.0.13; these sessions come from 127.0.0.1.
    let mut r = relayed(&[player(7)], &["127.0.0.13".parse().unwrap()]);
    r.world.run(300, 10);
    assert!(!r.world.all_connected());
    let c = r.world.server.counters();
    assert!(c.relay_untrusted > 0);
    assert_eq!(c.foreign_datagrams, c.relay_untrusted);
    assert_eq!(
        (
            c.relay_frames,
            c.malformed_packets,
            c.rate_limited_drops,
            c.connections_opened
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn a_trusted_sources_unframed_datagram_is_malformed() {
    // A direct client on a trusted address cannot connect: every datagram from there must be a
    // frame (ruling C1).
    let mut w = World::with(1, |_| None, |d| d.trusted_gateways = vec![LOCALHOST]);
    w.run(300, 10);
    assert!(!w.all_connected());
    let c = w.server.counters();
    assert!(c.relay_malformed > 0);
    assert_eq!(
        (c.relay_frames, c.malformed_packets, c.connections_opened),
        (0, 0, 0)
    );
}

#[test]
fn only_loopback_gateways_are_trusted() {
    for bad in ["10.0.0.5", "0.0.0.0", "::", "203.0.113.7", "fe80::1"] {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.trusted_gateways = vec![bad.parse().unwrap()];
        assert!(
            Endpoint::loopback(desc, &net, addr(SERVER)).is_err(),
            "{bad} was accepted"
        );
    }
    for good in ["127.0.0.1", "127.0.0.13", "::1", "::ffff:127.0.0.1"] {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.trusted_gateways = vec![good.parse().unwrap()];
        assert!(
            Endpoint::loopback(desc, &net, addr(SERVER)).is_ok(),
            "{good}"
        );
    }
    assert_eq!(
        relay::parse_trusted_gateways("127.0.0.13, ::1")
            .unwrap()
            .len(),
        2
    );
    assert!(relay::parse_trusted_gateways("127.0.0.13, nope").is_err());
}

#[test]
fn a_mapped_loopback_source_matches_a_plain_entry() {
    let mut w = World::with(0, |_| None, |d| d.trusted_gateways = vec![LOCALHOST]);
    let mapped: SocketAddr = "[::ffff:127.0.0.1]:42000".parse().unwrap();
    let io = RelayedIo {
        port: w.net.socket(mapped).unwrap(),
        player: player(7),
        claim: std::sync::Arc::new(std::sync::Mutex::new(player(7))),
        largest_down: Default::default(),
    };
    let mut client = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let id = client
        .connect(w.now, token_for(1, addr(SERVER), START.as_secs(), 30))
        .unwrap();
    w.clients.push(client);
    w.ids.push(id);
    w.client_events.push(Vec::new());
    w.run(200, 10);
    assert!(w.all_connected());
    assert_eq!(w.server_conn_of(1).peer_addr(), player(7));
}

#[test]
fn with_no_gateway_trusted_a_frame_is_only_foreign() {
    let mut r = relayed(&[], &[]);
    let mut port = r.world.net.socket(addr(42_500)).unwrap();
    let mut frame = [0x80u8; 64];
    write_relay_frame(player(7), &mut frame).unwrap();
    port.send(r.world.now, addr(SERVER), &frame).unwrap();
    r.world.run(20, 10);
    let c = r.world.server.counters();
    assert_eq!(
        c,
        EndpointCounters {
            datagrams_received: 1,
            bytes_received: 64,
            foreign_datagrams: 1,
            ..EndpointCounters::default()
        }
    );
}

#[test]
fn a_ban_closes_only_the_banned_players_session() {
    let mut r = relayed(&[player(7), player(8)], &[LOCALHOST]);
    r.world.run(200, 10);
    assert!(r.world.all_connected());
    let until = r.world.now.add_millis(60_000);
    r.world.server.ban(player(7).ip(), until);
    r.world.run(300, 10);
    assert!(!r.world.clients[0]
        .connection(r.world.ids[0])
        .is_some_and(|c| c.is_connected()));
    assert!(r.world.clients[1]
        .connection(r.world.ids[1])
        .is_some_and(|c| c.is_connected()));
    // A player the frame named in mapped form is banned by the IPv4 address.
    let mapped: SocketAddr = "[::ffff:198.51.100.9]:7000".parse().unwrap();
    let mut r2 = relayed(&[mapped], &[LOCALHOST]);
    r2.world.run(200, 10);
    assert!(r2.world.all_connected());
    assert_eq!(
        r2.world.server_conn_of(1).peer_addr(),
        "198.51.100.9:7000".parse().unwrap()
    );
    let until = r2.world.now.add_millis(60_000);
    r2.world.server.ban("198.51.100.9".parse().unwrap(), until);
    r2.world.run(300, 10);
    assert!(!r2.world.all_connected());
    // Banning the gateway's own address bans no relayed player.
    let mut r = relayed(&[player(7)], &[LOCALHOST]);
    r.world.run(200, 10);
    r.world
        .server
        .ban(LOCALHOST, r.world.now.add_millis(60_000));
    r.world.run(300, 10);
    assert!(r.world.all_connected());
}

#[test]
fn a_token_used_by_one_player_is_refused_to_another() {
    let mut r = relayed(&[player(7)], &[LOCALHOST]);
    r.world.run(200, 10);
    assert!(r.world.all_connected());
    // Player 8, through another session port, with player 7's token.
    let io = RelayedIo {
        port: r.world.net.socket(addr(42_100)).unwrap(),
        player: player(8),
        claim: std::sync::Arc::new(std::sync::Mutex::new(player(8))),
        largest_down: Default::default(),
    };
    let mut thief = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let id = thief
        .connect(r.world.now, token_for(1, addr(SERVER), START.as_secs(), 30))
        .unwrap();
    let refused = r.world.server.counters().tokens_refused;
    r.world.clients.push(thief);
    r.world.ids.push(id);
    r.world.client_events.push(Vec::new());
    r.world.run(300, 10);
    assert!(!r.world.clients[1]
        .connection(id)
        .is_some_and(|c| c.is_connected()));
    assert!(r.world.server.counters().tokens_refused > refused);
}

#[test]
fn a_session_that_changes_its_player_is_dropped_and_counted() {
    let mut r = relayed(&[player(7)], &[LOCALHOST]);
    r.world.run(200, 10);
    assert!(r.world.all_connected());
    let before = r.world.server_conn_of(1).stats().clone();
    *r.claims[0].lock().unwrap() = player(9);
    let events = ChannelId(2);
    let id = r.world.ids[0];
    r.world.clients[0]
        .connection_mut(id)
        .unwrap()
        .send(events, b"as someone else")
        .unwrap();
    r.world.run(100, 10);
    assert!(r.world.server_messages(events).is_empty());
    let c = r.world.server.counters();
    assert!(c.relay_peer_changed > 0);
    assert_eq!(c.malformed_packets, 0);
    let conn = r.world.server_conn_of(1);
    assert_eq!(conn.peer_addr(), player(7));
    let after = conn.stats();
    assert_eq!(
        (
            after.malformed_packets,
            after.rate_limited_drops,
            after.replays_rejected
        ),
        (
            before.malformed_packets,
            before.rate_limited_drops,
            before.replays_rejected
        )
    );
}

#[test]
fn a_response_naming_another_player_fails_the_cookie() {
    let mut r = relayed(&[player(7)], &[LOCALHOST]);
    // The request goes out and the challenge comes back in the first step; the response then
    // names another player.
    r.world.step();
    *r.claims[0].lock().unwrap() = player(9);
    r.world.run(300, 10);
    assert!(!r.world.all_connected());
    let c = r.world.server.counters();
    assert_eq!(c.connections_opened, 0);
    assert!(c.challenges_sent > 0);
    // Back to the player the challenge was for: it connects.
    *r.claims[0].lock().unwrap() = player(7);
    r.world.run(1_000, 10);
    assert!(r.world.all_connected());
}

#[test]
fn a_bad_frame_from_a_trusted_gateway_is_dropped_and_counted() {
    let mut r = relayed(&[], &[LOCALHOST]);
    let mut port = r.world.net.socket(addr(42_500)).unwrap();
    let now = r.world.now;
    for bad in [
        vec![RELAY_TAG],
        vec![RELAY_TAG, 2, 4, 1, 2, 3, 4, 0, 1, 0x80],
        vec![RELAY_TAG, 1, 5, 1, 2, 3, 4, 0, 1, 0x80],
        vec![RELAY_TAG, 1, 6, 1, 2, 3],
    ] {
        port.send(now, addr(SERVER), &bad).unwrap();
    }
    // A frame naming no player: port 0, multicast, unspecified.
    for peer in ["203.0.113.7:0", "224.0.0.1:5000", "0.0.0.0:5000"] {
        let mut frame = [0x80u8; 64];
        write_relay_frame(peer.parse().unwrap(), &mut frame).unwrap();
        port.send(now, addr(SERVER), &frame).unwrap();
    }
    // A frame inside a frame, and a frame around nothing.
    let mut nested = [0x80u8; 64];
    let n = write_relay_frame(player(7), &mut nested).unwrap();
    write_relay_frame(player(8), &mut nested[n..]).unwrap();
    port.send(now, addr(SERVER), &nested).unwrap();
    port.send(now, addr(SERVER), &nested[..n]).unwrap();
    r.world.run(20, 10);
    let c = r.world.server.counters();
    assert_eq!(c.relay_malformed, 9);
    assert_eq!(
        (c.relay_frames, c.malformed_packets, c.foreign_datagrams),
        (0, 0, 0)
    );
}

#[test]
fn the_limiter_keys_on_the_player_not_the_gateway() {
    // Player 7 floods connection requests through the gateway; players 8 to 10 still connect.
    // The limiter's buckets are a keyed hash with a random key, so one honest player may share
    // player 7's bucket (1 in 256); two of three must get through.
    let mut r = relayed(&[player(8), player(9), player(10)], &[LOCALHOST]);
    let mut port = r.world.net.socket(addr(42_600)).unwrap();
    let mut request = vec![0u8; MAX_RELAY_FRAME + 1_200];
    let n = write_relay_frame(player(7), &mut request).unwrap();
    wire::Header {
        kind: wire::PacketType::ConnectionRequest,
        flags: 0,
        connection: 0,
        seq_low: 0,
    }
    .write(&mut request[n..])
    .unwrap();
    request.truncate(n + 1_200);
    for _ in 0..30 {
        r.world.now = r.world.now.add_millis(10);
        for _ in 0..50 {
            port.send(r.world.now, addr(SERVER), &request).unwrap();
        }
        r.world.step();
    }
    assert!(r.world.server.counters().rate_limited_drops > 0);
    let joined = (0..3)
        .filter(|i| {
            r.world.clients[*i]
                .connection(r.world.ids[*i])
                .is_some_and(|c| c.is_connected())
        })
        .count();
    assert!(
        joined >= 2,
        "{joined} of 3 honest players joined beside a flood"
    );
}
