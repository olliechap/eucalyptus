//! Removal records by component id (ECS-19): one bounded ring per world, shared by the tracked
//! components, that says when a reader has lost records instead of losing them silently.

use std::any::TypeId;
use std::collections::VecDeque;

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

#[derive(Clone, Copy)]
struct Record {
    entity: Entity,
    component: ComponentId,
    /// The change tick at the removal, in full: stamps never wrap and never decrease in the ring.
    stamp: u64,
}

/// What a world that tracks anything keeps. A world that never tracks has none of it.
pub(crate) struct RemovalLog {
    ring: VecDeque<Record>,
    capacity: usize,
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
            ring: VecDeque::with_capacity(capacity),
            capacity,
            horizon: 0,
            tracked_from: Vec::new(),
            latest_from: 0,
            types: Vec::new(),
            sparse: Vec::new(),
            per_arch: Vec::new(),
        }
    }

    fn push(&mut self, entity: Entity, component: ComponentId, stamp: u64) {
        if self.ring.len() == self.capacity
            && let Some(dropped) = self.ring.pop_front()
        {
            self.horizon = dropped.stamp;
        }
        self.ring.push_back(Record {
            entity,
            component,
            stamp,
        });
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
        Ok(self.ring.partition_point(|record| record.stamp <= since))
    }
}

impl World {
    /// Starts recording removals of `component` from the current change tick. Idempotent. An id
    /// this world has not registered changes nothing and returns false. The first call reserves
    /// the whole log (`WorldDesc::removal_log_capacity` records of 24 bytes), so recording never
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
            .range(start..)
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
        Ok(ring
            .into_iter()
            .flat_map(move |ring| ring.range(start..))
            .map(|record| Removal {
                entity: record.entity,
                component: record.component,
            }))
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
        let Some(mut log) = self.removals.take() else {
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
        self.removals = Some(log);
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
