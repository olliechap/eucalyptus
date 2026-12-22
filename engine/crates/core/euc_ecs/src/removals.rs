//! Removal records by component id (ECS-19): one bounded ring per world, shared by the tracked
//! components, that says when a reader has lost records instead of losing them silently.

use std::any::TypeId;
use std::ops::Range;

use crate::{ComponentId, EcsError, Entity, World};

/// The fewest and most records `WorldDesc::removal_log_capacity` may ask for.
pub(crate) const MIN_CAPACITY: u32 = 64;
pub(crate) const MAX_CAPACITY: u32 = 1 << 20;
/// `ecs.removal_log_capacity`'s default.
pub(crate) const DEFAULT_CAPACITY: u32 = 65_536;

/// One record from [`World::removals_since`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Removal {
    /// The entity, with the generation it had.
    pub entity: Entity,
    pub component: ComponentId,
}

/// The newest records, oldest first, in blocks of `capacity` made once and written over in
/// place (ECS-45), a field to a block so a record is 18 bytes with no padding. Every slot is
/// written when it is made, so the first records after tracking starts do not fault its pages in
/// one by one on the tick.
struct Ring {
    entities: Box<[Entity]>,
    components: Box<[ComponentId]>,
    /// The change tick at the removal, in full: stamps never wrap and never decrease in the ring.
    stamps: Box<[u64]>,
    len: usize,
    /// Where the next record goes; the oldest record too, once the ring is full.
    next: usize,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        let nobody = Entity {
            index: u32::MAX,
            generation: u32::MAX,
        };
        Self {
            entities: vec![nobody; capacity].into_boxed_slice(),
            components: vec![ComponentId(u16::MAX); capacity].into_boxed_slice(),
            stamps: vec![u64::MAX; capacity].into_boxed_slice(),
            len: 0,
            next: 0,
        }
    }

    fn capacity(&self) -> usize {
        self.stamps.len()
    }

    fn len(&self) -> usize {
        self.len
    }

    fn clear(&mut self) {
        self.len = 0;
        self.next = 0;
    }

    /// Adds a record for each of `components`, in order, and returns the stamp of the last
    /// record written over to make room, if any was.
    #[inline]
    fn push_all(&mut self, entity: Entity, components: &[ComponentId], stamp: u64) -> Option<u64> {
        let mut dropped = None;
        let mut rest = components;
        while !rest.is_empty() {
            // As many as fit before the blocks' end.
            let count = rest.len().min(self.capacity() - self.next);
            let (now, later) = rest.split_at(count);
            let room = self.next..self.next + count;
            let stamps = &mut self.stamps[room.clone()];
            // The slots from `next` on hold records only when the ring is full.
            if self.len > self.next {
                dropped = stamps.last().copied();
            } else {
                self.len += count;
            }
            stamps.fill(stamp);
            self.entities[room.clone()].fill(entity);
            self.components[room].copy_from_slice(now);
            self.next += count;
            if self.next == self.capacity() {
                self.next = 0;
            }
            rest = later;
        }
        dropped
    }

    /// The slots that hold records, in record order: `.0`, then `.1`.
    fn halves(&self) -> (Range<usize>, Range<usize>) {
        if self.len < self.capacity() {
            (0..self.len, 0..0)
        } else {
            (self.next..self.capacity(), 0..self.next)
        }
    }

    /// The records from position `start` on, oldest first.
    fn from(&self, start: usize) -> impl Iterator<Item = Removal> + '_ {
        let (older, newer) = self.halves();
        older.chain(newer).skip(start).map(|at| Removal {
            entity: self.entities[at],
            component: self.components[at],
        })
    }

    /// How many records from the oldest on have a stamp of `since` or before.
    fn through(&self, since: u64) -> usize {
        let (older, newer) = self.halves();
        let count = older.len();
        let at = self.stamps[older].partition_point(|stamp| *stamp <= since);
        if at < count {
            return at;
        }
        at + self.stamps[newer].partition_point(|stamp| *stamp <= since)
    }
}

