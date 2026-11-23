//! The client's snapshot history (REPL-23): per-tick arenas and a reused per-entity index.
//!
//! The history keeps, per `NetEntity`, mapped or not, each received tick's state for the
//! server's `ring_ticks` behind the newest `SnapshotMsg`, and always each entity's newest. A
//! state's components and encodings live in the arena of its tick (`tick % ring`); an entity's
//! index is a sorted deque of `(tick, place)`. An arena is reclaimed when a tick of the ring
//! needs it, which is when its own tick has left the ring: the states in it that are still
//! their entity's newest move to the kept store, and the rest leave their entity's index. An
//! entity's states that left the ring also leave its index as it gets a new one. A message
//! decodes into a reused scratch ([`Decoded`]) before anything is applied or held. Once every
//! arena, deque and kept slot has reached its peak, a steady receive allocates nothing.

use std::collections::{BTreeMap, VecDeque};

use crate::{ComponentNetId, NetEntity};

/// One component of a state: its id, its bits, and its encoding's range in the state's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Comp {
    pub id: ComponentNetId,
    pub bits: u32,
    start: u32,
    len: u32,
}

impl Comp {
    /// The component whose encoding is `bytes[start..]`, appended last.
    pub fn appended(id: ComponentNetId, bits: u32, start: usize, bytes: &[u8]) -> Self {
        Self {
            id,
            bits,
            start: start as u32,
            len: (bytes.len() - start) as u32,
        }
    }
}

/// A state, borrowed: its components in id order, each with its bits and encoding.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StateRef<'a> {
    comps: &'a [Comp],
    bytes: &'a [u8],
}

impl<'a> StateRef<'a> {
    pub fn len(&self) -> usize {
        self.comps.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (ComponentNetId, u32, &'a [u8])> + 'a {
        let bytes = self.bytes;
        self.comps.iter().map(move |c| {
            let at = c.start as usize;
            (c.id, c.bits, &bytes[at..at + c.len as usize])
        })
    }

    /// The component `id`'s bits and encoding.
    pub fn get(&self, id: ComponentNetId) -> Option<(u32, &'a [u8])> {
        self.iter()
            .find(|(c, _, _)| *c == id)
            .map(|(_, b, e)| (b, e))
    }

    pub fn contains(&self, id: ComponentNetId) -> bool {
        self.comps.iter().any(|c| c.id == id)
    }
}

/// One decoded entity of a `SnapshotMsg`, before anything is applied.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Staged {
    pub net: NetEntity,
    pub full: bool,
    /// Its components in [`Decoded::comps`]; `None`: the delta's baseline is gone, and the
    /// body was skipped.
    pub state: Option<(u32, u32)>,
}

/// A `SnapshotMsg`'s entities, decoded whole before any is applied, in reused buffers.
#[derive(Debug, Default)]
pub(crate) struct Decoded {
    pub entities: Vec<Staged>,
    pub comps: Vec<Comp>,
    pub bytes: Vec<u8>,
    /// The entities listed, sorted for the duplicate check once the message is read.
    pub nets: Vec<NetEntity>,
    /// A delta's changed flags, read before its bodies.
    pub flags: Vec<bool>,
}

impl Decoded {
    pub fn clear(&mut self) {
        self.entities.clear();
        self.comps.clear();
        self.bytes.clear();
        self.nets.clear();
        self.flags.clear();
    }

    pub fn state(&self, s: &Staged) -> Option<StateRef<'_>> {
        let (first, count) = s.state?;
        Some(StateRef {
            comps: &self.comps[first as usize..(first + count) as usize],
            bytes: &self.bytes,
        })
    }
}

/// A copy of one state, in reused buffers: what a `Spawn` applies from the history.
#[derive(Debug, Default)]
pub(crate) struct Copied {
    comps: Vec<Comp>,
    bytes: Vec<u8>,
}

impl Copied {
    pub fn set(&mut self, state: StateRef<'_>) {
        copy_into(state, &mut self.comps, &mut self.bytes);
    }

    pub fn state(&self) -> StateRef<'_> {
        StateRef {
            comps: &self.comps,
            bytes: &self.bytes,
        }
    }
}

/// Where a held state lives.
#[derive(Clone, Copy, Debug)]
enum Place {
    Arena { slot: u32, first: u32, count: u32 },
    Kept(u32),
}

/// One tick's states.
#[derive(Debug, Default)]
struct Arena {
    tick: Option<u64>,
    comps: Vec<Comp>,
    bytes: Vec<u8>,
    /// The entities with a state here, for the reclaim.
    owners: Vec<NetEntity>,
}

type Index = VecDeque<(u64, Place)>;

#[derive(Debug)]
pub(crate) struct History {
    ring: u64,
    /// The oldest tick of the ring behind the newest `SnapshotMsg`.
    keep_from: u64,
    arenas: Vec<Arena>,
    /// States that were their entity's newest when their arena was reclaimed.
    kept: Vec<Copied>,
    free: Vec<u32>,
    entities: BTreeMap<NetEntity, Index>,
    /// Indexes of entities that left, for the next ones.
    spare: Vec<Index>,
}

