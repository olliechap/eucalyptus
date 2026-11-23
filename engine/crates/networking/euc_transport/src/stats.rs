//! Link statistics and congestion control: RTT (RFC 6298), jitter (RFC 3550), loss over a
//! sliding window, byte rates, and the delay-based send ceiling.

use crate::channel::MAX_CHANNELS;
use crate::NetInstant;

/// Per-channel counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChannelStats {
    pub messages_sent: u64,
    pub messages_received: u64,
    /// Payload bytes, including resends.
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Unreliable or sequenced messages dropped unsent, or stale on arrival.
    pub dropped: u64,
    /// Reliable fragments sent again.
    pub resends: u64,
}

/// One connection's link statistics. Rates are UDP payload bytes per second; IP and UDP
/// headers are counted apart in `wire_bytes_sent`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransportStats {
    pub srtt_ms: f32,
    pub rttvar_ms: f32,
    /// The smallest RTT seen over the last 10 s.
    pub min_rtt_ms: f32,
    pub jitter_ms: f32,
    /// Lost share of packets sent over the last 5 s.
    pub loss_ratio: f32,
    pub send_bytes_per_sec: u32,
    pub recv_bytes_per_sec: u32,
    pub per_channel: [ChannelStats; MAX_CHANNELS],
    /// What the layers above should send: their budget clamped by congestion control.
    pub available_bandwidth_bytes_per_sec: u32,
    pub unacked_reliable_bytes: u32,
    /// The largest datagram this endpoint sends on the connection now: `net.mtu_floor`, raised
    /// by path MTU discovery up to `net.mtu_max`. This is the send direction only; each end
    /// searches its own path, so the peer's may differ.
    pub mtu: u16,
    /// Path MTU probes sent and lost. Lost probes are not counted in `packets_lost`.
    pub pmtu_probes_sent: u64,
    pub pmtu_probes_lost: u64,
    /// Times the path MTU fell back to the floor after packets above it were lost.
    pub pmtu_fallbacks: u64,
    /// Packets for this connection that failed to parse or authenticate. Anti-cheat reads it.
    pub malformed_packets: u32,
    /// Packets dropped by rate limits, including datagrams shed unopened over the receive
    /// budget (`net.recv_datagrams_per_s`, TRAN-17). Anti-cheat reads it. Unauthenticated
    /// evidence: never toward a ban, and `Info`-only in anti-cheat.
    pub rate_limited_drops: u32,
    /// Packets sent, not counting path MTU probes (`pmtu_probes_sent`). Probe bytes do count in
    /// `bytes_sent` and `wire_bytes_sent`.
    pub packets_sent: u64,
    pub packets_received: u64,
    pub packets_lost: u64,
    /// Packets declared lost by their timeout whose ack came after (TRAN-21): counted in
    /// `packets_lost` too, and taken back out of `loss_ratio`.
    pub spurious_losses: u64,
    pub packets_acked: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// `bytes_sent` plus 28 bytes of IPv4 and UDP header per datagram.
    pub wire_bytes_sent: u64,
    /// Duplicate or replayed packets rejected before decryption.
    pub replays_rejected: u32,
    /// Times congestion control cut the send ceiling.
    pub congestion_cuts: u64,
    /// Loss scans the server skipped while `Connected`'s round trip was open, for at most
    /// [`crate::connection::HANDSHAKE_HOLD_US`] (TRAN-24).
    pub handshake_loss_holds: u64,
}

/// RFC 6298 smoothed RTT and variance, in microseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct RttEstimator {
    srtt: f64,
    rttvar: f64,
    samples: u64,
}

impl RttEstimator {
    pub fn sample(&mut self, rtt_us: u64) {
        let r = rtt_us as f64;
        if self.samples == 0 {
            self.srtt = r;
            self.rttvar = r / 2.0;
        } else {
            self.rttvar = 0.75 * self.rttvar + 0.25 * (self.srtt - r).abs();
            self.srtt = 0.875 * self.srtt + 0.125 * r;
        }
        self.samples += 1;
    }

    /// Whether a sample has been taken.
    pub fn has_sample(&self) -> bool {
        self.samples > 0
    }

    /// Samples taken so far.
    #[cfg(test)]
    pub fn samples(&self) -> u64 {
        self.samples
    }

    pub fn srtt_us(&self) -> f64 {
        self.srtt
    }

    pub fn rttvar_us(&self) -> f64 {
        self.rttvar
    }

    /// `srtt + 4 * rttvar`, clamped to `[min_us, 1 s]`; 200 ms before any sample.
    pub fn rto_us(&self, min_us: u64) -> u64 {
        if self.samples == 0 {
            return 200_000u64.max(min_us);
        }
        ((self.srtt + 4.0 * self.rttvar) as u64).clamp(min_us, 1_000_000)
    }
}

