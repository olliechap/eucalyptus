//! Whole-world rollback (ECS-23): a typed copy of everything a deterministic simulation world
//! holds, taken every frame into a reused snapshot and put back exactly on a misprediction.
//!
//! A restore gives back the allocator (generations, alive bits and the free list in its
//! order), every table archetype in its creation order with its rows in their order, every
//! sparse set in its dense order, the built-in `EntityGuid`, `ChildOf` and `Children`
//! columns, the relation kinds (`Relation<R>` and `Related<R>`, ECS-13) and the resources and
//! events the set lists. So a world that rolled back and
//! re-simulated is the world that never mispredicted, iteration order included, and later
//! spawns get the captured world's ids. Column rollback (ECS-10) is `rollback.rs`.

use std::any::{Any, TypeId};
use std::sync::atomic::AtomicU32;

use crate::storage::{Column, TypedCol};
use crate::{
    ChildOf, Children, Component, ComponentId, EcsError, Entity, EntityGuid, Event, Location,
    Related, Relation, RelationKind, Resource, World, WorldId,
};

type Buffer = Box<dyn Any + Send + Sync>;

/// One component type's typed copies, for table columns and sparse sets alike.
#[derive(Clone, Copy)]
struct Ops {
    type_id: TypeId,
    type_name: &'static str,
    /// `None` for the built-in types, which every world knows without registering them.
    id_of: Option<fn(&World) -> Option<ComponentId>>,
    new_buffer: fn() -> Buffer,
    new_column: fn() -> Box<dyn Column>,
    capture: fn(&dyn Column, &mut Buffer),
    restore: fn(&mut dyn Column, &Buffer),
    bytes: fn(&Buffer) -> usize,
}

impl Ops {
    fn of<T: Component + Clone>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            id_of: Some(|world| world.component_id_of::<T>()),
            new_buffer: || Box::new(Vec::<T>::new()),
            new_column: || Box::new(TypedCol::<T>::new()),
            capture: capture_column::<T>,
            restore: restore_column::<T>,
            bytes: |buffer| {
                buffer
                    .downcast_ref::<Vec<T>>()
                    .map_or(0, |values| values.capacity() * size_of::<T>())
            },
        }
    }

    fn built_in<T: Component + Clone>() -> Self {
        Self {
            id_of: None,
            ..Self::of::<T>()
        }
    }
}

fn capture_column<T: Component + Clone>(column: &dyn Column, buffer: &mut Buffer) {
    let column = column
        .as_any()
        .downcast_ref::<TypedCol<T>>()
        .expect("a column holds its own type");
    let values = buffer
        .downcast_mut::<Vec<T>>()
        .expect("a world snapshot buffer holds its own type");
    column.clone_into_vec(values);
}

fn restore_column<T: Component + Clone>(column: &mut dyn Column, buffer: &Buffer) {
    let column = column
        .as_any_mut()
        .downcast_mut::<TypedCol<T>>()
        .expect("a column holds its own type");
    let values = buffer
        .downcast_ref::<Vec<T>>()
        .expect("a world snapshot buffer holds its own type");
    column.assign_from(values);
}

/// One resource type's typed copy.
#[derive(Clone, Copy)]
struct ResOps {
    type_id: TypeId,
    capture: fn(&World, &mut ResSnap),
    restore: fn(&mut World, &ResSnap),
    bytes: fn(&Buffer) -> usize,
}

impl ResOps {
    fn of<R: Resource + Clone>() -> Self {
        Self {
            type_id: TypeId::of::<R>(),
            capture: capture_resource::<R>,
            restore: restore_resource::<R>,
            bytes: |_| size_of::<R>(),
        }
    }
}

fn capture_resource<R: Resource + Clone>(world: &World, snap: &mut ResSnap) {
    snap.present = false;
    let Some(value) = world.resource::<R>() else {
        return;
    };
    snap.present = true;
    match snap
        .value
        .as_mut()
        .and_then(|buffer| buffer.downcast_mut::<R>())
    {
        Some(kept) => kept.clone_from(value),
        None => snap.value = Some(Box::new(value.clone())),
    }
}

