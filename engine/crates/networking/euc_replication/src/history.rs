//! The state history (REPL-04): each replicated entity's recent encoded states, kept once for
//! every client, so the server can encode a delta against whichever tick a client acknowledged.
//!
//! Per entity it keeps:
//! - a floor: every component's encoding as of the oldest tick the ring still covers, in a
//!   per-entity buffer with one fixed slot per component the entity has had;
//! - per-component change records, newest first through a `prev` link, whose payloads sit in
//!   per-tick arenas. A removal is a record without payload.
//!
//! The arenas are a ring of `ring_ticks` buckets. When a tick leaves the ring its bucket's records
//! are folded into the floors and the bucket is reused for the new tick. A folded record that is
//! still its component's head clears the head, so no link outlives its bucket. `reserve` sizes a
//! bucket exactly before a tick's records. A bucket is kept while its capacity is at most twice
//! the ring's peak use, so steady and periodic loads reuse their arenas, and a one-off burst (a
//! spawn wave, a resync) is freed once nothing in the ring comes near it. The latest encoding is
//! the newest record, or the floor when it has none in the ring.
//!
//! A component's first set on an entity grows the entity's two buffers exactly (a spawn wave
//! allocates twice per component per entity; sizing both on the entity's first set is left for
//! REPL-12). Encodings over 65,535 bytes, and floors that would pass it, are refused and counted
//! ([`StateHistory::refused`]).
//!
//! `state_at(e, b)` is exact for every `b` with `newest − ring_ticks < b ≤ newest`, and `None` for
//! an older or newer `b`, or a tick before the entity was spawned. Event-stream components are
//! kept in the floor only, as their latest value: they have no records and `state_at` leaves them
//! out.

use crate::{ComponentNetId, NetEntity};

/// `bits` of an absent component, in a floor or a removal record.
const ABSENT: u32 = u32::MAX;
/// `index` of a link to nothing.
const NO_RECORD: u32 = u32::MAX;

/// A record's place: its tick's low 32 bits, which tells a live bucket from a reused one, and its
/// index in that bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Link {
    tick: u32,
    index: u32,
}

impl Link {
    const NONE: Link = Link {
        tick: 0,
        index: NO_RECORD,
    };
}

/// One component change at one tick.
#[derive(Clone, Copy, Debug)]
struct Record {
    net: NetEntity,
    id: u16,
    /// Into the bucket's bytes; unused for a removal.
    offset: u32,
    /// `ABSENT` for a removal.
    bits: u32,
    /// The previous record of the same entity and component.
    prev: Link,
}

#[derive(Debug, Default)]
struct Bucket {
    /// `None` while unused.
    tick: Option<u64>,
    records: Vec<Record>,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct CompHist {
    id: u16,
    /// Into the entity's floor buffer.
    slot: u16,
    /// The floor's bits, `ABSENT` when the component was absent at the floor.
    floor_bits: u32,
    /// The newest record; stale once its bucket is reused.
    head: Link,
    /// [`value_hash`] of the newest encoding (REPL-39): `set` compares it first and reads the
    /// encoding itself only when it matches, so a changed value costs no walk to its record.
    hash: u64,
}

#[derive(Debug)]
struct EntityHist {
    net: NetEntity,
    /// The tick of the spawn; `state_at` is `None` before it, and records before it belong to an
    /// earlier entity at the index.
    born: u64,
    /// The newest tick a snapshot-stream component changed.
    changed: u64,
    /// In id order.
    comps: Vec<CompHist>,
    floor: Vec<u8>,
}

/// One entity's state at a tick, filled by [`StateHistory::state_at`] and reused.
#[derive(Debug, Default)]
pub(crate) struct StateBuf {
    /// `(id, bits, offset into bytes)`, in id order.
    comps: Vec<(ComponentNetId, u32, usize)>,
    bytes: Vec<u8>,
    /// Whether the `owner_exact` components hold their exact encodings (REPL-25), as the
    /// entity's owner gets them.
    pub exact: bool,
}

impl StateBuf {
    pub fn clear(&mut self) {
        self.comps.clear();
        self.bytes.clear();
        self.exact = false;
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.comps.is_empty()
    }

