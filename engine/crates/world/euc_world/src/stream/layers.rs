//! Data layers on cells that are already loaded (WPART-10).
//!
//! [`CellStreamer::set_layer_state`] gives every data layer one of three states. A cell that
//! is requested afterwards reads the payloads of every layer that is `Loaded` or `Active` with
//! its base content, and activates those of the `Active` ones. A cell that is already `Active`
//! is brought in line **as a diff**: only the changed layer's payloads are read, activated,
//! deactivated or dropped. The cell stays `Active` throughout, its base content is neither
//! despawned nor read again, and the work is sliced by the same per-tick
//! [`ActivationBudget`] as whole cells.
//!
//! Per cell and layer, in a [`LayerSlot`]:
//!
//! ```text
//!        Loaded or Active        every read back        Active          activator done
//! (none) ───────────────► Reading ───────────► Staged ───────► Activating ───────────► Active
//!    ▲                       │ Inactive          │ Inactive        │ not Active          │ not Active
//!    │                       ▼ (reads cancelled) ▼ (bytes dropped) ▼                     ▼
//!    └───────────────────────┴───────────────────┴──────────── Deactivating ◄────────────┘
//! ```
//!
//! `Staged` is the layer state `Loaded`: the bytes are in memory and nothing is live. An
//! active layer keeps no bytes, so taking it from `Active` to `Loaded` reads that layer's
//! payloads again (never the cell's). A read that fails or times out is retried with the
//! cell machine's doubling backoff; out of retries, or refused by the activator, the layer is
//! failed on that cell until it is switched off and on.

use std::collections::BTreeMap;

use super::{
    ActivationBudget, CellActivator, CellIo, CellStreamer, Entry, IoPoll, LoadedPayload,
    PayloadRequest, Read, StepProgress,
};
use crate::{CellId, CellRecord, CellState, DataLayerId, LayerState, WorldManifest};

/// A data layer changed state on one active cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayerChange {
    pub tick: u64,
    pub cell: CellId,
    pub layer: DataLayerId,
    /// What the cell now has of the layer: `Loaded` (bytes staged), `Active` (live) or
    /// `Inactive` (nothing).
    pub state: LayerState,
}

/// Counters of layer switches on active cells, since the streamer was made. Reads that come
/// with a whole cell are in [`super::StreamCounters`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct LayerCounters {
    /// Payload reads asked for.
    pub requests: u64,
    /// Payload reads that came back.
    pub reads_done: u64,
    /// Payload reads given up.
    pub cancelled: u64,
    /// Layer loads on a cell that failed on a read error or timed out.
    pub read_failures: u64,
    /// Layers marked failed on a cell: out of retries, or refused by the activator.
    pub failed: u64,
    /// Layers made live on a cell that was already active.
    pub activated: u64,
    /// Layers taken away from a cell that stayed active.
    pub deactivated: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Reading,
    /// A load attempt failed; asked again at `retry_at`.
    Waiting,
    Staged,
    Activating,
    Active,
    Deactivating,
    Failed,
}

/// What one data layer has on one cell.
#[derive(Debug)]
pub(super) struct LayerSlot {
    phase: Phase,
    pub(super) reads: Vec<Read>,
    loaded: Vec<LoadedPayload>,
    requested_tick: u64,
    attempts: u8,
    retry_at: u64,
    failure: Option<String>,
}

impl LayerSlot {
    fn new(phase: Phase) -> Self {
        Self {
            phase,
            reads: Vec::new(),
            loaded: Vec::new(),
            requested_tick: 0,
            attempts: 0,
            retry_at: 0,
            failure: None,
        }
    }
}

/// Cancels the layer reads of a cell that is going. Returns how many were cancelled.
pub(super) fn cancel_layer_reads(entry: &mut Entry, io: &mut dyn CellIo) -> u64 {
    let mut cancelled = 0;
    for slot in entry.layers.values_mut() {
        cancelled += cancel_slot_reads(slot, io);
    }
    cancelled
}

fn cancel_slot_reads(slot: &mut LayerSlot, io: &mut dyn CellIo) -> u64 {
    let mut cancelled = 0;
    for read in slot.reads.drain(..) {
        if let Some(ticket) = read.ticket {
            io.cancel(ticket);
            cancelled += 1;
        }
    }
    cancelled
}

