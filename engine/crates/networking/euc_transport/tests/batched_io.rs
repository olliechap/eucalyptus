//! The batched server backend (TRAN-02) over real UDP on loopback. No assertion reads a clock:
//! waits are bounded loops.

mod common;

use std::time::Duration;

use common::*;
use euc_platform::{open_udp, reuse_port_balances, UdpOptions};
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const EVENTS: ChannelId = ChannelId(2);

fn server_desc(config: TransportConfig) -> EndpointDesc {
    EndpointDesc {
        config,
        ..EndpointDesc::server(PROTOCOL, layout(), server_key())
    }
}

fn config(io_threads: u32) -> TransportConfig {
    TransportConfig {
        io_threads,
        ..TransportConfig::default()
    }
}

/// Runs `step` until it returns true: a bounded number of paced steps, not a clock.
fn until(what: &str, mut step: impl FnMut() -> bool) {
    for _ in 0..20_000 {
        if step() {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("never happened: {what}");
}

/// The thread count a group of `want` gets on this platform.
fn group(want: usize) -> usize {
    if reuse_port_balances() {
        want
    } else {
        1
    }
}

#[test]
fn server_batched_round_trip() {
    let mut server = Endpoint::bind_udp(server_desc(config(2)), addr(0)).unwrap();
    let info = server.socket_info().unwrap();
    assert_eq!(info.backend, IoBackend::Batched);
    assert_eq!((info.threads, info.threads_alive), (group(2), group(2)));
    let saddr = server.local_addr();
    let start = NetInstant::now();
    let mut clients: Vec<Endpoint> = (0..8)
        .map(|_| Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), addr(0)).unwrap())
        .collect();
    assert_eq!(
        clients[0].socket_info().unwrap().backend,
        IoBackend::Portable
    );
    let ids: Vec<ConnectionId> = clients
        .iter_mut()
        .enumerate()
        .map(|(i, c)| {
            c.connect(start, token_for(i as u64 + 1, saddr, start.as_secs(), 30))
                .unwrap()
        })
        .collect();
    const TICKS: u32 = 200;
    let mut ev = TransportEvents::default();
    let mut server_got: Vec<Vec<u32>> = vec![Vec::new(); 8];
    let mut client_got: Vec<Vec<u32>> = vec![Vec::new(); 8];
    let (mut unreliable_sent, mut unreliable_got) = (0u32, 0u32);
    let mut by_conn = std::collections::BTreeMap::new();
    let mut tick = [0u32; 8];
    until("200 reliable messages each way for 8 clients", || {
        let now = NetInstant::now();
        for (i, c) in clients.iter_mut().enumerate() {
            if c.connection(ids[i]).is_some_and(|c| c.is_connected()) && tick[i] < TICKS {
                let conn = c.connection_mut(ids[i]).unwrap();
                conn.send(EVENTS, &tick[i].to_le_bytes()).unwrap();
                conn.send(INPUT, &[i as u8; 32]).unwrap();
                unreliable_sent += 1;
                tick[i] += 1;
            }
            c.flush(now).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        for m in &ev.messages {
            let client = server.connection(m.connection).unwrap().client_id().0 as usize - 1;
            by_conn.insert(m.connection, client);
            match m.channel {
                EVENTS => {
                    let n = u32::from_le_bytes(m.payload[..4].try_into().unwrap());
                    server_got[client].push(n);
                    // Echo it back on the reliable channel, and once unreliably.
                    let conn = server.connection_mut(m.connection).unwrap();
                    conn.send(EVENTS, &m.payload).unwrap();
                    conn.send(INPUT, &m.payload).unwrap();
                }
                INPUT => unreliable_got += 1,
                _ => {}
            }
        }
        server.flush(now).unwrap();
        for (i, c) in clients.iter_mut().enumerate() {
            c.poll(now, &mut ev).unwrap();
            for m in ev.messages.iter().filter(|m| m.channel == EVENTS) {
                client_got[i].push(u32::from_le_bytes(m.payload[..4].try_into().unwrap()));
            }
        }
        client_got.iter().all(|g| g.len() == TICKS as usize)
    });
    let want: Vec<u32> = (0..TICKS).collect();
    for i in 0..8 {
        assert_eq!(server_got[i], want, "client {i} to server");
        assert_eq!(client_got[i], want, "server to client {i}");
    }
    assert_eq!(by_conn.len(), 8);
    // Loopback does not lose datagrams; allow a little for a busy machine.
    assert!(
        unreliable_got * 100 >= unreliable_sent * 95,
        "{unreliable_got} of {unreliable_sent} unreliable messages arrived"
    );
    let info = server.socket_info().unwrap();
    assert_eq!(
        (info.io_dropped, info.io_truncated, info.send_dropped),
        (0, 0, 0)
    );
    // TRAN-18: eight clients that connect together and send from their first tick, before and
    // after the confirmed set holds them, are never shed at the defaults.
    assert_eq!(
        (info.io_unconfirmed_drops, info.io_unconfirmed_cap_drops),
        (0, 0)
    );
}

#[test]
fn sends_from_a_group_reach_every_peer_in_order() {
    let mut io = ServerUdpIo::bind(addr(0), &config(3)).unwrap();
    assert_eq!(io.threads(), group(3));
    let peers: Vec<_> = (0..6)
        .map(|_| open_udp(addr(0), UdpOptions::default()).unwrap())
        .collect();
    let now = NetInstant::now();
    // 150 per peer: full 64-datagram batches, and a final partial one at the pump.
    for n in 0u32..150 {
        for p in &peers {
            io.send(now, p.local_addr().unwrap(), &n.to_le_bytes())
                .unwrap();
        }
    }
    io.pump(now).unwrap();
    let mut buf = [0u8; 64];
    for p in &peers {
        let mut got = Vec::new();
        until("150 datagrams at one peer", || {
            while let Some((n, from)) = p.recv_from(&mut buf).unwrap() {
                assert_eq!((n, from), (4, io.local_addr()));
                got.push(u32::from_le_bytes(buf[..4].try_into().unwrap()));
            }
            got.len() == 150
        });
        assert_eq!(got, (0..150).collect::<Vec<_>>());
    }
    assert_eq!(io.socket_info().unwrap().send_dropped, 0);
}

#[test]
fn handshake_replies_leave_in_the_same_poll() {
    let mut server = Endpoint::bind_udp(server_desc(TransportConfig::default()), addr(0)).unwrap();
    let mut client = Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), addr(0)).unwrap();
    let start = NetInstant::now();
    client
        .connect(
            start,
            token_for(1, server.local_addr(), start.as_secs(), 30),
        )
        .unwrap();
    client.flush(start).unwrap();
    let mut ev = TransportEvents::default();
    // The server polls, and never flushes: its challenge must leave inside poll.
    until("the server answers the request", || {
        server.poll(NetInstant::now(), &mut ev).unwrap();
        server.counters().challenges_sent > 0
    });
    until("the challenge reaches the client", || {
        client.poll(NetInstant::now(), &mut ev).unwrap();
        client.counters().datagrams_received > 0
    });
}

