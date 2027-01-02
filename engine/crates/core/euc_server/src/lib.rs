//! The engine's dedicated-server host (KERN-35, moved here by KERN-38): the server mirror of
//! `euc_client`, owned by the runtime-kernel spec.
//!
//! [`DedicatedServerHost`] runs a dedicated server on the kernel's server tick loop
//! ([`App::run_server`], KERN-10): a headless [`App`] in [`AppMode::Server`] with the server's
//! endpoint behind transport's plugin, replication's plugin as a [`NetRole::DedicatedServer`],
//! netcode's server plugin and its [`LocalSeats`], and the world schedule run once a tick. It owns
//! the server's telemetry: a [`TelemetryClient`] opened under the operator's configuration with
//! [`SessionId::for_this_run`], never an online session id, and a [`ServerNetTelemetry`] stepped
//! once a tick right after the endpoint's poll, with what that poll produced.
//!
//! This crate holds engine-side dedicated-server hosting only
//! (`reviews/kern38-euc-server-shape-ruling.md`, change 10). Protocol, replication and netcode
//! logic stay in their modules; game rules stay in the game's plugin crate; no game content or
//! names go here. It sits at layer 5, beside telemetry (a peer edge: it opens the server's
//! `TelemetryClient`), not at layer 6, because it ships; side "server", so no client links it.
//! Each new layer-5 dependency comes back for its own `layers.ron` review.
//!
//! The game brings what is its own: the bound endpoint (with its key and channel layout; the host
//! makes no key and reads no token), the server's world with physics in `StepMode::Full`, its
//! replication registry, its prediction and its input schema. It adds its own callbacks through
//! [`DedicatedServerHost::app_mut`] before it runs the loop.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_input::InputSchema;
use euc_kernel::{
    App, AppDesc, AppMode, FramePhase, JobSystem, KernelError, LoopClock, ServerRunSummary,
    TickReport,
};
use euc_netcode::{
    LocalSeats, NetcodeConfig, NetcodeError, NetcodeServer, NetcodeServerPlugin, Prediction,
    MAX_LOCAL_SEATS,
};
use euc_replication::{
    NetRole, ReplicationConfig, ReplicationError, ReplicationHost, ReplicationPlugin,
    ReplicationRegistry, ReplicationServer,
};
use euc_transport::{
    Endpoint, EndpointDesc, NetClock, NetInstant, TransportError, TransportEvents, TransportPlugin,
};

use euc_telemetry::{
    seconds_since, BuildId, EventRegistry, ServerNetTelemetry, SessionId, TelemetryClient,
    TelemetrySettings,
};

#[cfg(feature = "hosted")]
pub mod hosted;

/// The host's telemetry callback: `NetReceive`, after `transport.poll` (order 0) and before
/// replication's and netcode's receives (orders 10 and 20), so it reads this tick's poll whole.
pub const SERVER_TELEMETRY: &str = "telemetry.net_server";
/// [`SERVER_TELEMETRY`]'s order in `NetReceive`.
pub const SERVER_TELEMETRY_ORDER: i32 = 5;
/// The host's `Tick` callback that runs the server world's schedule (physics and netcode's
/// server systems), at order 0. A game's own tick callbacks go before or after it.
pub const SERVER_SCHEDULE: &str = "server.schedule";

/// What the server's [`TelemetryClient`] is opened with: the operator's configuration, never a
/// player's. The session is always [`SessionId::for_this_run`], so it cannot be given here.
#[derive(Clone, Debug)]
pub struct ServerTelemetryDesc {
    /// The engine's events and the game's.
    pub registry: EventRegistry,
    /// `telemetry.*` as the operator configured this server.
    pub settings: TelemetrySettings,
    /// The release id its events carry. `None`, as a shipped server gives it, reads
    /// [`running_release`]: the image's [`euc_telemetry::RELEASE_ENV`], or 0 (`dev`) for a
    /// development run (TELE-26). `Some` is for tests and tools.
    pub build: Option<BuildId>,
}

