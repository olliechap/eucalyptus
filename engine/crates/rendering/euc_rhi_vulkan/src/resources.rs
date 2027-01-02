//! Buffers, textures and transient heaps on Vulkan (RHI-10b), with `euc_rhi`'s calls and rules:
//! generational handles of `euc_rhi`'s types, the same checks on descriptions, destruction
//! deferred until the submits before it complete (invariant 2), the memory report, placed
//! resources with the shared aliasing check, and the budget per heap class.
//!
//! A destroyed resource's handle fails at once; its Vulkan object and memory are freed by
//! [`Device::collect_garbage`] (from `poll`, `end_frame` and `wait_idle`) once the serial
//! current at the destroy has completed, so memory is never handed to another resource while a
//! submit may still use it.

use std::sync::atomic::{fence, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use ash::vk;
use euc_rhi::{
    AliasTracker, Buffer, BufferDesc, BufferUsage, Format, MemoryLocation, Placed, Placement,
    RawHandle, RhiError, RhiMemoryBudget, RhiMemoryReport, RhiValidationError, SharingMode,
    Texture, TextureAspect, TextureDesc, TextureDimension, TextureUsage, TextureView,
    TextureViewDesc, TimestampPool, TransientHeap, ValidationKind, ViewDimension, ViewRef,
};

use crate::barriers::{Area, ImageStates};
use crate::device::Device;
use crate::memory::{
    Dedication, HostRange, MappedPtr, MemAlloc, MemoryStats, Owner, Tiling, DEDICATED_TARGET_BYTES,
};
use crate::pool::Pool;
use crate::timestamps::Queries;
use crate::views::{self, ImageView, ViewKey};

/// Where a resource's memory came from.
enum Binding {
    /// Its own range or allocation, freed with it.
    Owned(MemAlloc),
    /// A range of a transient heap, which outlives it.
    Placed,
    /// A swapchain's image (RHI-12f): the swapchain frees it, and its entry, and its handle resolves
    /// only between its acquire and its present.
    Presented,
}

struct BufferEntry {
    raw: vk::Buffer,
    desc: BufferDesc,
    memory: Binding,
    /// The newest submit known to use the buffer (its copies and barriers, and the pending
    /// uploads into it): an in-place write waits for none (RHI-10c).
    last_use: AtomicU64,
    pin: Pin,
    /// A timestamp pool's queries and their count, whose values this buffer holds: destroyed with it
    /// (RHI-12c).
    queries: Option<(vk::QueryPool, u32)>,
}

impl BufferEntry {
    /// # Safety
    /// No submit or list still uses the buffer.
    unsafe fn destroy_raw(&self, raw: &ash::Device) {
        // SAFETY: the caller's contract (VUID-vkDestroyBuffer-buffer-00922,
        // VUID-vkDestroyQueryPool-queryPool-00793): whatever uses the queries uses the buffer.
        unsafe {
            raw.destroy_buffer(self.raw, None);
            if let Some((queries, _)) = self.queries {
                raw.destroy_query_pool(queries, None);
            }
        }
    }
}

/// Shared by a resource's table entry, or the staging ring's chunk, and whatever may still name its
/// Vulkan object without a submit: an encoder or a list not yet submitted. A destroyed resource is
/// freed only once its entry holds the last one, since freeing it would invalidate a command buffer
/// that records it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pin(Arc<()>);

impl Pin {
    /// Whether nothing else holds it. For a destroyed resource only: no new holder can come, as
    /// its handle no longer resolves.
    pub(crate) fn last(&self) -> bool {
        let last = Arc::strong_count(&self.0) == 1;
        // Pairs with the release in the other holders' drops.
        fence(Ordering::Acquire);
        last
    }
}

/// What the copy and upload paths need of a live buffer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BufferInfo {
    pub raw: vk::Buffer,
    pub size: u64,
    pub usage: BufferUsage,
    /// The host address of the buffer's first byte, for a `DeviceUpload` buffer in mapped,
    /// coherent memory (ReBAR or unified memory): written in place (RHI-10c).
    pub direct: Option<MappedPtr>,
    /// The buffer is in readback memory: the CPU reads it in place (RHI-10d).
    pub readback: bool,
    pub last_use: u64,
}

/// What a bind group needs of a live buffer.
pub(crate) struct BoundBuffer {
    pub raw: vk::Buffer,
    pub label: String,
    pub size: u64,
    pub usage: BufferUsage,
    /// Keeps it from being freed while a descriptor is written.
    pub pin: Pin,
}

/// What a render pass needs of a live texture's mip and layer.
pub(crate) struct Attachment {
    pub view: vk::ImageView,
    pub states: Arc<ImageStates>,
    pub area: Area,
    pub format: Format,
    pub samples: u8,
    pub extent: [u32; 2],
}

/// What a bind group needs of a live texture, seen through one view.
pub(crate) struct BoundTexture {
    pub texture: Texture,
    pub view: ImageView,
    pub states: Arc<ImageStates>,
    pub label: String,
    pub usage: TextureUsage,
    pub samples: u8,
    pub pin: Pin,
}

struct TextureEntry {
    raw: vk::Image,
    /// The states its mips and layers rest in (RHI-11a).
    states: Arc<ImageStates>,
    desc: TextureDesc,
    memory: Binding,
    /// Every view made of it, by what it shows (RHI-12a): they live as long as the image, so what
    /// names one needs only the texture alive.
    views: Mutex<Vec<(ViewKey, vk::ImageView)>>,
    pin: Pin,
}

/// A caller's view of a texture.
struct ViewEntry {
    texture: Texture,
    view: ImageView,
}

struct HeapEntry {
    memory: vk::DeviceMemory,
    size: u64,
    type_index: u32,
}

#[derive(Default)]
struct Tables {
    buffers: Pool<BufferEntry>,
    textures: Pool<TextureEntry>,
    views: Pool<ViewEntry>,
    heaps: Pool<HeapEntry>,
    buffers_created: u64,
    textures_created: u64,
}

/// The serial of a retired entry that waits for the staging or readback ring's pending list, until
/// the submit that carries the lists gives it its own ([`Resources::pending_carried`]).
const WITH_PENDING: u64 = u64::MAX;

#[derive(Clone, Copy, Debug)]
enum Retired {
    Buffer(RawHandle),
    Texture(RawHandle),
    Heap(RawHandle),
}

/// What a list uses that was destroyed since it was recorded ([`Device::destroyed_uses`]).
#[derive(Default)]
pub(crate) struct DestroyedUses {
    /// Resources with memory of their own, which the list still keeps: they are waited for.
    pub any: bool,
    /// A placed one: its memory may be another resource's by now, so the list cannot run.
    pub placed: Option<Placed>,
    /// A swapchain image presented since, which is the presentation engine's: likewise.
    pub presented: Option<Texture>,
}

/// The device's resource tables, what waits to be freed, and where placed resources sit.
#[derive(Default)]
pub(crate) struct Resources {
    tables: RwLock<Tables>,
    retired: Mutex<Vec<(u64, Retired)>>,
    /// What `collect_resources` frees this call, kept between calls so collecting
    /// allocates nothing once it has grown (REND-56, as the `wgpu` backend's).
    ready: Mutex<Vec<Retired>>,
    placed: Mutex<AliasTracker>,
    /// Placed resources alive: while 0, encoders note nothing for the aliasing check.
    placed_count: AtomicUsize,
}

impl TextureEntry {
    /// # Safety
    /// No submit or list still uses the image.
    unsafe fn destroy_views(&self, raw: &ash::Device) {
        for (_, view) in self
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            // SAFETY: the caller's contract: whatever uses a view uses its image.
            unsafe { raw.destroy_image_view(view, None) };
        }
    }

    /// The view of `key`, which `views::resolve` checked against the description.
    fn view(
        &self,
        raw: &ash::Device,
        key: ViewKey,
        d24s8: vk::Format,
    ) -> Result<ImageView, RhiError> {
        let mut views = self.views.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, view)) = views.iter().find(|(k, _)| *k == key) {
            return Ok(ImageView { raw: *view, key });
        }
        // SAFETY: the image is live: its entry is, under the table's lock.
        let view = unsafe { views::create(raw, self.raw, key, d24s8) }?;
        views.push((key, view));
        Ok(ImageView { raw: view, key })
    }
}

