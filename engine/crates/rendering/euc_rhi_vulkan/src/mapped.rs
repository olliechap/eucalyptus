//! A buffer over host-visible memory that is mapped once, when its memory is allocated, and never
//! unmapped: the chunks of the staging ring (RHI-10c) and of the readback ring (RHI-10d), and the
//! breadcrumbs (RHI-12c).

use std::sync::{Mutex, PoisonError};

use ash::vk;
use euc_rhi::{HeapClass, MemoryLocation, RhiError};

use crate::device::Shared;
use crate::memory::{Dedication, HostRange, MemAlloc, Owner, Tiling};
use crate::resources::buffer_info;

pub(crate) struct MappedBuffer {
    pub buffer: vk::Buffer,
    /// Where the CPU sees the buffer's bytes.
    pub range: HostRange,
    /// Taken by the destroy.
    alloc: Mutex<Option<MemAlloc>>,
}

impl MappedBuffer {
    /// A buffer of `size` bytes, above 0, in `location`'s host-visible memory. One queue family at a
    /// time owns it, unless it is for two or more distinct `families`, which then share it.
    pub(crate) fn create(
        shared: &Shared,
        size: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
        families: &[u32],
    ) -> Result<Self, RhiError> {
        let info = buffer_info(size, usage, families);
        // SAFETY: the size is above 0 (a ring's chunk is at least 64 KiB, the breadcrumbs 32 KiB),
        // the usage is not empty, and a concurrent buffer names two or more distinct families of
        // this device's queues (VUID-VkBufferCreateInfo-sharingMode-00914, -01419).
        let buffer = unsafe { shared.raw.create_buffer(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateBuffer: {err}")))?;
        // SAFETY: `buffer` is a live buffer of this device.
        let req = unsafe { shared.raw.get_buffer_memory_requirements(buffer) };
        let alloc = shared
            .memory
            .allocate(
                &shared.raw,
                &req,
                location,
                Tiling::Linear,
                Dedication::Shared,
                Owner::Buffer(buffer),
            )
            .and_then(|alloc| match alloc.host_range() {
                Some(range) => Ok((alloc, range)),
                None => {
                    // SAFETY: nothing was bound to the memory.
                    unsafe { shared.memory.free(&shared.raw, alloc) };
                    Err(RhiError::OutOfMemory {
                        heap: match location {
                            MemoryLocation::Readback => HeapClass::Readback,
                            _ => HeapClass::Upload,
                        },
                        bytes: size,
                    })
                }
            });
        let (alloc, range) = match alloc {
            Ok(made) => made,
            Err(err) => {
                // SAFETY: the buffer was never bound or used.
                unsafe { shared.raw.destroy_buffer(buffer, None) };
                return Err(err);
            }
        };
        // SAFETY: the buffer has no memory yet; the allocator returned a range of a type its
        // requirements allow, at its required alignment and inside the memory
        // (VUID-vkBindBufferMemory-memoryOffset-01036, -size-01037, -memory-01035).
        if let Err(err) = unsafe {
            shared
                .raw
                .bind_buffer_memory(buffer, alloc.memory, alloc.offset)
        } {
            // SAFETY: the buffer was never used; nothing is bound to the memory.
            unsafe {
                shared.raw.destroy_buffer(buffer, None);
                shared.memory.free(&shared.raw, alloc);
            }
            return Err(RhiError::Device(format!("vkBindBufferMemory: {err}")));
        }
        Ok(Self {
            buffer,
            range,
            alloc: Mutex::new(Some(alloc)),
        })
    }

    /// # Safety
    /// No submit that has not completed uses the buffer, and nothing uses it or its host address
    /// afterwards.
    pub(crate) unsafe fn destroy(&self, shared: &Shared) {
        // Taken first, so a second call frees nothing.
        let alloc = self
            .alloc
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(alloc) = alloc {
            // SAFETY: the caller's contract (VUID-vkDestroyBuffer-buffer-00922); the memory's
            // only resource is destroyed before it, after its last use completed.
            unsafe {
                shared.raw.destroy_buffer(self.buffer, None);
                shared.memory.free(&shared.raw, alloc);
            }
        }
    }

    /// Whether the memory is alive and mapped where it was at creation.
    #[cfg(test)]
    pub(crate) fn still_mapped(&self) -> bool {
        self.alloc
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|a| a.mapped == Some(self.range.base))
    }
}
