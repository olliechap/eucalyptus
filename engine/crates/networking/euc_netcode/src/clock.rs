//! `ClockSync`: the client's clock controller (NETC-01).
//!
//! The client runs ahead of the server so each input arrives just before the server simulates its
//! tick. The server measures how early each input arrived (the arrival margin) against its own
//! jitter-buffer target and reports both in every snapshot for the client. `ClockSync` steers the
//! margin to the target by time dilation: it asks the kernel's `TickClock` for a tick period a few
//! percent shorter or longer, never for a jump. Only an error past [`RESYNC_ERROR_MS`] on three
//! reports in a row moves the predicted tick at once, and then only forward: a correction
//! backwards holds the predicted tick instead, so no tick is ever predicted twice.
//!
//! Tuning, as documented constants rather than settings (none is designer-facing):
//! - fresh margins pass a median of 3, which rejects a single late or early report, then an EWMA
//!   with α = 0.25, which smooths jitter;
//! - `error = target − filtered margin`, in ticks;
//! - `scale = 1 + clamp(GAIN · error, ±max_nudge)`, and exactly 1.0 inside ±0.25 ticks.
//!
//! A server whose kernel dropped ticks after a stall (past `kernel.max_catchup_ticks`) runs that
//! many ticks behind the timeline its clients predict on, so every lead grows by them at once.
//! Its reports carry the kernel's dropped-tick count (NETC-54), and a report whose count moved
//! holds the predicted tick for the ticks dropped at once, at most down to the lead target, in
//! place of the seconds of dilation the margins would take to notice and correct it.
//!
//! After a resync or the last tick of a hold, the margins still in flight measure inputs sent
//! before the correction. So the filter restarts, and until the server estimate has moved on by
//! one srtt (the corrected inputs' uplink plus the report's downlink) the scale is 1.0 and nothing
//! is decided. No further resync fires for 3 reports after that.
//!
//! Stability: the plant is an integrator (a scale of `1 + s` gains `s` ticks of lead per tick), and
//! the loop's delay is one round trip plus the filters, about 15 ticks at 150 ms. A proportional
//! gain `g` per tick gives a time constant of `1/g` ticks; with `g · delay` near 0.5 the loop
//! settles without ringing. `GAIN = 0.03` is about 0.45 at 150 ms and converges a 3-tick error in
//! under 2 s at a 0.05 bound. At 30 Hz the same round trip is half as many ticks, so the same gain
//! rings less, and the bound, a share of the time passing, closes an error of so many
//! milliseconds just as fast.
//!
//! The controller is pure arithmetic over the reports and transport stats it is given: no wall
//! clock and no randomness, so the same inputs give the same outputs.

use euc_kernel::TickClock;
use euc_transport::TransportStats;

use crate::{check_tick_rate, max_lead_ticks, NetcodeError, ServerTimingReport, MAX_WIRE_TICK};

/// An error past this many milliseconds, on three consecutive reports, moves the predicted tick
/// at once instead of dilating (module spec "Clock sync and time dilation", NC-D2).
pub const RESYNC_ERROR_MS: f64 = 250.0;

/// Dilation per tick of error (see the module docs for the stability argument).
const GAIN: f64 = 0.03;
/// Errors inside this many ticks leave the scale at exactly 1.0.
const DEAD_BAND_TICKS: f64 = 0.25;
/// The EWMA weight of each new median.
const ALPHA: f64 = 0.25;
/// Reports with no margin before the lead estimate takes over.
const STALE_REPORTS: u32 = 3;
/// Consecutive reports past [`RESYNC_ERROR_MS`] before a hard resync.
const RESYNC_DEBOUNCE: u32 = 3;
/// The reported target is clamped to the spec's adaptive range.
const MIN_TARGET_TICKS: f64 = 0.5;
const MAX_TARGET_TICKS: f64 = 3.0;
/// A margin at the wire's range is clamped, so it does not say how far off the clock is.
const WIRE_MARGIN_LIMIT: f32 = 64.0;

/// Clock sync's configuration. Nothing reads settings yet, so callers pass the resolved values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockSyncConfig {
    /// `netcode.tick_hz`: one of [`crate::TICK_RATES`].
    pub tick_hz: u32,
    /// `kernel.max_time_scale_nudge`. The kernel clamps again, so the effective bound is the
    /// smaller of the two.
    pub max_nudge: f64,
    /// `netcode.max_lead_ms`.
    pub max_lead_ms: u32,
}

