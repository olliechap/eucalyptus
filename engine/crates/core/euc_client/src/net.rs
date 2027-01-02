//! The game client's networked loop (KERN-35), with the `net` feature.
//!
//! [`NetClientLoop`] connects a client to a server with a connect token (the one online services
//! hand the player when they join a session; the loop never makes or reads one) and runs the
//! client's networked half on a headless kernel [`App`] of its own: transport's plugin over the
//! endpoint, replication's client, netcode's client and the client world's schedule. The game
//! calls [`NetClientLoop::frame`] once a frame with the client's [`TelemetryClient`]
//! (`Client::telemetry`), and [`NetClientLoop::quit`] when it quits, which closes the connection.
//!
//! Beside its connection the loop keeps a [`ClientNetTelemetry`]: after each frame, whose
//! `NetReceive` polled the endpoint once, it is stepped with what that poll produced, netcode's
//! [`PredictionStats`](euc_netcode::PredictionStats) and the world's [`InterpolationClock`]. It
//! reports `net.connect`, `net.stats` and `net.prediction` at `telemetry.perf_hz`, and
//! `net.disconnect`, under the player's consent.

use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_input::InputSchema;
use euc_kernel::{App, AppDesc, FramePhase, JobSystem, KernelError};
use euc_netcode::{
    InputSource, InterpolationClock, NetcodeClient, NetcodeClientPlugin, NetcodeConfig,
    NetcodeError, Prediction,
};
use euc_replication::{
    NetRole, ReplicationClient, ReplicationConfig, ReplicationError, ReplicationHost,
    ReplicationPlugin, ReplicationRegistry,
};
use euc_telemetry::{seconds_since, ClientNetTelemetry, TelemetryClient};
use euc_transport::{
    ConnectToken, ConnectionId, DisconnectReason, Endpoint, NetClock, NetInstant, TransportError,
    TransportEvents, TransportPlugin,
};

/// The loop's `Tick` callback that runs the client world's schedule, at order 0.
pub const CLIENT_SCHEDULE: &str = "client.schedule";

/// What a [`NetClientLoop`] is made from.
pub struct NetClientDesc {
    /// The networked app's description; it presents nothing, so any mode runs.
    pub app: AppDesc,
    /// The job pool the app runs on (KERN-43). `Some` builds the app with [`App::with_jobs`],
    /// which refuses a pool whose mode or worker count is not `app`'s (KERN-41), so the game
    /// can give the same pool to the world's physics with `PhysicsPlugin::with_jobs` and run one
    /// pool, not two. `None` makes the app's own pool with [`App::new`].
    pub jobs: Option<Arc<JobSystem>>,
    /// A client endpoint, bound and not yet connected, with the game's channel layout.
    pub endpoint: Endpoint,
    /// The connect token from online services.
    pub token: ConnectToken,
    /// [`NetClock::Wall`] for a real server, as connect tokens expect.
    pub clock: NetClock,
    /// The client world, with physics installed in `StepMode::External` at the tick rate.
    pub world: World,
    /// The replication registry, finished against `world`; the server's must match.
    pub registry: Arc<ReplicationRegistry>,
    pub replication: ReplicationConfig,
    pub prediction: Prediction,
    pub schema: InputSchema,
    pub netcode: NetcodeConfig,
}

