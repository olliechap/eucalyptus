//! Region ping beacons (ONLN-06): the protocol, a responder that answers only pings, the
//! pinger's medians and losses, and the region pick.

use std::collections::VecDeque;
use std::net::SocketAddr;

use euc_online::beacon::{
    decode_beacon, encode_beacon, BeaconKind, BEACON_INTERVAL_MS, BEACON_PACKET_BYTES,
    BEACON_SAMPLES, BEACON_TIMEOUT_MS,
};
use euc_online::*;
use euc_transport::{DatagramIo, LoopbackNet, NetInstant, TransportError, UdpIo};

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([10, 0, 0, 1], port))
}

fn region(name: &str) -> RegionId {
    RegionId(name.to_string())
}

#[test]
fn beacon_answers_only_pings() {
    let ping = encode_beacon(BeaconKind::Ping, 0x0123_4567_89ab_cdef);
    let pong = beacon_reply(&ping).unwrap();
    assert_eq!(pong.len(), ping.len());
    assert_eq!(
        decode_beacon(&pong),
        Some((BeaconKind::Pong, 0x0123_4567_89ab_cdef))
    );
    // A pong is never answered, so two beacons cannot bounce packets between them.
    assert_eq!(beacon_reply(&pong), None);
    // Every other length, including the ping with bytes added or cut.
    for n in 0..=64 {
        if n == BEACON_PACKET_BYTES {
            continue;
        }
        let mut b = vec![0u8; n];
        let k = n.min(BEACON_PACKET_BYTES);
        b[..k].copy_from_slice(&ping[..k]);
        assert_eq!(beacon_reply(&b), None, "length {n}");
    }
    // Every byte of the header changed to every other value. The nonce may be anything.
    for i in 0..8 {
        for v in 0..=255u8 {
            let mut b = ping;
            if b[i] == v {
                continue;
            }
            b[i] = v;
            let answered = beacon_reply(&b).is_some();
            assert!(!answered, "byte {i} = {v}");
        }
    }
    for i in 8..16 {
        let mut b = ping;
        b[i] ^= 0xff;
        assert!(beacon_reply(&b).is_some());
    }
    // Anything that is answered is a ping, answered with its own nonce at the same size.
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..20_000 {
        let mut b = [0u8; BEACON_PACKET_BYTES];
        for byte in &mut b {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *byte = x as u8;
        }
        if x.is_multiple_of(2) {
            b[..8].copy_from_slice(&ping[..8]);
            b[(x as usize >> 8) % 8] ^= 1 << ((x >> 16) % 8);
        }
        if let Some(reply) = beacon_reply(&b) {
            assert_eq!(&b[..8], &ping[..8]);
            assert_eq!(reply[8..], b[8..]);
        }
    }
}

/// An in-memory socket: what the pinger sent, and what it will read.
#[derive(Default)]
struct Fake {
    sent: Vec<([u8; BEACON_PACKET_BYTES], SocketAddr)>,
    inbox: VecDeque<(Vec<u8>, SocketAddr)>,
    fail_sends_to: Option<SocketAddr>,
}

impl DatagramIo for Fake {
    fn send(
        &mut self,
        _now: NetInstant,
        to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        if self.fail_sends_to == Some(to) {
            return Err(TransportError::Config("unreachable".into()));
        }
        self.sent.push((data.try_into().unwrap(), to));
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        Ok(self.inbox.pop_front().map(|(b, from)| {
            let n = b.len().min(buf.len());
            buf[..n].copy_from_slice(&b[..n]);
            (n, from)
        }))
    }

    fn local_addr(&self) -> SocketAddr {
        addr(9)
    }
}

impl Fake {
    /// Takes the pings sent so far, in order.
    fn take(&mut self) -> Vec<(u64, SocketAddr)> {
        self.sent
            .drain(..)
            .map(|(p, to)| (decode_beacon(&p).unwrap(), to))
            .map(|((kind, nonce), to)| {
                assert_eq!(kind, BeaconKind::Ping);
                (nonce, to)
            })
            .collect()
    }

    fn pong(&mut self, nonce: u64, from: SocketAddr) {
        self.inbox
            .push_back((encode_beacon(BeaconKind::Pong, nonce).to_vec(), from));
    }
}

