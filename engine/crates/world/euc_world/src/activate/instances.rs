//! Level instances in the activation pipeline (WPART-11): a cell's instance list is expanded
//! once, when the cell is staged, and its entities are then spawned a slice at a time like
//! any others: each instance's own entity first, then the entities of its level with their
//! guids derived, their components placed by the registered [`InstancePlacer`]s and the
//! instance's overrides patched in.
//!
//! The entities join the cell's (or the layer's) list, so deactivation, layer switches and
//! the already-live rule need nothing of their own: a derived guid that is already live is
//! skipped and counted, never a failure (module spec, Level instances, Resolution).

use std::collections::BTreeMap;

use euc_ecs::{EntityGuid, World};

use euc_memory::CellArena;

use super::parsed::{Parsed, ParsedEntities, Staged};
use super::persist::PersistShared;
use super::{ActivationCounters, LiveCell};
use crate::instance::{
    expand_instances, ExpandedInstance, InstanceExpansion, InstanceList, InstancePlacer,
    LevelInstance, INSTANCES_KIND, LEVEL_KIND,
};
use crate::{
    payload_kind_hash, ActivationBudget, CellId, DataLayerId, LoadedPayload, StepProgress,
    WorldError,
};

/// One instance list of a cell, expanded, with how far its spawning has got.
#[derive(Debug)]
pub(super) struct InstanceRun {
    /// The layer the list belongs to; `None` for base content.
    pub(super) layer: Option<DataLayerId>,
    /// The expansion's overrides; its instances are in `instances`.
    expansion: InstanceExpansion,
    /// Every expanded instance, in spawn order: in the cell's arena for a cell's own lists
    /// (WPART-22), on the heap for a layer switched on later.
    instances: Staged<ExpandedInstance>,
    /// For each expanded instance, where its level's bytes are among the payloads.
    level_payload: Vec<usize>,
    /// The entities of each level the instances place, by position among the payloads, as
    /// parsed when the cell was staged (WPART-24): every instance of a level, on every tick,
    /// reads them without parsing the level again.
    levels: BTreeMap<usize, ParsedEntities>,
    /// The instance being spawned and the next entity of its level.
    next: (usize, usize),
    /// Whether the current instance's own entity is spawned.
    root_done: bool,
    done: bool,
}

fn decode(cell: CellId, reason: String) -> WorldError {
    WorldError::PayloadDecode {
        cell,
        kind: INSTANCES_KIND,
        reason,
    }
}

/// Expands the instance list at `index` of `payloads` against the levels among them, whose
/// entities `parsed` holds. Nothing is spawned: a list that does not expand fails the cell
/// with nothing to undo.
pub(super) fn plan_run(
    cell: CellId,
    payloads: &[LoadedPayload],
    index: usize,
    parsed: &Parsed,
    arena: Option<&CellArena>,
) -> Result<InstanceRun, WorldError> {
    let level_hash = payload_kind_hash(LEVEL_KIND);
    let payload = &payloads[index];
    let list = InstanceList::parse(&payload.bytes).map_err(|why| decode(cell, why))?;
    let find = |asset| {
        payloads
            .iter()
            .position(|p| p.record.kind == level_hash && p.record.asset == asset)
    };
    let lookup = |asset| find(asset).map(|at| payloads[at].bytes.as_slice());
    let mut expansion = expand_instances(&list, &lookup)?;
    let level_payload: Vec<usize> = expansion
        .instances
        .iter()
        .map(|instance| find(instance.level).unwrap_or(usize::MAX))
        .collect();
    let levels = level_payload
        .iter()
        .filter_map(|at| Some((*at, parsed.get(at)?.clone())))
        .collect();
    let instances = Staged::keep(cell, std::mem::take(&mut expansion.instances), arena)?;
    Ok(InstanceRun {
        layer: payload.record.layer,
        expansion,
        instances,
        level_payload,
        levels,
        next: (0, 0),
        root_done: false,
        done: false,
    })
}

