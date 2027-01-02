//! The server's anti-cheat kernel plugin (ACHT-10): the validators and the integrity monitor in
//! the server loop, beside replication and netcode.
//!
//! [`AntiCheatServerPlugin`] owns an [`AntiCheatServer`] (the validators the game registers and
//! the case book) and an [`IntegrityMonitor`]:
//!
//! - **`NetReceive`, after replication's and netcode's receive.**
//!   - A connection that closed leaves the monitor.
//!   - Each connection whose replication `Hello` has passed, seen for the first time, joins the
//!     monitor (`connect`, once per transport connection) and is sent a `Policy` carrying the
//!     server's `anticheat.heartbeat_s`, which the client heartbeats at.
//!   - The `anticheat` channel's messages: an `Attest` is judged at once and a `Heartbeat` is
//!     queued for the tick. Messages that do not decode, that come from a connection under
//!     notice or that only a server sends are counted and dropped. None is a disconnect on its
//!     own: the monitor's window covers a client that sends nothing useful.
//!   - Each connection's transport counters go into [`ConnectionTransportStats`] for the
//!     input validator (`Info`-only evidence).
//!   - A connection under notice is disconnected (`DisconnectReason::Kicked`) once its `Notice`
//!     is acked, or after a grace of four smoothed round trips (at least 250 ms, at most 2 s).
//! - **`Tick`, after the world schedule (order 10).** The validators run with the connected set
//!   (transport's connections and the live local seats), then the monitor steps: the queued
//!   heartbeats count before anyone is judged, so a server stall flags nobody.
//! - **`NetSend`, before netcode's and replication's send.** Each verdict's event is filed
//!   through the same rate limit and case book as a validator's ([`AntiCheatServer::file`]); a
//!   verdict with `disconnect` sends the client a `Notice` with the reason, so the player can be
//!   told to repair the install, and starts the grace.
//!
//! The monitor's clock is transport's poll time, monotonic; this crate still reads no clock.
//! Local seats (BEH-10) never join the monitor: they have no client process to attest, so they
//! get no `Policy`, no verdict, no `Notice` and no disconnect, and a validator's finding on one
//! goes to the seat tally, never a case.
//!
//! **One tick.** The plugin ticks the validators with netcode's `ServerInputs::tick`, once per
//! server tick, and nothing else can: the handle gives the scheduler out read-only
//! ([`AntiCheatHandle::server`]) and the case book alone mutably.
//!
//! **Settings.** [`AntiCheatServerConfig::from_values`] reads every key in [`LIVE_SETTING_KEYS`]
//! once, when the plugin is built; a change applies at the next server start, and every key is
//! marked `restart` in the catalogue ([`RESTART_SETTING_KEYS`]). The match id is the host's, at build and through
//! [`AntiCheatHandle::begin_match`]; the plugin never invents one.
//!
//! **Internal failure.** A poisoned lock logs an error, counts in
//! `anticheat.integrity.internal_errors` and skips the callback, so the plugin stops kicking
//! rather than kicking everyone; new connections then get no `Signed` stamp.
//!
//! Lock order, in every callback: the replication core, then this plugin's state, then the
//! world, then the endpoint, then the events, as netcode's.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_diagnostics::Metrics;
use euc_ecs::World;
use euc_input::InputSchema;
use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_netcode::{LocalSeats, ServerInputs};
use euc_reflect::settings::Values;
use euc_replication::{ReplicationHost, ReplicationPlugin, ReplicationServer, REPLICATION_PLUGIN};
use euc_transport::{
    AckState, ChannelId, ConnectionId, DisconnectReason, Endpoint, MessageId, NetInstant,
};

use crate::integrity::{
    AcceptedManifests, Heartbeat, IntegrityChannels, IntegrityCounts, IntegrityLayoutError,
    IntegrityMessage, IntegrityMonitor, IntegrityNotice, IntegrityOutcome, IntegrityPolicy,
    IntegrityStamp, IntegrityVerdict, MAX_INTEGRITY_MESSAGE,
};
use crate::{
    AntiCheatServer, AntiCheatSettings, CaseBook, CheckCounters, ConnectionTransportStats,
    FireRateValidator, InputLimits, InputValidator, LosSampler, LosStats, MatchId,
    MovementValidator, RpcRejectionCounter, ServerValidator, SubjectId, TransportEvidence,
    UnknownAxis, UnmatchedClaimValidator, ViolationEvent,
};

