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
//! the parts its access names, so the parameters hold disjoint borrows without `unsafe`.
//! [`Commands`] and [`EventWriter`] buffer what they are given and apply it at the schedule's
//! sync point, in system order and then in the order it was given.

use std::any::{Any, TypeId};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use crate::query::{Access, Claimed, Offer, QueryData, QueryFilter, QueryIter, ReadOnlyQueryData};
use crate::{
    Anchor, CommandBuffer, Component, EcsError, Entity, EntityReserver, Event, EventQueues,
    Location, QueryState, Resource, World, WorldOp,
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
            ..
        } = world;
        let mut tables = Vec::with_capacity(archetypes.len());
        // Sized up front: one allocation however many columns there are (ECS-33).
        let mut columns = Vec::with_capacity(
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
        let sparse = sparse
            .iter_mut()
            .map(|(ty, set)| {
                let (index, column, changed, added) = set.parts_mut();
                Offer::sparse(*ty, index, column, changed, added)
            })
            .collect();
        let resources = resources
            .iter_mut()
            .map(|(ty, value)| (*ty, Some(ResSlot::Unique(&mut **value))))
            .collect();
        Self {
            archetypes: tables,
            columns,
            sparse,
            sparse_types,
            resources,
            events,
            index: EntityIndex {
                location,
                generations,
                alive,
            },
            reserver: EntityReserver::new(free, generations, reserved),
        }
    }

    /// The columns of `matched` archetypes and the sparse sets that `access` needs.
    fn claim(&mut self, access: &Access, matched: &[usize], system: &str) -> Claimed<'w> {
        let mut archetypes = Vec::with_capacity(matched.len());
        // At most every column of every matched table: one allocation however many it takes.
        let mut columns = Vec::with_capacity(
            matched
                .iter()
                .map(|index| self.archetypes[*index].1.len())
                .sum(),
        );
        for &index in matched {
            let (entities, range) = self.archetypes[index].clone();
            let start = columns.len();
            for column in &mut self.columns[range] {
                columns.extend(column.claim(access, system));
            }
            archetypes.push((index, entities, columns.len() - start));
        }
        let sparse = self
            .sparse
            .iter_mut()
            .filter_map(|set| set.claim(access, system))
            .collect();
        Claimed {
            archetypes,
            columns,
            sparse,
            sparse_types: self.sparse_types,
        }
    }

    fn resource<T: Resource>(&mut self, system: &str) -> &'w T {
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
            .downcast_ref()
            .expect("resource stored under its type")
    }

    fn resource_mut<T: Resource>(&mut self, system: &str) -> &'w mut T {
        match self.resource_slot::<T>(system).take() {
            Some(ResSlot::Unique(value)) => value
                .downcast_mut()
                .expect("resource stored under its type"),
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

/// What a parameter is given for one run.
pub struct RunInfo {
    pub system: &'static str,
    /// The change tick this run writes at.
    pub tick: u32,
}

/// A function system's parameter: it declares its access and claims it from the pool each run.
pub trait SystemParam {
    /// Kept between runs (a query's matches, a command buffer, a `Local`).
    type State: Send + 'static;
    /// `Send`, so a parallel wave can hand a run's parameters to a kernel job (ECS-04).
    type Item<'w, 's>: Send;
    fn init(world: &mut World) -> Self::State;
    fn access(access: &mut Access);
    /// Before the pool is made: refresh anything that reads the whole world.
    fn update(_state: &mut Self::State, _world: &World) {}
    fn fetch<'w, 's>(
        state: &'s mut Self::State,
        pool: &mut Pool<'w>,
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

    fn fetch<'w, 's>(
        state: &'s mut QueryState<D, F>,
        pool: &mut Pool<'w>,
        info: &RunInfo,
    ) -> Query<'w, 's, D, F> {
        let since = state.last_run();
        state.set_last_run(info.tick);
        Query {
            claimed: pool.claim(state.access(), state.matched(), info.system),
            index: pool.index,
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

    fn fetch<'w>(_: &mut (), pool: &mut Pool<'w>, info: &RunInfo) -> Res<'w, T> {
        Res {
            value: pool.resource::<T>(info.system),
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

    fn fetch<'w>(_: &mut (), pool: &mut Pool<'w>, info: &RunInfo) -> ResMut<'w, T> {
        ResMut {
            value: pool.resource_mut::<T>(info.system),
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
        _: &mut Pool<'w>,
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
        pool: &mut Pool<'w>,
        _: &RunInfo,
    ) -> SpawnCommands<'w, 's> {
        SpawnCommands {
            commands: Commands {
                buffer: state,
                _world: PhantomData,
            },
            reserver: pool.reserver,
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

    fn fetch<'w>(_: &mut (), pool: &mut Pool<'w>, _: &RunInfo) -> EventReader<'w, T> {
        EventReader {
            events: pool.events,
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

    fn fetch<'w, 's>(state: &'s mut Vec<T>, _: &mut Pool<'w>, _: &RunInfo) -> EventWriter<'s, T> {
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

    fn fetch<'w, 's>(state: &'s mut T, _: &mut Pool<'w>, _: &RunInfo) -> Local<'s, T> {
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

            fn fetch<'w, 's>(
                state: &'s mut Self::State,
                pool: &mut Pool<'w>,
                info: &RunInfo,
            ) -> Self::Item<'w, 's> {
                let ($($name,)*) = state;
                ($($name::fetch($name, pool, info),)*)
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
    /// A parallel wave's second step: claim this run's parameters from the wave's shared pool
    /// and return the call, to run on a job. `None` for a system that needs the whole world.
    fn prepare<'a>(
        &'a mut self,
        _pool: &mut Pool<'a>,
        _tick: u32,
    ) -> Option<Box<dyn FnOnce() + Send + 'a>> {
        None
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
    pub(crate) anchor: Option<Anchor>,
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

    /// Runs before the system named `name`.
    pub fn before(mut self, name: &'static str) -> Self {
        self.anchor = Some(Anchor::Before(name));
        self
    }

    /// Runs after the system named `name`.
    pub fn after(mut self, name: &'static str) -> Self {
        self.anchor = Some(Anchor::After(name));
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
            anchor: None,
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
                if let Some(call) = self.prepare(&mut pool, tick) {
                    call();
                }
            }

            fn update(&mut self, world: &World) {
                let state = self.state.as_mut().expect("initialised when added");
                <($($name,)*) as SystemParam>::update(state, world);
            }

            fn prepare<'a>(
                &'a mut self,
                pool: &mut Pool<'a>,
                tick: u32,
            ) -> Option<Box<dyn FnOnce() + Send + 'a>> {
                let state = self.state.as_mut().expect("initialised when added");
                let info = RunInfo { system: self.name, tick };
                let ($($name,)*) = <($($name,)*) as SystemParam>::fetch(state, pool, &info);
                // Calls through `&mut Func` so the higher-ranked bound picks the item types.
                #[allow(clippy::too_many_arguments)]
                fn call<$($name),*>(mut func: impl FnMut($($name),*), $($name: $name),*) {
                    func($($name),*);
                }
                let func = &mut self.func;
                Some(Box::new(move || call(func, $($name),*)))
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
                    anchor: None,
                    body: Box::new(FunctionSystem::<Func, ($($name,)*)> {
                        func: self,
                        name,
                        state: None,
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
