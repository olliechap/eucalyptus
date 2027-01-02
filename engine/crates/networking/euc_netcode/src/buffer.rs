//! The server's per-client input jitter buffer (NETC-02).
//!
//! Pure: the caller passes each message's bytes with the server's fractional tick at the
//! datagram's receive time, takes one tick each server tick, and asks for the timing report it
//! puts in that client's snapshot. Nothing here reads a clock or draws a random number, so the
//! same arrivals give the same frames, reports and counts.
//!
//! - **Window.** A frame is kept when `last_taken < tick ≤ min(server_tick + max_lead_ticks,
//!   last_taken + ring_len)`. Above it: dropped and counted (the speed-hack signal). At or below
//!   `last_taken`: a tick that was synthesised is counted `late` once (a 64-tick bitmask
//!   remembers which), and anything else is a duplicate. A tick already buffered is a duplicate;
//!   the first copy wins. Late input is never applied.
//! - **Hostile input.** A client-set `SYNTHESIZED` flag is cleared and counted, and so is a
//!   client-set `BOT` flag (BEH-10: only the server's own seats make bot frames); at most
//!   [`MAX_MESSAGES_PER_TICK`] messages a tick are decoded, the rest counted as flooded;
//!   malformed messages are counted and change nothing else.
//! - **Decoding stops early.** Messages are newest first, so `receive` decodes only down to the
//!   oldest tick a frame can still change: the first hole above the last taken tick (one past the
//!   contiguous high-water mark) or the oldest synthesised tick not yet counted late. Older
//!   copies, which the buffer already holds, are not decoded. A malformed part read changes
//!   nothing but the malformed count.
//! - **Margin.** The newest in-window frame's tick minus the arrival tick, unrounded. A message
//!   with no frame in the window gives no sample.
//! - **Target.** RFC 3550 jitter over consecutive margins, `J += (|mᵢ − mᵢ₋₁| − J)/16`, and
//!   `target = clamp(0.5 + 2·J + late_bump, 0.5, 3)`. It rises at once and falls by at most 1/8
//!   tick per second. Each late tick adds 0.25 to the bump (at most 2.5), which halves every
//!   10 s. It starts at `netcode.input_buffer_target_ticks`.
//! - **Synthesis.** A missing tick repeats the last real frame: buttons and view held, edges
//!   cleared, aim assist zeroed, the axes ×0.75 for each synthesised tick in a row (one `f32`
//!   multiply per tick, never `powf`), the `SYNTHESIZED` flag set, and the frame quantised to what
//!   the wire carries.
//! - **Late claims** (NETC-25 PR 2). A frame counted late is never applied, but its hit claims
//!   are kept: the first decoded copy that carries claims for a synthesised tick hands them
//!   over, once per tick, through [`ServerInputBuffer::drain_late_claims`], for gameplay to match
//!   to the shot the server already fired, for its verdict only.

use euc_input::{AimAssistDelta, InputFrame, InputFrameFlags, InputSchema};
use euc_kernel::TickTime;

use crate::claim::FrameClaims;
use crate::input::{read_message, FrameExtra, Visit};
use crate::{check_tick_rate, max_lead_ticks, NetcodeError, ServerTimingReport, MAX_WIRE_TICK};

/// Messages decoded per client per server tick. A client sends one a tick, or a few after a
/// stall; the rest are counted as flooded and never decoded.
pub const MAX_MESSAGES_PER_TICK: u32 = 4;

/// The target's range (module spec: adaptive 0.5 to 3 ticks).
const MIN_TARGET_TICKS: f64 = 0.5;
pub(crate) const MAX_TARGET_TICKS: f64 = 3.0;
/// RFC 3550's jitter gain.
const JITTER_GAIN: f64 = 1.0 / 16.0;
/// Ticks of buffer per tick of jitter: under Normal jitter, 2·J is about 2.26σ.
const JITTER_FACTOR: f64 = 2.0;
/// Added to the target for each late tick, and the bump's cap.
const LATE_BUMP_TICKS: f64 = 0.25;
const MAX_LATE_BUMP_TICKS: f64 = 2.5;
/// The bump halves this often: every 600th tick at 60 Hz.
const LATE_BUMP_HALF_LIFE_S: u64 = 10;
/// The target falls by at most this many ticks a second: 1/480 tick per tick at 60 Hz.
const TARGET_FALL_PER_S: f64 = 1.0 / 8.0;
/// A synthesised frame's axes decay by this for each 60th of a second synthesised in a row, so that a
/// player whose input is lost coasts as far at every rate.
const AXIS_DECAY: f32 = 0.75;
/// Ticks below the last taken one whose fate (synthesised, late counted) is remembered.
const HISTORY_BITS: u64 = 64;
/// `Flooded` trace events kept per take, at most; the flooded count itself is exact.
pub const MAX_FLOODED_TRACE_PER_TICK: u32 = 16;

