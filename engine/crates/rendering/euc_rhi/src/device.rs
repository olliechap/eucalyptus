//! Instance, adapters and the device: resource creation, uploads, readback and frame pacing.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::binding::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindingResource, BindingType,
    TextureView,
};
use crate::caps::{AdapterId, AdapterInfo, BackendKind, DeviceCaps, DeviceType};
use crate::command::{CommandEncoder, TextureRegion};
use crate::handle::{handle_type, Pool, RawHandle};
use crate::lost::{DeviceLostInfo, LossState};
use crate::pipeline::PipelineCache;
use crate::query::{TimestampEntry, TimestampPool};
use crate::queue::{Fence, InPlace, Queue, QueueKind, Timeline};
use crate::readback::{self, ReadbackRing, ReadbackStats, RingSlice};
use crate::readback_core::{self, TextureRead};
use crate::staging::{self, StagingDesc, StagingRing};
use crate::types::{
    AddressMode, BufferDesc, BufferUsage, FilterMode, Format, FormatClass, MemoryLocation,
    SamplerDesc, TextureAspect, TextureCompression, TextureDesc, TextureDimension, TextureUsage,
    TextureViewDesc, ViewDimension,
};
use crate::validation::{ErrorLog, RhiValidationError, ValidationKind};
use crate::RhiError;

handle_type!(
    /// A GPU buffer.
    Buffer
);
handle_type!(
    /// A GPU texture.
    Texture
);
handle_type!(
    /// A texture sampler.
    Sampler
);

/// Which native API the instance should use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum BackendPreference {
    /// The platform's primary APIs (Vulkan, D3D12, Metal).
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Metal,
    Gl,
    /// A browser's WebGPU only, with no fall back to WebGL2: what a page recovering a lost
    /// WebGPU device asks for, since its canvas cannot give a `webgl2` context any more
    /// (RHI-34). Natively it finds no adapter.
    BrowserWebGpu,
}

impl BackendPreference {
    /// The API `rhi.api` and `--backend` name: `auto`, `vulkan`, `d3d12` (or `dx12`), `metal` or
    /// `gl`.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "auto" => Self::Auto,
            "vulkan" => Self::Vulkan,
            "d3d12" | "dx12" => Self::Dx12,
            "metal" => Self::Metal,
            "gl" => Self::Gl,
            _ => return None,
        })
    }

    /// The backend asked for by name, or `None` for [`Self::Auto`].
    pub fn kind(self) -> Option<BackendKind> {
        Some(match self {
            Self::Auto => return None,
            Self::Vulkan => BackendKind::Vulkan,
            Self::Dx12 => BackendKind::Dx12,
            Self::Metal => BackendKind::Metal,
            Self::Gl => BackendKind::Gl,
            Self::BrowserWebGpu => BackendKind::WebGpu,
        })
    }

    /// The backends the blocking [`Instance::new`] asks for.
    fn backends(self) -> wgpu::Backends {
        // In a browser build (wasm32) a blocking call draws with WebGL2 through wgpu-core. Its
        // futures are ready when made, so the RHI's blocking calls work on the page's one
        // thread, where WebGPU's would wait on the browser forever.
        #[cfg(target_arch = "wasm32")]
        if self == BackendPreference::Auto {
            return wgpu::Backends::GL;
        }
        match self {
            BackendPreference::Auto => wgpu::Backends::all(),
            BackendPreference::Vulkan => wgpu::Backends::VULKAN,
            BackendPreference::Dx12 => wgpu::Backends::DX12,
            BackendPreference::Metal => wgpu::Backends::METAL,
            BackendPreference::Gl => wgpu::Backends::GL,
            BackendPreference::BrowserWebGpu => wgpu::Backends::BROWSER_WEBGPU,
        }
    }

    /// The backends [`Instance::new_async`] asks for in a browser: `Auto` is WebGPU first,
    /// WebGL2 when `navigator.gpu` gives no adapter. Every other preference keeps its own bits,
    /// so Vulkan, D3D12 and Metal find no adapter there.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn browser_backends(self) -> wgpu::Backends {
        match self {
            BackendPreference::Auto => wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL,
            BackendPreference::Vulkan => wgpu::Backends::VULKAN,
            BackendPreference::Dx12 => wgpu::Backends::DX12,
            BackendPreference::Metal => wgpu::Backends::METAL,
            BackendPreference::Gl => wgpu::Backends::GL,
            BackendPreference::BrowserWebGpu => wgpu::Backends::BROWSER_WEBGPU,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct InstanceDesc {
    pub backend: BackendPreference,
    /// Turns on the native API's validation layer when it is installed.
    pub api_validation: bool,
}

/// Settings for a new device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDesc {
    pub label: String,
    /// Frames the CPU may record ahead of the GPU (1 to 3).
    pub max_frames_in_flight: u8,
    /// Asks for BC texture compression when the adapter has it. False makes a device that
    /// refuses BC formats as an adapter without them does, to test a decode fallback.
    pub compressed_textures: bool,
    /// The same for ETC2 and EAC (`texture-compression-etc2`; APIPE-50b).
    pub etc2_textures: bool,
    /// Asks for `rg11b10ufloat-renderable` when the adapter has it. False makes a device without
    /// it, as some WebGPU adapters are, so a test can run post's full-precision TAA history
    /// (POST-30).
    pub rg11b10_renderable: bool,
    /// The `.mpso` file pipelines persist in between runs (RHI-05, `rhi.pso_cache_path`). `None`
    /// keeps them in memory only.
    pub pso_cache: Option<std::path::PathBuf>,
    /// Whether Direct3D 12's compiled shaders are kept between runs (RHI-54,
    /// `rhi.dx12_shader_cache`). Nothing on other APIs.
    pub dx12_shaders: KeepDx12Shaders,
    /// The upload staging ring's cap and backing (RHI-06, `rhi.staging_ring_mb`).
    pub staging: StagingDesc,
    /// Gives a native device a browser's WebGPU profile (RHI-35): only the features WebGPU
    /// defines, without immediates, and exactly its default limits, so tests show on a desktop
    /// driver what a page would refuse. A no-op on a page, whose browser sets the profile.
    /// [`DeviceDesc::for_test`] sets it from [`WEB_PROFILE_VAR`].
    pub web_profile: bool,
    /// Counts pipelines' storage buffers for `xtask web-storage` (VER-42): every new pipeline
    /// writes a [`STORAGE_COUNT_LINE`] to stderr, and under [`Self::web_profile`] the storage
    /// buffers allowed per stage are lifted to this (capped at the adapter's own limit), so a
    /// run counts the pipelines over WebGPU's 8 instead of failing at the first. Without the
    /// profile nothing is lifted and the lines are the native count. Only
    /// [`DeviceDesc::for_test`] sets it, from [`WEB_STORAGE_COUNT_VAR`]; never on a page.
    pub web_profile_storage_per_stage: Option<u32>,
}

impl DeviceDesc {
    /// The default description for a test device: [`WEB_PROFILE_VAR`] set to `1` turns on
    /// [`Self::web_profile`], and [`DX12_SHADERS_VAR`] keeps Direct3D 12's shaders. Only test devices and xtask read the variable.
    pub fn for_test() -> Self {
        Self {
            dx12_shaders: std::env::var_os(DX12_SHADERS_VAR).map_or(
                KeepDx12Shaders::No,
                |folder| KeepDx12Shaders::ForTests {
                    folder: folder.into(),
                    marker: false,
                },
            ),
            web_profile: web_profile_requested(),
            web_profile_storage_per_stage: web_storage_count_requested(),
            ..Self::default()
        }
    }
}

impl Default for DeviceDesc {
    fn default() -> Self {
        Self {
            label: "euc_rhi".into(),
            max_frames_in_flight: 2,
            compressed_textures: true,
            etc2_textures: true,
            rg11b10_renderable: true,
            pso_cache: None,
            dx12_shaders: KeepDx12Shaders::No,
            staging: StagingDesc::default(),
            web_profile: false,
            web_profile_storage_per_stage: None,
        }
    }
}

/// Whether a device keeps Direct3D 12's compiled shaders between runs (RHI-54). It does so only
/// with `D3DCompile` as the compiler and without the API's own validation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KeepDx12Shaders {
    #[default]
    No,
    /// In release builds, beside [`DeviceDesc::pso_cache`]. A debug build keeps `wgpu`'s own checks, some of which it makes at each
    /// draw and only for shaders it compiled.
    Yes,
    /// In every build and in this folder, a file for each kind of device, for tests. Closing the
    /// device then waits until all are kept, and writes how many were used to stderr.
    ForTests {
        folder: std::path::PathBuf,
        /// Drop the file when the last device that used it never drew, as a game does. A run of
        /// tests, some of which lose their device, keeps it.
        marker: bool,
    },
}

/// How an instance compiles Direct3D 12's shaders, for [`crate::dx12_shaders`].
#[derive(Clone, Copy, Default)]
struct Dx12Facts {
    /// It compiles with `D3DCompile` and makes no validation of its own.
    keeps: bool,
    debug: bool,
}

/// What compiles shaders for Direct3D 12 (RHI-55). It is most of what a first start costs there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dx12Compiler {
    /// `D3DCompile`, which every Windows has.
    D3dCompile,
    /// Microsoft's newer compiler, from the `dxcompiler.dll` at this full path.
    Dxc(String),
}

impl Dx12Compiler {
    /// The newer compiler's file name.
    pub const DXC_FILE: &'static str = "dxcompiler.dll";

    /// The newer compiler when its file is in `dir`, the program's own folder. It is looked for
    /// nowhere else: by its bare name Windows would also take one from the player's PATH.
    fn in_folder(dir: Option<&std::path::Path>) -> Self {
        dir.map(|dir| dir.join(Self::DXC_FILE))
            .filter(|path| path.is_absolute() && path.is_file())
            .and_then(|path| path.to_str().map(|p| Self::Dxc(p.to_string())))
            .unwrap_or(Self::D3dCompile)
    }

    fn beside_program() -> Self {
        let program = std::env::current_exe().ok();
        Self::in_folder(program.as_deref().and_then(|p| p.parent()))
    }

    fn to_wgpu(&self) -> wgpu::Dx12Compiler {
        match self {
            Self::D3dCompile => wgpu::Dx12Compiler::Fxc,
            Self::Dxc(path) => wgpu::Dx12Compiler::DynamicDxc {
                dxc_path: path.clone(),
            },
        }
    }
}

impl std::fmt::Display for Dx12Compiler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::D3dCompile => f.write_str("D3DCompile"),
            Self::Dxc(path) => f.write_str(path),
        }
    }
}

/// The backend instance and the adapters it found.
pub struct Instance {
    raw: wgpu::Instance,
    adapters: Vec<wgpu::Adapter>,
    dx12_compiler: Dx12Compiler,
    dx12: Dx12Facts,
}

fn raw_instance_desc(
    desc: &InstanceDesc,
    backends: wgpu::Backends,
    dx12_compiler: &Dx12Compiler,
) -> wgpu::InstanceDescriptor {
    let mut raw_desc = wgpu::InstanceDescriptor::new_without_display_handle();
    raw_desc.backend_options.dx12.shader_compiler = dx12_compiler.to_wgpu();
    raw_desc.backends = backends;
    if desc.api_validation {
        raw_desc.flags |= wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::DEBUG;
    }
    raw_desc
}

impl Instance {
    /// Creates the instance and lists adapters. In a browser (wasm32) `Auto` is WebGL2 here:
    /// only [`Instance::new_async`] can ask `navigator.gpu` for WebGPU.
    pub fn new(desc: &InstanceDesc) -> Result<Instance, RhiError> {
        let backends = desc.backend.backends();
        let open = |compiler: Dx12Compiler| {
            let raw_desc = raw_instance_desc(desc, backends, &compiler);
            let debug = raw_desc.flags.contains(wgpu::InstanceFlags::DEBUG);
            let raw = wgpu::Instance::new(raw_desc);
            let adapters = pollster::block_on(raw.enumerate_adapters(backends));
            Instance {
                raw,
                adapters,
                dx12: Dx12Facts {
                    keeps: compiler == Dx12Compiler::D3dCompile && !desc.api_validation,
                    debug,
                },
                dx12_compiler: compiler,
            }
        };
        let instance = open(Dx12Compiler::beside_program());
        // A `dxcompiler.dll` that does not load takes all of Direct3D 12 with it.
        if cfg!(windows)
            && instance.dx12_compiler != Dx12Compiler::D3dCompile
            && backends.contains(wgpu::Backends::DX12)
            && !instance
                .adapters
                .iter()
                .any(|a| a.get_info().backend == wgpu::Backend::Dx12)
        {
            return Ok(open(Dx12Compiler::D3dCompile));
        }
        Ok(instance)
    }

    /// What compiles this instance's Direct3D 12 shaders; it says nothing about other APIs.
    pub fn dx12_compiler(&self) -> &Dx12Compiler {
        &self.dx12_compiler
    }

    /// Creates the instance and lists its adapters without blocking. Off the web it is
    /// [`Instance::new`].
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn new_async(desc: &InstanceDesc) -> Result<Instance, RhiError> {
        Self::new(desc)
    }

    /// Creates the instance and lists its adapters without blocking. In a browser `Auto` asks
    /// for WebGPU when `navigator.gpu` gives an adapter, which is then listed, and for WebGL2
    /// otherwise, whose adapter comes with a surface ([`Instance::adapter_for_surface_async`]).
    #[cfg(target_arch = "wasm32")]
    pub async fn new_async(desc: &InstanceDesc) -> Result<Instance, RhiError> {
        let backends = desc.backend.browser_backends();
        // Not used on a page.
        let dx12_compiler = Dx12Compiler::D3dCompile;
        // Drops WebGPU when `navigator.gpu` is missing or gives no adapter, as Chrome does on
        // Linux without a supported driver.
        // `BrowserWebGpu` asks for WebGPU alone, without the detection that would drop it.
        let raw = if desc.backend == BackendPreference::BrowserWebGpu {
            wgpu::Instance::new(raw_instance_desc(desc, backends, &dx12_compiler))
        } else {
            wgpu::util::new_instance_with_webgpu_detection(raw_instance_desc(
                desc,
                backends,
                &dx12_compiler,
            ))
            .await
        };
        // WebGPU lists the adapter `navigator.gpu.requestAdapter()` gives; WebGL2 lists none
        // before a surface exists.
        let adapters = raw.enumerate_adapters(backends).await;
        Ok(Instance {
            raw,
            adapters,
            dx12_compiler,
            dx12: Dx12Facts::default(),
        })
    }

    /// Every adapter, in the order [`AdapterId`] numbers them.
    pub fn adapters(&self) -> Vec<AdapterInfo> {
        self.adapters
            .iter()
            .enumerate()
            .map(|(i, adapter)| AdapterInfo::from_wgpu(AdapterId(i as u32), adapter))
            .collect()
    }

    /// The adapter a game would pick: discrete, then integrated, then anything, then software.
    pub fn best_adapter(&self) -> Option<AdapterId> {
        let backend = |info: &AdapterInfo| match info.backend {
            BackendKind::Vulkan | BackendKind::Dx12 | BackendKind::Metal => 0,
            _ => 1,
        };
        self.adapters()
            .into_iter()
            .min_by_key(|info| (speed_rank(info.device_type), backend(info), info.id.0))
            .map(|info| info.id)
    }

    /// The best adapter that can present to `surface`. In a browser (wasm32) the WebGL2 adapter
    /// comes from the canvas, so it is asked for here, with the surface, and listed.
    pub fn adapter_for_surface(&mut self, surface: &crate::Surface) -> Option<AdapterId> {
        #[cfg(target_arch = "wasm32")]
        if self.adapters.is_empty() {
            let adapter =
                pollster::block_on(self.raw.request_adapter(&wgpu::RequestAdapterOptions {
                    compatible_surface: Some(surface.raw()),
                    ..Default::default()
                }))
                .ok()?;
            self.adapters.push(adapter);
        }
        self.rank_for_surface(surface)
    }