#[test]
fn pinger_takes_the_median_of_five_and_counts_losses() {
    let (eu, us, far) = (addr(1), addr(2), addr(3));
    let mut pinger = RegionPinger::new(
        [
            (region("eu-west"), eu),
            (region("us-east"), us),
            (region("far"), far),
        ],
        7,
    );
    let mut s = Fake::default();
    // Each region's round trip for its 1st to 5th ping; `None` never comes back. eu-west's 400 ms
    // ping is slow but within the timeout; us-east loses two; far answers twice.
    let plan = |to: SocketAddr, n: usize| -> Option<u64> {
        let eu_rtt = [30, 25, 400, 28, 27];
        let us_rtt = [Some(90), Some(95), Some(85), None, None];
        match to {
            t if t == eu => Some(eu_rtt[n]),
            t if t == us => us_rtt[n],
            _ => (n < 2).then_some(10),
        }
    };
    let mut sent = [0usize; 3];
    let mut due: Vec<(u64, u64, SocketAddr)> = Vec::new();
    let mut vector = None;
    for now in 0..5_000u64 {
        // Deliver what is due, each pong after a decoy from the wrong address, one with a
        // nonce nobody sent, a ping, and before a repeat of itself.
        due.sort();
        while due.first().is_some_and(|(at, ..)| *at <= now) {
            let (_, nonce, from) = due.remove(0);
            s.pong(nonce, addr(99));
            s.pong(nonce ^ 1, from);
            s.inbox
                .push_back((encode_beacon(BeaconKind::Ping, nonce).to_vec(), from));
            s.pong(nonce, from);
            s.pong(nonce, from);
        }
        if let Some(v) = pinger.poll(&mut s, NetInstant::from_millis(now)).unwrap() {
            vector = Some((now, v));
            break;
        }
        let pings = s.take();
        if !pings.is_empty() {
            assert_eq!(pings.len(), 3, "one ping per region per round");
            assert_eq!(now % BEACON_INTERVAL_MS, 0, "rounds are an interval apart");
        }
        for (nonce, to) in pings {
            let i = usize::from(to.port() - 1);
            if let Some(rtt) = plan(to, sent[i]) {
                due.push((now + rtt, nonce, to));
            }
            sent[i] += 1;
        }
    }
    assert_eq!(sent, [BEACON_SAMPLES; 3]);
    let (finished, v) = vector.expect("the pinger finished");
    // The last round went out at 4 intervals; its lost pings settle after the timeout.
    assert_eq!(finished, 4 * BEACON_INTERVAL_MS + BEACON_TIMEOUT_MS + 1);
    assert!(pinger.is_done());
    assert_eq!(
        pinger
            .poll(&mut s, NetInstant::from_millis(finished + 1))
            .unwrap(),
        None
    );
    assert!(s.take().is_empty());
    let by = |r: &str| v.regions.iter().find(|p| p.region == region(r)).unwrap();
    assert_eq!(
        (by("eu-west").median_us, by("eu-west").answered),
        (Some(28_000), 5)
    );
    assert_eq!(
        (by("us-east").median_us, by("us-east").answered),
        (Some(90_000), 3)
    );
    assert_eq!((by("far").median_us, by("far").answered), (None, 2));
    assert_eq!(v.pick(150, &[]), Some(region("eu-west")));
    assert_eq!(v.pick(150, &[region("us-east")]), Some(region("us-east")));
    assert_eq!(
        v.pick(150, &[region("far"), region("us-east")]),
        Some(region("us-east"))
    );
    assert_eq!(v.pick(80, &[region("us-east")]), None);
    assert_eq!(v.pick(20, &[]), None);
    assert_eq!(v.under(150), vec![region("eu-west"), region("us-east")]);
}

#[test]
fn late_pongs_and_failed_sends_are_lost() {
    let (a, b) = (addr(1), addr(2));
    let mut pinger = RegionPinger::new([(region("a"), a), (region("b"), b)], 1);
    let mut s = Fake {
        fail_sends_to: Some(b),
        ..Fake::default()
    };
    let mut now = 0;
    let mut late = Vec::new();
    for _ in 0..BEACON_SAMPLES {
        assert_eq!(
            pinger.poll(&mut s, NetInstant::from_millis(now)).unwrap(),
            None
        );
        let pings = s.take();
        assert_eq!(pings.len(), 1, "the failed send to b is not on the wire");
        late.push(pings[0].0);
        now += BEACON_INTERVAL_MS;
    }
    // Every pong to `a` arrives after its timeout.
    let sent_last = now - BEACON_INTERVAL_MS;
    for nonce in late {
        s.pong(nonce, a);
    }
    let v = pinger
        .poll(
            &mut s,
            NetInstant::from_millis(sent_last + BEACON_TIMEOUT_MS + 1),
        )
        .unwrap()
        .unwrap();
    assert!(v
        .regions
        .iter()
        .all(|p| p.median_us.is_none() && p.answered == 0));
    assert_eq!(v.pick(500, &[]), None);
}

#[test]
fn ties_go_to_the_lower_region_id() {
    let v = PingVector {
        regions: vec![
            RegionPing {
                region: region("b"),
                beacon: addr(2),
                median_us: Some(40_000),
                answered: 5,
            },
            RegionPing {
                region: region("a"),
                beacon: addr(1),
                median_us: Some(40_000),
                answered: 4,
            },
            RegionPing {
                region: region("c"),
                beacon: addr(3),
                median_us: Some(150_000),
                answered: 3,
            },
        ],
    };
    assert_eq!(v.pick(150, &[]), Some(region("a")));
    assert_eq!(v.under(150), vec![region("a"), region("b"), region("c")]);
    assert_eq!(v.under(149), vec![region("a"), region("b")]);
}