/// The buffer's configuration. Nothing reads settings yet, so callers pass the resolved values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputBufferConfig {
    /// `netcode.tick_hz`: one of [`crate::TICK_RATES`].
    pub tick_hz: u32,
    /// `netcode.max_lead_ms`.
    pub max_lead_ms: u32,
    /// `netcode.input_buffer_target_ticks`: the starting target, not a floor.
    pub initial_target_ticks: f32,
}

impl Default for InputBufferConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            max_lead_ms: 300,
            initial_target_ticks: 1.0,
        }
    }
}

/// The frame applied for one tick.
#[derive(Clone, Debug, PartialEq)]
pub enum TakenInput {
    /// The client's own frame.
    Real(InputFrame),
    /// Made up by the server; its `SYNTHESIZED` flag is set.
    Synthesized(InputFrame),
}

impl TakenInput {
    pub fn frame(&self) -> &InputFrame {
        match self {
            TakenInput::Real(frame) | TakenInput::Synthesized(frame) => frame,
        }
    }
}

/// One input arrival at the server, in a soak's trace (NETC-25): what the transport delivered,
/// in order, so lost datagrams show as gaps in `newest` and late frames name their place. Each
/// carries `received_us`, the datagram's receive time on the endpoint's clock (its IO's
/// timestamp), as [`ServerInputBuffer::set_trace_received_us`] last gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputTraceEvent {
    /// An accepted message: its newest frame's tick, the server's fractional tick when it
    /// arrived, and the frames first kept from it.
    Message {
        newest: u64,
        arrival_tick: f64,
        kept: u32,
        received_us: u64,
    },
    /// A message discarded by the per-tick message cap; at most
    /// [`MAX_FLOODED_TRACE_PER_TICK`] a take.
    Flooded { arrival_tick: f64, received_us: u64 },
    /// A frame for a tick already run on a synthesised frame, counted late: its place in its
    /// message (0 = newest) and whether it carried claims.
    Late {
        tick: u64,
        index: u8,
        claims: bool,
        arrival_tick: f64,
        received_us: u64,
    },
}

/// A late frame's hit claims (NETC-25 PR 2), with the synthesised tick they were sent with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LateClaims {
    pub tick: u64,
    pub claims: FrameClaims,
    /// A later copy for a tick whose late claims were already handed over, carrying different
    /// claims: each is a duplicate and gets no verdict. A copy with the same claims is the
    /// transport's redundancy and is not handed over again.
    pub repeat: bool,
}

/// What [`ServerInputBuffer::receive`] did with a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveOutcome {
    /// Decoded; `kept` frames were new and inside the window.
    Accepted { kept: usize },
    /// Refused by the codec; nothing changed but the count.
    Malformed,
    /// Past [`MAX_MESSAGES_PER_TICK`] this tick; not decoded.
    Flooded,
}