    /// [`Instance::adapter_for_surface`] without blocking. Off the web it is that call.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn adapter_for_surface_async(
        &mut self,
        surface: &crate::Surface,
    ) -> Option<AdapterId> {
        self.adapter_for_surface(surface)
    }

    /// [`Instance::adapter_for_surface`] without blocking: in a browser with no adapter listed
    /// yet (WebGL2), it awaits one for the surface.
    #[cfg(target_arch = "wasm32")]
    pub async fn adapter_for_surface_async(
        &mut self,
        surface: &crate::Surface,
    ) -> Option<AdapterId> {
        if self.adapters.is_empty() {
            let adapter = self
                .raw
                .request_adapter(&wgpu::RequestAdapterOptions {
                    compatible_surface: Some(surface.raw()),
                    ..Default::default()
                })
                .await
                .ok()?;
            self.adapters.push(adapter);
        }
        self.rank_for_surface(surface)
    }

    /// The best listed adapter that can present to `surface`: hardware before software, native
    /// APIs before GL, a card of its own before one built into the processor.
    fn rank_for_surface(&self, surface: &crate::Surface) -> Option<AdapterId> {
        self.adapters_for_surface(surface, BackendPreference::Auto)
            .first()
            .map(|info| info.id)
    }

    /// Every listed adapter that can present to `surface`, best first: those of the API `prefer`
    /// names, then the rest, each hardware before software, native APIs before GL, and a card of
    /// its own before one built into the processor (a laptop often has both, RHI-59). So a caller
    /// whose first choice cannot start a device goes on down the list (RHI-50).
    pub fn adapters_for_surface(
        &self,
        surface: &crate::Surface,
        prefer: BackendPreference,
    ) -> Vec<AdapterInfo> {
        let mut found = self.adapters();
        found.retain(|info| self.adapters[info.id.0 as usize].is_surface_supported(surface.raw()));
        rank_adapters(&mut found, prefer);
        found
    }

    pub fn create_device(&self, adapter: AdapterId, desc: &DeviceDesc) -> Result<Device, RhiError> {
        let adapter = self
            .adapters
            .get(adapter.0 as usize)
            .ok_or(RhiError::NoAdapter)?
            .clone();
        Device::from_adapter(self.raw.clone(), adapter, desc, self.dx12)
    }

    /// [`Instance::create_device`] without blocking: awaits the device and its queue, which a
    /// browser's WebGPU gives only once its task queue runs.
    pub async fn create_device_async(
        &self,
        adapter: AdapterId,
        desc: &DeviceDesc,
    ) -> Result<Device, RhiError> {
        let adapter = self
            .adapters
            .get(adapter.0 as usize)
            .ok_or(RhiError::NoAdapter)?
            .clone();
        let (device, queue) = request_device(&adapter, desc, self.dx12).await?;
        Ok(Device::build(
            self.raw.clone(),
            adapter,
            device,
            queue,
            desc,
            self.dx12,
        ))
    }

    /// A surface for a window, to create a [`crate::Swapchain`] on.
    pub fn create_surface<W>(&self, window: Arc<W>) -> Result<crate::Surface, RhiError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        self.raw
            .create_surface(window)
            .map(crate::Surface::new)
            .map_err(|err| RhiError::Surface(err.to_string()))
    }
}

/// How fast an adapter of this type is likely to be, the fastest first.
fn speed_rank(device_type: DeviceType) -> u8 {
    match device_type {
        DeviceType::Discrete => 0,
        DeviceType::Integrated => 1,
        DeviceType::Virtual | DeviceType::Other => 2,
        DeviceType::Cpu => 3,
    }
}

/// Sorts `found` best first, for [`Instance::adapters_for_surface`].
fn rank_adapters(found: &mut [AdapterInfo], prefer: BackendPreference) {
    found.sort_by_key(|info| {
        (
            prefer.kind().is_some_and(|kind| info.backend != kind),
            info.device_type == DeviceType::Cpu,
            info.backend == BackendKind::Gl,
            speed_rank(info.device_type),
            info.id.0,
        )
    });
}

/// Optional features the device turns on when the adapter has them.
fn wanted_features() -> wgpu::Features {
    wgpu::Features::TIMESTAMP_QUERY
        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES
        | wgpu::Features::INDIRECT_FIRST_INSTANCE
        | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
        | wgpu::Features::IMMEDIATES
        | wgpu::Features::POLYGON_MODE_LINE
        | wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::TEXTURE_COMPRESSION_ETC2
        | wgpu::Features::TEXTURE_COMPRESSION_ASTC
        | wgpu::Features::FLOAT32_FILTERABLE
        | wgpu::Features::TEXTURE_BINDING_ARRAY
        | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
        | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | wgpu::Features::RG11B10UFLOAT_RENDERABLE
        | wgpu::Features::CLEAR_TEXTURE
        | wgpu::Features::PIPELINE_CACHE
}

/// Limits for a new device.
///
/// `Limits::downlevel_webgl2_defaults` caps `max_texture_dimension_2d` at 2048.
/// A 2560×1600 window then panics in `Surface::configure`. When the adapter
/// supports [`wgpu::Limits::default`], request those or the adapter's higher
/// values. Otherwise request the adapter's own limits.
pub(crate) fn device_limits(supported: &wgpu::Limits) -> wgpu::Limits {
    let defaults = wgpu::Limits::default();
    if defaults.check_limits(supported) {
        defaults.or_better_values_from(supported)
    } else {
        supported.clone()
    }
}

/// The features and limits a device asks for: `features` and [`device_limits`] natively, or
/// with `web` (RHI-35, [`WEB_PROFILE_VAR`]) only the features WebGPU defines, without
/// immediates, and exactly its default
/// limits. An adapter below those defaults keeps its own limits, as a browser's would.
///
/// `storage_per_stage` (VER-42, [`DeviceDesc::web_profile_storage_per_stage`]) lifts the
/// storage buffers per stage under the profile to that many, never past the adapter's own.
pub(crate) fn profile(
    features: wgpu::Features,
    supported: &wgpu::Limits,
    web: bool,
    storage_per_stage: Option<u32>,
) -> (wgpu::Features, wgpu::Limits) {
    if !web {
        return (features, device_limits(supported));
    }
    let defaults = wgpu::Limits::default();
    let mut limits = if defaults.check_limits(supported) {
        defaults
    } else {
        supported.clone()
    };
    if let Some(lifted) = storage_per_stage {
        limits.max_storage_buffers_per_shader_stage = lifted
            .min(supported.max_storage_buffers_per_shader_stage)
            .max(limits.max_storage_buffers_per_shader_stage);
    }
    // `wgpu` counts immediates as a WebGPU feature (a proposal); no browser ships it yet.
    let web = wgpu::Features::all_webgpu_mask() - wgpu::Features::IMMEDIATES;
    (features & web, limits)
}

/// The storage buffers per stage a page gets on `supported`: the profile's limit without a
/// lifted count (VER-42), which [`DeviceCaps`] reports whatever the wgpu device was given.
pub(crate) fn page_storage_per_stage(supported: &wgpu::Limits) -> u32 {
    profile(wgpu::Features::empty(), supported, true, None)
        .1
        .max_storage_buffers_per_shader_stage
}

/// Where a device on `adapter` keeps Direct3D 12's compiled shaders, if it does (RHI-54).
fn dx12_shaders(
    adapter: &wgpu::Adapter,
    desc: &DeviceDesc,
    dx12: Dx12Facts,
) -> Option<crate::dx12_shaders::Ask> {
    let release = !cfg!(debug_assertions) && !dx12.debug;
    let (path, all, marker) = match &desc.dx12_shaders {
        KeepDx12Shaders::Yes if release => {
            (desc.pso_cache.as_ref()?.with_extension("dxbc"), false, true)
        }
        KeepDx12Shaders::ForTests { folder, marker } => {
            (folder.join("pipelines.dxbc"), true, *marker)
        }
        KeepDx12Shaders::Yes | KeepDx12Shaders::No => return None,
    };
    let wanted = cfg!(windows)
        && dx12.keeps
        && !desc.web_profile
        && adapter.get_info().backend == wgpu::Backend::Dx12
        && adapter
            .features()
            .contains(wgpu::Features::PASSTHROUGH_SHADERS);
    wanted.then(|| crate::dx12_shaders::Ask {
        path,
        debug: dx12.debug,
        downlevel: adapter.get_downlevel_capabilities().flags,
        all,
        marker,
    })
}

/// Asks `adapter` for a device and its queue with the wanted features and limits. A browser's
/// WebGPU answers only once its task queue runs, so the page awaits this; native backends
/// answer at once.
async fn request_device(
    adapter: &wgpu::Adapter,
    desc: &DeviceDesc,
    dx12: Dx12Facts,
) -> Result<(wgpu::Device, wgpu::Queue), RhiError> {
    let mut features = adapter.features() & wanted_features();
    if !desc.compressed_textures {
        features.remove(wgpu::Features::TEXTURE_COMPRESSION_BC);
    }
    if !desc.etc2_textures {
        features.remove(wgpu::Features::TEXTURE_COMPRESSION_ETC2);
    }
    if !desc.rg11b10_renderable {
        features.remove(wgpu::Features::RG11B10UFLOAT_RENDERABLE);
    }
    let web = desc.web_profile && !cfg!(target_arch = "wasm32");
    let (features, limits) = profile(
        features,
        &adapter.limits(),
        web,
        desc.web_profile_storage_per_stage,
    );
    // Asked for only where kept shaders are used (RHI-54).
    let features = if dx12_shaders(adapter, desc, dx12).is_some() {
        features | wgpu::Features::PASSTHROUGH_SHADERS
    } else {
        features
    };
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some(&desc.label),
            required_features: features,
            required_limits: limits,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            default_queue: wgpu::QueueDescriptor {
                label: Some(&desc.label),
            },
        })
        .await
        .map_err(|err| RhiError::Device(err.to_string()))
}

// ---------- Resource tables ----------

pub(crate) struct BufferEntry {
    raw: wgpu::Buffer,
    desc: BufferDesc,
}

pub(crate) struct TextureEntry {
    raw: wgpu::Texture,
    desc: TextureDesc,
    /// The whole-texture view bind groups use; `None` for a texture whose usage allows no view,
    /// such as a copy-only one (POST-32).
    view: Option<wgpu::TextureView>,
    /// Single-mip, single-layer views made for render pass attachments, by (mip, layer), kept
    /// with the texture so a pass that targets it again makes no view (RHI-32).
    attachment_views: Vec<(u32, u32, wgpu::TextureView)>,
    /// Owned by a swapchain, not by this device.
    external: bool,
}

struct ViewEntry {
    raw: wgpu::TextureView,
    texture: Texture,
}

#[derive(Default)]
struct Resources {
    buffers: Pool<BufferEntry>,
    textures: Pool<TextureEntry>,
    samplers: Pool<(wgpu::Sampler, SamplerDesc)>,
    views: Pool<ViewEntry>,
    bind_groups: Pool<wgpu::BindGroup>,
    timestamps: Pool<TimestampEntry>,
    /// Transient heaps by size (RHI-10b): on `wgpu` only their bounds, since what is placed in
    /// them is a dedicated resource.
    heaps: Pool<u64>,
    /// Textures and buffers this device has created, external textures excepted.
    textures_created: u64,
    buffers_created: u64,
}

#[derive(Clone, Copy, Debug)]
enum Retired {
    Buffer(RawHandle),
    Texture(RawHandle),
    Sampler(RawHandle),
    View(RawHandle),
    BindGroup(RawHandle),
    Timestamps(RawHandle),
    Heap(RawHandle),
}

/// Layouts by handle; identical descriptions share one handle.
#[derive(Default)]
pub(crate) struct LayoutStore {
    layouts: Mutex<Vec<(BindGroupLayoutDesc, wgpu::BindGroupLayout)>>,
}

impl LayoutStore {
    pub(crate) fn get(&self, handle: BindGroupLayout) -> Option<wgpu::BindGroupLayout> {
        let raw = handle.raw();
        self.layouts
            .lock()
            .ok()?
            .get(raw.index as usize)
            .filter(|_| raw.generation == 1)
            .map(|(_, layout)| layout.clone())
    }

    pub(crate) fn desc(&self, handle: BindGroupLayout) -> Option<BindGroupLayoutDesc> {
        let raw = handle.raw();
        self.layouts
            .lock()
            .ok()?
            .get(raw.index as usize)
            .filter(|_| raw.generation == 1)
            .map(|(desc, _)| desc.clone())
    }

    fn len(&self) -> usize {
        self.layouts.lock().map(|l| l.len()).unwrap_or(0)
    }
}

/// GPU memory and object counts, from the device's own tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RhiMemoryReport {
    pub buffers: u32,
    pub buffer_bytes: u64,
    pub textures: u32,
    pub texture_bytes: u64,
    pub samplers: u32,
    pub views: u32,
    pub bind_groups: u32,
    pub bind_group_layouts: u32,
    pub pipelines: u32,
    /// Destroyed resources waiting for the GPU to finish with them.
    pub pending_destroy: u32,
    /// Upload staging alive (pooled plus dedicated chunks; not in `buffers`).
    pub staging_bytes: u64,
    /// Upload staging the GPU has not finished reading.
    pub staging_in_flight_bytes: u64,
    /// Readback chunks alive (pooled plus dedicated; not in `buffers`).
    pub readback_bytes: u64,
    /// Readback chunks closed and not yet retired.
    pub readback_in_flight_bytes: u64,
    /// Textures created since the device was made (external textures excepted); flat while
    /// nothing allocates.
    pub textures_created: u64,
    /// Buffers created since the device was made, staging and readback chunks excepted.
    pub buffers_created: u64,
}

/// A texture read back to the CPU, rows tightly packed.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub bytes: Vec<u8>,
}

impl TextureData {
    fn texel_bytes(&self) -> usize {
        self.format.block_bytes() as usize
    }

    /// Every texel as four floats: unorm formats in 0..1, float formats as stored (the packed
    /// `Rg11b10Ufloat` and `Rgb10a2Unorm` too), unsigned integers converted, depth in `x`.
    /// Missing channels are 0, alpha 1. None for compressed formats and any other packed one.
    pub fn to_f32(&self) -> Option<Vec<[f32; 4]>> {
        let stride = self.texel_bytes();
        let channels = self.format.channels() as usize;
        let class = self.format.class();
        if class == FormatClass::Compressed {
            return None;
        }
        if class == FormatClass::Packed {
            if !matches!(self.format, Format::Rg11b10Ufloat | Format::Rgb10a2Unorm) {
                return None;
            }
            return Some(
                self.bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|t| {
                        let v = u32::from_le_bytes(*t);
                        match self.format {
                            Format::Rg11b10Ufloat => [
                                crate::types::ufloat_to_f32(v & 0x7ff, 6),
                                crate::types::ufloat_to_f32((v >> 11) & 0x7ff, 6),
                                crate::types::ufloat_to_f32(v >> 22, 5),
                                1.0,
                            ],
                            // Rgb10a2Unorm, the only other packed format above.
                            _ => [
                                (v & 0x3ff) as f32 / 1023.0,
                                ((v >> 10) & 0x3ff) as f32 / 1023.0,
                                ((v >> 20) & 0x3ff) as f32 / 1023.0,
                                (v >> 30) as f32 / 3.0,
                            ],
                        }
                    })
                    .collect(),
            );
        }
        let mut out = Vec::with_capacity(self.bytes.len() / stride.max(1));
        for texel in self.bytes.chunks_exact(stride) {
            let mut value = [0.0, 0.0, 0.0, 1.0];
            for (c, slot) in value.iter_mut().enumerate().take(channels) {
                *slot = match class {
                    FormatClass::Unorm8 => f32::from(texel[c]) / 255.0,
                    FormatClass::Float16 => crate::types::f16_to_f32(u16::from_le_bytes([
                        texel[c * 2],
                        texel[c * 2 + 1],
                    ])),
                    FormatClass::Float32 | FormatClass::Depth => {
                        if self.format == Format::Depth16Unorm {
                            f32::from(u16::from_le_bytes([texel[0], texel[1]])) / 65535.0
                        } else {
                            f32::from_le_bytes([
                                texel[c * 4],
                                texel[c * 4 + 1],
                                texel[c * 4 + 2],
                                texel[c * 4 + 3],
                            ])
                        }
                    }
                    FormatClass::Uint => {
                        if self.format == Format::R16Uint {
                            f32::from(u16::from_le_bytes([texel[0], texel[1]]))
                        } else {
                            u32::from_le_bytes([
                                texel[c * 4],
                                texel[c * 4 + 1],
                                texel[c * 4 + 2],
                                texel[c * 4 + 3],
                            ]) as f32
                        }
                    }
                    FormatClass::Packed | FormatClass::Compressed => 0.0,
                };
            }
            if matches!(self.format, Format::Bgra8Unorm | Format::Bgra8UnormSrgb) {
                value.swap(0, 2);
            }
            out.push(value);
        }
        Some(out)
    }

    /// Every texel as RGBA bytes. 8-bit formats copy (BGRA swizzles); float formats clamp to
    /// 0..1 and scale.
    pub fn to_rgba8(&self) -> Option<Vec<u8>> {
        if self.format.class() == FormatClass::Unorm8 && self.format.channels() == 4 {
            let mut out = self.bytes.clone();
            if matches!(self.format, Format::Bgra8Unorm | Format::Bgra8UnormSrgb) {
                for texel in out.as_chunks_mut::<4>().0 {
                    texel.swap(0, 2);
                }
            }
            return Some(out);
        }
        let floats = self.to_f32()?;
        Some(
            floats
                .iter()
                .flat_map(|t| t.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
                .collect(),
        )
    }

    /// Unsigned-integer texels, `channels()` values each.
    pub fn to_u32(&self) -> Option<Vec<u32>> {
        if self.format.class() != FormatClass::Uint {
            return None;
        }
        if self.format == Format::R16Uint {
            let texels = self.bytes.as_chunks::<2>().0;
            return Some(
                texels
                    .iter()
                    .map(|b| u32::from(u16::from_le_bytes(*b)))
                    .collect(),
            );
        }
        Some(
            self.bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect(),
        )
    }

    /// The texel at `(x, y)` as four floats.
    pub fn texel(&self, x: u32, y: u32) -> Option<[f32; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let stride = self.texel_bytes();
        let start = (y as usize * self.width as usize + x as usize) * stride;
        let single = TextureData {
            width: 1,
            height: 1,
            format: self.format,
            bytes: self.bytes.get(start..start + stride)?.to_vec(),
        };
        single.to_f32().and_then(|v| v.first().copied())
    }
}

