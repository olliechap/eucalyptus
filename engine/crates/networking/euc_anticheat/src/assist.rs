//! The aim-assist audit (ACHT-18), filed by the #937 review (`reviews/p4-pr937-review.md`, F1).
//!
//! Since INPUT-17 a client computes aim assist and sends it as its frame's
//! [`AimAssistDelta`]. [`AimAssistAuditor`] checks it on the server, from netcode's frames
//! ([`ServerInputs`]), with the mode's `max_tier` and assist tuning from the server, never the
//! client's, against targets the game's [`ServerAimTargets`] gives from the server's own rewound
//! state.
//!
//! - **Every frame** (no targets needed): assist on a mouse frame is `MOUSE_ASSIST`, and an axis
//!   past [`AIM_ASSIST_MAX_RAD`] is `ASSIST_OUT_OF_BOUNDS`. Both are `Review`: no honest client
//!   produces either (the client's runner gives a mouse frame no assist, and the codec cannot
//!   carry more than the limit).
//! - **A sample** of the frames that carry assist and have a baseline: about one in
//!   `anticheat.assist_sample_n`, drawn by a keyed hash of the connection and the tick under a
//!   [`SampleKey`] the server holds and never sends, so a client cannot tell which of its frames
//!   are checked, and a replay with the same key draws the same sample. At most
//!   `anticheat.assist_max_per_tick` are recomputed a tick, starting from a connection that
//!   moves on each tick so no connection is shed more than another (the rest are shed and
//!   counted, as the line-of-sight sampler sheds). The tick's [`AssistInput`] is rebuilt from
//!   the frames themselves: the view the connection's previous real frame ended at, the look
//!   from it to this frame's view, `moving` from [`assist_moving`] over the move and look axes
//!   the game names, the source from [`LookSource::of_frame`] and the tick's length.
//!   [`euc_input::aim_assist`] recomputes it as [`euc_input::audit_check`] does. A delta more
//!   than one codec step from every recomputation is `ASSIST_DIFFERS`; one within a step of a
//!   recomputation that held another target agrees (a quantised view flips the choice between
//!   near-equal candidates). `ASSIST_DIFFERS` is `Info`: honest agreement against a game's real
//!   targets over rewound state is not measured yet, and the server's rewound targets are not
//!   the client's interpolated ones bit for bit. [`AssistAuditConfig::differs_review`] makes
//!   `differs_strikes` in the strike window a `Review`, off by default.
//!
//! **What the server cannot know**, so it accepts any honest choice of it: the player's own
//! tier (`input.aim_assist.tier`, any tier up to the mode's `max_tier`, and `Off`) and gyro
//! toggle (`input.aim_assist.gyro`, for a gyro frame), and the target the client held before
//! the tick (none, or the one this frame names). A frame agrees when any of these agrees. So a
//! client may hold any target its assist could hold, at any tier the mode allows; it cannot add
//! more than that tier adds, add any on a mouse frame, or pass the bound.
//!
//! A frame is not sampled without a baseline: the connection's first frame, a frame after a
//! gap or a synthesised tick, and a frame after a view reset (a respawn, a possession, an
//! authored warp) only set the baseline. The device kind is the client's word: telling a mouse
//! from a pad is ACHT-07's heuristics. Events are `Input` events; none is `Restrict`, and none
//! changes the match.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_input::{
    aim_assist, assist_moving, audit_step, AimAssistDelta, AimAssistSettings, AimAssistState,
    AimTarget, AssistInput, AssistTier, InputFrame, InputFrameFlags, LookSource, ViewAngles,
    AIM_ASSIST_MAX_RAD, MAX_AIM_TARGETS,
};
use euc_netcode::ServerInputs;
use euc_transport::ConnectionId;

use crate::input::Window;
use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of the audit's `Input` events, after [`crate::input_codes`]' own.
pub mod assist_codes {
    /// Aim assist on a mouse frame. Observed: the delta's larger axis, radians; limit: 0.
    pub const MOUSE_ASSIST: u16 = 10;
    /// An assist axis past `AIM_ASSIST_MAX_RAD`. Observed: the larger axis; limit: the bound.
    pub const ASSIST_OUT_OF_BOUNDS: u16 = 11;
    /// The delta is more than one codec step from every recomputation the server makes.
    /// Observed: the largest axis difference from the nearest recomputation, radians; limit: one
    /// codec step.
    pub const ASSIST_DIFFERS: u16 = 12;
}

