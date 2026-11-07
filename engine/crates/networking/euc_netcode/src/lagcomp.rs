//! Server lag compensation (NETC-06): checking each client's view time and rewinding the
//! hit-relevant colliders to it.
//!
//! - **View time.** Each input frame carries its view lag (NETC-06's input message v2): how far
//!   its tick is ahead of the server tick the client was drawing. The server takes the frame for
//!   tick `S` and the view time is `S − lag`.
//! - **Plausibility.** A client's lag is steady: its lead, one-way time and interpolation delay.
//!   [`LagCompensator::observe`] keeps an average and mean deviation per connection, and once
//!   warmed up clamps a lag outside `average ± (k · deviation + slack)` into that band and counts
//!   it (an anti-cheat signal for backtracking). `k` and `slack` are
//!   `netcode.view_time_deviation_k` and `netcode.view_time_slack_ticks`. The lag is never less
//!   than one tick: the newest state recorded when the systems for `S` run is `S − 1`'s.
//! - **Window.** A (clamped) lag past `netcode.max_rewind_ms` is too old: the shot is rejected.
//! - **Rewound views.** [`LagCompensator::view_at`] maps the view time onto physics' own tick
//!   count (the systems for `S` run before `S`'s physics step, so the rewind buffer's newest tick
//!   is `S − 1`) and returns physics' owned `RewoundView`. The live simulation is never moved.

use std::collections::BTreeMap;

use euc_kernel::TickTime;
use euc_physics::{PhysicsWorld, RewoundView};
use euc_transport::ConnectionId;

use crate::NetcodeError;

/// Lag samples before the band is enforced: until then only the window and the one-tick floor
/// apply.
pub const VIEW_WARMUP_SAMPLES: u32 = 16;
/// The average's gain per sample.
const MEAN_GAIN: f64 = 0.05;
/// The mean deviation's gain per sample.
const DEV_GAIN: f64 = 0.1;

/// The lag compensator's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LagCompensationConfig {
    pub tick_hz: u32,
    /// `netcode.max_rewind_ms`: the oldest view time a shot is checked at.
    pub max_rewind_ms: u32,
    /// `netcode.view_time_slack_ticks`: the band's fixed part, in ticks.
    pub view_slack_ticks: f32,
    /// `netcode.view_time_deviation_k`: the band's multiple of the lag's mean deviation.
    pub view_deviation_k: f32,
}

impl Default for LagCompensationConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            max_rewind_ms: 250,
            view_slack_ticks: 1.0,
            view_deviation_k: 2.0,
        }
    }
}

/// What [`LagCompensator::observe`] made of a frame's view time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewCheck {
    /// Inside the band.
    Accepted,
    /// Outside the band (or after the newest state): moved into it. The claimed time is kept.
    Clamped { claimed: TickTime },
    /// Older than the rewind window, after any clamp: a shot from this frame is rejected.
    TooOld,
    /// The frame carried no view time: shots trace the live world.
    Missing,
}

/// One connection's view time for the tick being simulated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotView {
    /// The time to rewind to: the claimed view time, clamped if it was implausible. For `TooOld`
    /// and `Missing`, the tick before the one being simulated.
    pub view: TickTime,
    pub check: ViewCheck,
}

impl ShotView {
    /// Whether a shot from this frame is checked in a rewound view.
    pub fn rewinds(&self) -> bool {
        matches!(self.check, ViewCheck::Accepted | ViewCheck::Clamped { .. })
    }
}

/// Counts since the server started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LagCompensationStats {
    /// Frames observed with a view time.
    pub observed: u64,
    /// Frames whose view time was moved into the band.
    pub clamped: u64,
    /// Frames whose view time was past the rewind window.
    pub too_old: u64,
    /// Frames with no view time.
    pub missing: u64,
    /// Rewound views built.
    pub views: u64,
    /// Rewound views refused (no rewind history, or a time outside physics' window).
    pub view_failures: u64,
    /// Shots from a client traced in the live world because no rewound view was available.
    pub live_fallbacks: u64,
    /// Shots rejected as too old.
    pub rejected_too_old: u64,
}

