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
    /// Whether its `owner_exact` components hold the exact codec's encodings, as the server
    /// sends its owner (REPL-25). A delta keeps its baseline's.
    pub exact: bool,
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
    /// The full state's exact flag, or the delta's baseline's (REPL-25).
    pub exact: bool,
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
            exact: s.exact,
        })
    }
}

/// A copy of one state, in reused buffers: what a `Spawn` applies from the history.
#[derive(Debug, Default)]
pub(crate) struct Copied {
    comps: Vec<Comp>,
    bytes: Vec<u8>,
    exact: bool,
}

impl Copied {
    pub fn set(&mut self, state: StateRef<'_>) {
        copy_into(state, &mut self.comps, &mut self.bytes);
        self.exact = state.exact;
    }

    pub fn state(&self) -> StateRef<'_> {
        StateRef {
            comps: &self.comps,
            bytes: &self.bytes,
            exact: self.exact,
        }
    }
}

/// Where a held state lives.
#[derive(Clone, Copy, Debug)]
enum Place {
    Arena {
        slot: u32,
        first: u32,
        count: u32,
        exact: bool,
    },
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

/// The entries an entity's index starts with, 24 bytes each (REPL-23 review S2). A full index
/// grows to [`INDEX_STEP`], then doubles, never past the ring and one newer state; it keeps its
/// capacity when it goes back to `spare`. So an entity costs 192 bytes of index, 768 once it has
/// held more than 8 states at once, and at most `24 × (ring + 2)` (3.1 KB at the default ring of
/// 128, 12.3 KB at the largest a server may announce, 512) for one that changed nearly every
/// tick of the ring. Each held state is bytes the server sent within the ring, so a server
/// grows an index no faster than it fills the arenas.
const INDEX_START: usize = 8;
/// The first growth of a full index.
const INDEX_STEP: usize = 32;

/// Room for one more entry in `index`: a full one grows to [`INDEX_STEP`], then doubles, capped
/// at `ring + 2` (the ring and one newer state before the prune).
fn grow(index: &mut Index, ring: usize) {
    if index.len() < index.capacity() {
        return;
    }
    let cap = (index.capacity() * 2)
        .max(INDEX_STEP)
        .min(ring + 2)
        .max(index.len() + 1);
    index.reserve_exact(cap - index.len());
}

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
            Place::Arena {
                slot,
                first,
                count,
                exact,
            } => {
                let arena = &self.arenas[slot as usize];
                StateRef {
                    comps: &arena.comps[first as usize..(first + count) as usize],
                    bytes: &arena.bytes,
                    exact,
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
                    let mut index = spare.pop().unwrap_or_default();
                    index.reserve_exact(INDEX_START.saturating_sub(index.len()));
                    index
                });
                grow(index, ring);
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
                exact: false,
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
            exact: state.exact,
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
            let Place::Arena {
                first,
                count,
                exact,
                ..
            } = index[k].1
            else {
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
                exact,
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: ComponentNetId = ComponentNetId::new(3);

    fn net(i: u32) -> NetEntity {
        NetEntity::new(i, 0).unwrap()
    }

    fn put(h: &mut History, i: u32, tick: u64, byte: u8) {
        h.insert_parts(net(i), tick, &[(ID, 8, &[byte])]);
    }

    /// The one component's byte in `i`'s state at `tick`.
    fn byte(h: &History, i: u32, tick: u64) -> Option<u8> {
        let state = h.get(net(i), tick)?;
        assert_eq!(state.len(), 1);
        let (bits, encoding) = state.get(ID)?;
        assert_eq!((bits, encoding.len()), (8, 1));
        Some(encoding[0])
    }

    /// A reclaimed arena moves an entity's newest state to the kept store, where `get` still
    /// finds its bytes; a state that was not the newest leaves its entity's index.
    #[test]
    fn a_reclaim_keeps_the_newest_state() {
        let mut h = History::new(4);
        h.set_newest(1);
        put(&mut h, 0, 1, 10);
        put(&mut h, 1, 1, 11);
        h.set_newest(2);
        put(&mut h, 1, 2, 12);
        // Tick 5 takes tick 1's arena (slot 1).
        h.set_newest(5);
        put(&mut h, 2, 5, 25);
        assert_eq!(byte(&h, 0, 1), Some(10), "entity 0's newest, kept");
        assert_eq!(h.newest_tick(net(0)), Some(1));
        assert_eq!(h.len(net(0)), 1);
        assert_eq!(
            byte(&h, 1, 1),
            None,
            "not entity 1's newest: gone with its arena"
        );
        assert_eq!(byte(&h, 1, 2), Some(12));
        assert_eq!(byte(&h, 2, 5), Some(25));
        // The kept state outlives the next reclaims too, until a newer state replaces it.
        h.set_newest(9);
        put(&mut h, 2, 9, 29);
        assert_eq!(byte(&h, 0, 1), Some(10));
        put(&mut h, 0, 9, 19);
        assert_eq!(byte(&h, 0, 1), None);
        assert_eq!(byte(&h, 0, 9), Some(19));
        assert_eq!(h.len(net(0)), 1);
    }

    /// A state older than the ring is held only while it is its entity's newest, before and
    /// after its arena is reclaimed.
    #[test]
    fn a_state_older_than_the_ring_is_gone_unless_it_is_the_newest() {
        let mut h = History::new(4);
        h.set_newest(3);
        put(&mut h, 0, 1, 1);
        put(&mut h, 0, 3, 3);
        // The ring is ticks 3 to 6: tick 1's arena is still filled, but tick 1 left the ring.
        h.set_newest(6);
        assert_eq!(byte(&h, 0, 1), None);
        assert_eq!(byte(&h, 0, 3), Some(3));
        assert_eq!(h.len(net(0)), 1);
        // Past the ring, 3 is still entity 0's newest.
        h.set_newest(20);
        assert_eq!(byte(&h, 0, 3), Some(3));
        assert_eq!(byte(&h, 0, 1), None);
        // A late state older than the newest and outside the ring is not taken.
        put(&mut h, 0, 2, 2);
        assert_eq!(byte(&h, 0, 2), None);
        assert_eq!(h.newest_tick(net(0)), Some(3));
    }

    /// `remove` leaves the entity in its arena's owners; a reinsert at the same tick adds it
    /// again. The reclaim skips the stale entry and keeps the new state's bytes.
    #[test]
    fn a_stale_owner_entry_after_remove_and_reinsert_is_skipped() {
        let mut h = History::new(4);
        h.set_newest(1);
        put(&mut h, 0, 1, 1);
        put(&mut h, 1, 1, 7);
        assert_eq!(h.remove(net(0)), Some(1));
        assert!(!h.contains(net(0)));
        put(&mut h, 0, 1, 2);
        // Removed and given a state at another tick: its old arena entry is stale too.
        assert_eq!(h.remove(net(1)), Some(1));
        h.set_newest(2);
        put(&mut h, 1, 2, 8);
        // Tick 5 reclaims tick 1's arena, which lists entity 0 twice and entity 1 once.
        h.set_newest(5);
        put(&mut h, 2, 5, 5);
        assert_eq!(byte(&h, 0, 1), Some(2), "the reinserted state, kept");
        assert_eq!(h.len(net(0)), 1);
        assert_eq!(byte(&h, 1, 2), Some(8));
        assert_eq!(byte(&h, 1, 1), None);
        assert_eq!(h.len(net(1)), 1);
    }

    /// An index starts small, grows to what the entity holds at once, and stops at the ring
    /// and one newer state (REPL-23 review S2).
    #[test]
    fn an_index_grows_with_its_states_and_stops_at_the_ring() {
        let ring = 128u16;
        let mut h = History::new(ring);
        h.set_newest(0);
        put(&mut h, 0, 0, 0);
        put(&mut h, 1, 0, 0);
        let cap = |h: &History, i| h.entities[&net(i)].capacity();
        assert_eq!(cap(&h, 0), INDEX_START);
        for tick in 1..1000u64 {
            h.set_newest(tick);
            put(&mut h, 0, tick, tick as u8);
        }
        assert_eq!(h.len(net(0)), usize::from(ring));
        let full = cap(&h, 0);
        assert!(
            (usize::from(ring)..=usize::from(ring) + 2).contains(&full),
            "{full} entries"
        );
        assert_eq!(
            cap(&h, 1),
            INDEX_START,
            "a quiet entity keeps its small index"
        );
    }
}
