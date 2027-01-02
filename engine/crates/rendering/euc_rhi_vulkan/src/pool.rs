//! Dense pools of generational slots behind `euc_rhi`'s handle types, as `euc_rhi`'s own
//! (`handle.rs`): a destroyed resource's slot is retired at once, so a stale handle fails
//! lookup, and freed when the GPU is done with it, when its generation moves on.

use euc_rhi::RawHandle;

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

    /// A retired slot's value, until it is freed.
    pub(crate) fn retired(&self, handle: RawHandle) -> Option<&T> {
        let slot = self.slots.get(handle.index as usize)?;
        if slot.generation != handle.generation || !slot.retired {
            return None;
        }
        slot.value.as_ref()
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

    /// Brings a retired slot's value back under a new generation, so older handles stay stale.
    pub(crate) fn renew(&mut self, handle: RawHandle) -> Option<RawHandle> {
        let slot = self.slots.get_mut(handle.index as usize)?;
        if slot.generation != handle.generation || !slot.retired || slot.value.is_none() {
            return None;
        }
        slot.retired = false;
        slot.generation = slot.generation.wrapping_add(1).max(1);
        Some(RawHandle {
            index: handle.index,
            generation: slot.generation,
        })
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

    /// Takes every value, retired ones included, for the device's teardown.
    pub(crate) fn drain(&mut self) -> Vec<T> {
        self.free.clear();
        self.live = 0;
        self.slots.drain(..).filter_map(|slot| slot.value).collect()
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
    fn a_renewed_slot_keeps_its_value_under_a_new_handle() {
        let mut pool = Pool::default();
        let old = pool.insert("a");
        assert_eq!(pool.renew(old), None, "renewed while live");
        assert!(pool.retire(old));
        let new = pool.renew(old).unwrap();
        assert_eq!((pool.get(new), pool.get(old)), (Some(&"a"), None));
        assert_eq!((pool.renew(old), pool.retired(old)), (None, None));
        assert!(!pool.retire(old) && pool.retire(new));
        assert_eq!((pool.free(new), pool.live()), (Some("a"), 0));
        assert_eq!(pool.renew(new), None, "renewed after it was freed");
    }

    #[test]
    fn retired_slots_fail_lookup_and_reuse_bumps_the_generation() {
        let mut pool = Pool::default();
        let a = pool.insert("a");
        assert!(pool.retire(a));
        assert!(!pool.retire(a));
        assert_eq!(pool.get(a), None);
        assert_eq!(pool.free(a), Some("a"));
        let b = pool.insert("b");
        assert_eq!(b.index, a.index);
        assert_ne!(b.generation, a.generation);
        assert_eq!(pool.get(a), None);
        assert_eq!(pool.drain(), vec!["b"]);
        assert_eq!(pool.live(), 0);
    }
}