/// This server's release id (TELE-26): [`euc_telemetry::RELEASE_ENV`] as its image sets it, read
/// once; 0, reported as `dev`, for a development run without it. A value that is not a release
/// id is reported once and treated as a development run.
pub fn running_release() -> BuildId {
    static RELEASE: std::sync::OnceLock<BuildId> = std::sync::OnceLock::new();
    *RELEASE.get_or_init(|| {
        let value = std::env::var(euc_telemetry::RELEASE_ENV).ok();
        BuildId::from_release_env(value.as_deref()).unwrap_or_else(|e| {
            eprintln!("euc_server: {e}; reporting a development build");
            BuildId(0)
        })
    })
}

/// What a [`DedicatedServerHost`] is made from.
pub struct DedicatedServerDesc {
    /// The kernel app's description. Its mode is set to [`AppMode::Server`]; its tick rate must
    /// be netcode's and the world physics' rate.
    pub app: AppDesc,
    /// The job pool the app runs on (KERN-43). `Some` builds the app with [`App::with_jobs`],
    /// which refuses a pool whose mode or worker count is not `app`'s (KERN-41), so the game
    /// can give the same pool to the world's physics with `PhysicsPlugin::with_jobs` and run one
    /// pool, not two. `None` makes the app's own pool with [`App::new`].
    pub jobs: Option<Arc<JobSystem>>,
    /// The server's endpoint, bound (UDP, or loopback in tests) with the game's key and channel
    /// layout, which must carry replication's and netcode's channels.
    pub endpoint: Endpoint,
    /// The clock transport's plugin passes the endpoint: [`NetClock::Wall`] for a real server,
    /// as connect tokens expect.
    pub clock: NetClock,
    /// The server world, with physics installed in `StepMode::Full` at the tick rate.
    pub world: World,
    /// The replication registry, finished against `world`.
    pub registry: Arc<ReplicationRegistry>,
    pub replication: ReplicationConfig,
    pub prediction: Prediction,
    pub schema: InputSchema,
    pub netcode: NetcodeConfig,
    /// Local seats (server bots) opened when the host is made; more can be opened later through
    /// the world's [`LocalSeats`].
    pub local_seats: usize,
    pub telemetry: ServerTelemetryDesc,
}

/// Binds a dedicated server's endpoint: the running session's values applied to `desc`
/// ([`EndpointDesc::apply_session`]: `net.trusted_gateways`, and `net.allow_insecure` in a `tools`
/// build), then [`Endpoint::bind_udp`] on `addr` (TRAN-41). A gateway listed in the session is
/// trusted without code of the game's; a list that does not parse, or names an address that is not
/// loopback, refuses to start and names the setting.
pub fn bind_server_endpoint(
    mut desc: EndpointDesc,
    addr: SocketAddr,
    session: &euc_reflect::settings::SessionValues,
) -> Result<Endpoint, TransportError> {
    desc.apply_session(session)?;
    Endpoint::bind_udp(desc, addr)
}

