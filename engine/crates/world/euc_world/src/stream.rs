//! The cell state machine (WPART-03): [`CellStreamer`] moves every wanted cell through
//! `Unloaded → Requested → Loaded → Activating → Active`, and every unwanted one back through
//! `Deactivating → Unloading → Unloaded`, one [`CellStreamer::update`] per tick.
//!
//! The streamer decides nothing about *which* cells are wanted: the planner (WPART-04) calls
//! [`CellStreamer::set_wanted`]. It does no IO and touches no entity itself either. Reads go
//! through a [`CellIo`] and activation through a [`CellActivator`], so the machine is the same
//! on a client, a server and in a test, and it is deterministic: time is the tick it is given,
//! cells are visited in a fixed order, and nothing waits (module invariant 1).
//!
//! ```text
//!           request              every read back          activator done
//! Unloaded ────────► Requested ────────► Loaded ────────► Activating ────────► Active
//!    ▲                  │ not wanted,      │ not wanted        │ not wanted      │ not wanted
//!    │                  │ failed or        ▼                   ▼                 ▼ (may_deactivate)
//!    └──────────────────┴─ timed out ◄─────┴──── Unloading ◄──── Deactivating ◄──┘
//! ```
//!
//! A read that fails or is not back within [`StreamConfig::request_timeout_ticks`] cancels the
//! cell's other reads and puts the cell back to `Unloaded`; it is requested again after a
//! backoff that doubles each time, and after [`StreamConfig::max_retries`] retries the cell
//! stays `Unloaded` with a [`CellStreamer::failure`] until it is unwanted and wanted again.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;

use crate::{
    CellId, CellState, DataLayerId, InteriorId, LayerState, PayloadRecord, WorldError,
    WorldManifest,
};

mod interiors;
mod layers;

use interiors::InteriorSlot;
pub use interiors::{InteriorChange, InteriorCounters};
use layers::LayerSlot;
pub use layers::{LayerChange, LayerCounters};

/// Names one read handed to a [`CellIo`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct IoTicket(pub u64);

/// One payload read the streamer asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PayloadRequest {
    pub cell: CellId,
    pub asset: AssetId,
    pub level: u8,
    /// Bytes on disk, from the manifest.
    pub stored_bytes: u32,
    /// The tick the cell is needed by, when the planner knows one.
    pub due_tick: Option<u64>,
}

/// Where a read is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum IoPoll {
    Pending,
    /// The payload's bytes, decompressed. The ticket is finished.
    Ready(Vec<u8>),
    /// The read failed, with the reason. The ticket is finished.
    Failed(String),
}

/// The streamer's view of IO: start a read, ask whether it is back, give it up. Nothing here
/// blocks. `euc_io` is behind [`crate::IoBridge`]; tests use [`crate::ScriptedIo`].
pub trait CellIo {
    fn request(&mut self, request: &PayloadRequest) -> IoTicket;
    /// Polled once a tick for each outstanding ticket. After `Ready` or `Failed` the ticket is
    /// never polled again.
    fn poll(&mut self, ticket: IoTicket) -> IoPoll;
    /// Gives up a ticket that has not finished. It is never polled again.
    fn cancel(&mut self, ticket: IoTicket);
}

/// One payload of a cell with its bytes, as handed to the activator.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LoadedPayload {
    pub record: PayloadRecord,
    pub bytes: Vec<u8>,
}

/// How much activation work is left in this tick, shared by every cell. The activator takes
/// from it; with none left it does no more this tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ActivationBudget {
    /// Entities that may still be spawned or despawned this tick
    /// (`world.activate_slice_entities`).
    pub entities_left: u32,
}

/// Whether a sliced step has more to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepProgress {
    /// Call again next tick.
    Working,
    Done,
}

