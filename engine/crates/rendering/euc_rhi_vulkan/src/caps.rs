//! What a Vulkan adapter is and can do: the queue families mapped onto the RHI's three queue
//! kinds, the features the device turns on, and the [`DeviceCaps`] it reports.

use std::ffi::CStr;

use ash::vk;
use euc_rhi::{
    AdapterId, AdapterInfo, BackendKind, DeviceCaps, DeviceType, FeatureTier, Format, GpuVendor,
    LatencyBackend, QueueKind, MAX_BINDLESS_TEXTURES, MAX_PUSH_CONSTANT_BYTES,
};

use crate::device::MemoryHeap;
use crate::resources::vk_format;
use crate::surface::SurfaceExtensions;

/// The oldest Vulkan a device may report: 1.3, for timeline semaphores, `synchronization2`,
/// dynamic rendering and `maintenance4` in core. Adapters below it are not listed; the `wgpu`
/// backend stays for them.
pub const MIN_API_VERSION: u32 = vk::API_VERSION_1_3;

/// Colour attachments one pass may have: `euc_rhi`'s cap (WebGPU's limit), so a pass recorded
/// for one backend records on the other.
pub(crate) const MAX_COLOR_ATTACHMENTS: u32 = 8;

/// One queue family as the plan sees it. A family with graphics or compute can copy too,
/// whether or not it sets the transfer bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueFamily {
    pub graphics: bool,
    pub compute: bool,
    pub transfer: bool,
    /// Queues the family has.
    pub count: u32,
}

impl QueueFamily {
    fn from_vk(props: &vk::QueueFamilyProperties) -> Self {
        Self {
            graphics: props.queue_flags.contains(vk::QueueFlags::GRAPHICS),
            compute: props.queue_flags.contains(vk::QueueFlags::COMPUTE),
            transfer: props.queue_flags.contains(vk::QueueFlags::TRANSFER),
            count: props.queue_count,
        }
    }

    /// The pipeline stages a barrier on a queue of the family may name, of those the engine uses
    /// (the specification's table of supported pipeline stages).
    pub(crate) fn stages(&self) -> vk::PipelineStageFlags2 {
        use vk::PipelineStageFlags2 as S;
        let mut stages = S::ALL_COMMANDS | S::ALL_TRANSFER | S::HOST;
        if self.graphics || self.compute {
            stages |= S::DRAW_INDIRECT;
        }
        if self.compute {
            stages |= S::COMPUTE_SHADER;
        }
        if self.graphics {
            stages |= S::VERTEX_ATTRIBUTE_INPUT
                | S::INDEX_INPUT
                | S::VERTEX_SHADER
                | S::FRAGMENT_SHADER
                | S::EARLY_FRAGMENT_TESTS
                | S::LATE_FRAGMENT_TESTS
                | S::COLOR_ATTACHMENT_OUTPUT;
        }
        stages
    }
}

/// One Vulkan queue the device creates: its family and its index in the family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueSlot {
    pub family: u32,
    pub index: u32,
}

/// Which Vulkan queues the device creates and which one each [`QueueKind`] submits to. Kinds
/// that find no queue of their own share one, and submits to a shared queue run in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuePlan {
    /// The queues to create, each once.
    pub queues: Vec<QueueSlot>,
    /// Indices into `queues`.
    pub graphics: usize,
    pub compute: usize,
    pub copy: usize,
}

impl QueuePlan {
    /// The index into [`QueuePlan::queues`] that `kind` submits to.
    pub fn for_kind(&self, kind: QueueKind) -> usize {
        match kind {
            QueueKind::Graphics => self.graphics,
            QueueKind::AsyncCompute => self.compute,
            QueueKind::Copy => self.copy,
        }
    }

    /// Whether async compute has a queue of its own, beside graphics.
    pub fn async_compute(&self) -> bool {
        self.compute != self.graphics
    }
}

