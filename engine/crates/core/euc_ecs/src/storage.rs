//! Archetype tables and sparse sets.
//!
//! Table components live in 16 KiB SoA chunks, each column with a changed and an added tick per
//! row. Each chunk is a 64-byte aligned block from `euc_memory`, charged to the `Ecs` tag.
//! Sparse components stay on a dense/sparse index and do not move an entity between tables.

use std::any::{Any, TypeId};
use std::sync::atomic::{AtomicU32, Ordering};

use super::Entity;
use crate::bundle::Part;
pub(crate) use crate::chunk::Chunk;

pub(crate) const SPARSE_EMPTY: u32 = u32::MAX;

/// Rows per 16 KiB chunk. Zero-sized types get 1024 rows per chunk.
pub(crate) const fn chunk_capacity<T>() -> usize {
    let size = std::mem::size_of::<T>();
    if size == 0 {
        return 1024;
    }
    let rows = 16 * 1024 / size;
    if rows == 0 {
        1
    } else {
        rows
    }
}

pub(crate) struct TypedCol<T> {
    chunks: Vec<Chunk<T>>,
    cap: usize,
    len: usize,
}

impl<T> TypedCol<T> {
    pub(crate) fn new() -> Self {
        Self {
            chunks: Vec::new(),
            cap: chunk_capacity::<T>(),
            len: 0,
        }
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> &T {
        // A constant per `T`, so the division below is a multiply (ECS-30).
        let cap = const { chunk_capacity::<T>() };
        &self.chunks[index / cap].as_slice()[index % cap]
    }

    pub(crate) fn get_mut(&mut self, index: usize) -> &mut T {
        let cap = const { chunk_capacity::<T>() };
        &mut self.chunks[index / cap].as_mut_slice()[index % cap]
    }

    /// Rows per chunk.
    pub(crate) fn cap(&self) -> usize {
        self.cap
    }

    pub(crate) fn chunks_mut(&mut self) -> &mut [Chunk<T>] {
        &mut self.chunks
    }

    // A column keeps at most one empty chunk after its last row (ECS-30), so a row that
    // comes and goes at a chunk boundary, as in an archetype an entity passes through while
    // its components are inserted one by one, does not allocate and zero a block each time.

    #[inline]
    pub(crate) fn push(&mut self, value: T) {
        // As in `get`: a constant, not `self.cap`, so the division is a multiply (ECS-45).
        let cap = const { chunk_capacity::<T>() };
        let at = self.len / cap;
        if at == self.chunks.len() {
            self.chunks.push(Chunk::with_capacity(cap));
        }
        self.chunks[at].push(value);
        self.len += 1;
    }

    #[inline]
    fn pop(&mut self) -> T {
        let at = (self.len - 1) / const { chunk_capacity::<T>() };
        let value = self.chunks[at].pop().expect("value");
        self.len -= 1;
        if self.chunks[at].is_empty() {
            self.keep_one_spare(at);
        }
        value
    }

    /// The chunk at `at`, just emptied, is the spare now; a spare after it goes.
    #[cold]
    #[inline(never)]
    fn keep_one_spare(&mut self, at: usize) {
        self.chunks.truncate(at + 1);
    }

    #[inline]
    fn swap_remove(&mut self, index: usize) -> T {
        let last_val = self.pop();
        if index == self.len {
            return last_val;
        }
        std::mem::replace(self.get_mut(index), last_val)
    }
}

impl<T: Clone> TypedCol<T> {
    /// Copies every value into `out` in row order, through `clone_from` where `out` already
    /// has a value, so a reused buffer of a non-`Copy` type keeps its inner allocations
    /// (ECS-23).
    pub(crate) fn clone_into_vec(&self, out: &mut Vec<T>) {
        out.truncate(self.len);
        let mut at = 0;
        for chunk in &self.chunks {
            for value in chunk.as_slice() {
                match out.get_mut(at) {
                    Some(slot) => slot.clone_from(value),
                    None => out.push(value.clone()),
                }
                at += 1;
            }
        }
    }

