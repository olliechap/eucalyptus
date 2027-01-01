//! The kernel plugin: runs both cores in `NetReceive` and `NetSend`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase, ShutdownHook};

use crate::{
    NetViews, ReplayReader, ReplaySource, ReplicationClient, ReplicationConfig, ReplicationError,
    ReplicationHost, ReplicationRegistry, ReplicationServer,
};

/// The plugin's name in the kernel.
pub const REPLICATION_PLUGIN: &str = "euc.replication";

/// After `transport.poll` (order 0) in `NetReceive`.
const RECEIVE_ORDER: i32 = 10;
/// Before `transport.flush` (order 0) in `NetSend`.
const SEND_ORDER: i32 = -10;
/// Playback applies a tick at the start of `Tick`, before gameplay's callbacks (order 0 and
/// after), so each tick's gameplay sees that tick's replayed state.
const PLAYBACK_ORDER: i32 = -100;

/// What this process is in a networked session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetRole {
    DedicatedServer,
    ListenServer,
    Client,
    Gateway,
    Shard,
    ReplayPlayback,
}

#[derive(Clone)]
enum Core {
    Server(Arc<Mutex<ReplicationServer>>),
    Client(Arc<Mutex<ReplicationClient>>),
    Playback(Arc<Mutex<ReplayPlayer>>),
}

/// The `ReplayPlayback` role's core (REPL-27): a client with no connection and the
/// [`ReplayReader`] it plays, stepped one recorded tick per kernel tick at the start of `Tick`.
/// The host opens a file, seeks and pauses through [`ReplicationPlugin::player`]. Playback
/// sends nothing and touches no endpoint: the plugin needs no transport plugin in this role.
///
/// A file that fails to open is reported (the error is returned and kept in
/// [`Self::last_error`]) and nothing is applied. An error while playing pauses playback and is
/// kept the same way; the client holds what was applied before it, and a seek resets it.
pub struct ReplayPlayer {
    client: ReplicationClient,
    registry: Arc<ReplicationRegistry>,
    reader: Option<ReplayReader>,
    paused: bool,
    seek: Option<u64>,
    ended: bool,
    error: Option<String>,
}

