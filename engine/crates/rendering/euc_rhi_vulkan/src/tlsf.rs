//! A two-level segregated fit (TLSF) sub-allocator over one range of bytes (RHI-10b, RHI-D10).
//!
//! The range is cut into blocks. Free blocks sit in lists by size class: the first level is the
//! power of two below the size, the second splits each power of two into 32 equal steps, and
//! one bit per list says whether it has a block. An allocation rounds its size up to the next
//! class boundary, so the first non-empty list at or above that class always fits it; finding
//! that list is two bit scans, and freeing merges a block with its free neighbours in the
//! range. Both are O(1), whatever the number of blocks.
//!
//! Sizes and offsets are kept in units of [`QUANTUM`] bytes. An alignment above the quantum is
//! met by padding: the search asks for `size + align - quantum`, and the front of the block
//! found is cut off as a free block of its own. Nothing here touches Vulkan: [`crate::memory`]
//! runs one of these per memory block, and the tests check it against a plain reference.

/// The smallest unit handed out, in bytes. Every offset and size is a multiple of it.
pub(crate) const QUANTUM: u64 = 256;

/// Second-level lists per first level, as a power of two.
const SL_LOG: u32 = 5;
const SL_COUNT: usize = 1 << SL_LOG;
/// First levels: sizes up to 2^(FL_COUNT + SL_LOG - 1) units.
const FL_COUNT: usize = 31;
/// The largest range one allocator covers, in units (just under 2^35, so 8 TiB).
const MAX_UNITS: u64 = (1 << (FL_COUNT as u32 + SL_LOG - 1)) - 1;
const NIL: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Block {
    /// Offset in units.
    offset: u64,
    /// Size in units.
    size: u64,
    free: bool,
    prev_phys: u32,
    next_phys: u32,
    prev_free: u32,
    next_free: u32,
}

/// One allocation: where it is and how much it holds, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allocation {
    pub offset: u64,
    pub size: u64,
    block: u32,
}

/// The allocator over `capacity` bytes.
pub(crate) struct Tlsf {
    capacity: u64,
    blocks: Vec<Block>,
    /// Indices of `blocks` entries no block uses, for the next split.
    spare: Vec<u32>,
    fl_bitmap: u32,
    sl_bitmap: [u32; FL_COUNT],
    heads: [[u32; SL_COUNT]; FL_COUNT],
    used_units: u64,
    allocations: u32,
}

/// The list of a block of `units`.
fn mapping(units: u64) -> (usize, usize) {
    if units < SL_COUNT as u64 {
        return (0, units as usize);
    }
    let f = 63 - units.leading_zeros();
    let sl = (units >> (f - SL_LOG)) as usize - SL_COUNT;
    ((f - SL_LOG + 1) as usize, sl)
}

/// The first list whose every block holds at least `units`: `units` rounded up to its class.
fn mapping_search(units: u64) -> (usize, usize) {
    if units < SL_COUNT as u64 {
        return (0, units as usize);
    }
    let f = 63 - units.leading_zeros();
    mapping(units + (1u64 << (f - SL_LOG)) - 1)
}

