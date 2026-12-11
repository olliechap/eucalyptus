//! Typed queries over archetype tables and sparse sets.
//!
//! A [`QueryState`] names the components it reads and writes in its type,
//! `QueryState<(Entity, &Position, &mut Velocity), (With<Player>, Without<Dead>)>`, caches the
//! archetypes that match and iterates their rows. Writes hand out `&mut T` without `unsafe`:
//! each matched archetype is split off the world's table list in turn, each column is handed to
//! the one query element that asked for it, and each row's element is split off the front of
//! what is left of its column.
//!
//! [`Added`] and [`Changed`] compare a row's ticks with the tick the state last iterated at,
//! using [`tick_changed`](crate::tick_changed). Each iteration runs at the world's current tick
//! and moves the tick on, so the next iteration sees every write made after this one began,
//! except the writes this one made itself.

use std::any::TypeId;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::storage::{Archetype, Chunk, Column, SparseSet, TypedCol, SPARSE_EMPTY};
use crate::{tick_changed, Component, Entity, World, WorldId};

/// Rows per [`ChunkView`] when a query reads no table column.
const DEFAULT_CHUNK_ROWS: usize = 1024;

type Named = (TypeId, &'static str);

fn named<T: 'static>() -> Named {
    (TypeId::of::<T>(), std::any::type_name::<T>())
}

fn holds(list: &[Named], ty: TypeId) -> bool {
    list.iter().any(|(id, _)| *id == ty)
}

/// Empties `buffer` and hands its allocation back as a list of another element type of the
/// same size and alignment, in practice the same type with a different lifetime. This is how a
/// list of `'w` borrows outlives the run that filled it (ECS-25, ECS-35), with no `unsafe`.
///
/// It relies on a std implementation detail, not a guarantee: `collect` of a `vec::IntoIter`
/// through `map` reuses the source allocation when the layouts agree ("in-place iteration").
/// Should that stop holding, the lists still work and only allocate again, which the pinned
/// counts in `tests/wave_alloc.rs` and `tests/param_iter_alloc.rs` catch.
pub(crate) fn recycle<T, U>(mut buffer: Vec<T>) -> Vec<U> {
    const {
        assert!(
            std::mem::size_of::<T>() == std::mem::size_of::<U>()
                && std::mem::align_of::<T>() == std::mem::align_of::<U>(),
            "a recycled list keeps its element layout"
        );
    }
    buffer.clear();
    buffer
        .into_iter()
        .map(|_| unreachable!("the buffer was emptied"))
        .collect()
}

/// What a query or system reads and writes: components and resources, by type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    reads: Vec<Named>,
    writes: Vec<Named>,
    /// Types a filter reads the ticks of. They order systems but never conflict within a query.
    filter_reads: Vec<Named>,
    res_reads: Vec<Named>,
    res_writes: Vec<Named>,
}

impl Access {
    pub fn new() -> Self {
        Self::default()
    }

    /// The same access with every type name interned by `intern`, the world's interner
    /// (SCRIPT-17, SCRIPT-23): a world keeps this copy of a system's access, so the names stay
    /// readable after a plugin library that registered the system is unloaded.
    pub(crate) fn interned(mut self, intern: fn(&'static str) -> &'static str) -> Self {
        for list in [
            &mut self.reads,
            &mut self.writes,
            &mut self.filter_reads,
            &mut self.res_reads,
            &mut self.res_writes,
        ] {
            for (_, name) in list.iter_mut() {
                *name = intern(name);
            }
        }
        self
    }

    pub fn read<T: 'static>(&mut self) {
        self.reads.push(named::<T>());
    }

    pub fn write<T: 'static>(&mut self) {
        self.writes.push(named::<T>());
    }

    pub fn filter_read<T: 'static>(&mut self) {
        self.filter_reads.push(named::<T>());
    }

    pub fn read_resource<T: 'static>(&mut self) {
        self.res_reads.push(named::<T>());
    }

    pub fn write_resource<T: 'static>(&mut self) {
        self.res_writes.push(named::<T>());
    }

    /// Adds everything `other` reads and writes.
    pub fn extend(&mut self, other: &Access) {
        self.reads.extend_from_slice(&other.reads);
        self.writes.extend_from_slice(&other.writes);
        self.filter_reads.extend_from_slice(&other.filter_reads);
        self.res_reads.extend_from_slice(&other.res_reads);
        self.res_writes.extend_from_slice(&other.res_writes);
    }

    /// Component type names read, in the order asked.
    pub fn reads(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.reads.iter().map(|(_, name)| *name)
    }

    pub fn writes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.writes.iter().map(|(_, name)| *name)
    }

    pub fn resource_reads(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.res_reads.iter().map(|(_, name)| *name)
    }

    pub fn resource_writes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.res_writes.iter().map(|(_, name)| *name)
    }

    /// Component type names a filter reads the ticks of.
    pub(crate) fn filter_read_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.filter_reads.iter().map(|(_, name)| *name)
    }

    pub(crate) fn writes_type(&self, ty: TypeId) -> bool {
        holds(&self.writes, ty)
    }

    pub(crate) fn reads_data(&self, ty: TypeId) -> bool {
        holds(&self.reads, ty)
    }

    pub(crate) fn reads_ticks(&self, ty: TypeId) -> bool {
        holds(&self.filter_reads, ty)
    }

    /// The first type one side writes and the other reads or writes.
    pub fn conflict_with(&self, other: &Access) -> Option<&'static str> {
        let hit = |writer: &Access, other: &Access| {
            let component = writer.writes.iter().find(|(ty, _)| {
                holds(&other.writes, *ty)
                    || holds(&other.reads, *ty)
                    || holds(&other.filter_reads, *ty)
            });
            let resource = writer
                .res_writes
                .iter()
                .find(|(ty, _)| holds(&other.res_writes, *ty) || holds(&other.res_reads, *ty));
            component.or(resource).map(|(_, name)| *name)
        };
        hit(self, other).or_else(|| hit(other, self))
    }

    /// The first type asked for twice where one of the two is a write: how, and the type.
    pub(crate) fn self_conflict(&self) -> Option<(String, &'static str)> {
        for (index, (ty, name)) in self.writes.iter().enumerate() {
            if holds(&self.writes[index + 1..], *ty) {
                return Some((format!("&mut {name} twice"), name));
            }
            if holds(&self.reads, *ty) {
                return Some((format!("&{name} and &mut {name} together"), name));
            }
        }
        for (index, (ty, name)) in self.res_writes.iter().enumerate() {
            if holds(&self.res_writes[index + 1..], *ty) {
                return Some((format!("ResMut<{name}> twice"), name));
            }
            if holds(&self.res_reads, *ty) {
                return Some((format!("Res<{name}> and ResMut<{name}> together"), name));
            }
        }
        None
    }

    /// The name this access knows `ty` by.
    pub(crate) fn name_of(&self, ty: TypeId) -> &'static str {
        [
            &self.writes,
            &self.reads,
            &self.filter_reads,
            &self.res_writes,
            &self.res_reads,
        ]
        .into_iter()
        .flatten()
        .find(|(id, _)| *id == ty)
        .map_or("a type", |(_, name)| *name)
    }
}

