//! Reserved address space that commits pages as it grows.
//!
//! [`VirtualRange::reserve`] takes address space once and commits none of it. Commits grow from
//! the start of the range, a page at a time or more, so memory in a range never moves.
//! [`VirtualRange::decommit_to`] gives pages back from the top, never below what is in use; a
//! page committed again reads zero (MEM-07). A range made for a tag charges its committed bytes
//! to that tag on [`MemorySystem`], and a commit over the tag's hard budget is refused.
//!
//! On Linux a commit is advisory: `mprotect` makes the pages accessible, and under the default
//! heuristic overcommit the kernel finds the memory when a page is first touched, so a commit
//! that succeeds can still end in the OOM killer. A tagged range's budget is the check that
//! holds there (MEM-11).
//!
//! A browser build (wasm32) has no virtual memory: a range takes its whole reserve as one block of
//! linear memory at its first commit (MEM-19). `--cfg euc_web_memory` selects that backend on any
//! host, so its paths run natively and under Miri (`xtask miri`, MEM-20).

use std::alloc::Layout;
use std::cell::Cell;
use std::ptr::NonNull;

use crate::{MemTag, MemoryError, MemorySystem};

/// A commit that grows by itself grows by at least this much, so a range filled a little at a
/// time does not call the OS for every page.
const COMMIT_STEP: usize = 64 * 1024;

/// Whether ranges take their whole reserve as one block at the first commit: on wasm32, and on
/// any host built with `--cfg euc_web_memory` (MEM-19, MEM-20).
pub(crate) const WHOLE_BLOCKS: bool =
    cfg!(any(all(target_arch = "wasm32", not(miri)), euc_web_memory));

/// Address space reserved once, committed from its start as it grows, and released on drop.
///
/// It also hands out bump allocations from its committed start ([`VirtualRange::alloc`]), which
/// [`reset`](VirtualRange::reset) rewinds without giving any pages back.
pub struct VirtualRange {
    /// With [`WHOLE_BLOCKS`], a placeholder until the first commit takes the block (MEM-19).
    base: Cell<NonNull<u8>>,
    reserved: usize,
    page: usize,
    committed: Cell<usize>,
    used: Cell<usize>,
    /// The least a commit that grows by itself grows by; [`COMMIT_STEP`] unless set.
    step: usize,
    tag: Option<MemTag>,
}

// SAFETY: the range owns its mapping outright: no other value refers to it, and the OS lets any
// thread use or release it. The cells are only reached through the range itself, which is not
// `Sync`, so moving it to another thread moves every access with it.
unsafe impl Send for VirtualRange {}

impl VirtualRange {
    /// Reserves `bytes` of address space, rounded up to whole pages, and commits none of it.
    pub fn reserve(bytes: usize) -> Result<Self, MemoryError> {
        Self::reserve_inner(bytes, None)
    }

    /// As [`reserve`](Self::reserve), charging every committed byte to `tag`.
    pub fn reserve_tagged(bytes: usize, tag: MemTag) -> Result<Self, MemoryError> {
        Self::reserve_inner(bytes, Some(tag))
    }

    fn reserve_inner(bytes: usize, tag: Option<MemTag>) -> Result<Self, MemoryError> {
        let page = sys::page_size();
        let reserved = bytes
            .checked_next_multiple_of(page)
            .filter(|reserved| *reserved > 0)
            .ok_or(MemoryError::BadLayout {
                size: bytes,
                align: page,
            })?;
        let base = sys::reserve(reserved).ok_or(MemoryError::OutOfMemory {
            tag: tag.unwrap_or(MemTag::Untagged).name(),
            needed: reserved,
            available: 0,
        })?;
        Ok(Self {
            base: Cell::new(base),
            reserved,
            page,
            committed: Cell::new(0),
            used: Cell::new(0),
            step: COMMIT_STEP,
            tag,
        })
    }

    /// Sets the least a commit that grows by itself grows by, in place of 64 KiB: 0 commits
    /// only the pages an allocation needs. Many small ranges (a cell arena each) pick a small
    /// step so an almost empty range does not hold a whole step.
    pub(crate) fn with_commit_step(mut self, bytes: usize) -> Self {
        self.step = bytes;
        self
    }

    /// The first byte of the range. Bytes below [`committed`](Self::committed) are readable and
    /// writable; the rest fault.
    pub fn base(&self) -> NonNull<u8> {
        self.base.get()
    }

    pub fn reserved(&self) -> usize {
        self.reserved
    }

    pub fn committed(&self) -> usize {
        self.committed.get()
    }

    /// Bytes handed out by [`alloc`](Self::alloc) since the last reset.
    pub fn used(&self) -> usize {
        self.used.get()
    }

    pub fn page_size(&self) -> usize {
        self.page
    }

    /// Commits at least the first `bytes` of the range. Refuses past the reservation or over
    /// the tag's hard budget, and then commits nothing more.
    pub fn commit_to(&mut self, bytes: usize) -> Result<(), MemoryError> {
        self.grow_to(bytes, bytes)
    }

    /// Rewinds [`alloc`](Self::alloc) to the start. Committed pages stay committed, holding
    /// what was written to them.
    pub fn reset(&mut self) {
        self.used.set(0);
    }

