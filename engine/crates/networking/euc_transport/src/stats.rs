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
    /// A reliable unit's resend timeout now: `srtt + 4 × rttvar`, the peer's ack delay and the
    /// handshake seed's cap (TRAN-24, TRAN-26). Netcode sizes a predicted spawn's wait from it
    /// (NETC-48). 0 before the first round-trip sample.
    pub rto_ms: f32,
    /// The base queuing delay is measured from: the smallest RTT seen over the last 10 s, or
    /// a route step's new base when that is higher (TRAN-25).
    pub min_rtt_ms: f32,
    /// The round trip is the handshake's seed alone (TRAN-24): no data packet has been acked
    /// yet. Exact after a single send, an upper bound after a resend. Netcode's clock sync
    /// connects as it did before the seed until a data sample arrives.
    pub rtt_handshake_only: bool,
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
    /// A duplicate is not one: it counts in `replays_rejected` (TRAN-20).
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
    /// Duplicate or replayed packets rejected before decryption. A network duplicates datagrams
    /// (the `cross_continent` profile does 0.1% upstream), so an honest connection counts some.
    pub replays_rejected: u32,
    /// Times congestion control cut the send ceiling.
    pub congestion_cuts: u64,
    /// Loss scans the server skipped while `Connected`'s round trip was open, for at most
    /// [`crate::connection::HANDSHAKE_HOLD_US`] (TRAN-24).
    pub handshake_loss_holds: u64,
    /// Connections whose handshake loss hold ended on [`crate::connection::HANDSHAKE_HOLD_US`]
    /// rather than by `Connected`'s round trip closing: at most 1 (TRAN-32, ruling J7).
    pub handshake_holds_expired: u64,
    /// The handshake's round-trip seed was exact (TRAN-31): on the server, from the `Connected`
    /// copy the client's first packet named, or a single send; on the client, a single
    /// `ChallengeResponse`. `false` for a bound seed or none.
    pub handshake_seed_exact: bool,
    /// Round-trip steps congestion control ruled a route change, not queuing (TRAN-25).
    pub route_changes: u64,
    /// Cuts congestion control held back because one was made less than a round trip ago
    /// (TRAN-25, J8).
    pub congestion_cuts_held: u64,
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

    /// A first sample known only to lie within `rttvar_us * 2` below `srtt_us`: the handshake's
    /// after a resend (TRAN-24, J9). Nothing happens once a sample has been taken.
    pub fn seed_bound(&mut self, srtt_us: u64, rttvar_us: u64) {
        if self.samples == 0 {
            self.srtt = srtt_us as f64;
            self.rttvar = rttvar_us as f64;
            self.samples = 1;
        }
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

/// Whether TRAN-25's route rule is off on this thread (`faults::set_route_rule_off`); always
/// `false` without the `test-faults` feature.
pub(crate) fn route_rule_off() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::route_rule_off() {
        return true;
    }
    false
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

    /// Raises every bucket's minimum to at least `v`, so the window's minimum is `v` or more;
    /// never lowers one (TRAN-25).
    pub fn raise_to(&mut self, now: NetInstant, v: u64) {
        for b in &mut self.buckets {
            if b.0 != u64::MAX {
                b.1 = b.1.max(v);
            }
        }
        self.add(now, v);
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
    /// The least round trip measured in the window, never raised by a route step: what the
    /// supported-round-trip verdict reads (TRAN-21, C7).
    least_rtt: MinWindow,
    last_update: Option<NetInstant>,
    cuts: u64,
    /// The current run of samples over the threshold (TRAN-25): its length, least and largest
    /// sample, the ceiling and the real loss count when it began.
    run: Option<Run>,
    /// When the last route step was ruled; at most one per min window (10 s).
    last_route_change: Option<NetInstant>,
    /// No further cut before this: the samples of one round trip read one queue (TRAN-25).
    cut_hold_until: Option<NetInstant>,
    /// How far apart cuts are spaced: the connection's `srtt` or newest sample, at most the
    /// supported round trip (J8, J11). Zero until the connection sets it.
    cut_spacing_us: u64,
    cuts_held: u64,
    route_changes: u64,
}

/// A run of round-trip samples over the queuing threshold (TRAN-25).
#[derive(Clone, Copy, Debug)]
struct Run {
    len: u32,
    /// The ceiling when the run began.
    ceiling: f64,
    /// The real losses counted when the run began. A loss the step's late acks prove spurious
    /// is taken back, so the count returns to it; a real loss keeps it above.
    losses: u64,
    /// The last [`ROUTE_STEP_SAMPLES`] samples, oldest first once full: a step is judged on
    /// the run's tail, so the samples of packets in flight across the change do not keep it
    /// from ever reading flat.
    tail: [u64; ROUTE_STEP_SAMPLES as usize],
}

impl Run {
    fn push(&mut self, rtt_us: u64) {
        self.tail.rotate_left(1);
        self.tail[ROUTE_STEP_SAMPLES as usize - 1] = rtt_us;
        self.len += 1;
    }
}

/// Samples in a row over the threshold before a run can be ruled a route step (TRAN-25).
pub const ROUTE_STEP_SAMPLES: u32 = 4;
/// The least time between two route steps: the min window's span (TRAN-25, J5).
pub const ROUTE_STEP_GAP_US: u64 = 10_000_000;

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
            least_rtt: MinWindow::default(),
            last_update: None,
            cuts: 0,
            run: None,
            last_route_change: None,
            cut_hold_until: None,
            cut_spacing_us: 0,
            cuts_held: 0,
            route_changes: 0,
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

    /// A round-trip sample. `losses` is the connection's count of packets declared lost and not
    /// taken back, which vetoes a route step.
    ///
    /// TRAN-25: a run of samples over the threshold whose last [`ROUTE_STEP_SAMPLES`] are flat
    /// (spread at most half the threshold or a tenth of their least), in a run that lost
    /// nothing for real, is a
    /// route step, not a queue: the base rises to the least of those samples and the ceiling
    /// goes back to its value when the run began, never higher and undoing one cut at most.
    /// A cut is made at most once per round trip ([`Self::set_cut_spacing`]), since the
    /// samples of one round trip read the same queue; a step's samples from packets in flight across the
    /// change then cost one cut before the step is ruled. A step only raises the
    /// base, never lifts the ceiling above that value, touches nothing else, and is ruled at
    /// most once per [`ROUTE_STEP_GAP_US`]. A queue grows or loses, so it still cuts.
    pub fn on_rtt(&mut self, now: NetInstant, rtt_us: u64, losses: u64) {
        self.min_rtt.add(now, rtt_us);
        self.least_rtt.add(now, rtt_us);
        let base = self.min_rtt.min(now).unwrap_or(rtt_us);
        let queue = rtt_us.saturating_sub(base);
        self.calm = queue < 5_000;
        if queue > self.threshold_us {
            let ceiling = self.ceiling;
            self.run
                .get_or_insert(Run {
                    len: 0,
                    ceiling,
                    losses,
                    tail: [0; ROUTE_STEP_SAMPLES as usize],
                })
                .push(rtt_us);
            self.over += 1;
            if self.over >= 3 && self.enabled {
                let held =
                    !route_rule_off() && self.cut_hold_until.is_some_and(|until| now < until);
                if held {
                    // The cut this run of three would have made: counted, not made.
                    self.over = 0;
                    self.cuts_held += 1;
                } else {
                    self.ceiling = (self.ceiling * 0.85)
                        .max(CC_FLOOR_BYTES_PER_SEC.min(f64::from(self.budget)));
                    self.over = 0;
                    self.cuts += 1;
                    self.cut_hold_until = Some(now.add_micros(self.cut_spacing_us));
                }
            }
            self.rule_route_step(now, losses);
        } else {
            self.over = 0;
            self.run = None;
        }
    }

    fn rule_route_step(&mut self, now: NetInstant, losses: u64) {
        let Some(run) = self.run else {
            return;
        };
        let min = run.tail.iter().copied().min().unwrap_or(0);
        let max = run.tail.iter().copied().max().unwrap_or(0);
        let flat = max - min <= (self.threshold_us / 2).max(min / 10);
        let spaced = self
            .last_route_change
            .is_none_or(|at| now.since(at) >= ROUTE_STEP_GAP_US);
        if route_rule_off()
            || run.len < ROUTE_STEP_SAMPLES
            || !flat
            || losses > run.losses
            || !spaced
        {
            return;
        }
        self.min_rtt.raise_to(now, min);
        // Back to the ceiling when the run began, never higher and undoing one cut at most.
        let restored = run
            .ceiling
            .min(self.ceiling / 0.85)
            .min(f64::from(self.budget));
        self.ceiling = self.ceiling.max(restored);
        self.over = 0;
        self.run = None;
        self.last_route_change = Some(now);
        self.route_changes += 1;
    }

    /// Spaces cuts `us` apart: the connection's `srtt` or its newest sample, whichever is
    /// longer, capped at the supported round trip (TRAN-25, J8, J11).
    pub fn set_cut_spacing(&mut self, us: u64) {
        self.cut_spacing_us = us;
    }

    /// Cuts held back by the spacing (J8).
    pub fn cuts_held(&self) -> u64 {
        self.cuts_held
    }

    /// Route steps ruled (TRAN-25).
    pub fn route_changes(&self) -> u64 {
        self.route_changes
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

    /// The base queuing delay is measured from: the window's least round trip, raised to a
    /// route step's new base (TRAN-25).
    pub fn min_rtt_us(&self, now: NetInstant) -> Option<u64> {
        self.min_rtt.min(now)
    }

    /// The least round trip measured in the window, which a route step does not raise.
    pub fn least_rtt_us(&self, now: NetInstant) -> Option<u64> {
        self.least_rtt.min(now)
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
        cc.on_rtt(t(0), 50_000, 0);
        for i in 1..=3 {
            cc.on_rtt(t(i * 10), 90_000, 0);
        }
        assert_eq!(cc.available(), 85_000);
        assert_eq!(cc.cuts(), 1);
        for i in 0..100 {
            cc.on_rtt(t(100 + i * 100), 51_000, 0);
            cc.update(t(100 + i * 100));
        }
        assert_eq!(cc.available(), 100_000);
        let mut off = Congestion::new(false, 25, 100_000);
        off.on_rtt(t(0), 10_000, 0);
        for i in 1..=10 {
            off.on_rtt(t(i), 500_000, 0);
        }
        assert_eq!(off.available(), 100_000);
    }

    /// TRAN-25, J5: a peer that alternates its ack timing to make round-trip steps gets no
    /// ceiling above its value before the first step, and at most one step per 10 s.
    #[test]
    fn alternating_steps_lift_no_ceiling() {
        let t = |ms: u64| NetInstant::from_secs(100).add_millis(ms);
        let mut cc = Congestion::new(true, 25, 100_000);
        cc.on_rtt(t(0), 20_000, 0);
        // A real queue first, so the ceiling is below the budget.
        for i in 1..=3 {
            cc.on_rtt(t(i * 10), 20_000 + 40_000 * i, 0);
        }
        cc.on_rtt(t(40), 20_000, 0);
        let start = cc.available();
        assert!(start < 100_000);
        let mut ms = 100;
        for round in 0..30 {
            // Four flat samples high, then back down: as a step would look, repeatedly.
            for _ in 0..4 {
                cc.on_rtt(t(ms), 200_000 + round, 0);
                ms += 50;
                assert!(
                    cc.available() <= start,
                    "lifted at {ms} ms: {}",
                    cc.available()
                );
            }
            for _ in 0..4 {
                cc.on_rtt(t(ms), 20_000, 0);
                ms += 50;
            }
        }
        let secs = ms / 1000;
        assert!(cc.route_changes() >= 1, "a step was ruled");
        assert!(
            cc.route_changes() <= 1 + secs / 10,
            "{} steps in {secs} s",
            cc.route_changes()
        );
    }

    /// TRAN-25: a run that lost a packet is not a route step.
    #[test]
    fn a_run_with_a_loss_is_not_a_route_step() {
        let t = |ms: u64| NetInstant::from_secs(100).add_millis(ms);
        let mut cc = Congestion::new(true, 25, 100_000);
        cc.on_rtt(t(0), 20_000, 0);
        for i in 1..=8 {
            cc.on_rtt(t(i * 50), 200_000, u64::from(i > 1));
        }
        assert_eq!(cc.route_changes(), 0);
        assert!(cc.cuts() >= 2);
    }
}
