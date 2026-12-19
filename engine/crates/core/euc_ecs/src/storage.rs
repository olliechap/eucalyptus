//! Archetype tables and sparse sets.
//!
//! Table components live in 16 KiB SoA chunks, each column with a changed and an added tick per
//! row. Each chunk is a 64-byte aligned block from `euc_memory`, charged to the `Ecs` tag.
//! Sparse components stay on a dense/sparse index and do not move an entity between tables.

use std::any::{Any, TypeId};
use std::sync::atomic::{AtomicU32, Ordering};

use super::Entity;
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

    fn push(&mut self, value: T) {
        let at = self.len / self.cap;
        if at == self.chunks.len() {
            self.chunks.push(Chunk::with_capacity(self.cap));
        }
        self.chunks[at].push(value);
        self.len += 1;
    }

    fn pop(&mut self) -> T {
        let at = (self.len - 1) / self.cap;
        let value = self.chunks[at].pop().expect("value");
        self.len -= 1;
        if self.chunks[at].is_empty() {
            // The chunk just emptied is the spare now; a spare after it goes.
            self.chunks.truncate(at + 1);
        }
        value
    }

    fn swap_remove(&mut self, index: usize) -> T {
        let last = self.len - 1;
        if index == last {
            return self.pop();
        }
        let last_val = self.pop();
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
    fn push_erased(&mut self, value: Box<dyn Any + Send + Sync>);
    fn swap_remove_erased(&mut self, index: usize) -> Box<dyn Any + Send + Sync>;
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

    fn push_erased(&mut self, value: Box<dyn Any + Send + Sync>) {
        match value.downcast::<T>() {
            Ok(value) => self.push(*value),
            Err(_) => panic!("ecs column type mismatch"),
        }
    }

    fn swap_remove_erased(&mut self, index: usize) -> Box<dyn Any + Send + Sync> {
        Box::new(self.swap_remove(index))
    }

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

pub(crate) struct Part {
    pub ty: TypeId,
    pub value: Box<dyn Any + Send + Sync>,
    /// The tick the value last changed.
    pub stamp: u32,
    /// The tick the component was added to the entity.
    pub added: u32,
}

/// One table column with its per-row ticks. Changed ticks are atomics so a query can mark a row
/// changed while its filters read the same column's ticks.
pub(crate) struct Slot {
    pub ty: TypeId,
    pub column: Box<dyn Column>,
    pub changed: Vec<AtomicU32>,
    pub added: Vec<u32>,
}

pub(crate) struct Archetype {
    pub signature: Vec<TypeId>,
    pub entities: Vec<Entity>,
    slots: Vec<Slot>,
}

impl Archetype {
    pub(crate) fn empty() -> Self {
        Self {
            signature: Vec::new(),
            entities: Vec::new(),
            slots: Vec::new(),
        }
    }

    pub(crate) fn with_signature(signature: Vec<TypeId>) -> Self {
        Self {
            signature,
            entities: Vec::new(),
            slots: Vec::new(),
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

    pub(crate) fn push_parts(&mut self, entity: Entity, parts: Vec<Part>) -> u32 {
        let row = self.entities.len() as u32;
        self.entities.push(entity);
        for part in parts {
            let slot = self.slot_mut(part.ty).expect("column");
            slot.column.push_erased(part.value);
            slot.changed.push(AtomicU32::new(part.stamp));
            slot.added.push(part.added);
        }
        row
    }

    /// [`Self::take_row`] for a row nobody keeps (a despawn): its values are dropped in their
    /// columns, so nothing is boxed or allocated (ECS-30). Returns the entity moved into `row`.
    pub(crate) fn drop_row(&mut self, row: usize) -> Option<Entity> {
        let last = self.entities.len() - 1;
        let swapped = (row != last).then(|| self.entities[last]);
        self.entities.swap_remove(row);
        for slot in &mut self.slots {
            slot.column.swap_remove_drop(row);
            slot.changed.swap_remove(row);
            slot.added.swap_remove(row);
        }
        swapped
    }

    pub(crate) fn take_row(&mut self, row: usize) -> (Option<Entity>, Vec<Part>) {
        let last = self.entities.len() - 1;
        let swapped = if row != last {
            Some(self.entities[last])
        } else {
            None
        };
        self.entities.swap_remove(row);
        // One more for the component an insert adds, so its push does not reallocate (ECS-30).
        let mut parts = Vec::with_capacity(self.slots.len() + 1);
        for slot in &mut self.slots {
            parts.push(Part {
                ty: slot.ty,
                value: slot.column.swap_remove_erased(row),
                stamp: slot.changed.swap_remove(row).into_inner(),
                added: slot.added.swap_remove(row),
            });
        }
        (swapped, parts)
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
        self.column.push_erased(Box::new(value));
        self.changed.push(AtomicU32::new(stamp));
        self.added.push(stamp);
    }

    pub(crate) fn remove(&mut self, entity_index: u32) {
        let Some(slot) = self.slot(entity_index) else {
            return;
        };
        let last = self.dense.len() - 1;
        let _ = self.column.swap_remove_erased(slot);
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
