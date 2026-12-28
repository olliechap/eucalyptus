//! The activation pipeline (WPART-06): [`Activation`] turns a loaded cell's payloads into live
//! content, a slice at a time, and takes it away again.
//!
//! Entity payloads ([`crate::EntityPayload`]) become entities: each is spawned, given its
//! guid, and given its components by their registered paths through the ECS's reflected
//! `set_value`, so this crate names no component type. Every other payload goes to the
//! [`CellPayloadKind`] registered for its kind (terrain, navigation, population and so on), so
//! this crate names no other module's data either (module invariant 7).
//!
//! Work is sliced by the streamer's [`ActivationBudget`]: at most that many entities are
//! spawned or despawned in one tick across all cells, however dense a cell is. All of it
//! happens inside [`crate::WorldPartition::update`], which holds the world exclusively at a
//! point the caller chooses, so streaming changes the ECS only there (module invariant 3).

use std::cell::Cell;
use std::collections::BTreeMap;

use euc_ecs::{Entity, World};
use euc_memory::{ArenaSlice, ArenaView, CellArena, CellArenaConfig, CellArenas, CellMemory};

mod instances;
mod interiors;
mod layers;
mod parsed;
mod persist;

use layers::{place_entity, LiveLayer, Overridden, Placed};
pub use layers::{CellLayerActivated, CellLayerDeactivated};
pub use persist::{
    cell_delta_migrations, CellDelta, CellDeltas, DeltaRead, PersistCounters, SharedDelta,
    CELL_DELTA_TYPE_PATH, CELL_DELTA_VERSION,
};
use persist::{CellPersist, PersistShared};

use instances::{plan_run, step_runs, InstanceRun};
use parsed::{parse_payloads, Parsed};

use crate::entities::ENTITIES_KIND;
use crate::instance::{InstancePlacer, INSTANCES_KIND, LEVEL_KIND};
use interiors::LiveInterior;

use crate::{
    payload_kind_hash, ActivationBudget, CellActivated, CellActivator, CellDeactivated, CellId,
    DataLayerId, InteriorId, LoadedPayload, PartitionRole, StepProgress, WorldError,
};

