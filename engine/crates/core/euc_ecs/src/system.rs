//! Function systems: a system is a plain function whose parameters declare what it reads and
//! writes, and the planner reads that access instead of hand-written names (ECS-03).
//!
//! ```ignore
//! fn integrate(mut bodies: Query<(&mut Pos, &Vel)>, time: Res<Time>) {
//!     for (pos, vel) in bodies.iter_mut() {
//!         pos.0 += vel.0 * time.dt;
//!     }
//! }
//! world.add_fn_system(integrate)?;
//! ```
//!
//! Each run splits the world into a pool of columns and resources, and each parameter claims
//! the parts its access names, so the parameters hold disjoint borrows without `unsafe`. The
//! lists a run fills (the pool's, each query's claim, each system's [`Prepared`]) are kept,
//! empty, between runs, so a warm run allocates nothing (ECS-35).
//! [`Commands`] and [`EventWriter`] buffer what they are given and apply it at the schedule's
//! sync point, in system order and then in the order it was given.

use std::any::{Any, TypeId};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use crate::query::{
    recycle, Access, ClaimBuffers, Claimed, Offer, QueryData, QueryFilter, QueryIter,
    ReadOnlyQueryData,
};
use crate::schedule::{Anchor, OrderTarget, SystemSet};
use crate::{
    CommandBuffer, Component, EcsError, Entity, EntityReserver, Event, EventQueues, Location,
    QueryState, Resource, World, WorldOp,
};

