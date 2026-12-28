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
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::bundle::{sealed::Store, Bundle};
use crate::query::{
    recycle, Access, ClaimBuffers, Claimed, ColRef, Offer, QueryData, QueryFilter, QueryIter,
    ReadOnlyQueryData,
};
use crate::schedule::{Anchor, OrderTarget, SystemSet};
use crate::storage::Column;
use crate::{
    CommandBuffer, Component, EcsError, Entity, EntityReserver, Event, EventQueues, Location,
    QueryState, Resource, World, WorldOp,
};

/// One run's world, split into the parts systems claim (ECS-03), and shared by every job of
/// the run. Each column and resource sits behind its own lock, so a part one system has given
/// back can be claimed again by a later system in the same run (ECS-12c); the claim counts
/// ([`Pool`]) are what keep claims disjoint, so no lock is ever contended.
pub(crate) struct PoolParts<'w> {
    /// Per archetype: its entities and the range of its columns in `columns`.
    archetypes: Vec<(&'w [Entity], std::ops::Range<usize>)>,
    columns: Vec<Part<'w>>,
    sparse: Vec<Part<'w>>,
    sparse_types: &'w [TypeId],
    resources: Vec<(TypeId, ResPart<'w>)>,
    events: &'w EventQueues,
    index: EntityIndex<'w>,
    reserver: EntityReserver<'w>,
    /// Where the lists above go back to when the parts are dropped (ECS-35).
    buffers: &'w mut PoolBuffers,
}

/// A pooled column: the column behind its lock, with what every claim may read.
pub(crate) struct Part<'w> {
    ty: TypeId,
    /// A sparse set's index; `None` for a table column.
    index: Option<&'w [u32]>,
    changed: &'w [AtomicU32],
    added: &'w [u32],
    column: RwLock<&'w mut dyn Column>,
    hold: Hold,
}

/// A pooled resource behind its lock.
pub(crate) struct ResPart<'w> {
    value: RwLock<&'w mut (dyn Any + Send + Sync)>,
    hold: Hold,
}

/// Who holds a pooled part: 0 nobody, [`Hold::WRITER`] one writer, otherwise that many
/// readers. Claims and give-backs run on the scheduling thread (it has `&mut Pool`), so the
/// count is only ever read and written there: `Relaxed` suffices, and the job that later
/// locks the part is ordered after the claim by the job spawn.
#[derive(Default)]
struct Hold(AtomicU32);

impl Hold {
    const WRITER: u32 = u32::MAX;

    fn get(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    fn set(&self, value: u32) {
        self.0.store(value, Ordering::Relaxed);
    }

    /// Takes the part for writing; panics, as the planner's guarantee failing, while anyone
    /// holds it.
    fn write(&self, system: &str, kind: &str, what: &str) {
        if self.get() != 0 {
            panic!("system {system} writes {kind}{what} while another system holds it");
        }
        self.set(Self::WRITER);
    }

    /// Takes the part for reading; panics while a writer holds it.
    fn read(&self, system: &str, kind: &str, what: &str) {
        let held = self.get();
        if held == Self::WRITER {
            panic!("system {system} reads {kind}{what} while another system writes it");
        }
        self.set(held + 1);
    }

    /// Gives a claim back: a writer's, or one reader's.
    fn release(&self, mode: Mode) {
        match mode {
            Mode::Write => self.set(0),
            Mode::Read => self.set(self.get().saturating_sub(1)),
            Mode::Ticks => {}
        }
    }
}

/// How a claim holds a pooled part.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// The ticks (and a sparse set's index) only; the column stays free.
    Ticks,
    Read,
    Write,
}