    pub fn len(&self) -> usize {
        self.comps.len()
    }

    /// `(id, bits, bytes)` in id order.
    pub fn iter(&self) -> impl Iterator<Item = (ComponentNetId, u32, &[u8])> + '_ {
        self.comps.iter().map(|&(id, bits, at)| {
            let len = (bits as usize).div_ceil(8);
            (id, bits, &self.bytes[at..at + len])
        })
    }

    /// The component's encoding, when the state holds it.
    #[allow(dead_code)]
    pub fn get(&self, id: ComponentNetId) -> Option<(u32, &[u8])> {
        let i = self.comps.binary_search_by_key(&id, |c| c.0).ok()?;
        let (_, bits, at) = self.comps[i];
        Some((bits, &self.bytes[at..at + (bits as usize).div_ceil(8)]))
    }

    pub fn push(&mut self, id: ComponentNetId, bits: u32, bytes: &[u8]) {
        let at = self.bytes.len();
        self.bytes
            .extend_from_slice(&bytes[..(bits as usize).div_ceil(8)]);
        self.comps.push((id, bits, at));
    }
}

/// See the module doc.
#[derive(Debug)]
pub(crate) struct StateHistory {
    ring: u64,
    buckets: Vec<Bucket>,
    /// The tick `begin_tick` last started; `None` before the first.
    newest: Option<u64>,
    /// Every tick up to this one has been folded.
    folded_to: Option<u64>,
    /// By `NetEntity::index`.
    entities: Vec<Option<EntityHist>>,
    /// By `ComponentNetId::index`: the most bytes an encoding takes (`None` past a `u16`, which
    /// the history refuses), and whether the component is on the snapshot stream.
    comps: Vec<(Option<u16>, bool)>,
    /// Sets refused because a component's encoding, or the entity's floor, would pass 65,535
    /// bytes.
    refused: u64,
    /// `reserve` calls that had to grow an arena.
    #[cfg(test)]
    grows: u64,
}

impl StateHistory {
    /// `comps[i]` is component `i`'s `max_bits` and whether it is on the snapshot stream.
    pub fn new(comps: impl IntoIterator<Item = (u32, bool)>, ring_ticks: u16) -> Self {
        let ring = u64::from(ring_ticks.max(1));
        StateHistory {
            ring,
            buckets: (0..ring).map(|_| Bucket::default()).collect(),
            newest: None,
            folded_to: None,
            entities: Vec::new(),
            comps: comps
                .into_iter()
                .map(|(bits, snapshot)| (u16::try_from((bits as usize).div_ceil(8)).ok(), snapshot))
                .collect(),
            refused: 0,
            #[cfg(test)]
            grows: 0,
        }
    }

    /// Starts `tick`, which must be newer than the last. Folds every tick that leaves the ring.
    pub fn begin_tick(&mut self, tick: u64) {
        if let Some(newest) = self.newest {
            debug_assert!(tick > newest, "history ticks increase");
            if tick <= newest {
                return;
            }
        }
        if let Some(last) = tick.checked_sub(self.ring) {
            let first = match (self.folded_to, self.newest) {
                (Some(f), Some(n)) => (f + 1).max((n + 1).saturating_sub(self.ring)),
                (None, Some(n)) => (n + 1).saturating_sub(self.ring),
                _ => last + 1,
            };
            let end = self.newest.map_or(last, |n| last.min(n));
            let mut k = first;
            while k <= end {
                self.fold(k);
                k += 1;
            }
            self.folded_to = Some(last);
        }
        let slot = (tick % self.ring) as usize;
        let bucket = &mut self.buckets[slot];
        debug_assert!(bucket.tick.is_none_or(|t| t + self.ring <= tick));
        bucket.tick = Some(tick);
        bucket.records.clear();
        bucket.bytes.clear();
        self.newest = Some(tick);
    }