/// Spawns as much of the runs of `layer` as the budget allows.
#[allow(clippy::too_many_arguments)]
pub(super) fn step_runs(
    runs: &mut [InstanceRun],
    layer: Option<Option<DataLayerId>>,
    arena: Option<&CellArena>,
    placers: &BTreeMap<String, Box<dyn InstancePlacer>>,
    counters: &mut ActivationCounters,
    persist: &mut PersistShared,
    live: &mut LiveCell,
    cell: CellId,
    payloads: &[LoadedPayload],
    budget: &mut ActivationBudget,
    world: &mut World,
) -> Result<StepProgress, WorldError> {
    for run in runs.iter_mut() {
        if run.done || layer.is_some_and(|only| only != run.layer) {
            continue;
        }
        let instances = run.instances.get(arena);
        while run.next.0 < instances.len() {
            let instance = instances[run.next.0];
            let entities = run
                .level_payload
                .get(run.next.0)
                .and_then(|at| Some((payloads.get(*at)?, run.levels.get(at)?)))
                .map(|(payload, level)| level.payload(&payload.bytes, arena))
                .ok_or_else(|| {
                    decode(
                        cell,
                        format!("level {} is not among the payloads", instance.level),
                    )
                })?;
            if !run.root_done {
                if budget.entities_left == 0 {
                    return Ok(StepProgress::Working);
                }
                run.root_done = true;
                // WPART-13: an instance whose own entity was destroyed is not spawned again;
                // the entities of its level are looked up one by one below.
                if live.persist.suppressed(persist, instance.guid.0) {
                } else if world.guid_entity(instance.guid).is_some() {
                    counters.guids_already_live += 1;
                } else {
                    budget.entities_left -= 1;
                    let entity = world.spawn();
                    push(live, run.layer, entity);
                    counters.entities_spawned += 1;
                    counters.instances_spawned += 1;
                    world
                        .assign_guid(entity, instance.guid)
                        .map_err(|err| decode(cell, err.to_string()))?;
                    world
                        .insert(
                            entity,
                            LevelInstance {
                                level: instance.level,
                                transform: instance.transform,
                                depth: instance.depth,
                                parent: instance.parent,
                            },
                        )
                        .map_err(|err| decode(cell, err.to_string()))?;
                    live.persist.spawned(
                        persist,
                        world,
                        entity,
                        instance.guid.0,
                        std::iter::empty(),
                    );
                }
            }
            while run.next.1 < entities.len() {
                if budget.entities_left == 0 {
                    return Ok(StepProgress::Working);
                }
                let index = run.next.1;
                run.next.1 += 1;
                let Some(local) = entities.guid(index) else {
                    continue;
                };
                // Never the level's own guid: every instance of the level shares that.
                let guid = EntityGuid::derive(instance.guid, EntityGuid(local));
                if live.persist.suppressed(persist, guid.0) {
                    continue;
                }
                if world.guid_entity(guid).is_some() {
                    // Already live: carried out of its cell, or persistent. Keep the live one.
                    counters.guids_already_live += 1;
                    continue;
                }
                budget.entities_left -= 1;
                let entity = world.spawn();
                push(live, run.layer, entity);
                counters.entities_spawned += 1;
                world
                    .assign_guid(entity, guid)
                    .map_err(|err| decode(cell, err.to_string()))?;
                let overrides = run.expansion.overrides_of(guid.0);
                for component in entities.components(index) {
                    let path = component.type_path;
                    let fail = |err: &dyn std::fmt::Display| {
                        decode(
                            cell,
                            format!("entity {:016x} component `{path}`: {err}", guid.0),
                        )
                    };
                    let mut value =
                        euc_reflect::from_binary(component.value).map_err(|err| fail(&err))?;
                    if let Some(placer) = placers.get(path) {
                        placer
                            .place(&mut value, &instance.transform)
                            .map_err(|err| fail(&err))?;
                    }
                    for o in overrides.iter().filter(|o| &*o.type_path == path) {
                        o.patch.apply(&mut value).map_err(|err| fail(&err))?;
                        counters.instance_overrides_applied += 1;
                    }
                    world
                        .set_value(entity, path, &value)
                        .map_err(|err| fail(&err))?;
                }
                let written = entities.components(index).map(|c| c.type_path);
                live.persist
                    .spawned(persist, world, entity, guid.0, written);
            }
            run.next = (run.next.0 + 1, 0);
            run.root_done = false;
        }
        run.done = true;
    }
    Ok(StepProgress::Done)
}

fn push(live: &mut LiveCell, layer: Option<DataLayerId>, entity: euc_ecs::Entity) {
    match layer {
        None => live.entities.push(entity),
        Some(layer) => live.layers.entry(layer).or_default().entities.push(entity),
    }
}
