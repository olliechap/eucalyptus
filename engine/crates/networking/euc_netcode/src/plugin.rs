//! The kernel plugins (NETC-13): netcode in the frame, beside replication's.
//!
//! **Client** ([`NetcodeClientPlugin`]):
//! - `NetReceive`, after replication's receive: record the time scale the clock ran with, take
//!   the server's timing report from the owner slot into [`ClockSync`] (and ack the input
//!   history), reconcile, and ask the kernel for clock sync's scale
//!   (`PhaseContext::request_time_scale_nudge`), which takes effect at the next frame's `advance`.
//!   A `Disconnected(LayoutMismatch)` logs [`describe_layout`].
//! - `Tick`, at [`NETCODE_TICK_ORDER`] (before the world schedule, which games run at order 0):
//!   one [`ClockSync::advance`] per kernel tick. `Step` and `Resync` take the frame for the
//!   predicted tick from the game's [`InputSource`], push it to the history and predict; `Hold`
//!   predicts nothing and calls no source. Every tick, held or not, kinematic proxies reach
//!   their targets (`step_subset` moves them; on `Hold` with an empty list). Prediction's `dt` is
//!   the unscaled `1 / tick_hz`, never the nudged tick length.
//! - `NetSend`, before replication and `transport.flush`: the input message, when a tick was
//!   predicted this frame.
//! - `NetReceive`, at order 5, before replication's receive: the [`InterpolationClock`]'s render
//!   clock moves on by the real frame time, so the frame's states arrive at the frame's time. The
//!   client's receive above then hands the clock the newest server tick heard (NETC-05).
//! - `Extract`, at order -100: the visual offsets decay by the real frame time
//!   ([`VisualDecay`]), with no allocation and nothing inserted or removed; then remote
//!   entities are drawn at the clock's render time ([`PredictionClient::interpolate`]), which
//!   inserts a `VisualOffset` on an entity's first draw.
//! - Tick interpolation (REND-17, `euc_physics::TickInterpolationPlugin` on a windowed client):
//!   its record runs in `Tick` below [`NETCODE_TICK_ORDER`], so a predicted entity's previous
//!   pose is the one before its step. A reconcile shifts a corrected entity's previous pose by
//!   the correction (`PreviousTransform::shift`), and snaps it only past
//!   `netcode.snap_distance_m`. A remote entity is kept out (`NoTickInterpolation`) from its
//!   first interpolated draw or its handover from prediction, and let back in when the client
//!   starts predicting it. The server's entity that takes a predicted copy's place takes its
//!   previous pose too (`PreviousTransform::hand_over`, NETC-22), so it is drawn where the copy
//!   would have been on a frame with no tick.
//!
//! **Server** ([`NetcodeServerPlugin`]):
//! - `NetReceive`, after replication: a [`ServerInputBuffer`] per connection; each `input`
//!   message's `arrival_tick` is its `received_at` on the tick grid (the tick plus the fraction
//!   since this frame's poll, which is the tick's start).
//! - `Tick`, at [`NETCODE_TICK_ORDER`]: each connection's frame for the tick (and the host's, from
//!   its [`InputSource`]) into the [`ServerInputs`] resource, reused.
//! - The world schedule: [`SERVER_BEFORE`] before `physics.pose_colliders` (and so before
//!   `physics.sync_in`), and [`SERVER_AFTER`] after `physics.step` and before
//!   `physics.sync_out`, run the game's [`Prediction`] with those inputs. As on a client, whose
//!   prediction runs before the world schedule, the step moves a pawn before sync in, so its
//!   body, the colliders posed from it after `physics.pose_colliders` and the rewind slot
//!   `physics.step` records hold the step's pose for the tick (NETC-20). Live queries in the
//!   step see the world as the last physics step left it, tick N-1; queries after the physics
//!   step (`SERVER_AFTER`, and after sync out) see tick N.
//! - The first-step rule (NETC-22), the same on both sides: a dynamic body the step adds (it
//!   spawned the entity, under a key or not, or gave an entity a `RigidBody`) is made in that
//!   tick, held out of that tick's physics step (`PhysicsWorld::hold_first_step`: nothing
//!   collides with it) and first stepped the tick after. In that tick the systems after the
//!   step see the body at its spawn pose, at rest, and no scene query hits it, as if it were
//!   made a tick later. The server's sync in makes the body; a client's predicted tick makes
//!   it itself for every predicted entity that gained a dynamic `RigidBody` in the tick, since
//!   its world schedule runs after the prediction. A system that gives an existing entity a
//!   body sets the entity's `WorldTransform` in the same tick, every time the tick is
//!   simulated: a re-simulation puts the body back there. In a re-simulation of the ticks
//!   before, the body is still in the world, held (disabled, in no query); read whether the
//!   entity has a body yet from its predicted state, not from physics. A body's entity is
//!   spawned under a key ([`crate::PredictionContext::spawn`]) with `SpawnKey` registered with
//!   replication, or the server's entity never takes its client's copy's place
//!   ([`crate::SpawnKeyCheck`] counts spawns made without it).
//!   Netcode cannot name the game's own movement system: `euc_gameplay_net` orders
//!   `gameplay.movement` before [`SERVER_BEFORE`] through its `publish_rigs`, and a server with
//!   gameplay and netcode but without it leaves the two unordered.
//! - `NetSend`, before replication's send: each connection's timing report into its owner slot.
//!
//! Lock order, in every callback: the replication core, then netcode's state, then the world,
//! then the endpoint, then the events. The server's [`PredictionServer`] is locked inside the
//! world schedule, so only after the world.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::{Entity, SystemDesc, World};
use euc_input::{InputFrame, InputSchema};
use euc_kernel::{App, EnginePlugin, FramePhase, JobMode};
use euc_physics::{
    PhysicsWorld, SimJobs, StepMode, PHYSICS_ACCESS, POSE_COLLIDERS, STEP, SYNC_OUT,
    TRANSFORM_ACCESS,
};
use euc_replication::{
    AgreedSetting, AgreedSettings, ReplicationClient, ReplicationHost, ReplicationPlugin,
    ReplicationServer, REPLICATION_PLUGIN,
};
use euc_transport::{
    ChannelId, ConnectionId, DisconnectReason, Endpoint, NetInstant, TransportEvents,
    TransportStats,
};

use euc_reflect::settings::{Resolved, SettingValue};

use crate::capture::{CaptureStats, NetCapture, DEFAULT_CAPTURE_SECONDS, MAX_CAPTURE_SECONDS};
use crate::{
    describe_layout, send_timing_report, take_timing_report, ClaimOutbox, ClockSync,
    ClockSyncConfig, FrameClaims, InputBufferConfig, InputHistory, InputSender, InterpolationClock,
    InterpolationConfig, LagCompensationConfig, LagCompensator, NetcodeChannels, NetcodeError,
    PredictedStep, Prediction, PredictionClient, PredictionConfig, PredictionServer, PressViews,
    SendOutcome, ServerInputBuffer, ShotView, TakenInput, ViewMeasure, VisualDecay,
};

/// The plugins' name in the kernel: a process is a client or a server.
pub const NETCODE_PLUGIN: &str = "euc.netcode";

/// Netcode's `Tick` callback runs before the world schedule, which games run at order 0, so
/// `physics.sync_out` publishes the tick's predicted pose in the same frame.
pub const NETCODE_TICK_ORDER: i32 = -10;
// Tick interpolation records each tracked entity's pose before prediction moves it (REND-17).
const _: () = assert!(euc_physics::RECORD_PREVIOUS_ORDER < NETCODE_TICK_ORDER);

/// The server's prediction systems in the world schedule.
pub const SERVER_BEFORE: &str = "netcode.server.before";
pub const SERVER_AFTER: &str = "netcode.server.after";

/// After replication's receive (order 10) in `NetReceive`.
const RECEIVE_ORDER: i32 = 20;
/// Before replication's send (order -10) and `transport.flush` (order 0) in `NetSend`.
const SEND_ORDER: i32 = -20;
/// Early in `Extract`, before the features read the drawn pose.
const DECAY_ORDER: i32 = -100;
/// Before replication's receive (order 10) in `NetReceive`: the render clock moves on before
/// the frame's states arrive.
const RENDER_CLOCK_ORDER: i32 = 5;

/// What an [`InputSource`] is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InputRequest {
    /// The tick the frame is for: the predicted tick on a client, the server tick for a host.
    pub predicted_tick: u64,
    /// The kernel tick running.
    pub local_tick: u64,
}

