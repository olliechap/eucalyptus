//! Samplers, bind group layouts and bind groups on Vulkan (RHI-12a), with `euc_rhi`'s checks and
//! those `wgpu` makes: a bad group is an error, never a descriptor the driver should not see.
//!
//! - **Samplers and layouts** are shared by description and live as long as the device. The
//!   descriptions a sampler can have are fewer than the samplers Vulkan promises
//!   ([`Bindings::sampler`]).
//! - **Groups** are descriptor sets, written once when they are made. A group a caller keeps comes
//!   from pools that take single sets back ([`Bindings`]); one for a single pass from pools the
//!   command list owns ([`ListSets`]), which are reset whole with its command pool.
//! - **Lifetimes.** A group owns none of what it names. The list that binds it keeps each resource
//!   (`CommandEncoder::keep_group`), and a group with a destroyed one is never bound. The set goes
//!   back to its pool once no list holds the group and the last submit that did has completed.

use std::sync::atomic::{fence, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use ash::vk;
use euc_rhi::{
    AccessScope, AddressMode, BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, Buffer, BufferUsage, CompareFunction,
    DeviceCaps, FilterMode, Format, RawHandle, RhiError, SampleKind, Sampler, SamplerDesc,
    SamplerKind, ShaderStages, StorageAccess, Texture, TextureAspect, TextureUsage,
    TextureViewDesc, ValidationKind, ViewDimension,
};

use crate::barriers::{layout as image_layout, used_in, Area, ImageStates};
use crate::device::Device;
use crate::pool::Pool;
use crate::resources::{BoundTexture, Pin};
use crate::shader::storage_format;
use crate::views::{self, refused};

/// Groups a pass may bind, as `wgpu`'s devices allow.
pub(crate) const MAX_GROUPS: usize = 8;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The Vulkan shader stages of `stages`.
pub(crate) fn stage_flags(stages: ShaderStages) -> vk::ShaderStageFlags {
    [
        (ShaderStages::VERTEX, vk::ShaderStageFlags::VERTEX),
        (ShaderStages::FRAGMENT, vk::ShaderStageFlags::FRAGMENT),
        (ShaderStages::COMPUTE, vk::ShaderStageFlags::COMPUTE),
    ]
    .into_iter()
    .filter(|(ours, _)| stages.contains(*ours))
    .fold(vk::ShaderStageFlags::empty(), |all, (_, flag)| all | flag)
}

// ---------- Counting descriptors ----------

/// The descriptor types the engine binds, as [`Counts`] orders them.
pub(crate) const TYPES: [vk::DescriptorType; 5] = [
    vk::DescriptorType::UNIFORM_BUFFER,
    vk::DescriptorType::STORAGE_BUFFER,
    vk::DescriptorType::SAMPLED_IMAGE,
    vk::DescriptorType::STORAGE_IMAGE,
    vk::DescriptorType::SAMPLER,
];

/// Descriptors by type.
pub(crate) type Counts = [u32; TYPES.len()];

/// A binding's place in [`TYPES`].
pub(crate) fn type_index(ty: BindingType) -> usize {
    match ty {
        BindingType::UniformBuffer => 0,
        BindingType::StorageBuffer { .. } => 1,
        BindingType::SampledTexture { .. } => 2,
        BindingType::StorageTexture { .. } => 3,
        BindingType::Sampler(_) => 4,
    }
}

// ---------- Layouts ----------

/// A bind group layout and its Vulkan object, alive as long as the device.
pub(crate) struct Layout {
    pub desc: BindGroupLayoutDesc,
    pub raw: vk::DescriptorSetLayout,
    pub counts: Counts,
    /// Its arrays are held to the limits for update-after-bind descriptors, not the plain ones.
    pub update_after_bind: bool,
}

impl Layout {
    /// Descriptors of the type at `at` in [`TYPES`].
    pub(crate) fn total(&self, at: usize) -> u32 {
        self.counts[at]
    }

    /// As [`Self::total`], of those `stage` sees.
    pub(crate) fn count(&self, stage: ShaderStages, at: usize) -> u32 {
        self.desc
            .entries
            .iter()
            .filter(|e| type_index(e.ty) == at && e.visibility.contains(stage))
            .fold(0, |all, e| all.saturating_add(e.count.unwrap_or(1)))
    }
}

/// One past the largest binding number, as `wgpu` has it by default. A driver may keep a table with
/// a place for every number up to the largest.
const MAX_BINDINGS: u32 = 1000;

/// What is wrong with a layout, before Vulkan is asked. `bindless` is the longest array.
fn layout_problem(desc: &BindGroupLayoutDesc, bindless: u32) -> Option<String> {
    let label = &desc.label;
    for (at, entry) in desc.entries.iter().enumerate() {
        let binding = entry.binding;
        if desc.entries[..at].iter().any(|e| e.binding == binding) {
            return Some(format!("layout {label} has binding {binding} twice"));
        }
        if binding >= MAX_BINDINGS {
            return Some(format!(
                "layout {label}: binding {binding}; a layout's bindings are below {MAX_BINDINGS}"
            ));
        }
        let sampled = matches!(entry.ty, BindingType::SampledTexture { .. });
        if entry.count == Some(0) || (entry.count.is_some() && !sampled) {
            return Some(format!(
                "layout {label}: binding {binding} is an array of {:?} of {:?}; only sampled textures make one",
                entry.count, entry.ty
            ));
        }
        if entry.count.is_some_and(|count| count > bindless) {
            return Some(format!(
                "layout {label}: binding {binding} is an array of {:?}; this adapter allows {bindless}",
                entry.count
            ));
        }
        match entry.ty {
            BindingType::StorageTexture {
                format, dimension, ..
            } => {
                if storage_format(format).is_none() {
                    return Some(format!("layout {label}: no shader stores to {format:?}"));
                }
                if matches!(dimension, ViewDimension::Cube | ViewDimension::CubeArray) {
                    return Some(format!("layout {label}: a storage texture is no cube"));
                }
            }
            BindingType::SampledTexture {
                dimension,
                multisampled: true,
                sample,
            } => {
                let filtered = sample == SampleKind::Float { filterable: true };
                if dimension != ViewDimension::D2 || filtered {
                    return Some(format!(
                        "layout {label}: a multisampled texture is 2D and not filtered"
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

// ---------- Descriptor pools ----------

/// Sets in a pool of either kind.
const POOL_SETS: u32 = 128;

/// Descriptors of each type in a pool, unless a larger group needs more.
const POOL_COUNTS: Counts = [256, 512, 1024, 128, 256];

/// A descriptor pool, and the room left in it. Vulkan lets a driver give out more than a pool was
/// made for, and lavapipe does; counting here grows every driver's pools alike.
struct SetPool {
    raw: vk::DescriptorPool,
    id: u64,
    holds: Counts,
    left: Counts,
    sets_left: u32,
}

impl SetPool {
    /// A pool with room for at least one set of `counts`.
    fn new(
        raw: &ash::Device,
        counts: &Counts,
        flags: vk::DescriptorPoolCreateFlags,
        id: u64,
    ) -> Result<Self, RhiError> {
        let holds: Counts = std::array::from_fn(|i| counts[i].max(POOL_COUNTS[i]));
        let sizes: Vec<vk::DescriptorPoolSize> = TYPES
            .iter()
            .zip(holds)
            .map(|(ty, count)| {
                vk::DescriptorPoolSize::default()
                    .ty(*ty)
                    .descriptor_count(count)
            })
            .collect();
        let info = vk::DescriptorPoolCreateInfo::default()
            .flags(flags | vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(POOL_SETS)
            .pool_sizes(&sizes);
        // SAFETY: `max_sets` and every count are above 0 (VUID-VkDescriptorPoolCreateInfo-
        // descriptorPoolOverallocation-09227, VUID-VkDescriptorPoolSize-descriptorCount-00302), and
        // the update-after-bind flag needs no feature: a pool with it also serves layouts without.
        let pool = unsafe { raw.create_descriptor_pool(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateDescriptorPool: {err}")))?;
        Ok(Self {
            raw: pool,
            id,
            holds,
            left: holds,
            sets_left: POOL_SETS,
        })
    }

    /// Takes a set of `layout`; `None` when the pool has no room.
    ///
    /// # Safety
    /// `raw` made the pool, and no other thread uses it during the call.
    unsafe fn take(
        &mut self,
        raw: &ash::Device,
        layout: &Layout,
    ) -> Result<Option<vk::DescriptorSet>, RhiError> {
        let fits = self.left.iter().zip(layout.counts).all(|(l, n)| *l >= n);
        if self.sets_left == 0 || !fits {
            return Ok(None);
        }
        let layouts = [layout.raw];
        let info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.raw)
            .set_layouts(&layouts);
        // SAFETY: the caller's contract; the layout lives as long as the device, and the pool has the
        // update-after-bind flag a layout may need
        // (VUID-VkDescriptorSetAllocateInfo-pSetLayouts-03044).
        match unsafe { raw.allocate_descriptor_sets(&info) } {
            Ok(sets) => {
                self.sets_left -= 1;
                for (left, n) in self.left.iter_mut().zip(layout.counts) {
                    *left -= n;
                }
                Ok(sets.first().copied())
            }
            // Fragmented, or a driver whose sets take more than their descriptors.
            Err(vk::Result::ERROR_OUT_OF_POOL_MEMORY | vk::Result::ERROR_FRAGMENTED_POOL) => {
                Ok(None)
            }
            Err(err) => Err(RhiError::Device(format!("vkAllocateDescriptorSets: {err}"))),
        }
    }
}

fn no_room() -> RhiError {
    RhiError::Device("a new descriptor pool has no room".into())
}

/// The descriptor pools of one command list's own groups: each is reset whole when the list's
/// command pool is (`command.rs`), when nothing can use its sets any more.
#[derive(Default)]
pub(crate) struct ListSets {
    pools: Vec<SetPool>,
    /// The first pool that may have room; those before it are full.
    at: usize,
}

impl ListSets {
    fn take(&mut self, raw: &ash::Device, layout: &Layout) -> Result<vk::DescriptorSet, RhiError> {
        loop {
            let fresh = self.at == self.pools.len();
            if fresh {
                let flags = vk::DescriptorPoolCreateFlags::empty();
                self.pools
                    .push(SetPool::new(raw, &layout.counts, flags, 0)?);
            }
            // SAFETY: the list that owns the pools is recorded by one thread.
            if let Some(set) = unsafe { self.pools[self.at].take(raw, layout) }? {
                return Ok(set);
            }
            if fresh {
                return Err(no_room());
            }
            self.at += 1;
        }
    }

    /// # Safety
    /// Nothing pending uses a set of these pools, and none is bound again.
    pub(crate) unsafe fn reset(&mut self, raw: &ash::Device) {
        for pool in self.pools.iter_mut().take(self.at + 1) {
            // SAFETY: the caller's contract (VUID-vkResetDescriptorPool-descriptorPool-00313).
            // The call cannot fail.
            let _ = unsafe {
                raw.reset_descriptor_pool(pool.raw, vk::DescriptorPoolResetFlags::empty())
            };
            pool.left = pool.holds;
            pool.sets_left = POOL_SETS;
        }
        self.at = 0;
    }

    /// # Safety
    /// As [`Self::reset`].
    pub(crate) unsafe fn destroy(&mut self, raw: &ash::Device) {
        for pool in self.pools.drain(..) {
            // SAFETY: the caller's contract (VUID-vkDestroyDescriptorPool-descriptorPool-00303).
            unsafe { raw.destroy_descriptor_pool(pool.raw, None) };
        }
        self.at = 0;
    }
}

/// The pools of the groups callers keep, which are destroyed one by one.
#[derive(Default)]
struct SetPools {
    pools: Vec<SetPool>,
    next_id: u64,
}

impl SetPools {
    fn take(
        &mut self,
        raw: &ash::Device,
        layout: &Layout,
    ) -> Result<(vk::DescriptorSet, u64), RhiError> {
        for pool in self.pools.iter_mut().rev() {
            // SAFETY: the pools are behind the lock this was called under.
            if let Some(set) = unsafe { pool.take(raw, layout) }? {
                return Ok((set, pool.id));
            }
        }
        self.next_id += 1;
        let flags = vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET;
        let mut pool = SetPool::new(raw, &layout.counts, flags, self.next_id)?;
        // SAFETY: as above.
        let set = unsafe { pool.take(raw, layout) };
        let id = pool.id;
        self.pools.push(pool);
        Ok((set?.ok_or_else(no_room)?, id))
    }

    /// Gives a set back, and destroys its pool once empty, unless it is the only one.
    ///
    /// # Safety
    /// Nothing pending uses the set, and it is never bound again.
    unsafe fn give_back(&mut self, raw: &ash::Device, id: u64, set: vk::DescriptorSet, n: &Counts) {
        let Some(at) = self.pools.iter().position(|pool| pool.id == id) else {
            return;
        };
        let pool = &mut self.pools[at];
        // SAFETY: the caller's contract (VUID-vkFreeDescriptorSets-pDescriptorSets-00309); the set
        // came from this pool, which was made to free single sets (-descriptorPool-00312). The call
        // cannot fail.
        let _ = unsafe { raw.free_descriptor_sets(pool.raw, &[set]) };
        pool.sets_left += 1;
        for (left, n) in pool.left.iter_mut().zip(n) {
            *left += n;
        }
        if pool.sets_left == POOL_SETS && self.pools.len() > 1 {
            let pool = self.pools.swap_remove(at);
            // SAFETY: every set of the pool was given back, so nothing uses one.
            unsafe { raw.destroy_descriptor_pool(pool.raw, None) };
        }
    }
}

// ---------- Groups ----------

/// A buffer range a group binds.
#[derive(Clone, Debug)]
pub(crate) struct BoundRange {
    pub binding: u32,
    pub buffer: Buffer,
    pub raw: vk::Buffer,
    pub offset: u64,
    pub size: u64,
    pub access: AccessScope,
}

/// Part of a texture a group binds.
#[derive(Clone, Debug)]
pub(crate) struct BoundArea {
    pub texture: Texture,
    pub states: Arc<ImageStates>,
    pub area: Area,
    pub access: AccessScope,
}

/// A descriptor set, and what it names.
pub(crate) struct Group {
    pub label: String,
    pub layout: BindGroupLayout,
    pub set: vk::DescriptorSet,
    pub buffers: Vec<BoundRange>,
    pub textures: Vec<BoundArea>,
    /// Bindings of depth textures in a format the adapter does not filter, and of samplers that
    /// filter: no shader may read the one through the other (S9).
    pub unfiltered_depth: Vec<u32>,
    pub linear_samplers: Vec<u32>,
    /// The pool to give the set back to, and what it took; `None` for a list's own group.
    home: Option<(u64, Counts)>,
    /// The newest submit whose lists bound it.
    last_use: AtomicU64,
}

impl Group {
    /// A list that bound it was submitted as `serial`. The list still holds the group then.
    pub(crate) fn used_at(&self, serial: u64) {
        self.last_use.fetch_max(serial, Ordering::AcqRel);
    }
}

/// The device's samplers, layouts and groups.
#[derive(Default)]
pub(crate) struct Bindings {
    /// Every sampler made, by its description less the label.
    samplers: Mutex<Vec<(SamplerDesc, vk::Sampler)>>,
    /// The samplers callers hold.
    named: RwLock<Pool<(SamplerDesc, vk::Sampler)>>,
    layouts: RwLock<Vec<Arc<Layout>>>,
    groups: RwLock<Pool<Arc<Group>>>,
    pools: Mutex<SetPools>,
    /// Destroyed groups, with the newest submit at the time.
    retired: Mutex<Vec<(u64, Arc<Group>)>>,
}

/// Whether nothing but the retired list holds a destroyed group. No new holder can come, as its
/// handle no longer resolves.
fn last(group: &Arc<Group>) -> bool {
    let last = Arc::strong_count(group) == 1;
    // Pairs with the release in the other holders' drops, so `last_use` is what they left.
    fence(Ordering::Acquire);
    last
}

impl Bindings {
    fn named(&self) -> std::sync::RwLockReadGuard<'_, Pool<(SamplerDesc, vk::Sampler)>> {
        self.named.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// The layout a handle names.
    pub(crate) fn layout(&self, handle: BindGroupLayout) -> Option<Arc<Layout>> {
        let RawHandle { index, generation } = handle.raw();
        let layouts = self.layouts.read().unwrap_or_else(PoisonError::into_inner);
        (generation == 1)
            .then(|| layouts.get(index as usize).cloned())
            .flatten()
    }

    pub(crate) fn group(&self, handle: BindGroup) -> Option<Arc<Group>> {
        self.groups
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(handle.raw())
            .cloned()
    }

    pub(crate) fn samplers_alive(&self) -> usize {
        self.named().live()
    }

    pub(crate) fn layouts_alive(&self) -> usize {
        self.layouts
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    pub(crate) fn groups_alive(&self) -> usize {
        self.groups
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .live()
    }

    /// Destroyed groups whose sets are not back in their pools yet.
    pub(crate) fn pending(&self) -> usize {
        lock(&self.retired).len()
    }

    /// Gives back the sets of destroyed groups nothing uses any more. Not on a lost device: the
    /// batch that lost it may still use them, and never completes a serial.
    pub(crate) fn collect(&self, raw: &ash::Device, completed: u64) {
        let done: Vec<Arc<Group>> = {
            let mut retired = lock(&self.retired);
            let mut done = Vec::new();
            retired.retain(|(serial, group)| {
                let free = *serial <= completed
                    && last(group)
                    && group.last_use.load(Ordering::Acquire) <= completed;
                if free {
                    done.push(Arc::clone(group));
                }
                !free
            });
            done
        };
        if done.is_empty() {
            return;
        }
        let mut pools = lock(&self.pools);
        for group in done {
            if let Some((id, counts)) = group.home {
                // SAFETY: the handle no longer resolves and no list holds the group, so nothing
                // binds it again; every submit that did, up to `last_use`, has completed.
                unsafe { pools.give_back(raw, id, group.set, &counts) };
            }
        }
    }

    /// # Safety
    /// The device is idle or lost, and nothing records or submits any more.
    pub(crate) unsafe fn destroy_all(&self, raw: &ash::Device) {
        lock(&self.retired).clear();
        for pool in lock(&self.pools).pools.drain(..) {
            // SAFETY: the caller's contract (VUID-vkDestroyDescriptorPool-descriptorPool-00303).
            unsafe { raw.destroy_descriptor_pool(pool.raw, None) };
        }
        for (_, sampler) in lock(&self.samplers).drain(..) {
            // SAFETY: as above (VUID-vkDestroySampler-sampler-01082).
            unsafe { raw.destroy_sampler(sampler, None) };
        }
        let mut layouts = self.layouts.write().unwrap_or_else(PoisonError::into_inner);
        for layout in layouts.drain(..) {
            // SAFETY: no group or pipeline is made with it any more, and a layout may go before
            // the pipelines and sets that were.
            unsafe { raw.destroy_descriptor_set_layout(layout.raw, None) };
        }
    }

    /// The sampler of `desc`, shared by every description that differs only in its label. There
    /// are at most 8 filters, 3 addresses, 16 anisotropies and 9 comparisons, so fewer than the
    /// 4000 samplers every adapter allows, and none is ever destroyed before the device.
    fn sampler(
        &self,
        raw: &ash::Device,
        desc: &SamplerDesc,
        anisotropy: f32,
    ) -> Result<vk::Sampler, RhiError> {
        let key = SamplerDesc {
            label: String::new(),
            anisotropy: desc.anisotropy.clamp(1, 16),
            ..desc.clone()
        };
        let mut samplers = lock(&self.samplers);
        if let Some((_, sampler)) = samplers.iter().find(|(k, _)| *k == key) {
            return Ok(*sampler);
        }
        let filter = |mode| match mode {
            FilterMode::Nearest => vk::Filter::NEAREST,
            FilterMode::Linear => vk::Filter::LINEAR,
        };
        let address = match key.address {
            AddressMode::ClampToEdge => vk::SamplerAddressMode::CLAMP_TO_EDGE,
            AddressMode::Repeat => vk::SamplerAddressMode::REPEAT,
            AddressMode::MirrorRepeat => vk::SamplerAddressMode::MIRRORED_REPEAT,
        };
        let mut info = vk::SamplerCreateInfo::default()
            .mag_filter(filter(key.mag_filter))
            .min_filter(filter(key.min_filter))
            .mipmap_mode(match key.mip_filter {
                FilterMode::Nearest => vk::SamplerMipmapMode::NEAREST,
                FilterMode::Linear => vk::SamplerMipmapMode::LINEAR,
            })
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .min_lod(0.0)
            .max_lod(32.0);
        if anisotropy > 1.0 {
            info = info.anisotropy_enable(true).max_anisotropy(anisotropy);
        }
        if let Some(compare) = key.compare {
            info = info.compare_enable(true).compare_op(compare_op(compare));
        }
        // SAFETY: anisotropy is on only with its feature, at most the adapter's limit
        // (VUID-VkSamplerCreateInfo-anisotropyEnable-01070, -01071); the lods are in order
        // (-maxLod-01973); fewer samplers than `maxSamplerAllocationCount` exist (above).
        let sampler = unsafe { raw.create_sampler(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateSampler: {err}")))?;
        samplers.push((key, sampler));
        Ok(sampler)
    }
}

/// The Vulkan comparison of `compare`.
pub(crate) fn compare_op(compare: CompareFunction) -> vk::CompareOp {
    match compare {
        CompareFunction::Never => vk::CompareOp::NEVER,
        CompareFunction::Less => vk::CompareOp::LESS,
        CompareFunction::Equal => vk::CompareOp::EQUAL,
        CompareFunction::LessEqual => vk::CompareOp::LESS_OR_EQUAL,
        CompareFunction::Greater => vk::CompareOp::GREATER,
        CompareFunction::NotEqual => vk::CompareOp::NOT_EQUAL,
        CompareFunction::GreaterEqual => vk::CompareOp::GREATER_OR_EQUAL,
        CompareFunction::Always => vk::CompareOp::ALWAYS,
    }
}

/// Descriptors to write, with pins that keep what they name until they are written.
struct Resolved {
    layout: Arc<Layout>,
    buffers: Vec<BoundRange>,
    textures: Vec<BoundArea>,
    unfiltered_depth: Vec<u32>,
    linear_samplers: Vec<u32>,
    /// Images and samplers by binding and place in [`TYPES`].
    images: Vec<(u32, usize, Vec<vk::DescriptorImageInfo>)>,
    _pins: Vec<Pin>,
}

/// Whether a texture of `format` can be bound as `sample`: `None`, or why not.
fn sample_problem(
    caps: &DeviceCaps,
    format: Format,
    aspect: TextureAspect,
    sample: SampleKind,
) -> Option<String> {
    let integer = matches!(
        format,
        Format::R16Uint | Format::R32Uint | Format::Rg32Uint | Format::Rgba32Uint
    );
    let wide = matches!(
        format,
        Format::R32Float | Format::Rg32Float | Format::Rgba32Float
    );
    let fits = if aspect == TextureAspect::StencilOnly {
        sample == SampleKind::Uint
    } else if format.is_depth() {
        matches!(
            sample,
            SampleKind::Depth | SampleKind::Float { filterable: false }
        )
    } else if integer {
        sample == SampleKind::Uint
    } else {
        match sample {
            SampleKind::Float { filterable } => !filterable || !wide || caps.float32_filterable,
            _ => false,
        }
    };
    (!fits).then(|| format!("{format:?} does not read as {sample:?}"))
}

/// A texture binding's place in the shader, checked against the texture behind it.
fn check_texture(
    caps: &DeviceCaps,
    bound: &BoundTexture,
    ty: BindingType,
) -> Result<AccessScope, String> {
    let key = &bound.view.key;
    let (dimension, access, usage) = match ty {
        BindingType::SampledTexture {
            sample,
            dimension,
            multisampled,
        } => {
            if !key.one_aspect() {
                return Err("a shader reads depth or stencil, not both".into());
            }
            if let Some(problem) = sample_problem(caps, key.format, key.aspect, sample) {
                return Err(problem);
            }
            if multisampled != (bound.samples > 1) {
                return Err(format!("it has {} samples", bound.samples));
            }
            (dimension, AccessScope::SHADER_READ, TextureUsage::SAMPLED)
        }
        BindingType::StorageTexture {
            format,
            access,
            dimension,
        } => {
            if format != key.format {
                return Err(format!("{:?} is not the layout's {format:?}", key.format));
            }
            if key.mips != 1 {
                return Err(format!("a storage binding has one mip, not {}", key.mips));
            }
            let access = match access {
                StorageAccess::ReadOnly => AccessScope::SHADER_READ,
                StorageAccess::WriteOnly | StorageAccess::ReadWrite => AccessScope::SHADER_WRITE,
            };
            (dimension, access, TextureUsage::STORAGE)
        }
        _ => return Err(format!("the layout has {ty:?} there")),
    };
    if dimension != key.dimension {
        return Err(format!(
            "{:?} is not the layout's {dimension:?}",
            key.dimension
        ));
    }
    if !bound.usage.contains(usage) {
        return Err(format!("its usage {:?} lacks {usage:?}", bound.usage));
    }
    Ok(access)
}

fn filters(desc: &SamplerDesc) -> bool {
    [desc.mag_filter, desc.min_filter, desc.mip_filter].contains(&FilterMode::Linear)
}

fn sampler_problem(desc: &SamplerDesc, kind: SamplerKind) -> Option<&'static str> {
    match kind {
        SamplerKind::Comparison => desc.compare.is_none().then_some("it compares nothing"),
        _ if desc.compare.is_some() => Some("it is a comparison sampler"),
        SamplerKind::NonFiltering => filters(desc).then_some("it filters"),
        SamplerKind::Filtering => None,
    }
}

impl Device {
    // ---------- Samplers ----------

    pub fn create_sampler(&self, desc: &SamplerDesc) -> Result<Sampler, RhiError> {
        self.alive()?;
        let shared = &self.shared;
        let mut anisotropy = f32::from(desc.anisotropy.clamp(1, 16));
        if anisotropy > 1.0 {
            let filters = [desc.mag_filter, desc.min_filter, desc.mip_filter];
            if filters.contains(&FilterMode::Nearest) {
                return Err(refused(format!(
                    "sampler {}: anisotropy {} needs linear filters",
                    desc.label, desc.anisotropy
                )));
            }
            anisotropy = if shared.supported.anisotropy {
                anisotropy.min(shared.limits.max_sampler_anisotropy)
            } else {
                1.0
            };
        }
        let raw = shared.bindings.sampler(&shared.raw, desc, anisotropy)?;
        let handle = shared
            .bindings
            .named
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((desc.clone(), raw));
        Ok(Sampler::from_raw(handle))
    }

    /// Forgets the sampler; bind groups made with it keep working. A stale or already destroyed
    /// handle logs one `InvalidHandle`.
    pub fn destroy_sampler(&self, sampler: Sampler) {
        let mut named = self
            .shared
            .bindings
            .named
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let known = named.retire(sampler.raw());
        named.free(sampler.raw());
        drop(named);
        if !known {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_sampler on stale handle {sampler:?}"),
            );
        }
    }

    // ---------- Layouts ----------

    /// A layout. Identical descriptions return the same handle.
    pub fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc,
    ) -> Result<BindGroupLayout, RhiError> {
        let shared = &self.shared;
        let mut layouts = shared
            .bindings
            .layouts
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let named = |index: usize| {
            BindGroupLayout::from_raw(RawHandle {
                index: index as u32,
                generation: 1,
            })
        };
        if let Some(at) = layouts.iter().position(|l| l.desc.entries == desc.entries) {
            return Ok(named(at));
        }
        self.alive()?;
        let arrays = desc.entries.iter().any(|e| e.count.is_some());
        if arrays && !shared.caps.bindless {
            return Err(RhiError::Unsupported("binding arrays"));
        }
        if let Some(problem) = layout_problem(desc, shared.caps.max_bindless_resources) {
            return Err(refused(problem));
        }
        layouts.push(Arc::new(self.make_layout(desc, arrays)?));
        Ok(named(layouts.len() - 1))
    }

    fn make_layout(&self, desc: &BindGroupLayoutDesc, arrays: bool) -> Result<Layout, RhiError> {
        let shared = &self.shared;
        let update_after_bind = arrays && shared.supported.sampled_update_after_bind;
        let mut counts = Counts::default();
        let bindings: Vec<vk::DescriptorSetLayoutBinding> = desc
            .entries
            .iter()
            .map(|entry| {
                let count = entry.count.unwrap_or(1);
                let at = type_index(entry.ty);
                counts[at] = counts[at].saturating_add(count);
                vk::DescriptorSetLayoutBinding::default()
                    .binding(entry.binding)
                    .descriptor_type(TYPES[at])
                    .descriptor_count(count)
                    .stage_flags(stage_flags(entry.visibility))
            })
            .collect();
        let flags: Vec<vk::DescriptorBindingFlags> = desc
            .entries
            .iter()
            .map(|entry| match entry.count {
                Some(_) if update_after_bind => {
                    vk::DescriptorBindingFlags::PARTIALLY_BOUND
                        | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND
                }
                Some(_) => vk::DescriptorBindingFlags::PARTIALLY_BOUND,
                None => vk::DescriptorBindingFlags::empty(),
            })
            .collect();
        let mut flags =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let mut info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&bindings)
            .push_next(&mut flags);
        if update_after_bind {
            info = info.flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL);
        }
        let mut support = vk::DescriptorSetLayoutSupport::default();
        // SAFETY: each binding is named once (`layout_problem`; VUID-VkDescriptorSetLayoutCreateInfo-
        // binding-00279), there are as many flags as bindings, and the flags are on only with their
        // features: arrays need `bindless`, which has partially bound descriptors
        // (VUID-VkDescriptorSetLayoutBindingFlagsCreateInfo-descriptorBindingPartiallyBound-03013),
        // and update-after-bind its own (-descriptorBindingSampledImageUpdateAfterBind-03006), in a
        // layout with the pool flag (VUID-VkDescriptorSetLayoutCreateInfo-flags-03000).
        unsafe {
            shared
                .raw
                .get_descriptor_set_layout_support(&info, &mut support)
        };
        if support.supported == vk::FALSE {
            return Err(refused(format!(
                "layout {} has more descriptors than this adapter takes in a set",
                desc.label
            )));
        }
        // SAFETY: as above, and the adapter says it supports it.
        let raw = unsafe { shared.raw.create_descriptor_set_layout(&info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateDescriptorSetLayout: {err}")))?;
        Ok(Layout {
            desc: desc.clone(),
            raw,
            counts,
            update_after_bind,
        })
    }

    /// The description a layout was created from.
    pub fn bind_group_layout_desc(&self, layout: BindGroupLayout) -> Option<BindGroupLayoutDesc> {
        self.shared.bindings.layout(layout).map(|l| l.desc.clone())
    }

    // ---------- Groups ----------

    /// A group a caller keeps until [`Self::destroy_bind_group`].
    pub fn create_bind_group(&self, desc: &BindGroupDesc) -> Result<BindGroup, RhiError> {
        self.alive()?;
        let resolved = self.resolve_group(desc)?;
        let shared = &self.shared;
        let (set, pool) = lock(&shared.bindings.pools).take(&shared.raw, &resolved.layout)?;
        let home = Some((pool, resolved.layout.counts));
        let group = self.write_group(desc, resolved, set, home);
        let handle = shared
            .bindings
            .groups
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Arc::new(group));
        Ok(BindGroup::from_raw(handle))
    }

    /// Destroys the group once no list holds it and the GPU has finished with it. A stale or
    /// already destroyed handle logs one `InvalidHandle`.
    pub fn destroy_bind_group(&self, group: BindGroup) {
        let bindings = &self.shared.bindings;
        let taken = {
            let mut groups = bindings
                .groups
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            // A slot is freed at once: the group itself waits on the retired list.
            groups
                .retire(group.raw())
                .then(|| groups.free(group.raw()))
                .flatten()
        };
        match taken {
            Some(taken) => {
                let serial = self.submitted_serial();
                lock(&bindings.retired).push((serial, taken));
            }
            None => self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_bind_group on stale handle {group:?}"),
            ),
        }
    }

    /// A group for one pass of the list that owns `sets`.
    pub(crate) fn list_group(
        &self,
        desc: &BindGroupDesc,
        sets: &mut ListSets,
    ) -> Result<Group, RhiError> {
        let resolved = self.resolve_group(desc)?;
        let set = sets.take(&self.shared.raw, &resolved.layout)?;
        Ok(self.write_group(desc, resolved, set, None))
    }

    /// Checks `desc` against its layout and the resources it names.
    fn resolve_group(&self, desc: &BindGroupDesc) -> Result<Resolved, RhiError> {
        let shared = &self.shared;
        let label = &desc.label;
        let layout = shared
            .bindings
            .layout(desc.layout)
            .ok_or(RhiError::InvalidHandle(desc.layout.raw()))?;
        let mut out = Resolved {
            layout: Arc::clone(&layout),
            buffers: Vec::new(),
            textures: Vec::new(),
            unfiltered_depth: Vec::new(),
            linear_samplers: Vec::new(),
            images: Vec::new(),
            _pins: Vec::new(),
        };
        for (at, entry) in desc.entries.iter().enumerate() {
            let binding = entry.binding;
            let Some(slot) = layout.desc.entries.iter().find(|e| e.binding == binding) else {
                return Err(RhiError::Validation(euc_rhi::RhiValidationError::new(
                    ValidationKind::EncoderState,
                    format!("bind group {label} sets binding {binding} that its layout lacks"),
                )));
            };
            if desc.entries[..at].iter().any(|e| e.binding == binding) {
                return Err(refused(format!(
                    "bind group {label} sets binding {binding} twice"
                )));
            }
            let array = matches!(entry.resource, BindingResource::TextureArray(_));
            if array != slot.count.is_some() {
                return Err(refused(format!(
                    "bind group {label}: binding {binding} is an array in one of group and layout"
                )));
            }
            self.resolve_entry(label, slot, &entry.resource, &mut out)?;
        }
        if desc.entries.len() != layout.desc.entries.len() {
            return Err(refused(format!(
                "bind group {label} sets {} of its layout's {} bindings",
                desc.entries.len(),
                layout.desc.entries.len()
            )));
        }
        Ok(out)
    }

    fn resolve_entry(
        &self,
        label: &str,
        slot: &BindGroupLayoutEntry,
        resource: &BindingResource,
        out: &mut Resolved,
    ) -> Result<(), RhiError> {
        let shared = &self.shared;
        let binding = slot.binding;
        let bad = |what: &str, problem: &str| {
            refused(format!(
                "bind group {label}: binding {binding} takes {what}: {problem}"
            ))
        };
        // A whole texture, or one mip: storage bindings see one mip, depth-stencil textures bind
        // their depth.
        let texture = |texture: Texture, mip: Option<u32>| {
            let storage = matches!(slot.ty, BindingType::StorageTexture { .. });
            let bound = self.bound_texture(texture, |desc| {
                let view = TextureViewDesc {
                    dimension: Some(desc.default_view_dimension()),
                    aspect: if desc.format.is_depth() {
                        TextureAspect::DepthOnly
                    } else {
                        TextureAspect::All
                    },
                    base_mip: mip.unwrap_or(0),
                    mip_count: (storage || mip.is_some()).then_some(1),
                    ..TextureViewDesc::default()
                };
                views::resolve(desc, &view, shared.supported.cube_arrays)
            })?;
            Ok::<BoundTexture, RhiError>(bound)
        };
        let mut take = |bound: BoundTexture| {
            let access = check_texture(&shared.caps, &bound, slot.ty)
                .map_err(|problem| bad(&bound.label, &problem))?;
            let info = vk::DescriptorImageInfo::default()
                .image_view(bound.view.raw)
                .image_layout(image_layout(used_in(access), bound.usage));
            out.textures.push(BoundArea {
                texture: bound.texture,
                states: bound.states,
                area: bound.view.key.area(),
                access,
            });
            let key = &bound.view.key;
            if key.format.is_depth()
                && key.aspect != TextureAspect::StencilOnly
                && !shared.supported.filters_depth(key.format)
            {
                out.unfiltered_depth.push(binding);
            }
            out._pins.push(bound.pin);
            Ok::<_, RhiError>(info)
        };
        let images = match resource {
            BindingResource::Buffer {
                buffer,
                offset,
                size,
            } => {
                let bound = self.bound_buffer(*buffer)?;
                let limits = &shared.limits;
                let (usage, align, most, access) = match slot.ty {
                    BindingType::UniformBuffer => (
                        BufferUsage::UNIFORM,
                        limits.min_uniform_buffer_offset_alignment,
                        limits.max_uniform_buffer_range,
                        AccessScope::UNIFORM,
                    ),
                    BindingType::StorageBuffer { read_only } => (
                        BufferUsage::STORAGE,
                        limits.min_storage_buffer_offset_alignment,
                        limits.max_storage_buffer_range,
                        if read_only {
                            AccessScope::SHADER_READ
                        } else {
                            AccessScope::SHADER_WRITE
                        },
                    ),
                    ty => return Err(bad(&bound.label, &format!("the layout has {ty:?} there"))),
                };
                let size = size.unwrap_or(bound.size.saturating_sub(*offset));
                let end = offset.checked_add(size);
                let problem = if !bound.usage.contains(usage) {
                    Some(format!("its usage {:?} lacks {usage:?}", bound.usage))
                } else if size == 0 || end.is_none_or(|end| end > bound.size) {
                    Some(format!("{size} bytes at {offset} of {}", bound.size))
                } else if !offset.is_multiple_of(align.max(1)) {
                    Some(format!("offset {offset} is not a multiple of {align}"))
                } else if size > u64::from(most) {
                    Some(format!("{size} bytes; this adapter binds {most}"))
                } else if usage == BufferUsage::STORAGE && !size.is_multiple_of(4) {
                    Some(format!("{size} bytes is not a multiple of 4"))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    return Err(bad(&bound.label, &problem));
                }
                out.buffers.push(BoundRange {
                    binding,
                    buffer: *buffer,
                    raw: bound.raw,
                    offset: *offset,
                    size,
                    access,
                });
                out._pins.push(bound.pin);
                return Ok(());
            }
            BindingResource::Sampler(sampler) => {
                let (desc, raw) = shared
                    .bindings
                    .named()
                    .get(sampler.raw())
                    .cloned()
                    .ok_or(RhiError::InvalidHandle(sampler.raw()))?;
                let BindingType::Sampler(kind) = slot.ty else {
                    return Err(bad(
                        &desc.label,
                        &format!("the layout has {:?} there", slot.ty),
                    ));
                };
                if let Some(problem) = sampler_problem(&desc, kind) {
                    return Err(bad(&desc.label, problem));
                }
                if desc.compare.is_none() && filters(&desc) {
                    out.linear_samplers.push(binding);
                }
                vec![vk::DescriptorImageInfo::default().sampler(raw)]
            }
            BindingResource::Texture(t) => vec![take(texture(*t, None)?)?],
            BindingResource::TextureMip { texture: t, mip } => {
                vec![take(texture(*t, Some(*mip))?)?]
            }
            BindingResource::View(view) => vec![take(self.bound_view(*view)?)?],
            BindingResource::TextureArray(textures) => {
                let most = slot.count.unwrap_or(0);
                if textures.is_empty() || textures.len() > most as usize {
                    return Err(bad(
                        "a texture array",
                        &format!("{} textures for {most} slots", textures.len()),
                    ));
                }
                textures
                    .iter()
                    .map(|t| take(texture(*t, None)?))
                    .collect::<Result<_, _>>()?
            }
        };
        out.images.push((binding, type_index(slot.ty), images));
        Ok(())
    }

    /// Writes what `resolved` names into a set nothing uses yet.
    fn write_group(
        &self,
        desc: &BindGroupDesc,
        resolved: Resolved,
        set: vk::DescriptorSet,
        home: Option<(u64, Counts)>,
    ) -> Group {
        let ranges: Vec<[vk::DescriptorBufferInfo; 1]> = resolved
            .buffers
            .iter()
            .map(|b| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(b.raw)
                    .offset(b.offset)
                    .range(b.size)]
            })
            .collect();
        let write = |binding, ty: usize| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(TYPES[ty])
        };
        let mut writes = Vec::with_capacity(desc.entries.len());
        for (range, info) in resolved.buffers.iter().zip(&ranges) {
            let ty = usize::from(range.access != AccessScope::UNIFORM);
            writes.push(write(range.binding, ty).buffer_info(info));
        }
        for (binding, ty, infos) in &resolved.images {
            writes.push(write(*binding, *ty).image_info(infos));
        }
        // SAFETY: the set is new, so no command buffer uses it (VUID-vkUpdateDescriptorSets-None-03047)
        // and no other thread has it. Each write is of a binding of its layout with that binding's
        // type and no more descriptors than it has (`resolve_group`;
        // VUID-VkWriteDescriptorSet-dstBinding-00315, -descriptorType-00319, -dstArrayElement-00321).
        // Every buffer and image is live, as `resolved` holds its pin, and has the usage its type
        // needs (-descriptorType-00330, -00331, -00337, -00339); offsets are aligned and ranges in
        // the buffer and the limits (-descriptorType-00327, -00328, -00332, -00333, and
        // VUID-VkDescriptorBufferInfo-range-00341, -00342); each view shows one aspect, and one mip
        // of a storage image; each layout is one its type may have (`barriers::layout`:
        // -descriptorType-04149, -04152).
        unsafe { self.shared.raw.update_descriptor_sets(&writes, &[]) };
        Group {
            label: desc.label.clone(),
            layout: desc.layout,
            set,
            buffers: resolved.buffers,
            textures: resolved.textures,
            unfiltered_depth: resolved.unfiltered_depth,
            linear_samplers: resolved.linear_samplers,
            home,
            last_use: AtomicU64::new(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_rhi::{BufferDesc, ComputePassDesc, DeviceDesc, InstanceDesc, QueueKind};

    use super::*;

    fn device() -> Option<Device> {
        let instance = crate::Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .unwrap();
        let best = instance.best_adapter()?;
        Some(
            instance
                .create_device(best, &DeviceDesc::for_test())
                .unwrap(),
        )
    }

    fn storage(label: &str) -> BindGroupLayoutDesc {
        let ty = BindingType::STORAGE_RW;
        let entry = BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, ty);
        BindGroupLayoutDesc::new(label, vec![entry])
    }

    #[test]
    fn a_layouts_label_makes_no_new_layout() {
        let Some(device) = device() else { return };
        let layouts = ["one", "two"].map(|l| device.create_bind_group_layout(&storage(l)).unwrap());
        assert_eq!(layouts[0], layouts[1]);
        assert_eq!(device.shared.bindings.layouts_alive(), 1);
    }

    #[test]
    fn a_lists_descriptor_pools_are_reset_and_reused() {
        let Some(device) = device() else { return };
        let layout = device.create_bind_group_layout(&storage("one")).unwrap();
        let buffer = device
            .create_buffer(&BufferDesc::new("unit", 64, BufferUsage::STORAGE))
            .unwrap();
        let desc = BindGroupDesc::sequential("unit", layout, vec![BindingResource::buffer(buffer)]);
        let sets = 2 * POOL_SETS + 1;
        for _ in 0..4 {
            let mut encoder = device.encoder(QueueKind::Graphics);
            encoder.begin_compute_pass(&ComputePassDesc::new("unit"));
            for _ in 0..sets {
                encoder.bind_transient(0, &desc);
            }
            encoder.end_compute_pass();
            assert_eq!(encoder.entry.as_ref().unwrap().sets.pools.len(), 3);
            let queue = device.queue(QueueKind::Graphics);
            queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
            device.wait_idle().unwrap();
            device.collect_garbage();
        }
        assert!(device.take_validation_errors().is_empty());
    }
}
