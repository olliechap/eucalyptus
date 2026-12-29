//! Recording a world that has no network (GAME-79).
//!
//! A replay file is what a [`ReplicationServer`] would send to somebody who sees everything, so a
//! game with no network has one here that nobody can reach: [`ReplicationRecorder`] gathers and
//! records at the end of each tick, and sends nothing. What it records is what the registry names,
//! on entities with a [`crate::NetReplicate`], as in a networked game. A game that keeps its state
//! in components of its own, and copies it into the registered ones for the file, does so while
//! [`Recording`] says that a file is being written: `euc_gameplay_net::SessionRecordPlugin` does it
//! for pawns and vehicles.
//!
//! Use one recorder for a world, and keep it: [`crate::NetId`]s in the world are its own. A world
//! with a [`ReplicationServer`] records with that one instead.

use std::sync::{Arc, Mutex};

use euc_ecs::{Resource, World};
use euc_kernel::{App, EnginePlugin, FramePhase, ShutdownHook};
use euc_transport::{ChannelLayout, Endpoint, EndpointDesc, LoopbackNet};

use crate::plugin::poisoned;
use crate::{
    replication_channels, ReplayDesc, ReplayManifest, ReplayOut, ReplayStatus, ReplicationChannels,
    ReplicationConfig, ReplicationError, ReplicationRegistry, ReplicationServer,
};

/// The recorder plugin's name in the kernel.
pub const RECORDER_PLUGIN: &str = "euc.recorder";

/// Before every other callback of the tick, so that the tick knows whether it is recorded.
const BEGIN_ORDER: i32 = i32::MIN;
/// After every other callback of the tick.
const RECORD_ORDER: i32 = i32::MAX;

/// Which tick of this world is being recorded. A world that a [`ReplicationRecorder`] records has
/// it from the first recorded tick on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recording(pub Option<u64>);

impl Resource for Recording {}

/// Records a world that has no network. Nothing is sent and nobody can connect. See the module
/// docs; [`RecorderPlugin`] calls it in every tick.
pub struct ReplicationRecorder {
    server: ReplicationServer,
    /// `send` wants one. Nobody polls it.
    endpoint: Endpoint,
}

impl std::fmt::Debug for ReplicationRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationRecorder")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl ReplicationRecorder {
    /// Of `config` it reads what a file is written with: the ring and the replay keys.
    /// `replay_enabled` is a server's; a recorder starts when the game says so.
    pub fn new(
        registry: Arc<ReplicationRegistry>,
        config: &ReplicationConfig,
    ) -> Result<Self, ReplicationError> {
        let refused = |detail: String| ReplicationError::Layout { detail };
        let layout = replication_channels(ChannelLayout::builder())
            .build()
            .map_err(|e| refused(e.to_string()))?;
        let channels = ReplicationChannels::from_layout(&layout)?;
        // A client's that never connects: a server's would need a key.
        let here = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
        let endpoint =
            Endpoint::loopback(EndpointDesc::client(0, layout), &LoopbackNet::new(), here)
                .map_err(|e| refused(e.to_string()))?;
        Ok(Self {
            server: ReplicationServer::with_config(registry, channels, config),
            endpoint,
        })
    }

    /// Starts a file, as [`ReplicationServer::start_replay`] does and with its refusals. It begins
    /// with the next tick. A browser has no thread to write it with, so there it is an error.
    pub fn start(&mut self, desc: ReplayDesc, out: ReplayOut) -> Result<(), ReplicationError> {
        if cfg!(target_arch = "wasm32") {
            return Err(ReplicationError::ReplayStart(
                "a browser build cannot record: it has no thread to write the file",
            ));
        }
        self.server.start_replay(desc, out)
    }

    /// Whether a file is being written. It stops by itself when the file cannot be written:
    /// [`Self::status`] says why.
    pub fn is_recording(&self) -> bool {
        self.server.is_replaying()
    }

    /// The file's state; `None` when none was started, or it is finished.
    pub fn status(&self) -> Option<ReplayStatus> {
        self.server.replay_status()
    }

    /// Ends the file, as [`ReplicationServer::finish_replay`] does.
    pub fn finish(&mut self) -> Option<Result<ReplayManifest, ReplicationError>> {
        self.server.finish_replay()
    }

    /// Before the game's part of `tick`: sets the world's [`Recording`]. In a file's first tick it
    /// also gives everything that is to be recorded its [`crate::NetId`], so that the first tick can
    /// say who sits in what.
    pub fn begin_tick(&mut self, world: &mut World, tick: u64) {
        let now = Recording(self.is_recording().then_some(tick));
        match world.resource_mut::<Recording>() {
            Some(was) => *was = now,
            None if now.0.is_some() => world.insert_resource(now),
            None => {}
        }
        if now.0.is_some() && self.server.replay_is_new() {
            self.server.assign_ahead(world);
        }
    }

    /// Records the world as it stands at the end of `tick`, for which [`Self::begin_tick`] was
    /// called. Does nothing while no file is written, and in the tick in which one was started.
    pub fn record(&mut self, world: &mut World, tick: u64) -> Result<(), ReplicationError> {
        if !self.is_recording() || world.resource::<Recording>() != Some(&Recording(Some(tick))) {
            return Ok(());
        }
        self.server.send(world, &mut self.endpoint, tick).map(drop)
    }

    /// Ticks a second, written at the head of the file. [`RecorderPlugin`] sets it from the app's
    /// clock.
    pub fn set_tick_rate(&mut self, hz: u16) {
        self.server.set_tick_rate(hz);
    }
}

