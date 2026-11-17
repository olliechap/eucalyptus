//! [`WorldPartition`]: the planner, the cell state machine and the activation pipeline of one
//! world, run together once a tick.

use euc_ecs::World;
use euc_math::DAabb;

use crate::{
    gather_sources, Activation, CellId, CellIo, CellPayloadKind, CellState, CellStreamer,
    DataLayerId, DataLayerTable, HlodConfig, HlodRuntime, LayerContext, LayerState, PartitionRole,
    PlanStats, PlannerConfig, PlannerSource, StreamConfig, StreamingPlanner, WorldError,
    WorldManifest,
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
    // `pub(crate)`: the persistence hooks forward to it (WPART-13, `activate/persist.rs`).
    pub(crate) activation: Activation,
    sources: Vec<PlannerSource>,
    /// The world's data layers and their states (WPART-10).
    layers: DataLayerTable,
    /// The table revision the streamer was last given.
    layers_pushed: Option<u64>,
    /// The HLOD proxies: loaded, selected and faded each tick (WPART-09).
    hlod: HlodRuntime,
}

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// A partition over `manifest` for a process of `role`.
    pub fn new(
        manifest: WorldManifest<B>,
        role: PartitionRole,
        planner: PlannerConfig,
        stream: StreamConfig,
    ) -> Self {
        let layers = DataLayerTable::from_manifest(role, &manifest);
        let mut activation = Activation::new(role);
        for (layer, priority) in layers.priorities() {
            activation.set_layer_priority(layer, priority);
        }
        Self {
            planner: StreamingPlanner::new(planner),
            streamer: CellStreamer::new(manifest, stream),
            activation,
            sources: Vec::new(),
            layers,
            layers_pushed: None,
            hlod: HlodRuntime::new(match role {
                // A server draws nothing: no proxies, and nothing held for them.
                PartitionRole::Server => HlodConfig {
                    radius_m: [-1.0; 16],
                    ..HlodConfig::default()
                },
                _ => HlodConfig::default(),
            }),
        }
    }

    /// The same partition with these HLOD ranges and timings. Call it before the first
    /// `update`.
    pub fn with_hlod(mut self, config: HlodConfig) -> Self {
        self.hlod = HlodRuntime::new(config);
        self
    }

    /// The HLOD runtime: which proxies are resident and shown.
    pub fn hlod(&self) -> &HlodRuntime {
        &self.hlod
    }

    /// Replaces the layer records with a table that has names and conditions, after checking
    /// it against the manifest ([`DataLayerTable::check_against`]). Layers keep the states the
    /// new table holds, which is `Inactive` for one just read.
    pub fn set_layer_table(&mut self, table: DataLayerTable) -> Result<(), WorldError> {
        table.check_against(self.streamer.manifest())?;
        self.layers = table;
        self.layers_pushed = None;
        Ok(())
    }

    /// The world's data layers and their states.
    pub fn layers(&self) -> &DataLayerTable {
        &self.layers
    }

    /// The layer table, to apply a server's messages or drain its own.
    pub fn layers_mut(&mut self) -> &mut DataLayerTable {
        &mut self.layers
    }

    /// Sets a data layer's state by hand ([`DataLayerTable::set_state`]). Cells follow from
    /// the next `update`: new cells load with it, active cells get the layer as a diff.
    pub fn set_layer_state(
        &mut self,
        layer: DataLayerId,
        state: LayerState,
        tick: u64,
    ) -> Result<(), WorldError> {
        self.layers.set_state(layer, state, tick)
    }

    /// The state a data layer is set to. What one cell has of it is
    /// [`CellStreamer::cell_layer_state`].
    pub fn layer_state(&self, layer: DataLayerId) -> LayerState {
        self.layers.state(layer)
    }

    /// Evaluates the layers' conditions ([`DataLayerTable::evaluate`]). Call it before
    /// `update` whenever the context may have changed; it costs one pass over the layers.
    pub fn evaluate_layers(&mut self, tick: u64, context: &LayerContext) -> usize {
        self.layers.evaluate(tick, context)
    }

    /// Whether every active cell has every layer in the state it is set to
    /// ([`CellStreamer::layers_settled`]) and the streamer has the table's latest states.
    pub fn layers_settled(&self) -> bool {
        self.layers_pushed == Some(self.layers.revision()) && self.streamer.layers_settled()
    }

    /// Hands the table's states to the streamer when they changed.
    fn push_layer_states(&mut self) {
        let revision = self.layers.revision();
        if self.layers_pushed == Some(revision) {
            return;
        }
        // Layers the table no longer has go off.
        let stale: Vec<DataLayerId> = self
            .streamer
            .layer_states()
            .map(|(id, _)| id)
            .filter(|id| self.layers.get(*id).is_none())
            .collect();
        for id in stale {
            self.streamer.set_layer_state(id, LayerState::Inactive);
        }
        for (layer, state) in self.layers.iter() {
            self.streamer.set_layer_state(layer.id, state);
        }
        self.layers_pushed = Some(revision);
    }

    /// Registers another module's payload kind. Do it before the first `update`.
    pub fn register_payload_kind(
        &mut self,
        kind: Box<dyn CellPayloadKind>,
    ) -> Result<(), WorldError> {
        self.activation.register_payload_kind(kind)
    }

    /// Registers what places one component of a level instance's entities
    /// ([`Activation::register_instance_placer`]). Do it before the first `update`.
    pub fn register_instance_placer(
        &mut self,
        type_path: &str,
        placer: Box<dyn crate::InstancePlacer>,
    ) -> Result<(), WorldError> {
        self.activation.register_instance_placer(type_path, placer)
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
        self.push_layer_states();
        let stats = self.planner.plan(tick, sources, &mut self.streamer);
        // After the plan, so a cell released this tick starts its proxy fading in and is
        // held at once; before the state machine, which asks whether it may let the cell go.
        self.hlod.update(tick, sources, &self.streamer, io);
        let hlod = &self.hlod;
        let hold = |cell: CellId| hlod.holds(cell);
        let mut activator = self.activation.with_world(world).holding(&hold);
        self.streamer.update(tick, io, &mut activator);
        stats
    }

    pub fn planner(&self) -> &StreamingPlanner {
        &self.planner
    }

    pub fn streamer(&self) -> &CellStreamer<B> {
        &self.streamer
    }

    /// The state machine, to drain its transitions. Switch layers through
    /// [`Self::set_layer_state`]: the table's states are handed to the streamer whenever they
    /// change, which replaces a state set on the streamer directly.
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