#[derive(Clone, Copy, Debug)]
struct LagEstimate {
    mean: f64,
    dev: f64,
    samples: u32,
}

/// The server's lag compensation: one per server world, a resource the netcode server plugin
/// inserts. Gameplay asks it for a rewound view at a shooter's [`ShotView`].
#[derive(Debug)]
pub struct LagCompensator {
    config: LagCompensationConfig,
    estimates: BTreeMap<ConnectionId, LagEstimate>,
    stats: LagCompensationStats,
}

impl euc_ecs::Resource for LagCompensator {}

impl LagCompensator {
    pub fn new(config: LagCompensationConfig) -> Self {
        Self {
            config,
            estimates: BTreeMap::new(),
            stats: LagCompensationStats::default(),
        }
    }

    pub fn config(&self) -> &LagCompensationConfig {
        &self.config
    }

    /// `netcode.max_rewind_ms` in ticks, rounded down.
    pub fn max_rewind_ticks(&self) -> u32 {
        (u64::from(self.config.max_rewind_ms) * u64::from(self.config.tick_hz) / 1000) as u32
    }

    /// Checks one connection's view time for the frame taken for `tick` (`None` when the frame
    /// carried none) and returns the time its shots rewind to. Once a tick per connection, in
    /// the take; it updates the connection's lag estimate.
    pub fn observe(
        &mut self,
        conn: ConnectionId,
        tick: u64,
        claimed: Option<TickTime>,
    ) -> ShotView {
        let newest = TickTime::new(tick.saturating_sub(1), 0.0);
        let Some(claimed) = claimed else {
            self.stats.missing += 1;
            return ShotView {
                view: newest,
                check: ViewCheck::Missing,
            };
        };
        self.stats.observed += 1;
        let now = tick as f64;
        let lag = now - claimed.as_ticks_f64();
        let estimate = self.estimates.get(&conn).copied();
        let (mut low, mut high) = (1.0, f64::INFINITY);
        if let Some(e) = estimate.filter(|e| e.samples >= VIEW_WARMUP_SAMPLES) {
            let band = f64::from(self.config.view_deviation_k) * e.dev
                + f64::from(self.config.view_slack_ticks);
            low = (e.mean - band).max(1.0);
            high = (e.mean + band).max(low);
        }
        let kept = if lag.is_finite() {
            lag.clamp(low, high)
        } else {
            low
        };
        let clamped = kept != lag;
        if clamped {
            self.stats.clamped += 1;
        }
        // The estimate follows the clamped lag, so a lie moves it a band at a time at most.
        let next = match estimate {
            None => LagEstimate {
                mean: kept,
                dev: 0.0,
                samples: 1,
            },
            Some(e) => {
                let dev = e.dev + ((kept - e.mean).abs() - e.dev) * DEV_GAIN;
                LagEstimate {
                    mean: e.mean + (kept - e.mean) * MEAN_GAIN,
                    dev,
                    samples: e.samples.saturating_add(1),
                }
            }
        };
        self.estimates.insert(conn, next);
        if kept > f64::from(self.max_rewind_ticks()) {
            self.stats.too_old += 1;
            return ShotView {
                view: newest,
                check: ViewCheck::TooOld,
            };
        }
        ShotView {
            view: TickTime::from_ticks_f64(now - kept),
            check: if clamped {
                ViewCheck::Clamped { claimed }
            } else {
                ViewCheck::Accepted
            },
        }
    }

    /// Keeps the estimates of the connections `keep` names and drops the rest (those that left).
    pub fn retain(&mut self, mut keep: impl FnMut(ConnectionId) -> bool) {
        self.estimates.retain(|c, _| keep(*c));
    }

    /// A connection's lag estimate in ticks, `(average, mean deviation, samples)`.
    pub fn lag_estimate(&self, conn: ConnectionId) -> Option<(f64, f64, u32)> {
        self.estimates
            .get(&conn)
            .map(|e| (e.mean, e.dev, e.samples))
    }