/// The server's targets for a connection's player, from its own rewound state: what the game
/// implements over the view time netcode judged that connection's frame at. Never the client's.
pub trait ServerAimTargets: Send + Sync {
    /// Candidates for `conn` looking along `view` this tick, nearest the game's own rules first,
    /// as the client's [`euc_input::AimAssist`] orders them. Only the first [`MAX_AIM_TARGETS`]
    /// are used.
    fn targets(
        &self,
        world: &World,
        conn: ConnectionId,
        view: ViewAngles,
        out: &mut Vec<AimTarget>,
    );
}

/// How the auditor samples and strikes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssistAuditConfig {
    /// `anticheat.assist_sample_n`, 1 to 64: about one in this many assisted frames with a
    /// baseline, per connection.
    pub sample_n: u32,
    /// `anticheat.assist_max_per_tick`, 1 to 32: recomputations a tick at most (each about
    /// 3.4 µs at worst, `bench_assist_audit_16`).
    pub max_per_tick: u32,
    /// `anticheat.strike_window_s`.
    pub strike_window_s: f32,
    /// With [`Self::differs_review`], differing frames in the strike window that make a
    /// `Review`.
    pub differs_strikes: u32,
    /// `ASSIST_DIFFERS` becomes `Review` at `differs_strikes` in the window. Off by default, so
    /// it is only ever `Info`, until a game measures honest agreement against its real
    /// targets (the input spec's bar: 99.9% in soak) and sets the tolerance from it.
    pub differs_review: bool,
}

impl Default for AssistAuditConfig {
    fn default() -> Self {
        Self {
            sample_n: 8,
            max_per_tick: 16,
            strike_window_s: 1.0,
            differs_strikes: 3,
            differs_review: false,
        }
    }
}

/// The server's secret for the sample: a key for a keyed hash of (connection, tick). One per
/// match, held by the server and never replicated, so a client cannot predict which of its
/// frames are recomputed.
#[derive(Clone)]
pub struct SampleKey([u8; 32]);

impl std::fmt::Debug for SampleKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SampleKey(..)")
    }
}

impl SampleKey {
    /// A key from the operating system's random source: what a match uses.
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut k = [0u8; 32];
        // A key, not sim randomness: the one place the auditor reads the OS.
        #[allow(clippy::disallowed_methods)]
        getrandom::fill(&mut k)?;
        Ok(Self(k))
    }

    /// A key from `seed`, for tests and replays, which draw the same sample again.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(seed)
    }

    /// Whether `conn`'s frame at `tick` is in a one-in-`n` sample.
    fn draws(&self, conn: ConnectionId, tick: u64, n: u32) -> bool {
        let mut msg = [0u8; 12];
        msg[..4].copy_from_slice(&conn.0.to_le_bytes());
        msg[4..].copy_from_slice(&tick.to_le_bytes());
        let h = blake3::keyed_hash(&self.0, &msg);
        let word = u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap_or_default());
        word.is_multiple_of(u64::from(n))
    }
}

/// What the auditor has done since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssistAuditStats {
    /// Real frames that carried assist.
    pub assisted: u64,
    /// Assisted frames recomputed.
    pub checked: u64,
    /// Assisted frames left out by the sample.
    pub sampled_out: u64,
    /// Assisted frames sampled but over the tick's cap.
    pub shed: u64,
    /// Assisted frames with no baseline view: not recomputed.
    pub no_baseline: u64,
    /// Recomputed frames that agreed, `target_only` among them.
    pub agreed: u64,
    /// Agreed frames whose delta is within a step of a recomputation that held another target.
    pub target_only: u64,
    pub mouse_assist: u64,
    pub out_of_bounds: u64,
    pub differed: u64,
}

#[derive(Default)]
struct Conn {
    /// The tick and view of the connection's last real frame.
    last: Option<(u64, ViewAngles)>,
    differs: Window,
}

/// The aim-assist audit. A server registers it with
/// [`crate::AntiCheatServerPlugin::register_validator`].
pub struct AimAssistAuditor {
    targets_of: Arc<dyn ServerAimTargets>,
    /// The mode's assist tuning, `max_tier` included, from the server.
    settings: AimAssistSettings,
    /// The frame axes that count as the player moving: the game's move and look actions.
    motion_axes: Vec<usize>,
    config: AssistAuditConfig,
    key: SampleKey,
    conns: BTreeMap<ConnectionId, Conn>,
    stats: AssistAuditStats,
    shared: Arc<Mutex<AssistAuditStats>>,
    targets: Vec<AimTarget>,
    /// This tick's connections with a frame, for the rotating start.
    order: Vec<ConnectionId>,
}