    /// Makes the column hold exactly `values`, in order: rows past the end are dropped, kept
    /// rows are overwritten through `clone_from` and new ones pushed (ECS-23).
    pub(crate) fn assign_from(&mut self, values: &[T]) {
        while self.len > values.len() {
            drop(self.pop());
        }
        let kept = self.len;
        let cap = self.cap;
        for (at, chunk) in self.chunks.iter_mut().enumerate() {
            let base = at * cap;
            for (slot, value) in chunk.as_mut_slice().iter_mut().zip(&values[base..]) {
                slot.clone_from(value);
            }
        }
        for value in &values[kept..] {
            self.push(value.clone());
        }
    }
}

pub(crate) trait Column: Any + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// Moves row `index` to the end of `to`, a column of the same type, without boxing it, and
    /// moves the last row into its place (ECS-45).
    fn move_row(&mut self, index: usize, to: &mut dyn Column);
    /// Drops row `index` in place, moving the last row into it, without boxing it (ECS-30).
    fn swap_remove_drop(&mut self, index: usize);
    /// Drops every row from `len` on, without boxing them.
    fn truncate_erased(&mut self, len: usize);
    fn clone_empty(&self) -> Box<dyn Column>;
    /// Where each chunk's first value lives.
    #[cfg(test)]
    fn chunk_addrs(&self) -> Vec<usize>;
}

impl<T: Send + Sync + 'static> Column for TypedCol<T> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn move_row(&mut self, index: usize, to: &mut dyn Column) {
        let to = to
            .as_any_mut()
            .downcast_mut::<TypedCol<T>>()
            .expect("ecs column type mismatch");
        to.push(self.swap_remove(index));
    }

    #[inline]
    fn swap_remove_drop(&mut self, index: usize) {
        drop(self.swap_remove(index));
    }

    fn truncate_erased(&mut self, len: usize) {
        while self.len > len {
            drop(self.pop());
        }
    }

    #[cfg(test)]
    fn chunk_addrs(&self) -> Vec<usize> {
        self.chunks.iter().map(Chunk::addr).collect()
    }

    fn clone_empty(&self) -> Box<dyn Column> {
        Box::new(TypedCol::<T> {
            chunks: Vec::new(),
            cap: self.cap,
            len: 0,
        })
    }
}

/// One table column with its per-row ticks. Changed ticks are atomics so a query can mark a row
/// changed while its filters read the same column's ticks.
pub(crate) struct Slot {
    pub ty: TypeId,
    pub column: Box<dyn Column>,
    pub changed: Vec<AtomicU32>,
    pub added: Vec<u32>,
}

impl Slot {
    #[inline]
    fn typed_mut<T: 'static>(&mut self) -> &mut TypedCol<T> {
        let column = self.column.as_any_mut().downcast_mut::<TypedCol<T>>();
        column.expect("ecs column type mismatch")
    }

    /// Adds a row holding `value`, added and changed at `stamp`.
    #[inline]
    pub(crate) fn push<T: Send + Sync + 'static>(&mut self, value: T, stamp: u32) {
        self.typed_mut::<T>().push(value);
        self.changed.push(AtomicU32::new(stamp));
        self.added.push(stamp);
    }

    /// Adds the ticks of `count` new rows, added and changed at `stamp`, makes room for the
    /// chunks of their values and gives the column to push those on, `count` of them (ECS-46).
    pub(crate) fn grow<T: 'static>(&mut self, count: usize, stamp: u32) -> &mut TypedCol<T> {
        let len = self.added.len() + count;
        self.added.resize(len, stamp);
        self.changed.resize_with(len, || AtomicU32::new(stamp));
        let column = self.typed_mut::<T>();
        let chunks = len.div_ceil(const { chunk_capacity::<T>() });
        column
            .chunks
            .reserve(chunks.saturating_sub(column.chunks.len()));
        column
    }

    /// Swaps `row`'s value with `value`, changed at `stamp`; its added tick is kept.
    pub(crate) fn swap<T: 'static>(&mut self, row: usize, value: &mut T, stamp: u32) {
        std::mem::swap(self.typed_mut::<T>().get_mut(row), value);
        *self.changed[row].get_mut() = stamp;
    }

    #[inline]
    fn drop_row(&mut self, row: usize) {
        self.column.swap_remove_drop(row);
        // As `swap_remove`, without its panic paths or the old ticks.
        if let Some(last) = self.changed.pop()
            && let Some(tick) = self.changed.get_mut(row)
        {
            *tick = last;
        }
        if let Some(last) = self.added.pop()
            && let Some(tick) = self.added.get_mut(row)
        {
            *tick = last;
        }
    }

    /// Moves `row`, with its ticks, to the end of `to`, a column of the same type.
    fn move_row(&mut self, row: usize, to: &mut Slot) {
        debug_assert_eq!(
            self.ty, to.ty,
            "tables keep their columns in signature order"
        );
        self.column.move_row(row, &mut *to.column);
        to.changed.push(self.changed.swap_remove(row));
        to.added.push(self.added.swap_remove(row));
    }
}

