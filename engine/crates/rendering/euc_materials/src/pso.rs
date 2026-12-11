//! PSO records, the PSO manifest, `.mpso` shader blobs, install-time prewarm and the prewarm
//! gate.
//!
//! A [`PsoRecord`] is a pipeline as plain data: an RHI `PipelineDesc` with bind group layout
//! descriptions in place of layout handles. [`PsoRecord::desc`] turns it back into a
//! `PipelineDesc` on a device. Layouts with equal entries share one handle, so a pipeline
//! prewarmed from a record and the same pipeline requested at run time have the same
//! `PipelineKey`, and the run-time request is a cache hit.
//!
//! # The PSO payload (format 1)
//!
//! The materials cook writes one folder, which `euc_package` ships as the package's PSO payload
//! (`pso/`) without parsing it:
//!
//! - `pso_manifest.ron`: a RON list, one element per pipeline, so packaging's
//!   `pso_entries` can split it and hand each element's text to a `PipelinePrewarm`. Every
//!   element names its own format: `(format: 1, label: "...", pipeline: Graphics(...))`.
//!   Shaders are named by their 16-hex-digit `ContentHash`. A reader rejects any other format.
//! - `blobs/<hash>.mpso`: one shader each. Bytes 0..4 are `MPSO`, 4..8 the blob format (1,
//!   little-endian), byte 8 the target (0 = WGSL), 9..16 zero, 16..24 the content hash, 24..32
//!   the payload length, then the payload (UTF-8 WGSL on the `wgpu` backend). The hash and
//!   length are checked on load.
//!
//! The game's install step runs packaging's `PsoWarmup` with one line:
//! `PrewarmFn::new(driver, |entry| prewarmer.prewarm_entry(&entry.text).map(|_| ()).map_err(|e| e.to_string()))`.

use std::collections::BTreeMap;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_rhi::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, BlendMode, BytecodeSource,
    BytecodeTarget, ColorTarget, CompareFunction, ComputePipelineDesc, ContentHash, CullMode,
    DepthState, Device, Format, FrontFace, GraphicsPipelineDesc, PipelineDesc, PipelineHandle,
    PipelineStatus, PolygonMode, PrimitiveTopology, RasterState, SampleKind, SamplerKind,
    ShaderStageRef, ShaderStages, StableHasher, StorageAccess, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode, ViewDimension,
};
use serde::{Deserialize, Serialize};

use crate::runtime::MaterialCounters;
use crate::MaterialError;

/// Format of manifest entries this crate writes and reads.
pub const PSO_FORMAT: u32 = 1;
/// Format of `.mpso` blobs.
pub const MPSO_FORMAT: u32 = 1;
/// The manifest's file name inside the payload folder (packaging looks for it).
pub const PSO_MANIFEST_FILE: &str = "pso_manifest.ron";
/// Blob folder inside the payload folder.
pub const BLOB_DIR: &str = "blobs";
const MPSO_MAGIC: &[u8; 4] = b"MPSO";
const MPSO_HEADER: usize = 32;

/// A pipeline as data.
#[derive(Clone, Debug, PartialEq)]
pub enum PipelineSpec {
    Graphics {
        vertex: ShaderStageRef,
        fragment: Option<ShaderStageRef>,
        vertex_buffers: Vec<VertexBufferLayout>,
        raster: RasterState,
        depth: Option<DepthState>,
        color_targets: Vec<ColorTarget>,
        samples: u8,
        layouts: Vec<BindGroupLayoutDesc>,
        push_constant_bytes: u32,
    },
    Compute {
        shader: ShaderStageRef,
        layouts: Vec<BindGroupLayoutDesc>,
        push_constant_bytes: u32,
    },
}

/// One pipeline of a PSO manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct PsoRecord {
    pub label: String,
    pub spec: PipelineSpec,
}

impl PsoRecord {
    pub fn new(label: impl Into<String>, spec: PipelineSpec) -> Self {
        Self {
            label: label.into(),
            spec,
        }
    }

    /// Shaders the pipeline needs.
    pub fn shaders(&self) -> Vec<ContentHash> {
        let mut out: Vec<ContentHash> = match &self.spec {
            PipelineSpec::Graphics {
                vertex, fragment, ..
            } => std::iter::once(vertex)
                .chain(fragment)
                .map(|s| s.bytecode)
                .collect(),
            PipelineSpec::Compute { shader, .. } => vec![shader.bytecode],
        };
        out.dedup();
        out
    }

