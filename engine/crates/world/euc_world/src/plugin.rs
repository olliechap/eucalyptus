//! The kernel plugin (WPART-14): one world's streaming runs once in every fixed tick.

use std::sync::{Arc, Mutex};

use euc_diagnostics::Metrics;
use euc_ecs::World;
use euc_kernel::{App, EnginePlugin, FramePhase};

use crate::{CellIo, LayerContext, StreamingStats, WorldPartition};

/// The plugin's name in the app.
pub const WORLD_PARTITION_PLUGIN: &str = "world.partition";
/// The name of the `Tick` callback that streams.
pub const WORLD_STREAM_CALLBACK: &str = "world.stream";
/// The order of the streaming callback in `Tick`: before simulation and gameplay (0 and up),
/// so a tick's systems see the cells that tick activated, and after the world clock (-1000)
/// and weather (-50).
pub const WORLD_STREAM_ORDER: i32 = -40;

/// Runs a [`WorldPartition`] over a world each tick: the origin, the plan, the proxies, the
/// cells, and the stats, in that order ([`WorldPartition::update`]). Before the update, where
/// the world has a [`crate::LayerContext`] resource (time and weather writes one), the data
/// layers' conditions are evaluated against it ([`WorldPartition::evaluate_layers`]); without
/// one they are left as they are.
///
/// The callback locks the partition, then the IO, then the world, and holds all three for
/// the update: streaming is the one point in the tick that changes the world's cells. Anything
/// else that takes two of these locks must take them in the same order.
pub struct WorldPartitionPlugin<B = Vec<u8>> {
    world: Arc<Mutex<World>>,
    partition: Arc<Mutex<WorldPartition<B>>>,
    io: Arc<Mutex<dyn CellIo + Send>>,
    metrics: Option<Arc<Metrics>>,
}

impl<B> WorldPartitionPlugin<B> {
    /// A plugin that streams `partition` into `world` through `io`.
    pub fn new(
        world: Arc<Mutex<World>>,
        partition: Arc<Mutex<WorldPartition<B>>>,
        io: Arc<Mutex<dyn CellIo + Send>>,
    ) -> Self {
        Self {
            world,
            partition,
            io,
            metrics: None,
        }
    }

    /// The same plugin, publishing the partition's stats to `metrics` each tick under the
    /// names in [`crate::WORLD_METRICS`].
    pub fn with_metrics(mut self, metrics: Arc<Metrics>) -> Self {
        self.metrics = Some(metrics);
        self
    }
}

impl<B: AsRef<[u8]> + Send + Sync + 'static> EnginePlugin for WorldPartitionPlugin<B> {
    fn name(&self) -> &'static str {
        WORLD_PARTITION_PLUGIN
    }

    fn build(&self, app: &mut App) {
        let (world, partition, io) = (
            Arc::clone(&self.world),
            Arc::clone(&self.partition),
            Arc::clone(&self.io),
        );
        let metrics = self.metrics.clone();
        let mut published = StreamingStats::default();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            WORLD_STREAM_ORDER,
            WORLD_STREAM_CALLBACK,
            move |ctx| {
                // A poisoned lock means a panic elsewhere this tick; skip the update.
                let (Ok(mut partition), Ok(mut io)) = (partition.lock(), io.lock()) else {
                    return;
                };
                let Ok(mut world) = world.lock() else {
                    return;
                };
                // WTHR-15: the layers follow the world's context, read in place.
                if let Some(context) = world.resource::<LayerContext>() {
                    partition.evaluate_layers(ctx.tick.0, context);
                }
                partition.update(ctx.tick.0, &mut world, &mut *io);
                if let Some(metrics) = &metrics {
                    let stats = partition.stats();
                    stats.publish(&published, metrics);
                    published = stats;
                }
            },
        );
    }
}
