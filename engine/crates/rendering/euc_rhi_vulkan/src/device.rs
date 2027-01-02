//! The Vulkan device: its queues, timeline, command pools, validation log and loss state, with
//! `euc_rhi::Device`'s calls for the parts RHI-10a builds.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ash::vk;
use euc_rhi::{
    AdapterInfo, DeviceCaps, DeviceDesc, GpuProgress, QueueKind, RhiError, RhiValidationError,
    ValidationKind,
};

use crate::binding::Bindings;
use crate::breadcrumbs::Breadcrumbs;
use crate::caps::{Adapter, QueuePlan, Supported};
use crate::command::{CommandEncoder, PoolRecycler};
use crate::instance::InstanceShared;
use crate::labels::Names;
use crate::log::ValidationLog;
use crate::memory::Allocator;
use crate::pass_timer::PassTimer;
use crate::pipeline::Pipelines;
use crate::queue::{Fence, PhysQueue, Queue, Timeline};
use crate::readback::ReadbackRing;
use crate::resources::Resources;
use crate::staging::StagingRing;
use crate::swapchain::{Chain, SwapchainCalls};

/// One memory heap of the adapter as the driver reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryHeap {
    pub size: u64,
    /// The heap is device-local: VRAM on a discrete GPU, the GPU's share of system memory on an
    /// integrated or CPU adapter.
    pub device_local: bool,
}

pub(crate) struct Shared {
    pub label: String,
    pub raw: ash::Device,
    pub physical: vk::PhysicalDevice,
    /// The memory manager (RHI-10b).
    pub memory: Allocator,
    /// Buffers, textures, transient heaps and what waits to be freed (RHI-10b).
    pub resources: Resources,
    /// The upload staging ring (RHI-10c).
    pub staging: StagingRing,
    /// The readback ring and the reads made in place (RHI-10d).
    pub readback: ReadbackRing,
    /// The queue and serial of the newest submit that carried the rings' pending uploads or reads:
    /// a submit on another queue waits for it until it completes. Read and written under the
    /// submit lock.
    pub carried_at: Mutex<Option<(usize, u64)>>,
    /// The queue (an index) of the newest submit that used a timestamp pool. Under the submit lock.
    pub timed_on: Mutex<Option<usize>>,
    /// The device was made with `VK_EXT_memory_budget`.
    pub memory_budget_ext: bool,
    /// The swapchain extensions' calls, where the adapter can present (RHI-12f).
    pub swapchains: Option<SwapchainCalls>,
    /// Swapchains replaced or dropped that something may still use.
    pub retired_chains: Mutex<Vec<Chain>>,
    /// Samplers, bind group layouts and descriptor pools (RHI-12a).
    pub bindings: Bindings,
    /// The pipeline cache, and its compile thread, which is joined before the device goes.
    pub pipelines: Pipelines,
    /// Debug names and markers (RHI-12b).
    pub names: Names,
    pub limits: vk::PhysicalDeviceLimits,
    pub supported: Supported,
    pub depth24_stencil8: vk::Format,
    pub info: AdapterInfo,
    pub caps: DeviceCaps,
    pub heaps: Vec<MemoryHeap>,
    pub plan: QueuePlan,
    pub timeline: Timeline,
    pub pools: PoolRecycler,
    /// The passes of the last submits, and the GPU's marks of them (RHI-12c).
    pub breadcrumbs: Breadcrumbs,
    /// Each frame's timed passes (RHI-12c).
    pub pass_timer: Mutex<PassTimer>,
    pub errors: Arc<ValidationLog>,
    frame_serials: Mutex<VecDeque<u64>>,
    max_frames_in_flight: AtomicU32,
    pub last_frame: AtomicU64,
    validate: AtomicBool,
    /// Dropped after the device is destroyed (fields drop after `Drop::drop`), so the instance
    /// outlives every child object.
    pub instance: Arc<InstanceShared>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        // A compile in flight uses the device, so its thread is joined before anything goes.
        self.pipelines.shutdown();
        // SAFETY: the last `Device`, `Fence` and `CommandList` holding this are gone, so no other
        // thread uses the device. Waiting for idle first means no submitted batch still uses a
        // command buffer or semaphore (VUID-vkDestroyCommandPool-commandPool-00041,
        // VUID-vkDestroySemaphore-semaphore-05149); a lost device's wait returns at once, and
        // destroying objects of a lost device is allowed (spec "Lost Device").
        unsafe {
            let _ = self.raw.device_wait_idle();
            self.pipelines.destroy_all();
            self.bindings.destroy_all(&self.raw);
            self.breadcrumbs.destroy(self);
            self.destroy_chains();
            self.staging.destroy_all(self);
            self.readback.destroy_all(self);
            self.resources.destroy_all(self);
            self.memory.destroy_all(&self.raw);
            self.pools.destroy_all(&self.raw);
            self.timeline.destroy(&self.raw);
            self.raw.destroy_device(None);
        }
    }
}