    /// The least a commit that grows by itself grows by ([`with_commit_step`](Self::with_commit_step)).
    pub(crate) fn commit_step(&self) -> usize {
        self.step
    }

    /// Gives back committed pages above max(`bytes`, [`used`](Self::used)), rounded up to a
    /// page; returns the bytes given back and releases their charge. A whole-block (web) range
    /// gives back 0. A decommit the OS refuses gives back nothing and keeps the charge (MEM-07).
    ///
    /// Pages go only from the top, so the range stays one committed span over one reserved one,
    /// and a page committed again reads zero.
    pub fn decommit_to(&mut self, bytes: usize) -> usize {
        if WHOLE_BLOCKS {
            return 0;
        }
        let have = self.committed.get();
        let keep = bytes
            .max(self.used.get())
            .checked_next_multiple_of(self.page)
            .map_or(self.reserved, |keep| keep.min(self.reserved));
        if keep >= have {
            return 0;
        }
        let give = have - keep;
        // SAFETY: `keep..have` lies inside the reservation (`have <= reserved`), both ends are
        // page multiples (`have` is, as every commit is, and `keep` was rounded up to a page, or
        // is the reservation, itself a page multiple), and no allocation the range handed out
        // reaches it: `keep >= used`, and `&mut self` means no borrow of the range is live.
        if !unsafe { decommit(self.base.get().as_ptr().add(keep), give) } {
            return 0;
        }
        // The charge goes only once the OS has taken the pages back.
        self.committed.set(keep);
        if let Some(tag) = self.tag {
            MemorySystem::release(tag, give as u64);
        }
        give
    }

    /// Bump-allocates `layout` from the range, committing more when it runs past the commit.
    #[inline]
    pub fn alloc(&self, layout: Layout) -> Result<NonNull<u8>, MemoryError> {
        // With whole blocks, the first commit replaces the placeholder base with the block it
        // takes, which is aligned only to a page. An offset placed against the placeholder would
        // misalign anything aligned past a page, so the block is taken before anything is
        // placed (MEM-20).
        if WHOLE_BLOCKS && self.committed.get() == 0 && layout.size() <= self.reserved {
            self.grow_to(layout.size(), self.reserved)?;
        }
        let (offset, end) = self.place(layout)?;
        if end > self.committed.get() {
            let wanted = end.max(self.committed.get().saturating_add(self.step));
            self.grow_to(end, wanted.min(self.reserved))?;
        }
        self.used.set(end);
        // SAFETY: `offset <= end <= committed <= reserved`, so the pointer is inside the
        // mapping, and the mapping does not start at null. `base + offset` is a multiple of
        // `layout.align()`, placed against the base the pointer is made from: the base changes
        // only at a whole-block range's first commit, which is made above.
        Ok(unsafe { NonNull::new_unchecked(self.base.get().as_ptr().add(offset)) })
    }

    /// Where `layout` goes after what is used: its offset from the base, aligned in memory, and
    /// its end. Refuses past the reservation.
    #[inline]
    fn place(&self, layout: Layout) -> Result<(usize, usize), MemoryError> {
        let base = self.base.get().as_ptr() as usize;
        let offset = (base + self.used.get())
            .checked_next_multiple_of(layout.align())
            .map(|start| start - base);
        let end = offset.and_then(|offset| offset.checked_add(layout.size()));
        let (Some(offset), Some(end)) = (offset, end) else {
            return Err(self.full(usize::MAX));
        };
        if end > self.reserved {
            return Err(self.full(end));
        }
        Ok((offset, end))
    }

    /// Commits up to `wanted` bytes, rounded to whole pages; `needed <= wanted` is what the
    /// caller cannot do without. When the budget or the OS refuses `wanted`, it tries `needed`
    /// rounded to a page, so a step past what fits the budget does not refuse an allocation
    /// that fits, and the error names `needed` (MEM-11).
    fn grow_to(&self, needed: usize, wanted: usize) -> Result<(), MemoryError> {
        let have = self.committed.get();
        if wanted <= have {
            return Ok(());
        }
        if wanted > self.reserved {
            return Err(self.full(needed));
        }
        let round = |bytes: usize| {
            bytes
                .checked_next_multiple_of(self.page)
                .map_or(self.reserved, |target| target.min(self.reserved))
        };
        let target = round(wanted);
        let fallback = round(needed) < target && needed > have;
        // A step past what is needed is speculative: its refusal is not pressure, so it is
        // reserved quietly, and only a refusal of what is needed reads as Hard (MEM-11).
        match self.commit_from(have, target, needed, !fallback) {
            Err(_) if fallback => self.commit_from(have, round(needed), needed, true),
            done => done,
        }
    }

