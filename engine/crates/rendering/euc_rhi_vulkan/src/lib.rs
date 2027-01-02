//! The native Vulkan backend of the RHI (RHI-10, module spec "Task slicing" step 8), over `ash`.
//!
//! RHI-10a builds the base every later slice stands on: the instance (the Vulkan loader opened at
//! run time, the Khronos validation layer when it is installed and asked for), the adapters with
//! the [`euc_rhi::DeviceCaps`] a Vulkan 1.3 device reports, the device with its graphics, async
//! compute and copy queues mapped onto the adapter's queue families, one device timeline of
//! submission serials kept by a timeline semaphore per queue, timeline [`Fence`]s, command lists
//! recorded into pooled command buffers, the validation log and device loss.
//!
//! The types have the shape of `euc_rhi`'s (`Instance`, `Device`, `Queue`, `Fence`,
//! `CommandEncoder`, `CommandList`) and take and return its descriptions, caps and errors, so the
//! conformance suite's instance, device and queue files run against this backend unchanged
//! (`tests/cts`). RHI-10b adds memory (TLSF blocks, buffers, textures, placed resources); RHI-10c
//! the upload staging ring over persistently mapped upload memory ([`StagingRing`]), in-place
//! writes of `DeviceUpload` buffers where the adapter has ReBAR, and the copy commands; RHI-10d
//! the readback ring ([`Readback`]) and in-place reads; RHI-11a image states and the render graph's
//! barriers; RHI-12a views, samplers, bind groups, WGSL as SPIR-V and compute pipelines and passes;
//! RHI-12b render pipelines, passes, draws, and names and markers for frame captures; RHI-12c
//! timestamps, pass timings, and the breadcrumbs and reports of a lost device; RHI-12f window surfaces
//! and the swapchain ([`Surface`], [`Swapchain`]). Ownership between queue families (RHI-11b), the
//! driver's cache on disk and bindless (RHI-12d, RHI-12e) come later; until `euc_rhi::Device` forwards to a native backend, nothing in the engine
//! uses this crate, and `wgpu` stays the backend every game runs on.
//!
//! The device needs Vulkan 1.3 with timeline semaphores, `synchronization2` and dynamic
//! rendering; adapters without them are not listed. Every `unsafe` block names the Vulkan rule it
//! relies on.

mod barriers;
mod binding;
mod breadcrumbs;
mod caps;
mod command;
mod copy;
mod device;
mod instance;
mod labels;
mod log;
mod mapped;
mod memory;
mod pass;
mod pass_timer;
mod pipeline;
mod pool;
mod queue;
mod raster;
mod readback;
mod render_pass;
mod resources;
mod shader;
mod staging;
mod surface;
mod swapchain;
mod timestamps;
mod tlsf;
mod uploads;
mod views;

pub use caps::{plan_queues, QueueFamily, QueuePlan, QueueSlot, MIN_API_VERSION};
pub use command::{CommandEncoder, CommandList};
pub use device::{Device, MemoryHeap};
pub use instance::{Instance, VALIDATION_LAYER};
pub use memory::MemoryStats;
pub use pipeline::PipelineCache;
pub use queue::{Fence, Queue};
pub use readback::{Readback, TextureReadback};
pub use staging::StagingRing;
pub use surface::Surface;
pub use swapchain::{Swapchain, SwapchainImage};
pub use timestamps::TimestampReadback;

/// Every Vulkan adapter on the machine with its caps, for a settings page's GPU probe; empty
/// when the machine has no Vulkan loader or no adapter this backend can use.
pub fn probe() -> Vec<euc_rhi::AdapterInfo> {
    Instance::new(&euc_rhi::InstanceDesc::default())
        .map(|instance| instance.adapters())
        .unwrap_or_default()
}
