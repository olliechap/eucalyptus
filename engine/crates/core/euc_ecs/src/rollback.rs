//! Rollback column snapshots (ECS-10): typed copies of chosen `Copy` components on chosen
//! entities, put back on a misprediction. A restore changes values only: it never spawns,
//! despawns, revives or re-parents, and never touches ids. Whole-world rollback is ECS-23.

use std::any::{Any, TypeId};

use crate::{AssertMutable, Component, ComponentId, EcsError, Entity, World, WorldId};

type Buffer = Box<dyn Any + Send + Sync>;

/// A position-map entry for an index that was not captured.
const NONE: u32 = u32::MAX;

/// What a typed capture reads of the snapshot being filled.
struct CaptureView<'a> {
    entities: &'a [Entity],
    /// Row at capture, per captured entity.
    rows: &'a [u32],
    /// Captured positions grouped by archetype, ascending within each group.
    order: &'a [u32],
    /// `(archetype, end in order)` per non-empty group.
    groups: &'a [(u32, u32)],
}

/// Reused buffers for [`World::restore_columns`], so a steady-state restore allocates nothing.
#[derive(Default)]
pub(crate) struct Scratch {
    /// Per captured entity: alive now with the captured generation.
    live: Vec<bool>,
    /// Per captured entity: holds the type now in a table archetype.
    hit: Vec<bool>,
    /// Captured positions to remove the type from.
    remove: Vec<u32>,
    /// Captured position by entity index, `NONE` elsewhere; filled for an unscoped restore only
    /// and reset entry by entry after it.
    pos_of: Vec<u32>,
}

impl Scratch {
    /// The position of `entity` in the capture, if it was captured with this generation.
    fn pos(pos_of: &[u32], entities: &[Entity], entity: Entity) -> Option<usize> {
        let pos = *pos_of.get(entity.index as usize)?;
        (pos != NONE && entities[pos as usize] == entity).then_some(pos as usize)
    }
}

type CaptureFn = fn(&World, &CaptureView<'_>, &mut Buffer);
/// Takes the value at one position out and puts it at another (`true`: over the value there).
type RelocateFn = fn(&mut Buffer, usize, usize, bool);
type RestoreFn = fn(&mut World, &[Entity], bool, &(dyn Any + Send + Sync), &mut Scratch);

/// One set type's typed operations.
#[derive(Clone, Copy)]
struct Entry {
    type_id: TypeId,
    type_name: &'static str,
    id: Option<ComponentId>,
    id_of: fn(&World) -> Option<ComponentId>,
    new_buffer: fn() -> Buffer,
    capture: CaptureFn,
    restore: RestoreFn,
    bytes: fn(&Buffer) -> usize,
    relocate: RelocateFn,
}

impl Entry {
    fn of<T: Component + Copy>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            id: None,
            id_of: |world| world.component_id_of::<T>(),
            new_buffer: || Box::new(Vec::<Option<T>>::new()),
            capture: capture_type::<T>,
            restore: restore_type::<T>,
            bytes: |buffer| {
                buffer
                    .downcast_ref::<Vec<Option<T>>>()
                    .map_or(0, |values| values.capacity() * size_of::<Option<T>>())
            },
            relocate: relocate_type::<T>,
        }
    }
}

/// The scope marker: only live entities holding it are captured.
#[derive(Clone, Copy)]
struct Scope {
    type_id: TypeId,
}

/// Components a rollback captures and restores, bound to one world. `Copy`, mutable and
/// unhooked only; ordered by `ComponentId`, never by `TypeId`.
#[derive(Clone)]
pub struct RollbackSet {
    world: WorldId,
    scope: Option<Scope>,
    entries: Vec<Entry>,
}

/// Builds a [`RollbackSet`]; [`Self::bind`] resolves it against a world.
#[derive(Clone, Default)]
pub struct RollbackSetBuilder {
    scopes: Vec<Scope>,
    entries: Vec<Entry>,
}

