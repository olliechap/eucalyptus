//! Dense per-client records and the server's tables by index (REPL-21): every lookup on the
//! snapshot path is an array read or an open-addressed hash slot, never a tree search.
//!
//! - [`Table`]: a value per NetEntity, by index, with the generation checked on every lookup.
//! - [`ByEntity`]: an entity's NetEntity, by ECS entity index.
//! - [`Views`]: one client's records, 16 bytes of hot fields each in a compact list, found from
//!   a NetEntity through an open-addressed index → slot table sized to the client's entities.
//!   What the hot record does not hold (the `events` bookkeeping) sits in a cold side table.

use std::collections::BTreeMap;

use euc_ecs::Entity;

use crate::{ComponentNetId, NetEntity};

/// An encoding the client was last sent on `events`; `None` when it went as absent.
pub(crate) type Reliable = BTreeMap<ComponentNetId, Option<crate::wire::Enc>>;

/// A value per NetEntity, by index. One NetEntity per index at a time.
#[derive(Debug)]
pub(crate) struct Table<T> {
    slots: Vec<Option<(NetEntity, T)>>,
    len: usize,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            len: 0,
        }
    }
}

impl<T> Table<T> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn get(&self, net: &NetEntity) -> Option<&T> {
        match self.slots.get(net.index() as usize)? {
            Some((n, v)) if n == net => Some(v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, net: &NetEntity) -> Option<&mut T> {
        match self.slots.get_mut(net.index() as usize)? {
            Some((n, v)) if n == net => Some(v),
            _ => None,
        }
    }

    /// Puts `value` at `net`'s index, replacing whatever was there.
    pub fn insert(&mut self, net: NetEntity, value: T) {
        let index = net.index() as usize;
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        if self.slots[index].replace((net, value)).is_none() {
            self.len += 1;
        }
    }

    pub fn remove(&mut self, net: &NetEntity) -> Option<T> {
        let slot = self.slots.get_mut(net.index() as usize)?;
        if slot.as_ref().is_some_and(|(n, _)| n == net) {
            self.len -= 1;
            return slot.take().map(|(_, v)| v);
        }
        None
    }

    /// In index order.
    pub fn iter(&self) -> impl Iterator<Item = (&NetEntity, &T)> + '_ {
        self.slots
            .iter()
            .filter_map(|s| s.as_ref().map(|(n, v)| (n, v)))
    }

    /// In index order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&NetEntity, &mut T)> + '_ {
        self.slots
            .iter_mut()
            .filter_map(|s| s.as_mut().map(|(n, v)| (&*n, v)))
    }

    /// In index order.
    pub fn keys(&self) -> impl Iterator<Item = &NetEntity> + '_ {
        self.iter().map(|(n, _)| n)
    }
}

/// An entity's NetEntity, by ECS entity index, with the entity's generation checked.
#[derive(Debug, Default)]
pub(crate) struct ByEntity {
    slots: Vec<Option<(Entity, NetEntity)>>,
}

impl ByEntity {
    pub fn get(&self, entity: Entity) -> Option<NetEntity> {
        match self.slots.get(entity.index() as usize)? {
            Some((e, n)) if *e == entity => Some(*n),
            _ => None,
        }
    }

    pub fn contains(&self, entity: Entity) -> bool {
        self.get(entity).is_some()
    }

    pub fn insert(&mut self, entity: Entity, net: NetEntity) {
        let index = entity.index() as usize;
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        self.slots[index] = Some((entity, net));
    }

    pub fn remove(&mut self, entity: Entity) {
        if let Some(slot) = self.slots.get_mut(entity.index() as usize)
            && slot.is_some_and(|(e, _)| e == entity)
        {
            *slot = None;
        }
    }
}