/// What a world that tracks anything keeps. A world that never tracks has none of it.
pub(crate) struct RemovalLog {
    ring: Ring,
    /// Records are complete for a `since` at or after this tick.
    horizon: u64,
    /// The tick each component's tracking started, by `ComponentId`; `None` while untracked.
    tracked_from: Vec<Option<u64>>,
    latest_from: u64,
    /// Tracked table and sparse types, sorted by `TypeId`, for `remove_inner`'s lookup.
    types: Vec<(TypeId, ComponentId)>,
    /// Tracked sparse components in ascending `ComponentId`.
    sparse: Vec<(ComponentId, TypeId)>,
    /// Per archetype, by index, its tracked `ComponentId`s in ascending order. Filled up to the
    /// world's archetype count when a despawn needs it, and rebuilt when tracking changes.
    per_arch: Vec<Vec<ComponentId>>,
}

impl RemovalLog {
    fn new(capacity: usize) -> Self {
        Self {
            ring: Ring::new(capacity),
            horizon: 0,
            tracked_from: Vec::new(),
            latest_from: 0,
            types: Vec::new(),
            sparse: Vec::new(),
            per_arch: Vec::new(),
        }
    }

    fn push(&mut self, entity: Entity, component: ComponentId, stamp: u64) {
        if let Some(dropped) = self.ring.push_all(entity, &[component], stamp) {
            self.horizon = dropped;
        }
    }

    fn id_of(&self, ty: TypeId) -> Option<ComponentId> {
        self.types
            .binary_search_by(|(t, _)| t.cmp(&ty))
            .ok()
            .map(|at| self.types[at].1)
    }

    fn from(&self, component: ComponentId) -> Option<u64> {
        self.tracked_from
            .get(component.0 as usize)
            .copied()
            .flatten()
    }

    /// The records after `since`, or the error that says why they may not all be there.
    fn window(&self, since: u64, horizon: u64, now: u64) -> Result<usize, EcsError> {
        if since < horizon {
            return Err(EcsError::RemovalsLost { horizon });
        }
        if since >= now {
            return Ok(self.ring.len());
        }
        Ok(self.ring.through(since))
    }
}

impl World {
    /// Starts recording removals of `component` from the current change tick. Idempotent. An id
    /// this world has not registered changes nothing and returns false. The first call reserves
    /// the whole log (`WorldDesc::removal_log_capacity` records of 18 bytes), so recording never
    /// allocates.
    ///
    /// Call it at bind time, then take the reader's first `since` from
    /// [`Self::advance_change_tick`]: a `since` before the call gives `RemovalsLost`.
    pub fn track_removals(&mut self, component: ComponentId) -> bool {
        let Some(reg) = self.registry.get(component.0 as usize) else {
            return false;
        };
        let (ty, sparse) = (reg.type_id, reg.sparse);
        let now = self.change_tick();
        let capacity = self.removal_capacity;
        let log = self
            .removals
            .get_or_insert_with(|| Box::new(RemovalLog::new(capacity)));
        if log.from(component).is_some() {
            return true;
        }
        let at = component.0 as usize;
        if log.tracked_from.len() <= at {
            log.tracked_from.resize(at + 1, None);
        }
        log.tracked_from[at] = Some(now);
        log.latest_from = log.latest_from.max(now);
        let pos = log.types.partition_point(|(t, _)| *t < ty);
        log.types.insert(pos, (ty, component));
        if sparse {
            let pos = log.sparse.partition_point(|(id, _)| id.0 < component.0);
            log.sparse.insert(pos, (component, ty));
        }
        // Rebuilt for the new id as despawns need them.
        log.per_arch.clear();
        true
    }

