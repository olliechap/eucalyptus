//! `euc_rhi`: the render hardware interface, on `wgpu`.
//!
//! `wgpu` is a direct dependency of this crate only; other crates use the types here.
//!
//! - [`Instance`] lists adapters ([`AdapterInfo`], [`DeviceCaps`]) and creates a [`Device`],
//!   headless or for a window ([`Surface`], [`Swapchain`]). [`probe`] lists adapters for a GPU
//!   probe. Without a GPU, [`Device::headless`] falls back to the lavapipe software driver when
//!   it is installed.
//! - Resources are generational handles ([`Buffer`], [`Texture`], [`Sampler`], [`TextureView`],
//!   [`BindGroup`]) made from plain descriptions. Destruction is deferred until the GPU has
//!   finished the work submitted before it.
//! - [`PipelineCache`] builds render and compute pipelines from WGSL, keyed by [`PipelineKey`].
//! - [`CommandEncoder`] records passes, draws (direct, indirect, indirect-count), dispatches,
//!   copies, timestamps and markers into a [`CommandList`] for [`Queue::submit`]. [`Fence`]s are
//!   timeline values mapped to submissions.
//! - [`StagingRing`]: the device's upload staging ([`Device::staging`]); `write_buffer` and
//!   `write_texture` go through it.
//! - Readback: [`Device::read_texture`] ([`TextureData`] as RGBA8 or floats),
//!   [`Device::read_buffer`] and [`Device::read_buffer_async`], whose [`Readback`] is a future.
//!   Copies land in the device's readback ring, pooled chunks retired by the staging ring's rule
//!   ([`Device::readback_stats`]).
//! - Validation: bad handles and wrong calls are skipped and recorded as coded
//!   [`RhiValidationError`]s ([`Device::take_validation_errors`]); recording never panics.
//!
//! The RHI has no UI code. A painter written against `wgpu` itself, such as the studio's `egui`
//! overlay, reaches it through the `wgpu_*` interop calls on [`Device`], [`CommandEncoder`],
//! [`CommandList`] and [`Swapchain`], with the `wgpu` re-exported here so the versions match.

// Only `pso_disk::driver_cache` (loading wgpu's pipeline cache, RHI-05) and, on Windows,
// `dx12_shaders::compiler` (Direct3D 12's compiler and the shaders it made, RHI-54) use `unsafe`;
// they allow it locally.
#![deny(unsafe_code)]

mod binding;
mod caps;
mod command;
mod device;
mod dx12_shaders;
mod enlarge;
mod handle;
mod latency;
mod lost;
pub mod lost_core;
mod page;
mod pass_timer;
mod pipeline;
mod pipeline_batch;
pub mod pipeline_core;
mod placed;
mod pso_disk;
mod query;
mod queue;
mod readback;
pub mod readback_core;
mod resources;
pub mod settings;

/// The fuzz targets' entry points (`engine/fuzz`, RHI-20). Not part of the API.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing {
    /// Decodes `bytes` as a `.mpso` file, as given and with its checksum resealed. Panics only
    /// on a bug.
    pub fn decode_pso_cache(bytes: &[u8]) {
        crate::pso_disk::fuzz_decode(bytes);
    }

    /// Decodes `bytes` as a `.dxbc` file, as given and with its checksum put right. Panics only
    /// on a bug.
    #[cfg(any(feature = "fuzzing", not(target_family = "wasm")))]
    pub fn decode_dx12_shaders(bytes: &[u8]) {
        crate::dx12_shaders::file::fuzz_decode(bytes);
    }

    /// Its seed files, by name.
    #[cfg(any(feature = "fuzzing", not(target_family = "wasm")))]
    pub fn dx12_shader_seeds() -> Vec<(&'static str, Vec<u8>)> {
        crate::dx12_shaders::file::fuzz_seeds()
    }

    /// The seed files, by name.
    pub fn pso_cache_seeds() -> Vec<(&'static str, Vec<u8>)> {
        crate::pso_disk::fuzz_seeds()
    }
}
mod sprites;
mod staging;
pub mod staging_core;
mod staging_memory;
mod swapchain;
pub mod swapchain_core;
mod timed_pass;
pub mod timer_core;
mod types;
mod validation;