    /// The `PipelineDesc` on `device`, creating (or finding) its layouts.
    pub fn desc(&self, device: &Device) -> Result<PipelineDesc, MaterialError> {
        let layouts = |descs: &[BindGroupLayoutDesc]| {
            descs
                .iter()
                .map(|d| device.create_bind_group_layout(d))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| MaterialError::Gpu(err.to_string()))
        };
        Ok(match &self.spec {
            PipelineSpec::Graphics {
                vertex,
                fragment,
                vertex_buffers,
                raster,
                depth,
                color_targets,
                samples,
                layouts: descs,
                push_constant_bytes,
            } => {
                let mut desc = GraphicsPipelineDesc::new(self.label.clone(), vertex.clone());
                desc.fragment = fragment.clone();
                desc.vertex_buffers = vertex_buffers.clone();
                desc.raster = *raster;
                desc.depth = *depth;
                desc.color_targets = color_targets.clone();
                desc.samples = *samples;
                desc.layouts = layouts(descs)?;
                desc.push_constant_bytes = *push_constant_bytes;
                PipelineDesc::Graphics(desc)
            }
            PipelineSpec::Compute {
                shader,
                layouts: descs,
                push_constant_bytes,
            } => PipelineDesc::Compute(ComputePipelineDesc {
                label: self.label.clone(),
                shader: shader.clone(),
                layouts: layouts(descs)?,
                push_constant_bytes: *push_constant_bytes,
            }),
        })
    }

    /// The entry's RON text, as it appears in the manifest.
    pub fn to_ron(&self) -> Result<String, MaterialError> {
        let text = euc_reflect::to_ron(&EntryText::from_record(self))
            .map_err(|err| MaterialError::Format(err.to_string()))?;
        // One spelling on every platform, so ids match between the cook and the player.
        Ok(text.replace("\r\n", "\n"))
    }

    /// Reads one manifest entry (one element of the list, as packaging hands it over).
    pub fn from_ron(text: &str) -> Result<Self, MaterialError> {
        let entry: EntryText =
            euc_reflect::from_ron(text).map_err(|err| MaterialError::Format(err.to_string()))?;
        entry.into_record()
    }

    /// A stable id for the pipeline: FNV-1a of its RON text.
    pub fn id(&self) -> Result<u64, MaterialError> {
        let mut hasher = StableHasher::default();
        hasher.write(self.to_ron()?.as_bytes());
        Ok(hasher.finish())
    }
}

/// The PSO manifest: every pipeline the cook enumerated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PsoManifest {
    pub records: Vec<PsoRecord>,
}

impl PsoManifest {
    /// Adds a record unless an identical one is there. Returns true when added.
    pub fn add(&mut self, record: PsoRecord) -> bool {
        if self.records.contains(&record) {
            return false;
        }
        self.records.push(record);
        true
    }

    /// Every shader the records need, sorted.
    pub fn shaders(&self) -> Vec<ContentHash> {
        let mut out: Vec<ContentHash> = self.records.iter().flat_map(PsoRecord::shaders).collect();
        out.sort();
        out.dedup();
        out
    }

    /// `pso_manifest.ron`: a header comment and a RON list.
    pub fn to_ron(&self) -> Result<String, MaterialError> {
        let mut out = format!(
            "// PSO manifest written by the euc_materials cook. Format {PSO_FORMAT}; one pipeline per entry.\n[\n"
        );
        for record in &self.records {
            for line in record.to_ron()?.lines() {
                out.push_str("    ");
                out.push_str(line);
                out.push('\n');
            }
            // The entry's last line closed it; add the separator.
            out.pop();
            out.push_str(",\n");
        }
        out.push_str("]\n");
        Ok(out)
    }