/// Maps the adapter's queue families onto graphics, async compute and copy:
/// - graphics takes the first family with graphics and compute (Vulkan promises one on any
///   adapter that draws);
/// - async compute takes a queue in a compute family without graphics, else a second queue in
///   the graphics family, else shares the graphics queue;
/// - copy takes a queue in a transfer-only family, else a spare one in a compute-only family,
///   else in the graphics family, else shares the async compute queue (graphics' when that is
///   shared too).
///
/// `None` when no family has graphics and compute.
pub fn plan_queues(families: &[QueueFamily]) -> Option<QueuePlan> {
    let general = families.iter().position(|f| f.graphics && f.compute)?;
    let mut used = vec![0u32; families.len()];
    let mut queues = Vec::new();
    let mut take = |family: usize, queues: &mut Vec<QueueSlot>| -> Option<usize> {
        (used[family] < families[family].count).then(|| {
            queues.push(QueueSlot {
                family: family as u32,
                index: used[family],
            });
            used[family] += 1;
            queues.len() - 1
        })
    };
    let graphics = take(general, &mut queues)?;
    let compute_only = |f: &QueueFamily| f.compute && !f.graphics;
    let compute = families
        .iter()
        .enumerate()
        .filter(|(_, f)| compute_only(f))
        .find_map(|(i, _)| take(i, &mut queues))
        .or_else(|| take(general, &mut queues))
        .unwrap_or(graphics);
    let copy = families
        .iter()
        .enumerate()
        .filter(|(_, f)| f.transfer && !f.graphics && !f.compute)
        .find_map(|(i, _)| take(i, &mut queues))
        .or_else(|| {
            families
                .iter()
                .enumerate()
                .filter(|(_, f)| compute_only(f))
                .find_map(|(i, _)| take(i, &mut queues))
        })
        .or_else(|| take(general, &mut queues))
        .unwrap_or(compute);
    Some(QueuePlan {
        queues,
        graphics,
        compute,
        copy,
    })
}

/// The optional features an adapter has that the device turns on.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Supported {
    pub bc: bool,
    pub fill_mode_non_solid: bool,
    pub draw_indirect_first_instance: bool,
    pub multi_draw_indirect: bool,
    pub draw_indirect_count: bool,
    pub int64_atomics: bool,
    pub runtime_descriptor_array: bool,
    pub partially_bound: bool,
    /// Any index but a constant into an array of sampled images.
    pub sampled_dynamic: bool,
    /// An index that differs between invocations as well.
    pub sampled_non_uniform: bool,
    pub sampled_update_after_bind: bool,
    pub host_query_reset: bool,
    pub maintenance4: bool,
    /// `VK_EXT_memory_budget`: the driver's budget and usage per heap (RHI-10b).
    pub memory_budget: bool,
    /// `VK_KHR_swapchain`, and what the instance needs for it (RHI-12f).
    pub swapchain: bool,
    /// `VK_KHR_swapchain_mutable_format`: a linear image drawn to through an sRGB view.
    pub swapchain_views: bool,
    /// `VK_KHR_present_wait`, with the `VK_KHR_present_id` it takes: when a frame is shown.
    pub present_wait: bool,
    /// `VK_EXT_swapchain_maintenance1`: a fence that says a present is done with its semaphore.
    pub present_fences: bool,
    /// Cube array views, for WGSL's `texture_cube_array` (RHI-12a).
    pub cube_arrays: bool,
    /// Storage images of WGSL's formats past the ones every adapter has.
    pub storage_formats: bool,
    pub anisotropy: bool,
    /// Render pipelines (RHI-12b): blending that differs between targets, shading per sample, and
    /// storage a fragment or a vertex shader writes.
    pub independent_blend: bool,
    pub sample_rate_shading: bool,
    pub fragment_stores: bool,
    pub vertex_stores: bool,
    /// What the adapter does with each of [`FEATURED`], in order.
    formats: [vk::FormatFeatureFlags; FEATURED.len()],
    /// The depth-stencil format `Format::Depth24PlusStencil8` maps to (RHI-10b).
    pub depth24_stencil8: vk::Format,
}