/// Turns a loaded cell into live content and back (WPART-06 builds the real one). Each call
/// does at most `budget` worth of work and returns; the streamer calls again next tick.
pub trait CellActivator {
    /// Called every tick while `cell` is `Activating`, with the same payloads each time.
    /// An error fails the cell: it is deactivated and not retried until wanted again.
    fn activate(
        &mut self,
        cell: CellId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError>;

    /// Called every tick while `cell` is `Deactivating`. It must undo a cell whose activation
    /// was cut short or failed as well as a fully active one.
    fn deactivate(&mut self, cell: CellId, budget: &mut ActivationBudget) -> StepProgress;

    /// Whether an active cell that is no longer wanted may start to go: false while what
    /// stands in for it (its HLOD, WPART-09) is not resident, so the world never shows a hole
    /// (module invariant 2).
    fn may_deactivate(&self, _cell: CellId) -> bool {
        true
    }

    /// Called every tick while a data layer is being switched on for `cell`, which is already
    /// active: make these payloads, all of `layer`, live beside what the cell has (WPART-10).
    /// The cell's other content is not touched. An error fails the layer on this cell: what
    /// was done is taken away with [`Self::deactivate_layer`], and it is not tried again until
    /// the layer is switched off and on.
    fn activate_layer(
        &mut self,
        _cell: CellId,
        _layer: DataLayerId,
        _payloads: &[LoadedPayload],
        _budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        Ok(StepProgress::Done)
    }

    /// Called every tick while a data layer is being switched off for `cell`, which stays
    /// active: take away what `layer` brought, and only that, whether it came with the cell or
    /// through [`Self::activate_layer`], and whether or not that finished.
    fn deactivate_layer(
        &mut self,
        _cell: CellId,
        _layer: DataLayerId,
        _budget: &mut ActivationBudget,
    ) -> StepProgress {
        StepProgress::Done
    }

    /// Called every tick while `interior` is activating on `host`, which is active: make
    /// these payloads live beside what the host has (WPART-15). The host's own content is not
    /// touched. An error fails the interior, never the host: what was done is taken away with
    /// [`Self::deactivate_interior`].
    fn activate_interior(
        &mut self,
        _host: CellId,
        _interior: InteriorId,
        _payloads: &[LoadedPayload],
        _budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        Ok(StepProgress::Done)
    }

    /// Called every tick while `interior` is deactivating on `host`, which stays active: take
    /// away what the interior brought, whether or not its activation finished.
    fn deactivate_interior(
        &mut self,
        _host: CellId,
        _interior: InteriorId,
        _budget: &mut ActivationBudget,
    ) -> StepProgress {
        StepProgress::Done
    }
}

/// Limits of the state machine, in ticks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StreamConfig {
    /// A cell whose reads are not all back this long after they were asked for is retried.
    pub request_timeout_ticks: u32,
    /// Retries after the first attempt before the cell is marked failed.
    pub max_retries: u8,
    /// Ticks before the first retry; doubles on each further one.
    pub retry_backoff_ticks: u32,
    /// Entities activated or deactivated per tick, across all cells.
    pub activate_slice_entities: u32,
}

impl Default for StreamConfig {
    /// 10 s and 0.5 s at 60 Hz, 3 retries, and `world.activate_slice_entities`' default.
    fn default() -> Self {
        Self {
            request_timeout_ticks: 600,
            max_retries: 3,
            retry_backoff_ticks: 30,
            activate_slice_entities: 2_000,
        }
    }
}

/// One state change, for events, the timeline and tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellTransition {
    pub tick: u64,
    pub cell: CellId,
    pub from: CellState,
    pub to: CellState,
}

/// Counters since the streamer was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StreamCounters {
    /// Payload reads asked for.
    pub requests: u64,
    /// Payload reads that came back.
    pub reads_done: u64,
    /// Payload reads given up (the cell was no longer wanted, or a sibling read failed).
    pub cancelled: u64,
    /// Cell load attempts that failed on a read error.
    pub read_failures: u64,
    /// Cell load attempts that timed out.
    pub timeouts: u64,
    /// Cells marked failed: out of retries, or refused by the activator.
    pub cells_failed: u64,
    pub activated: u64,
    pub deactivated: u64,
}

#[derive(Debug)]
struct Read {
    record: PayloadRecord,
    ticket: Option<IoTicket>,
    bytes: Option<Vec<u8>>,
}