/// Where a client's (or a listen-server host's) frames come from: the local player's assembler,
/// a bot, a replay or a test script. Called once per predicted tick and never on `Hold`, so in a
/// networked client it is the only consumer of the local player's assembler. Returning false
/// pushes a neutral frame, so the history has no gaps.
pub trait InputSource: Send {
    /// Fills `out` (a neutral frame for the tick, with the schema's axes) for `req`.
    fn fill(&mut self, req: &InputRequest, out: &mut InputFrame) -> bool;
}

impl<F> InputSource for F
where
    F: FnMut(&InputRequest, &mut InputFrame) -> bool + Send,
{
    fn fill(&mut self, req: &InputRequest, out: &mut InputFrame) -> bool {
        self(req, out)
    }
}

/// Settings keys netcode reads, from `prediction-lag-compensation.settings.ron`.
pub const SETTING_KEYS: [&str; 5] = [
    "netcode.capture_seconds",
    "netcode.interp_delay_min_ms",
    "netcode.interp_delay_max_ms",
    "netcode.extrapolate_cap_ms.pawn",
    "netcode.extrapolate_cap_ms.vehicle",
];

/// The resolved netcode settings both plugins take. [`Self::apply_settings`] reads the live ones
/// ([`SETTING_KEYS`]); the rest are set by the caller.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct NetcodeConfig {
    pub prediction: PredictionConfig,
    pub clock: ClockSyncConfig,
    pub input_buffer: InputBufferConfig,
    /// Frames the client's input history holds.
    pub input_history: usize,
    /// The input message's base redundancy (`InputSender`).
    pub input_redundancy: u8,
    /// How remote entities are interpolated (NETC-05).
    pub interpolation: InterpolationConfig,
    /// The server's view-time checks and rewind window (NETC-06).
    pub lag_compensation: LagCompensationConfig,
    /// The buttons (bits of the input schema's) whose press gives a frame its view time: the
    /// render tick on screen when the game stamped the press with [`PressViews::record`]
    /// (NETC-18). Game wiring, not a setting: `euc_gameplay_net` gives its fire buttons. 0
    /// keeps every frame's view at its build. A client plugin refuses a bit past the schema's
    /// buttons.
    pub view_press_buttons: u64,
    /// `netcode.capture_seconds`: seconds of history a client keeps for a `.mnetcap` capture
    /// (NETC-08), 0 to [`MAX_CAPTURE_SECONDS`]. 0 keeps none and records nothing.
    pub capture_seconds: u16,
}

impl Default for NetcodeConfig {
    fn default() -> Self {
        Self {
            prediction: PredictionConfig::default(),
            clock: ClockSyncConfig::default(),
            input_buffer: InputBufferConfig::default(),
            input_history: 128,
            input_redundancy: 3,
            interpolation: InterpolationConfig::default(),
            lag_compensation: LagCompensationConfig::default(),
            view_press_buttons: 0,
            capture_seconds: DEFAULT_CAPTURE_SECONDS,
        }
    }
}

impl NetcodeConfig {
    /// The defaults at `hz` ticks a second (`netcode.tick_hz`), one of [`crate::TICK_RATES`]. The
    /// kernel ([`euc_kernel::AppDesc::tick_rate`]) and physics
    /// ([`euc_physics::PhysicsWorldDesc::tick_hz`]) must run at the same rate, and on a server so
    /// must [`euc_transport::TransportConfig::server_tick_hz`]; the plugins refuse a mix.
    pub fn at_tick_hz(hz: u32) -> Self {
        Self::default().with_tick_hz(hz)
    }

    /// This configuration at `hz` ticks a second, as [`Self::at_tick_hz`].
    pub fn with_tick_hz(mut self, hz: u32) -> Self {
        self.prediction.tick_hz = hz;
        self.clock.tick_hz = hz;
        self.input_buffer.tick_hz = hz;
        self.interpolation.tick_hz = hz;
        self.lag_compensation.tick_hz = hz;
        self
    }

    /// Applies the live settings in [`SETTING_KEYS`] that `values` holds.
    pub fn apply_settings(&mut self, values: &Resolved) {
        if let Some(v) = values
            .get("netcode.capture_seconds")
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
        {
            self.capture_seconds = v.clamp(0.0, f64::from(MAX_CAPTURE_SECONDS)) as u16;
        }
        // Interpolation (NETC-46), within each setting's declared range.
        let ms = |key: &str, lo: f64, hi: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(lo, hi) as f32)
        };
        let i = &mut self.interpolation;
        if let Some(v) = ms("netcode.interp_delay_min_ms", 0.0, 100.0) {
            i.delay_min_ms = v;
        }
        if let Some(v) = ms("netcode.interp_delay_max_ms", 16.0, 250.0) {
            i.delay_max_ms = v;
        }
        // The catalogue's rule keeps the floor at most the ceiling; a ceiling below it is
        // raised to it here too.
        i.delay_max_ms = i.delay_max_ms.max(i.delay_min_ms);
        if let Some(v) = ms("netcode.extrapolate_cap_ms.pawn", 0.0, 500.0) {
            i.extrapolate_cap_ms = v;
        }
        if let Some(v) = ms("netcode.extrapolate_cap_ms.vehicle", 0.0, 1000.0) {
            i.extrapolate_cap_vehicle_ms = v;
        }
    }

    /// Every tick rate netcode has, which must agree with the kernel's and physics'.
    fn tick_hz(&self) -> Result<u32, NetcodeError> {
        let hz = self.prediction.tick_hz;
        if self.clock.tick_hz != hz
            || self.input_buffer.tick_hz != hz
            || self.interpolation.tick_hz != hz
            || self.lag_compensation.tick_hz != hz
        {
            return Err(NetcodeError::Plugin(format!(
                "netcode tick rates differ: prediction {hz} Hz, clock sync {} Hz, input buffer {} Hz, interpolation {} Hz, lag compensation {} Hz",
                self.clock.tick_hz,
                self.input_buffer.tick_hz,
                self.interpolation.tick_hz,
                self.lag_compensation.tick_hz
            )));
        }
        Ok(hz)
    }
}

fn poisoned(what: &str) {
    tracing::warn!("netcode skipped a frame: the {what} lock is poisoned");
}

fn lock<'a, T>(m: &'a Mutex<T>, what: &str) -> Option<MutexGuard<'a, T>> {
    match m.lock() {
        Ok(g) => Some(g),
        Err(_) => {
            poisoned(what);
            None
        }
    }
}

/// Refuses a server whose physics keeps fewer ticks of rewind history than the lag
/// compensator's window needs (`physics.rewind_ticks` ≥ the window's ticks + 1), so no shot
/// falls back to the live world for want of history.
fn check_rewind_window(world: &World, lag: &LagCompensator) -> Result<(), NetcodeError> {
    let have = world
        .resource::<PhysicsWorld>()
        .map_or(0, |p| u32::from(p.desc().rewind_ticks));
    let config = lag.config();
    if config.cover_grace_ms > config.server_rewind_ms {
        return Err(NetcodeError::Plugin(format!(
            "netcode.cover_grace_ms is {} ms; it must be at most netcode.server_rewind_ms ({} ms)",
            config.cover_grace_ms, config.server_rewind_ms
        )));
    }
    let need = lag.max_rewind_ticks() + 1;
    if have < need {
        return Err(NetcodeError::Plugin(format!(
            "physics.rewind_ticks is {have}; the server's {:.0} ms rewind window needs at least {need}",
            lag.max_rewind_ms()
        )));
    }
    Ok(())
}

/// What the physics settings must be the same in for a prediction to come out as the server's tick (NETC-59).
fn physics_settings(world: &World, out: &mut Vec<AgreedSetting>) {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return;
    };
    out.extend(
        physics
            .desc()
            .deciding()
            .into_iter()
            .map(|(name, value)| AgreedSetting {
                name: name.to_owned(),
                value,
            }),
    );
}

/// Checks the physics world: installed, in `mode` if given, at `hz`.
fn check_physics(world: &World, hz: u32, mode: Option<StepMode>) -> Result<(), NetcodeError> {
    let physics = world.resource::<PhysicsWorld>().ok_or_else(|| {
        NetcodeError::Plugin("install euc_physics' PhysicsPlugin on the world first".to_string())
    })?;
    if let Some(mode) = mode
        && physics.step_mode() != mode
    {
        return Err(NetcodeError::Plugin(format!(
            "{} physics must be StepMode::{mode:?}, not {:?} ({}; PhysicsPlugin::with_step_mode)",
            if mode == StepMode::External {
                "the client's"
            } else {
                "the server's"
            },
            physics.step_mode(),
            if mode == StepMode::External {
                "netcode steps the predicted bodies itself"
            } else {
                "the world schedule steps the server's world"
            }
        )));
    }
    if physics.desc().tick_hz != hz {
        return Err(NetcodeError::Plugin(format!(
            "physics runs at {} Hz and netcode at {hz} Hz",
            physics.desc().tick_hz
        )));
    }
    Ok(())
}