/// Records at the end of every `Tick`, however many a frame runs, and finishes the file when the
/// app exits. It needs no transport plugin. Each callback locks the recorder, then the world.
pub struct RecorderPlugin {
    world: Arc<Mutex<World>>,
    recorder: Arc<Mutex<ReplicationRecorder>>,
}

impl std::fmt::Debug for RecorderPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecorderPlugin").finish_non_exhaustive()
    }
}

impl RecorderPlugin {
    pub fn new(world: Arc<Mutex<World>>, recorder: ReplicationRecorder) -> Self {
        Self {
            world,
            recorder: Arc::new(Mutex::new(recorder)),
        }
    }

    /// To start and finish files with, between ticks.
    pub fn recorder(&self) -> Arc<Mutex<ReplicationRecorder>> {
        Arc::clone(&self.recorder)
    }
}

impl EnginePlugin for RecorderPlugin {
    fn name(&self) -> &'static str {
        RECORDER_PLUGIN
    }

    fn shutdown(&self) -> Option<ShutdownHook> {
        let recorder = Arc::clone(&self.recorder);
        Some(Box::new(move |_: &mut App, left| match recorder.lock() {
            Ok(mut recorder) => recorder
                .server
                .finish_replay_at_shutdown(crate::server::replay_shutdown_wait(left)),
            Err(_) => poisoned("recorder"),
        }))
    }

    fn build(&self, app: &mut App) {
        let (world, recorder) = (Arc::clone(&self.world), Arc::clone(&self.recorder));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            BEGIN_ORDER,
            "replication.recorder.begin",
            move |ctx| {
                let Ok(mut recorder) = recorder.lock() else {
                    return poisoned("recorder");
                };
                let Ok(mut world) = world.lock() else {
                    return poisoned("world");
                };
                let hz = u16::try_from(ctx.clock.tick_rate()).unwrap_or(u16::MAX);
                recorder.set_tick_rate(hz);
                recorder.begin_tick(&mut world, ctx.tick.0);
            },
        );
        let (world, recorder) = (Arc::clone(&self.world), Arc::clone(&self.recorder));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            RECORD_ORDER,
            "replication.recorder.record",
            move |ctx| {
                let Ok(mut recorder) = recorder.lock() else {
                    return poisoned("recorder");
                };
                if !recorder.is_recording() {
                    return;
                }
                let Ok(mut world) = world.lock() else {
                    return poisoned("world");
                };
                if let Err(e) = recorder.record(&mut world, ctx.tick.0) {
                    tracing::warn!("the tick was not recorded: {e}");
                }
            },
        );
    }
}
