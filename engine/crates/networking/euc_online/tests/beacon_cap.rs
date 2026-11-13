//! The beacon's reply caps (ONLN-15): one source is capped while others are still answered,
//! and every source together is capped.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};

use euc_online::beacon::{encode_beacon, BeaconKind, BEACON_LIMITER_BUCKETS};
use euc_online::*;
use euc_transport::{DatagramIo, Key, NetInstant, TransportError};

/// Counts the pongs sent to each address.
#[derive(Default)]
struct Fake {
    sent: Vec<SocketAddr>,
    inbox: VecDeque<(Vec<u8>, SocketAddr)>,
}

impl DatagramIo for Fake {
    fn send(&mut self, _: NetInstant, to: SocketAddr, _: &[u8]) -> Result<(), TransportError> {
        self.sent.push(to);
        Ok(())
    }

    fn recv(
        &mut self,
        _: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        Ok(self.inbox.pop_front().map(|(b, from)| {
            buf[..b.len()].copy_from_slice(&b);
            (b.len(), from)
        }))
    }

    fn local_addr(&self) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, 1], 7000))
    }
}

const LIMITS: BeaconLimits = BeaconLimits {
    reply_rate: 10,
    reply_burst: 20,
    global_rate: 5_000,
};

fn beacon(limits: BeaconLimits) -> BeaconResponder<Fake> {
    BeaconResponder::with_limits(Fake::default(), limits, Key::derive("beacon", b"test"))
}

/// Sends `pings` pings from `from` and polls them all at `now`.
fn ping(
    b: &mut BeaconResponder<Fake>,
    from: SocketAddr,
    pings: usize,
    now: NetInstant,
) -> BeaconStats {
    for nonce in 0..pings {
        let packet = encode_beacon(BeaconKind::Ping, nonce as u64).to_vec();
        b.io_mut().inbox.push_back((packet, from));
    }
    b.poll(now, pings)
}

fn v4(d: u8, port: u16) -> SocketAddr {
    SocketAddr::from(([198, 51, 100, d], port))
}

/// Two sources that do not share a bucket under the test key.
fn two_sources(now: NetInstant) -> (SocketAddr, SocketAddr) {
    let a = v4(1, 40_000);
    for d in 2..=255 {
        let mut b = beacon(BeaconLimits {
            reply_burst: 1,
            ..LIMITS
        });
        assert_eq!(ping(&mut b, a, 1, now).answered, 1);
        if ping(&mut b, v4(d, 40_000), 1, now).answered == 1 {
            return (a, v4(d, 40_000));
        }
    }
    panic!("every source shares one bucket");
}

#[test]
fn one_source_is_capped_and_another_is_still_answered() {
    let now = NetInstant::from_secs(100);
    let (loud, quiet) = two_sources(now);
    let mut b = beacon(LIMITS);
    let stats = ping(&mut b, loud, 1_000, now);
    assert_eq!((stats.answered, stats.capped, stats.dropped), (20, 980, 0));
    // The other source gets its whole burst at the same instant.
    let stats = ping(&mut b, quiet, 20, now);
    assert_eq!((stats.answered, stats.capped), (20, 0));
    // A second later the loud source has its rate back, and no more.
    let later = NetInstant::from_secs(101);
    let stats = ping(&mut b, loud, 1_000, later);
    assert_eq!((stats.answered, stats.capped), (10, 990));
    assert_eq!(b.io_mut().sent.iter().filter(|to| **to == loud).count(), 30);
}

#[test]
fn a_source_cannot_dodge_the_cap_by_changing_its_port() {
    let now = NetInstant::from_secs(100);
    let mut b = beacon(LIMITS);
    let answered: usize = (0..500u16)
        .map(|i| ping(&mut b, v4(1, 20_000 + i), 1, now).answered)
        .sum();
    assert_eq!(answered, 20);
}

#[test]
fn an_ipv6_64_is_one_source() {
    let now = NetInstant::from_secs(100);
    let mut b = beacon(LIMITS);
    let answered: usize = (0..500u16)
        .map(|i| {
            let ip: IpAddr = format!("2001:db8:1:2::{i:x}").parse().unwrap();
            ping(&mut b, SocketAddr::new(ip, 40_000), 1, now).answered
        })
        .sum();
    assert_eq!(answered, 20);
}

#[test]
fn every_source_together_is_capped() {
    let now = NetInstant::from_secs(100);
    let mut b = beacon(BeaconLimits {
        global_rate: 50,
        ..LIMITS
    });
    // 1,000 sources, one ping each: far under each source's cap, over the beacon's.
    let mut answered = 0;
    let mut capped = 0;
    for i in 0..1_000u32 {
        let ip = IpAddr::from([203, 0, (i >> 8) as u8, i as u8]);
        let stats = ping(&mut b, SocketAddr::new(ip, 40_000), 1, now);
        answered += stats.answered;
        capped += stats.capped;
    }
    // Sources that share a bucket and ran it dry are capped by their own bucket first, and
    // take nothing from the global budget; with 4,096 buckets and bursts of 20 none do here.
    assert_eq!((answered, capped), (50, 950));
    const { assert!(BEACON_LIMITER_BUCKETS > 256) };
}

#[test]
fn a_capped_source_takes_nothing_from_the_global_budget() {
    let now = NetInstant::from_secs(100);
    let (loud, quiet) = two_sources(now);
    let mut b = beacon(BeaconLimits {
        global_rate: 30,
        ..LIMITS
    });
    assert_eq!(ping(&mut b, loud, 10_000, now).answered, 20);
    // 10 of the 30 are left for others, however long the loud source keeps going.
    assert_eq!(ping(&mut b, quiet, 20, now).answered, 10);
}

#[test]
fn invalid_packets_take_no_token() {
    let now = NetInstant::from_secs(100);
    let mut b = beacon(LIMITS);
    let from = v4(1, 40_000);
    for _ in 0..1_000 {
        b.io_mut().inbox.push_back((vec![0u8; 16], from));
    }
    let stats = b.poll(now, 1_000);
    assert_eq!((stats.answered, stats.capped, stats.dropped), (0, 0, 1_000));
    assert_eq!(ping(&mut b, from, 20, now).answered, 20);
}

#[test]
fn an_uncapped_beacon_answers_everything() {
    let mut b = BeaconResponder::new(Fake::default());
    let stats = ping(&mut b, v4(1, 40_000), 1_000, NetInstant::from_secs(1));
    assert_eq!((stats.answered, stats.capped), (1_000, 0));
}

#[test]
fn limits_come_from_the_settings_by_key() {
    let get = |key: &str| match key {
        "online.beacon_reply_rate" => Some(3),
        "online.beacon_reply_burst" => Some(0),
        _ => None,
    };
    assert_eq!(
        BeaconLimits::from_settings(get),
        BeaconLimits {
            reply_rate: 3,
            // Out of range and missing keep the defaults.
            reply_burst: 20,
            global_rate: 5_000,
        }
    );
    assert_eq!(BeaconLimits::from_settings(|_| None), BeaconLimits::DEFAULT);
}
