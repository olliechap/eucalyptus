//! Shader bytecode, pipeline descriptions and the pipeline cache.
//!
//! A pipeline description names shader bytecode by [`ContentHash`] and adds fixed-function state.
//! Its hash, without the label, is the [`PipelineKey`]. On `wgpu` the bytecode is WGSL text.
//!
//! [`PipelineCache::get_or_create`] never blocks: it returns a handle in [`PipelineStatus::Pending`]
//! and compiles on the cache's background thread. [`PipelineCache::get_or_create_blocking`]
//! compiles in the caller, for start-up and tools. A pipeline that fails to compile is
//! [`PipelineStatus::Failed`] with the backend's message; nothing panics.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, Weak};
use std::time::Duration;
use web_time::Instant;

use crate::binding::BindGroupLayout;
use crate::pso_disk::{self, Fingerprint, PsoCacheDrop, PsoDiskReport};
use crate::types::{CompareFunction, Format};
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

/// A pipeline in the cache. Pipelines live as long as the device.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PipelineHandle(pub(crate) u32);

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
}

/// Everything a compile needs, gathered on the calling thread.
struct Job {
    index: u32,
    desc: PipelineDesc,
    sources: Vec<(ContentHash, Arc<[u8]>)>,
    layouts: Vec<wgpu::BindGroupLayout>,
}

pub(crate) struct CacheInner {
    device: wgpu::Device,
    features: wgpu::Features,
    layouts: Arc<LayoutStore>,
    errors: Arc<ErrorLog>,
    entries: Mutex<Vec<Entry>>,
    by_key: Mutex<HashMap<PipelineKey, u32>>,
    modules: Mutex<HashMap<ContentHash, wgpu::ShaderModule>>,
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
    /// The device's timeline, for its loss and fences (RHI-31).
    timeline: std::sync::OnceLock<Arc<crate::queue::Timeline>>,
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
                layouts,
                errors,
                entries: Mutex::new(Vec::new()),
                by_key: Mutex::new(HashMap::new()),
                modules: Mutex::new(HashMap::new()),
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
            }),
        }
    }

    /// Returns at once. A new pipeline is `Pending` and compiles on the cache's background thread.
    pub fn get_or_create(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (index, job) = self.lookup_or_insert(desc, bytecode);
        if let Some(job) = job
            && let Err(job) = self.send(Box::new(job))
        {
            // No worker thread: compile here rather than leave the pipeline pending.
            self.inner.compile(*job, false);
        }
        PipelineHandle(index)
    }

    /// Like [`Self::get_or_create`] but compiles in the caller and waits for a pipeline another
    /// thread is compiling. The result is `Ready` or `Failed`.
    pub fn get_or_create_blocking(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (index, job) = self.lookup_or_insert(desc, bytecode);
        match job {
            Some(job) => self.inner.compile(job, true),
            None => {
                self.wait(PipelineHandle(index), Duration::from_secs(120));
            }
        }
        PipelineHandle(index)
    }

    /// Waits until the pipeline leaves `Pending` or `timeout` passes.
    pub fn wait(&self, handle: PipelineHandle, timeout: Duration) -> PipelineStatus {
        let deadline = Instant::now() + timeout;
        let Ok(mut entries) = self.inner.entries.lock() else {
            return PipelineStatus::Failed;
        };
        loop {
            let status = entries
                .get(handle.0 as usize)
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

    pub fn status(&self, handle: PipelineHandle) -> PipelineStatus {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(handle.0 as usize).map(|e| e.status))
            .unwrap_or(PipelineStatus::Failed)
    }

    /// The backend's message for a failed pipeline.
    pub fn error(&self, handle: PipelineHandle) -> Option<String> {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(handle.0 as usize).and_then(|e| e.error.clone()))
    }

    pub fn key(&self, handle: PipelineHandle) -> Option<PipelineKey> {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(handle.0 as usize).map(|e| e.key))
    }

    pub fn label(&self, handle: PipelineHandle) -> Option<String> {
        self.inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(handle.0 as usize).map(|e| e.label.clone()))
    }

    /// Compiles every description, waiting for all of them. Returns how many are ready.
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
            ..PipelineCacheStats::default()
        };
        if let Ok(entries) = self.inner.entries.lock() {
            stats.entries = entries.len() as u32;
            for entry in entries.iter() {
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

    pub(crate) fn compiled(
        &self,
        handle: PipelineHandle,
    ) -> Result<(CompiledPipeline, u32), PipelineStatus> {
        let entries = self
            .inner
            .entries
            .lock()
            .map_err(|_| PipelineStatus::Failed)?;
        let entry = entries
            .get(handle.0 as usize)
            .ok_or(PipelineStatus::Failed)?;
        match (&entry.compiled, entry.status) {
            (Some(compiled), PipelineStatus::Ready) => {
                Ok((compiled.clone(), entry.push_constant_bytes))
            }
            (_, status) => Err(status),
        }
    }

    fn lookup_or_insert(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> (u32, Option<Job>) {
        let key = desc.key();
        let Ok(mut by_key) = self.inner.by_key.lock() else {
            return (u32::MAX, None);
        };
        if let Some(index) = by_key.get(&key) {
            self.inner.hits.fetch_add(1, Ordering::Relaxed);
            return (*index, None);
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
        let Ok(mut entries) = self.inner.entries.lock() else {
            return (u32::MAX, None);
        };
        let index = entries.len() as u32;
        let mut entry = Entry {
            key,
            label: desc.label().to_string(),
            status: PipelineStatus::Pending,
            error: None,
            compiled: None,
            push_constant_bytes: desc.push_constant_bytes(),
        };
        let job = match self.gather(index, desc, bytecode) {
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
        entries.push(entry);
        by_key.insert(key, index);
        (index, job)
    }

    fn gather(
        &self,
        index: u32,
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
        Ok(Job {
            index,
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
                    .filter(|entry| entry.status == PipelineStatus::Ready)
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

    fn module(&self, hash: ContentHash, source: &[u8]) -> wgpu::ShaderModule {
        if let Ok(modules) = self.modules.lock()
            && let Some(module) = modules.get(&hash)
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
        if let Ok(mut modules) = self.modules.lock() {
            modules.insert(hash, module.clone());
        }
        module
    }

    fn compile(&self, job: Job, blocking: bool) {
        let started = Instant::now();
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
        let error = pollster::block_on(scope.pop());
        self.compile_micros
            .fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        if blocking {
            self.blocking.fetch_add(1, Ordering::Relaxed);
        } else {
            self.background.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(error) = &error {
            self.errors.report(
                ValidationKind::Backend,
                format!("pipeline {}: {error}", job.desc.label()),
            );
        }
        if let Ok(mut entries) = self.entries.lock()
            && let Some(entry) = entries.get_mut(job.index as usize)
        {
            match error {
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
                    entry.error = Some(error.to_string());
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

#[cfg(test)]
mod tests {
    use super::*;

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
            ..crate::DeviceDesc::default()
        };
        let open = || match crate::Device::headless_with(&desc) {
            Ok(device) => Some(device),
            Err(crate::RhiError::NoAdapter) => None,
            Err(err) => panic!("device: {err}"),
        };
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
