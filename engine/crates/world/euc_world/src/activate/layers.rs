//! Data layers in the activation pipeline (WPART-10): what each layer has live on a cell, so
//! one layer can be switched on or off there without touching the rest, and the override
//! order between layers.
//!
//! What is live depends only on which layers are on, never on the order they were switched.
//! For each guid, the **sources** are the base payload and the active layers of the cell that
//! hold an entity with it, in override order: base content first, then layers by priority,
//! then id. Then:
//!
//! - The entity exists while it has a source. The lowest source **owns** it: the entity has
//!   the components that source gives it.
//! - Every higher source **overrides**: each component it has wins over the sources below,
//!   and a component the owner does not have is added (WPART-36). When the last source that
//!   has such a component goes, the component is removed again
//!   ([`euc_ecs::World::remove_value`]).
//!
//! So a night layer that holds a street lamp of the base content turns that lamp on, and
//! switching the layer off puts back the value from before, and takes away a light component
//! the night layer gave a lamp that had none. A layer entity nothing below has
//! is simply added and removed with its layer. When the owner of a shared entity leaves, the
//! entity is spawned again from the next source; when a source arrives below the owner, the
//! entity is spawned again from the newcomer. In both cases the guid stays and the `Entity`
//! changes, so the result is what loading the cell with those layers gives.
//!
//! An entity that is live but not this cell's (carried in, or persistent) is left alone, as
//! for base content.

use std::collections::BTreeMap;

use euc_ecs::{EcsError, Entity, EntityGuid, Event, World};
use euc_reflect::Value;

use super::instances::{plan_run, step_runs};
use super::parsed::{parse_payloads, Parsed};
use super::persist::PersistShared;
use super::{Activation, ActivationCounters, CellStaging, LiveCell};
use crate::entities::{EntityPayload, ENTITIES_KIND};
use crate::instance::INSTANCES_KIND;
use crate::{
    payload_kind_hash, ActivationBudget, CellId, DataLayerId, LoadedPayload, StepProgress,
    WorldError,
};

/// A data layer finished coming up on a cell that was already active. Layers that come with
/// a cell are covered by its [`crate::CellActivated`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellLayerActivated {
    pub cell: CellId,
    pub layer: DataLayerId,
}

impl Event for CellLayerActivated {}

/// A data layer was taken away from a cell that stays active.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellLayerDeactivated {
    pub cell: CellId,
    pub layer: DataLayerId,
}

impl Event for CellLayerDeactivated {}

/// What one data layer has live on one cell.
#[derive(Debug, Default)]
pub(super) struct LiveLayer {
    /// Entities the layer spawned, in spawn order.
    pub(super) entities: Vec<Entity>,
    /// Guids of entities this layer shares with another source of the cell, as owner or as
    /// override; a guid may be listed more than once.
    shared: Vec<u64>,
    /// Where the next entity comes from, as for the cell.
    next: (usize, usize),
    /// Registry indices of the kinds that were given a payload of this layer.
    pub(super) kinds: Vec<usize>,
    /// The layer's entity and level payloads, parsed once when it was staged (WPART-24).
    /// Emptied when the layer is active.
    parsed: Parsed,
    staged: bool,
    /// Every kind said the layer's staged data is ready (PHYS-06c).
    ready: bool,
    pub(super) activated: bool,
    deactivating: bool,
}

/// The override order: base content below every layer, then priority, then layer id.
type SourceKey = (u8, i16, u32);

const BASE_KEY: SourceKey = (0, 0, 0);

/// One source of a shared entity: the base payload or a layer, with what it says the
/// entity's components are.
#[derive(Debug)]
struct Source {
    key: SourceKey,
    /// `None` for base content.
    layer: Option<DataLayerId>,
    /// For the owner, the values it gave the components a higher source overrides, taken
    /// from the world when the override arrived (or all of them, when the owner arrived
    /// after). For an override, every component of its payload entity.
    components: Vec<(String, Value)>,
    /// For the owner: component paths it is known not to have, which a higher source adds
    /// and which are removed when no source has them (WPART-36). Empty for an override.
    absent: Vec<String>,
}

/// An entity of a cell that more than one source holds.
#[derive(Debug)]
pub(super) struct Overridden {
    entity: Entity,
    /// Ascending by key: the first owns the entity, the rest override it.
    sources: Vec<Source>,
}