fn restore_resource<R: Resource + Clone>(world: &mut World, snap: &ResSnap) {
    let captured = snap
        .value
        .as_ref()
        .and_then(|buffer| buffer.downcast_ref::<R>())
        .filter(|_| snap.present);
    match (captured, world.resource_mut::<R>()) {
        (Some(captured), Some(live)) => live.clone_from(captured),
        (Some(captured), None) => world.insert_resource(captured.clone()),
        (None, _) => {
            world.remove_resource::<R>();
        }
    }
}

/// One event type's typed copy: both buffers of the world's double-buffered queues.
#[derive(Clone, Copy)]
struct EventOps {
    type_id: TypeId,
    new_buffer: fn() -> Buffer,
    capture: fn(&[(TypeId, Buffer)], &mut Buffer),
    restore: fn(&mut Vec<(TypeId, Buffer)>, &Buffer),
    bytes: fn(&Buffer) -> usize,
}

impl EventOps {
    fn of<E: Event + Clone>() -> Self {
        Self {
            type_id: TypeId::of::<E>(),
            new_buffer: || Box::new(Vec::<E>::new()),
            capture: capture_events::<E>,
            restore: restore_events::<E>,
            bytes: |buffer| {
                buffer
                    .downcast_ref::<Vec<E>>()
                    .map_or(0, |values| values.capacity() * size_of::<E>())
            },
        }
    }
}

fn capture_events<E: Event + Clone>(queue: &[(TypeId, Buffer)], buffer: &mut Buffer) {
    let values = buffer
        .downcast_mut::<Vec<E>>()
        .expect("a world snapshot buffer holds its own type");
    let mut at = 0;
    for event in queue
        .iter()
        .filter(|(ty, _)| *ty == TypeId::of::<E>())
        .filter_map(|(_, event)| event.downcast_ref::<E>())
    {
        match values.get_mut(at) {
            Some(slot) => slot.clone_from(event),
            None => values.push(event.clone()),
        }
        at += 1;
    }
    values.truncate(at);
}

fn restore_events<E: Event + Clone>(queue: &mut Vec<(TypeId, Buffer)>, buffer: &Buffer) {
    let values = buffer
        .downcast_ref::<Vec<E>>()
        .expect("a world snapshot buffer holds its own type");
    queue.retain(|(ty, _)| *ty != TypeId::of::<E>());
    // Readers see one type's events in send order; how types interleave is not observable.
    queue.extend(
        values
            .iter()
            .map(|event| (TypeId::of::<E>(), Box::new(event.clone()) as Buffer)),
    );
}

/// What a whole-world rollback captures and restores, bound to one world: the component types a
/// world's live entities may hold (the built-in `EntityGuid`, `ChildOf` and `Children` always),
/// and the resources and events that are simulation state.
#[derive(Clone)]
pub struct WorldRollbackSet {
    world: WorldId,
    /// By `TypeId`, for lookup only: no result depends on this order.
    components: Vec<Ops>,
    resources: Vec<ResOps>,
    events: Vec<EventOps>,
}

/// Builds a [`WorldRollbackSet`]; [`Self::bind`] resolves it against a world.
#[derive(Clone, Default)]
pub struct WorldRollbackSetBuilder {
    components: Vec<Ops>,
    resources: Vec<ResOps>,
    events: Vec<EventOps>,
}

impl WorldRollbackSet {
    pub fn builder() -> WorldRollbackSetBuilder {
        WorldRollbackSetBuilder::default()
    }

    /// Whether the set copies component `T` (the built-in ones always).
    pub fn contains<T: Component>(&self) -> bool {
        self.ops(TypeId::of::<T>()).is_some()
    }

    fn ops(&self, ty: TypeId) -> Option<&Ops> {
        self.components
            .binary_search_by_key(&ty, |ops| ops.type_id)
            .ok()
            .map(|at| &self.components[at])
    }

    /// The first component type a live entity holds that the set does not copy.
    fn unlisted(&self, world: &World) -> Option<TypeId> {
        let tables = world
            .archetypes
            .iter()
            .filter(|arch| !arch.entities.is_empty())
            .flat_map(|arch| arch.signature.iter().copied());
        let sparse = world
            .sparse
            .iter()
            .filter(|(_, set)| !set.dense_indices().is_empty())
            .map(|(ty, _)| *ty);
        tables.chain(sparse).find(|ty| self.ops(*ty).is_none())
    }
}

