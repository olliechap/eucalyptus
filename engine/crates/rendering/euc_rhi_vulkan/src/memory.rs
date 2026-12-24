//! GPU memory: which memory type each [`MemoryLocation`] takes, blocks of it carved by
//! [`Tlsf`], dedicated allocations, and the budget per heap class (RHI-10b, module spec
//! "Resource model").
//!
//! - **Types.** Device-local memory prefers a type that is not host-visible (VRAM on a discrete
//!   GPU); upload memory a host-visible coherent type that is not device-local (system memory,
//!   so the small ReBAR window is left to `DeviceUpload`); readback a host-visible cached type;
//!   `DeviceUpload` a device-local host-visible type in a heap over 256 MiB (ReBAR, or unified
//!   memory), else plain device-local memory, written through staging (RHI-10c). Each is a list
//!   of preferences; the first type a resource's `memoryTypeBits` allows and the driver can fill
//!   wins, and on out-of-memory the next is tried.
//! - **Blocks.** Sub-allocations come from blocks of one memory type, kept apart for buffers and
//!   for optimally tiled images so `bufferImageGranularity` never applies. A heap of 1 GiB or
//!   more takes 256 MiB blocks; a smaller heap an eighth of itself. A type's first block is an
//!   eighth of that size and each new block doubles it, so a small game never reserves 256 MiB
//!   it does not use; one empty block per type is kept, the rest are given back.
//! - **Dedicated.** A render target of 32 MiB or more, anything over half a block, and whatever
//!   the driver prefers or requires dedicated (`VkMemoryDedicatedRequirements`) gets an
//!   allocation of its own.
//! - **Budgets.** With `VK_EXT_memory_budget` the driver's budget per heap, without it the
//!   heap's size; against it, the bytes this device holds there from the driver.
//!
//! - **Mapping (RHI-10c).** Every host-visible block and dedicated allocation is mapped once,
//!   whole, when it is allocated, and never unmapped: `vkFreeMemory` unmaps it implicitly. A
//!   sub-allocation's [`MemAlloc::mapped`] points at its first byte, so staging chunks,
//!   `DeviceUpload` buffers in ReBAR memory and readback memory are written and read in place
//!   with no map or unmap call per use. Transient heaps are device-local and never mapped.
//!
//! Freeing is the caller's to defer: [`crate::resources`] frees a destroyed resource's memory
//! only once its serial has completed (invariant 2).

use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use ash::vk;
use euc_rhi::{HeapClass, MemoryLocation, RhiError, RhiMemoryBudget};

use crate::tlsf::{self, Tlsf, QUANTUM};

/// The block size of a heap of 1 GiB or more (module spec: 256 MB blocks).
pub(crate) const BLOCK_BYTES: u64 = 256 << 20;
/// Render targets this large or larger get a dedicated allocation.
pub(crate) const DEDICATED_TARGET_BYTES: u64 = 32 << 20;
/// A device-local host-visible heap above this is ReBAR (or unified memory), not the 256 MiB
/// BAR window.
const REBAR_MIN_HEAP: u64 = 256 << 20;
/// Heaps smaller than this take blocks of an eighth of their size.
const LARGE_HEAP: u64 = 1 << 30;

/// Buffers and optimally tiled images take separate blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tiling {
    Linear,
    Optimal,
}

/// What an allocation is for, so a dedicated one names it (`VkMemoryDedicatedAllocateInfo`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owner {
    Buffer(vk::Buffer),
    Image(vk::Image),
}

/// Whether a resource gets memory of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dedication {
    /// From a block, unless it is over half a block.
    Shared,
    /// Its own allocation: a large render target, or the driver prefers or requires one.
    Dedicated,
}

/// The host address of mapped device memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MappedPtr(NonNull<u8>);

// SAFETY: the pointer is the host address of a `vkMapMemory` mapping, which any thread may use
// (host access to mapped memory has no thread affinity in Vulkan); the allocator hands each
// range to one owner, so no two threads write the same bytes through it without that owner's
// own synchronisation.
unsafe impl Send for MappedPtr {}
// SAFETY: as for `Send`: sharing the address hands out no access by itself.
unsafe impl Sync for MappedPtr {}