impl RollbackSet {
    pub fn builder() -> RollbackSetBuilder {
        RollbackSetBuilder::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains<T: Component>(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.type_id == TypeId::of::<T>())
    }

    fn fingerprint_matches(&self, snap: &ColumnSnapshot) -> bool {
        snap.world == Some(self.world)
            && snap.scope == self.scope.map(|scope| scope.type_id)
            && snap.columns.len() == self.entries.len()
            && snap
                .columns
                .iter()
                .zip(&self.entries)
                .all(|(column, entry)| column.type_id == entry.type_id)
    }
}

impl RollbackSetBuilder {
    /// Adds `T`. An immutable `T` (`EntityGuid`, `ChildOf`, `Children`) fails to build:
    ///
    /// ```compile_fail,E0080
    /// euc_ecs::RollbackSet::builder().with::<euc_ecs::EntityGuid>();
    /// ```
    ///
    /// ```compile_fail,E0080
    /// euc_ecs::RollbackSet::builder().with::<euc_ecs::ChildOf>();
    /// ```
    ///
    /// and so does a `T` that is not `Copy`:
    ///
    /// ```compile_fail,E0277
    /// struct Name(String);
    /// impl euc_ecs::Component for Name {}
    /// euc_ecs::RollbackSet::builder().with::<Name>();
    /// ```
    ///
    /// and so does a `T` with public hooks, because a column restore runs no hooks (ECS-17):
    ///
    /// ```compile_fail,E0080
    /// #[derive(Clone, Copy)]
    /// struct Armour(u32);
    /// impl euc_ecs::Component for Armour {
    ///     const HOOKED: bool = true;
    /// }
    /// euc_ecs::RollbackSet::builder().with::<Armour>();
    /// ```
    pub fn with<T: Component + Copy>(mut self) -> Self {
        let () = AssertMutable::<T>::OK;
        const {
            assert!(
                !T::HOOKED,
                "a hooked component cannot be rolled back: a column restore runs no hooks"
            )
        };
        self.entries.push(Entry::of::<T>());
        self
    }

    /// Capture only live entities holding `M`. Without it, every live entity.
    pub fn scope<M: Component>(mut self) -> Self {
        self.scopes.push(Scope {
            type_id: TypeId::of::<M>(),
        });
        self
    }

    /// Resolves each type's `ComponentId` in `world`, drops duplicates and orders the set by
    /// `ComponentId`. Refuses a type `world` has not registered, naming it, and two scopes.
    pub fn bind(self, world: &World) -> Result<RollbackSet, EcsError> {
        if self.scopes.len() > 1 {
            return Err(EcsError::Snapshot(
                "a rollback set takes at most one scope".into(),
            ));
        }
        let mut entries = Vec::with_capacity(self.entries.len());
        for mut entry in self.entries {
            let id = (entry.id_of)(world).ok_or_else(|| {
                EcsError::Snapshot(format!(
                    "rollback set: `{}` is not registered in this world",
                    entry.type_name
                ))
            })?;
            entry.id = Some(id);
            entries.push(entry);
        }
        entries.sort_by_key(|entry| entry.id.map(|id| id.0));
        entries.dedup_by_key(|entry| entry.id.map(|id| id.0));
        Ok(RollbackSet {
            world: world.id(),
            scope: self.scopes.first().copied(),
            entries,
        })
    }
}

struct SnapColumn {
    type_id: TypeId,
    restore: RestoreFn,
    bytes: fn(&Buffer) -> usize,
    relocate: RelocateFn,
    /// `Vec<Option<T>>`, one per captured entity.
    values: Buffer,
}

/// One capture: the captured entities (with generations, ascending index) and, per set type,
/// the values they held. Owned, `Send + Sync`, cheap to keep in a ring.
#[derive(Default)]
pub struct ColumnSnapshot {
    world: Option<WorldId>,
    scope: Option<TypeId>,
    entities: Vec<Entity>,
    /// Capture-time bookkeeping, in proportion to the capture. `counts` (one per world
    /// archetype) is kept by an unscoped snapshot only, which is the size of the world anyway.
    rows: Vec<u32>,
    order: Vec<u32>,
    groups: Vec<(u32, u32)>,
    counts: Vec<u32>,
    columns: Vec<SnapColumn>,
}