/// Per-cell data owned by another module (terrain tiles, nav tiles, shelter masks), streamed
/// and sequenced with the cell. Registered once at startup with
/// [`Activation::register_payload_kind`].
pub trait CellPayloadKind: Send + Sync + 'static {
    /// The kind's name. Its [`payload_kind_hash`] is what manifests store, so it never changes
    /// once worlds are cooked with it.
    fn name(&self) -> &'static str;

    /// Whether a dedicated server needs this payload (colliders and nav do; render data does
    /// not). A server never loads a payload whose kind says no.
    fn server_relevant(&self) -> bool;

    /// The payload's bytes are here: decode and stage them. Called once per payload when the
    /// cell starts activating, before any of the cell's entities exist. An error fails the
    /// cell; `on_unloaded` is then called for everything that was loaded.
    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError>;

    /// Every entity of the cell is spawned: make the staged data live.
    fn on_activate(&mut self, cell: CellId, world: &mut World);

    /// The cell is going: take the data out of use. Called before the cell's entities are
    /// despawned, and only for a cell `on_activate` was called for.
    fn on_deactivate(&mut self, cell: CellId, world: &mut World);

    /// Drop everything staged for the cell. Called once for every cell `on_loaded` was called
    /// for, after `on_deactivate` if the cell got that far.
    fn on_unloaded(&mut self, cell: CellId, world: &mut World);

    /// A data layer was switched on for a cell that is already active (WPART-10): `on_loaded`
    /// has just been called with `layer`'s payloads and the layer's entities are spawned; make
    /// that data live. The default calls [`Self::on_activate`], which suits a kind whose
    /// `on_activate` makes live whatever is staged for the cell.
    fn on_layer_activate(&mut self, cell: CellId, _layer: DataLayerId, world: &mut World) {
        self.on_activate(cell, world);
    }

    /// A data layer is being switched off for a cell that stays active: take `layer`'s data
    /// out of use, and only that. Called before the layer's entities are despawned. The
    /// default does nothing, so the data stays in use until the cell goes; a kind whose data
    /// must leave with its layer implements this and [`Self::on_layer_unloaded`].
    fn on_layer_deactivate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    /// Drop what `on_loaded` staged for `layer` on a cell that stays active. Called after
    /// [`Self::on_layer_deactivate`]. When the whole cell goes instead, only `on_deactivate`
    /// and `on_unloaded` are called, and they cover every layer of the cell.
    fn on_layer_unloaded(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    /// [`Self::on_loaded`] with where to stage the payload's data (WPART-30): the cell's own
    /// arena while the cell itself is staging, so what the kind stores there is charged to the
    /// cell and freed in the one release at unload. This is what [`Activation`] calls; the
    /// default ignores `staging` and calls `on_loaded`, so a kind that keeps its data on the
    /// heap implements only that.
    fn on_loaded_staged(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _staging: &CellStaging<'_>,
        world: &mut World,
    ) -> Result<(), WorldError> {
        self.on_loaded(cell, layer, bytes, world)
    }

    /// Whether what this kind staged for `cell` is ready to go live (PHYS-06c), for a kind that
    /// hands the work of staging to a job instead of doing it on the tick thread. Asked once a
    /// tick from the tick the cell, or a data layer switched on later (`layer`), was staged,
    /// until it says yes: none of its entities is spawned before then, so nothing the cell
    /// holds moves before what it stands on is there. It must not block. An error fails the
    /// cell, or the layer on it, as one from `on_loaded` does. An
    /// interior's payloads are not asked about. The default is ready at once.
    fn staged_ready(
        &mut self,
        _cell: CellId,
        _layer: Option<DataLayerId>,
        _world: &mut World,
    ) -> Result<bool, WorldError> {
        Ok(true)
    }

    /// [`Self::on_activate`] with the staging the cell's payloads were loaded with, to read
    /// back what [`Self::on_loaded_staged`] stored. This is what [`Activation`] calls; the
    /// default calls `on_activate`. A data layer switched on later still goes through
    /// [`Self::on_layer_activate`], and its data was staged on the heap.
    fn on_activate_staged(&mut self, cell: CellId, _staging: &CellStaging<'_>, world: &mut World) {
        self.on_activate(cell, world);
    }

    /// Whether this kind's payloads may be part of an interior (WPART-15). False by default:
    /// an interior with a payload of a kind that says no fails, and its host does not. A kind
    /// that says yes implements [`Self::on_interior_loaded`] and the interior hooks it needs.
    fn supports_interiors(&self) -> bool {
        false
    }

    /// An interior's payload is here, as the interior starts activating on its active `host`:
    /// decode and stage it, apart from the host's own data, on the heap. An error fails the
    /// interior; [`Self::on_interior_unloaded`] is then called. The default refuses, for a kind
    /// that says it supports interiors and forgets this.
    fn on_interior_loaded(
        &mut self,
        host: CellId,
        _interior: InteriorId,
        _bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        Err(WorldError::PayloadDecode {
            cell: host,
            kind: self.name(),
            reason: "the kind does not load interior payloads".into(),
        })
    }

    /// Every entity of the interior is spawned: make what was staged for it live.
    fn on_interior_activate(&mut self, _host: CellId, _interior: InteriorId, _world: &mut World) {}

    /// The interior is going while its host stays: take its data out of use, and only that.
    /// Called before the interior's entities are despawned.
    fn on_interior_deactivate(&mut self, _host: CellId, _interior: InteriorId, _world: &mut World) {
    }

    /// Drop what was staged for the interior. Called once for every interior
    /// `on_interior_loaded` was called for.
    fn on_interior_unloaded(&mut self, _host: CellId, _interior: InteriorId, _world: &mut World) {}
}

/// Where a payload kind stages a cell's data (WPART-30): the cell's arena while the cell is
/// staging, or nothing for a data layer switched on after the cell is active, since a bump
/// arena cannot give back what a layer switched off again would leave (WPART-22). What a kind
/// stores is a `Copy` handle ([`ArenaSlice`]) that reads back only through the same cell's
/// arena, and only while it lives: the arena is released after the kind's `on_unloaded`.
///
/// What a kind stores in the arena through a staging [`Activation`] made is counted to that
/// kind (TERR-33), and shows in the cell's [`CellMemoryRow`].
#[derive(Clone, Copy, Debug)]
pub struct CellStaging<'a> {
    cell: CellId,
    arena: Option<&'a CellArena>,
    /// The bytes of the values stored in the arena through this staging, when counted.
    counted: Option<&'a Cell<u64>>,
}

impl<'a> CellStaging<'a> {
    /// Staging in `arena`, or on the heap when there is none.
    pub fn new(cell: CellId, arena: Option<&'a CellArena>) -> Self {
        Self {
            cell,
            arena,
            counted: None,
        }
    }

    /// Staging with no arena: keep the data on the heap.
    pub fn heap(cell: CellId) -> Self {
        Self::new(cell, None)
    }