fn known_move(moves: &[(TypeId, u32)], ty: TypeId) -> Option<usize> {
    moves
        .iter()
        .find(|(moved, _)| *moved == ty)
        .map(|(_, to)| *to as usize)
}

/// How a run of a bundle's components is stored on a row of the table that keeps the plan
/// (ECS-41).
pub(crate) struct BundlePlan {
    /// The bundle's type and the run's first component in it.
    pub key: (TypeId, u8),
    /// The table that holds the run: this one when it holds every type already.
    pub to: u32,
    /// One past the run's last component; the first one for an empty run.
    pub end: u8,
    /// Whether any component of the run is held already.
    pub replaces: bool,
    /// One per component of the run.
    pub slots: Box<[PlanSlot]>,
}

#[derive(Clone, Copy)]
pub(crate) struct PlanSlot {
    /// The component's column in the table `to`.
    pub at: u32,
    /// Whether the row holds the type already.
    pub held: bool,
}

impl PlanSlot {
    fn store(self, slots: &mut [Slot], row: usize, part: &mut dyn Part, stamp: u32) {
        let slot = &mut slots[self.at as usize];
        if self.held {
            part.swap(slot, row, stamp);
        } else {
            part.push(slot, stamp);
        }
    }
}

pub(crate) struct Archetype {
    pub signature: Vec<TypeId>,
    pub entities: Vec<Entity>,
    /// One per type of `signature`, in its order.
    slots: Vec<Slot>,
    /// Where a row goes when a component is added or removed, by the component's type: filled
    /// by the first such move, so later ones neither build nor look up a signature (ECS-45).
    /// Dropped by [`Self::forget_moves`] when a restore changes the world's tables or edges.
    added_to: Vec<(TypeId, u32)>,
    removed_to: Vec<(TypeId, u32)>,
    /// Sorted by key; dropped with the moves above (ECS-41).
    plans: Vec<BundlePlan>,
    /// Whether the signature holds a hooked type, and how many hooks the world had when that
    /// was worked out (ECS-45). The hook table only grows.
    pub hooked: Option<(usize, bool)>,
}

impl Archetype {
    pub(crate) fn empty() -> Self {
        Self {
            signature: Vec::new(),
            entities: Vec::new(),
            slots: Vec::new(),
            added_to: Vec::new(),
            removed_to: Vec::new(),
            plans: Vec::new(),
            hooked: None,
        }
    }

    pub(crate) fn with_signature(signature: Vec<TypeId>) -> Self {
        Self {
            signature,
            entities: Vec::new(),
            slots: Vec::new(),
            added_to: Vec::new(),
            removed_to: Vec::new(),
            plans: Vec::new(),
            hooked: None,
        }
    }

    pub(crate) fn contains(&self, ty: TypeId) -> bool {
        self.signature.binary_search(&ty).is_ok()
    }

    pub(crate) fn add_column(&mut self, ty: TypeId, column: Box<dyn Column>) {
        self.slots.push(Slot {
            ty,
            column,
            changed: Vec::new(),
            added: Vec::new(),
        });
    }

    pub(crate) fn prototype(&self, ty: TypeId) -> Option<Box<dyn Column>> {
        self.slot(ty).map(|slot| slot.column.clone_empty())
    }