/// A pool's lists between runs, empty and holding their allocations, kept in the world so a
/// warm run makes none (ECS-35). The `'static` is only the element types': the lists never hold
/// anything between runs.
#[derive(Default)]
pub(crate) struct PoolBuffers {
    archetypes: Vec<(&'static [Entity], std::ops::Range<usize>)>,
    columns: Vec<Part<'static>>,
    sparse: Vec<Part<'static>>,
    resources: Vec<(TypeId, ResPart<'static>)>,
    /// A parallel wave's per-system slots for its prepared runs.
    prepared: Vec<Option<Prepared<'static, 'static>>>,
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

impl<'w> PoolParts<'w> {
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
                columns.push(Part {
                    ty: *ty,
                    index: None,
                    changed,
                    added,
                    column: RwLock::new(&mut **column),
                    hold: Hold::default(),
                });
            }
            tables.push((entities, start..columns.len()));
        }
        let mut sets = recycle(std::mem::take(&mut pool_buffers.sparse));
        sets.extend(sparse.iter_mut().map(|(ty, set)| {
            let (index, column, changed, added) = set.parts_mut();
            Part {
                ty: *ty,
                index: Some(index),
                changed,
                added,
                column: RwLock::new(column),
                hold: Hold::default(),
            }
        }));
        let mut slots = recycle(std::mem::take(&mut pool_buffers.resources));
        slots.extend(resources.iter_mut().map(|(ty, value)| {
            (
                *ty,
                ResPart {
                    value: RwLock::new(&mut **value),
                    hold: Hold::default(),
                },
            )
        }));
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

    /// The world's spare list for a parallel wave's prepared runs, empty. It comes typed
    /// `'static`, so the caller [`recycle`]s it to its pool's lifetimes, then sizes it.
    pub(crate) fn prepared_slots(&mut self) -> Vec<Option<Prepared<'static, 'static>>> {
        std::mem::take(&mut self.buffers.prepared)
    }

    /// Gives [`Self::prepared_slots`]' list back for the next wave.
    pub(crate) fn keep_prepared_slots(&mut self, slots: Vec<Option<Prepared<'static, 'static>>>) {
        self.buffers.prepared = recycle(slots);
    }

    fn resource_position<T: Resource>(&self, system: &str) -> usize {
        let ty = TypeId::of::<T>();
        match self.resources.binary_search_by_key(&ty, |(id, _)| *id) {
            Ok(position) => position,
            Err(_) => panic!(
                "system {system} needs resource {}, which the world does not have",
                std::any::type_name::<T>()
            ),
        }
    }
}

impl Drop for PoolParts<'_> {
    /// The lists go back to the world, empty, for the next run (ECS-35).
    fn drop(&mut self) {
        self.buffers.archetypes = recycle(std::mem::take(&mut self.archetypes));
        self.buffers.columns = recycle(std::mem::take(&mut self.columns));
        self.buffers.sparse = recycle(std::mem::take(&mut self.sparse));
        self.buffers.resources = recycle(std::mem::take(&mut self.resources));
    }
}

/// The scheduling thread's handle on one run's `PoolParts`: parameters claim from it, and a
/// finished system's claim goes back to it (`Pool::give_back`, ECS-12c), so a later system
/// that conflicts with it can claim the same parts in the same run.
pub struct Pool<'p, 'w> {
    parts: &'p PoolParts<'w>,
}

impl<'p, 'w> Pool<'p, 'w> {
    pub(crate) fn new(parts: &'p PoolParts<'w>) -> Self {
        Self { parts }
    }

    /// Records the columns a query's claim plan names (see `QueryState::claim_plan`) and the
    /// sparse sets `access` needs into `prepared`, holding each in the pool.
    fn claim(
        &mut self,
        (matched, counts, positions): (&[usize], &[usize], &[usize]),
        access: &Access,
        prepared: &mut Prepared<'p, 'w>,
    ) {
        let system = prepared.info.system;
        let parts = self.parts;
        let (archs, cols, sets) = (
            prepared.archs.len(),
            prepared.columns.len(),
            prepared.sparse.len(),
        );
        prepared.archs.reserve(matched.len());
        prepared.columns.reserve(positions.len());
        let mut positions = positions.iter();
        for (&index, &count) in matched.iter().zip(counts) {
            let range = parts.archetypes[index].1.clone();
            let start = prepared.columns.len();
            for &position in positions.by_ref().take(count) {
                let at = range.start + position;
                if let Some(mode) = claim_part(&parts.columns[at], access, system) {
                    prepared.columns.push((at, mode));
                }
            }
            prepared.archs.push((index, prepared.columns.len() - start));
        }
        for (at, part) in parts.sparse.iter().enumerate() {
            if let Some(mode) = claim_part(part, access, system) {
                prepared.sparse.push((at, mode));
            }
        }
        prepared.queries.push(QueryClaim {
            archs: prepared.archs.len() - archs,
            columns: prepared.columns.len() - cols,
            sparse: prepared.sparse.len() - sets,
        });
    }

    fn claim_resource<T: Resource>(&mut self, mode: Mode, prepared: &mut Prepared<'p, 'w>) {
        let system = prepared.info.system;
        let at = self.parts.resource_position::<T>(system);
        let hold = &self.parts.resources[at].1.hold;
        let name = std::any::type_name::<T>();
        match mode {
            Mode::Write => hold.write(system, "resource ", name),
            _ => hold.read(system, "resource ", name),
        }
        prepared.resources.push((at, mode));
    }