#[derive(Debug)]
struct Entry {
    state: CellState,
    wanted: bool,
    due_tick: Option<u64>,
    reads: Vec<Read>,
    loaded: Vec<LoadedPayload>,
    requested_tick: u64,
    /// Failed attempts so far.
    attempts: u8,
    retry_at: u64,
    failure: Option<String>,
    /// What each data layer has on this cell beyond base content (WPART-10). Filled when the
    /// cell starts activating; changed only while it is `Active`.
    layers: BTreeMap<DataLayerId, LayerSlot>,
    /// The streamer's layer epoch this cell's layers were last brought in line with.
    layers_epoch: u64,
    /// A layer of this cell is reading, activating, deactivating or waiting to retry.
    layers_busy: bool,
}

impl Entry {
    fn new() -> Self {
        Self {
            state: CellState::Unloaded,
            wanted: false,
            due_tick: None,
            reads: Vec::new(),
            loaded: Vec::new(),
            requested_tick: 0,
            attempts: 0,
            retry_at: 0,
            failure: None,
            layers: BTreeMap::new(),
            layers_epoch: 0,
            layers_busy: false,
        }
    }

    fn in_flight_bytes(&self) -> u64 {
        self.reads
            .iter()
            .chain(self.layers.values().flat_map(|slot| slot.reads.iter()))
            .filter(|r| r.ticket.is_some())
            .map(|r| u64::from(r.record.stored_bytes))
            .sum()
    }
}

/// The per-cell state machine over one world's manifest.
#[derive(Debug)]
pub struct CellStreamer<B = Vec<u8>> {
    manifest: WorldManifest<B>,
    config: StreamConfig,
    /// Every cell that is wanted or not yet back to `Unloaded`.
    cells: BTreeMap<CellId, Entry>,
    /// The state of every layer that is not `Inactive`.
    layer_states: BTreeMap<DataLayerId, LayerState>,
    /// Bumped whenever a layer's state changes, so a cell knows its layers are stale.
    layer_epoch: u64,
    layer_changes: Vec<LayerChange>,
    layer_counters: LayerCounters,
    transitions: Vec<CellTransition>,
    counters: StreamCounters,
    /// Scratch: the order cells are visited in this tick.
    order: Vec<(u64, CellId)>,
    /// Payload kinds (by [`crate::payload_kind_hash`]) never read with their cell: their
    /// reader requests them itself ([`Self::defer_kind`]).
    deferred: std::collections::BTreeSet<u64>,
    /// Every interior that is wanted or not yet back to `Unloaded` (WPART-15).
    interiors: BTreeMap<InteriorId, InteriorSlot>,
    interior_changes: Vec<InteriorChange>,
    interior_counters: InteriorCounters,
    interior_order: Vec<(u64, InteriorId)>,
    /// Scratch: hosts with an interior not at rest, at the start of the tick.
    hosting: std::collections::BTreeSet<CellId>,
}

impl<B: AsRef<[u8]>> CellStreamer<B> {
    pub fn new(manifest: WorldManifest<B>, config: StreamConfig) -> Self {
        Self {
            manifest,
            config,
            cells: BTreeMap::new(),
            layer_states: BTreeMap::new(),
            layer_epoch: 1,
            layer_changes: Vec::new(),
            layer_counters: LayerCounters::default(),
            transitions: Vec::new(),
            counters: StreamCounters::default(),
            order: Vec::new(),
            deferred: std::collections::BTreeSet::new(),
            interiors: BTreeMap::new(),
            interior_changes: Vec::new(),
            interior_counters: InteriorCounters::default(),
            interior_order: Vec::new(),
            hosting: std::collections::BTreeSet::new(),
        }
    }

    /// Payloads of `kind` (a [`crate::payload_kind_hash`]) are never read with their cell, in
    /// its base content or a data layer: their reader requests them itself through the game's
    /// [`CellIo`], as the HLOD runtime reads its proxies (LGT-37's baked lighting keys, of
    /// which only the ones the sun wants are read).
    pub fn defer_kind(&mut self, kind: u64) {
        self.deferred.insert(kind);
    }

