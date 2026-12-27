//! Shader bytecode, pipeline descriptions and the pipeline cache.
//!
//! A pipeline description names shader bytecode by [`ContentHash`] and adds fixed-function state.
//! Its hash, without the label, is the [`PipelineKey`]. On `wgpu` the bytecode is WGSL text.
//!
//! [`PipelineCache::get_or_create`] never blocks: it returns a handle in [`PipelineStatus::Pending`]
//! and compiles on the cache's background thread. [`PipelineCache::get_or_create_blocking`]
//! compiles in the caller, for start-up and tools. A pipeline that fails to compile is
//! [`PipelineStatus::Failed`] with the backend's message; nothing panics.
//!
//! Each `get_or_create*` call takes one hold on its pipeline and [`PipelineCache::release`]
//! gives one back (RHI-25). A pipeline with no holds left is released: binding it is an
//! `InvalidHandle` error and its handle reads as `Failed`. The cache frees it only once no
//! unsubmitted command list has bound it and the last submit that did has completed, so a
//! recorded or in-flight command never loses its pipeline.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;
use web_time::Instant;

use crate::binding::{BindGroupLayout, BindGroupLayoutDesc, BindingType};
use crate::dx12_shaders::{self, Dx12ShaderCacheStats, ShaderCache};
use crate::pipeline_batch;
use crate::pipeline_core::{next_list, CompileWorker, PipelineCore, Unbound};
use crate::pso_disk::{self, Fingerprint, PsoCacheDrop, PsoDiskReport};
use crate::types::{CompareFunction, Format, ShaderStages};
use crate::validation::{ErrorLog, ValidationKind};
use crate::LayoutStore;

/// FNV-1a over bytes, stable across runs and machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash(pub u64);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> Self {
        let mut hasher = StableHasher::default();
        hasher.write(bytes);
        Self(hasher.finish())
    }
}

/// A 64-bit FNV-1a hasher, so keys do not change between runs.
pub struct StableHasher(u64);

impl Default for StableHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for StableHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// The bytecode flavour a backend wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BytecodeTarget {
    /// WGSL text, UTF-8. The only target on `wgpu` v1.
    Wgsl,
    SpirV,
    Dxil,
    MetalLib,
}

/// Where pipelines find shader bytecode. `euc_materials` provides its compiler's output through
/// this, so the RHI never depends on the shader toolchain.
pub trait BytecodeSource: Send + Sync {
    fn bytecode(&self, hash: ContentHash, target: BytecodeTarget) -> Option<Arc<[u8]>>;
}

/// An in-memory [`BytecodeSource`] for WGSL written in Rust crates.
#[derive(Default)]
pub struct ShaderLibrary {
    sources: Mutex<HashMap<ContentHash, Arc<[u8]>>>,
}