/// Counts for anti-cheat and diagnostics. Each only grows, except the current streak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputBufferStats {
    /// Ticks applied with the client's frame.
    pub real: u64,
    /// Ticks applied with a synthesised frame.
    pub synthesized: u64,
    /// Synthesised ticks in a row up to the last take.
    pub synthesized_streak: u32,
    pub longest_synthesized_streak: u32,
    /// Synthesised ticks whose real frame arrived afterwards, each counted once.
    pub late: u64,
    /// Frames above the window.
    pub dropped_out_of_window: u64,
    /// Repeats of frames already buffered or already past.
    pub duplicates: u64,
    /// Messages the codec refused.
    pub malformed: u64,
    /// Received frames with the `SYNTHESIZED` flag set by the client.
    pub forged_flags: u64,
    /// Received frames with the `BOT` flag set by the client, cleared (BEH-10). An engine tool
    /// on a client may set it in good faith, so anti-cheat reports it as `Info` only.
    pub bot_flags: u64,
    /// Messages past [`MAX_MESSAGES_PER_TICK`] in a tick.
    pub flooded: u64,
    /// Timing reports whose margin was at least [`crate::RESYNC_ERROR_MS`] off the target: a
    /// client's `ClockSync` resyncs after three in a row (on its filtered margin, so this is the
    /// server's view of the risk, not a count of resyncs), and anti-cheat restarts its warm-up
    /// when this grows (ACHT-04).
    pub resync_reports: u64,
    /// Frames first kept from a message whose newest frame is newer (NETC-25, reported). Not a
    /// loss measure: a client send that carries two new ticks counts its older one here too, so
    /// it grows at 0% loss (8,924 in a 10-minute loopback run).
    pub recovered: u64,
    /// Tap presses (NETC-33) made on ticks the server ran synthesised and applied once real
    /// input returned.
    pub recovered_taps: u64,
    /// Tap presses a client's counts claimed beyond what its synthesised run could hold (at
    /// most one press every two ticks): refused, and for anti-cheat a sign of a forged count.
    pub tap_overflow: u64,
}

/// How long a recovered tap press waits for its button to be up before it is dropped (NETC-33):
/// 16 ticks at 60 Hz.
const TAP_PENDING_MS: u32 = 267;

/// One client's input jitter buffer on the server.
#[derive(Clone, Debug)]
pub struct ServerInputBuffer {
    schema: InputSchema,
    tick_hz: u32,
    max_lead_ticks: u64,
    /// Frames by `tick % len`; a slot is valid only for the tick its frame carries.
    ring: Vec<Option<InputFrame>>,
    /// Each slot's view lag (in 1/16 ticks), beside its frame.
    views: Vec<Option<u16>>,
    claims: Vec<FrameClaims>,
    /// Each slot's arrival margin in ticks: its tick less the server's tick when its first copy
    /// arrived (NETC-25, reported).
    margins: Vec<Option<f32>>,
    /// The arrival margin of the frame the last take returned; `None` for a synthesised one.
    taken_margin: Option<f32>,
    /// Each slot's first kept copy's place in its message, 0 for the message's newest frame.
    first_index: Vec<u8>,
    /// The place in its message of the frame the last take returned; `None` when synthesised.
    taken_first_index: Option<u8>,
    /// What arrived since the last take, for a soak's grading (NETC-25); recorded only while
    /// [`ServerInputBuffer::set_trace`] is on.
    trace: Option<Vec<InputTraceEvent>>,
    /// The receive time the next trace events carry, and the `Flooded` events this take.
    trace_received_us: u64,
    trace_flooded: u32,
    /// The claims of the frame the last take returned (none for a synthesised frame).
    taken_claims: FrameClaims,
    /// The view lag of the frame the last take returned: a real frame's own, or for a
    /// synthesised one the last real frame's.
    taken_view: Option<u16>,
    last_taken: Option<u64>,
    /// Bit `d` is the tick `last_taken − d`: synthesised, and late already counted.
    synthesized_bits: u64,
    late_bits: u64,
    /// Bit `d`: the late claims of tick `last_taken − d` were handed over.
    late_claim_bits: u64,
    /// Late claims since the last drain, at most one entry per tick of the history; allocated
    /// once, at that cap.
    late_claims: Vec<LateClaims>,
    /// The claims handed over for each tick of the history, by `tick % HISTORY_BITS`.
    late_handed: Vec<FrameClaims>,
    last_real: Option<InputFrame>,
    last_synthesized: Option<InputFrame>,
    last_real_tick: u64,
    jitter: f64,
    previous_margin: Option<f64>,
    report_margin: Option<f64>,
    late_bump: f64,
    target: f64,
    takes: u64,
    messages_this_tick: u32,
    stats: InputBufferStats,
    /// Recovered tap presses still to apply, per button, and the ticks they have waited
    /// (NETC-33).
    tap_pending: [u8; 64],
    tap_waited: u8,
    /// The buttons of the frame the last take handed out, and those of them a recovered tap
    /// put down.
    given_buttons: u64,
    given_taps: u64,
}