    /// Room for `records` changes with `bytes` of payload in this tick, sized exactly.
    pub fn reserve(&mut self, records: usize, bytes: usize) {
        let Some(tick) = self.newest else {
            return;
        };
        let bucket = &mut self.buckets[(tick % self.ring) as usize];
        let mut grew = false;
        if bucket.records.capacity() - bucket.records.len() < records {
            bucket.records.reserve_exact(records);
            grew = true;
        }
        if bucket.bytes.capacity() - bucket.bytes.len() < bytes {
            bucket.bytes.reserve_exact(bytes);
            grew = true;
        }
        #[cfg(test)]
        {
            self.grows += u64::from(grew);
        }
        let _ = grew;
    }

    /// Starts an entity at the current tick, replacing any earlier one at its index.
    pub fn spawn(&mut self, net: NetEntity) {
        let born = self.newest.unwrap_or(0);
        let index = net.index() as usize;
        if self.entities.len() <= index {
            self.entities.resize_with(index + 1, || None);
        }
        self.entities[index] = Some(EntityHist {
            net,
            born,
            changed: born,
            comps: Vec::new(),
            floor: Vec::new(),
        });
    }

    pub fn despawn(&mut self, net: NetEntity) {
        if let Some(slot) = self.entities.get_mut(net.index() as usize)
            && slot.as_ref().is_some_and(|e| e.net == net)
        {
            *slot = None;
        }
    }

    /// The newest tick one of the entity's snapshot-stream components changed, or its spawn.
    pub fn changed_tick(&self, net: NetEntity) -> Option<u64> {
        self.entity(net).map(|e| e.changed)
    }

    /// Sets a component's encoding at the current tick (`None` removes it). Returns whether it
    /// changed: an equal encoding records nothing. Needs `begin_tick` and `spawn` first.
    ///
    /// Refuses, and counts in [`Self::refused`], a component whose encoding can pass 65,535
    /// bytes, and one that would take the entity's floor past 65,535 bytes.
    pub fn set(&mut self, net: NetEntity, id: ComponentNetId, value: Option<(u32, &[u8])>) -> bool {
        let Some(&(max_bytes, snapshot)) = self.comps.get(usize::from(id.index())) else {
            return false;
        };
        let Some(max_bytes) = max_bytes else {
            self.refused += 1;
            return false;
        };
        let Some(tick) = self.newest else {
            return false;
        };
        if let Some((bits, bytes)) = value {
            debug_assert!((bits as usize).div_ceil(8) <= usize::from(max_bytes));
            debug_assert!(bytes.len() >= (bits as usize).div_ceil(8));
        }
        let value = value.map(|(b, bytes)| (b, &bytes[..(b as usize).div_ceil(8)]));
        let hash = value_hash(value);
        let Some(entity) = self.entity(net) else {
            return false;
        };
        match entity.comps.binary_search_by_key(&id.index(), |c| c.id) {
            Ok(c) => {
                let comp = &entity.comps[c];
                if comp.hash == hash && self.value_at(entity, comp, u64::MAX) == value {
                    return false;
                }
            }
            // Absent before, absent now.
            Err(_) if value.is_none() => return false,
            Err(_) => {}
        }
        let ring = self.ring;
        let slot = (tick % ring) as usize;
        let Some(entity) = self
            .entities
            .get_mut(net.index() as usize)
            .and_then(Option::as_mut)
            .filter(|e| e.net == net)
        else {
            return false;
        };
        let c = match entity.comps.binary_search_by_key(&id.index(), |c| c.id) {
            Ok(c) => c,
            Err(c) => {
                let at = entity.floor.len();
                let fits = at + usize::from(max_bytes) <= usize::from(u16::MAX);
                let (true, Ok(slot)) = (fits, u16::try_from(at)) else {
                    self.refused += 1;
                    return false;
                };
                entity.floor.reserve_exact(usize::from(max_bytes));
                entity.floor.resize(at + usize::from(max_bytes), 0);
                entity.comps.reserve_exact(1);
                entity.comps.insert(
                    c,
                    CompHist {
                        id: id.index(),
                        slot,
                        floor_bits: ABSENT,
                        head: Link::NONE,
                        hash: value_hash(None),
                    },
                );
                c
            }
        };
        let comp = &mut entity.comps[c];
        comp.hash = hash;
        if !snapshot {
            // The latest value only.
            write_floor(&mut entity.floor, comp, max_bytes, value);
            return true;
        }
        entity.changed = tick;
        let bucket = &mut self.buckets[slot];
        let (offset, bits) = match value {
            Some((bits, bytes)) => {
                let offset = bucket.bytes.len();
                bucket
                    .bytes
                    .extend_from_slice(&bytes[..(bits as usize).div_ceil(8)]);
                (u32::try_from(offset).unwrap_or(u32::MAX), bits)
            }
            None => (0, ABSENT),
        };
        let index = u32::try_from(bucket.records.len()).unwrap_or(NO_RECORD);
        bucket.records.push(Record {
            net,
            id: id.index(),
            offset,
            bits,
            prev: comp.head,
        });
        comp.head = Link {
            tick: tick as u32,
            index,
        };
        true
    }