    /// The same staging, adding the bytes of every value it stores in the arena to `counted`.
    fn counting(self, counted: &'a Cell<u64>) -> Self {
        Self {
            counted: Some(counted),
            ..self
        }
    }

    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// The cell's arena, or `None`: stage on the heap.
    pub fn arena(&self) -> Option<&'a CellArena> {
        self.arena
    }

    /// Copies `values` into the cell's arena. `Ok(None)` when there is no arena, so the kind
    /// keeps them itself; a store the arena refuses (its reserve, or the tag's budget) is
    /// [`WorldError::Budget`], which fails the cell like a damaged payload.
    pub fn store<T: Copy>(&self, values: &[T]) -> Result<Option<ArenaSlice<T>>, WorldError> {
        let Some(arena) = self.arena else {
            return Ok(None);
        };
        let stored = arena.store_slice(values).map_err(|err| {
            WorldError::Budget(format!(
                "cell {} could not stage {} bytes in its arena: {err}",
                self.cell,
                std::mem::size_of_val(values)
            ))
        })?;
        if let Some(counted) = self.counted {
            counted.set(counted.get() + std::mem::size_of_val(values) as u64);
        }
        Ok(Some(stored))
    }

    /// Counts `bytes` a kind stored in [`Self::arena`] itself, not through [`Self::store`] or
    /// [`Self::stage`], to it in the world's memory report (NAV-20: navigation's tiles move
    /// their own arrays into the arena). Does nothing with no arena.
    pub fn count_stored(&self, bytes: u64) {
        if let (Some(_), Some(counted)) = (self.arena, self.counted) {
            counted.set(counted.get() + bytes);
        }
    }

    /// What `at` was stored from, or `None` when another arena made it (another cell's, or
    /// an earlier arena of this cell) or there is no arena.
    pub fn read<T: Copy>(&self, at: ArenaSlice<T>) -> Option<&'a [T]> {
        self.arena?.slice(at)
    }

    /// Moves decoded `values` into the cell's arena for as long as the kind, or a world
    /// resource it hands them to, keeps the result (TERR-29): the [`StagedSlice`] reads the
    /// arena's copy through an [`ArenaView`], which keeps the cell's pages, and their charge,
    /// until it drops. With no arena (a data layer switched on later) the values stay on the
    /// heap. A store the arena refuses is [`WorldError::Budget`], as [`Self::store`]'s is.
    pub fn stage<T: Copy + Send + Sync>(
        &self,
        values: Vec<T>,
    ) -> Result<StagedSlice<T>, WorldError> {
        let Some(arena) = self.arena else {
            return Ok(StagedSlice::from(values));
        };
        let stored = self
            .store(&values)?
            .expect("the cell has an arena, so a store gives a handle");
        let view = arena
            .view(stored)
            .expect("a handle reads back from the arena that made it");
        Ok(StagedSlice(Staged::Arena(view)))
    }
}

/// Values a payload kind staged ([`CellStaging::stage`]): in the cell's arena, read through
/// a view that keeps the arena's pages while it lives, or on the heap (TERR-29). Reads as a
/// slice either way, so a reader does not know or care where the values are. Equal when the
/// values are, wherever each lives.
#[derive(Clone)]
pub struct StagedSlice<T>(Staged<T>);

#[derive(Clone)]
enum Staged<T> {
    Heap(Box<[T]>),
    Arena(ArenaView<T>),
}

impl<T: Copy> StagedSlice<T> {
    /// Whether the values are in a cell's arena rather than on the heap.
    pub fn in_arena(&self) -> bool {
        matches!(self.0, Staged::Arena(_))
    }

    /// The values on the heap: moved when they are there, copied out of the arena otherwise.
    pub fn into_vec(self) -> Vec<T> {
        match self.0 {
            Staged::Heap(values) => values.into_vec(),
            Staged::Arena(view) => view.to_vec(),
        }
    }
}

impl<T> From<Vec<T>> for StagedSlice<T> {
    fn from(values: Vec<T>) -> Self {
        StagedSlice(Staged::Heap(values.into_boxed_slice()))
    }
}

impl<T> Default for StagedSlice<T> {
    fn default() -> Self {
        StagedSlice(Staged::Heap(Box::default()))
    }
}

impl<T> std::ops::Deref for StagedSlice<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match &self.0 {
            Staged::Heap(values) => values,
            Staged::Arena(view) => view,
        }
    }
}

impl<T: PartialEq> PartialEq for StagedSlice<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for StagedSlice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// The bytes one payload kind staged in cell arenas (TERR-33): the values it stored, without
/// the arena's padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindBytes {
    /// The kind's [`CellPayloadKind::name`].
    pub kind: &'static str,
    pub bytes: u64,
}

/// One live cell's memory: its arena, and what each payload kind staged there (TERR-33). The
/// arena's used bytes less the kinds' is the activation's own (entity layouts, level
/// instances) and padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellMemoryRow {
    pub arena: CellMemory,
    /// The kinds that staged something in the cell, in registration order.
    pub kinds: Vec<KindBytes>,
}

impl CellMemoryRow {
    /// What `kind` staged in this cell; 0 for a kind that staged nothing.
    pub fn staged_bytes(&self, kind: &str) -> u64 {
        staged_bytes(&self.kinds, kind)
    }
}