    /// Commits `have..target`, both page multiples inside the reservation, charging the tag
    /// first and returning the charge if the OS refuses.
    fn commit_from(
        &self,
        have: usize,
        target: usize,
        needed: usize,
        latch: bool,
    ) -> Result<(), MemoryError> {
        // A browser has no virtual memory: the first commit takes the whole block from linear
        // memory, and the tag is charged for all of it, since that is what the page holds
        // (MEM-19). Opening a range takes nothing.
        #[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
        let target = if have == 0 { self.reserved } else { target };
        let grow = target - have;
        if let Some(tag) = self.tag {
            if latch {
                MemorySystem::try_reserve(tag, grow as u64)?;
            } else {
                MemorySystem::try_reserve_quiet(tag, grow as u64)?;
            }
        }
        // With whole blocks, the first commit is taking the block: a refused take leaves the
        // placeholder, nothing committed and nothing to free.
        #[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
        let ok = if have == 0 {
            take(self.reserved)
                .map(|block| self.base.set(block))
                .is_some()
        } else {
            // SAFETY: as below.
            unsafe { commit(self.base.get().as_ptr().add(have), grow) }
        };
        // SAFETY: `have..target` lies inside the reservation and both ends are page multiples
        // (the reservation itself is a page multiple).
        #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
        let ok = unsafe { commit(self.base.get().as_ptr().add(have), grow) };
        if !ok {
            if let Some(tag) = self.tag {
                MemorySystem::release(tag, grow as u64);
            }
            return Err(self.full(needed));
        }
        self.committed.set(target);
        Ok(())
    }

    fn full(&self, needed: usize) -> MemoryError {
        MemoryError::OutOfMemory {
            tag: self.tag.unwrap_or(MemTag::Untagged).name(),
            needed,
            available: self.reserved,
        }
    }
}

impl Drop for VirtualRange {
    fn drop(&mut self) {
        // SAFETY: `base..base + reserved` is the mapping `sys::reserve` made (with whole blocks,
        // the block the first commit took, if it took one), released only here.
        #[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
        if self.committed.get() > 0 {
            // SAFETY: as above; a range with nothing committed took no block.
            unsafe { release_block(self.base.get().as_ptr(), self.reserved) };
        }
        #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
        // SAFETY: as above.
        unsafe {
            sys::release(self.base.get().as_ptr(), self.reserved)
        };
        if let Some(tag) = self.tag {
            MemorySystem::release(tag, self.committed.get() as u64);
        }
    }
}

impl std::fmt::Debug for VirtualRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualRange")
            .field("reserved", &self.reserved)
            .field("committed", &self.committed.get())
            .field("used", &self.used.get())
            .field("tag", &self.tag)
            .finish()
    }
}

/// Commits a page-aligned span of a [`sys::reserve`] mapping. Tests can make it refuse.
///
/// # Safety
///
/// As [`sys::commit`].
unsafe fn commit(ptr: *mut u8, bytes: usize) -> bool {
    #[cfg(test)]
    if REFUSE_COMMITS.with(|n| n.replace(n.get().saturating_sub(1)) > 0) {
        return false;
    }
    // SAFETY: the caller meets `sys::commit`'s contract.
    unsafe { sys::commit(ptr, bytes) }
}

/// Decommits a page-aligned span at the top of a range's commit. Tests can make it refuse.
/// A whole-block range never decommits ([`VirtualRange::decommit_to`] returns first).
///
/// # Safety
///
/// As [`sys::decommit`].
#[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
unsafe fn decommit(ptr: *mut u8, bytes: usize) -> bool {
    #[cfg(test)]
    if REFUSE_DECOMMITS.with(|n| n.replace(n.get().saturating_sub(1)) > 0) {
        return false;
    }
    // SAFETY: the caller meets `sys::decommit`'s contract.
    unsafe { sys::decommit(ptr, bytes) }
}

/// Whole-block ranges give nothing back; never called (`decommit_to` returns first).
///
/// # Safety
///
/// None; it touches nothing.
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
unsafe fn decommit(_ptr: *mut u8, _bytes: usize) -> bool {
    false
}

/// Takes a whole-block range's block ([`sys::take`]). Tests can make it refuse, through the
/// same count as [`commit`].
///
/// In tests every block is aligned to [`TEST_STRIDE`], while the placeholder base is one page
/// past such a boundary, so an offset placed against the placeholder is misaligned for every
/// alignment from 8 KiB to the stride, on every run (MEM-21). Outside tests a block is aligned
/// only to a page.
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
fn take(bytes: usize) -> Option<NonNull<u8>> {
    #[cfg(test)]
    if REFUSE_COMMITS.with(|n| n.replace(n.get().saturating_sub(1)) > 0) {
        return None;
    }
    sys::take(bytes, block_align())
}

/// Releases a block from [`take`].
///
/// # Safety
///
/// `ptr` and `bytes` are exactly a block from [`take`], not used again.
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
unsafe fn release_block(ptr: *mut u8, bytes: usize) {
    // SAFETY: `take` made this block with this size and `block_align()`.
    unsafe { sys::release(ptr, bytes, block_align()) };
}

/// A block's alignment: a page, or [`TEST_STRIDE`] in tests (MEM-21).
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
fn block_align() -> usize {
    if cfg!(test) {
        TEST_STRIDE
    } else {
        sys::page_size()
    }
}

/// What a test block is aligned to: past the largest alignment the tests ask for (MEM-21).
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
const TEST_STRIDE: usize = 128 << 10;

#[cfg(test)]
thread_local! {
    /// The next this many commits (or block takes) on this thread are refused, as if by the OS.
    static REFUSE_COMMITS: Cell<u32> = const { Cell::new(0) };
    /// The next this many decommits on this thread are refused, as if by the OS (MEM-07).
    static REFUSE_DECOMMITS: Cell<u32> = const { Cell::new(0) };
}