/// Refuses a world whose physics runs on a pool outside the app's job mode (PHYS-47): a
/// Deterministic app's physics installed with `PhysicsPlugin::install(world)` gets the process's
/// shared Normal pool, which `PhysicsPlugin::install_in` would have refused (PHYS-46). A world
/// with no `SimJobs` steps on a Normal pool of its own (`euc_physics`' `step`), so it counts as
/// Normal. Reads only, so a refusal leaves the app as it was.
fn check_physics_jobs(app: &App, world: &Mutex<World>) -> Result<(), NetcodeError> {
    let app_mode = app.shared_jobs().mode();
    let world = world.lock().map_err(|_| poisoned_error("world"))?;
    let pool = world
        .resource::<SimJobs>()
        .map_or(JobMode::Normal, |jobs| jobs.0.mode());
    if pool != app_mode {
        return Err(NetcodeError::Plugin(format!(
            "the physics runs on a JobMode::{pool:?} pool in a JobMode::{app_mode:?} app; rebuild \
             the world with physics on a pool in the app's job mode: \
             PhysicsPlugin::install_in(app, world) gives it the app's pool, and where a host \
             builds the app (DedicatedServerHost, NetClientLoop) PhysicsPlugin::with_jobs gives it \
             a pool in that mode"
        )));
    }
    Ok(())
}

/// Refuses a server whose IO threads' inboxes were sized for a faster tick than `hz`: they would
/// hold proportionally fewer connections, and say so only by dropping datagrams (TRAN-54).
fn check_inboxes(endpoint: &Endpoint, hz: u32) -> Result<(), NetcodeError> {
    let sized_for = endpoint.config().server_tick_hz;
    let threaded = endpoint.socket_info().is_some_and(|s| s.io_slots > 0);
    if threaded && sized_for > hz {
        return Err(NetcodeError::Plugin(format!(
            "the server's IO threads have inboxes for {sized_for} ticks a second and netcode runs \
             at {hz} Hz; set TransportConfig::server_tick_hz to {hz}"
        )));
    }
    Ok(())
}

fn check_kernel(app: &App, hz: u32) -> Result<(), NetcodeError> {
    let kernel = app.clock().tick_rate();
    if kernel != hz {
        return Err(NetcodeError::Plugin(format!(
            "the kernel ticks at {kernel} Hz and netcode at {hz} Hz"
        )));
    }
    Ok(())
}

fn log_layout_mismatch(events: &TransportEvents, endpoint: &Endpoint) {
    for (_, reason) in &events.disconnected {
        if *reason == DisconnectReason::LayoutMismatch {
            tracing::warn!(
                "netcode: disconnected for a layout mismatch; ours is {}",
                describe_layout(endpoint.layout())
            );
        }
    }
}

// ---------- client ----------

/// How many kernel ticks went each way, for tools and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepCounts {
    pub steps: u64,
    pub resyncs: u64,
    pub holds: u64,
}

/// One input message a client sent, in a soak's send record (NETC-25): its newest frame's tick,
/// its frame count, clock sync's estimate of the server's tick when it went out, the hit claims
/// it carried and its newest frame's buttons. All but the estimate are read back from the
/// encoded message, so they are what it carried.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SentInput {
    pub newest: u64,
    pub frames: u32,
    pub server_tick_estimate: f64,
    /// The hit claims the message carried: (tick, claims) for each frame that carried any
    /// (every carried frame keeps its claims but those the byte guard gave up, NETC-55), oldest
    /// first.
    pub claims: Vec<(u64, FrameClaims)>,
    /// The newest frame's buttons.
    pub buttons: u64,
    /// Claims that could not go with this message (NETC-43): on unsent frames older than the
    /// newest [`crate::MAX_SENT_FRAMES`], or given up to keep it within its byte cap.
    pub claims_dropped: u32,
}

struct ClientState {
    sync: ClockSync,
    /// The hit confirms already sent on as `HitConfirmed` (NETC-32).
    confirms: crate::ConfirmSeen,
    predict: PredictionClient,
    history: InputHistory,
    sender: InputSender,
    schema: InputSchema,
    input: ChannelId,
    source: Box<dyn InputSource>,
    frame: InputFrame,
    message: Vec<u8>,
    decay: VisualDecay,
    tick_dt: f64,
    /// Whether a tick was predicted since the last send.
    send: bool,
    /// The newest tick of the last message sent: every frame after it goes in the next
    /// (NETC-43).
    last_sent: Option<u64>,
    counts: StepCounts,
    /// Each input message sent, while a soak records them (NETC-25); `None` records nothing.
    sent_log: Option<Vec<SentInput>>,
    /// `NetcodeConfig::view_press_buttons` (NETC-18).
    press_buttons: u64,
    /// The last built frame's buttons, for a press with no edge.
    last_buttons: u64,
    /// The `.mnetcap` ring (NETC-08).
    capture: NetCapture,
    /// Whether a reconcile ran since the last recorded tick.
    reconciled: bool,
}

/// The client's half. Build it with [`NetcodeClientPlugin::new`] and add it with
/// [`NetcodeClientPlugin::install`], after the transport and replication plugins.
pub struct NetcodeClientPlugin {
    host: ReplicationHost,
    core: Arc<Mutex<ReplicationClient>>,
    state: Arc<Mutex<ClientState>>,
    hz: u32,
}

impl std::fmt::Debug for NetcodeClientPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetcodeClientPlugin")
            .field("hz", &self.hz)
            .finish_non_exhaustive()
    }
}

impl NetcodeClientPlugin {
    /// Installs the prediction sink in `replication`'s client core. Refuses a replication
    /// plugin that is not a client, a world without physics, physics in `StepMode::Full`, a
    /// channel layout without netcode's channel, and tick rates that differ.
    pub fn new(
        replication: &ReplicationPlugin,
        prediction: Prediction,
        schema: InputSchema,
        source: impl InputSource + 'static,
        config: NetcodeConfig,
    ) -> Result<Self, NetcodeError> {
        let core = replication.client().ok_or_else(|| {
            NetcodeError::Plugin("the replication plugin does not run a client".to_string())
        })?;
        let hz = config.tick_hz()?;
        let buttons = schema.buttons().len().min(64);
        let known = if buttons == 64 {
            u64::MAX
        } else {
            (1u64 << buttons) - 1
        };
        if config.view_press_buttons & !known != 0 {
            return Err(NetcodeError::Plugin(format!(
                "view_press_buttons {:#x} names a button past the input schema's {buttons}",
                config.view_press_buttons
            )));
        }
        // A multiplied type is drawn delay × multiplier behind; at the delay's ceiling that must
        // stay within the history the client keeps (NETC-46, review Q2).
        let deepest_ms = config.interpolation.delay_max_ms * prediction.max_delay_multiplier();
        if deepest_ms > config.prediction.max_rewind_ms as f32 {
            return Err(NetcodeError::Plugin(format!(
                "an interpolation delay multiplier puts remote entities {deepest_ms} ms behind; the client's history keeps {} ms (netcode.max_rewind_ms)",
                config.prediction.max_rewind_ms
            )));
        }
        // ... and within its buffer, at the worst case of a state every tick: (states − 1) ticks
        // (NETC-46, review R2).
        if let Some(ceiling) = prediction.buffer_ceiling_ms(config.prediction.tick_hz)
            && config.interpolation.delay_max_ms > ceiling
        {
            return Err(NetcodeError::Plugin(format!(
                "an interpolation delay multiplier draws remote entities further behind than their buffer holds at a state a tick: netcode.interp_delay_max_ms {} ms is above {ceiling} ms",
                config.interpolation.delay_max_ms
            )));
        }
        let host = replication.host().clone();
        let input = {
            let mut world = host.world().lock().map_err(|_| poisoned_error("world"))?;
            check_physics(&world, hz, Some(StepMode::External))?;
            AgreedSettings::add_first_to(&mut world, physics_settings);
            // Only a client's world lets a predicted copy's body go to the server's entity.
            if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
                physics.set_allow_rebind(true);
            }
            world.insert_resource(crate::SpawnKeyCheck {
                registered: host.registry().net_id::<crate::SpawnKey>().is_some(),
                unregistered_spawns: 0,
            });
            let mut clock = InterpolationClock::new(config.interpolation);
            clock.set_buffer_states(prediction.buffer_states());
            world.insert_resource(clock);
            world.insert_resource(crate::HitConfirmInbox::default());
            world.insert_resource(prediction.afterimages());
            world.insert_resource(ClaimOutbox::default());
            world.insert_resource(PressViews::default());
            let endpoint = host
                .endpoint()
                .lock()
                .map_err(|_| poisoned_error("endpoint"))?;
            NetcodeChannels::from_layout(endpoint.layout(), &schema)?.input
        };
        let predict = PredictionClient::new(prediction, config.prediction);
        {
            let mut core = core.lock().map_err(|_| poisoned_error("client"))?;
            predict
                .install(&mut core)
                .map_err(|e| NetcodeError::Plugin(format!("the prediction sink: {e}")))?;
        }
        let axes = schema.axes().len();
        let capture = NetCapture::new(
            config.capture_seconds,
            hz,
            schema.hash(),
            predict.component_names(),
        );
        let state = ClientState {
            sync: ClockSync::new(config.clock)?,
            confirms: crate::ConfirmSeen::new(),
            predict,
            history: {
                let mut history = InputHistory::new(config.input_history);
                history.set_tap_buttons(schema.tap_mask());
                history
            },
            sender: InputSender::new(config.input_redundancy),
            schema,
            input,
            source: Box::new(source),
            frame: InputFrame::new(0, axes),
            message: Vec::new(),
            decay: VisualDecay::new(),
            tick_dt: 1.0 / f64::from(hz),
            send: false,
            last_sent: None,
            counts: StepCounts::default(),
            sent_log: None,
            press_buttons: config.view_press_buttons,
            last_buttons: 0,
            capture,
            reconciled: false,
        };
        Ok(Self {
            host,
            core,
            state: Arc::new(Mutex::new(state)),
            hz,
        })
    }

    /// Checks the kernel's tick rate and the physics pool's job mode, then adds the plugin.
    pub fn install(&self, app: &mut App) -> Result<(), NetcodeError> {
        check_kernel(app, self.hz)?;
        check_physics_jobs(app, self.host.world())?;
        app.add_plugin(self)
            .map_err(|e| NetcodeError::Plugin(e.to_string()))
    }

    /// A handle on the running client, for tools and tests.
    pub fn handle(&self) -> NetcodeClient {
        NetcodeClient {
            state: Arc::clone(&self.state),
            world: Arc::clone(self.host.world()),
            endpoint: Arc::clone(self.host.endpoint()),
        }
    }
}