    /// The component's newest encoding.
    pub fn latest(&self, net: NetEntity, id: ComponentNetId) -> Option<(u32, &[u8])> {
        let entity = self.entity(net)?;
        let c = entity
            .comps
            .binary_search_by_key(&id.index(), |c| c.id)
            .ok()?;
        self.value_at(entity, &entity.comps[c], u64::MAX)
    }

    /// The entity's snapshot-stream state at `tick` into `out`; `false` (and `out` empty) when
    /// the tick is outside the ring or before the entity's spawn.
    pub fn state_at(&self, net: NetEntity, tick: u64, out: &mut StateBuf) -> bool {
        out.clear();
        let (Some(entity), Some(newest)) = (self.entity(net), self.newest) else {
            return false;
        };
        if tick > newest || tick + self.ring <= newest || tick < entity.born {
            return false;
        }
        for comp in &entity.comps {
            if !self.comps[usize::from(comp.id)].1 {
                continue;
            }
            if let Some((bits, bytes)) = self.value_at(entity, comp, tick) {
                out.push(ComponentNetId::new(comp.id), bits, bytes);
            }
        }
        true
    }

    /// Sets refused for size: see [`Self::set`].
    pub fn refused(&self) -> u64 {
        self.refused
    }

    /// The entity's snapshot-stream components at `tick`, in id order, without a buffer; empty
    /// where [`Self::state_at`] is `false`.
    pub fn components_at(
        &self,
        net: NetEntity,
        tick: u64,
    ) -> impl Iterator<Item = (ComponentNetId, u32, &[u8])> + '_ {
        let entity = self.entity(net).filter(|e| {
            self.newest
                .is_some_and(|n| tick <= n && tick + self.ring > n && tick >= e.born)
        });
        entity.into_iter().flat_map(move |e| {
            e.comps.iter().filter_map(move |comp| {
                if !self.comps[usize::from(comp.id)].1 {
                    return None;
                }
                self.value_at(e, comp, tick)
                    .map(|(bits, bytes)| (ComponentNetId::new(comp.id), bits, bytes))
            })
        })
    }

    /// Every component's newest encoding (both streams), in id order.
    pub fn latest_all(
        &self,
        net: NetEntity,
    ) -> impl Iterator<Item = (ComponentNetId, u32, &[u8])> + '_ {
        self.entity(net).into_iter().flat_map(move |e| {
            e.comps.iter().filter_map(move |comp| {
                self.value_at(e, comp, u64::MAX)
                    .map(|(bits, bytes)| (ComponentNetId::new(comp.id), bits, bytes))
            })
        })
    }

    /// The tick `spawn` started the entity at.
    pub fn born(&self, net: NetEntity) -> Option<u64> {
        self.entity(net).map(|e| e.born)
    }

    /// Capacity in bytes: what the history holds, not what it uses.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        let mut total = self.buckets.capacity() * size_of::<Bucket>()
            + self.entities.capacity() * size_of::<Option<EntityHist>>()
            + self.comps.capacity() * size_of::<(Option<u16>, bool)>();
        for b in &self.buckets {
            total += b.records.capacity() * size_of::<Record>() + b.bytes.capacity();
        }
        for e in self.entities.iter().flatten() {
            total += e.comps.capacity() * size_of::<CompHist>() + e.floor.capacity();
        }
        total
    }

    fn entity(&self, net: NetEntity) -> Option<&EntityHist> {
        self.entities
            .get(net.index() as usize)?
            .as_ref()
            .filter(|e| e.net == net)
    }

    /// The record `link` names, when its bucket still holds it.
    fn record(&self, link: Link) -> Option<(u64, &Bucket, &Record)> {
        if link.index == NO_RECORD {
            return None;
        }
        let tick = self.live_tick(link.tick)?;
        let bucket = &self.buckets[(tick % self.ring) as usize];
        Some((tick, bucket, bucket.records.get(link.index as usize)?))
    }

    /// The live bucket tick whose low 32 bits are `lo`.
    fn live_tick(&self, lo: u32) -> Option<u64> {
        let newest = self.newest?;
        let back = (newest as u32).wrapping_sub(lo);
        let tick = newest.checked_sub(u64::from(back))?;
        let bucket = &self.buckets[(tick % self.ring) as usize];
        (u64::from(back) < self.ring && bucket.tick == Some(tick)).then_some(tick)
    }

    /// The component's encoding at `tick`: its newest record at or before `tick`, else the floor.
    fn value_at<'a>(
        &'a self,
        entity: &'a EntityHist,
        comp: &CompHist,
        tick: u64,
    ) -> Option<(u32, &'a [u8])> {
        let mut link = comp.head;
        while let Some((at, bucket, record)) = self.record(link) {
            if at < entity.born {
                break;
            }
            if at <= tick {
                if record.bits == ABSENT {
                    return None;
                }
                let start = record.offset as usize;
                let len = (record.bits as usize).div_ceil(8);
                return Some((record.bits, &bucket.bytes[start..start + len]));
            }
            link = record.prev;
        }
        if comp.floor_bits == ABSENT {
            return None;
        }
        let start = usize::from(comp.slot);
        let len = (comp.floor_bits as usize).div_ceil(8);
        Some((comp.floor_bits, &entity.floor[start..start + len]))
    }

    /// Folds the bucket of `tick` into the floors and frees it.
    fn fold(&mut self, tick: u64) {
        let slot = (tick % self.ring) as usize;
        if self.buckets[slot].tick != Some(tick) {
            return;
        }
        let bucket = std::mem::take(&mut self.buckets[slot]);
        let lo = tick as u32;
        for (index, record) in bucket.records.iter().enumerate() {
            let Some(entity) = self
                .entities
                .get_mut(record.net.index() as usize)
                .and_then(Option::as_mut)
                .filter(|e| e.net == record.net && tick >= e.born)
            else {
                continue;
            };
            let Ok(c) = entity.comps.binary_search_by_key(&record.id, |c| c.id) else {
                continue;
            };
            let Some(max_bytes) = self.comps[usize::from(record.id)].0 else {
                continue;
            };
            let comp = &mut entity.comps[c];
            // The floor holds the value now: a head naming this record would outlive its bucket
            // and, 2^32 ticks on, alias another record by its low bits.
            if comp.head.tick == lo && comp.head.index as usize == index {
                comp.head = Link::NONE;
            }
            let value = (record.bits != ABSENT).then(|| {
                let start = record.offset as usize;
                (
                    record.bits,
                    &bucket.bytes[start..start + (record.bits as usize).div_ceil(8)],
                )
            });
            write_floor(&mut entity.floor, comp, max_bytes, value);
        }
        let mut bucket = bucket;
        bucket.tick = None;
        bucket.records.clear();
        bucket.bytes.clear();
        // A burst's arena (a spawn wave, a resync) is freed as it leaves rather than held for
        // the whole ring: one is kept while it is at most twice the ring's peak use, so a
        // periodic load (a 30 Hz class on a 60 Hz server) keeps its heavy arenas.
        let (records, bytes) = self
            .buckets
            .iter()
            .filter(|b| b.tick.is_some())
            .fold((0, 0), |(r, b), x| {
                (r.max(x.records.len()), b.max(x.bytes.len()))
            });
        if bucket.records.capacity() > 2 * records.max(16) {
            bucket.records = Vec::new();
        }
        if bucket.bytes.capacity() > 2 * bytes.max(128) {
            bucket.bytes = Vec::new();
        }
        self.buckets[slot] = bucket;
    }
}