impl Resources {
    fn read(&self) -> RwLockReadGuard<'_, Tables> {
        self.tables.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Tables> {
        self.tables.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn placed(&self) -> MutexGuard<'_, AliasTracker> {
        self.placed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets a buffer's last use, for the write-ordering test.
    #[cfg(test)]
    pub(crate) fn clear_last_use_for_test(&self, buffer: Buffer) {
        if let Some(entry) = self.read().buffers.get(buffer.raw()) {
            entry.last_use.store(0, Ordering::Release);
        }
    }

    /// Adds a swapchain's image, whose handle resolves only once it is acquired
    /// ([`Self::show_image`]).
    pub(crate) fn add_image(&self, states: Arc<ImageStates>, desc: TextureDesc) -> RawHandle {
        let mut tables = self.write();
        let handle = tables.textures.insert(TextureEntry {
            raw: states.image,
            states,
            views: Mutex::default(),
            desc,
            memory: Binding::Presented,
            pin: Pin::default(),
        });
        tables.textures.retire(handle);
        handle
    }

    /// The image was acquired: its handle from here.
    pub(crate) fn show_image(&self, hidden: RawHandle) -> Option<RawHandle> {
        self.write().textures.renew(hidden)
    }

    /// The image is the presentation engine's again: its handle no longer resolves.
    pub(crate) fn hide_image(&self, handle: RawHandle) {
        self.write().textures.retire(handle);
    }

    /// Whether no encoder or unsubmitted list names a hidden image.
    pub(crate) fn image_free(&self, hidden: RawHandle) -> bool {
        let tables = self.read();
        tables.textures.retired(hidden).is_none_or(|e| e.pin.last())
    }

    /// Forgets a hidden image and destroys its views, ahead of its swapchain.
    ///
    /// # Safety
    /// No submit or list still uses the image.
    pub(crate) unsafe fn remove_image(&self, raw: &ash::Device, hidden: RawHandle) {
        if let Some(entry) = self.write().textures.free(hidden) {
            // SAFETY: the caller's contract (VUID-vkDestroyImageView-imageView-01026).
            unsafe { entry.destroy_views(raw) };
        }
    }

    /// Whether the buffer's handle still resolves. A caller that queues work on it checks under
    /// the lock of the list it queues to, which the destroy takes after the handle stops
    /// resolving, so one of the two sees the other.
    pub(crate) fn buffer_live(&self, handle: RawHandle) -> bool {
        self.read().buffers.get(handle).is_some()
    }

    /// As [`Self::buffer_live`], for a texture.
    pub(crate) fn texture_live(&self, handle: RawHandle) -> bool {
        self.read().textures.get(handle).is_some()
    }

    /// The pin of a live buffer or texture.
    pub(crate) fn pin(&self, resource: Placed) -> Option<Pin> {
        let tables = self.read();
        match resource {
            Placed::Buffer(b) => tables.buffers.get(b.raw()).map(|e| e.pin.clone()),
            Placed::Texture(t) => tables.textures.get(t.raw()).map(|e| e.pin.clone()),
        }
    }

    /// The submit at `serial` carried the staging ring's pending list (or it was dropped, and
    /// `serial` is the newest submit's): what was destroyed while the list still wrote it waits
    /// for that serial. Under the submit lock.
    pub(crate) fn pending_carried(&self, serial: u64) {
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        for (at, _) in retired.iter_mut().filter(|(at, _)| *at == WITH_PENDING) {
            *at = serial;
        }
    }

    /// The submit at `serial` ran lists that use resources destroyed since they were recorded:
    /// those wait for it as well. Under the submit lock, while the lists still pin them, so none
    /// can have been freed yet. Everything pinned waits, which is what the lists use and at most
    /// what other unsubmitted lists do; and every heap destroyed after one of them, as it may hold
    /// it.
    pub(crate) fn used_after_destroy(&self, serial: u64) {
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        let tables = self.read();
        let mut raised = false;
        for (at, item) in retired.iter_mut() {
            let used = match *item {
                Retired::Buffer(h) => tables.buffers.retired(h).is_some_and(|e| !e.pin.last()),
                Retired::Texture(h) => tables.textures.retired(h).is_some_and(|e| !e.pin.last()),
                Retired::Heap(_) => raised,
            };
            raised |= used;
            if used {
                *at = (*at).max(serial);
            }
        }
    }

    /// Where the CPU sees a live, mapped buffer's bytes, with its pin.
    pub(crate) fn host_range(&self, buffer: Buffer) -> Option<(HostRange, Pin)> {
        let tables = self.read();
        let entry = tables.buffers.get(buffer.raw())?;
        match &entry.memory {
            Binding::Owned(alloc) => Some((alloc.host_range()?, entry.pin.clone())),
            Binding::Placed | Binding::Presented => None,
        }
    }

    pub(crate) fn has_placed(&self) -> bool {
        self.placed_count.load(Ordering::Relaxed) > 0
    }

    /// Destroys every resource and heap, at the device's teardown.
    ///
    /// # Safety
    /// The device is idle or lost, and nothing records or submits any more.
    pub(crate) unsafe fn destroy_all(&self, device: &crate::device::Shared) {
        let mut tables = self.write();
        let raw = &device.raw;
        for entry in tables.buffers.drain() {
            // SAFETY: the caller's contract.
            unsafe { entry.destroy_raw(raw) };
            if let Binding::Owned(alloc) = entry.memory {
                // SAFETY: its only resource was just destroyed.
                unsafe { device.memory.free(raw, alloc) };
            }
        }
        for entry in tables.textures.drain() {
            // SAFETY: as above (VUID-vkDestroyImageView-imageView-01026,
            // VUID-vkDestroyImage-image-01000).
            unsafe {
                entry.destroy_views(raw);
                raw.destroy_image(entry.raw, None);
            }
            if let Binding::Owned(alloc) = entry.memory {
                // SAFETY: its only resource was just destroyed.
                unsafe { device.memory.free(raw, alloc) };
            }
        }
        for heap in tables.heaps.drain() {
            // SAFETY: every resource placed in it was destroyed above.
            unsafe {
                device
                    .memory
                    .free_dedicated(raw, heap.memory, heap.type_index, heap.size)
            };
        }
        self.retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

fn validation(kind: ValidationKind, message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(kind, message))
}

/// A buffer that the distinct `families` use at once, or that one family at a time owns when there are
/// fewer than two (VUID-VkBufferCreateInfo-sharingMode-00914).
pub(crate) fn buffer_info(
    size: u64,
    usage: vk::BufferUsageFlags,
    families: &[u32],
) -> vk::BufferCreateInfo<'_> {
    let info = vk::BufferCreateInfo::default().size(size).usage(usage);
    if families.len() > 1 {
        info.sharing_mode(vk::SharingMode::CONCURRENT)
            .queue_family_indices(families)
    } else {
        info.sharing_mode(vk::SharingMode::EXCLUSIVE)
    }
}

fn buffer_usage(usage: BufferUsage) -> vk::BufferUsageFlags {
    use vk::BufferUsageFlags as U;
    // Every buffer can be copied from and to: uploads (RHI-10c) and reads (RHI-10d) copy
    // through staging, and the flags cost nothing on a buffer.
    let mut out = U::TRANSFER_SRC | U::TRANSFER_DST;
    for (ours, theirs) in [
        (BufferUsage::VERTEX, U::VERTEX_BUFFER),
        (BufferUsage::INDEX, U::INDEX_BUFFER),
        (BufferUsage::STORAGE, U::STORAGE_BUFFER),
        (BufferUsage::UNIFORM, U::UNIFORM_BUFFER),
        (BufferUsage::INDIRECT, U::INDIRECT_BUFFER),
    ] {
        if usage.contains(ours) {
            out |= theirs;
        }
    }
    out
}

fn texture_usage(usage: TextureUsage) -> vk::ImageUsageFlags {
    use vk::ImageUsageFlags as U;
    let mut out = U::empty();
    for (ours, theirs) in [
        (TextureUsage::SAMPLED, U::SAMPLED),
        (TextureUsage::STORAGE, U::STORAGE),
        (TextureUsage::COLOR_TARGET, U::COLOR_ATTACHMENT),
        (TextureUsage::DEPTH_STENCIL, U::DEPTH_STENCIL_ATTACHMENT),
        (TextureUsage::COPY_SRC, U::TRANSFER_SRC),
        (TextureUsage::COPY_DST, U::TRANSFER_DST),
    ] {
        if usage.contains(ours) {
            out |= theirs;
        }
    }
    out
}

/// The Vulkan format of `format`; `Depth24PlusStencil8` is the depth-stencil format the
/// adapter has (D24S8 where it can be a depth target, D32S8 otherwise).
pub(crate) fn vk_format(format: Format, depth24_stencil8: vk::Format) -> vk::Format {
    use vk::Format as V;
    match format {
        Format::R8Unorm => V::R8_UNORM,
        Format::Rg8Unorm => V::R8G8_UNORM,
        Format::Rgba8Unorm => V::R8G8B8A8_UNORM,
        Format::Rgba8UnormSrgb => V::R8G8B8A8_SRGB,
        Format::Bgra8Unorm => V::B8G8R8A8_UNORM,
        Format::Bgra8UnormSrgb => V::B8G8R8A8_SRGB,
        Format::R16Uint => V::R16_UINT,
        Format::R16Float => V::R16_SFLOAT,
        Format::Rg16Float => V::R16G16_SFLOAT,
        Format::Rgba16Float => V::R16G16B16A16_SFLOAT,
        Format::R32Uint => V::R32_UINT,
        Format::Rg32Uint => V::R32G32_UINT,
        Format::Rgba32Uint => V::R32G32B32A32_UINT,
        Format::R32Float => V::R32_SFLOAT,
        Format::Rg32Float => V::R32G32_SFLOAT,
        Format::Rgba32Float => V::R32G32B32A32_SFLOAT,
        Format::Rgb10a2Unorm => V::A2B10G10R10_UNORM_PACK32,
        Format::Rg11b10Ufloat => V::B10G11R11_UFLOAT_PACK32,
        Format::Depth16Unorm => V::D16_UNORM,
        Format::Depth32Float => V::D32_SFLOAT,
        Format::Depth24PlusStencil8 => depth24_stencil8,
        Format::Bc1RgbaUnorm => V::BC1_RGBA_UNORM_BLOCK,
        Format::Bc1RgbaUnormSrgb => V::BC1_RGBA_SRGB_BLOCK,
        Format::Bc3RgbaUnorm => V::BC3_UNORM_BLOCK,
        Format::Bc3RgbaUnormSrgb => V::BC3_SRGB_BLOCK,
        Format::Bc4RUnorm => V::BC4_UNORM_BLOCK,
        Format::Bc5RgUnorm => V::BC5_UNORM_BLOCK,
        Format::Bc6hRgbUfloat => V::BC6H_UFLOAT_BLOCK,
        Format::Bc7RgbaUnorm => V::BC7_UNORM_BLOCK,
        Format::Bc7RgbaUnormSrgb => V::BC7_SRGB_BLOCK,
        Format::Etc2Rgb8Unorm => V::ETC2_R8G8B8_UNORM_BLOCK,
        Format::Etc2Rgb8UnormSrgb => V::ETC2_R8G8B8_SRGB_BLOCK,
        Format::Etc2Rgba8Unorm => V::ETC2_R8G8B8A8_UNORM_BLOCK,
        Format::Etc2Rgba8UnormSrgb => V::ETC2_R8G8B8A8_SRGB_BLOCK,
        Format::EacRg11Unorm => V::EAC_R11G11_UNORM_BLOCK,
        Format::Rgb9e5Ufloat => V::E5B9G9R9_UFLOAT_PACK32,
    }
}

pub(crate) fn sample_flags(samples: u8) -> vk::SampleCountFlags {
    match samples {
        0 | 1 => vk::SampleCountFlags::TYPE_1,
        2 => vk::SampleCountFlags::TYPE_2,
        4 => vk::SampleCountFlags::TYPE_4,
        8 => vk::SampleCountFlags::TYPE_8,
        16 => vk::SampleCountFlags::TYPE_16,
        _ => vk::SampleCountFlags::empty(),
    }
}

/// A checked buffer description: the size and usage the buffer is made with.
struct BufferPlan {
    desc: BufferDesc,
    info_usage: vk::BufferUsageFlags,
}

/// A checked texture description, ready for `vkCreateImage`.
struct ImagePlan {
    image_type: vk::ImageType,
    flags: vk::ImageCreateFlags,
    format: vk::Format,
    extent: vk::Extent3D,
    mips: u32,
    layers: u32,
    samples: vk::SampleCountFlags,
    usage: vk::ImageUsageFlags,
}

impl Device {
    fn tables(&self) -> RwLockReadGuard<'_, Tables> {
        self.shared.resources.read()
    }