    /// Whether payloads of `kind` are deferred.
    pub fn is_deferred(&self, kind: u64) -> bool {
        self.deferred.contains(&kind)
    }

    pub fn manifest(&self) -> &WorldManifest<B> {
        &self.manifest
    }

    pub fn config(&self) -> &StreamConfig {
        &self.config
    }

    /// Says whether `cell` should be active, and by which tick when the planner knows. Returns
    /// false, and does nothing, for a cell the manifest does not have: a cell with no content
    /// has nothing to stream. Wanting a failed cell again after unwanting it clears the
    /// failure.
    pub fn set_wanted(&mut self, cell: CellId, wanted: bool, due_tick: Option<u64>) -> bool {
        if self.manifest.find(cell).is_none() {
            return false;
        }
        if !wanted && !self.cells.contains_key(&cell) {
            return true;
        }
        let entry = self.cells.entry(cell).or_insert_with(Entry::new);
        if wanted && !entry.wanted {
            entry.failure = None;
            entry.attempts = 0;
            entry.retry_at = 0;
        }
        entry.wanted = wanted;
        entry.due_tick = if wanted { due_tick } else { None };
        true
    }

    /// Whether `cell` is currently wanted.
    pub fn is_wanted(&self, cell: CellId) -> bool {
        self.cells.get(&cell).is_some_and(|e| e.wanted)
    }

    /// Switches a data layer on (`Active`) or off (`Inactive`): [`Self::set_layer_state`]
    /// with two states.
    pub fn set_layer_loaded(&mut self, layer: DataLayerId, loaded: bool) {
        self.set_layer_state(
            layer,
            if loaded {
                LayerState::Active
            } else {
                LayerState::Inactive
            },
        );
    }

    /// The state of `cell`; `Unloaded` for a cell that was never wanted or is not in the
    /// manifest.
    pub fn state(&self, cell: CellId) -> CellState {
        self.cells
            .get(&cell)
            .map_or(CellState::Unloaded, |e| e.state)
    }

    /// Why `cell` is not loading: its last read error or the activator's, once it is out of
    /// retries. Cleared when the cell is unwanted and wanted again.
    pub fn failure(&self, cell: CellId) -> Option<&str> {
        self.cells.get(&cell)?.failure.as_deref()
    }