    fn slot(&self, ty: TypeId) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.ty == ty)
    }

    /// The changed stamps of `ty`'s column, one per row.
    pub(crate) fn changed_column(&self, ty: TypeId) -> Option<&[AtomicU32]> {
        self.slot(ty).map(|slot| slot.changed.as_slice())
    }

    fn slot_mut(&mut self, ty: TypeId) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|slot| slot.ty == ty)
    }

    #[cfg(test)]
    pub(crate) fn chunk_addrs(&self) -> Vec<usize> {
        self.slots
            .iter()
            .flat_map(|slot| slot.column.chunk_addrs())
            .collect()
    }

    /// The entities and every column, for a query.
    pub(crate) fn parts(&self) -> (&[Entity], &[Slot]) {
        (&self.entities, &self.slots)
    }

    /// The entities and every column, for a query that writes.
    pub(crate) fn parts_mut(&mut self) -> (&[Entity], &mut [Slot]) {
        (&self.entities, &mut self.slots)
    }

    /// The entity list and every column, both writable, for a whole-world restore (ECS-23).
    pub(crate) fn rows_mut(&mut self) -> (&mut Vec<Entity>, &mut [Slot]) {
        (&mut self.entities, &mut self.slots)
    }

    /// Adds a row for `entity` to the table without columns.
    pub(crate) fn push_bare(&mut self, entity: Entity) -> u32 {
        debug_assert!(self.slots.is_empty(), "a row needs its columns' values");
        self.entities.push(entity);
        (self.entities.len() - 1) as u32
    }

    /// The table a row goes to when `ty` is added, if a move has gone there before.
    pub(crate) fn added_to(&self, ty: TypeId) -> Option<usize> {
        known_move(&self.added_to, ty)
    }

    /// The table a row goes to when `ty` is removed, if a move has gone there before.
    pub(crate) fn removed_to(&self, ty: TypeId) -> Option<usize> {
        known_move(&self.removed_to, ty)
    }

    pub(crate) fn note_added_to(&mut self, ty: TypeId, to: usize) {
        self.added_to.push((ty, to as u32));
    }

    pub(crate) fn note_removed_to(&mut self, ty: TypeId, to: usize) {
        self.removed_to.push((ty, to as u32));
    }

    pub(crate) fn forget_moves(&mut self) {
        self.added_to.clear();
        self.removed_to.clear();
        self.plans.clear();
    }

    /// Where the plan for `key` is, or where it goes.
    #[inline]
    pub(crate) fn plan_at(&self, key: (TypeId, u8)) -> Result<usize, usize> {
        self.plans.binary_search_by(|plan| plan.key.cmp(&key))
    }

    pub(crate) fn keep_plan(&mut self, plan: BundlePlan) -> usize {
        let at = self.plan_at(plan.key).unwrap_or_else(|at| at);
        self.plans.insert(at, plan);
        at
    }

    /// Plan `at`'s `to`, `end` and `replaces`.
    #[inline]
    pub(crate) fn plan_target(&self, at: usize) -> (usize, usize, bool) {
        let plan = &self.plans[at];
        (plan.to as usize, usize::from(plan.end), plan.replaces)
    }

    /// Where plan `at` puts each component of its run.
    pub(crate) fn plan_slots(&self, at: usize) -> &[PlanSlot] {
        &self.plans[at].slots
    }

    pub(crate) fn slot_index(&self, ty: TypeId) -> usize {
        self.signature.binary_search(&ty).expect("column")
    }

    /// Writes a run this table holds every type of over `row`, as plan `at` says.
    pub(crate) fn write_run(
        &mut self,
        at: usize,
        row: usize,
        run: &mut [&mut dyn Part],
        stamp: u32,
    ) {
        for (slot, part) in self.plans[at].slots.iter().zip(run) {
            slot.store(&mut self.slots, row, &mut **part, stamp);
        }
    }

    /// Moves `row` to the end of `to`, the table plan `at` leads to, and stores the run there:
    /// new types added and changed at `stamp`, held ones changed. The other columns keep their
    /// ticks. No value is dropped. Returns the entity moved into `row` and the new row.
    pub(crate) fn move_row_run(
        &mut self,
        at: usize,
        row: usize,
        to: &mut Archetype,
        run: &mut [&mut dyn Part],
        stamp: u32,
    ) -> (Option<Entity>, u32) {
        let (swapped, new_row) = self.move_entity(row, to);
        let mut into = to.slots.iter_mut();
        for slot in &mut self.slots {
            let same = into.find(|target| target.ty == slot.ty);
            slot.move_row(row, same.expect("column"));
        }
        for (slot, part) in self.plans[at].slots.iter().zip(run) {
            slot.store(&mut to.slots, new_row as usize, &mut **part, stamp);
        }
        (swapped, new_row)
    }

    /// Moves `row` to the end of `to`, whose signature is this one's plus `T`, with `value` as
    /// its `T`, added and changed at `stamp`; the other columns keep their ticks. Nothing is
    /// boxed (ECS-45). Returns the entity moved into `row` and the new row.
    pub(crate) fn move_row_adding<T: Send + Sync + 'static>(
        &mut self,
        row: usize,
        to: &mut Archetype,
        value: T,
        stamp: u32,
    ) -> (Option<Entity>, u32) {
        let (swapped, new_row) = self.move_entity(row, to);
        let added = TypeId::of::<T>();
        let mut from = self.slots.iter_mut();
        let mut value = Some(value);
        for slot in &mut to.slots {
            if slot.ty == added {
                let column = slot.column.as_any_mut().downcast_mut::<TypedCol<T>>();
                let value = value.take().expect("one column per type");
                column.expect("ecs column type mismatch").push(value);
                slot.changed.push(AtomicU32::new(stamp));
                slot.added.push(stamp);
            } else {
                from.next().expect("column").move_row(row, slot);
            }
        }
        (swapped, new_row)
    }

    /// Moves `row` to the end of `to`, whose signature is this one's less `T` (ECS-45). Returns
    /// the entity moved into `row`, the new row and the removed value: the caller drops it once
    /// the entities' locations are right, because its `Drop` may panic.
    pub(crate) fn move_row_removing<T: 'static>(
        &mut self,
        row: usize,
        to: &mut Archetype,
    ) -> (Option<Entity>, u32, T) {
        let removed = TypeId::of::<T>();
        let mut value = None;
        let (swapped, new_row) = self.move_entity(row, to);
        let mut into = to.slots.iter_mut();
        for slot in &mut self.slots {
            if slot.ty == removed {
                let column = slot.column.as_any_mut().downcast_mut::<TypedCol<T>>();
                value = Some(column.expect("ecs column type mismatch").swap_remove(row));
                slot.changed.swap_remove(row);
                slot.added.swap_remove(row);
            } else {
                slot.move_row(row, into.next().expect("column"));
            }
        }
        (swapped, new_row, value.expect("column"))
    }

    pub(crate) fn move_entity(&mut self, row: usize, to: &mut Archetype) -> (Option<Entity>, u32) {
        to.entities.push(self.entities.swap_remove(row));
        // Whatever is in `row` now came from the end.
        (
            self.entities.get(row).copied(),
            (to.entities.len() - 1) as u32,
        )
    }

    /// Drops `row` (a despawn): its values are dropped in their columns, so nothing is boxed or
    /// allocated (ECS-30). Returns the entity moved into `row`.
    pub(crate) fn drop_row(&mut self, row: usize) -> Option<Entity> {
        self.entities.swap_remove(row);
        for slot in &mut self.slots {
            slot.drop_row(row);
        }
        self.entities.get(row).copied()
    }

    fn typed<T: 'static>(&self) -> Option<&TypedCol<T>> {
        self.slot(TypeId::of::<T>())?
            .column
            .as_any()
            .downcast_ref::<TypedCol<T>>()
    }

    fn typed_mut<T: 'static>(&mut self) -> Option<&mut TypedCol<T>> {
        self.slot_mut(TypeId::of::<T>())?
            .column
            .as_any_mut()
            .downcast_mut::<TypedCol<T>>()
    }

    pub(crate) fn get<T: 'static>(&self, row: usize) -> Option<&T> {
        self.typed::<T>().map(|column| column.get(row))
    }

    pub(crate) fn get_mut<T: 'static>(&mut self, row: usize) -> Option<&mut T> {
        self.typed_mut::<T>().map(|column| column.get_mut(row))
    }

    pub(crate) fn set<T: 'static>(&mut self, row: usize, value: T) {
        if let Some(slot) = self.get_mut::<T>(row) {
            *slot = value;
        }
    }

    pub(crate) fn stamp<T: 'static>(&self, row: usize) -> Option<u32> {
        let tick = self.slot(TypeId::of::<T>())?.changed.get(row)?;
        Some(tick.load(Ordering::Relaxed))
    }

    pub(crate) fn set_stamp<T: 'static>(&mut self, row: usize, stamp: u32) {
        if let Some(tick) = self
            .slot_mut(TypeId::of::<T>())
            .and_then(|slot| slot.changed.get_mut(row))
        {
            *tick.get_mut() = stamp;
        }
    }

    /// A reader of `T`'s column by row, if this archetype holds `T`.
    pub(crate) fn reader<'a, T: 'static>(&'a self) -> Option<impl Fn(usize) -> &'a T + 'a> {
        let column = self.typed::<T>()?;
        Some(move |row| column.get(row))
    }

    /// Visits every row's `T` mutably. A row whose visit returns true gets `stamp` as its changed
    /// tick; its added tick is kept.
    pub(crate) fn write_each<T: 'static>(
        &mut self,
        stamp: u32,
        mut visit: impl FnMut(Entity, &mut T) -> bool,
    ) {
        let Some(Slot {
            column, changed, ..
        }) = self
            .slots
            .iter_mut()
            .find(|slot| slot.ty == TypeId::of::<T>())
        else {
            return;
        };
        let Some(column) = column.as_any_mut().downcast_mut::<TypedCol<T>>() else {
            return;
        };
        for (row, entity) in self.entities.iter().enumerate() {
            if visit(*entity, column.get_mut(row)) {
                *changed[row].get_mut() = stamp;
            }
        }
    }

    pub(crate) fn for_each<T: 'static>(&self, mut visit: impl FnMut(Entity, &T)) {
        let Some(column) = self.typed::<T>() else {
            return;
        };
        for (row, entity) in self.entities.iter().enumerate() {
            visit(*entity, column.get(row));
        }
    }
}