    fn families_for(&self, sharing: SharingMode) -> Vec<u32> {
        match sharing {
            SharingMode::Concurrent => self.shared.timeline.families(),
            _ => Vec::new(),
        }
    }

    /// `euc_rhi::Device::create_buffer`'s checks: a readback buffer may only be a copy target,
    /// every other buffer gains `COPY_DST`, the size is padded to 4 bytes and must fit the
    /// adapter's largest buffer.
    fn plan_buffer(&self, desc: &BufferDesc) -> Result<BufferPlan, RhiError> {
        let mut usage = desc.usage;
        match desc.memory {
            MemoryLocation::Readback => {
                if usage.bits() & !BufferUsage::COPY_DST.bits() != 0 {
                    return Err(validation(
                        ValidationKind::Unsupported,
                        format!("readback buffer {} may only be a copy target", desc.label),
                    ));
                }
                usage = BufferUsage::COPY_DST;
            }
            _ => usage |= BufferUsage::COPY_DST,
        }
        // A size near `u64::MAX` stays too large instead of wrapping to 0.
        let size = desc
            .size
            .max(4)
            .checked_next_multiple_of(4)
            .unwrap_or(u64::MAX);
        if size > self.shared.caps.max_buffer_size {
            return Err(RhiError::OutOfMemory {
                heap: euc_rhi::HeapClass::DeviceLocal,
                bytes: size,
            });
        }
        let mut stored = desc.clone();
        stored.usage = usage;
        stored.size = size;
        Ok(BufferPlan {
            info_usage: buffer_usage(usage),
            desc: stored,
        })
    }

    /// `euc_rhi::Device::create_texture`'s checks, then the adapter's own for the format,
    /// usage and sample count (`vkGetPhysicalDeviceImageFormatProperties`).
    fn plan_image(&self, desc: &TextureDesc) -> Result<ImagePlan, RhiError> {
        let encoder_state = |message| validation(ValidationKind::EncoderState, message);
        let [w, h, d] = desc.extent;
        if w == 0 || h == 0 || d == 0 {
            return Err(encoder_state(format!(
                "texture {} has a zero extent",
                desc.label
            )));
        }
        if desc.dimension == TextureDimension::D1 && (h != 1 || d != 1) {
            return Err(encoder_state(format!(
                "1D texture {} is {w}x{h}x{d}; its height and depth are 1",
                desc.label
            )));
        }
        let max_dim = self.shared.caps.max_texture_dimension_2d;
        if w > max_dim || h > max_dim {
            return Err(encoder_state(format!(
                "texture {} is {w}x{h}; this adapter allows {max_dim}",
                desc.label
            )));
        }
        if desc.usage.is_empty() {
            return Err(encoder_state(format!(
                "texture {} has no usage",
                desc.label
            )));
        }
        if desc.mip_levels > TextureDesc::full_mip_count(w, h) {
            return Err(encoder_state(format!(
                "texture {} asks for {} mips; {w}x{h} has {}",
                desc.label,
                desc.mip_levels,
                TextureDesc::full_mip_count(w, h)
            )));
        }
        if !self.shared.caps.supports(desc.format) {
            return Err(RhiError::Unsupported(match desc.format.compression() {
                Some(euc_rhi::TextureCompression::Etc2) => "ETC2 texture compression",
                _ => "BC texture compression",
            }));
        }
        if desc.dimension == TextureDimension::Cube && w != h {
            return Err(encoder_state(format!(
                "cube texture {} is {w}x{h}; a cube's faces are square",
                desc.label
            )));
        }
        let layers = u32::from(desc.array_layers.max(1));
        let (image_type, flags, extent, layers) = match desc.dimension {
            TextureDimension::D1 => (
                vk::ImageType::TYPE_1D,
                vk::ImageCreateFlags::empty(),
                [w, 1, 1],
                layers,
            ),
            TextureDimension::D2 => (
                vk::ImageType::TYPE_2D,
                vk::ImageCreateFlags::empty(),
                [w, h, 1],
                layers,
            ),
            TextureDimension::Cube => (
                vk::ImageType::TYPE_2D,
                vk::ImageCreateFlags::CUBE_COMPATIBLE,
                [w, h, 1],
                layers.max(6).next_multiple_of(6),
            ),
            TextureDimension::D3 => (
                vk::ImageType::TYPE_3D,
                vk::ImageCreateFlags::empty(),
                [w, h, d],
                1,
            ),
        };
        let format = vk_format(desc.format, self.shared.depth24_stencil8);
        let usage = texture_usage(desc.usage);
        let samples = sample_flags(desc.samples);
        // SAFETY: the physical device is this device's, on its live instance; the format,
        // type, tiling, usage and flags are valid enum values (the query's only rules).
        let supported = unsafe {
            self.shared
                .instance
                .raw
                .get_physical_device_image_format_properties(
                    self.shared.physical,
                    format,
                    image_type,
                    vk::ImageTiling::OPTIMAL,
                    usage,
                    flags,
                )
        };
        let unsupported = || {
            RhiError::Validation(RhiValidationError::new(
                ValidationKind::Unsupported,
                format!(
                    "texture {} ({:?}, {:?}, {} samples) is not supported by this adapter",
                    desc.label, desc.format, desc.usage, desc.samples
                ),
            ))
        };
        let limits = supported.map_err(|_| unsupported())?;
        let multisampled = samples != vk::SampleCountFlags::TYPE_1;
        // A multisampled storage image needs `shaderStorageImageMultisample`, which the device
        // does not turn on (VUID-VkImageCreateInfo-usage-00968).
        if multisampled && desc.usage.contains(TextureUsage::STORAGE) {
            return Err(unsupported());
        }
        if samples.is_empty()
            || !limits.sample_counts.contains(samples)
            || layers > limits.max_array_layers
            || u32::from(desc.mip_levels.max(1)) > limits.max_mip_levels
            || extent[0] > limits.max_extent.width
            || extent[1] > limits.max_extent.height
            || extent[2] > limits.max_extent.depth
            // A multisampled image is 2D with one mip and is not a cube
            // (VUID-VkImageCreateInfo-samples-02257).
            || (multisampled
                && (desc.mip_levels > 1
                    || image_type != vk::ImageType::TYPE_2D
                    || flags.contains(vk::ImageCreateFlags::CUBE_COMPATIBLE)))
        {
            return Err(unsupported());
        }
        Ok(ImagePlan {
            image_type,
            flags,
            format,
            extent: vk::Extent3D {
                width: extent[0],
                height: extent[1],
                depth: extent[2],
            },
            mips: u32::from(desc.mip_levels.max(1)),
            layers,
            samples,
            usage,
        })
    }