/// Why the networked loop could not start or close.
#[derive(Debug, thiserror::Error)]
pub enum NetClientError {
    #[error("kernel: {0}")]
    Kernel(#[from] KernelError),
    #[error("transport: {0}")]
    Transport(#[from] TransportError),
    #[error("replication: {0}")]
    Replication(#[from] ReplicationError),
    #[error("netcode: {0}")]
    Netcode(#[from] NetcodeError),
}

/// A client's connection to a server and the plugins that play it (KERN-35): made by
/// [`NetClientLoop::connect`] with a connect token from online services, run by
/// [`NetClientLoop::frame`] once a frame and closed by [`NetClientLoop::quit`]. Beside its
/// connection it keeps a `ClientNetTelemetry`, stepped after each frame's poll with that poll's
/// events, netcode's prediction counters and the world's `InterpolationClock`: `net.connect`,
/// `net.stats` and `net.prediction` at `telemetry.perf_hz`, and `net.disconnect`, under the
/// player's consent.
pub struct NetClientLoop {
    app: App,
    endpoint: Arc<Mutex<Endpoint>>,
    events: Arc<Mutex<TransportEvents>>,
    world: Arc<Mutex<World>>,
    connection: ConnectionId,
    netcode: NetcodeClient,
    replication: Arc<Mutex<ReplicationClient>>,
    poll_time: Arc<Mutex<NetInstant>>,
    origin: NetInstant,
    telemetry: ClientNetTelemetry,
    closed: bool,
}

impl std::fmt::Debug for NetClientLoop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetClientLoop")
            .field("plugins", &self.app.plugins())
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl NetClientLoop {
    /// Builds the app (transport, replication's client, netcode's client with `source` as its
    /// input, the world schedule at `Tick` order 0) and starts connecting with `desc.token` at
    /// the transport clock's first reading.
    pub fn connect(
        desc: NetClientDesc,
        source: impl InputSource + 'static,
    ) -> Result<Self, NetClientError> {
        let mut app = match desc.jobs {
            Some(jobs) => App::with_jobs(desc.app, jobs)?,
            None => App::new(desc.app)?,
        };
        let endpoint = Arc::new(Mutex::new(desc.endpoint));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let world = Arc::new(Mutex::new(desc.world));
        let transport =
            TransportPlugin::new(Arc::clone(&endpoint), Arc::clone(&events), desc.clock);
        // The plugin's clock starts at its first reading; the connect is made on it, before
        // the first poll.
        let poll_time = transport.poll_time();
        let origin = *poll_time.lock().unwrap_or_else(PoisonError::into_inner);
        let connection = endpoint
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .connect(origin, desc.token)?;
        app.add_plugin(&transport)?;
        let host = ReplicationHost::new(
            Arc::clone(&world),
            Arc::clone(&endpoint),
            Arc::clone(&events),
            desc.registry,
        )?;
        let replication =
            ReplicationPlugin::new(NetRole::Client, host)?.with_config(desc.replication);
        app.add_plugin(&replication)?;
        let replication_client = replication.client().ok_or_else(|| {
            NetcodeError::Plugin("the replication plugin does not run a client".to_string())
        })?;
        let netcode = NetcodeClientPlugin::new(
            &replication,
            desc.prediction,
            desc.schema,
            source,
            desc.netcode,
        )?;
        netcode.install(&mut app)?;
        let schedule = Arc::clone(&world);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, CLIENT_SCHEDULE, move |_| {
                schedule
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .run_schedule();
            });
        Ok(Self {
            app,
            endpoint,
            events,
            world,
            connection,
            netcode: netcode.handle(),
            replication: replication_client,
            poll_time,
            origin,
            telemetry: ClientNetTelemetry::new(),
            closed: false,
        })
    }

    /// Runs one frame of `frame_dt` seconds through the app (one poll, the frame's ticks, one
    /// flush), then steps the connection's telemetry with that poll's events. Returns how many
    /// events `telemetry` kept. After [`Self::quit`] it does nothing.
    pub fn frame(&mut self, frame_dt: f64, telemetry: &TelemetryClient) -> usize {
        if self.closed {
            return 0;
        }
        self.app.step_frames(1, frame_dt);
        self.step_telemetry(telemetry)
    }

    /// Closes the connection (`DisconnectReason::Closed`): the goodbye goes out now, the
    /// endpoint is polled once more so the telemetry sees the connection end and reports
    /// `net.disconnect`, and the app shuts down. Returns how many events `telemetry` kept. A
    /// second call does nothing.
    pub fn quit(&mut self, telemetry: &TelemetryClient) -> Result<usize, NetClientError> {
        if self.closed {
            return Ok(0);
        }
        self.closed = true;
        let result = self.close();
        let kept = self.step_telemetry(telemetry);
        self.app.shutdown();
        result.map(|()| kept)
    }

    /// Disconnects, flushes the goodbye and polls for the event, at the newest poll's time.
    fn close(&mut self) -> Result<(), NetClientError> {
        let now = *self
            .poll_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut endpoint = self.endpoint.lock().unwrap_or_else(PoisonError::into_inner);
        endpoint.disconnect(self.connection, DisconnectReason::Closed);
        endpoint.flush(now)?;
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        endpoint.poll(now, &mut events)?;
        Ok(())
    }

    /// Steps [`ClientNetTelemetry`] with the newest poll's events, the prediction counters and
    /// the interpolation clock.
    fn step_telemetry(&mut self, telemetry: &TelemetryClient) -> usize {
        let now = *self
            .poll_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now_s = seconds_since(self.origin, now);
        let (Ok(endpoint), Ok(events)) = (self.endpoint.lock(), self.events.lock()) else {
            return 0;
        };
        let driver = &mut self.telemetry;
        let mut stepped = None;
        self.netcode.inspect(|predict, world, _| {
            let prediction = world
                .resource::<InterpolationClock>()
                .map(|clock| (predict.stats(), clock));
            stepped = Some(driver.step(telemetry, &endpoint, &events, prediction, now_s));
        });
        // A poisoned netcode or world lock: the link is still reported, without prediction.
        stepped.unwrap_or_else(|| driver.step(telemetry, &endpoint, &events, None, now_s))
    }

    /// Whether the connection is up.
    pub fn is_connected(&self) -> bool {
        self.endpoint.lock().is_ok_and(|e| {
            e.connection(self.connection)
                .is_some_and(|c| c.is_connected())
        })
    }

    /// Whether [`Self::quit`] has run.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The connection's local handle.
    pub fn connection(&self) -> ConnectionId {
        self.connection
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

    /// What the newest poll produced.
    pub fn events(&self) -> &Arc<Mutex<TransportEvents>> {
        &self.events
    }

    /// When that poll was, on the endpoint's clock: for the game's own code that reads
    /// [`Self::events`], such as voice chat.
    pub fn poll_time(&self) -> NetInstant {
        *self
            .poll_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn world(&self) -> &Arc<Mutex<World>> {
        &self.world
    }

    pub fn netcode(&self) -> &NetcodeClient {
        &self.netcode
    }

    pub fn replication(&self) -> &Arc<Mutex<ReplicationClient>> {
        &self.replication
    }
}

impl Drop for NetClientLoop {
    /// A loop dropped without [`NetClientLoop::quit`] still closes its connection, so the
    /// server does not wait for a timeout; with no telemetry to hand, nothing is reported.
    fn drop(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.close();
        }
    }
}
