//! [`WorldPartition`]: the planner, the cell state machine and the activation pipeline of one
//! world, run together once a tick.

use std::collections::{BTreeSet, VecDeque};

use euc_ecs::World;
use euc_math::{DAabb, WorldPos};
use euc_memory::{MemorySystem, PressureLevel, PressureScope};

use crate::hlod_runtime::{has_content, ReadAhead};
use crate::planner::EDGE_PAD_M;
use crate::stats::{state_index, CELL_STATES};
use crate::{
    gather_sources, Activation, CellId, CellIo, CellPayloadKind, CellState, CellStreamer,
    DataLayerId, DataLayerTable, HlodConfig, HlodRuntime, InteriorConfig, InteriorId,
    InteriorPlanStats, LayerContext, LayerState, PartitionRole, PlanStats, PlannerConfig,
    PlannerSource, PortalGraph, PortalId, RegionPin, StreamConfig, StreamingPlanner, WorldError,
    WorldManifest,
};
use crate::{
    CellTransition, LocalOrigin, OriginConfig, OriginPolicy, OriginShift, PartitionSettings,
    StreamingStats,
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
    /// Where the local origin is and when it moves (WPART-07).
    origin: OriginPolicy,
    stats: StreamingStats,
    /// The content cells in range of a source and not active, last tick.
    missing: BTreeSet<CellId>,
    missing_scratch: BTreeSet<CellId>,
    /// The newest state changes, oldest first, at most [`TIMELINE_CAPACITY`].
    timeline: VecDeque<CellTransition>,
    last_shift: Option<OriginShift>,
    /// Where the memory pressure each `update` answers comes from (WPART-30).
    pressure: PressureInput,
    /// The world's interiors and portals, with door state (WPART-15).
    portals: PortalGraph,
    interior_config: InteriorConfig,
    interior_plan: InteriorPlanStats,
    /// The interiors seen or occupied and not active, last tick.
    interiors_missing: BTreeSet<InteriorId>,
    interiors_missing_scratch: BTreeSet<InteriorId>,
}

/// Where a [`WorldPartition`] takes the memory pressure it answers from (WPART-30). The level
/// is read once, at the start of each `update`, so one tick sees one level; the planner gives up
/// its keep margin and halts prefetch at Hard ([`StreamingPlanner::set_pressure`]), and at
/// Critical a cell held only for its proxy goes at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PressureInput {
    /// The process's memory: the worse of the global scope and the cell arenas' tag
    /// (`MemTag::World` by default), as `MemorySystem::scope_pressure` reads them. The same
    /// reservations give the same level, so streaming stays deterministic as far as the
    /// process's memory is; a host that needs more (a replay, a lockstep simulation) uses
    /// `Fixed`.
    #[default]
    Memory,
    /// A level the host gives: memory is not read.
    Fixed(PressureLevel),
}