impl ServerInputBuffer {
    /// Refuses a tick rate outside [`crate::TICK_RATES`]. The ring holds `max_lead_ticks + 1` slots, rounded
    /// up to a power of two (32 at 300 ms and 60 Hz). A non-finite starting target is 1.0.
    pub fn new(config: InputBufferConfig, schema: &InputSchema) -> Result<Self, NetcodeError> {
        check_tick_rate(config.tick_hz)?;
        let max_lead_ticks = max_lead_ticks(config.max_lead_ms, config.tick_hz);
        let ring_len = (max_lead_ticks.min(1 << 16) as usize + 1).next_power_of_two();
        let initial = f64::from(config.initial_target_ticks);
        let target = if initial.is_finite() {
            initial.clamp(MIN_TARGET_TICKS, MAX_TARGET_TICKS)
        } else {
            1.0
        };
        Ok(Self {
            schema: schema.clone(),
            tick_hz: config.tick_hz,
            max_lead_ticks,
            ring: vec![None; ring_len],
            views: vec![None; ring_len],
            claims: vec![FrameClaims::default(); ring_len],
            margins: vec![None; ring_len],
            taken_margin: None,
            first_index: vec![0; ring_len],
            taken_first_index: None,
            trace: None,
            trace_received_us: 0,
            trace_flooded: 0,
            taken_claims: FrameClaims::default(),
            taken_view: None,
            last_taken: None,
            synthesized_bits: 0,
            late_bits: 0,
            late_claim_bits: 0,
            late_claims: Vec::with_capacity(HISTORY_BITS as usize),
            late_handed: vec![FrameClaims::default(); HISTORY_BITS as usize],
            last_real: None,
            last_synthesized: None,
            last_real_tick: 0,
            jitter: 0.0,
            previous_margin: None,
            report_margin: None,
            late_bump: 0.0,
            target,
            takes: 0,
            messages_this_tick: 0,
            stats: InputBufferStats::default(),
            tap_pending: [0; 64],
            tap_waited: 0,
            given_buttons: 0,
            given_taps: 0,
        })
    }

    fn slot(&self, tick: u64) -> usize {
        (tick % self.ring.len() as u64) as usize
    }

    /// The ticks a frame may be kept for, inclusive: from the one after the last taken (or
    /// `server_tick` before the first take) to the lead bound, capped by the ring and the wire.
    fn window(&self, server_tick: u64) -> (u64, u64) {
        let low = self
            .last_taken
            .map_or(server_tick, |taken| taken.saturating_add(1));
        let high = server_tick
            .saturating_add(self.max_lead_ticks)
            .min(low.saturating_add(self.ring.len() as u64 - 1))
            .min(MAX_WIRE_TICK - 1);
        (low, high)
    }