/// A sum over a sliding window of `N` buckets of `bucket_us` each.
#[derive(Clone, Debug)]
pub struct Window<const N: usize> {
    bucket_us: u64,
    buckets: [(u64, u64, u64); N],
}

impl<const N: usize> Window<N> {
    pub fn new(bucket_us: u64) -> Self {
        Self {
            bucket_us: bucket_us.max(1),
            buckets: [(u64::MAX, 0, 0); N],
        }
    }

    fn slot(&mut self, now: NetInstant) -> &mut (u64, u64, u64) {
        let index = now.as_micros() / self.bucket_us;
        let b = &mut self.buckets[(index % N as u64) as usize];
        if b.0 != index {
            *b = (index, 0, 0);
        }
        b
    }

    /// Adds `a` and `b` to the bucket for `now`.
    pub fn add(&mut self, now: NetInstant, a: u64, b: u64) {
        let s = self.slot(now);
        s.1 += a;
        s.2 += b;
    }

    /// The bucket `now` falls in, for [`Self::take_back`].
    pub fn bucket(&self, now: NetInstant) -> u64 {
        now.as_micros() / self.bucket_us
    }

    /// Takes `b` back from the second count of the bucket `index`, the one it was added to, if
    /// that bucket is still in the window at `now`; else nothing. Never from another bucket, so
    /// a later count is never hidden (TRAN-21, C5).
    pub fn take_back(&mut self, now: NetInstant, index: u64, b: u64) {
        let current = self.bucket(now);
        if index > current || current - index >= N as u64 {
            return;
        }
        let slot = &mut self.buckets[(index % N as u64) as usize];
        if slot.0 == index {
            slot.2 = slot.2.saturating_sub(b);
        }
    }

    /// Sums over the buckets still inside the window at `now`.
    pub fn sum(&self, now: NetInstant) -> (u64, u64) {
        let index = now.as_micros() / self.bucket_us;
        self.buckets
            .iter()
            .filter(|b| b.0 != u64::MAX && b.0 <= index && index - b.0 < N as u64)
            .fold((0, 0), |acc, b| (acc.0 + b.1, acc.1 + b.2))
    }

    pub fn span_secs(&self) -> f64 {
        (self.bucket_us * N as u64) as f64 / 1e6
    }
}

/// Windowed maximum over 10 one-second buckets: fixed memory, no allocation per value.
#[derive(Clone, Debug)]
pub struct MaxWindow {
    buckets: [(u64, u64); 10],
}

impl Default for MaxWindow {
    fn default() -> Self {
        Self {
            buckets: [(u64::MAX, 0); 10],
        }
    }
}

impl MaxWindow {
    pub fn add(&mut self, now: NetInstant, v: u64) {
        let index = now.as_secs();
        let b = &mut self.buckets[(index % 10) as usize];
        if b.0 != index {
            *b = (index, v);
        } else {
            b.1 = b.1.max(v);
        }
    }

    pub fn max(&self, now: NetInstant) -> Option<u64> {
        let index = now.as_secs();
        self.buckets
            .iter()
            .filter(|b| b.0 != u64::MAX && b.0 <= index && index - b.0 < 10)
            .map(|b| b.1)
            .max()
    }
}

/// Windowed minimum over 10 one-second buckets.
#[derive(Clone, Debug)]
pub struct MinWindow {
    buckets: [(u64, u64); 10],
}

impl Default for MinWindow {
    fn default() -> Self {
        Self {
            buckets: [(u64::MAX, u64::MAX); 10],
        }
    }
}

impl MinWindow {
    pub fn add(&mut self, now: NetInstant, v: u64) {
        let index = now.as_secs();
        let b = &mut self.buckets[(index % 10) as usize];
        if b.0 != index {
            *b = (index, v);
        } else {
            b.1 = b.1.min(v);
        }
    }

    pub fn min(&self, now: NetInstant) -> Option<u64> {
        let index = now.as_secs();
        self.buckets
            .iter()
            .filter(|b| b.0 != u64::MAX && b.0 <= index && index - b.0 < 10)
            .map(|b| b.1)
            .min()
    }
}

/// The lowest ceiling congestion control sets: replication's minimum budget.
pub const CC_FLOOR_BYTES_PER_SEC: f64 = 16.0 * 1024.0;