impl std::fmt::Debug for ReplayPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayPlayer")
            .field("reader", &self.reader)
            .field("paused", &self.paused)
            .field("seek", &self.seek)
            .field("ended", &self.ended)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl ReplayPlayer {
    fn new(client: ReplicationClient, registry: Arc<ReplicationRegistry>) -> Self {
        Self {
            client,
            registry,
            reader: None,
            paused: false,
            seek: None,
            ended: false,
            error: None,
        }
    }

    /// Opens `source` for playback, replacing any file open now. The next tick starts it at
    /// its first recorded tick, unless a seek or a pause comes first. A file that is refused
    /// leaves no file open, applies nothing, and is kept as [`Self::last_error`]; the client
    /// keeps the state the last file left in its world.
    pub fn open(&mut self, source: ReplaySource) -> Result<(), ReplicationError> {
        self.reader = None;
        self.seek = None;
        self.ended = false;
        match ReplayReader::open(source, &self.registry) {
            Ok(reader) => {
                self.reader = Some(reader);
                self.error = None;
                Ok(())
            }
            Err(e) => {
                tracing::warn!("the replay was not opened: {e}");
                self.error = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// Puts the client at `tick` at the next kernel tick, playing or paused: the client then
    /// holds the last recorded tick at or before it. A seek past the end lands on the last
    /// tick; one before the first recorded tick is an error, kept as [`Self::last_error`].
    pub fn seek(&mut self, tick: u64) {
        self.seek = Some(tick);
    }

    /// Stops stepping; the client keeps what it holds. A seek still applies.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Steps again from the tick the client holds.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether playback reached the file's last tick.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// The recorded tick the client holds; `None` before the first is applied.
    pub fn tick(&self) -> Option<u64> {
        self.reader.as_ref().and_then(ReplayReader::tick)
    }

    /// The file being played.
    pub fn reader(&self) -> Option<&ReplayReader> {
        self.reader.as_ref()
    }

    /// The file being played, for what reads on in it ([`ReplayReader::last_tick`]).
    pub fn reader_mut(&mut self) -> Option<&mut ReplayReader> {
        self.reader.as_mut()
    }

    /// The client the file plays into, for its state and ownership queries.
    pub fn client(&self) -> &ReplicationClient {
        &self.client
    }

    /// Adds a keyframe sink to the client the file plays into (REPL-41):
    /// [`ReplicationClient::add_keyframe_sink`]. Before the first file plays.
    pub fn add_keyframe_sink(
        &mut self,
        name: &str,
        read: crate::KeyframeSink,
    ) -> Result<(), ReplicationError> {
        self.client.add_keyframe_sink(name, read)
    }

    /// Why playback stopped: a file that did not open, a seek before the file, or a damaged tick.
    /// It is gone once a seek lands or a tick plays.
    pub fn last_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// One kernel tick: a pending seek, or else the next recorded tick unless paused.
    fn on_tick(&mut self, world: &mut euc_ecs::World) {
        let Some(reader) = self.reader.as_mut() else {
            return;
        };
        // An RPC is there for the tick that delivers it. A live client's go when the next
        // `NetReceive` comes, which playback has none of.
        self.client.clear_rpc_inboxes(world);
        let result = if let Some(tick) = self.seek.take() {
            self.ended = false;
            let landed = reader.seek(&mut self.client, world, tick).map(drop);
            if landed.is_ok() {
                self.error = None;
            }
            landed
        } else if self.paused || self.ended {
            Ok(())
        } else {
            reader.step_into(&mut self.client, world, 1).map(|n| {
                self.ended = n == 0;
                self.error = None;
            })
        };
        if let Err(e) = result {
            tracing::warn!("replay playback paused: {e}");
            self.error = Some(e.to_string());
            self.paused = true;
        }
    }
}

/// Replication's kernel plugin. Add [`euc_transport::TransportPlugin`] first, and add this to
/// one `App` only: the kernel allows one plugin per name, so in-process runs with several
/// worlds use one `App` per world, or drive [`ReplicationServer`] and [`ReplicationClient`]
/// directly.
///
/// The client applies in `NetReceive` after `transport.poll` and writes its queued RPCs in
/// `NetSend` before `transport.flush`; the server reads `Hello`s and receives RPCs in
/// `NetReceive` and sends in `NetSend`, at most once per tick. RPCs received in `NetReceive`
/// stay in their `RpcInbox` (and rejections in `RpcRejections`) until the first `NetReceive`
/// after a `Tick` has run, so a frame with no tick keeps them for the next frame's: every RPC
/// reaches the next tick's gameplay. A frame with several ticks shows them to each; a reader
/// that must see each once drains the inbox. Each callback locks
/// the core, then the world, then the endpoint, then the events; a poisoned lock skips the
/// frame with a warning.
#[non_exhaustive]
pub struct ReplicationPlugin {
    pub role: NetRole,
    /// The server reads `ring_ticks` (REPL-04) and the relevancy and budget keys; the plugin
    /// reads `replay_enabled` (REPL-09): see [`crate::ReplayRequest`].
    pub config: ReplicationConfig,
    host: ReplicationHost,
    core: Core,
}

impl std::fmt::Debug for ReplicationPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationPlugin")
            .field("role", &self.role)
            .field("config", &self.config)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

impl ReplicationPlugin {
    /// `DedicatedServer` and `ListenServer` run the server core, `Client` the client core,
    /// `ReplayPlayback` a client with no connection that plays a file (REPL-27, see
    /// [`ReplayPlayer`]); other roles are `UnsupportedRole` until their WPs.
    pub fn new(role: NetRole, host: ReplicationHost) -> Result<Self, ReplicationError> {
        let core = match role {
            NetRole::DedicatedServer | NetRole::ListenServer => Core::Server(Arc::new(Mutex::new(
                ReplicationServer::new(Arc::clone(&host.registry), host.channels),
            ))),
            NetRole::Client => Core::Client(Arc::new(Mutex::new(ReplicationClient::new(
                Arc::clone(&host.registry),
                host.channels,
            )))),
            NetRole::ReplayPlayback => Core::Playback(Arc::new(Mutex::new(ReplayPlayer::new(
                ReplicationClient::new(Arc::clone(&host.registry), host.channels),
                Arc::clone(&host.registry),
            )))),
            other => return Err(ReplicationError::UnsupportedRole(other)),
        };
        Ok(Self {
            role,
            config: ReplicationConfig::default(),
            host,
            core,
        })
    }

    /// Sets the config; a server core is rebuilt with it, so call this before adding the plugin.
    pub fn with_config(mut self, config: ReplicationConfig) -> Self {
        if matches!(self.core, Core::Server(_)) {
            self.core = Core::Server(Arc::new(Mutex::new(ReplicationServer::with_config(
                Arc::clone(&self.host.registry),
                self.host.channels,
                &config,
            ))));
        }
        self.config = config;
        self
    }

    /// What the plugin runs on, for plugins that run beside it (netcode, NETC-13).
    pub fn host(&self) -> &ReplicationHost {
        &self.host
    }

    pub fn server(&self) -> Option<Arc<Mutex<ReplicationServer>>> {
        match &self.core {
            Core::Server(s) => Some(Arc::clone(s)),
            Core::Client(_) | Core::Playback(_) => None,
        }
    }

    /// The live client core; `None` for playback, whose client is in [`Self::player`].
    pub fn client(&self) -> Option<Arc<Mutex<ReplicationClient>>> {
        match &self.core {
            Core::Client(c) => Some(Arc::clone(c)),
            Core::Server(_) | Core::Playback(_) => None,
        }
    }

    /// The playback core of the `ReplayPlayback` role.
    pub fn player(&self) -> Option<Arc<Mutex<ReplayPlayer>>> {
        match &self.core {
            Core::Playback(p) => Some(Arc::clone(p)),
            Core::Server(_) | Core::Client(_) => None,
        }
    }
}

pub(crate) fn poisoned(what: &str) {
    tracing::warn!("replication skipped a frame: the {what} lock is poisoned");
}

impl EnginePlugin for ReplicationPlugin {
    fn name(&self) -> &'static str {
        REPLICATION_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        match self.core {
            // Playback sends nothing and reads no endpoint.
            Core::Playback(_) => &[],
            Core::Server(_) | Core::Client(_) => &[euc_transport::TRANSPORT_PLUGIN],
        }
    }

    /// A server finishes a running replay recording when the app exits (KERN-27), within
    /// what is left of the kernel's shutdown limit and at most [`crate::REPLAY_SHUTDOWN_WAIT`],
    /// but never less than [`crate::REPLAY_SHUTDOWN_FLOOR`] (see there).
    fn shutdown(&self) -> Option<ShutdownHook> {
        let Core::Server(core) = &self.core else {
            return None;
        };
        let core = Arc::clone(core);
        Some(Box::new(move |_: &mut App, left| match core.lock() {
            Ok(mut server) => {
                server.finish_replay_at_shutdown(crate::server::replay_shutdown_wait(left))
            }
            Err(_) => poisoned("server"),
        }))
    }

    fn build(&self, app: &mut App) {
        let host = self.host.clone();
        if let Core::Playback(player) = self.core.clone() {
            app.frame_loop_mut().add_phase_callback(
                FramePhase::Tick,
                PLAYBACK_ORDER,
                "replication.playback.tick",
                move |_| {
                    let Ok(mut player) = player.lock() else {
                        return poisoned("player");
                    };
                    let Ok(mut world) = host.world.lock() else {
                        return poisoned("world");
                    };
                    player.on_tick(&mut world);
                },
            );
            return;
        }
        // Set by every `Tick`; the next `NetReceive` empties the RPC inboxes and clears it.
        let ticked = Arc::new(AtomicBool::new(false));
        let mark = Arc::clone(&ticked);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            0,
            "replication.tick_mark",
            move |_| mark.store(true, Ordering::Relaxed),
        );
        match self.core.clone() {
            Core::Server(core) => {
                if let Ok(mut core) = core.lock() {
                    core.set_jobs(Some(Arc::clone(app.shared_jobs())));
                }
                if let Ok(mut c) = core.lock() {
                    c.hold_rpc_inboxes();
                }
                let receive_ticked = Arc::clone(&ticked);
                let (receive_host, receive_core) = (host.clone(), Arc::clone(&core));
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::NetReceive,
                    RECEIVE_ORDER,
                    "replication.server.receive",
                    move |ctx| {
                        let Ok(mut core) = receive_core.lock() else {
                            return poisoned("server");
                        };
                        let Ok(mut world) = receive_host.world.lock() else {
                            return poisoned("world");
                        };
                        let Ok(mut endpoint) = receive_host.endpoint.lock() else {
                            return poisoned("endpoint");
                        };
                        let Ok(events) = receive_host.events.lock() else {
                            return poisoned("events");
                        };
                        if receive_ticked.swap(false, Ordering::Relaxed) {
                            core.clear_rpc_inboxes(&mut world);
                        }
                        core.set_tick_rate(
                            u16::try_from(ctx.clock.tick_rate()).unwrap_or(u16::MAX),
                        );
                        if let Err(e) = core.receive(&mut world, &mut endpoint, &events, ctx.tick.0)
                        {
                            tracing::warn!("replication receive failed: {e}");
                        }
                    },
                );
                // REPL-09: the recording starts at the first send, when the setting is on and
                // the host has inserted a `ReplayRequest`.
                let mut replay = self.config.replay_enabled.then_some(false);
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::NetSend,
                    SEND_ORDER,
                    "replication.server.send",
                    move |ctx| {
                        let Ok(mut core) = core.lock() else {
                            return poisoned("server");
                        };
                        let Ok(mut world) = host.world.lock() else {
                            return poisoned("world");
                        };
                        let Ok(mut endpoint) = host.endpoint.lock() else {
                            return poisoned("endpoint");
                        };
                        if let Some(views) = world.resource::<NetViews>() {
                            core.apply_views(views);
                        }
                        if replay.is_some() {
                            match world.resource::<crate::ReplayRequest>().map(|s| s.take()) {
                                Some(Some((desc, out))) => {
                                    replay = None;
                                    if let Err(e) = core.start_replay(desc, out) {
                                        tracing::warn!("the replay was not started: {e}");
                                    }
                                }
                                // Taken already, by this plugin or the host.
                                Some(None) => replay = None,
                                None if replay == Some(false) => {
                                    replay = Some(true);
                                    tracing::info!(
                                        "repl.replay.enabled is on and the host gave no \
                                         `ReplayRequest`: nothing is recorded until it does"
                                    );
                                }
                                None => {}
                            }
                        }
                        if let Err(e) = core.send(&mut world, &mut endpoint, ctx.tick.0) {
                            tracing::warn!("replication send failed: {e}");
                        }
                    },
                );
            }
            Core::Client(core) => {
                if let Ok(mut c) = core.lock() {
                    c.hold_rpc_inboxes();
                }
                let (send_host, send_core) = (host.clone(), Arc::clone(&core));
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::NetSend,
                    SEND_ORDER,
                    "replication.client.send",
                    move |_| {
                        let Ok(mut core) = send_core.lock() else {
                            return poisoned("client");
                        };
                        let Ok(mut endpoint) = send_host.endpoint.lock() else {
                            return poisoned("endpoint");
                        };
                        core.send(&mut endpoint);
                    },
                );
                app.frame_loop_mut().add_phase_callback(
                    FramePhase::NetReceive,
                    RECEIVE_ORDER,
                    "replication.client.receive",
                    move |ctx| {
                        let Ok(mut core) = core.lock() else {
                            return poisoned("client");
                        };
                        let Ok(mut world) = host.world.lock() else {
                            return poisoned("world");
                        };
                        let Ok(mut endpoint) = host.endpoint.lock() else {
                            return poisoned("endpoint");
                        };
                        let Ok(events) = host.events.lock() else {
                            return poisoned("events");
                        };
                        if ticked.swap(false, Ordering::Relaxed) {
                            core.clear_rpc_inboxes(&mut world);
                        }
                        core.set_tick(
                            ctx.tick.0,
                            u16::try_from(ctx.clock.tick_rate()).unwrap_or(u16::MAX),
                        );
                        if let Err(e) = core.receive(&mut world, &mut endpoint, &events) {
                            tracing::warn!("replication receive failed: {e}");
                        }
                    },
                );
            }
            // Built above.
            Core::Playback(_) => {}
        }
    }
}