impl MappedPtr {
    /// The address `offset` bytes in.
    ///
    /// # Safety
    /// `offset` is inside the mapping `self` points into.
    unsafe fn add(self, offset: u64) -> MappedPtr {
        // SAFETY: the caller's contract, so the result stays inside the mapping (and is not null).
        MappedPtr(unsafe { self.0.add(offset as usize) })
    }

    pub(crate) fn as_ptr(self) -> *mut u8 {
        self.0.as_ptr()
    }
}

/// Where the CPU sees a resource's bytes: its host address, and its place in the mapped memory,
/// for the invalidate that non-coherent memory needs before a read (RHI-10d).
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostRange {
    pub base: MappedPtr,
    pub size: u64,
    memory: vk::DeviceMemory,
    offset: u64,
    type_index: u32,
    /// The memory is the resource's alone and ends with it.
    dedicated: bool,
}

/// A resource's memory.
#[derive(Debug)]
pub(crate) struct MemAlloc {
    pub memory: vk::DeviceMemory,
    pub offset: u64,
    pub size: u64,
    pub type_index: u32,
    /// The host address of byte `offset`, when the memory type is host-visible (mapped once for
    /// the memory's life, RHI-10c).
    pub mapped: Option<MappedPtr>,
    source: Source,
}

#[derive(Debug)]
enum Source {
    Block {
        block: u64,
        tiling: Tiling,
        range: tlsf::Allocation,
    },
    Dedicated,
}

impl MemAlloc {
    /// Its bytes as the CPU sees them, when the memory is mapped.
    pub(crate) fn host_range(&self) -> Option<HostRange> {
        self.mapped.map(|base| HostRange {
            base,
            size: self.size,
            memory: self.memory,
            offset: self.offset,
            type_index: self.type_index,
            dedicated: self.dedicated(),
        })
    }

    pub(crate) fn dedicated(&self) -> bool {
        matches!(self.source, Source::Dedicated)
    }

    /// The block it came from, or `None` for a dedicated allocation (tests).
    #[cfg(test)]
    pub(crate) fn block(&self) -> Option<u64> {
        match self.source {
            Source::Block { block, .. } => Some(block),
            Source::Dedicated => None,
        }
    }
}

struct MemBlock {
    id: u64,
    memory: vk::DeviceMemory,
    /// The whole block's host address, when its type is host-visible.
    mapped: Option<MappedPtr>,
    tlsf: Tlsf,
}

/// The blocks of one memory type and tiling.
#[derive(Default)]
struct BlockList {
    blocks: Vec<MemBlock>,
}

/// Counts for the memory report and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryStats {
    /// Blocks sub-allocated from, and their bytes.
    pub blocks: u32,
    pub block_bytes: u64,
    /// Bytes handed out from blocks.
    pub block_used_bytes: u64,
    /// Dedicated allocations (resources and transient heaps), and their bytes.
    pub dedicated: u32,
    pub dedicated_bytes: u64,
}

/// The device's memory manager.
pub(crate) struct Allocator {
    types: Vec<vk::MemoryType>,
    heaps: Vec<vk::MemoryHeap>,
    /// Indexed by `type * 2 + tiling`.
    lists: Mutex<Vec<BlockList>>,
    /// Bytes this device holds from `vkAllocateMemory`, per heap.
    heap_bytes: Vec<AtomicU64>,
    dedicated: AtomicU64,
    dedicated_bytes: AtomicU64,
    next_block: AtomicU64,
    /// `vkAllocateMemory` allocations alive, and how many may be.
    allocations: AtomicU32,
    max_allocations: u32,
    /// `vkMapMemory` calls made: one per host-visible block or dedicated allocation, never one
    /// per use (RHI-10c).
    maps: AtomicU64,
    /// `nonCoherentAtomSize`: what an invalidate's range is rounded out to.
    atom: u64,
    /// `vkInvalidateMappedMemoryRanges` calls made.
    invalidates: AtomicU64,
    /// Treats every memory type as non-coherent, which no readback memory here is.
    #[cfg(test)]
    pub(crate) pretend_non_coherent: std::sync::atomic::AtomicBool,
}

fn list_index(type_index: u32, tiling: Tiling) -> usize {
    type_index as usize * 2 + usize::from(tiling == Tiling::Optimal)
}

