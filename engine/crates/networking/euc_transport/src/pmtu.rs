//! Path MTU discovery: DPLPMTUD-style probing (RFC 8899) from `net.mtu_floor` up to
//! `net.mtu_max`, per connection and per direction.
//!
//! A probe is a keep-alive padded to the size under test and flagged [`FLAG_PROBE`] so the
//! receiver ignores its padding. Each search probes `net.mtu_max` first, so a clean path takes
//! one probe; if that size is ruled out, it binary-searches between the largest size acked
//! (`current`) and the largest size not yet ruled out (`high`). One probe is in flight at a
//! time. A probe acked raises `current`; a size lost [`PROBE_ATTEMPTS`] times lowers `high`
//! below it. The search ends when the two are within [`SEARCH_STEP`] bytes, and starts again
//! after [`RAISE_AFTER_US`] in case the path grew. Probe losses are not counted as packet loss
//! and do not cut the congestion window.
//!
//! A probe loss counts against its size only when a packet sent after the probe was acked
//! before the probe was declared lost, so the path was carrying traffic. A probe lost while
//! nothing else got through (an outage, a handoff) is inconclusive: the same size is probed
//! again and its attempts are unchanged.
//!
//! Fallback: [`BLACK_HOLE_LOSSES`] lost packets larger than the floor, with no packet as large as
//! the smallest of them acked in between, drop the connection back to the floor at once. The
//! floor is then confirmed (RFC 8899's BASE state): the search restarts [`RESTART_AFTER_US`]
//! after a packet sent after the fallback is acked. Messages are never stranded by a smaller
//! path: fragments and unreliable messages are sized for the floor, and only how many fit in
//! one datagram grows with the path MTU.
//!
//! [`FLAG_PROBE`]: crate::wire::FLAG_PROBE

use crate::NetInstant;

/// Times one size is probed before it is ruled out.
pub const PROBE_ATTEMPTS: u8 = 3;
/// The search stops when the largest acked and the smallest ruled-out sizes are this close.
pub const SEARCH_STEP: u16 = 8;
/// A finished search starts again after this long, in case the path grew (RFC 8899's
/// `PMTU_RAISE_TIMER`, 600 s).
pub const RAISE_AFTER_US: u64 = 600_000_000;
/// Lost packets above the floor in a row that mean the path shrank.
pub const BLACK_HOLE_LOSSES: u8 = 3;
/// How long after a fallback the search starts again.
pub const RESTART_AFTER_US: u64 = 1_000_000;

#[derive(Clone, Copy, Debug)]
struct Probe {
    seq: u64,
    size: u16,
    /// A packet sent after the probe has been acked: the path was alive.
    path_alive: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Pmtu {
    floor: u16,
    max: u16,
    current: u16,
    high: u16,
    probe: Option<Probe>,
    attempts: u8,
    /// Whether this search has probed `max` yet.
    tried_max: bool,
    /// When the next search may start; `None` while searching.
    resume_at: Option<NetInstant>,
    /// After a fallback: the first sequence sent at the floor. The search waits until a packet
    /// at or after it is acked.
    confirm_from: Option<u64>,
    big_losses: u8,
    /// Which count of big losses is running: it moves on whenever the count restarts, at a
    /// fallback or an ack as large as a loss, so a take-back only undoes a loss it counted.
    loss_epoch: u64,
    /// The smallest size among the counted big losses.
    lost_min: u16,
    pub probes_sent: u64,
    pub probes_lost: u64,
    pub fallbacks: u64,
}

impl Pmtu {
    pub fn new(floor: u16, max: u16) -> Self {
        let max = max.max(floor);
        Self {
            floor,
            max,
            current: floor,
            high: max,
            probe: None,
            attempts: 0,
            tried_max: false,
            resume_at: None,
            confirm_from: None,
            big_losses: 0,
            loss_epoch: 0,
            lost_min: u16::MAX,
            probes_sent: 0,
            probes_lost: 0,
            fallbacks: 0,
        }
    }

    /// The largest datagram this connection sends now.
    pub fn current(&self) -> u16 {
        self.current
    }

    /// Whether a search is under way.
    #[cfg(test)]
    pub fn searching(&self) -> bool {
        self.resume_at.is_none()
            && self.confirm_from.is_none()
            && self.high.saturating_sub(self.current) >= SEARCH_STEP
    }

    /// The size to probe now, if a probe should go out.
    pub fn next_probe(&mut self, now: NetInstant) -> Option<u16> {
        if self.max <= self.floor || self.probe.is_some() || self.confirm_from.is_some() {
            return None;
        }
        if let Some(at) = self.resume_at {
            if now < at {
                return None;
            }
            self.resume_at = None;
            self.high = self.max;
            self.attempts = 0;
            self.tried_max = false;
        }
        if !self.tried_max && self.current < self.max {
            return Some(self.max);
        }
        if self.high.saturating_sub(self.current) < SEARCH_STEP {
            self.resume_at = Some(now.add_micros(RAISE_AFTER_US));
            return None;
        }
        Some(self.current + (self.high - self.current).div_ceil(2))
    }