    /// The entities, with the generation they had, that lost `component` through `remove` or
    /// `despawn` after change tick `since`, in removal order. Allocates nothing and does not move
    /// the change tick.
    ///
    /// `RemovalsUntracked` for an id this world does not track or know. `RemovalsLost` when
    /// records after `since` may be gone: the log overflowed, the world was restored, or tracking
    /// started after `since`. See [`Self::removals_since`] for the reader loop.
    pub fn removed_since(
        &self,
        component: ComponentId,
        since: u64,
    ) -> Result<impl Iterator<Item = Entity> + '_, EcsError> {
        let log = self
            .removals
            .as_deref()
            .ok_or(EcsError::RemovalsUntracked(component))?;
        let from = log
            .from(component)
            .ok_or(EcsError::RemovalsUntracked(component))?;
        let start = log.window(since, log.horizon.max(from), self.change_tick())?;
        Ok(log
            .ring
            .from(start)
            .filter(move |record| record.component == component)
            .map(|record| record.entity))
    }

    /// Every tracked removal after change tick `since`, in removal order: one pass for a reader of
    /// many components. Allocates nothing and does not move the change tick. A world that tracks
    /// nothing yields no records and no error, so a reader checks `track_removals` at bind.
    ///
    /// The order is the order the world applied removals, so the same history gives the same
    /// records. Within one despawn the entity's records are contiguous and in ascending
    /// `ComponentId`; a cascade is pre-order (the parent, then each child's subtree in `Children`
    /// order); a removal a hook triggers (a parent's `Children`) comes before the one that
    /// triggered it. Stamps are full `u64` change ticks compared exactly, so ECS-11's 2^31 window
    /// does not apply here.
    ///
    /// The reader loop shares one `last` with [`Self::changed_since`]:
    ///
    /// ```ignore
    /// let now = world.advance_change_tick();
    /// match world.removals_since(last) {
    ///     Ok(records) => for r in records { /* presence decides: world.has_component(r.entity, r.component) */ }
    ///     Err(EcsError::RemovalsLost { .. }) => resync_from_world(),
    ///     Err(other) => return Err(other),
    /// }
    /// for e in world.changed_since(id, last) { /* … */ }
    /// last = now; // also after a resync: never `horizon`
    /// ```
    ///
    /// - An entity that loses a component and regains it after `since` appears in both reads, and
    ///   presence decides.
    /// - A record of another generation is another entity, and a record for an entity the reader
    ///   never saw is ignored.
    /// - A whole-world restore clears the log, so a world that restores every frame and tracks
    ///   removals makes its readers resync every frame. A column restore (`restore_columns`,
    ///   ECS-10) does not.
    /// - Every tracked component shares one ring, so a tool tracking a hot component shortens the
    ///   window for every reader; overflow is reported, never silent.
    pub fn removals_since(
        &self,
        since: u64,
    ) -> Result<impl Iterator<Item = Removal> + '_, EcsError> {
        let (ring, start) = match self.removals.as_deref() {
            Some(log) => (
                Some(&log.ring),
                log.window(since, log.horizon.max(log.latest_from), self.change_tick())?,
            ),
            None => (None, 0),
        };
        Ok(ring.into_iter().flat_map(move |ring| ring.from(start)))
    }

    /// Whether the live `entity` holds `component`. False for a dead entity or an unknown id.
    pub fn has_component(&self, entity: Entity, component: ComponentId) -> bool {
        self.is_alive(entity)
            && self
                .registry
                .get(component.0 as usize)
                .is_some_and(|reg| self.holds(entity, reg.type_id))
    }

    /// Records `entity`'s loss of `ty` when `ty` is tracked. The caller has checked that the
    /// entity holds it and has run its remove hook.
    pub(crate) fn record_removal(&mut self, entity: Entity, ty: TypeId) {
        let stamp = self.change_tick();
        if let Some(log) = self.removals.as_deref_mut()
            && let Some(id) = log.id_of(ty)
        {
            log.push(entity, id, stamp);
        }
    }

    /// Records every tracked component `entity` holds, in ascending `ComponentId`, before its
    /// storage is dropped.
    pub(crate) fn record_despawn(&mut self, entity: Entity) {
        let stamp = self.change_tick();
        let Some(log) = self.removals.as_deref_mut() else {
            return;
        };
        while log.per_arch.len() < self.archetypes.len() {
            let arch = &self.archetypes[log.per_arch.len()];
            let mut ids: Vec<ComponentId> = log
                .types
                .iter()
                .filter(|(ty, _)| arch.contains(*ty))
                .map(|(_, id)| *id)
                .collect();
            ids.sort_by_key(|id| id.0);
            log.per_arch.push(ids);
        }
        let table = self
            .location
            .get(entity.index as usize)
            .copied()
            .flatten()
            .map(|loc| loc.archetype as usize);
        // No tracked type is sparse: the table's ids are the entity's (ECS-45).
        if log.sparse.is_empty() {
            if let Some(arch) = table {
                let dropped = log.ring.push_all(entity, &log.per_arch[arch], stamp);
                if let Some(dropped) = dropped {
                    log.horizon = dropped;
                }
            }
            return;
        }
        let (mut a, mut s) = (0, 0);
        loop {
            let next_table = table.and_then(|arch| log.per_arch[arch].get(a)).copied();
            let next_sparse = log.sparse[s..].iter().position(|(_, ty)| {
                self.sparse
                    .get(ty)
                    .is_some_and(|set| set.stamp(entity.index).is_some())
            });
            let next_sparse = next_sparse.map(|at| (s + at, log.sparse[s + at].0));
            let id = match (next_table, next_sparse) {
                (None, None) => break,
                (Some(t), Some((at, sp))) if sp.0 < t.0 => {
                    s = at + 1;
                    sp
                }
                (Some(t), _) => {
                    a += 1;
                    t
                }
                (None, Some((at, sp))) => {
                    s = at + 1;
                    sp
                }
            };
            log.push(entity, id, stamp);
        }
    }

    /// A whole-world restore, once its checks pass: the log empties and is complete from now.
    pub(crate) fn reset_removals(&mut self) {
        let now = self.change_tick();
        if let Some(log) = self.removals.as_deref_mut() {
            log.ring.clear();
            log.horizon = now;
            log.per_arch.clear();
        }
    }
}