/// Asks for every payload of `layer` in the cell `record`.
#[allow(clippy::too_many_arguments)]
fn request_layer<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    deferred: &std::collections::BTreeSet<u64>,
    record: &CellRecord,
    layer: DataLayerId,
    due_tick: Option<u64>,
    tick: u64,
    slot: &mut LayerSlot,
    io: &mut dyn CellIo,
) -> u64 {
    slot.reads.clear();
    for payload in manifest.payloads(record) {
        if payload.layer != Some(layer) || deferred.contains(&payload.kind) {
            continue;
        }
        let ticket = io.request(&PayloadRequest {
            cell: record.id,
            asset: payload.asset,
            level: payload.level,
            stored_bytes: payload.stored_bytes,
            due_tick,
        });
        slot.reads.push(Read {
            record: payload,
            ticket: Some(ticket),
            bytes: None,
        });
    }
    slot.requested_tick = tick;
    slot.phase = Phase::Reading;
    slot.reads.len() as u64
}

impl<B: AsRef<[u8]>> CellStreamer<B> {
    /// Sets the run-time state of a data layer. `Inactive`: its payloads are not read.
    /// `Loaded`: they are read and kept in memory with nothing live. `Active`: they are live.
    ///
    /// Cells requested afterwards load with the layer in that state. Cells that are already
    /// active are brought in line over the next ticks as a diff of that layer alone; the cell
    /// stays `Active` and its other content is untouched. A layer the manifest does not have
    /// has no payloads, so setting it changes nothing.
    pub fn set_layer_state(&mut self, layer: DataLayerId, state: LayerState) {
        let old = self.layer_state(layer);
        if old == state {
            return;
        }
        if state == LayerState::Inactive {
            self.layer_states.remove(&layer);
        } else {
            self.layer_states.insert(layer, state);
        }
        self.layer_epoch += 1;
    }

    /// The state a layer was last set to; `Inactive` for one never set.
    pub fn layer_state(&self, layer: DataLayerId) -> LayerState {
        self.layer_states
            .get(&layer)
            .copied()
            .unwrap_or(LayerState::Inactive)
    }

