//! Region ping beacons (ONLN-06): a UDP echo in each region, and the client pinger that measures
//! each region's round trip and picks the best one.
//!
//! A ping and a pong are each [`BEACON_PACKET_BYTES`] bytes: the magic `0x0E 'E' 'U' 'C'`, a
//! version byte, a kind byte (0 ping, 1 pong), two zero bytes and a little-endian `u64` nonce.
//! A beacon answers an exact, valid ping from a source port of 1024 or above with the pong of
//! the same nonce and the same size, so it can never amplify traffic, and drops everything else.
//! Its only state is a fixed table of rate buckets ([`BeaconResponder::with_limits`]): sources
//! share buckets under a keyed hash, so its memory does not grow with the senders.
//!
//! The client sends [`BEACON_SAMPLES`] pings to each region and takes the median round trip of
//! those that come back within [`BEACON_TIMEOUT_MS`], in microseconds. Both ends run over
//! transport's [`DatagramIo`] (`UdpIo` for real sockets, `LoopbackNet` in tests). Nothing here
//! reads a clock or blocks: the caller passes a [`NetInstant`] and polls.

use std::net::{IpAddr, SocketAddr};

use euc_transport::{DatagramIo, Key, NetInstant, SourceLimiter, TransportError};

use crate::RegionId;

/// The size of a ping and of a pong.
pub const BEACON_PACKET_BYTES: usize = 16;
/// The beacon protocol's version byte.
pub const BEACON_VERSION: u8 = 1;
/// Pings sent to each region (the spec's budget row: 5 samples before queueing).
pub const BEACON_SAMPLES: usize = 5;
/// The fewest samples that must come back for a region to have a round trip.
pub const BEACON_MIN_SAMPLES: usize = 3;
/// How long a ping waits for its pong before it counts as lost. It stays at or above the top of
/// `online.max_rtt_ms`'s range (500 ms), so a region at the limit can still be measured.
pub const BEACON_TIMEOUT_MS: u64 = 1_000;
/// The time between one round of pings and the next.
pub const BEACON_INTERVAL_MS: u64 = 50;

/// The first byte is in 0x04..=0x0F, which MNP (0x80-0xBF), QUIC, STUN and DTLS never use
/// (RFC 9443; transport spec, TRAN-10), so a beacon datagram is never mistaken for one.
const MAGIC: [u8; 4] = [0x0E, b'E', b'U', b'C'];
const KIND_PING: u8 = 0;
const KIND_PONG: u8 = 1;

/// A beacon packet's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeaconKind {
    Ping,
    Pong,
}

/// Writes a ping or pong carrying `nonce`.
pub fn encode_beacon(kind: BeaconKind, nonce: u64) -> [u8; BEACON_PACKET_BYTES] {
    let mut p = [0u8; BEACON_PACKET_BYTES];
    p[..4].copy_from_slice(&MAGIC);
    p[4] = BEACON_VERSION;
    p[5] = match kind {
        BeaconKind::Ping => KIND_PING,
        BeaconKind::Pong => KIND_PONG,
    };
    p[8..].copy_from_slice(&nonce.to_le_bytes());
    p
}

/// Reads a packet: `None` unless it is exactly a ping or pong of this version, reserved bytes
/// zero.
pub fn decode_beacon(packet: &[u8]) -> Option<(BeaconKind, u64)> {
    let p: &[u8; BEACON_PACKET_BYTES] = packet.try_into().ok()?;
    if p[..4] != MAGIC || p[4] != BEACON_VERSION || p[6] != 0 || p[7] != 0 {
        return None;
    }
    let kind = match p[5] {
        KIND_PING => BeaconKind::Ping,
        KIND_PONG => BeaconKind::Pong,
        _ => return None,
    };
    let mut nonce = [0u8; 8];
    nonce.copy_from_slice(&p[8..]);
    Some((kind, u64::from_le_bytes(nonce)))
}

/// What a beacon sends back for `packet`: the pong for a valid ping, nothing for anything else.
pub fn beacon_reply(packet: &[u8]) -> Option<[u8; BEACON_PACKET_BYTES]> {
    match decode_beacon(packet)? {
        (BeaconKind::Ping, nonce) => Some(encode_beacon(BeaconKind::Pong, nonce)),
        (BeaconKind::Pong, _) => None,
    }
}