fn poisoned_error(what: &str) -> NetcodeError {
    NetcodeError::Plugin(format!("the {what} lock is poisoned"))
}

/// The connection to the server, if connected.
fn server_connection(endpoint: &Endpoint) -> Option<ConnectionId> {
    endpoint
        .connections()
        .find(|c| c.is_connected())
        .map(|c| c.id())
}

impl EnginePlugin for NetcodeClientPlugin {
    fn name(&self) -> &'static str {
        NETCODE_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[REPLICATION_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        // The client's ticks keep up with the server's, so nothing slows them but clock sync's
        // nudge (KERN-52).
        app.time_flow_mut().hold_real_time();
        let host = self.host.clone();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RENDER_CLOCK_ORDER,
            "netcode.client.render_clock",
            move |ctx| {
                let Some(mut world) = lock(host.world(), "world") else {
                    return;
                };
                if let Some(clock) = world.resource_mut::<InterpolationClock>() {
                    clock.tick_render(ctx.frame.dt);
                }
            },
        );
        let (host, core, state) = (
            self.host.clone(),
            Arc::clone(&self.core),
            Arc::clone(&self.state),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RECEIVE_ORDER,
            "netcode.client.receive",
            move |ctx| {
                let Some(mut core) = lock(&core, "client") else {
                    return;
                };
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let Some(mut world) = lock(host.world(), "world") else {
                    return;
                };
                let Some(endpoint) = lock(host.endpoint(), "endpoint") else {
                    return;
                };
                let Some(events) = lock(host.events(), "events") else {
                    return;
                };
                log_layout_mismatch(&events, &endpoint);
                let st = &mut *st;
                st.sync.took_scale(ctx.clock.time_scale());
                match take_timing_report(&mut core) {
                    Some(Ok(report)) => {
                        let none = TransportStats::default();
                        let stats = server_connection(&endpoint)
                            .and_then(|c| endpoint.connection(c))
                            .map_or(&none, |c| c.stats());
                        st.sync.on_server_report(&report, stats);
                        st.history.ack_through(report.last_input_tick_applied);
                        // Each fire event's confirm once, however often it repeats (NETC-32).
                        // Into the inbox a hit marker drains once a frame, and as an event for
                        // this frame's tick systems (review M8).
                        st.confirms.take(report.server_tick, &report.confirms, |c| {
                            if let Some(inbox) = world.resource_mut::<crate::HitConfirmInbox>() {
                                inbox.push(c);
                            }
                            world.send_event(c);
                        });
                    }
                    Some(Err(e)) => tracing::warn!("netcode: a bad timing report: {e}"),
                    None => {}
                }
                // Afterimages are pictures of a session: none outlive the connection (NETC-46).
                if server_connection(&endpoint).is_none() || !events.disconnected.is_empty() {
                    crate::clear_afterimages(&mut world);
                }
                // A predicted spawn's wait covers one resend on this link (NETC-48).
                if let Some(c) = server_connection(&endpoint).and_then(|c| endpoint.connection(c)) {
                    st.predict.note_link(c.stats());
                }
                st.predict.reconcile(&mut world, &st.history);
                st.reconciled = true;
                if let Some(tick) = core.server_tick()
                    && let Some(clock) = world.resource_mut::<InterpolationClock>()
                {
                    clock.on_server_tick(tick);
                }
                ctx.request_time_scale_nudge(st.sync.wanted_scale());
            },
        );
        let (host, core, state) = (
            self.host.clone(),
            Arc::clone(&self.core),
            Arc::clone(&self.state),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            NETCODE_TICK_ORDER,
            "netcode.client.tick",
            move |ctx| {
                let Some(mut core) = lock(&core, "client") else {
                    return;
                };
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let Some(mut world) = lock(host.world(), "world") else {
                    return;
                };
                let st = &mut *st;
                let step = st.sync.advance();
                let tick = match step {
                    PredictedStep::Step { tick } => {
                        st.counts.steps += 1;
                        tick
                    }
                    PredictedStep::Resync { tick } => {
                        st.counts.resyncs += 1;
                        tick
                    }
                    PredictedStep::Hold => {
                        st.counts.holds += 1;
                        // Nothing predicted: kinematic proxies still reach their targets.
                        if let Some(Err(e)) = st.predict.step_held(&mut world, st.tick_dt) {
                            tracing::warn!("netcode: a held tick's physics failed: {e}");
                        }
                        return;
                    }
                };
                reset_frame(&mut st.frame, tick);
                let req = InputRequest {
                    predicted_tick: tick,
                    local_tick: ctx.tick.0,
                };
                if !st.source.fill(&req, &mut st.frame) {
                    reset_frame(&mut st.frame, tick);
                }
                st.frame.tick = tick;
                let frame = st.frame.quantized(&st.schema);
                // A masked press: a rising edge, or the button down where the last frame had it
                // up. Its stamped render tick is the frame's view (NETC-18).
                let edges = frame
                    .edges
                    .iter()
                    .filter(|e| e.pressed && e.button < 64)
                    .fold(0u64, |m, e| m | (1u64 << e.button));
                let pressed = (edges | (frame.buttons & !st.last_buttons)) & st.press_buttons;
                st.last_buttons = frame.buttons;
                let press = world
                    .resource_mut::<PressViews>()
                    .and_then(|p| p.take(pressed));
                // Else the server tick drawn this frame: the view time a shot on this tick
                // rewinds to.
                let view_tick = press.or_else(|| {
                    world
                        .resource::<InterpolationClock>()
                        .and_then(InterpolationClock::render_tick)
                });
                let view = view_tick.and_then(|view| crate::view_lag(tick, view));
                if let Err(e) = st.history.push_with_view(frame.clone(), view) {
                    tracing::warn!("netcode: input history refused tick {tick}: {e}");
                }
                if let Some(outbox) = world.resource_mut::<ClaimOutbox>() {
                    outbox.claims = FrameClaims::default();
                }
                // Remote entities posed as on screen at the press, for this tick's prediction
                // only.
                if let Some(at) = press {
                    st.predict.begin_press_view(&mut world, at);
                }
                st.predict
                    .advance(&mut world, &mut core, step, Some(&frame));
                st.predict.end_press_view(&mut world);
                // The hit claims gameplay made predicting this tick go with its frame.
                if let Some(outbox) = world.resource_mut::<ClaimOutbox>()
                    && !outbox.claims.is_empty()
                {
                    let claims = std::mem::take(&mut outbox.claims);
                    st.history.set_claims(tick, claims);
                }
                // The tick into the capture ring (NETC-08): never allocates.
                let snap = std::mem::take(&mut st.reconciled)
                    && st.predict.last_report().max_position_error_m
                        > st.predict.config().smoothing.snap_distance_m;
                let (sync, predict, schema) = (&st.sync, &mut st.predict, &st.schema);
                st.capture.record(tick, snap, |w| {
                    w.f32(sync.lead_ms());
                    w.f32(sync.lead_target_ms());
                    w.f32(sync.time_dilation());
                    w.f64(sync.server_tick_estimate());
                    w.encoded(|b| {
                        frame
                            .write(None, b, schema)
                            .map_err(|_| euc_math::BitError::Overrun)
                    });
                    predict.capture_tick(&world, tick, w);
                });
                st.send = true;
            },
        );
        let (host, state) = (self.host.clone(), Arc::clone(&self.state));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetSend,
            SEND_ORDER,
            "netcode.client.send",
            move |_| {
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                if !std::mem::take(&mut st.send) {
                    return;
                }
                let Some(mut endpoint) = lock(host.endpoint(), "endpoint") else {
                    return;
                };
                let Some(conn) = server_connection(&endpoint) else {
                    return;
                };
                let st = &mut *st;
                st.message.clear();
                let none = TransportStats::default();
                let stats = endpoint.connection(conn).map_or(&none, |c| c.stats());
                match st.sender.encode_since(
                    &st.history,
                    stats,
                    &st.schema,
                    st.last_sent,
                    &mut st.message,
                ) {
                    Ok(SendOutcome { frames: 0, .. }) => {}
                    Ok(SendOutcome {
                        frames,
                        claims_dropped,
                    }) => {
                        if let Some(c) = endpoint.connections_mut().find(|c| c.id() == conn) {
                            match c.send(st.input, &st.message) {
                                Err(e) => tracing::warn!("netcode: input send failed: {e:?}"),
                                Ok(_) => {
                                    st.last_sent = st.history.newest_tick();
                                    if let Some(log) = &mut st.sent_log {
                                        let mut sent = sent_input(
                                            &st.message,
                                            &st.schema,
                                            frames,
                                            st.sync.server_tick_estimate(),
                                        );
                                        sent.claims_dropped = claims_dropped;
                                        log.push(sent);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => tracing::warn!("netcode: input encode failed: {e}"),
                }
            },
        );
        let (host, state) = (self.host.clone(), Arc::clone(&self.state));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Extract,
            DECAY_ORDER,
            "netcode.client.decay",
            move |ctx| {
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let Some(mut world) = lock(host.world(), "world") else {
                    return;
                };
                let st = &mut *st;
                st.decay.run(&mut world, ctx.frame.dt as f32);
                st.predict.interpolate(&mut world, ctx.frame.dt);
            },
        );
    }
}

/// A sent message's record, read back from its bytes (NETC-25, soak-only).
fn sent_input(message: &[u8], schema: &InputSchema, frames: usize, estimate: f64) -> SentInput {
    let mut sent = SentInput {
        frames: u32::try_from(frames).unwrap_or(u32::MAX),
        server_tick_estimate: estimate,
        ..SentInput::default()
    };
    let mut first = true;
    // Newest first; the record lists the claims oldest first.
    let read = crate::input::read_message(message, schema, |frame, extra| {
        if first {
            sent.newest = frame.tick;
            sent.buttons = frame.buttons;
            first = false;
        }
        if !extra.claims.is_empty() {
            sent.claims.push((frame.tick, extra.claims));
        }
        crate::input::Visit::Continue
    });
    if read.is_err() {
        tracing::warn!("netcode: a sent input message did not read back");
    }
    sent.claims.reverse();
    sent
}

/// A neutral frame for `tick`, keeping the buffers.
fn reset_frame(frame: &mut InputFrame, tick: u64) {
    let axes = frame.axes.len();
    frame.tick = tick;
    frame.buttons = 0;
    frame.edges.clear();
    frame.axes.clear();
    frame.axes.resize(axes, 0.0);
    frame.view = Default::default();
    frame.aim_assist = Default::default();
    frame.flags = Default::default();
}

/// The running client, shared with its plugin's callbacks. Each call locks netcode's state
/// (and the world where it says so); call between frames.
#[derive(Clone)]
pub struct NetcodeClient {
    state: Arc<Mutex<ClientState>>,
    world: Arc<Mutex<World>>,
    endpoint: Arc<Mutex<Endpoint>>,
}

impl std::fmt::Debug for NetcodeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetcodeClient").finish_non_exhaustive()
    }
}