    fn make_buffer(&self, plan: &BufferPlan) -> Result<vk::Buffer, RhiError> {
        let families = self.families_for(plan.desc.sharing);
        let info = buffer_info(plan.desc.size, plan.info_usage, &families);
        // SAFETY: the size is above 0 and at most `maxBufferSize` (`plan_buffer`); the usage is
        // not empty; a concurrent buffer names two or more distinct families of this device's
        // queues (VUID-VkBufferCreateInfo-sharingMode-00914, -01419).
        let buffer = unsafe { self.shared.raw.create_buffer(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateBuffer: {err}")))?;
        self.shared.names.set(buffer, &plan.desc.label);
        Ok(buffer)
    }

    fn image_info<'a>(&self, plan: &ImagePlan, families: &'a [u32]) -> vk::ImageCreateInfo<'a> {
        let info = vk::ImageCreateInfo::default()
            .flags(plan.flags)
            .image_type(plan.image_type)
            .format(plan.format)
            .extent(plan.extent)
            .mip_levels(plan.mips)
            .array_layers(plan.layers)
            .samples(plan.samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(plan.usage)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        if families.len() > 1 {
            info.sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(families)
        } else {
            info.sharing_mode(vk::SharingMode::EXCLUSIVE)
        }
    }

    fn make_image(&self, plan: &ImagePlan, desc: &TextureDesc) -> Result<vk::Image, RhiError> {
        let families = self.families_for(desc.sharing);
        let info = self.image_info(plan, &families);
        // SAFETY: `plan_image` checked the extent, mips, layers and samples against the
        // adapter's limits for this format, type, tiling, usage and flags
        // (VUID-VkImageCreateInfo-imageCreateMaxMipLevels-02251 and the extent, layer and sample
        // rules after it); a cube has six layers per cube and equal sides; a concurrent image
        // names two or more distinct families of this device.
        let image = unsafe { self.shared.raw.create_image(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateImage: {err}")))?;
        self.shared.names.set(image, &desc.label);
        Ok(image)
    }

    fn buffer_requirements(&self, buffer: vk::Buffer) -> (vk::MemoryRequirements, bool) {
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut req = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        let info = vk::BufferMemoryRequirementsInfo2::default().buffer(buffer);
        // SAFETY: `buffer` is a live buffer of this device; the dedicated-requirements struct
        // is core in 1.1 and valid in this chain.
        unsafe {
            self.shared
                .raw
                .get_buffer_memory_requirements2(&info, &mut req)
        };
        let requirements = req.memory_requirements;
        let wants = dedicated.prefers_dedicated_allocation == vk::TRUE
            || dedicated.requires_dedicated_allocation == vk::TRUE;
        (requirements, wants)
    }

    fn image_requirements(&self, image: vk::Image) -> (vk::MemoryRequirements, bool) {
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut req = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        let info = vk::ImageMemoryRequirementsInfo2::default().image(image);
        // SAFETY: `image` is a live, single-plane, non-disjoint image of this device, so no
        // plane info is needed (VUID-VkImageMemoryRequirementsInfo2-image-01590).
        unsafe {
            self.shared
                .raw
                .get_image_memory_requirements2(&info, &mut req)
        };
        let requirements = req.memory_requirements;
        let wants = dedicated.prefers_dedicated_allocation == vk::TRUE
            || dedicated.requires_dedicated_allocation == vk::TRUE;
        (requirements, wants)
    }

    fn bind_buffer(
        &self,
        buffer: vk::Buffer,
        memory: vk::DeviceMemory,
        offset: u64,
    ) -> Result<(), RhiError> {
        // SAFETY: the buffer has no memory bound yet; `offset` is a multiple of its required
        // alignment and the range lies inside the memory, from a type its requirements allow
        // (VUID-vkBindBufferMemory-memoryOffset-01036, -size-01037, -memory-01035): the
        // allocator and `check_placement` guarantee all three.
        unsafe { self.shared.raw.bind_buffer_memory(buffer, memory, offset) }
            .map_err(|err| RhiError::Device(format!("vkBindBufferMemory: {err}")))
    }

    fn bind_image(
        &self,
        image: vk::Image,
        memory: vk::DeviceMemory,
        offset: u64,
    ) -> Result<(), RhiError> {
        // SAFETY: as `bind_buffer`, for an image (VUID-vkBindImageMemory-memoryOffset-01048,
        // -size-01049, -memory-01047); a dedicated allocation is bound at 0 to its own image.
        unsafe { self.shared.raw.bind_image_memory(image, memory, offset) }
            .map_err(|err| RhiError::Device(format!("vkBindImageMemory: {err}")))
    }

    fn destroy_raw_buffer(&self, buffer: vk::Buffer) {
        // SAFETY: the buffer was never submitted (it was being created), so nothing uses it.
        unsafe { self.shared.raw.destroy_buffer(buffer, None) };
    }

    fn destroy_raw_image(&self, image: vk::Image) {
        // SAFETY: the image was never submitted (it was being created), so nothing uses it.
        unsafe { self.shared.raw.destroy_image(image, None) };
    }

    // ---------- Buffers ----------

    /// A buffer of `desc`, in the memory its [`MemoryLocation`] names.
    pub fn create_buffer(&self, desc: &BufferDesc) -> Result<Buffer, RhiError> {
        self.alive()?;
        let plan = self.plan_buffer(desc)?;
        let raw = self.make_buffer(&plan)?;
        let (req, wants_dedicated) = self.buffer_requirements(raw);
        let dedication = if wants_dedicated {
            Dedication::Dedicated
        } else {
            Dedication::Shared
        };
        let alloc = match self.shared.memory.allocate(
            &self.shared.raw,
            &req,
            plan.desc.memory,
            Tiling::Linear,
            dedication,
            Owner::Buffer(raw),
        ) {
            Ok(alloc) => alloc,
            Err(err) => {
                self.destroy_raw_buffer(raw);
                return Err(err);
            }
        };
        if let Err(err) = self.bind_buffer(raw, alloc.memory, alloc.offset) {
            self.destroy_raw_buffer(raw);
            // SAFETY: nothing was bound to the memory.
            unsafe { self.shared.memory.free(&self.shared.raw, alloc) };
            return Err(err);
        }
        let mut tables = self.shared.resources.write();
        tables.buffers_created += 1;
        let handle = tables.buffers.insert(BufferEntry {
            raw,
            desc: plan.desc,
            memory: Binding::Owned(alloc),
            last_use: AtomicU64::new(0),
            pin: Pin::default(),
            queries: None,
        });
        Ok(Buffer::from_raw(handle))
    }

    /// Destroys the buffer once the GPU has finished the work submitted so far. A stale or
    /// already destroyed handle logs one `InvalidHandle`.
    pub fn destroy_buffer(&self, buffer: Buffer) {
        if !self.retire_buffer(buffer) {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_buffer on stale handle {buffer:?}"),
            );
        }
    }

    /// Destroys a buffer, or a timestamp pool with its own; `false` for a stale handle.
    pub(crate) fn retire_buffer(&self, buffer: Buffer) -> bool {
        let live = self.shared.resources.write().buffers.retire(buffer.raw());
        if live {
            // On the retired list before its heap forgets it, so a heap destroyed meanwhile finds
            // one or the other and never goes first.
            self.retire(Retired::Buffer(buffer.raw()));
            self.unplace(buffer.into());
        }
        live
    }

    /// Makes a live buffer that nothing uses yet a timestamp pool's, which owns `queries` from here.
    pub(crate) fn attach_queries(&self, buffer: Buffer, queries: vk::QueryPool, slots: u32) {
        let mut tables = self.shared.resources.write();
        if let Some(entry) = tables.buffers.get_mut(buffer.raw()) {
            entry.queries = Some((queries, slots));
        }
    }

    /// A live timestamp pool's queries.
    pub(crate) fn queries(&self, pool: TimestampPool) -> Option<Queries> {
        let tables = self.tables();
        let entry = tables.buffers.get(pool.raw())?;
        let (raw, slots) = entry.queries?;
        Some(Queries {
            raw,
            buffer: entry.raw,
            slots,
        })
    }

    pub fn buffer_desc(&self, buffer: Buffer) -> Option<BufferDesc> {
        self.tables()
            .buffers
            .get(buffer.raw())
            .map(|e| e.desc.clone())
    }

    // ---------- Textures ----------

    /// A texture of `desc`. A render target of 32 MiB or more, or one the driver prefers
    /// dedicated, gets memory of its own.
    pub fn create_texture(&self, desc: &TextureDesc) -> Result<Texture, RhiError> {
        self.alive()?;
        let plan = self.plan_image(desc)?;
        let raw = self.make_image(&plan, desc)?;
        let (req, wants_dedicated) = self.image_requirements(raw);
        let target = desc
            .usage
            .intersects(TextureUsage::COLOR_TARGET | TextureUsage::DEPTH_STENCIL);
        let dedication = if wants_dedicated || (target && req.size >= DEDICATED_TARGET_BYTES) {
            Dedication::Dedicated
        } else {
            Dedication::Shared
        };
        let alloc = match self.shared.memory.allocate(
            &self.shared.raw,
            &req,
            MemoryLocation::DeviceLocal,
            Tiling::Optimal,
            dedication,
            Owner::Image(raw),
        ) {
            Ok(alloc) => alloc,
            Err(err) => {
                self.destroy_raw_image(raw);
                return Err(err);
            }
        };
        if let Err(err) = self.bind_image(raw, alloc.memory, alloc.offset) {
            self.destroy_raw_image(raw);
            // SAFETY: nothing was bound to the memory.
            unsafe { self.shared.memory.free(&self.shared.raw, alloc) };
            return Err(err);
        }
        let mut tables = self.shared.resources.write();
        tables.textures_created += 1;
        let handle = tables.textures.insert(TextureEntry {
            raw,
            states: ImageStates::new(raw, desc),
            views: Mutex::default(),
            desc: desc.clone(),
            memory: Binding::Owned(alloc),
            pin: Pin::default(),
        });
        drop(tables);
        Ok(Texture::from_raw(handle))
    }

    /// Destroys the texture once the GPU has finished the work submitted so far. A stale or
    /// already destroyed handle logs one `InvalidHandle`.
    pub fn destroy_texture(&self, texture: Texture) {
        let presented = self
            .tables()
            .textures
            .get(texture.raw())
            .is_some_and(|e| matches!(e.memory, Binding::Presented));
        if presented {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_texture on {texture:?}, a swapchain's image: present it"),
            );
            return;
        }
        if self.shared.resources.write().textures.retire(texture.raw()) {
            // As in `destroy_buffer`: retired before its heap forgets it.
            self.retire(Retired::Texture(texture.raw()));
            self.unplace(texture.into());
        } else {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_texture on stale handle {texture:?}"),
            );
        }
    }

