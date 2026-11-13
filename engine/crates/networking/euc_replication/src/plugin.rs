//! The kernel plugin: runs both cores in `NetReceive` and `NetSend`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase};

use crate::{
    NetViews, ReplicationClient, ReplicationConfig, ReplicationError, ReplicationHost,
    ReplicationServer,
};

/// The plugin's name in the kernel.
pub const REPLICATION_PLUGIN: &str = "euc.replication";

/// After `transport.poll` (order 0) in `NetReceive`.
const RECEIVE_ORDER: i32 = 10;
/// Before `transport.flush` (order 0) in `NetSend`.
const SEND_ORDER: i32 = -10;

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
    /// `DedicatedServer` and `ListenServer` run the server core, `Client` the client core;
    /// other roles are `UnsupportedRole` until their WPs.
    pub fn new(role: NetRole, host: ReplicationHost) -> Result<Self, ReplicationError> {
        let core = match role {
            NetRole::DedicatedServer | NetRole::ListenServer => Core::Server(Arc::new(Mutex::new(
                ReplicationServer::new(Arc::clone(&host.registry), host.channels),
            ))),
            NetRole::Client => Core::Client(Arc::new(Mutex::new(ReplicationClient::new(
                Arc::clone(&host.registry),
                host.channels,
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
            Core::Client(_) => None,
        }
    }

    pub fn client(&self) -> Option<Arc<Mutex<ReplicationClient>>> {
        match &self.core {
            Core::Client(c) => Some(Arc::clone(c)),
            Core::Server(_) => None,
        }
    }
}

fn poisoned(what: &str) {
    tracing::warn!("replication skipped a frame: the {what} lock is poisoned");
}

impl EnginePlugin for ReplicationPlugin {
    fn name(&self) -> &'static str {
        REPLICATION_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[euc_transport::TRANSPORT_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        let host = self.host.clone();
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
        }
    }
}