    /// One input message. `arrival_tick` is the server's fractional tick at the datagram's
    /// receive time; `server_tick` is the tick about to run.
    pub fn receive(&mut self, bytes: &[u8], arrival_tick: f64, server_tick: u64) -> ReceiveOutcome {
        if self.messages_this_tick >= MAX_MESSAGES_PER_TICK {
            self.stats.flooded += 1;
            if let Some(trace) = &mut self.trace
                && self.trace_flooded < MAX_FLOODED_TRACE_PER_TICK
            {
                self.trace_flooded += 1;
                trace.push(InputTraceEvent::Flooded {
                    arrival_tick,
                    received_us: self.trace_received_us,
                });
            }
            return ReceiveOutcome::Flooded;
        }
        self.messages_this_tick += 1;
        let (low, high) = self.window(server_tick);
        let lowest_useful = self.lowest_useful(low, high);
        // Decode newest first up to the oldest useful tick, then apply only if the part read
        // was well formed: a malformed message changes nothing but its count.
        let mut frames: Vec<(InputFrame, FrameExtra)> = Vec::new();
        let read = read_message(bytes, &self.schema, |frame, extra| {
            frames.push((frame.clone(), *extra));
            if frame.tick <= lowest_useful {
                Visit::Stop
            } else {
                Visit::Continue
            }
        });
        if read.is_err() {
            self.stats.malformed += 1;
            return ReceiveOutcome::Malformed;
        }
        let mut kept = 0;
        let mut newest_in_window = None;
        // Newest first: the message's own tick.
        let newest_sent = frames.first().map(|(f, _)| f.tick);
        for (index, (mut frame, extra)) in frames.into_iter().enumerate() {
            let index = u8::try_from(index).unwrap_or(u8::MAX);
            if frame.flags.contains(InputFrameFlags::SYNTHESIZED) {
                frame.flags.0 &= !InputFrameFlags::SYNTHESIZED;
                self.stats.forged_flags += 1;
            }
            if frame.flags.contains(InputFrameFlags::BOT) {
                frame.flags.0 &= !InputFrameFlags::BOT;
                self.stats.bot_flags += 1;
            }
            let tick = frame.tick;
            if tick > high {
                self.stats.dropped_out_of_window += 1;
            } else if tick < low {
                let received_us = self.trace_received_us;
                if !extra.claims.is_empty() {
                    self.keep_late_claims(tick, &extra.claims);
                }
                if self.past(tick)
                    && let Some(trace) = &mut self.trace
                {
                    trace.push(InputTraceEvent::Late {
                        tick,
                        index,
                        claims: !extra.claims.is_empty(),
                        arrival_tick,
                        received_us,
                    });
                }
            } else {
                newest_in_window = Some(newest_in_window.map_or(tick, |n: u64| n.max(tick)));
                let slot = self.slot(tick);
                if self.ring[slot].as_ref().is_some_and(|f| f.tick == tick) {
                    self.stats.duplicates += 1;
                    // A copy that arrived out of order with its claims, after one that had
                    // dropped them (a frame past the newest three of its message): keep them.
                    if self.claims[slot].is_empty() {
                        self.claims[slot] = extra.claims;
                    }
                } else {
                    self.ring[slot] = Some(frame);
                    self.views[slot] = extra.view_lag;
                    self.claims[slot] = extra.claims;
                    let margin = tick as f64 - arrival_tick;
                    self.margins[slot] = margin.is_finite().then_some(margin as f32);
                    self.first_index[slot] = index;
                    if newest_sent.is_some_and(|n| tick < n) {
                        self.stats.recovered += 1;
                    }
                    kept += 1;
                }
            }
        }
        if let Some(tick) = newest_in_window {
            let margin = tick as f64 - arrival_tick;
            if margin.is_finite() {
                if let Some(previous) = self.previous_margin {
                    self.jitter += ((margin - previous).abs() - self.jitter) * JITTER_GAIN;
                }
                self.previous_margin = Some(margin);
                self.report_margin = Some(margin);
            }
        }
        if let (Some(trace), Some(newest)) = (&mut self.trace, newest_sent) {
            trace.push(InputTraceEvent::Message {
                newest,
                arrival_tick,
                kept: u32::try_from(kept).unwrap_or(u32::MAX),
                received_us: self.trace_received_us,
            });
        }
        ReceiveOutcome::Accepted { kept }
    }

    /// The oldest tick a frame can still change anything for: the first hole above the last
    /// taken tick (one past the contiguous high-water mark), or the oldest synthesised tick whose
    /// late frame has not been counted, whichever is older. Decoding stops after it.
    fn lowest_useful(&self, low: u64, high: u64) -> u64 {
        let mut hole = low;
        while hole <= high
            && self.ring[self.slot(hole)]
                .as_ref()
                .is_some_and(|f| f.tick == hole)
        {
            hole += 1;
        }
        let uncounted = self.synthesized_bits & !self.late_bits;
        match self.last_taken {
            Some(taken) if uncounted != 0 => {
                let back = u64::from(63 - uncounted.leading_zeros());
                hole.min(taken.saturating_sub(back))
            }
            _ => hole,
        }
    }

    /// A frame at or below the last taken tick: late once if that tick was synthesised,
    /// otherwise a duplicate. True when it was counted late.
    fn past(&mut self, tick: u64) -> bool {
        let Some(taken) = self.last_taken else {
            self.stats.duplicates += 1;
            return false;
        };
        let back = taken - tick;
        if back < HISTORY_BITS {
            let bit = 1u64 << back;
            if self.synthesized_bits & bit != 0 && self.late_bits & bit == 0 {
                self.late_bits |= bit;
                self.stats.late += 1;
                self.late_bump = (self.late_bump + LATE_BUMP_TICKS).min(MAX_LATE_BUMP_TICKS);
                return true;
            }
        }
        self.stats.duplicates += 1;
        false
    }