fn class_of(location: MemoryLocation) -> HeapClass {
    match location {
        MemoryLocation::DeviceLocal | MemoryLocation::DeviceUpload => HeapClass::DeviceLocal,
        MemoryLocation::Upload => HeapClass::Upload,
        MemoryLocation::Readback => HeapClass::Readback,
    }
}

fn out_of_memory(location: MemoryLocation, bytes: u64) -> RhiError {
    RhiError::OutOfMemory {
        heap: class_of(location),
        bytes,
    }
}

impl Allocator {
    /// The allocator over an adapter's memory, which allows `max_allocations`
    /// (`maxMemoryAllocationCount`) allocations at once and invalidates mapped memory in units of
    /// `atom` (`nonCoherentAtomSize`).
    pub(crate) fn new(
        props: &vk::PhysicalDeviceMemoryProperties,
        max_allocations: u32,
        atom: u64,
    ) -> Self {
        let types = props.memory_types_as_slice().to_vec();
        let heaps = props.memory_heaps_as_slice().to_vec();
        Self {
            lists: Mutex::new((0..types.len() * 2).map(|_| BlockList::default()).collect()),
            heap_bytes: heaps.iter().map(|_| AtomicU64::new(0)).collect(),
            types,
            heaps,
            dedicated: AtomicU64::new(0),
            dedicated_bytes: AtomicU64::new(0),
            next_block: AtomicU64::new(1),
            allocations: AtomicU32::new(0),
            max_allocations,
            maps: AtomicU64::new(0),
            atom: atom.max(1),
            invalidates: AtomicU64::new(0),
            #[cfg(test)]
            pretend_non_coherent: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn flags(&self, type_index: u32) -> vk::MemoryPropertyFlags {
        self.types[type_index as usize].property_flags
    }

    /// Whether the type's mapped memory needs no flush or invalidate.
    pub(crate) fn host_coherent(&self, type_index: u32) -> bool {
        self.flags(type_index).contains(
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
    }

    /// Makes what the GPU wrote to `len` bytes at `at` of `range` visible to the CPU: nothing in
    /// coherent memory, an invalidate elsewhere. The writes must have completed, with a barrier to
    /// the host after them.
    ///
    /// # Safety
    /// The range's memory is alive.
    pub(crate) unsafe fn invalidate(
        &self,
        raw: &ash::Device,
        range: &HostRange,
        at: u64,
        len: u64,
    ) -> Result<(), vk::Result> {
        let coherent = self.host_coherent(range.type_index);
        #[cfg(test)]
        let coherent = coherent && !self.pretend_non_coherent.load(Ordering::Relaxed);
        if coherent {
            return Ok(());
        }
        // A range in a block is whole 256-byte units of it, and an atom is at most 256 bytes, so
        // rounding out reaches neither another resource nor the block's end; a dedicated
        // allocation may end inside an atom, where the range ends with it.
        let start = (range.offset + at) / self.atom * self.atom;
        let end = (range.offset + at + len).next_multiple_of(self.atom);
        let end = if range.dedicated {
            end.min(range.size)
        } else {
            end
        };
        let mapped = vk::MappedMemoryRange::default()
            .memory(range.memory)
            .offset(start)
            .size(end - start);
        // SAFETY: the memory is alive (the caller's contract) and mapped whole for its life
        // (VUID-VkMappedMemoryRange-memory-00684); the range lies inside it, starts on an atom
        // and ends on one or at the memory's end (-offset-00687, -size-01390).
        unsafe { raw.invalidate_mapped_memory_ranges(&[mapped]) }?;
        self.invalidates.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn heap_of(&self, type_index: u32) -> usize {
        self.types[type_index as usize].heap_index as usize
    }

    /// The memory types `location` may use, best first, among those `bits` allows.
    pub(crate) fn candidates(&self, bits: u32, location: MemoryLocation) -> Vec<u32> {
        use vk::MemoryPropertyFlags as F;
        let rebar = |t: u32| self.heaps[self.heap_of(t)].size > REBAR_MIN_HEAP;
        // Each preference: the flags it needs, the flags it must not have, and an extra test.
        type Pref<'a> = (F, F, &'a dyn Fn(u32) -> bool);
        let any = &|_: u32| true;
        let rebar_ok = &rebar;
        let prefs: Vec<Pref> = match location {
            MemoryLocation::DeviceLocal => vec![
                (F::DEVICE_LOCAL, F::HOST_VISIBLE, any),
                (F::DEVICE_LOCAL, F::empty(), any),
                (F::empty(), F::empty(), any),
            ],
            MemoryLocation::DeviceUpload => vec![
                (
                    F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT,
                    F::empty(),
                    rebar_ok,
                ),
                (F::DEVICE_LOCAL, F::HOST_VISIBLE, any),
                (F::DEVICE_LOCAL, F::empty(), any),
                (F::empty(), F::empty(), any),
            ],
            MemoryLocation::Upload => vec![
                (F::HOST_VISIBLE | F::HOST_COHERENT, F::DEVICE_LOCAL, any),
                (F::HOST_VISIBLE | F::HOST_COHERENT, F::empty(), any),
            ],
            MemoryLocation::Readback => vec![
                (
                    F::HOST_VISIBLE | F::HOST_CACHED | F::HOST_COHERENT,
                    F::empty(),
                    any,
                ),
                (F::HOST_VISIBLE | F::HOST_CACHED, F::empty(), any),
                (F::HOST_VISIBLE | F::HOST_COHERENT, F::empty(), any),
            ],
        };
        let mut out = Vec::new();
        for (need, avoid, test) in prefs {
            for t in 0..self.types.len() as u32 {
                let flags = self.flags(t);
                if bits & (1 << t) != 0
                    && flags.contains(need)
                    && !flags.intersects(avoid)
                    && !flags.contains(F::LAZILY_ALLOCATED)
                    && !flags.contains(F::PROTECTED)
                    // Needs `deviceCoherentMemory`, which the device does not turn on
                    // (VUID-vkAllocateMemory-deviceCoherentMemory-02790).
                    && !flags.contains(F::DEVICE_COHERENT_AMD)
                    && test(t)
                    && !out.contains(&t)
                {
                    out.push(t);
                }
            }
        }
        out
    }

    /// The block size for a type's next block, given how many it has: an eighth of the
    /// heap's preferred size for the first, doubling up to it.
    fn block_size(&self, type_index: u32, existing: usize) -> u64 {
        let heap = self.heaps[self.heap_of(type_index)].size;
        let preferred = if heap >= LARGE_HEAP {
            BLOCK_BYTES
        } else {
            (heap / 8).next_multiple_of(QUANTUM).max(QUANTUM)
        };
        let shift = 3u32.saturating_sub(existing as u32);
        (preferred >> shift).max(QUANTUM)
    }

    fn preferred_block(&self, type_index: u32) -> u64 {
        self.block_size(type_index, 3)
    }

    /// Memory for a resource with `req`, of `location`, from a block or dedicated.
    pub(crate) fn allocate(
        &self,
        raw: &ash::Device,
        req: &vk::MemoryRequirements,
        location: MemoryLocation,
        tiling: Tiling,
        dedication: Dedication,
        owner: Owner,
    ) -> Result<MemAlloc, RhiError> {
        let candidates = self.candidates(req.memory_type_bits, location);
        if candidates.is_empty() {
            return Err(RhiError::Device(format!(
                "no memory type for {location:?} in type bits {:#x}",
                req.memory_type_bits
            )));
        }
        for type_index in candidates {
            let dedicated = dedication == Dedication::Dedicated
                || req.size > self.preferred_block(type_index) / 2;
            let made = if dedicated {
                self.allocate_dedicated(raw, type_index, req.size, Some(owner))
                    .map(|(memory, mapped)| MemAlloc {
                        memory,
                        offset: 0,
                        size: req.size,
                        type_index,
                        mapped,
                        source: Source::Dedicated,
                    })
            } else {
                self.sub_allocate(raw, type_index, req, tiling)
            };
            match made {
                Ok(alloc) => return Ok(alloc),
                Err(
                    vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY,
                ) => {
                    continue;
                }
                Err(err) => {
                    return Err(RhiError::Device(format!("vkAllocateMemory: {err}")));
                }
            }
        }
        Err(out_of_memory(location, req.size))
    }

    /// Memory of its own for a transient heap: device-local, of the first type every resource
    /// kind can use where the driver allows it.
    pub(crate) fn allocate_heap(
        &self,
        raw: &ash::Device,
        size: u64,
    ) -> Result<(vk::DeviceMemory, u32), RhiError> {
        for type_index in self.candidates(!0, MemoryLocation::DeviceLocal) {
            match self.allocate_dedicated(raw, type_index, size, None) {
                Ok((memory, _)) => return Ok((memory, type_index)),
                Err(
                    vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY,
                ) => {}
                Err(err) => return Err(RhiError::Device(format!("vkAllocateMemory: {err}"))),
            }
        }
        Err(out_of_memory(MemoryLocation::DeviceLocal, size))
    }

    /// Allocates memory; a host-visible allocation for a resource or a block (`map`) is mapped
    /// whole, and its address returned with it.
    fn vk_allocate(
        &self,
        raw: &ash::Device,
        type_index: u32,
        size: u64,
        owner: Option<Owner>,
        map: bool,
    ) -> Result<(vk::DeviceMemory, Option<MappedPtr>), vk::Result> {
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default();
        match owner {
            Some(Owner::Buffer(buffer)) => dedicated = dedicated.buffer(buffer),
            Some(Owner::Image(image)) => dedicated = dedicated.image(image),
            None => {}
        }
        let mut info = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(type_index);
        if owner.is_some() {
            info = info.push_next(&mut dedicated);
        }
        // Refused as the driver's own out-of-memory is: more than the heap holds
        // (VUID-vkAllocateMemory-pAllocateInfo-01713), or one allocation too many
        // (VUID-vkAllocateMemory-maxMemoryAllocationCount-04101). The place is taken before the
        // call, so threads allocating at once cannot pass the count together.
        let fits = size <= self.heaps[self.heap_of(type_index)].size;
        let counted = fits
            && self
                .allocations
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |alive| {
                    (alive < self.max_allocations).then_some(alive + 1)
                })
                .is_ok();
        if !counted {
            return Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY);
        }
        // SAFETY: `type_index` is one of this physical device's memory types (`candidates`
        // only yields indices below its type count, VUID-vkAllocateMemory-pAllocateInfo-01714);
        // `size` is above 0; a dedicated owner is a live buffer or image of this device with no
        // memory bound yet, whose requirements asked for `size` from a type in its bits
        // (VUID-VkMemoryDedicatedAllocateInfo-image-02964, -buffer-02965).
        let memory = match unsafe { raw.allocate_memory(&info, None) } {
            Ok(memory) => memory,
            Err(err) => {
                self.allocations.fetch_sub(1, Ordering::Relaxed);
                return Err(err);
            }
        };
        let mapped = if map
            && self
                .flags(type_index)
                .contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
        {
            // SAFETY: the memory was just allocated from a host-visible type
            // (VUID-vkMapMemory-memory-00682), is not mapped yet (-00678), and the range is the
            // whole allocation (offset 0, `VK_WHOLE_SIZE`).
            match unsafe { raw.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }
            {
                Ok(ptr) => {
                    self.maps.fetch_add(1, Ordering::Relaxed);
                    NonNull::new(ptr.cast::<u8>()).map(MappedPtr)
                }
                Err(err) => {
                    // SAFETY: nothing is bound to the memory yet.
                    unsafe { raw.free_memory(memory, None) };
                    self.allocations.fetch_sub(1, Ordering::Relaxed);
                    return Err(err);
                }
            }
        } else {
            None
        };
        self.heap_bytes[self.heap_of(type_index)].fetch_add(size, Ordering::Relaxed);
        Ok((memory, mapped))
    }

    fn allocate_dedicated(
        &self,
        raw: &ash::Device,
        type_index: u32,
        size: u64,
        owner: Option<Owner>,
    ) -> Result<(vk::DeviceMemory, Option<MappedPtr>), vk::Result> {
        // A transient heap (no owner) is device-local and never mapped.
        let made = self.vk_allocate(raw, type_index, size, owner, owner.is_some())?;
        self.dedicated.fetch_add(1, Ordering::Relaxed);
        self.dedicated_bytes.fetch_add(size, Ordering::Relaxed);
        Ok(made)
    }

    fn sub_allocate(
        &self,
        raw: &ash::Device,
        type_index: u32,
        req: &vk::MemoryRequirements,
        tiling: Tiling,
    ) -> Result<MemAlloc, vk::Result> {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        let list = &mut lists[list_index(type_index, tiling)];
        let make = |block: &MemBlock, range: tlsf::Allocation| MemAlloc {
            memory: block.memory,
            offset: range.offset,
            size: req.size,
            type_index,
            // SAFETY: the block's TLSF handed the range out, so it lies inside the block, all of
            // which is mapped.
            mapped: block.mapped.map(|base| unsafe { base.add(range.offset) }),
            source: Source::Block {
                block: block.id,
                tiling,
                range,
            },
        };
        for block in &mut list.blocks {
            if let Some(range) = block.tlsf.alloc(req.size, req.alignment) {
                return Ok(make(block, range));
            }
        }
        // A new block: the growing size, at least the request with its alignment, halved on
        // out-of-memory down to the smallest size that still fits it.
        let needed = (req.size + req.alignment.max(QUANTUM)).next_multiple_of(QUANTUM);
        let mut size = self
            .block_size(type_index, list.blocks.len())
            .max(needed.next_power_of_two());
        let floor = self.block_size(type_index, 0).max(needed);
        let (memory, mapped) = loop {
            match self.vk_allocate(raw, type_index, size, None, true) {
                Ok(made) => break made,
                Err(
                    err @ (vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
                    | vk::Result::ERROR_OUT_OF_HOST_MEMORY),
                ) if size / 2 >= floor => {
                    let _ = err;
                    size /= 2;
                }
                Err(err) => return Err(err),
            }
        };
        let mut block = MemBlock {
            id: self.next_block.fetch_add(1, Ordering::Relaxed),
            memory,
            mapped,
            tlsf: Tlsf::new(size),
        };
        let Some(range) = block.tlsf.alloc(req.size, req.alignment) else {
            // Cannot happen: the block holds the request with its worst padding. Give it back.
            // SAFETY: the memory was just allocated and nothing is bound to it.
            unsafe { raw.free_memory(memory, None) };
            self.allocations.fetch_sub(1, Ordering::Relaxed);
            self.heap_bytes[self.heap_of(type_index)].fetch_sub(size, Ordering::Relaxed);
            return Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY);
        };
        let alloc = make(&block, range);
        list.blocks.push(block);
        Ok(alloc)
    }

