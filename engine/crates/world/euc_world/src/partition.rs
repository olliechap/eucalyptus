//! [`WorldPartition`]: the planner, the cell state machine and the activation pipeline of one
//! world, run together once a tick.

use euc_ecs::World;
use euc_math::DAabb;

use crate::{
    gather_sources, Activation, CellId, CellIo, CellPayloadKind, CellState, CellStreamer,
    PartitionRole, PlanStats, PlannerConfig, PlannerSource, StreamConfig, StreamingPlanner,
    WorldError, WorldManifest,
};

/// One world's streaming: which cells are wanted, where each is in its lifecycle, and what is
/// live for it.
///
/// It is not an ECS resource: [`WorldPartition::update`] takes the world exclusively, so
/// whoever owns the frame (a game's plugin) holds the partition beside the world and calls
/// `update` at the one point in the tick where streaming may change it.
#[derive(Debug)]
pub struct WorldPartition<B = Vec<u8>> {
    planner: StreamingPlanner,
    streamer: CellStreamer<B>,
    activation: Activation,
    sources: Vec<PlannerSource>,
}

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// A partition over `manifest` for a process of `role`.
    pub fn new(
        manifest: WorldManifest<B>,
        role: PartitionRole,
        planner: PlannerConfig,
        stream: StreamConfig,
    ) -> Self {
        Self {
            planner: StreamingPlanner::new(planner),
            streamer: CellStreamer::new(manifest, stream),
            activation: Activation::new(role),
            sources: Vec::new(),
        }
    }

    /// Registers another module's payload kind. Do it before the first `update`.
    pub fn register_payload_kind(
        &mut self,
        kind: Box<dyn CellPayloadKind>,
    ) -> Result<(), WorldError> {
        self.activation.register_payload_kind(kind)
    }

    /// One tick of streaming: gathers the world's [`crate::StreamingSource`]s, plans, and
    /// steps every cell, spawning and despawning within the tick's activation budget.
    pub fn update(&mut self, tick: u64, world: &mut World, io: &mut dyn CellIo) -> PlanStats {
        let mut sources = std::mem::take(&mut self.sources);
        gather_sources(world, &mut sources);
        let stats = self.update_with_sources(tick, &sources, world, io);
        self.sources = sources;
        stats
    }

    /// [`Self::update`] with the sources given, for callers that keep them elsewhere.
    pub fn update_with_sources(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        world: &mut World,
        io: &mut dyn CellIo,
    ) -> PlanStats {
        let stats = self.planner.plan(tick, sources, &mut self.streamer);
        let mut activator = self.activation.with_world(world);
        self.streamer.update(tick, io, &mut activator);
        stats
    }

    pub fn planner(&self) -> &StreamingPlanner {
        &self.planner
    }

    pub fn streamer(&self) -> &CellStreamer<B> {
        &self.streamer
    }

    /// The state machine, to drain its transitions or switch a layer.
    pub fn streamer_mut(&mut self) -> &mut CellStreamer<B> {
        &mut self.streamer
    }

    pub fn activation(&self) -> &Activation {
        &self.activation
    }

    pub fn manifest(&self) -> &WorldManifest<B> {
        self.streamer.manifest()
    }

    /// The state of `cell`.
    pub fn cell_state(&self, cell: CellId) -> CellState {
        self.streamer.state(cell)
    }

    /// The cells in `state`, ascending by id.
    pub fn cells_in_state(&self, state: CellState) -> impl Iterator<Item = CellId> + '_ {
        self.streamer.cells_in_state(state)
    }

    /// Whether every cell with content that can reach into `bounds` is active, at every level:
    /// the check before a teleport lands or a fade lifts. It never blocks. A region with no
    /// content is ready.
    pub fn is_region_ready(&self, bounds: DAabb) -> bool {
        let manifest = self.streamer.manifest();
        let grid = manifest.grid();
        for level in 0..grid.levels {
            // A cell's content reaches its loose bounds, half a cell past its edge.
            let pad = grid.cell_size_m(level) * 0.5;
            let mut query = bounds;
            query.min.0.x -= pad;
            query.min.0.z -= pad;
            query.max.0.x += pad;
            query.max.0.z += pad;
            for cell in grid.cell_range(level, query) {
                if manifest.find(cell).is_some() && self.streamer.state(cell) != CellState::Active {
                    return false;
                }
            }
        }
        true
    }
}