/// A buffer copy the GPU fills later; take it with [`Readback::try_take`], or await it: it is a
/// [`std::future::Future`] that resolves once its serial has completed and the device has been
/// polled ([`Device::poll`], `end_frame`, `wait_idle` or a wait). Dropping it untaken releases its
/// slice of the readback ring, or cancels the map of a buffer read in place.
pub struct Readback {
    source: ReadSource,
    /// The read's range in its buffer: its ring slice, or, for a readback buffer mapped in
    /// place, the read rounded out to `wgpu`'s 8-byte map alignment.
    offset: u64,
    size: u64,
    /// Bytes at the front of the range that are not the caller's.
    skip: usize,
    serial: u64,
    /// For a read recorded in a command list (RHI-26): its list's serial once submitted,
    /// [`readback_core::READ_UNSUBMITTED`] before, [`readback_core::READ_ABANDONED`] if it never
    /// will be.
    in_stream: Option<Arc<AtomicU64>>,
    done: bool,
    /// Its waker's key, while it has one.
    key: Option<u64>,
    loss: Arc<LossState>,
}

enum ReadSource {
    /// A slice of the readback ring.
    Ring {
        ring: Arc<ReadbackRing>,
        slice: RingSlice,
    },
    /// A `MemoryLocation::Readback` buffer mapped in place; its callback fills `state`.
    InPlace {
        buffer: wgpu::Buffer,
        state: Arc<Mutex<Option<Result<(), String>>>>,
        key: u64,
        /// The device's buffers read in place, which this read leaves when taken or dropped
        /// (RHI-27).
        reading: Arc<Mutex<InPlace>>,
    },
}

impl Readback {
    /// The bytes, once the GPU has finished; `None` while it has not, and after the first
    /// `Some`. Call [`Device::poll`] (or [`Device::end_frame`]) between tries. Once the device
    /// is lost, a read not yet taken gives `Err(RhiError::DeviceLost)`.
    pub fn try_take(&mut self) -> Option<Result<Vec<u8>, RhiError>> {
        if self.done {
            return None;
        }
        // From the loss on, a read not yet taken has nothing trustworthy to give.
        if self.loss.is_lost() {
            if let ReadSource::InPlace { buffer, .. } = &self.source {
                buffer.unmap();
            }
            self.finish();
            return Some(Err(RhiError::DeviceLost(self.loss.reason())));
        }
        if self.abandoned() {
            self.finish();
            return Some(Err(RhiError::Readback(
                "its command list was dropped or refused before it was submitted".into(),
            )));
        }
        let result = match &self.source {
            ReadSource::Ring { slice, .. } => match slice.gpu.map.load(Ordering::Acquire) {
                readback::MAP_OK => {
                    let range = self.offset..self.offset + self.size;
                    match slice.gpu.buffer.slice(range).get_mapped_range() {
                        Ok(view) => Ok(view[self.skip..].to_vec()),
                        Err(err) => Err(RhiError::Readback(err.to_string())),
                    }
                }
                readback::MAP_FAILED => Err(RhiError::Readback("the map failed".into())),
                _ => return None,
            },
            ReadSource::InPlace { buffer, state, .. } => {
                let landed = state.lock().ok().and_then(|mut s| s.take());
                match landed {
                    Some(Ok(())) => {
                        let range = self.offset..self.offset + self.size;
                        let bytes = match buffer.slice(range).get_mapped_range() {
                            Ok(view) => Ok(view[self.skip..].to_vec()),
                            Err(err) => Err(RhiError::Readback(err.to_string())),
                        };
                        buffer.unmap();
                        bytes
                    }
                    Some(Err(err)) => Err(RhiError::Readback(err)),
                    None => return None,
                }
            }
        };
        self.finish();
        Some(result)
    }

    /// Marks the read taken: releases its ring slice (the last one unmaps the chunk) and its
    /// waker.
    fn finish(&mut self) {
        self.done = true;
        if let Some(key) = self.key.take() {
            self.loss.wakers.remove(key);
        }
        match &self.source {
            ReadSource::Ring { ring, slice } => ring.release(slice.chunk, slice.generation),
            ReadSource::InPlace {
                buffer, reading, ..
            } => {
                reading
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .reading
                    .remove(buffer);
            }
        }
    }

    /// The timeline serial the copy was submitted with. For a read recorded with
    /// [`crate::CommandEncoder::read_buffer`] or `read_timestamps`, 0 until its list is
    /// submitted, and 0 if the list was dropped or refused.
    pub fn serial(&self) -> u64 {
        match &self.in_stream {
            None => self.serial,
            Some(cell) => match cell.load(Ordering::Acquire) {
                readback_core::READ_ABANDONED => 0,
                serial => serial,
            },
        }
    }

    fn abandoned(&self) -> bool {
        self.in_stream
            .as_ref()
            .is_some_and(|cell| cell.load(Ordering::Acquire) == readback_core::READ_ABANDONED)
    }

    /// Blocks until the bytes are ready. A read recorded in a command list that has not been
    /// submitted yet is refused with a validation error instead of waiting forever.
    pub fn wait(mut self, device: &Device) -> Result<Vec<u8>, RhiError> {
        device.alive()?;
        // On a page the map callback runs only when the page's task queue does (RHI-34).
        if device.page().on_page() {
            return Err(device.page().refuse(
                "Readback::wait (read_buffer, read_texture, read_timestamps)",
                "the async read and Readback::try_take after Device::poll",
            ));
        }
        if self.abandoned() {
            return self.try_take().unwrap_or(Err(RhiError::Timeout));
        }
        let serial = self.serial();
        if self.in_stream.is_some() {
            if serial == readback_core::READ_UNSUBMITTED {
                return Err(validation(
                    "wait on a read whose command list has not been submitted".to_string(),
                ));
            }
            // Its chunk maps only once every list with a read in it is submitted or dropped.
            if let ReadSource::Ring { ring, slice } = &self.source
                && ring.owed(slice.chunk, slice.generation)
            {
                return Err(validation(
                    "wait on a read that shares its readback chunk with a read in a list not \
                     submitted yet; submit or drop that list first"
                        .to_string(),
                ));
            }
        }
        device.shared.timeline.wait(serial, None)?;
        for _ in 0..1000 {
            device.poll();
            if let Some(result) = self.try_take() {
                return result;
            }
            std::thread::yield_now();
        }
        Err(RhiError::Timeout)
    }
}

impl std::future::Future for Readback {
    type Output = Result<Vec<u8>, RhiError>;

    /// `Pending` until [`Readback::try_take`] would give `Some`; the chunk's map callback (or a
    /// device loss) wakes the newest waker. A poll after `Ready` gives an error. A map callback can
    /// run inside a submit, so the waker must only schedule its task, as every mainstream
    /// executor's does, never poll it inline.
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        if this.done {
            return std::task::Poll::Ready(Err(RhiError::Readback("already taken".into())));
        }
        let (key, chunk) = match &this.source {
            ReadSource::Ring { slice, .. } => (
                *this.key.get_or_insert_with(|| this.loss.wakers.key()),
                slice.chunk,
            ),
            ReadSource::InPlace { key, .. } => (*this.key.insert(*key), readback_core::IN_PLACE),
        };
        // Registered before the check, so a callback between the two still wakes it.
        this.loss.wakers.register(key, chunk, cx.waker());
        match this.try_take() {
            Some(result) => std::task::Poll::Ready(result),
            None => std::task::Poll::Pending,
        }
    }
}

/// A texture's texels on their way to the CPU ([`Device::read_texture_async`], VER-40): a
/// [`Readback`] of its padded rows, which it packs tightly when taken.
pub struct TextureReadback {
    readback: Readback,
    read: TextureRead,
}

impl TextureReadback {
    /// The texels, once the GPU has finished; `None` while it has not, and after the first
    /// `Some`. Once the device is lost, a read not yet taken gives `Err(RhiError::DeviceLost)`.
    pub fn try_take(&mut self) -> Option<Result<TextureData, RhiError>> {
        let mapped = self.readback.try_take()?;
        Some(mapped.map(|mapped| self.read.pack(&mapped)))
    }

    /// The timeline serial the copy was submitted with.
    pub fn serial(&self) -> u64 {
        self.readback.serial()
    }

    /// Blocks until the texels are ready; a page refuses, as [`Readback::wait`] does.
    pub fn wait(self, device: &Device) -> Result<TextureData, RhiError> {
        let mapped = self.readback.wait(device)?;
        Ok(self.read.pack(&mapped))
    }
}

impl std::future::Future for TextureReadback {
    type Output = Result<TextureData, RhiError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        std::pin::Pin::new(&mut this.readback)
            .poll(cx)
            .map(|result| result.map(|mapped| this.read.pack(&mapped)))
    }
}

/// Resolved timestamps on their way to the CPU ([`Device::read_timestamps_async`]). Like
/// [`Readback`], it is a future.
pub struct TimestampReadback {
    readback: Readback,
    period_ns: f64,
}

impl TimestampReadback {
    /// The raw `u64` ticks, one per slot read, once the GPU has finished; `None` while it has
    /// not, and after the first `Some`. Subtract two before converting the difference to
    /// nanoseconds with [`Self::period_ns`]: a tick count past 2^53 is not exact as an `f64`
    /// (REND-52).
    pub fn try_take_ticks(&mut self) -> Option<Result<Vec<u64>, RhiError>> {
        Some(self.readback.try_take()?.map(|bytes| ticks(&bytes)))
    }

    /// Blocks until the raw ticks are ready ([`Self::try_take_ticks`]).
    pub fn wait_ticks(self, device: &Device) -> Result<Vec<u64>, RhiError> {
        self.readback.wait(device).map(|bytes| ticks(&bytes))
    }

    /// Nanoseconds per tick on this device's GPU clock.
    pub fn period_ns(&self) -> f64 {
        self.period_ns
    }

    /// Nanoseconds on the GPU clock, one per slot read, once the GPU has finished; `None`
    /// while it has not, and after the first `Some`.
    pub fn try_take(&mut self) -> Option<Result<Vec<f64>, RhiError>> {
        let period_ns = self.period_ns;
        Some(
            self.readback
                .try_take()?
                .map(|bytes| ticks_to_ns(&bytes, period_ns)),
        )
    }

    /// The timeline serial the copy was submitted with.
    pub fn serial(&self) -> u64 {
        self.readback.serial()
    }

    /// Blocks until the nanoseconds are ready.
    pub fn wait(self, device: &Device) -> Result<Vec<f64>, RhiError> {
        let period_ns = self.period_ns;
        self.readback
            .wait(device)
            .map(|bytes| ticks_to_ns(&bytes, period_ns))
    }
}

impl std::future::Future for TimestampReadback {
    type Output = Result<Vec<f64>, RhiError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        let period_ns = this.period_ns;
        std::pin::Pin::new(&mut this.readback)
            .poll(cx)
            .map(|result| result.map(|bytes| ticks_to_ns(&bytes, period_ns)))
    }
}

/// Resolved timestamp bytes as their little-endian `u64` ticks.
fn ticks(bytes: &[u8]) -> Vec<u64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b))
        .collect()
}

/// Resolved timestamp bytes (little-endian `u64` ticks) as nanoseconds.
pub(crate) fn ticks_to_ns(bytes: &[u8], period_ns: f64) -> Vec<f64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b) as f64 * period_ns)
        .collect()
}

impl Drop for Readback {
    /// An untaken read releases its ring slice, or unmaps (cancels the pending map of) a
    /// readback buffer read in place, so it can be written again.
    fn drop(&mut self) {
        if self.done {
            return;
        }
        if let ReadSource::InPlace { buffer, .. } = &self.source {
            buffer.unmap();
        }
        self.finish();
    }
}

/// The error log's kind for an error no scope caught: out-of-memory stays apart from the rest,
/// since on a page on WebGPU no scope is pushed (RHI-34).
pub(crate) fn uncaptured_kind(error: &wgpu::Error) -> ValidationKind {
    match error {
        wgpu::Error::OutOfMemory { .. } => ValidationKind::OutOfMemory,
        _ => ValidationKind::Backend,
    }
}

pub(crate) struct Shared {
    label: String,
    pub(crate) adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: AdapterInfo,
    caps: DeviceCaps,
    resources: RwLock<Resources>,
    layouts: Arc<LayoutStore>,
    pipelines: PipelineCache,
    pub(crate) timeline: Arc<Timeline>,
    errors: Arc<ErrorLog>,
    retired: Mutex<Vec<(u64, Retired)>>,
    /// The resources [`Device::collect_garbage`] frees this call, kept between calls so a
    /// steady frame's collection allocates nothing (REND-56).
    retired_ready: Mutex<Vec<Retired>>,
    pub(crate) frame_serials: Mutex<VecDeque<u64>>,
    max_frames_in_flight: AtomicU32,
    /// Whether [`Device::end_frame`] frees nothing ([`Device::keep_destroyed`]).
    keeps_destroyed: AtomicBool,
    /// The newest frame passed to [`Device::end_frame`], for a device-lost report.
    last_frame: AtomicU64,
    validate: AtomicBool,
    pass_timer: Mutex<crate::pass_timer::PassTimer>,
    /// Whether it was made with [`DeviceDesc::web_profile`] (RHI-35).
    web_profile: bool,
    /// With the profile, whether the adapter is below WebGPU's default limits, so the device
    /// kept the adapter's own (VER-42's N2).
    web_below_defaults: bool,
    /// With [`DeviceDesc::web_profile_storage_per_stage`], the storage buffers per stage the
    /// device was given; every new pipeline is logged (VER-42).
    storage_audit: Option<u32>,
    /// Kept so surfaces made from it stay valid for the device's life.
    _instance: wgpu::Instance,
}

/// The environment variable that gives test devices a browser's WebGPU profile (RHI-35): `1`
/// sets [`DeviceDesc::web_profile`] in [`DeviceDesc::for_test`], and so in
/// [`Device::headless_for_test`]. A device made any other way never reads it.
pub const WEB_PROFILE_VAR: &str = "EUC_RHI_WEB_PROFILE";

/// The environment variable that makes a test device log every pipeline's storage buffers per
/// stage and, under [`WEB_PROFILE_VAR`], lifts its limit to the variable's number, so `xtask
/// web-storage` can count the pipelines over WebGPU's 8 (VER-42): it sets
/// [`DeviceDesc::web_profile_storage_per_stage`] in [`DeviceDesc::for_test`] only.
pub const WEB_STORAGE_COUNT_VAR: &str = "EUC_RHI_WEB_STORAGE_COUNT";

/// WebGPU's guaranteed storage buffers per shader stage (VER-42).
pub const WEBGPU_STORAGE_PER_STAGE: u32 = 8;

/// The start of the line a counting device writes to stderr for each new pipeline, followed by
/// `<label> sig=<layout signature> vertex=V fragment=F compute=C test=<thread>`. `xtask
/// web-storage` reads it (VER-42).
pub const STORAGE_COUNT_LINE: &str = "euc_rhi pipeline storage:";

/// [`WEB_STORAGE_COUNT_VAR`] as a number, if it is set to one. Never on a page.
pub fn web_storage_count_requested() -> Option<u32> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    std::env::var(WEB_STORAGE_COUNT_VAR).ok()?.parse().ok()
}

/// Whether [`WEB_PROFILE_VAR`] is `1`. Never on a page, whose browser sets the profile itself.
pub fn web_profile_requested() -> bool {
    !cfg!(target_arch = "wasm32") && std::env::var(WEB_PROFILE_VAR).is_ok_and(|value| value == "1")
}

/// The environment variable that has test devices keep Direct3D 12's compiled shaders in the
/// folder it names (RHI-54), so a second run of a test program draws with kept ones: it sets
/// [`DeviceDesc::dx12_shaders`] in [`DeviceDesc::for_test`]. Other APIs ignore it.
pub const DX12_SHADERS_VAR: &str = "EUC_RHI_DX12_SHADERS";

/// The environment variable that makes GPU tests fail, instead of skipping, when the machine
/// has no adapter: `1` turns it on (VER-21).
pub const REQUIRE_GPU_VAR: &str = "EUC_REQUIRE_GPU";

/// Whether [`REQUIRE_GPU_VAR`] is `1`.
pub fn gpu_required() -> bool {
    std::env::var(REQUIRE_GPU_VAR).is_ok_and(|value| value == "1")
}

/// What [`Device::for_test`] does with the result of making a device: the device, naming its
/// adapter once; `None` to skip when there is no adapter, unless `required`; and a panic for
/// any other error.
fn device_for_test(made: Result<Device, RhiError>, required: bool) -> Option<Device> {
    static NAMED: std::sync::Once = std::sync::Once::new();
    match made {
        Ok(device) => {
            NAMED.call_once(|| {
                let info = device.info();
                // Straight to the stderr handle: the test harness captures eprintln! from a
                // passing test, and the log must name the adapter.
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "GPU tests run on adapter {:?} ({:?}, {:?}, driver {:?}){}",
                    info.name,
                    info.device_type,
                    info.backend,
                    info.driver_version,
                    profile_note(&device)
                );
            });
            Some(device)
        }
        Err(RhiError::NoAdapter) if required => panic!(
            "{REQUIRE_GPU_VAR}=1 but this machine has no GPU adapter: GPU tests must not skip \
             in this run"
        ),
        Err(RhiError::NoAdapter) => None,
        Err(err) => panic!("device: {err}"),
    }
}