/// A client's condition inputs for an entity, recorded with a baseline: whether it owns the
/// entity (REPL-04) and whether both have the same [`crate::NetTeam`] (REPL-06), as bits.
pub(crate) type Facts = u8;
/// [`Facts`]: the client owns the entity.
pub(crate) const OWNS: Facts = 1;
/// [`Facts`]: the client and the entity have the same team (`None` never matches).
pub(crate) const SAME_TEAM: Facts = 1 << 1;
/// Every value [`Facts`] can take, for per-facts caches.
pub(crate) const FACTS_VALUES: usize = 4;

/// A tick a client holds, or will hold, an entity's state at, with the facts it was filtered by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Base {
    pub tick: u64,
    pub facts: Facts,
}

const ACKED: u32 = 1;
/// The acked base's facts, two bits.
const ACKED_FACTS: u32 = 0b11 << 1;
const COVERED: u32 = 1 << 3;
/// The covered base's facts, two bits.
const COVERED_FACTS: u32 = 0b11 << 4;
/// How far the covered bits sit above the acked ones.
const COVERED_SHIFT: u32 = 3;
const PENDING: u32 = 1 << 6;
const OVERSIZE: u32 = 1 << 7;
const SNAPSHOT_KNOWN: u32 = 1 << 8;
const RESENT: u32 = 1 << 9;
const UNSETTLED: u32 = 1 << 10;
/// The cold slot, plus 1, sits above the flags; 0 is none.
const COLD_SHIFT: u32 = 11;
const FLAGS: u32 = (1 << COLD_SHIFT) - 1;

/// One spawned entity's hot fields in a client's view. A tick is held as its low 32 bits and
/// read back as the newest tick at or before `now` with those bits, so it is exact while it is
/// within 2^32 ticks of the newest tick sent; [`Views::raise_older`] keeps it there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hot {
    net: NetEntity,
    acked: u32,
    covered: u32,
    flags: u32,
}

/// How far the send tick moves between [`Views::raise_older`] sweeps, and how old a raised tick
/// is: stored ticks then stay within 2^31 of the newest tick sent.
pub(crate) const SWEEP_TICKS: u64 = 1 << 30;

fn widen(now: u64, lo: u32) -> u64 {
    now - u64::from((now as u32).wrapping_sub(lo))
}

impl Hot {
    pub fn net(&self) -> NetEntity {
        self.net
    }

    fn base(&self, now: u64, lo: u32, present: u32, facts: u32) -> Option<Base> {
        (self.flags & present != 0).then(|| Base {
            tick: widen(now, lo),
            facts: ((self.flags & facts) >> facts.trailing_zeros()) as Facts,
        })
    }

    fn set_base(&mut self, base: Option<Base>, present: u32, facts: u32) -> u32 {
        self.flags &= !(present | facts);
        match base {
            Some(b) => {
                self.flags |= present | ((u32::from(b.facts) << facts.trailing_zeros()) & facts);
                b.tick as u32
            }
            None => 0,
        }
    }

    /// The newest state the client acknowledged.
    pub fn acked(&self, now: u64) -> Option<Base> {
        self.base(now, self.acked, ACKED, ACKED_FACTS)
    }

    pub fn set_acked(&mut self, base: Option<Base>) {
        self.acked = self.set_base(base, ACKED, ACKED_FACTS);
    }

    /// The newest state sent and not lost: the client has it, or will.
    pub fn covered(&self, now: u64) -> Option<Base> {
        self.base(now, self.covered, COVERED, COVERED_FACTS)
    }

    pub fn set_covered(&mut self, base: Option<Base>) {
        self.covered = self.set_base(base, COVERED, COVERED_FACTS);
    }

    /// `covered == acked`.
    pub fn covered_is_acked(&self) -> bool {
        let a = self.flags & (ACKED | ACKED_FACTS);
        let c = (self.flags & (COVERED | COVERED_FACTS)) >> COVERED_SHIFT;
        a == c && (a & ACKED == 0 || self.acked == self.covered)
    }

    /// `covered = acked`.
    pub fn cover_acked(&mut self) {
        self.flags = (self.flags & !(COVERED | COVERED_FACTS))
            | ((self.flags & (ACKED | ACKED_FACTS)) << COVERED_SHIFT);
        self.covered = self.acked;
    }