/// The plugin's name in the kernel.
pub const ANTICHEAT_PLUGIN: &str = "euc.anticheat";
/// Every `anticheat.*` setting the plugin's server loop reads (ACHT-10): the scheduler's rate
/// limit, the case policy, the engine validators' thresholds and the integrity policy. All are
/// read once, by [`AntiCheatServerConfig::from_values`]. The visibility keys are not here: the
/// game installs the visibility policy itself (`install_visibility`).
pub const LIVE_SETTING_KEYS: [&str; 21] = [
    "anticheat.movement_slack",
    "anticheat.los_sample_n",
    "anticheat.los_max_per_tick",
    "anticheat.model_threshold",
    "anticheat.integrity_required",
    "anticheat.heartbeat_s",
    "anticheat.auto_restrict",
    "anticheat.event_interval_s",
    "anticheat.strike_window_s",
    "anticheat.view_strikes",
    "anticheat.stick_slack",
    "anticheat.stick_count",
    "anticheat.ahead_count",
    "anticheat.tap_strikes",
    "anticheat.flood_allowance",
    "anticheat.max_synth_ratio",
    "anticheat.synth_window_s",
    "anticheat.warmup_s",
    "anticheat.rpc_rate_strikes",
    "anticheat.unmatched_window_s",
    "anticheat.unmatched_share",
];
/// The keys marked `restart: true`: all of them. Each is read once, when the plugin is built,
/// so a change applies at the next server start; there is no reload path. For the integrity
/// keys that is also required: the client is sent the interval at connect and the monitor's
/// window must match it.
pub const RESTART_SETTING_KEYS: [&str; 21] = LIVE_SETTING_KEYS;

/// After netcode's receive (20), which is after replication's (10).
const RECEIVE_ORDER: i32 = 30;
/// After the world schedule (order 0) and netcode's tick (-10).
const TICK_ORDER: i32 = 10;
/// Before netcode's send (-20) and replication's (-10), so a `Notice` leaves this frame.
const SEND_ORDER: i32 = -30;
/// The grace before a kick when the `Notice` is not acked: four smoothed round trips, clamped.
const MIN_GRACE_MS: u64 = 250;
const MAX_GRACE_MS: u64 = 2000;
/// Events kept for [`AntiCheatHandle::take_events`] when the host does not take them; the
/// oldest go first. Every event is in the case book whether or not it is kept here.
const MAX_KEPT_EVENTS: usize = 4096;