impl History {
    pub fn new(ring: u16) -> Self {
        let mut history = Self {
            ring: 1,
            keep_from: 0,
            arenas: Vec::new(),
            kept: Vec::new(),
            free: Vec::new(),
            entities: BTreeMap::new(),
            spare: Vec::new(),
        };
        history.set_ring(ring);
        history
    }

    /// Forgets everything and takes the server `Hello`'s `ring_ticks`.
    pub fn set_ring(&mut self, ring: u16) {
        self.clear();
        self.ring = u64::from(ring.max(1));
        self.arenas.resize_with(self.ring as usize, Arena::default);
        self.arenas.truncate(self.ring as usize);
    }

    /// Forgets every state; the buffers stay for the next ones.
    pub fn clear(&mut self) {
        while let Some((_, index)) = self.entities.pop_first() {
            self.recycle(index);
        }
        for arena in &mut self.arenas {
            arena.tick = None;
            arena.comps.clear();
            arena.bytes.clear();
            arena.owners.clear();
        }
        self.free.clear();
        self.free.extend((0..self.kept.len() as u32).rev());
        self.keep_from = 0;
    }

    /// The newest `SnapshotMsg` tick moved to `newest`.
    pub fn set_newest(&mut self, newest: u64) {
        // The tick is the server's: at `u64::MAX` the sum saturates rather than overflow.
        self.keep_from = newest.saturating_add(1).saturating_sub(self.ring);
    }

    pub fn contains(&self, net: NetEntity) -> bool {
        self.entities.contains_key(&net)
    }

    /// The tick of `net`'s newest state.
    pub fn newest_tick(&self, net: NetEntity) -> Option<u64> {
        self.entities.get(&net)?.back().map(|(at, _)| *at)
    }

    /// How many states are held for `net`: those in the ring, and its newest.
    pub fn len(&self, net: NetEntity) -> usize {
        self.entities.get(&net).map_or(0, |index| {
            let last = index.len().saturating_sub(1);
            index
                .iter()
                .enumerate()
                .filter(|(k, (at, _))| *at >= self.keep_from || *k == last)
                .count()
        })
    }