/// The low-latency provider paces a game on it: `FallbackLatency::new(Arc::new(device),
/// Arc::new(SystemClock))`.
impl GpuProgress for Device {
    fn submitted(&self) -> u64 {
        self.submitted_serial()
    }

    fn completed(&self) -> u64 {
        self.poll();
        self.completed_serial()
    }
}

/// A Vulkan device. Clones share one device; the last clone dropped (with the last fence and
/// command list) waits for the GPU and destroys it.
#[derive(Clone)]
pub struct Device {
    pub(crate) shared: Arc<Shared>,
}

impl Device {
    pub(crate) fn create(
        instance: Arc<InstanceShared>,
        adapter: &Adapter,
        desc: &DeviceDesc,
    ) -> Result<Device, RhiError> {
        let plan = adapter.plan.clone();
        // One create info per family, with a priority per queue taken from it.
        let mut families: Vec<(u32, Vec<f32>)> = Vec::new();
        for slot in &plan.queues {
            let count = slot.index as usize + 1;
            match families.iter_mut().find(|(f, _)| *f == slot.family) {
                Some((_, priorities)) => priorities.resize(priorities.len().max(count), 1.0),
                None => families.push((slot.family, vec![1.0; count])),
            }
        }
        let queue_infos: Vec<vk::DeviceQueueCreateInfo> = families
            .iter()
            .map(|(family, priorities)| {
                vk::DeviceQueueCreateInfo::default()
                    .queue_family_index(*family)
                    .queue_priorities(priorities)
            })
            .collect();
        let s = adapter.supported;
        let bc = s.bc && desc.compressed_textures;
        // Robust access is what WGSL promises where the generated bounds checks do not reach
        // (RHI-12a); `caps::query` lists no adapter without it, as Vulkan 1.3 requires it.
        let core = vk::PhysicalDeviceFeatures::default()
            .robust_buffer_access(true)
            .image_cube_array(s.cube_arrays)
            .shader_storage_image_extended_formats(s.storage_formats)
            .sampler_anisotropy(s.anisotropy)
            .shader_sampled_image_array_dynamic_indexing(s.sampled_dynamic)
            .texture_compression_bc(bc)
            .fill_mode_non_solid(s.fill_mode_non_solid)
            .draw_indirect_first_instance(s.draw_indirect_first_instance)
            .multi_draw_indirect(s.multi_draw_indirect)
            .independent_blend(s.independent_blend)
            .sample_rate_shading(s.sample_rate_shading)
            .fragment_stores_and_atomics(s.fragment_stores)
            .vertex_pipeline_stores_and_atomics(s.vertex_stores);
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default()
            .timeline_semaphore(true)
            .draw_indirect_count(s.draw_indirect_count)
            .shader_buffer_int64_atomics(s.int64_atomics)
            .runtime_descriptor_array(s.runtime_descriptor_array)
            .descriptor_binding_partially_bound(s.partially_bound)
            .shader_sampled_image_array_non_uniform_indexing(s.sampled_non_uniform)
            .descriptor_binding_sampled_image_update_after_bind(s.sampled_update_after_bind)
            .host_query_reset(s.host_query_reset);
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default()
            .synchronization2(true)
            .dynamic_rendering(true)
            .robust_image_access(true)
            .shader_zero_initialize_workgroup_memory(true)
            .maintenance4(s.maintenance4);
        let mut features2 = vk::PhysicalDeviceFeatures2::default()
            .features(core)
            .push_next(&mut f12)
            .push_next(&mut f13);
        let mut ids = vk::PhysicalDevicePresentIdFeaturesKHR::default().present_id(true);
        let mut wait = vk::PhysicalDevicePresentWaitFeaturesKHR::default().present_wait(true);
        let mut maintenance = vk::PhysicalDeviceSwapchainMaintenance1FeaturesEXT::default()
            .swapchain_maintenance1(true);
        if s.present_wait {
            features2 = features2.push_next(&mut ids).push_next(&mut wait);
        }
        if s.present_fences {
            features2 = features2.push_next(&mut maintenance);
        }
        let extensions: Vec<_> = [
            (s.memory_budget, ash::ext::memory_budget::NAME),
            (s.swapchain, ash::khr::swapchain::NAME),
            (s.swapchain_views, ash::khr::swapchain_mutable_format::NAME),
            (s.present_wait, ash::khr::present_id::NAME),
            (s.present_wait, ash::khr::present_wait::NAME),
            (s.present_fences, ash::ext::swapchain_maintenance1::NAME),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name.as_ptr()))
        .collect();
        let create_info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_infos)
            .enabled_extension_names(&extensions)
            .push_next(&mut features2);
        // SAFETY: `adapter.raw` is a physical device of this live instance; each family index
        // and queue count comes from its own queue family properties (the plan never takes more
        // queues than a family has, VUID-VkDeviceQueueCreateInfo-queueCount-00382); each family
        // appears once (VUID-VkDeviceCreateInfo-queueFamilyIndex-02802); every feature turned
        // on was reported supported by `vkGetPhysicalDeviceFeatures2` (caps::query), and the
        // 1.2 and 1.3 feature structs are valid on a 1.3 device; every extension asked for
        // is in the device's extension list (caps::has_extension), as is every one it needs
        // (VUID-vkCreateDevice-ppEnabledExtensionNames-01387), the instance was made with those it needs
        // of it (`SurfaceExtensions`), and its feature struct is chained only with it.
        let raw = unsafe { instance.raw.create_device(adapter.raw, &create_info, None) }
            .map_err(|err| RhiError::Device(format!("vkCreateDevice: {err}")))?;
        let mut queues = Vec::with_capacity(plan.queues.len());
        for slot in &plan.queues {
            // SAFETY: the queue was asked for at device creation: its family and index are in
            // `queue_infos` (VUID-vkGetDeviceQueue-queueFamilyIndex-00384 and -queueIndex-00385).
            let queue = unsafe { raw.get_device_queue(slot.family, slot.index) };
            let stages = adapter.families[slot.family as usize].stages();
            match PhysQueue::new(&raw, queue, slot.family, stages) {
                Ok(queue) => queues.push(queue),
                Err(err) => {
                    // SAFETY: only these semaphores and the device exist, and nothing was
                    // submitted.
                    unsafe {
                        for made in &queues {
                            made.destroy(&raw);
                        }
                        raw.destroy_device(None);
                    }
                    return Err(RhiError::Device(format!("vkCreateSemaphore: {err}")));
                }
            }
        }
        // SAFETY: `adapter.raw` is a physical device of this live instance.
        let memory_props = unsafe {
            instance
                .raw
                .get_physical_device_memory_properties(adapter.raw)
        };
        let caps = adapter.device_caps(desc.compressed_textures);
        let mut info = adapter.info.clone();
        info.caps = caps.clone();
        let errors = Arc::new(ValidationLog::default());
        instance.sink().attach(Arc::downgrade(&errors));
        let max_buffer = caps.max_buffer_size;
        let names = Names::new(&instance.raw, &raw, instance.debug_utils);
        let pipelines = Pipelines::new(
            &raw,
            &adapter.limits,
            &caps,
            &s,
            names.clone(),
            Arc::clone(&errors),
        );
        let cap_bytes = desc.staging.cap_bytes;
        let swapchains = s
            .swapchain
            .then(|| SwapchainCalls::new(&instance.raw, &raw, &s));
        Ok(Device {
            shared: Arc::new_cyclic(|weak| Shared {
                label: desc.label.clone(),
                raw,
                physical: adapter.raw,
                memory: Allocator::new(
                    &memory_props,
                    adapter.max_allocations,
                    adapter.non_coherent_atom,
                ),
                resources: Resources::default(),
                staging: StagingRing::new(weak.clone(), cap_bytes, max_buffer),
                readback: ReadbackRing::default(),
                carried_at: Mutex::new(None),
                timed_on: Mutex::new(None),
                memory_budget_ext: s.memory_budget,
                swapchains,
                retired_chains: Mutex::default(),
                bindings: Bindings::default(),
                pipelines,
                names,
                limits: adapter.limits,
                supported: s,
                depth24_stencil8: s.depth24_stencil8,
                info,
                caps,
                heaps: adapter.heaps.clone(),
                plan,
                timeline: Timeline::new(queues, adapter.max_timeline_difference),
                pools: PoolRecycler::default(),
                breadcrumbs: Breadcrumbs::new(desc.breadcrumbs),
                pass_timer: Mutex::default(),
                errors,
                frame_serials: Mutex::new(VecDeque::new()),
                max_frames_in_flight: AtomicU32::new(u32::from(
                    desc.max_frames_in_flight.clamp(1, 3),
                )),
                last_frame: AtomicU64::new(0),
                validate: AtomicBool::new(true),
                instance,
            }),
        })
    }

    pub fn label(&self) -> &str {
        &self.shared.label
    }

    pub fn info(&self) -> &AdapterInfo {
        &self.shared.info
    }

    pub fn info_json(&self) -> String {
        self.shared.info.to_json()
    }

    pub fn caps(&self) -> &DeviceCaps {
        &self.shared.caps
    }

    /// The adapter's memory heaps, as the driver reports them.
    pub fn memory_heaps(&self) -> &[MemoryHeap] {
        &self.shared.heaps
    }

    /// Whether the Khronos validation layer checks this device's calls.
    pub fn validation_layer(&self) -> bool {
        self.shared.instance.validation_layer
    }

    /// How the device's queue kinds map onto the adapter's Vulkan queues.
    pub fn queue_plan(&self) -> &QueuePlan {
        &self.shared.plan
    }

    pub fn queue(&self, kind: QueueKind) -> Queue {
        Queue::new(kind, self.clone())
    }

    pub fn encoder(&self, queue: QueueKind) -> CommandEncoder {
        CommandEncoder::new(self.clone(), queue, "euc_rhi.encoder")
    }

    pub fn encoder_labeled(&self, queue: QueueKind, label: &str) -> CommandEncoder {
        CommandEncoder::new(self.clone(), queue, label)
    }

    /// A device without a window on the best adapter, with the default description.
    pub fn headless() -> Result<Self, RhiError> {
        let instance = crate::Instance::new(&euc_rhi::InstanceDesc::default())?;
        let adapter = instance.best_adapter().ok_or(RhiError::NoAdapter)?;
        instance.create_device(adapter, &DeviceDesc::default())
    }

    /// Records with `record` and submits on the graphics queue. Returns the timeline serial, or
    /// 0 when nothing was submitted (a lost device).
    pub fn submit_with(&self, label: &str, record: impl FnOnce(&mut CommandEncoder)) -> u64 {
        let mut encoder = self.encoder_labeled(QueueKind::Graphics, label);
        record(&mut encoder);
        self.queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap_or(0)
    }

    /// A timeline fence starting at `initial`.
    pub fn create_fence(&self, initial: u64) -> Result<Fence, RhiError> {
        self.alive()?;
        Fence::new(self.clone(), initial)
    }

    /// Serial of the newest submit on the device timeline.
    pub fn submitted_serial(&self) -> u64 {
        self.shared.timeline.submitted()
    }

    /// Newest serial the GPU has finished, with every serial before it.
    pub fn completed_serial(&self) -> u64 {
        self.shared.completed()
    }

    /// Reads what the GPU has finished: lands the reads that are ready, waking their wakers, and
    /// recycles the command pools it is done with. Never waits.
    pub fn poll(&self) {
        if self.is_lost() {
            return;
        }
        self.collect_garbage();
    }

    /// Blocks until the GPU has finished everything submitted, after submitting any pending
    /// uploads. Ends the staging ring's frame, so in-stream slices from before it are stale.
    pub fn wait_idle(&self) -> Result<(), RhiError> {
        self.alive()?;
        self.flush_uploads();
        self.end_ring_frames();
        self.shared.wait_serial(self.submitted_serial(), None)?;
        self.collect_garbage();
        Ok(())
    }

    /// Ends the staging and readback rings' frame at the newest serial, inside the submit lock, so
    /// no submit can slip between the pinned chunks' tag and the frame's advance. Not on a lost
    /// device: the batch that lost it may still read a chunk, and never completes a serial.
    pub(crate) fn end_ring_frames(&self) {
        let submitted = self.shared.timeline.lock_submitted();
        if self.is_lost() {
            return;
        }
        self.shared.staging.end_frame(*submitted);
        self.shared.readback.end_frame(&self.shared, *submitted);
    }

    /// Ends a frame: reads its timed passes ([`Device::timed_pass`]), ends the staging
    /// and readback rings' frame, waits so no more than `max_frames_in_flight` frames are queued,
    /// then lands reads and frees what the GPU has finished with. A lost device does nothing here.
    pub fn end_frame(&self, frame: u64) {
        self.shared.last_frame.fetch_max(frame, Ordering::AcqRel);
        if self.is_lost() {
            return;
        }
        self.read_timed_passes();
        self.end_ring_frames();
        let serial = self.submitted_serial();
        let limit = self.max_frames_in_flight() as usize;
        let mut wait_for = None;
        {
            let mut frames = self
                .shared
                .frame_serials
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            frames.push_back(serial);
            while frames.len() >= limit {
                match frames.pop_front() {
                    Some(oldest) => wait_for = wait_for.max(Some(oldest)),
                    None => break,
                }
            }
        }
        if let Some(oldest) = wait_for
            && let Err(err) = self.shared.wait_serial(oldest, None)
            && !self.is_lost()
        {
            self.shared
                .errors
                .report(ValidationKind::Backend, format!("end_frame wait: {err}"));
        }
        self.collect_garbage();
    }

    /// Frames the CPU may record ahead of the GPU (`rhi.max_frames_in_flight`, 1 to 3).
    pub fn set_max_frames_in_flight(&self, frames: u8) {
        self.shared
            .max_frames_in_flight
            .store(u32::from(frames.clamp(1, 3)), Ordering::Relaxed);
    }

    pub fn max_frames_in_flight(&self) -> u8 {
        self.shared.max_frames_in_flight.load(Ordering::Relaxed) as u8
    }

    /// Turns the engine's recording checks (`rhi.validate`) on or off.
    pub fn set_validation(&self, on: bool) {
        self.shared.validate.store(on, Ordering::Relaxed);
    }

    pub fn validation_enabled(&self) -> bool {
        self.shared.validate.load(Ordering::Relaxed)
    }

    /// The validation errors logged since the last take (at most 256, newest kept), the
    /// Khronos layer's included.
    pub fn take_validation_errors(&self) -> Vec<RhiValidationError> {
        self.shared.errors.take()
    }

    /// Validation errors since the device was created.
    pub fn validation_error_count(&self) -> u64 {
        self.shared.errors.total()
    }

    pub fn is_lost(&self) -> bool {
        self.shared.timeline.is_lost()
    }

    /// Loses the device on purpose, as a driver reset would, for tests and drills: from now on
    /// nothing is submitted, waits return at once, and fallible calls return
    /// [`RhiError::DeviceLost`]. Vulkan cannot lose a device on request, so the driver keeps
    /// running; only this backend's view of it changes. As at a real loss, the work that counts as
    /// finished is what had been seen to finish.
    pub fn simulate_loss(&self, reason: &str) {
        let timeline = &self.shared.timeline;
        if timeline.mark_lost(reason, timeline.completed_cached()) {
            self.shared.loss();
            self.shared.errors.report(
                ValidationKind::Backend,
                format!("device lost: {reason} (simulated)"),
            );
            // Reads awaited as futures now give `DeviceLost`.
            self.shared.readback.wakers.wake_all();
        }
    }

    pub(crate) fn alive(&self) -> Result<(), RhiError> {
        self.shared.timeline.lost_error().map_or(Ok(()), Err)
    }

    /// Lands finished reads, frees destroyed resources and recycles command pools the GPU has
    /// finished with.
    /// Returns how many resources were freed.
    pub fn collect_garbage(&self) -> usize {
        let completed = self.shared.completed();
        self.shared.staging.retire(&self.shared, completed);
        self.shared.readback.collect(&self.shared, completed);
        self.shared.pools.collect(&self.shared.raw, completed);
        self.shared
            .timeline
            .collect_semaphores(&self.shared.raw, completed);
        // The batch that lost the device may still use what its lists bound.
        if !self.is_lost() {
            self.shared.pipelines.collect(completed);
            self.shared.bindings.collect(&self.shared.raw, completed);
            self.shared.collect_chains(completed);
        }
        self.collect_resources(completed)
    }
}