impl NetcodeClient {
    /// Clock sync as it stands.
    pub fn clock_sync(&self) -> Option<ClockSync> {
        Some(lock(&self.state, "netcode")?.sync.clone())
    }

    /// The job modes of the pools the client's last held tick and last predicted tick stepped
    /// physics on: the world's `SimJobs` pool (NETC-56). `None` before the first of each.
    pub fn physics_pool_modes(&self) -> (Option<JobMode>, Option<JobMode>) {
        lock(&self.state, "netcode").map_or((None, None), |st| {
            (
                st.predict.held_pool_mode(),
                st.predict.predicted_pool_mode(),
            )
        })
    }

    pub fn step_counts(&self) -> StepCounts {
        lock(&self.state, "netcode").map_or_else(StepCounts::default, |s| s.counts)
    }

    /// Turns the send record on or off (NETC-25, for a soak): off, nothing is recorded.
    pub fn set_send_record(&self, on: bool) {
        if let Some(mut st) = lock(&self.state, "netcode") {
            match (on, st.sent_log.is_some()) {
                (true, false) => st.sent_log = Some(Vec::new()),
                (false, true) => st.sent_log = None,
                _ => {}
            }
        }
    }

    /// Moves the messages sent since the last drain into `out`.
    pub fn drain_send_record(&self, out: &mut Vec<SentInput>) {
        if let Some(mut st) = lock(&self.state, "netcode")
            && let Some(log) = &mut st.sent_log
        {
            out.append(log);
        }
    }

    /// The newest predicted tick.
    pub fn newest_tick(&self) -> Option<u64> {
        lock(&self.state, "netcode")?.predict.newest_tick()
    }

    /// The last `seconds` (all it holds when `None`) of the capture ring as an `.mnetcap` file
    /// (NETC-08). The engine never sends it anywhere: uploading a capture, and asking the player
    /// first, is the game's bug-report flow.
    pub fn capture(&self, seconds: Option<f64>) -> Result<Vec<u8>, NetcodeError> {
        let st = lock(&self.state, "netcode").ok_or_else(|| poisoned_error("netcode"))?;
        st.capture
            .write(seconds, env!("CARGO_PKG_VERSION"))
            .map_err(|e| NetcodeError::Plugin(format!("capture: {e}")))
    }

    /// The capture ring's counts, length and ticks held.
    pub fn capture_status(&self) -> Option<(CaptureStats, u16, usize)> {
        let st = lock(&self.state, "netcode")?;
        Some((st.capture.stats(), st.capture.seconds(), st.capture.len()))
    }

    /// Whether a recorded tick followed a reconcile that snapped; a bug-report flow reads it to
    /// offer a capture. `clear` resets it.
    pub fn snap_seen(&self, clear: bool) -> bool {
        lock(&self.state, "netcode").is_some_and(|mut st| {
            let seen = st.capture.snap_seen();
            if clear {
                st.capture.clear_snap_seen();
            }
            seen
        })
    }

    /// Applies the live settings ([`SETTING_KEYS`]): a new `netcode.capture_seconds`
    /// reallocates the capture ring once, now, and drops what it held, and returns whether it
    /// did; the interpolation delay bounds and extrapolation caps go to the world's
    /// [`InterpolationClock`] (NETC-46).
    pub fn apply_settings(&self, values: &Resolved) -> bool {
        let Some(mut st) = lock(&self.state, "netcode") else {
            return false;
        };
        let interpolation = lock(&self.world, "world")
            .and_then(|w| w.resource::<InterpolationClock>().map(|c| *c.config()))
            .unwrap_or_default();
        let mut config = NetcodeConfig {
            capture_seconds: st.capture.seconds(),
            interpolation,
            ..NetcodeConfig::default()
        };
        config.apply_settings(values);
        // A multiplied type is drawn delay × multiplier behind: a live ceiling stays within the
        // history, as the plugin's construction requires of the configured one (NETC-46), and
        // within every multiplied type's buffer (review R2): held down, counted.
        let i = &mut config.interpolation;
        let ceiling = st.predict.delay_ceiling_ms();
        let clamped = i.delay_max_ms > ceiling;
        i.delay_max_ms = i.delay_max_ms.min(ceiling);
        i.delay_min_ms = i.delay_min_ms.min(i.delay_max_ms);
        if let Some(mut world) = lock(&self.world, "world")
            && let Some(clock) = world.resource_mut::<InterpolationClock>()
        {
            if clamped {
                clock.note_delay_clamped();
            }
            clock.set_config(config.interpolation);
        }
        st.capture.set_seconds(config.capture_seconds)
    }