    fn flag(&self, f: u32) -> bool {
        self.flags & f != 0
    }

    fn set_flag(&mut self, f: u32, on: bool) {
        if on {
            self.flags |= f;
        } else {
            self.flags &= !f;
        }
    }

    /// Waiting in the view's queue.
    pub fn pending(&self) -> bool {
        self.flag(PENDING)
    }

    pub fn set_pending(&mut self, on: bool) {
        self.set_flag(PENDING, on);
    }

    /// Its full snapshot state does not fit one message, so it goes as `EventState`s.
    pub fn oversize(&self) -> bool {
        self.flag(OVERSIZE)
    }

    pub fn set_oversize(&mut self, on: bool) {
        self.set_flag(OVERSIZE, on);
    }

    /// The cold `reliable` covers every snapshot component (a missing entry is absent). False
    /// once a snapshot listing the entity is accepted.
    pub fn snapshot_known(&self) -> bool {
        self.flag(SNAPSHOT_KNOWN)
    }

    pub fn set_snapshot_known(&mut self, on: bool) {
        self.set_flag(SNAPSHOT_KNOWN, on);
    }

    /// An owned entity resent last tick, during the send that looks at it.
    pub fn resent(&self) -> bool {
        self.flag(RESENT)
    }

    pub fn set_resent(&mut self, on: bool) {
        self.set_flag(RESENT, on);
    }

    /// A state newer than `acked` may have reached the client, or may yet: one sent to it as
    /// the owner (`covered` stays at `acked` for those), or one transport reported lost, which
    /// is a guess a late datagram can prove wrong. While it is set, a state equal to the acked
    /// one still has to be sent, or the client can keep the other for good (REPL-32). A send to
    /// a client that does not own the entity clears it: that state is then the newest sent, and
    /// its ack or its loss settles the rest.
    pub fn unsettled(&self) -> bool {
        self.flag(UNSETTLED)
    }

    pub fn set_unsettled(&mut self, on: bool) {
        self.set_flag(UNSETTLED, on);
    }

    fn cold(&self) -> Option<usize> {
        (self.flags >> COLD_SHIFT)
            .checked_sub(1)
            .map(|c| c as usize)
    }

    fn set_cold(&mut self, cold: Option<usize>) {
        let c = cold.map_or(0, |c| c as u32 + 1);
        self.flags = (self.flags & FLAGS) | (c << COLD_SHIFT);
    }
}

const EMPTY: u32 = 0;
/// The index's maximum load, 3/4: a miss reads about 8.5 buckets (about 32 at 7/8), and misses
/// are common once interest management walks the server table (REPL-06).
pub(crate) const LOAD_NUM: usize = 3;
pub(crate) const LOAD_DEN: usize = 4;
/// Cold slots fit the 21 bits above the flags.
const MAX_COLD: usize = (1 << (32 - COLD_SHIFT)) - 2;

/// One client's spawned entities: hot records in a compact list, an open-addressed index from
/// NetEntity index to slot (linear probing, at most [`LOAD_NUM`]/[`LOAD_DEN`] full), and the cold
/// side table.
#[derive(Debug, Default)]
pub(crate) struct Views {
    hot: Vec<Hot>,
    /// Slot + 1 per bucket; [`EMPTY`] is free.
    index: Vec<u32>,
    cold: Vec<Reliable>,
    free_cold: Vec<u32>,
    /// One bit per slot: a candidate of the send being built (REPL-07), so the candidate list
    /// dedups without a sort. Every bit set during a send is cleared before it ends.
    marks: Vec<u64>,
    /// Per slot, beside `hot`: the relevant weight (0: not relevant) in the low byte, and the
    /// low byte of the relevancy epoch it was read at in the high one (0: never). REPL-07
    /// review, R4 and appendix option A.
    weights: Vec<u16>,
}