impl ColumnSnapshot {
    /// Empty, for a preallocated ring. A restore refuses it until a capture fills it.
    pub fn new() -> Self {
        Self::default()
    }

    /// The captured entities, in ascending index order.
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// Bytes this snapshot holds on the heap and inline. A scoped snapshot's size follows what
    /// it captured, not the world: the history budget is checked against this.
    pub fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            + self.entities.capacity() * size_of::<Entity>()
            + (self.rows.capacity() + self.order.capacity() + self.counts.capacity())
                * size_of::<u32>()
            + self.groups.capacity() * size_of::<(u32, u32)>()
            + self.columns.capacity() * size_of::<SnapColumn>()
            + self
                .columns
                .iter()
                .map(|column| (column.bytes)(&column.values))
                .sum::<usize>()
    }

    /// The captured value; `None` for an entity not captured, another generation, or no `T`.
    pub fn get<T: Component + Copy>(&self, entity: Entity) -> Option<&T> {
        let at = self
            .entities
            .binary_search_by_key(&entity.index, |e| e.index)
            .ok()?;
        if self.entities[at] != entity {
            return None;
        }
        let column = self
            .columns
            .iter()
            .find(|column| column.type_id == TypeId::of::<T>())?;
        column
            .values
            .downcast_ref::<Vec<Option<T>>>()?
            .get(at)?
            .as_ref()
    }
}

impl ColumnSnapshot {
    /// Makes `from`'s captured values `to`'s, as if `to` had held them at the capture: a restore
    /// then writes them to `to` and skips `from`. Values `to` already had in the capture are
    /// replaced. Returns whether `from` was captured (with this generation); if not, nothing
    /// changes. In an unscoped snapshot `from` is then no longer captured though it may still be
    /// alive, so a restore leaves it as it is.
    ///
    /// For a caller that replaces one entity with another and keeps its history, such as
    /// netcode adopting the server's copy of a predicted spawn (NETC-16). Allocates nothing:
    /// the values move within their buffers.
    pub fn rebind(&mut self, from: Entity, to: Entity) -> bool {
        let Some(at) = self.position(from) else {
            return false;
        };
        if from == to {
            return true;
        }
        self.entities.remove(at);
        let (dest, replace) = match self.entities.binary_search_by_key(&to.index, |e| e.index) {
            Ok(pos) => (pos, true),
            Err(pos) => (pos, false),
        };
        if replace {
            self.entities[dest] = to;
        } else {
            self.entities.insert(dest, to);
        }
        for column in &mut self.columns {
            (column.relocate)(&mut column.values, at, dest, replace);
        }
        true
    }

    /// Where `entity` (this generation) is in the capture.
    fn position(&self, entity: Entity) -> Option<usize> {
        let at = self
            .entities
            .binary_search_by_key(&entity.index, |e| e.index)
            .ok()?;
        (self.entities[at] == entity).then_some(at)
    }
}

fn relocate_type<T: Component + Copy>(buffer: &mut Buffer, from: usize, to: usize, replace: bool) {
    let values = buffer
        .downcast_mut::<Vec<Option<T>>>()
        .expect("a rollback buffer holds its own type");
    let value = values.remove(from);
    if replace {
        values[to] = value;
    } else {
        values.insert(to, value);
    }
}

/// What [`World::restore_columns`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColumnRestore {
    /// Captured entities alive now with the captured generation, written.
    pub restored: u32,
    /// Captured entities dead now, or whose slot holds another generation, skipped.
    pub dead: u32,
}