    /// Input history and redundancy, for tools: the newest frame's tick, the acked tick and the
    /// redundancy the sender would use now.
    pub fn input_status(&self) -> Option<(Option<u64>, Option<u64>, usize)> {
        let st = lock(&self.state, "netcode")?;
        let endpoint = lock(&self.endpoint, "endpoint")?;
        let none = TransportStats::default();
        let stats = server_connection(&endpoint)
            .and_then(|c| endpoint.connection(c))
            .map_or(&none, |c| c.stats());
        let redundancy = st.sender.redundancy(stats);
        Some((
            st.history.newest_tick(),
            st.history.acked_through(),
            redundancy,
        ))
    }

    /// Runs `f` on the predictor, the world and the input history: netcode's state, then the
    /// world, locked.
    pub fn inspect<R>(
        &self,
        f: impl FnOnce(&mut PredictionClient, &mut World, &InputHistory) -> R,
    ) -> Option<R> {
        let mut st = lock(&self.state, "netcode")?;
        let mut world = lock(&self.world, "world")?;
        let st = &mut *st;
        Some(f(&mut st.predict, &mut world, &st.history))
    }
}

// ---------- server ----------

/// Each connection's frame for the tick being simulated, and the host's: a world resource the
/// server's prediction systems read, reused tick to tick.
///
/// The take clears every map and fills them for the transport connections. A local seat
/// ([`crate::LocalSeats`], BEH-10) gets its frame in `by_connection` from the game's world
/// schedule after the take and before [`SERVER_BEFORE`]; it has no view, claims or stats.
/// Seats sort after every client.
#[derive(Debug, Default)]
pub struct ServerInputs {
    pub tick: u64,
    pub by_connection: BTreeMap<ConnectionId, InputFrame>,
    /// Each connection's view time for this tick, checked by the [`LagCompensator`] (NETC-06).
    pub views: BTreeMap<ConnectionId, ShotView>,
    /// Each connection's hit claims with this tick's frame (NETC-06), once each.
    pub claims: BTreeMap<ConnectionId, FrameClaims>,
    /// Each connected client's input-buffer counters after this tick's take, for anti-cheat
    /// (ACHT-04): cumulative counts (flooded, malformed, ahead of the window, forged flags,
    /// resync-sized timing reports), updated in place; an entry goes when its client leaves.
    pub stats: BTreeMap<ConnectionId, crate::InputBufferStats>,
    /// Each connected client's input timing at this tick's take (NETC-25, reported).
    pub timing: BTreeMap<ConnectionId, TakenTiming>,
    /// Set by a soak to record each client's input arrivals (NETC-25): off by default, so a
    /// server records and allocates nothing for it.
    pub trace_arrivals: bool,
    /// While `trace_arrivals` is on: each client's arrivals since the previous take, in order,
    /// replaced at every take.
    pub arrivals: BTreeMap<ConnectionId, Vec<crate::InputTraceEvent>>,
    /// The transport's poll time for this tick's frame, on the endpoint's clock in
    /// microseconds: every input read before this tick's take was received by then (NETC-25).
    pub poll_us: u64,
    pub host: Option<InputFrame>,
    /// Each connected client's late claims handed over at this take (NETC-25 PR 2): claims from
    /// frames that arrived after their tick ran synthesised, for gameplay to match to the shot
    /// the server already fired, for its verdict only. Replaced at every take.
    pub late_claims: BTreeMap<ConnectionId, Vec<crate::LateClaims>>,
    /// How long, in ticks after its tick, a late claim may still be matched: the rewind window
    /// (`netcode.max_rewind_ms` as [`crate::PredictionConfig::ring_ticks`]), 16 at 250 ms and
    /// 60 Hz.
    pub late_claim_ticks: u64,
}

impl euc_ecs::Resource for ServerInputs {}

/// A client's input at one take (NETC-25): whether its own frame was here, how early its first
/// copy arrived, and the buffer's target with its two parts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TakenTiming {
    pub tick: u64,
    /// The client's own frame (not a synthesised one).
    pub real: bool,
    /// The place of the frame's first kept copy in its message, 0 for the message's newest
    /// frame; at or past `CLAIM_REDUNDANCY` it carried no claims. `None` when synthesised.
    pub first_index: Option<u8>,
    /// The frame's tick less the server's tick when its first copy arrived; `None` when
    /// synthesised.
    pub margin_ticks: Option<f32>,
    pub target_ticks: f32,
    pub jitter_ticks: f32,
    pub late_bump_ticks: f32,
}

struct ServerState {
    buffers: BTreeMap<ConnectionId, ServerInputBuffer>,
    config: InputBufferConfig,
    schema: InputSchema,
    input: ChannelId,
    host: Option<Box<dyn InputSource>>,
    host_frame: InputFrame,
    poll_time: Arc<Mutex<NetInstant>>,
    tick_us: f64,
    /// The late-claim window in ticks (NETC-25 PR 2): the rewind window.
    late_claim_ticks: u64,
    /// Each connection's `(srtt_ms, rttvar_ms)` from its newest receive.
    rtt: BTreeMap<ConnectionId, (f32, f32)>,
    /// Each connection's hit confirms not yet acked (NETC-32).
    confirms: BTreeMap<ConnectionId, crate::ConfirmRing>,
    /// The last ticks' resolved hits, for `netcode_hit` (NETC-08): only with `tools`.
    #[cfg(feature = "tools")]
    hits: HitLog,
}

/// Ticks of resolved hits a server keeps for `netcode_hit`.
#[cfg(feature = "tools")]
pub const HIT_LOG_TICKS: usize = 120;
/// Rows a tick keeps; more are counted.
#[cfg(feature = "tools")]
pub const HIT_LOG_ROWS: usize = 32;

/// The server's last [`HIT_LOG_TICKS`] ticks of [`HitResolved`] rows, allocated once.
#[cfg(feature = "tools")]
#[derive(Debug)]
struct HitLog {
    ticks: Vec<(u64, usize)>,
    rows: Vec<Option<crate::HitResolved>>,
    dropped: u64,
}

#[cfg(feature = "tools")]
impl HitLog {
    fn new() -> Self {
        Self {
            ticks: vec![(u64::MAX, 0); HIT_LOG_TICKS],
            rows: vec![None; HIT_LOG_TICKS * HIT_LOG_ROWS],
            dropped: 0,
        }
    }

    fn put(&mut self, tick: u64, hits: &[crate::HitResolved]) {
        let k = (tick % HIT_LOG_TICKS as u64) as usize;
        let keep = hits.len().min(HIT_LOG_ROWS);
        self.dropped += (hits.len() - keep) as u64;
        for (slot, hit) in self.rows[k * HIT_LOG_ROWS..].iter_mut().zip(&hits[..keep]) {
            *slot = Some(*hit);
        }
        self.ticks[k] = (tick, keep);
    }

    fn at(&self, tick: u64) -> Option<Vec<crate::HitResolved>> {
        let k = (tick % HIT_LOG_TICKS as u64) as usize;
        let (t, n) = self.ticks[k];
        (t == tick).then(|| {
            self.rows[k * HIT_LOG_ROWS..k * HIT_LOG_ROWS + n]
                .iter()
                .flatten()
                .copied()
                .collect()
        })
    }
}

/// The server's half (dedicated or listen). Build it with [`NetcodeServerPlugin::new`] after
/// installing physics on the world, and add it with [`NetcodeServerPlugin::install`].
pub struct NetcodeServerPlugin {
    host: ReplicationHost,
    core: Arc<Mutex<ReplicationServer>>,
    state: Arc<Mutex<ServerState>>,
    hz: u32,
}

impl std::fmt::Debug for NetcodeServerPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetcodeServerPlugin")
            .field("hz", &self.hz)
            .finish_non_exhaustive()
    }
}

