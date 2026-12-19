//! Interiors in the cell state machine (WPART-15).
//!
//! An interior is streamed like a data layer of its host cell: its payloads are read and
//! activated only while the host is `Active` and wanted, and the result is a diff on the live
//! host, which stays `Active` throughout with its own content untouched. Per interior, a slot
//! goes through the cell states:
//!
//! ```text
//!           wanted, host Active     every read back      wanted Active      activator done
//! Unloaded ─────────────────► Requested ──────────► Loaded ──────────► Activating ──────────► Active
//!    ▲                           │ not wanted          │ not wanted         │ not Active           │ not Active
//!    └───────────────────────────┴─────────────────────┴── Unloading ◄─ Deactivating ◄───────────┘
//! ```
//!
//! `Loaded` is staged bytes with nothing live. An active interior keeps no bytes, so taking it
//! from `Active` to `Loaded` reads it again. A read that fails or times out is retried with the
//! cell machine's doubling backoff; out of retries, or refused by the activator (a payload kind
//! that does not support interiors), the interior is failed, and its host is not, until the
//! interior is unwanted and wanted again. A host takes its interiors down before it
//! deactivates. Interior reads count in the bytes in flight, and interior spawns share the
//! tick's [`ActivationBudget`].

use super::{
    ActivationBudget, CellActivator, CellIo, CellStreamer, IoPoll, LoadedPayload, PayloadRequest,
    Read, StepProgress,
};
use crate::{CellId, CellState, InteriorId, InteriorWant};

/// An interior changed state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InteriorChange {
    pub tick: u64,
    pub interior: InteriorId,
    pub host: CellId,
    pub state: CellState,
}

/// Counters of interior streaming since the streamer was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct InteriorCounters {
    /// Payload reads asked for.
    pub requests: u64,
    /// Payload reads that came back.
    pub reads_done: u64,
    /// Payload reads given up.
    pub cancelled: u64,
    /// Load attempts that failed on a read error.
    pub read_failures: u64,
    /// Load attempts that timed out.
    pub timeouts: u64,
    /// Interiors marked failed: out of retries, or refused by the activator.
    pub failed: u64,
    pub activated: u64,
    pub deactivated: u64,
}

/// One interior the streamer holds.
#[derive(Debug)]
pub(super) struct InteriorSlot {
    pub(super) host: CellId,
    pub(super) state: CellState,
    pub(super) want: Option<InteriorWant>,
    pub(super) due_tick: Option<u64>,
    pub(super) reads: Vec<Read>,
    loaded: Vec<LoadedPayload>,
    requested_tick: u64,
    attempts: u8,
    retry_at: u64,
    failure: Option<String>,
}

impl InteriorSlot {
    pub(super) fn in_flight_bytes(&self) -> u64 {
        self.reads
            .iter()
            .filter(|r| r.ticket.is_some())
            .map(|r| u64::from(r.record.stored_bytes))
            .sum()
    }
}

fn cancel(reads: &mut Vec<Read>, io: &mut dyn CellIo) -> u64 {
    let mut cancelled = 0;
    for read in reads.drain(..) {
        if let Some(ticket) = read.ticket {
            io.cancel(ticket);
            cancelled += 1;
        }
    }
    cancelled
}

impl<B: AsRef<[u8]>> CellStreamer<B> {
    /// Says whether `interior` should be loaded (staged) or active, and by which tick when the
    /// planner knows; `None` lets it go. False, and nothing changes, for an interior the
    /// manifest does not have. Wanting a failed interior again after letting it go clears the
    /// failure. The host must be wanted too: an interior is read and activated only while its
    /// host is `Active` and wanted.
    pub fn set_interior_wanted(
        &mut self,
        interior: InteriorId,
        want: Option<InteriorWant>,
        due_tick: Option<u64>,
    ) -> bool {
        let Some(record) = self.manifest.find_interior(interior) else {
            return false;
        };
        if want.is_none() && !self.interiors.contains_key(&interior) {
            return true;
        }
        let slot = self
            .interiors
            .entry(interior)
            .or_insert_with(|| InteriorSlot {
                host: record.host,
                state: CellState::Unloaded,
                want: None,
                due_tick: None,
                reads: Vec::new(),
                loaded: Vec::new(),
                requested_tick: 0,
                attempts: 0,
                retry_at: 0,
                failure: None,
            });
        if want.is_some() && slot.want.is_none() {
            slot.failure = None;
            slot.attempts = 0;
            slot.retry_at = 0;
        }
        slot.want = want;
        slot.due_tick = want.and(due_tick);
        true
    }