/// What a matched archetype holds, for [`QueryData::matches`].
#[doc(hidden)]
pub struct ArchInfo<'a> {
    signature: &'a [TypeId],
    sparse: &'a [TypeId],
}

impl ArchInfo<'_> {
    fn has(&self, ty: TypeId) -> bool {
        self.signature.binary_search(&ty).is_ok()
    }

    fn is_sparse(&self, ty: TypeId) -> bool {
        self.sparse.contains(&ty)
    }

    /// Holds `T` in a table, or `T` is sparse and any entity may hold it.
    fn may_hold<T: 'static>(&self) -> bool {
        let ty = TypeId::of::<T>();
        self.is_sparse(ty) || self.has(ty)
    }
}

enum ColRef<'w> {
    Shared(&'w dyn Column),
    Unique(&'w mut dyn Column),
}

/// One column handed to a query's elements: a table column when `index` is `None`, a sparse
/// set's otherwise. The first element that writes takes the column; elements that read share
/// it; everyone may read the ticks.
#[doc(hidden)]
pub struct Offer<'w> {
    ty: TypeId,
    index: Option<&'w [u32]>,
    column: Option<ColRef<'w>>,
    changed: &'w [AtomicU32],
    added: &'w [u32],
    /// For a sparse set a system's query writes: the slot buffer the query owns, which the
    /// `&mut T` fetch fills instead of taking one from the thread's pool (ECS-35).
    slots: Option<&'w mut Vec<usize>>,
}

impl<'w> Offer<'w> {
    pub(crate) fn table(
        ty: TypeId,
        column: &'w mut dyn Column,
        changed: &'w [AtomicU32],
        added: &'w [u32],
    ) -> Self {
        Self {
            ty,
            index: None,
            column: Some(ColRef::Unique(column)),
            changed,
            added,
            slots: None,
        }
    }

    pub(crate) fn sparse(
        ty: TypeId,
        index: &'w [u32],
        column: &'w mut dyn Column,
        changed: &'w [AtomicU32],
        added: &'w [u32],
    ) -> Self {
        Self {
            index: Some(index),
            ..Self::table(ty, column, changed, added)
        }
    }

    /// The same column and ticks for a shorter time, read-only.
    fn share(&self) -> Offer<'_> {
        Offer {
            ty: self.ty,
            index: self.index,
            column: self.column.as_ref().map(|column| {
                ColRef::Shared(match column {
                    ColRef::Shared(column) => *column,
                    ColRef::Unique(column) => &**column,
                })
            }),
            changed: self.changed,
            added: self.added,
            slots: None,
        }
    }

    /// The same column and ticks for a shorter time, writable if this offer is.
    fn reborrow(&mut self) -> Offer<'_> {
        Offer {
            ty: self.ty,
            index: self.index,
            column: self.column.as_mut().map(|column| match column {
                ColRef::Shared(column) => ColRef::Shared(*column),
                ColRef::Unique(column) => ColRef::Unique(&mut **column),
            }),
            changed: self.changed,
            added: self.added,
            slots: self.slots.as_deref_mut(),
        }
    }

    /// What a system with `access` takes from this pooled column: the column itself when it
    /// writes the type, a shared view when it reads it, the ticks alone for a filter (and a
    /// sparse set's index, which `With` and `Without` read). `None` when it needs nothing.
    /// Panics when the column was already given away, which the planner rules out.
    pub(crate) fn claim(&mut self, access: &Access, system: &str) -> Option<Offer<'w>> {
        let ty = self.ty;
        let column = if access.writes_type(ty) {
            match self.column.take() {
                Some(ColRef::Unique(column)) => Some(ColRef::Unique(column)),
                _ => panic!(
                    "system {system} writes {} while another system holds it",
                    access.name_of(ty)
                ),
            }
        } else if access.reads_data(ty) {
            let column: &'w dyn Column = match self.column.take() {
                Some(ColRef::Unique(column)) => column,
                Some(ColRef::Shared(column)) => column,
                None => panic!(
                    "system {system} reads {} while another system writes it",
                    access.name_of(ty)
                ),
            };
            self.column = Some(ColRef::Shared(column));
            Some(ColRef::Shared(column))
        } else if access.reads_ticks(ty) || self.index.is_some() {
            None
        } else {
            return None;
        };
        Some(Offer {
            ty,
            index: self.index,
            column,
            changed: self.changed,
            added: self.added,
            slots: None,
        })
    }

    fn is<T: 'static>(&self, sparse: bool) -> bool {
        self.ty == TypeId::of::<T>() && self.index.is_some() == sparse
    }

    fn shared<T: 'static>(&mut self) -> Option<&'w TypedCol<T>> {
        let column: &'w dyn Column = match self.column.take()? {
            ColRef::Shared(column) => column,
            ColRef::Unique(column) => column,
        };
        self.column = Some(ColRef::Shared(column));
        column.as_any().downcast_ref()
    }

    fn unique<T: 'static>(&mut self) -> Option<&'w mut TypedCol<T>> {
        match self.column.take()? {
            ColRef::Unique(column) => column.as_any_mut().downcast_mut(),
            shared => {
                self.column = Some(shared);
                None
            }
        }
    }
}