    pub fn texture_desc(&self, texture: Texture) -> Option<TextureDesc> {
        self.tables()
            .textures
            .get(texture.raw())
            .map(|e| e.desc.clone())
    }

    /// Whether the texture has memory of its own (a dedicated allocation), for tests and the
    /// memory tools; `None` for a stale handle or a placed texture.
    pub fn texture_is_dedicated(&self, texture: Texture) -> Option<bool> {
        match &self.tables().textures.get(texture.raw())?.memory {
            Binding::Owned(alloc) => Some(alloc.dedicated()),
            Binding::Placed | Binding::Presented => None,
        }
    }

    // ---------- Transient heaps and placed resources ----------

    /// A transient heap of at least `bytes` (rounded up to [`euc_rhi::PLACEMENT_ALIGNMENT`]):
    /// one device-local allocation that placed resources share.
    pub fn create_transient_heap(&self, bytes: u64) -> Result<TransientHeap, RhiError> {
        self.alive()?;
        let size = bytes
            .checked_next_multiple_of(euc_rhi::PLACEMENT_ALIGNMENT)
            .filter(|size| *size > 0)
            .ok_or_else(|| {
                validation(
                    ValidationKind::Aliasing,
                    format!("a transient heap of {bytes} bytes cannot be made"),
                )
            })?;
        let (memory, type_index) = self.shared.memory.allocate_heap(&self.shared.raw, size)?;
        let handle = self.shared.resources.write().heaps.insert(HeapEntry {
            memory,
            size,
            type_index,
        });
        Ok(TransientHeap::from_raw(handle))
    }