/// One run's view of the world, which parameters claim their parts from.
pub struct Pool<'w> {
    /// Per archetype: its entities and the range of its columns in `columns`.
    archetypes: Vec<(&'w [Entity], std::ops::Range<usize>)>,
    columns: Vec<Offer<'w>>,
    sparse: Vec<Offer<'w>>,
    sparse_types: &'w [TypeId],
    resources: Vec<(TypeId, Option<ResSlot<'w>>)>,
    events: &'w EventQueues,
    index: EntityIndex<'w>,
    reserver: EntityReserver<'w>,
    /// Where the lists above go back to when the pool is dropped (ECS-35).
    buffers: &'w mut PoolBuffers,
}

/// A pool's lists between runs, empty and holding their allocations, kept in the world so a
/// warm run makes none (ECS-35). The `'static` is only the element types': the lists never hold
/// anything between runs.
#[derive(Default)]
pub(crate) struct PoolBuffers {
    archetypes: Vec<(&'static [Entity], std::ops::Range<usize>)>,
    columns: Vec<Offer<'static>>,
    sparse: Vec<Offer<'static>>,
    resources: Vec<(TypeId, Option<ResSlot<'static>>)>,
    /// A parallel wave's per-system slots for its prepared runs.
    prepared: Vec<Option<Prepared<'static>>>,
}

enum ResSlot<'w> {
    Shared(&'w (dyn Any + Send + Sync)),
    Unique(&'w mut (dyn Any + Send + Sync)),
}

/// Where each live entity is, for [`Query::get`].
#[derive(Clone, Copy)]
struct EntityIndex<'w> {
    location: &'w [Option<Location>],
    generations: &'w [u32],
    alive: &'w [bool],
}

impl EntityIndex<'_> {
    fn archetype_row(&self, entity: Entity) -> Option<(usize, usize)> {
        let index = entity.index() as usize;
        if !self.alive.get(index).copied().unwrap_or(false)
            || self.generations.get(index).copied() != Some(entity.generation())
        {
            return None;
        }
        let loc = (*self.location.get(index)?)?;
        Some((loc.archetype as usize, loc.row as usize))
    }
}

impl<'w> Pool<'w> {
    pub(crate) fn new(world: &'w mut World) -> Self {
        let World {
            archetypes,
            sparse,
            sparse_types,
            resources,
            events,
            location,
            generations,
            alive,
            free,
            reserved,
            pool_buffers,
            ..
        } = world;
        let mut tables = recycle(std::mem::take(&mut pool_buffers.archetypes));
        tables.reserve(archetypes.len());
        // Sized up front: at most one allocation however many columns there are (ECS-33), and
        // none once the world's lists have held this many (ECS-35).
        let mut columns = recycle(std::mem::take(&mut pool_buffers.columns));
        columns.reserve(
            archetypes
                .iter()
                .map(|archetype| archetype.parts().1.len())
                .sum(),
        );
        for archetype in archetypes.iter_mut() {
            let start = columns.len();
            let (entities, slots) = archetype.parts_mut();
            for slot in slots {
                let crate::storage::Slot {
                    ty,
                    column,
                    changed,
                    added,
                } = slot;
                columns.push(Offer::table(*ty, &mut **column, changed, added));
            }
            tables.push((entities, start..columns.len()));
        }
        let mut sets = recycle(std::mem::take(&mut pool_buffers.sparse));
        sets.extend(sparse.iter_mut().map(|(ty, set)| {
            let (index, column, changed, added) = set.parts_mut();
            Offer::sparse(*ty, index, column, changed, added)
        }));
        let mut slots = recycle(std::mem::take(&mut pool_buffers.resources));
        slots.extend(
            resources
                .iter_mut()
                .map(|(ty, value)| (*ty, Some(ResSlot::Unique(&mut **value)))),
        );
        Self {
            archetypes: tables,
            columns,
            sparse: sets,
            sparse_types,
            resources: slots,
            events,
            index: EntityIndex {
                location,
                generations,
                alive,
            },
            reserver: EntityReserver::new(free, generations, reserved),
            buffers: pool_buffers,
        }
    }

    /// `n` empty slots for a parallel wave's prepared runs, from the world's spare list.
    pub(crate) fn prepared_slots(&mut self, n: usize) -> Vec<Option<Prepared<'w>>> {
        let mut slots = recycle(std::mem::take(&mut self.buffers.prepared));
        slots.resize_with(n, || None);
        slots
    }

    /// Gives [`Self::prepared_slots`]' list back for the next wave.
    pub(crate) fn keep_prepared_slots(&mut self, slots: Vec<Option<Prepared<'w>>>) {
        self.buffers.prepared = recycle(slots);
    }

    /// The columns a query's claim plan names (see `QueryState::claim_plan`) and the sparse
    /// sets `access` needs, in lists taken from `spare` (ECS-35).
    fn claim(
        &mut self,
        (matched, counts, positions): (&[usize], &[usize], &[usize]),
        spare: ClaimBuffers,
        access: &Access,
        system: &str,
    ) -> Claimed<'w> {
        let mut claimed = spare.open(self.sparse_types);
        claimed.archetypes.reserve(matched.len());
        claimed.columns.reserve(positions.len());
        let mut positions = positions.iter();
        for (&index, &count) in matched.iter().zip(counts) {
            let (entities, range) = self.archetypes[index].clone();
            let start = claimed.columns.len();
            for &position in positions.by_ref().take(count) {
                let column = &mut self.columns[range.start + position];
                claimed.columns.extend(column.claim(access, system));
            }
            claimed
                .archetypes
                .push((index, entities, claimed.columns.len() - start));
        }
        claimed.sparse.extend(
            self.sparse
                .iter_mut()
                .filter_map(|set| set.claim(access, system)),
        );
        let sets = claimed.sparse.len();
        claimed.slots.resize_with(sets, Vec::new);
        claimed
    }

    fn resource<T: Resource>(&mut self, system: &str) -> &'w (dyn Any + Send + Sync) {
        let slot = self.resource_slot::<T>(system);
        let value: &'w (dyn Any + Send + Sync) = match slot.take() {
            Some(ResSlot::Shared(value)) => value,
            Some(ResSlot::Unique(value)) => value,
            None => panic!(
                "system {system} reads resource {} while another system writes it",
                std::any::type_name::<T>()
            ),
        };
        *slot = Some(ResSlot::Shared(value));
        value
    }

    fn resource_mut<T: Resource>(&mut self, system: &str) -> &'w mut (dyn Any + Send + Sync) {
        match self.resource_slot::<T>(system).take() {
            Some(ResSlot::Unique(value)) => value,
            _ => panic!(
                "system {system} writes resource {} while another system holds it",
                std::any::type_name::<T>()
            ),
        }
    }

    fn resource_slot<T: Resource>(&mut self, system: &str) -> &mut Option<ResSlot<'w>> {
        let ty = TypeId::of::<T>();
        match self.resources.binary_search_by_key(&ty, |(id, _)| *id) {
            Ok(position) => &mut self.resources[position].1,
            Err(_) => panic!(
                "system {system} needs resource {}, which the world does not have",
                std::any::type_name::<T>()
            ),
        }
    }
}

impl Drop for Pool<'_> {
    /// The lists go back to the world, empty, for the next run (ECS-35).
    fn drop(&mut self) {
        self.buffers.archetypes = recycle(std::mem::take(&mut self.archetypes));
        self.buffers.columns = recycle(std::mem::take(&mut self.columns));
        self.buffers.sparse = recycle(std::mem::take(&mut self.sparse));
        self.buffers.resources = recycle(std::mem::take(&mut self.resources));
    }
}

/// What a parameter is given for one run.
#[derive(Clone, Copy)]
pub struct RunInfo {
    pub system: &'static str,
    /// The change tick this run writes at.
    pub tick: u32,
}