    /// Gives memory back: a range to its block (a block left empty is freed unless it is the
    /// type's only empty one), or a dedicated allocation to the driver.
    ///
    /// # Safety
    /// Every resource bound to the memory has been destroyed, or its last use has completed on
    /// the GPU and it is never used again.
    pub(crate) unsafe fn free(&self, raw: &ash::Device, alloc: MemAlloc) {
        match alloc.source {
            Source::Dedicated => {
                // SAFETY: the caller's contract; the memory was allocated from this device, and
                // a mapping of it is unmapped by the free (spec: vkFreeMemory).
                unsafe { self.free_dedicated(raw, alloc.memory, alloc.type_index, alloc.size) };
            }
            Source::Block {
                block,
                tiling,
                range,
            } => {
                let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
                let list = &mut lists[list_index(alloc.type_index, tiling)];
                let Some(at) = list.blocks.iter().position(|b| b.id == block) else {
                    return;
                };
                let held = list.blocks[at].tlsf.free(range);
                debug_assert!(held, "freed a range its block does not hold");
                let empties = list.blocks.iter().filter(|b| b.tlsf.is_empty()).count();
                if list.blocks[at].tlsf.is_empty() && empties > 1 {
                    let gone = list.blocks.swap_remove(at);
                    // SAFETY: the block holds no allocation, so nothing is bound to its memory
                    // that is still used (the caller's contract for the last one freed).
                    unsafe { raw.free_memory(gone.memory, None) };
                    self.allocations.fetch_sub(1, Ordering::Relaxed);
                    self.heap_bytes[self.heap_of(alloc.type_index)]
                        .fetch_sub(gone.tlsf.capacity(), Ordering::Relaxed);
                }
            }
        }
    }