    /// A late copy's claims for `tick` (below the window): kept if the tick was synthesised and
    /// no copy has handed its claims over yet. A copy for a tick taken with the client's own
    /// frame keeps nothing: its claims were judged on time.
    fn keep_late_claims(&mut self, tick: u64, claims: &FrameClaims) {
        let Some(taken) = self.last_taken else {
            return;
        };
        let back = taken - tick;
        if back >= HISTORY_BITS {
            return;
        }
        let bit = 1u64 << back;
        if self.synthesized_bits & bit == 0 {
            return;
        }
        let at = (tick % HISTORY_BITS) as usize;
        let repeat = self.late_claim_bits & bit != 0;
        if repeat && self.late_handed[at] == *claims {
            return;
        }
        if !repeat {
            self.late_claim_bits |= bit;
            self.late_handed[at] = *claims;
        }
        // Bounded between drains; a client sending more differing copies than this in one take
        // loses the rest, which only it could have sent.
        if self.late_claims.len() < HISTORY_BITS as usize {
            self.late_claims.push(LateClaims {
                tick,
                claims: *claims,
                repeat,
            });
        }
    }

    /// Moves the late claims kept since the last drain into `out`, in arrival order
    /// (NETC-25 PR 2).
    pub fn drain_late_claims(&mut self, out: &mut Vec<LateClaims>) {
        out.append(&mut self.late_claims);
    }

    /// Once per server tick, with consecutive ticks after the first. The client's frame if it
    /// is here, else a synthesised one.
    pub fn take(&mut self, tick: u64) -> Result<TakenInput, NetcodeError> {
        if let Some(taken) = self.last_taken {
            let expected = taken.saturating_add(1);
            if tick != expected || taken == u64::MAX {
                return Err(NetcodeError::NonConsecutiveTake {
                    expected,
                    got: tick,
                });
            }
            self.synthesized_bits <<= 1;
            self.late_bits <<= 1;
            self.late_claim_bits <<= 1;
        }
        self.last_taken = Some(tick);
        self.messages_this_tick = 0;
        self.trace_flooded = 0;
        let slot = self.slot(tick);
        let held = self.ring[slot].take();
        let taken = match held {
            Some(frame) if frame.tick == tick => {
                self.taken_view = self.views[slot];
                self.taken_claims = self.claims[slot];
                self.taken_margin = self.margins[slot];
                self.taken_first_index = Some(self.first_index[slot]);
                self.stats.real += 1;
                let run = self.stats.synthesized_streak;
                self.stats.synthesized_streak = 0;
                self.last_real_tick = tick;
                if run > 0 {
                    self.recover_taps(&frame, run);
                }
                // Reuses the kept copy's vectors.
                match &mut self.last_real {
                    Some(kept) => kept.clone_from(&frame),
                    None => self.last_real = Some(frame.clone()),
                }
                self.last_synthesized = None;
                let mut frame = frame;
                self.apply_taps(&mut frame);
                self.given_buttons = frame.buttons;
                TakenInput::Real(frame)
            }
            _ => {
                self.taken_claims = FrameClaims::default();
                self.taken_margin = None;
                self.taken_first_index = None;
                let frame = self.synthesize(tick);
                self.synthesized_bits |= 1;
                self.stats.synthesized += 1;
                self.stats.synthesized_streak = self.stats.synthesized_streak.saturating_add(1);
                self.stats.longest_synthesized_streak = self
                    .stats
                    .longest_synthesized_streak
                    .max(self.stats.synthesized_streak);
                self.last_synthesized = Some(frame.clone());
                self.given_buttons = frame.buttons;
                self.given_taps = 0;
                TakenInput::Synthesized(frame)
            }
        };
        self.takes += 1;
        if self
            .takes
            .is_multiple_of(LATE_BUMP_HALF_LIFE_S * u64::from(self.tick_hz))
        {
            self.late_bump *= 0.5;
        }
        let raw = (MIN_TARGET_TICKS + JITTER_FACTOR * self.jitter + self.late_bump)
            .clamp(MIN_TARGET_TICKS, MAX_TARGET_TICKS);
        self.target = if raw >= self.target {
            raw
        } else {
            (self.target - TARGET_FALL_PER_S / f64::from(self.tick_hz)).max(raw)
        };
        Ok(taken)
    }