/// The world's cell memory: a row per live cell arena, ascending by cell id, and each
/// registered kind's total over them, in registration order (TERR-33).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldMemory {
    pub cells: Vec<CellMemoryRow>,
    /// Every registered kind, in registration order, with 0 for one that staged nothing.
    pub kinds: Vec<KindBytes>,
}

impl WorldMemory {
    /// What `kind` staged over every live cell; 0 for a kind that staged nothing or is not
    /// registered.
    pub fn staged_bytes(&self, kind: &str) -> u64 {
        staged_bytes(&self.kinds, kind)
    }

    /// Bytes committed over every live cell arena: what the arenas charge their tag.
    pub fn committed_bytes(&self) -> u64 {
        self.cells.iter().map(|row| row.arena.committed_bytes).sum()
    }
}

fn staged_bytes(kinds: &[KindBytes], kind: &str) -> u64 {
    kinds
        .iter()
        .filter(|k| k.kind == kind)
        .map(|k| k.bytes)
        .sum()
}

/// Whether every kind of `loaded` is ready with what it staged for `cell`, or for `layer` on it
/// (PHYS-06c). Each is asked, so none waits a tick more for another.
fn kinds_ready(
    kinds: &mut [(u64, Box<dyn CellPayloadKind>)],
    loaded: &[usize],
    cell: CellId,
    layer: Option<DataLayerId>,
    world: &mut World,
) -> Result<bool, WorldError> {
    let mut ready = true;
    for &index in loaded {
        ready &= kinds[index].1.staged_ready(cell, layer, world)?;
    }
    Ok(ready)
}

/// Counters since the [`Activation`] was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ActivationCounters {
    pub entities_spawned: u64,
    pub entities_despawned: u64,
    /// Authored entities skipped because a live entity already holds their guid (an entity
    /// carried out of its cell, or a persistent one).
    pub guids_already_live: u64,
    /// Payloads skipped because no kind is registered for them.
    pub unknown_kind_payloads: u64,
    /// Payloads skipped on a server because their kind is not server-relevant.
    pub client_only_payloads: u64,
    /// Entities of a data layer applied over an entity the same cell already had, as an
    /// override of its components (WPART-10).
    pub overrides_applied: u64,
    /// Overrides taken away again, with the overridden values put back.
    pub overrides_restored: u64,
    /// Components an override added because the overridden entity had no such component;
    /// each is removed again with the last source that has it (WPART-36).
    pub override_components_added: u64,
    /// Level instances spawned, nested ones included (WPART-11).
    pub instances_spawned: u64,
    /// Instance overrides patched into a component as its entity was spawned.
    pub instance_overrides_applied: u64,
    /// Entity and level payloads parsed: each one once when its cell or data layer is
    /// staged, however many ticks it takes to spawn (WPART-24).
    pub payloads_parsed: u64,
}

#[derive(Debug, Default)]
struct LiveCell {
    /// Entities this cell spawned, in spawn order.
    entities: Vec<Entity>,
    /// Where the next entity comes from: the payload's position among the cell's payloads and
    /// the entity's index in it.
    next: (usize, usize),
    /// Indices into the registry of the kinds `on_loaded` was called for, in call order,
    /// without repeats.
    loaded_kinds: Vec<usize>,
    staged: bool,
    /// Every kind said its staged data is ready ([`CellPayloadKind::staged_ready`]).
    ready: bool,
    activated: bool,
    deactivating: bool,
    /// What each data layer spawned on this cell (WPART-10).
    layers: BTreeMap<DataLayerId, LiveLayer>,
    /// Entities of this cell whose components a layer overrides, by guid.
    overridden: BTreeMap<u64, Overridden>,
    /// The cell's instance lists, expanded, with how far each has been spawned (WPART-11).
    instance_runs: Vec<InstanceRun>,
    /// The cell's entity and level payloads, parsed once when it was staged (WPART-24).
    /// Emptied when the cell is active.
    parsed: Parsed,
    /// The cell's delta and the entities persistence follows (WPART-13).
    persist: CellPersist,
    /// The bytes each kind stored in the cell's arena, by index into the registry, ascending
    /// (TERR-33). Only kinds that stored something have an entry.
    staged_bytes: BTreeMap<usize, u64>,
    /// What each of the cell's interiors has live (WPART-15).
    interiors: BTreeMap<InteriorId, LiveInterior>,
}

impl LiveCell {
    fn count_staged(&mut self, kind: usize, counted: &Cell<u64>) {
        let bytes = counted.take();
        if bytes > 0 {
            *self.staged_bytes.entry(kind).or_default() += bytes;
        }
    }
}

