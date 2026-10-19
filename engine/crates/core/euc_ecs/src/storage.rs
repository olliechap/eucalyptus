//! Archetype tables and sparse sets.
//!
//! Table components live in 16 KiB SoA chunks. Each chunk is a `Vec<T>`, so its alignment is
//! `T`'s own; 64-byte chunk alignment needs an aligned allocator from `euc_memory`.
//! Sparse components stay on a dense/sparse index and do not move an entity between tables.

use std::any::{Any, TypeId};

use super::Entity;

pub(crate) const SPARSE_EMPTY: u32 = u32::MAX;

/// Rows per 16 KiB chunk. Zero-sized types get 1024 rows per chunk.
pub(crate) fn chunk_capacity<T>() -> usize {
    (16 * 1024usize)
        .checked_div(std::mem::size_of::<T>())
        .map_or(1024, |rows| rows.max(1))
}

struct Chunk<T> {
    items: Vec<T>,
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

    pub(crate) fn get(&self, index: usize) -> &T {
        let cap = self.cap;
        &self.chunks[index / cap].items[index % cap]
    }

    pub(crate) fn get_mut(&mut self, index: usize) -> &mut T {
        let cap = self.cap;
        &mut self.chunks[index / cap].items[index % cap]
    }

    fn push(&mut self, value: T) {
        if self.len.is_multiple_of(self.cap) {
            self.chunks.push(Chunk {
                items: Vec::with_capacity(self.cap),
            });
        }
        self.chunks.last_mut().expect("chunk").items.push(value);
        self.len += 1;
    }

    fn pop(&mut self) -> T {
        let value = self
            .chunks
            .last_mut()
            .expect("chunk")
            .items
            .pop()
            .expect("value");
        if self
            .chunks
            .last()
            .is_some_and(|chunk| chunk.items.is_empty())
        {
            self.chunks.pop();
        }
        self.len -= 1;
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

pub(crate) trait Column: Any + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn push_erased(&mut self, value: Box<dyn Any + Send + Sync>);
    fn swap_remove_erased(&mut self, index: usize) -> Box<dyn Any + Send + Sync>;
    fn clone_empty(&self) -> Box<dyn Column>;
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
    pub stamp: u32,
}

pub(crate) struct Archetype {
    pub signature: Vec<TypeId>,
    pub entities: Vec<Entity>,
    columns: Vec<(TypeId, Box<dyn Column>)>,
    changed: Vec<(TypeId, Vec<u32>)>,
}

impl Archetype {
    pub(crate) fn empty() -> Self {
        Self {
            signature: Vec::new(),
            entities: Vec::new(),
            columns: Vec::new(),
            changed: Vec::new(),
        }
    }

    pub(crate) fn with_signature(signature: Vec<TypeId>) -> Self {
        Self {
            signature,
            entities: Vec::new(),
            columns: Vec::new(),
            changed: Vec::new(),
        }
    }

    pub(crate) fn contains(&self, ty: TypeId) -> bool {
        self.signature.binary_search(&ty).is_ok()
    }

    pub(crate) fn add_column(&mut self, ty: TypeId, column: Box<dyn Column>) {
        self.columns.push((ty, column));
        self.changed.push((ty, Vec::new()));
    }

    pub(crate) fn prototype(&self, ty: TypeId) -> Option<Box<dyn Column>> {
        self.columns
            .iter()
            .find(|(id, _)| *id == ty)
            .map(|(_, column)| column.clone_empty())
    }

    pub(crate) fn push_parts(&mut self, entity: Entity, parts: Vec<Part>) -> u32 {
        let row = self.entities.len() as u32;
        self.entities.push(entity);
        for part in parts {
            let column = self
                .columns
                .iter_mut()
                .find(|(ty, _)| *ty == part.ty)
                .expect("column");
            column.1.push_erased(part.value);
            let ticks = self
                .changed
                .iter_mut()
                .find(|(ty, _)| *ty == part.ty)
                .expect("ticks");
            ticks.1.push(part.stamp);
        }
        row
    }

    pub(crate) fn take_row(&mut self, row: usize) -> (Option<Entity>, Vec<Part>) {
        let last = self.entities.len() - 1;
        let swapped = if row != last {
            Some(self.entities[last])
        } else {
            None
        };
        self.entities.swap_remove(row);
        let mut parts = Vec::with_capacity(self.columns.len());
        for index in 0..self.columns.len() {
            let ty = self.columns[index].0;
            let value = self.columns[index].1.swap_remove_erased(row);
            let stamp = self.changed[index].1.swap_remove(row);
            parts.push(Part { ty, value, stamp });
        }
        (swapped, parts)
    }

    fn typed<T: 'static>(&self) -> Option<&TypedCol<T>> {
        let ty = TypeId::of::<T>();
        self.columns
            .iter()
            .find(|(id, _)| *id == ty)?
            .1
            .as_any()
            .downcast_ref::<TypedCol<T>>()
    }

    fn typed_mut<T: 'static>(&mut self) -> Option<&mut TypedCol<T>> {
        let ty = TypeId::of::<T>();
        self.columns
            .iter_mut()
            .find(|(id, _)| *id == ty)?
            .1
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
        let ty = TypeId::of::<T>();
        self.changed
            .iter()
            .find(|(id, _)| *id == ty)?
            .1
            .get(row)
            .copied()
    }

    pub(crate) fn set_stamp<T: 'static>(&mut self, row: usize, stamp: u32) {
        let ty = TypeId::of::<T>();
        if let Some(slot) = self
            .changed
            .iter_mut()
            .find(|(id, _)| *id == ty)
            .and_then(|(_, ticks)| ticks.get_mut(row))
        {
            *slot = stamp;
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
    changed: Vec<u32>,
}

impl SparseSet {
    pub(crate) fn new(column: Box<dyn Column>) -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            column,
            changed: Vec::new(),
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
        self.changed.get(slot).copied()
    }

    pub(crate) fn set_stamp(&mut self, entity_index: u32, stamp: u32) {
        if let Some(slot) = self.slot(entity_index) {
            if let Some(tick) = self.changed.get_mut(slot) {
                *tick = stamp;
            }
        }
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
                *tick = stamp;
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
        self.changed.push(stamp);
    }

    pub(crate) fn remove(&mut self, entity_index: u32) {
        let Some(slot) = self.slot(entity_index) else {
            return;
        };
        let last = self.dense.len() - 1;
        let _ = self.column.swap_remove_erased(slot);
        self.changed.swap_remove(slot);
        if slot != last {
            let moved = self.dense[last];
            self.dense[slot] = moved;
            self.sparse[moved as usize] = slot as u32;
        }
        self.dense.pop();
        self.sparse[entity_index as usize] = SPARSE_EMPTY;
    }

    pub(crate) fn dense_indices(&self) -> &[u32] {
        &self.dense
    }

    pub(crate) fn clear(&mut self) {
        let empty = self.column.clone_empty();
        self.sparse.clear();
        self.dense.clear();
        self.changed.clear();
        self.column = empty;
    }
}