    /// Gives a finished run's claims back (ECS-12c): a writer's part is free again, and a
    /// shared part is free for a writer once its last reader has given it back. The run's
    /// leases ended with the run, so only the counts change here.
    pub(crate) fn give_back(&mut self, prepared: &mut Prepared<'p, 'w>) {
        let parts = self.parts;
        for &(at, mode) in &prepared.columns {
            parts.columns[at].hold.release(mode);
        }
        for &(at, mode) in &prepared.sparse {
            parts.sparse[at].hold.release(mode);
        }
        for &(at, mode) in &prepared.resources {
            parts.resources[at].1.hold.release(mode);
        }
        prepared.given_back = true;
    }
}

/// What a system with `access` takes from a pooled column: the column itself when it writes
/// the type, a share of it when it reads it, the ticks alone for a filter (and a sparse set's
/// index, which `With` and `Without` read). `None` when it needs nothing. Panics when the
/// column is held in a way the claim cannot share, which the planner rules out.
fn claim_part(part: &Part<'_>, access: &Access, system: &str) -> Option<Mode> {
    let ty = part.ty;
    if access.writes_type(ty) {
        part.hold.write(system, "", access.name_of(ty));
        Some(Mode::Write)
    } else if access.reads_data(ty) {
        part.hold.read(system, "", access.name_of(ty));
        Some(Mode::Read)
    } else if access.reads_ticks(ty) || part.index.is_some() {
        Some(Mode::Ticks)
    } else {
        None
    }
}

/// What a parameter is given for one run.
#[derive(Clone, Copy)]
pub struct RunInfo {
    pub system: &'static str,
    /// The change tick this run writes at.
    pub tick: u32,
}

/// One query's share of a [`Prepared`] run's lists.
#[derive(Clone, Copy)]
struct QueryClaim {
    archs: usize,
    columns: usize,
    sparse: usize,
}

/// One run of a function system, claimed from the pool and not yet run (ECS-35): each query's
/// archetypes, columns and sparse sets and each resource, in parameter order, by their places
/// in the pool, and how each is held. A parallel wave claims each system's on the scheduling
/// thread; the system's job then locks those parts, builds its parameters from them and runs
/// it. After the run the claims stay recorded here until `Pool::give_back` (ECS-12c).
pub struct Prepared<'p, 'w> {
    pool: &'p PoolParts<'w>,
    queries: Vec<QueryClaim>,
    /// Per claimed archetype: its index in the world and how many claimed columns follow.
    archs: Vec<(usize, usize)>,
    columns: Vec<(usize, Mode)>,
    sparse: Vec<(usize, Mode)>,
    resources: Vec<(usize, Mode)>,
    info: RunInfo,
    given_back: bool,
}

/// A system's [`Prepared`] lists between runs, empty and holding their allocations (ECS-35),
/// and the place its run's leases are kept in while it runs.
#[derive(Default)]
pub(crate) struct PreparedBuffers {
    queries: Vec<QueryClaim>,
    archs: Vec<(usize, usize)>,
    columns: Vec<(usize, Mode)>,
    sparse: Vec<(usize, Mode)>,
    resources: Vec<(usize, Mode)>,
    leases: Vec<LeaseSpace>,
}

impl<'p, 'w> Prepared<'p, 'w> {
    fn new(pool: &Pool<'p, 'w>, spare: &mut PreparedBuffers, info: RunInfo) -> Self {
        Self {
            pool: pool.parts,
            queries: recycle(std::mem::take(&mut spare.queries)),
            archs: recycle(std::mem::take(&mut spare.archs)),
            columns: recycle(std::mem::take(&mut spare.columns)),
            sparse: recycle(std::mem::take(&mut spare.sparse)),
            resources: recycle(std::mem::take(&mut spare.resources)),
            info,
            given_back: false,
        }
    }

    /// What the run is given: the system's name and its tick.
    pub fn info(&self) -> RunInfo {
        self.info
    }

    /// Empties the lists and gives them back to the system.
    fn close(self, spare: &mut PreparedBuffers) {
        debug_assert!(
            self.given_back,
            "a run's claims go back to the pool before it closes"
        );
        spare.queries = recycle(self.queries);
        spare.archs = recycle(self.archs);
        spare.columns = recycle(self.columns);
        spare.sparse = recycle(self.sparse);
        spare.resources = recycle(self.resources);
    }