fn find<'a>(components: &'a [(String, Value)], path: &str) -> Option<&'a Value> {
    components
        .iter()
        .find(|(name, _)| name == path)
        .map(|(_, value)| value)
}

impl Overridden {
    /// Writes the value `path` should have now: the highest source's that has it, or, for a
    /// component the owner lacks and no source has any more, none: it is removed. A path
    /// the owner is not known to have or lack is not written: no override touches it.
    fn apply(&self, path: &str, world: &mut World) -> Result<(), EcsError> {
        let Some(owner) = self.sources.first() else {
            return Ok(());
        };
        let lacks = owner.absent.iter().any(|absent| absent == path);
        if !lacks && find(&owner.components, path).is_none() {
            return Ok(());
        }
        match self
            .sources
            .iter()
            .rev()
            .find_map(|source| find(&source.components, path))
        {
            Some(value) => world.set_value(self.entity, path, value),
            None if lacks => world.remove_value(self.entity, path).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Writes every component the owner is known to have or to lack.
    fn apply_all(&self, world: &mut World) -> Result<(), EcsError> {
        let Some(owner) = self.sources.first() else {
            return Ok(());
        };
        for path in owner
            .components
            .iter()
            .map(|(path, _)| path)
            .chain(&owner.absent)
        {
            self.apply(path, world)?;
        }
        Ok(())
    }

    /// The owner holds every component of its payload entity: what the sources above it have
    /// and it does not is what it lacks.
    fn owner_lacks_the_rest(&mut self) {
        let Some((owner, above)) = self.sources.split_first_mut() else {
            return;
        };
        owner.absent.clear();
        for source in above.iter() {
            for (path, _) in &source.components {
                if find(&owner.components, path).is_none() && !owner.absent.contains(path) {
                    owner.absent.push(path.clone());
                }
            }
        }
    }

    /// Every component path a source of this entity writes or takes away.
    fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = Vec::new();
        for source in &self.sources {
            let named = source
                .components
                .iter()
                .map(|(path, _)| path)
                .chain(&source.absent);
            for path in named {
                if !paths.contains(&path.as_str()) {
                    paths.push(path);
                }
            }
        }
        paths
    }
}

/// What [`place_entity`] did with a payload entity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Placed {
    Spawned,
    Overrode,
    /// Already live and not this cell's to override: left alone.
    Skipped,
}

fn layer_key(priorities: &BTreeMap<DataLayerId, i16>, layer: DataLayerId) -> SourceKey {
    (1, priorities.get(&layer).copied().unwrap_or(0), layer.0)
}