/// Why the plugin was refused.
#[derive(Debug, thiserror::Error)]
pub enum AntiCheatPluginError {
    #[error("the replication plugin does not run a server")]
    NotServer,
    #[error(transparent)]
    Layout(#[from] IntegrityLayoutError),
    /// Integrity is required, no manifest is accepted and dev builds are refused: every client
    /// would be disconnected.
    #[error("integrity is required and no build manifest is accepted")]
    NoManifests,
    /// The validators would measure speeds and windows over the wrong time, and report honest players.
    #[error("the server ticks at {kernel} Hz and AntiCheatServerConfig::tick_rate is {config}; set it to {kernel}")]
    TickRate { kernel: u32, config: u32 },
    #[error("the {0} lock is poisoned")]
    Poisoned(&'static str),
    #[error("{0}")]
    Kernel(String),
}

/// What the server plugin starts with.
#[derive(Debug)]
#[non_exhaustive]
pub struct AntiCheatServerConfig {
    /// The host's match: cases are filed under it. Never invented here.
    pub match_id: MatchId,
    /// The server's tick rate, for the validators' per-second windows. It must be the kernel's:
    /// [`AntiCheatServerPlugin::install`] refuses another.
    pub tick_rate: u32,
    /// The module's settings, read once: see [`LIVE_SETTING_KEYS`].
    pub settings: AntiCheatSettings,
    /// The manifests of the client builds this server accepts (one per client platform
    /// package, and both builds during a client patch). The host reads them from its image and
    /// passes them in; this crate does no file IO.
    pub accepted: AcceptedManifests,
    /// Editor, PIE and dev servers accept a dev attestation. Only a `tools` build has it; it is
    /// never read from a setting.
    #[cfg(feature = "tools")]
    pub accept_dev: bool,
    /// The case book to file into; its policy is the settings' (`auto_restrict`,
    /// `model_threshold`) unless the host replaces it.
    pub cases: CaseBook,
}

impl AntiCheatServerConfig {
    /// The defaults of every setting.
    pub fn new(match_id: MatchId, tick_rate: u32, accepted: AcceptedManifests) -> Self {
        Self::from_settings(match_id, tick_rate, AntiCheatSettings::default(), accepted)
    }

    /// Reads [`LIVE_SETTING_KEYS`] from the game's resolved values.
    pub fn from_values(
        match_id: MatchId,
        tick_rate: u32,
        values: &Values,
        accepted: AcceptedManifests,
    ) -> Self {
        Self::from_settings(
            match_id,
            tick_rate,
            AntiCheatSettings::from_values(values),
            accepted,
        )
    }

    pub fn from_settings(
        match_id: MatchId,
        tick_rate: u32,
        settings: AntiCheatSettings,
        accepted: AcceptedManifests,
    ) -> Self {
        Self {
            match_id,
            tick_rate,
            settings,
            accepted,
            #[cfg(feature = "tools")]
            accept_dev: false,
            cases: CaseBook::new(settings.case_policy()),
        }
    }

    fn policy(&self) -> IntegrityPolicy {
        #[allow(unused_mut)]
        let mut policy = IntegrityPolicy::from_settings(&self.settings);
        #[cfg(feature = "tools")]
        {
            policy.accept_dev = self.accept_dev;
        }
        policy
    }
}

/// The engine's validators, built from the settings: what
/// [`AntiCheatServerPlugin::register_engine_validators`] registers, in this order. The fields
/// are public so a host can read or adjust one before it registers them itself.
#[derive(Debug)]
pub struct EngineValidators {
    pub input: InputValidator,
    pub rpc: RpcRejectionCounter,
    pub movement: MovementValidator,
    pub fire: FireRateValidator,
    pub unmatched: UnmatchedClaimValidator,
    pub los: LosSampler,
}

/// What the engine validators share with the host.
#[derive(Clone, Debug)]
pub struct EngineChecks {
    /// The movement, fire and unmatched-claim counters.
    pub counters: Arc<CheckCounters>,
    /// The line-of-sight sampler's counts.
    pub los: Arc<Mutex<LosStats>>,
}

impl EngineValidators {
    /// `limits` is the mode's data (stick pairs and view caps); a stick naming an axis the
    /// schema does not have is refused.
    pub fn from_settings(
        settings: &AntiCheatSettings,
        schema: &InputSchema,
        limits: InputLimits,
    ) -> Result<Self, UnknownAxis> {
        let counters = Arc::new(CheckCounters::default());
        Ok(Self {
            input: InputValidator::new(limits, settings.input_thresholds(), schema)?,
            rpc: RpcRejectionCounter::new(settings.rpc_thresholds()),
            movement: MovementValidator::new(settings.movement_slack, Arc::clone(&counters)),
            fire: FireRateValidator::new(Arc::clone(&counters)),
            unmatched: UnmatchedClaimValidator::new(
                settings.unmatched_thresholds(),
                Arc::clone(&counters),
            ),
            los: LosSampler::new(settings.los_sample_n, settings.los_max_per_tick),
        })
    }

    pub fn checks(&self) -> EngineChecks {
        EngineChecks {
            counters: Arc::clone(self.movement.counters()),
            los: self.los.stats_handle(),
        }
    }
}

/// The plugin's own counts, beside the monitor's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntegrityWireCounts {
    /// `Policy` messages sent: one per connection whose `Hello` passed.
    pub policies_sent: u64,
    /// `Notice` messages sent before a disconnect.
    pub notices_sent: u64,
    /// Connections disconnected for integrity.
    pub kicks: u64,
    /// Kicks that waited out the grace rather than the `Notice`'s ack.
    pub kicks_unacked: u64,
    /// Messages that did not decode.
    pub malformed: u64,
    /// `Policy` or `Notice` messages from a client.
    pub wrong_direction: u64,
    /// Messages from a connection under notice.
    pub after_notice: u64,
    /// Messages on the channel from a connection whose `Hello` had not passed.
    pub before_hello: u64,
    /// Sends the endpoint refused.
    pub send_failures: u64,
    /// Events dropped from the kept list because the host did not take them.
    pub events_dropped: u64,
}

/// A connection under notice.
#[derive(Clone, Copy, Debug)]
struct Notice {
    message: Option<MessageId>,
    since_ms: u64,
    grace_ms: u64,
}

struct ServerState {
    ac: AntiCheatServer,
    settings: AntiCheatSettings,
    monitor: IntegrityMonitor,
    channel: ChannelId,
    poll_time: Arc<Mutex<NetInstant>>,
    /// Connections that joined the monitor, until they close.
    watched: BTreeSet<ConnectionId>,
    /// Connections under notice, until they close.
    notices: BTreeMap<ConnectionId, Notice>,
    heartbeats: Vec<(SubjectId, Heartbeat)>,
    verdicts: Vec<IntegrityVerdict>,
    /// Transport's connected set and the live seats, sorted, refreshed each receive.
    connected: Vec<ConnectionId>,
    events: VecDeque<ViolationEvent>,
    counts: IntegrityWireCounts,
    now_ms: u64,
    buf: Vec<u8>,
    last_tick: Option<u64>,
}

/// The server's anti-cheat plugin; see the module docs. Add it after replication (and netcode,
/// whose `ServerInputs` the input validator reads).
pub struct AntiCheatServerPlugin {
    /// [`AntiCheatServerConfig::tick_rate`], held to the kernel\'s by [`Self::install`].
    tick_rate: u32,
    host: ReplicationHost,
    core: Arc<Mutex<ReplicationServer>>,
    state: Arc<Mutex<ServerState>>,
    errors: Arc<AtomicU64>,
}

impl std::fmt::Debug for AntiCheatServerPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntiCheatServerPlugin")
            .finish_non_exhaustive()
    }
}

