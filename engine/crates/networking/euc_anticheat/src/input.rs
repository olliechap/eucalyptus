//! The input validator (ACHT-04): the shape of each connection's frames and the signals of
//! netcode's input buffer, turned into `Input` violations.
//!
//! Netcode has already done the per-packet work before this runs: at most
//! `MAX_MESSAGES_PER_TICK` messages decoded per client per tick, malformed frames refused,
//! every axis quantised to [-1, 1], a client-set `SYNTHESIZED` flag cleared, frames too far
//! ahead dropped (NETC-02). This validator reads the result each tick from [`ServerInputs`]
//! (the frames and the cumulative [`InputBufferStats`]) and reports what an honest client does
//! not produce. It never refuses a frame and never changes the match.
//!
//! - **Stick magnitude** (`STICK_MAGNITUDE`). A pair of axes the game names as one stick whose
//!   length is over its allowance: 1 plus the larger of `anticheat.stick_slack` and the pair's
//!   own rounding (half a quantisation step on each axis, from the schema's axis bits, so a
//!   coarse 4-bit stick's honest diagonal never reports). Each axis is in range, so only the
//!   pair can be wrong, and the client keeps every 2D action inside the unit disc (`euc_input`'s
//!   frame assembler). `Info` per frame, `Review` at `anticheat.stick_count` in the strike
//!   window.
//! - **View speed** (`VIEW_SPEED`). The view's angular speed between two consecutive real
//!   frames. Only a stick-driven view has an exact cap: for a `Gamepad` frame, not a flick
//!   stick and not gyro look ([`InputFrameFlags::GYRO_LOOK`]), over
//!   [`InputLimits::max_stick_view_rad_per_s`], `anticheat.view_strikes` strikes in the strike
//!   window go to `Review`. A mouse, a keyboard, gyro look, a flick stick or a mode with no stick
//!   cap is only counted (`Info`) above [`InputLimits::info_view_rad_per_s`]: a high-sensitivity
//!   mouse turns half a circle in a tick, and a gyro flick is a wrist turn. The device kind and
//!   the gyro flag are the client's word, so a cheater who sets them only moves the check to
//!   the `Info` a mouse already gets. The baseline starts over after a gap, a synthesised
//!   frame or a view reset (a respawn, a possession, an authored warp; the host calls
//!   [`crate::AntiCheatServer::view_reset`]), so a server-forced jump is never divided by the
//!   ticks between.
//! - **Synthesised share** (`SYNTH_RATE`). The share of the last `anticheat.synth_window_s`
//!   ticks netcode had to synthesise, over `anticheat.max_synth_ratio`: `Info` the first time,
//!   `Review` after, at most once a window. A lossy honest link stays under it.
//! - **Buffer counters.** Growth of netcode's flooded and malformed counts past
//!   `anticheat.flood_allowance` in the strike window (`INPUT_FLOOD`, `Info`); frames dropped for
//!   running ahead (`INPUT_AHEAD`, `Info`, `Review` at `anticheat.ahead_count` in the window);
//!   forged `SYNTHESIZED` flags (`FORGED_FLAG`, `Review`: no honest path sets one); client-set
//!   `BOT` flags, which netcode clears (`BOT_FLAG`, `Info`: once cleared it changes nothing, and
//!   an engine tool on a client may set it in good faith; BEH-10). Nothing exempts a frame from a
//!   check because it carries `BOT`: a server seat is exempt from nothing either, and only its
//!   events' destination differs (`AntiCheatServer`'s seat tally).
//!
//! - **Tap counts** (`TAP_OVERFLOW`, ACHT-24). Growth of netcode's `tap_overflow`: presses a
//!   client's tap counts claimed for a synthesised run beyond what the run could hold (one press
//!   every two ticks). Netcode has already refused them, so a forged count gains nothing past
//!   the clamp; this reports the client that keeps sending them. A strike is a tick with growth,
//!   whatever its size: an honest client's hitch can put two presses in one frame, and when that
//!   frame's own tick was the one lost they arrive as one overflow. `Info` per strike, `Review` at
//!   `anticheat.tap_strikes` strikes in the strike window, which takes that many separate runs.
//!
//! - **Transport's counters** (ACHT-10). Growth of the connection's
//!   `TransportStats::rate_limited_drops` (`TRANSPORT_FLOOD`) and `malformed_packets`
//!   (`MALFORMED_PACKETS`), read from [`ConnectionTransportStats`]: the growth since the code's
//!   last event, at most once per `anticheat.event_interval_s`, `Info` always, with no threshold
//!   and no strikes. Unauthenticated: transport dropped those datagrams unopened, so an on-path
//!   spoofer can raise the counts; they never reach `Review`, a restriction or a ban, and are
//!   not a model feature until ACHT-07 rules on unauthenticated evidence
//!   (`reviews/tran17-plan-review.md`, `reviews/acht10-plan-review.md` M5).
//!   `EndpointCounters::flood_drops` is the endpoint's total of the same drops and names no
//!   connection, so it stays transport's gauge.
//!
//! The synthesised share and the ahead count are not judged for `anticheat.warmup_s` after a
//! connection's first frame and after each resync-sized timing report: the jitter buffer fills
//! at connect and a clock resync steps the lead. The synthesised-tick window starts recording
//! only after the connect-time warm-up. The scheduler rate-limits every event; none is
//! `Restrict`.

