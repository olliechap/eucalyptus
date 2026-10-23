//! Typed object pools with generational handles.

use std::marker::PhantomData;

use crate::{MemTag, MemoryError};

#[derive(PartialEq, Eq, Hash, Debug)]
pub struct PoolHandle<T> {
    slot: u32,
    generation: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Copy for PoolHandle<T> {}
impl<T> Clone for PoolHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

pub struct Pool<T> {
    tag: MemTag,
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    max_capacity: Option<u32>,
}

impl<T> Pool<T> {
    pub fn new(tag: MemTag, initial_capacity: u32, max_capacity: Option<u32>) -> Self {
        Self {
            tag,
            slots: Vec::with_capacity(initial_capacity as usize),
            free: Vec::new(),
            live: 0,
            max_capacity,
        }
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    pub fn acquire(&mut self, value: T) -> Result<PoolHandle<T>, MemoryError> {
        if let Some(max) = self.max_capacity {
            if self.live as u32 >= max && self.free.is_empty() {
                return Err(MemoryError::OutOfMemory {
                    tag: self.tag.name(),
                    needed: self.live + 1,
                    available: max as usize,
                });
            }
        }
        let slot = if let Some(slot) = self.free.pop() {
            let entry = &mut self.slots[slot as usize];
            entry.generation = entry.generation.wrapping_add(1).max(1);
            entry.value = Some(value);
            slot
        } else {
            let slot = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: 1,
                value: Some(value),
            });
            slot
        };
        self.live += 1;
        Ok(PoolHandle {
            slot,
            generation: self.slots[slot as usize].generation,
            _t: PhantomData,
        })
    }

    pub fn release(&mut self, handle: PoolHandle<T>) -> Result<T, MemoryError> {
        let Some(entry) = self.slots.get_mut(handle.slot as usize) else {
            return Err(MemoryError::BadHandle);
        };
        if entry.generation != handle.generation {
            return Err(MemoryError::BadHandle);
        }
        let value = entry.value.take().ok_or(MemoryError::BadHandle)?;
        self.free.push(handle.slot);
        self.live -= 1;
        Ok(value)
    }

    pub fn get(&self, handle: PoolHandle<T>) -> Option<&T> {
        let entry = self.slots.get(handle.slot as usize)?;
        if entry.generation != handle.generation {
            return None;
        }
        entry.value.as_ref()
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_generation_rejects_stale_handles() {
        let mut pool = Pool::new(MemTag::Editor, 2, Some(2));
        let h = pool.acquire("a".to_string()).unwrap();
        assert_eq!(pool.get(h).map(String::as_str), Some("a"));
        assert_eq!(pool.release(h).unwrap(), "a");
        assert!(pool.get(h).is_none());
        assert!(pool.release(h).is_err());
        let h2 = pool.acquire("b".to_string()).unwrap();
        let h3 = pool.acquire("c".to_string()).unwrap();
        assert!(pool.acquire("d".to_string()).is_err());
        assert_eq!(pool.len(), 2);
        let _ = (h2, h3);
    }
}