/// Locks, or counts an internal error and gives `None`: the callback is skipped, so nothing
/// is judged or kicked on state that may be half written.
fn lock<'a, T>(m: &'a Mutex<T>, what: &str, errors: &AtomicU64) -> Option<MutexGuard<'a, T>> {
    match m.lock() {
        Ok(g) => Some(g),
        Err(_) => {
            errors.fetch_add(1, Ordering::Relaxed);
            tracing::error!("anticheat skipped a frame: the {what} lock is poisoned");
            None
        }
    }
}

fn subject(conn: ConnectionId) -> SubjectId {
    SubjectId::Connection(conn.0)
}

fn notice_for(outcome: IntegrityOutcome) -> IntegrityNotice {
    match outcome {
        // Coarse on purpose: which digest failed stays in the case.
        IntegrityOutcome::Mismatch(_) => IntegrityNotice::BuildMismatch,
        IntegrityOutcome::DevRefused => IntegrityNotice::DevRefused,
        IntegrityOutcome::NotAttested => IntegrityNotice::NotAttested,
        // `Ok` and `DevAccepted` never disconnect; a stopped heartbeat is all that is left.
        IntegrityOutcome::HeartbeatStopped
        | IntegrityOutcome::Ok
        | IntegrityOutcome::DevAccepted => IntegrityNotice::HeartbeatStopped,
    }
}

fn now_ms(poll_time: &Mutex<NetInstant>) -> Option<u64> {
    poll_time.lock().ok().map(|t| t.as_micros() / 1000)
}