/// The data a query yields per row: [`Entity`], `&T`, `&mut T`, `Option` of any of them, and
/// tuples of up to eight.
pub trait QueryData {
    type Item<'w>;
    #[doc(hidden)]
    type Fetch<'w>;
    #[doc(hidden)]
    fn access(access: &mut Access);
    #[doc(hidden)]
    fn matches(info: &ArchInfo) -> bool;
    #[doc(hidden)]
    fn init<'w>(sparse: &[TypeId]) -> Self::Fetch<'w>;
    #[doc(hidden)]
    fn offer<'w>(fetch: &mut Self::Fetch<'w>, offer: &mut Offer<'w>);
    /// Forgets the last archetype's columns.
    #[doc(hidden)]
    fn reset_table(fetch: &mut Self::Fetch<'_>);
    #[doc(hidden)]
    fn has(fetch: &Self::Fetch<'_>, entity: Entity) -> bool;
    /// `row`s come in increasing order within an archetype.
    #[doc(hidden)]
    fn fetch<'w>(
        fetch: &mut Self::Fetch<'w>,
        row: usize,
        entity: Entity,
        tick: u32,
    ) -> Self::Item<'w>;
    /// The smallest chunk of the table columns fetched.
    #[doc(hidden)]
    fn chunk_rows(fetch: &Self::Fetch<'_>) -> Option<usize>;
}

/// Query data that only reads, so [`QueryState::iter`] can take a shared world.
pub trait ReadOnlyQueryData: QueryData {}

/// A filter on the rows a query yields: [`With`], [`Without`], [`Added`], [`Changed`], and
/// tuples of up to four, which all must pass.
pub trait QueryFilter {
    #[doc(hidden)]
    type Fetch<'w>;
    #[doc(hidden)]
    fn access(access: &mut Access);
    #[doc(hidden)]
    fn matches(info: &ArchInfo) -> bool;
    #[doc(hidden)]
    fn init<'w>(sparse: &[TypeId]) -> Self::Fetch<'w>;
    #[doc(hidden)]
    fn offer<'w>(fetch: &mut Self::Fetch<'w>, offer: &Offer<'w>);
    #[doc(hidden)]
    fn reset_table(fetch: &mut Self::Fetch<'_>);
    #[doc(hidden)]
    fn keep(fetch: &Self::Fetch<'_>, row: usize, entity: Entity, since: u32) -> bool;
}

pub struct With<T>(PhantomData<T>);
pub struct Without<T>(PhantomData<T>);
/// Rows whose `T` was added since the query last iterated.
pub struct Added<T>(PhantomData<T>);
/// Rows whose `T` was added or written through `&mut` since the query last iterated.
pub struct Changed<T>(PhantomData<T>);

fn sparse_slot(index: &[u32], entity: Entity) -> Option<usize> {
    match index.get(entity.index() as usize) {
        Some(&slot) if slot != SPARSE_EMPTY => Some(slot as usize),
        _ => None,
    }
}

// ---------- Entity ----------

impl QueryData for Entity {
    type Item<'w> = Entity;
    type Fetch<'w> = ();

    fn access(_: &mut Access) {}

    fn matches(_: &ArchInfo) -> bool {
        true
    }

    fn init<'w>(_: &[TypeId]) -> Self::Fetch<'w> {}

    fn offer<'w>(_: &mut (), _: &mut Offer<'w>) {}

    fn reset_table(_: &mut ()) {}

    fn has(_: &(), _: Entity) -> bool {
        true
    }

    fn fetch<'w>(_: &mut Self::Fetch<'w>, _: usize, entity: Entity, _: u32) -> Self::Item<'w> {
        entity
    }

    fn chunk_rows(_: &()) -> Option<usize> {
        None
    }
}

impl ReadOnlyQueryData for Entity {}

// ---------- &T ----------

#[doc(hidden)]
pub struct RefFetch<'w, T> {
    sparse: bool,
    table: Option<&'w TypedCol<T>>,
    set: Option<(&'w [u32], &'w TypedCol<T>)>,
}

impl<T: Component> QueryData for &T {
    type Item<'w> = &'w T;
    type Fetch<'w> = RefFetch<'w, T>;

    fn access(access: &mut Access) {
        access.read::<T>();
    }

    fn matches(info: &ArchInfo) -> bool {
        info.may_hold::<T>()
    }

    fn init<'w>(sparse: &[TypeId]) -> RefFetch<'w, T> {
        RefFetch {
            sparse: sparse.contains(&TypeId::of::<T>()),
            table: None,
            set: None,
        }
    }

    fn offer<'w>(fetch: &mut RefFetch<'w, T>, offer: &mut Offer<'w>) {
        if !offer.is::<T>(fetch.sparse) {
            return;
        }
        match offer.index {
            Some(index) => fetch.set = offer.shared::<T>().map(|column| (index, column)),
            None => fetch.table = offer.shared::<T>(),
        }
    }

    fn reset_table(fetch: &mut RefFetch<'_, T>) {
        fetch.table = None;
    }

    fn has(fetch: &RefFetch<'_, T>, entity: Entity) -> bool {
        if fetch.sparse {
            fetch
                .set
                .is_some_and(|(index, _)| sparse_slot(index, entity).is_some())
        } else {
            fetch.table.is_some()
        }
    }

    fn fetch<'w>(
        fetch: &mut Self::Fetch<'w>,
        row: usize,
        entity: Entity,
        _: u32,
    ) -> Self::Item<'w> {
        if let Some((index, column)) = fetch.set {
            return column.get(sparse_slot(index, entity).expect("checked by has"));
        }
        fetch.table.expect("checked by has").get(row)
    }

    fn chunk_rows(fetch: &RefFetch<'_, T>) -> Option<usize> {
        fetch.table.map(TypedCol::cap)
    }
}

impl<T: Component> ReadOnlyQueryData for &T {}

// ---------- &mut T ----------

/// Hands out `&'w mut T` for rows in increasing order from a chunked column: each row's element
/// is split off the front of what is left.
struct RowsMut<'w, T> {
    chunks: &'w mut [Chunk<T>],
    cur: &'w mut [T],
    /// The row of `cur[0]`.
    cur_row: usize,
    /// The row of the first element of `chunks[0]`.
    next_row: usize,
    cap: usize,
}

impl<'w, T> RowsMut<'w, T> {
    fn new(column: &'w mut TypedCol<T>) -> Self {
        let cap = column.cap();
        Self {
            chunks: column.chunks_mut(),
            cur: &mut [],
            cur_row: 0,
            next_row: 0,
            cap,
        }
    }

    fn take(&mut self, row: usize) -> &'w mut T {
        loop {
            if row >= self.cur_row && row - self.cur_row < self.cur.len() {
                let cur = std::mem::take(&mut self.cur);
                let (_, tail) = cur.split_at_mut(row - self.cur_row);
                let (item, rest) = tail.split_first_mut().expect("a row in range");
                self.cur = rest;
                self.cur_row = row + 1;
                return item;
            }
            let chunks = std::mem::take(&mut self.chunks);
            let (chunk, rest) = chunks
                .split_first_mut()
                .expect("rows are fetched in order and inside the column");
            self.chunks = rest;
            self.cur_row = self.next_row;
            self.next_row += chunk.len();
            self.cur = chunk.as_mut_slice();
        }
    }
}

struct SparseMut<'w, T> {
    index: &'w [u32],
    items: SparseItems<'w, T>,
    changed: &'w [AtomicU32],
    /// The slot buffer a system's query owns (ECS-35); `None` takes one from the thread's pool.
    home: Option<&'w mut Vec<usize>>,
}