impl NetcodeServerPlugin {
    /// Adds [`SERVER_BEFORE`] and [`SERVER_AFTER`] to the world schedule around the physics
    /// step, and the [`ServerInputs`] resource. `poll_time` is the transport plugin's
    /// (`TransportPlugin::poll_time`). Refuses a replication plugin that is not a server, a world
    /// without physics or with physics in `StepMode::External` (it would never step), a layout
    /// without netcode's channel, and tick rates that differ.
    pub fn new(
        replication: &ReplicationPlugin,
        prediction: Prediction,
        schema: InputSchema,
        poll_time: Arc<Mutex<NetInstant>>,
        config: NetcodeConfig,
    ) -> Result<Self, NetcodeError> {
        let core = replication.server().ok_or_else(|| {
            NetcodeError::Plugin("the replication plugin does not run a server".to_string())
        })?;
        let hz = config.tick_hz()?;
        // Refuse a bad buffer config now rather than on the first connect.
        ServerInputBuffer::new(config.input_buffer, &schema)?;
        let host = replication.host().clone();
        let input = {
            let mut world = host.world().lock().map_err(|_| poisoned_error("world"))?;
            check_physics(&world, hz, Some(StepMode::Full))?;
            AgreedSettings::add_first_to(&mut world, physics_settings);
            let endpoint = host
                .endpoint()
                .lock()
                .map_err(|_| poisoned_error("endpoint"))?;
            let input = NetcodeChannels::from_layout(endpoint.layout(), &schema)?.input;
            check_inboxes(&endpoint, hz)?;
            let lag = LagCompensator::new(LagCompensationConfig {
                interp_delay_max_ms: config.interpolation.delay_max_ms,
                ..config.lag_compensation
            });
            check_rewind_window(&world, &lag)?;
            world.insert_resource(crate::SpawnKeyCheck {
                registered: host.registry().net_id::<crate::SpawnKey>().is_some(),
                unregistered_spawns: 0,
            });
            install_server_systems(&mut world, PredictionServer::new(prediction));
            world.insert_resource(lag);
            input
        };
        let axes = schema.axes().len();
        let state = ServerState {
            buffers: BTreeMap::new(),
            config: config.input_buffer,
            schema,
            input,
            host: None,
            host_frame: InputFrame::new(0, axes),
            poll_time,
            tick_us: 1e6 / f64::from(hz),
            late_claim_ticks: config.prediction.ring_ticks() as u64,
            rtt: BTreeMap::new(),
            confirms: BTreeMap::new(),
            #[cfg(feature = "tools")]
            hits: HitLog::new(),
        };
        Ok(Self {
            host,
            core,
            state: Arc::new(Mutex::new(state)),
            hz,
        })
    }

    /// A listen server's host input: its frame for each server tick.
    pub fn with_host_input(self, source: impl InputSource + 'static) -> Self {
        if let Ok(mut st) = self.state.lock() {
            st.host = Some(Box::new(source));
        }
        self
    }

    /// Checks the kernel's tick rate and the physics pool's job mode, then adds the plugin.
    pub fn install(&self, app: &mut App) -> Result<(), NetcodeError> {
        check_kernel(app, self.hz)?;
        check_physics_jobs(app, self.host.world())?;
        app.add_plugin(self)
            .map_err(|e| NetcodeError::Plugin(e.to_string()))
    }

    /// A handle on the running server, for tools and tests.
    pub fn handle(&self) -> NetcodeServer {
        NetcodeServer {
            state: Arc::clone(&self.state),
            world: Arc::clone(self.host.world()),
        }
    }
}

/// One connection's input buffer as tools see it.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerBufferStatus {
    pub occupancy_ticks: f32,
    pub target_ticks: f32,
    pub arrival_margin: Option<f64>,
    pub stats: crate::InputBufferStats,
    /// `(srtt_ms, rttvar_ms)` at the newest receive.
    pub rtt_ms: (f32, f32),
    /// Hit confirms held for it, not yet acked (NETC-32).
    pub confirms_pending: usize,
    /// Hit confirms dropped unacked, pushed out or too old: 0 at the gate's link.
    pub confirms_overflowed: u64,
}

/// The running server, shared with its plugin's callbacks. Each call locks netcode's state (and
/// the world where it says so); call between frames.
#[derive(Clone)]
pub struct NetcodeServer {
    state: Arc<Mutex<ServerState>>,
    world: Arc<Mutex<World>>,
}

impl std::fmt::Debug for NetcodeServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetcodeServer").finish_non_exhaustive()
    }
}

impl NetcodeServer {
    /// The connections with an input buffer, in order.
    pub fn connections(&self) -> Vec<ConnectionId> {
        lock(&self.state, "netcode")
            .map_or_else(Vec::new, |st| st.buffers.keys().copied().collect())
    }

    /// `conn`'s input buffer.
    pub fn buffer(&self, conn: ConnectionId) -> Option<ServerBufferStatus> {
        let st = lock(&self.state, "netcode")?;
        let b = st.buffers.get(&conn)?;
        Some(ServerBufferStatus {
            occupancy_ticks: b.occupancy_ticks(),
            target_ticks: b.target_ticks(),
            arrival_margin: b.arrival_margin(),
            stats: *b.stats(),
            rtt_ms: st.rtt.get(&conn).copied().unwrap_or_default(),
            confirms_pending: st.confirms.get(&conn).map_or(0, |r| r.len()),
            confirms_overflowed: st.confirms.get(&conn).map_or(0, |r| r.overflowed()),
        })
    }

    /// Runs `f` on the server's world, locked.
    pub fn inspect<R>(&self, f: impl FnOnce(&mut World) -> R) -> Option<R> {
        let mut world = lock(&self.world, "world")?;
        Some(f(&mut world))
    }

    /// The hits resolved at server tick `tick`, while the log holds it, and the rows dropped
    /// for a full tick so far. Only with `tools`.
    #[cfg(feature = "tools")]
    pub fn hits_at(&self, tick: u64) -> Option<(Vec<crate::HitResolved>, u64)> {
        let st = lock(&self.state, "netcode")?;
        Some((st.hits.at(tick)?, st.hits.dropped))
    }
}

/// The entities holding a `RigidBody`, sorted, into `out`.
fn bodied(world: &mut World, out: &mut Vec<Entity>) {
    out.clear();
    out.extend(
        world
            .query::<(Entity, &euc_physics::RigidBody)>()
            .iter(world)
            .map(|(e, _)| e),
    );
    out.sort_unstable_by_key(|e| e.to_bits());
}

/// The two prediction systems around the physics systems: the pawn and weapon step before
/// `physics.pose_colliders` (and so before sync in), the after list between the step and sync
/// out.
fn install_server_systems(world: &mut World, server: PredictionServer) {
    let server = Arc::new(Mutex::new(server));
    world.insert_resource(ServerInputs::default());
    if world.resource::<crate::LocalSeats>().is_none() {
        world.insert_resource(crate::LocalSeats::default());
    }
    let access: &'static [&'static str] = &[PHYSICS_ACCESS, TRANSFORM_ACCESS];
    let before = Arc::clone(&server);
    // The entities with a `RigidBody` before and after the step, kept so a tick allocates nothing.
    let (mut had, mut has) = (Vec::<Entity>::new(), Vec::<Entity>::new());
    // The pawn and weapon step runs before physics' sync in, as a client's prediction does
    // (NETC-20): the bodies it moves, and the colliders posed from them after
    // `physics.pose_colliders`, reach physics at this tick's pose, so the step and its rewind
    // slot hold it. Live queries in the step see the world as the last physics step left it.
    world.add_system_before(
        POSE_COLLIDERS,
        SystemDesc {
            name: SERVER_BEFORE,
            reads: &[],
            writes: access,
        },
        move |world: &mut World| {
            let Some(mut server) = lock(&before, "prediction") else {
                return;
            };
            let Some(inputs) = world.remove_resource::<ServerInputs>() else {
                return;
            };
            bodied(world, &mut had);
            server.run_before_physics_with(world, &inputs);
            world.insert_resource(inputs);
            // The first-step rule (NETC-22): a body the step adds, by spawning an entity under
            // a key or not, or by giving an entity a `RigidBody`, is made at this tick's sync
            // in and held out of this tick's physics step. It is first stepped next tick, as
            // on the client that predicts it. An entity that already had a body is not held.
            bodied(world, &mut has);
            if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
                for &e in &has {
                    if had
                        .binary_search_by_key(&e.to_bits(), |b| b.to_bits())
                        .is_err()
                        && physics.body_of(e).is_none()
                    {
                        physics.hold_first_step(e);
                    }
                }
            }
        },
    );
    world.add_system_between(
        STEP,
        SYNC_OUT,
        SystemDesc {
            name: SERVER_AFTER,
            reads: &[],
            writes: access,
        },
        move |world: &mut World| {
            let Some(mut server) = lock(&server, "prediction") else {
                return;
            };
            let Some(inputs) = world.remove_resource::<ServerInputs>() else {
                return;
            };
            server.run_after_physics_with(world, &inputs);
            world.insert_resource(inputs);
        },
    );
}

