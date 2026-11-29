//! The physical page cache: which page is in which atlas slot, and which goes next.
//!
//! Free slots are handed out lowest first. When none is free, the page used longest ago goes:
//! by the frame feedback last touched it, then by key. A page touched this frame and a pinned
//! page are never evicted. Every structure is ordered, so the same calls give the same slots.

use std::collections::{BTreeMap, BTreeSet};

use crate::layout::{PageKey, VirtualTextureId};

#[derive(Clone, Copy, Debug)]
struct Resident {
    slot: u16,
    last_used: u64,
    pinned: bool,
}

/// What [`PageCache::insert`] did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placed {
    pub slot: u16,
    /// The page that was in the slot, if one had to go.
    pub evicted: Option<PageKey>,
}

/// Atlas slots and the pages in them.
#[derive(Clone, Debug)]
pub struct PageCache {
    capacity: u32,
    free: BTreeSet<u16>,
    pages: BTreeMap<PageKey, Resident>,
    /// Unpinned pages by `(last_used, key)`.
    lru: BTreeSet<(u64, PageKey)>,
}

impl PageCache {
    /// A cache of `capacity` slots (at most 65,536).
    pub fn new(capacity: u32) -> Self {
        let capacity = capacity.min(1 << 16);
        Self {
            capacity,
            free: (0..capacity).map(|s| s as u16).collect(),
            pages: BTreeMap::new(),
            lru: BTreeSet::new(),
        }
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn slot(&self, key: PageKey) -> Option<u16> {
        self.pages.get(&key).map(|r| r.slot)
    }

    /// Marks a resident page used in `frame`. False when it is not resident.
    pub fn touch(&mut self, key: PageKey, frame: u64) -> bool {
        let Some(page) = self.pages.get_mut(&key) else {
            return false;
        };
        if page.last_used < frame {
            if !page.pinned {
                self.lru.remove(&(page.last_used, key));
                self.lru.insert((frame, key));
            }
            page.last_used = frame;
        }
        true
    }

    /// Puts `key` in a slot: a free one, or the least recently used page's. `None` when every
    /// slot holds a page touched in `frame` or pinned. A page already resident keeps its slot.
    pub fn insert(&mut self, key: PageKey, frame: u64, pinned: bool) -> Option<Placed> {
        if let Some(slot) = self.slot(key) {
            self.touch(key, frame);
            return Some(Placed {
                slot,
                evicted: None,
            });
        }
        let (slot, evicted) = if let Some(slot) = self.free.pop_first() {
            (slot, None)
        } else {
            let &(last_used, victim) = self.lru.first()?;
            if last_used >= frame {
                return None;
            }
            let slot = self.remove(victim).expect("an LRU page is resident");
            self.free.remove(&slot);
            (slot, Some(victim))
        };
        self.pages.insert(
            key,
            Resident {
                slot,
                last_used: frame,
                pinned,
            },
        );
        if !pinned {
            self.lru.insert((frame, key));
        }
        Some(Placed { slot, evicted })
    }

    /// Takes a page out, freeing its slot.
    pub fn remove(&mut self, key: PageKey) -> Option<u16> {
        let page = self.pages.remove(&key)?;
        if !page.pinned {
            self.lru.remove(&(page.last_used, key));
        }
        self.free.insert(page.slot);
        Some(page.slot)
    }

    /// Takes every page of one texture out.
    pub fn remove_texture(&mut self, vt: VirtualTextureId) -> Vec<PageKey> {
        let keys: Vec<PageKey> = self.pages.keys().filter(|k| k.vt == vt).copied().collect();
        for key in &keys {
            self.remove(*key);
        }
        keys
    }

    /// Every resident page and its slot, in key order.
    pub fn iter(&self) -> impl Iterator<Item = (PageKey, u16)> + '_ {
        self.pages.iter().map(|(k, r)| (*k, r.slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(x: u32) -> PageKey {
        PageKey::new(VirtualTextureId(0), 0, x, 0)
    }

    #[test]
    fn the_oldest_page_no_frame_used_goes_first() {
        let mut cache = PageCache::new(2);
        assert_eq!(cache.insert(key(0), 1, false).unwrap().slot, 0);
        assert_eq!(cache.insert(key(1), 2, false).unwrap().slot, 1);
        // Both were used before frame 3; key 0 longest ago.
        let placed = cache.insert(key(2), 3, false).unwrap();
        assert_eq!(
            placed,
            Placed {
                slot: 0,
                evicted: Some(key(0))
            }
        );
        // Key 1 is touched in frame 4, so key 2 goes.
        cache.touch(key(1), 4);
        assert_eq!(
            cache.insert(key(3), 4, false).unwrap().evicted,
            Some(key(2))
        );
        // Every page was used this frame: nothing goes.
        assert_eq!(cache.insert(key(4), 4, false), None);
    }

    #[test]
    fn pinned_pages_stay() {
        let mut cache = PageCache::new(1);
        cache.insert(key(0), 1, true).unwrap();
        assert_eq!(cache.insert(key(1), 9, false), None);
        assert_eq!(cache.slot(key(0)), Some(0));
    }
}