use thiserror::Error;

pub use binding::{
    BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, SampleKind, SamplerKind, StorageAccess,
    TextureView, MAX_BINDLESS_TEXTURES,
};
pub use caps::{
    quote as json_quote, AdapterId, AdapterInfo, BackendKind, DeviceCaps, DeviceType, FeatureTier,
    GpuVendor, LatencyBackend,
};
pub use command::{
    AccessScope, BackendRefusal, Barrier, BufferTextureLayout, ColorAttachment, CommandEncoder,
    CommandList, ComputePassDesc, DepthAttachment, EncoderStats, PassMark, PassTimestamps,
    QueueTransfer, RenderPassDesc, SplitPhase, SubresourceRange, TextureRegion, TextureState,
    ViewRef, MAX_MARK_PIPELINES, MAX_PUSH_CONSTANT_BYTES,
};
pub use device::{
    gpu_required, web_profile_requested, web_storage_count_requested, BackendPreference, Buffer,
    Device, DeviceDesc, Dx12Compiler, Instance, InstanceDesc, KeepDx12Shaders, Readback,
    RhiMemoryReport, Sampler, Texture, TextureData, TextureReadback, TimestampReadback,
    DX12_SHADERS_VAR, REQUIRE_GPU_VAR, STORAGE_COUNT_LINE, WEBGPU_STORAGE_PER_STAGE,
    WEB_PROFILE_VAR, WEB_STORAGE_COUNT_VAR,
};
pub use dx12_shaders::Dx12ShaderCacheStats;
pub use enlarge::Enlarger;
/// How the rendering crates say what went wrong when they go on (PLAT-49).
pub use euc_platform::report;
pub use handle::RawHandle;
pub use latency::{
    FallbackLatency, GpuProgress, LatencyProvider, LatencyReport, PacingClock, SystemClock,
    MAX_SLEEP_NS, PACING_MARGIN_NS, POLL_NS,
};
pub use lost::{DeviceLostInfo, LostPass, GPU_CRASH_ATTACHMENT};
pub use lost_core::{PassProgress, BREADCRUMB_SUBMITS};
pub use pipeline::{
    BlendMode, BytecodeSource, BytecodeTarget, ColorTarget, ComputePipelineDesc, ContentHash,
    CullMode, DepthState, FrontFace, GraphicsPipelineDesc, PipelineCache, PipelineCacheStats,
    PipelineDesc, PipelineHandle, PipelineKey, PipelineStatus, PolygonMode, PrimitiveTopology,
    RasterState, ShaderLibrary, ShaderStageRef, StableHasher, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode,
};
pub use pipeline_batch::PipelineBatch;
pub use placed::{
    check_placement, AliasEvent, AliasTracker, Placed, Placement, RhiMemoryBudget, TransientHeap,
    PLACEMENT_ALIGNMENT,
};
pub use pso_disk::{PsoCacheDrop, PsoDiskReport};
pub use query::{GpuTimestamp, TimestampPool};
pub use queue::{Fence, Queue, QueueKind};
pub use readback::{
    publish_readback, ReadbackStats, READBACK_CHUNK_BYTES, READBACK_METRICS, READBACK_TRIM_FRAMES,
};
pub use resources::{GpuBuffer, GpuPipeline, GpuResources, GpuTexture};
pub use settings::{LowLatencyMode, RhiSettings};
pub use sprites::{
    render_offscreen as render_sprites_offscreen, SpriteDraw, SpriteRenderer, SpriteVertex,
};
pub use staging::{
    publish_staging, StagingBacking, StagingDesc, StagingEvent, StagingRing, StagingSlice,
    StagingStats, StagingTextureSlice, STAGING_CHUNK_BYTES, STAGING_DEFAULT_CAP_BYTES,
    STAGING_METRICS, STAGING_MIN_ALIGN, STAGING_TEXTURE_ALIGN, STAGING_TRIM_FRAMES,
};
pub use staging_memory::{StagingTelemetry, StagingTelemetryStats, STAGING_MEMORY_METRICS};
pub use swapchain::{PresentMode, Surface, Swapchain, SwapchainDesc, SwapchainImage};
pub use timed_pass::{
    batch_pass_ms, probe_batches, run_timed_pass, run_timed_pass_headless, start_timed_pass,
    PassClock, TimedPass, TimedPassDesc, TimedPassProbe, FRAME_PIXELS_1080P,
    PROBE_PASSES_PER_SUBMIT,
};
pub use timer_core::{ResolvedPass, CALIBRATION_INTERVAL_NS, MAX_TIMED_PASSES};
pub use types::{
    f16_to_f32, f32_to_f16, ufloat_to_f32, AddressMode, BufferDesc, BufferUsage, CompareFunction,
    FilterMode, Format, FormatClass, IndexFormat, LoadOp, MemoryLocation, SamplerDesc,
    ShaderStages, SharingMode, StoreOp, TextureAspect, TextureCompression, TextureDesc,
    TextureDimension, TextureUsage, TextureViewDesc, ViewDimension,
};
pub use validation::{RhiValidationError, ValidationKind, RECENT_ERRORS};
/// The `wgpu` the interop calls take, for painters such as `egui-wgpu` that must match it.
pub use wgpu;

