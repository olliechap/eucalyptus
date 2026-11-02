//! Region ping beacons (ONLN-06): a UDP echo in each region, and the client pinger that measures
//! each region's round trip and picks the best one.
//!
//! A ping and a pong are each [`BEACON_PACKET_BYTES`] bytes: the magic `EUCB`, a version byte, a
//! kind byte (0 ping, 1 pong), two zero bytes and a little-endian `u64` nonce. A beacon answers
//! an exact, valid ping with the pong of the same nonce and the same size, so it can never
//! amplify traffic, and drops everything else. It keeps no state per sender.
//!
//! The client sends [`BEACON_SAMPLES`] pings to each region and takes the median round trip of
//! those that come back within [`BEACON_TIMEOUT_MS`]. Nothing here reads a clock or blocks: the
//! caller passes the time and polls.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

use crate::RegionId;

/// The size of a ping and of a pong.
pub const BEACON_PACKET_BYTES: usize = 16;
/// The beacon protocol's version byte.
pub const BEACON_VERSION: u8 = 1;
/// Pings sent to each region (the spec's budget row: 5 samples before queueing).
pub const BEACON_SAMPLES: usize = 5;
/// The fewest samples that must come back for a region to have a round trip.
pub const BEACON_MIN_SAMPLES: usize = 3;
/// How long a ping waits for its pong before it counts as lost.
pub const BEACON_TIMEOUT_MS: u64 = 1_000;
/// The time between one round of pings and the next.
pub const BEACON_INTERVAL_MS: u64 = 50;

const MAGIC: [u8; 4] = *b"EUCB";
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
    /// Datagrams that were not a valid ping, and receive errors other than "nothing waiting".
    pub dropped: usize,
}

/// A region's beacon: answers pings on a non-blocking UDP socket.
#[derive(Debug)]
pub struct BeaconResponder {
    socket: UdpSocket,
}

impl BeaconResponder {
    /// Binds `addr` and makes the socket non-blocking.
    pub fn bind(addr: impl ToSocketAddrs) -> io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Handles at most `max` waiting datagrams and returns at once when none is left. A send
    /// that fails drops that pong; the error is not returned, so one sender cannot stop the
    /// beacon.
    pub fn poll(&mut self, max: usize) -> BeaconStats {
        let mut stats = BeaconStats::default();
        // Longer than a packet, so a longer datagram reads as the wrong length.
        let mut buf = [0u8; 64];
        for _ in 0..max {
            match self.socket.recv_from(&mut buf) {
                Ok((n, from)) => match beacon_reply(&buf[..n]) {
                    Some(pong) if self.socket.send_to(&pong, from).is_ok() => stats.answered += 1,
                    _ => stats.dropped += 1,
                },
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                // A datagram too long for the buffer on some platforms, or an ICMP error
                // reported on the next receive.
                Err(_) => stats.dropped += 1,
            }
        }
        stats
    }
}

/// How [`RegionPinger`] sends and receives. Neither call may block.
pub trait BeaconSocket {
    fn send_to(&mut self, packet: &[u8; BEACON_PACKET_BYTES], to: SocketAddr) -> io::Result<()>;
    /// The next waiting datagram, or `None` when nothing is waiting.
    fn recv_from(&mut self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>>;
}

/// A non-blocking `UdpSocket` (the caller calls `set_nonblocking(true)`).
impl BeaconSocket for UdpSocket {
    fn send_to(&mut self, packet: &[u8; BEACON_PACKET_BYTES], to: SocketAddr) -> io::Result<()> {
        UdpSocket::send_to(self, packet, to).map(|_| ())
    }