/// Why a [`DedicatedServerHost`] could not be made.
#[derive(Debug, thiserror::Error)]
pub enum ServerHostError {
    #[error("kernel: {0}")]
    Kernel(#[from] KernelError),
    #[error("replication: {0}")]
    Replication(#[from] ReplicationError),
    #[error("netcode: {0}")]
    Netcode(#[from] NetcodeError),
    #[error("{asked} local seats asked for; a server has at most {MAX_LOCAL_SEATS}")]
    TooManySeats { asked: usize },
    #[error("the server world's lock is poisoned")]
    Poisoned,
}

/// A dedicated server on the kernel's server tick loop (KERN-35): a headless [`App`] in
/// [`AppMode::Server`] with the server's endpoint behind transport's plugin, replication's plugin
/// as a [`NetRole::DedicatedServer`], netcode's server plugin and its [`LocalSeats`], and the
/// world schedule once a tick. It owns the server's telemetry: a [`TelemetryClient`] opened under
/// the operator's configuration with [`SessionId::for_this_run`], and a [`ServerNetTelemetry`]
/// stepped once a tick right after the endpoint's poll. The game brings its bound endpoint (with
/// its key; the host makes no key and reads no token), its world with physics in
/// `StepMode::Full`, its registry, prediction and input schema, and adds its own callbacks
/// through [`DedicatedServerHost::app_mut`] before it runs [`DedicatedServerHost::run`]. A game's
/// server binds that endpoint through [`bind_server_endpoint`], so the session's values (such as
/// `net.trusted_gateways`) reach it.
pub struct DedicatedServerHost {
    app: App,
    endpoint: Arc<Mutex<Endpoint>>,
    events: Arc<Mutex<TransportEvents>>,
    poll_time: Arc<Mutex<NetInstant>>,
    world: Arc<Mutex<World>>,
    replication: Arc<Mutex<ReplicationServer>>,
    netcode: NetcodeServer,
    telemetry: Arc<Mutex<TelemetryClient>>,
    net_telemetry: Arc<Mutex<ServerNetTelemetry>>,
}

impl std::fmt::Debug for DedicatedServerHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DedicatedServerHost")
            .field("plugins", &self.app.plugins())
            .finish_non_exhaustive()
    }
}

impl DedicatedServerHost {
    /// Builds the app: transport's plugin over `desc.endpoint`, replication's server, netcode's
    /// server (which installs [`LocalSeats`]), the world schedule at `Tick` order 0
    /// ([`SERVER_SCHEDULE`]), and the telemetry step after the poll ([`SERVER_TELEMETRY`]).
    /// Then opens `desc.local_seats` seats.
    pub fn new(desc: DedicatedServerDesc) -> Result<Self, ServerHostError> {
        if desc.local_seats > MAX_LOCAL_SEATS {
            return Err(ServerHostError::TooManySeats {
                asked: desc.local_seats,
            });
        }
        let app_desc = AppDesc {
            mode: AppMode::Server,
            ..desc.app
        };
        let mut app = match desc.jobs {
            Some(jobs) => App::with_jobs(app_desc, jobs)?,
            None => App::new(app_desc)?,
        };
        let endpoint = Arc::new(Mutex::new(desc.endpoint));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let world = Arc::new(Mutex::new(desc.world));
        let transport =
            TransportPlugin::new(Arc::clone(&endpoint), Arc::clone(&events), desc.clock);
        app.add_plugin(&transport)?;
        let host = ReplicationHost::new(
            Arc::clone(&world),
            Arc::clone(&endpoint),
            Arc::clone(&events),
            desc.registry,
        )?;
        let replication =
            ReplicationPlugin::new(NetRole::DedicatedServer, host)?.with_config(desc.replication);
        app.add_plugin(&replication)?;
        let replication_server = replication.server().ok_or_else(|| {
            NetcodeError::Plugin("the replication plugin does not run a server".to_string())
        })?;
        let netcode = NetcodeServerPlugin::new(
            &replication,
            desc.prediction,
            desc.schema,
            transport.poll_time(),
            desc.netcode,
        )?;
        netcode.install(&mut app)?;
        {
            let mut w = world.lock().map_err(|_| ServerHostError::Poisoned)?;
            let seats = w
                .resource_mut::<LocalSeats>()
                .ok_or_else(|| NetcodeError::Plugin("netcode installed no LocalSeats".into()))?;
            for _ in 0..desc.local_seats {
                seats.open().ok_or(ServerHostError::TooManySeats {
                    asked: desc.local_seats,
                })?;
            }
        }
        let schedule = Arc::clone(&world);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, SERVER_SCHEDULE, move |_| {
                schedule
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .run_schedule();
            });

