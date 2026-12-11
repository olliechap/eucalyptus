//! An arena for each streamed world cell, released in one call when the cell unloads.
//!
//! A [`CellArena`] is one tagged [`VirtualRange`]: its address space is reserved once, pages
//! are committed as the cell's data fills it and charged to the tag, and nothing is committed
//! until the first allocation, so opening one costs a mapping and no memory. Dropping it unmaps
//! the whole range and returns the charge, however many allocations were made: unloading a cell
//! is one call and frees no allocation one by one.
//!
//! [`CellArenas`] is the set one subsystem keeps under one tag (world partition's staging, a
//! terrain tile cache), and reports what every cell holds for a streaming view. Memory sits
//! under world partition, so a cell is a plain `u64` here: the owner passes its cell id's bits.
//!
//! Allocating takes no lock and touches no atomic until the arena has to commit more pages,
//! which reserves against the tag's budget (module rule 2).
//!
//! A reader that cannot borrow the arena (a world resource, while the arena's owner keeps it)
//! takes an [`ArenaView`] of what was stored: it keeps the arena's mapping, and the tag's
//! charge for it, until the last view goes (TERR-29). An arena with no views is freed when it
//! drops, as before.

use std::alloc::Layout;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::r#virtual::VirtualRange;
use crate::{MemTag, MemoryError};

/// The setting a cell arena's reserve is read from, in MB ([`CellArenaConfig::reserve_bytes`]).
/// World partition reads it for its arenas (WPART-22).
pub const CELL_ARENA_RESERVE_SETTING: &str = "mem.cell_arena_reserve_mb";
/// The setting a cell arena's commit step is read from, in KB
/// ([`CellArenaConfig::commit_step_bytes`]).
pub const CELL_ARENA_COMMIT_SETTING: &str = "mem.cell_arena_commit_kb";

/// The setting the browser build's cap on a cell arena's reserve is read from, in MB
/// ([`WEB_CELL_ARENA_RESERVE`] is its default, [`CellArenaConfig::web_reserve_bytes`] the
/// value). World partition reads it for its arenas (WPART-34).
pub const WEB_CELL_ARENA_RESERVE_SETTING: &str = "mem.web_cell_arena_reserve_mb";

/// The most a cell arena reserves in a browser build, whatever [`CellArenaConfig::reserve_bytes`]
/// asks (MEM-19): the default of [`WEB_CELL_ARENA_RESERVE_SETTING`]. A browser has no virtual memory, so a range takes its whole reserve from linear
/// memory at its first allocation, and the page's linear memory has a 4 GiB ceiling (often less):
/// 64 MB a cell, the native default, would hold that much for every open cell. A cell that needs
/// more fails its allocation with [`MemoryError::OutOfMemory`], as a native cell past its reserve
/// does.
pub const WEB_CELL_ARENA_RESERVE: usize = 16 << 20;

/// The reserve a cell arena made by `config` takes on this build:
/// [`CellArenaConfig::web_reserve_bytes`] at most on wasm32 (and with `--cfg euc_web_memory`,
/// which runs the browser build's ranges on any host), else [`CellArenaConfig::reserve_bytes`].
pub fn cell_arena_reserve(config: &CellArenaConfig) -> usize {
    if WEB_CELL_ARENAS {
        config.reserve_bytes.min(config.web_reserve_bytes)
    } else {
        config.reserve_bytes
    }
}

/// Whether this build's cell arenas take their whole (web-capped) reserve at their first
/// allocation: wasm32, or `--cfg euc_web_memory` (MEM-19).
pub const WEB_CELL_ARENAS: bool = crate::r#virtual::WHOLE_BLOCKS;

/// How a subsystem's cell arenas are made. The defaults are those of
/// `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb`, under [`MemTag::World`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellArenaConfig {
    /// The tag every arena's committed bytes are charged to.
    pub tag: MemTag,
    /// Address space reserved for each cell, rounded up to whole pages: the most one cell can
    /// hold. It costs no memory until it is used.
    pub reserve_bytes: usize,
    /// The least an arena commits when it grows; 0 commits only the pages an allocation needs.
    pub commit_step_bytes: usize,
    /// The most each arena reserves in a browser build, whatever `reserve_bytes` asks:
    /// `mem.web_cell_arena_reserve_mb` ([`WEB_CELL_ARENA_RESERVE`] by default, WPART-34).
    pub web_reserve_bytes: usize,
}