    pub fn on_probe_sent(&mut self, seq: u64, size: u16) {
        self.probe = Some(Probe {
            seq,
            size,
            path_alive: false,
        });
        self.probes_sent += 1;
    }

    fn probe_done(&mut self, size: u16) {
        self.probe = None;
        self.attempts = 0;
        if size == self.max {
            self.tried_max = true;
        }
    }

    /// A packet of `size` bytes was acked.
    pub fn on_ack(&mut self, now: NetInstant, seq: u64, size: u16) {
        if let Some(p) = self.probe.as_mut() {
            if p.seq == seq {
                let size = p.size;
                self.probe_done(size);
                self.current = self.current.max(size);
            } else if seq > p.seq {
                p.path_alive = true;
            }
        }
        if self.confirm_from.is_some_and(|from| seq >= from) {
            self.confirm_from = None;
            self.resume_at = Some(now.add_micros(RESTART_AFTER_US));
        }
        if size >= self.lost_min {
            self.big_losses = 0;
            self.loss_epoch += 1;
            self.lost_min = u16::MAX;
        }
    }

    /// A packet of `size` bytes was declared lost. `next_seq` is the sequence the next packet
    /// will carry. `Some(generation)` when the loss was counted toward the black-hole fallback
    /// and did not fire it: [`Pmtu::take_back`] undoes it if a late ack shows it arrived.
    pub fn on_lost(&mut self, seq: u64, size: u16, next_seq: u64) -> Option<u64> {
        if let Some(p) = self.probe.filter(|p| p.seq == seq) {
            self.probe = None;
            self.probes_lost += 1;
            if !p.path_alive {
                // Nothing sent after it got through either: no evidence about its size.
                return None;
            }
            self.attempts += 1;
            if self.attempts >= PROBE_ATTEMPTS {
                self.probe_done(p.size);
                self.high = self.high.min(p.size - 1);
            }
            return None;
        }
        if size <= self.floor || self.current <= self.floor {
            return None;
        }
        self.big_losses += 1;
        self.lost_min = self.lost_min.min(size);
        if self.big_losses >= BLACK_HOLE_LOSSES {
            self.big_losses = 0;
            self.loss_epoch += 1;
            self.lost_min = u16::MAX;
            self.current = self.floor;
            self.high = self.max;
            self.probe = None;
            self.attempts = 0;
            self.tried_max = false;
            self.fallbacks += 1;
            self.resume_at = None;
            self.confirm_from = Some(next_seq);
            return None;
        }
        Some(self.loss_epoch)
    }