impl AntiCheatServerPlugin {
    /// Refuses a replication plugin that is not a server, a layout without the `anticheat`
    /// channel ([`crate::integrity::anticheat_channels`]), and a config that requires integrity
    /// while accepting no manifest and no dev build. `poll_time` is the transport plugin's
    /// (`TransportPlugin::poll_time`).
    pub fn new(
        replication: &ReplicationPlugin,
        poll_time: Arc<Mutex<NetInstant>>,
        config: AntiCheatServerConfig,
    ) -> Result<Self, AntiCheatPluginError> {
        let core = replication
            .server()
            .ok_or(AntiCheatPluginError::NotServer)?;
        let host = replication.host().clone();
        let channel = {
            let endpoint = host
                .endpoint()
                .lock()
                .map_err(|_| AntiCheatPluginError::Poisoned("endpoint"))?;
            IntegrityChannels::from_layout(endpoint.layout())?.anticheat
        };
        let policy = config.policy();
        #[cfg(feature = "tools")]
        let refuses_dev = !config.accept_dev;
        #[cfg(not(feature = "tools"))]
        let refuses_dev = true;
        if policy.required && config.accepted.is_empty() && refuses_dev {
            return Err(AntiCheatPluginError::NoManifests);
        }
        let ac = AntiCheatServer::new(
            config.match_id,
            config.tick_rate,
            config.settings.event_interval_s,
            config.cases,
        );
        let state = ServerState {
            ac,
            settings: config.settings,
            monitor: IntegrityMonitor::new(policy, config.accepted),
            channel,
            poll_time,
            watched: BTreeSet::new(),
            notices: BTreeMap::new(),
            heartbeats: Vec::new(),
            verdicts: Vec::new(),
            connected: Vec::new(),
            events: VecDeque::new(),
            counts: IntegrityWireCounts::default(),
            now_ms: 0,
            buf: Vec::with_capacity(MAX_INTEGRITY_MESSAGE),
            last_tick: None,
        };
        Ok(Self {
            host,
            core,
            tick_rate: config.tick_rate,
            state: Arc::new(Mutex::new(state)),
            errors: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Adds a validator; it runs after those registered before it.
    pub fn register_validator(&self, v: Box<dyn ServerValidator>) {
        if let Some(mut st) = lock(&self.state, "anticheat", &self.errors) {
            st.ac.register_validator(v);
        }
    }

    /// Registers the engine's validators with the plugin's settings: input, RPC, movement,
    /// fire rate, unmatched claims and line of sight, in that order.
    pub fn register_engine_validators(
        &self,
        schema: &InputSchema,
        limits: InputLimits,
    ) -> Result<EngineChecks, AntiCheatPluginError> {
        let mut st = self
            .state
            .lock()
            .map_err(|_| AntiCheatPluginError::Poisoned("anticheat"))?;
        let v = EngineValidators::from_settings(&st.settings, schema, limits)
            .map_err(|e| AntiCheatPluginError::Kernel(e.to_string()))?;
        let checks = v.checks();
        st.ac.register_validator(Box::new(v.input));
        st.ac.register_validator(Box::new(v.rpc));
        st.ac.register_validator(Box::new(v.movement));
        st.ac.register_validator(Box::new(v.fire));
        st.ac.register_validator(Box::new(v.unmatched));
        st.ac.register_validator(Box::new(v.los));
        Ok(checks)
    }

    /// Adds the plugin. Refuses a [`AntiCheatServerConfig::tick_rate`] that is not the kernel's.
    pub fn install(&self, app: &mut App) -> Result<(), AntiCheatPluginError> {
        let kernel = app.clock().tick_rate();
        if self.tick_rate != kernel {
            return Err(AntiCheatPluginError::TickRate {
                kernel,
                config: self.tick_rate,
            });
        }
        app.add_plugin(self)
            .map_err(|e| AntiCheatPluginError::Kernel(e.to_string()))
    }

    /// A handle on the running plugin, for the host, online services, tools and tests.
    pub fn handle(&self) -> AntiCheatHandle {
        AntiCheatHandle {
            state: Arc::clone(&self.state),
            errors: Arc::clone(&self.errors),
        }
    }
}

impl ServerState {
    fn send(
        &mut self,
        endpoint: &mut Endpoint,
        conn: ConnectionId,
        msg: IntegrityMessage,
    ) -> Option<MessageId> {
        msg.encode_into(&mut self.buf);
        match endpoint
            .connection_mut(conn)
            .map(|c| c.send(self.channel, &self.buf))
        {
            Some(Ok(id)) => Some(id),
            Some(Err(e)) => {
                self.counts.send_failures += 1;
                tracing::debug!("anticheat: no {msg:?} for {conn:?}: {e}");
                None
            }
            None => None,
        }
    }

    fn keep(&mut self, events: Vec<ViolationEvent>) {
        for e in events {
            if self.events.len() == MAX_KEPT_EVENTS {
                self.events.pop_front();
                self.counts.events_dropped += 1;
            }
            self.events.push_back(e);
        }
    }

    fn receive(
        &mut self,
        core: &ReplicationServer,
        world: &mut World,
        endpoint: &mut Endpoint,
        events: &euc_transport::TransportEvents,
        tick: u64,
    ) {
        if let Some(now) = now_ms(&self.poll_time) {
            self.now_ms = now;
        }
        let now = self.now_ms;
        for (conn, _) in &events.disconnected {
            self.watched.remove(conn);
            self.notices.remove(conn);
            self.monitor.disconnect(subject(*conn));
        }
        // Connections whose `Hello` passed join the monitor once, and learn the interval.
        let hello: Vec<ConnectionId> = core
            .clients()
            .filter(|c| !c.is_local_seat() && !self.watched.contains(c))
            .filter(|c| endpoint.connection(*c).is_some_and(|c| c.is_connected()))
            .collect();
        for conn in hello {
            self.watched.insert(conn);
            self.monitor.connect(subject(conn), now);
            let heartbeat_s = u16::try_from(self.monitor.policy().heartbeat_s).unwrap_or(u16::MAX);
            if self
                .send(endpoint, conn, IntegrityMessage::Policy { heartbeat_s })
                .is_some()
            {
                self.counts.policies_sent += 1;
            }
        }
        for msg in events.messages.iter().filter(|m| m.channel == self.channel) {
            let conn = msg.connection;
            if self.notices.contains_key(&conn) {
                self.counts.after_notice += 1;
                continue;
            }
            if !self.watched.contains(&conn) {
                self.counts.before_hello += 1;
                continue;
            }
            match IntegrityMessage::decode(&msg.payload) {
                Ok(IntegrityMessage::Attest(a)) => {
                    if let Some(v) = self.monitor.attest(subject(conn), &a, tick, now) {
                        self.verdicts.push(v);
                    }
                }
                Ok(IntegrityMessage::Heartbeat(h)) => self.heartbeats.push((subject(conn), h)),
                Ok(_) => self.counts.wrong_direction += 1,
                Err(_) => self.counts.malformed += 1,
            }
        }
        // Transport's counters for the input validator, updated in place.
        let mut connected: Vec<ConnectionId> = endpoint
            .connections()
            .filter(|c| c.is_connected())
            .map(|c| c.id())
            .collect();
        connected.sort_unstable();
        {
            if world.resource::<ConnectionTransportStats>().is_none() {
                world.insert_resource(ConnectionTransportStats::default());
            }
            if let Some(stats) = world.resource_mut::<ConnectionTransportStats>() {
                stats
                    .by_connection
                    .retain(|c, _| connected.binary_search(c).is_ok());
                for c in endpoint.connections().filter(|c| c.is_connected()) {
                    let s = c.stats();
                    stats.by_connection.insert(
                        c.id(),
                        TransportEvidence {
                            rate_limited_drops: u64::from(s.rate_limited_drops),
                            malformed_packets: u64::from(s.malformed_packets),
                        },
                    );
                }
            }
        }
        if let Some(seats) = world.resource::<LocalSeats>() {
            connected.extend_from_slice(seats.live());
        }
        connected.sort_unstable();
        connected.dedup();
        self.connected = connected;
        // Kicks: once the notice is acked, or the grace is out.
        let due: Vec<(ConnectionId, bool)> = self
            .notices
            .iter()
            .filter_map(|(conn, n)| {
                let acked = n.message.is_some_and(|m| {
                    endpoint
                        .connection(*conn)
                        .is_some_and(|c| c.is_acked(m) == AckState::Acked)
                });
                (acked || now.saturating_sub(n.since_ms) >= n.grace_ms).then_some((*conn, acked))
            })
            .collect();
        for (conn, acked) in due {
            if endpoint.connection(conn).is_some_and(|c| c.is_connected()) {
                endpoint.disconnect(conn, DisconnectReason::Kicked);
                self.counts.kicks += 1;
                if !acked {
                    self.counts.kicks_unacked += 1;
                }
            }
            // Kept under notice until transport reports it closed, so its messages are dropped.
            if let Some(n) = self.notices.get_mut(&conn) {
                n.grace_ms = u64::MAX;
                n.message = None;
            }
            self.monitor.disconnect(subject(conn));
        }
    }

    fn tick(&mut self, world: &World, kernel_tick: u64) {
        // The tick netcode simulated (ACHT-02's C1); the kernel's on a server without netcode.
        let tick = world
            .resource::<ServerInputs>()
            .map_or(kernel_tick, |i| i.tick);
        if self.last_tick == Some(tick) {
            return;
        }
        self.last_tick = Some(tick);
        let connected = std::mem::take(&mut self.connected);
        self.ac.tick(world, tick, &connected);
        self.connected = connected;
        let filed = self.ac.take_events();
        self.keep(filed);
        let heartbeats = std::mem::take(&mut self.heartbeats);
        let found = self
            .monitor
            .step(heartbeats.iter().copied(), tick, self.now_ms);
        self.heartbeats = heartbeats;
        self.heartbeats.clear();
        self.verdicts.extend(found);
    }

    fn send_verdicts(&mut self, endpoint: &mut Endpoint, tick: u64) {
        let verdicts = std::mem::take(&mut self.verdicts);
        for v in &verdicts {
            if let Some(event) = v.event.clone() {
                self.ac.file(event, tick);
            }
            let SubjectId::Connection(id) = v.subject else {
                continue;
            };
            let conn = ConnectionId(id);
            if !v.disconnect || self.notices.contains_key(&conn) || !self.watched.contains(&conn) {
                continue;
            }
            let notice = notice_for(v.outcome);
            tracing::info!("anticheat: disconnecting {conn:?} for integrity ({notice:?})");
            let message = self.send(endpoint, conn, IntegrityMessage::Notice(notice));
            if message.is_some() {
                self.counts.notices_sent += 1;
            }
            let srtt_ms = endpoint.connection(conn).map_or(0, |c| c.srtt_us() / 1000);
            self.notices.insert(
                conn,
                Notice {
                    message,
                    since_ms: self.now_ms,
                    grace_ms: (4 * srtt_ms).clamp(MIN_GRACE_MS, MAX_GRACE_MS),
                },
            );
        }
        let filed = self.ac.take_events();
        self.keep(filed);
    }
}

impl EnginePlugin for AntiCheatServerPlugin {
    fn name(&self) -> &'static str {
        ANTICHEAT_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[REPLICATION_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        let (host, state, core, errors) = (
            self.host.clone(),
            Arc::clone(&self.state),
            Arc::clone(&self.core),
            Arc::clone(&self.errors),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RECEIVE_ORDER,
            "anticheat.server.receive",
            move |ctx| {
                let Some(core) = lock(&core, "server", &errors) else {
                    return;
                };
                let Some(mut st) = lock(&state, "anticheat", &errors) else {
                    return;
                };
                let Some(mut world) = lock(host.world(), "world", &errors) else {
                    return;
                };
                let Some(mut endpoint) = lock(host.endpoint(), "endpoint", &errors) else {
                    return;
                };
                let Some(events) = lock(host.events(), "events", &errors) else {
                    return;
                };
                st.receive(&core, &mut world, &mut endpoint, &events, ctx.tick.0);
            },
        );
        let (host, state, errors) = (
            self.host.clone(),
            Arc::clone(&self.state),
            Arc::clone(&self.errors),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            TICK_ORDER,
            "anticheat.server.tick",
            move |ctx| {
                let Some(mut st) = lock(&state, "anticheat", &errors) else {
                    return;
                };
                let Some(world) = lock(host.world(), "world", &errors) else {
                    return;
                };
                st.tick(&world, ctx.tick.0);
            },
        );
        let (host, state, errors) = (
            self.host.clone(),
            Arc::clone(&self.state),
            Arc::clone(&self.errors),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetSend,
            SEND_ORDER,
            "anticheat.server.send",
            move |ctx| {
                let Some(mut st) = lock(&state, "anticheat", &errors) else {
                    return;
                };
                let Some(mut endpoint) = lock(host.endpoint(), "endpoint", &errors) else {
                    return;
                };
                st.send_verdicts(&mut endpoint, ctx.tick.0);
            },
        );
    }
}

/// A handle on the running server plugin.
#[derive(Clone)]
pub struct AntiCheatHandle {
    state: Arc<Mutex<ServerState>>,
    errors: Arc<AtomicU64>,
}

impl std::fmt::Debug for AntiCheatHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntiCheatHandle").finish_non_exhaustive()
    }
}

/// The gauges [`AntiCheatHandle::publish_metrics`] sets. None names an address or an account:
/// they are counts.
pub const INTEGRITY_GAUGES: [&str; 5] = [
    "anticheat.integrity.connections",
    "anticheat.integrity.notices_sent",
    "anticheat.integrity.kicks",
    "anticheat.integrity.dropped_messages",
    "anticheat.integrity.internal_errors",
];

impl AntiCheatHandle {
    fn with<R>(&self, f: impl FnOnce(&mut ServerState) -> R) -> Option<R> {
        lock(&self.state, "anticheat", &self.errors).map(|mut st| f(&mut st))
    }