/// A sparse dense column handed out row by row, in whatever slot order the entities come in
/// (ECS-25). The first row is split off the column directly, so `get_mut` is O(1) and allocates
/// nothing; a second row turns the rest into one slot list. A system's query owns that list's
/// buffer (ECS-35), so its iteration allocates nothing once it has iterated a column that long
/// on any thread; anywhere else the buffer comes from a per-thread pool.
enum SparseItems<'w, T> {
    /// Nothing taken yet.
    Whole { column: &'w mut TypedCol<T> },
    /// One slot taken: the column around it.
    One {
        before: &'w mut [Chunk<T>],
        left: &'w mut [T],
        right: &'w mut [T],
        after: &'w mut [Chunk<T>],
    },
    /// By dense slot; each one is taken once.
    Slots(Pooled<'w, T>),
    /// Between states.
    Moving,
}

impl<'w, T> SparseItems<'w, T> {
    fn take(&mut self, slot: usize, home: &mut Option<&'w mut Vec<usize>>) -> &'w mut T {
        match std::mem::replace(self, Self::Moving) {
            Self::Whole { column } => {
                let cap = column.cap();
                let (before, rest) = column.chunks_mut().split_at_mut(slot / cap);
                let (chunk, after) = rest.split_first_mut().expect("a slot inside the column");
                let (left, tail) = chunk.as_mut_slice().split_at_mut(slot % cap);
                let (item, right) = tail.split_first_mut().expect("a slot inside its chunk");
                *self = Self::One {
                    before,
                    left,
                    right,
                    after,
                };
                item
            }
            Self::One {
                before,
                left,
                right,
                after,
            } => {
                let mut slots = Pooled::take(home.take());
                let rows = |chunks: &'w mut [Chunk<T>]| {
                    chunks
                        .iter_mut()
                        .flat_map(|chunk| chunk.as_mut_slice().iter_mut().map(Some))
                };
                slots.0.extend(rows(before));
                slots.0.extend(left.iter_mut().map(Some));
                slots.0.push(None);
                slots.0.extend(right.iter_mut().map(Some));
                slots.0.extend(rows(after));
                let item = slots.0[slot].take().expect("each entity is fetched once");
                *self = Self::Slots(slots);
                item
            }
            Self::Slots(mut slots) => {
                let item = slots.0[slot].take().expect("each entity is fetched once");
                *self = Self::Slots(slots);
                item
            }
            Self::Moving => unreachable!("a fetch never runs while another is moving"),
        }
    }
}

thread_local! {
    /// Emptied slot buffers, kept for the next sparse `&mut T` iteration on this thread. Each is
    /// a `Vec` of pointer-sized items, stored as `usize` so one pool serves every type.
    static SLOT_POOL: std::cell::RefCell<Vec<Vec<usize>>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

/// The most emptied buffers a thread keeps.
const SLOT_POOL_MAX: usize = 8;

/// A slot buffer from `home` (a system query's own, ECS-35) or else from [`SLOT_POOL`], returned
/// there, emptied, when dropped. Moving a buffer between element types goes through
/// [`recycle`], an in-place `collect` of an empty `Vec`, which keeps the allocation, since every
/// element is one pointer wide; no `unsafe` is involved.
struct Pooled<'w, T>(Vec<Option<&'w mut T>>, Option<&'w mut Vec<usize>>);

impl<'w, T> Pooled<'w, T> {
    fn take(mut home: Option<&'w mut Vec<usize>>) -> Self {
        let buffer = match &mut home {
            Some(home) => std::mem::take(*home),
            None => SLOT_POOL
                .try_with(|pool| pool.borrow_mut().pop())
                .ok()
                .flatten()
                .unwrap_or_default(),
        };
        Self(recycle(buffer), home)
    }
}

impl<T> Drop for Pooled<'_, T> {
    fn drop(&mut self) {
        let slots = std::mem::take(&mut self.0);
        if let Some(home) = self.1.take() {
            *home = recycle(slots);
            return;
        }
        if slots.capacity() == 0 {
            return;
        }
        let buffer: Vec<usize> = recycle(slots);
        let _ = SLOT_POOL.try_with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() < SLOT_POOL_MAX {
                pool.push(buffer);
            }
        });
    }
}

#[doc(hidden)]
pub struct MutFetch<'w, T> {
    sparse: bool,
    table: Option<(RowsMut<'w, T>, &'w [AtomicU32])>,
    set: Option<SparseMut<'w, T>>,
}

impl<T: Component> QueryData for &mut T {
    type Item<'w> = &'w mut T;
    type Fetch<'w> = MutFetch<'w, T>;

    fn access(access: &mut Access) {
        // Every query and `Query<&mut T>` system parameter builds its access here.
        let () = crate::AssertMutable::<T>::OK;
        access.write::<T>();
    }

    fn matches(info: &ArchInfo) -> bool {
        info.may_hold::<T>()
    }

    fn init<'w>(sparse: &[TypeId]) -> MutFetch<'w, T> {
        MutFetch {
            sparse: sparse.contains(&TypeId::of::<T>()),
            table: None,
            set: None,
        }
    }

    fn offer<'w>(fetch: &mut MutFetch<'w, T>, offer: &mut Offer<'w>) {
        if !offer.is::<T>(fetch.sparse) {
            return;
        }
        let changed = offer.changed;
        let Some(column) = offer.unique::<T>() else {
            return;
        };
        match offer.index {
            // Sparse rows come in entity order, not slot order ([`SparseItems`]).
            Some(index) => {
                fetch.set = Some(SparseMut {
                    index,
                    items: SparseItems::Whole { column },
                    changed,
                    home: offer.slots.take(),
                });
            }
            None => fetch.table = Some((RowsMut::new(column), changed)),
        }
    }

    fn reset_table(fetch: &mut MutFetch<'_, T>) {
        fetch.table = None;
    }

    fn has(fetch: &MutFetch<'_, T>, entity: Entity) -> bool {
        if fetch.sparse {
            fetch
                .set
                .as_ref()
                .is_some_and(|set| sparse_slot(set.index, entity).is_some())
        } else {
            fetch.table.is_some()
        }
    }

    fn fetch<'w>(
        fetch: &mut Self::Fetch<'w>,
        row: usize,
        entity: Entity,
        tick: u32,
    ) -> Self::Item<'w> {
        if let Some(set) = &mut fetch.set {
            let slot = sparse_slot(set.index, entity).expect("checked by has");
            set.changed[slot].store(tick, Ordering::Relaxed);
            return set.items.take(slot, &mut set.home);
        }
        let (rows, changed) = fetch.table.as_mut().expect("checked by has");
        changed[row].store(tick, Ordering::Relaxed);
        rows.take(row)
    }

    fn chunk_rows(fetch: &MutFetch<'_, T>) -> Option<usize> {
        fetch.table.as_ref().map(|(rows, _)| rows.cap)
    }
}

// ---------- Option ----------

impl<D: QueryData> QueryData for Option<D> {
    type Item<'w> = Option<D::Item<'w>>;
    type Fetch<'w> = D::Fetch<'w>;

    fn access(access: &mut Access) {
        D::access(access);
    }

    fn matches(_: &ArchInfo) -> bool {
        true
    }

    fn init<'w>(sparse: &[TypeId]) -> D::Fetch<'w> {
        D::init(sparse)
    }

    fn offer<'w>(fetch: &mut D::Fetch<'w>, offer: &mut Offer<'w>) {
        D::offer(fetch, offer);
    }

    fn reset_table(fetch: &mut D::Fetch<'_>) {
        D::reset_table(fetch);
    }

    fn has(_: &D::Fetch<'_>, _: Entity) -> bool {
        true
    }

    fn fetch<'w>(
        fetch: &mut D::Fetch<'w>,
        row: usize,
        entity: Entity,
        tick: u32,
    ) -> Option<D::Item<'w>> {
        D::has(fetch, entity).then(|| D::fetch(fetch, row, entity, tick))
    }

    fn chunk_rows(fetch: &D::Fetch<'_>) -> Option<usize> {
        D::chunk_rows(fetch)
    }
}

impl<D: ReadOnlyQueryData> ReadOnlyQueryData for Option<D> {}