    /// Destroys a heap once the GPU has finished the work submitted so far. Every resource
    /// placed in it must be destroyed first: otherwise this logs `Aliasing` and keeps it.
    pub fn destroy_transient_heap(&self, heap: TransientHeap) {
        // Held across the check and the retire, as `place_buffer` and `place_texture` hold it from
        // finding the heap to recording the placement, so neither slips between the other's steps.
        let tracker = self.shared.resources.placed();
        let placed = tracker.placed_in(heap);
        let retired = placed == 0 && self.shared.resources.write().heaps.retire(heap.raw());
        drop(tracker);
        if placed > 0 {
            self.shared.errors.report(
                ValidationKind::Aliasing,
                format!(
                    "destroy_transient_heap on {heap:?} with {placed} resources placed in it; \
                     destroy them first"
                ),
            );
            return;
        }
        if retired {
            self.retire(Retired::Heap(heap.raw()));
        } else {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_transient_heap on stale handle {heap:?}"),
            );
        }
    }

    pub fn transient_heap_size(&self, heap: TransientHeap) -> Option<u64> {
        self.tables().heaps.get(heap.raw()).map(|h| h.size)
    }

    /// What a buffer of `desc` takes in a transient heap, from the driver
    /// (`vkGetDeviceBufferMemoryRequirements`, no buffer made).
    pub fn buffer_placement(&self, desc: &BufferDesc) -> Result<Placement, RhiError> {
        let plan = self.plan_buffer(desc)?;
        let families = self.families_for(plan.desc.sharing);
        let mut create = vk::BufferCreateInfo::default()
            .size(plan.desc.size)
            .usage(plan.info_usage);
        create = if families.len() > 1 {
            create
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&families)
        } else {
            create.sharing_mode(vk::SharingMode::EXCLUSIVE)
        };
        let info = vk::DeviceBufferMemoryRequirements::default().create_info(&create);
        let mut req = vk::MemoryRequirements2::default();
        // SAFETY: the create info is valid as `make_buffer`'s is; the call is core in 1.3, this
        // backend's floor.
        unsafe {
            self.shared
                .raw
                .get_device_buffer_memory_requirements(&info, &mut req)
        };
        Ok(Placement {
            size: req.memory_requirements.size,
            alignment: req.memory_requirements.alignment.max(1),
        })
    }

    /// What a texture of `desc` takes in a transient heap, from the driver
    /// (`vkGetDeviceImageMemoryRequirements`, no image made).
    pub fn texture_placement(&self, desc: &TextureDesc) -> Result<Placement, RhiError> {
        let plan = self.plan_image(desc)?;
        let families = self.families_for(desc.sharing);
        let create = self.image_info(&plan, &families);
        let info = vk::DeviceImageMemoryRequirements::default().create_info(&create);
        let mut req = vk::MemoryRequirements2::default();
        // SAFETY: the create info is valid as `make_image`'s is (checked by `plan_image`); a
        // single-plane image needs no plane aspect; core in 1.3.
        unsafe {
            self.shared
                .raw
                .get_device_image_memory_requirements(&info, &mut req)
        };
        Ok(Placement {
            size: req.memory_requirements.size,
            alignment: req.memory_requirements.alignment.max(1),
        })
    }

    /// The heap's memory, size and type, after checking a resource with `req` fits at
    /// `offset` in it.
    fn placement_target(
        &self,
        heap: TransientHeap,
        offset: u64,
        req: &vk::MemoryRequirements,
        label: &str,
    ) -> Result<vk::DeviceMemory, RhiError> {
        let tables = self.tables();
        let entry = tables
            .heaps
            .get(heap.raw())
            .ok_or(RhiError::InvalidHandle(heap.raw()))?;
        if req.memory_type_bits & (1 << entry.type_index) == 0 {
            return Err(validation(
                ValidationKind::Unsupported,
                format!("{label} cannot live in a transient heap's memory type on this adapter"),
            ));
        }
        euc_rhi::check_placement(
            entry.size,
            offset,
            Placement {
                size: req.size,
                alignment: req.alignment.max(1),
            },
            label,
        )?;
        Ok(entry.memory)
    }

    /// A buffer placed at `offset` in `heap`, sharing its memory with whatever else is placed
    /// over the same bytes.
    pub fn place_buffer(
        &self,
        heap: TransientHeap,
        offset: u64,
        desc: &BufferDesc,
    ) -> Result<Buffer, RhiError> {
        self.alive()?;
        let plan = self.plan_buffer(desc)?;
        if plan.desc.memory != MemoryLocation::DeviceLocal {
            return Err(validation(
                ValidationKind::Unsupported,
                format!("placed buffer {} must be device-local", desc.label),
            ));
        }
        let raw = self.make_buffer(&plan)?;
        let (req, _) = self.buffer_requirements(raw);
        // Held until the placement is recorded: the heap cannot be destroyed in between.
        let mut placed = self.shared.resources.placed();
        let bound = self
            .placement_target(heap, offset, &req, &desc.label)
            .and_then(|memory| self.bind_buffer(raw, memory, offset));
        if let Err(err) = bound {
            drop(placed);
            self.destroy_raw_buffer(raw);
            return Err(err);
        }
        let handle = {
            let mut tables = self.shared.resources.write();
            tables.buffers_created += 1;
            tables.buffers.insert(BufferEntry {
                raw,
                desc: plan.desc,
                memory: Binding::Placed,
                last_use: AtomicU64::new(0),
                pin: Pin::default(),
                queries: None,
            })
        };
        let buffer = Buffer::from_raw(handle);
        self.record_placement(&mut placed, buffer.into(), heap, offset, req.size);
        Ok(buffer)
    }

    /// A texture placed at `offset` in `heap`. Its contents are undefined until written, and
    /// whatever overlapped it before needs an aliasing barrier between its last use and this
    /// texture's first.
    pub fn place_texture(
        &self,
        heap: TransientHeap,
        offset: u64,
        desc: &TextureDesc,
    ) -> Result<Texture, RhiError> {
        self.alive()?;
        let plan = self.plan_image(desc)?;
        let raw = self.make_image(&plan, desc)?;
        let (req, _) = self.image_requirements(raw);
        // Held until the placement is recorded: the heap cannot be destroyed in between.
        let mut placed = self.shared.resources.placed();
        let bound = self
            .placement_target(heap, offset, &req, &desc.label)
            .and_then(|memory| self.bind_image(raw, memory, offset));
        if let Err(err) = bound {
            drop(placed);
            self.destroy_raw_image(raw);
            return Err(err);
        }
        let handle = {
            let mut tables = self.shared.resources.write();
            tables.textures_created += 1;
            tables.textures.insert(TextureEntry {
                raw,
                states: ImageStates::new(raw, desc),
                views: Mutex::default(),
                desc: desc.clone(),
                memory: Binding::Placed,
                pin: Pin::default(),
            })
        };
        let texture = Texture::from_raw(handle);
        self.record_placement(&mut placed, texture.into(), heap, offset, req.size);
        Ok(texture)
    }

    /// Whether the resource was placed in a transient heap and is alive.
    pub fn is_placed(&self, resource: Placed) -> bool {
        self.shared.resources.placed().is_placed(resource)
    }

    fn record_placement(
        &self,
        placed: &mut AliasTracker,
        resource: Placed,
        heap: TransientHeap,
        offset: u64,
        size: u64,
    ) {
        placed.place(resource, heap, offset, size);
        self.shared
            .resources
            .placed_count
            .store(placed.len(), Ordering::Relaxed);
    }

    fn unplace(&self, resource: Placed) {
        let resources = &self.shared.resources;
        let mut placed = resources.placed();
        if placed.remove(resource).is_some() {
            resources
                .placed_count
                .store(placed.len(), Ordering::Relaxed);
        }
    }

    // ---------- Lookups for copies and uploads (RHI-10c) ----------

    pub(crate) fn buffer_info(&self, buffer: Buffer) -> Option<BufferInfo> {
        let tables = self.tables();
        let entry = tables.buffers.get(buffer.raw())?;
        let direct = match &entry.memory {
            Binding::Owned(alloc)
                if entry.desc.memory == MemoryLocation::DeviceUpload
                    && self.shared.memory.host_coherent(alloc.type_index) =>
            {
                alloc.mapped
            }
            _ => None,
        };
        Some(BufferInfo {
            raw: entry.raw,
            size: entry.desc.size,
            usage: entry.desc.usage,
            direct,
            readback: entry.desc.memory == MemoryLocation::Readback,
            last_use: entry.last_use.load(Ordering::Acquire),
        })
    }

    /// A live texture's image, with its states, and description.
    pub(crate) fn texture_info(&self, texture: Texture) -> Option<(Arc<ImageStates>, TextureDesc)> {
        let tables = self.tables();
        let entry = tables.textures.get(texture.raw())?;
        Some((Arc::clone(&entry.states), entry.desc.clone()))
    }

    /// A live texture's image and states, without copying its description.
    pub(crate) fn texture_states(&self, texture: Texture) -> Option<Arc<ImageStates>> {
        let tables = self.tables();
        let entry = tables.textures.get(texture.raw())?;
        Some(Arc::clone(&entry.states))
    }

    /// Records that the submit at `serial` uses these buffers.
    pub(crate) fn note_buffer_uses(&self, buffers: &[RawHandle], serial: u64) {
        if buffers.is_empty() {
            return;
        }
        let tables = self.tables();
        for &handle in buffers {
            if let Some(entry) = tables.buffers.get(handle) {
                entry.last_use.fetch_max(serial, Ordering::AcqRel);
            }
        }
    }

    // ---------- Views ----------

    /// A view of some of a texture's mips and layers. It is destroyed with its texture: until then
    /// views of the same part share one `VkImageView`.
    pub fn create_texture_view(
        &self,
        texture: Texture,
        desc: &TextureViewDesc,
    ) -> Result<TextureView, RhiError> {
        self.alive()?;
        let view = {
            let tables = self.tables();
            let entry = tables
                .textures
                .get(texture.raw())
                .ok_or(RhiError::InvalidHandle(texture.raw()))?;
            let key = views::resolve(&entry.desc, desc, self.shared.supported.cube_arrays)?;
            entry.view(&self.shared.raw, key, self.shared.depth24_stencil8)?
        };
        let handle = self
            .shared
            .resources
            .write()
            .views
            .insert(ViewEntry { texture, view });
        Ok(TextureView::from_raw(handle))
    }

    /// Forgets the view; bind groups made with it keep working. A stale or already destroyed handle
    /// logs one `InvalidHandle`.
    pub fn destroy_texture_view(&self, view: TextureView) {
        let mut tables = self.shared.resources.write();
        let known = tables.views.retire(view.raw());
        tables.views.free(view.raw());
        drop(tables);
        if !known {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_texture_view on stale handle {view:?}"),
            );
        }
    }

    /// The texture a view was made from.
    pub fn view_texture(&self, view: TextureView) -> Option<Texture> {
        self.tables().views.get(view.raw()).map(|e| e.texture)
    }

    /// What `find` picks of a live texture's views, with what a bind group needs of the texture.
    pub(crate) fn bound_texture(
        &self,
        texture: Texture,
        find: impl FnOnce(&TextureDesc) -> Result<ViewKey, RhiError>,
    ) -> Result<BoundTexture, RhiError> {
        let tables = self.tables();
        let entry = tables
            .textures
            .get(texture.raw())
            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
        let key = find(&entry.desc)?;
        Ok(BoundTexture {
            texture,
            view: entry.view(&self.shared.raw, key, self.shared.depth24_stencil8)?,
            states: Arc::clone(&entry.states),
            label: entry.desc.label.clone(),
            usage: entry.desc.usage,
            samples: entry.desc.samples,
            pin: entry.pin.clone(),
        })
    }

    /// As [`Self::bound_texture`], for a caller's view.
    pub(crate) fn bound_view(&self, view: TextureView) -> Result<BoundTexture, RhiError> {
        let gone = RhiError::InvalidHandle(view.raw());
        let (texture, key) = self
            .tables()
            .views
            .get(view.raw())
            .map(|e| (e.texture, e.view.key))
            .ok_or(gone)?;
        self.bound_texture(texture, |_| Ok(key))
    }

    /// `target` as an attachment of a render pass that needs `usage`, or why it cannot be one.
    /// Copies no description, so a steady frame's passes allocate nothing.
    pub(crate) fn attachment(
        &self,
        target: ViewRef,
        usage: TextureUsage,
    ) -> Result<Attachment, (ValidationKind, String)> {
        let gone = |what: String| {
            (
                ValidationKind::InvalidHandle,
                format!("{what} was destroyed"),
            )
        };
        let wrong = |problem: String| (ValidationKind::EncoderState, problem);
        let tables = self.tables();
        let (texture, seen) = match target {
            ViewRef::Texture(texture) => (texture, Err((0, 0))),
            ViewRef::Mip {
                texture,
                mip,
                layer,
            } => (texture, Err((mip, layer))),
            ViewRef::View(view) => {
                let entry = tables
                    .views
                    .get(view.raw())
                    .ok_or_else(|| gone(format!("attachment view {view:?}")))?;
                (entry.texture, Ok(entry.view.key))
            }
        };
        let entry = tables
            .textures
            .get(texture.raw())
            .ok_or_else(|| gone(format!("attachment texture {texture:?}")))?;
        let desc = &entry.desc;
        if !desc.usage.contains(usage) {
            return Err(wrong(format!(
                "{} is used as an attachment without {usage:?}",
                desc.label
            )));
        }
        let key = match seen {
            Ok(key) => key,
            Err((mip, layer)) => views::resolve(
                desc,
                &TextureViewDesc {
                    dimension: Some(ViewDimension::D2),
                    base_mip: mip,
                    mip_count: Some(1),
                    base_layer: layer,
                    layer_count: Some(1),
                    ..TextureViewDesc::default()
                },
                self.shared.supported.cube_arrays,
            )
            .map_err(|err| wrong(format!("attachment {}: {err}", desc.label)))?,
        };
        let flat = matches!(key.dimension, ViewDimension::D2 | ViewDimension::D2Array);
        if !flat || key.mips != 1 || key.layers != 1 || key.aspect != TextureAspect::All {
            return Err(wrong(format!(
                "an attachment is one mip and layer of {}, with every aspect; the view has {} and \
                 {} as {:?}, {:?}",
                desc.label, key.mips, key.layers, key.dimension, key.aspect
            )));
        }
        let view = entry
            .view(&self.shared.raw, key, self.shared.depth24_stencil8)
            .map_err(|err| {
                (
                    ValidationKind::Backend,
                    format!("attachment {}: {err}", desc.label),
                )
            })?;
        Ok(Attachment {
            view: view.raw,
            states: Arc::clone(&entry.states),
            area: key.area(),
            format: key.format,
            samples: desc.samples.max(1),
            extent: desc.mip_extent(key.base_mip),
        })
    }

    /// A live buffer's handle and size, its description's label and usage, and its pin.
    pub(crate) fn bound_buffer(&self, buffer: Buffer) -> Result<BoundBuffer, RhiError> {
        let tables = self.tables();
        let entry = tables
            .buffers
            .get(buffer.raw())
            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
        Ok(BoundBuffer {
            raw: entry.raw,
            label: entry.desc.label.clone(),
            size: entry.desc.size,
            usage: entry.desc.usage,
            pin: entry.pin.clone(),
        })
    }

    // ---------- Reports and budgets ----------

    /// Resource counts and bytes, as `euc_rhi` counts them: a buffer's size and a texture's
    /// [`TextureDesc::size_bytes`], whatever the driver rounded them to; the staging ring's
    /// chunks alive and in flight (RHI-10c), and the readback ring's (RHI-10d).
    pub fn memory_report(&self) -> RhiMemoryReport {
        let pending = self
            .shared
            .resources
            .retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let staging = self.shared.staging.stats();
        let readback = self.shared.readback.stats();
        let tables = self.tables();
        RhiMemoryReport {
            staging_bytes: staging.pooled_bytes + staging.dedicated_bytes,
            staging_in_flight_bytes: staging.in_flight_bytes,
            readback_bytes: readback.pooled_bytes + readback.dedicated_bytes,
            readback_in_flight_bytes: readback.in_flight_bytes,
            buffers: tables.buffers.live() as u32,
            buffer_bytes: tables.buffers.iter().map(|e| e.desc.size).sum(),
            textures: tables.textures.iter().count() as u32,
            texture_bytes: tables.textures.iter().map(|e| e.desc.size_bytes()).sum(),
            pending_destroy: (pending + self.shared.bindings.pending()) as u32,
            views: tables.views.live() as u32,
            samplers: self.shared.bindings.samplers_alive() as u32,
            bind_groups: self.shared.bindings.groups_alive() as u32,
            bind_group_layouts: self.shared.bindings.layouts_alive() as u32,
            pipelines: self.shared.pipelines.entries(),
            textures_created: tables.textures_created,
            buffers_created: tables.buffers_created,
        }
    }

    /// What each class of memory may hold and holds now: the driver's budget where it offers
    /// `VK_EXT_memory_budget` (the heap's size otherwise), the bytes this device holds from
    /// the driver there (blocks, dedicated allocations and transient heaps), and how scattered
    /// the free bytes of its blocks are.
    pub fn memory_budget(&self) -> Vec<RhiMemoryBudget> {
        self.shared.memory.budget(
            &self.shared.instance.raw,
            self.shared.physical,
            self.shared.memory_budget_ext,
        )
    }

    /// The memory manager's blocks and dedicated allocations.
    pub fn memory_stats(&self) -> MemoryStats {
        self.shared.memory.stats()
    }

    // ---------- Deferred destruction ----------

    fn retire(&self, item: Retired) {
        // Under the submit lock, so no submit takes the pending list, or checks its lists' uses,
        // between these steps.
        let submitted = self.shared.timeline.lock_submitted();
        let mut retired = self
            .shared
            .resources
            .retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let named = |resource| {
            self.shared.staging.is_pending_dst(resource)
                || self.shared.readback.is_pending_src(resource)
        };
        let pending = match item {
            // A copy in the staging ring's pending list still writes it, or one in
            // the readback ring's still reads it: it waits for the submit that carries the lists,
            // which is the next one on the graphics family.
            Retired::Buffer(h) => named(Placed::Buffer(Buffer::from_raw(h))),
            Retired::Texture(h) => named(Placed::Texture(Texture::from_raw(h))),
            // Its memory outlives whatever was placed in it, so it waits as long as any resource
            // destroyed before it.
            Retired::Heap(_) => retired.iter().any(|(at, _)| *at == WITH_PENDING),
        };
        // The batch that lost the device may still use it and never completes a serial, so it goes
        // with the device.
        let kept = pending || self.is_lost();
        let serial = if kept { WITH_PENDING } else { *submitted };
        retired.push((serial, item));
    }

    /// What `list` uses that was destroyed since it was recorded. Under the submit lock.
    pub(crate) fn destroyed_uses(&self, list: &crate::CommandList) -> DestroyedUses {
        let tables = self.tables();
        let mut out = DestroyedUses::default();
        // The list's pins keep each entry in its slot, so a buffer that is gone altogether cannot be;
        // it would be refused with the placed ones.
        for &h in &list.buffer_uses {
            if tables.buffers.get(h).is_none() {
                match tables.buffers.retired(h).map(|e| &e.memory) {
                    Some(Binding::Owned(_)) => out.any = true,
                    _ => out.placed = Some(Buffer::from_raw(h).into()),
                }
            }
        }
        for &h in &list.texture_uses {
            if tables.textures.get(h).is_none() {
                match tables.textures.retired(h).map(|e| &e.memory) {
                    Some(Binding::Owned(_)) => out.any = true,
                    // Its slot is under a newer handle once the image is acquired again.
                    Some(Binding::Presented) | None => out.presented = Some(Texture::from_raw(h)),
                    _ => out.placed = Some(Texture::from_raw(h).into()),
                }
            }
        }
        out
    }

    /// Frees what was destroyed before `completed` finished. Returns how many.
    pub(crate) fn collect_resources(&self, completed: u64) -> usize {
        // Only this function takes `ready`, and it takes it before `retired`.
        let mut ready = self
            .shared
            .resources
            .ready
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        ready.clear();
        {
            let mut retired = self
                .shared
                .resources
                .retired
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let tables = self.shared.resources.read();
            // Set once a pinned resource is passed over: a heap destroyed after it may hold it.
            let mut pinned = false;
            retired.retain(|(serial, item)| {
                let held = match *item {
                    Retired::Buffer(h) => tables.buffers.retired(h).is_some_and(|e| !e.pin.last()),
                    Retired::Texture(h) => {
                        tables.textures.retired(h).is_some_and(|e| !e.pin.last())
                    }
                    Retired::Heap(_) => pinned,
                };
                pinned |= held;
                if *serial <= completed && !held {
                    ready.push(*item);
                    false
                } else {
                    true
                }
            });
        }
        if ready.is_empty() {
            return 0;
        }
        let raw = &self.shared.raw;
        let mut tables = self.shared.resources.write();
        for item in ready.iter() {
            match *item {
                Retired::Buffer(h) => {
                    if let Some(entry) = tables.buffers.free(h) {
                        // SAFETY: the buffer was destroyed by the caller at serial <=
                        // `completed`, so every submit that could use it has finished, and its
                        // handle no longer resolves, so nothing records it again.
                        unsafe { entry.destroy_raw(raw) };
                        if let Binding::Owned(alloc) = entry.memory {
                            // SAFETY: its only resource was just destroyed, after its last use
                            // completed.
                            unsafe { self.shared.memory.free(raw, alloc) };
                        }
                    }
                }
                Retired::Texture(h) => {
                    if let Some(entry) = tables.textures.free(h) {
                        // SAFETY: as for a buffer (VUID-vkDestroyImageView-imageView-01026,
                        // VUID-vkDestroyImage-image-01000). A bind group may still name a view, but
                        // no list can bind that group again (`CommandEncoder::keep_group`).
                        unsafe {
                            entry.destroy_views(raw);
                            raw.destroy_image(entry.raw, None);
                        }
                        if let Binding::Owned(alloc) = entry.memory {
                            // SAFETY: as for a buffer.
                            unsafe { self.shared.memory.free(raw, alloc) };
                        }
                    }
                }
                Retired::Heap(h) => {
                    if let Some(heap) = tables.heaps.free(h) {
                        // SAFETY: every resource placed in the heap was destroyed before it (a
                        // heap with placed resources is not retired), at serials no later than
                        // this one, and all have completed.
                        unsafe {
                            self.shared.memory.free_dedicated(
                                raw,
                                heap.memory,
                                heap.type_index,
                                heap.size,
                            )
                        };
                    }
                }
            }
        }
        ready.len()
    }

    /// A buffer's bytes read straight from its mapped memory, for the copy tests on adapters
    /// whose device-local memory is host-visible (lavapipe); `None` when it is not mapped.
    #[cfg(test)]
    pub(crate) fn read_mapped(&self, buffer: Buffer, offset: u64, len: usize) -> Option<Vec<u8>> {
        let tables = self.tables();
        let entry = tables.buffers.get(buffer.raw())?;
        let Binding::Owned(alloc) = &entry.memory else {
            return None;
        };
        let base = alloc.mapped?;
        if !self.shared.memory.host_coherent(alloc.type_index) || offset + len as u64 > alloc.size {
            return None;
        }
        // SAFETY: the range lies inside the buffer's mapped, coherent memory; the tests call this
        // only after `wait_idle`, so the GPU writes none of it meanwhile.
        Some(
            unsafe { std::slice::from_raw_parts(base.as_ptr().add(offset as usize), len) }.to_vec(),
        )
    }

    /// Pretends the submit at `serial` uses the buffer, for the in-flight write test.
    #[cfg(test)]
    pub(crate) fn mark_in_flight(&self, buffer: Buffer, serial: u64) {
        self.note_buffer_uses(&[buffer.raw()], serial);
    }

    /// The block and offset of a buffer's memory, for the reuse tests.
    #[cfg(test)]
    pub(crate) fn buffer_memory(&self, buffer: Buffer) -> Option<(Option<u64>, u64)> {
        match &self.tables().buffers.get(buffer.raw())?.memory {
            Binding::Owned(alloc) => Some((alloc.block(), alloc.offset)),
            Binding::Placed | Binding::Presented => None,
        }
    }
}