/// The state of the activation pipeline: the payload kinds and what each cell has live.
#[derive(Default)]
pub struct Activation {
    role: Option<PartitionRole>,
    kinds: Vec<(u64, Box<dyn CellPayloadKind>)>,
    cells: BTreeMap<CellId, LiveCell>,
    counters: ActivationCounters,
    /// Priorities of the layers that have one other than 0.
    layer_priorities: BTreeMap<DataLayerId, i16>,
    /// What places each component of a level instance, by component path.
    placers: BTreeMap<String, Box<dyn InstancePlacer>>,
    /// The persistence hooks' rules, counters and the deltas of unloaded cells (WPART-13).
    persist: PersistShared,
    /// This build's component layout hashes, for checking what payloads were cooked for.
    layouts: parsed::LayoutCache,
    /// Each live cell's arena, by `CellId::to_bits` (WPART-22): opened with the cell's
    /// `LiveCell` and released where it is removed.
    arenas: Arenas,
}

/// The cell arenas, made with the default config until [`Activation::with_cell_arenas`].
struct Arenas(CellArenas);

impl Default for Arenas {
    fn default() -> Self {
        Self(CellArenas::new(CellArenaConfig::default()))
    }
}

impl std::fmt::Debug for Activation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Activation")
            .field(
                "kinds",
                &self.kinds.iter().map(|(_, k)| k.name()).collect::<Vec<_>>(),
            )
            .field("cells", &self.cells.len())
            .field("counters", &self.counters)
            .finish()
    }
}

impl Activation {
    /// An empty pipeline for a process of `role`.
    pub fn new(role: PartitionRole) -> Self {
        Self {
            role: Some(role),
            ..Self::default()
        }
    }

    /// Registers a payload kind. Kinds get their callbacks in registration order (and
    /// `on_deactivate` and `on_unloaded` in reverse). Refused when the name is taken, is the
    /// built-in `entities`, or hashes like another kind's.
    pub fn register_payload_kind(
        &mut self,
        kind: Box<dyn CellPayloadKind>,
    ) -> Result<(), WorldError> {
        let hash = payload_kind_hash(kind.name());
        let built_in = [ENTITIES_KIND, INSTANCES_KIND, LEVEL_KIND]
            .into_iter()
            .any(|name| hash == payload_kind_hash(name));
        if built_in || self.kinds.iter().any(|(h, _)| *h == hash) {
            return Err(WorldError::Budget(format!(
                "payload kind `{}` is already registered",
                kind.name()
            )));
        }
        self.kinds.push((hash, kind));
        Ok(())
    }

    /// Registers what places one component of a level instance's entities: `type_path` is the
    /// component's registered path. Refused when the path already has a placer.
    pub fn register_instance_placer(
        &mut self,
        type_path: &str,
        placer: Box<dyn InstancePlacer>,
    ) -> Result<(), WorldError> {
        if self.placers.contains_key(type_path) {
            return Err(WorldError::BadInstances(format!(
                "component `{type_path}` already has an instance placer"
            )));
        }
        self.placers.insert(type_path.to_string(), placer);
        Ok(())
    }

    /// The names of the registered kinds, in registration order.
    pub fn payload_kinds(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.kinds.iter().map(|(_, kind)| kind.name())
    }

    pub fn counters(&self) -> ActivationCounters {
        self.counters
    }

    /// The entities `cell`'s base content has spawned and not yet despawned, in spawn order.
    /// A data layer's are in [`Self::layer_entities`].
    pub fn entities(&self, cell: CellId) -> &[Entity] {
        self.cells.get(&cell).map_or(&[], |live| &live.entities)
    }