/// Under Miri, which has no `mmap` with `PROT_NONE`, a range is one zeroed heap block and a
/// commit does nothing: the bytes past the commit are readable there, so Miri checks the
/// pointer arithmetic above a range and not the faults (MEM-06).
#[cfg(all(miri, not(euc_web_memory)))]
mod sys {
    use std::alloc::Layout;
    use std::ptr::NonNull;

    const PAGE: usize = 4096;

    pub fn page_size() -> usize {
        PAGE
    }

    pub fn reserve(bytes: usize) -> Option<NonNull<u8>> {
        let layout = Layout::from_size_align(bytes, PAGE).ok()?;
        // SAFETY: the caller reserves a non-zero number of whole pages, so the size is not 0.
        NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) })
    }

    /// # Safety
    ///
    /// None here; the signature is the other backends'.
    pub unsafe fn commit(_ptr: *mut u8, _bytes: usize) -> bool {
        true
    }

    /// Zeroes the span, so a page committed again reads zero, as it does from the OS (MEM-07).
    ///
    /// # Safety
    ///
    /// `ptr..ptr + bytes` is inside a block from [`reserve`] and no live reference covers it.
    pub unsafe fn decommit(ptr: *mut u8, bytes: usize) -> bool {
        // SAFETY: the caller keeps the span inside our own block, which is writable throughout.
        unsafe { ptr.write_bytes(0, bytes) };
        true
    }

    /// # Safety
    ///
    /// `ptr` and `bytes` are exactly a block from [`reserve`], not used again.
    pub unsafe fn release(ptr: *mut u8, bytes: usize) {
        // SAFETY: `reserve` made this block with this size and alignment.
        unsafe { std::alloc::dealloc(ptr, Layout::from_size_align_unchecked(bytes, PAGE)) };
    }
}

/// WebAssembly has no virtual memory either (MEM-19). Reserving takes nothing; the first
/// commit takes the whole range as one zeroed block of linear memory ([`take`]), and later
/// commits find it all committed. A range's base is a placeholder until then. `--cfg
/// euc_web_memory` uses this backend on any host, under Miri too (MEM-20).
#[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
mod sys {
    use std::alloc::Layout;
    use std::ptr::NonNull;

    const PAGE: usize = 4096;

    pub fn page_size() -> usize {
        PAGE
    }

    /// Takes no memory: the base is a placeholder, aligned to a page, that no byte is read
    /// through until [`take`] replaces it.
    pub fn reserve(_bytes: usize) -> Option<NonNull<u8>> {
        NonNull::new(std::ptr::without_provenance_mut(PAGE))
    }

    /// The whole range, zeroed, from linear memory, aligned to `align` (a page outside tests).
    pub fn take(bytes: usize, align: usize) -> Option<NonNull<u8>> {
        let layout = Layout::from_size_align(bytes, align).ok()?;
        // SAFETY: the caller takes a non-zero number of whole pages, so the size is not 0.
        NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) })
    }

    /// # Safety
    ///
    /// None here; the signature is the other backends'.
    pub unsafe fn commit(_ptr: *mut u8, _bytes: usize) -> bool {
        true
    }

    /// # Safety
    ///
    /// `ptr`, `bytes` and `align` are exactly a block from [`take`], not used again.
    pub unsafe fn release(ptr: *mut u8, bytes: usize, align: usize) {
        // SAFETY: `take` made this block with this size and alignment.
        unsafe { std::alloc::dealloc(ptr, Layout::from_size_align_unchecked(bytes, align)) };
    }
}

/// Reserves `bytes` of address space for the allocator's tagged spans, which mimalloc commits
/// and no one releases (MEM-24). It makes one OS call and no allocation.
#[cfg(not(any(
    miri,
    target_arch = "wasm32",
    euc_web_memory,
    not(target_pointer_width = "64")
)))]
pub(crate) fn reserve_address_space(bytes: usize) -> Option<std::ptr::NonNull<u8>> {
    sys::reserve(bytes)
}

#[cfg(all(unix, not(miri), not(euc_web_memory)))]
mod sys {
    use std::ptr::NonNull;