    pub fn from_ron(text: &str) -> Result<Self, MaterialError> {
        let entries: Vec<EntryText> =
            euc_reflect::from_ron(text).map_err(|err| MaterialError::Format(err.to_string()))?;
        Ok(Self {
            records: entries
                .into_iter()
                .map(EntryText::into_record)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Encodes a `.mpso` blob.
pub fn encode_blob(target: BytecodeTarget, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(MPSO_HEADER + bytes.len());
    out.extend_from_slice(MPSO_MAGIC);
    out.extend_from_slice(&MPSO_FORMAT.to_le_bytes());
    out.push(target_code(target));
    out.extend_from_slice(&[0; 7]);
    out.extend_from_slice(&ContentHash::of(bytes).0.to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

/// Decodes and checks a `.mpso` blob: `(target, hash, payload)`.
pub fn decode_blob(bytes: &[u8]) -> Result<(BytecodeTarget, ContentHash, Vec<u8>), MaterialError> {
    let bad = |why: &str| MaterialError::Format(format!(".mpso: {why}"));
    if bytes.len() < MPSO_HEADER || &bytes[0..4] != MPSO_MAGIC {
        return Err(bad("not a blob"));
    }
    let word =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let long = |at: usize| {
        let mut b = [0u8; 8];
        b.copy_from_slice(&bytes[at..at + 8]);
        u64::from_le_bytes(b)
    };
    if word(4) != MPSO_FORMAT {
        return Err(bad(&format!("format {} is not {MPSO_FORMAT}", word(4))));
    }
    let target = match bytes[8] {
        0 => BytecodeTarget::Wgsl,
        1 => BytecodeTarget::SpirV,
        2 => BytecodeTarget::Dxil,
        3 => BytecodeTarget::MetalLib,
        other => return Err(bad(&format!("unknown target {other}"))),
    };
    let hash = ContentHash(long(16));
    let len = long(24);
    let payload = &bytes[MPSO_HEADER..];
    if payload.len() as u64 != len {
        return Err(bad("length does not match"));
    }
    if ContentHash::of(payload) != hash {
        return Err(bad("hash does not match"));
    }
    Ok((target, hash, payload.to_vec()))
}

fn target_code(target: BytecodeTarget) -> u8 {
    match target {
        BytecodeTarget::Wgsl => 0,
        BytecodeTarget::SpirV => 1,
        BytecodeTarget::Dxil => 2,
        BytecodeTarget::MetalLib => 3,
    }
}

/// The blob path of a shader inside a payload folder.
pub fn blob_path(dir: &Path, hash: ContentHash) -> PathBuf {
    dir.join(BLOB_DIR).join(format!("{:016x}.mpso", hash.0))
}

/// Writes a PSO payload folder: the manifest and one blob per shader. `shader` returns WGSL
/// by hash; a missing shader is an error.
pub fn write_payload(
    dir: &Path,
    manifest: &PsoManifest,
    shader: &dyn BytecodeSource,
) -> Result<(), MaterialError> {
    let io =
        |path: &Path, err: std::io::Error| MaterialError::Io(format!("{}: {err}", path.display()));
    std::fs::create_dir_all(dir.join(BLOB_DIR)).map_err(|e| io(dir, e))?;
    for hash in manifest.shaders() {
        let bytes = shader
            .bytecode(hash, BytecodeTarget::Wgsl)
            .ok_or_else(|| MaterialError::Format(format!("no WGSL for shader {:016x}", hash.0)))?;
        let path = blob_path(dir, hash);
        std::fs::write(&path, encode_blob(BytecodeTarget::Wgsl, &bytes))
            .map_err(|e| io(&path, e))?;
    }
    let path = dir.join(PSO_MANIFEST_FILE);
    std::fs::write(&path, manifest.to_ron()?).map_err(|e| io(&path, e))
}

/// Shaders loaded from `.mpso` blobs; a `BytecodeSource` for the RHI.
#[derive(Default)]
pub struct BlobLibrary {
    blobs: BTreeMap<(ContentHash, u8), Arc<[u8]>>,
}

impl BlobLibrary {
    /// Loads every blob in `dir/blobs`. A blob that fails its checks is an error.
    pub fn load(dir: &Path) -> Result<Self, MaterialError> {
        let folder = dir.join(BLOB_DIR);
        let mut library = Self::default();
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(library),
            Err(err) => return Err(MaterialError::Io(format!("{}: {err}", folder.display()))),
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mpso"))
            .collect();
        paths.sort();
        for path in paths {
            let bytes = std::fs::read(&path)
                .map_err(|err| MaterialError::Io(format!("{}: {err}", path.display())))?;
            let (target, hash, payload) = decode_blob(&bytes)?;
            library.insert(target, hash, payload);
        }
        Ok(library)
    }

    pub fn insert(&mut self, target: BytecodeTarget, hash: ContentHash, bytes: Vec<u8>) {
        self.blobs
            .insert((hash, target_code(target)), Arc::from(bytes));
    }

    pub fn len(&self) -> usize {
        self.blobs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blobs.is_empty()
    }
}

impl BytecodeSource for BlobLibrary {
    fn bytecode(&self, hash: ContentHash, target: BytecodeTarget) -> Option<Arc<[u8]>> {
        self.blobs.get(&(hash, target_code(target))).cloned()
    }
}

/// Compiles PSO manifest entries into a device's pipeline cache, for install and boot
/// warm-up. Packaging's `PsoWarmup` calls [`PsoPrewarmer::prewarm_entry`] once per entry.
pub struct PsoPrewarmer {
    device: Device,
    library: BlobLibrary,
}

impl PsoPrewarmer {
    pub fn new(device: &Device, library: BlobLibrary) -> Self {
        Self {
            device: device.clone(),
            library,
        }
    }

    /// Loads the blobs of the payload folder `dir`.
    pub fn from_payload(device: &Device, dir: &Path) -> Result<Self, MaterialError> {
        Ok(Self::new(device, BlobLibrary::load(dir)?))
    }

    /// Compiles one entry (its RON text) and waits for it. Ready is `Ok`.
    pub fn prewarm_entry(&self, text: &str) -> Result<PipelineHandle, MaterialError> {
        self.prewarm(&PsoRecord::from_ron(text)?)
    }

    pub fn prewarm(&self, record: &PsoRecord) -> Result<PipelineHandle, MaterialError> {
        let desc = record.desc(&self.device)?;
        let cache = self.device.pipeline_cache();
        let handle = cache.get_or_create_blocking(&desc, &self.library);
        match cache.status(handle) {
            PipelineStatus::Ready => Ok(handle),
            _ => Err(MaterialError::Pipeline {
                label: record.label.clone(),
                message: cache.error(handle).unwrap_or_default(),
            }),
        }
    }

    /// Asks for one manifest entry's pipeline without waiting: the RHI's compile worker builds
    /// it, from the driver's cache blob where the on-disk cache has one, and a run-time request
    /// for the same pipeline gets the same handle, so nothing compiles twice. For the boot walk
    /// of a later launch.
    pub fn request_entry(&self, text: &str) -> Result<PipelineHandle, MaterialError> {
        self.request(&PsoRecord::from_ron(text)?)
    }

    pub fn request(&self, record: &PsoRecord) -> Result<PipelineHandle, MaterialError> {
        let desc = record.desc(&self.device)?;
        Ok(self
            .device
            .pipeline_cache()
            .get_or_create(&desc, &self.library))
    }

    /// Prewarms every entry; returns how many are ready and the errors of the rest.
    pub fn prewarm_all(&self, manifest: &PsoManifest) -> (usize, Vec<MaterialError>) {
        let mut ready = 0;
        let mut errors = Vec::new();
        for record in &manifest.records {
            match self.prewarm(record) {
                Ok(_) => ready += 1,
                Err(err) => errors.push(err),
            }
        }
        (ready, errors)
    }
}

// ---------- The prewarm gate ----------

/// The prewarm gate (MAT-06): after a game's warm-up, every frame of a recording draws each
/// instance, decal and particle draw with its own pipeline, and nothing compiles. Start it
/// once the warm-up is done, call [`PrewarmGate::frame`] after each frame (after the frame's
/// particle draws were asked for), and check [`PrewarmGate::passed`]. A game runs it on a
/// headless recording of its own level, with the payload its package carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrewarmGate {
    pub frames: u32,
    /// Instances and decals drawn by their own pipelines, over every frame.
    pub drawn: u64,
    /// Frames with at least one fallback draw.
    pub fallback_frames: u32,
    /// Draws by the default material or the particle, terrain, volume or foliage fallback, and
    /// decals, post
    /// materials and UI material quads left out while their pipeline compiled, over every
    /// frame.
    pub fallback_draws: u64,
    /// Pipelines compiled since the gate started ([`MaterialCounters::pso_compiles`]).
    pub compiles: u64,
    /// The first frame, counted from 0, with a fallback draw or a compile.
    pub first_failure: Option<u32>,
    compiles_at_start: u64,
}

impl PrewarmGate {
    /// Starts counting from the runtime's counters as they are now.
    pub fn start(counters: &MaterialCounters) -> Self {
        Self {
            compiles_at_start: counters.pso_compiles,
            ..Self::default()
        }
    }

    /// Counts one frame from the runtime's counters after it.
    pub fn frame(&mut self, counters: &MaterialCounters) {
        let fallback = u64::from(counters.fallback)
            + u64::from(counters.particle_fallback)
            + u64::from(counters.terrain_fallback)
            + u64::from(counters.volume_fallback)
            + u64::from(counters.foliage_fallback)
            + u64::from(counters.decals_pending)
            + u64::from(counters.post_pending)
            + u64::from(counters.ui_pending);
        let compiles = counters.pso_compiles - self.compiles_at_start;
        self.drawn += u64::from(counters.drawn)
            + u64::from(counters.decals_drawn)
            + u64::from(counters.post_drawn)
            + u64::from(counters.ui_drawn);
        if fallback > 0 {
            self.fallback_frames += 1;
            self.fallback_draws += fallback;
        }
        if (fallback > 0 || compiles > self.compiles) && self.first_failure.is_none() {
            self.first_failure = Some(self.frames);
        }
        self.compiles = compiles;
        self.frames += 1;
    }

    /// No fallback draw and no compile in any frame counted.
    pub fn passed(&self) -> bool {
        self.fallback_draws == 0 && self.compiles == 0
    }
}

// ---------- RON text of one entry ----------

/// Names for RHI enums in manifest text. The match is exhaustive, so a new RHI variant
/// fails to compile here until it has a name.
trait Named: Sized + Copy {
    fn name(self) -> &'static str;
    fn parse(name: &str) -> Option<Self>;
}

macro_rules! named {
    ($ty:ident { $($variant:ident),* $(,)? }) => {
        impl Named for $ty {
            fn name(self) -> &'static str {
                match self {
                    $($ty::$variant => stringify!($variant),)*
                }
            }
            fn parse(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($variant) => Some($ty::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

named!(Format {
    R8Unorm,
    Rg8Unorm,
    Rgba8Unorm,
    Rgba8UnormSrgb,
    Bgra8Unorm,
    Bgra8UnormSrgb,
    R16Uint,
    R16Float,
    Rg16Float,
    Rgba16Float,
    R32Uint,
    Rg32Uint,
    Rgba32Uint,
    R32Float,
    Rg32Float,
    Rgba32Float,
    Rgb10a2Unorm,
    Rg11b10Ufloat,
    Depth16Unorm,
    Depth32Float,
    Depth24PlusStencil8,
    Bc1RgbaUnorm,
    Bc1RgbaUnormSrgb,
    Bc3RgbaUnorm,
    Bc3RgbaUnormSrgb,
    Bc4RUnorm,
    Bc5RgUnorm,
    Bc6hRgbUfloat,
    Bc7RgbaUnorm,
    Bc7RgbaUnormSrgb,
    Etc2Rgb8Unorm,
    Etc2Rgb8UnormSrgb,
    Etc2Rgba8Unorm,
    Etc2Rgba8UnormSrgb,
    EacRg11Unorm,
    Rgb9e5Ufloat,
});
named!(VertexFormat {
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
});
named!(PrimitiveTopology {
    TriangleList,
    TriangleStrip,
    LineList,
    LineStrip,
    PointList
});
named!(CullMode { None, Front, Back });
named!(FrontFace { Ccw, Cw });
named!(PolygonMode { Fill, Line });
named!(CompareFunction {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always
});
named!(BlendMode {
    Alpha,
    Premultiplied,
    Additive,
    Multiply,
    Max
});
named!(ViewDimension {
    D1,
    D2,
    D2Array,
    Cube,
    CubeArray,
    D3
});
named!(StorageAccess {
    ReadOnly,
    WriteOnly,
    ReadWrite
});
named!(SamplerKind {
    Filtering,
    NonFiltering,
    Comparison
});

fn parse<T: Named>(name: &str) -> Result<T, MaterialError> {
    T::parse(name).ok_or_else(|| MaterialError::Format(format!("unknown value {name:?}")))
}

fn hash_text(hash: ContentHash) -> String {
    format!("{:016x}", hash.0)
}

fn parse_hash(text: &str) -> Result<ContentHash, MaterialError> {
    u64::from_str_radix(text, 16)
        .map(ContentHash)
        .map_err(|_| MaterialError::Format(format!("bad shader hash {text:?}")))
}

#[derive(Serialize, Deserialize)]
struct EntryText {
    format: u32,
    label: String,
    pipeline: PipelineText,
}

// A short-lived text mirror; boxing the graphics variant would only add noise.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize)]
enum PipelineText {
    Graphics {
        vertex: StageText,
        fragment: Option<StageText>,
        vertex_buffers: Vec<VertexBufferText>,
        topology: String,
        cull: String,
        front_face: String,
        polygon: String,
        depth: Option<DepthText>,
        color_targets: Vec<TargetText>,
        samples: u8,
        layouts: Vec<Vec<LayoutEntryText>>,
        push_constant_bytes: u32,
    },
    Compute {
        shader: StageText,
        layouts: Vec<Vec<LayoutEntryText>>,
        push_constant_bytes: u32,
    },
}

#[derive(Serialize, Deserialize)]
struct StageText {
    shader: String,
    entry: String,
}

#[derive(Serialize, Deserialize)]
struct VertexBufferText {
    stride: u64,
    per_instance: bool,
    /// `(location, format, offset)`.
    attributes: Vec<(u32, String, u64)>,
}

#[derive(Serialize, Deserialize)]
struct DepthText {
    format: String,
    write: bool,
    compare: String,
    bias: i32,
    bias_slope_scale: f32,
}

#[derive(Serialize, Deserialize)]
struct TargetText {
    format: String,
    blend: Option<String>,
    write_mask: u8,
}

#[derive(Serialize, Deserialize)]
struct LayoutEntryText {
    binding: u32,
    /// `ShaderStages` bits: 1 vertex, 2 fragment, 4 compute.
    stages: u32,
    ty: BindingText,
    count: Option<u32>,
}

#[derive(Serialize, Deserialize)]
enum BindingText {
    Uniform,
    Storage {
        read_only: bool,
    },
    Texture {
        /// `float`, `unfilterable`, `depth`, `uint` or `sint`.
        sample: String,
        dimension: String,
        multisampled: bool,
    },
    StorageTexture {
        format: String,
        access: String,
        dimension: String,
    },
    Sampler(String),
}

fn stage_text(stage: &ShaderStageRef) -> StageText {
    StageText {
        shader: hash_text(stage.bytecode),
        entry: stage.entry.clone(),
    }
}

fn stage_ref(text: &StageText) -> Result<ShaderStageRef, MaterialError> {
    Ok(ShaderStageRef {
        bytecode: parse_hash(&text.shader)?,
        entry: text.entry.clone(),
    })
}

fn layouts_text(layouts: &[BindGroupLayoutDesc]) -> Vec<Vec<LayoutEntryText>> {
    layouts
        .iter()
        .map(|layout| {
            layout
                .entries
                .iter()
                .map(|e| LayoutEntryText {
                    binding: e.binding,
                    stages: e.visibility.bits(),
                    ty: match e.ty {
                        BindingType::UniformBuffer => BindingText::Uniform,
                        BindingType::StorageBuffer { read_only } => {
                            BindingText::Storage { read_only }
                        }
                        BindingType::SampledTexture {
                            sample,
                            dimension,
                            multisampled,
                        } => BindingText::Texture {
                            sample: match sample {
                                SampleKind::Float { filterable: true } => "float",
                                SampleKind::Float { filterable: false } => "unfilterable",
                                SampleKind::Depth => "depth",
                                SampleKind::Uint => "uint",
                                SampleKind::Sint => "sint",
                            }
                            .into(),
                            dimension: dimension.name().into(),
                            multisampled,
                        },
                        BindingType::StorageTexture {
                            format,
                            access,
                            dimension,
                        } => BindingText::StorageTexture {
                            format: format.name().into(),
                            access: access.name().into(),
                            dimension: dimension.name().into(),
                        },
                        BindingType::Sampler(kind) => BindingText::Sampler(kind.name().into()),
                    },
                    count: e.count,
                })
                .collect()
        })
        .collect()
}

fn layouts_desc(
    label: &str,
    layouts: &[Vec<LayoutEntryText>],
) -> Result<Vec<BindGroupLayoutDesc>, MaterialError> {
    layouts
        .iter()
        .enumerate()
        .map(|(group, entries)| {
            let entries = entries
                .iter()
                .map(|e| {
                    let ty = match &e.ty {
                        BindingText::Uniform => BindingType::UniformBuffer,
                        BindingText::Storage { read_only } => BindingType::StorageBuffer {
                            read_only: *read_only,
                        },
                        BindingText::Texture {
                            sample,
                            dimension,
                            multisampled,
                        } => BindingType::SampledTexture {
                            sample: match sample.as_str() {
                                "float" => SampleKind::Float { filterable: true },
                                "unfilterable" => SampleKind::Float { filterable: false },
                                "depth" => SampleKind::Depth,
                                "uint" => SampleKind::Uint,
                                "sint" => SampleKind::Sint,
                                other => {
                                    return Err(MaterialError::Format(format!(
                                        "unknown sample kind {other:?}"
                                    )))
                                }
                            },
                            dimension: parse(dimension)?,
                            multisampled: *multisampled,
                        },
                        BindingText::StorageTexture {
                            format,
                            access,
                            dimension,
                        } => BindingType::StorageTexture {
                            format: parse(format)?,
                            access: parse(access)?,
                            dimension: parse(dimension)?,
                        },
                        BindingText::Sampler(kind) => BindingType::Sampler(parse(kind)?),
                    };
                    let mut entry = BindGroupLayoutEntry::new(
                        e.binding,
                        ShaderStages::from_bits_truncate(e.stages),
                        ty,
                    );
                    entry.count = e.count;
                    Ok(entry)
                })
                .collect::<Result<Vec<_>, MaterialError>>()?;
            Ok(BindGroupLayoutDesc::new(
                format!("{label}.group{group}"),
                entries,
            ))
        })
        .collect()
}

impl EntryText {
    fn from_record(record: &PsoRecord) -> Self {
        let pipeline = match &record.spec {
            PipelineSpec::Graphics {
                vertex,
                fragment,
                vertex_buffers,
                raster,
                depth,
                color_targets,
                samples,
                layouts,
                push_constant_bytes,
            } => PipelineText::Graphics {
                vertex: stage_text(vertex),
                fragment: fragment.as_ref().map(stage_text),
                vertex_buffers: vertex_buffers
                    .iter()
                    .map(|b| VertexBufferText {
                        stride: b.stride,
                        per_instance: b.step == VertexStepMode::Instance,
                        attributes: b
                            .attributes
                            .iter()
                            .map(|a| (a.location, a.format.name().to_string(), a.offset))
                            .collect(),
                    })
                    .collect(),
                topology: raster.topology.name().into(),
                cull: raster.cull.name().into(),
                front_face: raster.front_face.name().into(),
                polygon: raster.polygon.name().into(),
                depth: depth.map(|d| DepthText {
                    format: d.format.name().into(),
                    write: d.write,
                    compare: d.compare.name().into(),
                    bias: d.bias,
                    bias_slope_scale: d.bias_slope_scale,
                }),
                color_targets: color_targets
                    .iter()
                    .map(|t| TargetText {
                        format: t.format.name().into(),
                        blend: t.blend.map(|b| b.name().to_string()),
                        write_mask: t.write_mask,
                    })
                    .collect(),
                samples: *samples,
                layouts: layouts_text(layouts),
                push_constant_bytes: *push_constant_bytes,
            },
            PipelineSpec::Compute {
                shader,
                layouts,
                push_constant_bytes,
            } => PipelineText::Compute {
                shader: stage_text(shader),
                layouts: layouts_text(layouts),
                push_constant_bytes: *push_constant_bytes,
            },
        };
        Self {
            format: PSO_FORMAT,
            label: record.label.clone(),
            pipeline,
        }
    }

    fn into_record(self) -> Result<PsoRecord, MaterialError> {
        if self.format != PSO_FORMAT {
            return Err(MaterialError::Format(format!(
                "PSO entry {} has format {}; this build reads {PSO_FORMAT}",
                self.label, self.format
            )));
        }
        let spec = match self.pipeline {
            PipelineText::Graphics {
                vertex,
                fragment,
                vertex_buffers,
                topology,
                cull,
                front_face,
                polygon,
                depth,
                color_targets,
                samples,
                layouts,
                push_constant_bytes,
            } => PipelineSpec::Graphics {
                vertex: stage_ref(&vertex)?,
                fragment: fragment.as_ref().map(stage_ref).transpose()?,
                vertex_buffers: vertex_buffers
                    .iter()
                    .map(|b| {
                        Ok(VertexBufferLayout {
                            stride: b.stride,
                            step: if b.per_instance {
                                VertexStepMode::Instance
                            } else {
                                VertexStepMode::Vertex
                            },
                            attributes: b
                                .attributes
                                .iter()
                                .map(|(location, format, offset)| {
                                    Ok(VertexAttribute {
                                        location: *location,
                                        format: parse(format)?,
                                        offset: *offset,
                                    })
                                })
                                .collect::<Result<_, MaterialError>>()?,
                        })
                    })
                    .collect::<Result<_, MaterialError>>()?,
                raster: RasterState {
                    topology: parse(&topology)?,
                    cull: parse(&cull)?,
                    front_face: parse(&front_face)?,
                    polygon: parse(&polygon)?,
                },
                depth: depth
                    .map(|d| {
                        Ok::<_, MaterialError>(DepthState {
                            format: parse(&d.format)?,
                            write: d.write,
                            compare: parse(&d.compare)?,
                            bias: d.bias,
                            bias_slope_scale: d.bias_slope_scale,
                        })
                    })
                    .transpose()?,
                color_targets: color_targets
                    .iter()
                    .map(|t| {
                        Ok(ColorTarget {
                            format: parse(&t.format)?,
                            blend: t.blend.as_deref().map(parse).transpose()?,
                            write_mask: t.write_mask,
                        })
                    })
                    .collect::<Result<_, MaterialError>>()?,
                samples,
                layouts: layouts_desc(&self.label, &layouts)?,
                push_constant_bytes,
            },
            PipelineText::Compute {
                shader,
                layouts,
                push_constant_bytes,
            } => PipelineSpec::Compute {
                shader: stage_ref(&shader)?,
                layouts: layouts_desc(&self.label, &layouts)?,
                push_constant_bytes,
            },
        };
        Ok(PsoRecord {
            label: self.label,
            spec,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> PsoRecord {
        let stage = |entry: &str| ShaderStageRef {
            bytecode: ContentHash(0x0123_4567_89ab_cdef),
            entry: entry.into(),
        };
        PsoRecord::new(
            "test.pipeline",
            PipelineSpec::Graphics {
                vertex: stage("vs"),
                fragment: Some(stage("fs")),
                vertex_buffers: vec![VertexBufferLayout {
                    stride: 32,
                    step: VertexStepMode::Vertex,
                    attributes: vec![VertexAttribute {
                        location: 0,
                        format: VertexFormat::Float32x3,
                        offset: 0,
                    }],
                }],
                raster: RasterState {
                    cull: CullMode::Back,
                    ..RasterState::default()
                },
                depth: Some(DepthState::reverse_z(Format::Depth32Float, true)),
                color_targets: vec![
                    ColorTarget::new(Format::Rgba8UnormSrgb),
                    ColorTarget::blended(Format::Rgba16Float, BlendMode::Premultiplied),
                ],
                samples: 1,
                layouts: vec![BindGroupLayoutDesc::new(
                    "a",
                    vec![
                        BindGroupLayoutEntry::new(0, ShaderStages::ALL, BindingType::UniformBuffer),
                        BindGroupLayoutEntry::new(
                            1,
                            ShaderStages::FRAGMENT,
                            BindingType::TEXTURE_2D,
                        ),
                        BindGroupLayoutEntry::new(
                            2,
                            ShaderStages::FRAGMENT,
                            BindingType::Sampler(SamplerKind::Filtering),
                        ),
                    ],
                )],
                push_constant_bytes: 0,
            },
        )
    }

    #[test]
    fn manifest_round_trips_and_packaging_can_split_it() {
        let mut manifest = PsoManifest::default();
        assert!(manifest.add(record()));
        assert!(!manifest.add(record()));
        let mut compute = record();
        compute.label = "test.compute".into();
        compute.spec = PipelineSpec::Compute {
            shader: ShaderStageRef {
                bytecode: ContentHash(7),
                entry: "main".into(),
            },
            layouts: Vec::new(),
            push_constant_bytes: 16,
        };
        manifest.add(compute);
        let text = manifest.to_ron().unwrap();
        let back = PsoManifest::from_ron(&text).unwrap();
        assert_eq!(back.records.len(), 2);
        // Layout labels are not part of the identity; entries are.
        for (a, b) in manifest.records.iter().zip(&back.records) {
            assert_eq!(a.to_ron().unwrap(), b.to_ron().unwrap());
            assert_eq!(a.id().unwrap(), b.id().unwrap());
        }
        // Each entry stands alone, as packaging hands it over.
        let one = manifest.records[0].to_ron().unwrap();
        assert_eq!(PsoRecord::from_ron(&one).unwrap().to_ron().unwrap(), one);
        assert!(one.contains("format: 1"));
        let newer = one.replace("format: 1", "format: 2");
        assert!(matches!(
            PsoRecord::from_ron(&newer),
            Err(MaterialError::Format(_))
        ));
        assert!(PsoRecord::from_ron(&one.replace("Rgba16Float", "Rgba99")).is_err());
        assert_eq!(
            manifest.shaders(),
            vec![ContentHash(7), ContentHash(0x0123_4567_89ab_cdef)]
        );
    }

    #[test]
    fn blobs_check_their_hash_and_length() {
        let blob = encode_blob(BytecodeTarget::Wgsl, b"fn main() {}");
        let (target, hash, payload) = decode_blob(&blob).unwrap();
        assert_eq!(target, BytecodeTarget::Wgsl);
        assert_eq!(hash, ContentHash::of(b"fn main() {}"));
        assert_eq!(payload, b"fn main() {}");
        let mut corrupt = blob.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(decode_blob(&corrupt).is_err());
        assert!(decode_blob(&blob[..20]).is_err());
        let mut newer = blob;
        newer[4] = 9;
        assert!(decode_blob(&newer).is_err());
    }

    #[test]
    fn the_prewarm_gate_counts_a_terrain_fallback() {
        let mut gate = PrewarmGate::start(&MaterialCounters::default());
        gate.frame(&MaterialCounters {
            drawn: 3,
            ..MaterialCounters::default()
        });
        assert!(gate.passed());
        gate.frame(&MaterialCounters {
            terrain_fallback: 1,
            ..MaterialCounters::default()
        });
        assert!(!gate.passed());
        assert_eq!(
            (
                gate.fallback_frames,
                gate.fallback_draws,
                gate.first_failure
            ),
            (1, 1, Some(1))
        );
    }

    #[test]
    fn the_prewarm_gate_counts_a_pending_post_material() {
        let mut gate = PrewarmGate::start(&MaterialCounters::default());
        gate.frame(&MaterialCounters {
            post_drawn: 2,
            ..MaterialCounters::default()
        });
        assert!(gate.passed());
        assert_eq!(gate.drawn, 2);
        gate.frame(&MaterialCounters {
            post_drawn: 1,
            post_pending: 1,
            ..MaterialCounters::default()
        });
        assert!(!gate.passed());
        assert_eq!(
            (
                gate.fallback_frames,
                gate.fallback_draws,
                gate.first_failure
            ),
            (1, 1, Some(1))
        );
    }

    #[test]
    fn the_prewarm_gate_counts_a_pending_ui_material() {
        let mut gate = PrewarmGate::start(&MaterialCounters::default());
        gate.frame(&MaterialCounters {
            ui_drawn: 3,
            ..MaterialCounters::default()
        });
        assert!(gate.passed());
        assert_eq!(gate.drawn, 3);
        gate.frame(&MaterialCounters {
            ui_pending: 2,
            ..MaterialCounters::default()
        });
        assert!(!gate.passed());
        assert_eq!((gate.fallback_frames, gate.fallback_draws), (1, 2));
    }

    #[test]
    fn the_prewarm_gate_counts_a_volume_fallback() {
        let mut gate = PrewarmGate::start(&MaterialCounters::default());
        gate.frame(&MaterialCounters {
            volume_stages: 1,
            ..MaterialCounters::default()
        });
        assert!(gate.passed());
        gate.frame(&MaterialCounters {
            volume_fallback: 1,
            ..MaterialCounters::default()
        });
        assert!(!gate.passed());
        assert_eq!((gate.fallback_frames, gate.fallback_draws), (1, 1));
    }

    #[test]
    fn the_prewarm_gate_counts_a_foliage_fallback() {
        let mut gate = PrewarmGate::start(&MaterialCounters::default());
        gate.frame(&MaterialCounters {
            foliage_stages: 1,
            ..MaterialCounters::default()
        });
        assert!(gate.passed());
        gate.frame(&MaterialCounters {
            foliage_fallback: 2,
            ..MaterialCounters::default()
        });
        assert!(!gate.passed());
        assert_eq!((gate.fallback_frames, gate.fallback_draws), (1, 2));
    }
}