fn bucket(net: NetEntity, buckets: usize) -> usize {
    let h = net.index().wrapping_mul(0x9E37_79B9);
    ((u64::from(h) * buckets as u64) >> 32) as usize
}

impl Views {
    pub fn len(&self) -> usize {
        self.hot.len()
    }

    /// The bucket holding `net`'s slot, or `Err` with the empty bucket where it would go.
    fn find(&self, net: NetEntity) -> Result<usize, usize> {
        let n = self.index.len();
        if n == 0 {
            return Err(0);
        }
        let mut b = bucket(net, n);
        loop {
            match self.index[b] {
                EMPTY => return Err(b),
                s if self.hot[(s - 1) as usize].net.index() == net.index() => return Ok(b),
                _ => b = if b + 1 == n { 0 } else { b + 1 },
            }
        }
    }

    /// `net`'s slot; its generation is checked.
    pub fn slot(&self, net: NetEntity) -> Option<usize> {
        let b = self.find(net).ok()?;
        let s = (self.index[b] - 1) as usize;
        (self.hot[s].net == net).then_some(s)
    }

    pub fn contains(&self, net: NetEntity) -> bool {
        self.slot(net).is_some()
    }

    pub fn get(&self, net: NetEntity) -> Option<&Hot> {
        self.slot(net).map(|s| &self.hot[s])
    }

    pub fn get_mut(&mut self, net: NetEntity) -> Option<&mut Hot> {
        self.slot(net).map(|s| &mut self.hot[s])
    }

    /// Marks `slot`; `false` when it already was.
    pub fn mark(&mut self, slot: usize) -> bool {
        let (w, b) = (slot / 64, 1u64 << (slot % 64));
        if self.marks.len() <= w {
            self.marks
                .resize(self.hot.capacity().div_ceil(64).max(w + 1), 0);
        }
        let was = self.marks[w] & b != 0;
        self.marks[w] |= b;
        !was
    }

    /// Whether `slot` is marked.
    pub fn is_marked(&self, slot: usize) -> bool {
        self.marks
            .get(slot / 64)
            .is_some_and(|w| w & (1 << (slot % 64)) != 0)
    }

    pub fn unmark(&mut self, slot: usize) {
        if let Some(w) = self.marks.get_mut(slot / 64) {
            *w &= !(1u64 << (slot % 64));
        }
    }

    pub fn hot_mut(&mut self, slot: usize) -> &mut Hot {
        &mut self.hot[slot]
    }