    /// The cells in `state`, ascending by id. `Unloaded` lists only cells that are wanted and
    /// waiting (to be requested, for a retry, or failed).
    pub fn cells_in_state(&self, state: CellState) -> impl Iterator<Item = CellId> + '_ {
        self.cells
            .iter()
            .filter(move |(_, e)| e.state == state)
            .map(|(id, _)| *id)
    }

    /// The active cells, ascending by id, each with whether it is still wanted: the HLOD
    /// runtime's view of which cells are live (WPART-32).
    pub(crate) fn active_cells(&self) -> impl Iterator<Item = (CellId, bool)> + '_ {
        self.cells
            .iter()
            .filter(|(_, e)| e.state == CellState::Active)
            .map(|(id, e)| (*id, e.wanted))
    }

    /// Cells that hold bytes or live content: every state but `Unloaded` and `Requested`.
    pub fn resident_cells(&self) -> usize {
        self.cells
            .values()
            .filter(|e| !matches!(e.state, CellState::Unloaded | CellState::Requested))
            .count()
    }

    /// Stored bytes of reads asked for and not yet back.
    pub fn in_flight_bytes(&self) -> u64 {
        self.cells.values().map(Entry::in_flight_bytes).sum::<u64>()
            + self
                .interiors
                .values()
                .map(InteriorSlot::in_flight_bytes)
                .sum::<u64>()
    }

    pub fn counters(&self) -> StreamCounters {
        self.counters
    }

    /// Takes the state changes since the last call, in the order they happened.
    pub fn drain_transitions(&mut self) -> std::vec::Drain<'_, CellTransition> {
        self.transitions.drain(..)
    }

    /// One tick of the machine. Cells are visited by due tick, then id, so the cell needed
    /// soonest gets the activation budget first. A cell makes at most one transition a tick,
    /// except that a cell with nothing to read goes `Unloaded → Requested → Loaded` at once.
    pub fn update(&mut self, tick: u64, io: &mut dyn CellIo, activator: &mut dyn CellActivator) {
        let mut budget = ActivationBudget {
            entities_left: self.config.activate_slice_entities,
        };
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.extend(
            self.cells
                .iter()
                .map(|(id, e)| (e.due_tick.unwrap_or(u64::MAX), *id)),
        );
        order.sort_unstable();
        // WPART-15: a host takes its interiors down before it deactivates.
        let mut hosting = std::mem::take(&mut self.hosting);
        hosting.clear();
        hosting.extend(
            self.interiors
                .values()
                .filter(|slot| slot.state != CellState::Unloaded)
                .map(|slot| slot.host),
        );
        self.hosting = hosting;
        for &(_, cell) in &order {
            self.step(cell, tick, io, activator, &mut budget);
        }
        self.order = order;
        // Then the interiors, on the same budget.
        self.update_interiors(tick, io, activator, &mut budget);
        // A cell back at rest that nobody wants is forgotten.
        self.cells
            .retain(|_, e| e.wanted || e.state != CellState::Unloaded);
    }

    fn go(&mut self, cell: CellId, tick: u64, to: CellState) {
        if let Some(entry) = self.cells.get_mut(&cell) {
            let from = entry.state;
            entry.state = to;
            self.transitions.push(CellTransition {
                tick,
                cell,
                from,
                to,
            });
        }
    }

    fn step(
        &mut self,
        cell: CellId,
        tick: u64,
        io: &mut dyn CellIo,
        activator: &mut dyn CellActivator,
        budget: &mut ActivationBudget,
    ) {
        let Some(entry) = self.cells.get_mut(&cell) else {
            return;
        };
        match entry.state {
            CellState::Unloaded => {
                if !entry.wanted || entry.failure.is_some() || tick < entry.retry_at {
                    return;
                }
                let Some(record) = self.manifest.find(cell) else {
                    return;
                };
                entry.reads.clear();
                for payload in self.manifest.payloads(&record) {
                    // A proxy's payloads are the HLOD runtime's to read, not the cell's.
                    if crate::hlod_runtime::is_hlod_kind(payload.kind) {
                        continue;
                    }
                    // A deferred kind's reader asks for it when it wants it.
                    if self.deferred.contains(&payload.kind) {
                        continue;
                    }
                    // Base content always; a layer's while the layer is loaded or active.
                    if payload
                        .layer
                        .is_some_and(|layer| !self.layer_states.contains_key(&layer))
                    {
                        continue;
                    }
                    let ticket = io.request(&PayloadRequest {
                        cell,
                        asset: payload.asset,
                        level: payload.level,
                        stored_bytes: payload.stored_bytes,
                        due_tick: entry.due_tick,
                    });
                    self.counters.requests += 1;
                    entry.reads.push(Read {
                        record: payload,
                        ticket: Some(ticket),
                        bytes: None,
                    });
                }
                entry.requested_tick = tick;
                let nothing_to_read = entry.reads.is_empty();
                self.go(cell, tick, CellState::Requested);
                if nothing_to_read {
                    self.go(cell, tick, CellState::Loaded);
                }
            }
            CellState::Requested => {
                if !entry.wanted {
                    // Cancelling is free until the bytes are used.
                    self.counters.cancelled += cancel_reads(entry, io);
                    self.go(cell, tick, CellState::Unloaded);
                    return;
                }
                let mut failed: Option<String> = None;
                for read in &mut entry.reads {
                    let Some(ticket) = read.ticket else {
                        continue;
                    };
                    match io.poll(ticket) {
                        IoPoll::Pending => {}
                        IoPoll::Ready(bytes) => {
                            read.ticket = None;
                            read.bytes = Some(bytes);
                            self.counters.reads_done += 1;
                        }
                        IoPoll::Failed(why) => {
                            read.ticket = None;
                            failed = Some(why);
                            break;
                        }
                    }
                }
                let timed_out = failed.is_none()
                    && entry.reads.iter().any(|r| r.ticket.is_some())
                    && tick.saturating_sub(entry.requested_tick)
                        >= u64::from(self.config.request_timeout_ticks);
                if failed.is_some() || timed_out {
                    let why = match failed {
                        Some(why) => {
                            self.counters.read_failures += 1;
                            why
                        }
                        None => {
                            self.counters.timeouts += 1;
                            format!(
                                "timed out after {} ticks",
                                self.config.request_timeout_ticks
                            )
                        }
                    };
                    self.counters.cancelled += cancel_reads(entry, io);
                    entry.attempts = entry.attempts.saturating_add(1);
                    if entry.attempts > self.config.max_retries {
                        entry.failure = Some(why);
                        self.counters.cells_failed += 1;
                    } else {
                        // 1, 2, 4, … backoffs, without overflow for any attempt count.
                        let doubling = u32::from(entry.attempts - 1).min(31);
                        let wait = u64::from(self.config.retry_backoff_ticks) << doubling;
                        entry.retry_at = tick.saturating_add(wait);
                    }
                    self.go(cell, tick, CellState::Unloaded);
                    return;
                }
                if entry.reads.iter().all(|r| r.bytes.is_some()) {
                    entry.loaded = entry
                        .reads
                        .drain(..)
                        .map(|r| LoadedPayload {
                            record: r.record,
                            bytes: r.bytes.unwrap_or_default(),
                        })
                        .collect();
                    self.go(cell, tick, CellState::Loaded);
                }
            }
            CellState::Loaded => {
                if entry.wanted {
                    self.split_layers(cell);
                    self.go(cell, tick, CellState::Activating);
                } else {
                    entry.loaded = Vec::new();
                    self.go(cell, tick, CellState::Unloaded);
                }
            }
            CellState::Activating => {
                if !entry.wanted {
                    self.go(cell, tick, CellState::Deactivating);
                    return;
                }
                match activator.activate(cell, &entry.loaded, budget) {
                    Ok(StepProgress::Working) => {}
                    Ok(StepProgress::Done) => {
                        // The activator has what it needs; the staged bytes go.
                        entry.loaded = Vec::new();
                        // Its layers are looked at once it is active.
                        entry.layers_epoch = 0;
                        self.counters.activated += 1;
                        self.go(cell, tick, CellState::Active);
                    }
                    Err(err) => {
                        entry.failure = Some(err.to_string());
                        self.counters.cells_failed += 1;
                        self.go(cell, tick, CellState::Deactivating);
                    }
                }
            }
            CellState::Active => {
                if !entry.wanted && !self.hosting.contains(&cell) && activator.may_deactivate(cell)
                {
                    // The whole cell goes: its layers go with it, and their reads are given up.
                    let cancelled = layers::cancel_layer_reads(entry, io);
                    self.layer_counters.cancelled += cancelled;
                    self.go(cell, tick, CellState::Deactivating);
                } else if entry.layers_busy || entry.layers_epoch != self.layer_epoch {
                    self.sync_layers(cell, tick, io, activator, budget);
                }
            }
            CellState::Deactivating => {
                if activator.deactivate(cell, budget) == StepProgress::Done {
                    self.counters.deactivated += 1;
                    self.go(cell, tick, CellState::Unloading);
                }
            }
            CellState::Unloading => {
                entry.loaded = Vec::new();
                entry.reads.clear();
                entry.layers.clear();
                entry.layers_busy = false;
                self.go(cell, tick, CellState::Unloaded);
            }
        }
    }
}

/// Cancels every outstanding read of `entry` and drops what came back. Returns how many were
/// cancelled.
fn cancel_reads(entry: &mut Entry, io: &mut dyn CellIo) -> u64 {
    let mut cancelled = 0;
    for read in entry.reads.drain(..) {
        if let Some(ticket) = read.ticket {
            io.cancel(ticket);
            cancelled += 1;
        }
    }
    cancelled
}