    /// On the first real frame after `run` synthesised ticks: the tap presses its counts say
    /// were made in the run (NETC-33). Each tap button's count less the last real frame's, mod
    /// 16, less this frame's own press (down here, up in the last real frame, which the
    /// synthesised ticks repeated), at most one press every two ticks of the run; more is
    /// counted in `tap_overflow`.
    fn recover_taps(&mut self, frame: &InputFrame, run: u32) {
        let taps = self.schema.tap_mask();
        let Some(last) = self.last_real.as_ref().filter(|_| taps != 0) else {
            return;
        };
        let cap = run.div_ceil(2).min(15) as u8;
        for button in 0..64u8 {
            let (Some(now), Some(before)) =
                (frame.tap_count(button, taps), last.tap_count(button, taps))
            else {
                continue;
            };
            let pressed = now.wrapping_sub(before) & 0xf;
            let own = u8::from(frame.button(button) && !last.button(button));
            let missed = pressed.saturating_sub(own);
            if missed > cap {
                self.stats.tap_overflow += u64::from(missed - cap);
            }
            let slot = &mut self.tap_pending[usize::from(button)];
            *slot = slot.saturating_add(missed.min(cap)).min(15);
            self.tap_waited = 0;
        }
    }

    /// Applies waiting tap presses to a real frame: a press goes on a tick where the frame has
    /// its button up and the frame handed out before had it up too, so the game sees it go down;
    /// presses still waiting after [`TAP_PENDING_MS`] are dropped.
    fn apply_taps(&mut self, frame: &mut InputFrame) {
        // A real press right after a recovered one would read as a hold: it waits a tick.
        let collided = self.given_taps & frame.buttons;
        self.given_taps = 0;
        for button in 0..64u8 {
            if collided & (1u64 << button) != 0 {
                frame.set_button(button, false);
                let pending = &mut self.tap_pending[usize::from(button)];
                *pending = pending.saturating_add(1).min(15);
                // Applied again below as if recovered, so it is not counted twice.
                self.stats.recovered_taps -= 1;
            }
        }
        if self.tap_pending.iter().all(|&n| n == 0) {
            return;
        }
        for button in 0..64u8 {
            let pending = &mut self.tap_pending[usize::from(button)];
            if *pending > 0 && !frame.button(button) && self.given_buttons & (1u64 << button) == 0 {
                frame.set_button(button, true);
                *pending -= 1;
                self.stats.recovered_taps += 1;
                self.given_taps |= 1u64 << button;
            }
        }
        self.tap_waited = self.tap_waited.saturating_add(1);
        if u32::from(self.tap_waited) > TAP_PENDING_MS * self.tick_hz / 1000 {
            self.tap_pending = [0; 64];
            self.tap_waited = 0;
        }
    }

    fn synthesize(&self, tick: u64) -> InputFrame {
        let base = self.last_synthesized.as_ref().or(self.last_real.as_ref());
        let decay = (0..60 / self.tick_hz).fold(1.0, |d, _| d * AXIS_DECAY);
        let mut frame = match base {
            Some(base) => {
                let mut frame = base.clone();
                frame.edges.clear();
                frame.aim_assist = AimAssistDelta::default();
                for axis in &mut frame.axes {
                    *axis *= decay;
                }
                frame
            }
            None => InputFrame::new(tick, self.schema.axes().len()),
        };
        frame.tick = tick;
        frame.flags.0 |= InputFrameFlags::SYNTHESIZED;
        let mut frame = frame.quantized(&self.schema);
        // Quantisation rounds a decayed axis one step from zero back to that step, so an axis the
        // decay no longer moves is flushed to zero (zero quantises to zero).
        if let Some(base) = base {
            for (axis, before) in frame.axes.iter_mut().zip(&base.axes) {
                if *axis != 0.0 && *axis == *before {
                    *axis = 0.0;
                }
            }
        }
        frame
    }