/// What the adapter line adds: under the WebGPU profile, which limits it took (VER-42's N2);
/// and whether pipelines' storage buffers are counted, at what limit.
fn profile_note(device: &Device) -> String {
    let mut note = String::new();
    if device.web_profile() {
        let limits = if device.shared.web_below_defaults {
            "adapter limits (below WebGPU defaults)"
        } else {
            "default limits"
        };
        note = format!(", with WebGPU's features and {limits} ({WEB_PROFILE_VAR}=1)");
    }
    if let Some(count) = device.shared.storage_audit {
        note.push_str(&format!(
            ", pipelines' storage buffers counted with {count} allowed per stage \
             ({WEB_STORAGE_COUNT_VAR})"
        ));
    }
    note
}

/// The GPU device. Cheap to clone (`Arc` inside); every method is thread-safe.
#[derive(Clone)]
pub struct Device {
    pub(crate) shared: Arc<Shared>,
}

/// The most ended frames a page's device remembers, for a page that never asks
/// [`Device::frame_room`].
const PAGE_FRAMES_TRACKED: usize = 8;

impl Device {
    /// A device without a window on the best adapter (lavapipe when nothing else is there).
    pub fn headless() -> Result<Device, RhiError> {
        Self::headless_with(&DeviceDesc::default())
    }

    /// A headless device for a test, or `None` so the test skips when the machine has no
    /// adapter (VER-21). With [`REQUIRE_GPU_VAR`] set to `1`, which `xtask ci` does when a
    /// Vulkan driver is installed, a missing adapter panics instead, so a run that must
    /// exercise the GPU cannot pass by skipping; and the first device a test process makes
    /// prints its adapter's name once, so the log names it. Any other error panics.
    pub fn headless_for_test() -> Option<Device> {
        // Record the test before the device is made, so a crash while making it names the
        // test too (VER-59); `for_test` records it again for devices made another way.
        euc_platform::running_test::enter_this_thread();
        Self::for_test(Self::headless_with(&DeviceDesc::for_test()))
    }

    /// [`headless_for_test`](Self::headless_for_test) for a device a test made its own way,
    /// such as with [`headless_with`](Self::headless_with). Records the calling thread's name
    /// (libtest's test name) as a running test, so a fatal signal from here on names the test
    /// (VER-59, `euc_platform::running_test`).
    pub fn for_test(made: Result<Device, RhiError>) -> Option<Device> {
        // The test's thread is named after the test: a crash from here on names it (VER-59).
        euc_platform::running_test::enter_this_thread();
        device_for_test(made, gpu_required())
    }

    pub fn headless_with(desc: &DeviceDesc) -> Result<Device, RhiError> {
        let instance = Instance::new(&InstanceDesc::default())?;
        let adapter = instance.best_adapter().ok_or(RhiError::NoAdapter)?;
        instance.create_device(adapter, desc)
    }

