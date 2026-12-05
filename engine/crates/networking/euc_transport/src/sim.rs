//! The network conditioner: simulated latency, jitter, loss, duplication, reordering,
//! bandwidth caps and outages, for tests, Play in the studio and bots.
//!
//! Each direction of a link has its own [`LinkModel`]. A [`LinkSim`] runs one model on a seeded
//! [`Rng`] stream and the caller's clock, so the same seed and the same traffic give the same
//! deliveries. It sits between the sans-IO core and any [`crate::DatagramIo`] (see
//! [`crate::ConditionedIo`]), so sockets and loopback get the same treatment.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::net::SocketAddr;

use euc_math::{Rng, StreamId};

use crate::NetInstant;

/// Extra delay on top of a link's base latency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JitterModel {
    None,
    /// Approximately normal (sum of uniforms), clamped at zero.
    Normal {
        sigma_ms: f32,
    },
    /// Heavy tailed: `scale_ms * (u^(-1/shape) - 1)`.
    Pareto {
        scale_ms: f32,
        shape: f32,
    },
}

/// Which datagrams are lost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LossModel {
    None,
    /// Each datagram independently with probability `p`.
    Random {
        p: f32,
    },
    /// Two-state burst loss: good and bad states with their own loss rates and the
    /// probabilities of moving between them per datagram.
    GilbertElliott {
        p_gb: f32,
        p_bg: f32,
        loss_good: f32,
        loss_bad: f32,
    },
}

/// A scheduled outage: every datagram is dropped from `start_s` for `duration_s`, measured from
/// the first datagram the link sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outage {
    pub start_s: f32,
    pub duration_s: f32,
}

/// One direction of a simulated link.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkModel {
    pub latency_ms: f32,
    pub jitter: JitterModel,
    pub loss: LossModel,
    pub duplicate_p: f32,
    /// Probability that a datagram is held back past later ones.
    pub reorder_p: f32,
    /// Bits per second the link carries; `None` for no cap. Excess queues, then drops.
    pub bandwidth_bps: Option<u32>,
    /// The longest a datagram may queue behind the bandwidth cap before it is dropped.
    pub queue_ms: f32,
    pub outages: Vec<Outage>,
    /// The largest datagram (UDP payload, bytes) the path carries; larger ones are dropped, as
    /// a router does with a don't-fragment packet. `None` for no limit.
    pub max_datagram: Option<u16>,
}

impl Default for LinkModel {
    /// A perfect link.
    fn default() -> Self {
        Self {
            latency_ms: 0.0,
            jitter: JitterModel::None,
            loss: LossModel::None,
            duplicate_p: 0.0,
            reorder_p: 0.0,
            bandwidth_bps: None,
            queue_ms: 250.0,
            outages: Vec::new(),
            max_datagram: None,
        }
    }
}

/// A conditioned link: client-to-server (`upstream`) and server-to-client (`downstream`).
#[derive(Clone, Debug, PartialEq)]
pub struct NetConditioner {
    pub upstream: LinkModel,
    pub downstream: LinkModel,
    pub seed: u64,
}

/// The named profiles and what each simulates.
pub const PROFILES: &[(&str, &str)] = &[
    ("lan", "1 ms each way, no loss"),
    ("good_wifi", "10 ms each way, 2 ms jitter, 0.5% loss"),
    (
        "cross_continent",
        "75 ms each way, 6 ms jitter, burst loss, 1% loss down",
    ),
    (
        "mobile_hotspot",
        "45 ms each way, 15 ms jitter, 3% loss, 2 Mbit/s up",
    ),
    (
        "terrible",
        "120 ms each way, 40 ms jitter, 8% burst loss, duplication and reordering",
    ),
];

impl NetConditioner {
    /// The same model both ways.
    pub fn symmetric(link: LinkModel, seed: u64) -> Self {
        Self {
            upstream: link.clone(),
            downstream: link,
            seed,
        }
    }