impl WorldRollbackSetBuilder {
    /// Adds component `T`. Every component type a live entity holds at a capture must be in the
    /// set: a capture refuses a world holding one that is not. Values are copied with `Clone`,
    /// through `clone_from` into reused buffers, so a `Copy` type costs a copy and a type with
    /// heap data keeps its buffers across captures (`derive(Clone)` does not forward
    /// `clone_from`: implement it by hand to keep them). `EntityGuid`, `ChildOf` and `Children`
    /// are always in the set.
    pub fn with<T: Component + Clone>(mut self) -> Self {
        self.components.push(Ops::of::<T>());
        self
    }

    /// Adds relation kind `R` (ECS-13): both `Relation<R>` and its reverse index `Related<R>`,
    /// as built-in types, so neither needs registering. A capture refuses a world whose live
    /// entities hold a kind the set does not list. A restore copies both exactly and runs no
    /// hook.
    pub fn relation<R: RelationKind>(mut self) -> Self {
        self.components.push(Ops::built_in::<Relation<R>>());
        self.components.push(Ops::built_in::<Related<R>>());
        self
    }

    /// Adds resource `R`: a capture copies it, or notes it absent, and a restore puts it back or
    /// removes it. Resources the set does not list are left alone, so handles and the session's
    /// own state (inputs, the job pool) survive a rollback. `GuidMinter` is not `Clone` and
    /// cannot be listed: a rollback world does not mint (module spec item 20).
    pub fn resource<R: Resource + Clone>(mut self) -> Self {
        self.resources.push(ResOps::of::<R>());
        self
    }

    /// Adds event type `E`: a capture copies both of its queues (last run's events and those
    /// sent since), and a restore puts them back. Event types the set does not list are left
    /// alone.
    pub fn event<E: Event + Clone>(mut self) -> Self {
        self.events.push(EventOps::of::<E>());
        self
    }

    /// Resolves the set against `world`: refuses a component type `world` has not registered,
    /// naming it, and drops duplicates.
    pub fn bind(self, world: &World) -> Result<WorldRollbackSet, EcsError> {
        let mut components = vec![
            Ops::built_in::<EntityGuid>(),
            Ops::built_in::<ChildOf>(),
            Ops::built_in::<Children>(),
        ];
        for ops in self.components {
            if components.iter().any(|kept| kept.type_id == ops.type_id) {
                continue;
            }
            // Relation kinds are built in: a world knows them without registering them.
            if let Some(id_of) = ops.id_of {
                id_of(world).ok_or_else(|| {
                    EcsError::Snapshot(format!(
                        "world rollback set: `{}` is not registered in this world",
                        ops.type_name
                    ))
                })?;
            }
            components.push(ops);
        }
        components.sort_by_key(|ops| ops.type_id);
        let mut resources = self.resources;
        resources.sort_by_key(|ops| ops.type_id);
        resources.dedup_by_key(|ops| ops.type_id);
        let mut events = self.events;
        events.sort_by_key(|ops| ops.type_id);
        events.dedup_by_key(|ops| ops.type_id);
        Ok(WorldRollbackSet {
            world: world.id(),
            components,
            resources,
            events,
        })
    }
}

/// One table archetype as captured: its signature, its rows' entities and, when it held rows,
/// its columns at `start..start + signature.len()` of the snapshot's table columns.
#[derive(Default)]
struct ArchSnap {
    signature: Vec<TypeId>,
    entities: Vec<Entity>,
    start: u32,
}

struct ColSnap {
    ops: Ops,
    values: Buffer,
    added: Vec<u32>,
}

struct SparseSnap {
    ops: Ops,
    dense: Vec<u32>,
    values: Buffer,
    added: Vec<u32>,
}

#[derive(Default)]
struct ResSnap {
    type_id: Option<TypeId>,
    restore: Option<fn(&mut World, &ResSnap)>,
    bytes: Option<fn(&Buffer) -> usize>,
    present: bool,
    value: Option<Buffer>,
}

struct EventSnap {
    ops: EventOps,
    read: Buffer,
    write: Buffer,
}