    pub fn page_size() -> usize {
        // SAFETY: `sysconf` has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(page)
            .ok()
            .filter(|page| *page > 0)
            .unwrap_or(4096)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    const NORESERVE: libc::c_int = libc::MAP_NORESERVE;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const NORESERVE: libc::c_int = 0;

    /// Maps `bytes` of inaccessible address space.
    pub fn reserve(bytes: usize) -> Option<NonNull<u8>> {
        // SAFETY: an anonymous private mapping at an address the OS picks touches no existing
        // memory.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | NORESERVE,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        NonNull::new(ptr.cast())
    }

    /// Makes `bytes` at `ptr` readable and writable.
    ///
    /// # Safety
    ///
    /// `ptr..ptr + bytes` is page-aligned and inside a mapping from [`reserve`].
    pub unsafe fn commit(ptr: *mut u8, bytes: usize) -> bool {
        // SAFETY: the caller keeps the range inside our own mapping.
        unsafe { libc::mprotect(ptr.cast(), bytes, libc::PROT_READ | libc::PROT_WRITE) == 0 }
    }

    /// Gives `bytes` at `ptr` back to the OS and makes them inaccessible again, by mapping fresh
    /// inaccessible pages over them, as [`reserve`] made them. That frees the pages on Linux and
    /// macOS alike, where `MADV_DONTNEED` is only advisory on macOS, and a later [`commit`]
    /// finds them zeroed (MEM-07). The new mapping has the reservation's flags, so the kernel
    /// can merge it with the reserved span above it.
    ///
    /// A refusal (`ENOMEM`, say, past the process's mapping count) returns false; the caller
    /// then keeps counting the span as committed and gives nothing back.
    ///
    /// # Safety
    ///
    /// `ptr..ptr + bytes` is page-aligned, inside a mapping from [`reserve`], and holds nothing
    /// still in use: its contents are lost.
    pub unsafe fn decommit(ptr: *mut u8, bytes: usize) -> bool {
        // SAFETY: `MAP_FIXED` replaces exactly `ptr..ptr + bytes`, which the caller keeps inside
        // our own mapping and holding nothing still in use, so no other memory is touched.
        let mapped = unsafe {
            libc::mmap(
                ptr.cast(),
                bytes,
                libc::PROT_NONE,
                libc::MAP_FIXED | libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | NORESERVE,
                -1,
                0,
            )
        };
        mapped == ptr.cast()
    }

    /// # Safety
    ///
    /// `ptr` and `bytes` are exactly a mapping from [`reserve`], not used again.
    pub unsafe fn release(ptr: *mut u8, bytes: usize) {
        // SAFETY: the caller hands over the whole mapping.
        unsafe { libc::munmap(ptr.cast(), bytes) };
    }
}

#[cfg(all(windows, not(miri), not(euc_web_memory)))]
mod sys {
    use std::ptr::NonNull;

    use windows_sys::Win32::System::Memory::{
        VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE,
        PAGE_NOACCESS, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

    pub fn page_size() -> usize {
        // SAFETY: `GetSystemInfo` fills the struct it is given and has no other effect.
        let info = unsafe {
            let mut info: SYSTEM_INFO = std::mem::zeroed();
            GetSystemInfo(&mut info);
            info
        };
        usize::try_from(info.dwPageSize)
            .ok()
            .filter(|page| *page > 0)
            .unwrap_or(4096)
    }

    /// Reserves `bytes` of inaccessible address space.
    pub fn reserve(bytes: usize) -> Option<NonNull<u8>> {
        // SAFETY: reserving at an address the OS picks touches no existing memory.
        let ptr = unsafe { VirtualAlloc(std::ptr::null(), bytes, MEM_RESERVE, PAGE_NOACCESS) };
        NonNull::new(ptr.cast())
    }

    /// Commits `bytes` at `ptr`, readable and writable.
    ///
    /// # Safety
    ///
    /// `ptr..ptr + bytes` is page-aligned and inside a reservation from [`reserve`].
    pub unsafe fn commit(ptr: *mut u8, bytes: usize) -> bool {
        // SAFETY: the caller keeps the range inside our own reservation.
        unsafe { !VirtualAlloc(ptr.cast(), bytes, MEM_COMMIT, PAGE_READWRITE).is_null() }
    }

    /// Decommits `bytes` at `ptr`: the pages go back to the OS and stay reserved; a later
    /// [`commit`] finds them zeroed (MEM-07).
    ///
    /// # Safety
    ///
    /// `ptr..ptr + bytes` is page-aligned, inside a reservation from [`reserve`], and holds
    /// nothing still in use: its contents are lost.
    pub unsafe fn decommit(ptr: *mut u8, bytes: usize) -> bool {
        // SAFETY: the caller keeps the span inside our own reservation and holding nothing
        // still in use; `MEM_DECOMMIT` keeps the reservation.
        unsafe { VirtualFree(ptr.cast(), bytes, MEM_DECOMMIT) != 0 }
    }

    /// # Safety
    ///
    /// `ptr` is a reservation from [`reserve`], not used again.
    pub unsafe fn release(ptr: *mut u8, _bytes: usize) {
        // SAFETY: the caller hands over the whole reservation; `MEM_RELEASE` takes size 0.
        unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
    }
}

// Under Miri these run on the heap backend (MEM-06), which checks the pointer arithmetic; the
// two that need real address space are left out there (MEM-15).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::test_budgets as budgets;
    use crate::MemoryBudget;

    #[test]
    // Miri's heap backend would allocate the whole 1 GiB (MEM-15).
    #[cfg_attr(miri, ignore)]
    fn reserve_large_commit_small() {
        let mut range = VirtualRange::reserve(1 << 30).unwrap();
        assert_eq!(range.reserved(), 1 << 30);
        assert_eq!(range.committed(), 0);
        range.commit_to(64 * 1024).unwrap();
        assert_eq!(range.committed(), 64 * 1024);
        let page = range.page_size();
        let base = range.base().as_ptr();
        for offset in (0..range.committed()).step_by(page) {
            // SAFETY: every byte below `committed` is committed, readable and writable.
            unsafe {
                base.add(offset).write(offset as u8 ^ 0x5A);
                base.add(offset + page - 1).write(1);
                assert_eq!(base.add(offset).read(), offset as u8 ^ 0x5A);
            }
        }
        // Committing less than is committed already changes nothing.
        range.commit_to(10).unwrap();
        assert_eq!(range.committed(), 64 * 1024);
    }