impl ShaderLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds WGSL source and returns its hash. Adding the same text twice is free.
    pub fn add_wgsl(&self, source: &str) -> ContentHash {
        let hash = ContentHash::of(source.as_bytes());
        if let Ok(mut sources) = self.sources.lock() {
            sources
                .entry(hash)
                .or_insert_with(|| Arc::from(source.as_bytes()));
        }
        hash
    }

    /// A stage reference to `entry` in freshly added WGSL.
    pub fn stage(&self, source: &str, entry: &str) -> ShaderStageRef {
        ShaderStageRef {
            bytecode: self.add_wgsl(source),
            entry: entry.to_string(),
        }
    }

    pub fn len(&self) -> usize {
        self.sources.lock().map(|s| s.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl BytecodeSource for ShaderLibrary {
    fn bytecode(&self, hash: ContentHash, target: BytecodeTarget) -> Option<Arc<[u8]>> {
        if target != BytecodeTarget::Wgsl {
            return None;
        }
        self.sources.lock().ok()?.get(&hash).cloned()
    }
}

/// One shader stage: bytecode plus entry point.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShaderStageRef {
    pub bytecode: ContentHash,
    pub entry: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexFormat {
    Float32,
    Float32x2,
    Float32x3,
    Float32x4,
    Uint32,
    Uint32x2,
    Uint32x3,
    Uint32x4,
    Unorm8x4,
    Uint8x4,
    Uint16x4,
    Float16x2,
    Float16x4,
}

impl VertexFormat {
    fn to_wgpu(self) -> wgpu::VertexFormat {
        match self {
            VertexFormat::Float32 => wgpu::VertexFormat::Float32,
            VertexFormat::Float32x2 => wgpu::VertexFormat::Float32x2,
            VertexFormat::Float32x3 => wgpu::VertexFormat::Float32x3,
            VertexFormat::Float32x4 => wgpu::VertexFormat::Float32x4,
            VertexFormat::Uint32 => wgpu::VertexFormat::Uint32,
            VertexFormat::Uint32x2 => wgpu::VertexFormat::Uint32x2,
            VertexFormat::Uint32x3 => wgpu::VertexFormat::Uint32x3,
            VertexFormat::Uint32x4 => wgpu::VertexFormat::Uint32x4,
            VertexFormat::Unorm8x4 => wgpu::VertexFormat::Unorm8x4,
            VertexFormat::Uint8x4 => wgpu::VertexFormat::Uint8x4,
            VertexFormat::Uint16x4 => wgpu::VertexFormat::Uint16x4,
            VertexFormat::Float16x2 => wgpu::VertexFormat::Float16x2,
            VertexFormat::Float16x4 => wgpu::VertexFormat::Float16x4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexAttribute {
    pub location: u32,
    pub format: VertexFormat,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum VertexStepMode {
    #[default]
    Vertex,
    Instance,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VertexBufferLayout {
    pub stride: u64,
    pub step: VertexStepMode,
    pub attributes: Vec<VertexAttribute>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PrimitiveTopology {
    #[default]
    TriangleList,
    TriangleStrip,
    LineList,
    LineStrip,
    PointList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CullMode {
    #[default]
    None,
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FrontFace {
    #[default]
    Ccw,
    Cw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PolygonMode {
    #[default]
    Fill,
    /// Needs `DeviceCaps::wireframe`.
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct RasterState {
    pub topology: PrimitiveTopology,
    pub cull: CullMode,
    pub front_face: FrontFace,
    pub polygon: PolygonMode,
}

/// Depth test and write state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthState {
    pub format: Format,
    pub write: bool,
    pub compare: CompareFunction,
    pub bias: i32,
    pub bias_slope_scale: f32,
}

impl DepthState {
    /// Reverse-Z: near is 1, far is 0, nearer wins.
    pub fn reverse_z(format: Format, write: bool) -> Self {
        Self {
            format,
            write,
            compare: CompareFunction::GreaterEqual,
            bias: 0,
            bias_slope_scale: 0.0,
        }
    }
}

impl Hash for DepthState {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.format.hash(state);
        self.write.hash(state);
        self.compare.hash(state);
        self.bias.hash(state);
        self.bias_slope_scale.to_bits().hash(state);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// `src * a + dst * (1 - a)`.
    Alpha,
    /// `src + dst * (1 - a)`.
    Premultiplied,
    /// `src + dst`.
    Additive,
    /// `src * dst` in colour; the destination's alpha is kept. The shader outputs a factor (white
    /// leaves the target as it was), so a premultiplied target stays premultiplied.
    Multiply,
    /// `max(src, dst)` per channel, colour and alpha: for coverage masks, not for compositing
    /// colour over a translucent target.
    Max,
}

impl BlendMode {
    fn to_wgpu(self) -> wgpu::BlendState {
        match self {
            BlendMode::Alpha => wgpu::BlendState::ALPHA_BLENDING,
            BlendMode::Premultiplied => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            BlendMode::Additive => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            },
            BlendMode::Multiply => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            },
            // WebGPU requires `One` factors for min and max.
            BlendMode::Max => {
                let max = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Max,
                };
                wgpu::BlendState {
                    color: max,
                    alpha: max,
                }
            }
        }
    }
}

/// One colour output of a graphics pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorTarget {
    pub format: Format,
    pub blend: Option<BlendMode>,
    /// Bits 0..4 are red, green, blue, alpha.
    pub write_mask: u8,
}

impl ColorTarget {
    pub fn new(format: Format) -> Self {
        Self {
            format,
            blend: None,
            write_mask: 0xf,
        }
    }

    pub fn blended(format: Format, blend: BlendMode) -> Self {
        Self {
            format,
            blend: Some(blend),
            write_mask: 0xf,
        }
    }
}

/// A raster pipeline.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct GraphicsPipelineDesc {
    pub label: String,
    pub vertex: ShaderStageRef,
    pub fragment: Option<ShaderStageRef>,
    pub vertex_buffers: Vec<VertexBufferLayout>,
    pub raster: RasterState,
    pub depth: Option<DepthState>,
    pub color_targets: Vec<ColorTarget>,
    pub samples: u8,
    /// Bind group layouts by group index.
    pub layouts: Vec<BindGroupLayout>,
    /// Push-constant bytes, at most 128 and only with `DeviceCaps::push_constant_bytes`.
    pub push_constant_bytes: u32,
}

impl GraphicsPipelineDesc {
    /// A triangle-list pipeline with no vertex buffers, depth or targets yet.
    pub fn new(label: impl Into<String>, vertex: ShaderStageRef) -> Self {
        Self {
            label: label.into(),
            vertex,
            fragment: None,
            vertex_buffers: Vec::new(),
            raster: RasterState::default(),
            depth: None,
            color_targets: Vec::new(),
            samples: 1,
            layouts: Vec::new(),
            push_constant_bytes: 0,
        }
    }
}

/// A compute pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ComputePipelineDesc {
    pub label: String,
    pub shader: ShaderStageRef,
    pub layouts: Vec<BindGroupLayout>,
    pub push_constant_bytes: u32,
}

/// Any pipeline. Mesh and ray-tracing pipelines wait for the native backends.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum PipelineDesc {
    Graphics(GraphicsPipelineDesc),
    Compute(ComputePipelineDesc),
}

impl PipelineDesc {
    pub fn label(&self) -> &str {
        match self {
            PipelineDesc::Graphics(desc) => &desc.label,
            PipelineDesc::Compute(desc) => &desc.label,
        }
    }

    /// The cache key: a stable hash of everything but the label.
    pub fn key(&self) -> PipelineKey {
        let mut hasher = StableHasher::default();
        match self {
            PipelineDesc::Graphics(desc) => {
                0u8.hash(&mut hasher);
                desc.vertex.hash(&mut hasher);
                desc.fragment.hash(&mut hasher);
                desc.vertex_buffers.hash(&mut hasher);
                desc.raster.hash(&mut hasher);
                desc.depth.hash(&mut hasher);
                desc.color_targets.hash(&mut hasher);
                desc.samples.hash(&mut hasher);
                desc.layouts.hash(&mut hasher);
                desc.push_constant_bytes.hash(&mut hasher);
            }
            PipelineDesc::Compute(desc) => {
                1u8.hash(&mut hasher);
                desc.shader.hash(&mut hasher);
                desc.layouts.hash(&mut hasher);
                desc.push_constant_bytes.hash(&mut hasher);
            }
        }
        PipelineKey(hasher.finish())
    }

    /// Its shader stages: vertex then fragment, or compute.
    pub fn stages(&self) -> Vec<&ShaderStageRef> {
        match self {
            PipelineDesc::Graphics(desc) => std::iter::once(&desc.vertex)
                .chain(desc.fragment.as_ref())
                .collect(),
            PipelineDesc::Compute(desc) => vec![&desc.shader],
        }
    }

    /// Its bind group layouts by group index.
    pub fn layouts(&self) -> &[BindGroupLayout] {
        match self {
            PipelineDesc::Graphics(desc) => &desc.layouts,
            PipelineDesc::Compute(desc) => &desc.layouts,
        }
    }

    pub fn push_constant_bytes(&self) -> u32 {
        match self {
            PipelineDesc::Graphics(desc) => desc.push_constant_bytes,
            PipelineDesc::Compute(desc) => desc.push_constant_bytes,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct PipelineKey(pub u64);

/// A pipeline in the cache: a slot index in the low 32 bits and the slot's generation in the
/// high 32, so a handle to a freed pipeline never reaches the one that reuses its slot.
/// A pipeline lives until its last hold is released and the GPU has finished with it
/// ([`PipelineCache::release`]); one nobody releases lives as long as the device.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PipelineHandle(pub(crate) u64);

impl PipelineHandle {
    pub(crate) fn new(index: u32, generation: u32) -> Self {
        Self((u64::from(generation) << 32) | u64::from(index))
    }

    pub(crate) fn index(self) -> usize {
        (self.0 & 0xffff_ffff) as usize
    }

    pub(crate) fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineStatus {
    Pending,
    Ready,
    Failed,
}

/// Counters for agents and the studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCacheStats {
    pub entries: u32,
    pub ready: u32,
    pub pending: u32,
    pub failed: u32,
    pub hits: u64,
    pub misses: u64,
    pub blocking_compiles: u64,
    pub background_compiles: u64,
    pub compile_micros: u64,
    /// New pipelines whose key the on-disk cache knew (RHI-05). Only counted with a cache path.
    pub disk_hits: u64,
    /// New pipelines the on-disk cache did not know.
    pub disk_misses: u64,
    /// Pipelines whose last hold was released and that wait for the GPU to finish with them
    /// (RHI-25). Counted in `entries` until they are freed.
    pub released: u32,
    /// Pipelines freed since the device was made.
    pub freed: u64,
    /// Shader modules alive. A module is freed with the last pipeline that uses it.
    pub shader_modules: u32,
}

#[derive(Clone)]
pub(crate) enum CompiledPipeline {
    Render(wgpu::RenderPipeline),
    Compute(wgpu::ComputePipeline),
}

/// The pipelines one command list bound, so the cache frees none of them before the list is
/// submitted and its submit has completed (RHI-25). Kept in the encoder's scratch, so its
/// memory is reused between lists; a list dropped unsubmitted gives its notes back on drop.
#[derive(Default)]
pub(crate) struct PipelineUses {
    cache: Weak<CacheInner>,
    list: u64,
    handles: Vec<PipelineHandle>,
}

/// What became of a list whose uses are settled.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ListEnd {
    /// Never reached the GPU.
    Dropped,
    /// Submitted as this serial.
    Submitted(u64),
    /// Handed to the caller as a `wgpu` command buffer, to be submitted later.
    Handed,
}

impl PipelineUses {
    /// Starts a new list on `cache`.
    pub(crate) fn begin(&mut self, cache: &PipelineCache) {
        self.settle(ListEnd::Dropped);
        if self.cache.as_ptr() != Arc::as_ptr(&cache.inner) {
            self.cache = Arc::downgrade(&cache.inner);
        }
        self.list = next_list();
    }

    /// Gives the list's notes back: each pipeline it bound is no longer held by an unsubmitted
    /// list, and a submitted one waits for `end`'s serial.
    pub(crate) fn settle(&mut self, end: ListEnd) {
        if self.handles.is_empty() {
            return;
        }
        if let Some(inner) = self.cache.upgrade() {
            inner.settle(&self.handles, end);
        }
        self.handles.clear();
    }
}

impl Drop for PipelineUses {
    fn drop(&mut self) {
        self.settle(ListEnd::Dropped);
    }
}

/// Everything a compile needs, gathered on the calling thread.
/// Storage buffers that `layouts` put in each stage, as vertex, fragment and compute, the way
/// WebGPU's `maxStorageBuffersPerShaderStage` counts them: a binding array counts its length
/// (VER-42).
pub(crate) fn storage_per_stage(layouts: &[BindGroupLayoutDesc]) -> [u32; 3] {
    let mut counts = [0u32; 3];
    for entry in layouts.iter().flat_map(|layout| &layout.entries) {
        if !matches!(entry.ty, BindingType::StorageBuffer { .. }) {
            continue;
        }
        let n = entry.count.unwrap_or(1);
        for (stage, count) in [
            ShaderStages::VERTEX,
            ShaderStages::FRAGMENT,
            ShaderStages::COMPUTE,
        ]
        .into_iter()
        .zip(&mut counts)
        {
            if entry.visibility.contains(stage) {
                *count = count.saturating_add(n);
            }
        }
    }
    counts
}

/// A signature of a pipeline's layouts: the hash of their descriptions, so two pipelines with
/// one label but other bindings (a profile-only permutation) count apart (VER-42).
pub(crate) fn layout_signature(layouts: &[BindGroupLayoutDesc]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    layouts.hash(&mut hasher);
    hasher.finish()
}

/// The [`crate::STORAGE_COUNT_LINE`] for a pipeline. The fields after the label read from the
/// end, so a label with a space in it still parses. The test is the harness's thread name.
pub(crate) fn storage_count_line(
    label: &str,
    signature: u64,
    [vertex, fragment, compute]: [u32; 3],
    test: &str,
) -> String {
    let test: String = test
        .chars()
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect();
    format!(
        "{} {label} sig={signature:016x} vertex={vertex} fragment={fragment} compute={compute} \
         test={test}",
        crate::STORAGE_COUNT_LINE
    )
}

pub(crate) struct Job {
    handle: PipelineHandle,
    desc: PipelineDesc,
    sources: Vec<(ContentHash, Arc<[u8]>)>,
    layouts: Vec<wgpu::BindGroupLayout>,
    layout_descs: Vec<BindGroupLayoutDesc>,
}

impl Job {
    fn whole(&self) -> dx12_shaders::Whole {
        dx12_shaders::Whole {
            desc: self.desc.clone(),
            layouts: self.layout_descs.clone(),
            sources: self.sources.clone(),
        }
    }
}

pub(crate) struct CacheInner {
    device: wgpu::Device,
    features: wgpu::Features,
    /// Logs each new pipeline over WebGPU's storage buffers per stage (VER-42).
    storage_audit: AtomicBool,
    layouts: Arc<LayoutStore>,
    errors: Arc<ErrorLog>,
    core: PipelineCore<wgpu::ShaderModule, CompiledPipeline>,
    /// `wgpu`'s driver-level cache, when the backend has one and a cache path is set.
    driver: Option<wgpu::PipelineCache>,
    /// Direct3D 12's compiled shaders on disk (RHI-54), when the device keeps them.
    shaders: Option<ShaderCache>,
    /// A `Work::KeepShaders` is on its way.
    keeping: AtomicBool,
    /// When the newest pipeline settled, by [`CacheInner::now_ms`].
    newest_settled: AtomicU64,
    disk: Mutex<Disk>,
    disk_hits: AtomicU64,
    disk_misses: AtomicU64,
    /// The crash marker is cleared, so later `mark_first_frame` calls skip the disk lock.
    marked: AtomicBool,
    /// The serial of the first frame's last submit, once `mark_first_frame` ran with the device
    /// alive; `u64::MAX` before. The marker clears when it completes (RHI-31).
    first_frame: AtomicU64,
    /// The device's timeline, for its loss and fences (RHI-31), and its waiting rules
    /// (RHI-34).
    timeline: std::sync::OnceLock<Arc<crate::queue::Timeline>>,
    /// When the cache was made, and since then, in milliseconds, when the first and the newest
    /// pipeline the file does not have settled; 0 for none (RHI-53).
    made: Instant,
    oldest_unsaved: AtomicU64,
    newest_unsaved: AtomicU64,
    /// Held while the file is written.
    saving: Mutex<()>,
    /// On a page, pipelines whose error scopes have not settled yet: `Pending` until a poll
    /// finds them settled (RHI-34).
    settling: Mutex<Vec<Settling>>,
}

/// A pipeline compiled on a page, waiting for its error scopes.
struct Settling {
    handle: PipelineHandle,
    label: String,
    compiled: CompiledPipeline,
    oom: crate::page::Answer<Option<wgpu::Error>>,
    validation: crate::page::Answer<Option<wgpu::Error>>,
}

/// The on-disk side of the cache.
struct Disk {
    fingerprint: Fingerprint,
    report: Option<PsoDiskReport>,
    /// Keys the file listed, plus those saved since.
    known: HashSet<PipelineKey>,
    /// A pipeline the file did not know compiled, or the file was dropped: save rewrites it.
    dirty: bool,
    /// The crash marker this run wrote before handing the blob to the driver, until a frame
    /// presents.
    marker: Option<PathBuf>,
}

/// How long after the last new pipeline the file is saved: a loading screen's pipelines come one
/// after another, and are saved together.
const SAVE_QUIET_MS: u64 = 1_000;
/// The longest a new pipeline waits to be saved while others keep coming.
const SAVE_MOST_MS: u64 = 10_000;

/// What the compile thread does.
#[cfg_attr(
    not(target_arch = "wasm32"),
    expect(
        clippy::large_enum_variant,
        reason = "every one is boxed for the thread's queue, and all but a few are compiles"
    )
)]
enum Work {
    Compile(Job),
    /// Write the cache file (RHI-53).
    Save,
    /// Compile and keep one waiting pipeline's Direct3D 12 shaders (RHI-54).
    KeepShaders,
}

/// Creates and keeps render and compute pipelines, keyed by [`PipelineKey`].
///
/// Background compiles run on one `euc_rhi.pso` thread. The cache's handles own it (MAT-15):
/// when the last handle drops (the device's own goes with the last `Device` clone), the thread
/// finishes the compile in flight, if any, and is joined before the drop returns. Pipelines still
/// queued then stay `Pending`. A process must drop its devices before `main` returns: a leaked
/// device keeps its compile thread running through the process's exit.
#[derive(Clone)]
pub struct PipelineCache {
    /// Its thread keeps only a `Weak<CacheInner>` (MAT-15).
    worker: Arc<CompileWorker<Work>>,
    inner: Arc<CacheInner>,
}

impl PipelineCache {
    /// A cache for `device`. With `disk`, it reads that `.mpso` file now and writes it back on
    /// [`Self::save_to_disk`] and when the device is dropped.
    pub(crate) fn new(
        device: wgpu::Device,
        info: &wgpu::AdapterInfo,
        layouts: Arc<LayoutStore>,
        errors: Arc<ErrorLog>,
        disk: Option<PathBuf>,
        shaders: Option<dx12_shaders::Ask>,
    ) -> Self {
        let features = device.features();
        let fingerprint = Fingerprint::of(info);
        let mut known = HashSet::new();
        let mut driver = None;
        let mut dirty = false;
        let mut marker = None;
        let report = disk.map(|path| {
            let (loaded, mut dropped) = match pso_disk::load(&path, fingerprint) {
                Ok(Some(loaded)) => {
                    let dropped = loaded.dropped.clone();
                    (Some(loaded), dropped)
                }
                Ok(None) => (None, None),
                Err(dropped) => (None, Some(dropped)),
            };
            let mut blob = loaded.as_ref().and_then(|loaded| loaded.blob.as_ref());
            let marker_path = pso_disk::marker_path(&path);
            if blob.is_some() && marker_path.exists() {
                // The last launch handed this blob over and never presented. The file is
                // rewritten without it at once, so a launch killed before it saves cannot hand
                // the same blob over unguarded; until that rewrite lands the marker stays.
                blob = None;
                dropped = Some(PsoCacheDrop::CrashMarker);
                let keys = loaded.as_ref().map_or(&[][..], |loaded| &loaded.keys[..]);
                if pso_disk::store(&path, &pso_disk::encode(fingerprint, keys, &[])).is_ok() {
                    let _ = std::fs::remove_file(&marker_path);
                }
            } else {
                let _ = std::fs::remove_file(&marker_path);
            }
            if let Some(dropped) = &dropped {
                dirty = true;
                errors.report(
                    ValidationKind::Backend,
                    format!("pipeline cache {}: dropped ({dropped:?})", path.display()),
                );
            }
            // Written durably before the driver sees the blob, so a crash inside it, or a hang
            // that ends in a reboot, leaves the marker. Fail closed: a marker that cannot be
            // written means no blob this launch.
            if blob.is_some() {
                if pso_disk::store(&marker_path, b"").is_ok() {
                    marker = Some(marker_path.clone());
                } else {
                    blob = None;
                }
            }
            driver = pso_disk::driver_cache(&device, info, blob);
            if driver.is_none()
                && let Some(marker) = marker.take()
            {
                let _ = std::fs::remove_file(marker);
            }
            let blob_bytes = match &driver {
                Some(_) => blob.map_or(0, |blob| blob.len() as u64),
                None => 0,
            };
            if let Some(loaded) = &loaded {
                known.extend(loaded.keys.iter().copied());
            }
            PsoDiskReport {
                path,
                loaded_keys: known.len() as u32,
                blob_bytes,
                driver_cache: driver.is_some(),
                dropped,
            }
        });
        let shaders = shaders.and_then(|ask| {
            let path = ask.path.clone();
            let (cache, dropped) = ShaderCache::open(&device, ask);
            if let Some(why) = dropped {
                errors.report(
                    ValidationKind::Backend,
                    format!("shader cache {}: not used ({why})", path.display()),
                );
            }
            cache
        });
        Self {
            worker: Arc::new(CompileWorker::default()),
            inner: Arc::new(CacheInner {
                device,
                features,
                storage_audit: AtomicBool::new(false),
                layouts,
                errors,
                core: PipelineCore::default(),
                driver,
                shaders,
                keeping: AtomicBool::new(false),
                newest_settled: AtomicU64::new(0),
                disk: Mutex::new(Disk {
                    fingerprint,
                    report,
                    known,
                    dirty,
                    marker,
                }),
                disk_hits: AtomicU64::new(0),
                disk_misses: AtomicU64::new(0),
                marked: AtomicBool::new(false),
                first_frame: AtomicU64::new(u64::MAX),
                made: Instant::now(),
                oldest_unsaved: AtomicU64::new(0),
                newest_unsaved: AtomicU64::new(0),
                saving: Mutex::new(()),
                timeline: std::sync::OnceLock::new(),
                settling: Mutex::new(Vec::new()),
            }),
        }
    }

    /// From now on, each new pipeline writes a [`crate::STORAGE_COUNT_LINE`] with its storage
    /// buffers per stage to stderr (VER-42).
    pub(crate) fn audit_storage(&self) {
        self.inner.storage_audit.store(true, Ordering::Relaxed);
    }

    /// Returns at once. A new pipeline is `Pending` and compiles on the cache's background thread.
    pub fn get_or_create(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (handle, job) = self.lookup_or_insert(desc, bytecode);
        if let Some(job) = job
            && let Err(work) = self.send(Work::Compile(job))
        {
            // No worker thread: compile here rather than leave the pipeline pending.
            self.inner.run(*work);
        }
        handle
    }

    /// Like [`Self::get_or_create`] but compiles in the caller and waits for a pipeline another
    /// thread is compiling. The result is `Ready` or `Failed`, except on a page, where it may
    /// be `Pending` until a later [`crate::Device::poll`] reads its error scopes (RHI-34). A
    /// `Pending` pipeline binds as a skipped draw, so a caller that must draw on a page treats
    /// only `Failed` as an error; the 2D path's callers do. Inside [`Self::batch`] it returns
    /// `Pending` too, while the batch's threads compile.
    pub fn get_or_create_blocking(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (handle, mut job) = self.lookup_or_insert(desc, bytecode);
        if pipeline_batch::gather(&self.inner, handle, &mut job) {
            return handle;
        }
        match job {
            Some(job) => self.inner.compile(job, true),
            // On a page a hit returns as it stands: `Pending` there is this call's page result.
            None if self.inner.page().is_some_and(|page| page.on_page()) => {}
            None => {
                self.wait(handle, Duration::from_secs(120));
            }
        }
        handle
    }

    /// Gives back one hold that a `get_or_create*` call (or [`Self::prewarm`]) took. When the
    /// last hold goes, the pipeline is released: binding it is an `InvalidHandle` error that
    /// skips the following draws, its status reads `Failed`, and a `get_or_create*` for the
    /// same description takes it back until it is freed. It is freed, with its shader modules
    /// when no other pipeline uses them, once no unsubmitted command list has bound it and the
    /// GPU has finished the last submit that did; [`crate::Device::collect_garbage`] (run by
    /// `end_frame` and `wait_idle`) frees it. The on-disk key index keeps its key.
    ///
    /// Releasing a stale handle, or one with no holds left, logs one `InvalidHandle` and is
    /// otherwise ignored, in every build and whatever `rhi.validate` says.
    pub fn release(&self, handle: PipelineHandle) {
        if !self.inner.core.release(handle) {
            self.inner.errors.report(
                ValidationKind::InvalidHandle,
                format!("release on stale pipeline handle {handle:?}"),
            );
        }
    }

    /// Frees released pipelines the GPU has finished with, given the newest completed serial.
    /// Returns how many were freed.
    pub(crate) fn collect(&self, completed: u64) -> usize {
        self.inner.collect(completed)
    }

    /// Waits until the pipeline leaves `Pending` or `timeout` passes. On a page, where nothing
    /// may wait, it returns the status now, and logs the refusal once when that status is
    /// `Pending`: a settled pipeline needs no wait (RHI-34).
    pub fn wait(&self, handle: PipelineHandle, timeout: Duration) -> PipelineStatus {
        if let Some(page) = self.inner.page()
            && page.on_page()
        {
            let status = self.status(handle);
            if status == PipelineStatus::Pending {
                let _ = page.refuse(
                    "PipelineCache::wait",
                    "PipelineCache::status after Device::poll",
                );
            }
            return status;
        }
        self.inner.core.wait(handle, timeout)
    }

    /// A released or stale handle is `Failed`.
    pub fn status(&self, handle: PipelineHandle) -> PipelineStatus {
        self.inner.core.status(handle)
    }

    /// Whether `handle`'s last hold was given back ([`Self::release`]): its status then reads
    /// `Failed` though nothing failed. The renderer forgets such a handle rather than report it
    /// (REND-47).
    pub fn released(&self, handle: PipelineHandle) -> bool {
        self.inner.core.released(handle)
    }

    /// The backend's message for a failed pipeline; for a released one, that it was released.
    pub fn error(&self, handle: PipelineHandle) -> Option<String> {
        self.inner.core.error(handle)
    }

    /// The key, until the pipeline is freed.
    pub fn key(&self, handle: PipelineHandle) -> Option<PipelineKey> {
        self.inner.core.key(handle)
    }

    /// The label, until the pipeline is freed (a device-lost report names in-flight passes'
    /// pipelines with it).
    pub fn label(&self, handle: PipelineHandle) -> Option<String> {
        self.inner.core.label(handle)
    }

    /// Compiles every description, waiting for all of them. Returns how many are ready. Each
    /// takes a hold, as `get_or_create_blocking` does.
    pub fn prewarm(&self, descs: &[PipelineDesc], bytecode: &dyn BytecodeSource) -> usize {
        descs
            .iter()
            .map(|desc| self.get_or_create_blocking(desc, bytecode))
            .filter(|handle| self.status(*handle) == PipelineStatus::Ready)
            .count()
    }

    pub fn stats(&self) -> PipelineCacheStats {
        PipelineCacheStats {
            disk_hits: self.inner.disk_hits.load(Ordering::Relaxed),
            disk_misses: self.inner.disk_misses.load(Ordering::Relaxed),
            ..self.inner.core.stats()
        }
    }

    /// Call once a frame has presented: the driver took this run's cache blob without crashing,
    /// so its crash marker is removed and the next launch hands the blob over again. Also done
    /// when the cache closes. Later calls, and calls when no blob was handed over, do nothing.
    ///
    /// The first call notes the frame's last submit, and the marker is removed once that
    /// submit's fence has completed: by this call, or a later one. A frame that lost the device
    /// proves nothing, so on a lost device the marker stays (RHI-31).
    pub fn mark_first_frame(&self) {
        if self.inner.marked.load(Ordering::Relaxed) {
            return;
        }
        if let Some(timeline) = self.inner.timeline.get() {
            if timeline.is_lost() {
                return;
            }
            let _ = self.inner.first_frame.compare_exchange(
                u64::MAX,
                timeline.submitted(),
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            if timeline.completed() < self.inner.first_frame.load(Ordering::Acquire) {
                return;
            }
        }
        if self.inner.marked.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(marker) = self
            .inner
            .disk
            .lock()
            .ok()
            .and_then(|mut d| d.marker.take())
        {
            let _ = std::fs::remove_file(marker);
        }
        if let Some(shaders) = &self.inner.shaders {
            shaders.clear_marker();
        }
    }

    /// Settles the pipelines a page compiled whose error scopes have now popped: `Ready`, or
    /// `Failed` with the backend's message. Off a page there are none (RHI-34).
    pub(crate) fn poll_pending(&self) {
        self.inner.poll_settling();
    }

    /// Gives the cache its device's timeline, for `mark_first_frame` and the close (RHI-31).
    pub(crate) fn attach_timeline(&self, timeline: &Arc<crate::queue::Timeline>) {
        let _ = self.inner.timeline.set(Arc::clone(timeline));
    }

    /// What the on-disk cache found when the device opened; `None` without a cache path.
    pub fn disk_report(&self) -> Option<PsoDiskReport> {
        self.inner.disk.lock().ok()?.report.clone()
    }

    /// Writes the `.mpso` file now: every key it knew plus every pipeline ready this run, and
    /// the driver blob where there is one. Returns the bytes written. The cache also saves
    /// itself about a second after new pipelines stop coming, once a frame has drawn (RHI-53),
    /// and when the device is dropped, if anything new compiled since.
    pub fn save_to_disk(&self) -> Result<usize, String> {
        self.inner.save()
    }

    /// How often Direct3D 12's kept shaders were used (RHI-54); `None` where none are kept.
    pub fn dx12_shader_stats(&self) -> Option<Dx12ShaderCacheStats> {
        self.inner.shaders.as_ref().map(ShaderCache::stats)
    }

    /// The pipeline to bind, noted in `uses` so it is not freed before the list's submit
    /// completes. A released or stale handle is `Unbound::Released`.
    pub(crate) fn compiled(
        &self,
        handle: PipelineHandle,
        uses: &mut PipelineUses,
    ) -> Result<(CompiledPipeline, u32), Unbound> {
        let bound = self.inner.core.bind(handle, uses.list, &mut uses.handles);
        // A batch's builder that draws with one of its own pipelines gets it compiled, as it
        // would outside a batch (RHI-52).
        if matches!(bound, Err(Unbound::Pending)) && pipeline_batch::is_gathering(&self.inner) {
            self.inner.core.wait(handle, Duration::from_secs(120));
            return self.inner.core.bind(handle, uses.list, &mut uses.handles);
        }
        bound
    }

    pub(crate) fn inner(&self) -> &Arc<CacheInner> {
        &self.inner
    }

    /// Whether compiles settle on a later poll, as on a page (RHI-34).
    pub(crate) fn compiles_on_a_page(&self) -> bool {
        self.inner.page().is_some_and(|page| page.on_page())
    }

    fn lookup_or_insert(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> (PipelineHandle, Option<Job>) {
        let missed = |key| {
            if let Ok(disk) = self.inner.disk.lock()
                && disk.report.is_some()
            {
                let counter = if disk.known.contains(&key) {
                    &self.inner.disk_hits
                } else {
                    &self.inner.disk_misses
                };
                counter.fetch_add(1, Ordering::Relaxed);
            }
        };
        self.inner.core.lookup_or_insert(desc, missed, |handle| {
            self.gather(handle, desc, bytecode).inspect_err(|message| {
                self.inner.errors.report(
                    ValidationKind::Backend,
                    format!("pipeline {}: {message}", desc.label()),
                );
            })
        })
    }

    fn gather(
        &self,
        handle: PipelineHandle,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> Result<Job, String> {
        let push = desc.push_constant_bytes();
        if push > 0 {
            if !self.inner.features.contains(wgpu::Features::IMMEDIATES) {
                return Err("push constants are not supported on this adapter".into());
            }
            if push > crate::command::MAX_PUSH_CONSTANT_BYTES || !push.is_multiple_of(4) {
                return Err(format!(
                    "{push} push-constant bytes (at most 128, a multiple of 4)"
                ));
            }
        }
        if let PipelineDesc::Graphics(graphics) = desc
            && graphics.raster.polygon == PolygonMode::Line
            && !self
                .inner
                .features
                .contains(wgpu::Features::POLYGON_MODE_LINE)
        {
            return Err("line polygon mode is not supported on this adapter".into());
        }
        let mut sources = Vec::new();
        for stage in desc.stages() {
            let bytes = bytecode
                .bytecode(stage.bytecode, BytecodeTarget::Wgsl)
                .ok_or_else(|| format!("no WGSL for shader {:016x}", stage.bytecode.0))?;
            if std::str::from_utf8(&bytes).is_err() {
                return Err(format!(
                    "shader {:016x} is not UTF-8 WGSL",
                    stage.bytecode.0
                ));
            }
            sources.push((stage.bytecode, bytes));
        }
        let mut layouts = Vec::new();
        for layout in desc.layouts() {
            layouts.push(
                self.inner
                    .layouts
                    .get(*layout)
                    .ok_or_else(|| format!("bind group layout {layout:?} does not exist"))?,
            );
        }
        let audit = self.inner.storage_audit.load(Ordering::Relaxed);
        let mut descs = Vec::new();
        if audit || self.inner.shaders.is_some() {
            descs.extend(
                desc.layouts()
                    .iter()
                    .filter_map(|layout| self.inner.layouts.desc(*layout)),
            );
        }
        if audit {
            let line = storage_count_line(
                desc.label(),
                layout_signature(&descs),
                storage_per_stage(&descs),
                std::thread::current().name().unwrap_or("-"),
            );
            // Straight to the stderr handle: the test harness captures eprintln! from a passing
            // test, and xtask web-storage reads this line.
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "{line}");
        }
        Ok(Job {
            handle,
            desc: desc.clone(),
            sources,
            layouts,
            layout_descs: descs,
        })
    }

    fn send(&self, work: Work) -> Result<(), Box<Work>> {
        let weak: Weak<CacheInner> = Arc::downgrade(&self.inner);
        self.worker.send(Box::new(work), move |work| {
            let Some(inner) = weak.upgrade() else {
                return false;
            };
            inner.run(work);
            true
        })
    }

    /// Saves the cache file on the compile thread when new pipelines have been waiting for it
    /// and no more are coming (RHI-53), so a game that is killed, crashes or is closed by the
    /// system keeps what its players waited for. [`crate::Device::end_frame`] calls it each
    /// frame; it costs one atomic load while there is nothing to save.
    ///
    /// It saves nothing before the first frame has drawn ([`Self::mark_first_frame`]) or on a
    /// lost device: the file stays that of the adapter that works (KERN-58).
    pub(crate) fn save_when_quiet(&self) {
        let inner = &self.inner;
        self.keep_shaders_when_quiet();
        let newest = inner.newest_unsaved.load(Ordering::Relaxed);
        if newest == 0 || !inner.marked.load(Ordering::Relaxed) {
            return;
        }
        let now = inner.now_ms();
        let oldest = inner.oldest_unsaved.load(Ordering::Relaxed);
        if now.saturating_sub(newest) < SAVE_QUIET_MS && now.saturating_sub(oldest) < SAVE_MOST_MS {
            return;
        }
        if inner.timeline.get().is_some_and(|t| t.is_lost()) {
            return;
        }
        // Taken now, so one save is asked for; a pipeline that settles from here on asks again.
        inner.newest_unsaved.store(0, Ordering::Relaxed);
        inner.oldest_unsaved.store(0, Ordering::Relaxed);
        // With no thread to save on, the close still saves.
        let _ = self.send(Work::Save);
    }

    /// Has the compile thread keep one waiting pipeline's Direct3D 12 shaders (RHI-54), one at a
    /// time and only once pipelines stopped coming, so it never holds up one a frame waits for.
    fn keep_shaders_when_quiet(&self) {
        let inner = &self.inner;
        let waiting = inner.shaders.as_ref().is_some_and(ShaderCache::is_waiting);
        if !waiting
            || !inner.marked.load(Ordering::Relaxed)
            || inner
                .now_ms()
                .saturating_sub(inner.newest_settled.load(Ordering::Relaxed))
                < SAVE_QUIET_MS
            // A pipeline asked for meanwhile would wait behind a compile nobody waits for.
            || self.stats().pending != 0
            || inner.keeping.swap(true, Ordering::Relaxed)
        {
            return;
        }
        if self.send(Work::KeepShaders).is_err() {
            inner.keeping.store(false, Ordering::Relaxed);
        }
    }

    /// Stops and joins the compile thread now, as dropping the last handle does.
    #[cfg(test)]
    fn shutdown_worker(&self) {
        self.worker.shutdown();
    }

    /// The compile thread's flags, while it runs.
    #[cfg(test)]
    fn worker_flags(&self) -> Option<Arc<crate::pipeline_core::WorkerFlags>> {
        self.worker.flags()
    }
}

impl CacheInner {
    /// What the compile thread was asked to do.
    fn run(&self, work: Work) {
        match work {
            Work::Compile(job) => self.compile(job, false),
            Work::KeepShaders => {
                if let Some(shaders) = &self.shaders
                    && shaders.store_next()
                {
                    self.note_unsaved();
                }
                self.keeping.store(false, Ordering::Relaxed);
            }
            Work::Save => {
                // The close tries again, so a disk that is full now is said once here.
                if let Err(error) = self.save() {
                    self.errors.report(
                        ValidationKind::Backend,
                        format!("pipeline cache not saved: {error}"),
                    );
                }
            }
        }
    }

    /// Milliseconds since the cache was made, from 1.
    fn now_ms(&self) -> u64 {
        self.made.elapsed().as_millis() as u64 + 1
    }

    /// A pipeline the file does not have is ready, for [`PipelineCache::save_when_quiet`].
    fn note_unsaved(&self) {
        let now = self.now_ms();
        let _ = self
            .oldest_unsaved
            .compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
        self.newest_unsaved.store(now, Ordering::Relaxed);
    }

    /// Writes the file. The disk lock, which a pipeline request takes, is not held while the
    /// driver hands over its blob and the file is written.
    fn save(&self) -> Result<usize, String> {
        // One at a time: the compile thread's own save, and a caller's.
        let _saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        let (path, keys, fingerprint) = {
            let mut disk = self
                .disk
                .lock()
                .map_err(|_| "pipeline cache lock poisoned")?;
            let path = disk
                .report
                .as_ref()
                .map(|report| report.path.clone())
                .ok_or("the device has no pipeline cache path")?;
            disk.known.extend(self.core.ready_keys());
            // Cleared first: what settles from here on makes it dirty again.
            disk.dirty = false;
            let keys: Vec<PipelineKey> = disk.known.iter().copied().collect();
            (path, keys, disk.fingerprint)
        };
        let blob = self
            .driver
            .as_ref()
            .and_then(wgpu::PipelineCache::get_data)
            .unwrap_or_default();
        let bytes = pso_disk::encode(fingerprint, &keys, &blob);
        if let Err(error) = pso_disk::store(&path, &bytes) {
            if let Ok(mut disk) = self.disk.lock() {
                disk.dirty = true;
            }
            return Err(error);
        }
        if let Some(shaders) = &self.shaders {
            shaders.save()?;
        }
        Ok(bytes.len())
    }

    /// The shader module for `hash`, made on first use. It is kept while a live pipeline
    /// counts a reference on it; a module whose pipelines were all freed is not kept.
    fn module(&self, hash: ContentHash, source: &[u8]) -> wgpu::ShaderModule {
        if let Some(module) = self.core.module(hash) {
            return module;
        }
        let text = String::from_utf8_lossy(source);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(&format!("shader {:016x}", hash.0)),
                source: wgpu::ShaderSource::Wgsl(text),
            });
        self.core.keep_module(hash, &module);
        module
    }

    /// Settles a command list's notes (see [`PipelineUses`]).
    fn settle(&self, handles: &[PipelineHandle], end: ListEnd) {
        let serial = match end {
            ListEnd::Dropped | ListEnd::Submitted(0) => None,
            ListEnd::Submitted(serial) => Some(serial),
            // The caller submits it later, through `submit_wgpu`; assume the next serial.
            // `wgpu`'s command buffer holds its own reference, so on `wgpu` a later submit
            // still finds its pipeline.
            ListEnd::Handed => Some(
                self.timeline
                    .get()
                    .map_or(u64::MAX, |t| t.submitted().saturating_add(1)),
            ),
        };
        self.core.settle(handles, serial);
    }

    /// Frees released pipelines ([`PipelineCore::collect`]).
    fn collect(&self, completed: u64) -> usize {
        let freed = self.core.collect(completed);
        // The key index is unaffected by a release: a pipeline that compiled here stays known.
        if !freed.ready_keys.is_empty()
            && let Ok(mut disk) = self.disk.lock()
            && disk.report.is_some()
        {
            disk.known.extend(freed.ready_keys);
        }
        freed.pipelines
    }

    fn page(&self) -> Option<&crate::page::PageWaits> {
        self.timeline.get().map(|timeline| &*timeline.page)
    }

    /// The pipelines whose scopes have settled leave `Pending` (RHI-34).
    fn poll_settling(&self) {
        let waiting = match self.settling.lock() {
            Ok(mut settling) if !settling.is_empty() => std::mem::take(&mut *settling),
            _ => return,
        };
        let mut still = Vec::new();
        for mut entry in waiting {
            // The scopes are two promises, and a poll may fall between them: the one that has
            // answered keeps its answer until the other has too.
            let (validation, oom) = (entry.validation.arrived(), entry.oom.arrived());
            if !(validation && oom) {
                still.push(entry);
                continue;
            }
            self.settle_compiled(
                entry.handle,
                &entry.label,
                entry.compiled,
                entry.oom.take().flatten(),
                entry.validation.take().flatten(),
                "",
            );
        }
        if !still.is_empty()
            && let Ok(mut settling) = self.settling.lock()
        {
            settling.extend(still);
        }
    }

    pub(crate) fn compile(&self, job: Job, blocking: bool) {
        let started = Instant::now();
        // On a page the scopes are popped now and read on a later poll (RHI-34); the
        // out-of-memory scope keeps a page's OOM apart from its validation errors.
        let page = self.page().is_some_and(|page| page.on_page());
        if !page && self.compile_kept(&job, blocking, started) {
            return;
        }
        let oom_scope = page.then(|| self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory));
        // Natively a driver that refuses a pipeline is an internal error, not a validation one
        // (RHI-54): without a scope for it the pipeline would be `Ready` and draw nothing.
        let internal = (!page).then(|| self.device.push_error_scope(wgpu::ErrorFilter::Internal));
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let modules: HashMap<ContentHash, wgpu::ShaderModule> = job
            .sources
            .iter()
            .map(|(hash, bytes)| (*hash, self.module(*hash, bytes)))
            .collect();
        let stages: Vec<(&wgpu::ShaderModule, &str)> = job
            .desc
            .stages()
            .into_iter()
            .map(|stage| (&modules[&stage.bytecode], stage.entry.as_str()))
            .collect();
        let compiled = self.create(&job, &stages);
        let validation = scope.pop();
        let internal = internal.map(wgpu::ErrorScopeGuard::pop);
        let oom = oom_scope.map(wgpu::ErrorScopeGuard::pop);
        self.core.count_compile(blocking, started.elapsed());
        match oom {
            // A page: `Pending` until a poll finds both scopes settled.
            Some(oom) => {
                if let Ok(mut settling) = self.settling.lock() {
                    settling.push(Settling {
                        handle: job.handle,
                        label: job.desc.label().to_string(),
                        compiled,
                        oom: crate::page::Answer::new(oom),
                        validation: crate::page::Answer::new(validation),
                    });
                }
            }
            None => {
                let error = pollster::block_on(validation)
                    .or_else(|| internal.and_then(pollster::block_on));
                if error.is_none()
                    && let Some(shaders) = &self.shaders
                    && !self.is_lost()
                {
                    shaders.accept(job.whole());
                }
                let detail = if error.is_some() {
                    compilation_detail(&job.sources, &modules)
                } else {
                    String::new()
                };
                self.settle_compiled(job.handle, job.desc.label(), compiled, None, error, &detail);
            }
        }
    }

    fn is_lost(&self) -> bool {
        self.timeline.get().is_some_and(|t| t.is_lost())
    }

    /// Makes `job`'s pipeline from the shaders an earlier run kept (RHI-54). `false` when there
    /// are none or Direct3D refused them, and nothing has settled.
    fn compile_kept(&self, job: &Job, blocking: bool, started: Instant) -> bool {
        let Some(shaders) = &self.shaders else {
            return false;
        };
        let whole = job.whole();
        let scopes = [
            wgpu::ErrorFilter::OutOfMemory,
            wgpu::ErrorFilter::Internal,
            wgpu::ErrorFilter::Validation,
        ]
        .map(|filter| self.device.push_error_scope(filter));
        let compiled = shaders.take(&self.device, &whole).map(|stages| {
            let stages: Vec<(&wgpu::ShaderModule, &str)> = stages
                .iter()
                .map(|stage| (&stage.module, stage.entry.as_str()))
                .collect();
            self.create(job, &stages)
        });
        // Popped innermost first.
        let mut failed = false;
        for scope in scopes.into_iter().rev() {
            failed |= pollster::block_on(scope.pop()).is_some();
        }
        let Some(compiled) = compiled else {
            return false;
        };
        if failed || self.is_lost() {
            shaders.refuse(&whole);
            return false;
        }
        shaders.hit();
        // Before it settles: whoever waits for it may read the counts at once.
        self.core.count_compile(blocking, started.elapsed());
        self.settle_compiled(job.handle, job.desc.label(), compiled, None, None, "");
        true
    }

    /// The `wgpu` pipeline for `job`, with `stages` in [`PipelineDesc::stages`]' order.
    fn create(&self, job: &Job, stages: &[(&wgpu::ShaderModule, &str)]) -> CompiledPipeline {
        let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> =
            job.layouts.iter().map(Some).collect();
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(job.desc.label()),
                bind_group_layouts: &layout_refs,
                immediate_size: job.desc.push_constant_bytes(),
            });
        match &job.desc {
            PipelineDesc::Graphics(desc) => {
                CompiledPipeline::Render(self.create_render(desc, stages, &layout))
            }
            PipelineDesc::Compute(desc) => CompiledPipeline::Compute(
                self.device
                    .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some(&desc.label),
                        layout: Some(&layout),
                        module: stages[0].0,
                        entry_point: Some(stages[0].1),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        cache: self.driver.as_ref(),
                    }),
            ),
        }
    }

    /// A compiled pipeline's result, once its scopes have answered: `Ready`, or `Failed` with
    /// the backend's message.
    fn settle_compiled(
        &self,
        handle: PipelineHandle,
        label: &str,
        compiled: CompiledPipeline,
        oom: Option<wgpu::Error>,
        error: Option<wgpu::Error>,
        detail: &str,
    ) {
        let failure = match (&oom, &error) {
            (Some(oom), _) => {
                self.errors.report(
                    ValidationKind::OutOfMemory,
                    format!("pipeline {label}: {oom}"),
                );
                Some(oom.to_string())
            }
            (None, Some(error)) => {
                self.errors.report(
                    ValidationKind::Backend,
                    format!("pipeline {label}: {error}{detail}"),
                );
                Some(format!("{error}{detail}"))
            }
            (None, None) => None,
        };
        let result = failure.map_or(Ok(compiled), Err);
        self.newest_settled.store(self.now_ms(), Ordering::Relaxed);
        if let Some(key) = self.core.finish(handle, result)
            && let Ok(mut disk) = self.disk.lock()
            && disk.report.is_some()
        {
            disk.dirty |= !disk.known.contains(&key);
            // Dirty already when the file or its blob was dropped: then a known pipeline is news
            // too.
            if disk.dirty {
                self.note_unsaved();
            }
        }
    }

    fn create_render(
        &self,
        desc: &GraphicsPipelineDesc,
        stages: &[(&wgpu::ShaderModule, &str)],
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let attributes: Vec<Vec<wgpu::VertexAttribute>> = desc
            .vertex_buffers
            .iter()
            .map(|buffer| {
                buffer
                    .attributes
                    .iter()
                    .map(|attr| wgpu::VertexAttribute {
                        format: attr.format.to_wgpu(),
                        offset: attr.offset,
                        shader_location: attr.location,
                    })
                    .collect()
            })
            .collect();
        let buffers: Vec<Option<wgpu::VertexBufferLayout>> = desc
            .vertex_buffers
            .iter()
            .zip(&attributes)
            .map(|(buffer, attributes)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: buffer.stride,
                    step_mode: match buffer.step {
                        VertexStepMode::Vertex => wgpu::VertexStepMode::Vertex,
                        VertexStepMode::Instance => wgpu::VertexStepMode::Instance,
                    },
                    attributes,
                })
            })
            .collect();
        let targets: Vec<Option<wgpu::ColorTargetState>> = desc
            .color_targets
            .iter()
            .map(|target| {
                Some(wgpu::ColorTargetState {
                    format: target.format.to_wgpu(),
                    blend: target.blend.map(BlendMode::to_wgpu),
                    write_mask: wgpu::ColorWrites::from_bits_truncate(u32::from(target.write_mask)),
                })
            })
            .collect();
        let raster = desc.raster;
        let primitive = wgpu::PrimitiveState {
            topology: match raster.topology {
                PrimitiveTopology::TriangleList => wgpu::PrimitiveTopology::TriangleList,
                PrimitiveTopology::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
                PrimitiveTopology::LineList => wgpu::PrimitiveTopology::LineList,
                PrimitiveTopology::LineStrip => wgpu::PrimitiveTopology::LineStrip,
                PrimitiveTopology::PointList => wgpu::PrimitiveTopology::PointList,
            },
            strip_index_format: None,
            front_face: match raster.front_face {
                FrontFace::Ccw => wgpu::FrontFace::Ccw,
                FrontFace::Cw => wgpu::FrontFace::Cw,
            },
            cull_mode: match raster.cull {
                CullMode::None => None,
                CullMode::Front => Some(wgpu::Face::Front),
                CullMode::Back => Some(wgpu::Face::Back),
            },
            unclipped_depth: false,
            polygon_mode: match raster.polygon {
                PolygonMode::Fill => wgpu::PolygonMode::Fill,
                PolygonMode::Line => wgpu::PolygonMode::Line,
            },
            conservative: false,
        };
        let depth_stencil = desc.depth.map(|depth| wgpu::DepthStencilState {
            format: depth.format.to_wgpu(),
            depth_write_enabled: Some(depth.write),
            depth_compare: Some(depth.compare.to_wgpu()),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: depth.bias,
                slope_scale: depth.bias_slope_scale,
                clamp: 0.0,
            },
        });
        let fragment = stages.get(1).map(|&(module, entry)| wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        });
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&desc.label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: stages[0].0,
                    entry_point: Some(stages[0].1),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &buffers,
                },
                primitive,
                depth_stencil,
                multisample: wgpu::MultisampleState {
                    count: u32::from(desc.samples.max(1)),
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment,
                multiview_mask: None,
                cache: self.driver.as_ref(),
            })
    }
}