/// What one [`BeaconResponder::poll`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeaconStats {
    /// Pings answered.
    pub answered: usize,
    /// Datagrams that were not a valid ping or came from a port below 1024, pongs that could
    /// not be sent, and receive errors.
    pub dropped: usize,
    /// Valid pings left unanswered because their source, or the beacon as a whole, was over
    /// its reply cap ([`BeaconLimits`]).
    pub capped: usize,
}

/// Buckets in a beacon's per-source table. More than transport's handshake limiter has (256),
/// so fewer real sources share a bucket: a beacon hears from every player picking a region.
pub const BEACON_LIMITER_BUCKETS: usize = 4096;

/// A beacon's reply caps (ONLN-15): the `online.beacon_reply_rate`, `online.beacon_reply_burst`
/// and `online.beacon_global_rate` settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeaconLimits {
    /// Replies a second to one source: an IPv4 address or an IPv6 /64.
    pub reply_rate: u32,
    /// Replies one source may get at once after a quiet spell.
    pub reply_burst: u32,
    /// Replies a second to every source together.
    pub global_rate: u32,
}

impl BeaconLimits {
    pub const DEFAULT: Self = Self {
        reply_rate: 10,
        reply_burst: 20,
        global_rate: 5_000,
    };

    /// From the game's resolved settings by key; a key that is missing or out of its range
    /// keeps the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        let read = |key: &str, default: u32, max: i64| {
            get(key)
                .filter(|v| (1..=max).contains(v))
                .map_or(default, |v| v as u32)
        };
        Self {
            reply_rate: read("online.beacon_reply_rate", Self::DEFAULT.reply_rate, 1_000),
            reply_burst: read(
                "online.beacon_reply_burst",
                Self::DEFAULT.reply_burst,
                1_000,
            ),
            global_rate: read(
                "online.beacon_global_rate",
                Self::DEFAULT.global_rate,
                1_000_000,
            ),
        }
    }
}

impl Default for BeaconLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The caps' state: a per-source table and one bucket for everything.
struct Caps {
    sources: SourceLimiter,
    global: SourceLimiter,
}

impl Caps {
    fn allow(&mut self, ip: IpAddr, now: NetInstant) -> bool {
        // The source first: a capped source takes nothing from the global budget.
        self.sources.allow(ip, now) && self.global.allow(ip, now)
    }
}

/// A region's beacon: answers pings on any [`DatagramIo`]. A beacon process calls
/// `BeaconResponder::new(UdpIo::bind(addr)?)`. A ping from a source port below 1024 is dropped:
/// clients send from ephemeral ports, so such a ping is spoofed to aim pongs at a service.
///
/// A beacon anyone can reach is built with [`Self::with_limits`], which caps replies per
/// source and in total; [`Self::new`] has no cap and is for tests and loopback.
pub struct BeaconResponder<I: DatagramIo> {
    io: I,
    caps: Option<Caps>,
}

impl<I: DatagramIo> std::fmt::Debug for BeaconResponder<I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BeaconResponder")
            .field("local_addr", &self.io.local_addr())
            .field("capped", &self.caps.is_some())
            .finish()
    }
}

impl<I: DatagramIo> BeaconResponder<I> {
    pub fn new(io: I) -> Self {
        Self { io, caps: None }
    }

    /// A beacon that answers one source (an IPv4 address or an IPv6 /64) at most
    /// `limits.reply_rate` times a second after a burst of `limits.reply_burst`, and every
    /// source together at most `limits.global_rate` times a second. Sources are kept in a
    /// fixed table of [`BEACON_LIMITER_BUCKETS`] token buckets indexed by a hash under `key`,
    /// which is random per process ([`Key::random`]), so memory is fixed and a sender cannot
    /// pick its bucket.
    pub fn with_limits(io: I, limits: BeaconLimits, key: Key) -> Self {
        let caps = Caps {
            sources: SourceLimiter::new(
                key,
                BEACON_LIMITER_BUCKETS,
                f64::from(limits.reply_rate),
                f64::from(limits.reply_burst),
            ),
            // One bucket, so every source shares it; a second of the rate is its burst.
            global: SourceLimiter::new(
                key,
                1,
                f64::from(limits.global_rate),
                f64::from(limits.global_rate),
            ),
        };
        Self {
            io,
            caps: Some(caps),
        }
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.io.local_addr()
    }

    /// The IO, for a test's fake.
    pub fn io_mut(&mut self) -> &mut I {
        &mut self.io
    }