    /// A named profile from [`PROFILES`], seeded with 7.
    pub fn profile(name: &str) -> Option<Self> {
        let link = |latency_ms, sigma_ms, loss, duplicate_p, reorder_p, bandwidth_bps| LinkModel {
            latency_ms,
            jitter: if sigma_ms > 0.0 {
                JitterModel::Normal { sigma_ms }
            } else {
                JitterModel::None
            },
            loss,
            duplicate_p,
            reorder_p,
            bandwidth_bps,
            queue_ms: 250.0,
            outages: Vec::new(),
            max_datagram: None,
        };
        let (up, down) = match name {
            "lan" => (
                link(1.0, 0.0, LossModel::None, 0.0, 0.0, None),
                link(1.0, 0.0, LossModel::None, 0.0, 0.0, None),
            ),
            "good_wifi" => {
                let l = link(10.0, 2.0, LossModel::Random { p: 0.005 }, 0.0, 0.001, None);
                (l.clone(), l)
            }
            "cross_continent" => (
                link(
                    75.0,
                    6.0,
                    LossModel::GilbertElliott {
                        p_gb: 0.01,
                        p_bg: 0.3,
                        loss_good: 0.002,
                        loss_bad: 0.25,
                    },
                    0.001,
                    0.005,
                    Some(2_000_000),
                ),
                link(
                    75.0,
                    6.0,
                    LossModel::Random { p: 0.01 },
                    0.0,
                    0.005,
                    Some(20_000_000),
                ),
            ),
            "mobile_hotspot" => (
                link(
                    45.0,
                    15.0,
                    LossModel::Random { p: 0.03 },
                    0.002,
                    0.01,
                    Some(2_000_000),
                ),
                link(
                    45.0,
                    15.0,
                    LossModel::Random { p: 0.03 },
                    0.002,
                    0.01,
                    Some(10_000_000),
                ),
            ),
            "terrible" => {
                let l = link(
                    120.0,
                    40.0,
                    LossModel::GilbertElliott {
                        p_gb: 0.05,
                        p_bg: 0.4,
                        loss_good: 0.03,
                        loss_bad: 0.5,
                    },
                    0.02,
                    0.05,
                    Some(1_000_000),
                );
                (l.clone(), l)
            }
            _ => return None,
        };
        Some(Self {
            upstream: up,
            downstream: down,
            seed: 7,
        })
    }
}

/// What a link did, for tests and stats overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkStats {
    pub offered: u64,
    pub delivered: u64,
    pub lost: u64,
    pub outage_drops: u64,
    pub queue_drops: u64,
    /// Datagrams larger than `max_datagram`.
    pub too_big: u64,
    pub duplicated: u64,
    pub reordered: u64,
    pub bytes_delivered: u64,
}

/// A datagram in flight on a simulated link.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct InFlight {
    deliver_at: NetInstant,
    order: u64,
    from: SocketAddr,
    to: SocketAddr,
    data: Vec<u8>,
}

/// One direction of a conditioned link, running a [`LinkModel`].
#[derive(Debug)]
pub struct LinkSim {
    model: LinkModel,
    rng: Rng,
    bad_state: bool,
    queue: BinaryHeap<Reverse<InFlight>>,
    order: u64,
    origin: Option<NetInstant>,
    /// When the bandwidth-capped link finishes sending what it has queued.
    busy_until: NetInstant,
    /// The latest delivery time given to an in-order datagram, so jitter alone keeps order.
    last_in_order: NetInstant,
    stats: LinkStats,
}

fn ms_to_us(ms: f64) -> u64 {
    if ms.is_finite() && ms > 0.0 {
        (ms * 1000.0) as u64
    } else {
        0
    }
}

impl LinkSim {
    pub fn new(model: LinkModel, seed: u64, stream: &str) -> Self {
        Self {
            model,
            rng: Rng::stream(seed, StreamId::from_name(stream)),
            bad_state: false,
            queue: BinaryHeap::new(),
            order: 0,
            origin: None,
            busy_until: NetInstant::ZERO,
            last_in_order: NetInstant::ZERO,
            stats: LinkStats::default(),
        }
    }

    pub fn model(&self) -> &LinkModel {
        &self.model
    }

    /// Swaps the model; datagrams already in flight keep their schedule.
    pub fn set_model(&mut self, model: LinkModel) {
        self.model = model;
    }

    pub fn stats(&self) -> LinkStats {
        self.stats
    }

    pub fn in_flight(&self) -> usize {
        self.queue.len()
    }