pub(crate) fn clamp_capacity(capacity: u32) -> usize {
    capacity.clamp(MIN_CAPACITY, MAX_CAPACITY) as usize
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// ECS-45: the ring against a plain queue, over batches of every size that wrap at every
    /// position, with the stamp of the last record written over.
    #[test]
    fn the_ring_matches_a_queue() {
        const CAPACITY: usize = 7;
        let mut ring = Ring::new(CAPACITY);
        let mut queue: VecDeque<(Removal, u64)> = VecDeque::new();
        let mut next = 0u16;
        for step in 0..400u64 {
            if step == 200 {
                ring.clear();
                queue.clear();
            }
            // 0 to 16 records, so some batches wrap more than once.
            let count = (step * 7 % 17) as u16;
            let ids: Vec<ComponentId> = (next..next + count).map(ComponentId).collect();
            next += count;
            let entity = Entity {
                index: step as u32,
                generation: 1,
            };
            // Two steps share a stamp.
            let stamp = step / 2;
            let mut dropped = None;
            for id in &ids {
                if queue.len() == CAPACITY {
                    dropped = queue.pop_front().map(|(_, stamp)| stamp);
                }
                let component = *id;
                queue.push_back((Removal { entity, component }, stamp));
            }
            assert_eq!(ring.push_all(entity, &ids, stamp), dropped, "step {step}");
            assert_eq!(ring.len(), queue.len());
            for start in 0..=queue.len() {
                let want: Vec<Removal> = queue.iter().skip(start).map(|(r, _)| *r).collect();
                assert_eq!(ring.from(start).collect::<Vec<_>>(), want, "step {step}");
            }
            for since in stamp.saturating_sub(5)..=stamp + 1 {
                let want = queue.iter().filter(|(_, stamp)| *stamp <= since).count();
                assert_eq!(ring.through(since), want, "step {step} since {since}");
            }
        }
    }
}