macro_rules! tuple_data {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        impl<$($name: QueryData),+> QueryData for ($($name,)+) {
            type Item<'w> = ($($name::Item<'w>,)+);
            type Fetch<'w> = ($($name::Fetch<'w>,)+);

            fn access(access: &mut Access) {
                $($name::access(access);)+
            }

            fn matches(info: &ArchInfo) -> bool {
                true $(&& $name::matches(info))+
            }

            fn init<'w>(sparse: &[TypeId]) -> Self::Fetch<'w> {
                ($($name::init(sparse),)+)
            }

            fn offer<'w>(fetch: &mut Self::Fetch<'w>, offer: &mut Offer<'w>) {
                let ($($name,)+) = fetch;
                $($name::offer($name, offer);)+
            }

            fn reset_table(fetch: &mut Self::Fetch<'_>) {
                let ($($name,)+) = fetch;
                $($name::reset_table($name);)+
            }

            fn has(fetch: &Self::Fetch<'_>, entity: Entity) -> bool {
                let ($($name,)+) = fetch;
                true $(&& $name::has($name, entity))+
            }

            fn fetch<'w>(
                fetch: &mut Self::Fetch<'w>,
                row: usize,
                entity: Entity,
                tick: u32,
            ) -> Self::Item<'w> {
                let ($($name,)+) = fetch;
                ($($name::fetch($name, row, entity, tick),)+)
            }

            fn chunk_rows(fetch: &Self::Fetch<'_>) -> Option<usize> {
                let ($($name,)+) = fetch;
                [$($name::chunk_rows($name)),+].into_iter().flatten().min()
            }
        }

        impl<$($name: ReadOnlyQueryData),+> ReadOnlyQueryData for ($($name,)+) {}
    };
}

tuple_data!(A);
tuple_data!(A, B);
tuple_data!(A, B, C);
tuple_data!(A, B, C, D);
tuple_data!(A, B, C, D, E);
tuple_data!(A, B, C, D, E, G);
tuple_data!(A, B, C, D, E, G, H);
tuple_data!(A, B, C, D, E, G, H, I);

// ---------- filters ----------

impl QueryFilter for () {
    type Fetch<'w> = ();

    fn access(_: &mut Access) {}

    fn matches(_: &ArchInfo) -> bool {
        true
    }

    fn init<'w>(_: &[TypeId]) -> Self::Fetch<'w> {}

    fn offer<'w>(_: &mut (), _: &Offer<'w>) {}

    fn reset_table(_: &mut ()) {}

    fn keep(_: &(), _: usize, _: Entity, _: u32) -> bool {
        true
    }
}

#[doc(hidden)]
pub struct PresenceFetch<'w> {
    sparse: bool,
    index: Option<&'w [u32]>,
}

impl PresenceFetch<'_> {
    fn new<T: 'static>(sparse: &[TypeId]) -> Self {
        Self {
            sparse: sparse.contains(&TypeId::of::<T>()),
            index: None,
        }
    }

    /// Whether the entity holds `T`, for a sparse `T`; a table `T` was settled by matching.
    fn holds(&self, entity: Entity) -> Option<bool> {
        self.sparse.then(|| {
            self.index
                .and_then(|index| sparse_slot(index, entity))
                .is_some()
        })
    }
}

impl<T: Component> QueryFilter for With<T> {
    type Fetch<'w> = PresenceFetch<'w>;

    fn access(_: &mut Access) {}

    fn matches(info: &ArchInfo) -> bool {
        info.may_hold::<T>()
    }

    fn init<'w>(sparse: &[TypeId]) -> PresenceFetch<'w> {
        PresenceFetch::new::<T>(sparse)
    }

    fn offer<'w>(fetch: &mut PresenceFetch<'w>, offer: &Offer<'w>) {
        if offer.is::<T>(true) {
            fetch.index = offer.index;
        }
    }

    fn reset_table(_: &mut PresenceFetch<'_>) {}

    fn keep(fetch: &PresenceFetch<'_>, _: usize, entity: Entity, _: u32) -> bool {
        fetch.holds(entity).unwrap_or(true)
    }
}

impl<T: Component> QueryFilter for Without<T> {
    type Fetch<'w> = PresenceFetch<'w>;

    fn access(_: &mut Access) {}

    fn matches(info: &ArchInfo) -> bool {
        let ty = TypeId::of::<T>();
        info.is_sparse(ty) || !info.has(ty)
    }

    fn init<'w>(sparse: &[TypeId]) -> PresenceFetch<'w> {
        PresenceFetch::new::<T>(sparse)
    }

    fn offer<'w>(fetch: &mut PresenceFetch<'w>, offer: &Offer<'w>) {
        if offer.is::<T>(true) {
            fetch.index = offer.index;
        }
    }

    fn reset_table(_: &mut PresenceFetch<'_>) {}

    fn keep(fetch: &PresenceFetch<'_>, _: usize, entity: Entity, _: u32) -> bool {
        !fetch.holds(entity).unwrap_or(false)
    }
}

#[doc(hidden)]
pub struct TickFetch<'w> {
    sparse: bool,
    /// The sparse index, for a sparse `T`.
    index: Option<&'w [u32]>,
    changed: &'w [AtomicU32],
    added: &'w [u32],
}

impl<'w> TickFetch<'w> {
    fn new<T: 'static>(sparse: &[TypeId]) -> Self {
        Self {
            sparse: sparse.contains(&TypeId::of::<T>()),
            index: None,
            changed: &[],
            added: &[],
        }
    }

    fn take<T: 'static>(&mut self, offer: &Offer<'w>) {
        if offer.is::<T>(self.sparse) {
            self.index = offer.index;
            self.changed = offer.changed;
            self.added = offer.added;
        }
    }

    /// Where `entity`'s ticks are: its row, or its dense slot for a sparse `T`.
    fn slot(&self, row: usize, entity: Entity) -> Option<usize> {
        if self.sparse {
            sparse_slot(self.index?, entity)
        } else {
            Some(row)
        }
    }
}

impl<T: Component> QueryFilter for Added<T> {
    type Fetch<'w> = TickFetch<'w>;

    fn access(access: &mut Access) {
        access.filter_read::<T>();
    }

    fn matches(info: &ArchInfo) -> bool {
        info.may_hold::<T>()
    }

    fn init<'w>(sparse: &[TypeId]) -> TickFetch<'w> {
        TickFetch::new::<T>(sparse)
    }

    fn offer<'w>(fetch: &mut TickFetch<'w>, offer: &Offer<'w>) {
        fetch.take::<T>(offer);
    }

    fn reset_table(fetch: &mut TickFetch<'_>) {
        if !fetch.sparse {
            fetch.added = &[];
        }
    }

    fn keep(fetch: &TickFetch<'_>, row: usize, entity: Entity, since: u32) -> bool {
        fetch
            .slot(row, entity)
            .and_then(|slot| fetch.added.get(slot))
            .is_some_and(|&stamp| tick_changed(stamp, since))
    }
}

impl<T: Component> QueryFilter for Changed<T> {
    type Fetch<'w> = TickFetch<'w>;

    fn access(access: &mut Access) {
        access.filter_read::<T>();
    }

    fn matches(info: &ArchInfo) -> bool {
        info.may_hold::<T>()
    }

    fn init<'w>(sparse: &[TypeId]) -> TickFetch<'w> {
        TickFetch::new::<T>(sparse)
    }