/// One whole-world capture. Owned and `Send + Sync`; keep a ring of them and capture into each
/// in turn with [`World::capture_world_into`], which reuses its buffers.
#[derive(Default)]
pub struct WorldSnapshot {
    world: Option<WorldId>,
    generations: Vec<u32>,
    alive: Vec<bool>,
    free: Vec<u32>,
    live: usize,
    edges: Vec<(u32, u32)>,
    archetypes: Vec<ArchSnap>,
    tables: Vec<ColSnap>,
    sparse: Vec<SparseSnap>,
    resources: Vec<ResSnap>,
    events: Vec<EventSnap>,
    /// The guid index, ascending by guid.
    guids: Vec<(u64, Entity)>,
}

impl WorldSnapshot {
    /// Empty, for a preallocated ring. A restore refuses it until a capture fills it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Live entities at the capture.
    pub fn alive_count(&self) -> usize {
        self.live
    }

    /// Bytes this snapshot holds on the heap and inline, for the history budget.
    pub fn memory_bytes(&self) -> usize {
        let vec_bytes = |cap: usize, size: usize| cap * size;
        size_of::<Self>()
            + vec_bytes(self.generations.capacity(), size_of::<u32>())
            + vec_bytes(self.alive.capacity(), size_of::<bool>())
            + vec_bytes(self.free.capacity(), size_of::<u32>())
            + vec_bytes(self.edges.capacity(), size_of::<(u32, u32)>())
            + vec_bytes(self.guids.capacity(), size_of::<(u64, Entity)>())
            + vec_bytes(self.archetypes.capacity(), size_of::<ArchSnap>())
            + self
                .archetypes
                .iter()
                .map(|arch| {
                    vec_bytes(arch.signature.capacity(), size_of::<TypeId>())
                        + vec_bytes(arch.entities.capacity(), size_of::<Entity>())
                })
                .sum::<usize>()
            + vec_bytes(self.tables.capacity(), size_of::<ColSnap>())
            + self
                .tables
                .iter()
                .map(|col| (col.ops.bytes)(&col.values) + col.added.capacity() * 4)
                .sum::<usize>()
            + vec_bytes(self.sparse.capacity(), size_of::<SparseSnap>())
            + self
                .sparse
                .iter()
                .map(|set| {
                    (set.ops.bytes)(&set.values) + (set.dense.capacity() + set.added.capacity()) * 4
                })
                .sum::<usize>()
            + vec_bytes(self.resources.capacity(), size_of::<ResSnap>())
            + self
                .resources
                .iter()
                .filter_map(|res| Some((res.bytes?)(res.value.as_ref()?)))
                .sum::<usize>()
            + vec_bytes(self.events.capacity(), size_of::<EventSnap>())
            + self
                .events
                .iter()
                .map(|events| (events.ops.bytes)(&events.read) + (events.ops.bytes)(&events.write))
                .sum::<usize>()
    }
}

/// What [`World::restore_world`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorldRestore {
    /// The allocator changed (generations, alive bits or the free list), so the world's
    /// [`World::timeline`] moved on.
    pub allocator_changed: bool,
    /// Archetypes created after the capture and dropped by the restore.
    pub archetypes_dropped: u32,
}

/// Reuses `slots[at]` when it was filled for `ty`, or puts a fresh one there.
fn slot_for<S>(
    slots: &mut Vec<S>,
    at: usize,
    ty: TypeId,
    of: impl Fn(&S) -> TypeId,
    make: impl FnOnce() -> S,
) {
    if at < slots.len() {
        if of(&slots[at]) != ty {
            slots[at] = make();
        }
    } else {
        slots.push(make());
    }
}

impl World {
    /// Captures the whole world into a new snapshot; see [`Self::capture_world_into`].
    pub fn capture_world(&self, set: &WorldRollbackSet) -> Result<WorldSnapshot, EcsError> {
        let mut snap = WorldSnapshot::new();
        self.capture_world_into(set, &mut snap)?;
        Ok(snap)
    }