    /// On the system's job: locks every part this run claimed to read or write, in claim
    /// order, into `leases`. The pool's counts already made the claims disjoint, so no lock is
    /// contended; a contended one is the planner's guarantee failing and panics.
    fn lease(&self, leases: &mut Vec<Lease<'p, 'w>>) {
        let pool = self.pool;
        let mut take = |part: &'p Part<'w>, mode: Mode| match mode {
            Mode::Ticks => {}
            Mode::Read => leases.push(Lease::Read(
                part.column
                    .try_read()
                    .expect("a pooled column held for reading is free"),
            )),
            Mode::Write => leases.push(Lease::Write(
                part.column
                    .try_write()
                    .expect("a pooled column held for writing is free"),
            )),
        };
        let mut columns = self.columns.iter();
        let mut sparse = self.sparse.iter();
        for query in &self.queries {
            for &(at, mode) in columns.by_ref().take(query.columns) {
                take(&pool.columns[at], mode);
            }
            for &(at, mode) in sparse.by_ref().take(query.sparse) {
                take(&pool.sparse[at], mode);
            }
        }
        for &(at, mode) in &self.resources {
            let value = &pool.resources[at].1.value;
            leases.push(match mode {
                Mode::Write => Lease::WriteRes(
                    value
                        .try_write()
                        .expect("a pooled resource held for writing is free"),
                ),
                _ => Lease::ReadRes(
                    value
                        .try_read()
                        .expect("a pooled resource held for reading is free"),
                ),
            });
        }
    }
}

/// A run's hold on one pooled part, on the system's job, for as long as the run lasts.
pub(crate) enum Lease<'p, 'w> {
    Read(RwLockReadGuard<'p, &'w mut dyn Column>),
    Write(RwLockWriteGuard<'p, &'w mut dyn Column>),
    ReadRes(RwLockReadGuard<'p, &'w mut (dyn Any + Send + Sync)>),
    WriteRes(RwLockWriteGuard<'p, &'w mut (dyn Any + Send + Sync)>),
}

/// The bytes of a [`Lease`], so a system can keep its lease list's allocation between runs:
/// a lock guard is not `Send`, and a system is (it moves to its job). Only an empty list is
/// ever kept, and [`recycle`] checks the two layouts agree.
type LeaseSpace = [usize; LEASE_WORDS];
const LEASE_WORDS: usize =
    std::mem::size_of::<Lease<'static, 'static>>() / std::mem::size_of::<usize>();

/// What [`SystemParam::fetch`] builds parameters from: the run's [`Prepared`] claim and its
/// leases, walked in parameter order. Each parameter borrows its part for the run (`'s`) and
/// no longer, so once the run ends nothing of it is left to use, and the claim goes back to
/// the pool (ECS-12c).
pub struct Fetching<'s, 'p, 'w> {
    prepared: &'s Prepared<'p, 'w>,
    /// The queries' column and sparse-set leases, in claim order.
    leases: std::slice::IterMut<'s, Lease<'p, 'w>>,
    /// The resources' leases, in claim order. [`Prepared::lease`] takes every query's leases
    /// before any resource's, while parameters fetch in their own order (a `Res` may come
    /// before a `Query`), so each kind is walked on its own.
    res_leases: std::slice::IterMut<'s, Lease<'p, 'w>>,
    next_query: usize,
    next_arch: usize,
    next_column: usize,
    next_sparse: usize,
}

impl<'s, 'p, 'w> Fetching<'s, 'p, 'w> {
    fn new(prepared: &'s Prepared<'p, 'w>, leases: &'s mut [Lease<'p, 'w>]) -> Self {
        // Every claimed resource has one lease, after all the queries' leases.
        let split = leases.len() - prepared.resources.len();
        let (columns, resources) = leases.split_at_mut(split);
        Self {
            prepared,
            leases: columns.iter_mut(),
            res_leases: resources.iter_mut(),
            next_query: 0,
            next_arch: 0,
            next_column: 0,
            next_sparse: 0,
        }
    }