    fn offer<'w>(fetch: &mut TickFetch<'w>, offer: &Offer<'w>) {
        fetch.take::<T>(offer);
    }

    fn reset_table(fetch: &mut TickFetch<'_>) {
        if !fetch.sparse {
            fetch.changed = &[];
        }
    }

    fn keep(fetch: &TickFetch<'_>, row: usize, entity: Entity, since: u32) -> bool {
        fetch
            .slot(row, entity)
            .and_then(|slot| fetch.changed.get(slot))
            .is_some_and(|stamp| tick_changed(stamp.load(Ordering::Relaxed), since))
    }
}

macro_rules! tuple_filter {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        impl<$($name: QueryFilter),+> QueryFilter for ($($name,)+) {
            type Fetch<'w> = ($($name::Fetch<'w>,)+);

            fn access(access: &mut Access) {
                $($name::access(access);)+
            }

            fn matches(info: &ArchInfo) -> bool {
                true $(&& $name::matches(info))+
            }

            fn init<'w>(sparse: &[TypeId]) -> Self::Fetch<'w> {
                ($($name::init(sparse),)+)
            }

            fn offer<'w>(fetch: &mut Self::Fetch<'w>, offer: &Offer<'w>) {
                let ($($name,)+) = fetch;
                $($name::offer($name, offer);)+
            }

            fn reset_table(fetch: &mut Self::Fetch<'_>) {
                let ($($name,)+) = fetch;
                $($name::reset_table($name);)+
            }

            fn keep(fetch: &Self::Fetch<'_>, row: usize, entity: Entity, since: u32) -> bool {
                let ($($name,)+) = fetch;
                true $(&& $name::keep($name, row, entity, since))+
            }
        }
    };
}

tuple_filter!(A);
tuple_filter!(A, B);
tuple_filter!(A, B, C);
tuple_filter!(A, B, C, D);

// ---------- state and iteration ----------

/// A query's cached archetype matches and the tick it last iterated at.
pub struct QueryState<D: QueryData, F: QueryFilter = ()> {
    world: Option<WorldId>,
    epoch: u64,
    /// Archetypes checked so far.
    seen: usize,
    /// Sparse types known when the matches were made.
    sparse_seen: usize,
    /// Matching archetype indices, ascending.
    matched: Vec<usize>,
    /// Per matched archetype, how many of `claim_slots` are its (ECS-35).
    claim_counts: Vec<usize>,
    /// The positions, within each matched archetype, of the columns a system's claim takes:
    /// those the access reads, writes or filters on. Plain indices, kept between runs and
    /// extended as archetypes are matched, so a claim never scans a table (ECS-35).
    claim_slots: Vec<usize>,
    /// A system's claim lists between its runs (ECS-35).
    spare: ClaimBuffers,
    last_run: u32,
    access: Access,
    _marker: PhantomData<fn() -> (D, F)>,
}

impl<D: QueryData, F: QueryFilter> QueryState<D, F> {
    /// Panics, naming the query and the type, when the query asks for `&mut T` twice or for
    /// `&T` and `&mut T` together.
    pub fn new(world: &World) -> Self {
        let mut access = Access::new();
        D::access(&mut access);
        if let Some((conflict, _)) = access.self_conflict() {
            panic!("query {} asks for {conflict}", std::any::type_name::<D>());
        }
        F::access(&mut access);
        let mut state = Self {
            world: None,
            epoch: 0,
            seen: 0,
            sparse_seen: 0,
            matched: Vec::new(),
            claim_counts: Vec::new(),
            claim_slots: Vec::new(),
            spare: ClaimBuffers::default(),
            last_run: 0,
            access,
            _marker: PhantomData,
        };
        state.update(world);
        state
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// What a system's claim takes: the matched archetype indices (ascending), how many columns
    /// each gives, and those columns' positions in their archetypes, in order (ECS-35).
    pub(crate) fn claim_plan(&self) -> (&[usize], &[usize], &[usize]) {
        (&self.matched, &self.claim_counts, &self.claim_slots)
    }

    /// The claim lists a system's query keeps between runs.
    pub(crate) fn spare(&mut self) -> &mut ClaimBuffers {
        &mut self.spare
    }

    pub(crate) fn refresh(&mut self, world: &World) {
        self.update(world);
    }

    /// The tick [`Added`] and [`Changed`] compare against: the tick the last iteration ran at,
    /// 0 before the first.
    pub fn last_run(&self) -> u32 {
        self.last_run
    }

    pub fn set_last_run(&mut self, tick: u32) {
        self.last_run = tick;
    }

    /// Matches archetypes created since the last call, or every archetype when the world or
    /// its table layout changed.
    fn update(&mut self, world: &World) {
        let sparse = world.sparse_type_ids();
        if self.world != Some(world.id())
            || self.epoch != world.archetype_epoch()
            || self.sparse_seen != sparse.len()
        {
            self.world = Some(world.id());
            self.epoch = world.archetype_epoch();
            self.sparse_seen = sparse.len();
            self.seen = 0;
            self.matched.clear();
            self.claim_counts.clear();
            self.claim_slots.clear();
        }
        let archetypes = world.archetype_tables();
        for (index, archetype) in archetypes.iter().enumerate().skip(self.seen) {
            let info = ArchInfo {
                signature: &archetype.signature,
                sparse,
            };
            if D::matches(&info) && F::matches(&info) {
                self.matched.push(index);
                let start = self.claim_slots.len();
                let access = &self.access;
                let needed = archetype.parts().1.iter().enumerate().filter(|(_, slot)| {
                    access.writes_type(slot.ty)
                        || access.reads_data(slot.ty)
                        || access.reads_ticks(slot.ty)
                });
                self.claim_slots
                    .extend(needed.map(|(position, _)| position));
                self.claim_counts.push(self.claim_slots.len() - start);
            }
        }
        self.seen = archetypes.len();
    }

    fn begin<'w>(
        &'w mut self,
        archs: Archs<'w, 'w>,
        sparse: (Sparse<'w, 'w>, &[TypeId]),
        tick: u32,
    ) -> QueryIter<'w, 'w, D, F> {
        let since = self.last_run;
        self.last_run = tick;
        QueryIter::new(&self.matched, archs, sparse, tick, since)
    }

    /// Every matching row, reading only.
    pub fn iter<'w>(&'w mut self, world: &'w World) -> QueryIter<'w, 'w, D, F>
    where
        D: ReadOnlyQueryData,
    {
        self.update(world);
        let tick = world.stamp_now();
        world.advance_change_tick();
        let (archetypes, sparse, types) = world.query_parts();
        self.begin(
            Archs::Shared(archetypes),
            (Sparse::Shared(sparse), types),
            tick,
        )
    }