fn capture_type<T: Component + Copy>(world: &World, view: &CaptureView<'_>, buffer: &mut Buffer) {
    let values = buffer
        .downcast_mut::<Vec<Option<T>>>()
        .expect("a rollback buffer holds its own type");
    // Every slot is written below, so a same-sized buffer is not cleared first.
    values.resize(view.entities.len(), None);
    if world.is_sparse::<T>() {
        for (value, entity) in values.iter_mut().zip(view.entities) {
            *value = world.get::<T>(*entity).copied();
        }
        return;
    }
    let mut start = 0;
    for &(arch, end) in view.groups {
        let positions = &view.order[start as usize..end as usize];
        start = end;
        match world.archetypes[arch as usize].reader::<T>() {
            Some(read) => {
                for &pos in positions {
                    let pos = pos as usize;
                    values[pos] = Some(*read(view.rows[pos] as usize));
                }
            }
            None => {
                for &pos in positions {
                    values[pos as usize] = None;
                }
            }
        }
    }
}

fn restore_type<T: Component + Copy>(
    world: &mut World,
    entities: &[Entity],
    scoped: bool,
    values: &(dyn Any + Send + Sync),
    scratch: &mut Scratch,
) {
    let values = values
        .downcast_ref::<Vec<Option<T>>>()
        .expect("a rollback buffer holds its own type");
    if scoped || world.is_sparse::<T>() {
        // Entity by entity in ascending index order, so the cost follows the capture. An
        // in-place write moves no row, so interleaving it with the moves changes nothing.
        for ((entity, value), live) in entities.iter().zip(values).zip(&scratch.live) {
            if !*live {
                continue;
            }
            match value {
                // `get_mut` stamps the row changed now and keeps its added tick.
                Some(value) => match world.get_mut::<T>(*entity) {
                    Some(slot) => *slot = *value,
                    // Both stamps now. A set type is never hooked and the entity is alive, so
                    // this cannot fail.
                    None => {
                        let _ = world.insert_inner(*entity, *value);
                    }
                },
                // Records the removal when `T` is tracked (ECS-19); cannot fail here.
                None if world.get::<T>(*entity).is_some() => {
                    let _ = world.remove_inner::<T>(*entity);
                }
                None => {}
            }
        }
        return;
    }
    // Unscoped, the capture is every live entity, so a column walk costs no more than it. In
    // place first: no row moves, the changed stamp is now and the added tick is kept.
    let stamp = world.stamp_now();
    let ty = TypeId::of::<T>();
    let Scratch {
        live,
        hit,
        remove,
        pos_of,
    } = scratch;
    hit.clear();
    hit.resize(entities.len(), false);
    remove.clear();
    for arch in &mut world.archetypes {
        if !arch.contains(ty) {
            continue;
        }
        arch.write_each::<T>(stamp, |entity, slot| {
            let Some(pos) = Scratch::pos(pos_of, entities, entity) else {
                return false;
            };
            hit[pos] = true;
            match values[pos] {
                Some(value) => {
                    *slot = value;
                    true
                }
                None => {
                    remove.push(pos as u32);
                    false
                }
            }
        });
    }
    // Then the moves, in ascending index order: inserts where the capture had `T` and the
    // entity lacks it now, removals where the capture lacked it.
    remove.sort_unstable();
    let mut next = remove.iter().copied().peekable();
    for (pos, entity) in entities.iter().enumerate() {
        if next.peek() == Some(&(pos as u32)) {
            next.next();
            // Records the removal when `T` is tracked (ECS-19); cannot fail here.
            let _ = world.remove_inner::<T>(*entity);
        } else if let (false, true, Some(value)) = (hit[pos], live[pos], values[pos]) {
            // Both stamps now; cannot fail for a live entity and an unhooked type.
            let _ = world.insert_inner(*entity, value);
        }
    }
}

impl World {
    /// Captures `set`'s components on the entities it scopes, as of the last flush.
    pub fn capture_columns(&self, set: &RollbackSet) -> Result<ColumnSnapshot, EcsError> {
        let mut snap = ColumnSnapshot::new();
        self.capture_columns_into(set, &mut snap)?;
        Ok(snap)
    }