/// How many state changes [`WorldPartition::timeline`] keeps.
pub const TIMELINE_CAPACITY: usize = 4_096;

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// A partition over `manifest` for a process of `role`.
    pub fn new(
        manifest: WorldManifest<B>,
        role: PartitionRole,
        planner: PlannerConfig,
        stream: StreamConfig,
    ) -> Self {
        let layers = DataLayerTable::from_manifest(role, &manifest);
        let portals = PortalGraph::from_manifest(&manifest);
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
            origin: OriginPolicy::new(OriginConfig {
                role,
                ..OriginConfig::default()
            })
            .expect("the default origin config is valid"),
            stats: StreamingStats::default(),
            missing: BTreeSet::new(),
            missing_scratch: BTreeSet::new(),
            timeline: VecDeque::new(),
            last_shift: None,
            pressure: PressureInput::Memory,
            portals,
            interior_config: InteriorConfig::default(),
            interior_plan: InteriorPlanStats::default(),
            interiors_missing: BTreeSet::new(),
            interiors_missing_scratch: BTreeSet::new(),
        }
    }

    /// The same partition with these interior radii. Call it before the first `update`.
    pub fn with_interiors(mut self, config: InteriorConfig) -> Self {
        self.interior_config = config;
        self
    }

    /// The interior radii in use.
    pub fn interior_config(&self) -> &InteriorConfig {
        &self.interior_config
    }

    /// The world's portal graph, with door state: `interior_at`, `portals`, `portal_openness`
    /// (WPART-15). What audio's propagation and anything else that walks the graph reads.
    pub fn portal_graph(&self) -> &PortalGraph {
        &self.portals
    }

    /// Sets a door's openness from gameplay, clamped to 0 to 1 ([`PortalGraph`]). False for a
    /// portal the world does not have or a NaN. Streaming follows from the next `update`.
    pub fn set_portal_openness(&mut self, portal: PortalId, openness: f32) -> bool {
        self.portals.set_portal_openness(portal, openness)
    }

    /// Seals or unseals a portal: streaming never looks through a sealed one. False for a
    /// portal the world does not have.
    pub fn set_portal_sealed(&mut self, portal: PortalId, sealed: bool) -> bool {
        self.portals.set_portal_sealed(portal, sealed)
    }

    /// The state of `interior`.
    pub fn interior_state(&self, interior: InteriorId) -> CellState {
        self.streamer.interior_state(interior)
    }

    /// What the last interior plan did.
    pub fn interior_plan_stats(&self) -> InteriorPlanStats {
        self.interior_plan
    }

    /// The interiors a source sees or stands in that were not active, as of the last `update`.
    pub fn interior_pop_ins(&self) -> impl ExactSizeIterator<Item = InteriorId> + '_ {
        self.interiors_missing.iter().copied()
    }

    /// Where the memory pressure each `update` answers comes from: the process's memory by
    /// default.
    pub fn set_pressure_input(&mut self, input: PressureInput) {
        self.pressure = input;
    }

    pub fn pressure_input(&self) -> PressureInput {
        self.pressure
    }

    /// The level `update` reads at its start.
    fn read_pressure(&self) -> PressureLevel {
        match self.pressure {
            PressureInput::Fixed(level) => level,
            PressureInput::Memory => {
                let tag = self.activation.cell_arenas().config().tag;
                MemorySystem::scope_pressure(PressureScope::Global)
                    .level
                    .max(MemorySystem::scope_pressure(PressureScope::Tag(tag)).level)
            }
        }
    }

    /// A partition over `manifest` with everything from `settings`
    /// ([`PartitionSettings::from_settings`] reads a game's resolved values).
    pub fn with_settings(
        manifest: WorldManifest<B>,
        settings: &PartitionSettings,
    ) -> Result<Self, WorldError> {
        let mut partition = Self::new(manifest, settings.role, settings.planner, settings.stream)
            .with_hlod(settings.hlod)
            .with_interiors(settings.interiors);
        partition.origin = OriginPolicy::new(settings.origin)?;
        partition.activation =
            std::mem::take(&mut partition.activation).with_cell_arenas(settings.cell_arenas);
        Ok(partition)
    }

    /// Appends what each live cell's arena holds to `out`, ascending by cell id: memory by
    /// cell, for a streaming view (WPART-22).
    pub fn cell_memory(&self, out: &mut Vec<euc_memory::CellMemory>) {
        self.activation.cell_memory(out);
    }

    /// Each live cell's arena with what each payload kind staged in it, and the world's totals
    /// by kind in registration order (TERR-33): memory by cell and by kind.
    pub fn memory_report(&self) -> crate::WorldMemory {
        self.activation.memory_report()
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

    /// Payloads of the kind named `name` are never read with their cell: their reader requests
    /// them itself through the game's [`crate::CellIo`], when it wants them (LGT-37: a cell's baked
    /// lighting keys, of which only the ones the sun wants are read). Do it before the first
    /// `update`. A kind deferred and also registered is never handed bytes.
    pub fn defer_payload_kind(&mut self, name: &str) {
        self.streamer
            .defer_kind(crate::manifest::payload_kind_hash(name));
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
        // WPART-30: one level for the whole tick, read before anything changes memory.
        let pressure = self.read_pressure();
        self.planner.set_pressure(pressure);
        // The origin first, at the tick boundary: everything this tick is in one frame.
        let shift = self.origin.update(tick, sources);
        let origin = LocalOrigin(self.origin.local_origin());
        if world.resource::<LocalOrigin>() != Some(&origin) {
            world.insert_resource(origin);
        }
        if let Some(shift) = shift {
            world.send_event(shift);
            self.stats.origin_shifts += 1;
        }
        self.last_shift = shift;
        self.planner.set_proxies(self.hlod.has_proxies());
        // WPART-15: interiors first, so the plan wants their hosts.
        self.interior_plan = self.planner.plan_interiors(
            tick,
            sources,
            &self.portals,
            &self.interior_config,
            &mut self.streamer,
        );
        // WPART-40: from inside, a cell out of sight goes to a proxy that is there already
        // and shown for a source here, not one read ahead of time (WPART-49).
        let hlod = &self.hlod;
        let resident = |cell: CellId| hlod.can_stand_in(cell);
        let stats = self
            .planner
            .plan_over_proxies(tick, sources, &resident, &mut self.streamer);
        // WPART-49: a want let go after its deadline passed is a miss, as one met late is.
        let interiors = u64::from(self.interior_plan.let_go_late);
        self.stats.interior_deadlines_missed += interiors;
        self.stats.deadlines_missed += interiors + u64::from(stats.let_go_late);
        self.stats.pressure = pressure;
        self.stats.cells_shed_on_pressure += u64::from(stats.shed);
        self.stats.prefetch_held_on_pressure += u64::from(stats.prefetch_held);
        // After the plan, so a cell released this tick starts its proxy fading in and is
        // held at once; before the state machine, which asks whether it may let the cell go.
        let read_ahead = ReadAhead {
            planner: self.planner.config(),
            pins: self.planner.pinned(),
            halted: pressure >= PressureLevel::Hard,
        };
        self.hlod
            .update_ahead(tick, sources, read_ahead, &self.streamer, io);
        let hlod = &self.hlod;
        // WPART-30: at Critical a released cell is not held for its proxy's fade. A cell held
        // because its proxy is still loading stays (WPART-33): nothing resident stands in for
        // it yet, and a visible cell never unloads before its HLOD is resident (invariant 2).
        // The state machine asks once per active released cell, and a cell let go then starts
        // to go, so each one dropped is counted once.
        let critical = pressure >= PressureLevel::Critical;
        let dropped = std::cell::Cell::new(0u64);
        let hold = |cell: CellId| {
            if !hlod.holds(cell) {
                return false;
            }
            if critical && !hlod.holds_for_load(cell) {
                dropped.set(dropped.get() + 1);
                return false;
            }
            true
        };
        let mut activator = self.activation.with_world(world).holding(&hold);
        self.streamer.update(tick, io, &mut activator);
        self.stats.holds_dropped_on_pressure += dropped.get();
        self.observe(tick, sources);
        stats
    }

    /// Takes the tick's state changes into the timeline and refreshes the stats.
    fn observe(&mut self, tick: u64, sources: &[PlannerSource]) {
        // Deadlines (WPART-48): each want once, when the cell becomes active, against when a
        // source was predicted to bring it inside its load radius.
        for transition in self.streamer.drain_transitions() {
            if transition.to == CellState::Active
                && let Some(met) = self.planner.judge_cell(transition.cell, transition.tick)
            {
                if met {
                    self.stats.deadlines_met += 1;
                } else {
                    self.stats.deadlines_missed += 1;
                }
            }
            if self.timeline.len() == TIMELINE_CAPACITY {
                self.timeline.pop_front();
            }
            self.timeline.push_back(transition);
        }
        // Interiors' deadlines (WPART-47): each want once, when the interior is staged, against
        // when a source was predicted to need it live. Lateness after that is a pop-in.
        for change in self.streamer.drain_interior_changes() {
            if change.state == CellState::Loaded
                && let Some(met) = self.planner.judge_interior(change.interior, change.tick)
            {
                if met {
                    self.stats.deadlines_met += 1;
                    self.stats.interior_deadlines_met += 1;
                } else {
                    self.stats.deadlines_missed += 1;
                    self.stats.interior_deadlines_missed += 1;
                }
            }
        }
        // Interior pop-ins (seen or occupied, not active) and holes (occupied, not active).
        self.interiors_missing_scratch.clear();
        let mut interior_holes = 0u64;
        for id in self.planner.interiors_seen() {
            if self.streamer.interior_state(id) != CellState::Active {
                self.interiors_missing_scratch.insert(id);
            }
        }
        for id in self.planner.interiors_occupied() {
            if self.streamer.interior_state(id) != CellState::Active {
                interior_holes += 1;
            }
        }
        let interior_events = self
            .interiors_missing_scratch
            .iter()
            .filter(|id| !self.interiors_missing.contains(id))
            .count() as u64;
        std::mem::swap(
            &mut self.interiors_missing,
            &mut self.interiors_missing_scratch,
        );

        // Pop-ins and holes: content cells within a level's load radius of where a source is
        // now (not where it is expected to be) that are not active.
        let manifest = self.streamer.manifest();
        let grid = *manifest.grid();
        let radii = self.planner.config().load_radius_m;
        self.missing_scratch.clear();
        let mut holes = 0u32;
        for source in sources {
            let (x, z) = (source.position.0.x, source.position.0.z);
            if !(x.is_finite() && z.is_finite()) {
                continue;
            }
            let scale = if source.radius_scale.is_finite() {
                f64::from(source.radius_scale.max(0.0))
            } else {
                1.0
            };
            for level in 0..grid.levels {
                let radius = radii[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 {
                    continue;
                }
                let radius = f64::from(radius) * scale;
                let reach = radius + grid.cell_size_m(level) * 0.5 + EDGE_PAD_M;
                let mut query = DAabb {
                    min: source.position,
                    max: source.position,
                };
                query.min.0.x -= reach;
                query.min.0.z -= reach;
                query.max.0.x += reach;
                query.max.0.z += reach;
                for cell in grid.cell_range(level, query) {
                    if self.streamer.state(cell) == CellState::Active {
                        continue;
                    }
                    let Some(record) = manifest.find(cell) else {
                        continue;
                    };
                    if !has_content(manifest, &record) {
                        continue;
                    }
                    let b = cell.loose_bounds(&grid);
                    let dx = (b.min.0.x - x).max(x - b.max.0.x).max(0.0);
                    let dz = (b.min.0.z - z).max(z - b.max.0.z).max(0.0);
                    if (dx * dx + dz * dz).sqrt() > radius {
                        continue;
                    }
                    // Out of sight of every source, or asked for on a source's way out and
                    // not needed yet (WPART-40).
                    if self.planner.is_out_of_sight(cell)
                        || self.planner.needed_tick(cell).is_some_and(|at| at > tick)
                    {
                        continue;
                    }
                    if self.missing_scratch.insert(cell)
                        && !self.hlod.is_represented(cell, &self.streamer)
                    {
                        holes += 1;
                    }
                }
            }
        }
        let new_events = self
            .missing_scratch
            .iter()
            .filter(|cell| !self.missing.contains(cell))
            .count() as u64;
        std::mem::swap(&mut self.missing, &mut self.missing_scratch);

        let stream = self.streamer.counters();
        let activation = self.activation.counters();
        let stats = &mut self.stats;
        stats.tick = tick;
        stats.cells = [0; 7];
        for state in CELL_STATES {
            stats.cells[state_index(state)] = self.streamer.cells_in_state(state).count() as u32;
        }
        stats.wanted = self.planner.wanted().len() as u32;
        stats.resident = self.streamer.resident_cells() as u32;
        stats.in_flight_bytes = self.streamer.in_flight_bytes();
        stats.held = self.hlod.held().len() as u32;
        stats.proxies_resident = self.hlod.resident_count() as u32;
        stats.proxies_shown = self.hlod.shown().len() as u32;
        stats.proxy_resident_bytes = self.hlod.resident_bytes();
        stats.proxy_in_flight_bytes = self.hlod.in_flight_bytes();
        let proxies = self.hlod.counters();
        stats.late_proxies_now = self.hlod.late_proxies().count() as u32;
        stats.late_proxy_ticks = proxies.late_proxy_ticks;
        stats.late_proxy_events = proxies.late_proxy_events;
        stats.live_entities = self.activation.live_entities() as u32;
        let arenas = self.activation.cell_arenas();
        stats.cell_arenas = arenas.len() as u32;
        stats.cell_arena_committed_bytes = arenas.committed_bytes();
        stats.cell_arena_used_bytes = arenas.used_bytes();
        stats.pop_ins_now = self.missing.len() as u32;
        stats.holes_now = holes;
        stats.pop_in_cell_ticks += self.missing.len() as u64;
        stats.pop_in_events += new_events;
        stats.hole_cell_ticks += u64::from(holes);
        stats.requests = stream.requests;
        stats.read_failures = stream.read_failures;
        stats.timeouts = stream.timeouts;
        stats.cells_failed = stream.cells_failed;
        stats.cells_activated = stream.activated;
        stats.cells_deactivated = stream.deactivated;
        stats.entities_spawned = activation.entities_spawned;
        stats.entities_despawned = activation.entities_despawned;
        stats.interiors = [0; 7];
        for state in CELL_STATES {
            stats.interiors[state_index(state)] =
                self.streamer.interiors_in_state(state).count() as u32;
        }
        stats.interior_pop_ins_now = self.interiors_missing.len() as u32;
        stats.interior_pop_in_ticks += self.interiors_missing.len() as u64;
        stats.interior_pop_in_events += interior_events;
        stats.interior_hole_ticks += interior_holes;
    }

    /// The partition's numbers as of the last `update`.
    pub fn stats(&self) -> StreamingStats {
        self.stats
    }

    /// The newest state changes, oldest first: at most [`TIMELINE_CAPACITY`] of them. `update`
    /// moves the state machine's changes here, so read them here, not from the streamer.
    pub fn timeline(&self) -> impl ExactSizeIterator<Item = CellTransition> + '_ {
        self.timeline.iter().copied()
    }

    /// The content cells in range of a source and not active, as of the last `update`.
    pub fn pop_ins(&self) -> impl ExactSizeIterator<Item = CellId> + '_ {
        self.missing.iter().copied()
    }

    /// Where the local origin is: what client-side `f32` positions are measured from.
    pub fn local_origin(&self) -> WorldPos {
        self.origin.local_origin()
    }

    /// The origin policy and its counts.
    pub fn origin(&self) -> &OriginPolicy {
        &self.origin
    }

    /// The origin shift the last `update` made, if it made one. It is also sent as an
    /// [`OriginShift`] event; a client's render side reads either and rebases in the same
    /// tick (module invariant 5).
    pub fn last_origin_shift(&self) -> Option<OriginShift> {
        self.last_shift
    }

    pub fn planner(&self) -> &StreamingPlanner {
        &self.planner
    }

    pub fn streamer(&self) -> &CellStreamer<B> {
        &self.streamer
    }

    /// The state machine. Its transitions are in [`Self::timeline`]. Switch layers through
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

    /// Pins a region ([`StreamingPlanner::pin`]): its cells load and stay, whatever the
    /// sources do, until [`Self::unpin`]. For a teleport's landing, a cutscene's set, an
    /// editor's or a tool's forced load. The HLOD proxies in range of the region are read with it
    /// and kept (WPART-49), and shown only once a source has them in range.
    pub fn pin_region(&mut self, bounds: DAabb) -> RegionPin {
        self.planner.pin(bounds)
    }

    /// Lets a pinned region go. False when there is no such pin.
    pub fn unpin(&mut self, pin: RegionPin) -> bool {
        self.planner.unpin(pin)
    }

    /// Whether every cell with content that can reach into `bounds` is active, at every level,
    /// and every interior whose bounds touch it (WPART-15): the check before a teleport lands
    /// or a fade lifts. It never blocks. A region with no content is ready.
    ///
    /// For bounds inside a pinned region the HLOD proxies in range of that region must be
    /// resident too, except one whose read has failed (WPART-49). So must those in range of a source
    /// in `bounds` as of the last `update`, and of a place in `bounds` a scripted source says it
    /// will be at within its look-ahead: a cinematic waits here with its source and no pin
    /// (WPART-50). Nothing reads proxies for a place with neither, so there they are not waited for.
    pub fn is_region_ready(&self, bounds: DAabb) -> bool {
        let mut interiors = Vec::new();
        self.portals.interiors_overlapping(bounds, &mut interiors);
        if interiors
            .iter()
            .any(|id| self.streamer.interior_state(*id) != CellState::Active)
        {
            return false;
        }
        let inside = |outer: &DAabb| {
            outer.min.0.x <= bounds.min.0.x
                && outer.min.0.z <= bounds.min.0.z
                && outer.max.0.x >= bounds.max.0.x
                && outer.max.0.z >= bounds.max.0.z
        };
        if self
            .planner
            .pinned()
            .iter()
            .any(|(pin, outer)| inside(outer) && !self.hlod.pin_ready(*pin))
        {
            return false;
        }
        let manifest = self.streamer.manifest();
        let grid = manifest.grid();
        if !self.hlod.sources_ready(bounds, grid) {
            return false;
        }
        for level in 0..grid.levels {
            // A cell's content reaches its loose bounds, half a cell past its edge.
            let pad = grid.cell_size_m(level) * 0.5;
            let mut query = bounds;
            query.min.0.x -= pad;
            query.min.0.z -= pad;
            query.max.0.x += pad;
            query.max.0.z += pad;
            for cell in grid.cell_range(level, query) {
                let waiting = manifest
                    .find(cell)
                    .is_some_and(|record| has_content(manifest, &record))
                    && self.streamer.state(cell) != CellState::Active;
                if waiting {
                    return false;
                }
            }
        }
        true
    }
}
