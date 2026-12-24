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
use std::sync::{mpsc, Arc, Condvar, Mutex, Weak};
use std::time::Duration;
use web_time::Instant;

use crate::binding::{BindGroupLayout, BindGroupLayoutDesc, BindingType};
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

    fn stages(&self) -> Vec<&ShaderStageRef> {
        match self {
            PipelineDesc::Graphics(desc) => std::iter::once(&desc.vertex)
                .chain(desc.fragment.as_ref())
                .collect(),
            PipelineDesc::Compute(desc) => vec![&desc.shader],
        }
    }

    fn layouts(&self) -> &[BindGroupLayout] {
        match self {
            PipelineDesc::Graphics(desc) => &desc.layouts,
            PipelineDesc::Compute(desc) => &desc.layouts,
        }
    }

    fn push_constant_bytes(&self) -> u32 {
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
    fn new(index: u32, generation: u32) -> Self {
        Self((u64::from(generation) << 32) | u64::from(index))
    }

    fn index(self) -> usize {
        (self.0 & 0xffff_ffff) as usize
    }

    fn generation(self) -> u32 {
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

/// Why a pipeline cannot be bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unbound {
    Pending,
    Failed,
    /// Its last hold was released, or the handle is stale.
    Released,
}

#[derive(Clone)]
pub(crate) enum CompiledPipeline {
    Render(wgpu::RenderPipeline),
    Compute(wgpu::ComputePipeline),
}

struct Entry {
    key: PipelineKey,
    label: String,
    status: PipelineStatus,
    error: Option<String>,
    compiled: Option<CompiledPipeline>,
    push_constant_bytes: u32,
    /// Bumped each time the slot is reused.
    generation: u32,
    /// The slot holds no pipeline and is on the free list.
    vacant: bool,
    /// `get_or_create*` calls not yet matched by a `release` (RHI-25).
    holds: u32,
    /// Command lists that bound it and are not yet submitted or dropped.
    recorded: u32,
    /// The last list that noted a bind, so a list notes each pipeline about once.
    last_list: u64,
    /// The newest submit serial whose lists bound it.
    last_serial: u64,
    /// On the cache's released list.
    listed: bool,
    /// The shader modules it counts a reference on.
    shaders: Vec<ContentHash>,
}

/// The live entry a handle names, if its slot was not freed or reused since.
fn live(entries: &[Entry], handle: PipelineHandle) -> Option<&Entry> {
    entries
        .get(handle.index())
        .filter(|e| !e.vacant && e.generation == handle.generation())
}

fn live_mut(entries: &mut [Entry], handle: PipelineHandle) -> Option<&mut Entry> {
    entries
        .get_mut(handle.index())
        .filter(|e| !e.vacant && e.generation == handle.generation())
}

/// Identifies command lists for [`PipelineUses`]; 0 is none.
static NEXT_LIST: AtomicU64 = AtomicU64::new(1);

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
        self.list = NEXT_LIST.fetch_add(1, Ordering::Relaxed);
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

struct Job {
    handle: PipelineHandle,
    desc: PipelineDesc,
    sources: Vec<(ContentHash, Arc<[u8]>)>,
    layouts: Vec<wgpu::BindGroupLayout>,
}

pub(crate) struct CacheInner {
    device: wgpu::Device,
    features: wgpu::Features,
    /// Logs each new pipeline over WebGPU's storage buffers per stage (VER-42).
    storage_audit: AtomicBool,
    layouts: Arc<LayoutStore>,
    errors: Arc<ErrorLog>,
    entries: Mutex<Vec<Entry>>,
    /// Freed slots, reused before the list grows.
    vacant: Mutex<Vec<u32>>,
    by_key: Mutex<HashMap<PipelineKey, PipelineHandle>>,
    /// Shader modules by bytecode, each with the number of live pipelines that use it. The
    /// module is made by the first compile that needs it.
    modules: Mutex<HashMap<ContentHash, (Option<wgpu::ShaderModule>, u32)>>,
    /// Pipelines whose last hold was released, until they are freed (RHI-25).
    released: Mutex<Vec<PipelineHandle>>,
    freed: AtomicU64,
    changed: Condvar,
    /// `wgpu`'s driver-level cache, when the backend has one and a cache path is set.
    driver: Option<wgpu::PipelineCache>,
    disk: Mutex<Disk>,
    hits: AtomicU64,
    misses: AtomicU64,
    blocking: AtomicU64,
    background: AtomicU64,
    compile_micros: AtomicU64,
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

/// Creates and keeps render and compute pipelines, keyed by [`PipelineKey`].
///
/// Background compiles run on one `euc_rhi.pso` thread. The cache's handles own it (MAT-15):
/// when the last handle drops (the device's own goes with the last `Device` clone), the thread
/// finishes the compile in flight, if any, and is joined before the drop returns. Pipelines still
/// queued then stay `Pending`. A process must drop its devices before `main` returns: a leaked
/// device keeps its compile thread running through the process's exit.
#[derive(Clone)]
pub struct PipelineCache {
    worker: Arc<WorkerSlot>,
    inner: Arc<CacheInner>,
}

/// The background compile thread, held by the cache's handles and never by the thread, which
/// keeps only a `Weak<CacheInner>` (MAT-15).
#[derive(Default)]
struct WorkerSlot {
    thread: Mutex<Option<WorkerThread>>,
    /// Set by [`WorkerSlot::shutdown`]: no thread is started again, and new pipelines compile in
    /// the caller.
    closed: AtomicBool,
}

struct WorkerThread {
    sender: mpsc::Sender<Box<Job>>,
    handle: std::thread::JoinHandle<()>,
    flags: Arc<WorkerFlags>,
}

/// What the compile thread and its owners share.
#[derive(Default)]
struct WorkerFlags {
    /// Asks the thread to stop after the compile in flight.
    stop: AtomicBool,
    /// A compile is running.
    busy: AtomicBool,
    /// The thread has left its loop.
    exited: AtomicBool,
}

impl WorkerSlot {
    /// Stops and joins the compile thread: it finishes the compile in flight and leaves the
    /// queued ones `Pending`. No lock is held across the join, since a compile takes the
    /// cache's locks. Called again, it does nothing.
    fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let taken = match self.thread.lock() {
            Ok(mut thread) => thread.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        let Some(WorkerThread {
            sender,
            handle,
            flags,
        }) = taken
        else {
            return;
        };
        flags.stop.store(true, Ordering::SeqCst);
        drop(sender);
        // The thread holds no handle, so the last one never drops on it.
        debug_assert_ne!(handle.thread().id(), std::thread::current().id());
        if handle.thread().id() == std::thread::current().id() {
            return;
        }
        if flags.busy.load(Ordering::SeqCst) {
            tracing::debug!(
                target: "euc.rhi",
                "pipeline cache shutting down: waiting for the compile in flight"
            );
        }
        let _ = handle.join();
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.shutdown();
    }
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
        Self {
            worker: Arc::new(WorkerSlot::default()),
            inner: Arc::new(CacheInner {
                device,
                features,
                storage_audit: AtomicBool::new(false),
                layouts,
                errors,
                entries: Mutex::new(Vec::new()),
                vacant: Mutex::new(Vec::new()),
                by_key: Mutex::new(HashMap::new()),
                modules: Mutex::new(HashMap::new()),
                released: Mutex::new(Vec::new()),
                freed: AtomicU64::new(0),
                changed: Condvar::new(),
                driver,
                disk: Mutex::new(Disk {
                    fingerprint,
                    report,
                    known,
                    dirty,
                    marker,
                }),
                hits: AtomicU64::new(0),
                misses: AtomicU64::new(0),
                blocking: AtomicU64::new(0),
                background: AtomicU64::new(0),
                compile_micros: AtomicU64::new(0),
                disk_hits: AtomicU64::new(0),
                disk_misses: AtomicU64::new(0),
                marked: AtomicBool::new(false),
                first_frame: AtomicU64::new(u64::MAX),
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
            && let Err(job) = self.send(Box::new(job))
        {
            // No worker thread: compile here rather than leave the pipeline pending.
            self.inner.compile(*job, false);
        }
        handle
    }

    /// Like [`Self::get_or_create`] but compiles in the caller and waits for a pipeline another
    /// thread is compiling. The result is `Ready` or `Failed`, except on a page, where it may
    /// be `Pending` until a later [`crate::Device::poll`] reads its error scopes (RHI-34). A
    /// `Pending` pipeline binds as a skipped draw, so a caller that must draw on a page treats
    /// only `Failed` as an error; the 2D path's callers do.
    pub fn get_or_create_blocking(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (handle, job) = self.lookup_or_insert(desc, bytecode);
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
        let listed = {
            let Ok(mut entries) = self.inner.entries.lock() else {
                return;
            };
            match live_mut(&mut entries, handle).filter(|e| e.holds > 0) {
                Some(entry) => {
                    entry.holds -= 1;
                    let list = entry.holds == 0 && !entry.listed;
                    if list {
                        entry.listed = true;
                    }
                    Some(list)
                }
                None => None,
            }
        };
        match listed {
            Some(true) => {
                if let Ok(mut released) = self.inner.released.lock() {
                    released.push(handle);
                }
            }
            Some(false) => {}
            None => self.inner.errors.report(
                ValidationKind::InvalidHandle,
                format!("release on stale pipeline handle {handle:?}"),
            ),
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
        let deadline = Instant::now() + timeout;
        let Ok(mut entries) = self.inner.entries.lock() else {
            return PipelineStatus::Failed;
        };
        loop {
            let status = live(&entries, handle)
                .filter(|entry| entry.holds > 0)
                .map_or(PipelineStatus::Failed, |entry| entry.status);
            if status != PipelineStatus::Pending {
                return status;
            }
            let now = Instant::now();
            if now >= deadline {
                return status;
            }
            match self.inner.changed.wait_timeout(entries, deadline - now) {
                Ok((guard, _)) => entries = guard,
                Err(_) => return PipelineStatus::Failed,
            }
        }
    }

    /// A released or stale handle is `Failed`.
    pub fn status(&self, handle: PipelineHandle) -> PipelineStatus {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| {
                live(&entries, handle)
                    .filter(|e| e.holds > 0)
                    .map(|e| e.status)
            })
            .unwrap_or(PipelineStatus::Failed)
    }

    /// Whether `handle`'s last hold was given back ([`Self::release`]): its status then reads
    /// `Failed` though nothing failed. The renderer forgets such a handle rather than report it
    /// (REND-47).
    pub fn released(&self, handle: PipelineHandle) -> bool {
        self.inner
            .entries
            .lock()
            .ok()
            .is_some_and(|entries| live(&entries, handle).is_none_or(|e| e.holds == 0))
    }

    /// The backend's message for a failed pipeline; for a released one, that it was released.
    pub fn error(&self, handle: PipelineHandle) -> Option<String> {
        let entries = self.inner.entries.lock().ok()?;
        match live(&entries, handle) {
            Some(e) if e.holds == 0 => Some("pipeline released".into()),
            Some(e) => e.error.clone(),
            None => Some("pipeline released".into()),
        }
    }

    /// The key, until the pipeline is freed.
    pub fn key(&self, handle: PipelineHandle) -> Option<PipelineKey> {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| live(&entries, handle).map(|e| e.key))
    }

    /// The label, until the pipeline is freed (a device-lost report names in-flight passes'
    /// pipelines with it).
    pub fn label(&self, handle: PipelineHandle) -> Option<String> {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| live(&entries, handle).map(|e| e.label.clone()))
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
        let mut stats = PipelineCacheStats {
            hits: self.inner.hits.load(Ordering::Relaxed),
            misses: self.inner.misses.load(Ordering::Relaxed),
            blocking_compiles: self.inner.blocking.load(Ordering::Relaxed),
            background_compiles: self.inner.background.load(Ordering::Relaxed),
            compile_micros: self.inner.compile_micros.load(Ordering::Relaxed),
            disk_hits: self.inner.disk_hits.load(Ordering::Relaxed),
            disk_misses: self.inner.disk_misses.load(Ordering::Relaxed),
            freed: self.inner.freed.load(Ordering::Relaxed),
            ..PipelineCacheStats::default()
        };
        if let Ok(modules) = self.inner.modules.lock() {
            stats.shader_modules = modules.values().filter(|(m, _)| m.is_some()).count() as u32;
        }
        if let Ok(entries) = self.inner.entries.lock() {
            for entry in entries.iter().filter(|e| !e.vacant) {
                stats.entries += 1;
                if entry.holds == 0 {
                    stats.released += 1;
                }
                match entry.status {
                    PipelineStatus::Pending => stats.pending += 1,
                    PipelineStatus::Ready => stats.ready += 1,
                    PipelineStatus::Failed => stats.failed += 1,
                }
            }
        }
        stats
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
    /// itself when the device is dropped, if anything new compiled.
    pub fn save_to_disk(&self) -> Result<usize, String> {
        self.inner.save()
    }

    /// The pipeline to bind, noted in `uses` so it is not freed before the list's submit
    /// completes. A released or stale handle is `Unbound::Released`.
    pub(crate) fn compiled(
        &self,
        handle: PipelineHandle,
        uses: &mut PipelineUses,
    ) -> Result<(CompiledPipeline, u32), Unbound> {
        let mut entries = self.inner.entries.lock().map_err(|_| Unbound::Failed)?;
        let entry = live_mut(&mut entries, handle)
            .filter(|e| e.holds > 0)
            .ok_or(Unbound::Released)?;
        match (&entry.compiled, entry.status) {
            (Some(compiled), PipelineStatus::Ready) => {
                if entry.last_list != uses.list || uses.list == 0 {
                    entry.last_list = uses.list;
                    entry.recorded += 1;
                    uses.handles.push(handle);
                }
                Ok((compiled.clone(), entry.push_constant_bytes))
            }
            (_, PipelineStatus::Pending) => Err(Unbound::Pending),
            _ => Err(Unbound::Failed),
        }
    }

    fn lookup_or_insert(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> (PipelineHandle, Option<Job>) {
        const NONE: PipelineHandle = PipelineHandle(u64::MAX);
        let key = desc.key();
        let Ok(mut by_key) = self.inner.by_key.lock() else {
            return (NONE, None);
        };
        if let Some(handle) = by_key.get(&key).copied() {
            self.inner.hits.fetch_add(1, Ordering::Relaxed);
            // `by_key` names only live entries: `collect` removes a key under this lock.
            if let Ok(mut entries) = self.inner.entries.lock()
                && let Some(entry) = live_mut(&mut entries, handle)
            {
                entry.holds = entry.holds.saturating_add(1);
            }
            return (handle, None);
        }
        self.inner.misses.fetch_add(1, Ordering::Relaxed);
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
        let shaders: Vec<ContentHash> = desc.stages().iter().map(|s| s.bytecode).collect();
        if let Ok(mut modules) = self.inner.modules.lock() {
            for hash in &shaders {
                modules.entry(*hash).or_insert((None, 0)).1 += 1;
            }
        }
        let Ok(mut entries) = self.inner.entries.lock() else {
            return (NONE, None);
        };
        let reused = self.inner.vacant.lock().ok().and_then(|mut v| v.pop());
        let (index, generation) = match reused {
            Some(index) => (index, entries[index as usize].generation.wrapping_add(1)),
            None => (entries.len() as u32, 0),
        };
        let handle = PipelineHandle::new(index, generation);
        let mut entry = Entry {
            key,
            label: desc.label().to_string(),
            status: PipelineStatus::Pending,
            error: None,
            compiled: None,
            push_constant_bytes: desc.push_constant_bytes(),
            generation,
            vacant: false,
            holds: 1,
            recorded: 0,
            last_list: 0,
            last_serial: 0,
            listed: false,
            shaders,
        };
        let job = match self.gather(handle, desc, bytecode) {
            Ok(job) => Some(job),
            Err(message) => {
                entry.status = PipelineStatus::Failed;
                entry.error = Some(message.clone());
                self.inner.errors.report(
                    ValidationKind::Backend,
                    format!("pipeline {}: {message}", desc.label()),
                );
                None
            }
        };
        match reused {
            Some(index) => entries[index as usize] = entry,
            None => entries.push(entry),
        }
        by_key.insert(key, handle);
        (handle, job)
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
        if self.inner.storage_audit.load(Ordering::Relaxed) {
            let descs: Vec<BindGroupLayoutDesc> = desc
                .layouts()
                .iter()
                .filter_map(|layout| self.inner.layouts.desc(*layout))
                .collect();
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
        })
    }

    fn send(&self, job: Box<Job>) -> Result<(), Box<Job>> {
        if self.worker.closed.load(Ordering::SeqCst) {
            return Err(job);
        }
        let Ok(mut thread) = self.worker.thread.lock() else {
            return Err(job);
        };
        if thread.is_none() {
            let (sender, receiver) = mpsc::channel::<Box<Job>>();
            let weak: Weak<CacheInner> = Arc::downgrade(&self.inner);
            let flags = Arc::new(WorkerFlags::default());
            let seen = Arc::clone(&flags);
            let spawned = std::thread::Builder::new()
                .name("euc_rhi.pso".into())
                .spawn(move || {
                    // PLAT-20: an overflow on this thread is reported too.
                    let _ = euc_platform::guard_current_thread();
                    while let Ok(job) = receiver.recv() {
                        if seen.stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Some(inner) = weak.upgrade() else {
                            break;
                        };
                        seen.busy.store(true, Ordering::SeqCst);
                        inner.compile(*job, false);
                        seen.busy.store(false, Ordering::SeqCst);
                    }
                    seen.exited.store(true, Ordering::SeqCst);
                });
            let Ok(handle) = spawned else {
                return Err(job);
            };
            *thread = Some(WorkerThread {
                sender,
                handle,
                flags,
            });
        }
        match thread.as_ref() {
            Some(worker) => worker.sender.send(job).map_err(|err| err.0),
            None => Err(job),
        }
    }

    /// Stops and joins the compile thread now, as dropping the last handle does.
    #[cfg(test)]
    fn shutdown_worker(&self) {
        self.worker.shutdown();
    }

    /// The compile thread's flags, while it runs.
    #[cfg(test)]
    fn worker_flags(&self) -> Option<Arc<WorkerFlags>> {
        let thread = self.worker.thread.lock().ok()?;
        thread.as_ref().map(|t| Arc::clone(&t.flags))
    }
}

impl CacheInner {
    fn save(&self) -> Result<usize, String> {
        let mut disk = self
            .disk
            .lock()
            .map_err(|_| "pipeline cache lock poisoned")?;
        let path = disk
            .report
            .as_ref()
            .map(|report| report.path.clone())
            .ok_or("the device has no pipeline cache path")?;
        let mut keys = disk.known.clone();
        if let Ok(entries) = self.entries.lock() {
            keys.extend(
                entries
                    .iter()
                    .filter(|entry| !entry.vacant && entry.status == PipelineStatus::Ready)
                    .map(|entry| entry.key),
            );
        }
        let keys: Vec<PipelineKey> = keys.into_iter().collect();
        let blob = self
            .driver
            .as_ref()
            .and_then(wgpu::PipelineCache::get_data)
            .unwrap_or_default();
        let bytes = pso_disk::encode(disk.fingerprint, &keys, &blob);
        pso_disk::store(&path, &bytes)?;
        disk.known.extend(keys);
        disk.dirty = false;
        Ok(bytes.len())
    }

    /// The shader module for `hash`, made on first use. It is kept while a live pipeline
    /// counts a reference on it; a module whose pipelines were all freed is not kept.
    fn module(&self, hash: ContentHash, source: &[u8]) -> wgpu::ShaderModule {
        if let Ok(modules) = self.modules.lock()
            && let Some((Some(module), _)) = modules.get(&hash)
        {
            return module.clone();
        }
        let text = String::from_utf8_lossy(source);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(&format!("shader {:016x}", hash.0)),
                source: wgpu::ShaderSource::Wgsl(text),
            });
        if let Ok(mut modules) = self.modules.lock()
            && let Some((slot, _)) = modules.get_mut(&hash)
        {
            *slot = Some(module.clone());
        }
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
        let mut entries = match self.entries.lock() {
            Ok(entries) => entries,
            Err(poisoned) => poisoned.into_inner(),
        };
        for handle in handles {
            // A noted entry cannot be freed while `recorded` counts the note, so it is live.
            if let Some(entry) = live_mut(&mut entries, *handle) {
                entry.recorded = entry.recorded.saturating_sub(1);
                if let Some(serial) = serial {
                    entry.last_serial = entry.last_serial.max(serial);
                }
            }
        }
    }

    /// Frees released pipelines with no unsubmitted list noting them and whose last submit
    /// has completed. A pipeline taken back by `get_or_create` since leaves the list.
    fn collect(&self, completed: u64) -> usize {
        let Ok(mut released) = self.released.lock() else {
            return 0;
        };
        if released.is_empty() {
            return 0;
        }
        let Ok(mut by_key) = self.by_key.lock() else {
            return 0;
        };
        let Ok(mut entries) = self.entries.lock() else {
            return 0;
        };
        let mut freed = 0;
        let mut ready_keys = Vec::new();
        let mut shaders = Vec::new();
        let mut vacated = Vec::new();
        released.retain(|handle| {
            let Some(entry) = live_mut(&mut entries, *handle) else {
                return false;
            };
            if entry.holds > 0 {
                entry.listed = false;
                return false;
            }
            if entry.recorded > 0 || entry.last_serial > completed {
                return true;
            }
            if by_key.get(&entry.key) == Some(handle) {
                by_key.remove(&entry.key);
            }
            if entry.status == PipelineStatus::Ready {
                ready_keys.push(entry.key);
            }
            shaders.append(&mut entry.shaders);
            entry.vacant = true;
            entry.listed = false;
            entry.compiled = None;
            entry.error = None;
            entry.label = String::new();
            vacated.push(handle.index() as u32);
            freed += 1;
            false
        });
        drop(entries);
        drop(by_key);
        drop(released);
        if let Ok(mut vacant) = self.vacant.lock() {
            vacant.extend(vacated);
        }
        if let Ok(mut modules) = self.modules.lock() {
            for hash in shaders {
                if let Some((_, refs)) = modules.get_mut(&hash) {
                    *refs = refs.saturating_sub(1);
                    if *refs == 0 {
                        modules.remove(&hash);
                    }
                }
            }
        }
        // The key index is unaffected by a release: a pipeline that compiled here stays known.
        if !ready_keys.is_empty()
            && let Ok(mut disk) = self.disk.lock()
            && disk.report.is_some()
        {
            disk.known.extend(ready_keys);
        }
        self.freed.fetch_add(freed as u64, Ordering::Relaxed);
        freed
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

    fn compile(&self, job: Job, blocking: bool) {
        let started = Instant::now();
        // On a page the scopes are popped now and read on a later poll (RHI-34); the
        // out-of-memory scope keeps a page's OOM apart from its validation errors.
        let page = self.page().is_some_and(|page| page.on_page());
        let oom_scope = page.then(|| self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory));
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let modules: HashMap<ContentHash, wgpu::ShaderModule> = job
            .sources
            .iter()
            .map(|(hash, bytes)| (*hash, self.module(*hash, bytes)))
            .collect();
        let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> =
            job.layouts.iter().map(Some).collect();
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(job.desc.label()),
                bind_group_layouts: &layout_refs,
                immediate_size: job.desc.push_constant_bytes(),
            });
        let compiled = match &job.desc {
            PipelineDesc::Graphics(desc) => {
                CompiledPipeline::Render(self.create_render(desc, &modules, &layout))
            }
            PipelineDesc::Compute(desc) => {
                let module = &modules[&desc.shader.bytecode];
                CompiledPipeline::Compute(self.device.create_compute_pipeline(
                    &wgpu::ComputePipelineDescriptor {
                        label: Some(&desc.label),
                        layout: Some(&layout),
                        module,
                        entry_point: Some(&desc.shader.entry),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        cache: self.driver.as_ref(),
                    },
                ))
            }
        };
        let validation = scope.pop();
        let oom = oom_scope.map(wgpu::ErrorScopeGuard::pop);
        self.compile_micros
            .fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        if blocking {
            self.blocking.fetch_add(1, Ordering::Relaxed);
        } else {
            self.background.fetch_add(1, Ordering::Relaxed);
        }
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
                let error = pollster::block_on(validation);
                let detail = if error.is_some() {
                    compilation_detail(&job.sources, &modules)
                } else {
                    String::new()
                };
                self.settle_compiled(job.handle, job.desc.label(), compiled, None, error, &detail);
            }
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
        // A pipeline released and freed while it compiled is gone: its result is dropped.
        if let Ok(mut entries) = self.entries.lock()
            && let Some(entry) = live_mut(&mut entries, handle)
        {
            match failure {
                None => {
                    entry.status = PipelineStatus::Ready;
                    entry.compiled = Some(compiled);
                    if let Ok(mut disk) = self.disk.lock()
                        && disk.report.is_some()
                        && !disk.known.contains(&entry.key)
                    {
                        disk.dirty = true;
                    }
                }
                Some(error) => {
                    entry.status = PipelineStatus::Failed;
                    entry.error = Some(error);
                }
            }
        }
        self.changed.notify_all();
    }

    fn create_render(
        &self,
        desc: &GraphicsPipelineDesc,
        modules: &HashMap<ContentHash, wgpu::ShaderModule>,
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
        let fragment = desc.fragment.as_ref().map(|stage| wgpu::FragmentState {
            module: &modules[&stage.bytecode],
            entry_point: Some(&stage.entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        });
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&desc.label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &modules[&desc.vertex.bytecode],
                    entry_point: Some(&desc.vertex.entry),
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
        // Nothing can report a failure now; the next run starts from the old file.
        if dirty {
            let _ = self.save();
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