#[test]
fn portable_stays_selectable_on_a_server() {
    let config = TransportConfig {
        io_backend: IoBackend::Portable,
        ..TransportConfig::default()
    };
    let server = Endpoint::bind_udp(server_desc(config), addr(0)).unwrap();
    let info = server.socket_info().unwrap();
    assert_eq!((info.backend, info.threads), (IoBackend::Portable, 0));
}

#[test]
fn foreign_datagrams_reach_the_classifier() {
    let mut server = Endpoint::bind_udp(server_desc(TransportConfig::default()), addr(0)).unwrap();
    let peer = open_udp(addr(0), UdpOptions::default()).unwrap();
    // A STUN binding request's header: first byte 0x00, outside MNP's 0x80 to 0xBF.
    let mut stun = [0u8; 20];
    stun[1] = 0x01;
    stun[4..8].copy_from_slice(&0x2112_A442u32.to_be_bytes());
    assert!(peer.send_to(&stun, server.local_addr()).unwrap());
    let mut ev = TransportEvents::default();
    until("the server classifies the datagram", || {
        server.poll(NetInstant::now(), &mut ev).unwrap();
        server.counters().foreign_datagrams == 1
    });
    assert_eq!(server.counters().malformed_packets, 0);
}

#[test]
fn exclusive_bind_refuses_a_taken_port() {
    let in_use = |r: Result<ServerUdpIo, TransportError>| match r {
        Err(TransportError::Io(e)) => e.kind() == std::io::ErrorKind::AddrInUse,
        _ => false,
    };
    let plain = UdpIo::bind(addr(0)).unwrap();
    // One socket binds as today, without reuse-port.
    assert!(in_use(ServerUdpIo::bind(plain.local_addr(), &config(1))));
    if !reuse_port_balances() {
        return;
    }
    assert!(in_use(ServerUdpIo::bind(plain.local_addr(), &config(2))));
    let held = ServerUdpIo::bind(addr(0), &config(2)).unwrap();
    assert_eq!(held.threads(), 2);
    assert!(
        in_use(ServerUdpIo::bind(held.local_addr(), &config(2))),
        "a second group must not join a live one"
    );
}