#[test]
fn ties_and_the_cap_are_in_microseconds() {
    let at = |us| PingVector {
        regions: vec![RegionPing {
            region: region("a"),
            beacon: addr(1),
            median_us: Some(us),
            answered: 5,
        }],
    };
    assert_eq!(at(150_000).pick(150, &[]), Some(region("a")));
    assert_eq!(at(150_001).pick(150, &[]), None);
    assert_eq!(at(u64::MAX).pick(u64::MAX, &[]), Some(region("a")));
}

#[test]
fn beacon_first_byte_is_not_mnp_quic_or_stun() {
    for kind in [BeaconKind::Ping, BeaconKind::Pong] {
        let p = encode_beacon(kind, u64::MAX);
        assert!((0x04..=0x0F).contains(&p[0]), "{:#x}", p[0]);
        assert!(!euc_transport::wire::is_mnp_first_byte(p[0]));
        assert_eq!(&p[1..4], b"EUC");
    }
}

#[test]
fn beacon_drops_low_source_ports() {
    let net = LoopbackNet::new();
    let beacon_addr = addr(7000);
    let mut beacon = BeaconResponder::new(net.socket(beacon_addr).unwrap());
    let now = NetInstant::ZERO;
    let ping = encode_beacon(BeaconKind::Ping, 11);
    let mut buf = [0u8; 64];
    for (port, answered) in [
        (0, false),
        (53, false),
        (1023, false),
        (1024, true),
        (50_000, true),
    ] {
        let mut client = net.socket(addr(port)).unwrap();
        client.send(now, beacon_addr, &ping).unwrap();
        let stats = beacon.poll(now, 16);
        assert_eq!(
            stats,
            BeaconStats {
                answered: usize::from(answered),
                dropped: usize::from(!answered),
                capped: 0,
            },
            "port {port}"
        );
        let got = client.recv(now, &mut buf).unwrap();
        assert_eq!(got.is_some(), answered, "port {port}");
        if let Some((n, from)) = got {
            assert_eq!((n, from), (BEACON_PACKET_BYTES, beacon_addr));
            assert_eq!(decode_beacon(&buf[..n]), Some((BeaconKind::Pong, 11)));
        }
    }
    assert_eq!(beacon.local_addr(), beacon_addr);
}

#[test]
fn pinger_matches_ipv4_mapped_beacon_addresses() {
    let mapped: SocketAddr = "[::ffff:10.0.0.1]:4000".parse().unwrap();
    let plain: SocketAddr = "10.0.0.1:4000".parse().unwrap();
    let mut pinger = RegionPinger::new([(region("mapped"), mapped)], 3);
    let mut s = Fake::default();
    let mut vector = None;
    for now in 0..2_000u64 {
        if let Some(v) = pinger.poll(&mut s, NetInstant::from_millis(now)).unwrap() {
            vector = Some(v);
            break;
        }
        for (nonce, to) in s.take() {
            assert_eq!(to, plain, "pings go to the canonical address");
            s.pong(nonce, plain);
        }
    }
    let v = vector.expect("the pinger finished");
    assert_eq!(v.regions[0].beacon, plain);
    assert_eq!(v.regions[0].answered, BEACON_SAMPLES);
}

#[test]
fn a_real_beacon_on_loopback() {
    let local = |s: &str| s.parse::<SocketAddr>().unwrap();
    let mut beacon = BeaconResponder::new(UdpIo::bind(local("127.0.0.1:0")).unwrap());
    let beacon_addr = beacon.local_addr();
    let mut socket = UdpIo::bind(local("127.0.0.1:0")).unwrap();
    let t0 = NetInstant::ZERO;
    // Junk first: the beacon drops it and answers nothing.
    socket.send(t0, beacon_addr, b"hello").unwrap();
    socket.send(t0, beacon_addr, &[0u8; 200]).unwrap();
    let pong = encode_beacon(BeaconKind::Pong, 5);
    socket.send(t0, beacon_addr, &pong).unwrap();
    let mut pinger = RegionPinger::new([(region("local"), beacon_addr)], 42);
    let (mut dropped, mut answered) = (0, 0);
    let mut vector = None;
    // Time here is a counter the test advances by 1 µs a step; loopback answers well within
    // the timeout's million steps.
    for step in 0..20_000_000u64 {
        let now = NetInstant::from_micros(step);
        if let Some(v) = pinger.poll(&mut socket, now).unwrap() {
            vector = Some(v);
            break;
        }
        std::thread::yield_now();
        let stats = beacon.poll(now, 64);
        dropped += stats.dropped;
        answered += stats.answered;
    }
    let v = vector.expect("the pinger finished");
    assert_eq!(answered, BEACON_SAMPLES);
    assert_eq!(dropped, 3);
    let p = &v.regions[0];
    assert_eq!(p.answered, BEACON_SAMPLES);
    assert!(p.median_us.is_some_and(|us| us <= BEACON_TIMEOUT_MS * 1000));
    assert_eq!(v.pick(BEACON_TIMEOUT_MS, &[]), Some(region("local")));
}