/// How a sampled frame compared with the server's recomputations.
enum Recomputed {
    Agrees,
    /// Within a step of a recomputation that held another target.
    TargetOnly,
    /// The smallest largest-axis difference from any recomputation.
    Differs(f32),
}

impl std::fmt::Debug for AimAssistAuditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AimAssistAuditor")
            .field("settings", &self.settings)
            .field("motion_axes", &self.motion_axes)
            .field("config", &self.config)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

/// The tiers an honest player may have chosen under `max_tier`, `Off` included.
const TIERS: [AssistTier; 4] = [
    AssistTier::Off,
    AssistTier::Low,
    AssistTier::Standard,
    AssistTier::High,
];

/// Wraps an angle into (-π, π].
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let w = (a + PI).rem_euclid(TAU) - PI;
    if w <= -PI {
        w + TAU
    } else {
        w
    }
}

impl AimAssistAuditor {
    /// `settings` is the mode's assist tuning from the server (its `max_tier` is the mode's;
    /// its `tier` and `gyro`, the player's choices, are not used). `motion_axes` are the frame
    /// axes of the game's move and look actions, as the client's runner counts them. `key` is
    /// the match's [`SampleKey`]: [`SampleKey::random`] in a match.
    pub fn new(
        targets_of: Arc<dyn ServerAimTargets>,
        settings: AimAssistSettings,
        motion_axes: Vec<usize>,
        config: AssistAuditConfig,
        key: SampleKey,
    ) -> Self {
        Self {
            targets_of,
            settings,
            motion_axes,
            config: AssistAuditConfig {
                sample_n: config.sample_n.clamp(1, 64),
                max_per_tick: config.max_per_tick.clamp(1, 32),
                differs_strikes: config.differs_strikes.max(1),
                ..config
            },
            key,
            conns: BTreeMap::new(),
            stats: AssistAuditStats::default(),
            shared: Arc::default(),
            targets: Vec::with_capacity(MAX_AIM_TARGETS),
            order: Vec::new(),
        }
    }

    pub fn stats(&self) -> AssistAuditStats {
        self.stats
    }

    /// The stats as of the last tick, readable after the auditor is registered with a server.
    pub fn stats_handle(&self) -> Arc<Mutex<AssistAuditStats>> {
        Arc::clone(&self.shared)
    }