#[test]
fn socket_info_reports_buffers_and_dscp() {
    let asked = 256 * 1024;
    let marked = TransportConfig {
        socket_buffer: asked,
        dscp: true,
        ..config(1)
    };
    let server = Endpoint::bind_udp(server_desc(marked), addr(0)).unwrap();
    let info = server.socket_info().unwrap();
    // A platform socket with the same request reports what the server's sockets kept.
    let same = open_udp(
        addr(0),
        UdpOptions {
            send_buffer: Some(asked),
            recv_buffer: Some(asked),
            ..UdpOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        (info.send_buffer, info.recv_buffer),
        same.buffer_sizes().unwrap()
    );
    assert_eq!(
        (info.backend, info.threads, info.threads_alive),
        (IoBackend::Batched, 1, 1)
    );
    #[cfg(target_os = "linux")]
    assert!(info.dscp, "Linux allows the mark on loopback");
    let unmarked = TransportConfig {
        dscp: false,
        ..config(1)
    };
    let server = Endpoint::bind_udp(server_desc(unmarked), addr(0)).unwrap();
    assert!(!server.socket_info().unwrap().dscp);
    let net = LoopbackNet::new();
    let looped =
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(9)).unwrap();
    assert_eq!(looped.socket_info(), None);
}

#[cfg(target_os = "linux")]
#[test]
fn client_sockets_keep_os_defaults() {
    let client = Endpoint::bind_udp(
        EndpointDesc {
            config: TransportConfig {
                socket_buffer: 4 * 1024 * 1024,
                dscp: true,
                io_backend: IoBackend::Batched,
                ..TransportConfig::default()
            },
            ..EndpointDesc::client(PROTOCOL, layout())
        },
        addr(0),
    )
    .unwrap();
    let info = client.socket_info().unwrap();
    assert_eq!(
        (info.backend, info.threads, info.dscp),
        (IoBackend::Portable, 0, false)
    );
    let os_default = open_udp(addr(0), UdpOptions::default()).unwrap();
    assert_eq!(
        (info.send_buffer, info.recv_buffer),
        os_default.buffer_sizes().unwrap()
    );
}

#[test]
fn batched_stamps_are_per_batch_and_increase() {
    let mut io = ServerUdpIo::bind(addr(0), &config(1)).unwrap();
    let to = io.local_addr();
    let peer = open_udp(addr(0), UdpOptions::default()).unwrap();
    let t0 = NetInstant::now();
    assert!(peer.send_to(b"A", to).unwrap());
    until("A queued", || io.queued_datagrams() == 1);
    std::thread::sleep(Duration::from_millis(2));
    assert!(peer.send_to(b"B", to).unwrap());
    until("B queued", || io.queued_datagrams() == 2);
    let now = NetInstant::now();
    io.pump(now).unwrap();
    let mut buf = [0u8; 16];
    let (n, _, a) = io.recv_stamped(now, &mut buf).unwrap().expect("A");
    assert_eq!(&buf[..n], b"A");
    let (n, _, b) = io.recv_stamped(now, &mut buf).unwrap().expect("B");
    assert_eq!(&buf[..n], b"B");
    // B was read on the IO thread after the 2 ms sleep, A before it.
    assert!(b.since(a) >= 2_000, "A {a:?}, B {b:?}");
    // `now` is read before the take, so the lower bound has 1 ms of slack.
    let floor = NetInstant(t0.0.saturating_sub(1_000));
    for at in [a, b] {
        assert!(
            at >= floor && at <= now,
            "{at:?} outside [{floor:?}, {now:?}]"
        );
    }
}

