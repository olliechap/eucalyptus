//! Region ping beacons (ONLN-06): the protocol, a responder that answers only pings, the
//! pinger's medians and losses, and the region pick.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};

use euc_online::beacon::{
    decode_beacon, encode_beacon, BeaconKind, BEACON_INTERVAL_MS, BEACON_PACKET_BYTES,
    BEACON_SAMPLES, BEACON_TIMEOUT_MS,
};
use euc_online::*;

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

impl BeaconSocket for Fake {
    fn send_to(&mut self, packet: &[u8; BEACON_PACKET_BYTES], to: SocketAddr) -> io::Result<()> {
        if self.fail_sends_to == Some(to) {
            return Err(io::Error::other("unreachable"));
        }
        self.sent.push((*packet, to));
        Ok(())
    }

    fn recv_from(&mut self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        Ok(self.inbox.pop_front().map(|(b, from)| {
            buf[..b.len()].copy_from_slice(&b);
            (b.len(), from)
        }))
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
        if let Some(v) = pinger.poll(&mut s, now).unwrap() {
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
    assert_eq!(pinger.poll(&mut s, finished + 1).unwrap(), None);
    assert!(s.take().is_empty());
    let by = |r: &str| v.regions.iter().find(|p| p.region == region(r)).unwrap();
    assert_eq!(
        (by("eu-west").median_ms, by("eu-west").answered),
        (Some(28), 5)
    );
    assert_eq!(
        (by("us-east").median_ms, by("us-east").answered),
        (Some(90), 3)
    );
    assert_eq!((by("far").median_ms, by("far").answered), (None, 2));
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
        assert_eq!(pinger.poll(&mut s, now).unwrap(), None);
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
        .poll(&mut s, sent_last + BEACON_TIMEOUT_MS + 1)
        .unwrap()
        .unwrap();
    assert!(v
        .regions
        .iter()
        .all(|p| p.median_ms.is_none() && p.answered == 0));
    assert_eq!(v.pick(500, &[]), None);
}

#[test]
fn ties_go_to_the_lower_region_id() {
    let v = PingVector {
        regions: vec![
            RegionPing {
                region: region("b"),
                beacon: addr(2),
                median_ms: Some(40),
                answered: 5,
            },
            RegionPing {
                region: region("a"),
                beacon: addr(1),
                median_ms: Some(40),
                answered: 4,
            },
            RegionPing {
                region: region("c"),
                beacon: addr(3),
                median_ms: Some(150),
                answered: 3,
            },
        ],
    };
    assert_eq!(v.pick(150, &[]), Some(region("a")));
    assert_eq!(v.under(150), vec![region("a"), region("b"), region("c")]);
    assert_eq!(v.under(149), vec![region("a"), region("b")]);
}

#[test]
fn a_real_beacon_on_loopback() {
    let mut beacon = BeaconResponder::bind("127.0.0.1:0").unwrap();
    let beacon_addr = beacon.local_addr().unwrap();
    let mut socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    // Junk first: the beacon drops it and answers nothing.
    socket.send_to(b"hello", beacon_addr).unwrap();
    socket.send_to(&[0u8; 200], beacon_addr).unwrap();
    let pong = encode_beacon(BeaconKind::Pong, 5);
    socket.send_to(&pong, beacon_addr).unwrap();
    let mut pinger = RegionPinger::new([(region("local"), beacon_addr)], 42);
    let mut dropped = 0;
    let mut answered = 0;
    let mut vector = None;
    // Time here is a counter the test advances; loopback answers well within a "millisecond".
    for tick in 0..10_000u64 {
        let now = tick;
        if let Some(v) = pinger.poll(&mut socket, now).unwrap() {
            vector = Some(v);
            break;
        }
        // Give the kernel time to deliver before the beacon and the pinger read.
        std::thread::sleep(std::time::Duration::from_micros(200));
        let stats = beacon.poll(64);
        dropped += stats.dropped;
        answered += stats.answered;
    }
    let v = vector.expect("the pinger finished");
    assert_eq!(answered, BEACON_SAMPLES);
    assert_eq!(dropped, 3);
    let p = &v.regions[0];
    assert_eq!(p.answered, BEACON_SAMPLES);
    assert!(p.median_ms.is_some_and(|ms| ms <= BEACON_TIMEOUT_MS));
    assert_eq!(v.pick(BEACON_TIMEOUT_MS, &[]), Some(region("local")));
}