    /// The next query's claim, as a [`Claimed`] view in `spare`'s lists.
    fn query(&mut self, spare: ClaimBuffers) -> Claimed<'s> {
        let pool: &'s PoolParts<'w> = self.prepared.pool;
        let claim = self.prepared.queries[self.next_query];
        self.next_query += 1;
        let mut claimed = spare.open(pool.sparse_types);
        let archs = &self.prepared.archs[self.next_arch..self.next_arch + claim.archs];
        self.next_arch += claim.archs;
        claimed.archetypes.reserve(archs.len());
        claimed.archetypes.extend(
            archs
                .iter()
                .map(|&(index, count)| (index, pool.archetypes[index].0, count)),
        );
        let columns = &self.prepared.columns[self.next_column..self.next_column + claim.columns];
        self.next_column += claim.columns;
        claimed.columns.reserve(columns.len());
        for &(at, mode) in columns {
            let column = self.column(mode);
            claimed.columns.push(view(&pool.columns[at], column));
        }
        let sparse = &self.prepared.sparse[self.next_sparse..self.next_sparse + claim.sparse];
        self.next_sparse += claim.sparse;
        for &(at, mode) in sparse {
            let column = self.column(mode);
            claimed.sparse.push(view(&pool.sparse[at], column));
        }
        let sets = claimed.sparse.len();
        claimed.slots.resize_with(sets, Vec::new);
        claimed
    }

    /// The column the next lease lends, for a claim held in `mode`.
    fn column(&mut self, mode: Mode) -> Option<ColRef<'s>> {
        match mode {
            Mode::Ticks => None,
            Mode::Read => match self.leases.next() {
                Some(Lease::Read(guard)) => Some(ColRef::Shared(&***guard)),
                _ => unreachable!("leases follow the claims"),
            },
            Mode::Write => match self.leases.next() {
                Some(Lease::Write(guard)) => Some(ColRef::Unique(&mut ***guard)),
                _ => unreachable!("leases follow the claims"),
            },
        }
    }

    fn resource<T: Resource>(&mut self) -> &'s T {
        match self.res_leases.next() {
            Some(Lease::ReadRes(guard)) => {
                let value: &'s (dyn Any + Send + Sync) = &***guard;
                value
                    .downcast_ref()
                    .expect("resource stored under its type")
            }
            _ => unreachable!("leases follow the claims"),
        }
    }

    fn resource_mut<T: Resource>(&mut self) -> &'s mut T {
        match self.res_leases.next() {
            Some(Lease::WriteRes(guard)) => {
                let value: &'s mut (dyn Any + Send + Sync) = &mut ***guard;
                value
                    .downcast_mut()
                    .expect("resource stored under its type")
            }
            _ => unreachable!("leases follow the claims"),
        }
    }

    fn index(&self) -> EntityIndex<'s> {
        self.prepared.pool.index
    }

    fn events(&self) -> &'s EventQueues {
        self.prepared.pool.events
    }

    fn reserver(&self) -> EntityReserver<'s> {
        self.prepared.pool.reserver
    }
}

/// A claimed part as an [`Offer`] for a query's iteration.
fn view<'s>(part: &'s Part<'_>, column: Option<ColRef<'s>>) -> Offer<'s> {
    Offer::view(part.ty, part.index, column, part.changed, part.added)
}