    fn lost(&mut self) -> bool {
        match self.model.loss {
            LossModel::None => false,
            LossModel::Random { p } => self.rng.chance(f64::from(p)),
            LossModel::GilbertElliott {
                p_gb,
                p_bg,
                loss_good,
                loss_bad,
            } => {
                let flip = if self.bad_state { p_bg } else { p_gb };
                if self.rng.chance(f64::from(flip)) {
                    self.bad_state = !self.bad_state;
                }
                let p = if self.bad_state { loss_bad } else { loss_good };
                self.rng.chance(f64::from(p))
            }
        }
    }

    fn jitter_us(&mut self) -> u64 {
        match self.model.jitter {
            JitterModel::None => 0,
            JitterModel::Normal { sigma_ms } => {
                // Irwin-Hall: the sum of 12 uniforms minus 6 has unit variance.
                let z: f64 = (0..12).map(|_| self.rng.f64()).sum::<f64>() - 6.0;
                ms_to_us(z * f64::from(sigma_ms))
            }
            JitterModel::Pareto { scale_ms, shape } => {
                let u = self.rng.f64().max(1e-9);
                let shape = f64::from(shape).max(0.1);
                // det::pow_f64: a seeded soak's link is the same on every platform in strict mode,
                // and the platform's powf (unchanged delays) with it off (TRAN-36).
                let tail = euc_math::det::pow_f64(u, -1.0 / shape);
                ms_to_us(f64::from(scale_ms) * (tail - 1.0))
            }
        }
    }

    fn in_outage(&self, now: NetInstant) -> bool {
        let Some(origin) = self.origin else {
            return false;
        };
        let t = now.since(origin) as f64 / 1e6;
        self.model.outages.iter().any(|o| {
            t >= f64::from(o.start_s) && t < f64::from(o.start_s) + f64::from(o.duration_s)
        })
    }

    /// Offers a datagram to the link at `now`.
    pub fn push(&mut self, now: NetInstant, from: SocketAddr, to: SocketAddr, data: &[u8]) {
        self.origin.get_or_insert(now);
        self.stats.offered += 1;
        if self.in_outage(now) {
            self.stats.outage_drops += 1;
            return;
        }
        if self
            .model
            .max_datagram
            .is_some_and(|max| data.len() > usize::from(max))
        {
            self.stats.too_big += 1;
            return;
        }
        if self.lost() {
            self.stats.lost += 1;
            return;
        }
        let copies = if self.rng.chance(f64::from(self.model.duplicate_p)) {
            self.stats.duplicated += 1;
            2
        } else {
            1
        };
        for _ in 0..copies {
            let mut depart = now;
            if let Some(bps) = self.model.bandwidth_bps.filter(|b| *b > 0) {
                let start = self.busy_until.max(now);
                if start.since(now) > ms_to_us(f64::from(self.model.queue_ms)) {
                    self.stats.queue_drops += 1;
                    continue;
                }
                // UDP and IPv4 headers count against the cap too.
                let bits = (data.len() as u64 + 28) * 8;
                depart = start.add_micros(bits * 1_000_000 / u64::from(bps));
                self.busy_until = depart;
            }
            let base = depart
                .add_micros(ms_to_us(f64::from(self.model.latency_ms)))
                .add_micros(self.jitter_us());
            let deliver_at = if self.rng.chance(f64::from(self.model.reorder_p)) {
                self.stats.reordered += 1;
                // Held back by up to 3 extra latency-plus-jitter spans, so later datagrams pass it.
                let span = ms_to_us(f64::from(self.model.latency_ms).max(5.0) + 10.0);
                base.add_micros(span / 2 + (self.rng.f64() * span as f64 * 2.5) as u64)
            } else {
                let t = base.max(self.last_in_order);
                self.last_in_order = t;
                t
            };
            self.order += 1;
            self.queue.push(Reverse(InFlight {
                deliver_at,
                order: self.order,
                from,
                to,
                data: data.to_vec(),
            }));
        }
    }

    /// The next datagram due by `now`, as `(from, to, bytes)`.
    pub fn pop_due(&mut self, now: NetInstant) -> Option<(SocketAddr, SocketAddr, Vec<u8>)> {
        self.pop_due_at(now)
            .map(|(from, to, data, _)| (from, to, data))
    }