use std::collections::BTreeMap;

use euc_input::{InputFrame, InputFrameFlags, InputSchema};
use euc_netcode::{InputBufferStats, ServerInputs};
use euc_platform::DeviceKind;
use euc_transport::ConnectionId;

use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of `Input` events.
pub mod input_codes {
    /// A stick pair longer than 1.
    pub const STICK_MAGNITUDE: u16 = 1;
    /// View angular speed over the cap.
    pub const VIEW_SPEED: u16 = 2;
    /// Too many synthesised ticks over the window.
    pub const SYNTH_RATE: u16 = 3;
    /// Input messages flooded past netcode's per-tick cap, or malformed.
    pub const INPUT_FLOOD: u16 = 4;
    /// Frames dropped for running ahead of the server.
    pub const INPUT_AHEAD: u16 = 5;
    /// A client-set `SYNTHESIZED` flag.
    pub const FORGED_FLAG: u16 = 6;
    /// A client-set `BOT` flag, cleared by netcode (BEH-10).
    pub const BOT_FLAG: u16 = 7;
    /// Datagrams of the connection that transport dropped unopened over its receive budget
    /// (`TransportStats::rate_limited_drops`, TRAN-17). `Info` only. Unauthenticated: the
    /// datagrams were never opened, so an on-path spoofer can raise it (ACHT-10).
    pub const TRANSPORT_FLOOD: u16 = 8;
    /// Datagrams of the connection that failed to open (`TransportStats::malformed_packets`).
    /// `Info` only. Unauthenticated: an on-path spoofer can raise it
    /// (`reviews/tran17-pr384-review.md`, N1).
    pub const MALFORMED_PACKETS: u16 = 9;
    /// Tap counts that claim more presses than their synthesised run could hold
    /// (`InputBufferStats::tap_overflow`, ACHT-24). Codes 10 to 14 are [`crate::assist_codes`]'.
    pub const TAP_OVERFLOW: u16 = 15;
}

/// Transport's per-connection counts the input validator reads as evidence (ACHT-10):
/// `AntiCheatServerPlugin` copies them from each connection's `TransportStats` every receive,
/// updated in place and pruned when a connection leaves. A host without the plugin can insert
/// and fill it itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionTransportStats {
    pub by_connection: BTreeMap<ConnectionId, TransportEvidence>,
}

impl euc_ecs::Resource for ConnectionTransportStats {}

/// One connection's cumulative counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransportEvidence {
    /// `TransportStats::rate_limited_drops`.
    pub rate_limited_drops: u64,
    /// `TransportStats::malformed_packets`.
    pub malformed_packets: u64,
}
use input_codes::*;

/// The longest synthesised-tick window, in ticks.
pub const MAX_SYNTH_WINDOW_TICKS: u32 = 1024;

/// The game's limits for the input validator: mode data, not settings. A mode with vehicles or
/// a slow sniper camera has its own view cap.
#[derive(Clone, Debug, PartialEq)]
pub struct InputLimits {
    /// Axis pairs, by schema name, that are one stick: `(x, y)`.
    pub sticks: Vec<(String, String)>,
    /// The fastest a gamepad stick turns the view, radians per second: the game's stick turn
    /// rate at full deflection (sensitivity times the acceleration curve, plus any aim assist).
    /// `None` when the mode has no stick view cap: every view check is then `Info`.
    pub max_stick_view_rad_per_s: Option<f32>,
    /// The mode's gamepad view is a flick stick (an instant turn): it counts as a mouse.
    pub flick_stick: bool,
    /// Above this a mouse, keyboard or flick-stick view change is counted (`Info`), a feature
    /// for the detection model rather than a rule.
    pub info_view_rad_per_s: f32,
}