/// Spawns entity `index` of `parsed` for `cell` (and `layer`, for a layer's payload), or
/// applies it as an override when the cell already has an entity with its guid.
#[allow(clippy::too_many_arguments)]
pub(super) fn place_entity(
    counters: &mut ActivationCounters,
    persist: &mut PersistShared,
    priorities: &BTreeMap<DataLayerId, i16>,
    live: &mut LiveCell,
    cell: CellId,
    layer: Option<DataLayerId>,
    parsed: &EntityPayload<'_>,
    index: usize,
    world: &mut World,
) -> Result<Placed, WorldError> {
    let Some(guid) = parsed.guid(index) else {
        return Ok(Placed::Skipped);
    };
    let decode = |reason: String| WorldError::PayloadDecode {
        cell,
        kind: ENTITIES_KIND,
        reason,
    };
    let component_error = |path: &str, err: &dyn std::fmt::Display| {
        format!("entity {guid:016x} component `{path}`: {err}")
    };
    // WPART-13: an entity the cell's delta lists as removed is spawned from no source.
    if live.persist.suppressed(persist, guid) {
        return Ok(Placed::Skipped);
    }

    if let Some(existing) = world.guid_entity(EntityGuid(guid)) {
        // Base content never overrides: a live guid is an entity carried out of its cell, or
        // a persistent one. Keep the live one.
        let Some(layer) = layer else {
            counters.guids_already_live += 1;
            return Ok(Placed::Skipped);
        };
        let key = layer_key(priorities, layer);
        // Whose it is: this cell's base content, one of its layers, or not this cell's.
        let owner: Option<Option<DataLayerId>> = if live.entities.contains(&existing) {
            Some(None)
        } else {
            live.layers
                .iter()
                .find(|(other, state)| **other != layer && state.entities.contains(&existing))
                .map(|(other, _)| Some(*other))
        };
        let Some(owner) = owner else {
            counters.guids_already_live += 1;
            return Ok(Placed::Skipped);
        };
        let owner_key = owner.map_or(BASE_KEY, |other| layer_key(priorities, other));
        let mut components = Vec::new();
        for component in parsed.components(index) {
            let path = component.type_path;
            let value = euc_reflect::from_binary(component.value)
                .map_err(|err| decode(component_error(path, &err)))?;
            // An unknown component path is an error here as it is when spawning.
            world
                .reflected_path(path)
                .map_err(|err| decode(component_error(path, &err)))?;
            components.push((path.to_string(), value));
        }
        let record = live.overridden.entry(guid).or_insert_with(|| Overridden {
            entity: existing,
            sources: vec![Source {
                key: owner_key,
                layer: owner,
                components: Vec::new(),
                absent: Vec::new(),
            }],
        });
        live.layers.entry(layer).or_default().shared.push(guid);
        counters.overrides_applied += 1;

        if key > owner_key {
            // An override. What the owner gave each component this layer touches is kept, so
            // it can be put back.
            // WPART-13: the player's changes are read back first and put on top again below,
            // and what is kept is the authored value, not the player's.
            live.persist.before_write(persist, world, guid);
            for (path, _) in &components {
                let owner = &record.sources[0];
                if find(&owner.components, path).is_some() || owner.absent.contains(path) {
                    continue;
                }
                let before = match live.persist.authored(guid, path) {
                    Some(authored) => Ok(Some(authored)),
                    None => world.get_value(existing, path),
                };
                match before {
                    Ok(Some(before)) => record.sources[0].components.push((path.clone(), before)),
                    // The owner lacks it: this override adds it, and it goes again with the
                    // last source that has it (WPART-36).
                    Ok(None) => {
                        record.sources[0].absent.push(path.clone());
                        counters.override_components_added += 1;
                    }
                    Err(err) => return Err(decode(component_error(path, &err))),
                }
            }
            let at = record.sources.partition_point(|source| source.key < key);
            record.sources.insert(
                at,
                Source {
                    key,
                    layer: Some(layer),
                    components,
                    absent: Vec::new(),
                },
            );
            let record = &live.overridden[&guid];
            for (path, _) in &record.sources[at].components {
                record
                    .apply(path, world)
                    .map_err(|err| decode(component_error(path, &err)))?;
            }
            let written = record.sources[at].components.iter();
            live.persist
                .rewritten(persist, world, guid, written.map(|(path, _)| path.as_str()));
            return Ok(Placed::Overrode);
        }

        // This layer is below the entity's owner, so it is the owner from now on: the entity
        // is spawned again with this layer's components, and the old owner becomes an
        // override with the values it had for them, and for the components only it had,
        // which it adds over the new owner as on a fresh load (WPART-36).
        // WPART-13: the player's changes are read back before the entity is spawned again.
        live.persist.before_write(persist, world, guid);
        let old = &mut record.sources[0];
        // The old owner's own components: every reflected component the entity holds that
        // no source above added, but its guid. One gameplay gave the entity counts as the
        // owner's.
        let guid_path = euc_reflect::Reflect::type_name(&EntityGuid(guid));
        let mut own: Vec<&str> = components.iter().map(|(path, _)| path.as_str()).collect();
        for path in world.reflected_names() {
            if path == guid_path
                || own.contains(&path)
                || old.absent.iter().any(|absent| absent == path)
            {
                continue;
            }
            if matches!(world.get_value(existing, path), Ok(Some(_))) {
                own.push(path);
            }
        }
        let own: Vec<String> = own.into_iter().map(str::to_string).collect();
        let mut kept = Vec::new();
        for path in &own {
            // The old owner's own value: what was kept when something overrode it, else what
            // it was spawned with (WPART-13), else what the world holds, which nothing has
            // overridden.
            // A component a source above added is not the old owner's.
            if old.absent.contains(path) {
                continue;
            }
            let value = match find(&old.components, path) {
                Some(value) => Some(value.clone()),
                None => match live.persist.authored(guid, path) {
                    Some(authored) => Some(authored),
                    None => world
                        .get_value(existing, path)
                        .map_err(|err| decode(component_error(path, &err)))?,
                },
            };
            if let Some(value) = value {
                kept.push((path.clone(), value));
            }
        }
        old.components = kept;
        // An override lacks nothing: what it does not have, the owner below decides.
        old.absent.clear();
        if let Some(other) = owner
            && let Some(state) = live.layers.get_mut(&other)
        {
            state.entities.retain(|entity| *entity != existing);
            state.shared.push(guid);
        }
        if world.despawn(existing).is_ok() {
            counters.entities_despawned += 1;
        }
        let entity = world.spawn();
        counters.entities_spawned += 1;
        live.layers.entry(layer).or_default().entities.push(entity);
        world
            .assign_guid(entity, EntityGuid(guid))
            .map_err(|err| decode(err.to_string()))?;
        for (path, value) in &components {
            world
                .set_value(entity, path, value)
                .map_err(|err| decode(component_error(path, &err)))?;
        }
        let Some(record) = live.overridden.get_mut(&guid) else {
            return Ok(Placed::Spawned);
        };
        record.entity = entity;
        record.sources.insert(
            0,
            Source {
                key,
                layer: Some(layer),
                components,
                absent: Vec::new(),
            },
        );
        record.owner_lacks_the_rest();
        record
            .apply_all(world)
            .map_err(|err| decode(format!("entity {guid:016x}: {err}")))?;
        let written = record.paths();
        live.persist
            .spawned(persist, world, entity, guid, written.into_iter());
        return Ok(Placed::Spawned);
    }

    let entity = world.spawn();
    match layer {
        None => live.entities.push(entity),
        Some(layer) => live.layers.entry(layer).or_default().entities.push(entity),
    }
    counters.entities_spawned += 1;
    world
        .assign_guid(entity, EntityGuid(guid))
        .map_err(|err| decode(err.to_string()))?;
    for component in parsed.components(index) {
        let path = component.type_path;
        let value = euc_reflect::from_binary(component.value)
            .map_err(|err| decode(component_error(path, &err)))?;
        world
            .set_value(entity, path, &value)
            .map_err(|err| decode(component_error(path, &err)))?;
    }
    let written = parsed
        .components(index)
        .map(|component| component.type_path);
    live.persist.spawned(persist, world, entity, guid, written);
    Ok(Placed::Spawned)
}