    /// The session stamp the server recorded for a connection: what online services reads for
    /// `integrity: dev` or `signed`, never the client's byte.
    pub fn stamp(&self, conn: ConnectionId) -> Option<IntegrityStamp> {
        self.with(|st| st.monitor.stamp(subject(conn))).flatten()
    }

    /// The connection's first integrity verdict, if it attested.
    pub fn outcome(&self, conn: ConnectionId) -> Option<IntegrityOutcome> {
        self.with(|st| st.monitor.outcome(subject(conn))).flatten()
    }

    pub fn integrity_counts(&self) -> IntegrityCounts {
        self.with(|st| st.monitor.counts()).unwrap_or_default()
    }

    pub fn wire_counts(&self) -> IntegrityWireCounts {
        self.with(|st| st.counts).unwrap_or_default()
    }

    /// Callbacks skipped on a poisoned lock.
    pub fn internal_errors(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }

    /// The integrity policy, as read when the plugin was built.
    pub fn policy(&self) -> Option<IntegrityPolicy> {
        self.with(|st| st.monitor.policy())
    }

    /// The settings the plugin was built with.
    pub fn settings(&self) -> Option<AntiCheatSettings> {
        self.with(|st| st.settings)
    }

    /// The host starts another match: cases are filed under `match_id` from the next event.
    pub fn begin_match(&self, match_id: MatchId) {
        self.with(|st| st.ac.begin_match(match_id));
    }