    /// Frees a dedicated allocation or a transient heap's memory.
    ///
    /// # Safety
    /// As [`Allocator::free`]: nothing that still runs uses it.
    pub(crate) unsafe fn free_dedicated(
        &self,
        raw: &ash::Device,
        memory: vk::DeviceMemory,
        type_index: u32,
        size: u64,
    ) {
        // SAFETY: the caller's contract (VUID-vkFreeMemory-memory-00677: no submitted command
        // still refers to it).
        unsafe { raw.free_memory(memory, None) };
        self.allocations.fetch_sub(1, Ordering::Relaxed);
        self.heap_bytes[self.heap_of(type_index)].fetch_sub(size, Ordering::Relaxed);
        self.dedicated.fetch_sub(1, Ordering::Relaxed);
        self.dedicated_bytes.fetch_sub(size, Ordering::Relaxed);
    }

    /// Frees every block, at the device's teardown.
    ///
    /// # Safety
    /// The device is idle or lost and every resource has been destroyed.
    pub(crate) unsafe fn destroy_all(&self, raw: &ash::Device) {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        for list in lists.iter_mut() {
            for block in list.blocks.drain(..) {
                // SAFETY: the caller's contract.
                unsafe { raw.free_memory(block.memory, None) };
            }
        }
    }