/// Delay-based congestion control. Queuing delay (RTT above the 10 s minimum) over the
/// threshold for three samples in a row cuts the ceiling by 15%; under 5 ms it grows 5% a
/// second up to the budget. Loss alone never lowers it.
#[derive(Clone, Debug)]
pub struct Congestion {
    pub enabled: bool,
    threshold_us: u64,
    budget: u32,
    ceiling: f64,
    over: u32,
    calm: bool,
    min_rtt: MinWindow,
    last_update: Option<NetInstant>,
    cuts: u64,
}

impl Congestion {
    pub fn new(enabled: bool, threshold_ms: u32, budget: u32) -> Self {
        Self {
            enabled,
            threshold_us: u64::from(threshold_ms) * 1000,
            budget,
            ceiling: f64::from(budget),
            over: 0,
            calm: false,
            min_rtt: MinWindow::default(),
            last_update: None,
            cuts: 0,
        }
    }

    /// Sets the budget. Until congestion has cut the ceiling once, the ceiling follows the
    /// budget; after that a higher budget is reached by growth, a lower one at once.
    pub fn set_budget(&mut self, budget: u32) {
        self.budget = budget;
        if !self.enabled || self.cuts == 0 {
            self.ceiling = f64::from(budget);
        } else {
            self.ceiling = self.ceiling.min(f64::from(budget));
        }
    }

    pub fn on_rtt(&mut self, now: NetInstant, rtt_us: u64) {
        self.min_rtt.add(now, rtt_us);
        let base = self.min_rtt.min(now).unwrap_or(rtt_us);
        let queue = rtt_us.saturating_sub(base);
        self.calm = queue < 5_000;
        if queue > self.threshold_us {
            self.over += 1;
            if self.over >= 3 && self.enabled {
                self.ceiling =
                    (self.ceiling * 0.85).max(CC_FLOOR_BYTES_PER_SEC.min(f64::from(self.budget)));
                self.over = 0;
                self.cuts += 1;
            }
        } else {
            self.over = 0;
        }
    }

    /// Grows the ceiling while queues stay short. Call once per send opportunity.
    pub fn update(&mut self, now: NetInstant) {
        let dt = self
            .last_update
            .map_or(0.0, |last| now.since(last) as f64 / 1e6);
        self.last_update = Some(now);
        if self.calm && dt > 0.0 {
            self.ceiling = (self.ceiling * (1.0 + 0.05 * dt.min(1.0))).min(f64::from(self.budget));
        }
    }

    /// Bytes per second to send at.
    pub fn available(&self) -> u32 {
        if self.enabled {
            self.ceiling.min(f64::from(self.budget)) as u32
        } else {
            self.budget
        }
    }

    pub fn min_rtt_us(&self, now: NetInstant) -> Option<u64> {
        self.min_rtt.min(now)
    }

    pub fn cuts(&self) -> u64 {
        self.cuts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtt_converges_and_rto_is_bounded() {
        let mut rtt = RttEstimator::default();
        assert_eq!(rtt.rto_us(33_000), 200_000);
        for i in 0..200 {
            rtt.sample(100_000 + (i % 5) * 1000);
        }
        assert!((rtt.srtt_us() - 102_000.0).abs() < 3_000.0);
        assert!(rtt.rto_us(33_000) < 120_000);
        let mut fast = RttEstimator::default();
        fast.sample(100);
        assert_eq!(fast.rto_us(33_000), 33_000);
    }

    #[test]
    fn windows_forget_old_buckets() {
        let mut w = Window::<10>::new(100_000);
        w.add(NetInstant::from_millis(50), 10, 1);
        w.add(NetInstant::from_millis(950), 5, 0);
        assert_eq!(w.sum(NetInstant::from_millis(990)), (15, 1));
        assert_eq!(w.sum(NetInstant::from_millis(1050)), (5, 0));
        assert_eq!(w.sum(NetInstant::from_millis(5000)), (0, 0));
    }

    #[test]
    fn queuing_delay_cuts_the_ceiling_and_loss_does_not() {
        let mut cc = Congestion::new(true, 25, 100_000);
        let t = |ms| NetInstant::from_millis(ms);
        cc.on_rtt(t(0), 50_000);
        for i in 1..=3 {
            cc.on_rtt(t(i * 10), 90_000);
        }
        assert_eq!(cc.available(), 85_000);
        assert_eq!(cc.cuts(), 1);
        for i in 0..100 {
            cc.on_rtt(t(100 + i * 100), 51_000);
            cc.update(t(100 + i * 100));
        }
        assert_eq!(cc.available(), 100_000);
        let mut off = Congestion::new(false, 25, 100_000);
        off.on_rtt(t(0), 10_000);
        for i in 1..=10 {
            off.on_rtt(t(i), 500_000);
        }
        assert_eq!(off.available(), 100_000);
    }
}