    /// What `interior` is wanted as, if anything.
    pub fn interior_want(&self, interior: InteriorId) -> Option<InteriorWant> {
        self.interiors.get(&interior).and_then(|slot| slot.want)
    }

    /// The state of `interior`; `Unloaded` for one never wanted or not in the manifest.
    pub fn interior_state(&self, interior: InteriorId) -> CellState {
        self.interiors
            .get(&interior)
            .map_or(CellState::Unloaded, |slot| slot.state)
    }

    /// Why `interior` is not loading: its last read error or the activator's, once it is out
    /// of retries. Cleared when it is let go and wanted again.
    pub fn interior_failure(&self, interior: InteriorId) -> Option<&str> {
        self.interiors.get(&interior)?.failure.as_deref()
    }

    /// The interiors in `state`, ascending by id. `Unloaded` lists only wanted ones waiting.
    pub fn interiors_in_state(&self, state: CellState) -> impl Iterator<Item = InteriorId> + '_ {
        self.interiors
            .iter()
            .filter(move |(_, slot)| slot.state == state)
            .map(|(id, _)| *id)
    }

    pub fn interior_counters(&self) -> InteriorCounters {
        self.interior_counters
    }

    /// Takes the interior state changes since the last call, in the order they happened.
    pub fn drain_interior_changes(&mut self) -> std::vec::Drain<'_, InteriorChange> {
        self.interior_changes.drain(..)
    }

    fn interior_go(&mut self, interior: InteriorId, tick: u64, to: CellState) {
        if let Some(slot) = self.interiors.get_mut(&interior) {
            slot.state = to;
            self.interior_changes.push(InteriorChange {
                tick,
                interior,
                host: slot.host,
                state: to,
            });
        }
    }

    /// Steps every interior once, by due tick then id, after the cells.
    pub(super) fn update_interiors(
        &mut self,
        tick: u64,
        io: &mut dyn CellIo,
        activator: &mut dyn CellActivator,
        budget: &mut ActivationBudget,
    ) {
        let mut order = std::mem::take(&mut self.interior_order);
        order.clear();
        order.extend(
            self.interiors
                .iter()
                .map(|(id, slot)| (slot.due_tick.unwrap_or(u64::MAX), *id)),
        );
        order.sort_unstable();
        for &(_, interior) in &order {
            self.step_interior(interior, tick, io, activator, budget);
        }
        self.interior_order = order;
        self.interiors
            .retain(|_, slot| slot.want.is_some() || slot.state != CellState::Unloaded);
    }

    fn step_interior(
        &mut self,
        interior: InteriorId,
        tick: u64,
        io: &mut dyn CellIo,
        activator: &mut dyn CellActivator,
        budget: &mut ActivationBudget,
    ) {
        let Some(slot) = self.interiors.get(&interior) else {
            return;
        };
        // What it may be: nothing unless its host is live and staying.
        let host_ok = self
            .cells
            .get(&slot.host)
            .is_some_and(|host| host.state == CellState::Active && host.wanted);
        let want = if host_ok { slot.want } else { None };
        let host = slot.host;
        let Some(slot) = self.interiors.get_mut(&interior) else {
            return;
        };
        match slot.state {
            CellState::Unloaded => {
                if want.is_none() || slot.failure.is_some() || tick < slot.retry_at {
                    return;
                }
                let Some(record) = self.manifest.find_interior(interior) else {
                    return;
                };
                slot.reads.clear();
                for payload in self.manifest.interior_payloads(&record) {
                    if crate::hlod_runtime::is_hlod_kind(payload.kind)
                        || self.deferred.contains(&payload.kind)
                    {
                        continue;
                    }
                    let ticket = io.request(&PayloadRequest {
                        cell: host,
                        asset: payload.asset,
                        level: payload.level,
                        stored_bytes: payload.stored_bytes,
                        due_tick: slot.due_tick,
                    });
                    self.interior_counters.requests += 1;
                    slot.reads.push(Read {
                        record: payload,
                        ticket: Some(ticket),
                        bytes: None,
                    });
                }
                slot.requested_tick = tick;
                let nothing = slot.reads.is_empty();
                self.interior_go(interior, tick, CellState::Requested);
                if nothing {
                    self.interior_go(interior, tick, CellState::Loaded);
                }
            }
            CellState::Requested => {
                if want.is_none() {
                    self.interior_counters.cancelled += cancel(&mut slot.reads, io);
                    self.interior_go(interior, tick, CellState::Unloaded);
                    return;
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
                            self.interior_counters.reads_done += 1;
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
                    let why = match failed {
                        Some(why) => {
                            self.interior_counters.read_failures += 1;
                            why
                        }
                        None => {
                            self.interior_counters.timeouts += 1;
                            format!(
                                "timed out after {} ticks",
                                self.config.request_timeout_ticks
                            )
                        }
                    };
                    self.interior_counters.cancelled += cancel(&mut slot.reads, io);
                    slot.attempts = slot.attempts.saturating_add(1);
                    if slot.attempts > self.config.max_retries {
                        slot.failure = Some(why);
                        self.interior_counters.failed += 1;
                    } else {
                        let doubling = u32::from(slot.attempts - 1).min(31);
                        let wait = u64::from(self.config.retry_backoff_ticks) << doubling;
                        slot.retry_at = tick.saturating_add(wait);
                    }
                    self.interior_go(interior, tick, CellState::Unloaded);
                    return;
                }
                if slot.reads.iter().all(|r| r.bytes.is_some()) {
                    slot.loaded = slot
                        .reads
                        .drain(..)
                        .map(|r| LoadedPayload {
                            record: r.record,
                            bytes: r.bytes.unwrap_or_default(),
                        })
                        .collect();
                    self.interior_go(interior, tick, CellState::Loaded);
                }
            }
            CellState::Loaded => match want {
                None => {
                    slot.loaded = Vec::new();
                    self.interior_go(interior, tick, CellState::Unloaded);
                }
                Some(InteriorWant::Loaded) => {}
                Some(InteriorWant::Active) => {
                    self.interior_go(interior, tick, CellState::Activating);
                }
            },
            CellState::Activating => {
                if want != Some(InteriorWant::Active) {
                    self.interior_go(interior, tick, CellState::Deactivating);
                    return;
                }
                match activator.activate_interior(host, interior, &slot.loaded, budget) {
                    Ok(StepProgress::Working) => {}
                    Ok(StepProgress::Done) => {
                        slot.loaded = Vec::new();
                        self.interior_counters.activated += 1;
                        self.interior_go(interior, tick, CellState::Active);
                    }
                    Err(err) => {
                        slot.failure = Some(err.to_string());
                        self.interior_counters.failed += 1;
                        self.interior_go(interior, tick, CellState::Deactivating);
                    }
                }
            }
            CellState::Active => {
                if want != Some(InteriorWant::Active) {
                    self.interior_go(interior, tick, CellState::Deactivating);
                }
            }
            CellState::Deactivating => {
                if activator.deactivate_interior(host, interior, budget) == StepProgress::Done {
                    self.interior_counters.deactivated += 1;
                    self.interior_go(interior, tick, CellState::Unloading);
                }
            }
            CellState::Unloading => {
                slot.loaded = Vec::new();
                slot.reads.clear();
                self.interior_go(interior, tick, CellState::Unloaded);
            }
        }
    }
}