impl Default for InputLimits {
    fn default() -> Self {
        Self {
            sticks: Vec::new(),
            max_stick_view_rad_per_s: None,
            flick_stick: false,
            // 20 turns a second.
            info_view_rad_per_s: 20.0 * std::f32::consts::TAU,
        }
    }
}

/// The input validator's thresholds: `anticheat.*` settings rows, read by
/// [`crate::AntiCheatSettings::input_thresholds`]. The defaults are the rows' defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputThresholds {
    /// `anticheat.strike_window_s`.
    pub strike_window_s: f32,
    /// `anticheat.view_strikes`.
    pub view_strikes: u32,
    /// `anticheat.stick_slack`.
    pub stick_slack: f32,
    /// `anticheat.stick_count`.
    pub stick_count: u32,
    /// `anticheat.ahead_count`.
    pub ahead_count: u32,
    /// `anticheat.tap_strikes`.
    pub tap_strikes: u32,
    /// `anticheat.flood_allowance`.
    pub flood_allowance: u32,
    /// `anticheat.max_synth_ratio`.
    pub max_synth_ratio: f32,
    /// `anticheat.synth_window_s`, at most [`MAX_SYNTH_WINDOW_TICKS`] ticks.
    pub synth_window_s: f32,
    /// `anticheat.warmup_s`.
    pub warmup_s: f32,
    /// `anticheat.event_interval_s`: transport's counts are reported at most once in it.
    pub event_interval_s: f32,
}

impl Default for InputThresholds {
    fn default() -> Self {
        crate::AntiCheatSettings::default().input_thresholds()
    }
}

/// A stick names an axis the schema does not have.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("input limits name axis `{0}`, which the input schema does not have")]
pub struct UnknownAxis(pub String);

/// A count over a window that starts at its first count.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Window {
    start: u64,
    n: u64,
}

impl Window {
    /// Adds `k` at `tick` and returns the count in the window of `len` ticks.
    pub(crate) fn add(&mut self, tick: u64, len: u64, k: u64) -> u64 {
        if self.n == 0 || tick >= self.start.saturating_add(len) {
            self.start = tick;
            self.n = 0;
        }
        self.n = self.n.saturating_add(k);
        self.n
    }
}

/// A count that grew since its last event, reported at most once an interval.
#[derive(Clone, Copy, Debug, Default)]
struct Pending {
    delta: u64,
    /// The tick of the last event, once there was one.
    last: Option<u64>,
}

impl Pending {
    fn grow(&mut self, k: u64) {
        self.delta = self.delta.saturating_add(k);
    }

    /// The growth since the last event, when there is some and `interval` ticks have passed.
    fn take(&mut self, tick: u64, interval: u64) -> Option<u64> {
        if self.delta == 0 || self.last.is_some_and(|l| tick < l.saturating_add(interval)) {
            return None;
        }
        self.last = Some(tick);
        Some(std::mem::take(&mut self.delta))
    }
}

const SYNTH_WORDS: usize = (MAX_SYNTH_WINDOW_TICKS / 64) as usize;

#[derive(Clone, Debug)]
struct Conn {
    /// The connect-time warm-up ends at this tick: the synthesised-tick window records only
    /// after it, so the ticks before a client's first frames never count.
    connected_until: u64,
    /// Judging the synthesised share and the ahead count starts at this tick.
    warm_until: u64,
    /// The last real frame's tick and view, while the next frame can be compared with it.
    view: Option<(u64, f32, f32)>,
    view_strikes: Window,
    stick: Window,
    ahead: Window,
    taps: Window,
    flood: Window,
    transport_flood: Pending,
    malformed: Pending,
    /// Transport's counts at the last tick.
    transport: Option<TransportEvidence>,
    /// The synthesised bit of each of the last ticks, newest at `at`, and how many are set.
    synth: [u64; SYNTH_WORDS],
    at: u32,
    filled: u32,
    synthesized: u32,
    /// Synthesised-share events so far: the first is `Info`, the rest `Review`.
    synth_reports: u32,
    /// Netcode's counters at the last tick.
    stats: Option<InputBufferStats>,
}

impl Conn {
    fn new(warm_until: u64) -> Self {
        Self {
            connected_until: warm_until,
            warm_until,
            view: None,
            view_strikes: Window::default(),
            stick: Window::default(),
            ahead: Window::default(),
            taps: Window::default(),
            flood: Window::default(),
            transport_flood: Pending::default(),
            malformed: Pending::default(),
            transport: None,
            synth: [0; SYNTH_WORDS],
            at: 0,
            filled: 0,
            synthesized: 0,
            synth_reports: 0,
            stats: None,
        }
    }
}

