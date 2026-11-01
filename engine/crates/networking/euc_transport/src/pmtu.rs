//! Path MTU discovery: DPLPMTUD-style probing (RFC 8899) from `net.mtu_floor` up to
//! `net.mtu_max`, per connection and per direction.
//!
//! A probe is a keep-alive padded to the size under test and flagged [`FLAG_PROBE`] so the
//! receiver ignores its padding. The search is a binary search between the largest size
//! acked (`current`) and the largest size not yet ruled out (`high`); one probe is in flight at a
//! time. A probe acked raises `current`; a size lost [`PROBE_ATTEMPTS`] times lowers `high`
//! below it. The search ends when the two are within [`SEARCH_STEP`] bytes, and starts again
//! after [`RAISE_AFTER_US`] in case the path grew. Probe losses are not counted as packet loss
//! and do not cut the congestion window.
//!
//! Fallback: [`BLACK_HOLE_LOSSES`] lost packets larger than the floor, with no packet as large as
//! the smallest of them acked in between, drop the connection back to the floor at once and
//! restart the search after [`RESTART_AFTER_US`]. Messages are never stranded by a smaller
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
}

#[derive(Clone, Debug)]
pub(crate) struct Pmtu {
    floor: u16,
    max: u16,
    current: u16,
    high: u16,
    probe: Option<Probe>,
    attempts: u8,
    /// When the next search may start; `None` while searching.
    resume_at: Option<NetInstant>,
    big_losses: u8,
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
            resume_at: None,
            big_losses: 0,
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
        self.resume_at.is_none() && self.high.saturating_sub(self.current) >= SEARCH_STEP
    }

    /// The size to probe now, if a probe should go out.
    pub fn next_probe(&mut self, now: NetInstant) -> Option<u16> {
        if self.max <= self.floor || self.probe.is_some() {
            return None;
        }
        if let Some(at) = self.resume_at {
            if now < at {
                return None;
            }
            self.resume_at = None;
            self.high = self.max;
            self.attempts = 0;
        }
        if self.high.saturating_sub(self.current) < SEARCH_STEP {
            self.resume_at = Some(now.add_micros(RAISE_AFTER_US));
            return None;
        }
        Some(self.current + (self.high - self.current).div_ceil(2))
    }

    pub fn on_probe_sent(&mut self, seq: u64, size: u16) {
        self.probe = Some(Probe { seq, size });
        self.probes_sent += 1;
    }

    /// A packet of `size` bytes was acked.
    pub fn on_ack(&mut self, seq: u64, size: u16) {
        if let Some(p) = self.probe.filter(|p| p.seq == seq) {
            self.probe = None;
            self.attempts = 0;
            self.current = self.current.max(p.size);
        }
        if size >= self.lost_min {
            self.big_losses = 0;
            self.lost_min = u16::MAX;
        }
    }

    /// A packet of `size` bytes was declared lost.
    pub fn on_lost(&mut self, now: NetInstant, seq: u64, size: u16) {
        if let Some(p) = self.probe.filter(|p| p.seq == seq) {
            self.probe = None;
            self.probes_lost += 1;
            self.attempts += 1;
            if self.attempts >= PROBE_ATTEMPTS {
                self.attempts = 0;
                self.high = p.size - 1;
            }
            return;
        }
        if size <= self.floor || self.current <= self.floor {
            return;
        }
        self.big_losses += 1;
        self.lost_min = self.lost_min.min(size);
        if self.big_losses >= BLACK_HOLE_LOSSES {
            self.big_losses = 0;
            self.lost_min = u16::MAX;
            self.current = self.floor;
            self.high = self.max;
            self.probe = None;
            self.attempts = 0;
            self.fallbacks += 1;
            self.resume_at = Some(now.add_micros(RESTART_AFTER_US));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: NetInstant = NetInstant::from_secs(10);

    /// Runs probes against a path that carries `path` bytes; returns the size found.
    fn search(p: &mut Pmtu, path: u16) -> u16 {
        let mut seq = 0;
        while let Some(size) = p.next_probe(T0) {
            p.on_probe_sent(seq, size);
            if size <= path {
                p.on_ack(seq, size);
            } else {
                p.on_lost(T0, seq, size);
            }
            seq += 1;
            assert!(seq < 100, "the search does not end");
        }
        p.current()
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
        p.on_lost(T0, 0, size);
        assert_eq!(p.next_probe(T0), Some(size));
    }

    #[test]
    fn big_losses_in_a_row_fall_back_to_the_floor() {
        let mut p = Pmtu::new(1200, 1452);
        assert!(search(&mut p, 1452) > 1440);
        p.on_lost(T0, 100, 1440);
        p.on_lost(T0, 101, 1440);
        p.on_ack(102, 1300);
        p.on_lost(T0, 103, 1440);
        assert_eq!(p.current(), 1200, "smaller acks do not reset the count");
        assert_eq!(p.fallbacks, 1);
        assert_eq!(p.next_probe(T0), None);
        let later = T0.add_micros(RESTART_AFTER_US);
        assert!(p.next_probe(later).is_some());
    }

    #[test]
    fn an_ack_as_large_as_a_loss_resets_the_count() {
        let mut p = Pmtu::new(1200, 1452);
        search(&mut p, 1452);
        p.on_lost(T0, 100, 1440);
        p.on_lost(T0, 101, 1300);
        p.on_ack(102, 1300);
        p.on_lost(T0, 103, 1440);
        p.on_lost(T0, 104, 1440);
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