    fn from_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        desc: &DeviceDesc,
        dx12: Dx12Facts,
    ) -> Result<Device, RhiError> {
        let (device, queue) = pollster::block_on(request_device(&adapter, desc, dx12))?;
        Ok(Self::build(instance, adapter, device, queue, desc, dx12))
    }

    /// Everything after the `wgpu` device exists: its callbacks, caps, pipeline cache, rings
    /// and timeline. Shared by the blocking and the async paths.
    fn build(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        desc: &DeviceDesc,
        dx12: Dx12Facts,
    ) -> Device {
        let errors = Arc::new(ErrorLog::default());
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let kind = uncaptured_kind(&error);
            sink.report(kind, error.to_string());
        }));
        // The loss state exists before the callback that sets it, so no loss is dropped.
        let loss = Arc::new(LossState::default());
        let lost_flag = Arc::clone(&loss);
        let lost_sink = Arc::clone(&errors);
        device.set_device_lost_callback(move |reason, message| {
            // `Destroyed` is a device dropped on purpose, or `Device::simulate_loss`, which
            // marks the loss itself.
            if reason != wgpu::DeviceLostReason::Destroyed {
                lost_flag.mark(&message);
                lost_sink.report(ValidationKind::Backend, format!("device lost: {message}"));
            }
        });
        let mut info = AdapterInfo::from_wgpu(AdapterId(0), &adapter);
        let mut caps = DeviceCaps::from_wgpu(
            device.features(),
            &device.limits(),
            &adapter.get_downlevel_capabilities(),
            queue.get_timestamp_period(),
            adapter.get_info().backend,
        );
        let web_profile = desc.web_profile && !cfg!(target_arch = "wasm32");
        if web_profile {
            // A lifted storage count (VER-42) is for the wgpu device alone, so pipelines over a
            // page's limit still compile and are counted; the engine sees the page's limit and
            // makes the page's choices, fallbacks included (reviews/p4w-pr914-review.md C1).
            caps.max_storage_buffers_per_stage = page_storage_per_stage(&adapter.limits());
        }
        info.caps = caps.clone();
        // On a page nothing waits; on WebGPU there, creation pushes no error scope (RHI-34).
        let page = Arc::new(crate::page::PageWaits::new(
            Arc::clone(&errors),
            adapter.get_info().backend,
        ));
        let layouts = Arc::new(LayoutStore::default());
        let pipelines = PipelineCache::new(
            device.clone(),
            &adapter.get_info(),
            Arc::clone(&layouts),
            Arc::clone(&errors),
            desc.pso_cache.clone(),
            dx12_shaders(&adapter, desc, dx12),
        );
        let completed = Arc::new(AtomicU64::new(0));
        let staging = Arc::new(
            StagingRing::new(
                device.clone(),
                queue.clone(),
                info.backend,
                desc.staging,
                Arc::clone(&completed),
                Arc::clone(&loss),
            )
            .with_page(Arc::clone(&page)),
        );
        let readback = Arc::new(
            ReadbackRing::new(device.clone(), Arc::clone(&loss.wakers))
                .with_page(Arc::clone(&page)),
        );
        let timeline = Arc::new(
            Timeline::new(
                device.clone(),
                queue.clone(),
                Arc::clone(&errors),
                staging,
                readback,
                completed,
                loss,
            )
            .with_page(page),
        );
        pipelines.attach_timeline(&timeline);
        let storage_audit = desc
            .web_profile_storage_per_stage
            .filter(|_| !cfg!(target_arch = "wasm32"))
            .map(|_| device.limits().max_storage_buffers_per_shader_stage);
        if storage_audit.is_some() {
            pipelines.audit_storage();
        }
        Device {
            shared: Arc::new(Shared {
                web_profile,
                web_below_defaults: web_profile
                    && !wgpu::Limits::default().check_limits(&adapter.limits()),
                storage_audit,
                label: desc.label.clone(),
                adapter,
                device,
                queue,
                info,
                caps,
                resources: RwLock::new(Resources::default()),
                layouts,
                pipelines,
                timeline,
                errors,
                retired: Mutex::new(Vec::new()),
                retired_ready: Mutex::new(Vec::new()),
                frame_serials: Mutex::new(VecDeque::new()),
                max_frames_in_flight: AtomicU32::new(u32::from(
                    desc.max_frames_in_flight.clamp(1, 3),
                )),
                keeps_destroyed: AtomicBool::new(false),
                last_frame: AtomicU64::new(0),
                validate: AtomicBool::new(true),
                pass_timer: Mutex::default(),
                _instance: instance,
            }),
        }
    }

    pub fn label(&self) -> &str {
        &self.shared.label
    }

    pub fn info(&self) -> &AdapterInfo {
        &self.shared.info
    }

    pub fn caps(&self) -> &DeviceCaps {
        &self.shared.caps
    }

    /// True once the driver reported the device lost, or [`Device::simulate_loss`] ran. From
    /// then on the device submits nothing, fallible calls return [`RhiError::DeviceLost`], and
    /// [`Device::lost_info`] says which passes were on the GPU.
    pub fn is_lost(&self) -> bool {
        self.shared.timeline.is_lost()
    }

    /// `Err(RhiError::DeviceLost)` once the device is lost, so fallible calls stop before
    /// `wgpu`.
    pub(crate) fn alive(&self) -> Result<(), RhiError> {
        self.shared.timeline.lost_error().map_or(Ok(()), Err)
    }

    /// Loses the device on purpose, as a driver reset would: the timeline is marked lost with
    /// `reason`, then the `wgpu` device is destroyed so the real driver path runs. For tests
    /// and the agent surface's device-lost drill.
    pub fn simulate_loss(&self, reason: &str) {
        if self.shared.timeline.mark_lost(reason) {
            self.shared.errors.report(
                ValidationKind::Backend,
                format!("device lost: {reason} (simulated)"),
            );
        }
        self.shared.device.destroy();
    }

    /// What the device was doing when it was lost; `None` while it is not.
    pub fn lost_info(&self) -> Option<DeviceLostInfo> {
        let snapshot = self.shared.timeline.lost_snapshot()?;
        let pipelines = self.pipeline_cache();
        Some(DeviceLostInfo::new(
            snapshot,
            self.shared.last_frame.load(Ordering::Acquire),
            self.shared.errors.recent(),
            |handle| pipelines.label(handle),
        ))
    }

    /// The crash report for a lost device: [`euc_diagnostics::CrashKind::DeviceLost`] with the
    /// `rhi.gpu_crash` attachment. `None` while the device is not lost.
    pub fn lost_report(&self) -> Option<euc_diagnostics::CrashReport> {
        self.lost_info().map(|info| info.report(&self.shared.label))
    }

    /// Writes [`Device::lost_report`] into `dir` (a session's crash folder,
    /// `euc_diagnostics::crash_dir`) and returns its path; `Ok(None)` while the device is not
    /// lost.
    pub fn write_lost_report(
        &self,
        dir: &std::path::Path,
    ) -> std::io::Result<Option<std::path::PathBuf>> {
        self.lost_report()
            .map(|report| report.write(dir))
            .transpose()
    }

    pub fn queue(&self, kind: QueueKind) -> Queue {
        Queue::new(
            kind,
            Arc::clone(&self.shared.timeline),
            Arc::clone(&self.shared.errors),
        )
    }

    pub fn encoder(&self, queue: QueueKind) -> CommandEncoder {
        CommandEncoder::new(self.clone(), queue, "euc_rhi.encoder")
    }

    pub fn encoder_labeled(&self, queue: QueueKind, label: &str) -> CommandEncoder {
        CommandEncoder::new(self.clone(), queue, label)
    }

    /// Records with `record` and submits on the graphics queue. Returns the timeline serial.
    pub fn submit_with(&self, label: &str, record: impl FnOnce(&mut CommandEncoder)) -> u64 {
        let mut encoder = self.encoder_labeled(QueueKind::Graphics, label);
        record(&mut encoder);
        let list = encoder.finish();
        let timeline = &self.shared.timeline;
        let (serial, _) = timeline.submit_marked_reading(
            [list.raw],
            list.scratch.marks(),
            None,
            &list.scratch.reads,
        );
        timeline.return_scratch(list.scratch, serial);
        serial
    }

    /// Lists for a new encoder, kept from a submitted one where there is one (RHI-32).
    pub(crate) fn take_encoder_scratch(&self) -> crate::command::EncoderScratch {
        self.shared.timeline.take_scratch()
    }

    pub fn pipeline_cache(&self) -> &PipelineCache {
        &self.shared.pipelines
    }

    /// The upload staging ring every upload goes through.
    pub fn staging(&self) -> &StagingRing {
        &self.shared.timeline.staging
    }

    /// Submits the pending uploads alone. Returns the serial, or 0 when nothing was pending.
    pub fn flush_uploads(&self) -> u64 {
        if self.staging().has_pending() {
            self.shared.timeline.submit_raw(Vec::new())
        } else {
            0
        }
    }

    pub fn create_fence(&self, initial: u64) -> Result<Fence, RhiError> {
        Ok(Fence::new(initial, Arc::clone(&self.shared.timeline)))
    }

    /// Serial of the newest submit on the device timeline.
    pub fn submitted_serial(&self) -> u64 {
        self.shared.timeline.submitted()
    }

    /// Newest serial the GPU has finished.
    pub fn completed_serial(&self) -> u64 {
        self.shared.timeline.completed()
    }

    /// Turns the engine's recording checks (`rhi.validate`) on or off. Handle checks stay on.
    pub fn set_validation(&self, on: bool) {
        self.shared.validate.store(on, Ordering::Relaxed);
    }

    pub fn validation_enabled(&self) -> bool {
        self.shared.validate.load(Ordering::Relaxed)
    }

    /// The `wgpu` device, for a painter written against `wgpu` itself (the studio's `egui`
    /// overlay through `egui-wgpu`, which needs the same `wgpu` as [`crate::wgpu`]).
    pub fn wgpu_device(&self) -> &wgpu::Device {
        &self.shared.device
    }

    /// The `wgpu` queue, for such a painter's texture and buffer uploads. The engine's own
    /// uploads never use it: they go through [`Device::staging`], in one ordered stream.
    pub fn wgpu_queue(&self) -> &wgpu::Queue {
        &self.shared.queue
    }

    /// Submits `wgpu` command buffers on the graphics timeline, in order, and returns the
    /// timeline value they signal. For a frame that mixes [`crate::CommandList::into_wgpu`]
    /// with a `wgpu` painter's own buffers.
    pub fn submit_wgpu(&self, buffers: Vec<wgpu::CommandBuffer>) -> u64 {
        self.shared.timeline.submit_raw(buffers)
    }

    pub(crate) fn raw(&self) -> &wgpu::Device {
        &self.shared.device
    }

    pub(crate) fn raw_queue(&self) -> &wgpu::Queue {
        &self.shared.queue
    }

    pub(crate) fn raw_adapter(&self) -> &wgpu::Adapter {
        &self.shared.adapter
    }

    pub(crate) fn report(&self, kind: ValidationKind, message: impl Into<String>) {
        self.shared.errors.report(kind, message);
    }

    /// Validation errors since the last call, oldest first (at most 256 are kept).
    pub fn take_validation_errors(&self) -> Vec<RhiValidationError> {
        self.shared.errors.take()
    }

    /// Validation errors since the device was created.
    pub fn validation_error_count(&self) -> u64 {
        self.shared.errors.total()
    }

    /// Runs a creation inside error scopes. On a page on WebGPU none is pushed: the creation
    /// returns `Ok` and a failure goes to the error log through the uncaptured-error handler
    /// (RHI-34).
    pub(crate) fn scoped<T>(&self, create: impl FnOnce() -> T) -> Result<T, RhiError> {
        let (value, caught) = self.page().scoped(&self.shared.device, create);
        match caught {
            Some(crate::page::ScopeError::OutOfMemory) => Err(RhiError::OutOfMemory {
                heap: crate::HeapClass::DeviceLocal,
                bytes: 0,
            }),
            Some(crate::page::ScopeError::Validation(message)) => Err(RhiError::Validation(
                RhiValidationError::new(ValidationKind::Backend, message),
            )),
            None => Ok(value),
        }
    }

    pub(crate) fn page(&self) -> &crate::page::PageWaits {
        &self.shared.timeline.page
    }

    /// Whether this device has a browser's WebGPU profile ([`DeviceDesc::web_profile`]).
    pub fn web_profile(&self) -> bool {
        self.shared.web_profile
    }

    /// Whether a blocking call can wait on this device: false on a page (a browser build),
    /// where every blocking call returns [`RhiError::WouldBlock`] and the async forms
    /// ([`Device::read_buffer_async`], [`Readback::try_take`], [`Device::poll`]) are the ones
    /// to use (RHI-34).
    pub fn waits_block(&self) -> bool {
        !self.page().on_page()
    }

    /// Makes this native device keep a page's rules, for tests (RHI-34, public since RHI-35 so
    /// other crates' tests can run a page's path): every blocking wait refuses with
    /// `WouldBlock`, and `webgpu` also drops the resource error scopes, as a page on WebGPU
    /// does. It cannot be undone. Only tests have it: this crate's own, and other crates' through
    /// the `test-support` feature, which they turn on under `[dev-dependencies]` (REND-47's K1).
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_page(&self, webgpu: bool) {
        self.page().pretend_page(webgpu);
    }

    fn resources(&self) -> std::sync::RwLockReadGuard<'_, Resources> {
        self.shared
            .resources
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn resources_mut(&self) -> std::sync::RwLockWriteGuard<'_, Resources> {
        self.shared
            .resources
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // ---------- Buffers ----------

    pub fn create_buffer(&self, desc: &BufferDesc) -> Result<Buffer, RhiError> {
        self.alive()?;
        let mut usage = desc.usage;
        match desc.memory {
            MemoryLocation::Readback => {
                if usage.bits() & !BufferUsage::COPY_DST.bits() != 0 {
                    return Err(RhiError::Validation(RhiValidationError::new(
                        ValidationKind::Unsupported,
                        format!("readback buffer {} may only be a copy target", desc.label),
                    )));
                }
                usage = BufferUsage::COPY_DST;
            }
            _ => usage |= BufferUsage::COPY_DST,
        }
        let mut raw_usage = usage.to_wgpu();
        if desc.memory == MemoryLocation::Readback {
            raw_usage |= wgpu::BufferUsages::MAP_READ;
        }
        // A size near `u64::MAX` stays too large instead of wrapping to 0.
        let size = desc
            .size
            .max(4)
            .checked_next_multiple_of(4)
            .unwrap_or(u64::MAX);
        if size > self.shared.caps.max_buffer_size {
            return Err(RhiError::OutOfMemory {
                heap: crate::HeapClass::DeviceLocal,
                bytes: size,
            });
        }
        let raw = self.scoped(|| {
            self.shared.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&desc.label),
                size,
                usage: raw_usage,
                mapped_at_creation: false,
            })
        })?;
        let mut stored = desc.clone();
        stored.usage = usage;
        stored.size = size;
        let mut resources = self.resources_mut();
        resources.buffers_created += 1;
        let handle = resources.buffers.insert(BufferEntry { raw, desc: stored });
        Ok(Buffer(handle))
    }

    /// A buffer filled with `data`.
    pub fn create_buffer_init(&self, desc: &BufferDesc, data: &[u8]) -> Result<Buffer, RhiError> {
        let mut desc = desc.clone();
        desc.size = desc.size.max(data.len() as u64);
        let buffer = self.create_buffer(&desc)?;
        self.write_buffer(buffer, 0, data)?;
        Ok(buffer)
    }

    /// Queues an upload that lands before the next submit. Short writes are padded to 4 bytes
    /// when the buffer has room. The bytes go through the staging ring and the ring's pending
    /// upload list copies them.
    pub fn write_buffer(&self, buffer: Buffer, offset: u64, data: &[u8]) -> Result<(), RhiError> {
        self.alive()?;
        if data.is_empty() {
            return Ok(());
        }
        // The write stays registered until its copy is queued, so no in-place read of the
        // buffer can start in between (RHI-38).
        let (raw, _writing) = self.checked_write(buffer, offset, data.len() as u64)?;
        self.staging().upload_buffer::<fn(&mut [u8])>(
            &raw,
            buffer.raw(),
            offset,
            data.len() as u64,
            Some(data),
            None,
        )
    }

    /// `write_buffer` whose bytes `fill` writes in place (exactly `size` long).
    /// `fill` follows [`StagingRing::alloc`]'s rules: it may upload again but should only write bytes.
    pub fn write_buffer_with(
        &self,
        buffer: Buffer,
        offset: u64,
        size: u64,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(), RhiError> {
        // A lost device refuses it, as `write_buffer` does (RHI-28).
        self.alive()?;
        if size == 0 {
            return Ok(());
        }
        // Registered through `fill` too, which may write this buffer again (RHI-38).
        let (raw, _writing) = self.checked_write(buffer, offset, size)?;
        self.staging()
            .upload_buffer(&raw, buffer.raw(), offset, size, None, Some(fill))
    }

    /// Checks a staged write and registers it as being queued into `buffer` until the returned
    /// guard drops (RHI-38).
    fn checked_write(
        &self,
        buffer: Buffer,
        offset: u64,
        len: u64,
    ) -> Result<(wgpu::Buffer, StagedWrite<'_>), RhiError> {
        let raw = self
            .buffer_raw(buffer)
            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
        let size = raw.size();
        if !offset.is_multiple_of(4) {
            return Err(validation(format!(
                "write_buffer offset {offset} is not a multiple of 4"
            )));
        }
        // Checked (RHI-28): sizes near `u64::MAX` are refused, not wrapped.
        let end = len
            .checked_next_multiple_of(4)
            .and_then(|padded| offset.checked_add(padded));
        if end.is_none_or(|end| end > size) {
            return Err(validation(format!(
                "write_buffer of {len} bytes at {offset} overruns a {size}-byte buffer"
            )));
        }
        // Checked and registered in one locked step (RHI-38): a read that claims the buffer
        // after this sees the write and is refused until its copy is queued, and the read's
        // flush then submits the copy before it maps the buffer.
        let set = &self.shared.timeline.in_place;
        {
            let mut in_place = set
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if in_place.reading.contains(&raw) {
                return Err(validation(
                    "write_buffer into a buffer with an in-place read outstanding; take or drop \
                     the read first"
                        .to_string(),
                ));
            }
            if raw.usage().contains(wgpu::BufferUsages::MAP_READ) {
                *in_place.writing.entry(raw.clone()).or_insert(0) += 1;
            }
        }
        let writing = StagedWrite {
            set,
            buffer: raw
                .usage()
                .contains(wgpu::BufferUsages::MAP_READ)
                .then(|| raw.clone()),
        };
        Ok((raw, writing))
    }

    /// Destroys the buffer once the GPU has finished the work submitted so far.
    ///
    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_buffer(&self, buffer: Buffer) {
        if self.resources_mut().buffers.retire(buffer.raw()) {
            self.unplace(buffer.into());
            self.retire(Retired::Buffer(buffer.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_buffer on stale handle {buffer:?}"),
            );
        }
    }

    pub fn buffer_desc(&self, buffer: Buffer) -> Option<BufferDesc> {
        self.resources()
            .buffers
            .get(buffer.raw())
            .map(|e| e.desc.clone())
    }

    /// Runs `f` on a live buffer's description without copying it (its label is a `String`),
    /// for checks on the recording path (RHI-32).
    pub(crate) fn with_buffer_desc<R>(
        &self,
        buffer: Buffer,
        f: impl FnOnce(&BufferDesc) -> R,
    ) -> Option<R> {
        self.resources()
            .buffers
            .get(buffer.raw())
            .map(|e| f(&e.desc))
    }

    pub(crate) fn buffer_raw(&self, buffer: Buffer) -> Option<wgpu::Buffer> {
        self.resources()
            .buffers
            .get(buffer.raw())
            .map(|e| e.raw.clone())
    }

    // ---------- Textures ----------

    pub fn create_texture(&self, desc: &TextureDesc) -> Result<Texture, RhiError> {
        self.alive()?;
        let [w, h, d] = desc.extent;
        if w == 0 || h == 0 || d == 0 {
            return Err(validation(format!(
                "texture {} has a zero extent",
                desc.label
            )));
        }
        let max_dim = self.shared.caps.max_texture_dimension_2d;
        if w > max_dim || h > max_dim {
            return Err(validation(format!(
                "texture {} is {w}x{h}; this adapter allows {max_dim}",
                desc.label
            )));
        }
        if desc.usage.is_empty() {
            return Err(validation(format!("texture {} has no usage", desc.label)));
        }
        if desc.mip_levels > TextureDesc::full_mip_count(w, h) {
            return Err(validation(format!(
                "texture {} asks for {} mips; {w}x{h} has {}",
                desc.label,
                desc.mip_levels,
                TextureDesc::full_mip_count(w, h)
            )));
        }
        match desc.format.compression() {
            Some(TextureCompression::Bc) if !self.shared.caps.texture_compression_bc => {
                return Err(RhiError::Unsupported("BC texture compression"));
            }
            Some(TextureCompression::Etc2) if !self.shared.caps.texture_compression_etc2 => {
                return Err(RhiError::Unsupported("ETC2 texture compression"));
            }
            _ => {}
        }
        let layers = u32::from(desc.array_layers.max(1));
        let (dimension, depth) = match desc.dimension {
            TextureDimension::D1 => (wgpu::TextureDimension::D1, 1),
            TextureDimension::D2 => (wgpu::TextureDimension::D2, layers),
            TextureDimension::Cube => (wgpu::TextureDimension::D2, layers.max(6)),
            TextureDimension::D3 => (wgpu::TextureDimension::D3, d),
        };
        let raw = self.scoped(|| {
            self.shared.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&desc.label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: depth,
                },
                mip_level_count: u32::from(desc.mip_levels.max(1)),
                sample_count: u32::from(desc.samples.max(1)),
                dimension,
                format: desc.format.to_wgpu(),
                usage: desc.usage.to_wgpu(),
                view_formats: &[],
                // A cube is bound as a cube on every backend (GLES and WebGL pick a binding view
                // dimension at creation, wgpu 31); others keep wgpu's own inference, which is
                // the same as `default_view_dimension`.
                texture_binding_view_dimension: matches!(desc.dimension, TextureDimension::Cube)
                    .then(|| desc.default_view_dimension().to_wgpu()),
            })
        })?;
        let view = desc.usage.has_view_usage().then(|| {
            raw.create_view(&wgpu::TextureViewDescriptor {
                label: Some(&desc.label),
                dimension: Some(desc.default_view_dimension().to_wgpu()),
                ..Default::default()
            })
        });
        let mut resources = self.resources_mut();
        resources.textures_created += 1;
        let handle = resources.textures.insert(TextureEntry {
            raw,
            desc: desc.clone(),
            view,
            attachment_views: Vec::new(),
            external: false,
        });
        Ok(Texture(handle))
    }

    /// Creates a texture and fills every mip from `levels`, largest first: one tightly packed
    /// slice per mip, each covering every layer (or depth slice) in order. Block-compressed
    /// rows are whole blocks, so a 2×2 BC mip is one block. Every size is checked before the
    /// texture is made or anything is copied; `COPY_DST` is added to the usage.
    pub fn create_texture_with_levels(
        &self,
        desc: &TextureDesc,
        levels: &[&[u8]],
    ) -> Result<Texture, RhiError> {
        let mips = u32::from(desc.mip_levels.max(1));
        if levels.len() != mips as usize {
            return Err(validation(format!(
                "texture {} has {mips} mips but {} levels were given",
                desc.label,
                levels.len()
            )));
        }
        let (bw, bh, block) = desc.format.block_size();
        let [w, h, d] = desc.extent;
        if desc.format.is_compressed() && (!w.is_multiple_of(bw) || !h.is_multiple_of(bh)) {
            return Err(validation(format!(
                "texture {} is {w}x{h}; {:?} needs a multiple of {bw}x{bh}",
                desc.label, desc.format
            )));
        }
        let slices = match desc.dimension {
            TextureDimension::D3 => None,
            TextureDimension::Cube => Some(u32::from(desc.array_layers.max(6))),
            _ => Some(u32::from(desc.array_layers.max(1))),
        };
        let mut copies = Vec::with_capacity(levels.len());
        for (mip, data) in levels.iter().enumerate() {
            let mip = mip as u32;
            let blocks_w = (w >> mip).max(1).div_ceil(bw);
            let blocks_h = (h >> mip).max(1).div_ceil(bh);
            let depth = slices.unwrap_or_else(|| (d >> mip).max(1));
            let row = blocks_w * block;
            let needed = u64::from(row) * u64::from(blocks_h) * u64::from(depth);
            if data.len() as u64 != needed {
                return Err(validation(format!(
                    "texture {} mip {mip} needs {needed} bytes ({blocks_w}x{blocks_h} blocks of {block} \
                     bytes, {depth} deep), got {}",
                    desc.label,
                    data.len()
                )));
            }
            copies.push((mip, row, blocks_w * bw, blocks_h * bh, depth));
        }
        let mut desc = desc.clone();
        desc.usage |= TextureUsage::COPY_DST;
        let texture = self.create_texture(&desc)?;
        let raw = match self.resources().textures.get(texture.raw()) {
            Some(entry) => entry.raw.clone(),
            None => return Err(RhiError::InvalidHandle(texture.raw())),
        };
        let mut written = Ok(());
        for ((mip, row, width, height, depth), data) in copies.into_iter().zip(levels) {
            let region = TextureRegion {
                mip,
                origin: [0; 3],
                extent: [width, height, depth],
                aspect: TextureAspect::All,
            };
            written = self.staging().upload_texture(
                &raw,
                texture.raw(),
                &region,
                desc.format,
                data,
                Some(row),
            );
            if written.is_err() {
                break;
            }
        }
        match written {
            Ok(()) => Ok(texture),
            Err(err) => {
                self.destroy_texture(texture);
                Err(err)
            }
        }
    }

    /// Uploads texels into one mip region; lands before the next submit. `data` rows are tightly
    /// packed unless `bytes_per_row` says otherwise. Every check is made before anything is
    /// staged.
    pub fn write_texture(
        &self,
        texture: Texture,
        region: &TextureRegion,
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<(), RhiError> {
        let (raw, desc) = {
            let resources = self.resources();
            let entry = resources
                .textures
                .get(texture.raw())
                .ok_or(RhiError::InvalidHandle(texture.raw()))?;
            (entry.raw.clone(), entry.desc.clone())
        };
        let (bw, bh, block) = desc.format.block_size();
        let row = bytes_per_row.unwrap_or(region.extent[0].div_ceil(bw).saturating_mul(block));
        let rows = region.extent[1].div_ceil(bh);
        // Saturating: a size past `u64` is more than any `data` holds.
        let needed =
            (u64::from(row) * u64::from(rows)).saturating_mul(u64::from(region.extent[2].max(1)));
        if (data.len() as u64) < needed {
            return Err(validation(format!(
                "write_texture into {} needs {needed} bytes, got {}",
                desc.label,
                data.len()
            )));
        }
        staging::check_texture_upload(&desc, region)?;
        let mut region = *region;
        region.extent[2] = region.extent[2].max(1);
        self.staging().upload_texture(
            &raw,
            texture.raw(),
            &region,
            desc.format,
            data,
            bytes_per_row,
        )
    }

    /// Destroys the texture once the GPU has finished the work submitted so far.
    ///
    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_texture(&self, texture: Texture) {
        if self.resources_mut().textures.retire(texture.raw()) {
            self.unplace(texture.into());
            self.retire(Retired::Texture(texture.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_texture on stale handle {texture:?}"),
            );
        }
    }

    pub fn texture_desc(&self, texture: Texture) -> Option<TextureDesc> {
        self.resources()
            .textures
            .get(texture.raw())
            .map(|e| e.desc.clone())
    }

    /// Runs `f` on a live texture's description without copying it, for checks on the
    /// recording path (RHI-32).
    pub(crate) fn with_texture_desc<R>(
        &self,
        texture: Texture,
        f: impl FnOnce(&TextureDesc) -> R,
    ) -> Option<R> {
        self.resources()
            .textures
            .get(texture.raw())
            .map(|e| f(&e.desc))
    }

    /// Whether `texture` has the whole-texture view bind groups use (POST-32's tests).
    #[cfg(test)]
    pub(crate) fn has_default_view(&self, texture: Texture) -> bool {
        self.resources()
            .textures
            .get(texture.raw())
            .is_some_and(|entry| entry.view.is_some())
    }

    /// How many attachment views `texture` keeps (RHI-32's tests).
    #[cfg(test)]
    pub(crate) fn attachment_view_count(&self, texture: Texture) -> usize {
        self.resources()
            .textures
            .get(texture.raw())
            .map_or(0, |entry| entry.attachment_views.len())
    }

    /// The view of one mip and layer of `texture` that render passes draw into, made on first
    /// use and kept until the texture is freed, so a steady frame's passes make no views
    /// (RHI-32). Errors as [`Self::make_view`] does for that mip and layer.
    pub(crate) fn attachment_view(
        &self,
        texture: Texture,
        mip: u32,
        layer: u32,
    ) -> Result<wgpu::TextureView, RhiError> {
        {
            let resources = self.resources();
            let entry = resources
                .textures
                .get(texture.raw())
                .ok_or(RhiError::InvalidHandle(texture.raw()))?;
            if let Some((.., view)) = entry
                .attachment_views
                .iter()
                .find(|(m, l, _)| (*m, *l) == (mip, layer))
            {
                return Ok(view.clone());
            }
        }
        let view = self.make_view(texture, &TextureViewDesc::single(mip, layer))?;
        let mut resources = self.resources_mut();
        let entry = resources
            .textures
            .get_mut(texture.raw())
            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
        // Another thread may have made it between the locks; keep the first.
        if let Some((.., kept)) = entry
            .attachment_views
            .iter()
            .find(|(m, l, _)| (*m, *l) == (mip, layer))
        {
            return Ok(kept.clone());
        }
        entry.attachment_views.push((mip, layer, view.clone()));
        Ok(view)
    }

    pub(crate) fn texture_raw(&self, texture: Texture) -> Option<wgpu::Texture> {
        self.resources()
            .textures
            .get(texture.raw())
            .map(|e| e.raw.clone())
    }

    /// Adds a texture the device does not own (a swapchain image).
    pub(crate) fn register_external(&self, raw: wgpu::Texture, desc: TextureDesc) -> Texture {
        // Its views take `desc`'s format, which may be an sRGB view of a linear texture (a
        // WebGPU canvas, VER-40).
        let view = raw.create_view(&wgpu::TextureViewDescriptor {
            format: Some(desc.format.to_wgpu()),
            ..Default::default()
        });
        Texture(self.resources_mut().textures.insert(TextureEntry {
            raw,
            desc,
            view: Some(view),
            attachment_views: Vec::new(),
            external: true,
        }))
    }

    /// Forgets an external texture at once; its owner keeps it alive.
    pub(crate) fn forget_external(&self, texture: Texture) {
        let mut resources = self.resources_mut();
        let external = resources
            .textures
            .get(texture.raw())
            .is_some_and(|entry| entry.external);
        if external && resources.textures.retire(texture.raw()) {
            resources.textures.free(texture.raw());
        }
    }

    pub fn create_texture_view(
        &self,
        texture: Texture,
        desc: &TextureViewDesc,
    ) -> Result<TextureView, RhiError> {
        let raw = self.make_view(texture, desc)?;
        let handle = self
            .resources_mut()
            .views
            .insert(ViewEntry { raw, texture });
        Ok(TextureView(handle))
    }

    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_texture_view(&self, view: TextureView) {
        if self.resources_mut().views.retire(view.raw()) {
            self.retire(Retired::View(view.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_texture_view on stale handle {view:?}"),
            );
        }
    }

    /// The texture a view was made from.
    pub fn view_texture(&self, view: TextureView) -> Option<Texture> {
        self.resources().views.get(view.raw()).map(|e| e.texture)
    }

    pub(crate) fn view_raw(&self, view: TextureView) -> Option<wgpu::TextureView> {
        let resources = self.resources();
        let entry = resources.views.get(view.raw())?;
        // A view of a destroyed texture is stale too.
        resources.textures.get(entry.texture.raw())?;
        Some(entry.raw.clone())
    }

    pub(crate) fn make_view(
        &self,
        texture: Texture,
        desc: &TextureViewDesc,
    ) -> Result<wgpu::TextureView, RhiError> {
        let resources = self.resources();
        let entry = resources
            .textures
            .get(texture.raw())
            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
        let mips = u32::from(entry.desc.mip_levels.max(1));
        if desc.base_mip >= mips || desc.base_mip + desc.mip_count.unwrap_or(1) > mips {
            return Err(validation(format!(
                "view of {} mip {} is out of range",
                entry.desc.label, desc.base_mip
            )));
        }
        let raw = entry.raw.clone();
        // An external texture is viewed in the format it was registered with (VER-40).
        let format = desc.format.or(entry.external.then_some(entry.desc.format));
        drop(resources);
        self.scoped(|| {
            raw.create_view(&wgpu::TextureViewDescriptor {
                label: None,
                format: format.map(Format::to_wgpu),
                dimension: desc.dimension.map(ViewDimension::to_wgpu),
                usage: None,
                aspect: match desc.aspect {
                    TextureAspect::All => wgpu::TextureAspect::All,
                    TextureAspect::DepthOnly => wgpu::TextureAspect::DepthOnly,
                    TextureAspect::StencilOnly => wgpu::TextureAspect::StencilOnly,
                },
                base_mip_level: desc.base_mip,
                mip_level_count: desc.mip_count,
                base_array_layer: desc.base_layer,
                array_layer_count: desc.layer_count,
                swizzle: wgpu::TextureComponentSwizzle::default(),
            })
        })
    }

    // ---------- Samplers ----------

    pub fn create_sampler(&self, desc: &SamplerDesc) -> Result<Sampler, RhiError> {
        self.alive()?;
        let filter = |mode| match mode {
            FilterMode::Nearest => wgpu::FilterMode::Nearest,
            FilterMode::Linear => wgpu::FilterMode::Linear,
        };
        let mip_filter = match desc.mip_filter {
            FilterMode::Nearest => wgpu::MipmapFilterMode::Nearest,
            FilterMode::Linear => wgpu::MipmapFilterMode::Linear,
        };
        let address = match desc.address {
            AddressMode::ClampToEdge => wgpu::AddressMode::ClampToEdge,
            AddressMode::Repeat => wgpu::AddressMode::Repeat,
            AddressMode::MirrorRepeat => wgpu::AddressMode::MirrorRepeat,
        };
        let raw = self.scoped(|| {
            self.shared.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(&desc.label),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter(desc.mag_filter),
                min_filter: filter(desc.min_filter),
                mipmap_filter: mip_filter,
                lod_min_clamp: 0.0,
                lod_max_clamp: 32.0,
                compare: desc.compare.map(|c| c.to_wgpu()),
                anisotropy_clamp: desc.anisotropy.max(1),
                border_color: None,
            })
        })?;
        Ok(Sampler(
            self.resources_mut().samplers.insert((raw, desc.clone())),
        ))
    }

    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_sampler(&self, sampler: Sampler) {
        if self.resources_mut().samplers.retire(sampler.raw()) {
            self.retire(Retired::Sampler(sampler.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_sampler on stale handle {sampler:?}"),
            );
        }
    }

    // ---------- Bind groups ----------

    /// A layout. Identical descriptions return the same handle.
    pub fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc,
    ) -> Result<BindGroupLayout, RhiError> {
        let Ok(mut layouts) = self.shared.layouts.layouts.lock() else {
            return Err(RhiError::Device("layout table poisoned".into()));
        };
        let same = |(existing, _): &(BindGroupLayoutDesc, wgpu::BindGroupLayout)| {
            existing.entries == desc.entries
        };
        if let Some(index) = layouts.iter().position(same) {
            return Ok(BindGroupLayout::from_raw(RawHandle {
                index: index as u32,
                generation: 1,
            }));
        }
        for entry in &desc.entries {
            if entry.count.is_some() && !self.shared.caps.bindless {
                return Err(RhiError::Unsupported("binding arrays"));
            }
        }
        let entries: Vec<wgpu::BindGroupLayoutEntry> =
            desc.entries.iter().map(|e| e.to_wgpu()).collect();
        let raw = self.scoped(|| {
            self.shared
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(&desc.label),
                    entries: &entries,
                })
        })?;
        layouts.push((desc.clone(), raw));
        Ok(BindGroupLayout::from_raw(RawHandle {
            index: layouts.len() as u32 - 1,
            generation: 1,
        }))
    }

    /// The description a layout was created from, so tools can record pipelines (PSO
    /// manifests) and recreate the same layout on another device.
    pub fn bind_group_layout_desc(&self, layout: BindGroupLayout) -> Option<BindGroupLayoutDesc> {
        self.shared.layouts.desc(layout)
    }

    pub fn create_bind_group(&self, desc: &BindGroupDesc) -> Result<BindGroup, RhiError> {
        self.alive()?;
        let raw = self.create_raw_bind_group(desc)?;
        Ok(BindGroup(self.resources_mut().bind_groups.insert(raw)))
    }

    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_bind_group(&self, group: BindGroup) {
        if self.resources_mut().bind_groups.retire(group.raw()) {
            self.retire(Retired::BindGroup(group.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_bind_group on stale handle {group:?}"),
            );
        }
    }

    pub(crate) fn bind_group_raw(&self, group: BindGroup) -> Option<wgpu::BindGroup> {
        self.resources().bind_groups.get(group.raw()).cloned()
    }

    pub(crate) fn create_raw_bind_group(
        &self,
        desc: &BindGroupDesc,
    ) -> Result<wgpu::BindGroup, RhiError> {
        let layout_desc = self
            .shared
            .layouts
            .desc(desc.layout)
            .ok_or(RhiError::InvalidHandle(desc.layout.raw()))?;
        let layout = self
            .shared
            .layouts
            .get(desc.layout)
            .ok_or(RhiError::InvalidHandle(desc.layout.raw()))?;
        enum Owned {
            Buffer(wgpu::Buffer, u64, Option<u64>),
            View(wgpu::TextureView),
            Sampler(wgpu::Sampler),
            Views(Vec<wgpu::TextureView>),
        }
        let mut owned = Vec::with_capacity(desc.entries.len());
        {
            let resources = self.resources();
            for entry in &desc.entries {
                let ty = layout_desc
                    .entries
                    .iter()
                    .find(|e| e.binding == entry.binding)
                    .map(|e| e.ty)
                    .ok_or_else(|| {
                        validation(format!(
                            "bind group {} sets binding {} that its layout lacks",
                            desc.label, entry.binding
                        ))
                    })?;
                let texture_view =
                    |texture: Texture, mip: Option<u32>| -> Result<wgpu::TextureView, RhiError> {
                        let tex = resources
                            .textures
                            .get(texture.raw())
                            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
                        let storage = matches!(ty, BindingType::StorageTexture { .. });
                        let depth_only = tex.desc.format.has_stencil()
                            && matches!(ty, BindingType::SampledTexture { .. });
                        if !tex.desc.usage.has_view_usage() {
                            return Err(validation(format!(
                                "bind group {} binds {}, whose usage allows no view (give it \
                                 SAMPLED or STORAGE)",
                                desc.label, tex.desc.label
                            )));
                        }
                        if let (None, false, false, Some(view)) =
                            (mip, storage, depth_only, tex.view.as_ref())
                        {
                            return Ok(view.clone());
                        }
                        let single = storage || mip.is_some();
                        let mip = mip.unwrap_or(0);
                        if mip >= u32::from(tex.desc.mip_levels.max(1)) {
                            return Err(validation(format!(
                                "bind group {} uses mip {mip} of {}",
                                desc.label, tex.desc.label
                            )));
                        }
                        Ok(tex.raw.create_view(&wgpu::TextureViewDescriptor {
                            label: None,
                            dimension: Some(tex.desc.default_view_dimension().to_wgpu()),
                            aspect: if tex.desc.format.is_depth() {
                                wgpu::TextureAspect::DepthOnly
                            } else {
                                wgpu::TextureAspect::All
                            },
                            base_mip_level: mip,
                            mip_level_count: if single { Some(1) } else { None },
                            ..Default::default()
                        }))
                    };
                owned.push(match &entry.resource {
                    BindingResource::Buffer {
                        buffer,
                        offset,
                        size,
                    } => {
                        let raw = resources
                            .buffers
                            .get(buffer.raw())
                            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
                        Owned::Buffer(raw.raw.clone(), *offset, *size)
                    }
                    BindingResource::Texture(texture) => Owned::View(texture_view(*texture, None)?),
                    BindingResource::TextureMip { texture, mip } => {
                        Owned::View(texture_view(*texture, Some(*mip))?)
                    }
                    BindingResource::View(view) => {
                        let entry = resources
                            .views
                            .get(view.raw())
                            .ok_or(RhiError::InvalidHandle(view.raw()))?;
                        Owned::View(entry.raw.clone())
                    }
                    BindingResource::Sampler(sampler) => {
                        let entry = resources
                            .samplers
                            .get(sampler.raw())
                            .ok_or(RhiError::InvalidHandle(sampler.raw()))?;
                        Owned::Sampler(entry.0.clone())
                    }
                    BindingResource::TextureArray(textures) => {
                        let mut views = Vec::with_capacity(textures.len());
                        for texture in textures {
                            views.push(texture_view(*texture, None)?);
                        }
                        Owned::Views(views)
                    }
                });
            }
        }
        let view_refs: Vec<Vec<&wgpu::TextureView>> = owned
            .iter()
            .map(|o| match o {
                Owned::Views(views) => views.iter().collect(),
                _ => Vec::new(),
            })
            .collect();
        let entries: Vec<wgpu::BindGroupEntry> = desc
            .entries
            .iter()
            .zip(owned.iter().zip(&view_refs))
            .map(|(entry, (owned, refs))| wgpu::BindGroupEntry {
                binding: entry.binding,
                resource: match owned {
                    Owned::Buffer(buffer, offset, size) => {
                        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer,
                            offset: *offset,
                            size: size.and_then(std::num::NonZeroU64::new),
                        })
                    }
                    Owned::View(view) => wgpu::BindingResource::TextureView(view),
                    Owned::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
                    Owned::Views(_) => wgpu::BindingResource::TextureViewArray(refs),
                },
            })
            .collect();
        self.scoped(|| {
            self.shared
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&desc.label),
                    layout: &layout,
                    entries: &entries,
                })
        })
    }

    // ---------- Timestamps ----------

    pub fn create_timestamp_pool(&self, count: u32) -> Result<TimestampPool, RhiError> {
        self.alive()?;
        if !self.shared.caps.timestamps {
            return Err(RhiError::Unsupported("timestamp queries"));
        }
        let count = count.clamp(1, 4096);
        let set = self
            .shared
            .device
            .create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("euc_rhi.timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count,
            });
        let buffer = |label| {
            self.shared.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(count) * 8,
                usage: wgpu::BufferUsages::QUERY_RESOLVE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let resolve = buffer("euc_rhi.timestamps.resolve");
        let scratch = buffer("euc_rhi.timestamps.scratch");
        Ok(TimestampPool(self.resources_mut().timestamps.insert(
            TimestampEntry {
                set,
                resolve,
                scratch,
                count,
            },
        )))
    }

    /// A stale or already destroyed handle logs one `InvalidHandle` and is otherwise ignored, in
    /// every build and whatever `rhi.validate` says.
    pub fn destroy_timestamp_pool(&self, pool: TimestampPool) {
        if self.resources_mut().timestamps.retire(pool.raw()) {
            self.retire(Retired::Timestamps(pool.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_timestamp_pool on stale handle {pool:?}"),
            );
        }
    }

    pub(crate) fn query_set(&self, pool: TimestampPool) -> Option<(wgpu::QuerySet, u32)> {
        self.resources()
            .timestamps
            .get(pool.raw())
            .map(|e| (e.set.clone(), e.count))
    }

    pub(crate) fn query_resolve(
        &self,
        pool: TimestampPool,
    ) -> Option<(wgpu::QuerySet, wgpu::Buffer, u32)> {
        self.resources()
            .timestamps
            .get(pool.raw())
            .map(|e| (e.set.clone(), e.resolve.clone(), e.count))
    }

    /// The pool's resolve scratch, for resolves whose offset `wgpu` would refuse.
    pub(crate) fn query_scratch(&self, pool: TimestampPool) -> Option<wgpu::Buffer> {
        self.resources()
            .timestamps
            .get(pool.raw())
            .map(|e| e.scratch.clone())
    }

    /// Reads resolved timestamps as nanoseconds on the GPU clock. Blocks.
    pub fn read_timestamps(
        &self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<Vec<f64>, RhiError> {
        self.refuse_blocking_read("Device::read_timestamps", "Device::read_timestamps_async")?;
        self.read_timestamps_async(pool, first, count)?.wait(self)
    }

    /// [`Device::read_timestamps`] without blocking: starts copying `count` resolved slots
    /// from `first` to the CPU, after all work submitted before this call. Resolve the slots
    /// with `CommandEncoder::resolve_timestamps` and submit first; take the nanoseconds with
    /// [`TimestampReadback::try_take`], calling [`Device::poll`] between tries. The read copies
    /// into its own slice of the readback ring, so the pool can be written and resolved again
    /// at once.
    pub fn read_timestamps_async(
        &self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<TimestampReadback, RhiError> {
        self.alive()?;
        let (_, resolve, size) = self
            .query_resolve(pool)
            .ok_or(RhiError::InvalidHandle(pool.raw()))?;
        if first.checked_add(count).is_none_or(|end| end > size) || count == 0 {
            return Err(validation("timestamp range out of the pool".to_string()));
        }
        let readback = self.start_readback(&resolve, u64::from(first) * 8, u64::from(count) * 8)?;
        Ok(TimestampReadback {
            readback,
            period_ns: f64::from(self.shared.caps.timestamp_period_ns),
        })
    }

    pub(crate) fn pass_timer(&self) -> std::sync::MutexGuard<'_, crate::pass_timer::PassTimer> {
        self.shared
            .pass_timer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // ---------- Readback ----------

    /// Copies a buffer range to the CPU. Blocks until the GPU has finished all submitted work.
    pub fn read_buffer(&self, buffer: Buffer, offset: u64, size: u64) -> Result<Vec<u8>, RhiError> {
        self.refuse_blocking_read("Device::read_buffer", "Device::read_buffer_async")?;
        let raw = self
            .buffer_raw(buffer)
            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
        self.read_raw_buffer(&raw, offset, size)
    }

    fn read_raw_buffer(
        &self,
        raw: &wgpu::Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Vec<u8>, RhiError> {
        let readback = self.start_readback(raw, offset, size)?;
        readback.wait(self)
    }

    /// Starts copying a buffer range to the CPU without waiting. Take the bytes later with
    /// [`Readback::try_take`]; the GPU writes them after all work submitted before this call.
    /// A `MemoryLocation::Readback` buffer is read in place: do not write it until the read is
    /// taken or dropped.
    pub fn read_buffer_async(
        &self,
        buffer: Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        self.alive()?;
        let raw = self
            .buffer_raw(buffer)
            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
        self.start_readback(&raw, offset, size)
    }

    fn start_readback(
        &self,
        raw: &wgpu::Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        refuse_inside_fill()?;
        readback_core::check_buffer_read(offset, size, raw.size())?;
        if raw.usage().contains(wgpu::BufferUsages::MAP_READ) {
            // One in-place read of a buffer at a time (RHI-27): a second's map would fail, and
            // dropping it would unmap the buffer under the first. Checked and claimed in one
            // locked step (RHI-36), so two threads reading one buffer cannot both pass; the
            // claim is the read's until it is taken or dropped. A staged write still being
            // queued into the buffer refuses the read too (RHI-38): its copy could otherwise be
            // queued after this read's flush and land in the mapped buffer, and wgpu would
            // refuse that whole submit.
            let set = &self.shared.timeline.in_place;
            {
                let mut in_place = set
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if in_place.writing.contains_key(raw) {
                    return Err(validation(
                        "the buffer has a staged write being queued; read it once the write returns"
                            .to_string(),
                    ));
                }
                if !in_place.reading.insert(raw.clone()) {
                    return Err(validation(
                        "the buffer already has an in-place read outstanding; take or drop it \
                         first"
                            .to_string(),
                    ));
                }
            }
            // Until the read below owns the claim, an unwind releases it, so a panic in the
            // flush never leaves the buffer claimed for good (RHI-38, the RHI-36 review's N1).
            let claim = ClaimGuard {
                set,
                buffer: Some(raw.clone()),
            };
            #[cfg(test)]
            if tests_hooks::PANIC_AFTER_CLAIM.with(|p| p.replace(false)) {
                panic!("test: a panic after the in-place claim");
            }
            // A `MemoryLocation::Readback` buffer is mapped in place once the work before it,
            // and any upload into it still waiting in the staging ring, has run.
            let serial = self.flush_uploads().max(self.shared.timeline.submitted());
            // The claim is the read's once `map_in_place` issues `map_async`: only the
            // `Readback`'s construction follows it there, and the guard is disarmed as soon as
            // that returns (the #1033 review's N2).
            let read = self.map_in_place(raw.clone(), offset, size, serial);
            claim.disarm();
            return Ok(read);
        }
        if !raw.usage().contains(wgpu::BufferUsages::COPY_SRC) {
            return Err(validation("readback needs a COPY_SRC buffer".to_string()));
        }
        let slice = self.readback_ring().alloc(size, None, |encoder, dst, at| {
            encoder.copy_buffer_to_buffer(raw, offset, dst, at, size);
        })?;
        // The copy runs right after the uploads queued before this call, in this submit or an
        // earlier one another thread made.
        let serial = self.shared.timeline.submit_raw(Vec::new());
        Ok(self.ring_readback(slice, size, serial))
    }

    /// A read of `size` bytes from a ring slice its copy was submitted with by `serial`.
    pub(crate) fn ring_readback(&self, slice: RingSlice, size: u64, serial: u64) -> Readback {
        Readback {
            offset: slice.offset,
            size,
            skip: 0,
            serial,
            in_stream: None,
            done: false,
            key: None,
            loss: Arc::clone(&self.shared.timeline.loss),
            source: ReadSource::Ring {
                ring: Arc::clone(self.readback_ring()),
                slice,
            },
        }
    }

    /// A read recorded in a command list (RHI-26): its slice, and the cell its list's submit
    /// fills with the serial.
    pub(crate) fn in_stream_readback(
        &self,
        slice: RingSlice,
        size: u64,
        serial: Arc<AtomicU64>,
    ) -> Readback {
        let mut read = self.ring_readback(slice, size, 0);
        read.in_stream = Some(serial);
        read
    }

    /// A timestamp read of `readback`'s bytes.
    pub(crate) fn timestamp_readback(&self, readback: Readback) -> TimestampReadback {
        TimestampReadback {
            readback,
            period_ns: f64::from(self.shared.caps.timestamp_period_ns),
        }
    }

    /// Maps `buffer`, which the caller has already claimed in the in-place set, for a read.
    fn map_in_place(&self, buffer: wgpu::Buffer, offset: u64, size: u64, serial: u64) -> Readback {
        let start = offset - offset % wgpu::MAP_ALIGNMENT;
        let (skip, offset, size) = ((offset - start) as usize, start, size + (offset - start));
        let loss = Arc::clone(&self.shared.timeline.loss);
        let key = loss.wakers.key();
        let reading = Arc::clone(&self.shared.timeline.in_place);
        let state = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&state);
        let wakers = Arc::clone(&loss.wakers);
        buffer
            .slice(offset..offset + size)
            .map_async(wgpu::MapMode::Read, move |result| {
                if let Ok(mut slot) = sink.lock() {
                    *slot = Some(result.map_err(|err| err.to_string()));
                }
                wakers.wake_key(key);
            });
        Readback {
            offset,
            size,
            skip,
            serial,
            in_stream: None,
            done: false,
            key: None,
            loss,
            source: ReadSource::InPlace {
                buffer,
                state,
                key,
                reading,
            },
        }
    }

    /// Whether `raw` is mapped in place by a read not yet taken or dropped (RHI-27).
    pub(crate) fn reading_in_place(&self, raw: &wgpu::Buffer) -> bool {
        self.shared
            .timeline
            .in_place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .reading
            .contains(raw)
    }

    pub(crate) fn readback_ring(&self) -> &Arc<ReadbackRing> {
        &self.shared.timeline.readback
    }

    /// The readback ring's chunks and traffic (RHI-22).
    pub fn readback_stats(&self) -> ReadbackStats {
        self.readback_ring().stats()
    }

    /// Reads one mip and layer of a texture to the CPU. Blocks.
    pub fn read_texture(
        &self,
        texture: Texture,
        mip: u32,
        layer: u32,
    ) -> Result<TextureData, RhiError> {
        self.refuse_blocking_read("Device::read_texture", "Device::read_texture_async")?;
        self.read_texture_async(texture, mip, layer)?.wait(self)
    }

    /// On a page, a blocking read refuses before it allocates or submits anything, so the
    /// refusal has no side effect (VER-40 C2); a lost device answers `DeviceLost` first.
    fn refuse_blocking_read(
        &self,
        call: &'static str,
        instead: &'static str,
    ) -> Result<(), RhiError> {
        self.alive()?;
        if self.page().on_page() {
            return Err(self.page().refuse(call, instead));
        }
        Ok(())
    }

    /// Starts copying one mip and layer of a texture to the CPU without waiting (VER-40). The
    /// copy is submitted now, after all work submitted before this call, so it reads a swapchain
    /// image drawn this frame when called before its present. Take the texels later with
    /// [`TextureReadback::try_take`] after [`Device::poll`] or `end_frame`; nothing waits, so a
    /// page can read its own frame.
    pub fn read_texture_async(
        &self,
        texture: Texture,
        mip: u32,
        layer: u32,
    ) -> Result<TextureReadback, RhiError> {
        self.alive()?;
        refuse_inside_fill()?;
        let (raw, desc) = {
            let resources = self.resources();
            let entry = resources
                .textures
                .get(texture.raw())
                .ok_or(RhiError::InvalidHandle(texture.raw()))?;
            (entry.raw.clone(), entry.desc.clone())
        };
        let read = TextureRead::new(&desc, mip, layer)?;
        let size = read.size();
        let aspect = if desc.format.is_depth() {
            wgpu::TextureAspect::DepthOnly
        } else {
            wgpu::TextureAspect::All
        };
        let slice = self.readback_ring().alloc(size, None, |encoder, dst, at| {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &raw,
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: dst,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: at,
                        bytes_per_row: Some(read.padded),
                        rows_per_image: Some(read.height),
                    },
                },
                wgpu::Extent3d {
                    width: read.width,
                    height: read.height,
                    depth_or_array_layers: 1,
                },
            );
        })?;
        let serial = self.scoped(|| self.shared.timeline.submit_raw(Vec::new()))?;
        Ok(TextureReadback {
            readback: self.ring_readback(slice, size, serial),
            read,
        })
    }

    /// Mip 0 of a texture as RGBA bytes.
    pub fn read_texture_rgba8(&self, texture: Texture) -> Result<Vec<u8>, RhiError> {
        let data = self.read_texture(texture, 0, 0)?;
        data.to_rgba8()
            .ok_or(RhiError::Unsupported("RGBA8 readback of this format"))
    }

    /// Mip 0 of a texture as four floats per texel.
    pub fn read_texture_f32(&self, texture: Texture) -> Result<Vec<[f32; 4]>, RhiError> {
        let data = self.read_texture(texture, 0, 0)?;
        data.to_f32()
            .ok_or(RhiError::Unsupported("float readback of this format"))
    }

    // ---------- Frames and lifetime ----------

    fn retire(&self, item: Retired) {
        // A copy in the staging ring's pending list still writes it: wait for that submit too.
        // Read before the serial, so a submit in between can only make the wait one longer.
        let pending = matches!(item, Retired::Buffer(h) | Retired::Texture(h)
            if self.staging().is_pending_dst(h));
        let serial = self.shared.timeline.submitted() + u64::from(pending);
        if let Ok(mut retired) = self.shared.retired.lock() {
            retired.push((serial, item));
        }
    }

    /// Frees destroyed resources, and released pipelines (RHI-25), the GPU has finished with.
    /// Returns how many were freed.
    pub fn collect_garbage(&self) -> usize {
        self.shared.timeline.poll();
        let done = self.shared.timeline.completed();
        self.staging().retire(done);
        self.readback_ring().retire(done);
        let pipelines = self.shared.pipelines.collect(done);
        // Only this function takes `retired_ready`, and it takes it before `retired`.
        let Ok(mut ready) = self.shared.retired_ready.lock() else {
            return pipelines;
        };
        ready.clear();
        match self.shared.retired.lock() {
            // In place, in retiring order: what is done moves to the kept list, the rest stays
            // (no list is built per call, REND-56).
            Ok(mut retired) => retired.retain(|&(serial, item)| {
                let finished = serial <= done;
                if finished {
                    ready.push(item);
                }
                !finished
            }),
            Err(_) => return pipelines,
        }
        if ready.is_empty() {
            return pipelines;
        }
        let mut resources = self.resources_mut();
        for item in ready.iter() {
            match *item {
                Retired::Buffer(h) => {
                    if let Some(entry) = resources.buffers.free(h) {
                        entry.raw.destroy();
                    }
                }
                Retired::Texture(h) => {
                    if let Some(entry) = resources.textures.free(h)
                        && !entry.external
                    {
                        entry.raw.destroy();
                    }
                }
                Retired::Sampler(h) => {
                    resources.samplers.free(h);
                }
                Retired::View(h) => {
                    resources.views.free(h);
                }
                Retired::BindGroup(h) => {
                    resources.bind_groups.free(h);
                }
                Retired::Timestamps(h) => {
                    resources.timestamps.free(h);
                }
                Retired::Heap(h) => {
                    resources.heaps.free(h);
                }
            }
        }
        ready.len() + pipelines
    }

    /// Checks for finished GPU work and runs readback callbacks, without blocking.
    pub fn poll(&self) {
        self.shared.timeline.poll();
        // On a page a pipeline's error scopes settle on a later turn of the page (RHI-34).
        self.shared.pipelines.poll_pending();
    }

    /// Blocks until the GPU has finished everything submitted, after submitting any pending
    /// uploads. Ends the staging ring's frame, so in-stream slices from before it are stale.
    pub fn wait_idle(&self) -> Result<(), RhiError> {
        // A lost device says so, and a page refuses before anything ends the staging frame,
        // so slices made earlier in the frame stay valid (RHI-34).
        if let Some(lost) = self.shared.timeline.lost_error() {
            return Err(lost);
        }
        if self.page().on_page() {
            return Err(self.page().refuse(
                "Device::wait_idle",
                "Device::poll, then Device::completed_serial",
            ));
        }
        self.flush_uploads();
        self.shared.timeline.end_staging_frame();
        self.shared.timeline.wait_idle()?;
        self.collect_garbage();
        Ok(())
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

    /// Whether the GPU has room for another frame: fewer than `max_frames_in_flight` ended frames
    /// are unfinished. [`Device::end_frame`] waits for that itself, except on a page, where nothing
    /// may wait: a page's loop asks this first and tries again at its next frame callback
    /// (RHI-46). A lost device always has room, so its owner finds out.
    pub fn frame_room(&self) -> bool {
        self.unfinished_frames() < self.max_frames_in_flight() as usize
    }

    /// How many ended frames the GPU has not finished, without waiting: 0 on a lost device.
    pub fn unfinished_frames(&self) -> usize {
        if self.is_lost() {
            return 0;
        }
        self.poll();
        let completed = self.shared.timeline.completed();
        let Ok(mut frames) = self.shared.frame_serials.lock() else {
            return 0;
        };
        while frames.front().is_some_and(|serial| *serial <= completed) {
            frames.pop_front();
        }
        frames.len()
    }

    /// Ends a frame: resolves its timed passes ([`Device::timed_pass`]), ends the staging
    /// ring's frame, waits so no more than `max_frames_in_flight` frames are queued, then frees
    /// destroyed resources and staging the GPU has finished with.
    /// A lost device does nothing here.
    pub fn end_frame(&self, frame: u64) {
        self.shared.last_frame.fetch_max(frame, Ordering::AcqRel);
        if self.is_lost() {
            return;
        }
        self.shared.pipelines.save_when_quiet();
        self.resolve_timed_passes();
        self.shared.timeline.end_staging_frame();
        // On a page nothing waits: a poll runs the queue's work-done callbacks, which alone move
        // `completed` (RHI-34), and the page's loop asks `frame_room` before its next frame. The
        // browser's frame callback comes whether or not the GPU keeps up (RHI-46).
        if self.page().on_page() {
            if let Ok(mut frames) = self.shared.frame_serials.lock() {
                frames.push_back(self.shared.timeline.submitted());
                while frames.len() > PAGE_FRAMES_TRACKED {
                    frames.pop_front();
                }
            }
            self.poll();
            self.collect_garbage();
            return;
        }
        let serial = self.shared.timeline.submitted();
        let limit = self.max_frames_in_flight() as usize;
        let mut wait_for = Vec::new();
        if let Ok(mut frames) = self.shared.frame_serials.lock() {
            frames.push_back(serial);
            while frames.len() >= limit {
                match frames.pop_front() {
                    Some(oldest) => wait_for.push(oldest),
                    None => break,
                }
            }
        }
        if let Some(oldest) = wait_for.into_iter().max()
            && let Err(err) = self
                .shared
                .timeline
                .wait(oldest, Some(Duration::from_secs(10)))
        {
            self.report(ValidationKind::Backend, format!("frame pacing wait: {err}"));
        }
        if !self.shared.keeps_destroyed.load(Ordering::Relaxed) {
            self.collect_garbage();
        }
    }

    /// While on, [`Device::end_frame`] frees nothing. A driver that still builds the programs of
    /// the frame it draws may hold a lock that freeing takes, so a window that must answer
    /// during its first pictures frees only between them, with [`Device::collect_garbage`].
    pub fn keep_destroyed(&self, keep: bool) {
        self.shared.keeps_destroyed.store(keep, Ordering::Relaxed);
    }

    // ---------- Placed resources and budgets (RHI-10b) ----------

    /// A transient heap of at least `bytes`, rounded up to [`crate::PLACEMENT_ALIGNMENT`], for
    /// placed resources that share memory. On `wgpu` it holds no memory itself: each placed
    /// resource is a dedicated one, checked against the heap's bounds and the aliasing rule as
    /// a native backend checks it.
    pub fn create_transient_heap(&self, bytes: u64) -> Result<crate::TransientHeap, RhiError> {
        self.alive()?;
        let size = bytes
            .checked_next_multiple_of(crate::PLACEMENT_ALIGNMENT)
            .filter(|size| *size > 0)
            .ok_or_else(|| {
                crate::placed::aliasing_error(format!(
                    "a transient heap of {bytes} bytes cannot be made"
                ))
            })?;
        let handle = self.resources_mut().heaps.insert(size);
        Ok(crate::TransientHeap(handle))
    }

    /// Destroys a heap once the GPU has finished the work submitted so far. Every resource
    /// placed in it must be destroyed first: otherwise this logs `Aliasing` and keeps the heap.
    pub fn destroy_transient_heap(&self, heap: crate::TransientHeap) {
        let placed = self.placed().placed_in(heap);
        if placed > 0 {
            self.report(
                ValidationKind::Aliasing,
                format!("destroy_transient_heap on {heap:?} with {placed} resources placed in it; destroy them first"),
            );
            return;
        }
        if self.resources_mut().heaps.retire(heap.raw()) {
            self.retire(Retired::Heap(heap.raw()));
        } else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("destroy_transient_heap on stale handle {heap:?}"),
            );
        }
    }

    /// The size of a live transient heap.
    pub fn transient_heap_size(&self, heap: crate::TransientHeap) -> Option<u64> {
        self.resources().heaps.get(heap.raw()).copied()
    }

    /// What a buffer of `desc` takes in a transient heap: its size rounded up to
    /// [`crate::PLACEMENT_ALIGNMENT`], at that alignment.
    pub fn buffer_placement(&self, desc: &BufferDesc) -> Result<crate::Placement, RhiError> {
        // A size near `u64::MAX` stays too large instead of wrapping to 0.
        let size = desc
            .size
            .max(4)
            .checked_next_multiple_of(4)
            .unwrap_or(u64::MAX);
        crate::placed::placement_of(size)
    }

    /// What a texture of `desc` takes in a transient heap: [`TextureDesc::size_bytes`] rounded
    /// up to [`crate::PLACEMENT_ALIGNMENT`], at that alignment.
    pub fn texture_placement(&self, desc: &TextureDesc) -> Result<crate::Placement, RhiError> {
        crate::placed::placement_of(desc.size_bytes())
    }

    /// A buffer placed at `offset` in `heap` (aligned and inside the heap, as
    /// [`Device::buffer_placement`] says). On `wgpu` it is a dedicated buffer.
    pub fn place_buffer(
        &self,
        heap: crate::TransientHeap,
        offset: u64,
        desc: &BufferDesc,
    ) -> Result<Buffer, RhiError> {
        self.alive()?;
        let placement = self.buffer_placement(desc)?;
        self.check_placement(heap, offset, placement, &desc.label)?;
        let buffer = self.create_buffer(desc)?;
        self.record_placement(buffer.into(), heap, offset, placement.size);
        Ok(buffer)
    }

    /// A texture placed at `offset` in `heap`; on `wgpu` a dedicated texture.
    pub fn place_texture(
        &self,
        heap: crate::TransientHeap,
        offset: u64,
        desc: &TextureDesc,
    ) -> Result<Texture, RhiError> {
        self.alive()?;
        let placement = self.texture_placement(desc)?;
        self.check_placement(heap, offset, placement, &desc.label)?;
        let texture = self.create_texture(desc)?;
        self.record_placement(texture.into(), heap, offset, placement.size);
        Ok(texture)
    }

    /// Whether the resource was placed in a transient heap and is alive.
    pub fn is_placed(&self, resource: crate::Placed) -> bool {
        self.placed().is_placed(resource)
    }

    /// What each class of GPU memory may hold and holds. `wgpu` reports no driver budget: the
    /// device-local budget is the adapter's dedicated memory (0 when it has none of its own or
    /// does not say), the host classes' budgets are 0 (unknown), and `used` is what this
    /// device's own tables hold.
    pub fn memory_budget(&self) -> Vec<crate::RhiMemoryBudget> {
        let (mut device_local, mut upload, mut readback) = (0u64, 0u64, 0u64);
        {
            let resources = self.resources();
            for entry in resources.buffers.iter() {
                match entry.desc.memory {
                    MemoryLocation::Upload => upload += entry.desc.size,
                    MemoryLocation::Readback => readback += entry.desc.size,
                    MemoryLocation::DeviceLocal | MemoryLocation::DeviceUpload => {
                        device_local += entry.desc.size;
                    }
                }
            }
            device_local += resources
                .textures
                .iter()
                .filter(|e| !e.external)
                .map(|e| e.desc.size_bytes())
                .sum::<u64>();
        }
        let staging = self.staging().stats();
        let rings = self.readback_stats();
        let budget = |class, budget, used| crate::RhiMemoryBudget {
            class,
            budget,
            used,
            fragmentation: 0.0,
        };
        vec![
            budget(
                crate::HeapClass::DeviceLocal,
                self.shared.info.dedicated_memory_bytes,
                device_local,
            ),
            budget(
                crate::HeapClass::Upload,
                0,
                upload + staging.pooled_bytes + staging.dedicated_bytes,
            ),
            budget(
                crate::HeapClass::Readback,
                0,
                readback + rings.pooled_bytes + rings.dedicated_bytes,
            ),
        ]
    }

    /// Whether any placed resource is alive, so encoders note uses for the aliasing check.
    pub(crate) fn has_placed(&self) -> bool {
        self.shared.timeline.placed_count.load(Ordering::Relaxed) > 0
    }

    fn placed(&self) -> std::sync::MutexGuard<'_, crate::AliasTracker> {
        self.shared
            .timeline
            .placed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn check_placement(
        &self,
        heap: crate::TransientHeap,
        offset: u64,
        placement: crate::Placement,
        label: &str,
    ) -> Result<(), RhiError> {
        let heap_size = self
            .transient_heap_size(heap)
            .ok_or(RhiError::InvalidHandle(heap.raw()))?;
        crate::check_placement(heap_size, offset, placement, label)
    }

    fn record_placement(
        &self,
        resource: crate::Placed,
        heap: crate::TransientHeap,
        offset: u64,
        size: u64,
    ) {
        let mut placed = self.placed();
        placed.place(resource, heap, offset, size);
        self.shared
            .timeline
            .placed_count
            .store(placed.len(), Ordering::Relaxed);
    }

    fn unplace(&self, resource: crate::Placed) {
        let mut placed = self.placed();
        if placed.remove(resource).is_some() {
            self.shared
                .timeline
                .placed_count
                .store(placed.len(), Ordering::Relaxed);
        }
    }

    pub fn memory_report(&self) -> RhiMemoryReport {
        let resources = self.resources();
        let pending = self.shared.retired.lock().map(|r| r.len()).unwrap_or(0);
        let staging = self.staging().stats();
        let readback = self.readback_stats();
        RhiMemoryReport {
            buffers: resources.buffers.live() as u32,
            buffer_bytes: resources.buffers.iter().map(|e| e.desc.size).sum(),
            textures: resources.textures.iter().filter(|e| !e.external).count() as u32,
            texture_bytes: resources
                .textures
                .iter()
                .filter(|e| !e.external)
                .map(|e| e.desc.size_bytes())
                .sum(),
            samplers: resources.samplers.live() as u32,
            views: resources.views.live() as u32,
            bind_groups: resources.bind_groups.live() as u32,
            bind_group_layouts: self.shared.layouts.len() as u32,
            pipelines: self.shared.pipelines.stats().entries,
            pending_destroy: pending as u32,
            staging_bytes: staging.pooled_bytes + staging.dedicated_bytes,
            staging_in_flight_bytes: staging.in_flight_bytes,
            readback_bytes: readback.pooled_bytes + readback.dedicated_bytes,
            readback_in_flight_bytes: readback.in_flight_bytes,
            textures_created: resources.textures_created,
            buffers_created: resources.buffers_created,
        }
    }

    /// Bytes of the live textures and buffers whose label starts with `prefix`, sized as
    /// [`Device::memory_report`] sizes them (external textures excepted): what a feature's own
    /// resources take, found by the labels it gives them (POST-22).
    pub fn labelled_bytes(&self, prefix: &str) -> u64 {
        let resources = self.resources();
        let textures: u64 = resources
            .textures
            .iter()
            .filter(|e| !e.external && e.desc.label.starts_with(prefix))
            .map(|e| e.desc.size_bytes())
            .sum();
        let buffers: u64 = resources
            .buffers
            .iter()
            .filter(|e| e.desc.label.starts_with(prefix))
            .map(|e| e.desc.size)
            .sum();
        textures + buffers
    }

    /// The adapter and caps as JSON, for agents and crash reports.
    pub fn info_json(&self) -> String {
        self.shared.info.to_json()
    }
}

