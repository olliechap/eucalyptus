//! [`ScriptedIo`]: a [`CellIo`] with no threads and no clock of its own, for the streamer's
//! tests and for other modules' payload tests. Reads come back after a set number of ticks,
//! with seeded jitter so they finish out of order, and can be told to fail or to never finish.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{Rng, StreamId};

use crate::{CellId, CellIo, IoPoll, IoTicket, PayloadRequest};

/// What happened to a read, in order, for assertions.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum IoEvent {
    Requested {
        ticket: IoTicket,
        cell: CellId,
        asset: AssetId,
        tick: u64,
        /// The tick the planner said the cell is needed by.
        due_tick: Option<u64>,
    },
    Delivered {
        ticket: IoTicket,
        tick: u64,
    },
    Failed {
        ticket: IoTicket,
        tick: u64,
    },
    Cancelled {
        ticket: IoTicket,
        tick: u64,
    },
}

#[derive(Debug)]
struct Pending {
    asset: AssetId,
    level: u8,
    ready_at: u64,
    fail: bool,
}

/// A deterministic fake of the IO service. Advance it with [`ScriptedIo::set_tick`] before
/// each streamer update.
#[derive(Debug)]
pub struct ScriptedIo {
    content: BTreeMap<(AssetId, u8), Vec<u8>>,
    tick: u64,
    latency_ticks: u32,
    jitter_ticks: u32,
    rng: Rng,
    fail_next: BTreeMap<AssetId, u32>,
    stalled: BTreeSet<AssetId>,
    pending: BTreeMap<IoTicket, Pending>,
    next_ticket: u64,
    log: Vec<IoEvent>,
}

impl ScriptedIo {
    /// An IO with no content, where every read is back on the next poll. `seed` drives the
    /// jitter.
    pub fn new(seed: u64) -> Self {
        Self {
            content: BTreeMap::new(),
            tick: 0,
            latency_ticks: 0,
            jitter_ticks: 0,
            rng: Rng::stream(seed, StreamId(0x10)),
            fail_next: BTreeMap::new(),
            stalled: BTreeSet::new(),
            pending: BTreeMap::new(),
            next_ticket: 1,
            log: Vec::new(),
        }
    }

    /// The bytes a read of `asset` at `level` returns. A read of anything else fails.
    pub fn insert(&mut self, asset: AssetId, level: u8, bytes: impl Into<Vec<u8>>) -> &mut Self {
        self.content.insert((asset, level), bytes.into());
        self
    }

    /// Reads asked for from now on take `base` ticks plus a seeded `0..=jitter`.
    pub fn set_latency(&mut self, base: u32, jitter: u32) -> &mut Self {
        self.latency_ticks = base;
        self.jitter_ticks = jitter;
        self
    }

    /// The next `count` reads of `asset` fail when their time comes.
    pub fn fail_next(&mut self, asset: AssetId, count: u32) -> &mut Self {
        self.fail_next.insert(asset, count);
        self
    }

    /// While stalled, reads of `asset` never finish (asked before or after the call).
    pub fn set_stalled(&mut self, asset: AssetId, stalled: bool) -> &mut Self {
        if stalled {
            self.stalled.insert(asset);
        } else {
            self.stalled.remove(&asset);
        }
        self
    }

    /// The current tick. Call before the streamer's update for that tick.
    pub fn set_tick(&mut self, tick: u64) {
        self.tick = tick;
    }

    /// Reads asked for and neither finished nor cancelled.
    pub fn outstanding(&self) -> usize {
        self.pending.len()
    }

    /// Everything that happened, oldest first.
    pub fn log(&self) -> &[IoEvent] {
        &self.log
    }

    /// How many reads of `asset` were asked for.
    pub fn requests_for(&self, asset: AssetId) -> usize {
        self.log
            .iter()
            .filter(|e| matches!(e, IoEvent::Requested { asset: a, .. } if *a == asset))
            .count()
    }
}

impl CellIo for ScriptedIo {
    fn request(&mut self, request: &PayloadRequest) -> IoTicket {
        let ticket = IoTicket(self.next_ticket);
        self.next_ticket += 1;
        let jitter = if self.jitter_ticks == 0 {
            0
        } else {
            self.rng.range_u32(0..self.jitter_ticks.saturating_add(1))
        };
        let fail = match self.fail_next.get_mut(&request.asset) {
            Some(left) if *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        };
        self.pending.insert(
            ticket,
            Pending {
                asset: request.asset,
                level: request.level,
                ready_at: self.tick + u64::from(self.latency_ticks) + u64::from(jitter),
                fail,
            },
        );
        self.log.push(IoEvent::Requested {
            ticket,
            cell: request.cell,
            asset: request.asset,
            tick: self.tick,
            due_tick: request.due_tick,
        });
        ticket
    }

    fn poll(&mut self, ticket: IoTicket) -> IoPoll {
        let Some(pending) = self.pending.get(&ticket) else {
            return IoPoll::Failed(format!("ticket {} is not outstanding", ticket.0));
        };
        if self.tick < pending.ready_at || self.stalled.contains(&pending.asset) {
            return IoPoll::Pending;
        }
        let key = (pending.asset, pending.level);
        let fail = pending.fail;
        self.pending.remove(&ticket);
        let tick = self.tick;
        match self.content.get(&key) {
            Some(bytes) if !fail => {
                self.log.push(IoEvent::Delivered { ticket, tick });
                IoPoll::Ready(bytes.clone())
            }
            found => {
                self.log.push(IoEvent::Failed { ticket, tick });
                IoPoll::Failed(if found.is_some() {
                    "injected read failure".to_string()
                } else {
                    format!("asset {:032x} level {} not found", key.0 .0, key.1)
                })
            }
        }
    }

    fn cancel(&mut self, ticket: IoTicket) {
        if self.pending.remove(&ticket).is_some() {
            self.log.push(IoEvent::Cancelled {
                ticket,
                tick: self.tick,
            });
        }
    }
}