/// The aspects a whole-image barrier on `format` names.
pub(crate) fn aspects(format: Format) -> vk::ImageAspectFlags {
    if format.has_stencil() {
        vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
    } else if format.is_depth() {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    }
}

#[cfg(test)]
mod tests {
    use euc_rhi::{DeviceDesc, InstanceDesc, QueueKind};

    use super::*;
    use crate::Instance;

    fn device() -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .ok()?;
        let best = instance.best_adapter()?;
        instance.create_device(best, &DeviceDesc::for_test()).ok()
    }

    fn storage(device: &Device, size: u64) -> Buffer {
        device
            .create_buffer(&BufferDesc::new("unit", size, BufferUsage::STORAGE))
            .unwrap()
    }

    /// A copy into a placed resource still waits when it is destroyed, so its heap must not be
    /// freed first by a destroy of the heap that runs between the two steps of the resource's.
    #[test]
    fn a_heap_outlives_a_placed_resource_that_is_halfway_destroyed() {
        for texture in [false, true] {
            let Some(device) = device() else { return };
            let heap = device.create_transient_heap(1 << 20).unwrap();
            let resource: Placed = if texture {
                let desc = TextureDesc::d2(
                    "unit",
                    4,
                    4,
                    Format::Rgba8Unorm,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                );
                device.place_texture(heap, 0, &desc).unwrap().into()
            } else {
                let desc = BufferDesc::new("unit", 256, BufferUsage::STORAGE);
                let buffer = device.place_buffer(heap, 0, &desc).unwrap();
                device.write_buffer(buffer, 0, &[1; 256]).unwrap();
                buffer.into()
            };
            let live = || match resource {
                Placed::Buffer(b) => device.buffer_desc(b).is_some(),
                Placed::Texture(t) => device.texture_desc(t).is_some(),
            };
            std::thread::scope(|scope| {
                // The resource's destroy stops at the submit lock.
                let submits = device.shared.timeline.lock_submitted();
                scope.spawn(|| match resource {
                    Placed::Buffer(b) => device.destroy_buffer(b),
                    Placed::Texture(t) => device.destroy_texture(t),
                });
                while live() {
                    std::thread::yield_now();
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                let heaps = scope.spawn(|| device.destroy_transient_heap(heap));
                // Refused, it returns without the lock; let through, it waits for the lock.
                for _ in 0..200 {
                    if heaps.is_finished() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                drop(submits);
            });
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert_eq!(errors[0].kind, ValidationKind::Aliasing);
            assert!(device.transient_heap_size(heap).is_some(), "kept");
            device.destroy_transient_heap(heap);
            device.poll();
            device.submit_with("unit", |_| {});
            device.wait_idle().unwrap();
            assert_eq!(device.memory_report().pending_destroy, 0);
            assert!(device.take_validation_errors().is_empty());
        }
    }

    #[test]
    fn destroyed_memory_is_reused_only_after_its_serial_completes() {
        let Some(device) = device() else { return };
        let first = storage(&device, 4096);
        let (block, offset) = device.buffer_memory(first).unwrap();
        // A submit is in flight (or just finished) when the buffer is destroyed: its memory is
        // tagged with that serial and stays out of the allocator until a collect sees the
        // serial complete.
        let serial = device.submit_with("unit", |_| {});
        device.destroy_buffer(first);
        let pending = storage(&device, 4096);
        assert_ne!(
            device.buffer_memory(pending).unwrap(),
            (block, offset),
            "the range is not handed out before its serial is known complete"
        );
        assert_eq!(device.memory_report().pending_destroy, 1);
        device.wait_idle().unwrap();
        assert!(device.completed_serial() >= serial);
        assert_eq!(device.memory_report().pending_destroy, 0);
        let reused = storage(&device, 4096);
        assert_eq!(
            device.buffer_memory(reused).unwrap(),
            (block, offset),
            "once the serial completed, the freed range is the first fit again"
        );
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn a_collect_frees_only_serials_that_completed() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 256);
        device.destroy_buffer(buffer);
        // Tagged with the serial current at the destroy; a collect at an older serial keeps it.
        device.shared.resources.retired.lock().unwrap()[0].0 = 1_000;
        assert_eq!(device.collect_resources(999), 0);
        assert_eq!(device.memory_report().pending_destroy, 1);
        assert_eq!(device.collect_resources(1_000), 1);
        assert_eq!(device.memory_report().pending_destroy, 0);
        let _ = device.queue(QueueKind::Graphics);
    }
}