/// A 64-bit hash of an encoding (`None`: absent), for [`StateHistory::set`]'s first compare.
/// Equal encodings hash equal; a collision only costs the full compare.
fn value_hash(value: Option<(u32, &[u8])>) -> u64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let Some((bits, bytes)) = value else {
        return 0;
    };
    let mut h = u64::from(bits).wrapping_add(1).wrapping_mul(K);
    let (words, rest) = bytes.as_chunks::<8>();
    for &word in words {
        h = (h ^ u64::from_le_bytes(word))
            .wrapping_mul(K)
            .rotate_left(29);
    }
    let mut tail = [0u8; 8];
    tail[..rest.len()].copy_from_slice(rest);
    h = (h ^ u64::from_le_bytes(tail)).wrapping_mul(K);
    (h ^ (h >> 32)) | 1
}

fn write_floor(floor: &mut [u8], comp: &mut CompHist, max_bytes: u16, value: Option<(u32, &[u8])>) {
    let start = usize::from(comp.slot);
    let slot = &mut floor[start..start + usize::from(max_bytes)];
    slot.fill(0);
    match value {
        Some((bits, bytes)) => {
            let len = (bits as usize).div_ceil(8);
            slot[..len].copy_from_slice(&bytes[..len]);
            comp.floor_bits = bits;
        }
        None => comp.floor_bits = ABSENT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(i: u32) -> NetEntity {
        NetEntity::new(i, 1).unwrap()
    }

    fn id(i: u16) -> ComponentNetId {
        ComponentNetId::new(i)
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    type Model = std::collections::BTreeMap<u16, (u32, Vec<u8>)>;
    type State = Vec<(ComponentNetId, u32, Vec<u8>)>;

    fn snapshot_of(model: &Model, snapshot: &[bool]) -> State {
        model
            .iter()
            .filter(|(c, _)| snapshot[usize::from(**c)])
            .map(|(c, (bits, bytes))| (id(*c), *bits, bytes.clone()))
            .collect()
    }

    fn read(buf: &StateBuf) -> State {
        buf.iter()
            .map(|(c, b, bytes)| (c, b, bytes.to_vec()))
            .collect()
    }

    /// Random sets and removals over 3 × ring ticks against a model recorded every tick: every
    /// state in the ring matches, including components whose last change left the ring, and every
    /// older tick is `None`.
    #[test]
    fn history_matches_the_model_at_every_tick_in_the_ring() {
        const RING: u16 = 32;
        let snapshot = [true, true, false, true, true];
        let comps = [(16, true), (40, true), (8, false), (3, true), (64, true)];
        let mut h = StateHistory::new(comps, RING);
        let mut rng = Rng(7);
        let mut models: Vec<Model> = vec![Model::new(); 12];
        let mut alive = [false; 12];
        let mut gens = [0u16; 12];
        let mut recorded: Vec<Vec<Option<State>>> = Vec::new();
        let mut buf = StateBuf::default();
        let mut quiet_entity_checked = false;
        for tick in 1..=(3 * u64::from(RING)) {
            h.begin_tick(tick);
            for e in 0..12 {
                let ne = NetEntity::new(e as u32, gens[e]).unwrap();
                if !alive[e] {
                    if rng.below(4) == 0 {
                        gens[e] = (gens[e] + 1) & 1023;
                        let ne = NetEntity::new(e as u32, gens[e]).unwrap();
                        h.spawn(ne);
                        alive[e] = true;
                        models[e].clear();
                    }
                    continue;
                }
                if e > 0 && rng.below(60) == 0 {
                    h.despawn(ne);
                    alive[e] = false;
                    continue;
                }
                // Entity 0 stops changing after the first ring: its state must come from floors.
                if e == 0 && tick > u64::from(RING) {
                    continue;
                }
                for _ in 0..rng.below(3) {
                    let c = rng.below(5) as u16;
                    if rng.below(5) == 0 {
                        let changed = h.set(ne, id(c), None);
                        assert_eq!(changed, models[e].remove(&c).is_some());
                    } else {
                        let bits = 1 + rng.below(u64::from(comps[usize::from(c)].0)) as u32;
                        let mut bytes = vec![0u8; (bits as usize).div_ceil(8)];
                        for b in bytes.iter_mut() {
                            *b = rng.below(3) as u8;
                        }
                        if !bits.is_multiple_of(8) {
                            let last = bytes.len() - 1;
                            bytes[last] &= (1u8 << (bits % 8)) - 1;
                        }
                        let was = models[e].insert(c, (bits, bytes.clone()));
                        let changed = h.set(ne, id(c), Some((bits, &bytes)));
                        assert_eq!(changed, was != Some((bits, bytes)));
                    }
                }
            }
            recorded.push(
                (0..12)
                    .map(|e| alive[e].then(|| snapshot_of(&models[e], &snapshot)))
                    .collect(),
            );
            // Every tick in the ring, for every live entity.
            for e in 0..12 {
                if !alive[e] {
                    continue;
                }
                let ne = NetEntity::new(e as u32, gens[e]).unwrap();
                let born = h.entity(ne).unwrap().born;
                for b in 1..=tick {
                    let inside = b + u64::from(RING) > tick && b >= born;
                    assert_eq!(h.state_at(ne, b, &mut buf), inside, "e{e} b{b} t{tick}");
                    if inside {
                        let want = recorded[(b - 1) as usize][e].clone().unwrap();
                        assert_eq!(read(&buf), want, "e{e} at {b}, tick {tick}");
                        if e == 0 && b + u64::from(RING) == tick + 1 && tick > 2 * u64::from(RING) {
                            quiet_entity_checked = true;
                        }
                    }
                }
                for (c, (bits, bytes)) in &models[e] {
                    assert_eq!(h.latest(ne, id(*c)), Some((*bits, bytes.as_slice())));
                }
            }
        }
        assert!(quiet_entity_checked);
        assert!(h.memory_bytes() > 0);
    }

    #[test]
    fn a_warm_ring_reuses_its_buckets() {
        let mut h = StateHistory::new([(64, true)], 32);
        let e = net(3);
        h.begin_tick(1);
        h.spawn(e);
        let mut v = 0u64;
        for tick in 1..200u64 {
            if tick > 1 {
                h.begin_tick(tick);
            }
            h.reserve(1, 8);
            v += 1;
            h.set(e, id(0), Some((64, &v.to_le_bytes())));
        }
        let before = h.memory_bytes();
        for tick in 200..400u64 {
            h.begin_tick(tick);
            h.reserve(1, 8);
            v += 1;
            h.set(e, id(0), Some((64, &v.to_le_bytes())));
        }
        assert_eq!(h.memory_bytes(), before);
        let mut buf = StateBuf::default();
        assert!(h.state_at(e, 399 - 31, &mut buf));
        assert!(!h.state_at(e, 399 - 32, &mut buf));
    }

    /// The bucket capacities, to see whether a tick grew one.
    fn capacities(h: &StateHistory) -> Vec<(usize, usize)> {
        h.buckets
            .iter()
            .map(|b| (b.records.capacity(), b.bytes.capacity()))
            .collect()
    }

    #[test]
    fn a_periodic_load_reallocates_nothing() {
        const RING: u16 = 32;
        let mut h = StateHistory::new([(64, true)], RING);
        h.begin_tick(1);
        for i in 0..1_000 {
            h.spawn(net(i));
        }
        let mut v = 0u64;
        let mut step = |h: &mut StateHistory, tick: u64| {
            h.begin_tick(tick);
            let n = if tick.is_multiple_of(2) { 1_000 } else { 10 };
            h.reserve(n as usize, 8 * n as usize);
            for i in 0..n {
                v += 1;
                h.set(net(i), id(0), Some((64, &v.to_le_bytes())));
            }
        };
        for tick in 2..2 + 2 * u64::from(RING) {
            step(&mut h, tick);
        }
        let warm = h.grows;
        let before = capacities(&h);
        for tick in 2 + 2 * u64::from(RING)..2 + 30 * u64::from(RING) {
            step(&mut h, tick);
        }
        assert_eq!(h.grows, warm, "heavy and light ticks reuse their arenas");
        assert_eq!(capacities(&h), before);
    }

    #[test]
    fn a_burst_is_freed_once_it_leaves_the_ring() {
        let mut h = StateHistory::new([(64, true)], 32);
        h.begin_tick(1);
        for i in 0..10_000 {
            h.spawn(net(i));
            h.set(net(i), id(0), Some((64, &u64::from(i).to_le_bytes())));
        }
        let burst = h.memory_bytes();
        for tick in 2..100u64 {
            h.begin_tick(tick);
            h.reserve(1, 8);
            h.set(net(0), id(0), Some((64, &tick.to_le_bytes())));
        }
        assert!(
            h.memory_bytes() + 10_000 * 24 < burst,
            "the burst's arena went"
        );
    }

    #[test]
    fn a_head_never_outlives_its_bucket() {
        let mut h = StateHistory::new([(8, true)], 32);
        let (a, b) = (net(1), net(2));
        h.begin_tick(10);
        h.spawn(a);
        h.spawn(b);
        h.set(a, id(0), Some((8, &[7])));
        // 2^32 ticks on, B's record sits where A's head pointed by its low bits.
        h.begin_tick(10 + (1u64 << 32));
        h.set(b, id(0), Some((8, &[99])));
        assert_eq!(h.latest(a, id(0)), Some((8, &[7u8][..])));
        assert_eq!(h.latest(b, id(0)), Some((8, &[99u8][..])));
        let mut buf = StateBuf::default();
        assert!(h.state_at(a, 10 + (1u64 << 32), &mut buf));
        assert_eq!(read(&buf), vec![(id(0), 8, vec![7])]);
    }

    #[test]
    fn oversize_encodings_and_floors_are_refused_and_counted() {
        let mut h = StateHistory::new(
            [(8 * 70_000, true), (8 * 40_000, true), (8 * 40_000, true)],
            32,
        );
        let e = net(0);
        h.begin_tick(1);
        h.spawn(e);
        let big = vec![1u8; 40_000];
        assert!(!h.set(e, id(0), Some((8, &[1]))), "a 70,000-byte codec");
        assert!(h.set(e, id(1), Some((8 * 40_000, &big))));
        assert!(
            !h.set(e, id(2), Some((8, &[1]))),
            "a floor past 65,535 bytes"
        );
        assert_eq!(h.refused(), 2);
        assert_eq!(h.latest(e, id(1)).map(|(b, _)| b), Some(8 * 40_000));
    }

    #[test]
    fn a_tick_gap_folds_everything_that_left() {
        let mut h = StateHistory::new([(8, true)], 32);
        let e = net(0);
        h.begin_tick(10);
        h.spawn(e);
        h.set(e, id(0), Some((8, &[1])));
        h.begin_tick(11);
        h.set(e, id(0), Some((8, &[2])));
        h.begin_tick(1_000);
        let mut buf = StateBuf::default();
        assert!(h.state_at(e, 1_000, &mut buf));
        assert_eq!(read(&buf), vec![(id(0), 8, vec![2])]);
        assert_eq!(h.latest(e, id(0)), Some((8, &[2u8][..])));
    }

    /// The P6 shape: 60,000 entities with 4 snapshot components of 8 encoded bytes, 3,000
    /// component changes a tick over 1,500 entities, 128 ticks.
    #[test]
    fn state_history_memory_at_p6_shape() {
        let mut h = StateHistory::new([(64, true); 4], 128);
        let mut rng = Rng(1);
        h.begin_tick(1);
        for i in 0..60_000 {
            h.spawn(net(i));
            for c in 0..4 {
                h.set(net(i), id(c), Some((64, &rng.next().to_le_bytes())));
            }
        }
        for tick in 2..=(1 + 3 * 128) {
            h.begin_tick(tick);
            h.reserve(3_000, 3_000 * 8);
            let first = rng.below(60_000 - 1_500) as u32;
            for k in 0..1_500u32 {
                for c in 0..2 {
                    let c = (u64::from(k) + c + tick) % 4;
                    h.set(
                        net(first + k),
                        id(c as u16),
                        Some((64, &rng.next().to_le_bytes())),
                    );
                }
            }
        }
        let bytes = h.memory_bytes();
        println!("state history at the P6 shape: {bytes} bytes");
        assert!(bytes <= 24 << 20, "{bytes} bytes");
    }
}