    /// `vkMapMemory` calls made so far, for the tests.
    #[cfg(test)]
    pub(crate) fn map_count(&self) -> u64 {
        self.maps.load(Ordering::Relaxed)
    }

    /// `vkInvalidateMappedMemoryRanges` calls made so far, for the tests.
    #[cfg(test)]
    pub(crate) fn invalidate_count(&self) -> u64 {
        self.invalidates.load(Ordering::Relaxed)
    }

    pub(crate) fn stats(&self) -> MemoryStats {
        let lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stats = MemoryStats {
            dedicated: self.dedicated.load(Ordering::Relaxed) as u32,
            dedicated_bytes: self.dedicated_bytes.load(Ordering::Relaxed),
            ..MemoryStats::default()
        };
        for block in lists.iter().flat_map(|l| &l.blocks) {
            stats.blocks += 1;
            stats.block_bytes += block.tlsf.capacity();
            stats.block_used_bytes += block.tlsf.used();
        }
        stats
    }

    /// The budget of each heap class: over the heap of the memory type that class prefers, so
    /// on unified memory the three classes report the same heap.
    pub(crate) fn budget(
        &self,
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        extension: bool,
    ) -> Vec<RhiMemoryBudget> {
        let mut driver = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        if extension {
            let mut props = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut driver);
            // SAFETY: `physical` is this device's physical device on this live instance, and
            // the device was made with VK_EXT_memory_budget, so its struct may extend the
            // chain (VUID-VkPhysicalDeviceMemoryProperties2-pNext-pNext).
            unsafe { instance.get_physical_device_memory_properties2(physical, &mut props) };
        }
        let lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        [
            (HeapClass::DeviceLocal, MemoryLocation::DeviceLocal),
            (HeapClass::Upload, MemoryLocation::Upload),
            (HeapClass::Readback, MemoryLocation::Readback),
        ]
        .into_iter()
        .filter_map(|(class, location)| {
            let type_index = *self.candidates(!0, location).first()?;
            let heap = self.heap_of(type_index);
            let ours = self.heap_bytes[heap].load(Ordering::Relaxed);
            // The driver's usage is the process's, and some drivers (lavapipe) report the
            // system's there and never move it; `used` is this device's own, which a driver
            // cannot get wrong, against the driver's budget.
            let budget = if extension {
                driver.heap_budget[heap]
            } else {
                self.heaps[heap].size
            };
            let used = ours;
            let (mut free, mut largest) = (0u64, 0u64);
            for (index, list) in lists.iter().enumerate() {
                if self.heap_of((index / 2) as u32) != heap {
                    continue;
                }
                for block in &list.blocks {
                    free += block.tlsf.free_bytes();
                    largest = largest.max(block.tlsf.largest_free());
                }
            }
            let fragmentation = if free == 0 {
                0.0
            } else {
                1.0 - (largest as f64 / free as f64) as f32
            };
            Some(RhiMemoryBudget {
                class,
                budget,
                used,
                fragmentation,
            })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allocator(types: &[(vk::MemoryPropertyFlags, u32)], heaps: &[(u64, bool)]) -> Allocator {
        let mut props = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: types.len() as u32,
            memory_heap_count: heaps.len() as u32,
            ..Default::default()
        };
        for (i, (flags, heap)) in types.iter().enumerate() {
            props.memory_types[i] = vk::MemoryType {
                property_flags: *flags,
                heap_index: *heap,
            };
        }
        for (i, (size, local)) in heaps.iter().enumerate() {
            props.memory_heaps[i] = vk::MemoryHeap {
                size: *size,
                flags: if *local {
                    vk::MemoryHeapFlags::DEVICE_LOCAL
                } else {
                    vk::MemoryHeapFlags::empty()
                },
            };
        }
        Allocator::new(&props, 4096, 64)
    }

    use vk::MemoryPropertyFlags as F;
    const GIB: u64 = 1 << 30;

    /// A discrete GPU with a 256 MiB BAR window: VRAM, the window, system memory, cached.
    fn discrete(bar: u64) -> Allocator {
        allocator(
            &[
                (F::DEVICE_LOCAL, 0),
                (F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT, 1),
                (F::HOST_VISIBLE | F::HOST_COHERENT, 2),
                (F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED, 2),
            ],
            &[(8 * GIB, true), (bar, true), (32 * GIB, false)],
        )
    }

    #[test]
    fn each_location_takes_its_memory_type() {
        let gpu = discrete(256 << 20);
        assert_eq!(gpu.candidates(!0, MemoryLocation::DeviceLocal)[0], 0);
        assert_eq!(gpu.candidates(!0, MemoryLocation::Upload)[0], 2);
        assert_eq!(gpu.candidates(!0, MemoryLocation::Readback)[0], 3);
        // A 256 MiB window is not ReBAR: DeviceUpload is plain VRAM, written through staging.
        assert_eq!(gpu.candidates(!0, MemoryLocation::DeviceUpload)[0], 0);
        let rebar = discrete(8 * GIB);
        assert_eq!(rebar.candidates(!0, MemoryLocation::DeviceUpload)[0], 1);
        // The resource's type bits rule out types.
        assert_eq!(gpu.candidates(0b1010, MemoryLocation::DeviceLocal), [1, 3]);
        assert!(gpu.candidates(0b0001, MemoryLocation::Upload).is_empty());
    }

    /// An AMD GPU's device-coherent types, which need a feature the device does not turn on, are
    /// never an answer, not even the last one.
    #[test]
    fn device_coherent_types_are_never_chosen() {
        let coherent = F::DEVICE_COHERENT_AMD | F::DEVICE_UNCACHED_AMD;
        let host = F::HOST_VISIBLE | F::HOST_COHERENT;
        let gpu = allocator(
            &[
                (F::DEVICE_LOCAL | coherent, 0),
                (F::DEVICE_LOCAL, 0),
                (F::DEVICE_LOCAL | host | coherent, 0),
                (F::DEVICE_LOCAL | host, 0),
                (host | coherent, 1),
                (host, 1),
                (host | F::HOST_CACHED | coherent, 1),
                (host | F::HOST_CACHED, 1),
            ],
            &[(8 * GIB, true), (32 * GIB, false)],
        );
        for location in [
            MemoryLocation::DeviceLocal,
            MemoryLocation::Upload,
            MemoryLocation::Readback,
            MemoryLocation::DeviceUpload,
        ] {
            let types = gpu.candidates(!0, location);
            assert!(!types.is_empty(), "{location:?}");
            assert!(types.iter().all(|t| t % 2 == 1), "{location:?}: {types:?}");
        }
    }

    #[test]
    fn unified_memory_serves_every_location_from_one_type() {
        let cpu = allocator(
            &[(
                F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED,
                0,
            )],
            &[(16 * GIB, true)],
        );
        for location in [
            MemoryLocation::DeviceLocal,
            MemoryLocation::Upload,
            MemoryLocation::Readback,
            MemoryLocation::DeviceUpload,
        ] {
            assert_eq!(cpu.candidates(!0, location), [0], "{location:?}");
        }
    }

    #[test]
    fn blocks_start_small_and_grow_to_the_heap_size() {
        let gpu = discrete(256 << 20);
        assert_eq!(gpu.block_size(0, 0), 32 << 20);
        assert_eq!(gpu.block_size(0, 1), 64 << 20);
        assert_eq!(gpu.block_size(0, 2), 128 << 20);
        assert_eq!(gpu.block_size(0, 3), BLOCK_BYTES);
        assert_eq!(gpu.block_size(0, 9), BLOCK_BYTES);
        // The 256 MiB window takes 32 MiB blocks, starting at 4 MiB.
        assert_eq!(gpu.preferred_block(1), 32 << 20);
        assert_eq!(gpu.block_size(1, 0), 4 << 20);
    }
}
