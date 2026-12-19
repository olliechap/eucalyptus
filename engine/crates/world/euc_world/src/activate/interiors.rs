//! Interiors in the activation pipeline (WPART-15): an interior becomes live as a diff on its
//! active host cell, like a data layer switched on later, and goes again while the host stays.
//!
//! An interior's entities and level instances are spawned within the tick's budget and kept in
//! a list of their own on the host's [`LiveCell`], so the host's content is never touched and
//! the interior can go alone. They are the host's for persistence (WPART-13): each is followed
//! by the host's delta, so a change made inside an interior is read back when the interior
//! goes, kept while the host lives, and saved in the host's [`super::CellDelta`] when the host
//! unloads. An authored guid that is already live is skipped and counted, as for base content;
//! interiors never override.
//!
//! Other payload kinds take part only when [`super::CellPayloadKind::supports_interiors`] says so; a
//! payload of a kind that says no fails the interior, and its host does not notice. Interior
//! data is staged on the heap, never in the host's arena, since the interior may go before the
//! host does.

use euc_ecs::{Entity, World};

use super::instances::{plan_run, step_runs, InstanceRun};
use super::layers::{place_entity, Placed};
use super::parsed::{parse_payloads, Parsed};
use super::{Activation, LiveCell};
use crate::entities::ENTITIES_KIND;
use crate::instance::INSTANCES_KIND;
use crate::{
    payload_kind_hash, ActivationBudget, CellId, InteriorId, LoadedPayload, StepProgress,
    WorldError,
};

/// What one interior has live on its host.
#[derive(Debug, Default)]
pub(super) struct LiveInterior {
    /// Entities the interior spawned, in spawn order.
    pub(super) entities: Vec<Entity>,
    /// Where the next entity comes from, as for a cell.
    next: (usize, usize),
    /// Registry indices of the kinds that were given a payload of this interior.
    pub(super) kinds: Vec<usize>,
    parsed: Parsed,
    runs: Vec<InstanceRun>,
    staged: bool,
    pub(super) activated: bool,
    deactivating: bool,
}

/// Spawns as much of `interior`'s entities and instances as the budget allows, with the
/// host's base list swapped for the interior's so every entity lands in the interior's.
#[allow(clippy::too_many_arguments)]
fn spawn(
    activation: &mut Activation,
    live: &mut LiveCell,
    interior: &mut LiveInterior,
    host: CellId,
    payloads: &[LoadedPayload],
    budget: &mut ActivationBudget,
    world: &mut World,
) -> Result<StepProgress, WorldError> {
    let entities_hash = payload_kind_hash(ENTITIES_KIND);
    while interior.next.0 < payloads.len() {
        let payload = &payloads[interior.next.0];
        let entities = match interior.parsed.get(&interior.next.0) {
            Some(entities) if payload.record.kind == entities_hash => {
                entities.payload(&payload.bytes, None)
            }
            _ => {
                interior.next = (interior.next.0 + 1, 0);
                continue;
            }
        };
        while interior.next.1 < entities.len() {
            if budget.entities_left == 0 {
                return Ok(StepProgress::Working);
            }
            let index = interior.next.1;
            interior.next.1 += 1;
            // Base content's rule: a guid that is live already is left alone.
            let placed = place_entity(
                &mut activation.counters,
                &mut activation.persist,
                &activation.layer_priorities,
                live,
                host,
                None,
                &entities,
                index,
                world,
            )?;
            if placed != Placed::Skipped {
                budget.entities_left -= 1;
            }
        }
        interior.next = (interior.next.0 + 1, 0);
    }
    step_runs(
        &mut interior.runs,
        Some(None),
        None,
        &activation.placers,
        &mut activation.counters,
        &mut activation.persist,
        live,
        host,
        payloads,
        budget,
        world,
    )
}

impl Activation {
    /// The entities `interior` has spawned on `host` and not yet despawned, in spawn order.
    pub fn interior_entities(&self, host: CellId, interior: InteriorId) -> &[Entity] {
        self.cells
            .get(&host)
            .and_then(|live| live.interiors.get(&interior))
            .map_or(&[], |state| &state.entities)
    }