/// One run of a function system, claimed from the pool and not yet run (ECS-35): each query's
/// columns and each resource, in parameter order, and what every parameter may read. A
/// parallel wave claims each system's on the scheduling thread, then the system's job builds
/// its parameters from it, so nothing typed or boxed crosses to the job.
pub struct Prepared<'w> {
    queries: Vec<Option<Claimed<'w>>>,
    resources: Vec<Option<ResSlot<'w>>>,
    next_query: usize,
    next_resource: usize,
    index: EntityIndex<'w>,
    events: &'w EventQueues,
    reserver: EntityReserver<'w>,
    info: RunInfo,
}

/// A system's [`Prepared`] lists between runs, empty and holding their allocations (ECS-35).
#[derive(Default)]
pub(crate) struct PreparedBuffers {
    queries: Vec<Option<Claimed<'static>>>,
    resources: Vec<Option<ResSlot<'static>>>,
}

impl<'w> Prepared<'w> {
    fn new(pool: &Pool<'w>, spare: PreparedBuffers, info: RunInfo) -> Self {
        Self {
            queries: recycle(spare.queries),
            resources: recycle(spare.resources),
            next_query: 0,
            next_resource: 0,
            index: pool.index,
            events: pool.events,
            reserver: pool.reserver,
            info,
        }
    }

    /// What the run is given: the system's name and its tick.
    pub fn info(&self) -> RunInfo {
        self.info
    }

    /// Empties the lists and gives them back to the system.
    fn close(self) -> PreparedBuffers {
        PreparedBuffers {
            queries: recycle(self.queries),
            resources: recycle(self.resources),
        }
    }

    fn take_query(&mut self) -> Claimed<'w> {
        let claimed = self.queries[self.next_query]
            .take()
            .expect("each query fetches the claim it made");
        self.next_query += 1;
        claimed
    }

    fn take_resource(&mut self) -> ResSlot<'w> {
        let slot = self.resources[self.next_resource]
            .take()
            .expect("each resource parameter fetches the claim it made");
        self.next_resource += 1;
        slot
    }
}

/// A function system's parameter: it declares its access, claims its part of the pool each run
/// and builds itself from that claim on the system's job.
///
/// The run is in two steps (ECS-35), so a parallel wave hands each job only the system and its
/// [`Prepared`] claim, with nothing boxed: [`Self::claim`] on the scheduling thread, in wave
/// order, takes this run's columns and resources from the wave's shared pool; [`Self::fetch`],
/// on the job, builds the parameter from them, in the same parameter order.
pub trait SystemParam {
    /// Kept between runs (a query's matches, a command buffer, a `Local`).
    type State: Send + 'static;
    /// `Send`, so a run's parameters may cross to another thread (ECS-04). Since ECS-35 a
    /// parallel wave builds them on the system's job, from its [`Prepared`] claim.
    type Item<'w, 's>: Send;
    fn init(world: &mut World) -> Self::State;
    fn access(access: &mut Access);
    /// Before the pool is made: refresh anything that reads the whole world.
    fn update(_state: &mut Self::State, _world: &World) {}
    /// Takes this run's part of `pool` into `prepared`. A parameter that needs nothing from the
    /// pool claims nothing.
    fn claim<'w>(
        _state: &mut Self::State,
        _pool: &mut Pool<'w>,
        _prepared: &mut Prepared<'w>,
        _info: &RunInfo,
    ) {
    }
    /// Builds the parameter from what [`Self::claim`] took.
    fn fetch<'w, 's>(
        state: &'s mut Self::State,
        prepared: &mut Prepared<'w>,
        info: &RunInfo,
    ) -> Self::Item<'w, 's>;
    /// At the sync point, in system order: apply what the run buffered.
    fn apply(_state: &mut Self::State, _world: &mut World) {}
    /// The run panicked: drop what it buffered, so half a run never applies (ECS-26).
    fn discard(_state: &mut Self::State) {}
    /// A later system panicked before this finished run's sync point: move what it buffered
    /// out, as changes that apply it, so the next run's buffer starts empty and a panic in that
    /// run cannot drop it (ECS-26; PR #706 re-review, R1).
    fn take_buffered(_state: &mut Self::State, _ops: &mut Vec<WorldOp>) {}
}

// ---------- Query ----------

/// Ties a [`Query`] to its state's borrow and its types.
type QueryMarker<'s, D, F> = PhantomData<(&'s (), fn() -> (D, F))>;

/// A typed query as a system parameter. See [`QueryState`] for `D` and `F`.
pub struct Query<'w, 's, D: QueryData, F: QueryFilter = ()> {
    claimed: Claimed<'w>,
    /// Where the claim's lists go back to, empty, when the query is dropped (ECS-35).
    home: &'s mut ClaimBuffers,
    index: EntityIndex<'w>,
    tick: u32,
    since: u32,
    _state: QueryMarker<'s, D, F>,
}