    /// Captures the whole world into `snap`, reusing its buffers, so a ring captured every
    /// frame allocates nothing once the world's shape has settled. The world as of the last
    /// flush: reservations not yet flushed and deferred operations are not in it, so capture at
    /// a sync point (between ticks).
    ///
    /// Refuses, leaving `snap` as it was, a set bound to another world, and a world one of whose
    /// live entities holds a component type the set does not list, naming the type: a restore
    /// could not give that value back. For a world that holds only the deterministic
    /// simulation, with no replication sink and no netcode map into it.
    pub fn capture_world_into(
        &self,
        set: &WorldRollbackSet,
        snap: &mut WorldSnapshot,
    ) -> Result<(), EcsError> {
        if set.world != self.id() {
            return Err(EcsError::Snapshot(
                "world rollback set is bound to another world".into(),
            ));
        }
        if let Some(ty) = set.unlisted(self) {
            let relation = self.relation_type_name(ty);
            let name = self
                .registry
                .iter()
                .find(|reg| reg.type_id == ty)
                .map(|reg| reg.name)
                .or(relation.as_deref())
                .unwrap_or("an unregistered component type");
            return Err(EcsError::Snapshot(format!(
                "world rollback: live entities hold `{name}`, which the set does not list"
            )));
        }
        snap.world = Some(self.id());
        snap.generations.clone_from(&self.generations);
        snap.alive.clone_from(&self.alive);
        snap.free.clone_from(&self.free);
        snap.live = self.live;
        snap.edges.clone_from(&self.edges);
        snap.guids.clear();
        snap.guids
            .extend(self.guids.iter().map(|(guid, entity)| (*guid, *entity)));

        snap.archetypes
            .resize_with(self.archetypes.len(), ArchSnap::default);
        let mut column = 0usize;
        for (arch, kept) in self.archetypes.iter().zip(&mut snap.archetypes) {
            kept.signature.clone_from(&arch.signature);
            kept.entities.clone_from(&arch.entities);
            kept.start = column as u32;
            if arch.entities.is_empty() {
                continue;
            }
            for slot in arch.parts().1 {
                let ops = *set
                    .ops(slot.ty)
                    .expect("checked: every held type is listed");
                slot_for(
                    &mut snap.tables,
                    column,
                    slot.ty,
                    |kept| kept.ops.type_id,
                    || ColSnap {
                        ops,
                        values: (ops.new_buffer)(),
                        added: Vec::new(),
                    },
                );
                let kept = &mut snap.tables[column];
                (ops.capture)(&*slot.column, &mut kept.values);
                kept.added.clone_from(&slot.added);
                column += 1;
            }
        }
        snap.tables.truncate(column);

        let mut at = 0usize;
        for (ty, sparse) in &self.sparse {
            if sparse.dense_indices().is_empty() {
                continue;
            }
            let ops = *set.ops(*ty).expect("checked: every held type is listed");
            slot_for(
                &mut snap.sparse,
                at,
                *ty,
                |kept| kept.ops.type_id,
                || SparseSnap {
                    ops,
                    dense: Vec::new(),
                    values: (ops.new_buffer)(),
                    added: Vec::new(),
                },
            );
            let kept = &mut snap.sparse[at];
            let (_, values, _, added) = sparse.parts();
            kept.dense.clear();
            kept.dense.extend_from_slice(sparse.dense_indices());
            (ops.capture)(values, &mut kept.values);
            kept.added.clear();
            kept.added.extend_from_slice(added);
            at += 1;
        }
        snap.sparse.truncate(at);

        snap.resources
            .resize_with(set.resources.len(), ResSnap::default);
        for (ops, kept) in set.resources.iter().zip(&mut snap.resources) {
            if kept.type_id != Some(ops.type_id) {
                *kept = ResSnap {
                    type_id: Some(ops.type_id),
                    restore: Some(ops.restore),
                    bytes: Some(ops.bytes),
                    present: false,
                    value: None,
                };
            }
            (ops.capture)(self, kept);
        }

        for (at, ops) in set.events.iter().enumerate() {
            slot_for(
                &mut snap.events,
                at,
                ops.type_id,
                |kept| kept.ops.type_id,
                || EventSnap {
                    ops: *ops,
                    read: (ops.new_buffer)(),
                    write: (ops.new_buffer)(),
                },
            );
            let kept = &mut snap.events[at];
            (ops.capture)(&self.events.read, &mut kept.read);
            (ops.capture)(&self.events.write, &mut kept.write);
        }
        snap.events.truncate(set.events.len());
        Ok(())
    }

