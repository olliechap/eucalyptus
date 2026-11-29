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
    /// Ties among pages last used in the same frame: lower goes first (REND-42: a page's
    /// weighted mip, so the finest and the lightest-weighted go first).
    order: i32,
}

/// What [`PageCache::insert`] did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placed {
    pub slot: u16,
    /// The page that was in the slot, if one had to go.
    pub evicted: Option<PageKey>,
}

/// A resident page that [`PageCache::resize`] moved to another slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Moved {
    pub key: PageKey,
    pub from: u16,
    pub to: u16,
}

/// Atlas slots and the pages in them.
#[derive(Clone, Debug)]
pub struct PageCache {
    capacity: u32,
    free: BTreeSet<u16>,
    pages: BTreeMap<PageKey, Resident>,
    /// Unpinned pages by `(last_used, order, key)`.
    lru: BTreeSet<(u64, i32, PageKey)>,
    pinned: usize,
}

/// The order a page takes when none is given: its mip, in sixteenths, so a texture with no
/// weight evicts finest first among pages used in the same frame, then by key.
pub fn default_order(key: PageKey) -> i32 {
    i32::from(key.mip) * 16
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
            pinned: 0,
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

    /// Pinned pages: what no eviction and no shrink can take out.
    pub fn pinned_len(&self) -> usize {
        self.pinned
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
                self.lru.remove(&(page.last_used, page.order, key));
                self.lru.insert((frame, page.order, key));
            }
            page.last_used = frame;
        }
        true
    }

    /// Puts `key` in a slot: a free one, or the least recently used page's. `None` when every
    /// slot holds a page touched in `frame` or pinned. A page already resident keeps its slot.
    pub fn insert(&mut self, key: PageKey, frame: u64, pinned: bool) -> Option<Placed> {
        self.insert_with(key, frame, pinned, default_order(key), frame)
    }

    /// [`PageCache::insert`] with the page's eviction `order`, evicting only a page last used
    /// before `evict_before`: a prefetched page passes an earlier frame than the current one,
    /// so it never takes the slot of a page feedback asked for recently.
    pub fn insert_with(
        &mut self,
        key: PageKey,
        frame: u64,
        pinned: bool,
        order: i32,
        evict_before: u64,
    ) -> Option<Placed> {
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
            let &(last_used, _, victim) = self.lru.first()?;
            if last_used >= evict_before.min(frame) {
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
                order,
            },
        );
        if pinned {
            self.pinned += 1;
        } else {
            self.lru.insert((frame, order, key));
        }
        Some(Placed { slot, evicted })
    }

    /// Takes the least recently used unpinned page out, whenever it was last used: for
    /// shrinking under memory pressure. `None` when only pinned pages are left.
    pub fn evict_lru(&mut self) -> Option<PageKey> {
        let &(_, _, victim) = self.lru.first()?;
        self.remove(victim);
        Some(victim)
    }

    /// Sets the eviction order of every resident page of `vt`.
    pub fn reorder(&mut self, vt: VirtualTextureId, order: impl Fn(PageKey) -> i32) {
        let lo = PageKey::new(vt, 0, 0, 0);
        for (key, page) in self.pages.range_mut(lo..).take_while(|(k, _)| k.vt == vt) {
            let new = order(*key);
            if !page.pinned && new != page.order {
                self.lru.remove(&(page.last_used, page.order, *key));
                self.lru.insert((page.last_used, new, *key));
            }
            page.order = new;
        }
    }

    /// Changes the number of slots. Growing adds free slots. Shrinking needs at most
    /// `capacity` pages resident (evict first); pages in slots past the new end move to the
    /// lowest free slots, in key order. Returns the pages that moved.
    pub fn resize(&mut self, capacity: u32) -> Vec<Moved> {
        let capacity = capacity.min(1 << 16).max(self.pages.len() as u32);
        let mut moved = Vec::new();
        if capacity >= self.capacity {
            self.free
                .extend((self.capacity..capacity).map(|s| s as u16));
        } else {
            let end = capacity;
            self.free.retain(|&s| u32::from(s) < end);
            let outside: Vec<PageKey> = self
                .pages
                .iter()
                .filter(|(_, r)| u32::from(r.slot) >= end)
                .map(|(k, _)| *k)
                .collect();
            for key in outside {
                let to = self.free.pop_first().expect("as many slots as pages");
                let page = self.pages.get_mut(&key).expect("resident");
                moved.push(Moved {
                    key,
                    from: page.slot,
                    to,
                });
                page.slot = to;
            }
        }
        self.capacity = capacity;
        moved
    }

    /// Takes a page out, freeing its slot.
    pub fn remove(&mut self, key: PageKey) -> Option<u16> {
        let page = self.pages.remove(&key)?;
        if page.pinned {
            self.pinned -= 1;
        } else {
            self.lru.remove(&(page.last_used, page.order, key));
        }
        if u32::from(page.slot) < self.capacity {
            self.free.insert(page.slot);
        }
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
        assert_eq!(cache.evict_lru(), None);
    }

    #[test]
    fn shrinking_moves_pages_past_the_end_into_low_free_slots() {
        let mut cache = PageCache::new(8);
        for x in 0..6 {
            cache.insert(key(x), u64::from(x), x == 0).unwrap();
        }
        // Take two out from the low end, so slots 1 and 2 are free.
        cache.remove(key(1));
        cache.remove(key(2));
        let moved = cache.resize(4);
        assert_eq!(cache.capacity(), 4);
        assert_eq!(
            moved,
            [
                Moved {
                    key: key(4),
                    from: 4,
                    to: 1
                },
                Moved {
                    key: key(5),
                    from: 5,
                    to: 2
                },
            ]
        );
        assert!(cache.iter().all(|(_, s)| s < 4));
        // Forced eviction goes oldest first and never takes the pinned page.
        assert_eq!(cache.evict_lru(), Some(key(3)));
        assert_eq!(cache.evict_lru(), Some(key(4)));
        assert_eq!(cache.evict_lru(), Some(key(5)));
        assert_eq!(cache.evict_lru(), None);
        assert_eq!(cache.pinned_len(), 1);
        // Growing hands out the new slots after the old free ones.
        cache.resize(6);
        let slots: Vec<u16> = (10..15)
            .map(|x| cache.insert(key(x), 20, false).unwrap().slot)
            .collect();
        assert_eq!(slots, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_prefetch_insert_spares_recently_used_pages_and_order_breaks_ties() {
        let mut cache = PageCache::new(2);
        cache.insert_with(key(0), 10, false, 5, 10).unwrap();
        cache.insert_with(key(1), 10, false, 1, 10).unwrap();
        // Both used in frame 10: a prefetch at frame 12 that spares the last 8 frames waits.
        assert_eq!(cache.insert_with(key(2), 12, false, 0, 4), None);
        // A feedback insert takes the lower order first: key 1.
        assert_eq!(
            cache.insert(key(3), 12, false).unwrap().evicted,
            Some(key(1))
        );
        cache.reorder(VirtualTextureId(0), |_| 0);
        // key 0 (frame 10) is now older than key 3 (frame 12).
        assert_eq!(
            cache.insert(key(4), 13, false).unwrap().evicted,
            Some(key(0))
        );
    }
}