impl<'w, D: QueryData, F: QueryFilter> Query<'w, '_, D, F> {
    pub fn iter(&self) -> QueryIter<'_, 'w, D, F>
    where
        D: ReadOnlyQueryData,
    {
        self.claimed
            .iter_shared(None, self.tick, self.since)
            .expect("a whole claim always iterates")
    }

    pub fn iter_mut(&mut self) -> QueryIter<'_, 'w, D, F> {
        self.claimed
            .iter_unique(None, self.tick, self.since)
            .expect("a whole claim always iterates")
    }

    pub fn get(&self, entity: Entity) -> Option<D::Item<'_>>
    where
        D: ReadOnlyQueryData,
    {
        let (archetype, row) = self.index.archetype_row(entity)?;
        let mut iter: QueryIter<'_, 'w, D, F> =
            self.claimed
                .iter_shared(Some(archetype), self.tick, self.since)?;
        iter.at(row)
    }

    pub fn get_mut(&mut self, entity: Entity) -> Option<D::Item<'_>> {
        let (archetype, row) = self.index.archetype_row(entity)?;
        let mut iter: QueryIter<'_, 'w, D, F> =
            self.claimed
                .iter_unique(Some(archetype), self.tick, self.since)?;
        iter.at(row)
    }
}

impl<D: QueryData, F: QueryFilter> Drop for Query<'_, '_, D, F> {
    fn drop(&mut self) {
        let claimed = std::mem::replace(&mut self.claimed, ClaimBuffers::default().open(&[]));
        *self.home = claimed.close();
    }
}

impl<D, F> SystemParam for Query<'_, '_, D, F>
where
    D: QueryData + 'static,
    F: QueryFilter + 'static,
{
    type State = QueryState<D, F>;
    type Item<'w, 's> = Query<'w, 's, D, F>;

    fn init(world: &mut World) -> QueryState<D, F> {
        QueryState::new(world)
    }

    fn access(access: &mut Access) {
        D::access(access);
        F::access(access);
    }

    fn update(state: &mut QueryState<D, F>, world: &World) {
        state.refresh(world);
    }

    fn claim<'w>(
        state: &mut QueryState<D, F>,
        pool: &mut Pool<'w>,
        prepared: &mut Prepared<'w>,
        info: &RunInfo,
    ) {
        let spare = std::mem::take(state.spare());
        let claimed = pool.claim(state.claim_plan(), spare, state.access(), info.system);
        prepared.queries.push(Some(claimed));
    }

    fn fetch<'w, 's>(
        state: &'s mut QueryState<D, F>,
        prepared: &mut Prepared<'w>,
        info: &RunInfo,
    ) -> Query<'w, 's, D, F> {
        let since = state.last_run();
        state.set_last_run(info.tick);
        Query {
            claimed: prepared.take_query(),
            home: state.spare(),
            index: prepared.index,
            tick: info.tick,
            since,
            _state: PhantomData,
        }
    }
}

// ---------- resources ----------

pub struct Res<'w, T: Resource> {
    value: &'w T,
}

impl<T: Resource> Deref for Res<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T: Resource> SystemParam for Res<'_, T> {
    type State = ();
    type Item<'w, 's> = Res<'w, T>;

    fn init(_: &mut World) {}

    fn access(access: &mut Access) {
        access.read_resource::<T>();
    }

    fn claim<'w>(_: &mut (), pool: &mut Pool<'w>, prepared: &mut Prepared<'w>, info: &RunInfo) {
        let value = pool.resource::<T>(info.system);
        prepared.resources.push(Some(ResSlot::Shared(value)));
    }

    fn fetch<'w>(_: &mut (), prepared: &mut Prepared<'w>, _: &RunInfo) -> Res<'w, T> {
        let ResSlot::Shared(value) = prepared.take_resource() else {
            unreachable!("`Res` claims a shared slot");
        };
        Res {
            value: value
                .downcast_ref()
                .expect("resource stored under its type"),
        }
    }
}

pub struct ResMut<'w, T: Resource> {
    value: &'w mut T,
}

impl<T: Resource> Deref for ResMut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T: Resource> DerefMut for ResMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}

impl<T: Resource> SystemParam for ResMut<'_, T> {
    type State = ();
    type Item<'w, 's> = ResMut<'w, T>;

    fn init(_: &mut World) {}

    fn access(access: &mut Access) {
        access.write_resource::<T>();
    }

    fn claim<'w>(_: &mut (), pool: &mut Pool<'w>, prepared: &mut Prepared<'w>, info: &RunInfo) {
        let value = pool.resource_mut::<T>(info.system);
        prepared.resources.push(Some(ResSlot::Unique(value)));
    }

    fn fetch<'w>(_: &mut (), prepared: &mut Prepared<'w>, _: &RunInfo) -> ResMut<'w, T> {
        let ResSlot::Unique(value) = prepared.take_resource() else {
            unreachable!("`ResMut` claims a unique slot");
        };
        ResMut {
            value: value
                .downcast_mut()
                .expect("resource stored under its type"),
        }
    }
}