/// A stick's axes and its rounding: the most quantisation adds to an honest pair's length.
#[derive(Clone, Copy, Debug)]
struct Stick {
    x: usize,
    y: usize,
    rounding: f32,
}

/// Half a quantisation step of a signed axis of `bits` bits (`euc_input`'s axis code).
fn half_step(bits: u8) -> f32 {
    let m = (1u32 << (bits.clamp(2, 16) - 1)) - 1;
    0.5 / m as f32
}

/// See the module docs.
#[derive(Debug)]
pub struct InputValidator {
    limits: InputLimits,
    thresholds: InputThresholds,
    sticks: Vec<Stick>,
    conns: BTreeMap<ConnectionId, Conn>,
}

fn event(
    conn: ConnectionId,
    tick: u64,
    code: u16,
    severity: Severity,
    observed: f32,
    limit: f32,
) -> ViolationEvent {
    ViolationEvent {
        at_tick: tick,
        subject: SubjectId::Connection(conn.0),
        kind: ViolationKind::Input,
        severity,
        detail: ViolationDetail {
            code,
            observed,
            limit,
            suppressed: 0,
        },
    }
}

/// The thresholds' windows in ticks at the server's tick rate.
struct Spans {
    strike: u64,
    event: u64,
    warmup: u64,
    synth: u32,
}

impl InputValidator {
    pub fn new(
        limits: InputLimits,
        thresholds: InputThresholds,
        schema: &InputSchema,
    ) -> Result<Self, UnknownAxis> {
        let index = |name: &str| {
            schema
                .axes()
                .iter()
                .position(|a| a.name == name)
                .ok_or_else(|| UnknownAxis(name.to_owned()))
        };
        let sticks = limits
            .sticks
            .iter()
            .map(|(x, y)| {
                let (x, y) = (index(x)?, index(y)?);
                let (hx, hy) = (
                    half_step(schema.axes()[x].bits),
                    half_step(schema.axes()[y].bits),
                );
                // |v + e| <= |v| + |e|: an on-disc pair rounds out by at most |e|; a little
                // more covers f32 rounding.
                let rounding = (hx * hx + hy * hy).sqrt() + 1e-5;
                Ok(Stick { x, y, rounding })
            })
            .collect::<Result<Vec<_>, UnknownAxis>>()?;
        Ok(Self {
            limits,
            thresholds,
            sticks,
            conns: BTreeMap::new(),
        })
    }

    pub fn limits(&self) -> &InputLimits {
        &self.limits
    }

    pub fn thresholds(&self) -> &InputThresholds {
        &self.thresholds
    }

    /// Connections it keeps state for.
    pub fn connections(&self) -> usize {
        self.conns.len()
    }

    fn spans(&self, ctx: &InspectCtx<'_>) -> Spans {
        let t = &self.thresholds;
        Spans {
            strike: ctx.ticks(t.strike_window_s),
            event: ctx.ticks(t.event_interval_s),
            warmup: if t.warmup_s > 0.0 {
                ctx.ticks(t.warmup_s)
            } else {
                0
            },
            synth: (ctx
                .ticks(t.synth_window_s)
                .min(u64::from(MAX_SYNTH_WINDOW_TICKS)) as u32)
                .max(1),
        }
    }