/// The formats passes render to and pipelines name, whose features differ between adapters.
const FEATURED: [Format; 21] = [
    Format::R8Unorm,
    Format::Rg8Unorm,
    Format::Rgba8Unorm,
    Format::Rgba8UnormSrgb,
    Format::Bgra8Unorm,
    Format::Bgra8UnormSrgb,
    Format::R16Uint,
    Format::R16Float,
    Format::Rg16Float,
    Format::Rgba16Float,
    Format::R32Uint,
    Format::Rg32Uint,
    Format::Rgba32Uint,
    Format::R32Float,
    Format::Rg32Float,
    Format::Rgba32Float,
    Format::Rgb10a2Unorm,
    Format::Rg11b10Ufloat,
    Format::Depth16Unorm,
    Format::Depth32Float,
    Format::Depth24PlusStencil8,
];

impl Supported {
    /// What the adapter does with images of `format`; nothing for one no pass renders to.
    pub(crate) fn features(&self, format: Format) -> vk::FormatFeatureFlags {
        FEATURED
            .iter()
            .position(|f| *f == format)
            .map_or(vk::FormatFeatureFlags::empty(), |at| self.formats[at])
    }

    /// Whether a linear sampler may read the depth of `format` (S9): Vulkan promises it of none.
    pub(crate) fn filters_depth(&self, format: Format) -> bool {
        self.features(format)
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
    }

    #[cfg(test)]
    pub(crate) fn without_depth_filtering(mut self) -> Self {
        for (format, features) in FEATURED.iter().zip(&mut self.formats) {
            if format.is_depth() {
                *features &= !vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
            }
        }
        self
    }

    fn bindless(&self) -> bool {
        self.runtime_descriptor_array
            && self.partially_bound
            && self.sampled_dynamic
            && self.sampled_non_uniform
    }
}

/// An adapter this backend can use: its handle, what it reports, and how the device is made.
#[derive(Clone)]
pub(crate) struct Adapter {
    pub raw: vk::PhysicalDevice,
    pub info: AdapterInfo,
    pub plan: QueuePlan,
    /// The adapter's queue families, which the plan's slots index.
    pub families: Vec<QueueFamily>,
    pub supported: Supported,
    pub heaps: Vec<MemoryHeap>,
    /// `maxTimelineSemaphoreValueDifference`: how far apart a timeline semaphore's current value
    /// and its outstanding waits and signals may be (RHI-37).
    pub max_timeline_difference: u64,
    /// `maxMemoryAllocationCount`: how many `vkAllocateMemory` allocations may be alive.
    pub max_allocations: u32,
    /// `nonCoherentAtomSize`: the unit mapped memory that is not coherent is invalidated in.
    pub non_coherent_atom: u64,
    pub limits: vk::PhysicalDeviceLimits,
}

impl Adapter {
    /// The caps of a device made on this adapter with `compressed_textures`.
    pub fn device_caps(&self, compressed_textures: bool) -> DeviceCaps {
        let mut caps = self.info.caps.clone();
        caps.texture_compression_bc &= compressed_textures;
        caps
    }
}

/// Whether the physical device offers a device extension.
fn has_extension(instance: &ash::Instance, raw: vk::PhysicalDevice, name: &CStr) -> bool {
    // SAFETY: `raw` is a physical device of this live instance (the call's only rule).
    let Ok(extensions) = (unsafe { instance.enumerate_device_extension_properties(raw) }) else {
        return false;
    };
    extensions
        .iter()
        .any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name))
}

/// D24S8 where the adapter can use it as a depth target, else D32S8 (one of the two always
/// can: Vulkan requires it).
fn depth24_stencil8(instance: &ash::Instance, raw: vk::PhysicalDevice) -> vk::Format {
    // SAFETY: `raw` is a physical device of this instance and the format a core one.
    let props = unsafe {
        instance.get_physical_device_format_properties(raw, vk::Format::D24_UNORM_S8_UINT)
    };
    if props
        .optimal_tiling_features
        .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
    {
        vk::Format::D24_UNORM_S8_UINT
    } else {
        vk::Format::D32_SFLOAT_S8_UINT
    }
}