// ---------- commands ----------

/// Structural changes, buffered in the system's own [`CommandBuffer`] and applied at the
/// schedule's sync point. `Commands` reserves no entity, so systems that take it keep their
/// parallelism; a system that spawns takes [`SpawnCommands`] instead (ECS-26).
///
/// ```compile_fail
/// fn spawner(mut commands: euc_ecs::Commands) {
///     commands.spawn(); // only `SpawnCommands` reserves ids
/// }
/// ```
pub struct Commands<'w, 's> {
    buffer: &'s mut CommandBuffer,
    _world: PhantomData<&'w ()>,
}

impl Commands<'_, '_> {
    pub fn push(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.buffer.push(op);
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) {
        self.buffer.push(move |world| {
            let _ = world.insert(entity, component);
        });
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) {
        self.buffer.push(move |world| {
            let _ = world.remove::<T>(entity);
        });
    }

    pub fn despawn(&mut self, entity: Entity) {
        self.buffer.push(move |world| {
            let _ = world.despawn(entity);
        });
    }
}

impl SystemParam for Commands<'_, '_> {
    type State = CommandBuffer;
    type Item<'w, 's> = Commands<'w, 's>;

    fn init(_: &mut World) -> CommandBuffer {
        CommandBuffer::new()
    }

    fn access(_: &mut Access) {}

    fn fetch<'w, 's>(
        state: &'s mut CommandBuffer,
        _: &mut Prepared<'w>,
        _: &RunInfo,
    ) -> Commands<'w, 's> {
        Commands {
            buffer: state,
            _world: PhantomData,
        }
    }

    fn apply(state: &mut CommandBuffer, world: &mut World) {
        std::mem::take(state).apply(world);
    }

    fn discard(state: &mut CommandBuffer) {
        *state = CommandBuffer::new();
    }

    fn take_buffered(state: &mut CommandBuffer, ops: &mut Vec<WorldOp>) {
        let buffer = std::mem::take(state);
        ops.push(Box::new(move |world: &mut World| buffer.apply(world)));
    }
}

/// The world's entity allocator, as an access only: [`SpawnCommands`] declares a write to it,
/// so the planner never puts two systems that reserve ids in one parallel wave, and with
/// ECS-32's placement they reserve in schedule order in both executor modes. The pool never
/// holds it; the system graph shows it.
pub(crate) struct EntityAllocator;

/// [`Commands`] that can also reserve entities during the run (ECS-06): `spawn` returns the
/// id now, and the entity comes alive at the sync point, before any command runs. Taking it
/// declares a write to the entity allocator, so two spawning systems never share a wave and
/// Parallel mode hands out the ids Deterministic mode does (ECS-26).
pub struct SpawnCommands<'w, 's> {
    commands: Commands<'w, 's>,
    reserver: EntityReserver<'w>,
}

impl SpawnCommands<'_, '_> {
    /// Reserves an entity now, without a lock; it comes alive at the sync point, before any
    /// command runs, so later commands may insert on it (ECS-06).
    pub fn spawn(&mut self) -> Entity {
        self.reserver.reserve()
    }

    /// Reserves an entity and hands it to `build` at the sync point.
    pub fn spawn_with(
        &mut self,
        build: impl FnOnce(&mut World, Entity) + Send + 'static,
    ) -> Entity {
        let entity = self.spawn();
        self.commands.push(move |world| build(world, entity));
        entity
    }
}

impl<'w, 's> Deref for SpawnCommands<'w, 's> {
    type Target = Commands<'w, 's>;

    fn deref(&self) -> &Commands<'w, 's> {
        &self.commands
    }
}

impl DerefMut for SpawnCommands<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.commands
    }
}

impl SystemParam for SpawnCommands<'_, '_> {
    type State = CommandBuffer;
    type Item<'w, 's> = SpawnCommands<'w, 's>;

    fn init(_: &mut World) -> CommandBuffer {
        CommandBuffer::new()
    }

    fn access(access: &mut Access) {
        access.write_resource::<EntityAllocator>();
    }

    fn fetch<'w, 's>(
        state: &'s mut CommandBuffer,
        prepared: &mut Prepared<'w>,
        _: &RunInfo,
    ) -> SpawnCommands<'w, 's> {
        SpawnCommands {
            commands: Commands {
                buffer: state,
                _world: PhantomData,
            },
            reserver: prepared.reserver,
        }
    }

    fn apply(state: &mut CommandBuffer, world: &mut World) {
        std::mem::take(state).apply(world);
    }

    fn discard(state: &mut CommandBuffer) {
        *state = CommandBuffer::new();
    }