    /// Like [`Self::capture_columns`], reusing `snap`'s buffers when `snap` was last filled from
    /// `set`, so a steady-state capture into a ring allocates nothing. A set bound to another
    /// world is refused, and `snap` is left as it was.
    ///
    /// The captured entities are the live entities holding the set's scope marker, or every
    /// live entity without one. Reserved entities are not alive yet, so they are not captured.
    /// A scoped capture's memory follows the captured values alone, and its time the captured
    /// values and the scope's archetypes, not the world's entities.
    pub fn capture_columns_into(
        &self,
        set: &RollbackSet,
        snap: &mut ColumnSnapshot,
    ) -> Result<(), EcsError> {
        if set.world != self.id() {
            return Err(EcsError::Snapshot(
                "rollback set is bound to another world".into(),
            ));
        }
        if !set.fingerprint_matches(snap) {
            snap.columns = set
                .entries
                .iter()
                .map(|entry| SnapColumn {
                    type_id: entry.type_id,
                    restore: entry.restore,
                    bytes: entry.bytes,
                    relocate: entry.relocate,
                    values: (entry.new_buffer)(),
                })
                .collect();
        }
        snap.world = Some(self.id());
        snap.scope = set.scope.map(|scope| scope.type_id);
        snap.entities.clear();
        match set.scope {
            None => snap.entities.extend(self.entities()),
            Some(scope) => {
                if let Some(sparse) = self.sparse.get(&scope.type_id) {
                    snap.entities.extend(
                        sparse
                            .dense_indices()
                            .iter()
                            .filter_map(|index| self.live_at(*index)),
                    );
                } else {
                    for arch in &self.archetypes {
                        if arch.contains(scope.type_id) {
                            snap.entities.extend_from_slice(arch.parts().0);
                        }
                    }
                }
                snap.entities.sort_unstable_by_key(|entity| entity.index);
            }
        }
        // Group the captured positions by archetype, so each type finds its column once per
        // archetype and reads rows directly.
        let location = |entity: &Entity| {
            self.location[entity.index as usize].expect("a live entity has a location")
        };
        snap.rows.clear();
        snap.rows
            .extend(snap.entities.iter().map(|entity| location(entity).row));
        snap.groups.clear();
        snap.order.clear();
        if set.scope.is_some() {
            // A sort, so the snapshot holds nothing in proportion to the world's archetypes.
            snap.counts = Vec::new();
            snap.order.extend(0..snap.entities.len() as u32);
            let entities = &snap.entities;
            snap.order
                .sort_unstable_by_key(|pos| (location(&entities[*pos as usize]).archetype, *pos));
            for (at, pos) in snap.order.iter().enumerate() {
                let arch = location(&entities[*pos as usize]).archetype;
                match snap.groups.last_mut() {
                    Some((last, end)) if *last == arch => *end = at as u32 + 1,
                    _ => snap.groups.push((arch, at as u32 + 1)),
                }
            }
        } else {
            // Every live entity is captured: a counting sort over the archetypes.
            snap.counts.clear();
            snap.counts.resize(self.archetypes.len(), 0);
            for entity in &snap.entities {
                snap.counts[location(entity).archetype as usize] += 1;
            }
            let mut start = 0;
            for (arch, count) in snap.counts.iter_mut().enumerate() {
                if *count > 0 {
                    snap.groups.push((arch as u32, start + *count));
                }
                let at = start;
                start += *count;
                *count = at;
            }
            snap.order.resize(snap.entities.len(), 0);
            for (pos, entity) in snap.entities.iter().enumerate() {
                let slot = &mut snap.counts[location(entity).archetype as usize];
                snap.order[*slot as usize] = pos as u32;
                *slot += 1;
            }
        }
        let view = CaptureView {
            entities: &snap.entities,
            rows: &snap.rows,
            order: &snap.order,
            groups: &snap.groups,
        };
        for (entry, column) in set.entries.iter().zip(&mut snap.columns) {
            (entry.capture)(self, &view, &mut column.values);
        }
        Ok(())
    }