    /// Every matching row. A row fetched through `&mut T` is marked changed.
    pub fn iter_mut<'w>(&'w mut self, world: &'w mut World) -> QueryIter<'w, 'w, D, F> {
        self.update(world);
        let tick = world.stamp_now();
        world.advance_change_tick();
        let (archetypes, sparse, types) = world.query_parts_mut();
        self.begin(
            Archs::Unique {
                rest: archetypes,
                offset: 0,
            },
            (Sparse::Unique(sparse), types),
            tick,
        )
    }

    /// One entity's row, when it matches.
    pub fn get<'w>(&'w mut self, world: &'w World, entity: Entity) -> Option<D::Item<'w>>
    where
        D: ReadOnlyQueryData,
    {
        self.update(world);
        let (archetype, row) = world.locate(entity)?;
        let tick = world.stamp_now();
        let since = self.last_run;
        let (archetypes, sparse, types) = world.query_parts();
        self.matched.binary_search(&archetype).ok()?;
        let mut iter = QueryIter::<'_, '_, D, F>::new(
            &[],
            Archs::Shared(archetypes),
            (Sparse::Shared(sparse), types),
            tick,
            since,
        );
        iter.enter(archetype);
        iter.row(row)
    }

    /// One entity's row, when it matches, marking what it writes changed.
    pub fn get_mut<'w>(&'w mut self, world: &'w mut World, entity: Entity) -> Option<D::Item<'w>> {
        self.update(world);
        let (archetype, row) = world.locate(entity)?;
        let tick = world.stamp_now();
        let since = self.last_run;
        let (archetypes, sparse, types) = world.query_parts_mut();
        self.matched.binary_search(&archetype).ok()?;
        let mut iter = QueryIter::<'_, '_, D, F>::new(
            &[],
            Archs::Unique {
                rest: archetypes,
                offset: 0,
            },
            (Sparse::Unique(sparse), types),
            tick,
            since,
        );
        iter.enter(archetype);
        iter.row(row)
    }

    /// Calls `f` once per chunk of every matching archetype: a run of rows no longer than the
    /// smallest chunk of the table columns the query fetches, the unit of parallel work.
    pub fn for_each_chunk<'w>(
        &'w mut self,
        world: &'w mut World,
        mut f: impl FnMut(ChunkView<'_, 'w, D, F>),
    ) {
        let mut iter = self.iter_mut(world);
        while iter.advance() {
            let rows = D::chunk_rows(&iter.data).unwrap_or(DEFAULT_CHUNK_ROWS);
            while iter.row < iter.entities.len() {
                let start = iter.row;
                let end = (start + rows).min(iter.entities.len());
                let entities = &iter.entities[start..end];
                f(ChunkView {
                    iter: &mut iter,
                    end,
                    entities,
                });
                iter.row = end;
            }
        }
    }
}

/// `'w` is how long the iteration's rows live; `'c` is the claim's, which outlives it.
enum Archs<'w, 'c> {
    Shared(&'w [Archetype]),
    /// The tables after `offset`; matched ones are split off in ascending order.
    Unique {
        rest: &'w mut [Archetype],
        offset: usize,
    },
    /// Columns a system claimed: each archetype's entities and how many of `columns` are its.
    /// They are borrowed from the claim for the iteration, never copied (ECS-33).
    Claimed {
        archetypes: std::slice::Iter<'w, (usize, &'c [Entity], usize)>,
        columns: Offers<'w, 'c>,
    },
}

enum Sparse<'w, 'c> {
    Shared(&'w BTreeMap<TypeId, SparseSet>),
    Unique(&'w mut BTreeMap<TypeId, SparseSet>),
    Claimed(Offers<'w, 'c>),
}

/// A claim's offers, borrowed for one iteration: shared for a read-only one. A writing
/// iteration of the sparse sets hands each its slot buffer too (ECS-35).
enum Offers<'w, 'c> {
    Shared(std::slice::Iter<'w, Offer<'c>>),
    Unique(
        std::slice::IterMut<'w, Offer<'c>>,
        Option<std::slice::IterMut<'w, Vec<usize>>>,
    ),
}

impl<'w> Iterator for Offers<'w, '_> {
    type Item = Offer<'w>;

    fn next(&mut self) -> Option<Offer<'w>> {
        match self {
            Offers::Shared(offers) => offers.next().map(Offer::share),
            Offers::Unique(offers, slots) => {
                let mut offer = offers.next()?.reborrow();
                if let Some(slots) = slots {
                    offer.slots = slots.next();
                }
                Some(offer)
            }
        }
    }
}

/// The columns a system's query claimed for one run (ECS-03), in matched-archetype order. Its
/// lists are the query's own, kept in [`ClaimBuffers`] between runs (ECS-35).
pub(crate) struct Claimed<'w> {
    /// Per archetype: its index in the world, its entities and how many columns follow.
    pub archetypes: Vec<(usize, &'w [Entity], usize)>,
    pub columns: Vec<Offer<'w>>,
    pub sparse: Vec<Offer<'w>>,
    /// One slot buffer per entry of `sparse`, for a sparse `&mut T` fetch.
    pub slots: Vec<Vec<usize>>,
    pub sparse_types: &'w [TypeId],
}

/// A query's claim lists between runs, empty and holding their allocations (ECS-35). The
/// `'static` is only the element type's: the lists never hold anything between runs.
#[derive(Default)]
pub(crate) struct ClaimBuffers {
    archetypes: Vec<(usize, &'static [Entity], usize)>,
    columns: Vec<Offer<'static>>,
    sparse: Vec<Offer<'static>>,
    slots: Vec<Vec<usize>>,
}

impl ClaimBuffers {
    /// The lists, empty, for a claim borrowing the world for `'w`.
    pub(crate) fn open<'w>(self, sparse_types: &'w [TypeId]) -> Claimed<'w> {
        Claimed {
            archetypes: recycle(self.archetypes),
            columns: recycle(self.columns),
            sparse: recycle(self.sparse),
            slots: self.slots,
            sparse_types,
        }
    }
}

impl<'w> Claimed<'w> {
    /// Empties the lists and gives them back for the next run.
    pub(crate) fn close(self) -> ClaimBuffers {
        ClaimBuffers {
            archetypes: recycle(self.archetypes),
            columns: recycle(self.columns),
            sparse: recycle(self.sparse),
            slots: self.slots,
        }
    }

    /// A read-only iteration of the claim, or of the archetype at world index `only`. It
    /// borrows the claim's lists and allocates nothing (ECS-33).
    pub(crate) fn iter_shared<D: QueryData, F: QueryFilter>(
        &self,
        only: Option<usize>,
        tick: u32,
        since: u32,
    ) -> Option<QueryIter<'_, 'w, D, F>> {
        let (archetypes, columns) = self.span(only)?;
        Some(QueryIter::new(
            &[],
            Archs::Claimed {
                archetypes: self.archetypes[archetypes].iter(),
                columns: Offers::Shared(self.columns[columns].iter()),
            },
            (
                Sparse::Claimed(Offers::Shared(self.sparse.iter())),
                self.sparse_types,
            ),
            tick,
            since,
        ))
    }