    /// `net`'s state at `tick`, if it is in the ring or the entity's newest.
    pub fn get(&self, net: NetEntity, tick: u64) -> Option<StateRef<'_>> {
        let index = self.entities.get(&net)?;
        let k = index.binary_search_by_key(&tick, |(at, _)| *at).ok()?;
        if tick < self.keep_from && k + 1 != index.len() {
            return None;
        }
        Some(self.place(index[k].1))
    }

    fn place(&self, place: Place) -> StateRef<'_> {
        match place {
            Place::Arena { slot, first, count } => {
                let arena = &self.arenas[slot as usize];
                StateRef {
                    comps: &arena.comps[first as usize..(first + count) as usize],
                    bytes: &arena.bytes,
                }
            }
            Place::Kept(k) => self.kept[k as usize].state(),
        }
    }

    /// Holds `state` as `net`'s at `tick`, unless it holds one at that tick already, or the
    /// tick has left the ring and the entity holds a newer one. The entity's states that left
    /// the ring go, but for its newest.
    pub fn insert(&mut self, net: NetEntity, tick: u64, state: StateRef<'_>) {
        let (present, newest) = match self.entities.get(&net) {
            Some(index) => (
                index.binary_search_by_key(&tick, |(at, _)| *at).is_ok(),
                index.back().map(|(at, _)| *at),
            ),
            None => (false, None),
        };
        if !present {
            let place = if tick >= self.keep_from {
                Some(self.place_in_arena(net, tick, state))
            } else if newest.is_none_or(|at| at < tick) {
                Some(Place::Kept(self.keep(state)))
            } else {
                None
            };
            if let Some(place) = place {
                let (spare, ring) = (&mut self.spare, self.ring as usize);
                let index = self.entities.entry(net).or_insert_with(|| {
                    // At most the ring and one newer state before the prune: an entity's index
                    // never grows after its first state.
                    let mut index = spare.pop().unwrap_or_default();
                    index.reserve(ring + 2);
                    index
                });
                let at = index
                    .binary_search_by_key(&tick, |(at, _)| *at)
                    .unwrap_or_else(|at| at);
                index.insert(at, (tick, place));
            }
        }
        if let Some(index) = self.entities.get_mut(&net) {
            while index.len() > 1 && index.front().is_some_and(|(at, _)| *at < self.keep_from) {
                if let Some((_, Place::Kept(k))) = index.pop_front() {
                    self.free.push(k);
                }
            }
        }
    }

    /// The entities with states held.
    #[cfg(test)]
    pub fn entities(&self) -> impl Iterator<Item = NetEntity> + '_ {
        self.entities.keys().copied()
    }

    /// [`Self::insert`] of a state given as parts.
    #[cfg(test)]
    pub fn insert_parts(
        &mut self,
        net: NetEntity,
        tick: u64,
        parts: &[(ComponentNetId, u32, &[u8])],
    ) {
        let mut comps = Vec::new();
        let mut bytes = Vec::new();
        for (id, bits, encoding) in parts {
            let start = bytes.len();
            bytes.extend_from_slice(encoding);
            comps.push(Comp::appended(*id, *bits, start, &bytes));
        }
        self.insert(
            net,
            tick,
            StateRef {
                comps: &comps,
                bytes: &bytes,
            },
        );
    }

    /// Forgets `net`'s states; the tick of its newest.
    pub fn remove(&mut self, net: NetEntity) -> Option<u64> {
        let index = self.entities.remove(&net)?;
        let newest = index.back().map(|(at, _)| *at);
        self.recycle(index);
        newest
    }

    /// Forgets `net`'s states at or before `tick`; the tick of its newest when one is left.
    pub fn retain_after(&mut self, net: NetEntity, tick: u64) -> Option<u64> {
        let mut index = self.entities.remove(&net)?;
        while index.front().is_some_and(|(at, _)| *at <= tick) {
            if let Some((_, place)) = index.pop_front() {
                self.release(place);
            }
        }
        let newest = index.back().map(|(at, _)| *at);
        if index.is_empty() {
            self.spare.push(index);
        } else {
            self.entities.insert(net, index);
        }
        newest
    }

    fn recycle(&mut self, mut index: Index) {
        for (_, place) in index.drain(..) {
            self.release(place);
        }
        self.spare.push(index);
    }

    fn release(&mut self, place: Place) {
        if let Place::Kept(k) = place {
            self.free.push(k);
        }
    }

    /// A kept slot holding a copy of `state`.
    fn keep(&mut self, state: StateRef<'_>) -> u32 {
        let k = match self.free.pop() {
            Some(k) => k,
            None => {
                self.kept.push(Copied::default());
                (self.kept.len() - 1) as u32
            }
        };
        self.kept[k as usize].set(state);
        k
    }

    /// Appends `state` to the arena of `tick`, which is in the ring, reclaiming the arena from
    /// a tick that left it.
    fn place_in_arena(&mut self, net: NetEntity, tick: u64, state: StateRef<'_>) -> Place {
        let slot = (tick % self.ring) as usize;
        if self.arenas[slot].tick != Some(tick) {
            self.reclaim(slot);
            self.arenas[slot].tick = Some(tick);
        }
        let arena = &mut self.arenas[slot];
        let first = arena.comps.len() as u32;
        append(state, &mut arena.comps, &mut arena.bytes);
        arena.owners.push(net);
        Place::Arena {
            slot: slot as u32,
            first,
            count: state.len() as u32,
        }
    }

    /// Empties arena `slot`, whose tick left the ring: a state in it that is its entity's
    /// newest moves to the kept store, and any other leaves its entity's index.
    fn reclaim(&mut self, slot: usize) {
        let Some(old) = self.arenas[slot].tick else {
            return;
        };
        let mut owners = std::mem::take(&mut self.arenas[slot].owners);
        for &net in &owners {
            let Some(index) = self.entities.get_mut(&net) else {
                continue;
            };
            let here = index.iter().position(|(at, place)| {
                *at == old && matches!(place, Place::Arena { slot: s, .. } if *s as usize == slot)
            });
            let Some(k) = here else {
                continue;
            };
            let Place::Arena { first, count, .. } = index[k].1 else {
                continue;
            };
            if k + 1 < index.len() {
                index.remove(k);
                continue;
            }
            // The entity's newest: an index is never left empty here.
            let kept = match self.free.pop() {
                Some(kept) => kept,
                None => {
                    self.kept.push(Copied::default());
                    (self.kept.len() - 1) as u32
                }
            };
            let arena = &self.arenas[slot];
            self.kept[kept as usize].set(StateRef {
                comps: &arena.comps[first as usize..(first + count) as usize],
                bytes: &arena.bytes,
            });
            index[k].1 = Place::Kept(kept);
        }
        owners.clear();
        let arena = &mut self.arenas[slot];
        arena.owners = owners;
        arena.tick = None;
        arena.comps.clear();
        arena.bytes.clear();
    }
}

/// Appends `state` to `comps` and `bytes`, rebasing its encodings.
fn append(state: StateRef<'_>, comps: &mut Vec<Comp>, bytes: &mut Vec<u8>) {
    for (id, bits, encoding) in state.iter() {
        let start = bytes.len();
        bytes.extend_from_slice(encoding);
        comps.push(Comp::appended(id, bits, start, bytes));
    }
}

fn copy_into(state: StateRef<'_>, comps: &mut Vec<Comp>, bytes: &mut Vec<u8>) {
    comps.clear();
    bytes.clear();
    append(state, comps, bytes);
}