    /// A packet counted toward the black-hole fallback in `generation` (from
    /// [`Pmtu::on_lost`]) was acked after all, so it is no evidence of a black hole: it stops
    /// counting (TRAN-25). Nothing happens once the count it was in has restarted. A fallback
    /// that already fired is never reversed; a later search recovers the size.
    pub fn take_back(&mut self, generation: u64) {
        if generation == self.loss_epoch && self.big_losses > 0 {
            self.big_losses -= 1;
            if self.big_losses == 0 {
                self.lost_min = u16::MAX;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: NetInstant = NetInstant::from_secs(10);

    /// Runs probes against a path that carries `path` bytes, with a floor-sized packet after
    /// each probe that gets through; returns the size found and the probes sent.
    fn search_from(p: &mut Pmtu, path: u16, mut seq: u64) -> (u16, u64) {
        let start = seq;
        while let Some(size) = p.next_probe(T0) {
            p.on_probe_sent(seq, size);
            p.on_ack(T0, seq + 1, 1200);
            if size <= path {
                p.on_ack(T0, seq, size);
            } else {
                p.on_lost(seq, size, seq + 2);
            }
            seq += 2;
            assert!(seq - start < 200, "the search does not end");
        }
        (p.current(), (seq - start) / 2)
    }

    fn search(p: &mut Pmtu, path: u16) -> u16 {
        search_from(p, path, 0).0
    }

    #[test]
    fn the_search_finds_the_path_within_a_step() {
        for path in [1200, 1250, 1300, 1400, 1452, 1500] {
            let mut p = Pmtu::new(1200, 1452);
            let found = search(&mut p, path);
            assert!(found <= path.min(1452), "{found} over {path}");
            assert!(found + SEARCH_STEP > path.min(1452), "{found} for {path}");
        }
    }

    #[test]
    fn a_clean_path_reaches_the_ceiling_in_one_probe() {
        let mut p = Pmtu::new(1200, 1452);
        assert_eq!(search_from(&mut p, 1500, 0), (1452, 1));
    }

    #[test]
    fn probes_lost_while_nothing_gets_through_rule_nothing_out() {
        let mut p = Pmtu::new(1200, 1452);
        for seq in 0..20 {
            let size = p.next_probe(T0).unwrap();
            assert_eq!(size, 1452);
            p.on_probe_sent(seq, size);
            p.on_lost(seq, size, seq + 1);
        }
        assert_eq!(p.probes_lost, 20);
        // The path comes back: the next probe is still the ceiling, and it gets through.
        assert_eq!(search_from(&mut p, 1500, 100).0, 1452);
    }

    #[test]
    fn no_probing_without_room() {
        let mut p = Pmtu::new(1300, 1200);
        assert_eq!(p.next_probe(T0), None);
        assert_eq!(p.current(), 1300);
    }

    #[test]
    fn one_lost_probe_does_not_rule_a_size_out() {
        let mut p = Pmtu::new(1200, 1452);
        let size = p.next_probe(T0).unwrap();
        p.on_probe_sent(0, size);
        p.on_ack(T0, 1, 1200);
        p.on_lost(0, size, 2);
        assert_eq!(p.next_probe(T0), Some(size));
    }

    #[test]
    fn big_losses_in_a_row_fall_back_to_the_floor() {
        let mut p = Pmtu::new(1200, 1452);
        assert!(search(&mut p, 1452) > 1440);
        p.on_lost(100, 1440, 110);
        p.on_lost(101, 1440, 110);
        p.on_ack(T0, 102, 1300);
        p.on_lost(103, 1440, 110);
        assert_eq!(p.current(), 1200, "smaller acks do not reset the count");
        assert_eq!(p.fallbacks, 1);
        let later = T0.add_micros(10 * RESTART_AFTER_US);
        assert_eq!(p.next_probe(later), None, "the floor is not confirmed yet");
        p.on_ack(later, 109, 1200);
        assert_eq!(p.next_probe(later), None, "an ack from before the fallback");
        p.on_ack(later, 110, 1200);
        assert_eq!(p.next_probe(later), None);
        assert!(p.next_probe(later.add_micros(RESTART_AFTER_US)).is_some());
    }

    #[test]
    fn a_loss_acked_late_stops_counting() {
        let mut p = Pmtu::new(1200, 1452);
        assert!(search(&mut p, 1452) > 1440);
        let a = p.on_lost(100, 1440, 110).expect("counted");
        let b = p.on_lost(101, 1440, 110).expect("counted");
        p.take_back(a);
        p.take_back(b);
        p.on_lost(102, 1440, 110);
        p.on_lost(103, 1440, 110);
        assert!(p.current() > 1440, "two losses since the late acks");
        assert_eq!(p.fallbacks, 0);
        p.on_lost(104, 1440, 110);
        assert_eq!(p.fallbacks, 1, "the third falls back");
        // A take-back from before the fallback undoes nothing in the new count.
        let c = p.on_lost(105, 1440, 120);
        assert_eq!(c, None, "at the floor: not counted");
        p.take_back(a);
        assert_eq!(p.fallbacks, 1);
    }

    #[test]
    fn a_take_back_from_a_restarted_count_undoes_nothing() {
        let mut p = Pmtu::new(1200, 1452);
        search(&mut p, 1452);
        let old = p.on_lost(100, 1440, 110).expect("counted");
        p.on_ack(T0, 101, 1440);
        p.on_lost(102, 1440, 110);
        p.on_lost(103, 1440, 110);
        // The late ack of the loss before the restart must not take one of these two back.
        p.take_back(old);
        p.on_lost(104, 1440, 110);
        assert_eq!(p.fallbacks, 1);
    }

    #[test]
    fn an_ack_as_large_as_a_loss_resets_the_count() {
        let mut p = Pmtu::new(1200, 1452);
        search(&mut p, 1452);
        p.on_lost(100, 1440, 110);
        p.on_lost(101, 1300, 110);
        p.on_ack(T0, 102, 1300);
        p.on_lost(103, 1440, 110);
        p.on_lost(104, 1440, 110);
        assert!(p.current() > 1440);
        assert_eq!(p.fallbacks, 0);
    }

    #[test]
    fn a_finished_search_waits_to_raise() {
        let mut p = Pmtu::new(1200, 1452);
        search(&mut p, 1300);
        assert!(!p.searching());
        assert_eq!(p.next_probe(T0.add_micros(RAISE_AFTER_US - 1)), None);
        assert!(p.next_probe(T0.add_micros(RAISE_AFTER_US)).is_some());
    }
}