pub(crate) struct SparseSet {
    sparse: Vec<u32>,
    dense: Vec<u32>,
    column: Box<dyn Column>,
    changed: Vec<AtomicU32>,
    added: Vec<u32>,
}

impl SparseSet {
    pub(crate) fn new(column: Box<dyn Column>) -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            column,
            changed: Vec::new(),
            added: Vec::new(),
        }
    }

    fn slot(&self, entity_index: u32) -> Option<usize> {
        let slot = *self.sparse.get(entity_index as usize)?;
        if slot == SPARSE_EMPTY {
            None
        } else {
            Some(slot as usize)
        }
    }

    pub(crate) fn get<T: 'static>(&self, entity_index: u32) -> Option<&T> {
        let slot = self.slot(entity_index)?;
        Some(
            self.column
                .as_any()
                .downcast_ref::<TypedCol<T>>()?
                .get(slot),
        )
    }

    pub(crate) fn get_mut<T: 'static>(&mut self, entity_index: u32) -> Option<&mut T> {
        let slot = self.slot(entity_index)?;
        Some(
            self.column
                .as_any_mut()
                .downcast_mut::<TypedCol<T>>()?
                .get_mut(slot),
        )
    }

    pub(crate) fn stamp(&self, entity_index: u32) -> Option<u32> {
        let slot = self.slot(entity_index)?;
        self.changed
            .get(slot)
            .map(|tick| tick.load(Ordering::Relaxed))
    }

    pub(crate) fn set_stamp(&mut self, entity_index: u32, stamp: u32) {
        if let Some(slot) = self.slot(entity_index)
            && let Some(tick) = self.changed.get_mut(slot)
        {
            *tick.get_mut() = stamp;
        }
    }

    /// The sparse index (entity index to dense slot, [`SPARSE_EMPTY`] when absent), the column
    /// and the ticks, for a query.
    pub(crate) fn parts(&self) -> (&[u32], &dyn Column, &[AtomicU32], &[u32]) {
        (&self.sparse, &*self.column, &self.changed, &self.added)
    }

    pub(crate) fn parts_mut(&mut self) -> (&[u32], &mut dyn Column, &[AtomicU32], &[u32]) {
        (&self.sparse, &mut *self.column, &self.changed, &self.added)
    }

    pub(crate) fn insert<T: Send + Sync + 'static>(
        &mut self,
        entity_index: u32,
        value: T,
        stamp: u32,
    ) {
        if let Some(slot) = self.slot(entity_index) {
            if let Some(column) = self.column.as_any_mut().downcast_mut::<TypedCol<T>>() {
                *column.get_mut(slot) = value;
            }
            if let Some(tick) = self.changed.get_mut(slot) {
                *tick.get_mut() = stamp;
            }
            return;
        }
        let entity_index_usize = entity_index as usize;
        if self.sparse.len() <= entity_index_usize {
            self.sparse.resize(entity_index_usize + 1, SPARSE_EMPTY);
        }
        let dense = self.dense.len() as u32;
        self.sparse[entity_index_usize] = dense;
        self.dense.push(entity_index);
        self.column
            .as_any_mut()
            .downcast_mut::<TypedCol<T>>()
            .expect("ecs column type mismatch")
            .push(value);
        self.changed.push(AtomicU32::new(stamp));
        self.added.push(stamp);
    }

    pub(crate) fn remove(&mut self, entity_index: u32) {
        let Some(slot) = self.slot(entity_index) else {
            return;
        };
        let last = self.dense.len() - 1;
        self.column.swap_remove_drop(slot);
        self.changed.swap_remove(slot);
        self.added.swap_remove(slot);
        if slot != last {
            let moved = self.dense[last];
            self.dense[slot] = moved;
            self.sparse[moved as usize] = slot as u32;
        }
        self.dense.pop();
        self.sparse[entity_index as usize] = SPARSE_EMPTY;
    }

    /// The dense entity indices and their changed stamps, in dense order.
    pub(crate) fn dense_and_changed(&self) -> (&[u32], &[AtomicU32]) {
        (&self.dense, &self.changed)
    }

    pub(crate) fn dense_indices(&self) -> &[u32] {
        &self.dense
    }

    /// Makes the set hold exactly the entity indices `dense`, in that order, with `added` as
    /// their added ticks and `stamp` as their changed ticks; `assign` sets the column's values
    /// in the same order. Allocates nothing once the buffers have grown (ECS-23).
    pub(crate) fn assign(
        &mut self,
        dense: &[u32],
        added: &[u32],
        stamp: u32,
        assign: impl FnOnce(&mut dyn Column),
    ) {
        for index in &self.dense {
            self.sparse[*index as usize] = SPARSE_EMPTY;
        }
        if let Some(max) = dense.iter().max()
            && self.sparse.len() <= *max as usize
        {
            self.sparse.resize(*max as usize + 1, SPARSE_EMPTY);
        }
        for (slot, index) in dense.iter().enumerate() {
            self.sparse[*index as usize] = slot as u32;
        }
        self.dense.clear();
        self.dense.extend_from_slice(dense);
        assign(&mut *self.column);
        self.added.clear();
        self.added.extend_from_slice(added);
        self.changed.truncate(dense.len());
        for tick in &mut self.changed {
            *tick.get_mut() = stamp;
        }
        while self.changed.len() < dense.len() {
            self.changed.push(AtomicU32::new(stamp));
        }
    }

    /// Empties the set in place, keeping its buffers.
    pub(crate) fn empty_in_place(&mut self) {
        for index in &self.dense {
            self.sparse[*index as usize] = SPARSE_EMPTY;
        }
        self.dense.clear();
        self.column.truncate_erased(0);
        self.changed.clear();
        self.added.clear();
    }

    pub(crate) fn clear(&mut self) {
        let empty = self.column.clone_empty();
        self.sparse.clear();
        self.dense.clear();
        self.changed.clear();
        self.added.clear();
        self.column = empty;
    }
}