impl Tlsf {
    /// An allocator over `capacity` bytes, rounded down to the quantum (and to 8 TiB at most).
    pub(crate) fn new(capacity: u64) -> Self {
        let units = (capacity / QUANTUM).min(MAX_UNITS);
        let mut tlsf = Self {
            capacity: units * QUANTUM,
            blocks: Vec::new(),
            spare: Vec::new(),
            fl_bitmap: 0,
            sl_bitmap: [0; FL_COUNT],
            heads: [[NIL; SL_COUNT]; FL_COUNT],
            used_units: 0,
            allocations: 0,
        };
        if units > 0 {
            let whole = tlsf.new_block(Block {
                offset: 0,
                size: units,
                free: true,
                prev_phys: NIL,
                next_phys: NIL,
                prev_free: NIL,
                next_free: NIL,
            });
            tlsf.insert_free(whole);
        }
        tlsf
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Bytes handed out, padding the quantum adds included.
    pub(crate) fn used(&self) -> u64 {
        self.used_units * QUANTUM
    }

    pub(crate) fn free_bytes(&self) -> u64 {
        self.capacity - self.used()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.allocations == 0
    }

    /// The largest free block, in bytes. It sits in the highest non-empty list, so only that
    /// list is scanned.
    pub(crate) fn largest_free(&self) -> u64 {
        if self.fl_bitmap == 0 {
            return 0;
        }
        let fl = 31 - self.fl_bitmap.leading_zeros() as usize;
        let sl = 31 - self.sl_bitmap[fl].leading_zeros() as usize;
        let mut largest = 0;
        let mut at = self.heads[fl][sl];
        while at != NIL {
            let block = &self.blocks[at as usize];
            largest = largest.max(block.size);
            at = block.next_free;
        }
        largest * QUANTUM
    }

    #[cfg(test)]
    /// How scattered the free bytes are: 0 when they are one block (or there are none), towards
    /// 1 as the largest free block shrinks against all free bytes.
    pub(crate) fn fragmentation(&self) -> f32 {
        let free = self.free_bytes();
        if free == 0 {
            return 0.0;
        }
        1.0 - (self.largest_free() as f64 / free as f64) as f32
    }

    /// `size` bytes at an offset that is a multiple of `align` (a power of two; anything at or
    /// below the quantum is met by every offset). `None` when no free block fits.
    pub(crate) fn alloc(&mut self, size: u64, align: u64) -> Option<Allocation> {
        let size_units = size.max(1).div_ceil(QUANTUM);
        let align_units = (align.max(1).next_power_of_two() / QUANTUM).max(1);
        let need = size_units.checked_add(align_units - 1)?;
        if need > MAX_UNITS {
            return None;
        }
        let (fl, sl) = mapping_search(need);
        let (fl, sl) = self.find_suitable(fl, sl)?;
        let index = self.heads[fl][sl];
        self.remove_free(index);
        let block = self.blocks[index as usize];
        let aligned = block.offset.next_multiple_of(align_units);
        let pad = aligned - block.offset;
        if pad > 0 {
            // The front becomes a free block before this one. Its physical neighbour before is
            // in use (free neighbours are always merged), so it is inserted as it is.
            let front = self.new_block(Block {
                offset: block.offset,
                size: pad,
                free: true,
                prev_phys: block.prev_phys,
                next_phys: index,
                prev_free: NIL,
                next_free: NIL,
            });
            if block.prev_phys != NIL {
                self.blocks[block.prev_phys as usize].next_phys = front;
            }
            let b = &mut self.blocks[index as usize];
            b.prev_phys = front;
            b.offset = aligned;
            b.size -= pad;
            self.insert_free(front);
        }
        let remaining = self.blocks[index as usize].size - size_units;
        if remaining > 0 {
            // The tail becomes a free block after this one; its neighbour after is in use.
            let b = self.blocks[index as usize];
            let tail = self.new_block(Block {
                offset: b.offset + size_units,
                size: remaining,
                free: true,
                prev_phys: index,
                next_phys: b.next_phys,
                prev_free: NIL,
                next_free: NIL,
            });
            if b.next_phys != NIL {
                self.blocks[b.next_phys as usize].prev_phys = tail;
            }
            let b = &mut self.blocks[index as usize];
            b.next_phys = tail;
            b.size = size_units;
            self.insert_free(tail);
        }
        let b = &mut self.blocks[index as usize];
        b.free = false;
        self.used_units += size_units;
        self.allocations += 1;
        Some(Allocation {
            offset: b.offset * QUANTUM,
            size: size_units * QUANTUM,
            block: index,
        })
    }

    /// Gives an allocation back, merging it with free neighbours.
    /// False, freeing nothing, for an allocation this allocator does not hold.
    pub(crate) fn free(&mut self, allocation: Allocation) -> bool {
        let mut index = allocation.block;
        let block = self.blocks[index as usize];
        // Checked in every build: freeing by a stale record would hand another owner's range out
        // twice.
        if block.free
            || block.offset * QUANTUM != allocation.offset
            || block.size * QUANTUM != allocation.size
        {
            return false;
        }
        self.used_units -= block.size;
        self.allocations -= 1;
        self.blocks[index as usize].free = true;
        let prev = block.prev_phys;
        if prev != NIL && self.blocks[prev as usize].free {
            self.remove_free(prev);
            self.absorb_next(prev);
            index = prev;
        }
        let next = self.blocks[index as usize].next_phys;
        if next != NIL && self.blocks[next as usize].free {
            self.remove_free(next);
            self.absorb_next(index);
        }
        self.insert_free(index);
        true
    }

    /// Merges the block after `index` into it and frees the merged block's entry.
    fn absorb_next(&mut self, index: u32) {
        let next = self.blocks[index as usize].next_phys;
        let gone = self.blocks[next as usize];
        let b = &mut self.blocks[index as usize];
        b.size += gone.size;
        b.next_phys = gone.next_phys;
        if gone.next_phys != NIL {
            self.blocks[gone.next_phys as usize].prev_phys = index;
        }
        self.spare.push(next);
    }

    fn find_suitable(&self, fl: usize, sl: usize) -> Option<(usize, usize)> {
        if fl >= FL_COUNT {
            return None;
        }
        let mut fl = fl;
        let mut sl_map = self.sl_bitmap[fl] & (!0u32 << sl);
        if sl_map == 0 {
            let above = if fl + 1 >= 32 {
                0
            } else {
                self.fl_bitmap & (!0u32 << (fl + 1))
            };
            if above == 0 {
                return None;
            }
            fl = above.trailing_zeros() as usize;
            sl_map = self.sl_bitmap[fl];
        }
        Some((fl, sl_map.trailing_zeros() as usize))
    }

    fn new_block(&mut self, block: Block) -> u32 {
        match self.spare.pop() {
            Some(index) => {
                self.blocks[index as usize] = block;
                index
            }
            None => {
                self.blocks.push(block);
                (self.blocks.len() - 1) as u32
            }
        }
    }

    fn insert_free(&mut self, index: u32) {
        let (fl, sl) = mapping(self.blocks[index as usize].size);
        let head = self.heads[fl][sl];
        {
            let b = &mut self.blocks[index as usize];
            b.free = true;
            b.prev_free = NIL;
            b.next_free = head;
        }
        if head != NIL {
            self.blocks[head as usize].prev_free = index;
        }
        self.heads[fl][sl] = index;
        self.fl_bitmap |= 1 << fl;
        self.sl_bitmap[fl] |= 1 << sl;
    }

    fn remove_free(&mut self, index: u32) {
        let b = self.blocks[index as usize];
        let (fl, sl) = mapping(b.size);
        if b.prev_free != NIL {
            self.blocks[b.prev_free as usize].next_free = b.next_free;
        } else {
            self.heads[fl][sl] = b.next_free;
        }
        if b.next_free != NIL {
            self.blocks[b.next_free as usize].prev_free = b.prev_free;
        }
        if self.heads[fl][sl] == NIL {
            self.sl_bitmap[fl] &= !(1 << sl);
            if self.sl_bitmap[fl] == 0 {
                self.fl_bitmap &= !(1 << fl);
            }
        }
    }

    /// Walks the blocks in range order and checks the allocator's invariants: blocks tile the
    /// range, no two free blocks touch, every free block is in its list and the bitmaps match.
    #[cfg(test)]
    fn check(&self) {
        let mut at = (0..self.blocks.len() as u32)
            .find(|&i| !self.spare.contains(&i) && self.blocks[i as usize].prev_phys == NIL)
            .unwrap_or(NIL);
        let mut offset = 0;
        let mut prev_free = false;
        let mut used = 0;
        while at != NIL {
            let b = self.blocks[at as usize];
            assert_eq!(b.offset, offset, "blocks tile the range");
            assert!(!(prev_free && b.free), "free neighbours are merged");
            if b.free {
                let (fl, sl) = mapping(b.size);
                let mut walk = self.heads[fl][sl];
                let mut found = false;
                while walk != NIL {
                    found |= walk == at;
                    walk = self.blocks[walk as usize].next_free;
                }
                assert!(found, "a free block is in its list");
            } else {
                used += b.size;
            }
            prev_free = b.free;
            offset += b.size;
            at = b.next_phys;
        }
        assert_eq!(offset * QUANTUM, self.capacity);
        assert_eq!(used, self.used_units);
        for fl in 0..FL_COUNT {
            for sl in 0..SL_COUNT {
                let has = self.heads[fl][sl] != NIL;
                assert_eq!(has, self.sl_bitmap[fl] & (1 << sl) != 0);
            }
            assert_eq!(self.sl_bitmap[fl] != 0, self.fl_bitmap & (1 << fl) != 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const MIB: u64 = 1 << 20;

    /// A seeded xorshift, so every run makes the same sequence.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// The reference: live allocations by offset, checked for overlap and bounds on insert.
    #[derive(Default)]
    struct Reference(BTreeMap<u64, u64>);

    impl Reference {
        fn insert(&mut self, a: &Allocation, asked: u64, align: u64, capacity: u64) {
            assert!(a.size >= asked, "{a:?} holds {asked}");
            assert_eq!(a.offset % align.max(QUANTUM), 0, "{a:?} aligned to {align}");
            assert!(a.offset + a.size <= capacity, "{a:?} inside {capacity}");
            if let Some((&o, &s)) = self.0.range(..=a.offset).next_back() {
                assert!(o + s <= a.offset, "{a:?} overlaps {o}+{s}");
            }
            if let Some((&o, _)) = self.0.range(a.offset + 1..).next() {
                assert!(a.offset + a.size <= o, "{a:?} overlaps {o}");
            }
            self.0.insert(a.offset, a.size);
        }
    }

    #[test]
    fn mapping_rounds_searches_up_to_a_whole_class() {
        assert_eq!(mapping(1), (0, 1));
        assert_eq!(mapping(31), (0, 31));
        assert_eq!(mapping(32), (1, 0));
        assert_eq!(mapping(63), (1, 31));
        assert_eq!(mapping(64), (2, 0));
        assert_eq!(mapping(65), (2, 0));
        assert_eq!(mapping_search(65), (2, 1));
        // Every block in the searched list holds the request.
        for units in 1..5000u64 {
            let (fl, sl) = mapping_search(units);
            let smallest = if fl == 0 {
                sl as u64
            } else {
                (SL_COUNT as u64 + sl as u64) << (fl - 1)
            };
            assert!(
                smallest >= units,
                "{units}: list ({fl},{sl}) starts at {smallest}"
            );
        }
    }

    #[test]
    fn a_fresh_allocator_is_one_free_block() {
        let tlsf = Tlsf::new(256 * MIB);
        assert_eq!(tlsf.capacity(), 256 * MIB);
        assert_eq!(tlsf.largest_free(), 256 * MIB);
        assert_eq!(tlsf.fragmentation(), 0.0);
        assert!(tlsf.is_empty());
        tlsf.check();
    }

    #[test]
    fn allocations_are_rounded_to_the_quantum_and_aligned() {
        let mut tlsf = Tlsf::new(MIB);
        let a = tlsf.alloc(1, 1).unwrap();
        assert_eq!((a.offset, a.size), (0, QUANTUM));
        let b = tlsf.alloc(100, 4096).unwrap();
        assert_eq!(b.offset % 4096, 0);
        assert_eq!(b.size, QUANTUM);
        tlsf.check();
        // The padding before `b` went back as a free block and is used again.
        let c = tlsf.alloc(QUANTUM, 1).unwrap();
        assert!(c.offset < b.offset, "{c:?} fills the padding before {b:?}");
        tlsf.check();
    }

    #[test]
    fn freeing_everything_merges_back_to_one_block() {
        let mut tlsf = Tlsf::new(4 * MIB);
        let all: Vec<_> = (0..64)
            .map(|i| tlsf.alloc(1000 + i * 37, 512).unwrap())
            .collect();
        for (i, a) in all.iter().enumerate() {
            if i % 2 == 0 {
                tlsf.free(*a);
            }
        }
        tlsf.check();
        for (i, a) in all.iter().enumerate() {
            if i % 2 == 1 {
                tlsf.free(*a);
            }
        }
        tlsf.check();
        assert!(tlsf.is_empty());
        assert_eq!(tlsf.used(), 0);
        assert_eq!(tlsf.largest_free(), 4 * MIB);
    }

    #[test]
    fn a_full_allocator_says_none_and_recovers() {
        let mut tlsf = Tlsf::new(64 * 1024);
        let a = tlsf.alloc(64 * 1024, 1).unwrap();
        assert_eq!(tlsf.alloc(1, 1), None);
        assert_eq!(tlsf.alloc(u64::MAX, 1), None);
        assert_eq!(tlsf.alloc(1, 1 << 62), None);
        tlsf.free(a);
        assert!(tlsf.alloc(64 * 1024, 1).is_some());
    }

    #[test]
    fn random_operations_match_the_reference() {
        for seed in 1..=8u64 {
            let capacity = 64 * MIB;
            let mut tlsf = Tlsf::new(capacity);
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut reference = Reference::default();
            let mut live: Vec<Allocation> = Vec::new();
            for step in 0..4000 {
                if live.is_empty() || rng.below(100) < 55 {
                    let range = if rng.below(10) == 0 {
                        4 * MIB
                    } else {
                        64 * 1024
                    };
                    let size = 1 + rng.below(range);
                    let align = 1 << rng.below(17);
                    if let Some(a) = tlsf.alloc(size, align) {
                        reference.insert(&a, size, align, capacity);
                        live.push(a);
                    }
                } else {
                    let a = live.swap_remove(rng.below(live.len() as u64) as usize);
                    reference.0.remove(&a.offset);
                    tlsf.free(a);
                }
                if step % 500 == 0 {
                    tlsf.check();
                }
                let held: u64 = live.iter().map(|a| a.size).sum();
                assert_eq!(tlsf.used(), held, "every byte is accounted for");
            }
            for a in live.drain(..) {
                tlsf.free(a);
            }
            tlsf.check();
            assert_eq!(tlsf.largest_free(), capacity, "every byte comes back");
        }
    }

    /// 10,000 allocations of a render frame's mix (a few large targets, many small buffers),
    /// each freed after a random lifetime, in one 256 MiB block. The bounds are what this mix
    /// measures, with headroom: the free bytes stay in ranges large enough for the largest
    /// request while the block is about 70% full; a regression in merging or good-fit search
    /// shows as a failed allocation or a jump past them.
    #[test]
    fn churn_keeps_fragmentation_bounded() {
        let capacity = 256 * MIB;
        let mut tlsf = Tlsf::new(capacity);
        let mut rng = Rng(0x5eed);
        let mut live: Vec<(u32, Allocation)> = Vec::new();
        let mut worst: f32 = 0.0;
        let mut min_largest = u64::MAX;
        let mut peak_live = 0;
        let mut asked_total = 0u64;
        let mut given_total = 0u64;
        for step in 0..10_000u32 {
            live.retain(|(until, a)| {
                if *until <= step {
                    tlsf.free(*a);
                    false
                } else {
                    true
                }
            });
            let size = match rng.below(100) {
                0..=2 => 4 * MIB + rng.below(12 * MIB),
                3..=20 => 64 * 1024 + rng.below(MIB),
                _ => 256 + rng.below(32 * 1024),
            };
            let align = [256u64, 4096, 65536][rng.below(3) as usize];
            let a = tlsf.alloc(size, align).unwrap_or_else(|| {
                panic!(
                    "step {step}: {size} did not fit; {} free",
                    tlsf.free_bytes()
                )
            });
            asked_total += size;
            given_total += a.size;
            live.push((step + 1 + rng.below(400) as u32, a));
            if step > 1000 {
                worst = worst.max(tlsf.fragmentation());
                min_largest = min_largest.min(tlsf.largest_free());
                peak_live = peak_live.max(tlsf.used());
            }
        }
        tlsf.check();
        // Measured: the live set peaks near 70% of the block, the fragmentation metric near 0.70,
        // and the largest free range never drops below 55 MiB.
        assert!(
            peak_live > capacity / 2,
            "the mix fills the block past half"
        );
        assert!(worst < 0.8, "fragmentation reached {worst}");
        assert!(
            min_largest >= 16 * MIB,
            "a 16 MiB range (the largest request) was always free; the least was {min_largest}"
        );
        // Rounding to the quantum is the only waste inside an allocation.
        assert!(given_total - asked_total <= 10_000 * QUANTUM);
    }

    #[test]
    fn a_stale_allocation_frees_nothing() {
        let mut tlsf = Tlsf::new(1 << 20);
        let first = tlsf.alloc(4096, 256).unwrap();
        let stale = first;
        assert!(tlsf.free(first));
        // The same place again, as another owner's smaller range.
        let second = tlsf.alloc(1024, 256).unwrap();
        assert_eq!(second.offset, stale.offset);
        let used = tlsf.used();
        assert!(!tlsf.free(stale), "its size is another owner's");
        assert_eq!(tlsf.used(), used);
        assert!(tlsf.free(second));
        assert!(!tlsf.free(second), "already free");
        assert!(tlsf.is_empty());
    }
}