pub(crate) use device::LayoutStore;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl ClearColor {
    /// Night fill behind the studio panels.
    pub const STUDIO_NIGHT: Self = Self {
        r: 0.047,
        g: 0.055,
        b: 0.071,
        a: 1.0,
    };

    pub fn to_array(self) -> [f64; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Memory class named in out-of-memory errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeapClass {
    DeviceLocal,
    Upload,
    Readback,
}

#[derive(Debug, Error)]
pub enum RhiError {
    #[error("no GPU adapter for the window")]
    NoAdapter,
    #[error("surface: {0}")]
    Surface(String),
    #[error("device: {0}")]
    Device(String),
    #[error("device lost: {0}")]
    DeviceLost(String),
    #[error("out of GPU memory in heap {heap:?} (requested {bytes} bytes)")]
    OutOfMemory { heap: HeapClass, bytes: u64 },
    #[error("feature {0} not supported on this adapter")]
    Unsupported(&'static str),
    #[error("invalid handle {0:?}")]
    InvalidHandle(RawHandle),
    #[error("validation: {0}")]
    Validation(RhiValidationError),
    #[error("surface lost or outdated")]
    SurfaceOutdated,
    #[error("pipeline: {0}")]
    Pipeline(String),
    #[error("readback: {0}")]
    Readback(String),
    #[error("timed out waiting for the GPU")]
    Timeout,
    /// A blocking call on a page (a browser build), where nothing may wait; the text names the
    /// call to use instead (RHI-34).
    #[error("would block the page's thread; use {0}")]
    WouldBlock(&'static str),
}

/// Every adapter on this machine with its caps, for a GPU probe. Empty without a GPU driver.
pub fn probe() -> Vec<AdapterInfo> {
    Instance::new(&InstanceDesc::default())
        .map(|instance| instance.adapters())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_clear_is_dark() {
        let color = ClearColor::STUDIO_NIGHT;
        assert!(color.r < 0.1 && color.g < 0.1 && color.b < 0.12);
        assert_eq!(color.a, 1.0);
        assert_eq!(color.to_array()[3], 1.0);
    }

    #[test]
    fn device_limits_use_the_adapter_when_it_allows_the_defaults() {
        let defaults = wgpu::Limits::default();
        let chosen = device::device_limits(&defaults);
        assert!(chosen.check_limits(&defaults));
        assert!(chosen.max_texture_dimension_2d >= defaults.max_texture_dimension_2d);
        assert!(chosen.max_texture_dimension_2d >= 8192);

        let downlevel = wgpu::Limits::downlevel_webgl2_defaults();
        assert!(!defaults.check_limits(&downlevel));
        let chosen = device::device_limits(&downlevel);
        assert_eq!(
            chosen.max_texture_dimension_2d,
            downlevel.max_texture_dimension_2d
        );
        assert!(chosen.check_limits(&downlevel));
    }
}