    /// Puts the set's values back on the captured entities that are alive now with the
    /// captured generation, and changes nothing else.
    ///
    /// - The checks come first (the snapshot is from this world and filled); a refusal changes
    ///   nothing, and nothing after them can fail. Pending reservations are allowed: a column
    ///   restore changes no allocator state and flushes nothing.
    /// - Types go in `ComponentId` order and, within each, captured entities in ascending index
    ///   order. A value the entity holds is overwritten in place, with a changed stamp at the
    ///   current change tick and its added tick kept; a value it lacks is inserted, with both
    ///   stamps now; a value it holds that the capture lacked is removed, with a removal record
    ///   when tracked (ECS-19). The removal log is not cleared.
    /// - Captured entities dead now, or whose slot holds another generation, are skipped and
    ///   counted in [`ColumnRestore::dead`].
    /// - No entity is spawned, despawned or revived; generations, the free list, reservations,
    ///   entities outside the capture, components outside the set, the hierarchy, the guid index
    ///   and resources are untouched. Set types are never hooked, so no hook runs.
    ///
    /// Every written row is a change for `Changed`, `Added` and `changed_since`. Change stamps
    /// are not simulation state and are not rolled back: a re-simulated system does not base a
    /// simulation result on `Changed` or `Added` of a set component. An in-place write moves no
    /// row; an insert or a remove moves rows as any insert or remove does, and row order (which
    /// is iteration order) is not rolled back, so re-simulated systems do not depend on
    /// iteration order across entities. A world whose changes are replicated out does not call
    /// this. A rollback over N ticks costs one restore and N captures. Restoring twice gives the
    /// same world, apart from the second write's change stamps.
    pub fn restore_columns(&mut self, snap: &ColumnSnapshot) -> Result<ColumnRestore, EcsError> {
        match snap.world {
            None => {
                return Err(EcsError::Snapshot(
                    "rollback snapshot was never filled by a capture".into(),
                ))
            }
            Some(world) if world != self.id() => {
                return Err(EcsError::Snapshot(
                    "rollback snapshot was captured from another world".into(),
                ))
            }
            Some(_) => {}
        }
        let mut scratch = std::mem::take(&mut self.rollback_scratch);
        scratch.live.clear();
        scratch
            .live
            .extend(snap.entities.iter().map(|entity| self.is_alive(*entity)));
        let restored = scratch.live.iter().filter(|live| **live).count() as u32;
        let report = ColumnRestore {
            restored,
            dead: snap.entities.len() as u32 - restored,
        };
        let scoped = snap.scope.is_some();
        if !scoped {
            if scratch.pos_of.len() < self.generations.len() {
                scratch.pos_of.resize(self.generations.len(), NONE);
            }
            // Only live entities: a captured entity that is gone may have an index past the end,
            // after a whole-world restore that shrank the world or a `rebind` to a reserved id.
            // Live implies `index < generations.len() <= pos_of.len()`.
            for (pos, entity) in snap.entities.iter().enumerate() {
                if scratch.live[pos] {
                    scratch.pos_of[entity.index as usize] = pos as u32;
                }
            }
        }
        for column in &snap.columns {
            (column.restore)(
                self,
                &snap.entities,
                scoped,
                column.values.as_ref(),
                &mut scratch,
            );
        }
        if !scoped {
            for (pos, entity) in snap.entities.iter().enumerate() {
                if scratch.live[pos] {
                    scratch.pos_of[entity.index as usize] = NONE;
                }
            }
        }
        self.rollback_scratch = scratch;
        Ok(report)
    }

    /// The live entity at `index`, if any.
    fn live_at(&self, index: u32) -> Option<Entity> {
        let entity = Entity {
            index,
            generation: *self.generations.get(index as usize)?,
        };
        self.is_alive(entity).then_some(entity)
    }
}