    /// The hot records, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = &Hot> + '_ {
        self.hot.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Hot> + '_ {
        self.hot.iter_mut()
    }

    /// Raises every `acked` and `covered` older than `floor` to `floor`, reading them against
    /// `prev`, which is at or after each and within 2^32 ticks of it. Keeps a stored tick from
    /// aliasing: the server calls it whenever the send tick moves [`SWEEP_TICKS`] past the last
    /// call. Raising, not clearing, keeps an idle entity covered, and keeps the raised tick far
    /// outside the ring, so it is never a delta's baseline.
    pub fn raise_older(&mut self, prev: u64, floor: u64) {
        for h in &mut self.hot {
            if let Some(a) = h.acked(prev)
                && a.tick < floor
            {
                h.set_acked(Some(Base { tick: floor, ..a }));
            }
            if let Some(c) = h.covered(prev)
                && c.tick < floor
            {
                h.set_covered(Some(Base { tick: floor, ..c }));
            }
        }
    }

    /// Every NetEntity held, in NetEntity (`Ord`) order, into `out`.
    pub fn sorted_into(&self, out: &mut Vec<NetEntity>) {
        out.extend(self.hot.iter().map(|h| h.net));
        out.sort_unstable();
    }

    /// Room for `more` entities without growing the index.
    pub fn reserve(&mut self, more: usize) {
        let want = self.hot.len() + more;
        self.hot.reserve(more);
        if want * LOAD_DEN > self.index.len() * LOAD_NUM {
            self.rebuild((want * LOAD_DEN).div_ceil(LOAD_NUM).max(16));
        }
    }

    fn rebuild(&mut self, buckets: usize) {
        self.index.clear();
        self.index.resize(buckets, EMPTY);
        for (s, h) in self.hot.iter().enumerate() {
            let Err(b) = self.find(h.net) else {
                unreachable!("one record per index");
            };
            self.index[b] = s as u32 + 1;
        }
    }

    /// Adds `net` with no baselines and the given `pending` and `snapshot_known`, replacing any
    /// record at its index. Returns its slot.
    pub fn insert(&mut self, net: NetEntity, reliable: Reliable, snapshot_known: bool) -> usize {
        if let Some(old) = self
            .find(net)
            .ok()
            .map(|b| self.hot[(self.index[b] - 1) as usize].net)
        {
            self.remove(old);
        }
        if (self.hot.len() + 1) * LOAD_DEN > self.index.len() * LOAD_NUM {
            let grown = (self.index.len() + self.index.len() / 2).max(16);
            self.rebuild(grown.max((self.hot.len() + 1) * LOAD_DEN / LOAD_NUM + 1));
        }
        let s = self.hot.len();
        let mut hot = Hot {
            net,
            acked: 0,
            covered: 0,
            flags: 0,
        };
        hot.set_snapshot_known(snapshot_known);
        self.hot.push(hot);
        self.weights.push(0);
        let Err(b) = self.find(net) else {
            unreachable!("removed above");
        };
        self.index[b] = s as u32 + 1;
        if !reliable.is_empty() {
            *self.reliable_mut(s) = reliable;
        }
        s
    }

    /// Drops `net`'s record; `false` when it is not held.
    pub fn remove(&mut self, net: NetEntity) -> bool {
        let Ok(b) = self.find(net) else {
            return false;
        };
        let s = (self.index[b] - 1) as usize;
        if self.hot[s].net != net {
            return false;
        }
        if let Some(c) = self.hot[s].cold() {
            self.cold[c].clear();
            self.free_cold.push(c as u32);
        }
        // Backward-shift deletion keeps every probe run unbroken.
        let n = self.index.len();
        let mut hole = b;
        let mut next = if hole + 1 == n { 0 } else { hole + 1 };
        while self.index[next] != EMPTY {
            let home = bucket(self.hot[(self.index[next] - 1) as usize].net, n);
            // `next` may move into `hole` when its home is not cyclically in (hole, next].
            let between = if hole <= next {
                hole < home && home <= next
            } else {
                hole < home || home <= next
            };
            if !between {
                self.index[hole] = self.index[next];
                hole = next;
            }
            next = if next + 1 == n { 0 } else { next + 1 };
        }
        self.index[hole] = EMPTY;
        // The last record takes the freed slot.
        let last = self.hot.len() - 1;
        if s != last {
            let moved = self.hot[last].net;
            let Ok(mb) = self.find(moved) else {
                unreachable!("every record is indexed");
            };
            self.index[mb] = s as u32 + 1;
        }
        self.hot.swap_remove(s);
        self.weights.swap_remove(s);
        true
    }

    /// The weight cached in `slot` at relevancy epoch `stamp` (never 0), if it was.
    pub fn cached_weight(&self, slot: usize, stamp: u8) -> Option<u8> {
        let v = self.weights[slot];
        ((v >> 8) as u8 == stamp).then_some(v as u8)
    }

    pub fn cache_weight(&mut self, slot: usize, stamp: u8, weight: u8) {
        self.weights[slot] = u16::from(stamp) << 8 | u16::from(weight);
    }

    /// Forgets every cached weight: the epoch's low byte is about to repeat.
    pub fn clear_weights(&mut self) {
        self.weights.fill(0);
    }

    /// The slot's `events` bookkeeping, when it has any.
    pub fn reliable(&self, slot: usize) -> Option<&Reliable> {
        self.hot[slot].cold().map(|c| &self.cold[c])
    }

    /// The slot's `events` bookkeeping, created empty when it has none.
    pub fn reliable_mut(&mut self, slot: usize) -> &mut Reliable {
        let c = match self.hot[slot].cold() {
            Some(c) => c,
            None => {
                let c = match self.free_cold.pop() {
                    Some(c) => c as usize,
                    None => {
                        debug_assert!(self.cold.len() < MAX_COLD);
                        self.cold.push(Reliable::new());
                        self.cold.len() - 1
                    }
                };
                self.hot[slot].set_cold(Some(c));
                c
            }
        };
        &mut self.cold[c]
    }

    /// Frees the slot's cold entry once it holds nothing.
    pub fn release_empty(&mut self, slot: usize) {
        if let Some(c) = self.hot[slot].cold()
            && self.cold[c].is_empty()
        {
            self.hot[slot].set_cold(None);
            self.free_cold.push(c as u32);
        }
    }

    #[cfg(test)]
    /// Capacity in bytes of the hot records, the index and the cold side table's slots (not
    /// what a cold map holds).
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        self.hot.capacity() * size_of::<Hot>()
            + self.index.capacity() * size_of::<u32>()
            + self.cold.capacity() * size_of::<Reliable>()
            + self.free_cold.capacity() * size_of::<u32>()
            + self.marks.capacity() * size_of::<u64>()
            + self.weights.capacity() * size_of::<u16>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(index: u32, generation: u16) -> NetEntity {
        NetEntity::new(index, generation).unwrap()
    }

    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }
    }

    #[test]
    fn a_hot_record_is_16_bytes() {
        assert_eq!(std::mem::size_of::<Hot>(), 16);
    }

    #[test]
    fn ticks_read_back_exactly_near_now() {
        let mut h = Hot {
            net: net(1, 0),
            acked: 0,
            covered: 0,
            flags: 0,
        };
        for (tick, now) in [
            (0u64, 0u64),
            (5, 9),
            (u64::from(u32::MAX), u64::from(u32::MAX) + 3),
            (1 << 40, (1 << 40) + 128),
        ] {
            for facts in 0..FACTS_VALUES as Facts {
                let b = Some(Base { tick, facts });
                h.set_acked(b);
                h.set_covered(None);
                assert_eq!(h.acked(now), b);
                assert_eq!(h.covered(now), None);
                assert!(!h.covered_is_acked());
                h.cover_acked();
                assert_eq!(h.covered(now), b);
                assert!(h.covered_is_acked());
                h.set_covered(Some(Base {
                    tick: tick + 1,
                    facts,
                }));
                assert!(!h.covered_is_acked());
            }
        }
        h.set_acked(None);
        h.set_covered(None);
        assert!(h.covered_is_acked());
    }

    #[test]
    fn flags_and_cold_do_not_touch_each_other() {
        let mut v = Views::default();
        let s = v.insert(net(3, 1), Reliable::new(), true);
        let h = v.hot_mut(s);
        h.set_pending(true);
        h.set_oversize(true);
        h.set_acked(Some(Base {
            tick: 7,
            facts: OWNS | SAME_TEAM,
        }));
        v.reliable_mut(s).insert(ComponentNetId::new(2), None);
        let h = v.get(net(3, 1)).unwrap();
        assert!(h.pending() && h.oversize() && h.snapshot_known() && !h.resent());
        assert_eq!(
            h.acked(10),
            Some(Base {
                tick: 7,
                facts: OWNS | SAME_TEAM
            })
        );
        assert_eq!(v.reliable(s).unwrap().len(), 1);
        v.reliable_mut(s).clear();
        v.release_empty(s);
        assert!(v.reliable(s).is_none());
        assert!(v.get(net(3, 1)).unwrap().pending());
    }

    /// Random inserts and removes against a `BTreeMap`, with reused indices.
    #[test]
    fn views_match_a_map() {
        let mut rng = Lcg(7);
        let mut v = Views::default();
        let mut model: BTreeMap<u32, NetEntity> = BTreeMap::new();
        for step in 0..40_000u64 {
            let index = rng.below(3_000) as u32;
            let generation = rng.below(4) as u16;
            let n = net(index, generation);
            match rng.below(3) {
                0 | 1 => {
                    let mut r = Reliable::new();
                    if step % 5 == 0 {
                        r.insert(ComponentNetId::new(1), None);
                    }
                    let s = v.insert(n, r, step % 2 == 0);
                    v.hot_mut(s).set_acked(Some(Base {
                        tick: step,
                        facts: 0,
                    }));
                    model.insert(index, n);
                }
                _ => {
                    let held = model.get(&index) == Some(&n);
                    assert_eq!(v.remove(n), held);
                    if held {
                        model.remove(&index);
                    }
                }
            }
            if step % 997 == 0 {
                assert_eq!(v.len(), model.len());
                for (&i, &m) in &model {
                    assert!(v.contains(m));
                    let other = net(i, (m.generation() + 1) % 4);
                    assert!(!v.contains(other));
                }
                let mut held = Vec::new();
                v.sorted_into(&mut held);
                let mut want: Vec<NetEntity> = model.values().copied().collect();
                want.sort_unstable();
                assert_eq!(held, want);
            }
        }
    }

    #[test]
    fn a_reused_index_replaces_the_old_record() {
        let mut v = Views::default();
        let s = v.insert(net(9, 0), Reliable::new(), false);
        v.hot_mut(s).set_acked(Some(Base { tick: 4, facts: 0 }));
        v.insert(net(9, 1), Reliable::new(), false);
        assert!(!v.contains(net(9, 0)));
        assert_eq!(v.get(net(9, 1)).unwrap().acked(10), None);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn table_and_by_entity_check_generations() {
        let mut t: Table<u8> = Table::default();
        t.insert(net(4, 0), 1);
        assert_eq!(t.get(&net(4, 1)), None);
        assert_eq!(t.remove(&net(4, 1)), None);
        t.insert(net(2, 3), 2);
        assert_eq!(
            t.keys().copied().collect::<Vec<_>>(),
            [net(2, 3), net(4, 0)]
        );
        assert_eq!(t.remove(&net(4, 0)), Some(1));
        assert_eq!(t.len(), 1);

        let entity =
            |index: u64, generation: u64| Entity::from_bits(generation << 32 | index).unwrap();
        let mut m = ByEntity::default();
        m.insert(entity(5, 2), net(1, 0));
        assert_eq!(m.get(entity(5, 1)), None);
        assert!(!m.contains(entity(5, 3)));
        m.remove(entity(5, 1));
        assert_eq!(m.get(entity(5, 2)), Some(net(1, 0)));
        m.remove(entity(5, 2));
        assert_eq!(m.get(entity(5, 2)), None);
    }

    /// 150 clients each holding 8,000 of 60,000 indices: the hot records are 16 bytes each,
    /// the lookup table adds at most 4/3 × 4 bytes per entity after a reserve (3/4 load), and
    /// REPL-07 adds a 2-byte cached weight and a candidate mark bit.
    #[test]
    fn client_records_memory_at_p6_shape() {
        let mut rng = Lcg(150);
        let mut total = 0usize;
        let mut entities = 0usize;
        for _ in 0..150 {
            let mut v = Views::default();
            v.reserve(8_000);
            let mut picked = vec![false; 60_000];
            let mut n = 0;
            while n < 8_000 {
                let i = rng.below(60_000) as usize;
                if !picked[i] {
                    picked[i] = true;
                    v.insert(net(i as u32, 0), Reliable::new(), false);
                    n += 1;
                }
            }
            total += v.memory_bytes();
            entities += v.len();
        }
        let per = total as f64 / entities as f64;
        println!(
            "client records at P6 shape: {:.1} MB, {per:.2} bytes per entity",
            total as f64 / 1e6
        );
        assert!(
            per <= 16.0 + 4.0 * (4.0 / 3.0) + 2.0 + 1.0 / 8.0 + 0.01,
            "{per} bytes per entity"
        );
    }
}