    fn recv_from(&mut self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        match UdpSocket::recv_from(self, buf) {
            Ok(got) => Ok(Some(got)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// One region's measured round trip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionPing {
    pub region: RegionId,
    pub beacon: SocketAddr,
    /// The median of the samples that came back (the lower middle of an even count), or `None`
    /// when fewer than [`BEACON_MIN_SAMPLES`] did.
    pub median_ms: Option<u64>,
    /// How many of the [`BEACON_SAMPLES`] pings came back in time.
    pub answered: usize,
}

/// Every region's round trip, in the order the pinger was given them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingVector {
    pub regions: Vec<RegionPing>,
}

impl PingVector {
    /// The region to queue in: the first of `preferred` whose round trip is at most
    /// `max_rtt_ms`; with no preference, the lowest round trip at most `max_rtt_ms`, ties to the
    /// lower region id. `None` when no region qualifies. These are `online.region` and
    /// `online.max_rtt_ms`.
    pub fn pick(&self, max_rtt_ms: u64, preferred: &[RegionId]) -> Option<RegionId> {
        let under = |p: &&RegionPing| p.median_ms.is_some_and(|ms| ms <= max_rtt_ms);
        if preferred.is_empty() {
            self.regions
                .iter()
                .filter(under)
                .min_by(|a, b| (a.median_ms, &a.region).cmp(&(b.median_ms, &b.region)))
                .map(|p| p.region.clone())
        } else {
            preferred
                .iter()
                .find(|r| self.regions.iter().filter(under).any(|p| p.region == **r))
                .cloned()
        }
    }

    /// The regions whose round trip is at most `max_rtt_ms`, lowest first, ties by region id.
    pub fn under(&self, max_rtt_ms: u64) -> Vec<RegionId> {
        let mut list: Vec<(u64, &RegionId)> = self
            .regions
            .iter()
            .filter_map(|p| {
                p.median_ms
                    .filter(|ms| *ms <= max_rtt_ms)
                    .map(|ms| (ms, &p.region))
            })
            .collect();
        list.sort();
        list.into_iter().map(|(_, r)| r.clone()).collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    nonce: u64,
    sent_ms: u64,
    /// False when the send failed: lost at once.
    sent: bool,
    rtt_ms: Option<u64>,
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
#[derive(Debug)]
pub struct RegionPinger {
    targets: Vec<Target>,
    next_round_ms: Option<u64>,
    rounds: usize,
    rng: u64,
    done: bool,
}

impl RegionPinger {
    /// `seed` should be random for each pinger.
    pub fn new(beacons: impl IntoIterator<Item = (RegionId, SocketAddr)>, seed: u64) -> Self {
        Self {
            targets: beacons
                .into_iter()
                .map(|(region, beacon)| Target {
                    region,
                    beacon,
                    samples: Vec::with_capacity(BEACON_SAMPLES),
                })
                .collect(),
            next_round_ms: None,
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
    /// when every ping has come back or timed out. `now_ms` must not go backwards. A failed send
    /// counts as a lost ping; a receive error other than "nothing waiting" is returned.
    pub fn poll(
        &mut self,
        socket: &mut impl BeaconSocket,
        now_ms: u64,
    ) -> io::Result<Option<PingVector>> {
        if self.done {
            return Ok(None);
        }
        let mut buf = [0u8; 64];
        while let Some((n, from)) = socket.recv_from(&mut buf)? {
            let Some((BeaconKind::Pong, nonce)) = decode_beacon(&buf[..n]) else {
                continue;
            };
            let sample = self
                .targets
                .iter_mut()
                .filter(|t| t.beacon == from)
                .flat_map(|t| t.samples.iter_mut())
                .find(|s| s.sent && s.nonce == nonce && s.rtt_ms.is_none());
            if let Some(s) = sample {
                let rtt = now_ms.saturating_sub(s.sent_ms);
                if rtt <= BEACON_TIMEOUT_MS {
                    s.rtt_ms = Some(rtt);
                }
            }
        }
        if self.rounds < BEACON_SAMPLES && self.next_round_ms.is_none_or(|due| now_ms >= due) {
            for i in 0..self.targets.len() {
                let nonce = self.nonce();
                let target = &mut self.targets[i];
                let sent = socket
                    .send_to(&encode_beacon(BeaconKind::Ping, nonce), target.beacon)
                    .is_ok();
                target.samples.push(Sample {
                    nonce,
                    sent_ms: now_ms,
                    sent,
                    rtt_ms: None,
                });
            }
            self.rounds += 1;
            self.next_round_ms = Some(now_ms + BEACON_INTERVAL_MS);
        }
        let settled = |s: &Sample| {
            !s.sent || s.rtt_ms.is_some() || now_ms.saturating_sub(s.sent_ms) > BEACON_TIMEOUT_MS
        };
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
                    let mut rtts: Vec<u64> = t.samples.iter().filter_map(|s| s.rtt_ms).collect();
                    rtts.sort_unstable();
                    RegionPing {
                        region: t.region.clone(),
                        beacon: t.beacon,
                        median_ms: (rtts.len() >= BEACON_MIN_SAMPLES)
                            .then(|| rtts[(rtts.len() - 1) / 2]),
                        answered: rtts.len(),
                    }
                })
                .collect(),
        }
    }
}