    fn take_buffered(state: &mut CommandBuffer, ops: &mut Vec<WorldOp>) {
        let buffer = std::mem::take(state);
        ops.push(Box::new(move |world: &mut World| buffer.apply(world)));
    }
}

// ---------- events ----------

/// The events sent last schedule run.
pub struct EventReader<'w, T: Event> {
    events: &'w EventQueues,
    _type: PhantomData<fn() -> T>,
}

impl<'w, T: Event> EventReader<'w, T> {
    pub fn read(&self) -> impl Iterator<Item = &'w T> + 'w + use<'w, T> {
        self.events.iter::<T>()
    }
}

impl<T: Event> SystemParam for EventReader<'_, T> {
    type State = ();
    type Item<'w, 's> = EventReader<'w, T>;

    fn init(_: &mut World) {}

    fn access(_: &mut Access) {}

    fn fetch<'w>(_: &mut (), prepared: &mut Prepared<'w>, _: &RunInfo) -> EventReader<'w, T> {
        EventReader {
            events: prepared.events,
            _type: PhantomData,
        }
    }
}

/// Events to send, queued at the sync point for the next schedule run's readers.
pub struct EventWriter<'s, T: Event> {
    queue: &'s mut Vec<T>,
}

impl<T: Event> EventWriter<'_, T> {
    pub fn send(&mut self, event: T) {
        self.queue.push(event);
    }
}

impl<T: Event> SystemParam for EventWriter<'_, T> {
    type State = Vec<T>;
    type Item<'w, 's> = EventWriter<'s, T>;

    fn init(_: &mut World) -> Vec<T> {
        Vec::new()
    }

    fn access(_: &mut Access) {}

    fn fetch<'w, 's>(
        state: &'s mut Vec<T>,
        _: &mut Prepared<'w>,
        _: &RunInfo,
    ) -> EventWriter<'s, T> {
        EventWriter { queue: state }
    }

    fn apply(state: &mut Vec<T>, world: &mut World) {
        for event in state.drain(..) {
            world.send_event(event);
        }
    }

    fn discard(state: &mut Vec<T>) {
        state.clear();
    }

    fn take_buffered(state: &mut Vec<T>, ops: &mut Vec<WorldOp>) {
        if state.is_empty() {
            return;
        }
        let events = std::mem::take(state);
        ops.push(Box::new(move |world: &mut World| {
            for event in events {
                world.send_event(event);
            }
        }));
    }
}

// ---------- local ----------

/// A value the system keeps between its runs.
pub struct Local<'s, T: Default + Send + 'static> {
    value: &'s mut T,
}

impl<T: Default + Send + 'static> Deref for Local<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T: Default + Send + 'static> DerefMut for Local<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}

impl<T: Default + Send + 'static> SystemParam for Local<'_, T> {
    type State = T;
    type Item<'w, 's> = Local<'s, T>;

    fn init(_: &mut World) -> T {
        T::default()
    }

    fn access(_: &mut Access) {}

    fn fetch<'w, 's>(state: &'s mut T, _: &mut Prepared<'w>, _: &RunInfo) -> Local<'s, T> {
        Local { value: state }
    }
}

// ---------- tuples ----------

macro_rules! tuple_param {
    ($($name:ident),*) => {
        #[allow(non_snake_case, unused_variables, clippy::unused_unit)]
        impl<$($name: SystemParam),*> SystemParam for ($($name,)*) {
            type State = ($($name::State,)*);
            type Item<'w, 's> = ($($name::Item<'w, 's>,)*);

            fn init(world: &mut World) -> Self::State {
                ($($name::init(world),)*)
            }

            fn access(access: &mut Access) {
                $($name::access(access);)*
            }

            fn update(state: &mut Self::State, world: &World) {
                let ($($name,)*) = state;
                $($name::update($name, world);)*
            }

            fn claim<'w>(
                state: &mut Self::State,
                pool: &mut Pool<'w>,
                prepared: &mut Prepared<'w>,
                info: &RunInfo,
            ) {
                let ($($name,)*) = state;
                $($name::claim($name, pool, prepared, info);)*
            }

            fn fetch<'w, 's>(
                state: &'s mut Self::State,
                prepared: &mut Prepared<'w>,
                info: &RunInfo,
            ) -> Self::Item<'w, 's> {
                let ($($name,)*) = state;
                ($($name::fetch($name, prepared, info),)*)
            }

            fn apply(state: &mut Self::State, world: &mut World) {
                let ($($name,)*) = state;
                $($name::apply($name, world);)*
            }

            fn discard(state: &mut Self::State) {
                let ($($name,)*) = state;
                $($name::discard($name);)*
            }

            fn take_buffered(state: &mut Self::State, ops: &mut Vec<WorldOp>) {
                let ($($name,)*) = state;
                $($name::take_buffered($name, ops);)*
            }
        }
    };
}