    /// Makes `interior`'s payloads live on `host`, which is active.
    pub(super) fn activate_interior(
        &mut self,
        host: CellId,
        interior: InteriorId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> Result<StepProgress, WorldError> {
        let Some(mut live) = self.cells.remove(&host) else {
            return Err(WorldError::Budget(format!(
                "interior {} cannot activate: its host cell {host} is not live",
                interior.0
            )));
        };
        let mut state = live.interiors.remove(&interior).unwrap_or_default();
        let result = self.activate_interior_in(
            &mut live, &mut state, host, interior, payloads, budget, world,
        );
        live.interiors.insert(interior, state);
        self.cells.insert(host, live);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn activate_interior_in(
        &mut self,
        live: &mut LiveCell,
        state: &mut LiveInterior,
        host: CellId,
        interior: InteriorId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> Result<StepProgress, WorldError> {
        if state.activated {
            return Ok(StepProgress::Done);
        }
        if !state.staged {
            state.staged = true;
            // Checked before anything is spawned, and kept for spawning, on the heap.
            state.parsed = parse_payloads(
                host,
                payloads,
                &mut self.counters.payloads_parsed,
                world,
                &mut self.layouts,
                None,
            )?;
            let instances_hash = payload_kind_hash(INSTANCES_KIND);
            let server = self.is_server();
            for (at, payload) in payloads.iter().enumerate() {
                if state.parsed.contains_key(&at) {
                    continue;
                }
                if payload.record.kind == instances_hash {
                    let run = plan_run(host, payloads, at, &state.parsed, None)?;
                    state.runs.push(run);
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
                if !kind.supports_interiors() {
                    return Err(WorldError::PayloadDecode {
                        cell: host,
                        kind: kind.name(),
                        reason: format!(
                            "interior {} has a payload of a kind that does not support interiors",
                            interior.0
                        ),
                    });
                }
                if !state.kinds.contains(&index) {
                    state.kinds.push(index);
                }
                kind.on_interior_loaded(host, interior, &payload.bytes, world)?;
            }
        }
        // The interior's entities go in its own list: the host's is put aside meanwhile.
        std::mem::swap(&mut live.entities, &mut state.entities);
        let spawned = spawn(self, live, state, host, payloads, budget, world);
        std::mem::swap(&mut live.entities, &mut state.entities);
        if spawned? == StepProgress::Working {
            return Ok(StepProgress::Working);
        }
        state.activated = true;
        state.parsed.clear();
        for &index in &state.kinds {
            self.kinds[index]
                .1
                .on_interior_activate(host, interior, world);
        }
        Ok(StepProgress::Done)
    }

    /// Takes away what `interior` has on `host`, which stays active: its entities are read back
    /// into the host's delta and despawned, newest first, within the budget.
    pub(super) fn deactivate_interior(
        &mut self,
        host: CellId,
        interior: InteriorId,
        budget: &mut ActivationBudget,
        world: &mut World,
    ) -> StepProgress {
        let Some(live) = self.cells.get_mut(&host) else {
            return StepProgress::Done;
        };
        let Some(state) = live.interiors.get_mut(&interior) else {
            return StepProgress::Done;
        };
        if !state.deactivating {
            state.deactivating = true;
            if state.activated {
                for &index in state.kinds.iter().rev() {
                    self.kinds[index]
                        .1
                        .on_interior_deactivate(host, interior, world);
                }
            }
        }
        while let Some(entity) = state.entities.last().copied() {
            if budget.entities_left == 0 {
                return StepProgress::Working;
            }
            state.entities.pop();
            // WPART-13: what the player changed goes into the host's delta before it goes.
            live.persist.retire(&mut self.persist, world, entity);
            if world.despawn(entity).is_ok() {
                budget.entities_left -= 1;
                self.counters.entities_despawned += 1;
            }
        }
        let kinds = live
            .interiors
            .remove(&interior)
            .map(|state| state.kinds)
            .unwrap_or_default();
        for index in kinds.into_iter().rev() {
            self.kinds[index]
                .1
                .on_interior_unloaded(host, interior, world);
        }
        StepProgress::Done
    }
}