impl Activation {
    /// Sets a layer's place in the override order: where two layers override the same
    /// component of an entity, the higher priority wins, then the higher id. A layer never
    /// set has priority 0. [`crate::WorldPartition`] sets every layer's from the manifest.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        if priority == 0 {
            self.layer_priorities.remove(&layer);
        } else {
            self.layer_priorities.insert(layer, priority);
        }
    }

    /// The entities `layer` has spawned on `cell` and not yet despawned, in spawn order.
    /// Entities the layer only overrides are the cell's, not the layer's.
    pub fn layer_entities(&self, cell: CellId, layer: DataLayerId) -> &[Entity] {
        self.cells
            .get(&cell)
            .and_then(|live| live.layers.get(&layer))
            .map_or(&[], |state| &state.entities)
    }

    /// How many of `cell`'s entities have a component overridden by a layer right now.
    pub fn overridden_entities(&self, cell: CellId) -> usize {
        self.cells
            .get(&cell)
            .map_or(0, |live| live.overridden.len())
    }

    /// Makes `layer`'s payloads live on a cell that is already active.
    pub(super) fn activate_layer(
        &mut self,
        cell: CellId,
        layer: DataLayerId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> Result<StepProgress, WorldError> {
        let server = self.is_server();
        let entities_hash = payload_kind_hash(ENTITIES_KIND);
        let Some(live) = self.cells.get_mut(&cell) else {
            // Not a live cell: there is nothing to add a layer to.
            return Ok(StepProgress::Done);
        };
        let state = live.layers.entry(layer).or_default();
        if state.activated {
            return Ok(StepProgress::Done);
        }
        if !state.staged {
            state.staged = true;
            // Checked before anything is spawned, and kept for spawning.
            let parsed = parse_payloads(
                cell,
                payloads,
                &mut self.counters.payloads_parsed,
                world,
                &mut self.layouts,
                // On the heap: a layer switched off again on a live cell would leave its
                // layouts in the cell's arena until the cell goes (WPART-22).
                None,
            )?;
            let instances_hash = payload_kind_hash(INSTANCES_KIND);
            for (at, payload) in payloads.iter().enumerate() {
                if parsed.contains_key(&at) {
                    continue;
                }
                if payload.record.kind == instances_hash {
                    // The layer's own instance list, against the levels listed with it.
                    let mut run = plan_run(cell, payloads, at, &parsed, None)?;
                    run.layer = Some(layer);
                    live.instance_runs.push(run);
                    continue;
                }
                let Some(index) = self
                    .kinds
                    .iter()
                    .position(|(hash, _)| *hash == payload.record.kind)
                else {
                    self.counters.unknown_kind_payloads += 1;
                    continue;
                };
                let kind = &mut self.kinds[index].1;
                if server && !kind.server_relevant() {
                    self.counters.client_only_payloads += 1;
                    continue;
                }
                if !live.loaded_kinds.contains(&index) {
                    live.loaded_kinds.push(index);
                }
                let state = live.layers.entry(layer).or_default();
                if !state.kinds.contains(&index) {
                    state.kinds.push(index);
                }
                // A layer switched on later stages on the heap (WPART-22, WPART-30).
                kind.on_loaded_staged(
                    cell,
                    Some(layer),
                    &payload.bytes,
                    &CellStaging::heap(cell),
                    world,
                )?;
            }
            live.layers.entry(layer).or_default().parsed = parsed;
        }
        let state = live.layers.entry(layer).or_default();
        if !state.ready {
            state.ready =
                super::kinds_ready(&mut self.kinds, &state.kinds, cell, Some(layer), world)?;
            if !state.ready {
                return Ok(StepProgress::Working);
            }
        }
        let mut next = live.layers.get(&layer).map_or((0, 0), |state| state.next);
        // Out of the layer while `place_entity` borrows the cell, and back whatever happens.
        let parsed = live
            .layers
            .get_mut(&layer)
            .map(|state| std::mem::take(&mut state.parsed))
            .unwrap_or_default();
        let mut progress = StepProgress::Done;
        let mut spawn = || -> Result<(), WorldError> {
            'payloads: while next.0 < payloads.len() {
                let payload = &payloads[next.0];
                let entities = match parsed.get(&next.0) {
                    Some(entities) if payload.record.kind == entities_hash => {
                        entities.payload(&payload.bytes, None)
                    }
                    _ => {
                        next = (next.0 + 1, 0);
                        continue;
                    }
                };
                while next.1 < entities.len() {
                    if budget.entities_left == 0 {
                        progress = StepProgress::Working;
                        break 'payloads;
                    }
                    let index = next.1;
                    next.1 += 1;
                    // The position is kept even when this entity fails, as for a cell.
                    if let Some(state) = live.layers.get_mut(&layer) {
                        state.next = next;
                    }
                    let placed = place_entity(
                        &mut self.counters,
                        &mut self.persist,
                        &self.layer_priorities,
                        live,
                        cell,
                        Some(layer),
                        &entities,
                        index,
                        world,
                    )?;
                    if placed != Placed::Skipped {
                        budget.entities_left -= 1;
                    }
                }
                next = (next.0 + 1, 0);
            }
            Ok(())
        };
        let spawned = spawn();
        let state = live.layers.entry(layer).or_default();
        state.parsed = parsed;
        spawned?;
        state.next = next;
        if progress == StepProgress::Working {
            return Ok(progress);
        }
        // Then the layer's level instances.
        let mut runs = std::mem::take(&mut live.instance_runs);
        let stepped = step_runs(
            &mut runs,
            Some(Some(layer)),
            // A layer's runs keep their instances on the heap.
            None,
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
        let state = live.layers.entry(layer).or_default();
        state.activated = true;
        state.parsed.clear();
        let kinds = state.kinds.clone();
        for index in kinds {
            self.kinds[index].1.on_layer_activate(cell, layer, world);
        }
        world.send_event(CellLayerActivated { cell, layer });
        Ok(StepProgress::Done)
    }

    /// Takes away what `layer` has on a cell that stays active: its overrides are undone and
    /// its entities despawned, within the budget.
    pub(super) fn deactivate_layer(
        &mut self,
        cell: CellId,
        layer: DataLayerId,
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> StepProgress {
        let key = layer_key(&self.layer_priorities, layer);
        let Some(live) = self.cells.get_mut(&cell) else {
            return StepProgress::Done;
        };
        let Some(state) = live.layers.get_mut(&layer) else {
            return StepProgress::Done;
        };
        if !state.deactivating {
            state.deactivating = true;
            if state.activated {
                let kinds = state.kinds.clone();
                for index in kinds.into_iter().rev() {
                    self.kinds[index].1.on_layer_deactivate(cell, layer, world);
                }
            }
        }
        let Some(state) = live.layers.get_mut(&layer) else {
            return StepProgress::Done;
        };
        // Its overrides first, newest first: what the layer changed goes back to what the
        // next source down says. Entities it owns are dealt with below.
        while let Some(guid) = state.shared.last().copied() {
            if budget.entities_left == 0 {
                return StepProgress::Working;
            }
            state.shared.pop();
            let Some(record) = live.overridden.get_mut(&guid) else {
                continue;
            };
            let Some(at) = record.sources.iter().position(|source| source.key == key) else {
                continue;
            };
            if at == 0 {
                continue;
            }
            let source = record.sources.remove(at);
            budget.entities_left -= 1;
            self.counters.overrides_restored += 1;
            // WPART-13: the player's changes survive the values being put back.
            live.persist.before_write(&mut self.persist, world, guid);
            for (path, _) in &source.components {
                // Gameplay may have despawned the entity; that is not an error.
                let _ = record.apply(path, world);
            }
            let written = source.components.iter().map(|(path, _)| path.as_str());
            live.persist
                .rewritten(&mut self.persist, world, guid, written);
            if record.sources.len() == 1 {
                live.overridden.remove(&guid);
            }
        }
        // Then its own entities, newest first.
        while let Some(state) = live.layers.get_mut(&layer) {
            let Some(entity) = state.entities.last().copied() else {
                break;
            };
            if budget.entities_left == 0 {
                return StepProgress::Working;
            }
            state.entities.pop();
            let guid = world.get::<EntityGuid>(entity).map(|guid| guid.0);
            // WPART-13: read back before it goes.
            live.persist.retire(&mut self.persist, world, entity);
            if world.despawn(entity).is_ok() {
                budget.entities_left -= 1;
                self.counters.entities_despawned += 1;
            }
            // A layer above holds this entity too: it is that layer's now, spawned again
            // with what that layer says, and overridden by the sources above it.
            let Some(guid) = guid else {
                continue;
            };
            let Some(record) = live.overridden.get_mut(&guid) else {
                continue;
            };
            if record
                .sources
                .first()
                .is_none_or(|source| source.key != key)
            {
                continue;
            }
            record.sources.remove(0);
            let Some(next) = record.sources.first().and_then(|source| source.layer) else {
                live.overridden.remove(&guid);
                continue;
            };
            let heir = world.spawn();
            self.counters.entities_spawned += 1;
            budget.entities_left = budget.entities_left.saturating_sub(1);
            record.entity = heir;
            // These values were set on the old entity without error; a failure here would
            // mean the type registry changed under a live cell, and the entity is then
            // simply left without that component.
            let _ = world.assign_guid(heir, EntityGuid(guid));
            for (path, value) in &record.sources[0].components {
                let _ = world.set_value(heir, path, value);
            }
            record.owner_lacks_the_rest();
            let _ = record.apply_all(world);
            let written = record.paths();
            live.persist
                .spawned(&mut self.persist, world, heir, guid, written.into_iter());
            if record.sources.len() == 1 {
                live.overridden.remove(&guid);
            }
            live.layers.entry(next).or_default().entities.push(heir);
        }
        let Some(state) = live.layers.get_mut(&layer) else {
            return StepProgress::Done;
        };
        let was_active = state.activated;
        let kinds = std::mem::take(&mut state.kinds);
        live.layers.remove(&layer);
        live.instance_runs.retain(|run| run.layer != Some(layer));
        for index in kinds.into_iter().rev() {
            self.kinds[index].1.on_layer_unloaded(cell, layer, world);
        }
        if was_active {
            world.send_event(CellLayerDeactivated { cell, layer });
        }
        StepProgress::Done
    }
}