impl Default for CellArenaConfig {
    fn default() -> Self {
        Self {
            tag: MemTag::World,
            reserve_bytes: 64 << 20,
            commit_step_bytes: 64 << 10,
            web_reserve_bytes: WEB_CELL_ARENA_RESERVE,
        }
    }
}

/// What one cell's arena holds: a row of a streaming view's memory by cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellMemory {
    pub cell: u64,
    pub tag: MemTag,
    /// Bytes handed out, padding included.
    pub used_bytes: u64,
    /// Bytes backed by memory and charged to the tag.
    pub committed_bytes: u64,
    /// Address space held: the most the cell can hold.
    pub reserved_bytes: u64,
}

/// Every arena's serial, so a handle reads only from the arena that made it.
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// A slice stored in a [`CellArena`] with [`CellArena::store_slice`], kept by its offset
/// instead of a borrow, so its owner can keep it beside the arena set from one call to the
/// next and read it with [`CellArena::slice`]. It reads only from the arena that made it, and
/// only while that arena lives: a handle kept past [`CellArenas::release`] reads nothing from
/// any arena made since.
pub struct ArenaSlice<T> {
    arena: u64,
    offset: usize,
    len: usize,
    _values: PhantomData<fn() -> T>,
}

impl<T> ArenaSlice<T> {
    /// The number of values.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<T> Clone for ArenaSlice<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ArenaSlice<T> {}

impl<T> PartialEq for ArenaSlice<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.arena, self.offset, self.len) == (other.arena, other.offset, other.len)
    }
}

impl<T> Eq for ArenaSlice<T> {}

impl<T> std::fmt::Debug for ArenaSlice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArenaSlice")
            .field("arena", &self.arena)
            .field("offset", &self.offset)
            .field("len", &self.len)
            .finish()
    }
}

/// A bump allocator for one cell's data, freed as a whole when it drops (or, when it has
/// handed out [`ArenaView`]s, when the last of them drops).
///
/// [`alloc`](Self::alloc) takes `&self`, so many allocations can be live at once, and each
/// lives as long as the borrow of the arena. Values are never dropped: keep plain data in it,
/// or drop values yourself before the arena goes. It is `Send` and not `Sync`, so a job can
/// fill one and hand it back.
pub struct CellArena {
    cell: u64,
    tag: MemTag,
    /// Unique in the process: what an [`ArenaSlice`] checks it reads from.
    serial: u64,
    /// Shared with the arena's views, which keep the mapping alive and never call into it.
    range: Arc<SharedRange>,
    /// `Arc<SharedRange>` is `Sync`; the arena must not be, since `alloc` moves the range's
    /// cursor through a `&self`.
    _not_sync: PhantomData<Cell<()>>,
}

/// A cell arena's mapping, behind the reference count its views share (TERR-29). Private:
/// only the arena calls into the range; a view only holds the count.
struct SharedRange(VirtualRange);

// SAFETY: a `SharedRange` is reached through an `Arc` held by exactly one `CellArena` (not
// `Sync`, so used by one thread at a time) and by any number of `ArenaView`s, which never call
// a method of the range or read its cells: they read only the bytes the arena stored before
// the view was made, which nothing writes again. So the range's `Cell`s are only ever touched
// by one thread at a time; the last `Arc` to drop runs the range's `Drop` alone, after the
// `Arc`'s release and acquire ordering has made every earlier write visible to it.
unsafe impl Sync for SharedRange {}

/// A read-only view of a slice stored in a [`CellArena`], made by [`CellArena::view`]. It
/// keeps the arena's mapping, and the tag's charge for it, alive while it lives, so a reader
/// that cannot borrow the arena (such as a world resource) can keep a cell's data for the
/// cell's life without a second copy (TERR-29). Dropping the arena, or releasing its cell,
/// does not free pages a view still reads: they go, and the tag is given their charge back,
/// when the last view of the arena drops. `Send` and `Sync` as `&[T]` is.
pub struct ArenaView<T> {
    _keep: Arc<SharedRange>,
    ptr: NonNull<T>,
    len: usize,
}

// SAFETY: a view is a shared borrow of `len` values that nothing writes while it lives (see
// `CellArena::view`), plus a reference count; sending or sharing it is sending or sharing a
// `&[T]`, which needs `T: Sync`.
unsafe impl<T: Sync> Send for ArenaView<T> {}
// SAFETY: as for `Send`.
unsafe impl<T: Sync> Sync for ArenaView<T> {}