/// Readbacks submit, which a staging fill closure may not do.
fn refuse_inside_fill() -> Result<(), RhiError> {
    if staging::inside_fill() {
        return Err(validation("readback inside a staging fill closure".into()));
    }
    Ok(())
}

fn validation(message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<Device>();
    check::<HashMap<u32, Buffer>>();
}

/// A staged write registered in the device's [`InPlace`] set from its check until its copy is
/// queued, or until it fails or unwinds (RHI-38). Only a `MAP_READ` buffer, which an in-place
/// read can map, is registered.
struct StagedWrite<'a> {
    set: &'a Mutex<InPlace>,
    buffer: Option<wgpu::Buffer>,
}

impl Drop for StagedWrite<'_> {
    fn drop(&mut self) {
        let Some(buffer) = self.buffer.take() else {
            return;
        };
        let mut in_place = self
            .set
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = in_place.writing.get_mut(&buffer) {
            *count -= 1;
            if *count == 0 {
                in_place.writing.remove(&buffer);
            }
        }
    }
}

/// An in-place read's claim between `start_readback`'s check and the [`Readback`] that owns it:
/// released if anything in between unwinds, kept once disarmed (RHI-38, the RHI-36 review's N1).
struct ClaimGuard<'a> {
    set: &'a Mutex<InPlace>,
    buffer: Option<wgpu::Buffer>,
}