impl Drop for CacheInner {
    fn drop(&mut self) {
        let (dirty, marker) = match self.disk.lock() {
            Ok(mut disk) => (disk.dirty, disk.marker.take()),
            Err(_) => (false, None),
        };
        // A clean close is as good as a presented frame: the driver survived the blob. Unwinding
        // from a panic is not clean, and nor is a lost device (RHI-31), so the marker stays.
        let lost = self.timeline.get().is_some_and(|t| t.is_lost());
        if let Some(marker) = marker.filter(|_| !std::thread::panicking() && !lost) {
            let _ = std::fs::remove_file(marker);
        }
        if !std::thread::panicking()
            && !lost
            && let Some(shaders) = &self.shaders
        {
            shaders.clear_marker();
        }
        // A device lost before it presented a frame has nothing worth keeping, and its adapter may
        // be one the game falls back from: the file stays that of the adapter that works
        // (KERN-58).
        let never_drew = lost && !self.marked.load(Ordering::Relaxed);
        // Nothing can report a failure now; the next run starts from the old file.
        if dirty && !never_drew {
            let _ = self.save();
        }
        if !never_drew && let Some(shaders) = &self.shaders {
            shaders.close();
        }
    }
}

/// The compiler's messages for a failed compile's modules, each as `\n  ┌─ wgsl:LINE:COLUMN`
/// and its text. Since wgpu 31 a module's validation error no longer carries the parse error
/// and its location (they are read through `get_compilation_info`), and the material compiler
/// maps `wgsl:LINE:COLUMN` back to its node or include (RHI-43). Native only: on a page the
/// scopes settle on a later poll, and the message stays the backend's own.
fn compilation_detail(
    sources: &[(ContentHash, Arc<[u8]>)],
    modules: &HashMap<ContentHash, wgpu::ShaderModule>,
) -> String {
    use std::fmt::Write as _;
    let mut detail = String::new();
    for (hash, _) in sources {
        let Some(module) = modules.get(hash) else {
            continue;
        };
        let info = pollster::block_on(module.get_compilation_info());
        for message in info.messages {
            if message.message_type != wgpu::CompilationMessageType::Error {
                continue;
            }
            match message.location {
                Some(at) => {
                    let _ = write!(
                        detail,
                        "\n  ┌─ wgsl:{}:{}\n  {}",
                        at.line_number, at.line_position, message.message
                    );
                }
                None => {
                    let _ = write!(detail, "\n  {}", message.message);
                }
            }
        }
    }
    detail
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::binding::BindGroupLayoutEntry;

    /// VER-42: storage buffers are counted per stage they are visible in, a binding array by
    /// its length, and a layout's signature tells its bindings apart.
    #[test]
    fn storage_buffers_are_counted_per_stage() {
        let entry = |binding, visibility, ty| BindGroupLayoutEntry::new(binding, visibility, ty);
        let scene = BindGroupLayoutDesc::new(
            "scene",
            vec![
                entry(0, ShaderStages::ALL, BindingType::STORAGE_READ),
                entry(1, ShaderStages::ALL, BindingType::STORAGE_READ),
                entry(2, ShaderStages::ALL, BindingType::UniformBuffer),
            ],
        );
        let pass = BindGroupLayoutDesc::new(
            "pass",
            vec![
                entry(0, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
                entry(1, ShaderStages::FRAGMENT, BindingType::STORAGE_READ),
                entry(2, ShaderStages::COMPUTE, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry {
                    count: Some(6),
                    ..entry(3, ShaderStages::COMPUTE, BindingType::STORAGE_READ)
                },
            ],
        );
        let counts = storage_per_stage(&[scene.clone(), pass.clone()]);
        assert_eq!(counts, [2, 3, 9]);
        assert_eq!(
            storage_count_line("geometry.cull", 0xab, counts, "a::b c"),
            "euc_rhi pipeline storage: geometry.cull sig=00000000000000ab vertex=2 fragment=3 \
             compute=9 test=a::b_c"
        );
        let signature = layout_signature(&[scene.clone(), pass.clone()]);
        assert_eq!(signature, layout_signature(&[scene.clone(), pass]));
        assert_ne!(
            signature,
            layout_signature(&[scene]),
            "other layouts, other signature"
        );
    }

    /// `n` compute pipelines that differ in their shader, so each is its own compile.
    fn computes(library: &ShaderLibrary, n: u32) -> Vec<PipelineDesc> {
        (0..n)
            .map(|k| {
                let source = format!(
                    "var<workgroup> scratch: array<u32, 64>;\n\
                     @compute @workgroup_size({}) fn main(@builtin(local_invocation_index) i: u32) {{ scratch[i] = i * {k}u + 1u; }}",
                    1 + k % 64
                );
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: format!("mat15.{k}"),
                    shader: library.stage(&source, "main"),
                    layouts: Vec::new(),
                    push_constant_bytes: 0,
                })
            })
            .collect()
    }

    fn device() -> Option<crate::Device> {
        crate::Device::headless_for_test()
    }

    /// MAT-15: shutting down with compiles queued joins the thread; the compile in flight
    /// finishes and the queued ones stay `Pending`.
    #[test]
    fn shutdown_joins_the_compile_thread_and_leaves_the_queue_pending() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let handles: Vec<PipelineHandle> = computes(&library, 128)
            .iter()
            .map(|d| cache.get_or_create(d, &library))
            .collect();
        let flags = cache.worker_flags().expect("the compile thread started");
        // Wait for a compile to be in flight, so the shutdown has one to finish.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !flags.busy.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::yield_now();
        }
        cache.shutdown_worker();
        assert!(
            flags.exited.load(Ordering::SeqCst),
            "joined before shutdown returned"
        );
        assert!(
            !flags.busy.load(Ordering::SeqCst),
            "nothing compiling after the join"
        );
        let statuses: Vec<PipelineStatus> = handles.iter().map(|h| cache.status(*h)).collect();
        let pending = statuses
            .iter()
            .filter(|s| **s == PipelineStatus::Pending)
            .count();
        assert!(
            statuses.contains(&PipelineStatus::Ready),
            "the compile in flight finished"
        );
        assert!(pending > 0, "queued compiles stay pending: {statuses:?}");
        // After shutdown a new pipeline compiles in the caller.
        let late = cache.get_or_create(&computes(&library, 129)[128], &library);
        assert_eq!(cache.status(late), PipelineStatus::Ready);
        assert!(cache.worker_flags().is_none(), "no thread started again");
    }

    /// RHI-52: a batch's blocking requests come back at once and compile on its threads, none in
    /// the caller, and are ready once it finishes. One asked for twice is compiled once.
    #[test]
    fn a_batch_compiles_on_its_own_threads() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let descs = computes(&library, 24);
        let (handles, batch) = cache.batch_on(3, || {
            descs
                .iter()
                .chain(&descs[..2])
                .map(|d| cache.get_or_create_blocking(d, &library))
                .collect::<Vec<_>>()
        });
        assert_eq!(batch.progress().1, 26);
        batch.finish().unwrap();
        assert!(handles
            .iter()
            .all(|h| cache.status(*h) == PipelineStatus::Ready));
        let stats = cache.stats();
        assert_eq!(
            (stats.blocking_compiles, stats.background_compiles),
            (0, 24)
        );
        // Outside the batch a request compiles in the caller again.
        let after = cache.get_or_create_blocking(&computes(&library, 25)[24], &library);
        assert_eq!(cache.status(after), PipelineStatus::Ready);
        assert_eq!(cache.stats().blocking_compiles, 1);
    }

    /// RHI-52: a batch names the pipeline that failed, and one its builder gave back again does
    /// not count.
    #[test]
    fn a_batch_reports_the_pipeline_that_failed() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let broken = |label: &str| {
            PipelineDesc::Compute(ComputePipelineDesc {
                label: label.into(),
                shader: library.stage(
                    &format!("@compute @workgroup_size(1) fn main() {{ let {label} = nothing; }}"),
                    "main",
                ),
                layouts: Vec::new(),
                push_constant_bytes: 0,
            })
        };
        let ((), given_back) = cache.batch_on(1, || {
            let handle = cache.get_or_create_blocking(&broken("given_back"), &library);
            cache.release(handle);
        });
        assert_eq!(given_back.finish(), Ok(()));
        let ((), batch) = cache.batch_on(2, || {
            cache.get_or_create_blocking(&computes(&library, 1)[0], &library);
            cache.get_or_create_blocking(&broken("wrong"), &library);
        });
        let error = batch.finish().unwrap_err();
        assert!(error.starts_with("wrong: "), "{error}");
        assert!(!device.take_validation_errors().is_empty());
    }

    /// RHI-52: a builder that binds a pipeline of its own batch gets it compiled, and a dropped
    /// batch leaves what it had not started `Pending`.
    #[test]
    fn a_batch_waits_for_a_bound_pipeline_and_stops_when_dropped() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let descs = computes(&library, 200);
        let (bound, batch) = cache.batch_on(1, || {
            let handles: Vec<_> = descs[..4]
                .iter()
                .map(|d| cache.get_or_create_blocking(d, &library))
                .collect();
            let bound = cache
                .compiled(handles[3], &mut PipelineUses::default())
                .is_ok();
            for d in &descs[4..] {
                cache.get_or_create_blocking(d, &library);
            }
            bound
        });
        assert!(bound);
        drop(batch);
        let stats = cache.stats();
        assert!(stats.pending > 0 && stats.ready >= 4, "{stats:?}");
    }

    /// MAT-15: dropping the last device with compiles queued joins the thread before the drop
    /// returns.
    #[test]
    fn dropping_the_device_joins_the_compile_thread() {
        let Some(device) = device() else {
            return;
        };
        let library = ShaderLibrary::new();
        for d in computes(&library, 32) {
            device.pipeline_cache().get_or_create(&d, &library);
        }
        let flags = device.pipeline_cache().worker_flags().unwrap();
        drop(device);
        assert!(flags.exited.load(Ordering::SeqCst));
    }

    /// MAT-15: a cache handle held on another thread keeps the compile thread; the device's drop
    /// does not wait on it, and the handle's drop joins it there.
    #[test]
    fn a_handle_on_another_thread_keeps_the_worker_without_deadlock() {
        let Some(device) = device() else {
            return;
        };
        let library = ShaderLibrary::new();
        for d in computes(&library, 16) {
            device.pipeline_cache().get_or_create(&d, &library);
        }
        let flags = device.pipeline_cache().worker_flags().unwrap();
        let held = device.pipeline_cache().clone();
        let (release, wait) = mpsc::channel::<()>();
        let (dropped, done) = mpsc::channel::<bool>();
        let other = std::thread::spawn(move || {
            let _ = wait.recv();
            let exited = Arc::clone(&held.worker_flags().unwrap());
            drop(held);
            let _ = dropped.send(exited.exited.load(Ordering::SeqCst));
        });
        drop(device);
        assert!(
            !flags.stop.load(Ordering::SeqCst),
            "the device's drop does not stop a worker another handle holds"
        );
        release.send(()).unwrap();
        assert!(
            done.recv_timeout(Duration::from_secs(60)).unwrap(),
            "the last handle's drop joined the thread"
        );
        other.join().unwrap();
    }

    /// RHI-25: a released pipeline is freed only once no unsubmitted list notes it and the
    /// last submit that bound it has completed, whatever the serials say about other work.
    #[test]
    fn released_pipelines_wait_for_their_last_submit() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let desc = &computes(&library, 1)[0];
        let handle = cache.get_or_create_blocking(desc, &library);
        assert_eq!(cache.status(handle), PipelineStatus::Ready);
        let entries = cache.stats().entries;
        let mut first = PipelineUses::default();
        let mut second = PipelineUses::default();
        first.begin(&cache);
        second.begin(&cache);
        assert!(cache.compiled(handle, &mut first).is_ok());
        assert!(cache.compiled(handle, &mut first).is_ok());
        assert_eq!(first.handles.len(), 1, "one note per list");
        assert!(cache.compiled(handle, &mut second).is_ok());
        assert!(!cache.released(handle));
        cache.release(handle);
        // REND-47: released reads `Failed` but says it was released, not that it failed.
        assert!(cache.released(handle));
        assert_eq!(cache.status(handle), PipelineStatus::Failed);
        assert_eq!(
            cache.compiled(handle, &mut first).err(),
            Some(Unbound::Released)
        );
        // Two lists hold it, unsubmitted: nothing completes far enough to free it.
        assert_eq!(cache.collect(u64::MAX), 0);
        first.settle(ListEnd::Submitted(1_000));
        assert_eq!(cache.collect(u64::MAX), 0, "the second list still notes it");
        second.settle(ListEnd::Submitted(1_001));
        assert_eq!(cache.collect(999), 0);
        assert_eq!(cache.collect(1_000), 0);
        assert_eq!(cache.stats().entries, entries);
        assert_eq!(cache.collect(1_001), 1);
        assert_eq!(cache.stats().entries, entries - 1);
        assert_eq!(cache.stats().freed, 1);
        // Freed: the key is gone from the cache, and asking again compiles anew in a reused
        // slot under a new generation.
        let again = cache.get_or_create_blocking(desc, &library);
        assert_eq!(again.index(), handle.index());
        assert_ne!(again.generation(), handle.generation());
        assert_eq!(cache.status(again), PipelineStatus::Ready);
        assert_eq!(cache.status(handle), PipelineStatus::Failed);
        assert!(cache.released(handle), "a freed handle stays released");
        assert!(!cache.released(again));
    }

    /// A list dropped before submit gives its notes back without a serial.
    #[test]
    fn dropped_uses_free_without_a_serial() {
        let Some(device) = device() else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let handle = cache.get_or_create_blocking(&computes(&library, 2)[1], &library);
        let mut uses = PipelineUses::default();
        uses.begin(&cache);
        assert!(cache.compiled(handle, &mut uses).is_ok());
        cache.release(handle);
        assert_eq!(cache.collect(0), 0);
        drop(uses);
        assert_eq!(cache.collect(0), 1);
    }

    #[test]
    fn keys_ignore_labels_and_follow_state() {
        let library = ShaderLibrary::new();
        let stage = library.stage("@compute @workgroup_size(1) fn main() {}", "main");
        let a = PipelineDesc::Compute(ComputePipelineDesc {
            label: "a".into(),
            shader: stage.clone(),
            layouts: Vec::new(),
            push_constant_bytes: 0,
        });
        let mut b = a.clone();
        if let PipelineDesc::Compute(desc) = &mut b {
            desc.label = "b".into();
        }
        assert_eq!(a.key(), b.key());
        if let PipelineDesc::Compute(desc) = &mut b {
            desc.push_constant_bytes = 16;
        }
        assert_ne!(a.key(), b.key());
        assert_eq!(ContentHash::of(b"abc"), ContentHash::of(b"abc"));
        assert_eq!(library.len(), 1);
        library.add_wgsl("@compute @workgroup_size(1) fn main() {}");
        assert_eq!(library.len(), 1);
    }

    /// A fixed graphics pipeline whose only colour target blends with `blend`.
    fn blend_desc(blend: BlendMode) -> PipelineDesc {
        let library = ShaderLibrary::new();
        let source = "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n\
                      @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let mut desc = GraphicsPipelineDesc::new("blend", library.stage(source, "vs"));
        desc.fragment = Some(library.stage(source, "fs"));
        desc.color_targets = vec![ColorTarget::blended(Format::Rgba8Unorm, blend)];
        PipelineDesc::Graphics(desc)
    }

    #[test]
    fn existing_blend_modes_keep_their_pipeline_keys() {
        for (blend, key) in [
            (BlendMode::Alpha, 0xa55be7dc03d949a4u64),
            (BlendMode::Premultiplied, 0xa279d2817df790f1),
            (BlendMode::Additive, 0x5fd2533dc66c8532),
        ] {
            assert_eq!(blend_desc(blend).key(), PipelineKey(key), "{blend:?}");
        }
        // The new presets get keys of their own.
        let keys: std::collections::HashSet<_> = [
            BlendMode::Alpha,
            BlendMode::Premultiplied,
            BlendMode::Additive,
            BlendMode::Multiply,
            BlendMode::Max,
        ]
        .into_iter()
        .map(|b| blend_desc(b).key())
        .collect();
        assert_eq!(keys.len(), 5);
    }

    #[test]
    fn blend_presets_match_their_wgpu_states() {
        use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as Op};
        let component = |src, dst, operation| BlendComponent {
            src_factor: src,
            dst_factor: dst,
            operation,
        };
        assert_eq!(BlendMode::Alpha.to_wgpu(), wgpu::BlendState::ALPHA_BLENDING);
        assert_eq!(
            BlendMode::Premultiplied.to_wgpu(),
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
        );
        let add = component(F::One, F::One, Op::Add);
        assert_eq!(BlendMode::Additive.to_wgpu().color, add);
        assert_eq!(BlendMode::Additive.to_wgpu().alpha, add);
        let multiply = BlendMode::Multiply.to_wgpu();
        assert_eq!(multiply.color, component(F::Dst, F::Zero, Op::Add));
        assert_eq!(multiply.alpha, component(F::Zero, F::One, Op::Add));
        let max = component(F::One, F::One, Op::Max);
        assert_eq!(BlendMode::Max.to_wgpu().color, max);
        assert_eq!(BlendMode::Max.to_wgpu().alpha, max);
    }

    #[test]
    fn driver_change_invalidates() {
        let dir = std::env::temp_dir().join(format!("euc_rhi_driver_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("pipelines.mpso");
        let desc = crate::DeviceDesc {
            pso_cache: Some(path.clone()),
            ..crate::DeviceDesc::for_test()
        };
        // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
        let open = || crate::Device::for_test(crate::Device::headless_with(&desc));
        let library = ShaderLibrary::new();
        let descs: Vec<PipelineDesc> = (1..=2)
            .map(|n| {
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: format!("driver {n}"),
                    shader: library.stage(
                        &format!("@compute @workgroup_size({n}, 2) fn main() {{}}"),
                        "main",
                    ),
                    layouts: Vec::new(),
                    push_constant_bytes: 0,
                })
            })
            .collect();
        let fingerprint = {
            let Some(first) = open() else { return };
            assert_eq!(first.pipeline_cache().prewarm(&descs, &library), 2);
            first
                .pipeline_cache()
                .inner
                .disk
                .lock()
                .unwrap()
                .fingerprint
        };
        // Rewrite the file as if an older driver had written it, blob and all.
        let bytes = std::fs::read(&path).unwrap();
        let loaded = pso_disk::decode(&bytes, fingerprint).unwrap();
        let old = Fingerprint {
            driver: fingerprint.driver ^ 1,
            ..fingerprint
        };
        std::fs::write(
            &path,
            pso_disk::encode(old, &loaded.keys, b"an old driver's blob"),
        )
        .unwrap();
        let device = open().unwrap();
        let cache = device.pipeline_cache();
        let report = cache.disk_report().unwrap();
        assert_eq!(report.dropped, Some(crate::PsoCacheDrop::DriverChanged));
        assert_eq!((report.loaded_keys, report.blob_bytes), (2, 0));
        // The keys still count, so prewarm rebuilds the blob for the new driver.
        assert_eq!(cache.prewarm(&descs, &library), 2);
        assert_eq!((cache.stats().disk_hits, cache.stats().disk_misses), (2, 0));
        drop(device);
        let bytes = std::fs::read(&path).unwrap();
        assert!(pso_disk::decode(&bytes, fingerprint)
            .unwrap()
            .dropped
            .is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