    /// A writing iteration of the claim, or of the archetype at world index `only`. It borrows
    /// the claim's lists and allocates nothing (ECS-33).
    pub(crate) fn iter_unique<D: QueryData, F: QueryFilter>(
        &mut self,
        only: Option<usize>,
        tick: u32,
        since: u32,
    ) -> Option<QueryIter<'_, 'w, D, F>> {
        let (archetypes, columns) = self.span(only)?;
        Some(QueryIter::new(
            &[],
            Archs::Claimed {
                archetypes: self.archetypes[archetypes].iter(),
                columns: Offers::Unique(self.columns[columns].iter_mut(), None),
            },
            (
                Sparse::Claimed(Offers::Unique(
                    self.sparse.iter_mut(),
                    Some(self.slots.iter_mut()),
                )),
                self.sparse_types,
            ),
            tick,
            since,
        ))
    }

    /// The archetype and column ranges an iteration walks: all of them, or only the archetype
    /// at world index `only` (`None` when the claim does not hold it).
    fn span(
        &self,
        only: Option<usize>,
    ) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        let Some(archetype) = only else {
            return Some((0..self.archetypes.len(), 0..self.columns.len()));
        };
        let position = self
            .archetypes
            .binary_search_by_key(&archetype, |(index, _, _)| *index)
            .ok()?;
        let start: usize = self.archetypes[..position].iter().map(|(_, _, n)| n).sum();
        let count = self.archetypes[position].2;
        Some((position..position + 1, start..start + count))
    }
}

/// The rows of a [`QueryState`] iteration.
pub struct QueryIter<'w, 'c, D: QueryData, F: QueryFilter> {
    archs: Archs<'w, 'c>,
    matched: std::slice::Iter<'w, usize>,
    entities: &'w [Entity],
    row: usize,
    data: D::Fetch<'w>,
    filter: F::Fetch<'w>,
    tick: u32,
    since: u32,
}

impl<'w, 'c, D: QueryData, F: QueryFilter> QueryIter<'w, 'c, D, F> {
    fn new(
        matched: &'w [usize],
        archs: Archs<'w, 'c>,
        (sparse, sparse_types): (Sparse<'w, 'c>, &[TypeId]),
        tick: u32,
        since: u32,
    ) -> Self {
        let mut iter = Self {
            archs,
            matched: matched.iter(),
            entities: &[],
            row: 0,
            data: D::init(sparse_types),
            filter: F::init(sparse_types),
            tick,
            since,
        };
        match sparse {
            Sparse::Shared(sets) => {
                for (ty, set) in sets {
                    let (index, column, changed, added) = set.parts();
                    iter.offer(Offer {
                        ty: *ty,
                        index: Some(index),
                        column: Some(ColRef::Shared(column)),
                        changed,
                        added,
                        slots: None,
                    });
                }
            }
            Sparse::Unique(sets) => {
                for (ty, set) in sets.iter_mut() {
                    let (index, column, changed, added) = set.parts_mut();
                    iter.offer(Offer {
                        ty: *ty,
                        index: Some(index),
                        column: Some(ColRef::Unique(column)),
                        changed,
                        added,
                        slots: None,
                    });
                }
            }
            Sparse::Claimed(offers) => {
                for offer in offers {
                    iter.offer(offer);
                }
            }
        }
        iter
    }

    /// Moves to the next matched archetype; false when there is none.
    fn advance(&mut self) -> bool {
        if let Archs::Claimed {
            archetypes,
            columns,
        } = &mut self.archs
        {
            let Some(&(_, entities, count)) = archetypes.next() else {
                return false;
            };
            D::reset_table(&mut self.data);
            F::reset_table(&mut self.filter);
            self.row = 0;
            self.entities = entities;
            for mut offer in columns.by_ref().take(count) {
                D::offer(&mut self.data, &mut offer);
                F::offer(&mut self.filter, &offer);
            }
            return true;
        }
        match self.matched.next() {
            Some(&index) => {
                self.enter(index);
                true
            }
            None => false,
        }
    }

    fn offer(&mut self, mut offer: Offer<'w>) {
        D::offer(&mut self.data, &mut offer);
        F::offer(&mut self.filter, &offer);
    }

    /// Moves to archetype `index` and hands its columns out.
    fn enter(&mut self, index: usize) {
        D::reset_table(&mut self.data);
        F::reset_table(&mut self.filter);
        self.row = 0;
        match &mut self.archs {
            Archs::Shared(archetypes) => {
                let (entities, slots) = archetypes[index].parts();
                self.entities = entities;
                for slot in slots {
                    self.offer(Offer {
                        ty: slot.ty,
                        index: None,
                        column: Some(ColRef::Shared(&*slot.column)),
                        changed: &slot.changed,
                        added: &slot.added,
                        slots: None,
                    });
                }
            }
            Archs::Claimed { .. } => unreachable!("claimed columns move on with `advance`"),
            Archs::Unique { rest, offset } => {
                let tables = std::mem::take(rest);
                let (_, tail) = tables.split_at_mut(index - *offset);
                let (archetype, tail) = tail.split_first_mut().expect("a matched archetype");
                *rest = tail;
                *offset = index + 1;
                let (entities, slots) = archetype.parts_mut();
                self.entities = entities;
                for slot in slots {
                    self.offer(Offer {
                        ty: slot.ty,
                        index: None,
                        column: Some(ColRef::Unique(&mut *slot.column)),
                        changed: &slot.changed,
                        added: &slot.added,
                        slots: None,
                    });
                }
            }
        }
    }

    /// Row `row` of the first archetype a claimed iteration holds.
    pub(crate) fn at(&mut self, row: usize) -> Option<D::Item<'w>> {
        if !self.advance() {
            return None;
        }
        self.row(row)
    }

    fn row(&mut self, row: usize) -> Option<D::Item<'w>> {
        let entity = *self.entities.get(row)?;
        (D::has(&self.data, entity) && F::keep(&self.filter, row, entity, self.since))
            .then(|| D::fetch(&mut self.data, row, entity, self.tick))
    }

    /// The next row before `end` in the current archetype that passes.
    fn next_before(&mut self, end: usize) -> Option<D::Item<'w>> {
        while self.row < end {
            let row = self.row;
            self.row += 1;
            if let Some(item) = self.row(row) {
                return Some(item);
            }
        }
        None
    }
}

impl<'w, D: QueryData, F: QueryFilter> Iterator for QueryIter<'w, '_, D, F> {
    type Item = D::Item<'w>;

    fn next(&mut self) -> Option<D::Item<'w>> {
        loop {
            if let Some(item) = self.next_before(self.entities.len()) {
                return Some(item);
            }
            if !self.advance() {
                return None;
            }
        }
    }
}

/// One chunk's rows in [`QueryState::for_each_chunk`]: iterate it for the rows that pass.
pub struct ChunkView<'a, 'w, D: QueryData, F: QueryFilter> {
    iter: &'a mut QueryIter<'w, 'w, D, F>,
    end: usize,
    entities: &'w [Entity],
}

impl<'w, D: QueryData, F: QueryFilter> ChunkView<'_, 'w, D, F> {
    /// Every entity in the chunk, including rows a filter drops.
    pub fn entities(&self) -> &'w [Entity] {
        self.entities
    }
}

impl<'w, D: QueryData, F: QueryFilter> Iterator for ChunkView<'_, 'w, D, F> {
    type Item = D::Item<'w>;

    fn next(&mut self) -> Option<D::Item<'w>> {
        self.iter.next_before(self.end)
    }
}