    /// Handles at most `max` waiting datagrams and returns at once when none is left. A
    /// receive error counts as dropped and ends this poll; a pong that cannot be sent is
    /// dropped. No error is returned, so one sender cannot stop the beacon.
    pub fn poll(&mut self, now: NetInstant, max: usize) -> BeaconStats {
        let mut stats = BeaconStats::default();
        if self.io.pump(now).is_err() {
            stats.dropped += 1;
        }
        // Longer than a packet, so a longer datagram reads as the wrong length.
        let mut buf = [0u8; 64];
        for _ in 0..max {
            match self.io.recv(now, &mut buf) {
                Ok(Some((n, from))) => match beacon_reply(&buf[..n]) {
                    Some(pong) if from.port() >= 1024 => {
                        // Only a ping that would be answered takes a token.
                        let allowed = self
                            .caps
                            .as_mut()
                            .is_none_or(|caps| caps.allow(from.ip(), now));
                        if !allowed {
                            stats.capped += 1;
                        } else if self.io.send(now, from, &pong).is_ok() {
                            stats.answered += 1;
                        } else {
                            stats.dropped += 1;
                        }
                    }
                    _ => stats.dropped += 1,
                },
                Ok(None) => break,
                Err(_) => {
                    stats.dropped += 1;
                    break;
                }
            }
        }
        // A batched IO may queue the pongs; send them now, or they wait a poll and inflate the
        // round trip the pinger measures.
        if self.io.pump(now).is_err() {
            stats.dropped += 1;
        }
        stats
    }
}

/// An IPv4-mapped IPv6 address as the plain IPv4 one, as platform reports peers.
fn canonical(a: SocketAddr) -> SocketAddr {
    match a {
        SocketAddr::V6(v6) => v6
            .ip()
            .to_ipv4_mapped()
            .map_or(a, |v4| SocketAddr::from((v4, v6.port()))),
        v4 => v4,
    }
}

/// One region's measured round trip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionPing {
    pub region: RegionId,
    /// The beacon's address, IPv4-mapped addresses given as IPv4.
    pub beacon: SocketAddr,
    /// The median round trip in microseconds of the samples that came back (the lower middle of
    /// an even count), or `None` when fewer than [`BEACON_MIN_SAMPLES`] did.
    pub median_us: Option<u64>,
    /// How many of the [`BEACON_SAMPLES`] pings came back in time.
    pub answered: usize,
}

/// Every region's round trip, in the order the pinger was given them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingVector {
    pub regions: Vec<RegionPing>,
}

impl PingVector {
    /// The region to queue in: the first of `preferred` whose round trip is at or under
    /// `max_rtt_ms`, or none; with no preference, the lowest round trip at or under it, ties to
    /// the lower region id. These are `online.region` and `online.max_rtt_ms`.
    pub fn pick(&self, max_rtt_ms: u64, preferred: &[RegionId]) -> Option<RegionId> {
        let cap = max_rtt_ms.saturating_mul(1000);
        let under = |p: &&RegionPing| p.median_us.is_some_and(|us| us <= cap);
        if preferred.is_empty() {
            self.regions
                .iter()
                .filter(under)
                .min_by(|a, b| (a.median_us, &a.region).cmp(&(b.median_us, &b.region)))
                .map(|p| p.region.clone())
        } else {
            preferred
                .iter()
                .find(|r| self.regions.iter().filter(under).any(|p| p.region == **r))
                .cloned()
        }
    }