/// A function system's parameter: it declares its access, claims its part of the pool each run
/// and builds itself from that claim on the system's job.
///
/// The run is in two steps (ECS-35), so a parallel wave hands each job only the system and its
/// [`Prepared`] claim, with nothing boxed: [`Self::claim`] on the scheduling thread, in wave
/// order, records this run's columns and resources and holds them in the wave's shared pool;
/// [`Self::fetch`], on the job, borrows them for the run, in the same parameter order. The
/// parameter only borrows its claim (ECS-12c): when the run ends the claim is still the
/// [`Prepared`] run's, and goes back to the pool.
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
    /// Records this run's part of `pool` in `prepared`. A parameter that needs nothing from
    /// the pool claims nothing.
    fn claim<'p, 'w>(
        _state: &mut Self::State,
        _pool: &mut Pool<'p, 'w>,
        _prepared: &mut Prepared<'p, 'w>,
    ) {
    }
    /// Builds the parameter from what [`Self::claim`] took, borrowed for the run (`'s`).
    fn fetch<'s>(
        state: &'s mut Self::State,
        fetching: &mut Fetching<'s, '_, '_>,
        info: &RunInfo,
    ) -> Self::Item<'s, 's>;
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

    fn claim<'p, 'w>(
        state: &mut QueryState<D, F>,
        pool: &mut Pool<'p, 'w>,
        prepared: &mut Prepared<'p, 'w>,
    ) {
        pool.claim(state.claim_plan(), state.access(), prepared);
    }

    fn fetch<'s>(
        state: &'s mut QueryState<D, F>,
        fetching: &mut Fetching<'s, '_, '_>,
        info: &RunInfo,
    ) -> Query<'s, 's, D, F> {
        let since = state.last_run();
        state.set_last_run(info.tick);
        let claimed = fetching.query(std::mem::take(state.spare()));
        Query {
            claimed,
            home: state.spare(),
            index: fetching.index(),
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

    fn claim<'p, 'w>(_: &mut (), pool: &mut Pool<'p, 'w>, prepared: &mut Prepared<'p, 'w>) {
        pool.claim_resource::<T>(Mode::Read, prepared);
    }

    fn fetch<'s>(_: &'s mut (), fetching: &mut Fetching<'s, '_, '_>, _: &RunInfo) -> Res<'s, T> {
        Res {
            value: fetching.resource::<T>(),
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

    fn claim<'p, 'w>(_: &mut (), pool: &mut Pool<'p, 'w>, prepared: &mut Prepared<'p, 'w>) {
        pool.claim_resource::<T>(Mode::Write, prepared);
    }

    fn fetch<'s>(_: &'s mut (), fetching: &mut Fetching<'s, '_, '_>, _: &RunInfo) -> ResMut<'s, T> {
        ResMut {
            value: fetching.resource_mut::<T>(),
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

impl<'w, 's> Commands<'w, 's> {
    /// Commands that queue on `buffer`: a public hook's (ECS-17).
    pub(crate) fn over(buffer: &'s mut CommandBuffer) -> Self {
        Self {
            buffer,
            _world: PhantomData,
        }
    }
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

    /// [`World::insert_bundle`] at the sync point. As with an [`Self::insert`] for each
    /// component, a refused one is dropped and the rest are still inserted.
    pub fn insert_bundle<B: Bundle>(&mut self, entity: Entity, bundle: B) {
        self.buffer.push(move |world| {
            let _ = Store::store(bundle, world, entity, true);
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

    fn fetch<'s>(
        state: &'s mut CommandBuffer,
        _: &mut Fetching<'s, '_, '_>,
        _: &RunInfo,
    ) -> Commands<'s, 's> {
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

    /// Reserves an entity that gets `bundle` at the sync point ([`Commands::insert_bundle`]),
    /// in one archetype move where the bundle allows it.
    pub fn spawn_bundle<B: Bundle>(&mut self, bundle: B) -> Entity {
        let entity = self.spawn();
        self.commands.insert_bundle(entity, bundle);
        entity
    }

    /// Reserves an entity for each of `bundles` and gives them their bundles at the sync point, in
    /// one command (ECS-46). The world ends as after [`Self::spawn_bundle`] for each in turn, with
    /// the same ids. Where nothing in the bundle has a hook, is sparse or is a relation, the
    /// columns are found and grown once for all of them, so this is the way to spawn many.
    ///
    /// ```
    /// use euc_ecs::{Component, SpawnCommands, World, WorldDesc};
    /// struct Health(u32);
    /// impl Component for Health {}
    /// struct Speed(f32);
    /// impl Component for Speed {}
    /// fn crowd(mut commands: SpawnCommands) {
    ///     let made = commands.spawn_batch((0..100).map(|n| (Health(n), Speed(1.5))));
    ///     assert_eq!(made.len(), 100);
    /// }
    /// let mut world = World::new(WorldDesc::default());
    /// world.add_fn_system(crowd)?;
    /// world.run_schedule();
    /// assert_eq!(world.query::<&Health>().iter(&world).count(), 100);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn spawn_batch<B: Bundle>(&mut self, bundles: impl IntoIterator<Item = B>) -> Vec<Entity> {
        // First, so that an iterator that panics has reserved nothing.
        let bundles: Vec<B> = bundles.into_iter().collect();
        let entities: Vec<Entity> = bundles.iter().map(|_| self.reserver.reserve()).collect();
        if !entities.is_empty() {
            let spawned = entities.clone();
            self.commands
                .push(move |world| world.insert_batch(&spawned, bundles));
        }
        entities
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

    fn fetch<'s>(
        state: &'s mut CommandBuffer,
        fetching: &mut Fetching<'s, '_, '_>,
        _: &RunInfo,
    ) -> SpawnCommands<'s, 's> {
        SpawnCommands {
            commands: Commands {
                buffer: state,
                _world: PhantomData,
            },
            reserver: fetching.reserver(),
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

    fn fetch<'s>(
        _: &'s mut (),
        fetching: &mut Fetching<'s, '_, '_>,
        _: &RunInfo,
    ) -> EventReader<'s, T> {
        EventReader {
            events: fetching.events(),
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

    fn fetch<'s>(
        state: &'s mut Vec<T>,
        _: &mut Fetching<'s, '_, '_>,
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

    fn fetch<'s>(state: &'s mut T, _: &mut Fetching<'s, '_, '_>, _: &RunInfo) -> Local<'s, T> {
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

            fn claim<'p, 'w>(
                state: &mut Self::State,
                pool: &mut Pool<'p, 'w>,
                prepared: &mut Prepared<'p, 'w>,
            ) {
                let ($($name,)*) = state;
                $($name::claim($name, pool, prepared);)*
            }

            fn fetch<'s>(
                state: &'s mut Self::State,
                fetching: &mut Fetching<'s, '_, '_>,
                info: &RunInfo,
            ) -> Self::Item<'s, 's> {
                let ($($name,)*) = state;
                ($($name::fetch($name, fetching, info),)*)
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
    fn prepare<'p, 'w>(
        &mut self,
        _pool: &mut Pool<'p, 'w>,
        _tick: u32,
    ) -> Option<Prepared<'p, 'w>> {
        None
    }
    /// The third step, on the system's job: lock what [`Self::prepare`] claimed, build the
    /// parameters from it and run the system with them, then hand the claim back for
    /// [`Pool::give_back`] (ECS-12c). Nothing is boxed: the job holds the system and its
    /// prepared slot (ECS-35).
    fn run_prepared<'p, 'w>(&mut self, _prepared: Prepared<'p, 'w>) -> Prepared<'p, 'w> {
        unreachable!("only a function system prepares a run");
    }
    /// The last step, after [`Pool::give_back`]: the run's lists go back to the system.
    fn close(&mut self, _prepared: Prepared<'_, '_>) {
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
    /// The kernel priority its job runs at in a parallel run (ECS-12d).
    pub(crate) priority: euc_kernel::TaskPriority,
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

    /// The kernel priority this system's job runs at when the executor runs it on the job
    /// pool (ECS-12d); `Normal` unless set. Priority decides which ready job a worker takes
    /// first, never the order the planner gives: the world a run leaves is the same.
    pub fn priority(mut self, priority: euc_kernel::TaskPriority) -> Self {
        self.priority = priority;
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
            priority: euc_kernel::TaskPriority::Normal,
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
                let parts = PoolParts::new(world);
                let mut pool = Pool::new(&parts);
                if let Some(prepared) = self.prepare(&mut pool, tick) {
                    let mut prepared = self.run_prepared(prepared);
                    pool.give_back(&mut prepared);
                    RunSystem::close(self, prepared);
                }
            }

            fn update(&mut self, world: &World) {
                let state = self.state.as_mut().expect("initialised when added");
                <($($name,)*) as SystemParam>::update(state, world);
            }

            fn prepare<'p, 'w>(
                &mut self,
                pool: &mut Pool<'p, 'w>,
                tick: u32,
            ) -> Option<Prepared<'p, 'w>> {
                let state = self.state.as_mut().expect("initialised when added");
                let info = RunInfo { system: self.name, tick };
                let mut prepared = Prepared::new(pool, &mut self.spare, info);
                <($($name,)*) as SystemParam>::claim(state, pool, &mut prepared);
                Some(prepared)
            }

            fn run_prepared<'p, 'w>(&mut self, prepared: Prepared<'p, 'w>) -> Prepared<'p, 'w> {
                let state = self.state.as_mut().expect("initialised when added");
                let info = prepared.info();
                let mut leases: Vec<Lease<'p, 'w>> =
                    recycle(std::mem::take(&mut self.spare.leases));
                prepared.lease(&mut leases);
                {
                    let mut fetching = Fetching::new(&prepared, &mut leases);
                    let ($($name,)*) =
                        <($($name,)*) as SystemParam>::fetch(state, &mut fetching, &info);
                    // Calls through `&mut Func` so the higher-ranked bound picks the item types.
                    #[allow(clippy::too_many_arguments)]
                    fn call<$($name),*>(mut func: impl FnMut($($name),*), $($name: $name),*) {
                        func($($name),*);
                    }
                    call(&mut self.func, $($name),*);
                }
                // Unlocks every part: the parameters, which borrowed them, are gone.
                self.spare.leases = recycle(leases);
                prepared
            }

            fn close(&mut self, prepared: Prepared<'_, '_>) {
                prepared.close(&mut self.spare);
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
                    priority: euc_kernel::TaskPriority::Normal,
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

#[cfg(test)]
mod tests {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Pos(i32);
    impl Component for Pos {}

    #[derive(Default)]
    struct Score(i32);
    impl Resource for Score {}

    fn bump(mut positions: Query<&mut Pos>, mut score: ResMut<Score>) {
        for pos in positions.iter_mut() {
            pos.0 += 1;
            score.0 += 1;
        }
    }

    fn look(positions: Query<&Pos>, score: Res<Score>) {
        assert_eq!(positions.iter().count() as i32, score.0.max(2));
    }

    fn world() -> World {
        let mut world = World::new(crate::WorldDesc::default());
        world.insert_resource(Score(0));
        for x in 0..2 {
            let entity = world.spawn();
            world.insert(entity, Pos(x)).unwrap();
        }
        world
    }

    /// A system body, initialised and refreshed against `world`, as a wave holds it.
    fn body<M>(world: &mut World, system: impl IntoSystem<M>) -> Box<dyn RunSystem> {
        let mut body = system.into_system().body;
        body.init(world);
        body.update(world);
        body
    }

    #[test]
    fn a_given_back_column_is_claimed_again_in_one_pool() {
        let mut world = world();
        let mut first = body(&mut world, bump);
        let mut second = body(&mut world, bump);
        {
            let parts = PoolParts::new(&mut world);
            let mut pool = Pool::new(&parts);
            let claimed = first.prepare(&mut pool, 1).unwrap();
            let mut ran = first.run_prepared(claimed);
            pool.give_back(&mut ran);
            first.close(ran);
            // The same columns and resource, written again from the same pool.
            let claimed = second.prepare(&mut pool, 2).unwrap();
            let mut ran = second.run_prepared(claimed);
            pool.give_back(&mut ran);
            second.close(ran);
        }
        let mut query = world.query::<&Pos>();
        let mut values: Vec<i32> = query.iter(&world).map(|p| p.0).collect();
        values.sort_unstable();
        assert_eq!(values, [2, 3]);
        assert_eq!(world.resource::<Score>().unwrap().0, 4);
    }

    fn bump_resource_first(mut score: ResMut<Score>, mut positions: Query<&mut Pos>) {
        for pos in positions.iter_mut() {
            pos.0 += 1;
            score.0 += 1;
        }
    }

    fn look_resource_first(score: Res<Score>, positions: Query<(crate::Entity, &Pos)>) {
        assert_eq!(positions.iter().count() as i32, score.0.max(2));
    }

    /// A resource parameter before a query: the run's leases hold the queries' columns before
    /// the resources, and each parameter still gets its own part.
    #[test]
    fn a_resource_before_a_query_gets_its_own_lease() {
        let mut world = world();
        let mut writer = body(&mut world, bump_resource_first);
        let mut reader = body(&mut world, look_resource_first);
        {
            let parts = PoolParts::new(&mut world);
            let mut pool = Pool::new(&parts);
            let claimed = writer.prepare(&mut pool, 1).unwrap();
            let mut ran = writer.run_prepared(claimed);
            pool.give_back(&mut ran);
            writer.close(ran);
            let claimed = reader.prepare(&mut pool, 2).unwrap();
            let mut ran = reader.run_prepared(claimed);
            pool.give_back(&mut ran);
            reader.close(ran);
        }
        assert_eq!(world.resource::<Score>().unwrap().0, 2);
    }

    #[test]
    fn a_shared_claim_blocks_a_writer_until_returned() {
        let mut world = world();
        let mut readers = [body(&mut world, look), body(&mut world, look)];
        let mut writer = body(&mut world, bump);
        {
            let parts = PoolParts::new(&mut world);
            let mut pool = Pool::new(&parts);
            let mut runs: Vec<_> = readers
                .iter_mut()
                .map(|reader| reader.prepare(&mut pool, 1).unwrap())
                .collect();
            runs = runs
                .into_iter()
                .zip(readers.iter_mut())
                .map(|(run, reader)| reader.run_prepared(run))
                .collect();
            // Both readers still hold the column: a writer is refused.
            let refused = catch_unwind(AssertUnwindSafe(|| {
                writer.prepare(&mut pool, 2).map(|_| ())
            }));
            let message = refused.expect_err("a writer is refused while readers hold");
            let message = message
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert!(
                message.contains("while another system holds it"),
                "{message}"
            );
            // The refused claim took nothing; give one reader back: still refused.
            let mut first = runs.remove(0);
            pool.give_back(&mut first);
            readers[0].close(first);
            assert!(catch_unwind(AssertUnwindSafe(|| {
                writer.prepare(&mut pool, 2).map(|_| ())
            }))
            .is_err());
            // The last reader gives it back: the writer claims and runs.
            let mut last = runs.remove(0);
            pool.give_back(&mut last);
            readers[1].close(last);
            let claimed = writer.prepare(&mut pool, 3).unwrap();
            let mut ran = writer.run_prepared(claimed);
            pool.give_back(&mut ran);
            writer.close(ran);
        }
        assert_eq!(world.resource::<Score>().unwrap().0, 2);
    }
}