impl ClaimGuard<'_> {
    /// The read owns the claim now; its `finish` releases it.
    fn disarm(mut self) {
        self.buffer = None;
    }
}

impl Drop for ClaimGuard<'_> {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            self.set
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .reading
                .remove(&buffer);
        }
    }
}

#[cfg(test)]
mod tests_hooks {
    thread_local! {
        /// Makes this thread's next in-place read panic right after its claim (RHI-38).
        pub(super) static PANIC_AFTER_CLAIM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
}

#[cfg(test)]
mod claim_tests {
    use super::*;

    /// RHI-38 (the RHI-36 review's N1): a panic between an in-place read's claim and the read
    /// that owns it releases the claim, so the buffer can be read and written again.
    #[test]
    fn a_panic_after_the_in_place_claim_leaves_the_buffer_readable() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut desc = BufferDesc::new("rhi38.claim", 16, BufferUsage::COPY_DST);
        desc.memory = MemoryLocation::Readback;
        let buffer = device.create_buffer(&desc).unwrap();
        device.write_buffer(buffer, 0, &[7; 16]).unwrap();
        tests_hooks::PANIC_AFTER_CLAIM.with(|p| p.set(true));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            device.read_buffer_async(buffer, 0, 16)
        }));
        assert!(panicked.is_err(), "the hook panics");
        let mut read = device
            .read_buffer_async(buffer, 0, 16)
            .expect("the claim was released by the unwind");
        let mut bytes = None;
        for _ in 0..8 {
            device.poll();
            if let Some(taken) = read.try_take() {
                bytes = Some(taken.unwrap());
                break;
            }
            device.wait_idle().unwrap();
        }
        assert_eq!(bytes.expect("the read lands"), vec![7; 16]);
        device.write_buffer(buffer, 0, &[8; 16]).unwrap();
        assert!(device.take_validation_errors().is_empty());
    }
}