fn c_text(text: Result<&CStr, std::ffi::FromBytesUntilNulError>) -> String {
    text.map(|t| t.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn device_type(ty: vk::PhysicalDeviceType) -> DeviceType {
    match ty {
        vk::PhysicalDeviceType::DISCRETE_GPU => DeviceType::Discrete,
        vk::PhysicalDeviceType::INTEGRATED_GPU => DeviceType::Integrated,
        vk::PhysicalDeviceType::VIRTUAL_GPU => DeviceType::Virtual,
        vk::PhysicalDeviceType::CPU => DeviceType::Cpu,
        _ => DeviceType::Other,
    }
}

/// Reads one physical device; `None` when it is below [`MIN_API_VERSION`], lacks a required
/// feature or has no graphics-and-compute queue family.
pub(crate) fn query(
    instance: &ash::Instance,
    raw: vk::PhysicalDevice,
    id: AdapterId,
    surfaces: &SurfaceExtensions,
) -> Option<Adapter> {
    // SAFETY: `raw` came from `vkEnumeratePhysicalDevices` on this live instance (the call's
    // only valid-usage rule).
    let base = unsafe { instance.get_physical_device_properties(raw) };
    if base.api_version < MIN_API_VERSION {
        return None;
    }
    let mut p12 = vk::PhysicalDeviceVulkan12Properties::default();
    let mut p13 = vk::PhysicalDeviceVulkan13Properties::default();
    let mut props2 = vk::PhysicalDeviceProperties2::default()
        .push_next(&mut p12)
        .push_next(&mut p13);
    // SAFETY: the device reports Vulkan 1.3 (checked above), so the 1.2 and 1.3 property
    // structs are valid in its `pNext` chain (VUID-VkPhysicalDeviceProperties2-pNext-pNext).
    unsafe { instance.get_physical_device_properties2(raw, &mut props2) };
    let props = props2.properties;
    let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
    let swapchain = surfaces.surface && has_extension(instance, raw, ash::khr::swapchain::NAME);
    let waits = swapchain
        && has_extension(instance, raw, ash::khr::present_id::NAME)
        && has_extension(instance, raw, ash::khr::present_wait::NAME);
    let fences = swapchain
        && surfaces.maintenance1
        && has_extension(instance, raw, ash::ext::swapchain_maintenance1::NAME);
    let mut ids = vk::PhysicalDevicePresentIdFeaturesKHR::default();
    let mut wait = vk::PhysicalDevicePresentWaitFeaturesKHR::default();
    let mut maintenance = vk::PhysicalDeviceSwapchainMaintenance1FeaturesEXT::default();
    let mut features2 = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut f12)
        .push_next(&mut f13);
    if waits {
        features2 = features2.push_next(&mut ids).push_next(&mut wait);
    }
    if fences {
        features2 = features2.push_next(&mut maintenance);
    }
    // SAFETY: as above: 1.2 and 1.3 feature structs are valid on a 1.3 device, and each extension's
    // is there only where the device has the extension.
    unsafe { instance.get_physical_device_features2(raw, &mut features2) };
    let core = features2.features;
    if f12.timeline_semaphore == vk::FALSE
        || f13.synchronization2 == vk::FALSE
        || f13.dynamic_rendering == vk::FALSE
        || core.robust_buffer_access == vk::FALSE
        || f13.robust_image_access == vk::FALSE
        || f13.shader_zero_initialize_workgroup_memory == vk::FALSE
    {
        return None;
    }
    // SAFETY: `raw` is a physical device of this instance.
    let family_props = unsafe { instance.get_physical_device_queue_family_properties(raw) };
    let families: Vec<QueueFamily> = family_props.iter().map(QueueFamily::from_vk).collect();
    let plan = plan_queues(&families)?;
    // SAFETY: `raw` is a physical device of this instance.
    let memory = unsafe { instance.get_physical_device_memory_properties(raw) };
    let heaps: Vec<MemoryHeap> = memory
        .memory_heaps_as_slice()
        .iter()
        .map(|heap| MemoryHeap {
            size: heap.size,
            device_local: heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL),
        })
        .collect();
    let float32_filterable = [
        vk::Format::R32_SFLOAT,
        vk::Format::R32G32_SFLOAT,
        vk::Format::R32G32B32A32_SFLOAT,
    ]
    .into_iter()
    .all(|format| {
        // SAFETY: `raw` is a physical device of this instance and `format` a core format.
        let format_props = unsafe { instance.get_physical_device_format_properties(raw, format) };
        format_props
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
    });
    // SAFETY: as above; B10G11R11_UFLOAT_PACK32 is a core format.
    let rg11b10_props = unsafe {
        instance.get_physical_device_format_properties(raw, vk::Format::B10G11R11_UFLOAT_PACK32)
    };
    let rg11b10_renderable = rg11b10_props.optimal_tiling_features.contains(
        vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND,
    );
    let depth24_stencil8 = depth24_stencil8(instance, raw);
    let supported = Supported {
        bc: core.texture_compression_bc == vk::TRUE,
        fill_mode_non_solid: core.fill_mode_non_solid == vk::TRUE,
        draw_indirect_first_instance: core.draw_indirect_first_instance == vk::TRUE,
        multi_draw_indirect: core.multi_draw_indirect == vk::TRUE,
        draw_indirect_count: f12.draw_indirect_count == vk::TRUE,
        int64_atomics: f12.shader_buffer_int64_atomics == vk::TRUE,
        runtime_descriptor_array: f12.runtime_descriptor_array == vk::TRUE,
        partially_bound: f12.descriptor_binding_partially_bound == vk::TRUE,
        sampled_dynamic: core.shader_sampled_image_array_dynamic_indexing == vk::TRUE,
        sampled_non_uniform: f12.shader_sampled_image_array_non_uniform_indexing == vk::TRUE,
        sampled_update_after_bind: f12.descriptor_binding_sampled_image_update_after_bind
            == vk::TRUE,
        host_query_reset: f12.host_query_reset == vk::TRUE,
        maintenance4: f13.maintenance4 == vk::TRUE,
        memory_budget: has_extension(instance, raw, ash::ext::memory_budget::NAME),
        swapchain,
        swapchain_views: swapchain
            && has_extension(instance, raw, ash::khr::swapchain_mutable_format::NAME),
        present_wait: waits && ids.present_id == vk::TRUE && wait.present_wait == vk::TRUE,
        present_fences: fences && maintenance.swapchain_maintenance1 == vk::TRUE,
        cube_arrays: core.image_cube_array == vk::TRUE,
        storage_formats: core.shader_storage_image_extended_formats == vk::TRUE,
        anisotropy: core.sampler_anisotropy == vk::TRUE,
        independent_blend: core.independent_blend == vk::TRUE,
        sample_rate_shading: core.sample_rate_shading == vk::TRUE,
        fragment_stores: core.fragment_stores_and_atomics == vk::TRUE,
        vertex_stores: core.vertex_pipeline_stores_and_atomics == vk::TRUE,
        formats: FEATURED.map(|format| {
            let format = vk_format(format, depth24_stencil8);
            // SAFETY: `raw` is a physical device of this instance and `format` a core format.
            unsafe { instance.get_physical_device_format_properties(raw, format) }
                .optimal_tiling_features
        }),
        depth24_stencil8,
    };
    let limits = &props.limits;
    let graphics_family = plan.queues[plan.graphics].family as usize;
    let timestamps = limits.timestamp_compute_and_graphics == vk::TRUE
        && limits.timestamp_period > 0.0
        && family_props[graphics_family].timestamp_valid_bits > 0;
    let bindless = supported.bindless();
    let bindless_slots = if supported.sampled_update_after_bind {
        p12.max_per_stage_descriptor_update_after_bind_sampled_images
    } else {
        limits.max_per_stage_descriptor_sampled_images
    };
    let caps = DeviceCaps {
        // Mesh shaders and ray tracing are RHI-16's: until then the backend reports what it
        // does, not all the hardware has.
        tier: FeatureTier::T0,
        mesh_shaders: false,
        ray_query: false,
        ray_pipelines: false,
        async_compute: plan.async_compute(),
        atomics_64: supported.int64_atomics,
        max_bindless_resources: if bindless {
            bindless_slots.min(MAX_BINDLESS_TEXTURES)
        } else {
            0
        },
        timestamp_period_ns: if timestamps {
            limits.timestamp_period
        } else {
            0.0
        },
        // Vendor providers are RHI-14's.
        low_latency: LatencyBackend::Fallback,
        compute: true,
        bindless,
        timestamps,
        timestamps_in_encoders: timestamps,
        indirect_first_instance: supported.draw_indirect_first_instance,
        multi_draw_indirect_count: supported.draw_indirect_count,
        push_constant_bytes: limits.max_push_constants_size.min(MAX_PUSH_CONSTANT_BYTES),
        wireframe: supported.fill_mode_non_solid,
        texture_compression_bc: supported.bc,
        // Not enabled on this backend yet; ETC2 is for browsers (APIPE-50b).
        texture_compression_etc2: false,
        texture_compression_astc: false,
        float32_filterable,
        rg11b10_renderable,
        shader_depth_loads: true,
        max_texture_dimension_2d: limits.max_image_dimension2_d,
        max_color_attachments: limits.max_color_attachments.min(MAX_COLOR_ATTACHMENTS),
        max_storage_buffers_per_stage: limits.max_per_stage_descriptor_storage_buffers,
        max_storage_buffer_binding_size: u64::from(limits.max_storage_buffer_range),
        max_buffer_size: p13.max_buffer_size,
    };
    let device_type = device_type(props.device_type);
    let driver_name = c_text(p12.driver_name_as_c_str());
    let driver_info = c_text(p12.driver_info_as_c_str());
    let driver_version = if driver_info.is_empty() {
        driver_name
    } else {
        format!("{driver_name} {driver_info}")
    };
    // Integrated and CPU adapters draw from system memory: nothing is dedicated to them.
    let dedicated_memory_bytes = match device_type {
        DeviceType::Integrated | DeviceType::Cpu => 0,
        _ => heaps
            .iter()
            .filter(|h| h.device_local)
            .map(|h| h.size)
            .sum(),
    };
    let info = AdapterInfo {
        id,
        name: c_text(props.device_name_as_c_str()),
        vendor: GpuVendor::from_pci(props.vendor_id, device_type),
        vendor_id: props.vendor_id,
        device_id: props.device_id,
        device_type,
        backend: BackendKind::Vulkan,
        driver_version,
        dedicated_memory_bytes,
        caps,
    };
    Some(Adapter {
        raw,
        info,
        families,
        plan,
        supported,
        heaps,
        max_timeline_difference: p12.max_timeline_semaphore_value_difference,
        max_allocations: limits.max_memory_allocation_count,
        non_coherent_atom: limits.non_coherent_atom_size,
        limits: *limits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_arrays_need_every_feature_they_use() {
        let all = Supported {
            runtime_descriptor_array: true,
            partially_bound: true,
            sampled_dynamic: true,
            sampled_non_uniform: true,
            ..Supported::default()
        };
        assert!(all.bindless());
        let without: [fn(&mut Supported); 4] = [
            |s| s.runtime_descriptor_array = false,
            |s| s.partially_bound = false,
            |s| s.sampled_dynamic = false,
            |s| s.sampled_non_uniform = false,
        ];
        for take in without {
            let mut some = all;
            take(&mut some);
            assert!(!some.bindless(), "{some:?}");
        }
    }

    const GRAPHICS: QueueFamily = QueueFamily {
        graphics: true,
        compute: true,
        transfer: true,
        count: 1,
    };
    const COMPUTE: QueueFamily = QueueFamily {
        graphics: false,
        compute: true,
        transfer: true,
        count: 1,
    };
    const TRANSFER: QueueFamily = QueueFamily {
        graphics: false,
        compute: false,
        transfer: true,
        count: 1,
    };

    fn with(family: QueueFamily, count: u32) -> QueueFamily {
        QueueFamily { count, ..family }
    }

    #[test]
    fn one_queue_is_shared_by_every_kind() {
        let plan = plan_queues(&[GRAPHICS]).unwrap();
        assert_eq!(
            plan.queues,
            [QueueSlot {
                family: 0,
                index: 0
            }]
        );
        assert_eq!((plan.graphics, plan.compute, plan.copy), (0, 0, 0));
        assert!(!plan.async_compute());
    }

    #[test]
    fn dedicated_families_each_get_their_kind() {
        // The shape of most discrete GPUs: graphics, compute-only, transfer-only.
        let plan = plan_queues(&[with(GRAPHICS, 16), with(COMPUTE, 8), with(TRANSFER, 2)]).unwrap();
        assert_eq!(
            plan.queues,
            [
                QueueSlot {
                    family: 0,
                    index: 0
                },
                QueueSlot {
                    family: 1,
                    index: 0
                },
                QueueSlot {
                    family: 2,
                    index: 0
                },
            ]
        );
        assert_eq!(plan.for_kind(QueueKind::Graphics), 0);
        assert_eq!(plan.for_kind(QueueKind::AsyncCompute), 1);
        assert_eq!(plan.for_kind(QueueKind::Copy), 2);
        assert!(plan.async_compute());
    }

    #[test]
    fn a_wide_graphics_family_gives_every_kind_its_own_queue() {
        let plan = plan_queues(&[with(GRAPHICS, 4)]).unwrap();
        assert_eq!(plan.queues.len(), 3);
        assert!(plan.queues.iter().all(|q| q.family == 0));
        assert_eq!(
            plan.queues.iter().map(|q| q.index).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert!(plan.async_compute());
    }

    #[test]
    fn copy_takes_a_spare_compute_queue_before_sharing() {
        let plan = plan_queues(&[GRAPHICS, with(COMPUTE, 2)]).unwrap();
        assert_eq!(
            plan.queues[plan.compute],
            QueueSlot {
                family: 1,
                index: 0
            }
        );
        assert_eq!(
            plan.queues[plan.copy],
            QueueSlot {
                family: 1,
                index: 1
            }
        );
    }

    #[test]
    fn copy_shares_async_compute_when_nothing_is_spare() {
        let plan = plan_queues(&[GRAPHICS, COMPUTE]).unwrap();
        assert_eq!(plan.copy, plan.compute);
        assert_ne!(plan.compute, plan.graphics);
    }

    #[test]
    fn graphics_needs_a_family_with_compute_too() {
        let draw_only = QueueFamily {
            compute: false,
            ..GRAPHICS
        };
        assert_eq!(plan_queues(&[draw_only, COMPUTE]), None);
        assert_eq!(plan_queues(&[]), None);
        // The general family need not be the first.
        let plan = plan_queues(&[TRANSFER, GRAPHICS]).unwrap();
        assert_eq!(plan.queues[plan.graphics].family, 1);
        assert_eq!(plan.queues[plan.copy].family, 0);
    }

    #[test]
    fn a_family_with_no_queues_is_never_planned() {
        let plan = plan_queues(&[GRAPHICS, with(COMPUTE, 0), with(TRANSFER, 0)]).unwrap();
        assert_eq!(plan.queues.len(), 1);
    }
}