    /// Every entity a live cell owns (its base content, its layers' and the ones it adopted),
    /// with the cell, ascending by cell. A save leaves these to the cells' deltas (GAME-45).
    pub fn owned_entities(&self) -> impl Iterator<Item = (CellId, Entity)> + '_ {
        self.cells.iter().flat_map(|(cell, live)| {
            live.entities
                .iter()
                .chain(live.layers.values().flat_map(|layer| layer.entities.iter()))
                .chain(
                    live.interiors
                        .values()
                        .flat_map(|interior| interior.entities.iter()),
                )
                .map(move |entity| (*cell, *entity))
        })
    }

    /// Entities spawned by cells and not yet despawned, over all cells and layers.
    pub fn live_entities(&self) -> usize {
        self.cells
            .values()
            .map(|live| {
                live.entities.len()
                    + live
                        .layers
                        .values()
                        .map(|layer| layer.entities.len())
                        .sum::<usize>()
                    + live
                        .interiors
                        .values()
                        .map(|interior| interior.entities.len())
                        .sum::<usize>()
            })
            .sum()
    }

    /// The pipeline with each cell's arena made by `config` (WPART-22): the reserve and commit
    /// step of `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb`, and the tag the
    /// arenas are charged to (`MemTag::World` by default). Called before any cell is live; the
    /// arenas of live cells, if there are any, are released.
    pub fn with_cell_arenas(mut self, config: CellArenaConfig) -> Self {
        self.arenas = Arenas(CellArenas::new(config));
        self
    }

    /// Each live cell's arena, by `CellId::to_bits`.
    pub fn cell_arenas(&self) -> &CellArenas {
        &self.arenas.0
    }

    /// Appends what each live cell's arena holds to `out`, ascending by cell id: the
    /// streaming view's memory by cell.
    pub fn cell_memory(&self, out: &mut Vec<CellMemory>) {
        self.arenas.0.report(out);
    }

    /// Each live cell's arena with what each payload kind staged in it, and the world's totals
    /// by kind (TERR-33). Kinds are in registration order, so two reports of the same world
    /// list them alike.
    pub fn memory_report(&self) -> WorldMemory {
        let mut arenas = Vec::new();
        self.arenas.0.report(&mut arenas);
        let mut totals = vec![0u64; self.kinds.len()];
        let cells = arenas
            .into_iter()
            .map(|arena| {
                let staged = self
                    .cells
                    .get(&CellId::from_bits(arena.cell))
                    .map(|live| &live.staged_bytes);
                let kinds = staged
                    .into_iter()
                    .flatten()
                    .map(|(&index, &bytes)| {
                        totals[index] += bytes;
                        KindBytes {
                            kind: self.kinds[index].1.name(),
                            bytes,
                        }
                    })
                    .collect();
                CellMemoryRow { arena, kinds }
            })
            .collect();
        let kinds = self
            .kinds
            .iter()
            .zip(totals)
            .map(|((_, kind), bytes)| KindBytes {
                kind: kind.name(),
                bytes,
            })
            .collect();
        WorldMemory { cells, kinds }
    }

    /// The [`CellActivator`] for this tick: the pipeline with the world it works on.
    pub fn with_world<'a>(&'a mut self, world: &'a mut World) -> WorldActivator<'a> {
        WorldActivator {
            activation: self,
            world,
            hold: None,
        }
    }

    fn is_server(&self) -> bool {
        self.role == Some(PartitionRole::Server)
    }

    /// Hands every non-entity payload to its kind. Runs once per cell.
    fn stage(
        &mut self,
        cell: CellId,
        payloads: &[LoadedPayload],
        world: &mut World,
    ) -> Result<(), WorldError> {
        // Entity payloads and cooked levels are checked before anything is spawned, so a
        // damaged one fails the cell with nothing to undo, and kept for spawning.
        // The layouts go in the cell's arena, with the instances below (WPART-22).
        let arena = self.arenas.0.get(cell.to_bits());
        let parsed = parse_payloads(
            cell,
            payloads,
            &mut self.counters.payloads_parsed,
            world,
            &mut self.layouts,
            arena,
        )?;
        let instances_hash = payload_kind_hash(INSTANCES_KIND);
        let server = self.is_server();
        for (at, payload) in payloads.iter().enumerate() {
            if parsed.contains_key(&at) {
                continue;
            }
            if payload.record.kind == instances_hash {
                let run = plan_run(
                    cell,
                    payloads,
                    at,
                    &parsed,
                    self.arenas.0.get(cell.to_bits()),
                )?;
                self.cells.entry(cell).or_default().instance_runs.push(run);
                continue;
            }
            let Some(index) = self
                .kinds
                .iter()
                .position(|(h, _)| *h == payload.record.kind)
            else {
                self.counters.unknown_kind_payloads += 1;
                continue;
            };
            let kind = &mut self.kinds[index].1;
            if server && !kind.server_relevant() {
                self.counters.client_only_payloads += 1;
                continue;
            }
            let live = self.cells.entry(cell).or_default();
            if !live.loaded_kinds.contains(&index) {
                live.loaded_kinds.push(index);
            }
            if let Some(layer) = payload.record.layer {
                let kinds = &mut live.layers.entry(layer).or_default().kinds;
                if !kinds.contains(&index) {
                    kinds.push(index);
                }
            }
            // WPART-30: the kind may stage in the cell's arena, as the layouts above are;
            // TERR-33: what it stores there is counted to it.
            let counted = Cell::new(0);
            let staging =
                CellStaging::new(cell, self.arenas.0.get(cell.to_bits())).counting(&counted);
            let loaded =
                kind.on_loaded_staged(cell, payload.record.layer, &payload.bytes, &staging, world);
            if let Some(live) = self.cells.get_mut(&cell) {
                live.count_staged(index, &counted);
            }
            loaded?;
        }
        self.cells.entry(cell).or_default().parsed = parsed;
        Ok(())
    }

    fn activate(
        &mut self,
        cell: CellId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> Result<StepProgress, WorldError> {
        if !self.cells.get(&cell).is_some_and(|live| live.staged) {
            if !self.cells.contains_key(&cell) {
                // WPART-22: the cell's arena first, so a refused one leaves nothing to undo.
                self.arenas.0.open(cell.to_bits()).map_err(|err| {
                    WorldError::Budget(format!("cell {cell} could not open its arena: {err}"))
                })?;
                // WPART-13: the cell starts from the delta it left last time.
                let live = LiveCell {
                    persist: CellPersist::begin(&mut self.persist, cell),
                    ..LiveCell::default()
                };
                self.cells.insert(cell, live);
            }
            self.stage(cell, payloads, world)?;
            if let Some(live) = self.cells.get_mut(&cell) {
                live.staged = true;
            }
        }
        // PHYS-06c: nothing is spawned while a kind's staging job is still running.
        if let Some(live) = self.cells.get_mut(&cell)
            && !live.ready
        {
            live.ready = kinds_ready(&mut self.kinds, &live.loaded_kinds, cell, None, world)?;
            if !live.ready {
                return Ok(StepProgress::Working);
            }
        }
        let entities_hash = payload_kind_hash(ENTITIES_KIND);
        let arena = self.arenas.0.get(cell.to_bits());
        let Some(live) = self.cells.get_mut(&cell) else {
            return Ok(StepProgress::Working);
        };
        // Out of the cell while `place_entity` borrows it, and back whatever happens.
        let parsed = std::mem::take(&mut live.parsed);
        let mut spawn = || -> Result<StepProgress, WorldError> {
            while live.next.0 < payloads.len() {
                let payload = &payloads[live.next.0];
                let entities = match parsed.get(&live.next.0) {
                    Some(entities) if payload.record.kind == entities_hash => {
                        entities.payload(&payload.bytes, arena)
                    }
                    _ => {
                        live.next = (live.next.0 + 1, 0);
                        continue;
                    }
                };
                while live.next.1 < entities.len() {
                    if budget.entities_left == 0 {
                        return Ok(StepProgress::Working);
                    }
                    let index = live.next.1;
                    live.next.1 += 1;
                    let placed = place_entity(
                        &mut self.counters,
                        &mut self.persist,
                        &self.layer_priorities,
                        live,
                        cell,
                        payload.record.layer,
                        &entities,
                        index,
                        world,
                    )?;
                    if placed != Placed::Skipped {
                        budget.entities_left -= 1;
                    }
                }
                live.next = (live.next.0 + 1, 0);
            }
            Ok(StepProgress::Done)
        };
        let spawned = spawn();
        live.parsed = parsed;
        if spawned? == StepProgress::Working {
            return Ok(StepProgress::Working);
        }
        // Then the level instances, base content's and each layer's that came with the cell.
        let mut runs = std::mem::take(&mut live.instance_runs);
        let stepped = step_runs(
            &mut runs,
            None,
            arena,
            &self.placers,
            &mut self.counters,
            &mut self.persist,
            live,
            cell,
            payloads,
            budget,
            world,
        );
        live.instance_runs = runs;
        if stepped? == StepProgress::Working {
            return Ok(StepProgress::Working);
        }
        // WPART-13: last, the entities the cell adopted before it unloaded.
        if !live.activated && self.persist.enabled {
            while budget.entities_left > 0 {
                let Some((guid, values)) = live.persist.next_added() else {
                    break;
                };
                if world.guid_entity(guid).is_some() {
                    // Live already: released again, or restored by the save. Keep that one.
                    self.counters.guids_already_live += 1;
                    continue;
                }
                budget.entities_left -= 1;
                let entity = world.spawn();
                live.entities.push(entity);
                self.counters.entities_spawned += 1;
                if world.assign_guid(entity, guid).is_err() {
                    continue;
                }
                for (path, value) in &values {
                    // A component this build no longer has is left out; the cell still loads.
                    if world.set_value(entity, path, value).is_err() {
                        self.persist.dropped_component();
                    }
                }
                live.persist.added_spawned(&mut self.persist, entity, guid);
            }
            if live.persist.has_added_left() {
                return Ok(StepProgress::Working);
            }
        }
        if !live.activated {
            live.activated = true;
            live.parsed.clear();
            // Layers that came with the cell are complete with it.
            for layer in live.layers.values_mut() {
                layer.activated = true;
            }
            let loaded = live.loaded_kinds.clone();
            for index in loaded {
                let counted = Cell::new(0);
                let staging = CellStaging::new(cell, arena).counting(&counted);
                self.kinds[index]
                    .1
                    .on_activate_staged(cell, &staging, world);
                live.count_staged(index, &counted);
            }
            world.send_event(CellActivated { cell });
        }
        Ok(StepProgress::Done)
    }

    fn deactivate(
        &mut self,
        cell: CellId,
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> StepProgress {
        let Some(live) = self.cells.get_mut(&cell) else {
            // Nothing live; an arena without a cell would be a leak, so none is kept.
            self.arenas.0.release(cell.to_bits());
            return StepProgress::Done;
        };
        if !live.deactivating {
            live.deactivating = true;
            // The whole cell goes, so its layers are not undone one by one: their entities
            // join the cell's (and so go first), and nothing overridden is put back.
            live.overridden.clear();
            let layers = std::mem::take(&mut live.layers);
            let mut order: Vec<(i16, DataLayerId)> = layers
                .keys()
                .map(|id| (self.layer_priorities.get(id).copied().unwrap_or(0), *id))
                .collect();
            order.sort_unstable();
            let mut layers = layers;
            for (_, id) in order {
                if let Some(mut layer) = layers.remove(&id) {
                    live.entities.append(&mut layer.entities);
                }
            }
            // WPART-15: the streamer takes interiors down first; any still here go with the
            // cell, their entities first.
            for (interior, mut state) in std::mem::take(&mut live.interiors) {
                if state.activated {
                    for &index in state.kinds.iter().rev() {
                        self.kinds[index]
                            .1
                            .on_interior_deactivate(cell, interior, world);
                    }
                }
                for &index in state.kinds.iter().rev() {
                    self.kinds[index]
                        .1
                        .on_interior_unloaded(cell, interior, world);
                }
                live.entities.append(&mut state.entities);
            }
            if live.activated {
                let loaded = live.loaded_kinds.clone();
                for index in loaded.into_iter().rev() {
                    self.kinds[index].1.on_deactivate(cell, world);
                }
            }
        }
        let Some(live) = self.cells.get_mut(&cell) else {
            return StepProgress::Done;
        };
        // Newest first, the reverse of the spawn order.
        while let Some(entity) = live.entities.last().copied() {
            if budget.entities_left == 0 {
                return StepProgress::Working;
            }
            live.entities.pop();
            // WPART-13: what the player changed is read back before the entity goes.
            live.persist.retire(&mut self.persist, world, entity);
            // Gameplay may have despawned it already; that is not an error.
            if world.despawn(entity).is_ok() {
                budget.entities_left -= 1;
                self.counters.entities_despawned += 1;
            }
        }
        let was_active = live.activated;
        let loaded = std::mem::take(&mut live.loaded_kinds);
        if let Some(live) = self.cells.remove(&cell) {
            // WPART-13: the cell's delta goes back to the store.
            live.persist.finish(&mut self.persist, world, cell);
        }
        // WPART-22: everything the cell staged goes in one call. Nothing staged in it is
        // referenced any more: the cell's `LiveCell` is gone.
        self.arenas.0.release(cell.to_bits());
        for index in loaded.into_iter().rev() {
            self.kinds[index].1.on_unloaded(cell, world);
        }
        if was_active {
            world.send_event(CellDeactivated { cell });
        }
        StepProgress::Done
    }
}

/// An [`Activation`] with the world it works on for one tick. Made by
/// [`Activation::with_world`].
pub struct WorldActivator<'a> {
    activation: &'a mut Activation,
    world: &'a mut World,
    /// Says which released cells must stay active this tick (the HLOD rule).
    hold: Option<&'a dyn Fn(CellId) -> bool>,
}