tuple_param!();
tuple_param!(P0);
tuple_param!(P0, P1);
tuple_param!(P0, P1, P2);
tuple_param!(P0, P1, P2, P3);
tuple_param!(P0, P1, P2, P3, P4);
tuple_param!(P0, P1, P2, P3, P4, P5);
tuple_param!(P0, P1, P2, P3, P4, P5, P6);
tuple_param!(P0, P1, P2, P3, P4, P5, P6, P7);
tuple_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8);

// ---------- systems ----------

/// A system's body as the world stores it.
pub(crate) trait RunSystem: Send {
    fn init(&mut self, world: &mut World);
    fn run(&mut self, world: &mut World, tick: u32);
    /// A parallel wave's first step, for every system in the wave before any runs: refresh
    /// what reads the whole world.
    fn update(&mut self, _world: &World) {}
    /// A parallel wave's second step, on the scheduling thread: claim this run's parameters
    /// from the wave's shared pool. `None` for a system that needs the whole world.
    fn prepare<'w>(&mut self, _pool: &mut Pool<'w>, _tick: u32) -> Option<Prepared<'w>> {
        None
    }
    /// The third step, on the system's job: build the parameters from what [`Self::prepare`]
    /// claimed and run the system with them. Nothing is boxed: the job holds the system and
    /// its prepared slot (ECS-35).
    fn run_prepared(&mut self, _prepared: Prepared<'_>) {
        unreachable!("only a function system prepares a run");
    }
    fn apply(&mut self, world: &mut World);
    /// The run panicked: drop what it buffered (ECS-26).
    fn discard(&mut self) {}
    /// Move what the finished run buffered out, as changes in schedule order (R1).
    fn take_buffered(&mut self, _ops: &mut Vec<WorldOp>) {}
}

struct FunctionSystem<Func, P: SystemParam> {
    func: Func,
    name: &'static str,
    state: Option<P::State>,
    /// Its [`Prepared`] lists between runs (ECS-35).
    spare: PreparedBuffers,
}

/// An exclusive system: it takes the whole world, so it conflicts with every other system.
struct ExclusiveSystem<Func> {
    func: Func,
}

impl<Func: FnMut(&mut World) + Send> RunSystem for ExclusiveSystem<Func> {
    fn init(&mut self, _: &mut World) {}

    fn run(&mut self, world: &mut World, _: u32) {
        (self.func)(world);
    }

    fn apply(&mut self, _: &mut World) {}
}

/// A system ready to add: its name, its access (`None` for an exclusive system) and its body.
pub struct System {
    pub(crate) name: &'static str,
    pub(crate) access: Option<Access>,
    pub(crate) anchors: Vec<Anchor>,
    pub(crate) sets: Vec<SystemSet>,
    pub(crate) body: Box<dyn RunSystem>,
}

impl System {
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// What the parameters read and write; `None` for an exclusive system.
    pub fn access(&self) -> Option<&Access> {
        self.access.as_ref()
    }

    /// Renames the system, for ordering and the system graph.
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = name;
        self
    }

    /// Runs before the system named `name`. Each call adds an anchor (ECS-12a).
    pub fn before(mut self, name: &'static str) -> Self {
        self.anchors.push(Anchor::Before(OrderTarget::System(name)));
        self
    }

    /// Runs after the system named `name`. Each call adds an anchor (ECS-12a).
    pub fn after(mut self, name: &'static str) -> Self {
        self.anchors.push(Anchor::After(OrderTarget::System(name)));
        self
    }

    /// Puts the system in `set`; it may be in any number of sets.
    pub fn in_set(mut self, set: SystemSet) -> Self {
        if !self.sets.contains(&set) {
            self.sets.push(set);
        }
        self
    }

    /// Runs before every member of `set`.
    pub fn before_set(mut self, set: SystemSet) -> Self {
        self.anchors.push(Anchor::Before(OrderTarget::Set(set)));
        self
    }

    /// Runs after every member of `set`.
    pub fn after_set(mut self, set: SystemSet) -> Self {
        self.anchors.push(Anchor::After(OrderTarget::Set(set)));
        self
    }

    /// The type that first conflicts between this system's own parameters.
    pub(crate) fn check(&self) -> Result<(), EcsError> {
        match self.access.as_ref().and_then(Access::self_conflict) {
            Some((how, ty)) => Err(EcsError::SystemConflict {
                system: self.name.to_string(),
                ty: ty.to_string(),
                how,
            }),
            None => Ok(()),
        }
    }
}

/// Turns a function, or an exclusive `FnMut(&mut World)`, into a [`System`]. `Marker` tells
/// the impls apart.
pub trait IntoSystem<Marker> {
    fn into_system(self) -> System;
}