    #[test]
    fn commit_past_reserve_errors() {
        let mut range = VirtualRange::reserve(128 * 1024).unwrap();
        let err = range.commit_to(128 * 1024 + 1).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(range.committed(), 0, "a refused commit commits nothing");
        range.commit_to(128 * 1024).unwrap();
        range
            .alloc(Layout::from_size_align(128 * 1024, 8).unwrap())
            .unwrap();
        let err = range
            .alloc(Layout::from_size_align(1, 1).unwrap())
            .map(|_| ())
            .unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert!(VirtualRange::reserve(0).is_err());
    }

    #[test]
    fn alloc_aligns_and_commits_as_it_grows() {
        let range = VirtualRange::reserve(4 << 20).unwrap();
        let byte = range.alloc(Layout::new::<u8>()).unwrap();
        assert_eq!(
            range.committed(),
            COMMIT_STEP.next_multiple_of(range.page_size())
        );
        let page = Layout::from_size_align(4096, 4096).unwrap();
        let aligned = range.alloc(page).unwrap();
        assert_eq!(aligned.as_ptr() as usize % 4096, 0);
        assert!(aligned.as_ptr() > byte.as_ptr());
        let big = Layout::from_size_align(1 << 20, 8).unwrap();
        let block = range.alloc(big).unwrap();
        assert!(range.committed() >= range.used());
        // SAFETY: the block's `1 << 20` bytes are committed and handed out to nobody else.
        unsafe {
            block.as_ptr().write_bytes(0xAB, 1 << 20);
            assert_eq!(block.as_ptr().add((1 << 20) - 1).read(), 0xAB);
        }
    }