impl<T> Deref for ArenaView<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        // SAFETY: `CellArena::view` made `ptr` and `len` from a slice the arena stored: `len`
        // initialised `T`s at `ptr`, aligned for `T` (or a dangling pointer for no bytes). The
        // mapping stays until `_keep`, the last count of it, drops, and the arena never hands
        // that region out or writes it again (its cursor only moves forward and it has no
        // reset), so the values are unchanged for as long as the returned borrow of `self`.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl<T> Clone for ArenaView<T> {
    fn clone(&self) -> Self {
        Self {
            _keep: Arc::clone(&self._keep),
            ptr: self.ptr,
            len: self.len,
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for ArenaView<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl CellArena {
    /// Reserves [`cell_arena_reserve`] of `config` (`config.reserve_bytes`, capped at
    /// `config.web_reserve_bytes` on wasm32) for `cell` and commits none of it.
    pub fn new(cell: u64, config: &CellArenaConfig) -> Result<Self, MemoryError> {
        Ok(Self {
            cell,
            tag: config.tag,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            range: Arc::new(SharedRange(
                VirtualRange::reserve_tagged(cell_arena_reserve(config), config.tag)?
                    .with_commit_step(config.commit_step_bytes),
            )),
            _not_sync: PhantomData,
        })
    }

    fn range(&self) -> &VirtualRange {
        &self.range.0
    }

    pub fn cell(&self) -> u64 {
        self.cell
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    /// Moves `value` into the arena. Refused past the cell's reservation or over the tag's
    /// hard budget; the second is heard as pressure on the tag.
    // As `Arena::alloc`: each call hands out a fresh region no other borrow covers.
    #[allow(clippy::mut_from_ref)]
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError> {
        let ptr = self.range().alloc(Layout::new::<T>())?.cast::<T>();
        // SAFETY: `ptr` is committed, aligned for `T`, sized for it, and covered by no other
        // live allocation: the range's cursor only moves forward, and the range is unmapped
        // only when the arena drops, which cannot happen while the returned borrow of `self`
        // is live.
        unsafe {
            ptr.as_ptr().write(value);
            Ok(&mut *ptr.as_ptr())
        }
    }

    /// Copies `values` into the arena. A slice of no bytes takes no space.
    #[allow(clippy::mut_from_ref)]
    pub fn alloc_slice_copy<T: Copy>(&self, values: &[T]) -> Result<&mut [T], MemoryError> {
        if std::mem::size_of_val(values) == 0 {
            // SAFETY: a slice of no bytes (empty, or of a zero-sized type) is valid at any
            // aligned non-null address, and a dangling pointer is one.
            return Ok(unsafe {
                std::slice::from_raw_parts_mut(NonNull::<T>::dangling().as_ptr(), values.len())
            });
        }
        let ptr = self.range().alloc(Layout::for_value(values))?.cast::<T>();
        // SAFETY: `ptr` is committed, aligned for `T` and sized for `values.len()` of them. It
        // cannot overlap `values`: the region was handed out just now, and no slice borrowed
        // from this arena reaches past the cursor. As in `alloc`, nothing else covers the
        // region while the returned borrow is live.
        unsafe {
            std::ptr::copy_nonoverlapping(values.as_ptr(), ptr.as_ptr(), values.len());
            Ok(std::slice::from_raw_parts_mut(ptr.as_ptr(), values.len()))
        }
    }

    /// Copies `values` into the arena and gives a handle to them that does not borrow the
    /// arena: read them back with [`Self::slice`]. Refused as [`Self::alloc_slice_copy`] is.
    pub fn store_slice<T: Copy>(&self, values: &[T]) -> Result<ArenaSlice<T>, MemoryError> {
        let offset = if std::mem::size_of_val(values) == 0 {
            // Nothing to store; `slice` gives a slice of no bytes for it.
            0
        } else {
            let stored = self.alloc_slice_copy(values)?;
            stored.as_ptr() as usize - self.range().base().as_ptr() as usize
        };
        Ok(ArenaSlice {
            arena: self.serial,
            offset,
            len: values.len(),
            _values: PhantomData,
        })
    }

    /// The values `at` was stored from, or `None` when `at` was made by another arena.
    pub fn slice<T: Copy>(&self, at: ArenaSlice<T>) -> Option<&[T]> {
        if at.arena != self.serial {
            return None;
        }
        let bytes = at.len.checked_mul(std::mem::size_of::<T>())?;
        if bytes == 0 {
            // SAFETY: a slice of no bytes is valid at any aligned non-null address, and a
            // dangling pointer is one.
            return Some(unsafe {
                std::slice::from_raw_parts(NonNull::<T>::dangling().as_ptr(), at.len)
            });
        }
        // Always true for a handle this arena made; checked so a bug cannot read past it.
        if at.offset.checked_add(bytes)? > self.range().used() {
            return None;
        }
        // SAFETY: the serials match, so `store_slice::<T>` on this arena made `at`: it copied
        // `at.len` valid `T`s to `base + at.offset` with `alloc_slice_copy`, which aligned the
        // region for `T`. The region is committed until the arena drops, which cannot happen
        // while the returned borrow of `self` lives, and the arena never hands it out again
        // (its cursor only moves forward and it has no reset). The `&mut` that
        // `alloc_slice_copy` returned ended inside `store_slice`, so only shared borrows of
        // the region exist. `T: Copy`, so the bits copied in are a valid `T` to read.
        Some(unsafe {
            std::slice::from_raw_parts(
                self.range().base().as_ptr().add(at.offset).cast::<T>(),
                at.len,
            )
        })
    }

    /// A view of what `at` was stored from that does not borrow the arena and keeps its
    /// mapping while it lives ([`ArenaView`]), or `None` when `at` was made by another arena.
    pub fn view<T: Copy + Send + Sync>(&self, at: ArenaSlice<T>) -> Option<ArenaView<T>> {
        let values = self.slice(at)?;
        let ptr = if std::mem::size_of_val(values) == 0 {
            NonNull::dangling()
        } else {
            // From the range's base, as `slice` reads, rather than from the borrow `slice`
            // gave, so the view's pointer does not depend on a borrow of `self` that ends here.
            // SAFETY: `slice` checked that `at.offset + len * size_of::<T>()` is within the
            // bytes handed out, so the offset is inside the mapping.
            unsafe { self.range().base().add(at.offset).cast::<T>() }
        };
        Some(ArenaView {
            _keep: Arc::clone(&self.range),
            ptr,
            len: at.len,
        })
    }

    /// `layout.size()` bytes at `layout.align()`, for a caller that writes them itself. The
    /// bytes are zero the first time a page is used and are not initialised for Rust: write
    /// before reading. Valid until the arena drops.
    pub fn alloc_layout(&self, layout: Layout) -> Result<NonNull<u8>, MemoryError> {
        self.range().alloc(layout)
    }

    pub fn used_bytes(&self) -> usize {
        self.range().used()
    }

    pub fn committed_bytes(&self) -> usize {
        self.range().committed()
    }

    pub fn reserved_bytes(&self) -> usize {
        self.range().reserved()
    }

    /// The arena's row for a report by cell.
    pub fn memory(&self) -> CellMemory {
        CellMemory {
            cell: self.cell,
            tag: self.tag,
            used_bytes: self.range().used() as u64,
            committed_bytes: self.range().committed() as u64,
            reserved_bytes: self.range().reserved() as u64,
        }
    }
}

impl std::fmt::Debug for CellArena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CellArena")
            .field("cell", &self.cell)
            .field("range", self.range())
            .finish()
    }
}

/// One subsystem's cell arenas, by cell id.
///
/// Borrows of a cell's data come from `&self`, and [`release`](Self::release) takes
/// `&mut self`, so nothing can still point into a cell when it is released.
#[derive(Debug)]
pub struct CellArenas {
    config: CellArenaConfig,
    cells: BTreeMap<u64, CellArena>,
}

impl CellArenas {
    pub fn new(config: CellArenaConfig) -> Self {
        Self {
            config,
            cells: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &CellArenaConfig {
        &self.config
    }

    /// The arena of `cell`, made if the cell has none.
    pub fn open(&mut self, cell: u64) -> Result<&CellArena, MemoryError> {
        use std::collections::btree_map::Entry;
        Ok(match self.cells.entry(cell) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(CellArena::new(cell, &self.config)?),
        })
    }

    pub fn get(&self, cell: u64) -> Option<&CellArena> {
        self.cells.get(&cell)
    }

    /// Takes in an arena filled elsewhere, such as by a background job. Hands it back when
    /// its cell already has one or its tag is not this set's.
    pub fn adopt(&mut self, arena: CellArena) -> Result<(), CellArena> {
        if arena.tag != self.config.tag || self.cells.contains_key(&arena.cell) {
            return Err(arena);
        }
        self.cells.insert(arena.cell, arena);
        Ok(())
    }

    /// Takes `cell`'s arena out without freeing it, to fill on another thread and
    /// [`adopt`](Self::adopt) again, or to drop there.
    pub fn take(&mut self, cell: u64) -> Option<CellArena> {
        self.cells.remove(&cell)
    }

    /// Frees everything `cell` holds in one call: unmaps its arena and returns the charge to
    /// the tag. Gives what it held, or `None` for a cell with no arena. Pages an
    /// [`ArenaView`] of the arena still reads stay mapped and charged until the last view
    /// drops; the set no longer counts them.
    pub fn release(&mut self, cell: u64) -> Option<CellMemory> {
        self.cells.remove(&cell).map(|arena| arena.memory())
    }

    /// Releases every cell. Returns the committed bytes given back.
    pub fn release_all(&mut self) -> u64 {
        let committed = self.committed_bytes();
        self.cells.clear();
        committed
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Bytes committed across every cell: what the set has charged to its tag.
    pub fn committed_bytes(&self) -> u64 {
        self.cells
            .values()
            .map(|arena| arena.range().committed() as u64)
            .sum()
    }

    /// Bytes handed out across every cell, padding included.
    pub fn used_bytes(&self) -> u64 {
        self.cells
            .values()
            .map(|arena| arena.range().used() as u64)
            .sum()
    }

    /// Appends a row for every cell to `out`, ascending by cell id. The caller keeps and
    /// clears `out`, so a view that asks every tick does not allocate once it has grown.
    pub fn report(&self, out: &mut Vec<CellMemory>) {
        out.extend(self.cells.values().map(CellArena::memory));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::test_budgets as budgets;
    use crate::{MemoryBudget, MemorySystem, PressureLevel, PressureScope};

    fn config(tag: MemTag) -> CellArenaConfig {
        CellArenaConfig {
            tag,
            reserve_bytes: 256 << 10,
            commit_step_bytes: 16 << 10,
            ..CellArenaConfig::default()
        }
    }

    #[test]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn a_web_cell_takes_a_capped_block_at_its_first_allocation_and_is_charged_for_it() {
        // MEM-19. On wasm32 (`xtask wasm-test`): opening takes nothing, the first allocation
        // takes the whole capped block from linear memory, and the tag is charged exactly that.
        // Natively, the same calls commit a step of the 64 MB reserve.
        let _budgets = budgets();
        let tag = MemTag(231);
        let config = CellArenaConfig {
            tag,
            ..CellArenaConfig::default()
        };
        let before = MemorySystem::reserved_bytes(tag);
        let mut cells = CellArenas::new(config);
        let linear_before = crate::linear_memory_bytes();
        let arena = cells.open(1).unwrap();
        assert_eq!(arena.committed_bytes(), 0, "opening commits nothing");
        assert_eq!(MemorySystem::reserved_bytes(tag), before);
        if let (Some(was), Some(now)) = (linear_before, crate::linear_memory_bytes()) {
            assert!(
                now - was < WEB_CELL_ARENA_RESERVE as u64 / 2,
                "opening took linear memory: {was} to {now}"
            );
        }
        assert_eq!(*arena.alloc(7u64).unwrap(), 7);
        let held = cells.get(1).unwrap().memory();
        if crate::r#virtual::WHOLE_BLOCKS {
            assert_eq!(held.reserved_bytes, WEB_CELL_ARENA_RESERVE as u64);
            assert!(held.reserved_bytes < config.reserve_bytes as u64);
            assert_eq!(
                held.committed_bytes, held.reserved_bytes,
                "the block taken is the whole capped reserve"
            );
        } else {
            assert_eq!(held.reserved_bytes, config.reserve_bytes as u64);
            assert!(held.committed_bytes < held.reserved_bytes);
        }
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + held.committed_bytes,
            "the tag is charged what the cell holds"
        );
        cells.release(1);
        assert_eq!(MemorySystem::reserved_bytes(tag), before);
    }

    #[test]
    fn a_cell_is_released_in_one_call() {
        let _budgets = budgets();
        let tag = MemTag(230);
        let before = MemorySystem::reserved_bytes(tag);
        let mut cells = CellArenas::new(config(tag));
        let arena = cells.open(7).unwrap();
        assert_eq!(arena.committed_bytes(), 0, "opening commits nothing");
        assert_eq!(MemorySystem::reserved_bytes(tag), before);
        for n in 0..5_000u64 {
            assert_eq!(*arena.alloc(n).unwrap(), n);
        }
        let held = cells.get(7).unwrap().memory();
        assert_eq!(held.used_bytes, 40_000);
        assert!(held.committed_bytes >= held.used_bytes);
        assert_eq!(held.reserved_bytes, 256 << 10);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + held.committed_bytes,
            "committed bytes are charged to the tag"
        );
        assert_eq!(cells.release(7), Some(held));
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before,
            "the charge is back"
        );
        assert!(cells.is_empty() && cells.release(7).is_none());
    }

    #[test]
    fn cells_do_not_share_memory() {
        let _budgets = budgets();
        let mut cells = CellArenas::new(config(MemTag(231)));
        cells.open(1).unwrap();
        cells.open(2).unwrap();
        let a = cells.get(1).unwrap().alloc([1u8; 4096]).unwrap();
        let b = cells.get(2).unwrap().alloc([2u8; 4096]).unwrap();
        let again = cells.get(1).unwrap().alloc([3u8; 4096]).unwrap();
        assert!(a.iter().all(|x| *x == 1) && b.iter().all(|x| *x == 2));
        assert!(again.iter().all(|x| *x == 3));
        let kept = b as *const [u8; 4096];
        assert!(cells.release(1).is_some());
        // Cell 2 is untouched by cell 1's release.
        let b = cells.get(2).unwrap();
        assert_eq!(b.used_bytes(), 4096);
        // SAFETY: cell 2's arena is still alive, so its first allocation is still mapped, and
        // no other borrow of it is live.
        assert!(unsafe { &*kept }.iter().all(|x| *x == 2));
        assert_eq!(cells.len(), 1);
    }

    #[test]
    fn a_stored_slice_reads_back_from_its_own_arena_only() {
        let _budgets = budgets();
        let mut cells = CellArenas::new(config(MemTag(233)));
        let a = cells.open(1).unwrap();
        let offsets = a.store_slice(&[3u32, 1, 4, 1, 5]).unwrap();
        let pairs = a.store_slice(&[(7u32, 2u16), (9, 4)]).unwrap();
        let nothing = a.store_slice::<u64>(&[]).unwrap();
        let units = a.store_slice(&[(), (), ()]).unwrap();
        assert_eq!(
            (offsets.len(), nothing.is_empty(), units.len()),
            (5, true, 3)
        );
        let a = cells.get(1).unwrap();
        assert_eq!(a.slice(offsets), Some(&[3u32, 1, 4, 1, 5][..]));
        assert_eq!(a.slice(pairs), Some(&[(7u32, 2u16), (9, 4)][..]));
        assert_eq!(a.slice(nothing), Some(&[][..]));
        assert_eq!(a.slice(units).map(<[()]>::len), Some(3));
        // Another cell's arena, and the same cell's arena made again, read nothing.
        let b = cells.open(2).unwrap();
        assert_eq!(b.slice(offsets), None);
        cells.release(1);
        let again = cells.open(1).unwrap();
        assert_eq!(again.store_slice(&[0u32; 5]).unwrap().len(), 5);
        assert_eq!(again.slice(offsets), None);
        // A handle is plain data: copied, compared, kept anywhere.
        let copy = offsets;
        assert_eq!(copy, offsets);
    }

    #[test]
    fn a_view_outlives_its_arena_and_keeps_the_charge_until_it_goes() {
        let _budgets = budgets();
        let tag = MemTag(225);
        let before = MemorySystem::reserved_bytes(tag);
        let mut cells = CellArenas::new(config(tag));
        let a = cells.open(1).unwrap();
        let heights = a.store_slice(&[3u16, 1, 4, 1, 5, 9]).unwrap();
        let pairs = a.store_slice(&[(7u32, 2u16), (9, 4)]).unwrap();
        let nothing = a.store_slice::<u64>(&[]).unwrap();
        let view = a.view(heights).unwrap();
        let other = a.view(pairs).unwrap();
        let empty = a.view(nothing).unwrap();
        // Storing more after a view is made leaves what it reads alone.
        let later = a.store_slice(&[0xAAu8; 40_000]).unwrap();
        assert_eq!(&*view, &[3u16, 1, 4, 1, 5, 9][..]);
        assert_eq!(&*other, &[(7u32, 2u16), (9, 4)][..]);
        assert!(empty.is_empty());
        let held = cells.get(1).unwrap().memory();
        assert!(held.committed_bytes > 0);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + held.committed_bytes
        );

        // The release gives the set's row back and keeps the pages the views read.
        assert_eq!(cells.release(1), Some(held));
        assert_eq!(cells.committed_bytes(), 0);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + held.committed_bytes,
            "the views keep the charge"
        );
        let copy = view.clone();
        drop(view);
        drop(other);
        assert_eq!(&*copy, &[3u16, 1, 4, 1, 5, 9][..]);
        assert_eq!(format!("{copy:?}"), "[3, 1, 4, 1, 5, 9]");
        drop(copy);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + held.committed_bytes,
            "an empty view keeps the mapping too"
        );
        drop(empty);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before,
            "the charge is back"
        );
        // A handle of a released arena gives no view from any arena made since.
        let again = cells.open(1).unwrap();
        assert!(again.view(heights).is_none() && again.view(later).is_none());
    }

    #[test]
    fn a_view_reads_on_another_thread_while_the_arena_fills() {
        let _budgets = budgets();
        let mut cells = CellArenas::new(config(MemTag(226)));
        let a = cells.open(1).unwrap();
        let values: Vec<u64> = (0..1_000).collect();
        let view = a.view(a.store_slice(&values).unwrap()).unwrap();
        let reader = {
            let view = view.clone();
            std::thread::spawn(move || view.iter().sum::<u64>())
        };
        // The arena goes on filling (and committing) while the other thread reads.
        for n in 0..2_000u64 {
            a.store_slice(&[n; 4]).unwrap();
        }
        assert_eq!(reader.join().unwrap(), 499_500);
        cells.release(1);
        assert_eq!(view.len(), 1_000);
        assert_eq!(view[999], 999);
    }

    #[test]
    fn a_store_past_the_reserve_is_refused() {
        let _budgets = budgets();
        let arena = CellArena::new(5, &config(MemTag(234))).unwrap();
        let big = vec![1u8; 300 << 10];
        assert!(matches!(
            arena.store_slice(&big),
            Err(MemoryError::OutOfMemory { .. })
        ));
        let fits = arena.store_slice(&big[..100 << 10]).unwrap();
        assert_eq!(arena.slice(fits).map(<[u8]>::len), Some(100 << 10));
    }

    #[test]
    fn an_arena_stops_at_its_reserve() {
        let _budgets = budgets();
        let arena = CellArena::new(3, &config(MemTag(232))).unwrap();
        let mut made = 0;
        let err = loop {
            match arena.alloc([0u8; 4096]) {
                Ok(_) => made += 1,
                Err(err) => break err,
            }
        };
        assert_eq!(made, 64, "256 KiB of 4 KiB blocks");
        assert!(
            matches!(
                err,
                MemoryError::OutOfMemory {
                    available: 262_144,
                    ..
                }
            ),
            "{err}"
        );
        assert_eq!(arena.committed_bytes(), arena.reserved_bytes());
        assert!(CellArena::new(
            4,
            &CellArenaConfig {
                reserve_bytes: 0,
                ..config(MemTag(232))
            }
        )
        .is_err());
    }

    #[test]
    fn a_cell_over_the_tags_budget_is_refused_and_heard() {
        let _budgets = budgets();
        let tag = MemTag(233);
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 0,
            hard_bytes: 64 << 10,
        }]);
        let mut cells = CellArenas::new(config(tag));
        cells.open(1).unwrap();
        cells.open(2).unwrap();
        // Cell 1 takes 48 KiB of the tag's 64 KiB; cell 2 then cannot have 32 KiB.
        cells.get(1).unwrap().alloc([0u8; 48 << 10]).unwrap();
        assert!(cells.get(2).unwrap().alloc([0u8; 32 << 10]).is_err());
        assert_eq!(
            MemorySystem::scope_pressure(PressureScope::Tag(tag)).level,
            PressureLevel::Hard
        );
        assert_eq!(cells.get(2).unwrap().committed_bytes(), 0);
        // Unloading cell 1 makes room, and the refusal is over.
        cells.release(1).unwrap();
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        cells.get(2).unwrap().alloc([0u8; 32 << 10]).unwrap();
        assert_eq!(cells.release_all(), 32 << 10);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn the_report_lists_cells_by_id() {
        let _budgets = budgets();
        let tag = MemTag(234);
        let mut cells = CellArenas::new(config(tag));
        for cell in [9, 2, u64::MAX, 5] {
            let arena = cells.open(cell).unwrap();
            arena.alloc_slice_copy(&[cell; 3]).unwrap();
        }
        // Opening a cell again gives the arena it has.
        assert_eq!(cells.open(9).unwrap().used_bytes(), 24);
        let mut rows = Vec::new();
        cells.report(&mut rows);
        assert_eq!(
            rows.iter().map(|r| r.cell).collect::<Vec<_>>(),
            vec![2, 5, 9, u64::MAX]
        );
        assert!(rows.iter().all(|r| r.tag == tag && r.used_bytes == 24));
        assert_eq!(
            rows.iter().map(|r| r.committed_bytes).sum::<u64>(),
            cells.committed_bytes()
        );
        assert_eq!(cells.config().tag, tag);
    }

    #[test]
    fn a_job_can_fill_an_arena_and_hand_it_back() {
        let _budgets = budgets();
        let tag = MemTag(235);
        let before = MemorySystem::reserved_bytes(tag);
        let mut cells = CellArenas::new(config(tag));
        cells.open(11).unwrap();
        let arena = cells.take(11).unwrap();
        assert!(cells.get(11).is_none());
        let arena = std::thread::spawn(move || {
            arena.alloc_slice_copy(&[7u32; 1000]).unwrap();
            arena
        })
        .join()
        .unwrap();
        cells.adopt(arena).unwrap();
        assert_eq!(cells.get(11).unwrap().used_bytes(), 4000);
        // An arena made by the job itself is adopted the same way.
        let made = CellArena::new(12, cells.config()).unwrap();
        cells.adopt(made).unwrap();
        assert_eq!(cells.len(), 2);
        drop(cells);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before,
            "dropping the set frees it"
        );
    }

    #[test]
    fn adopting_a_second_arena_for_a_cell_is_refused() {
        let _budgets = budgets();
        let tag = MemTag(236);
        let mut cells = CellArenas::new(config(tag));
        cells.open(1).unwrap().alloc(5u8).unwrap();
        let second = CellArena::new(1, cells.config()).unwrap();
        let second = cells.adopt(second).unwrap_err();
        assert_eq!(second.cell(), 1);
        assert_eq!(cells.get(1).unwrap().used_bytes(), 1, "the first is kept");
        // An arena under another tag would be charged to the wrong budget.
        let other = CellArena::new(2, &config(MemTag(237))).unwrap();
        assert_eq!(cells.adopt(other).unwrap_err().tag(), MemTag(237));
    }

    #[test]
    fn the_commit_step_is_the_callers() {
        let _budgets = budgets();
        let tag = MemTag(238);
        let page = CellArena::new(1, &config(tag)).unwrap().range().page_size();
        let exact = CellArena::new(
            1,
            &CellArenaConfig {
                commit_step_bytes: 0,
                ..config(tag)
            },
        )
        .unwrap();
        exact.alloc(1u8).unwrap();
        assert_eq!(exact.committed_bytes(), page, "only the page it needs");
        let stepped = CellArena::new(2, &config(tag)).unwrap();
        stepped.alloc(1u8).unwrap();
        assert_eq!(
            stepped.committed_bytes(),
            (16usize << 10).next_multiple_of(page)
        );
        assert_eq!(CellArenaConfig::default().tag, MemTag::World);
    }

    #[test]
    fn slices_are_copied_and_aligned() {
        let _budgets = budgets();
        #[derive(Clone, Copy, PartialEq, Debug)]
        #[repr(align(64))]
        struct Line(u8);
        let arena = CellArena::new(1, &config(MemTag(239))).unwrap();
        arena.alloc(1u8).unwrap();
        let source = [Line(1), Line(2), Line(3)];
        let lines = arena.alloc_slice_copy(&source).unwrap();
        assert_eq!(lines.as_ptr() as usize % 64, 0);
        lines[1].0 = 9;
        assert_eq!((lines[0], lines[1], lines[2]), (Line(1), Line(9), Line(3)));
        assert_eq!(source[1], Line(2), "a copy");
        let used = arena.used_bytes();
        assert!(arena.alloc_slice_copy::<u32>(&[]).unwrap().is_empty());
        assert!(arena.alloc_slice_copy(&[(); 4]).unwrap().len() == 4);
        assert_eq!(arena.used_bytes(), used, "empty slices take no space");
        let raw = arena
            .alloc_layout(Layout::from_size_align(100, 32).unwrap())
            .unwrap();
        assert_eq!(raw.as_ptr() as usize % 32, 0);
        // SAFETY: 100 bytes were just handed out at `raw` and nothing else uses them.
        unsafe { raw.as_ptr().write_bytes(0xAB, 100) };
        assert_eq!(arena.memory().used_bytes as usize, arena.used_bytes());
    }
}
