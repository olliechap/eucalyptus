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

use std::collections::BTreeMap;

use euc_ecs::{EcsError, Entity, EntityGuid, World};

use crate::entities::{parse_entities, ENTITIES_KIND};
use crate::{
    payload_kind_hash, ActivationBudget, CellActivated, CellActivator, CellDeactivated, CellId,
    DataLayerId, LoadedPayload, PartitionRole, StepProgress, WorldError,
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
    activated: bool,
    deactivating: bool,
}

/// The state of the activation pipeline: the payload kinds and what each cell has live.
#[derive(Default)]
pub struct Activation {
    role: Option<PartitionRole>,
    kinds: Vec<(u64, Box<dyn CellPayloadKind>)>,
    cells: BTreeMap<CellId, LiveCell>,
    counters: ActivationCounters,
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
        if hash == payload_kind_hash(ENTITIES_KIND) || self.kinds.iter().any(|(h, _)| *h == hash) {
            return Err(WorldError::Budget(format!(
                "payload kind `{}` is already registered",
                kind.name()
            )));
        }
        self.kinds.push((hash, kind));
        Ok(())
    }

    /// The names of the registered kinds, in registration order.
    pub fn payload_kinds(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.kinds.iter().map(|(_, kind)| kind.name())
    }

    pub fn counters(&self) -> ActivationCounters {
        self.counters
    }

    /// The entities `cell` has spawned and not yet despawned, in spawn order.
    pub fn entities(&self, cell: CellId) -> &[Entity] {
        self.cells.get(&cell).map_or(&[], |live| &live.entities)
    }

    /// Entities spawned by cells and not yet despawned, over all cells.
    pub fn live_entities(&self) -> usize {
        self.cells.values().map(|live| live.entities.len()).sum()
    }

    /// The [`CellActivator`] for this tick: the pipeline with the world it works on.
    pub fn with_world<'a>(&'a mut self, world: &'a mut World) -> WorldActivator<'a> {
        WorldActivator {
            activation: self,
            world,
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
        let entities_hash = payload_kind_hash(ENTITIES_KIND);
        let server = self.is_server();
        for payload in payloads {
            if payload.record.kind == entities_hash {
                // Checked before anything is spawned, so a damaged payload fails the cell
                // with nothing to undo.
                parse_entities(cell, &payload.bytes)?;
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
            kind.on_loaded(cell, payload.record.layer, &payload.bytes, world)?;
        }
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
            self.cells.entry(cell).or_default();
            self.stage(cell, payloads, world)?;
            if let Some(live) = self.cells.get_mut(&cell) {
                live.staged = true;
            }
        }
        let entities_hash = payload_kind_hash(ENTITIES_KIND);
        let Some(live) = self.cells.get_mut(&cell) else {
            return Ok(StepProgress::Working);
        };
        while live.next.0 < payloads.len() {
            let payload = &payloads[live.next.0];
            if payload.record.kind != entities_hash {
                live.next = (live.next.0 + 1, 0);
                continue;
            }
            let parsed = parse_entities(cell, &payload.bytes)?;
            while live.next.1 < parsed.len() {
                if budget.entities_left == 0 {
                    return Ok(StepProgress::Working);
                }
                let index = live.next.1;
                live.next.1 += 1;
                let Some(guid) = parsed.guid(index) else {
                    continue;
                };
                if world.guid_entity(EntityGuid(guid)).is_some() {
                    // Already live: carried out of its cell, or persistent. Keep the live one.
                    self.counters.guids_already_live += 1;
                    continue;
                }
                budget.entities_left -= 1;
                let entity = world.spawn();
                live.entities.push(entity);
                self.counters.entities_spawned += 1;
                let decode = |reason: String| WorldError::PayloadDecode {
                    cell,
                    kind: ENTITIES_KIND,
                    reason,
                };
                match world.assign_guid(entity, EntityGuid(guid)) {
                    Ok(()) => {}
                    Err(err @ EcsError::DuplicateGuid { .. }) => {
                        return Err(decode(err.to_string()))
                    }
                    Err(err) => return Err(decode(err.to_string())),
                }
                for component in parsed.components(index) {
                    let value = euc_reflect::from_binary(component.value).map_err(|err| {
                        decode(format!(
                            "entity {guid:016x} component `{}`: {err}",
                            component.type_path
                        ))
                    })?;
                    world
                        .set_value(entity, component.type_path, &value)
                        .map_err(|err| {
                            decode(format!(
                                "entity {guid:016x} component `{}`: {err}",
                                component.type_path
                            ))
                        })?;
                }
            }
            live.next = (live.next.0 + 1, 0);
        }
        if !live.activated {
            live.activated = true;
            let loaded = live.loaded_kinds.clone();
            for index in loaded {
                self.kinds[index].1.on_activate(cell, world);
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
            return StepProgress::Done;
        };
        if !live.deactivating {
            live.deactivating = true;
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
            // Gameplay may have despawned it already; that is not an error.
            if world.despawn(entity).is_ok() {
                budget.entities_left -= 1;
                self.counters.entities_despawned += 1;
            }
        }
        let was_active = live.activated;
        let loaded = std::mem::take(&mut live.loaded_kinds);
        self.cells.remove(&cell);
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
}