impl Default for ClockSyncConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            max_nudge: euc_kernel::DEFAULT_MAX_TIME_SCALE_NUDGE,
            max_lead_ms: 300,
        }
    }
}

/// What the client does with one kernel tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredictedStep {
    /// Predict `tick`, exactly one after the previous tick.
    Step { tick: u64 },
    /// Drop the prediction history, request full owned state, then predict `tick`, which is
    /// later than every tick before it.
    Resync { tick: u64 },
    /// Predict nothing and send no input this kernel tick.
    Hold,
}

/// Whether [`ClockSync::on_server_report`] used a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportOutcome {
    Applied,
    /// Not newer than the newest report seen, or out of the wire's range.
    Ignored,
}

/// A correction waiting for the next [`ClockSync::advance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    None,
    Resync(u64),
    Hold(u64),
}

/// The client's clock controller: steers the predicted lead by time dilation and owns the
/// predicted tick. A `Resource` once the ECS systems arrive (NETC-03).
#[derive(Clone, Debug)]
pub struct ClockSync {
    config: ClockSyncConfig,
    tick_ms: f64,
    max_lead_ticks: u64,
    /// The last tick returned by `Step` or `Resync`.
    predicted: Option<u64>,
    pending: Pending,
    /// The server's fractional tick now, re-anchored by each report.
    server_estimate: f64,
    /// The scale the kernel ran with (after `apply`), and the one the controller wants.
    scale: f64,
    wanted: f64,
    srtt_ms: f64,
    target_ticks: f64,
    /// The last three fresh margins, newest last.
    margins: [f64; 3],
    margin_count: usize,
    filtered: Option<f64>,
    stale: u32,
    over: u32,
    /// After a correction: no decision before this server tick, and no resync for this many
    /// further reports.
    cooldown_reports: u32,
    cooldown_until_tick: u64,
    newest_report: Option<u64>,
    resyncs: u32,
    holds: u32,
    /// The server's dropped-tick count in the newest report (NETC-54).
    server_dropped: Option<u16>,
    /// Server ticks dropped since connect, and those taken out of the lead by a hold.
    server_ticks_dropped: u64,
    server_drop_holds: u64,
}

/// A finite, non-negative milliseconds value from the transport, or 0.
fn sane_ms(v: f32) -> f64 {
    if v.is_finite() && v > 0.0 {
        f64::from(v)
    } else {
        0.0
    }
}

impl ClockSync {
    /// Refuses a tick rate outside [`crate::TICK_RATES`]. A non-finite or negative nudge is 0, and one past
    /// the kernel's limit is clamped to it.
    pub fn new(config: ClockSyncConfig) -> Result<Self, NetcodeError> {
        check_tick_rate(config.tick_hz)?;
        let mut config = config;
        config.max_nudge = if config.max_nudge.is_finite() {
            config
                .max_nudge
                .clamp(0.0, euc_kernel::MAX_TIME_SCALE_NUDGE_LIMIT)
        } else {
            0.0
        };
        Ok(Self {
            tick_ms: 1000.0 / f64::from(config.tick_hz),
            max_lead_ticks: max_lead_ticks(config.max_lead_ms, config.tick_hz),
            config,
            predicted: None,
            pending: Pending::None,
            server_estimate: 0.0,
            scale: 1.0,
            wanted: 1.0,
            srtt_ms: 0.0,
            target_ticks: 1.0,
            margins: [0.0; 3],
            margin_count: 0,
            filtered: None,
            stale: 0,
            over: 0,
            cooldown_reports: 0,
            cooldown_until_tick: 0,
            newest_report: None,
            resyncs: 0,
            holds: 0,
            server_dropped: None,
            server_ticks_dropped: 0,
            server_drop_holds: 0,
        })
    }