    /// The regions whose round trip is at or under `max_rtt_ms`, lowest first, ties by region
    /// id.
    pub fn under(&self, max_rtt_ms: u64) -> Vec<RegionId> {
        let cap = max_rtt_ms.saturating_mul(1000);
        let mut list: Vec<(u64, &RegionId)> = self
            .regions
            .iter()
            .filter_map(|p| {
                p.median_us
                    .filter(|us| *us <= cap)
                    .map(|us| (us, &p.region))
            })
            .collect();
        list.sort();
        list.into_iter().map(|(_, r)| r.clone()).collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    nonce: u64,
    sent_at: NetInstant,
    /// False when the send failed: lost at once.
    sent: bool,
    rtt_us: Option<u64>,
}

#[derive(Debug)]
struct Target {
    region: RegionId,
    beacon: SocketAddr,
    samples: Vec<Sample>,
}

/// Pings every region's beacon [`BEACON_SAMPLES`] times, a round every [`BEACON_INTERVAL_MS`],
/// and gives the [`PingVector`] once every ping has come back or timed out. A pong counts only
/// from the beacon it was sent to, with the nonce of a ping still waiting; late, repeated and
/// unknown pongs are ignored. Nonces come from the caller's seed, so a seed nobody else knows
/// keeps others from answering for a beacon.
///
/// A pong's round trip is taken when `poll` sees it, so it includes up to one poll period:
/// poll every few milliseconds from an IO job while a measurement runs (about 1.2 s), not once
/// a frame. Use a socket of its own, not the game endpoint's, which drops pongs as foreign.
#[derive(Debug)]
pub struct RegionPinger {
    targets: Vec<Target>,
    next_round: Option<NetInstant>,
    rounds: usize,
    rng: u64,
    done: bool,
}

impl RegionPinger {
    /// `seed` comes from OS entropy, such as the key generator transport uses for connect
    /// tokens; never a constant, or others can answer for a beacon.
    pub fn new(beacons: impl IntoIterator<Item = (RegionId, SocketAddr)>, seed: u64) -> Self {
        Self {
            targets: beacons
                .into_iter()
                .map(|(region, beacon)| Target {
                    region,
                    beacon: canonical(beacon),
                    samples: Vec::with_capacity(BEACON_SAMPLES),
                })
                .collect(),
            next_round: None,
            rounds: 0,
            rng: seed,
            done: false,
        }
    }

    /// SplitMix64.
    fn nonce(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Reads waiting pongs, sends the next round when it is due, and returns the vector once,
    /// when every ping has come back or timed out. `now` must not go backwards. A failed send
    /// counts as a lost ping. Receive errors the platform reports as transient are skipped; any
    /// other is returned, and the pings already sent keep their samples.
    pub fn poll(
        &mut self,
        io: &mut impl DatagramIo,
        now: NetInstant,
    ) -> Result<Option<PingVector>, TransportError> {
        if self.done {
            return Ok(None);
        }
        io.pump(now)?;
        let timeout_us = BEACON_TIMEOUT_MS * 1000;
        let mut buf = [0u8; 64];
        while let Some((n, from)) = io.recv(now, &mut buf)? {
            let Some((BeaconKind::Pong, nonce)) = decode_beacon(&buf[..n]) else {
                continue;
            };
            let from = canonical(from);
            let sample = self
                .targets
                .iter_mut()
                .filter(|t| t.beacon == from)
                .flat_map(|t| t.samples.iter_mut())
                .find(|s| s.sent && s.nonce == nonce && s.rtt_us.is_none());
            if let Some(s) = sample {
                let rtt = now.since(s.sent_at);
                if rtt <= timeout_us {
                    s.rtt_us = Some(rtt);
                }
            }
        }
        if self.rounds < BEACON_SAMPLES && self.next_round.is_none_or(|due| now >= due) {
            for i in 0..self.targets.len() {
                let nonce = self.nonce();
                let target = &mut self.targets[i];
                let sent = io
                    .send(now, target.beacon, &encode_beacon(BeaconKind::Ping, nonce))
                    .is_ok();
                target.samples.push(Sample {
                    nonce,
                    sent_at: now,
                    sent,
                    rtt_us: None,
                });
            }
            self.rounds += 1;
            self.next_round = Some(now.add_millis(BEACON_INTERVAL_MS));
        }
        let settled =
            |s: &Sample| !s.sent || s.rtt_us.is_some() || now.since(s.sent_at) > timeout_us;
        if self.rounds < BEACON_SAMPLES
            || !self.targets.iter().all(|t| t.samples.iter().all(settled))
        {
            return Ok(None);
        }
        self.done = true;
        Ok(Some(self.vector()))
    }

    /// Whether the vector has been returned.
    pub fn is_done(&self) -> bool {
        self.done
    }

    fn vector(&self) -> PingVector {
        PingVector {
            regions: self
                .targets
                .iter()
                .map(|t| {
                    let mut rtts: Vec<u64> = t.samples.iter().filter_map(|s| s.rtt_us).collect();
                    rtts.sort_unstable();
                    RegionPing {
                        region: t.region.clone(),
                        beacon: t.beacon,
                        median_us: (rtts.len() >= BEACON_MIN_SAMPLES)
                            .then(|| rtts[(rtts.len() - 1) / 2]),
                        answered: rtts.len(),
                    }
                })
                .collect(),
        }
    }
}