    fn check_frame(
        &mut self,
        ctx: &InspectCtx<'_>,
        spans: &Spans,
        conn: ConnectionId,
        frame: &InputFrame,
        out: &mut Vec<ViolationEvent>,
    ) {
        let tick = ctx.tick;
        let t = self.thresholds;
        let synthesized = frame.flags.contains(InputFrameFlags::SYNTHESIZED);
        let c = self
            .conns
            .entry(conn)
            .or_insert_with(|| Conn::new(tick.saturating_add(spans.warmup)));

        // Stick magnitude.
        if !synthesized && !self.sticks.is_empty() {
            let slack = t.stick_slack.max(0.0);
            // The stick furthest over its allowance.
            let (mut longest, mut max, mut over) = (0.0f32, 1.0f32, f32::NEG_INFINITY);
            for s in &self.sticks {
                let (x, y) = (
                    frame.axes.get(s.x).copied().unwrap_or(0.0),
                    frame.axes.get(s.y).copied().unwrap_or(0.0),
                );
                let (len, allowed) = ((x * x + y * y).sqrt(), 1.0 + slack.max(s.rounding));
                if len - allowed > over {
                    (longest, max, over) = (len, allowed, len - allowed);
                }
            }
            if over > 0.0 {
                let n = c.stick.add(tick, spans.strike, 1);
                let severity = if n >= u64::from(t.stick_count.max(1)) {
                    Severity::Review
                } else {
                    Severity::Info
                };
                out.push(event(conn, tick, STICK_MAGNITUDE, severity, longest, max));
            }
        }

        // View speed, between consecutive real frames only.
        if synthesized || ctx.view_resets.binary_search(&conn).is_ok() {
            c.view = None;
        }
        if !synthesized {
            if let Some((last, yaw, pitch)) = c.view
                && tick == last + 1
            {
                let dyaw = wrap(frame.view.yaw - yaw);
                let dpitch = frame.view.pitch - pitch;
                let rate = (dyaw * dyaw + dpitch * dpitch).sqrt() * ctx.tick_rate as f32;
                let stick_cap = match frame.device_kind {
                    DeviceKind::Gamepad
                        if !self.limits.flick_stick
                            && !frame.flags.contains(InputFrameFlags::GYRO_LOOK) =>
                    {
                        self.limits.max_stick_view_rad_per_s
                    }
                    _ => None,
                };
                match stick_cap {
                    Some(cap) if rate > cap => {
                        let n = c.view_strikes.add(tick, spans.strike, 1);
                        let severity = if n >= u64::from(t.view_strikes.max(1)) {
                            Severity::Review
                        } else {
                            Severity::Info
                        };
                        out.push(event(conn, tick, VIEW_SPEED, severity, rate, cap));
                    }
                    Some(_) => {}
                    None => {
                        let info = self.limits.info_view_rad_per_s;
                        if rate > info {
                            out.push(event(conn, tick, VIEW_SPEED, Severity::Info, rate, info));
                        }
                    }
                }
            }
            c.view = Some((tick, frame.view.yaw, frame.view.pitch));
        }

        // The synthesised-tick window, from the end of the connect-time warm-up.
        if tick < c.connected_until {
            return;
        }
        let window = spans.synth;
        if c.filled > window {
            // The window shrank: start it over.
            c.synth = [0; SYNTH_WORDS];
            (c.at, c.filled, c.synthesized) = (0, 0, 0);
        }
        let slot = c.at % window;
        let (word, bit) = ((slot / 64) as usize, 1u64 << (slot % 64));
        if c.filled == window && c.synth[word] & bit != 0 {
            c.synthesized -= 1;
        }
        if synthesized {
            c.synth[word] |= bit;
            c.synthesized += 1;
        } else {
            c.synth[word] &= !bit;
        }
        c.at = (c.at + 1) % window;
        c.filled = (c.filled + 1).min(window);
        let ratio = c.synthesized as f32 / window as f32;
        if c.filled == window && tick >= c.warm_until && ratio > t.max_synth_ratio {
            let severity = if c.synth_reports == 0 {
                Severity::Info
            } else {
                Severity::Review
            };
            c.synth_reports += 1;
            // At most once a window: the next report is judged on a window of new ticks.
            c.warm_until = tick.saturating_add(u64::from(window));
            out.push(event(
                conn,
                tick,
                SYNTH_RATE,
                severity,
                ratio,
                t.max_synth_ratio,
            ));
        }
    }

