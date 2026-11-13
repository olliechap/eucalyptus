//! A keyed token-bucket rate limiter per source address (TRAN-14's handshake limiter, and
//! `euc_online`'s ping beacon cap, ONLN-15).
//!
//! A source is an IPv4 address or an IPv6 /64. Each source falls in one of a fixed number of
//! buckets, picked by a hash under a key only this process holds, so a sender cannot choose
//! which bucket it lands in or work out who shares it. The table never grows: memory is fixed
//! whatever arrives. Sources that share a bucket share its tokens.

use std::net::IpAddr;

use crate::crypto::{keyed_hash64, Key};
use crate::time::NetInstant;

/// The source the limiter keys on (TRAN-14): a family byte and the address bytes it counts.
/// IPv4 is the whole address. IPv6 is its /64 prefix, so one host, which owns a whole /64,
/// cannot spread its packets over every bucket by changing its interface id. An IPv4-mapped
/// IPv6 address (`::ffff:a.b.c.d`, which a dual-stack socket reports for IPv4 peers) is keyed
/// as the IPv4 address it carries, or every IPv4 client would share the one `::/64` bucket.
pub(crate) fn limiter_source(ip: IpAddr) -> (u8, [u8; 8]) {
    let v4 = |v: std::net::Ipv4Addr| {
        let mut out = [0; 8];
        out[..4].copy_from_slice(&v.octets());
        (4, out)
    };
    match ip {
        IpAddr::V4(v) => v4(v),
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(m) => v4(m),
            None => {
                let mut out = [0; 8];
                out.copy_from_slice(&v.octets()[..8]);
                (6, out)
            }
        },
    }
}

/// Token buckets per source, in a fixed table indexed by a keyed hash. See the module docs.
pub struct SourceLimiter {
    key: Key,
    rate: f64,
    burst: f64,
    buckets: Vec<(f64, NetInstant)>,
}

impl SourceLimiter {
    /// `buckets` buckets (at least one), each refilled at `rate` tokens a second up to `burst`.
    /// Every bucket starts full. `key` is random per process: [`Key::random`].
    pub fn new(key: Key, buckets: usize, rate: f64, burst: f64) -> Self {
        Self {
            key,
            rate,
            burst,
            buckets: vec![(burst, NetInstant::ZERO); buckets.max(1)],
        }
    }

    /// Whether a packet from `ip` at `now` is within its source's rate; takes a token when it
    /// is.
    pub fn allow(&mut self, ip: IpAddr, now: NetInstant) -> bool {
        let (family, prefix) = limiter_source(ip);
        let i =
            (keyed_hash64(&self.key, &[&[family], &prefix]) % self.buckets.len() as u64) as usize;
        let (tokens, last) = &mut self.buckets[i];
        let dt = now.since(*last) as f64 / 1e6;
        *tokens = (*tokens + dt * self.rate).min(self.burst);
        *last = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// The buckets: tokens and the time each was last touched.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, (f64, NetInstant)> {
        self.buckets.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([203, 0, 113, last])
    }

    #[test]
    fn a_source_gets_its_burst_then_its_rate() {
        let mut limiter = SourceLimiter::new(Key::derive("limiter", b"test"), 64, 10.0, 20.0);
        let t0 = NetInstant::from_secs(100);
        assert_eq!((0..100).filter(|_| limiter.allow(ip(1), t0)).count(), 20);
        let t1 = NetInstant::from_secs(101);
        assert_eq!((0..100).filter(|_| limiter.allow(ip(1), t1)).count(), 10);
        // A long quiet spell refills to the burst and no further.
        let t2 = NetInstant::from_secs(1_000);
        assert_eq!((0..100).filter(|_| limiter.allow(ip(1), t2)).count(), 20);
    }

    #[test]
    fn one_bucket_is_shared_by_every_source() {
        let mut limiter = SourceLimiter::new(Key::derive("limiter", b"test"), 0, 1.0, 5.0);
        let now = NetInstant::from_secs(100);
        let allowed = (0..100u8).filter(|i| limiter.allow(ip(*i), now)).count();
        assert_eq!(allowed, 5);
    }

    #[test]
    fn the_key_picks_the_bucket() {
        // Under two keys the same pair of sources collide or not independently: across many
        // pairs, the two keys disagree somewhere.
        let shares = |key: &Key, a: IpAddr, b: IpAddr| {
            let mut limiter = SourceLimiter::new(*key, 16, 0.0, 1.0);
            let now = NetInstant::from_secs(1);
            assert!(limiter.allow(a, now));
            !limiter.allow(b, now)
        };
        let (k1, k2) = (
            Key::derive("limiter", b"one"),
            Key::derive("limiter", b"two"),
        );
        assert!((1..200u8).any(|i| shares(&k1, ip(0), ip(i)) != shares(&k2, ip(0), ip(i))));
    }
}