    /// Takes one server report and the connection's current stats. A report not newer than the
    /// newest seen, or with ticks out of the wire's range, is ignored.
    pub fn on_server_report(
        &mut self,
        report: &ServerTimingReport,
        stats: &TransportStats,
    ) -> ReportOutcome {
        if report.server_tick >= MAX_WIRE_TICK
            || report.last_input_tick_applied > report.server_tick
            || self
                .newest_report
                .is_some_and(|newest| report.server_tick <= newest)
        {
            return ReportOutcome::Ignored;
        }
        self.newest_report = Some(report.server_tick);
        // Ticks the server dropped since the previous report (none at the first).
        let dropped = self
            .server_dropped
            .replace(report.server_ticks_dropped)
            .map_or(0, |prev| report.server_ticks_dropped.wrapping_sub(prev));
        self.server_ticks_dropped = self.server_ticks_dropped.saturating_add(u64::from(dropped));
        // A round trip from the handshake alone (TRAN-24) is not used until a data sample: an
        // upper bound after a resend sized a lead longer than the prediction history, and an
        // exact one starts predicting a full lead past the newest server state, which owned
        // entities entering prediction have not run. Without it the connect is as before
        // TRAN-24: from the server's tick, the lead then grown by the margins.
        self.srtt_ms = if stats.rtt_handshake_only {
            0.0
        } else {
            sane_ms(stats.srtt_ms)
        };
        let target = f64::from(report.input_buffer_target_ticks);
        self.target_ticks = if target.is_finite() {
            target.clamp(MIN_TARGET_TICKS, MAX_TARGET_TICKS)
        } else {
            1.0
        };
        // The report left the server one one-way trip ago.
        self.server_estimate = report.server_tick as f64 + self.srtt_ms / 2.0 / self.tick_ms;

        let Some(predicted) = self.predicted else {
            // Connect: jump to the server estimate plus the lead target, once.
            if self.pending == Pending::None {
                self.schedule_resync(None);
            }
            return ReportOutcome::Applied;
        };
        // The server dropped ticks (NETC-54): its timeline moved back by them, so the lead grew by
        // them. Take them back out at once, however the margins stand: those in flight measure
        // the old timeline.
        if dropped > 0 {
            self.absorb_server_drop(predicted, u64::from(dropped));
            return ReportOutcome::Applied;
        }
        // A correction waiting for `advance`, or margins still from inputs sent before the last
        // correction took effect: dilate nothing and decide nothing.
        if self.pending != Pending::None || report.server_tick < self.cooldown_until_tick {
            self.wanted = 1.0;
            return ReportOutcome::Applied;
        }
        self.cooldown_reports = self.cooldown_reports.saturating_sub(1);

        // The margin, unless it is missing for a while or clamped at the wire's range.
        let margin = report
            .input_buffer_occupancy_ticks
            .filter(|m| m.is_finite() && m.abs() < WIRE_MARGIN_LIMIT)
            .map(f64::from);
        match (report.input_buffer_occupancy_ticks, margin) {
            (Some(_), Some(m)) => {
                self.stale = 0;
                self.push_margin(m);
            }
            (Some(_), None) => {
                // Clamped: the lead estimate decides until a fresh margin arrives.
                self.stale = STALE_REPORTS;
            }
            (None, _) => self.stale = self.stale.saturating_add(1),
        }
        let fresh = self.stale < STALE_REPORTS && self.margin_count > 0;
        let error = if fresh {
            let median = self.median();
            let filtered = match self.filtered {
                Some(f) => f + ALPHA * (median - f),
                None => median,
            };
            self.filtered = Some(filtered);
            self.target_ticks - filtered
        } else {
            self.filtered = None;
            self.lead_target_ticks() - (predicted as f64 - self.server_estimate)
        };

        let lead = predicted as f64 - self.server_estimate;
        let headroom = self.max_lead_ticks as f64 - lead;
        let too_far_ahead = headroom < 0.0;
        if error.abs() * self.tick_ms > RESYNC_ERROR_MS || too_far_ahead {
            self.over = self.over.saturating_add(1);
        } else {
            self.over = 0;
        }
        let cooled = self.cooldown_reports == 0;
        if (self.over >= RESYNC_DEBOUNCE && cooled) || (too_far_ahead && cooled) {
            // Sized by the median margin when it is fresh, otherwise by the lead estimate.
            let mut correction = if fresh {
                self.target_ticks - self.median()
            } else {
                error
            };
            if too_far_ahead {
                // Never past `max_lead_ticks`: beyond it the correction is always a hold, at least
                // back to the bound, and as far as the lead estimate says when that is further
                // (after a server stall the margins in the ring predate the jump).
                correction = correction
                    .min(self.lead_target_ticks() - lead)
                    .min(headroom.floor());
            }
            self.schedule_resync(Some((predicted, correction)));
            return ReportOutcome::Applied;
        }

        self.wanted = if error.abs() < DEAD_BAND_TICKS {
            1.0
        } else {
            1.0 + (GAIN * error).clamp(-self.config.max_nudge, self.config.max_nudge)
        };
        // Within a tick of the bound the lead may shrink but never grow, so dilation alone never
        // carries it past: inputs then arrive late, which is the honest state for an RTT the mode
        // does not support.
        if headroom <= 1.0 {
            self.wanted = self.wanted.min(1.0);
        }
        ReportOutcome::Applied
    }