#[cfg(test)]
mod for_test_tests {
    use super::*;

    /// VER-21: without the variable a missing adapter skips; with it the test fails.
    #[test]
    fn a_missing_adapter_skips_unless_a_gpu_is_required() {
        assert!(device_for_test(Err(RhiError::NoAdapter), false).is_none());
        let required = std::panic::catch_unwind(|| device_for_test(Err(RhiError::NoAdapter), true));
        let Err(message) = required else {
            panic!("a required GPU panics");
        };
        let message = message
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(message.contains("EUC_REQUIRE_GPU=1"), "{message}");
        assert!(message.contains("must not skip"), "{message}");
    }
}

#[cfg(test)]
mod browser_tests {
    use super::*;

    /// RHI-35: the WebGPU profile drops every feature WebGPU does not define and asks for
    /// exactly its default limits; without it a desktop adapter's better limits are asked for.
    #[test]
    fn the_web_profile_keeps_only_webgpu_features_and_default_limits() {
        let desktop = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 64,
            max_bind_groups: 8,
            ..wgpu::Limits::default()
        };
        let (features, limits) = profile(wanted_features(), &desktop, true, None);
        for native in [
            wgpu::Features::IMMEDIATES,
            wgpu::Features::MULTI_DRAW_INDIRECT_COUNT,
            wgpu::Features::TEXTURE_BINDING_ARRAY,
            wgpu::Features::POLYGON_MODE_LINE,
            wgpu::Features::PIPELINE_CACHE,
            wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES,
        ] {
            assert!(!features.contains(native), "{native:?} kept");
        }
        for web in [
            wgpu::Features::TIMESTAMP_QUERY,
            wgpu::Features::INDIRECT_FIRST_INSTANCE,
            wgpu::Features::TEXTURE_COMPRESSION_BC,
        ] {
            assert!(features.contains(web), "{web:?} dropped");
        }
        assert_eq!(limits, wgpu::Limits::default());
        assert_eq!(limits.max_storage_buffers_per_shader_stage, 8);

        let (features, limits) = profile(wanted_features(), &desktop, false, None);
        assert_eq!(features, wanted_features());
        assert_eq!(limits.max_storage_buffers_per_shader_stage, 64);

        let small = wgpu::Limits::downlevel_webgl2_defaults();
        assert_eq!(profile(wanted_features(), &small, true, None).1, small);
    }

    /// VER-42: a lifted storage count raises only that limit, never past the adapter's own,
    /// never below the default, and only under the profile.
    #[test]
    fn a_lifted_storage_count_raises_only_that_limit() {
        let desktop = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 64,
            ..wgpu::Limits::default()
        };
        let (_, limits) = profile(wanted_features(), &desktop, true, Some(32));
        assert_eq!(limits.max_storage_buffers_per_shader_stage, 32);
        assert_eq!(
            wgpu::Limits {
                max_storage_buffers_per_shader_stage: 8,
                ..limits
            },
            wgpu::Limits::default()
        );
        let (_, limits) = profile(wanted_features(), &desktop, true, Some(128));
        assert_eq!(limits.max_storage_buffers_per_shader_stage, 64, "capped");
        let (_, limits) = profile(wanted_features(), &desktop, true, Some(2));
        assert_eq!(
            limits.max_storage_buffers_per_shader_stage, 8,
            "never below"
        );
        let (_, limits) = profile(wanted_features(), &desktop, false, Some(32));
        assert_eq!(
            limits.max_storage_buffers_per_shader_stage, 64,
            "native ignores it"
        );
        // The caps keep a page's limit whatever was lifted (reviews/p4w-pr914-review.md C1).
        assert_eq!(page_storage_per_stage(&desktop), 8);
        let below = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 4,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert_eq!(
            page_storage_per_stage(&below),
            4,
            "an adapter below keeps its own"
        );
    }

    /// RHI-33: a page's async instance asks for WebGPU first and WebGL2 after it; the blocking
    /// path off the web is unchanged.
    #[test]
    fn a_browser_asks_for_webgpu_then_webgl2() {
        assert_eq!(
            BackendPreference::Auto.browser_backends(),
            wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL
        );
        assert_eq!(BackendPreference::Gl.browser_backends(), wgpu::Backends::GL);
        let vulkan = BackendPreference::Vulkan.browser_backends();
        assert!(!vulkan.intersects(wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL));
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(BackendPreference::Auto.backends(), wgpu::Backends::all());
        assert_eq!(BackendPreference::Gl.backends(), wgpu::Backends::GL);
    }

    #[test]
    fn the_newer_d3d12_compiler_is_taken_only_from_the_programs_folder() {
        let dir = std::env::temp_dir().join(format!("euc_dxc_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(Dx12Compiler::DXC_FILE);
        assert_eq!(
            Dx12Compiler::in_folder(Some(&dir)),
            Dx12Compiler::D3dCompile
        );
        std::fs::write(&file, b"").unwrap();
        let found = Dx12Compiler::in_folder(Some(&dir));
        assert_eq!(found, Dx12Compiler::Dxc(file.display().to_string()));
        // Its full path is what Windows is asked for, never the bare name.
        assert!(matches!(
            found.to_wgpu(),
            wgpu::Dx12Compiler::DynamicDxc { dxc_path } if std::path::Path::new(&dxc_path) == file
        ));
        std::fs::remove_dir_all(&dir).unwrap();
        for nowhere in [None, Some(std::path::Path::new(""))] {
            let without = Dx12Compiler::in_folder(nowhere);
            assert_eq!(without.to_wgpu(), wgpu::Dx12Compiler::Fxc);
        }
    }

    #[test]
    fn an_api_asked_for_goes_first_and_the_rest_stay_to_fall_back_on() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let make = |id, backend, device_type| AdapterInfo {
            id: AdapterId(id),
            backend,
            device_type,
            ..device.info().clone()
        };
        let mut found = vec![
            make(0, BackendKind::Gl, DeviceType::Discrete),
            make(1, BackendKind::Vulkan, DeviceType::Cpu),
            make(2, BackendKind::Dx12, DeviceType::Discrete),
            make(3, BackendKind::Vulkan, DeviceType::Integrated),
        ];
        let mut order = |prefer| {
            rank_adapters(&mut found, prefer);
            found.iter().map(|i| i.id.0).collect::<Vec<_>>()
        };
        assert_eq!(order(BackendPreference::Auto), [2, 3, 0, 1]);
        assert_eq!(order(BackendPreference::Vulkan), [3, 1, 2, 0]);
        assert_eq!(order(BackendPreference::Gl), [0, 2, 3, 1]);
        // An API the machine has not got changes nothing.
        assert_eq!(order(BackendPreference::Metal), [2, 3, 0, 1]);

        // A laptop with two cards, the weaker listed first, as Vulkan and Direct3D 12 give them.
        let mut laptop = vec![
            make(0, BackendKind::Vulkan, DeviceType::Integrated),
            make(1, BackendKind::Vulkan, DeviceType::Discrete),
            make(2, BackendKind::Dx12, DeviceType::Integrated),
            make(3, BackendKind::Dx12, DeviceType::Discrete),
            make(4, BackendKind::Dx12, DeviceType::Cpu),
            make(5, BackendKind::Gl, DeviceType::Discrete),
        ];
        let mut order = |prefer| {
            rank_adapters(&mut laptop, prefer);
            laptop.iter().map(|i| i.id.0).collect::<Vec<_>>()
        };
        assert_eq!(order(BackendPreference::Auto), [1, 3, 0, 2, 5, 4]);
        assert_eq!(order(BackendPreference::Dx12), [3, 2, 4, 1, 0, 5]);
        for (name, api) in [
            ("auto", BackendPreference::Auto),
            ("vulkan", BackendPreference::Vulkan),
            ("dx12", BackendPreference::Dx12),
            ("d3d12", BackendPreference::Dx12),
        ] {
            assert_eq!(BackendPreference::parse(name), Some(api));
        }
        assert_eq!(BackendPreference::parse("directx"), None);
    }
}