    /// The events filed since the last call, in order (validators' and the monitor's). The
    /// plugin keeps at most 4096 when nobody takes them; every one is in the case book.
    pub fn take_events(&self) -> Vec<ViolationEvent> {
        self.with(|st| st.events.drain(..).collect())
            .unwrap_or_default()
    }

    /// Reads the scheduler: its validators, seat tally, cases and match. Read-only, so only the
    /// plugin ticks it.
    pub fn server<R>(&self, f: impl FnOnce(&AntiCheatServer) -> R) -> Option<R> {
        self.with(|st| f(&st.ac))
    }

    /// Runs `f` on the case book (a moderator's decision, a model score, enforcement requests).
    pub fn with_cases<R>(&self, f: impl FnOnce(&mut CaseBook) -> R) -> Option<R> {
        self.with(|st| f(st.ac.cases_mut()))
    }

    /// Gameplay moved `conn`'s view this tick (`AntiCheatServer::view_reset`).
    pub fn view_reset(&self, conn: ConnectionId) {
        self.with(|st| st.ac.view_reset(conn));
    }

    /// Runs `f` on the accepted manifests (a client patch adds the new build and later removes
    /// the old one).
    pub fn with_accepted<R>(&self, f: impl FnOnce(&mut AcceptedManifests) -> R) -> Option<R> {
        self.with(|st| f(st.monitor.accepted_mut()))
    }

    /// Sets [`INTEGRITY_GAUGES`] and the seat tally's gauges.
    pub fn publish_metrics(&self, metrics: &Metrics) {
        let gauge = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        metrics.set_gauge(INTEGRITY_GAUGES[4], gauge(self.internal_errors()));
        self.with(|st| {
            let c = st.counts;
            metrics.set_gauge(
                INTEGRITY_GAUGES[0],
                i64::from(st.monitor.counts().connections),
            );
            metrics.set_gauge(INTEGRITY_GAUGES[1], gauge(c.notices_sent));
            metrics.set_gauge(INTEGRITY_GAUGES[2], gauge(c.kicks));
            metrics.set_gauge(
                INTEGRITY_GAUGES[3],
                gauge(c.malformed + c.wrong_direction + c.after_notice + c.before_hello),
            );
            st.ac.seat_tally().publish(metrics);
        });
    }
}