    /// The hit-relevant colliders where they were at `view` (a server tick), and the rest of
    /// the world as it is, while the systems for `tick` run (before its physics step). Refuses a
    /// world without rewind history (`physics.rewind_ticks` 0) and a time outside its window or
    /// after `tick − 1`.
    pub fn view_at(
        &mut self,
        physics: &PhysicsWorld,
        tick: u64,
        view: TickTime,
    ) -> Result<RewoundView, NetcodeError> {
        let Some(rewind) = physics.rewind() else {
            self.stats.view_failures += 1;
            return Err(NetcodeError::NoRewind);
        };
        let back = tick.saturating_sub(1) as f64 - view.as_ticks_f64();
        let at = rewind.newest_tick() as f64 - back;
        let max_ticks = self.max_rewind_ticks();
        let out = || NetcodeError::OutsideRewindWindow {
            view_tick: view.tick,
            now: tick,
            max_ticks,
        };
        if !(back >= 0.0 && at >= rewind.oldest_tick() as f64) {
            self.stats.view_failures += 1;
            return Err(out());
        }
        match rewind.view_at(&physics.query(), TickTime::from_ticks_f64(at)) {
            Ok(v) => {
                self.stats.views += 1;
                Ok(v)
            }
            Err(_) => {
                self.stats.view_failures += 1;
                Err(out())
            }
        }
    }

    /// Counts a client's shot traced in the live world because no rewound view was available.
    pub fn note_live_fallback(&mut self) {
        self.stats.live_fallbacks += 1;
    }

    /// Counts a client's shot rejected as too old.
    pub fn note_rejected_too_old(&mut self) {
        self.stats.rejected_too_old += 1;
    }

    pub fn stats(&self) -> LagCompensationStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> ConnectionId {
        ConnectionId(1)
    }

    fn at(ticks: f64) -> Option<TickTime> {
        Some(TickTime::from_ticks_f64(ticks))
    }

    #[test]
    fn a_steady_lag_is_accepted_and_an_outlier_clamped() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        for tick in 1000..1100u64 {
            let v = lc.observe(conn(), tick, at(tick as f64 - 6.25));
            assert_eq!(v.check, ViewCheck::Accepted, "tick {tick}");
            assert!((v.view.as_ticks_f64() - (tick as f64 - 6.25)).abs() < 1e-3);
        }
        // Backtracking 8 ticks further: clamped to the band (deviation 0, slack 1 tick).
        let v = lc.observe(conn(), 1100, at(1100.0 - 14.25));
        assert!(matches!(v.check, ViewCheck::Clamped { .. }));
        let lag = 1100.0 - v.view.as_ticks_f64();
        assert!((lag - 7.25).abs() < 0.05, "lag {lag}");
        assert_eq!(lc.stats().clamped, 1);
        // A view after the newest state is moved back to it.
        let mut fresh = LagCompensator::new(LagCompensationConfig::default());
        let v = fresh.observe(conn(), 50, at(52.0));
        assert!(matches!(v.check, ViewCheck::Clamped { .. }));
        assert_eq!(v.view, TickTime::new(49, 0.0));
    }

    #[test]
    fn a_lag_past_the_window_is_too_old_and_none_is_missing() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        assert_eq!(lc.max_rewind_ticks(), 15);
        let v = lc.observe(conn(), 100, at(100.0 - 16.0));
        assert_eq!(v.check, ViewCheck::TooOld);
        assert!(!v.rewinds());
        assert_eq!(lc.observe(conn(), 101, None).check, ViewCheck::Missing);
        let s = lc.stats();
        assert_eq!((s.too_old, s.missing, s.observed), (1, 1, 1));
    }

    #[test]
    fn the_band_follows_a_real_change_of_lag() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        let mut tick = 0u64;
        for _ in 0..200 {
            tick += 1;
            lc.observe(conn(), tick + 100, at((tick + 100) as f64 - 5.0));
        }
        // The route gets 6 ticks longer: clamped at first, accepted within a few seconds.
        let mut first_accept = None;
        for i in 0..600 {
            tick += 1;
            let v = lc.observe(conn(), tick + 100, at((tick + 100) as f64 - 11.0));
            if v.check == ViewCheck::Accepted && first_accept.is_none() {
                first_accept = Some(i);
            }
        }
        let i = first_accept.expect("the band never reached the new lag");
        assert!(i > 0 && i < 180, "accepted after {i} frames");
    }
}
