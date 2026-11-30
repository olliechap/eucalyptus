//! Generational handles and the pools behind them.
//!
//! A handle is a slot index plus a generation. Destroying a resource retires its slot at once, so
//! a stale handle fails lookup, and frees the slot only once the GPU has finished the work
//! submitted before the destroy. The slot's generation then moves on, so an old handle can never
//! reach the next resource that reuses the slot.

use std::fmt;

/// A slot index and generation, packed into one `u64` by [`RawHandle::to_bits`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RawHandle {
    pub index: u32,
    pub generation: u32,
}

impl RawHandle {
    pub fn to_bits(self) -> u64 {
        (u64::from(self.generation) << 32) | u64::from(self.index)
    }

    pub fn from_bits(bits: u64) -> Self {
        Self {
            index: bits as u32,
            generation: (bits >> 32) as u32,
        }
    }
}

impl fmt::Debug for RawHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}v{}", self.index, self.generation)
    }
}

macro_rules! handle_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        pub struct $name(pub(crate) $crate::handle::RawHandle);

        impl $name {
            /// The slot and generation this handle names.
            pub fn raw(self) -> $crate::handle::RawHandle {
                self.0
            }

            /// The handle naming `raw`'s slot and generation, for a native backend whose own
            /// pools hand out `euc_rhi`'s handle types (RHI-10b). A made-up handle is harmless:
            /// it fails every lookup unless the slot holds that generation.
            pub fn from_raw(raw: $crate::handle::RawHandle) -> Self {
                Self(raw)
            }
        }
    };
}
pub(crate) use handle_type;

struct Slot<T> {
    generation: u32,
    value: Option<T>,
    retired: bool,
}

/// Dense slots of one resource type.
pub(crate) struct Pool<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }
}

impl<T> Pool<T> {
    pub(crate) fn insert(&mut self, value: T) -> RawHandle {
        self.live += 1;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.value = Some(value);
            slot.retired = false;
            return RawHandle {
                index,
                generation: slot.generation,
            };
        }
        let index = self.slots.len() as u32;
        self.slots.push(Slot {
            generation: 1,
            value: Some(value),
            retired: false,
        });
        RawHandle {
            index,
            generation: 1,
        }
    }

    pub(crate) fn get(&self, handle: RawHandle) -> Option<&T> {
        let slot = self.slots.get(handle.index as usize)?;
        if slot.generation != handle.generation || slot.retired {
            return None;
        }
        slot.value.as_ref()
    }

    pub(crate) fn get_mut(&mut self, handle: RawHandle) -> Option<&mut T> {
        let slot = self.slots.get_mut(handle.index as usize)?;
        if slot.generation != handle.generation || slot.retired {
            return None;
        }
        slot.value.as_mut()
    }

    /// Hides the slot from lookups. Returns false for a stale or already retired handle.
    pub(crate) fn retire(&mut self, handle: RawHandle) -> bool {
        match self.slots.get_mut(handle.index as usize) {
            Some(slot)
                if slot.generation == handle.generation
                    && !slot.retired
                    && slot.value.is_some() =>
            {
                slot.retired = true;
                true
            }
            _ => false,
        }
    }

    /// Drops a retired slot's value and makes the index reusable under a new generation.
    pub(crate) fn free(&mut self, handle: RawHandle) -> Option<T> {
        let slot = self.slots.get_mut(handle.index as usize)?;
        if slot.generation != handle.generation {
            return None;
        }
        let value = slot.value.take()?;
        slot.retired = false;
        slot.generation = slot.generation.wrapping_add(1).max(1);
        self.free.push(handle.index);
        self.live -= 1;
        Some(value)
    }

    pub(crate) fn live(&self) -> usize {
        self.live
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.slots
            .iter()
            .filter(|slot| !slot.retired)
            .filter_map(|slot| slot.value.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_slots_fail_lookup_and_reuse_bumps_the_generation() {
        let mut pool = Pool::default();
        let a = pool.insert("a");
        let b = pool.insert("b");
        assert_eq!(pool.get(a), Some(&"a"));
        assert!(pool.retire(a));
        assert!(!pool.retire(a), "a second retire is refused");
        assert_eq!(pool.get(a), None, "a retired handle fails lookup");
        assert_eq!(pool.live(), 2, "the slot stays allocated until freed");
        assert_eq!(pool.free(a), Some("a"));
        let c = pool.insert("c");
        assert_eq!(c.index, a.index, "the freed index is reused");
        assert_ne!(c.generation, a.generation);
        assert_eq!(
            pool.get(a),
            None,
            "the old handle cannot reach the new value"
        );
        assert_eq!(pool.get(c), Some(&"c"));
        assert_eq!(pool.get(b), Some(&"b"));
        assert_eq!(RawHandle::from_bits(c.to_bits()), c);
    }
}