    #[test]
    fn tagged_commits_charge_and_respect_the_budget() {
        let _budgets = budgets();
        let tag = MemTag(210);
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 128 * 1024,
            hard_bytes: 256 * 1024,
        }]);
        let mut range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        range.commit_to(200 * 1024).unwrap();
        assert_eq!(MemorySystem::reserved_bytes(tag), range.committed() as u64);
        let err = range.commit_to(512 * 1024).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(MemorySystem::reserved_bytes(tag), range.committed() as u64);
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn a_step_past_the_budget_falls_back_to_what_is_needed() {
        let _budgets = budgets();
        let tag = MemTag(213);
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 0,
            hard_bytes: 100 * 1024,
        }]);
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&heard);
        let id = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
        let range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        let page = range.page_size();
        range
            .alloc(Layout::from_size_align(60 * 1024, 8).unwrap())
            .unwrap();
        // 68 KiB fits the 100 KiB budget; the 128 KiB step does not.
        range
            .alloc(Layout::from_size_align(8 * 1024, 8).unwrap())
            .unwrap();
        assert_eq!(range.committed(), (68 * 1024usize).next_multiple_of(page));
        assert_eq!(
            *heard.lock().unwrap(),
            Vec::<crate::PressureLevel>::new(),
            "a refused step that fell back is not pressure"
        );
        let err = range
            .alloc(Layout::from_size_align(64 * 1024, 8).unwrap())
            .map(|_| ())
            .unwrap_err();
        let MemoryError::OutOfMemory { needed, .. } = err else {
            panic!("{err}");
        };
        assert_eq!(
            needed as u64,
            range.committed() as u64 + (64 * 1024usize).next_multiple_of(page) as u64,
            "the error names what was needed, not the step"
        );
        assert_eq!(
            *heard.lock().unwrap(),
            [crate::PressureLevel::Hard],
            "a refusal of what is needed is"
        );
        MemorySystem::unsubscribe(id);
        drop(range);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn commits_are_whole_pages() {
        let mut range = VirtualRange::reserve(1 << 20).unwrap();
        let page = range.page_size();
        range.commit_to(page + 1).unwrap();
        assert_eq!(range.committed() % page, 0);
        assert_eq!(range.committed(), 2 * page);
        range.commit_to(5 * page - 3).unwrap();
        assert_eq!(range.committed() % page, 0);
        assert_eq!(range.committed(), 5 * page);
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    // 256 reservations of 1 TiB need real address space, not Miri's heap backend (MEM-15).
    #[cfg_attr(miri, ignore)]
    fn dropping_a_range_unmaps_it() {
        // 256 TiB in all: more than a 47-bit address space holds, so a range that kept its
        // mapping after drop would make a later reservation fail.
        for _ in 0..256 {
            let range = VirtualRange::reserve(1 << 40).unwrap();
            drop(range);
        }
    }

    #[test]
    fn a_refused_commit_returns_the_charge() {
        let _budgets = budgets();
        let tag = MemTag(214);
        let mut range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        let before = MemorySystem::reserved_bytes(tag);
        REFUSE_COMMITS.with(|n| n.set(1));
        let err = range.commit_to(64 * 1024).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(range.committed(), 0);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before,
            "the charge is returned"
        );
        // A refused step falls back to what the allocation needs.
        REFUSE_COMMITS.with(|n| n.set(1));
        range
            .alloc(Layout::from_size_align(100, 8).unwrap())
            .unwrap();
        assert_eq!(range.committed(), range.page_size());
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            before + range.page_size() as u64
        );
        REFUSE_COMMITS.with(|n| n.set(0));
    }

    // MEM-07: decommit. These need virtual-memory commits; the whole-block range's own test is
    // `a_whole_block_range_decommits_nothing`.

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn decommit_gives_pages_back_and_returns_the_charge() {
        let _budgets = budgets();
        let tag = MemTag(218);
        let mut range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        let page = range.page_size();
        range.commit_to(512 << 10).unwrap();
        assert_eq!(MemorySystem::reserved_bytes(tag), 512 << 10);
        // Rounded up to a page: the page holding byte `page + 1` stays.
        let given = range.decommit_to(page + 1);
        assert_eq!(range.committed(), 2 * page);
        assert_eq!(given, (512 << 10) - 2 * page);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            range.committed() as u64,
            "the charge follows the pages"
        );
        // Nothing above the commit to give.
        assert_eq!(range.decommit_to(4 * page), 0);
        assert_eq!(range.decommit_to(0), 2 * page);
        assert_eq!(
            (range.committed(), MemorySystem::reserved_bytes(tag)),
            (0, 0)
        );
        // The range still works after giving everything back.
        let ptr = range.alloc(Layout::new::<u64>()).unwrap();
        // SAFETY: 8 committed bytes aligned for a `u64`, handed out to nobody else.
        unsafe { ptr.as_ptr().cast::<u64>().write(7) };
        assert_eq!(MemorySystem::reserved_bytes(tag), range.committed() as u64);
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn decommit_never_goes_below_used() {
        let mut range = VirtualRange::reserve(1 << 20).unwrap();
        let page = range.page_size();
        let used = 3 * page + 5;
        range.commit_to(8 * page).unwrap();
        let block = range
            .alloc(Layout::from_size_align(used, 8).unwrap())
            .unwrap();
        // SAFETY: `used` committed bytes, handed out to nobody else.
        unsafe { block.as_ptr().write_bytes(0x5A, used) };
        let committed = range.committed();
        assert!(committed >= 8 * page);
        assert_eq!(range.decommit_to(0), committed - 4 * page);
        assert_eq!(range.committed(), 4 * page, "the page under `used` stays");
        // SAFETY: as above; the bytes below `used` were not given back.
        unsafe {
            assert_eq!(block.as_ptr().read(), 0x5A);
            assert_eq!(block.as_ptr().add(used - 1).read(), 0x5A);
        }
        assert_eq!(range.decommit_to(0), 0, "nothing more above `used`");
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn a_decommitted_page_commits_again_zeroed() {
        let mut range = VirtualRange::reserve(1 << 20).unwrap();
        let page = range.page_size();
        range.commit_to(4 * page).unwrap();
        let base = range.base().as_ptr();
        // SAFETY: the first four pages are committed, and the range hands none out.
        unsafe { base.write_bytes(0xEE, 4 * page) };
        assert_eq!(range.decommit_to(page), 3 * page);
        range.commit_to(4 * page).unwrap();
        // SAFETY: the four pages are committed again.
        unsafe {
            assert_eq!(base.read(), 0xEE, "the kept page keeps its bytes");
            for offset in page..4 * page {
                assert_eq!(base.add(offset).read(), 0, "offset {offset}");
            }
        }
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn a_refused_recommit_after_decommit_returns_the_charge() {
        let _budgets = budgets();
        let tag = MemTag(219);
        let mut range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        range.commit_to(256 << 10).unwrap();
        range.decommit_to(64 << 10);
        assert_eq!(MemorySystem::reserved_bytes(tag), 64 << 10);
        REFUSE_COMMITS.with(|n| n.set(1));
        let err = range.commit_to(256 << 10).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(range.committed(), 64 << 10);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            64 << 10,
            "the charge is returned"
        );
        REFUSE_COMMITS.with(|n| n.set(0));
        range.commit_to(256 << 10).unwrap();
        assert_eq!(MemorySystem::reserved_bytes(tag), 256 << 10);
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(not(any(all(target_arch = "wasm32", not(miri)), euc_web_memory)))]
    fn a_refused_decommit_gives_nothing_back_and_keeps_the_charge() {
        let _budgets = budgets();
        let tag = MemTag(227);
        let mut range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        range.commit_to(256 << 10).unwrap();
        let base = range.base().as_ptr();
        // SAFETY: the bytes are committed and the range hands none out.
        unsafe { base.add((256 << 10) - 1).write(9) };
        REFUSE_DECOMMITS.with(|n| n.set(1));
        assert_eq!(range.decommit_to(0), 0);
        assert_eq!(range.committed(), 256 << 10);
        assert_eq!(MemorySystem::reserved_bytes(tag), 256 << 10);
        // SAFETY: still committed.
        assert_eq!(unsafe { base.add((256 << 10) - 1).read() }, 9);
        assert_eq!(REFUSE_DECOMMITS.with(Cell::get), 0);
        assert_eq!(range.decommit_to(0), 256 << 10);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn a_whole_block_range_decommits_nothing() {
        let _budgets = budgets();
        let tag = MemTag(228);
        let mut range = VirtualRange::reserve_tagged(256 << 10, tag).unwrap();
        assert_eq!(range.decommit_to(0), 0, "nothing committed");
        range.alloc(Layout::new::<u64>()).unwrap();
        range.reset();
        assert_eq!(range.decommit_to(0), 0, "the block is linear memory");
        assert_eq!(range.committed(), range.reserved());
        assert_eq!(MemorySystem::reserved_bytes(tag), range.reserved() as u64);
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    // MEM-20. The `whole_block_` tests run natively, on wasm32 (`xtask wasm-test`) and under
    // Miri built with `--cfg euc_web_memory` (`xtask miri`), where they take the browser
    // build's whole-block path on the Miri heap.

    #[test]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn whole_block_first_allocations_past_a_page_are_aligned() {
        // A block is aligned only to a page. In tests each one is aligned to 128 KiB (`take`)
        // and the placeholder is a page past such a boundary, so an offset placed against the
        // placeholder misaligns every one of these, on every run (MEM-21).
        for align in [8192, 16384, 65536] {
            for _ in 0..2 {
                let range = VirtualRange::reserve(256 << 10).unwrap();
                let layout = Layout::from_size_align(8, align).unwrap();
                let first = range.alloc(layout).unwrap();
                assert_eq!(first.as_ptr() as usize % align, 0, "first, align {align}");
                let second = range.alloc(layout).unwrap();
                assert_eq!(second.as_ptr() as usize % align, 0, "second, align {align}");
                // SAFETY: both are 8 committed bytes aligned for a `u64`, handed out to nobody
                // else.
                unsafe {
                    first.as_ptr().cast::<u64>().write(1);
                    second.as_ptr().cast::<u64>().write(2);
                    assert_eq!(first.as_ptr().cast::<u64>().read(), 1);
                }
                #[cfg(any(all(target_arch = "wasm32", not(miri)), euc_web_memory))]
                {
                    assert_eq!(range.committed(), range.reserved());
                    assert_eq!(
                        range.base().as_ptr() as usize % TEST_STRIDE,
                        0,
                        "the block is not the placeholder's offset, so the test bites"
                    );
                }
            }
        }
    }

    #[test]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn whole_block_a_refused_block_is_refunded_and_retried() {
        let _budgets = budgets();
        let tag = MemTag(216);
        let reserve = 256 << 10;
        // The budget holds a step but not the whole block.
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 0,
            hard_bytes: 128 << 10,
        }]);
        let range = VirtualRange::reserve_tagged(reserve, tag).unwrap();
        let placeholder = range.base();
        let layout = Layout::from_size_align(8, 8192).unwrap();
        let first = range.alloc(layout);
        if WHOLE_BLOCKS {
            assert!(
                matches!(first, Err(MemoryError::OutOfMemory { .. })),
                "{first:?}"
            );
            assert_eq!(range.committed(), 0, "a refused block commits nothing");
            assert_eq!(range.base(), placeholder, "and takes nothing");
            assert_eq!(
                MemorySystem::reserved_bytes(tag),
                0,
                "the charge is returned"
            );
        } else {
            first.unwrap();
        }
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);

        // Within budget, the system refuses the block twice (the step and the fallback), then
        // gives it on the retry.
        MemorySystem::init(Vec::new());
        let range = VirtualRange::reserve_tagged(reserve, tag).unwrap();
        let placeholder = range.base();
        REFUSE_COMMITS.with(|n| n.set(2));
        let err = range.alloc(layout).map(|_| ()).unwrap_err();
        assert!(matches!(err, MemoryError::OutOfMemory { .. }), "{err}");
        assert_eq!(range.committed(), 0);
        assert_eq!(range.base(), placeholder);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        REFUSE_COMMITS.with(|n| n.set(0));
        let ptr = range.alloc(layout).unwrap();
        assert_eq!(ptr.as_ptr() as usize % 8192, 0);
        assert_eq!(
            MemorySystem::reserved_bytes(tag),
            range.committed() as u64,
            "the tag is charged what the range holds"
        );
        if WHOLE_BLOCKS {
            assert_eq!(range.committed(), reserve, "the whole block");
        }
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }

    #[test]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn whole_block_a_range_never_committed_frees_nothing() {
        // With whole blocks the base is a placeholder until the first commit: dropping a range
        // that never took its block must not free it (Miri would see a bad free).
        let _budgets = budgets();
        let tag = MemTag(217);
        drop(VirtualRange::reserve_tagged(1 << 20, tag).unwrap());
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
        // A zero-sized first allocation is aligned too.
        let range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        let zst = range
            .alloc(Layout::from_size_align(0, 65536).unwrap())
            .unwrap();
        assert_eq!(zst.as_ptr() as usize % 65536, 0);
        drop(range);
        // Nor does a range whose block was refused.
        let range = VirtualRange::reserve_tagged(1 << 20, tag).unwrap();
        REFUSE_COMMITS.with(|n| n.set(2));
        assert!(range.alloc(Layout::new::<u64>()).is_err());
        REFUSE_COMMITS.with(|n| n.set(0));
        drop(range);
        assert_eq!(MemorySystem::reserved_bytes(tag), 0);
    }
}
