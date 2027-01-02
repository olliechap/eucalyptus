//! Prediction and lag compensation (`euc_netcode`).
//!
//! Built so far:
//! - NETC-01: [`ClockSync`], the client's clock controller, which steers the predicted lead by
//!   time dilation from the server's [`ServerTimingReport`] and owns the predicted tick, and the
//!   report's bit-packed codec.
//! - NETC-02: the `input` channel and its schemas ([`netcode_channels`]), the client's
//!   [`InputHistory`] and [`InputSender`], the input message codec, and the server's per-client
//!   jitter buffer [`ServerInputBuffer`], which builds the timing report.
//! - NETC-03: prediction and reconciliation. A game declares [`PredictedComponent`]s and its
//!   prediction systems in a [`Prediction`]; [`PredictionClient`] predicts, keeps the history
//!   ring and reconciles with server state, and [`PredictionServer`] runs the same systems on
//!   owned pawns. [`send_timing_report`] and [`take_timing_report`] carry the timing report in
//!   replication's owner slot.
//! - NETC-04: corrections are drawn through a decaying [`NetVisualOffset`] while the simulation
//!   snaps, and [`PredictionContext::first_time_predicted`] keeps one-shot effects out of
//!   re-simulation.
//! - NETC-12: `#[derive(PredictedComponent)]`, below.
//! - NETC-14: predicted spawns and despawns: [`PredictionContext::spawn`] under a key gameplay
//!   derives, matched to the server's entity by its [`SpawnKey`] and never by `Entity`, and
//!   [`PredictionContext::despawn`], deferred on a client until the server confirms or
//!   overrules it.
//! - NETC-13: the kernel plugins, [`NetcodeClientPlugin`] and [`NetcodeServerPlugin`], which run
//!   all of the above in the frame beside replication's.
//! - NETC-05: interpolation of remote entities. An [`Interpolated`] component registered with
//!   [`Prediction::interpolate`] keeps an [`InterpolationBuffer`] per remote entity, and the
//!   client plugin draws it at the [`InterpolationClock`]'s render time, whose delay adapts to
//!   the send rate and jitter and counts starvation.
//! - GAME-14: [`ValidationLimits`] and [`NetValidation`], the server's bounds on predicted
//!   movement and fire, which the game's net layer fills and anti-cheat reads (module `limits`).
//! - ACHT-02: [`ServerMotion`] and [`FireBucket`], the server's record of its own step for a
//!   predicted action, which the game's net layer writes and netcode's verdicts and anti-cheat
//!   read (module `record`), and `HitRejectReason::FireRate`.
//! - BEH-10: [`LocalSeats`], the server's own players (fill bots) keyed by reserved
//!   `ConnectionId`s, whose frames the game puts in [`ServerInputs`] after the take.
//!
//! # Deriving `PredictedComponent`
//!
//! The type carries `#[predicted]` (with `pose`, its [`PredictedPose`] impl gives
//! `visual_error` and `body_pose`), and each quantised field `#[predict(tolerance = ..)]`. A
//! field with a tolerance matches within it; every other field by `==`, and fields reflection
//! skips are not compared. `derive(Reflect)` stores `predicted` and `predict.tolerance`, which
//! replication reads.
//!
//! ```
//! use euc_netcode::PredictedComponent;
//! use euc_reflect::Reflect;
//! use euc_replication::Replicated;
//! use euc_transport::NetCodec;
//!
//! #[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All, owner_exact)]
//! #[predicted]
//! struct Walker {
//!     #[net(range = -512.0..=512.0, precision = 0.001)]
//!     #[predict(tolerance = 0.002)]
//!     x: f32,
//!     grounded: bool,
//! }
//! # impl euc_ecs::Component for Walker {}
//! ```
//!
//! A type with a quantised field is `#[replicated(owner_exact)]` (REPL-25): its entity's owner
//! gets the exact value, so a corrected client carries no quantisation and the tolerance may go
//! below the codec step. A client predicting an entity it does not own yet gets the quantised
//! codec, so a game that does that keeps the tolerance at least the step. A field whose own type
//! quantises inside its `NetCodec` has no step the derive can see and compares by `==`, which
//! holds for the owner of an `owner_exact` type (the nested derived codec has an exact form).
//! Without the key the derive refuses:
//!
//! ```compile_fail
//! # use euc_netcode::PredictedComponent;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)] // no `owner_exact`
//! #[predicted]
//! struct Walker {
//!     #[net(range = -64.0..=64.0, precision = 0.01)]
//!     #[predict(tolerance = 0.01)]
//!     vx: f32,
//! }
//! # impl euc_ecs::Component for Walker {}
//! ```
//!
//! A field without a codec step arrives exact, so it takes no tolerance:
//!
//! ```compile_fail
//! # use euc_netcode::PredictedComponent;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! #[predicted]
//! struct Walker {
//!     #[predict(tolerance = 0.01)]
//!     x: f32,
//! }
//! # impl euc_ecs::Component for Walker {}
//! ```
//!
//! Prediction history is column snapshots, so the type is `Copy`:
//!
//! ```compile_fail
//! # use euc_netcode::PredictedComponent;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, PartialEq)]
//! #[replicated(stream = snapshot, condition = All, owner_exact)]
//! #[predicted]
//! struct Walker {
//!     #[net(range = -512.0..=512.0, precision = 0.001)]
//!     #[predict(tolerance = 0.002)]
//!     x: f32,
//! }
//! # impl euc_ecs::Component for Walker {}
//! ```
//!
//! A predicted component is on the snapshot stream (NETC-31); the derive refuses the event
//! stream:
//!
//! ```compile_fail
//! # use euc_netcode::PredictedComponent;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, PartialEq)]
//! #[replicated(stream = event)]
//! #[predicted]
//! struct Badge {
//!     n: u8,
//! }
//! # impl euc_ecs::Component for Badge {}
//! ```
//!
//! `#[derive(Interpolated)]` (NETC-17) blends each field by the rule its written type gives
//! (linear for floats, vectors and positions, slerp for `Quat`, step for `bool`, integers and
//! `char`) or its `#[interpolate(..)]` says:
//!
//! ```rust
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! struct Npc {
//!     #[interpolate(hermite = vx)]
//!     x: f32,
//!     vx: f32,
//!     #[interpolate(angle)]
//!     yaw: f32,
//!     #[interpolate(phase = 65536)]
//!     gait: u16,
//!     stance: u8,
//! }
//! # impl euc_ecs::Component for Npc {}
//! ```
//!
//! A field of a type it does not recognise (an alias, a nested struct, an enum) names its rule,
//! so nothing continuous steps by mistake:
//!
//! ```compile_fail
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! type Metres = f32;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! struct Lift {
//!     height: Metres,
//! }
//! # impl euc_ecs::Component for Lift {}
//! ```
//!
//! `hermite` names an `f32` velocity field of the same type:
//!
//! ```compile_fail
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! struct Npc {
//!     #[interpolate(hermite = vx)]
//!     x: f32,
//! }
//! # impl euc_ecs::Component for Npc {}
//! ```
//!
//! ```compile_fail
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! struct Npc {
//!     #[interpolate(hermite = moving)]
//!     x: f32,
//!     moving: bool,
//! }
//! # impl euc_ecs::Component for Npc {}
//! ```
//!
//! `#[interpolated(pose)]` takes the pose from the type's `InterpolatedPose` impl:
//!
//! ```compile_fail
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! #[interpolated(pose)]
//! struct Door {
//!     #[interpolate(angle)]
//!     hinge: f32,
//! }
//! # impl euc_ecs::Component for Door {}
//! ```
//!
//! An enum steps as a whole, and takes no field rules:
//!
//! ```compile_fail
//! # use euc_netcode::Interpolated;
//! # use euc_reflect::Reflect;
//! # use euc_replication::Replicated;
//! # use euc_transport::NetCodec;
//! #[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, PartialEq)]
//! #[replicated(stream = snapshot, condition = All)]
//! enum Stance {
//!     Stand,
//!     Lean(#[interpolate(linear)] f32),
//! }
//! # impl euc_ecs::Component for Stance {}
//! ```
//!
//! Everything else in the module spec is still to come.

mod buffer;
mod capture;
mod channels;
mod claim;
mod clock;
mod confirm;
#[cfg(feature = "test-net")]
pub mod faults;
mod input;
mod interp;
mod lagcomp;
mod lead;
mod limits;
mod linger;
mod plugin;
mod predict;
mod press;
mod reconcile;
mod record;
mod report;
mod seats;
mod smooth;
mod spawn;
#[cfg(feature = "tools")]
mod surface;
mod teleport;

pub use buffer::{
    InputBufferConfig, InputBufferStats, InputTraceEvent, LateClaims, ReceiveOutcome,
    ServerInputBuffer, TakenInput, MAX_FLOODED_TRACE_PER_TICK, MAX_MESSAGES_PER_TICK,
};
pub use capture::{
    name_hash, read_body, read_capture, CaptureError, CaptureFile, CaptureRecord, CaptureStats,
    CapturedState, ListWriter, NetCapture, RecordWriter, CAPTURE_MAGIC, CAPTURE_TICK_BYTES,
    CAPTURE_VERSION, DEFAULT_CAPTURE_SECONDS, MAX_CAPTURE_SECONDS, NO_NET_ID, RECORD_SNAP,
    RECORD_TRUNCATED,
};
pub use channels::{
    describe_layout, netcode_channels, NetcodeChannels, INPUT_CHANNEL, INPUT_MESSAGE_SCHEMA_NAME,
    INPUT_MESSAGE_SCHEMA_VERSION,
};
pub use claim::{ClaimOutbox, FrameClaims, ShotClaim, MAX_CLAIMS_PER_FRAME, MAX_ORIGIN_CM};
pub use clock::{ClockSync, ClockSyncConfig, PredictedStep, ReportOutcome, RESYNC_ERROR_MS};
pub use confirm::{
    ConfirmRing, ConfirmSeen, FireHit, FireHits, FireOutcome, HitConfirmInbox, HitConfirmed,
    CONFIRM_SEEN_CAP, HIT_CONFIRM_INBOX_CAP, MAX_CONFIRM_AGE_TICKS,
};
pub use euc_netcode_macros::{Interpolated, PredictedComponent};
pub use lead::{LeadContacts, LeadStops, ProxyLeadMode, ProxyLeadStats, PROXY_LEAD_CAP_S};
pub use limits::{FireLimits, MissingLimits, MovementEnvelope, NetValidation, ValidationLimits};
pub use record::{FireBucket, MotionDiscontinuity, ServerMotion, ServerRecord, FIRE_SLACK_S};

/// Paths `#[derive(Interpolated)]` generates, so a game crate needs no edge of its own.
#[doc(hidden)]
pub mod __private {
    pub use euc_math::{Quat, WorldPos};
}
/// What replication's `SinkRemoval::Despawned` reaches in netcode's sinks, for tests that have
/// no replication client.
#[doc(hidden)]
pub mod __test {
    pub use crate::linger::on_despawned;
}
pub use input::{
    decode_input_message, decode_input_message_with_views, view_lag, FrameExtra, InputHistory,
    InputSender, SendOutcome, CLAIM_REDUNDANCY, MAX_INPUT_MESSAGE_BYTES, MAX_INPUT_SEND_BYTES,
    MAX_SENT_FRAMES, MAX_VIEW_LAG, VIEW_LAG_STEPS_PER_TICK,
};
pub use interp::{
    buffer_states, drawn_or, hermite, lerp_angle, lerp_phase, Blend, Drawn, ExtrapolationCaps,
    InterpClass, InterpOptions, Interpolated, InterpolatedPose, InterpolationBuffer,
    InterpolationClock, InterpolationConfig, InterpolationStats, Sampled, EXTRAPOLATION_BLEND_S,
    INTERPOLATION_STATES, MAX_DELAY_MULTIPLIER, MAX_EXTRAPOLATION_SWEEPS, MAX_INTERPOLATION_STATES,
};
pub use lagcomp::{
    ConnectionViewStats, CoverViews, HitRejectReason, HitResolved, HitTrace, HitVerdict,
    LagCompensationConfig, LagCompensationStats, LagCompensator, LateClaimCounts, LateClaimFate,
    ShotView, UnclaimedShot, VerdictCounts, ViewCheck, ViewMeasure, LATE_DELAY_BUCKETS,
    MAX_THROUGH, VIEW_WARMUP_SAMPLES,
};
pub use linger::{
    clear_afterimages, AfterimageStats, Afterimages, Lingering, RenderDespawn, MAX_AFTERIMAGES,
    RENDER_DESPAWN_INBOX_CAP,
};
pub use plugin::{
    InputRequest, InputSource, NetcodeClient, NetcodeClientPlugin, NetcodeConfig, NetcodeServer,
    NetcodeServerPlugin, SentInput, ServerBufferStatus, ServerInputs, StepCounts, TakenTiming,
    NETCODE_PLUGIN, NETCODE_TICK_ORDER, SERVER_AFTER, SERVER_BEFORE, SETTING_KEYS,
};
#[cfg(feature = "tools")]
pub use plugin::{HIT_LOG_ROWS, HIT_LOG_TICKS};
pub use predict::{
    BodyPose, HostOwned, PoseApply, Predicted, PredictedComponent, PredictedPose, Prediction,
    PredictionContext, PredictionSystem, ServerStateOutcome, ServerStateTick, VisualError,
};
pub use press::{PressStats, PressViews, PRESS_VIEWS};
pub use reconcile::{
    send_timing_report, take_timing_report, PredictionClient, PredictionConfig, PredictionServer,
    PredictionStats, ReconcileReport, SpawnMatch,
};
pub use report::{
    timing_report_schema_version, HitConfirm, HitConfirms, ServerTimingReport, MAX_CONFIRM_HITS,
    MAX_CONFIRM_SLOT, MAX_CONFIRM_ZONE, MAX_HIT_CONFIRMS, MAX_WIRE_TICK, TIMING_REPORT_SCHEMA_NAME,
    TIMING_REPORT_SCHEMA_VERSION,
};
pub use seats::{bots_to_fill, LocalSeats, MAX_LOCAL_SEATS};
pub use smooth::{
    decay_visual_offsets, NetVisualOffset, NoVisualSmoothing, SmoothingConfig, VisualDecay,
};
pub use spawn::{PredictedDespawn, PredictedSpawn, SpawnKey, SpawnKeyCheck};
#[cfg(feature = "tools")]
pub use surface::{
    HitregError, HitregReport, HitregRequest, HitregRunner, NetcodeSurface, HITREG_128HZ_PLAYERS,
    HITREG_DEFAULT_TICKS, HITREG_MAX_TICKS, HITREG_SAMPLES,
};
pub use teleport::{mark_teleport, mark_teleport_at, NetTeleport};

/// Errors from netcode.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NetcodeError {
    /// A server timing report that is truncated, out of range or badly padded.
    #[error("malformed server timing report: {0}")]
    MalformedTimingReport(&'static str),
    /// A rate outside [`TICK_RATES`] (128 Hz is P6).
    #[error("unsupported tick rate {0} Hz: netcode runs at 30 or 60 Hz")]
    UnsupportedTickRate(u32),
    /// An input message that is truncated, malformed or badly padded.
    #[error("malformed input message: {0}")]
    MalformedInput(&'static str),
    /// Frames the client cannot encode (a frame that does not fit the input schema).
    #[error("cannot encode input: {0}")]
    EncodeInput(String),
    /// A frame pushed to the input history whose tick is not above the newest one.
    #[error("input frame for tick {got} is not above the newest, {newest}")]
    StaleInput { newest: u64, got: u64 },
    /// The channel layout lacks netcode's channel or schemas, or declares them differently.
    #[error("netcode channel layout: {0}")]
    Layout(&'static str),
    /// `ServerInputBuffer::take` was called with a tick other than the one after the last.
    #[error("input buffer take for tick {got}, expected {expected}")]
    NonConsecutiveTake { expected: u64, got: u64 },
    /// A kernel plugin refused to install: the world, layout, physics or tick rates do not fit.
    #[error("netcode plugin: {0}")]
    Plugin(String),
    /// Lag compensation on a physics world that keeps no rewind history
    /// (`physics.rewind_ticks` is 0).
    #[error("physics keeps no rewind history")]
    NoRewind,
    /// A view time older than the rewind window, or after the newest recorded state.
    #[error("view time at tick {view_tick} outside the rewind window (now {now}, max {max_ticks} ticks)")]
    OutsideRewindWindow {
        view_tick: u64,
        now: u64,
        max_ticks: u32,
    },
    /// A view time a static dropped from physics' rewind window would have changed
    /// (`RewindBuffer::misses_dropped_static`): the view could miss a removed wall, so it is
    /// refused and the shot traces the live world (ACHT-17).
    #[error("view time at tick {view_tick} misses a static dropped from the rewind window")]
    DegradedView { view_tick: u64 },
}

/// The server tick rates netcode runs at (`netcode.tick_hz`, NETC-64). Anything tuned in ticks is
/// either right at each of them or worked out from the rate.
pub const TICK_RATES: [u32; 2] = [30, 60];

/// Refuses a rate outside [`TICK_RATES`].
pub fn check_tick_rate(hz: u32) -> Result<(), NetcodeError> {
    if TICK_RATES.contains(&hz) {
        Ok(())
    } else {
        Err(NetcodeError::UnsupportedTickRate(hz))
    }
}

/// The ticks of a state's or a view's age that are no part of the round trip: the input buffer's
/// target, the interpolation interval, and what whole ticks round up at each end. They last
/// twice as long at 30 Hz as at 60.
const AGE_TICKS: u32 = 6;

/// A window of `ms`, set for 60 Hz or more, in whole ticks at `hz`. Below 60 it is longer by what
/// [`AGE_TICKS`] take longer, so it covers the same round trips at every rate: 250 ms is 15 ticks at 60 Hz
/// and 10 at 30 (NETC-64).
pub(crate) fn window_ticks(ms: u32, hz: u32) -> u32 {
    let slower = AGE_TICKS - AGE_TICKS * hz.min(60) / 60;
    (u64::from(ms) * u64::from(hz) / 1000) as u32 + slower
}

/// The furthest ahead of the server a client's input may be, in whole ticks:
/// `⌊max_lead_ms × tick_hz / 1000⌋` (`netcode.max_lead_ms`). Clock sync holds the client inside
/// it, and the server's input window (NETC-02) drops inputs beyond it.
pub fn max_lead_ticks(max_lead_ms: u32, tick_hz: u32) -> u64 {
    u64::from(max_lead_ms) * u64::from(tick_hz) / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_lead_ticks_floors() {
        assert_eq!(max_lead_ticks(300, 60), 18);
        assert_eq!(max_lead_ticks(50, 60), 3);
        assert_eq!(max_lead_ticks(1000, 128), 128);
        assert_eq!(max_lead_ticks(0, 60), 0);
        assert_eq!(max_lead_ticks(u32::MAX, u32::MAX), 18_446_744_065_119_617);
    }
}