    /// After `take(server_tick)`: the newest margin sample since the previous report (or none),
    /// the target, the newest tick applied with a real frame (0 before any), and the late and
    /// out-of-window counts as wrapping `u16`.
    pub fn timing_report(&mut self, server_tick: u64) -> ServerTimingReport {
        if let Some(margin) = self.report_margin {
            let tick_ms = 1000.0 / f64::from(self.tick_hz);
            if (self.target - margin).abs() * tick_ms >= crate::RESYNC_ERROR_MS {
                self.stats.resync_reports += 1;
            }
        }
        ServerTimingReport {
            server_tick,
            last_input_tick_applied: self.last_real_tick.min(server_tick),
            input_buffer_occupancy_ticks: self.report_margin.take().map(|m| m as f32),
            input_buffer_target_ticks: self.target as f32,
            inputs_late: self.stats.late as u16,
            inputs_dropped: self.stats.dropped_out_of_window as u16,
            confirms: crate::HitConfirms::NONE,
            // The caller sets the kernel's count (NETC-54).
            server_ticks_dropped: 0,
        }
    }

    /// The jitter-buffer target the next report carries, in ticks.
    pub fn target_ticks(&self) -> f32 {
        self.target as f32
    }

    /// Real frames buffered above the last taken tick.
    pub fn occupancy_ticks(&self) -> f32 {
        let low = self.last_taken.map_or(0, |t| t.saturating_add(1));
        self.ring
            .iter()
            .flatten()
            .filter(|frame| frame.tick >= low)
            .count() as f32
    }

    /// How many ticks early this client's newest frame arrived (the margin the jitter estimate
    /// reads), if one has.
    pub fn arrival_margin(&self) -> Option<f64> {
        self.previous_margin
    }

    /// After a take: the arrival margin in ticks of the frame it returned (its tick less the
    /// server's tick when its first copy arrived), or `None` for a synthesised frame (NETC-25).
    pub fn taken_margin(&self) -> Option<f32> {
        self.taken_margin
    }

    /// The jitter estimate `J` in ticks, and the late bump, both inside the target (NETC-25).
    pub fn jitter_ticks(&self) -> f32 {
        self.jitter as f32
    }

    pub fn late_bump_ticks(&self) -> f32 {
        self.late_bump as f32
    }

    /// After a take: the place of the returned frame's first kept copy in its message (0 for
    /// the message's newest frame), or `None` when synthesised. A place at or past
    /// [`crate::input::CLAIM_REDUNDANCY`] carried no claims (NETC-25); since NETC-55 no place is.
    pub fn taken_first_index(&self) -> Option<u8> {
        self.taken_first_index
    }

    /// Turns the arrival trace on or off (NETC-25): off, nothing is recorded or allocated.
    pub fn set_trace(&mut self, on: bool) {
        match (on, self.trace.is_some()) {
            (true, false) => self.trace = Some(Vec::new()),
            (false, true) => self.trace = None,
            _ => {}
        }
    }

    /// The receive time, on the endpoint's clock in microseconds, that the trace events of the
    /// next messages carry (NETC-25). Nothing reads it while the trace is off.
    pub fn set_trace_received_us(&mut self, us: u64) {
        self.trace_received_us = us;
    }

    /// Moves what arrived since the last drain into `out` (nothing while the trace is off).
    pub fn drain_trace(&mut self, out: &mut Vec<InputTraceEvent>) {
        if let Some(trace) = &mut self.trace {
            out.append(trace);
        }
    }

    /// After a take: the view lag (in 1/16 ticks) of the frame it returned, or for a
    /// synthesised frame the last real frame's; `None` before a real frame with one.
    pub fn taken_view_lag(&self) -> Option<u16> {
        self.taken_view
    }

    /// After a take: the hit claims sent with the frame it returned, each once (a repeat of the
    /// frame in a later message is a duplicate and keeps nothing); none for a synthesised frame.
    pub fn taken_claims(&self) -> &FrameClaims {
        &self.taken_claims
    }

    /// After `take(tick)`: the server tick the client was drawing when it made the frame, from
    /// [`Self::taken_view_lag`].
    pub fn taken_view_time(&self, tick: u64) -> Option<TickTime> {
        let lag = f64::from(self.taken_view?) / f64::from(crate::input::VIEW_LAG_STEPS_PER_TICK);
        Some(TickTime::from_ticks_f64(tick as f64).rewound(lag))
    }

    pub fn stats(&self) -> &InputBufferStats {
        &self.stats
    }
}