    /// The next datagram due by `now`, with the time the link delivered it (at most `now`).
    pub fn pop_due_at(
        &mut self,
        now: NetInstant,
    ) -> Option<(SocketAddr, SocketAddr, Vec<u8>, NetInstant)> {
        if self
            .queue
            .peek()
            .is_some_and(|Reverse(f)| f.deliver_at <= now)
        {
            let Reverse(f) = self.queue.pop()?;
            self.stats.delivered += 1;
            self.stats.bytes_delivered += f.data.len() as u64;
            Some((f.from, f.to, f.data, f.deliver_at))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn run(model: LinkModel, n: u64, seed: u64) -> (LinkStats, Vec<(u64, u8)>) {
        let mut link = LinkSim::new(model, seed, "test");
        let mut got = Vec::new();
        for i in 0..n {
            let now = NetInstant::from_millis(i);
            link.push(now, addr(1), addr(2), &[i as u8; 100]);
            while let Some((_, _, d)) = link.pop_due(now) {
                got.push((i, d[0]));
            }
        }
        let end = NetInstant::from_millis(n + 10_000);
        while let Some((_, _, d)) = link.pop_due(end) {
            got.push((n, d[0]));
        }
        (link.stats(), got)
    }

    #[test]
    fn latency_loss_and_duplication_follow_the_model() {
        let model = LinkModel {
            latency_ms: 50.0,
            loss: LossModel::Random { p: 0.2 },
            duplicate_p: 0.05,
            ..LinkModel::default()
        };
        let (stats, got) = run(model.clone(), 10_000, 1);
        let loss = stats.lost as f64 / stats.offered as f64;
        assert!((loss - 0.2).abs() < 0.02, "{loss}");
        assert!(stats.duplicated > 300 && stats.duplicated < 700);
        assert_eq!(stats.delivered as usize, got.len());
        // Every delivery comes 50 ms after its send.
        assert!(got
            .iter()
            .take(100)
            .all(|(at, b)| (*at as u8).wrapping_sub(*b) == 50));
        assert_eq!(
            run(model, 2_000, 1).1,
            run(
                LinkModel {
                    latency_ms: 50.0,
                    loss: LossModel::Random { p: 0.2 },
                    duplicate_p: 0.05,
                    ..LinkModel::default()
                },
                2_000,
                1
            )
            .1
        );
    }

    #[test]
    fn jitter_keeps_order_unless_reordering_is_asked_for() {
        let jittery = LinkModel {
            latency_ms: 20.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            ..LinkModel::default()
        };
        let (_, got) = run(jittery.clone(), 2_000, 2);
        let seq: Vec<u8> = got.iter().map(|g| g.1).collect();
        assert!(seq.windows(2).all(|w| w[1] == w[0].wrapping_add(1)));
        let (stats, got) = run(
            LinkModel {
                reorder_p: 0.1,
                ..jittery
            },
            2_000,
            2,
        );
        assert!(stats.reordered > 100);
        let seq: Vec<u8> = got.iter().map(|g| g.1).collect();
        assert!(seq.windows(2).any(|w| w[1] != w[0].wrapping_add(1)));
    }

    #[test]
    fn bandwidth_caps_queue_then_drop_and_outages_drop_everything() {
        // 100 kbit/s carries about 97 datagrams of 128 bytes a second; we offer 1,000.
        let (stats, _) = run(
            LinkModel {
                bandwidth_bps: Some(100_000),
                ..LinkModel::default()
            },
            1_000,
            3,
        );
        assert!(stats.queue_drops > 800, "{stats:?}");
        assert!(stats.delivered > 90 && stats.delivered < 150, "{stats:?}");
        let (stats, _) = run(
            LinkModel {
                outages: vec![Outage {
                    start_s: 0.5,
                    duration_s: 0.25,
                }],
                ..LinkModel::default()
            },
            1_000,
            4,
        );
        assert_eq!(stats.outage_drops, 250);
        let ge = LinkModel {
            loss: LossModel::GilbertElliott {
                p_gb: 0.02,
                p_bg: 0.25,
                loss_good: 0.0,
                loss_bad: 1.0,
            },
            ..LinkModel::default()
        };
        let (stats, _) = run(ge, 20_000, 5);
        let loss = stats.lost as f64 / stats.offered as f64;
        // Stationary bad share: 0.02 / (0.02 + 0.25) = 7.4%.
        assert!((loss - 0.074).abs() < 0.02, "{loss}");
        for (name, _) in PROFILES {
            assert!(NetConditioner::profile(name).is_some());
        }
        assert!(NetConditioner::profile("moon").is_none());
    }
}