    /// The layers that are not `Inactive`, ascending by id.
    pub fn layer_states(&self) -> impl Iterator<Item = (DataLayerId, LayerState)> + '_ {
        self.layer_states.iter().map(|(id, state)| (*id, *state))
    }

    /// What `cell` has of `layer` right now: `Active` when the layer's content is live there,
    /// `Loaded` when its bytes are staged (or it is on its way in or out), else `Inactive`.
    /// A cell that is not activating or active has no layers.
    pub fn cell_layer_state(&self, cell: CellId, layer: DataLayerId) -> LayerState {
        let Some(slot) = self.cells.get(&cell).and_then(|e| e.layers.get(&layer)) else {
            return LayerState::Inactive;
        };
        match slot.phase {
            Phase::Active => LayerState::Active,
            Phase::Staged | Phase::Activating | Phase::Deactivating => LayerState::Loaded,
            Phase::Reading | Phase::Waiting | Phase::Failed => LayerState::Inactive,
        }
    }

    /// Why `layer` is not coming up on `cell`: its last read error or the activator's, once it
    /// is out of retries. Cleared when the layer is switched off.
    pub fn layer_failure(&self, cell: CellId, layer: DataLayerId) -> Option<&str> {
        let slot = self.cells.get(&cell)?.layers.get(&layer)?;
        if slot.phase == Phase::Failed {
            slot.failure.as_deref()
        } else {
            None
        }
    }

    /// Whether every active cell has every layer in the state it was set to (or failed): no
    /// layer switch is still in flight. Cells that are still loading are not counted; they
    /// come up with the layers as set.
    pub fn layers_settled(&self) -> bool {
        self.cells.values().all(|entry| {
            entry.state != CellState::Active
                || (!entry.layers_busy && entry.layers_epoch == self.layer_epoch)
        })
    }

    pub fn layer_counters(&self) -> LayerCounters {
        self.layer_counters
    }

    /// Takes the layer changes on active cells since the last call, in the order they
    /// happened.
    pub fn drain_layer_changes(&mut self) -> std::vec::Drain<'_, LayerChange> {
        self.layer_changes.drain(..)
    }

    /// A cell is about to activate: sorts what was read for it into what goes live now (base
    /// content, then each active layer by priority, then id), what is only staged (layers that
    /// are `Loaded`), and what is no longer wanted (layers switched off since the request).
    pub(super) fn split_layers(&mut self, cell: CellId) {
        let Some(entry) = self.cells.get_mut(&cell) else {
            return;
        };
        entry.layers.clear();
        entry.layers_busy = false;
        if entry.loaded.iter().all(|p| p.record.layer.is_none()) {
            return;
        }
        let mut live = Vec::with_capacity(entry.loaded.len());
        for payload in std::mem::take(&mut entry.loaded) {
            let Some(layer) = payload.record.layer else {
                live.push(payload);
                continue;
            };
            match self.layer_states.get(&layer) {
                None | Some(LayerState::Inactive) => {}
                Some(LayerState::Loaded) => {
                    entry
                        .layers
                        .entry(layer)
                        .or_insert_with(|| LayerSlot::new(Phase::Staged))
                        .loaded
                        .push(payload);
                }
                Some(LayerState::Active) => {
                    entry
                        .layers
                        .entry(layer)
                        .or_insert_with(|| LayerSlot::new(Phase::Active));
                    live.push(payload);
                }
            }
        }
        // Lower layers first, so a higher one finds what it overrides already there. The sort
        // is stable: a layer's payloads keep the manifest's order.
        let manifest = &self.manifest;
        let mut priorities: BTreeMap<DataLayerId, i16> = BTreeMap::new();
        for payload in &live {
            if let Some(layer) = payload.record.layer {
                priorities.entry(layer).or_insert_with(|| {
                    manifest
                        .layer_index(layer)
                        .and_then(|index| manifest.layer(index))
                        .map_or(0, |l| l.priority)
                });
            }
        }
        live.sort_by_key(|payload| match payload.record.layer {
            None => (0u8, 0i16, 0u32),
            Some(layer) => (1, priorities.get(&layer).copied().unwrap_or(0), layer.0),
        });
        entry.loaded = live;
    }

    /// Brings the layers of one active cell in line with the layer states.
    pub(super) fn sync_layers(
        &mut self,
        cell: CellId,
        tick: u64,
        io: &mut dyn CellIo,
        activator: &mut dyn CellActivator,
        budget: &mut ActivationBudget,
    ) {
        let Some(record) = self.manifest.find(cell) else {
            return;
        };
        let Some(entry) = self.cells.get_mut(&cell) else {
            return;
        };
        let mut busy = false;
        // Only the layers this cell has content in: one bit each in the cell's mask.
        let mut mask = record.layers_mask;
        while mask != 0 {
            let index = mask.trailing_zeros() as u16;
            mask &= mask - 1;
            let Some(layer) = self.manifest.layer(index).map(|l| l.id) else {
                continue;
            };
            let desired = self
                .layer_states
                .get(&layer)
                .copied()
                .unwrap_or(LayerState::Inactive);
            let mut change = |state: LayerState| {
                self.layer_changes.push(LayerChange {
                    tick,
                    cell,
                    layer,
                    state,
                })
            };
            // A layer makes as many steps as it can without waiting; each arm that waits
            // (on IO, on the budget) breaks.
            loop {
                let Some(slot) = entry.layers.get_mut(&layer) else {
                    if desired == LayerState::Inactive {
                        break;
                    }
                    let mut slot = LayerSlot::new(Phase::Reading);
                    self.layer_counters.requests += request_layer(
                        &self.manifest,
                        &self.deferred,
                        &record,
                        layer,
                        entry.due_tick,
                        tick,
                        &mut slot,
                        io,
                    );
                    entry.layers.insert(layer, slot);
                    busy = true;
                    break;
                };
                match slot.phase {
                    Phase::Reading => {
                        if desired == LayerState::Inactive {
                            self.layer_counters.cancelled += cancel_slot_reads(slot, io);
                            entry.layers.remove(&layer);
                            break;
                        }
                        let mut failed: Option<String> = None;
                        for read in &mut slot.reads {
                            let Some(ticket) = read.ticket else {
                                continue;
                            };
                            match io.poll(ticket) {
                                IoPoll::Pending => {}
                                IoPoll::Ready(bytes) => {
                                    read.ticket = None;
                                    read.bytes = Some(bytes);
                                    self.layer_counters.reads_done += 1;
                                }
                                IoPoll::Failed(why) => {
                                    read.ticket = None;
                                    failed = Some(why);
                                    break;
                                }
                            }
                        }
                        let timed_out = failed.is_none()
                            && slot.reads.iter().any(|r| r.ticket.is_some())
                            && tick.saturating_sub(slot.requested_tick)
                                >= u64::from(self.config.request_timeout_ticks);
                        if failed.is_some() || timed_out {
                            let why = failed.unwrap_or_else(|| {
                                format!(
                                    "timed out after {} ticks",
                                    self.config.request_timeout_ticks
                                )
                            });
                            self.layer_counters.read_failures += 1;
                            self.layer_counters.cancelled += cancel_slot_reads(slot, io);
                            slot.attempts = slot.attempts.saturating_add(1);
                            if slot.attempts > self.config.max_retries {
                                slot.failure = Some(why);
                                slot.phase = Phase::Failed;
                                self.layer_counters.failed += 1;
                            } else {
                                let doubling = u32::from(slot.attempts - 1).min(31);
                                let wait = u64::from(self.config.retry_backoff_ticks) << doubling;
                                slot.retry_at = tick.saturating_add(wait);
                                slot.phase = Phase::Waiting;
                                busy = true;
                            }
                            break;
                        }
                        if slot.reads.iter().any(|r| r.bytes.is_none()) {
                            busy = true;
                            break;
                        }
                        slot.loaded = slot
                            .reads
                            .drain(..)
                            .map(|r| LoadedPayload {
                                record: r.record,
                                bytes: r.bytes.unwrap_or_default(),
                            })
                            .collect();
                        slot.phase = Phase::Staged;
                        change(LayerState::Loaded);
                    }
                    Phase::Waiting => {
                        if desired == LayerState::Inactive {
                            entry.layers.remove(&layer);
                            break;
                        }
                        if tick >= slot.retry_at {
                            self.layer_counters.requests += request_layer(
                                &self.manifest,
                                &self.deferred,
                                &record,
                                layer,
                                entry.due_tick,
                                tick,
                                slot,
                                io,
                            );
                        }
                        busy = true;
                        break;
                    }
                    Phase::Failed => {
                        if desired == LayerState::Inactive {
                            entry.layers.remove(&layer);
                        }
                        break;
                    }
                    Phase::Staged => match desired {
                        LayerState::Inactive => {
                            entry.layers.remove(&layer);
                            change(LayerState::Inactive);
                            break;
                        }
                        LayerState::Loaded => break,
                        LayerState::Active => slot.phase = Phase::Activating,
                    },
                    Phase::Activating => {
                        if desired != LayerState::Active {
                            slot.phase = Phase::Deactivating;
                            continue;
                        }
                        match activator.activate_layer(cell, layer, &slot.loaded, budget) {
                            Ok(StepProgress::Working) => {
                                busy = true;
                                break;
                            }
                            Ok(StepProgress::Done) => {
                                // The activator has what it needs; the staged bytes go.
                                slot.loaded = Vec::new();
                                slot.phase = Phase::Active;
                                self.layer_counters.activated += 1;
                                change(LayerState::Active);
                                break;
                            }
                            Err(err) => {
                                slot.loaded = Vec::new();
                                slot.failure = Some(err.to_string());
                                slot.phase = Phase::Deactivating;
                                self.layer_counters.failed += 1;
                            }
                        }
                    }
                    Phase::Active => {
                        if desired == LayerState::Active {
                            break;
                        }
                        slot.phase = Phase::Deactivating;
                    }
                    Phase::Deactivating => {
                        if activator.deactivate_layer(cell, layer, budget) == StepProgress::Working
                        {
                            busy = true;
                            break;
                        }
                        self.layer_counters.deactivated += 1;
                        change(LayerState::Inactive);
                        if slot.failure.is_some() {
                            slot.phase = Phase::Failed;
                            break;
                        }
                        // Gone. If the layer is wanted loaded or active again, the next turn
                        // of the loop asks for its payloads.
                        entry.layers.remove(&layer);
                    }
                }
            }
        }
        entry.layers_busy = busy;
        entry.layers_epoch = self.layer_epoch;
    }
}