    /// Once per client kernel tick: the tick to predict, a forward resync, or a hold.
    pub fn advance(&mut self) -> PredictedStep {
        if self.newest_report.is_none() {
            return PredictedStep::Hold;
        }
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        // One client tick at this scale is 1/scale of a server tick.
        self.server_estimate += 1.0 / scale;
        match self.pending {
            Pending::Resync(tick) => {
                self.pending = Pending::None;
                self.predicted = Some(tick);
                self.start_cooldown();
                PredictedStep::Resync { tick }
            }
            Pending::Hold(left) => {
                if left > 1 {
                    self.pending = Pending::Hold(left - 1);
                } else {
                    self.pending = Pending::None;
                    self.start_cooldown();
                }
                self.holds = self.holds.saturating_add(1);
                PredictedStep::Hold
            }
            Pending::None => {
                let tick = self
                    .predicted
                    .and_then(|t| t.checked_add(1))
                    .filter(|t| *t < MAX_WIRE_TICK);
                match tick {
                    Some(tick) => {
                        self.predicted = Some(tick);
                        PredictedStep::Step { tick }
                    }
                    // The timeline is exhausted (2^53 ticks); hold rather than wrap.
                    None => PredictedStep::Hold,
                }
            }
        }
    }

    /// Nudges the clock's time scale, then keeps the scale the clock took, so
    /// [`Self::time_dilation`] reports what the kernel runs. Returns that scale.
    pub fn apply(&mut self, clock: &mut TickClock) -> f64 {
        clock.nudge_time_scale(self.wanted_scale());
        self.took_scale(clock.time_scale())
    }

    /// The time scale the controller wants: 1.0 while holding. In a kernel frame the client
    /// plugin asks for it with `PhaseContext::request_time_scale_nudge` (NETC-13), and
    /// [`Self::took_scale`] records what the clock ran with.
    pub fn wanted_scale(&self) -> f64 {
        if matches!(self.pending, Pending::Hold(_)) {
            1.0
        } else {
            self.wanted
        }
    }

    /// Records the scale the kernel's clock runs with (after its clamp), for `advance` and
    /// [`Self::time_dilation`]. Returns it, or 1.0 for a non-finite value.
    pub fn took_scale(&mut self, scale: f64) -> f64 {
        self.scale = if scale.is_finite() { scale } else { 1.0 };
        self.scale
    }

    /// Whether a server report has arrived. Before it, `advance` holds.
    pub fn is_synced(&self) -> bool {
        self.predicted.is_some()
    }

    /// The last tick predicted (0 before the first).
    pub fn predicted_tick(&self) -> u64 {
        self.predicted.unwrap_or(0)
    }

    /// The server's fractional tick now, as the client estimates it.
    pub fn server_tick_estimate(&self) -> f64 {
        self.server_estimate
    }

    /// How far the predicted tick is ahead of the server estimate.
    pub fn lead_ms(&self) -> f32 {
        ((self.predicted_tick() as f64 - self.server_estimate) * self.tick_ms) as f32
    }

    /// `srtt/2 + target`, at most `netcode.max_lead_ms`. The server's adaptive target carries the
    /// jitter margin, so there is no rttvar term.
    pub fn lead_target_ms(&self) -> f32 {
        (self.lead_target_ticks() * self.tick_ms) as f32
    }

    /// The scale the kernel last ran with: finite, within `1 ± max_nudge`.
    pub fn time_dilation(&self) -> f32 {
        self.scale as f32
    }

    /// Hard resyncs after the first (connect) one.
    pub fn resyncs(&self) -> u32 {
        self.resyncs
    }

    /// Kernel ticks held to correct a lead that was too long.
    pub fn holds(&self) -> u32 {
        self.holds
    }