impl IntoSystem<()> for System {
    fn into_system(self) -> System {
        self
    }
}

#[doc(hidden)]
pub struct ExclusiveMarker;

impl<Func> IntoSystem<ExclusiveMarker> for Func
where
    Func: FnMut(&mut World) + Send + 'static,
{
    fn into_system(self) -> System {
        System {
            name: short_name(std::any::type_name::<Func>()),
            access: None,
            anchors: Vec::new(),
            sets: Vec::new(),
            body: Box::new(ExclusiveSystem { func: self }),
        }
    }
}

/// A function's own name, without its module path; a closure keeps its full path.
fn short_name(full: &'static str) -> &'static str {
    if full.contains('{') {
        return full;
    }
    full.rsplit("::").next().unwrap_or(full)
}

#[doc(hidden)]
pub struct FunctionMarker;

macro_rules! function_system {
    ($($name:ident),*) => {
        #[allow(non_snake_case, unused_variables)]
        impl<Func, $($name: SystemParam + 'static),*> RunSystem for FunctionSystem<Func, ($($name,)*)>
        where
            Func: Send + 'static,
            for<'a> &'a mut Func: FnMut($($name),*) + FnMut($($name::Item<'_, '_>),*),
        {
            fn init(&mut self, world: &mut World) {
                self.state = Some(<($($name,)*) as SystemParam>::init(world));
            }

            fn run(&mut self, world: &mut World, tick: u32) {
                RunSystem::update(self, world);
                let mut pool = Pool::new(world);
                if let Some(prepared) = self.prepare(&mut pool, tick) {
                    self.run_prepared(prepared);
                }
            }

            fn update(&mut self, world: &World) {
                let state = self.state.as_mut().expect("initialised when added");
                <($($name,)*) as SystemParam>::update(state, world);
            }

            fn prepare<'w>(&mut self, pool: &mut Pool<'w>, tick: u32) -> Option<Prepared<'w>> {
                let state = self.state.as_mut().expect("initialised when added");
                let info = RunInfo { system: self.name, tick };
                let mut prepared = Prepared::new(pool, std::mem::take(&mut self.spare), info);
                <($($name,)*) as SystemParam>::claim(state, pool, &mut prepared, &info);
                Some(prepared)
            }

            fn run_prepared(&mut self, mut prepared: Prepared<'_>) {
                let state = self.state.as_mut().expect("initialised when added");
                let info = prepared.info();
                let ($($name,)*) =
                    <($($name,)*) as SystemParam>::fetch(state, &mut prepared, &info);
                // Calls through `&mut Func` so the higher-ranked bound picks the item types.
                #[allow(clippy::too_many_arguments)]
                fn call<$($name),*>(mut func: impl FnMut($($name),*), $($name: $name),*) {
                    func($($name),*);
                }
                call(&mut self.func, $($name),*);
                self.spare = prepared.close();
            }

            fn apply(&mut self, world: &mut World) {
                if let Some(state) = &mut self.state {
                    <($($name,)*) as SystemParam>::apply(state, world);
                }
            }

            fn discard(&mut self) {
                if let Some(state) = &mut self.state {
                    <($($name,)*) as SystemParam>::discard(state);
                }
            }

            fn take_buffered(&mut self, ops: &mut Vec<WorldOp>) {
                if let Some(state) = &mut self.state {
                    <($($name,)*) as SystemParam>::take_buffered(state, ops);
                }
            }
        }

        impl<Func, $($name: SystemParam + 'static),*> IntoSystem<(FunctionMarker, fn($($name,)*))> for Func
        where
            Func: Send + 'static,
            for<'a> &'a mut Func: FnMut($($name),*) + FnMut($($name::Item<'_, '_>),*),
        {
            fn into_system(self) -> System {
                let mut access = Access::new();
                <($($name,)*) as SystemParam>::access(&mut access);
                let name = short_name(std::any::type_name::<Func>());
                System {
                    name,
                    access: Some(access),
                    anchors: Vec::new(),
                    sets: Vec::new(),
                    body: Box::new(FunctionSystem::<Func, ($($name,)*)> {
                        func: self,
                        name,
                        state: None,
                        spare: PreparedBuffers::default(),
                    }),
                }
            }
        }
    };
}

function_system!();
function_system!(P0);
function_system!(P0, P1);
function_system!(P0, P1, P2);
function_system!(P0, P1, P2, P3);
function_system!(P0, P1, P2, P3, P4);
function_system!(P0, P1, P2, P3, P4, P5);
function_system!(P0, P1, P2, P3, P4, P5, P6);
function_system!(P0, P1, P2, P3, P4, P5, P6, P7);
function_system!(P0, P1, P2, P3, P4, P5, P6, P7, P8);