impl<'a> WorldActivator<'a> {
    /// The same activator, keeping a released cell active while `hold` says so: the cell's
    /// stand-in is not on screen yet (module invariant 2).
    pub fn holding(mut self, hold: &'a dyn Fn(CellId) -> bool) -> Self {
        self.hold = Some(hold);
        self
    }
}

impl CellActivator for WorldActivator<'_> {
    fn activate(
        &mut self,
        cell: CellId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        self.activation.activate(cell, payloads, budget, self.world)
    }

    fn deactivate(&mut self, cell: CellId, budget: &mut ActivationBudget) -> StepProgress {
        self.activation.deactivate(cell, budget, self.world)
    }

    fn may_deactivate(&self, cell: CellId) -> bool {
        !self.hold.is_some_and(|hold| hold(cell))
    }

    fn activate_layer(
        &mut self,
        cell: CellId,
        layer: DataLayerId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        self.activation
            .activate_layer(cell, layer, payloads, budget, self.world)
    }

    fn deactivate_layer(
        &mut self,
        cell: CellId,
        layer: DataLayerId,
        budget: &mut ActivationBudget,
    ) -> StepProgress {
        self.activation
            .deactivate_layer(cell, layer, budget, self.world)
    }

    fn activate_interior(
        &mut self,
        host: CellId,
        interior: InteriorId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        self.activation
            .activate_interior(host, interior, payloads, budget, self.world)
    }

    fn deactivate_interior(
        &mut self,
        host: CellId,
        interior: InteriorId,
        budget: &mut ActivationBudget,
    ) -> StepProgress {
        self.activation
            .deactivate_interior(host, interior, budget, self.world)
    }
}