    /// Server ticks dropped since connect, as the reports counted them (NETC-54).
    pub fn server_ticks_dropped(&self) -> u64 {
        self.server_ticks_dropped
    }

    /// Kernel ticks held to take the server's dropped ticks out of the lead (NETC-54). Counted in
    /// [`Self::holds`] too, but not in [`Self::resyncs`].
    pub fn server_drop_holds(&self) -> u64 {
        self.server_drop_holds
    }

    /// Moves the predicted timeline back by `dropped` ticks, the server's drop: a hold, or a
    /// pending one lengthened, or a pending resync brought back (a hold if it would no longer
    /// move forward). Never further than the lead target, since a client whose own frames
    /// stalled with the server's dropped its own ticks as well.
    fn absorb_server_drop(&mut self, predicted: u64, dropped: u64) {
        let lead = predicted as f64 - self.server_estimate;
        let over = (lead - self.lead_target_ticks()).floor();
        let over = if over.is_finite() && over > 0.0 {
            over.min(MAX_WIRE_TICK as f64) as u64
        } else {
            0
        };
        let back = dropped.min(over);
        self.wanted = 1.0;
        if back == 0 {
            return;
        }
        self.server_drop_holds = self.server_drop_holds.saturating_add(back);
        self.pending = match self.pending {
            Pending::None => Pending::Hold(back),
            Pending::Hold(left) => Pending::Hold(left.saturating_add(back)),
            Pending::Resync(tick) => {
                let shifted = tick.saturating_sub(back);
                if shifted > predicted {
                    Pending::Resync(shifted)
                } else {
                    Pending::Hold(predicted + 1 - shifted)
                }
            }
        };
    }

    fn lead_target_ticks(&self) -> f64 {
        let ticks = self.srtt_ms / 2.0 / self.tick_ms + self.target_ticks;
        ticks.min(self.max_lead_ticks as f64)
    }

    fn push_margin(&mut self, margin: f64) {
        self.margins.rotate_left(1);
        self.margins[2] = margin;
        self.margin_count = (self.margin_count + 1).min(3);
    }

    fn median(&self) -> f64 {
        let recent = &self.margins[3 - self.margin_count..];
        match *recent {
            [a] => a,
            [a, b] => (a + b) / 2.0,
            [a, b, c] => a.max(b).min(a.min(b).max(c)),
            _ => 0.0,
        }
    }

    /// Moves the predicted tick by `correction` ticks from `from` (forward: a resync; back: a
    /// hold), or to the server estimate plus the lead target at connect. Resets the filter and
    /// starts the cool-down.
    fn schedule_resync(&mut self, from: Option<(u64, f64)>) {
        match from {
            None => {
                let tick = (self.server_estimate + self.lead_target_ticks()).ceil();
                let tick = if tick.is_finite() && tick >= 0.0 {
                    (tick as u64).min(MAX_WIRE_TICK - 1)
                } else {
                    0
                };
                self.pending = Pending::Resync(tick);
            }
            Some((predicted, correction)) => {
                let ticks = correction.round();
                if ticks >= 1.0 {
                    let tick = predicted
                        .saturating_add(ticks.min(MAX_WIRE_TICK as f64) as u64)
                        .min(MAX_WIRE_TICK - 1)
                        .max(predicted.saturating_add(1));
                    self.pending = Pending::Resync(tick);
                    self.resyncs = self.resyncs.saturating_add(1);
                } else if ticks <= -1.0 {
                    self.pending = Pending::Hold((-ticks).min(MAX_WIRE_TICK as f64) as u64);
                    self.resyncs = self.resyncs.saturating_add(1);
                }
            }
        }
        self.wanted = 1.0;
    }

    /// Called when a correction takes effect: margins measured before the server sees inputs
    /// from the corrected timeline are stale, so the filter restarts, nothing is decided for one
    /// srtt of server ticks, and no resync fires for three reports after that.
    fn start_cooldown(&mut self) {
        self.margin_count = 0;
        self.filtered = None;
        self.over = 0;
        self.stale = 0;
        self.wanted = 1.0;
        self.cooldown_reports = 3;
        let until = (self.server_estimate + self.srtt_ms / self.tick_ms).ceil();
        self.cooldown_until_tick = if until.is_finite() && until > 0.0 {
            (until as u64).min(MAX_WIRE_TICK)
        } else {
            0
        };
    }
}