    fn check_stats(
        &mut self,
        ctx: &InspectCtx<'_>,
        spans: &Spans,
        conn: ConnectionId,
        now: InputBufferStats,
        out: &mut Vec<ViolationEvent>,
    ) {
        let tick = ctx.tick;
        let t = self.thresholds;
        let c = self
            .conns
            .entry(conn)
            .or_insert_with(|| Conn::new(tick.saturating_add(spans.warmup)));
        let before = c.stats.replace(now).unwrap_or(now);
        if now.resync_reports > before.resync_reports {
            c.warm_until = c.warm_until.max(tick.saturating_add(spans.warmup));
        }
        let grew = |a: u64, b: u64| a.saturating_sub(b);
        let flood = grew(
            now.flooded.saturating_add(now.malformed),
            before.flooded.saturating_add(before.malformed),
        );
        let ahead = grew(now.dropped_out_of_window, before.dropped_out_of_window);
        let forged = grew(now.forged_flags, before.forged_flags);
        let bot = grew(now.bot_flags, before.bot_flags);
        let taps = grew(now.tap_overflow, before.tap_overflow);
        if flood > 0 {
            let n = c.flood.add(tick, spans.strike, flood);
            if n > u64::from(t.flood_allowance) {
                out.push(event(
                    conn,
                    tick,
                    INPUT_FLOOD,
                    Severity::Info,
                    n as f32,
                    t.flood_allowance as f32,
                ));
            }
        }
        if ahead > 0 && tick >= c.warm_until {
            let n = c.ahead.add(tick, spans.strike, ahead);
            let severity = if n >= u64::from(t.ahead_count.max(1)) {
                Severity::Review
            } else {
                Severity::Info
            };
            out.push(event(
                conn,
                tick,
                INPUT_AHEAD,
                severity,
                n as f32,
                t.ahead_count as f32,
            ));
        }
        if forged > 0 {
            out.push(event(
                conn,
                tick,
                FORGED_FLAG,
                Severity::Review,
                forged as f32,
                0.0,
            ));
        }
        if bot > 0 {
            out.push(event(conn, tick, BOT_FLAG, Severity::Info, bot as f32, 0.0));
        }
        if taps > 0 {
            // One strike however many presses: see the module docs.
            let n = c.taps.add(tick, spans.strike, 1);
            let severity = if n >= u64::from(t.tap_strikes.max(1)) {
                Severity::Review
            } else {
                Severity::Info
            };
            out.push(event(
                conn,
                tick,
                TAP_OVERFLOW,
                severity,
                n as f32,
                t.tap_strikes as f32,
            ));
        }
    }
}

impl InputValidator {
    /// Transport's flood and malformed counts (ACHT-10): each count's growth since its last
    /// event, reported at most once per `anticheat.event_interval_s`, `Info` whatever its size.
    /// No threshold and no strikes: the datagrams were never opened, so the counts are
    /// unauthenticated and never reach `Review`, a restriction or a ban.
    fn check_transport(
        &mut self,
        ctx: &InspectCtx<'_>,
        spans: &Spans,
        conn: ConnectionId,
        now: TransportEvidence,
        out: &mut Vec<ViolationEvent>,
    ) {
        let tick = ctx.tick;
        let c = self
            .conns
            .entry(conn)
            .or_insert_with(|| Conn::new(tick.saturating_add(spans.warmup)));
        let before = c.transport.replace(now).unwrap_or(now);
        c.transport_flood.grow(
            now.rate_limited_drops
                .saturating_sub(before.rate_limited_drops),
        );
        c.malformed.grow(
            now.malformed_packets
                .saturating_sub(before.malformed_packets),
        );
        for (pending, code) in [
            (&mut c.transport_flood, TRANSPORT_FLOOD),
            (&mut c.malformed, MALFORMED_PACKETS),
        ] {
            if let Some(delta) = pending.take(tick, spans.event) {
                out.push(event(conn, tick, code, Severity::Info, delta as f32, 0.0));
            }
        }
    }
}

/// An angle difference wrapped to (-pi, pi].
fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let a = a.rem_euclid(tau);
    if a > std::f32::consts::PI {
        a - tau
    } else {
        a
    }
}

impl ServerValidator for InputValidator {
    fn name(&self) -> &'static str {
        "anticheat.input"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        // Connections that left, or that the host no longer lists, are forgotten.
        if !ctx.left.is_empty() || self.conns.len() > ctx.connected.len() {
            self.conns
                .retain(|c, _| ctx.connected.binary_search(c).is_ok());
        }
        let spans = self.spans(ctx);
        // Connections in id order, so the events come out in a fixed order.
        let frames = ctx
            .world
            .resource::<ServerInputs>()
            .map(|i| (&i.by_connection, &i.stats));
        for (&conn, frame) in frames.into_iter().flat_map(|(f, _)| f) {
            if ctx.connected.binary_search(&conn).is_err() {
                continue;
            }
            self.check_frame(ctx, &spans, conn, frame, out);
            if let Some(&stats) = frames.and_then(|(_, st)| st.get(&conn)) {
                self.check_stats(ctx, &spans, conn, stats, out);
            }
        }
        // Transport's evidence, for every connected connection it has, frames or not: a
        // flooding client may send no frame that opens.
        if let Some(transport) = ctx.world.resource::<ConnectionTransportStats>() {
            for (&conn, &now) in &transport.by_connection {
                if ctx.connected.binary_search(&conn).is_ok() {
                    self.check_transport(ctx, &spans, conn, now, out);
                }
            }
        }
    }
}