/// TRAN-18 over real sockets: one host floods from 256 rotating ports on the same IP as four
/// connected clients. The connected clients' reliable messages all arrive (their addresses are
/// confirmed), a client from another IP joins during the flood, and the flood is shed by its
/// IP's budget and the unconfirmed share. A client joining from the flooder's own IP shares that
/// budget: its join time during the flood is reported, not asserted (a ruled risk), but once the
/// flood stops it joins within a bounded number of steps, so it is a stall, not a lockout.
#[cfg(target_os = "linux")]
#[test]
fn confirmed_peers_and_other_ips_get_through_a_port_rotating_flood() {
    use std::net::SocketAddr;
    let mut server = Endpoint::bind_udp(server_desc(config(1)), addr(0)).unwrap();
    let saddr = server.local_addr();
    let start = NetInstant::now();
    let mut clients: Vec<Endpoint> = (0..4)
        .map(|_| Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), addr(0)).unwrap())
        .collect();
    let ids: Vec<ConnectionId> = clients
        .iter_mut()
        .enumerate()
        .map(|(i, c)| {
            c.connect(start, token_for(i as u64 + 1, saddr, start.as_secs(), 30))
                .unwrap()
        })
        .collect();
    let mut ev = TransportEvents::default();
    let step = |server: &mut Endpoint, clients: &mut [Endpoint], ev: &mut TransportEvents| {
        let now = NetInstant::now();
        for c in clients.iter_mut() {
            c.flush(now).unwrap();
        }
        server.poll(now, ev).unwrap();
        let got = ev.messages.iter().filter(|m| m.channel == EVENTS).count();
        server.flush(now).unwrap();
        for c in clients.iter_mut() {
            c.poll(now, &mut TransportEvents::default()).unwrap();
        }
        got
    };
    until("four clients connect", || {
        step(&mut server, &mut clients, &mut ev);
        clients
            .iter()
            .zip(&ids)
            .all(|(c, id)| c.connection(*id).is_some_and(|c| c.is_connected()))
            && server.connections().filter(|c| c.is_connected()).count() == 4
    });
    let flood: Vec<_> = (0..256)
        .map(|_| open_udp(addr(0), UdpOptions::default()).unwrap())
        .collect();
    let junk = [0x5au8; 48];
    let other_ip = SocketAddr::from(([127, 0, 0, 3], 0));
    let mut joiners = [
        Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), other_ip).unwrap(),
        Endpoint::bind_udp(EndpointDesc::client(PROTOCOL, layout()), addr(0)).unwrap(),
    ];
    let now = NetInstant::now();
    let joined_ids: Vec<ConnectionId> = joiners
        .iter_mut()
        .enumerate()
        .map(|(i, j)| {
            j.connect(now, token_for(10 + i as u64, saddr, now.as_secs(), 30))
                .unwrap()
        })
        .collect();
    let mut joined_at: [Option<u32>; 2] = [None, None];
    let (mut sent, mut got) = (0u32, 0usize);
    for k in 0..400u32 {
        for n in 0..512usize {
            let _ = flood[n % 256].send_to(&junk, saddr);
        }
        if k < 100 {
            for (c, id) in clients.iter_mut().zip(&ids) {
                c.connection_mut(*id)
                    .unwrap()
                    .send(EVENTS, &k.to_le_bytes())
                    .unwrap();
                sent += 1;
            }
        }
        got += step(&mut server, &mut clients, &mut ev);
        let now = NetInstant::now();
        for (i, j) in joiners.iter_mut().enumerate() {
            j.flush(now).unwrap();
            j.poll(now, &mut TransportEvents::default()).unwrap();
            if joined_at[i].is_none()
                && j.connection(joined_ids[i])
                    .is_some_and(|c| c.is_connected())
            {
                joined_at[i] = Some(k);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // Every reliable message arrived while the flood was still running: the confirmed peers'
    // datagrams went ahead of it, not only after it on a resend.
    let got_in_flood = got;
    let info = server.socket_info().unwrap();
    // The flood is over: the joiner on the flooder's IP connects within a bounded wait.
    const AFTER_FLOOD_STEPS: u32 = 3000;
    let mut joined_after = None;
    for k in 0..AFTER_FLOOD_STEPS {
        if joined_at[1].is_some() {
            break;
        }
        step(&mut server, &mut clients, &mut ev);
        let now = NetInstant::now();
        let j = &mut joiners[1];
        j.flush(now).unwrap();
        j.poll(now, &mut TransportEvents::default()).unwrap();
        if j.connection(joined_ids[1])
            .is_some_and(|c| c.is_connected())
        {
            joined_after = Some(k);
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    println!(
        "rotating flood: {sent} reliable messages from confirmed clients, {got_in_flood} arrived \
         during the flood; a join from another IP took {:?} steps, one from the flooder's IP {:?} \
         during the flood ({:?} steps after it); IO drops: {} by IP budget, {} by the \
         unconfirmed share, {} by source, {} inbox full",
        joined_at[0],
        joined_at[1],
        joined_after,
        info.io_unconfirmed_drops,
        info.io_unconfirmed_cap_drops,
        info.io_source_drops,
        info.io_dropped,
    );
    assert!(
        joined_at[0].is_some(),
        "a client from another IP did not join"
    );
    assert!(info.io_unconfirmed_drops > 0, "the flood was not shed");
    assert_eq!(info.io_dropped, 0, "the inbox overflowed");
    assert_eq!(
        got_in_flood, sent as usize,
        "confirmed peers' messages waited for the flood to end"
    );
    assert!(
        joined_at[1].is_some() || joined_after.is_some(),
        "the joiner on the flooder's IP did not connect within {AFTER_FLOOD_STEPS} steps of the \
         flood ending"
    );
}

/// A browser session as the WebTransport gateway relays it (TRAN-35): a socket of its own on the
/// gateway's loopback address, and a relay frame naming the player in front of every datagram.
struct RelayedUdp {
    inner: UdpIo,
    player: std::net::SocketAddr,
}

impl DatagramIo for RelayedUdp {
    fn send(
        &mut self,
        now: NetInstant,
        to: std::net::SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        let mut framed = vec![0u8; relay::MAX_RELAY_FRAME + data.len()];
        let n = relay::write_relay_frame(self.player, &mut framed).unwrap();
        framed.truncate(n + data.len());
        framed[n..].copy_from_slice(data);
        self.inner.send(now, to, &framed)
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, std::net::SocketAddr)>, TransportError> {
        self.inner.recv(now, buf)
    }

    fn local_addr(&self) -> std::net::SocketAddr {
        self.player
    }
}

/// Steps until the relayed client on `gateway` (a fresh session) is connected, flooding the
/// server from another session on the same gateway address when `flood` is set, and returns
/// the steps it took.
fn relayed_join_steps(flood: bool) -> (u32, SocketInfo) {
    use std::net::{IpAddr, SocketAddr};
    let gateway: IpAddr = [127, 0, 0, 13].into();
    let mut desc = server_desc(config(1));
    desc.trusted_gateways = vec![gateway];
    let mut server = Endpoint::bind_udp(desc, addr(0)).unwrap();
    let saddr = server.local_addr();
    let flooder = open_udp(SocketAddr::new(gateway, 0), UdpOptions::default()).unwrap();
    // `Payload` packets for no connection, which the endpoint drops without the handshake limiter:
    // requests or responses would empty the flooder's limiter bucket, and under the limiter's
    // random key the joiner shares that bucket in 1 bind of 256 and never joins (TRAN-51).
    let mut junk = [0x94u8; 64];
    relay::write_relay_frame("203.0.113.7:5000".parse().unwrap(), &mut junk).unwrap();
    let io = RelayedUdp {
        inner: UdpIo::bind(SocketAddr::new(gateway, 0)).unwrap(),
        player: "203.0.113.8:5001".parse().unwrap(),
    };
    let mut joiner = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let now = NetInstant::now();
    let id = joiner
        .connect(now, token_for(1, saddr, now.as_secs(), 30))
        .unwrap();
    let mut ev = TransportEvents::default();
    for k in 0..2_000u32 {
        if flood {
            for _ in 0..512 {
                let _ = flooder.send_to(&junk, saddr);
            }
        }
        let now = NetInstant::now();
        joiner.flush(now).unwrap();
        // Let the IO thread take this step's datagrams before the server polls.
        std::thread::sleep(Duration::from_millis(2));
        let now = NetInstant::now();
        server.poll(now, &mut ev).unwrap();
        server.flush(now).unwrap();
        std::thread::sleep(Duration::from_millis(2));
        joiner
            .poll(NetInstant::now(), &mut TransportEvents::default())
            .unwrap();
        if joiner.connection(id).is_some_and(|c| c.is_connected()) {
            let peer = server.connections().next().unwrap().peer_addr();
            assert_eq!(peer, "203.0.113.8:5001".parse().unwrap());
            assert_eq!(
                server.counters().rate_limited_drops,
                0,
                "the flood reached the handshake limiter"
            );
            return (k + 1, server.socket_info().unwrap());
        }
    }
    panic!("the relayed client never joined (flood {flood})");
}

/// TRAN-35 (reviews/tran35-relay-framing-ruling.md C4): on the batched backend, every session of
/// a trusted gateway takes its own unconfirmed budget, so one browser session flooding junk
/// through the gateway does not stall another session's join, which needs no more steps than
/// with no flood. (Sources on an untrusted IP still share one budget: TRAN-18's test above and
/// `server_io`'s unit test.)
#[cfg(target_os = "linux")]
#[test]
fn a_flooding_gateway_session_does_not_stall_another_sessions_join() {
    let (quiet, _) = relayed_join_steps(false);
    let (flooded, info) = relayed_join_steps(true);
    println!("relayed join: {quiet} steps alone, {flooded} beside a flooding session");
    assert!(info.io_unconfirmed_drops > 0, "the flood was not shed");
    assert!(
        flooded <= quiet.max(3),
        "a flooding session stalled another session's join: {flooded} steps, {quiet} alone"
    );
}