impl EnginePlugin for NetcodeServerPlugin {
    fn name(&self) -> &'static str {
        NETCODE_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[REPLICATION_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        let (host, state) = (self.host.clone(), Arc::clone(&self.state));
        let core = Arc::clone(&self.core);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RECEIVE_ORDER,
            "netcode.server.receive",
            move |ctx| {
                // The core is not used here; it is locked first all the same, for the order.
                let Some(_core) = lock(&core, "server") else {
                    return;
                };
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let Some(endpoint) = lock(host.endpoint(), "endpoint") else {
                    return;
                };
                let Some(events) = lock(host.events(), "events") else {
                    return;
                };
                log_layout_mismatch(&events, &endpoint);
                let st = &mut *st;
                for (conn, _) in &events.disconnected {
                    st.buffers.remove(conn);
                }
                for conn in &events.connected {
                    match ServerInputBuffer::new(st.config, &st.schema) {
                        Ok(b) => {
                            st.buffers.insert(*conn, b);
                        }
                        Err(e) => tracing::warn!("netcode: no input buffer: {e}"),
                    }
                }
                let now = st.poll_time.lock().map(|t| *t).ok();
                let tick = ctx.tick.0;
                for msg in events.messages.iter().filter(|m| m.channel == st.input) {
                    // This frame's poll is the start of `tick` on the grid.
                    let behind_us = now.map_or(0.0, |now| {
                        now.as_micros()
                            .saturating_sub(msg.packet.received_at.as_micros())
                            as f64
                    });
                    let arrival = tick as f64 - behind_us / st.tick_us;
                    if let Some(buffer) = st.buffers.get_mut(&msg.connection) {
                        buffer.set_trace_received_us(msg.packet.received_at.as_micros());
                        buffer.receive(&msg.payload, arrival, tick);
                    }
                }
                // Each connection's round trip, for the lag compensator's ceiling.
                st.rtt.retain(|c, _| st.buffers.contains_key(c));
                for conn in st.buffers.keys() {
                    if let Some(c) = endpoint.connection(*conn) {
                        let stats = c.stats();
                        st.rtt.insert(*conn, (stats.srtt_ms, stats.rttvar_ms));
                    }
                }
            },
        );
        let (host, state) = (self.host.clone(), Arc::clone(&self.state));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            NETCODE_TICK_ORDER,
            "netcode.server.take",
            move |ctx| {
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let Some(mut world) = lock(host.world(), "world") else {
                    return;
                };
                let st = &mut *st;
                let tick = ctx.tick.0;
                // Taken out while the inputs are filled, and put back.
                let mut lag = world.remove_resource::<LagCompensator>();
                let Some(inputs) = world.resource_mut::<ServerInputs>() else {
                    if let Some(lag) = lag {
                        world.insert_resource(lag);
                    }
                    return;
                };
                inputs.tick = tick;
                inputs.by_connection.clear();
                inputs.views.clear();
                inputs.claims.clear();
                // Updated in place, and a connection's entry goes when it leaves.
                inputs.stats.retain(|conn, _| st.buffers.contains_key(conn));
                inputs
                    .timing
                    .retain(|conn, _| st.buffers.contains_key(conn));
                let trace = inputs.trace_arrivals;
                if trace {
                    inputs
                        .arrivals
                        .retain(|conn, _| st.buffers.contains_key(conn));
                } else {
                    inputs.arrivals.clear();
                }
                inputs.poll_us = st.poll_time.lock().map_or(0, |t| t.as_micros());
                inputs.late_claim_ticks = st.late_claim_ticks;
                inputs
                    .late_claims
                    .retain(|conn, _| st.buffers.contains_key(conn));
                for (conn, buffer) in &mut st.buffers {
                    let late = inputs.late_claims.entry(*conn).or_default();
                    late.clear();
                    buffer.drain_late_claims(late);
                    if trace {
                        let out = inputs.arrivals.entry(*conn).or_default();
                        out.clear();
                        buffer.drain_trace(out);
                    }
                    buffer.set_trace(trace);
                    match buffer.take(tick) {
                        Ok(taken) => {
                            if let Some(lag) = &mut lag {
                                let (srtt_ms, rttvar_ms) =
                                    st.rtt.get(conn).copied().unwrap_or_default();
                                let measure = ViewMeasure {
                                    srtt_ms,
                                    rttvar_ms,
                                    arrival_lead_ticks: buffer.arrival_margin(),
                                    buffer_target_ticks: f64::from(buffer.target_ticks()),
                                };
                                let view = lag.observe(
                                    *conn,
                                    tick,
                                    buffer.taken_view_time(tick),
                                    &measure,
                                    matches!(taken, TakenInput::Synthesized(_)),
                                );
                                inputs.views.insert(*conn, view);
                            }
                            inputs.by_connection.insert(*conn, taken.frame().clone());
                            if !buffer.taken_claims().is_empty() {
                                inputs.claims.insert(*conn, *buffer.taken_claims());
                            }
                        }
                        Err(e) => tracing::warn!("netcode: input take: {e}"),
                    }
                    *inputs.stats.entry(*conn).or_default() = *buffer.stats();
                    inputs.timing.insert(
                        *conn,
                        TakenTiming {
                            tick,
                            real: buffer.taken_first_index().is_some(),
                            first_index: buffer.taken_first_index(),
                            margin_ticks: buffer.taken_margin(),
                            target_ticks: buffer.target_ticks(),
                            jitter_ticks: buffer.jitter_ticks(),
                            late_bump_ticks: buffer.late_bump_ticks(),
                        },
                    );
                }
                inputs.host = match &mut st.host {
                    Some(source) => {
                        reset_frame(&mut st.host_frame, tick);
                        let req = InputRequest {
                            predicted_tick: tick,
                            local_tick: tick,
                        };
                        if !source.fill(&req, &mut st.host_frame) {
                            reset_frame(&mut st.host_frame, tick);
                        }
                        st.host_frame.tick = tick;
                        Some(st.host_frame.quantized(&st.schema))
                    }
                    None => None,
                };
                if let Some(mut lag) = lag {
                    lag.retain(|c| st.buffers.contains_key(&c));
                    world.insert_resource(lag);
                }
            },
        );
        let state = Arc::clone(&self.state);
        let core = Arc::clone(&self.core);
        let host = self.host.clone();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetSend,
            SEND_ORDER,
            "netcode.server.report",
            move |ctx| {
                let Some(mut core) = lock(&core, "server") else {
                    return;
                };
                let Some(mut st) = lock(&state, "netcode") else {
                    return;
                };
                let st = &mut *st;
                let now = ctx.tick.0;
                // The tick's fire events (NETC-32) and resolved hits.
                let outcomes = match lock(host.world(), "world") {
                    Some(world) => {
                        // Into the tools' log (NETC-08).
                        #[cfg(feature = "tools")]
                        {
                            let hits = world.read_events::<crate::HitResolved>();
                            st.hits.put(now, &hits);
                        }
                        world.read_events::<crate::FireOutcome>()
                    }
                    None => Vec::new(),
                };
                st.confirms.retain(|c, _| st.buffers.contains_key(c));
                for (conn, ring) in &mut st.confirms {
                    ring.settle(core.slot_acked_tick(*conn), now);
                }
                for o in &outcomes {
                    if !st.buffers.contains_key(&o.shooter) {
                        continue;
                    }
                    // A hit counts only on a target the shooter's client has in view (the
                    // NETC-32 ruling's leak bound): relevant to it as of the last send.
                    let confirm = o.confirm(|net| core.is_relevant(o.shooter, net));
                    st.confirms
                        .entry(o.shooter)
                        .or_default()
                        .push(confirm, o.tick);
                }
                // Ticks the server's kernel dropped after a stall (NETC-54): each puts its tick one
                // further behind its clients' estimate, so they take it out of their lead.
                let dropped = ctx.clock.dropped_ticks() as u16;
                for (conn, buffer) in &mut st.buffers {
                    let mut report = buffer.timing_report(now);
                    report.server_ticks_dropped = dropped;
                    if let Some(ring) = st.confirms.get_mut(conn) {
                        ring.fill(&mut report.confirms, now);
                    }
                    if let Err(e) = send_timing_report(&mut core, *conn, &report) {
                        tracing::debug!("netcode: no timing report for {conn:?}: {e}");
                    }
                }
            },
        );
    }
}