    /// Whether any honest choice the server cannot see recomputes `delta` (see the module
    /// doc): each is one run of [`aim_assist`], compared as [`euc_input::audit_check`] compares.
    fn recompute(
        &self,
        input: AssistInput,
        delta: AimAssistDelta,
        targets: &[AimTarget],
    ) -> Recomputed {
        let named = delta
            .target
            .and_then(|i| targets.get(usize::from(i)))
            .map(|t| t.net_id);
        let gyros: &[bool] = if input.source == LookSource::Gyro {
            &[true, false]
        } else {
            &[true]
        };
        let step = audit_step();
        let mut nearest = f32::INFINITY;
        let mut close = false;
        for &tier in TIERS.iter().filter(|t| **t <= self.settings.max_tier) {
            for &gyro in gyros {
                for previous in [None, named] {
                    let settings = AimAssistSettings {
                        tier,
                        gyro,
                        ..self.settings
                    };
                    let mut state = AimAssistState { target: previous };
                    let again = aim_assist(&settings, &mut state, &input, targets);
                    let (dy, dp) = (
                        (again.yaw - delta.yaw).abs(),
                        (again.pitch - delta.pitch).abs(),
                    );
                    if dy <= step && dp <= step {
                        if state.target == named {
                            return Recomputed::Agrees;
                        }
                        close = true;
                    }
                    nearest = nearest.min(dy.max(dp));
                }
            }
        }
        if close {
            Recomputed::TargetOnly
        } else {
            Recomputed::Differs(nearest)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_frame(
        &mut self,
        ctx: &InspectCtx<'_>,
        conn: ConnectionId,
        frame: &InputFrame,
        strike_ticks: u64,
        budget: &mut u32,
        out: &mut Vec<ViolationEvent>,
    ) {
        use assist_codes::*;
        let tick = ctx.tick;
        let synthesized = frame.flags.contains(InputFrameFlags::SYNTHESIZED);
        let reset = ctx.view_resets.binary_search(&conn).is_ok();
        let c = self.conns.entry(conn).or_default();
        let start = match c.last {
            Some((last, view)) if tick == last + 1 && !synthesized && !reset => Some(view),
            _ => None,
        };
        c.last = (!synthesized).then_some((tick, frame.view));
        if synthesized {
            return;
        }
        let d = frame.aim_assist;
        if d.yaw == 0.0 && d.pitch == 0.0 && d.target.is_none() {
            return;
        }
        self.stats.assisted += 1;
        let largest = if d.yaw.is_nan() || d.pitch.is_nan() {
            f32::NAN
        } else {
            d.yaw.abs().max(d.pitch.abs())
        };
        let source = LookSource::of_frame(frame);
        if source == LookSource::Mouse && (d.yaw != 0.0 || d.pitch != 0.0) {
            self.stats.mouse_assist += 1;
            out.push(event(
                conn,
                tick,
                MOUSE_ASSIST,
                Severity::Review,
                largest,
                0.0,
            ));
            return;
        }
        if largest > AIM_ASSIST_MAX_RAD || !largest.is_finite() {
            self.stats.out_of_bounds += 1;
            out.push(event(
                conn,
                tick,
                ASSIST_OUT_OF_BOUNDS,
                Severity::Review,
                largest,
                AIM_ASSIST_MAX_RAD,
            ));
            return;
        }
        // Only a frame with a baseline is drawn, so a client that withholds the frame before
        // one cannot spend the sample; the draw is the server's keyed hash.
        let Some(start) = start else {
            self.stats.no_baseline += 1;
            return;
        };
        if !self.key.draws(conn, tick, self.config.sample_n) {
            self.stats.sampled_out += 1;
            return;
        }
        if *budget == 0 {
            self.stats.shed += 1;
            return;
        }
        *budget -= 1;
        self.stats.checked += 1;
        let look = ViewAngles {
            yaw: wrap(frame.view.yaw - start.yaw),
            pitch: frame.view.pitch - start.pitch,
        };
        let input = AssistInput {
            view: start,
            look,
            moving: assist_moving(look, &frame.axes, &self.motion_axes),
            source,
            dt: 1.0 / ctx.tick_rate as f32,
        };
        let mut targets = std::mem::take(&mut self.targets);
        targets.clear();
        self.targets_of
            .targets(ctx.world, conn, start, &mut targets);
        targets.truncate(MAX_AIM_TARGETS);
        let verdict = self.recompute(input, d, &targets);
        self.targets = targets;
        match verdict {
            Recomputed::Agrees => self.stats.agreed += 1,
            Recomputed::TargetOnly => {
                self.stats.agreed += 1;
                self.stats.target_only += 1;
            }
            Recomputed::Differs(off) => {
                self.stats.differed += 1;
                let c = self.conns.entry(conn).or_default();
                let n = c.differs.add(tick, strike_ticks, 1);
                let severity =
                    if self.config.differs_review && n >= u64::from(self.config.differs_strikes) {
                        Severity::Review
                    } else {
                        Severity::Info
                    };
                out.push(event(
                    conn,
                    tick,
                    ASSIST_DIFFERS,
                    severity,
                    off,
                    audit_step(),
                ));
            }
        }
    }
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

impl ServerValidator for AimAssistAuditor {
    fn name(&self) -> &'static str {
        "aim_assist_audit"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        if !ctx.left.is_empty() || self.conns.len() > ctx.connected.len() {
            self.conns
                .retain(|c, _| ctx.connected.binary_search(c).is_ok());
        }
        let strike_ticks = ctx.ticks(self.config.strike_window_s);
        let mut budget = self.config.max_per_tick;
        if let Some(inputs) = ctx.world.resource::<ServerInputs>() {
            // Connections in id order from a start that moves on each tick, so the cap sheds
            // every connection alike and the events come out in an order fixed by the tick.
            let mut order = std::mem::take(&mut self.order);
            order.clear();
            order.extend(
                inputs
                    .by_connection
                    .keys()
                    .filter(|c| ctx.connected.binary_search(c).is_ok()),
            );
            let first = if order.is_empty() {
                0
            } else {
                (ctx.tick % order.len() as u64) as usize
            };
            for i in 0..order.len() {
                let conn = order[(first + i) % order.len()];
                if let Some(frame) = inputs.by_connection.get(&conn) {
                    self.check_frame(ctx, conn, frame, strike_ticks, &mut budget, out);
                }
            }
            self.order = order;
        }
        *self.shared.lock().unwrap_or_else(PoisonError::into_inner) = self.stats;
    }
}
