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
    /// Debug builds count releases and reads through freed or stale handles.
    #[cfg(debug_assertions)]
    violations: std::sync::atomic::AtomicU64,
}

impl<T> Pool<T> {
    pub fn new(tag: MemTag, initial_capacity: u32, max_capacity: Option<u32>) -> Self {
        Self {
            tag,
            slots: Vec::with_capacity(initial_capacity as usize),
            free: Vec::new(),
            live: 0,
            max_capacity,
            #[cfg(debug_assertions)]
            violations: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    pub fn acquire(&mut self, value: T) -> Result<PoolHandle<T>, MemoryError> {
        if let Some(max) = self.max_capacity
            && self.live as u32 >= max
            && self.free.is_empty()
        {
            return Err(MemoryError::OutOfMemory {
                tag: self.tag.name(),
                needed: self.live + 1,
                available: max as usize,
            });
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

    /// Releases and returns the value. A handle already released (a double free) or from an
    /// earlier generation (a use after free) is refused, and debug builds count it in
    /// [`guard_violations`](Self::guard_violations).
    pub fn release(&mut self, handle: PoolHandle<T>) -> Result<T, MemoryError> {
        let value = self
            .slots
            .get_mut(handle.slot as usize)
            .filter(|entry| entry.generation == handle.generation)
            .and_then(|entry| entry.value.take());
        let Some(value) = value else {
            self.violation();
            return Err(MemoryError::BadHandle);
        };
        self.free.push(handle.slot);
        self.live -= 1;
        Ok(value)
    }

    /// The value, or `None` for a freed or stale handle, which debug builds count.
    pub fn get(&self, handle: PoolHandle<T>) -> Option<&T> {
        let value = self
            .slots
            .get(handle.slot as usize)
            .filter(|entry| entry.generation == handle.generation)
            .and_then(|entry| entry.value.as_ref());
        if value.is_none() {
            self.violation();
        }
        value
    }

    fn violation(&self) {
        #[cfg(debug_assertions)]
        self.violations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Releases and reads through freed or stale handles so far. Always 0 in release builds,
    /// which do not count.
    pub fn guard_violations(&self) -> u64 {
        #[cfg(debug_assertions)]
        return self.violations.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(debug_assertions))]
        0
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

    #[test]
    fn a_stale_release_after_reuse_keeps_the_new_value() {
        let mut pool = Pool::new(MemTag::Editor, 1, Some(1));
        let old = pool.acquire(1u32).unwrap();
        assert_eq!(pool.release(old), Ok(1));
        // The one slot is handed out again, under a new generation.
        let new = pool.acquire(2u32).unwrap();
        assert_eq!(pool.release(old), Err(MemoryError::BadHandle));
        assert_eq!(pool.get(new), Some(&2), "the stale release took nothing");
        assert_eq!(pool.len(), 1);
        assert!(pool.acquire(3u32).is_err(), "and freed no slot");
        assert_eq!(pool.release(new), Ok(2));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn pool_guard_detects_double_free() {
        let mut pool = Pool::new(MemTag::Kernel, 4, None);
        let h = pool.acquire(1u32).unwrap();
        assert_eq!(pool.release(h), Ok(1));
        assert_eq!(pool.guard_violations(), 0);
        assert_eq!(pool.release(h), Err(MemoryError::BadHandle), "double free");
        assert_eq!(pool.guard_violations(), 1);
        let again = pool.acquire(2u32).unwrap();
        assert_eq!(pool.get(h), None, "use after free reads nothing");
        assert_eq!(pool.guard_violations(), 2);
        assert_eq!(pool.get(again), Some(&2));
        assert_eq!(pool.guard_violations(), 2);
    }
}