    /// Puts the world back exactly as `snap` captured it.
    ///
    /// - **Checks first.** The snapshot must be filled from this world, and no reservation or
    ///   deferred operation may be pending (their commands would write into whichever entity
    ///   the restored world gives those ids). A refusal changes nothing, and nothing after the
    ///   checks can fail.
    /// - **Ids.** Generations, alive bits and the free list come back in their order, so later
    ///   spawns and reservations give the captured world's ids. An id from the rolled-back
    ///   future can be issued again: module rule 3 holds within one timeline, and
    ///   [`Self::timeline`] moves on whenever the allocator changed.
    /// - **Layout.** Archetypes created after the capture are dropped, the captured ones keep
    ///   their order, and every row comes back in its row, sparse sets in their dense order, so
    ///   iteration order is the captured world's: a world that rolled back and re-simulated
    ///   iterates as one that never mispredicted.
    /// - **Values.** Every component through `clone_from` into the kept columns; the guid index
    ///   is rebuilt through the hook table's `reset` when it differs, and `Children` comes back
    ///   with `ChildOf`, equal to a rebuild. No hook runs.
    /// - **Change detection.** Every restored row is a change at the current change tick, and
    ///   keeps its captured added tick; the change tick is not rolled back. The removal log is
    ///   cleared, as every whole-world restore clears it.
    /// - **Resources and events** the set lists come back, or are removed when the capture had
    ///   none; others are untouched.
    ///
    /// Allocates nothing once the world's buffers have grown, apart from what it re-creates:
    /// the archetypes the window dropped are dropped again, and a heap value a window removed
    /// is cloned back. A restore of N frames back costs one restore; re-simulating them costs
    /// N ticks and N captures.
    pub fn restore_world(&mut self, snap: &WorldSnapshot) -> Result<WorldRestore, EcsError> {
        match snap.world {
            None => {
                return Err(EcsError::Snapshot(
                    "world snapshot was never filled by a capture".into(),
                ))
            }
            Some(world) if world != self.id() => {
                return Err(EcsError::Snapshot(
                    "world snapshot was captured from another world".into(),
                ))
            }
            Some(_) => {}
        }
        if *self.reserved.get_mut() != 0 {
            return Err(EcsError::Snapshot(
                "reservations pending: flush or drop them before restoring".into(),
            ));
        }
        if !self.deferred.is_empty() {
            return Err(EcsError::Snapshot(
                "deferred operations pending: restore at a sync point".into(),
            ));
        }
        let keeps_layout = self.archetypes.len() >= snap.archetypes.len()
            && self
                .archetypes
                .iter()
                .zip(&snap.archetypes)
                .all(|(arch, kept)| arch.signature == kept.signature);
        // Rebuilding the table list (after a RON restore cleared it) needs an empty column of
        // every captured type, found before anything changes.
        let rebuilt = if keeps_layout {
            None
        } else {
            let mut layout = Vec::with_capacity(snap.archetypes.len());
            for kept in &snap.archetypes {
                let mut columns = Vec::with_capacity(kept.signature.len());
                for ty in &kept.signature {
                    let column = snap
                        .tables
                        .iter()
                        .map(|col| &col.ops)
                        .chain(snap.sparse.iter().map(|set| &set.ops))
                        .find(|ops| ops.type_id == *ty)
                        .map(|ops| (ops.new_column)())
                        .or_else(|| self.prototype(*ty))
                        .ok_or_else(|| {
                            EcsError::Snapshot(
                                "world snapshot: an archetype's column type is gone from this \
                                 world"
                                    .into(),
                            )
                        })?;
                    columns.push((*ty, column));
                }
                layout.push((kept.signature.clone(), columns));
            }
            Some(layout)
        };

        // Nothing below can fail.
        let allocator_changed = self.generations != snap.generations
            || self.alive != snap.alive
            || self.free != snap.free;
        self.reset_removals();
        self.generations.clone_from(&snap.generations);
        self.alive.clone_from(&snap.alive);
        self.free.clone_from(&snap.free);
        self.live = snap.live;
        if allocator_changed {
            self.timeline += 1;
        }

        let mut dropped = 0u32;
        match rebuilt {
            None => {
                while self.archetypes.len() > snap.archetypes.len() {
                    let arch = self.archetypes.pop().expect("longer than the capture");
                    self.by_sig.remove(&arch.signature);
                    dropped += 1;
                }
                if dropped > 0 {
                    self.archetype_epoch += 1;
                }
            }
            Some(layout) => {
                self.archetypes.clear();
                self.by_sig.clear();
                for (signature, columns) in layout {
                    self.install(signature, columns);
                }
                self.archetype_epoch += 1;
            }
        }
        // A remembered move may name a table dropped above, or an edge the capture did not have.
        if dropped > 0 || self.edges != snap.edges {
            for arch in &mut self.archetypes {
                arch.forget_moves();
            }
        }
        self.edges.clone_from(&snap.edges);

        let stamp = self.stamp_now();
        for (arch, kept) in self.archetypes.iter_mut().zip(&snap.archetypes) {
            let (entities, slots) = arch.rows_mut();
            entities.clone_from(&kept.entities);
            let rows = kept.entities.len();
            for (at, slot) in slots.iter_mut().enumerate() {
                if rows == 0 {
                    slot.column.truncate_erased(0);
                    slot.added.clear();
                } else {
                    let col = &snap.tables[kept.start as usize + at];
                    debug_assert_eq!(col.ops.type_id, slot.ty);
                    (col.ops.restore)(&mut *slot.column, &col.values);
                    slot.added.clone_from(&col.added);
                }
                slot.changed.truncate(rows);
                for tick in &mut slot.changed {
                    *tick.get_mut() = stamp;
                }
                while slot.changed.len() < rows {
                    slot.changed.push(AtomicU32::new(stamp));
                }
            }
        }
        self.location.clear();
        self.location.resize(self.generations.len(), None);
        for (at, arch) in self.archetypes.iter().enumerate() {
            for (row, entity) in arch.entities.iter().enumerate() {
                self.location[entity.index as usize] = Some(Location {
                    archetype: at as u32,
                    row: row as u32,
                });
            }
        }

        for (ty, sparse) in &mut self.sparse {
            match snap.sparse.iter().find(|kept| kept.ops.type_id == *ty) {
                Some(kept) => sparse.assign(&kept.dense, &kept.added, stamp, |column| {
                    (kept.ops.restore)(column, &kept.values)
                }),
                None => sparse.empty_in_place(),
            }
        }
        for kept in &snap.sparse {
            self.sparse.entry(kept.ops.type_id).or_insert_with(|| {
                let mut sparse = crate::storage::SparseSet::new((kept.ops.new_column)());
                sparse.assign(&kept.dense, &kept.added, stamp, |column| {
                    (kept.ops.restore)(column, &kept.values)
                });
                sparse
            });
        }

        for kept in &snap.resources {
            if let Some(restore) = kept.restore {
                restore(self, kept);
            }
        }
        for kept in &snap.events {
            (kept.ops.restore)(&mut self.events.read, &kept.read);
            (kept.ops.restore)(&mut self.events.write, &kept.write);
        }

        // The guid index: kept when it already matches, else every hook forgets its state and
        // the index is rebuilt from the captured one, which equalled a scan of the holders.
        let same_guids = self.guids.len() == snap.guids.len()
            && self
                .guids
                .iter()
                .zip(&snap.guids)
                .all(|((guid, entity), kept)| (*guid, *entity) == *kept);
        if !same_guids {
            for at in 0..self.hooks.len() {
                if let Some(reset) = self.hooks[at].1.reset {
                    reset(self);
                }
            }
            self.guids.extend(snap.guids.iter().copied());
        }
        Ok(WorldRestore {
            allocator_changed,
            archetypes_dropped: dropped,
        })
    }

    /// Bumped by every restore that changes the allocator: [`Self::restore_world`] and the RON
    /// and binary restores. An `Entity` cached outside the world (UI, scripts, tools) taken
    /// under another timeline may name a different entity now, or one re-issued after a
    /// rollback; drop such caches when this moves. Starts at 0.
    pub fn timeline(&self) -> u64 {
        self.timeline
    }
}