        let t = desc.telemetry;
        let telemetry = Arc::new(Mutex::new(TelemetryClient::new(
            t.registry,
            t.settings,
            t.build.unwrap_or_else(running_release),
            SessionId::for_this_run(),
        )));
        let net_telemetry = Arc::new(Mutex::new(ServerNetTelemetry::new()));
        let poll_time = transport.poll_time();
        let origin = *poll_time.lock().unwrap_or_else(PoisonError::into_inner);
        let (ep, ev, w, tc, nt) = (
            Arc::clone(&endpoint),
            Arc::clone(&events),
            Arc::clone(&world),
            Arc::clone(&telemetry),
            Arc::clone(&net_telemetry),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            SERVER_TELEMETRY_ORDER,
            SERVER_TELEMETRY,
            move |_| {
                let Ok(now) = poll_time.lock().map(|t| *t) else {
                    return;
                };
                // A poisoned lock means a panic elsewhere this tick; skip the step, as
                // transport's poll does.
                let (Ok(endpoint), Ok(events), Ok(world), Ok(telemetry), Ok(mut net)) =
                    (ep.lock(), ev.lock(), w.lock(), tc.lock(), nt.lock())
                else {
                    return;
                };
                let now_s = seconds_since(origin, now);
                match world.resource::<LocalSeats>() {
                    Some(seats) => net.step(&telemetry, &endpoint, &events, seats, now_s),
                    None => net.step(
                        &telemetry,
                        &endpoint,
                        &events,
                        &LocalSeats::default(),
                        now_s,
                    ),
                };
            },
        );
        Ok(Self {
            app,
            endpoint,
            events,
            poll_time: transport.poll_time(),
            world,
            replication: replication_server,
            netcode: netcode.handle(),
            telemetry,
            net_telemetry,
        })
    }

    /// Runs the server tick loop on `clock` until `stop` returns true ([`App::run_server`]).
    pub fn run(
        &mut self,
        clock: &mut impl LoopClock,
        stop: impl FnMut() -> bool,
        on_tick: impl FnMut(&TickReport),
    ) -> Result<ServerRunSummary, KernelError> {
        self.app.run_server(clock, stop, on_tick)
    }

    /// Runs `n` networked ticks back to back, with no clock ([`App::step_net_ticks`]): for
    /// tests and headless runs.
    pub fn step_ticks(&mut self, n: u32) {
        self.app.step_net_ticks(n);
    }

    /// Shuts the app down ([`App::shutdown`]); the endpoint and telemetry stay readable.
    pub fn shutdown(&mut self) -> Vec<&'static str> {
        self.app.shutdown()
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// The app, for the game's own plugins and callbacks.
    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    pub fn endpoint(&self) -> &Arc<Mutex<Endpoint>> {
        &self.endpoint
    }

    /// What the newest poll produced, which the game reads in its tick.
    pub fn events(&self) -> &Arc<Mutex<TransportEvents>> {
        &self.events
    }

    /// When that poll was, on the endpoint's clock: for a plugin that reads [`Self::events`],
    /// such as voice chat's.
    pub fn poll_time(&self) -> &Arc<Mutex<NetInstant>> {
        &self.poll_time
    }

    pub fn world(&self) -> &Arc<Mutex<World>> {
        &self.world
    }

    pub fn replication(&self) -> &Arc<Mutex<ReplicationServer>> {
        &self.replication
    }

    pub fn netcode(&self) -> &NetcodeServer {
        &self.netcode
    }

    /// The server's telemetry: the operator sets its uploader and ticks it between ticks.
    pub fn telemetry(&self) -> &Arc<Mutex<TelemetryClient>> {
        &self.telemetry
    }

    /// The driver stepped after each poll.
    pub fn net_telemetry(&self) -> &Arc<Mutex<ServerNetTelemetry>> {
        &self.net_telemetry
    }
}
