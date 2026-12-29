//! The material runtime: materials and instances on the GPU, the parameter buffer, the PSO
//! cache, and hot reload.
//!
//! Each placed instance gets a renderer `MaterialId` and a block in one parameter buffer
//! (`mat.param_buffer_mb`, 256-byte blocks). A block is the instance's uniform: a header
//! (`material id, flags, bin, 0`) and its packed scalar and vector parameters. Textures and
//! samplers bind beside it in the instance's group 3 bind group.
//!
//! A material compiles one module per static-switch combination its instances use. Module
//! pipelines come from the [`PsoKey`]-keyed cache over the RHI pipeline cache. A changed graph
//! or include compiles into a pending module; [`MaterialRuntime::begin_frame`] (the frame
//! boundary) swaps it in when all its pipelines are ready. A compile error keeps the last good
//! module and is reported by node and pin, or by include and line.
//!
//! With [`MaterialRuntime::set_resolve`] on (MAT-03), every Surface module also keeps a resolve
//! module and pipeline, and an instance whose resolve pipeline is ready gets
//! `MATERIAL_FLAG_RESOLVED`: id rasters draw it and [`crate::MaterialFeature`] resolves it from
//! the visibility buffer. A resolve that fails or is still compiling leaves the instance on the
//! raster path, as masked materials always are.
//!
//! Decal-domain instances (MAT-07) are drawn by the decal table ([`MaterialRuntime::decals`]):
//! each frame boundary uploads the table's records and draw order and groups them into runs of
//! one ready instance ([`MaterialRuntime::frame_decals`]). Particle-domain instances are drawn by
//! their caller with a registered [`ParticleVertexStage`], through
//! [`MaterialRuntime::particle_draw`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    bin_is_mirrored, either_side, BinPipelines, CardCaptureDraw, GpuScene, MaskedShadowDraw,
    MaterialId, MaterialParams, MaterialWeather, ShadingModelDesc, TranslucentDraw, DRAW_BINS,
    MATERIAL_FLAG_FEATURE_DRAWN, MATERIAL_FLAG_NO_DECALS, MATERIAL_FLAG_NO_DECAL_NORMALS,
    MATERIAL_FLAG_RESOLVED, MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED, WINDING_BINS,
};
use euc_renderer_vt::{SharedVtBindings, VtFeedbackHeader, VtParams};
use euc_rhi::{
    AddressMode, BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindingResource,
    Buffer, BufferDesc, BufferUsage, BytecodeSource, BytecodeTarget, ContentHash, Device,
    FilterMode, Format, PipelineHandle, PipelineStatus, Sampler, SamplerDesc, Texture, TextureDesc,
    TextureRegion, TextureUsage,
};

use crate::compile::{
    card_capture_domain, switch_permutations, CompileOptions, CompiledGraph, ShaderDiagnostic,
    ShaderVariant,
};
use crate::decal::{DecalTable, Decals, DECAL_RECORD_BYTES};
use crate::foliage::{
    self, foliage_module, FoliageDraw, FoliagePass, FoliageStage, FoliageStageId,
};
use crate::graph::{MaterialDomain, MaterialGraph, NodeOp, ShadingModelId};
use crate::library::{permutation_count, resolve_chain, ResolvedInstance};
use crate::material::{
    standard_foliage_material, standard_particle_material, standard_terrain_material,
    standard_volume_material, DecalReceiver, Material, MaterialInstance, ParticleLighting,
    MAX_INSTANCE_DEPTH,
};
use crate::mips::TextureOptions;
use crate::params::{
    BuiltinTexture, ParameterBlock, ParameterValue, SamplerAddress, SamplerFilter, SamplerValue,
    TextureRef,
};
use crate::particle::{
    option_bits, particle_module, stage_compiled, ParticleDraw, ParticleInputs, ParticleStageId,
    ParticleVertexStage,
};
use crate::post::PostDraw;
use crate::pso::{write_payload, PsoManifest, PsoRecord};
use crate::settings::MaterialSettings;
use crate::shader::{
    card_capture_pipeline, decal_pipeline, foliage_pipeline, material_layout_desc,
    material_pipeline, particle_pipeline, particle_pixel_pipeline, post_pipeline, resolve_pipeline,
    terrain_pipeline, ui_pipeline, volume_material_layout_desc, volume_pipeline, MaterialPass,
    SceneLayouts, VertexPath,
};
use crate::shading::ShadingModelRegistry;
use crate::terrain::{self, terrain_module, TerrainDraw, TerrainStage, TerrainStageId};
use crate::ui::UiMaterialDraw;
use crate::volume::{self, volume_module, VolumeDispatch, VolumeStage, VolumeStageId};
use crate::MaterialError;

/// The runtime as render features and tools share it.
pub type SharedRuntime = Arc<Mutex<MaterialRuntime>>;

/// A pipeline's key in the material PSO cache: FNV-1a of its manifest entry text
/// ([`PsoRecord::id`]), so the cook, the prewarm and the player name a pipeline the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PsoKey(pub u64);

/// Where an instance stands.
#[derive(Clone, Debug, PartialEq)]
pub enum InstanceStatus {
    /// Its pipelines are compiling. The renderer's default material draws it meanwhile.
    Pending,
    /// Drawn with its own material.
    Ready,
    /// Its material never compiled. The default material draws it.
    Failed(Vec<ShaderDiagnostic>),
    /// Its domain has no pass, or it is a particle material with no registered stage. The
    /// default material draws it on meshes.
    NoPass,
}

/// Runtime counters for tools and the feature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialCounters {
    pub materials: u32,
    pub instances: u32,
    /// Instances drawn by their own pipelines last frame, translucent ones included (those
    /// registered with the renderer's translucency pass).
    pub drawn: u32,
    /// Instances the default material drew last frame while their pipelines compiled,
    /// translucent ones included (drawn by the translucency pass's fallback).
    pub fallback: u32,
    pub modules: u32,
    pub pso_hits: u64,
    pub pso_misses: u64,
    /// Pipelines the runtime asked for that the device had not compiled or started: none
    /// after a warm-up that covered every material drawn (`PrewarmGate`).
    pub pso_compiles: u64,
    /// Pipelines the runtime holds: its modules' and its stages' standard ones.
    pub pso_live: u32,
    /// Pipelines given back to the RHI cache because no module or instance used them any more,
    /// after a hot reload or a material change (RHI-25).
    pub pso_released: u64,
    pub swaps: u64,
    pub compile_errors: u64,
    pub param_bytes: u64,
    /// Draws last frame with a resolve pipeline ([`MaterialDraw::resolve`]).
    pub resolvable: u32,
    /// Decals in the table.
    pub decals: u32,
    /// Decals in this frame's runs ([`MaterialRuntime::frame_decals`]).
    pub decals_drawn: u32,
    /// Decals not drawn this frame because their instance's pipeline is compiling.
    pub decals_pending: u32,
    /// Decals not drawn because their material id names no Decal-domain instance.
    pub decals_invalid: u32,
    pub particle_stages: u32,
    /// Stages added while a fallback of theirs was still `Pending` (on a page) and not settled
    /// yet: the only ones each `begin_frame` checks. Natively always 0 (the #908 review's H2).
    pub unsettled_stages: u32,
    /// [`ParticleDraw`]s handed out with `fallback: true` since the last `begin_frame`.
    pub particle_fallback: u32,
    pub terrain_stages: u32,
    /// [`TerrainDraw`]s handed out with `fallback: true` since the last `begin_frame`.
    pub terrain_fallback: u32,
    /// [`PostDraw`]s handed out since the last `begin_frame`.
    pub post_drawn: u32,
    /// Post materials skipped since the last `begin_frame` because their pipeline is
    /// compiling ([`MaterialRuntime::post_draw`]).
    pub post_pending: u32,
    /// UI target formats registered ([`MaterialRuntime::add_ui_target`]).
    pub ui_targets: u32,
    pub volume_stages: u32,
    /// [`VolumeDispatch`]es handed out with `fallback: true` since the last `begin_frame`.
    pub volume_fallback: u32,
    pub foliage_stages: u32,
    /// [`FoliageDraw`]s handed out with `fallback: true` since the last `begin_frame`.
    pub foliage_fallback: u32,
    /// [`UiMaterialDraw`]s handed out since the last `begin_frame`.
    pub ui_drawn: u32,
    /// UI material draws refused since the last `begin_frame` because the pipeline for the
    /// target is compiling or failed ([`MaterialRuntime::ui_draw`]).
    pub ui_pending: u32,
}

/// Consecutive entries of this frame's decal draw order with the same ready instance: one
/// instanced draw of `count` boxes from order entry `first`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalRun {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
    pub first: u32,
    pub count: u32,
    /// The instance's material writes the normal or roughness/metallic, so the frame needs the
    /// decal merge.
    pub needs_merge: bool,
}

/// This frame's decal buffers: the records and the draw order (group 2, bindings 0 and 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalBuffers {
    pub records: Buffer,
    pub order: Buffer,
}

/// One instance's draw this frame: its group 3 and its pipelines, one per renderer draw bin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialDraw {
    pub material: MaterialId,
    pub bind_group: BindGroup,
    pub pipelines: BinPipelines,
    /// Drawn without back-face culling.
    pub two_sided: bool,
    /// The resolve pipeline, when `MATERIAL_FLAG_RESOLVED` was on the GPU this frame.
    pub resolve: Option<PipelineHandle>,
    /// The module samples a virtual texture and writes feedback (REND-39).
    pub virtual_textures: bool,
}

const BLOCK_ALIGN: u64 = 256;
const DEBUG_BINS_FLAG: u32 = 1;
/// Bit 8 of the header's flags: back faces keep the mesh's normal (`mat_keeps_normal`).
const KEEP_NORMAL_FLAG: u32 = 256;
/// Decal records and order entries the buffers start with; they double when full.
const DECAL_START_CAPACITY: u32 = 256;

/// WGSL of every compiled module, by content hash.
#[derive(Default)]
struct ShaderStore {
    modules: HashMap<ContentHash, Arc<[u8]>>,
}

impl ShaderStore {
    fn add(&mut self, compiled: &CompiledGraph) {
        self.add_text(compiled.hash, &compiled.wgsl);
    }

    fn add_text(&mut self, hash: ContentHash, wgsl: &str) {
        self.modules
            .entry(hash)
            .or_insert_with(|| Arc::from(wgsl.as_bytes()));
    }
}

impl BytecodeSource for ShaderStore {
    fn bytecode(&self, hash: ContentHash, target: BytecodeTarget) -> Option<Arc<[u8]>> {
        if target != BytecodeTarget::Wgsl {
            return None;
        }
        self.modules.get(&hash).cloned()
    }
}

/// The material PSO cache: [`PsoKey`] to RHI pipeline, over the RHI pipeline cache. It holds
/// one RHI hold per pipeline. A module's pipelines are let go by [`MaterialRuntime`]'s sweep
/// once nothing uses them (RHI-25); a stage's standard pipelines are pinned and kept.
#[derive(Default)]
struct PsoCache {
    /// Each pipeline, and whether it is pinned.
    handles: HashMap<PsoKey, (PipelineHandle, bool)>,
    hits: u64,
    misses: u64,
    /// Misses the RHI cache did not have either, so they compiled here.
    compiles: u64,
    /// Pipelines given back to the RHI cache.
    released: u64,
    /// Bumped by anything that may leave a pipeline unused: a miss, a swap, a dropped module,
    /// a rebound instance. The sweep runs when it moved.
    epoch: u64,
    swept: u64,
}

impl PsoCache {
    /// Something may have left a pipeline unused: sweep at the next frame boundary.
    fn touch(&mut self) {
        self.epoch += 1;
    }

    /// As [`Self::get`], and the pipeline is never swept.
    fn get_pinned(
        &mut self,
        device: &Device,
        store: &ShaderStore,
        record: &PsoRecord,
        blocking: bool,
    ) -> Result<PipelineHandle, MaterialError> {
        let handle = self.get(device, store, record, blocking)?;
        if let Some(entry) = self.handles.get_mut(&PsoKey(record.id()?)) {
            entry.1 = true;
        }
        Ok(handle)
    }

    /// Gives back to the RHI cache every unpinned pipeline `keep` lacks. Returns how many.
    fn sweep(&mut self, device: &Device, keep: &HashSet<PipelineHandle>) -> usize {
        self.swept = self.epoch;
        let cache = device.pipeline_cache();
        let before = self.handles.len();
        self.handles.retain(|_, (handle, pinned)| {
            let kept = *pinned || keep.contains(handle);
            if !kept {
                cache.release(*handle);
            }
            kept
        });
        let released = before - self.handles.len();
        self.released += released as u64;
        released
    }

    fn get(
        &mut self,
        device: &Device,
        store: &ShaderStore,
        record: &PsoRecord,
        blocking: bool,
    ) -> Result<PipelineHandle, MaterialError> {
        let key = PsoKey(record.id()?);
        if let Some((handle, _)) = self.handles.get(&key) {
            self.hits += 1;
            return Ok(*handle);
        }
        self.touch();
        self.misses += 1;
        let desc = record.desc(device)?;
        let cache = device.pipeline_cache();
        let before = cache.stats().misses;
        let handle = if blocking {
            cache.get_or_create_blocking(&desc, store)
        } else {
            cache.get_or_create(&desc, store)
        };
        if cache.stats().misses != before {
            self.compiles += 1;
        }
        self.handles.insert(key, (handle, false));
        Ok(handle)
    }
}

/// A Surface module's resolve variant: its module and pipeline, or why it failed.
enum ResolvePart {
    Built {
        compiled: Arc<CompiledGraph>,
        pipeline: PipelineHandle,
    },
    /// Not compiled again until the module is rebuilt.
    Failed(Vec<ShaderDiagnostic>),
}

/// The `vt_residency` debug variant of a Surface or Masked module that samples a virtual
/// texture (REND-45): its G-buffer pipelines by cull state and its resolve pipeline, drawn
/// instead of the module's own while the view is on. `compiled` is `None` when it failed; the
/// module's own pipelines then draw.
struct ResidencyPart {
    compiled: Option<Arc<CompiledGraph>>,
    pipes: BTreeMap<bool, BinPipelines>,
    resolve: Option<PipelineHandle>,
}

impl ResidencyPart {
    fn all_pipes(&self) -> impl Iterator<Item = PipelineHandle> + '_ {
        self.pipes.values().flatten().copied().chain(self.resolve)
    }
}

/// A particle module completed for one stage, and its pipeline.
struct StagePipe {
    compiled: Arc<CompiledGraph>,
    pipeline: PipelineHandle,
}

/// One compiled permutation of a material and its pipelines: by two-sidedness for surface
/// domains, the decal pipeline, or one pipeline per particle or terrain stage.
struct Module {
    serial: u64,
    compiled: Arc<CompiledGraph>,
    layout: BindGroupLayout,
    bin: u32,
    pipes: BTreeMap<bool, BinPipelines>,
    /// Translucent domain, two-sided: the back-face forward pipelines, one per draw bin.
    back: Option<BinPipelines>,
    /// Alpha-tested shadow depth pipelines, for masked materials. Both faces, whatever the cull.
    shadow: Option<[PipelineHandle; 2]>,
    /// The resolve variant, once resolve is on (Surface only).
    resolve: Option<ResolvePart>,
    /// The `vt_residency` debug variant, once that view is on (REND-45).
    residency: Option<ResidencyPart>,
    /// The card-capture variant (LGT-43), once lighting asked for one of its instances
    /// (Surface and Masked only).
    card: Option<ResolvePart>,
    /// Decal domain.
    decal: Option<PipelineHandle>,
    /// Particle domain: one pipeline per registered stage.
    particle: BTreeMap<ParticleStageId, StagePipe>,
    /// Particle domain, LitPerPixel: the per-pixel pipeline of each stage with a pixel part,
    /// built with the per-vertex one so a tier change compiles nothing (VFX-17).
    particle_pixel: BTreeMap<ParticleStageId, StagePipe>,
    /// Terrain domain: one pipeline per registered stage.
    terrain: BTreeMap<TerrainStageId, StagePipe>,
    /// PostProcess domain.
    post: Option<PipelineHandle>,
    /// Ui domain: one pipeline per registered target format.
    ui: Vec<(Format, PipelineHandle)>,
    /// Volume domain: one compute pipeline per registered stage.
    volume: BTreeMap<VolumeStageId, StagePipe>,
    /// Foliage domain: a G-buffer and a shadow pipeline per registered stage.
    foliage: BTreeMap<(FoliageStageId, FoliagePass), StagePipe>,
}

impl Module {
    fn all_pipes(&self) -> impl Iterator<Item = PipelineHandle> + '_ {
        self.pipes
            .values()
            .flatten()
            .chain(self.back.iter().flatten())
            .chain(self.shadow.iter().flatten())
            .copied()
            .chain(self.decal)
            .chain(self.post)
            .chain(self.ui.iter().map(|(_, p)| *p))
            .chain(self.particle.values().map(|p| p.pipeline))
            .chain(self.particle_pixel.values().map(|p| p.pipeline))
            .chain(self.terrain.values().map(|p| p.pipeline))
            .chain(self.volume.values().map(|p| p.pipeline))
            .chain(self.foliage.values().map(|p| p.pipeline))
    }

    /// Locates a pipeline error in the module it came from: a particle stage's completed
    /// module when one of those failed, else the material module.
    fn locate(&self, device: &Device, message: &str) -> ShaderDiagnostic {
        let cache = device.pipeline_cache();
        let source = self
            .particle
            .values()
            .chain(self.particle_pixel.values())
            .chain(self.terrain.values())
            .chain(self.volume.values())
            .chain(self.foliage.values())
            .find(|p| cache.status(p.pipeline) == PipelineStatus::Failed)
            .map_or(&self.compiled.source_map, |p| &p.compiled.source_map);
        let mut diagnostic = source.locate(message);
        if diagnostic.line.is_none() {
            diagnostic.message = message.to_string();
        }
        diagnostic
    }
}

#[derive(Default)]
struct Slot {
    active: Option<Module>,
    pending: Option<Module>,
}

struct MaterialEntry {
    material: Material,
    generation: u64,
    slots: BTreeMap<BTreeMap<String, bool>, Slot>,
    diagnostics: Vec<ShaderDiagnostic>,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    offset: u64,
    size: u64,
}

struct Bound {
    serial: u64,
    block: Block,
    bind_group: BindGroup,
    /// The G-buffer pipelines of a surface-domain instance, one per draw bin; the decal
    /// pipeline in every bin for a decal one; none for a particle one.
    pipes: Option<BinPipelines>,
    /// A two-sided translucent instance's back-face pipelines.
    back: Option<BinPipelines>,
    shadow: Option<[PipelineHandle; 2]>,
    /// Moves each time the block or the group is written: a card captured from it is stale.
    written: u64,
}

/// The four kinds of stage with pinned fallbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageKind {
    Particle,
    Terrain,
    Volume,
    Foliage,
}

impl StageKind {
    fn name(self) -> &'static str {
        match self {
            Self::Particle => "particle",
            Self::Terrain => "terrain",
            Self::Volume => "volume",
            Self::Foliage => "foliage",
        }
    }
}

/// A registered particle stage and the `standard.particle` fallback compiled for it: unlit,
/// lit when the stage has a `lit_entry`, and the two volume ones when it has volume entries.
struct StageEntry {
    stage: ParticleVertexStage,
    fallback: StagePipe,
    lit_fallback: Option<PipelineHandle>,
    /// Volume, then VolumeIsotropic (VFX-27).
    volume_fallbacks: Option<[PipelineHandle; 2]>,
}

impl StageEntry {
    /// The fallback pipeline a material drawn with `lighting` uses while its own compiles.
    fn fallback_for(&self, lighting: ParticleLighting) -> Option<PipelineHandle> {
        match ParticleInputs::of(lighting, &self.stage) {
            ParticleInputs::Depth => Some(self.fallback.pipeline),
            ParticleInputs::ForwardLit => self.lit_fallback,
            ParticleInputs::ForwardVolume => self.volume_fallbacks.map(|[volume, isotropic]| {
                if lighting == ParticleLighting::VolumeIsotropic {
                    isotropic
                } else {
                    volume
                }
            }),
        }
    }

    fn fallbacks(&self) -> impl Iterator<Item = PipelineHandle> + '_ {
        std::iter::once(self.fallback.pipeline)
            .chain(self.lit_fallback)
            .chain(self.volume_fallbacks.into_iter().flatten())
    }
}

/// The `standard.particle` fallback records for `stage`: `materials.fallback.particle.<stage>`,
/// then, when the stage has a `lit_entry`, the lit one labelled `...<stage>.lit`, then, when it
/// has volume entries, `...<stage>.volume` and `...<stage>.volume_isotropic` (VFX-27).
pub(crate) fn fallback_records(
    fallback: &CompiledGraph,
    stage: &ParticleVertexStage,
    layouts: &SceneLayouts,
) -> Vec<PsoRecord> {
    let mut records = vec![particle_pipeline(
        "fallback",
        fallback,
        stage,
        ParticleLighting::Unlit,
        layouts,
    )];
    let mut add = |lighting: ParticleLighting, suffix: &str| {
        let mut record = particle_pipeline("fallback", fallback, stage, lighting, layouts);
        record.label.push_str(suffix);
        records.push(record);
    };
    if stage.lit_entry.is_some() {
        add(ParticleLighting::Lit, ".lit");
    }
    if stage.volume_entries.is_some() {
        add(ParticleLighting::Volume, ".volume");
        add(ParticleLighting::VolumeIsotropic, ".volume_isotropic");
    }
    records
}

/// The `standard.particle` module the stage fallbacks share, and its group 3s with default
/// parameters, one per option bits, made when first asked for.
struct ParticleFallback {
    compiled: Arc<CompiledGraph>,
    layout: BindGroupLayout,
    values: ParameterBlock,
    groups: BTreeMap<u32, (Block, BindGroup)>,
}

/// A registered terrain stage and the `standard.terrain` pipeline compiled for it.
struct TerrainStageEntry {
    stage: TerrainStage,
    standard: StagePipe,
}

/// A registered foliage stage and the `standard.foliage` pipelines compiled for it, G-buffer
/// then shadow.
struct FoliageStageEntry {
    stage: FoliageStage,
    standard: [StagePipe; 2],
}

/// The `standard.foliage` module every stage's standard pipelines share, and its group 3 with
/// default parameters, made when first asked for.
struct FoliageStandard {
    compiled: Arc<CompiledGraph>,
    layout: BindGroupLayout,
    values: ParameterBlock,
    group: Option<(Block, BindGroup)>,
}

/// The `standard.foliage` records for `stage`: `materials.fallback.foliage.<stage>` and
/// `materials.fallback.foliage_shadow.<stage>`.
pub(crate) fn foliage_standard_records(
    standard: &CompiledGraph,
    stage: &FoliageStage,
    layouts: &SceneLayouts,
) -> [PsoRecord; 2] {
    FoliagePass::BOTH.map(|pass| foliage_pipeline("fallback", standard, stage, pass, layouts))
}

/// A registered volume stage and the `standard.volume` pipeline compiled for it.
struct VolumeStageEntry {
    stage: VolumeStage,
    standard: StagePipe,
}

/// The `standard.volume` module every stage's standard pipeline shares, and its group 3 with
/// default parameters, made the first time a dispatch falls back to it.
struct VolumeStandard {
    compiled: Arc<CompiledGraph>,
    layout: BindGroupLayout,
    values: ParameterBlock,
    group: Option<(Block, BindGroup)>,
}

/// The `standard.volume` record for `stage`: `materials.fallback.volume.<stage>`.
pub(crate) fn volume_standard_record(
    standard: &CompiledGraph,
    stage: &VolumeStage,
    layouts: &SceneLayouts,
) -> PsoRecord {
    volume_pipeline("fallback", standard, stage, layouts)
}

/// The `standard.terrain` module every stage's standard pipeline shares, and its group 3 with
/// default parameters, made when first asked for.
struct TerrainStandard {
    compiled: Arc<CompiledGraph>,
    layout: BindGroupLayout,
    values: ParameterBlock,
    group: Option<(Block, BindGroup)>,
}

/// The `standard.terrain` record for `stage`: `materials.fallback.terrain.<stage>`.
pub(crate) fn terrain_standard_record(
    standard: &CompiledGraph,
    stage: &TerrainStage,
    layouts: &SceneLayouts,
) -> PsoRecord {
    terrain_pipeline("fallback", standard, stage, layouts)
}

/// The decal table's GPU side.
/// Writes the decal records an upload needs through `write(offset, bytes)`, consecutive slots
/// in one write: every slot when `full`, else the marked ones (MAT-19). On a failed write the
/// slots not yet written are marked again, so the next upload retries them; a failed full
/// upload is retried whole by the caller.
fn upload_decal_records<E>(
    table: &mut DecalTable,
    full: bool,
    origin: WorldPos,
    mut write: impl FnMut(u64, &[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let dirty: Vec<u32> = if full {
        // A full upload covers every mark.
        table.take_dirty();
        (0..table.slot_count() as u32).collect()
    } else {
        table.take_dirty()
    };
    let mut i = 0;
    while i < dirty.len() {
        let first = i;
        let start = dirty[i];
        let mut end = start;
        while i + 1 < dirty.len() && dirty[i + 1] == end + 1 {
            i += 1;
            end = dirty[i];
        }
        let mut bytes =
            Vec::with_capacity(((end - start + 1) as u64 * DECAL_RECORD_BYTES) as usize);
        for slot in start..=end {
            let record = table
                .desc_at(slot)
                .map_or([0.0; 16], |desc| desc.record(origin));
            for value in record {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        if let Err(e) = write(u64::from(start) * DECAL_RECORD_BYTES, &bytes) {
            for &slot in &dirty[first..] {
                table.mark_dirty(slot);
            }
            return Err(e);
        }
        i += 1;
    }
    Ok(())
}

/// Uploads the records the GPU copy needs: every one while `needs_full` is set (a new buffer, a
/// moved origin, or a full upload that failed), else the marked ones. `needs_full` clears only
/// once a full upload succeeds, so a buffer that starts at zeros is never left with zero
/// records after a failure (MAT-19).
fn sync_decal_records<E>(
    table: &mut DecalTable,
    needs_full: &mut bool,
    origin: WorldPos,
    write: impl FnMut(u64, &[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let full = *needs_full;
    upload_decal_records(table, full, origin, write)?;
    if full {
        *needs_full = false;
    }
    Ok(())
}

struct DecalGpu {
    records: Buffer,
    order: Buffer,
    capacity: u32,
    /// The scene origin the records were last written relative to.
    origin: WorldPos,
    /// Every record must be written: set when the buffer is made, cleared only once a full
    /// upload succeeds (MAT-19), so a failure mid-upload never leaves zero records behind.
    needs_full: bool,
    /// Slots in draw order, as last uploaded.
    order_slots: Vec<u32>,
}

/// How a decal of one material instance draws this frame.
#[derive(Clone, Copy)]
enum DecalTarget {
    /// Not a ready Decal-domain material: counted invalid.
    Invalid,
    /// Its pipelines are still compiling.
    Pending,
    Ready {
        pipeline: PipelineHandle,
        bind_group: BindGroup,
        needs_merge: bool,
    },
}

struct InstanceEntry {
    def: MaterialInstance,
    /// `None` for an instance that is only a parent.
    id: Option<MaterialId>,
    material: String,
    switches: BTreeMap<String, bool>,
    two_sided: bool,
    /// Back faces keep the mesh's normal.
    keep_normal: bool,
    /// The light that passes to the far side, 0 to 1.
    light_through: f32,
    fog: f32,
    weather: MaterialWeather,
    values: ParameterBlock,
    warnings: Vec<String>,
    bound: Option<Bound>,
    dirty: bool,
    rebind: bool,
}

/// What an instance chain resolves to.
type Resolved = ResolvedInstance;

/// First-fit allocator over the parameter buffer.
struct BlockAllocator {
    free: Vec<(u64, u64)>,
    used: u64,
}

impl BlockAllocator {
    fn new(size: u64) -> Self {
        Self {
            free: vec![(0, size)],
            used: 0,
        }
    }

    fn alloc(&mut self, bytes: u64) -> Option<Block> {
        let size = bytes.div_ceil(BLOCK_ALIGN) * BLOCK_ALIGN;
        let index = self.free.iter().position(|(_, len)| *len >= size)?;
        let (offset, len) = self.free[index];
        if len == size {
            self.free.remove(index);
        } else {
            self.free[index] = (offset + size, len - size);
        }
        self.used += size;
        Some(Block { offset, size })
    }

    fn release(&mut self, block: Block) {
        self.used = self.used.saturating_sub(block.size);
        let at = self
            .free
            .iter()
            .position(|(offset, _)| *offset > block.offset)
            .unwrap_or(self.free.len());
        self.free.insert(at, (block.offset, block.size));
        // Merge neighbours.
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(self.free.len());
        for (offset, len) in self.free.drain(..) {
            match merged.last_mut() {
                Some(last) if last.0 + last.1 == offset => last.1 += len,
                _ => merged.push((offset, len)),
            }
        }
        self.free = merged;
    }
}

#[derive(Clone, Debug, PartialEq)]
enum WatchKind {
    Material,
    Include(String),
}

struct Watch {
    path: PathBuf,
    kind: WatchKind,
    modified: Option<SystemTime>,
}

/// Materials, instances and their GPU state.
pub struct MaterialRuntime {
    device: Device,
    settings: MaterialSettings,
    layouts: SceneLayouts,
    store: ShaderStore,
    pso: PsoCache,
    includes: BTreeMap<String, String>,
    materials: BTreeMap<String, MaterialEntry>,
    instances: BTreeMap<String, InstanceEntry>,
    param_buffer: Buffer,
    blocks: BlockAllocator,
    builtin: BTreeMap<BuiltinTexture, Texture>,
    textures: BTreeMap<String, Texture>,
    samplers: HashMap<SamplerValue, Sampler>,
    watches: Vec<Watch>,
    file_errors: Vec<(PathBuf, MaterialError)>,
    frame_draws: Vec<MaterialDraw>,
    frame_shadow: Vec<MaskedShadowDraw>,
    frame_translucent: Vec<TranslucentDraw>,
    /// This frame's card-capture draws, for the materials lighting asked for (LGT-43).
    frame_card: Vec<CardCaptureDraw>,
    /// Counts parameter writes, for [`CardCaptureDraw::revision`].
    next_write: u64,
    next_serial: u64,
    next_bin: u32,
    swaps: u64,
    compile_errors: u64,
    drawn: u32,
    fallback: u32,
    resolve: bool,
    resolvable: u32,
    /// The `vt_residency` debug view is on (REND-45).
    vt_residency: bool,
    decals: Decals,
    decal_gpu: Option<DecalGpu>,
    frame_decals: Vec<DecalRun>,
    /// Each decal-drawing instance's state this frame, by id: kept so a steady frame refills
    /// it without allocating (REND-30).
    decal_targets: HashMap<MaterialId, DecalTarget>,
    /// Every instance's name, in map order, for the frame's walk over them (REND-30).
    instance_names: Vec<String>,
    decal_counts: [u32; 3],
    stages: Vec<StageEntry>,
    particle_fallback: Option<ParticleFallback>,
    particle_fallbacks: u32,
    terrain_stages: Vec<TerrainStageEntry>,
    terrain_standard: Option<TerrainStandard>,
    terrain_fallbacks: u32,
    /// Post draws handed out and post materials skipped while compiling, this frame.
    post_counts: [u32; 2],
    /// The UI target formats every Ui module has a pipeline for.
    ui_targets: Vec<Format>,
    /// UI draws handed out and refused while compiling, this frame.
    ui_counts: [u32; 2],
    volume_stages: Vec<VolumeStageEntry>,
    volume_standard: Option<VolumeStandard>,
    volume_fallbacks: u32,
    foliage_stages: Vec<FoliageStageEntry>,
    foliage_standard: Option<FoliageStandard>,
    foliage_fallbacks: u32,
    /// Stage fallbacks that failed after their stage was added (on a page, at a poll): their
    /// stages are refused, so nothing draws with them (the #908 review's G4).
    refused: Vec<PipelineHandle>,
    /// Stages added while a fallback was `Pending`, until it settles: all
    /// [`Self::check_stage_fallbacks`] looks at, so a native frame does no work there (H2).
    unsettled: Vec<(StageKind, usize)>,
    /// Particle and terrain bind groups to free at the next frame boundary: a caller may hold
    /// this frame's [`ParticleDraw`] or [`TerrainDraw`].
    released: Vec<(Block, BindGroup)>,
    /// The shading models graphs may name besides the standard one (CHAR-02).
    shading_models: ShadingModelRegistry,
    /// What virtual texture parameters bind (REND-39), and the revision groups were made at.
    vt: Option<SharedVtBindings>,
    vt_revision: Option<u64>,
    /// What a virtual texture parameter binds before its texture is added, or with no feature.
    vt_placeholder: Option<VtPlaceholder>,
}

/// Frees every GPU resource the runtime made (REND-55): its parameter buffer, textures and
/// samplers, each instance's and fallback's group 3, the decal buffers and the virtual texture
/// placeholder. Pipelines and layouts are interned by the device and stay. The runtime is
/// shared by the features that draw with it, so this runs when the last of them lets it go.
impl Drop for MaterialRuntime {
    fn drop(&mut self) {
        let device = self.device.clone();
        for entry in self.instances.values_mut() {
            if let Some(bound) = entry.bound.take() {
                device.destroy_bind_group(bound.bind_group);
            }
        }
        for (_, group) in self.released.drain(..) {
            device.destroy_bind_group(group);
        }
        if let Some(fallback) = self.particle_fallback.take() {
            for (_, (_, group)) in fallback.groups {
                device.destroy_bind_group(group);
            }
        }
        let standards = [
            self.terrain_standard.take().and_then(|s| s.group),
            self.foliage_standard.take().and_then(|s| s.group),
            self.volume_standard.take().and_then(|s| s.group),
        ];
        for (_, group) in standards.into_iter().flatten() {
            device.destroy_bind_group(group);
        }
        if let Some(decals) = self.decal_gpu.take() {
            device.destroy_buffer(decals.records);
            device.destroy_buffer(decals.order);
        }
        if let Some(vt) = self.vt_placeholder.take() {
            device.destroy_buffer(vt.params);
            device.destroy_texture(vt.table);
            device.destroy_texture(vt.atlas);
            device.destroy_sampler(vt.sampler);
            device.destroy_buffer(vt.feedback);
        }
        for (_, texture) in std::mem::take(&mut self.builtin) {
            device.destroy_texture(texture);
        }
        for (_, texture) in std::mem::take(&mut self.textures) {
            device.destroy_texture(texture);
        }
        for (_, sampler) in self.samplers.drain() {
            device.destroy_sampler(sampler);
        }
        device.destroy_buffer(self.param_buffer);
    }
}

/// A virtual texture parameter's bindings while its texture is missing: parameters whose
/// fallback colour is mid grey, an empty one-page table, a one-texel atlas, and a feedback
/// buffer whose header turns every write off (REND-39).
struct VtPlaceholder {
    params: Buffer,
    table: Texture,
    atlas: Texture,
    sampler: Sampler,
    feedback: Buffer,
}

/// The placeholder's fallback colour, linear.
pub const VT_PLACEHOLDER_COLOR: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

impl MaterialRuntime {
    /// The pinned pipelines: every stage's standard fallbacks (particle, terrain, volume,
    /// foliage), which draw a material while its own pipeline compiles. The materials feature
    /// names them to the renderer, so a page's first frame waits for them (REND-47).
    /// Permutations are not here: they have these fallbacks.
    pub fn pinned_pipelines(&self) -> Vec<PipelineHandle> {
        self.pso
            .handles
            .values()
            .filter(|(_, pinned)| *pinned)
            .map(|(handle, _)| *handle)
            .collect()
    }

    /// Creates the parameter buffer (`mat.param_buffer_mb`) and the built-in textures.
    pub fn new(device: &Device, settings: MaterialSettings) -> Result<Self, MaterialError> {
        let size = settings.param_buffer_bytes().max(BLOCK_ALIGN);
        let param_buffer = device.create_buffer(&BufferDesc::new(
            "materials.params",
            size,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let mut runtime = Self {
            device: device.clone(),
            settings,
            layouts: SceneLayouts::default(),
            store: ShaderStore::default(),
            pso: PsoCache::default(),
            includes: BTreeMap::new(),
            materials: BTreeMap::new(),
            instances: BTreeMap::new(),
            param_buffer,
            blocks: BlockAllocator::new(size),
            builtin: BTreeMap::new(),
            textures: BTreeMap::new(),
            samplers: HashMap::new(),
            watches: Vec::new(),
            file_errors: Vec::new(),
            frame_draws: Vec::new(),
            frame_shadow: Vec::new(),
            frame_translucent: Vec::new(),
            frame_card: Vec::new(),
            next_write: 0,
            next_serial: 1,
            next_bin: 0,
            swaps: 0,
            compile_errors: 0,
            drawn: 0,
            fallback: 0,
            resolve: false,
            resolvable: 0,
            vt_residency: false,
            decals: Decals::new(),
            decal_gpu: None,
            frame_decals: Vec::new(),
            decal_targets: HashMap::new(),
            instance_names: Vec::new(),
            decal_counts: [0; 3],
            stages: Vec::new(),
            particle_fallback: None,
            particle_fallbacks: 0,
            terrain_stages: Vec::new(),
            terrain_standard: None,
            terrain_fallbacks: 0,
            post_counts: [0; 2],
            ui_targets: Vec::new(),
            ui_counts: [0; 2],
            volume_stages: Vec::new(),
            volume_standard: None,
            volume_fallbacks: 0,
            foliage_stages: Vec::new(),
            foliage_standard: None,
            foliage_fallbacks: 0,
            refused: Vec::new(),
            unsettled: Vec::new(),
            released: Vec::new(),
            shading_models: ShadingModelRegistry::new(),
            vt: None,
            vt_revision: None,
            vt_placeholder: None,
        };
        for (builtin, texel) in [
            (BuiltinTexture::White, [255, 255, 255, 255]),
            (BuiltinTexture::Black, [0, 0, 0, 255]),
            (BuiltinTexture::FlatNormal, [128, 128, 255, 255]),
        ] {
            let texture = runtime.create_texture(
                &format!("materials.builtin.{builtin:?}"),
                1,
                1,
                &texel,
                false,
                TextureOptions::no_mips(),
            )?;
            runtime.builtin.insert(builtin, texture);
        }
        Ok(runtime)
    }

    /// The runtime in a mutex, for [`crate::MaterialFeature`] and tools.
    pub fn shared(self) -> SharedRuntime {
        Arc::new(Mutex::new(self))
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn settings(&self) -> MaterialSettings {
        self.settings
    }

    /// Applies one `mat.*` setting. `mat.param_buffer_mb` takes effect for the next runtime.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let before = self.settings;
        if !self.settings.apply(key, value) {
            return false;
        }
        if before.debug_bins != self.settings.debug_bins {
            for instance in self.instances.values_mut() {
                instance.dirty = true;
            }
        }
        if before.anisotropy != self.settings.anisotropy {
            // Rebinds every instance with the new default sampler.
            self.refresh_textures();
        }
        true
    }

    // ---------- Materials ----------

    /// Adds a material. Its graph must compile in every static-switch permutation.
    pub fn add_material(&mut self, material: Material) -> Result<(), MaterialError> {
        if self.materials.contains_key(&material.name) {
            return Err(MaterialError::Duplicate(material.name));
        }
        self.check_material(&material)?;
        self.materials.insert(
            material.name.clone(),
            MaterialEntry {
                material,
                generation: 1,
                slots: BTreeMap::new(),
                diagnostics: Vec::new(),
            },
        );
        Ok(())
    }

    /// Replaces a material's graph and state (hot reload). A graph that does not compile is an
    /// error with its diagnostics, and the last good material stays. Pipelines swap at the next
    /// frame boundary once they are ready.
    pub fn update_material(&mut self, material: Material) -> Result<(), MaterialError> {
        if !self.materials.contains_key(&material.name) {
            return self.add_material(material);
        }
        if !self.settings.hot_reload {
            return Err(MaterialError::HotReloadOff);
        }
        let name = material.name.clone();
        if let Err(err) = self.check_material(&material) {
            self.compile_errors += 1;
            if let Some(entry) = self.materials.get_mut(&name) {
                entry.diagnostics = err.diagnostics().to_vec();
            }
            return Err(err);
        }
        if let Some(entry) = self.materials.get_mut(&name) {
            entry.material = material;
            entry.generation += 1;
            entry.diagnostics.clear();
        }
        self.recompile(&name)?;
        // Parameters may have changed: resolve every instance of it again, leniently.
        let names: Vec<String> = self
            .instances
            .iter()
            .filter(|(_, i)| i.material == name)
            .map(|(n, _)| n.clone())
            .collect();
        for instance in names {
            self.reresolve(&instance);
        }
        Ok(())
    }

    /// Sets a WGSL include that custom nodes call, and recompiles the materials that use it.
    /// A WGSL error shows when the pipeline is created: the last good pipeline stays and the
    /// error is reported by include and line.
    pub fn set_include(
        &mut self,
        name: impl Into<String>,
        wgsl: impl Into<String>,
    ) -> Result<(), MaterialError> {
        let name = name.into();
        let users: Vec<String> = self
            .materials
            .iter()
            .filter(|(_, m)| uses_include(&m.material.graph, &name))
            .map(|(n, _)| n.clone())
            .collect();
        if !users.is_empty() && !self.settings.hot_reload {
            return Err(MaterialError::HotReloadOff);
        }
        self.includes.insert(name, wgsl.into());
        for material in users {
            self.recompile(&material)?;
        }
        Ok(())
    }

    pub fn material(&self, name: &str) -> Option<&Material> {
        self.materials.get(name).map(|m| &m.material)
    }

    /// The material's generation: 1, plus one per accepted update.
    pub fn generation(&self, name: &str) -> Option<u64> {
        self.materials.get(name).map(|m| m.generation)
    }

    /// The material's last compile errors, by node and pin or by include and line. Empty when
    /// its current version compiled.
    pub fn diagnostics(&self, name: &str) -> &[ShaderDiagnostic] {
        self.materials
            .get(name)
            .map(|m| m.diagnostics.as_slice())
            .unwrap_or(&[])
    }

    fn compile_options(&self, switches: &BTreeMap<String, bool>) -> CompileOptions {
        compile_options(
            &self.settings,
            &self.includes,
            &self.shading_models.ids(),
            switches,
        )
    }

    /// Registers a shading model graphs may then name, such as the one `euc_char_render`
    /// exports. Register models at startup, before the materials that name them; the next
    /// [`Self::begin_frame`] hands them to the GPU scene for lighting. The registry's rules are
    /// [`ShadingModelRegistry::register`]'s.
    pub fn register_shading_model(
        &mut self,
        desc: ShadingModelDesc,
    ) -> Result<ShadingModelId, MaterialError> {
        Ok(self.shading_models.register(desc)?)
    }

    /// The registered shading models.
    pub fn shading_models(&self) -> &ShadingModelRegistry {
        &self.shading_models
    }

    fn check_material(&self, material: &Material) -> Result<(), MaterialError> {
        let domain = material.graph.domain;
        if !domain.is_built() {
            return Err(MaterialError::DomainNotBuilt(domain.name()));
        }
        material.check_options()?;
        let permutations = switch_permutations(&material.graph);
        let count = permutation_count(&material.graph);
        if count > self.settings.max_permutations {
            return Err(MaterialError::PermutationBudget {
                module: material.name.clone(),
                count,
                budget: self.settings.max_permutations,
            });
        }
        let mut diagnostics = Vec::new();
        for switches in permutations {
            let options = CompileOptions {
                particle_lighting: material.particle.lighting,
                ..self.compile_options(&switches)
            };
            if let Err(err) = material.graph.compile(&options) {
                diagnostics.extend(err.diagnostics().iter().cloned());
            }
        }
        diagnostics.sort();
        diagnostics.dedup();
        if diagnostics.is_empty() {
            Ok(())
        } else {
            Err(MaterialError::from_diagnostics(diagnostics))
        }
    }

    /// Compiles a new pending module for every slot of a material in use.
    fn recompile(&mut self, name: &str) -> Result<(), MaterialError> {
        let Some(entry) = self.materials.get_mut(name) else {
            return Ok(());
        };
        entry.diagnostics.clear();
        if !entry.material.graph.domain.is_drawn() {
            // No pass draws it now: drop its modules and unbind its instances.
            entry.slots.clear();
            self.pso.touch();
            let mut released = Vec::new();
            for instance in self.instances.values_mut().filter(|i| i.material == name) {
                if let Some(bound) = instance.bound.take() {
                    released.push(bound);
                }
            }
            for bound in released {
                self.blocks.release(bound.block);
                self.device.destroy_bind_group(bound.bind_group);
            }
            return Ok(());
        }
        let entry = &self.materials[name];
        let wanted: Vec<(BTreeMap<String, bool>, BTreeSet<bool>)> = entry
            .slots
            .iter()
            .map(|(switches, slot)| {
                // The cull states built so far and the ones placed instances need.
                let mut culls: BTreeSet<bool> = slot
                    .active
                    .iter()
                    .chain(slot.pending.iter())
                    .flat_map(|m| m.pipes.keys().copied())
                    .collect();
                culls.extend(
                    self.instances
                        .values()
                        .filter(|i| i.id.is_some() && i.material == name && &i.switches == switches)
                        .map(|i| i.two_sided),
                );
                (switches.clone(), culls)
            })
            .collect();
        for (switches, culls) in wanted {
            let module = self.build_module(name, &switches, &culls)?;
            if let Some(slot) = self
                .materials
                .get_mut(name)
                .and_then(|m| m.slots.get_mut(&switches))
            {
                slot.pending = Some(module);
                self.pso.touch();
            }
        }
        Ok(())
    }

    fn build_module(
        &mut self,
        material: &str,
        switches: &BTreeMap<String, bool>,
        culls: &BTreeSet<bool>,
    ) -> Result<Module, MaterialError> {
        let entry = self
            .materials
            .get(material)
            .ok_or_else(|| MaterialError::Unknown(material.into()))?;
        let channels = entry.material.decal.channels;
        let options = CompileOptions {
            particle_lighting: entry.material.particle.lighting,
            ..self.compile_options(switches)
        };
        let compiled = Arc::new(entry.material.graph.compile(&options)?);
        self.store.add(&compiled);
        // A volume module's instance is read by a compute stage.
        let layout_desc = if compiled.domain == MaterialDomain::Volume {
            volume_material_layout_desc(&compiled.layout)
        } else {
            material_layout_desc(&compiled.layout)
        };
        let layout = self.device.create_bind_group_layout(&layout_desc)?;
        let serial = self.next_serial;
        self.next_serial += 1;
        let bin = self.next_bin;
        self.next_bin += 1;
        let mut module = Module {
            serial,
            compiled,
            layout,
            bin,
            pipes: BTreeMap::new(),
            back: None,
            shadow: None,
            resolve: None,
            residency: None,
            card: None,
            decal: None,
            particle: BTreeMap::new(),
            particle_pixel: BTreeMap::new(),
            terrain: BTreeMap::new(),
            post: None,
            ui: Vec::new(),
            volume: BTreeMap::new(),
            foliage: BTreeMap::new(),
        };
        let blocking = !self.settings.uber_fallback;
        match module.compiled.domain {
            MaterialDomain::Decal => {
                let record = decal_pipeline(material, &module.compiled, channels, &self.layouts);
                module.decal = Some(self.pso.get(&self.device, &self.store, &record, blocking)?);
                return Ok(module);
            }
            MaterialDomain::Volume => {
                for index in 0..self.volume_stages.len() {
                    self.add_volume_pipe(material, &mut module, VolumeStageId(index as u32))?;
                }
                return Ok(module);
            }
            MaterialDomain::Ui => {
                for format in self.ui_targets.clone() {
                    self.add_ui_pipe(material, &mut module, format)?;
                }
                return Ok(module);
            }
            MaterialDomain::PostProcess => {
                let record = post_pipeline(material, &module.compiled, &self.layouts);
                module.post = Some(self.pso.get(&self.device, &self.store, &record, blocking)?);
                return Ok(module);
            }
            MaterialDomain::Particle => {
                for index in 0..self.stages.len() {
                    self.add_stage_pipe(material, &mut module, ParticleStageId(index as u32))?;
                }
                return Ok(module);
            }
            MaterialDomain::Terrain => {
                for index in 0..self.terrain_stages.len() {
                    self.add_terrain_pipe(material, &mut module, TerrainStageId(index as u32))?;
                }
                return Ok(module);
            }
            MaterialDomain::Foliage => {
                for index in 0..self.foliage_stages.len() {
                    self.add_foliage_pipes(material, &mut module, FoliageStageId(index as u32))?;
                }
                return Ok(module);
            }
            _ => {}
        }
        for two_sided in culls {
            self.add_pipes(material, &mut module, *two_sided)?;
        }
        self.add_resolve(material, &mut module);
        self.add_residency(material, &mut module);
        if module.compiled.domain == MaterialDomain::Masked {
            let mut pipes = Vec::with_capacity(2);
            for path in VertexPath::BOTH {
                let record = shadow_record(material, &module.compiled, path, &self.layouts);
                pipes.push(self.pso.get(&self.device, &self.store, &record, blocking)?);
            }
            module.shadow = Some([pipes[0], pipes[1]]);
        }
        Ok(module)
    }

    fn add_pipes(
        &mut self,
        material: &str,
        module: &mut Module,
        two_sided: bool,
    ) -> Result<BinPipelines, MaterialError> {
        if let Some(pipes) = module.pipes.get(&two_sided) {
            return Ok(*pipes);
        }
        let blocking = !self.settings.uber_fallback;
        // The graph's cull state decides both sides, so the two-sided bins reuse the winding
        // bins' pipelines.
        let mut pipes = Vec::with_capacity(WINDING_BINS as usize);
        for bin in 0..WINDING_BINS {
            let record = self.record(material, &module.compiled, bin, two_sided);
            pipes.push(self.pso.get(&self.device, &self.store, &record, blocking)?);
        }
        let pipes = either_side([pipes[0], pipes[1], pipes[2], pipes[3]]);
        module.pipes.insert(two_sided, pipes);
        if two_sided
            && module.back.is_none()
            && module.compiled.domain == MaterialDomain::Translucent
        {
            let mut back = Vec::with_capacity(WINDING_BINS as usize);
            for bin in 0..WINDING_BINS {
                let record = forward_back_record(material, &module.compiled, bin, &self.layouts);
                back.push(self.pso.get(&self.device, &self.store, &record, blocking)?);
            }
            module.back = Some(either_side([back[0], back[1], back[2], back[3]]));
        }
        Ok(pipes)
    }

    /// Completes a particle module for one stage and requests its pipeline, and a per-pixel lit
    /// module's second one when the stage has a pixel part.
    fn add_stage_pipe(
        &mut self,
        material: &str,
        module: &mut Module,
        id: ParticleStageId,
    ) -> Result<(), MaterialError> {
        if module.particle.contains_key(&id) {
            return Ok(());
        }
        let Some(entry) = self.stages.get(id.0 as usize) else {
            return Ok(());
        };
        let lighting = self
            .materials
            .get(material)
            .map_or(ParticleLighting::Unlit, |m| m.material.particle.lighting);
        let compiled = Arc::new(stage_compiled(&module.compiled, &entry.stage));
        self.store.add(&compiled);
        let record = particle_pipeline(
            material,
            &module.compiled,
            &entry.stage,
            lighting,
            &self.layouts,
        );
        let blocking = !self.settings.uber_fallback;
        let pixel =
            particle_pixel_pipeline(material, &module.compiled, &entry.stage, &self.layouts);
        let pipeline = self.pso.get(&self.device, &self.store, &record, blocking)?;
        if let Some(record) = pixel {
            let pipe = StagePipe {
                compiled: compiled.clone(),
                pipeline: self.pso.get(&self.device, &self.store, &record, blocking)?,
            };
            module.particle_pixel.insert(id, pipe);
        }
        module.particle.insert(id, StagePipe { compiled, pipeline });
        Ok(())
    }

    /// Requests a Ui module's pipeline for one target format.
    fn add_ui_pipe(
        &mut self,
        material: &str,
        module: &mut Module,
        format: Format,
    ) -> Result<(), MaterialError> {
        if module.ui.iter().any(|(f, _)| *f == format) {
            return Ok(());
        }
        let record = ui_pipeline(material, &module.compiled, format);
        let blocking = !self.settings.uber_fallback;
        let pipeline = self.pso.get(&self.device, &self.store, &record, blocking)?;
        module.ui.push((format, pipeline));
        Ok(())
    }

    /// Completes a terrain module for one stage and requests its pipeline.
    fn add_terrain_pipe(
        &mut self,
        material: &str,
        module: &mut Module,
        id: TerrainStageId,
    ) -> Result<(), MaterialError> {
        if module.terrain.contains_key(&id) {
            return Ok(());
        }
        let Some(entry) = self.terrain_stages.get(id.0 as usize) else {
            return Ok(());
        };
        let compiled = Arc::new(terrain::stage_compiled(&module.compiled, &entry.stage));
        self.store.add(&compiled);
        let record = terrain_pipeline(material, &module.compiled, &entry.stage, &self.layouts);
        let blocking = !self.settings.uber_fallback;
        let pipeline = self.pso.get(&self.device, &self.store, &record, blocking)?;
        module.terrain.insert(id, StagePipe { compiled, pipeline });
        Ok(())
    }

    /// Completes a foliage module for one stage and requests its two pipelines.
    fn add_foliage_pipes(
        &mut self,
        material: &str,
        module: &mut Module,
        id: FoliageStageId,
    ) -> Result<(), MaterialError> {
        let Some(entry) = self.foliage_stages.get(id.0 as usize) else {
            return Ok(());
        };
        let stage = entry.stage.clone();
        let compiled = Arc::new(foliage::stage_compiled(&module.compiled, &stage));
        self.store.add(&compiled);
        let blocking = !self.settings.uber_fallback;
        for pass in FoliagePass::BOTH {
            if module.foliage.contains_key(&(id, pass)) {
                continue;
            }
            let record = foliage_pipeline(material, &module.compiled, &stage, pass, &self.layouts);
            let pipeline = self.pso.get(&self.device, &self.store, &record, blocking)?;
            module.foliage.insert(
                (id, pass),
                StagePipe {
                    compiled: compiled.clone(),
                    pipeline,
                },
            );
        }
        Ok(())
    }

    /// Compiles the module's resolve variant and requests its pipeline, when resolve is on and
    /// the module is a Surface one without it. A failure is kept on the module.
    fn add_resolve(&mut self, material: &str, module: &mut Module) {
        if !self.resolve
            || module.resolve.is_some()
            || module.compiled.domain != MaterialDomain::Surface
        {
            return;
        }
        let Some(entry) = self.materials.get(material) else {
            return;
        };
        let options = resolve_options(
            &self.settings,
            &self.includes,
            &self.shading_models.ids(),
            &module.compiled.switches,
        );
        let part = match entry.material.graph.compile(&options) {
            Ok(compiled) => {
                self.store.add(&compiled);
                let record = resolve_pipeline(material, &compiled, &self.layouts);
                let blocking = !self.settings.uber_fallback;
                match self.pso.get(&self.device, &self.store, &record, blocking) {
                    Ok(pipeline) => ResolvePart::Built {
                        compiled: Arc::new(compiled),
                        pipeline,
                    },
                    Err(err) => ResolvePart::Failed(vec![ShaderDiagnostic::error(err.to_string())]),
                }
            }
            Err(err) => {
                let mut diagnostics = err.diagnostics().to_vec();
                if diagnostics.is_empty() {
                    diagnostics.push(ShaderDiagnostic::error(err.to_string()));
                }
                ResolvePart::Failed(diagnostics)
            }
        };
        module.resolve = Some(part);
    }

    /// Compiles the module's `vt_residency` debug variant and requests its pipelines, while that
    /// view is on and the module is a Surface or Masked one sampling a virtual texture
    /// (REND-45): a G-buffer pipeline set for each cull state the module has, and the resolve
    /// pipeline when resolve is on. Fills in what is missing, so a cull state or resolve added
    /// later gets its variant too. Nothing is compiled while the view is off, so normal frames
    /// make no extra modules or pipelines.
    fn add_residency(&mut self, material: &str, module: &mut Module) {
        if !self.vt_residency
            || module.compiled.layout.virtual_textures == 0
            || !matches!(
                module.compiled.domain,
                MaterialDomain::Surface | MaterialDomain::Masked
            )
        {
            return;
        }
        let Some(graph) = self
            .materials
            .get(material)
            .map(|e| e.material.graph.clone())
        else {
            return;
        };
        let options = CompileOptions {
            vt_residency: true,
            ..self.compile_options(&module.compiled.switches)
        };
        let part = module.residency.get_or_insert_with(|| ResidencyPart {
            compiled: graph.compile(&options).ok().map(Arc::new),
            pipes: BTreeMap::new(),
            resolve: None,
        });
        let Some(compiled) = part.compiled.clone() else {
            return;
        };
        let culls: Vec<bool> = module
            .pipes
            .keys()
            .filter(|c| !part.pipes.contains_key(c))
            .copied()
            .collect();
        let wants_resolve = self.resolve
            && part.resolve.is_none()
            && module.compiled.domain == MaterialDomain::Surface;
        if culls.is_empty() && !wants_resolve {
            return;
        }
        self.store.add(&compiled);
        let blocking = !self.settings.uber_fallback;
        for two_sided in culls {
            let mut pipes = Vec::with_capacity(WINDING_BINS as usize);
            for bin in 0..WINDING_BINS {
                let record = record(material, &compiled, bin, two_sided, &self.layouts);
                match self.pso.get(&self.device, &self.store, &record, blocking) {
                    Ok(p) => pipes.push(p),
                    Err(err) => {
                        euc_rhi::report!("materials: {material}'s vt_residency variant: {err}");
                        return;
                    }
                }
            }
            part.pipes.insert(
                two_sided,
                either_side([pipes[0], pipes[1], pipes[2], pipes[3]]),
            );
        }
        if wants_resolve {
            let options = CompileOptions {
                vt_residency: true,
                ..resolve_options(
                    &self.settings,
                    &self.includes,
                    &self.shading_models.ids(),
                    &module.compiled.switches,
                )
            };
            if let Ok(resolved) = graph.compile(&options) {
                self.store.add(&resolved);
                let record = resolve_pipeline(material, &resolved, &self.layouts);
                part.resolve = self
                    .pso
                    .get(&self.device, &self.store, &record, blocking)
                    .ok();
            }
        }
    }

    /// Compiles the module's card-capture variant and requests its pipeline (LGT-43), when it
    /// is a Surface or Masked one without it. A failure is kept on the module.
    fn add_card_capture(&mut self, material: &str, module: &mut Module) {
        if module.card.is_some() || !card_capture_domain(module.compiled.domain) {
            return;
        }
        let Some(entry) = self.materials.get(material) else {
            return;
        };
        let options = CompileOptions {
            variant: ShaderVariant::CardCapture,
            ..self.compile_options(&module.compiled.switches)
        };
        let part = match entry.material.graph.compile(&options) {
            Ok(compiled) => {
                self.store.add(&compiled);
                let record = card_capture_pipeline(material, &compiled);
                let blocking = !self.settings.uber_fallback;
                match self.pso.get(&self.device, &self.store, &record, blocking) {
                    Ok(pipeline) => ResolvePart::Built {
                        compiled: Arc::new(compiled),
                        pipeline,
                    },
                    Err(err) => ResolvePart::Failed(vec![ShaderDiagnostic::error(err.to_string())]),
                }
            }
            Err(err) => {
                let mut diagnostics = err.diagnostics().to_vec();
                if diagnostics.is_empty() {
                    diagnostics.push(ShaderDiagnostic::error(err.to_string()));
                }
                ResolvePart::Failed(diagnostics)
            }
        };
        module.card = Some(part);
    }

    /// Publishes a [`CardCaptureDraw`] for each material the scene's card-capture requests name
    /// whose bound module's capture pipeline is ready, compiling the variant of those that have
    /// none yet. Nothing is compiled for a material nobody asked for.
    fn update_card_captures(&mut self, scene: &mut GpuScene) {
        self.frame_card.clear();
        let wanted = scene.card_capture_requests();
        if wanted.is_empty() {
            if !scene.card_capture_draws().is_empty() {
                scene.set_card_capture_draws(Vec::new());
            }
            return;
        }
        let mut targets: Vec<(String, MaterialId)> = Vec::new();
        for (name, entry) in &self.instances {
            if let Some(id) = entry.id.filter(|id| wanted.contains(id)) {
                targets.push((name.clone(), id));
            }
        }
        for (name, id) in targets {
            let entry = &self.instances[&name];
            let Some(bound) = &entry.bound else {
                continue;
            };
            let (serial, bind_group, written, two_sided) = (
                bound.serial,
                bound.bind_group,
                bound.written,
                entry.two_sided,
            );
            let (material, switches) = (entry.material.clone(), entry.switches.clone());
            // The bound module, active or pending.
            let Some(slot) = self
                .materials
                .get_mut(&material)
                .and_then(|m| m.slots.get_mut(&switches))
            else {
                continue;
            };
            let pending = slot.pending.as_ref().is_some_and(|m| m.serial == serial);
            let taken = if pending {
                slot.pending.take()
            } else if slot.active.as_ref().is_some_and(|m| m.serial == serial) {
                slot.active.take()
            } else {
                None
            };
            let Some(mut module) = taken else {
                continue;
            };
            if module.card.is_none() {
                self.add_card_capture(&material, &mut module);
                self.pso.touch();
            }
            let cache = self.device.pipeline_cache();
            let pipeline = match &module.card {
                Some(ResolvePart::Built { compiled, pipeline }) => match cache.status(*pipeline) {
                    PipelineStatus::Ready => Some(*pipeline),
                    PipelineStatus::Pending => None,
                    PipelineStatus::Failed => {
                        let message = cache
                            .error(*pipeline)
                            .unwrap_or_else(|| "pipeline failed".into());
                        let mut diagnostic = compiled.source_map.locate(&message);
                        if diagnostic.line.is_none() {
                            diagnostic.message = message;
                        }
                        module.card = Some(ResolvePart::Failed(vec![diagnostic]));
                        None
                    }
                },
                _ => None,
            };
            if let Some(slot) = self
                .materials
                .get_mut(&material)
                .and_then(|m| m.slots.get_mut(&switches))
            {
                if pending {
                    slot.pending = Some(module);
                } else {
                    slot.active = Some(module);
                }
            }
            if let Some(pipeline) = pipeline {
                self.frame_card.push(CardCaptureDraw {
                    material: id,
                    bind_group,
                    pipeline,
                    two_sided,
                    revision: written,
                });
            }
        }
        scene.set_card_capture_draws(self.frame_card.clone());
    }

    /// `Ready` when the instance's card-capture pipeline is ready (lighting asked for it),
    /// `Pending` while it compiles or before anyone asked, `Failed(diagnostics)` when its
    /// module or pipeline failed, `NoPass` for a domain without card capture (LGT-43).
    pub fn card_capture_status(&self, instance: &str) -> Option<InstanceStatus> {
        let entry = self.instances.get(instance)?;
        let material = self.materials.get(&entry.material)?;
        if !card_capture_domain(material.material.graph.domain) {
            return Some(InstanceStatus::NoPass);
        }
        let Some(module) = self.instance_module(entry) else {
            return Some(InstanceStatus::Pending);
        };
        Some(match &module.card {
            Some(ResolvePart::Built { pipeline, .. }) => {
                match self.device.pipeline_cache().status(*pipeline) {
                    PipelineStatus::Ready => InstanceStatus::Ready,
                    PipelineStatus::Pending => InstanceStatus::Pending,
                    PipelineStatus::Failed => InstanceStatus::Failed(Vec::new()),
                }
            }
            Some(ResolvePart::Failed(d)) => InstanceStatus::Failed(d.clone()),
            None => InstanceStatus::Pending,
        })
    }

    /// The card-capture module's WGSL for a permutation, once compiled (active first).
    pub fn card_capture_wgsl(
        &self,
        material: &str,
        switches: &BTreeMap<String, bool>,
    ) -> Option<String> {
        let slot = self.materials.get(material)?.slots.get(switches)?;
        [slot.active.as_ref(), slot.pending.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|m| match &m.card {
                Some(ResolvePart::Built { compiled, .. }) => Some(compiled.wgsl.clone()),
                _ => None,
            })
    }

    /// Whether any module compiled its card-capture variant: the manifest then lists one for
    /// every Surface and Masked permutation, as [`PsoCook::set_card_capture`] does.
    fn uses_card_capture(&self) -> bool {
        self.materials
            .values()
            .flat_map(|m| m.slots.values())
            .flat_map(|s| s.active.iter().chain(s.pending.iter()))
            .any(|m| m.card.is_some())
    }

    /// This frame's card-capture draws (LGT-43).
    pub fn frame_card_captures(&self) -> &[CardCaptureDraw] {
        &self.frame_card
    }

    /// Turns the `vt_residency` debug variants on or off (REND-45). On, every module that
    /// samples a virtual texture compiles its variant (now, or when it is built) and its
    /// instances draw with it once its pipelines are ready; their own pipelines draw until
    /// then. Off, instances draw with their own pipelines from the next frame; the variants
    /// are kept until their modules go.
    pub fn set_vt_residency(&mut self, on: bool) {
        if on == self.vt_residency {
            return;
        }
        self.vt_residency = on;
        if on {
            self.fill_residency();
        }
    }

    /// Adds what is missing of every module's `vt_residency` variant, while the view is on.
    fn fill_residency(&mut self) {
        if !self.vt_residency {
            return;
        }
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                else {
                    continue;
                };
                let taken = if pending {
                    slot.pending.take()
                } else {
                    slot.active.take()
                };
                let Some(mut module) = taken else {
                    continue;
                };
                self.add_residency(&material, &mut module);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
            }
        }
    }

    pub fn vt_residency(&self) -> bool {
        self.vt_residency
    }

    /// The `vt_residency` variant's G-buffer pipelines and resolve pipeline for an instance's
    /// bound module, while the view is on and they are ready (REND-45).
    fn residency_pipes(
        &self,
        entry: &InstanceEntry,
        two_sided: bool,
    ) -> Option<(BinPipelines, Option<PipelineHandle>)> {
        if !self.vt_residency {
            return None;
        }
        let bound = entry.bound.as_ref()?;
        let module = self.instance_module(entry)?;
        if module.serial != bound.serial {
            return None;
        }
        let part = module.residency.as_ref()?;
        let pipes = *part.pipes.get(&two_sided)?;
        if self.pipes_state(&pipes) != Ok(true) {
            return None;
        }
        let cache = self.device.pipeline_cache();
        let resolve = part
            .resolve
            .filter(|p| cache.status(*p) == PipelineStatus::Ready);
        Some((pipes, resolve))
    }

    /// The `vt_residency` variant's module text of a material's active module, once compiled.
    pub fn residency_wgsl(&self, material: &str) -> Option<String> {
        self.materials
            .get(material)?
            .slots
            .values()
            .find_map(|s| s.active.as_ref())?
            .residency
            .as_ref()?
            .compiled
            .as_ref()
            .map(|c| c.wgsl.clone())
    }

    /// Records resolve pipelines that failed to build on their modules, with the error located
    /// in the resolve module.
    fn settle_resolve(&mut self) {
        let cache = self.device.pipeline_cache();
        for material in self.materials.values_mut() {
            for slot in material.slots.values_mut() {
                for module in slot.active.iter_mut().chain(slot.pending.iter_mut()) {
                    let Some(ResolvePart::Built { compiled, pipeline }) = &module.resolve else {
                        continue;
                    };
                    if cache.status(*pipeline) != PipelineStatus::Failed {
                        continue;
                    }
                    let message = cache
                        .error(*pipeline)
                        .unwrap_or_else(|| "pipeline failed".into());
                    let mut diagnostic = compiled.source_map.locate(&message);
                    if diagnostic.line.is_none() {
                        diagnostic.message = message;
                    }
                    module.resolve = Some(ResolvePart::Failed(vec![diagnostic]));
                    self.pso.touch();
                }
            }
        }
    }

    /// Turns the visibility-buffer resolve on or off. On, every Surface module compiles a
    /// resolve variant now (or when it is built) and keeps its pipeline, and instances whose resolve pipeline is ready get
    /// `MATERIAL_FLAG_RESOLVED`. Off by default. REND-06 turns it on when the visibility-buffer
    /// pipeline runs; tests turn it on directly. Off clears the flags at the next frame
    /// boundary.
    pub fn set_resolve(&mut self, on: bool) {
        self.resolve = on;
        if !on {
            return;
        }
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            self.add_missing_resolves(&material, &switches);
        }
        // Residency variants made before resolve was on get their resolve pipelines.
        self.fill_residency();
    }

    pub fn resolve_enabled(&self) -> bool {
        self.resolve
    }

    /// The module an instance draws with: the bound one, else its slot's active one.
    fn instance_module(&self, entry: &InstanceEntry) -> Option<&Module> {
        let slot = self
            .materials
            .get(&entry.material)?
            .slots
            .get(&entry.switches)?;
        let serial = entry.bound.as_ref().map(|b| b.serial);
        [slot.active.as_ref(), slot.pending.as_ref()]
            .into_iter()
            .flatten()
            .find(|m| Some(m.serial) == serial)
            .or(slot.active.as_ref())
    }

    /// The resolve pipeline of an instance's bound module, when it is ready.
    fn ready_resolve(&self, entry: &InstanceEntry) -> Option<PipelineHandle> {
        if !self.resolve {
            return None;
        }
        let bound = entry.bound.as_ref()?;
        let module = self.instance_module(entry)?;
        if module.serial != bound.serial || module.compiled.domain != MaterialDomain::Surface {
            return None;
        }
        match &module.resolve {
            Some(ResolvePart::Built { pipeline, .. })
                if self.device.pipeline_cache().status(*pipeline) == PipelineStatus::Ready =>
            {
                Some(*pipeline)
            }
            _ => None,
        }
    }

    /// `Ready` when the instance's resolve pipeline is ready, `Pending` while it compiles,
    /// `Failed(diagnostics)` when its resolve module or pipeline failed (the raster path is
    /// unaffected), `NoPass` when resolve is off or the domain is not Surface.
    pub fn resolve_status(&self, instance: &str) -> Option<InstanceStatus> {
        let entry = self.instances.get(instance)?;
        let material = self.materials.get(&entry.material)?;
        if !self.resolve || material.material.graph.domain != MaterialDomain::Surface {
            return Some(InstanceStatus::NoPass);
        }
        let Some(module) = self.instance_module(entry) else {
            return Some(InstanceStatus::Pending);
        };
        Some(match &module.resolve {
            None => InstanceStatus::Pending,
            Some(ResolvePart::Failed(diagnostics)) => InstanceStatus::Failed(diagnostics.clone()),
            Some(ResolvePart::Built { compiled, pipeline }) => {
                let cache = self.device.pipeline_cache();
                match cache.status(*pipeline) {
                    PipelineStatus::Ready => InstanceStatus::Ready,
                    PipelineStatus::Pending => InstanceStatus::Pending,
                    PipelineStatus::Failed => InstanceStatus::Failed(vec![compiled
                        .source_map
                        .locate(&cache.error(*pipeline).unwrap_or_default())]),
                }
            }
        })
    }

    /// Warnings and errors of a material's resolve modules, sorted, without duplicates.
    pub fn resolve_diagnostics(&self, material: &str) -> Vec<ShaderDiagnostic> {
        let Some(entry) = self.materials.get(material) else {
            return Vec::new();
        };
        let cache = self.device.pipeline_cache();
        let mut out = Vec::new();
        for slot in entry.slots.values() {
            for module in slot.active.iter().chain(slot.pending.iter()) {
                match &module.resolve {
                    Some(ResolvePart::Failed(diagnostics)) => {
                        out.extend(diagnostics.iter().cloned())
                    }
                    Some(ResolvePart::Built { compiled, pipeline }) => {
                        out.extend(compiled.warnings.iter().cloned());
                        if cache.status(*pipeline) == PipelineStatus::Failed {
                            out.push(
                                compiled
                                    .source_map
                                    .locate(&cache.error(*pipeline).unwrap_or_default()),
                            );
                        }
                    }
                    None => {}
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The resolve module's WGSL for a permutation, once compiled (active first).
    pub fn resolve_wgsl(
        &self,
        material: &str,
        switches: &BTreeMap<String, bool>,
    ) -> Option<String> {
        let slot = self.materials.get(material)?.slots.get(switches)?;
        slot.active
            .iter()
            .chain(slot.pending.iter())
            .find_map(|m| match &m.resolve {
                Some(ResolvePart::Built { compiled, .. }) => Some(compiled.wgsl.clone()),
                _ => None,
            })
    }

    fn record(
        &self,
        material: &str,
        compiled: &CompiledGraph,
        bin: u32,
        two_sided: bool,
    ) -> PsoRecord {
        record(material, compiled, bin, two_sided, &self.layouts)
    }

    // ---------- Instances ----------

    /// Registers an instance that other instances may use as a parent. It is not drawn.
    pub fn define_instance(&mut self, instance: MaterialInstance) -> Result<(), MaterialError> {
        self.insert_instance(instance, None)
    }

    /// Adds an instance and gives it a renderer material for `InstanceDesc::material`. The
    /// renderer's default material draws it with fallback parameters until its pipelines are
    /// ready (with `mat.uber_fallback` off, they compile here and it draws from the next frame).
    pub fn add_instance(
        &mut self,
        scene: &mut GpuScene,
        instance: MaterialInstance,
    ) -> Result<MaterialId, MaterialError> {
        let resolved = self.resolve(&instance, true)?;
        let id = scene.add_material(fallback_params(&resolved.values));
        let translucent = self
            .materials
            .get(&resolved.material)
            .is_some_and(|m| m.material.graph.domain == MaterialDomain::Translucent);
        if translucent {
            // On the very next upload, so the G-buffer and shadow passes never draw it.
            scene.set_material_flags(id, MATERIAL_FLAG_TRANSLUCENT)?;
        }
        self.insert_instance(instance, Some(id))?;
        self.update_instances(scene, false)?;
        Ok(id)
    }

    /// Removes an instance at run time: its parameter block and bind group are freed and its
    /// renderer material goes back to the scene for reuse. Refused while another instance
    /// inherits from it or a scene instance still draws with it.
    pub fn remove_instance(
        &mut self,
        scene: &mut GpuScene,
        name: &str,
    ) -> Result<(), MaterialError> {
        let entry = self
            .instances
            .get(name)
            .ok_or_else(|| MaterialError::Unknown(name.into()))?;
        if let Some(child) = self.instances.values().find(|i| i.def.parent == name) {
            return Err(MaterialError::InUse {
                name: name.into(),
                by: child.def.name.clone(),
            });
        }
        if entry.id.is_some_and(|id| self.decals.uses(id)) {
            return Err(MaterialError::InUse {
                name: name.into(),
                by: "a decal".into(),
            });
        }
        let particle = self
            .materials
            .get(&entry.material)
            .is_some_and(|m| m.material.graph.domain.is_caller_drawn());
        if let Some(id) = entry.id {
            scene
                .remove_material(id)
                .map_err(|_| MaterialError::InUse {
                    name: name.into(),
                    by: "an instance in the scene".into(),
                })?;
        }
        self.pso.touch();
        if let Some(bound) = self.instances.remove(name).and_then(|entry| entry.bound) {
            // This frame's draws must not name the freed bind group.
            self.frame_draws
                .retain(|draw| draw.bind_group != bound.bind_group);
            self.frame_shadow
                .retain(|draw| draw.bind_group != bound.bind_group);
            if self
                .frame_translucent
                .iter()
                .any(|draw| draw.bind_group == bound.bind_group)
            {
                self.frame_translucent
                    .retain(|draw| draw.bind_group != bound.bind_group);
                scene.set_translucent_draws(self.frame_translucent.clone());
            }
            self.frame_decals
                .retain(|run| run.bind_group != bound.bind_group);
            if particle {
                self.released.push((bound.block, bound.bind_group));
            } else {
                self.blocks.release(bound.block);
                self.device.destroy_bind_group(bound.bind_group);
            }
        }
        Ok(())
    }

    /// Removes a material at run time, with its compiled modules. Refused while an instance uses
    /// it; remove those first.
    pub fn remove_material(&mut self, name: &str) -> Result<(), MaterialError> {
        if !self.materials.contains_key(name) {
            return Err(MaterialError::Unknown(name.into()));
        }
        if let Some(user) = self
            .instances
            .values()
            .find(|i| i.material == name || i.def.parent == name)
        {
            return Err(MaterialError::InUse {
                name: name.into(),
                by: user.def.name.clone(),
            });
        }
        self.materials.remove(name);
        self.pso.touch();
        Ok(())
    }

    fn insert_instance(
        &mut self,
        instance: MaterialInstance,
        id: Option<MaterialId>,
    ) -> Result<(), MaterialError> {
        if self.instances.contains_key(&instance.name)
            || self.materials.contains_key(&instance.name)
        {
            return Err(MaterialError::Duplicate(instance.name));
        }
        let resolved = self.resolve(&instance, true)?;
        self.instances.insert(
            instance.name.clone(),
            InstanceEntry {
                def: instance,
                id,
                material: resolved.material,
                switches: resolved.switches,
                two_sided: resolved.two_sided,
                keep_normal: resolved.keep_normal,
                light_through: resolved.light_through,
                fog: resolved.fog,
                weather: resolved.weather,
                values: resolved.values,
                warnings: resolved.warnings,
                bound: None,
                dirty: true,
                rebind: false,
            },
        );
        Ok(())
    }

    /// Sets one parameter of an instance. It reaches the GPU at the next frame boundary.
    pub fn set_parameter(
        &mut self,
        instance: &str,
        name: &str,
        value: ParameterValue,
    ) -> Result<(), MaterialError> {
        let entry = self
            .instances
            .get(instance)
            .ok_or_else(|| MaterialError::Unknown(instance.into()))?;
        let material = &self
            .materials
            .get(&entry.material)
            .ok_or_else(|| MaterialError::Unknown(entry.material.clone()))?
            .material;
        let mut values = entry.values.clone();
        values.set(&material.graph.parameters, name, value.clone())?;
        let mut def = entry.def.clone();
        def.overrides.insert(name.into(), value);
        if let Some(entry) = self.instances.get_mut(instance) {
            entry.values = values;
            entry.def = def;
            entry.dirty = true;
            entry.rebind |= matches!(
                entry.values.get(name),
                Some(
                    ParameterValue::Texture(_)
                        | ParameterValue::Sampler(_)
                        | ParameterValue::VirtualTexture(_)
                )
            );
        }
        // Children inherit the change.
        self.reresolve_children(instance);
        Ok(())
    }

    /// Sets a static switch of an instance: it moves to that permutation's module.
    pub fn set_static_switch(
        &mut self,
        instance: &str,
        name: &str,
        on: bool,
    ) -> Result<(), MaterialError> {
        let mut def = self
            .instances
            .get(instance)
            .ok_or_else(|| MaterialError::Unknown(instance.into()))?
            .def
            .clone();
        def.static_switches.insert(name.into(), on);
        let resolved = self.resolve(&def, true)?;
        if let Some(entry) = self.instances.get_mut(instance) {
            entry.def = def;
            entry.switches = resolved.switches;
            entry.dirty = true;
        }
        self.reresolve_children(instance);
        Ok(())
    }

    pub fn instance(&self, name: &str) -> Option<&MaterialInstance> {
        self.instances.get(name).map(|i| &i.def)
    }

    /// The renderer material of a placed instance.
    pub fn material_id(&self, instance: &str) -> Option<MaterialId> {
        self.instances.get(instance).and_then(|i| i.id)
    }

    /// The instance's resolved parameter values.
    pub fn values(&self, instance: &str) -> Option<&ParameterBlock> {
        self.instances.get(instance).map(|i| &i.values)
    }

    /// Notes from resolving the instance, such as a texture that is not loaded.
    pub fn warnings(&self, instance: &str) -> &[String] {
        self.instances
            .get(instance)
            .map(|i| i.warnings.as_slice())
            .unwrap_or(&[])
    }

    pub fn status(&self, instance: &str) -> Option<InstanceStatus> {
        let entry = self.instances.get(instance)?;
        let material = self.materials.get(&entry.material)?;
        let domain = material.material.graph.domain;
        if !domain.is_drawn()
            || (domain == MaterialDomain::Particle && self.stages.is_empty())
            || (domain == MaterialDomain::Terrain && self.terrain_stages.is_empty())
            || (domain == MaterialDomain::Ui && self.ui_targets.is_empty())
            || (domain == MaterialDomain::Volume && self.volume_stages.is_empty())
            || (domain == MaterialDomain::Foliage && self.foliage_stages.is_empty())
        {
            return Some(InstanceStatus::NoPass);
        }
        if entry.bound.is_some() {
            if (domain.is_staged() || domain == MaterialDomain::Ui)
                && let Some(module) = self.instance_module(entry)
            {
                let pipes: Vec<PipelineHandle> = module
                    .particle
                    .values()
                    .chain(module.particle_pixel.values())
                    .chain(module.terrain.values())
                    .chain(module.volume.values())
                    .chain(module.foliage.values())
                    .map(|p| p.pipeline)
                    .chain(module.ui.iter().map(|(_, p)| *p))
                    .collect();
                return Some(match self.pipes_state(&pipes) {
                    Ok(true) => InstanceStatus::Ready,
                    Ok(false) => InstanceStatus::Pending,
                    Err(message) => {
                        InstanceStatus::Failed(vec![module.locate(&self.device, &message)])
                    }
                });
            }
            return Some(InstanceStatus::Ready);
        }
        let slot = material.slots.get(&entry.switches);
        if slot.is_some_and(|s| s.active.is_none() && s.pending.is_none()) {
            return Some(InstanceStatus::Failed(material.diagnostics.clone()));
        }
        Some(InstanceStatus::Pending)
    }

    fn resolve(
        &self,
        instance: &MaterialInstance,
        strict: bool,
    ) -> Result<Resolved, MaterialError> {
        let mut resolved = resolve_chain(
            instance,
            |name| self.materials.get(name).map(|m| &m.material),
            |name| self.instances.get(name).map(|i| &i.def),
            strict,
        )?;
        for (name, value) in &resolved.values.values {
            if let ParameterValue::Texture(TextureRef::Named(texture)) = value
                && !self.textures.contains_key(texture)
            {
                resolved.warnings.push(format!(
                    "{name}: texture {texture} is not loaded; its default is drawn"
                ));
            }
        }
        Ok(resolved)
    }

    fn reresolve(&mut self, name: &str) {
        let Some(def) = self.instances.get(name).map(|i| i.def.clone()) else {
            return;
        };
        if let Ok(resolved) = self.resolve(&def, false)
            && let Some(entry) = self.instances.get_mut(name)
        {
            entry.material = resolved.material;
            entry.switches = resolved.switches;
            entry.two_sided = resolved.two_sided;
            entry.keep_normal = resolved.keep_normal;
            entry.light_through = resolved.light_through;
            entry.fog = resolved.fog;
            entry.weather = resolved.weather;
            entry.values = resolved.values;
            entry.warnings = resolved.warnings;
            entry.dirty = true;
            entry.rebind = true;
        }
    }

    fn reresolve_children(&mut self, parent: &str) {
        let mut queue = vec![parent.to_string()];
        let mut depth = 0;
        while !queue.is_empty() && depth < MAX_INSTANCE_DEPTH {
            let children: Vec<String> = self
                .instances
                .iter()
                .filter(|(_, i)| queue.contains(&i.def.parent))
                .map(|(n, _)| n.clone())
                .collect();
            for child in &children {
                self.reresolve(child);
            }
            queue = children;
            depth += 1;
        }
    }

    // ---------- Textures and samplers ----------

    /// Registers a texture under a name instances refer to.
    pub fn add_texture(&mut self, name: impl Into<String>, texture: Texture) {
        self.textures.insert(name.into(), texture);
        self.refresh_textures();
    }

    /// Uploads RGBA8 texels and registers the texture. `srgb` for colour data. It builds a
    /// plain mip chain: upload an alpha-cut (`PbrAlphaMode::Mask`) card's texture with
    /// [`Self::upload_texture_with`] and `TextureOptions::masked(cutoff)` so it keeps its
    /// coverage in the distance, and a normal map with `TextureOptions::normal_map()`.
    pub fn upload_texture(
        &mut self,
        name: impl Into<String>,
        width: u32,
        height: u32,
        rgba8: &[u8],
        srgb: bool,
    ) -> Result<Texture, MaterialError> {
        self.upload_texture_with(name, width, height, rgba8, srgb, TextureOptions::default())
    }

    /// [`Self::upload_texture`] with options: no mip chain for UI or pixel art, a
    /// renormalised chain for a normal map, or a chain that keeps an alpha-tested texture's
    /// coverage at its cutoff.
    pub fn upload_texture_with(
        &mut self,
        name: impl Into<String>,
        width: u32,
        height: u32,
        rgba8: &[u8],
        srgb: bool,
        options: TextureOptions,
    ) -> Result<Texture, MaterialError> {
        let name = name.into();
        let texture = self.create_texture(
            &format!("materials.{name}"),
            width,
            height,
            rgba8,
            srgb,
            options,
        )?;
        if let Some(old) = self.textures.insert(name, texture) {
            self.device.destroy_texture(old);
        }
        self.refresh_textures();
        Ok(texture)
    }

    fn refresh_textures(&mut self) {
        let names: Vec<String> = self.instances.keys().cloned().collect();
        for name in names {
            self.reresolve(&name);
        }
    }

    fn create_texture(
        &self,
        label: &str,
        width: u32,
        height: u32,
        rgba8: &[u8],
        srgb: bool,
        options: TextureOptions,
    ) -> Result<Texture, MaterialError> {
        if width == 0
            || height == 0
            || rgba8.len() as u64 != u64::from(width) * u64::from(height) * 4
        {
            return Err(MaterialError::Format(format!(
                "{label}: {} bytes is not {width}x{height} RGBA8",
                rgba8.len()
            )));
        }
        let format = if srgb {
            Format::Rgba8UnormSrgb
        } else {
            Format::Rgba8Unorm
        };
        let levels = crate::mips::mip_chain(rgba8, width, height, srgb, options);
        let texture = self.device.create_texture(
            &TextureDesc::d2(
                label,
                width,
                height,
                format,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_mips(levels.len() as u16),
        )?;
        for (mip, level) in levels.iter().enumerate() {
            let (w, h) = ((width >> mip).max(1), (height >> mip).max(1));
            self.device.write_texture(
                texture,
                &TextureRegion {
                    mip: mip as u32,
                    ..TextureRegion::full(w, h)
                },
                level,
                Some(w * 4),
            )?;
        }
        Ok(texture)
    }

    fn texture(&self, value: Option<&ParameterValue>) -> Texture {
        let white = self.builtin[&BuiltinTexture::White];
        match value {
            Some(ParameterValue::Texture(TextureRef::Builtin(b))) => {
                self.builtin.get(b).copied().unwrap_or(white)
            }
            Some(ParameterValue::Texture(TextureRef::Named(name))) => {
                self.textures.get(name).copied().unwrap_or(white)
            }
            _ => white,
        }
    }

    fn sampler(&mut self, value: SamplerValue) -> Result<Sampler, MaterialError> {
        if let Some(sampler) = self.samplers.get(&value) {
            return Ok(*sampler);
        }
        let filter = match value.filter {
            SamplerFilter::Nearest => FilterMode::Nearest,
            SamplerFilter::Linear => FilterMode::Linear,
        };
        let desc = SamplerDesc {
            label: "materials.sampler".into(),
            mag_filter: filter,
            min_filter: filter,
            mip_filter: filter,
            address: match value.address {
                SamplerAddress::Repeat => AddressMode::Repeat,
                SamplerAddress::Clamp => AddressMode::ClampToEdge,
                SamplerAddress::Mirror => AddressMode::MirrorRepeat,
            },
            // Anisotropy needs linear filtering.
            anisotropy: if filter == FilterMode::Linear {
                u16::from(value.anisotropy.clamp(1, 16))
            } else {
                1
            },
            ..SamplerDesc::default()
        };
        let sampler = self.device.create_sampler(&desc)?;
        self.samplers.insert(value, sampler);
        Ok(sampler)
    }

    // ---------- The frame boundary ----------

    /// Runs at the start of each frame, after the scene upload: polls watched files (with
    /// `mat.hot_reload`), swaps in modules whose pipelines are ready, writes changed parameter
    /// blocks, and decides which instances draw this frame.
    ///
    /// An instance draws with its own pipelines only when `MATERIAL_FLAG_FEATURE_DRAWN` is
    /// already on the GPU (it was set before this frame's upload); otherwise the renderer's
    /// G-buffer pass drew it this frame, and the flag set now reaches the GPU next frame.
    pub fn begin_frame(&mut self, scene: &mut GpuScene) -> Result<(), MaterialError> {
        for (block, bind_group) in self.released.drain(..) {
            self.blocks.release(block);
            self.device.destroy_bind_group(bind_group);
        }
        self.particle_fallbacks = 0;
        self.terrain_fallbacks = 0;
        self.volume_fallbacks = 0;
        self.foliage_fallbacks = 0;
        self.post_counts = [0; 2];
        self.ui_counts = [0; 2];
        if self.settings.hot_reload {
            self.poll_files();
        }
        self.settle_pending();
        self.check_stage_fallbacks();
        self.shading_models.publish(scene);
        self.follow_virtual_textures();
        self.update_instances(scene, true)?;
        self.update_decals(scene.origin())?;
        if self.pso.epoch != self.pso.swept {
            self.sweep_pipelines();
        }
        Ok(())
    }

    /// Gives back every module pipeline that no module (active, pending or its resolve part)
    /// and no bound instance uses any more, so hot reload and material changes do not grow the
    /// device's pipeline cache (RHI-25). This frame's draws were built from those, so nothing
    /// recorded after this frame boundary binds a released pipeline, and the RHI keeps each
    /// one until the frames that bound it have completed. Runs only after something changed:
    /// a steady frame does not allocate for it.
    fn sweep_pipelines(&mut self) -> usize {
        let mut keep: HashSet<PipelineHandle> = HashSet::new();
        for slot in self.materials.values().flat_map(|m| m.slots.values()) {
            for module in slot.active.iter().chain(slot.pending.iter()) {
                keep.extend(module.all_pipes());
                if let Some(ResolvePart::Built { pipeline, .. }) = &module.resolve {
                    keep.insert(*pipeline);
                }
                if let Some(part) = &module.residency {
                    keep.extend(part.all_pipes());
                }
                if let Some(ResolvePart::Built { pipeline, .. }) = &module.card {
                    keep.insert(*pipeline);
                }
            }
        }
        for bound in self.instances.values().filter_map(|i| i.bound.as_ref()) {
            keep.extend(bound.pipes.iter().flatten());
            keep.extend(bound.back.iter().flatten());
            keep.extend(bound.shadow.iter().flatten());
        }
        keep.extend(self.frame_decals.iter().map(|run| run.pipeline));
        keep.extend(self.decal_targets.values().filter_map(|t| match t {
            DecalTarget::Ready { pipeline, .. } => Some(*pipeline),
            _ => None,
        }));
        for stage in &self.stages {
            keep.extend(stage.fallbacks());
        }
        self.pso.sweep(&self.device, &keep)
    }

    /// The draws [`Self::begin_frame`] chose for this frame.
    pub fn frame_draws(&self) -> &[MaterialDraw] {
        &self.frame_draws
    }

    // ---------- Decals ----------

    /// The decal table this runtime's feature draws. Cloning shares it.
    pub fn decals(&self) -> Decals {
        self.decals.clone()
    }

    /// This frame's decal runs, in draw order, from [`Self::begin_frame`].
    pub fn frame_decals(&self) -> &[DecalRun] {
        &self.frame_decals
    }

    /// The decal records and draw order the runs index, once a frame has uploaded them.
    pub fn decal_buffers(&self) -> Option<DecalBuffers> {
        self.decal_gpu.as_ref().map(|g| DecalBuffers {
            records: g.records,
            order: g.order,
        })
    }

    /// Uploads the decal table's changes and builds this frame's runs.
    fn update_decals(&mut self, origin: WorldPos) -> Result<(), MaterialError> {
        let decals = self.decals.clone();
        let mut table = decals.lock();
        let slots = table.slot_count() as u32;
        if self.decal_gpu.as_ref().is_none_or(|g| g.capacity < slots) {
            let mut capacity = self
                .decal_gpu
                .as_ref()
                .map_or(DECAL_START_CAPACITY, |g| g.capacity);
            while capacity < slots {
                capacity *= 2;
            }
            let records = self.device.create_buffer(&BufferDesc::new(
                "materials.decal.records",
                u64::from(capacity) * DECAL_RECORD_BYTES,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            let order = self.device.create_buffer(&BufferDesc::new(
                "materials.decal.order",
                u64::from(capacity) * 4,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            if let Some(old) = self.decal_gpu.take() {
                self.device.destroy_buffer(old.records);
                self.device.destroy_buffer(old.order);
            }
            self.decal_gpu = Some(DecalGpu {
                records,
                order,
                capacity,
                origin,
                needs_full: true,
                order_slots: Vec::new(),
            });
            table.order_dirty = true;
        }
        let Some(gpu) = self.decal_gpu.as_mut() else {
            return Ok(());
        };
        let records = gpu.records;
        let device = &self.device;
        if gpu.origin != origin {
            gpu.needs_full = true;
        }
        sync_decal_records(&mut table, &mut gpu.needs_full, origin, |offset, bytes| {
            device.write_buffer(records, offset, bytes)
        })?;
        if table.order_dirty {
            gpu.order_slots = table.order();
            if !gpu.order_slots.is_empty() {
                let bytes: Vec<u8> = gpu
                    .order_slots
                    .iter()
                    .flat_map(|slot| slot.to_le_bytes())
                    .collect();
                self.device.write_buffer(gpu.order, 0, &bytes)?;
            }
            table.order_dirty = false;
        }
        gpu.origin = origin;
        // Each instance's state, then runs of consecutive entries with the same ready
        // Decal-domain instance, in lists kept from the last frame (REND-30).
        let targets = &mut self.decal_targets;
        targets.clear();
        for instance in self.instances.values() {
            let Some(id) = instance.id else { continue };
            let material = self
                .materials
                .get(&instance.material)
                .filter(|m| m.material.graph.domain == MaterialDomain::Decal);
            let ready = instance
                .bound
                .as_ref()
                .and_then(|b| Some((b.bind_group, b.pipes?)));
            let target = match (material, ready) {
                (None, _) => DecalTarget::Invalid,
                (Some(material), Some((bind_group, pipes))) => DecalTarget::Ready {
                    pipeline: pipes[0],
                    bind_group,
                    needs_merge: material.material.decal.channels.needs_merge(),
                },
                (Some(_), None) => DecalTarget::Pending,
            };
            targets.insert(id, target);
        }
        let runs = &mut self.frame_decals;
        runs.clear();
        let (mut pending, mut invalid) = (0, 0);
        for (position, slot) in gpu.order_slots.iter().enumerate() {
            let Some(desc) = table.desc_at(*slot) else {
                continue;
            };
            let (pipeline, bind_group, needs_merge) = match targets.get(&desc.material) {
                Some(&DecalTarget::Ready {
                    pipeline,
                    bind_group,
                    needs_merge,
                }) => (pipeline, bind_group, needs_merge),
                Some(DecalTarget::Pending) => {
                    pending += 1;
                    continue;
                }
                Some(DecalTarget::Invalid) | None => {
                    invalid += 1;
                    continue;
                }
            };
            let position = position as u32;
            match runs.last_mut() {
                Some(run) if run.bind_group == bind_group && run.first + run.count == position => {
                    run.count += 1;
                }
                _ => runs.push(DecalRun {
                    pipeline,
                    bind_group,
                    first: position,
                    count: 1,
                    needs_merge,
                }),
            }
        }
        let drawn = runs.iter().map(|r| r.count).sum();
        drop(table);
        self.decal_counts = [drawn, pending, invalid];
        Ok(())
    }

    // ---------- Particles ----------

    /// Registers a stage and compiles the `standard.particle` fallback for it, blocking. Starts
    /// compiling every Particle-domain module's pipeline for the stage. A fallback that does not
    /// compile is an error with its diagnostics, and the stage is not registered.
    pub fn add_particle_stage(
        &mut self,
        stage: ParticleVertexStage,
    ) -> Result<ParticleStageId, MaterialError> {
        stage.check()?;
        if self.particle_stage(&stage.name).is_some() {
            return Err(MaterialError::Format(format!(
                "particle stage {} is registered already",
                stage.name
            )));
        }
        if self.particle_fallback.is_none() {
            let material = standard_particle_material();
            let compiled = material
                .graph
                .compile(&self.compile_options(&BTreeMap::new()))?;
            self.store.add(&compiled);
            let layout = self
                .device
                .create_bind_group_layout(&material_layout_desc(&compiled.layout))?;
            self.particle_fallback = Some(ParticleFallback {
                compiled: Arc::new(compiled),
                layout,
                values: ParameterBlock::defaults(&material.graph.parameters),
                groups: BTreeMap::new(),
            });
        }
        let Some(base) = self.particle_fallback.as_ref().map(|f| f.compiled.clone()) else {
            return Err(MaterialError::Unknown(crate::STANDARD_PARTICLE.into()));
        };
        let compiled = Arc::new(stage_compiled(&base, &stage));
        self.store.add(&compiled);
        // The unlit fallback, the lit one for a stage with a lit entry and the two volume ones
        // for a stage with volume entries; all blocking.
        let mut pipelines = Vec::with_capacity(4);
        for record in fallback_records(&base, &stage, &self.layouts) {
            let pipeline = self
                .pso
                .get_pinned(&self.device, &self.store, &record, true)?;
            let cache = self.device.pipeline_cache();
            if cache.status(pipeline) == PipelineStatus::Failed {
                let message = cache
                    .error(pipeline)
                    .unwrap_or_else(|| "pipeline failed".into());
                let mut diagnostic = compiled.source_map.locate(&message);
                if diagnostic.line.is_none() {
                    diagnostic.message = message;
                }
                pipelines.push(pipeline);
                self.refuse_pinned(&pipelines);
                return Err(MaterialError::from_diagnostics(vec![diagnostic]));
            }
            pipelines.push(pipeline);
        }
        let id = ParticleStageId(self.stages.len() as u32);
        let mut rest = pipelines[1..].iter().copied();
        let lit_fallback = stage.lit_entry.as_ref().and_then(|_| rest.next());
        let volume_fallbacks = match stage.volume_entries {
            Some(_) => rest.next().zip(rest.next()).map(|(a, b)| [a, b]),
            None => None,
        };
        self.stages.push(StageEntry {
            stage,
            fallback: StagePipe {
                compiled,
                pipeline: pipelines[0],
            },
            lit_fallback,
            volume_fallbacks,
        });
        self.watch_stage(StageKind::Particle, id.0 as usize);
        // Every particle module gets the stage's pipeline.
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .filter(|(_, m)| m.material.graph.domain == MaterialDomain::Particle)
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                    .and_then(|s| {
                        if pending {
                            s.pending.take()
                        } else {
                            s.active.take()
                        }
                    })
                else {
                    continue;
                };
                let result = self.add_stage_pipe(&material, &mut module, id);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
                result?;
            }
        }
        Ok(id)
    }

    pub fn particle_stage(&self, name: &str) -> Option<ParticleStageId> {
        self.stages
            .iter()
            .position(|s| s.stage.name == name)
            .map(|i| ParticleStageId(i as u32))
    }

    /// The pipeline and group 3 for `material` (a Particle-domain instance's `MaterialId`)
    /// drawn with `stage`, valid until the next `begin_frame`. Call it every frame. While the
    /// instance's own pipeline compiles, or when it failed, it is the `standard.particle`
    /// fallback with the instance's lighting and blend options (`mat.uber_fallback`), or `None`:
    /// for a Lit instance the stage's lit fallback when it has a lit entry. `inputs` names the
    /// group 2 the pipeline binds.
    ///
    /// `allow_per_pixel` (VFX-17): a LitPerPixel instance on a stage with a pixel part draws
    /// with its per-pixel pipeline when true and its per-vertex one when false. Both compile
    /// with the material, so the caller may change its mind any frame. Other instances and
    /// stages ignore it, and a fallback is always lit per vertex.
    pub fn particle_draw(
        &mut self,
        material: MaterialId,
        stage: ParticleStageId,
        allow_per_pixel: bool,
    ) -> Option<ParticleDraw> {
        let stage_entry = self.stages.get(stage.0 as usize)?;
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::Particle {
            return None;
        }
        let inputs = ParticleInputs::of(m.material.particle.lighting, &stage_entry.stage);
        let fallback_pipeline = stage_entry.fallback_for(m.material.particle.lighting)?;
        if self.refused.contains(&fallback_pipeline) {
            return None;
        }
        let options = option_bits(m.material.particle);
        if let Some(bound) = &entry.bound
            && let Some(module) = self.instance_module(entry)
            && module.serial == bound.serial
        {
            let pixel = module
                .particle_pixel
                .get(&stage)
                .filter(|_| allow_per_pixel);
            if let Some(pipe) = pixel.or_else(|| module.particle.get(&stage))
                && self.device.pipeline_cache().status(pipe.pipeline) == PipelineStatus::Ready
            {
                return Some(ParticleDraw {
                    pipeline: pipe.pipeline,
                    bind_group: bound.bind_group,
                    fallback: false,
                    inputs: if pixel.is_some() {
                        ParticleInputs::ForwardLit
                    } else {
                        inputs
                    },
                    per_pixel: pixel.is_some(),
                });
            }
        }
        if !self.settings.uber_fallback {
            return None;
        }
        let bind_group = self.fallback_group(options).ok()?;
        self.particle_fallbacks += 1;
        Some(ParticleDraw {
            pipeline: fallback_pipeline,
            bind_group,
            fallback: true,
            inputs,
            per_pixel: false,
        })
    }

    /// The fallback's group 3 for a set of option bits, made the first time it is asked for.
    fn fallback_group(&mut self, options: u32) -> Result<BindGroup, MaterialError> {
        let Some(fallback) = &self.particle_fallback else {
            return Err(MaterialError::Unknown(crate::STANDARD_PARTICLE.into()));
        };
        if let Some((_, group)) = fallback.groups.get(&options) {
            return Ok(*group);
        }
        let (compiled, layout, values) = (
            fallback.compiled.clone(),
            fallback.layout,
            fallback.values.clone(),
        );
        let debug = if self.settings.debug_bins {
            DEBUG_BINS_FLAG
        } else {
            0
        };
        let bytes = self.block_bytes(MaterialId(0), 0, debug | options, 0, &compiled, &values);
        let size = bytes.len() as u64;
        let block = self
            .blocks
            .alloc(size)
            .ok_or(MaterialError::ParameterBufferFull(
                self.settings.param_buffer_bytes(),
            ))?;
        self.device
            .write_buffer(self.param_buffer, block.offset, &bytes)?;
        let group = self.make_group(
            "materials.fallback.particle",
            layout,
            block,
            size,
            &compiled,
            &values,
        )?;
        if let Some(fallback) = &mut self.particle_fallback {
            fallback.groups.insert(options, (block, group));
        }
        Ok(group)
    }

    // ---------- Post-process ----------

    /// The pipeline and group 3 to draw the PostProcess instance `material` with this frame,
    /// valid until the next `begin_frame`. `None` while its pipeline compiles or after it
    /// failed (counted in `post_pending`; the caller draws nothing for it, which is the image a
    /// pass-through would draw), and when the id names no PostProcess instance.
    pub fn post_draw(&mut self, material: MaterialId) -> Option<PostDraw> {
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::PostProcess {
            return None;
        }
        // Bound means the module's post pipeline was ready when the instance bound to it.
        let Some(Bound {
            pipes: Some(pipes),
            bind_group,
            ..
        }) = &entry.bound
        else {
            self.post_counts[1] += 1;
            return None;
        };
        let draw = PostDraw {
            pipeline: pipes[0],
            bind_group: *bind_group,
        };
        self.post_counts[0] += 1;
        Some(draw)
    }

    // ---------- Volume ----------

    /// Completes a volume module for one stage and requests its pipeline.
    fn add_volume_pipe(
        &mut self,
        material: &str,
        module: &mut Module,
        id: VolumeStageId,
    ) -> Result<(), MaterialError> {
        if module.volume.contains_key(&id) {
            return Ok(());
        }
        let Some(entry) = self.volume_stages.get(id.0 as usize) else {
            return Ok(());
        };
        let compiled = Arc::new(volume::stage_compiled(&module.compiled, &entry.stage));
        self.store.add(&compiled);
        let record = volume_pipeline(material, &module.compiled, &entry.stage, &self.layouts);
        let blocking = !self.settings.uber_fallback;
        let pipeline = self.pso.get(&self.device, &self.store, &record, blocking)?;
        module.volume.insert(id, StagePipe { compiled, pipeline });
        Ok(())
    }

    /// Registers a stage and compiles the `standard.volume` pipeline for it, blocking. Starts
    /// compiling every Volume-domain module's pipeline for the stage. A standard pipeline that
    /// does not compile is an error with its diagnostics, and the stage is not registered.
    pub fn add_volume_stage(&mut self, stage: VolumeStage) -> Result<VolumeStageId, MaterialError> {
        stage.check()?;
        if self.volume_stage(&stage.name).is_some() {
            return Err(MaterialError::Format(format!(
                "volume stage {} is registered already",
                stage.name
            )));
        }
        if self.volume_standard.is_none() {
            let material = standard_volume_material();
            let compiled = material
                .graph
                .compile(&self.compile_options(&BTreeMap::new()))?;
            self.store.add(&compiled);
            let layout = self
                .device
                .create_bind_group_layout(&volume_material_layout_desc(&compiled.layout))?;
            self.volume_standard = Some(VolumeStandard {
                compiled: Arc::new(compiled),
                layout,
                values: ParameterBlock::defaults(&material.graph.parameters),
                group: None,
            });
        }
        let Some(base) = self.volume_standard.as_ref().map(|f| f.compiled.clone()) else {
            return Err(MaterialError::Unknown(crate::STANDARD_VOLUME.into()));
        };
        let compiled = Arc::new(volume::stage_compiled(&base, &stage));
        self.store.add(&compiled);
        let record = volume_standard_record(&base, &stage, &self.layouts);
        let pipeline = self
            .pso
            .get_pinned(&self.device, &self.store, &record, true)?;
        let cache = self.device.pipeline_cache();
        if cache.status(pipeline) == PipelineStatus::Failed {
            let message = cache
                .error(pipeline)
                .unwrap_or_else(|| "pipeline failed".into());
            let mut diagnostic = compiled.source_map.locate(&message);
            if diagnostic.line.is_none() {
                diagnostic.message = message;
            }
            self.refuse_pinned(&[pipeline]);
            return Err(MaterialError::from_diagnostics(vec![diagnostic]));
        }
        let id = VolumeStageId(self.volume_stages.len() as u32);
        self.volume_stages.push(VolumeStageEntry {
            stage,
            standard: StagePipe { compiled, pipeline },
        });
        self.watch_stage(StageKind::Volume, id.0 as usize);
        // Every volume module gets the stage's pipeline.
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .filter(|(_, m)| m.material.graph.domain == MaterialDomain::Volume)
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                    .and_then(|s| {
                        if pending {
                            s.pending.take()
                        } else {
                            s.active.take()
                        }
                    })
                else {
                    continue;
                };
                let result = self.add_volume_pipe(&material, &mut module, id);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
                result?;
            }
        }
        Ok(id)
    }

    pub fn volume_stage(&self, name: &str) -> Option<VolumeStageId> {
        self.volume_stages
            .iter()
            .position(|s| s.stage.name == name)
            .map(|i| VolumeStageId(i as u32))
    }

    /// The pipeline and group 3 to draw volume with `stage` this frame, valid until the next
    /// `begin_frame`. Call it every frame. `material` is a Volume-domain instance's
    /// `MaterialId`, or `None` for `standard.volume` with its default parameters. While the
    /// instance's own pipeline compiles, or when it failed, the draw is `standard.volume`
    /// with `fallback: true` (`mat.uber_fallback`), or `None`. `None` too for an id that names
    /// no Volume-domain instance.
    pub fn volume_dispatch(
        &mut self,
        material: Option<MaterialId>,
        stage: VolumeStageId,
    ) -> Option<VolumeDispatch> {
        let standard = self.volume_stages.get(stage.0 as usize)?.standard.pipeline;
        if self.refused.contains(&standard) {
            return None;
        }
        let Some(material) = material else {
            return Some(VolumeDispatch {
                pipeline: standard,
                bind_group: self.volume_standard_group().ok()?,
                fallback: false,
            });
        };
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::Volume {
            return None;
        }
        if let Some(bound) = &entry.bound
            && let Some(module) = self.instance_module(entry)
            && module.serial == bound.serial
            && let Some(pipe) = module.volume.get(&stage)
            && self.device.pipeline_cache().status(pipe.pipeline) == PipelineStatus::Ready
        {
            return Some(VolumeDispatch {
                pipeline: pipe.pipeline,
                bind_group: bound.bind_group,
                fallback: false,
            });
        }
        if !self.settings.uber_fallback {
            return None;
        }
        let bind_group = self.volume_standard_group().ok()?;
        self.volume_fallbacks += 1;
        Some(VolumeDispatch {
            pipeline: standard,
            bind_group,
            fallback: true,
        })
    }

    /// `standard.volume`'s group 3 with default parameters, made the first time it is asked
    /// for.
    fn volume_standard_group(&mut self) -> Result<BindGroup, MaterialError> {
        let Some(standard) = &self.volume_standard else {
            return Err(MaterialError::Unknown(crate::STANDARD_VOLUME.into()));
        };
        if let Some((_, group)) = standard.group {
            return Ok(group);
        }
        let (compiled, layout, values) = (
            standard.compiled.clone(),
            standard.layout,
            standard.values.clone(),
        );
        let debug = if self.settings.debug_bins {
            DEBUG_BINS_FLAG
        } else {
            0
        };
        let bytes = self.block_bytes(MaterialId(0), 0, debug, 0, &compiled, &values);
        let size = bytes.len() as u64;
        let block = self
            .blocks
            .alloc(size)
            .ok_or(MaterialError::ParameterBufferFull(
                self.settings.param_buffer_bytes(),
            ))?;
        self.device
            .write_buffer(self.param_buffer, block.offset, &bytes)?;
        let group = self.make_group(
            "materials.fallback.volume",
            layout,
            block,
            size,
            &compiled,
            &values,
        )?;
        if let Some(standard) = &mut self.volume_standard {
            standard.group = Some((block, group));
        }
        Ok(group)
    }

    // ---------- UI ----------

    /// Registers a UI renderer's target format: every Ui module gets a pipeline for it, now
    /// and when it compiles. Registering a format again does nothing.
    pub fn add_ui_target(&mut self, format: Format) -> Result<(), MaterialError> {
        if self.ui_targets.contains(&format) {
            return Ok(());
        }
        self.ui_targets.push(format);
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .filter(|(_, m)| m.material.graph.domain == MaterialDomain::Ui)
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                    .and_then(|s| {
                        if pending {
                            s.pending.take()
                        } else {
                            s.active.take()
                        }
                    })
                else {
                    continue;
                };
                let result = self.add_ui_pipe(&material, &mut module, format);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
                result?;
            }
        }
        Ok(())
    }

    /// The pipeline for targets of `format` and group 3 to draw the Ui instance `material`'s
    /// quads with this frame, valid until the next `begin_frame`. `None` while that pipeline
    /// compiles or after it failed (counted in `ui_pending`; the quads draw nothing), when the
    /// format is not registered, and when the id names no Ui instance.
    pub fn ui_draw(&mut self, material: MaterialId, format: Format) -> Option<UiMaterialDraw> {
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::Ui || !self.ui_targets.contains(&format) {
            return None;
        }
        if let Some(bound) = &entry.bound
            && let Some(module) = self.instance_module(entry)
            && module.serial == bound.serial
            && let Some((_, pipeline)) = module.ui.iter().find(|(f, _)| *f == format)
            && self.device.pipeline_cache().status(*pipeline) == PipelineStatus::Ready
        {
            let draw = UiMaterialDraw {
                pipeline: *pipeline,
                bind_group: bound.bind_group,
            };
            self.ui_counts[0] += 1;
            return Some(draw);
        }
        self.ui_counts[1] += 1;
        None
    }

    // ---------- Terrain ----------

    /// Registers a stage and compiles the `standard.terrain` pipeline for it, blocking. Starts
    /// compiling every Terrain-domain module's pipeline for the stage. A standard pipeline that
    /// does not compile is an error with its diagnostics, and the stage is not registered.
    pub fn add_terrain_stage(
        &mut self,
        stage: TerrainStage,
    ) -> Result<TerrainStageId, MaterialError> {
        stage.check()?;
        if self.terrain_stage(&stage.name).is_some() {
            return Err(MaterialError::Format(format!(
                "terrain stage {} is registered already",
                stage.name
            )));
        }
        if self.terrain_standard.is_none() {
            let material = standard_terrain_material();
            let compiled = material
                .graph
                .compile(&self.compile_options(&BTreeMap::new()))?;
            self.store.add(&compiled);
            let layout = self
                .device
                .create_bind_group_layout(&material_layout_desc(&compiled.layout))?;
            self.terrain_standard = Some(TerrainStandard {
                compiled: Arc::new(compiled),
                layout,
                values: ParameterBlock::defaults(&material.graph.parameters),
                group: None,
            });
        }
        let Some(base) = self.terrain_standard.as_ref().map(|f| f.compiled.clone()) else {
            return Err(MaterialError::Unknown(crate::STANDARD_TERRAIN.into()));
        };
        let compiled = Arc::new(terrain::stage_compiled(&base, &stage));
        self.store.add(&compiled);
        let record = terrain_standard_record(&base, &stage, &self.layouts);
        let pipeline = self
            .pso
            .get_pinned(&self.device, &self.store, &record, true)?;
        let cache = self.device.pipeline_cache();
        if cache.status(pipeline) == PipelineStatus::Failed {
            let message = cache
                .error(pipeline)
                .unwrap_or_else(|| "pipeline failed".into());
            let mut diagnostic = compiled.source_map.locate(&message);
            if diagnostic.line.is_none() {
                diagnostic.message = message;
            }
            self.refuse_pinned(&[pipeline]);
            return Err(MaterialError::from_diagnostics(vec![diagnostic]));
        }
        let id = TerrainStageId(self.terrain_stages.len() as u32);
        self.terrain_stages.push(TerrainStageEntry {
            stage,
            standard: StagePipe { compiled, pipeline },
        });
        self.watch_stage(StageKind::Terrain, id.0 as usize);
        // Every terrain module gets the stage's pipeline.
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .filter(|(_, m)| m.material.graph.domain == MaterialDomain::Terrain)
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                    .and_then(|s| {
                        if pending {
                            s.pending.take()
                        } else {
                            s.active.take()
                        }
                    })
                else {
                    continue;
                };
                let result = self.add_terrain_pipe(&material, &mut module, id);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
                result?;
            }
        }
        Ok(id)
    }

    pub fn terrain_stage(&self, name: &str) -> Option<TerrainStageId> {
        self.terrain_stages
            .iter()
            .position(|s| s.stage.name == name)
            .map(|i| TerrainStageId(i as u32))
    }

    /// The pipeline and group 3 to draw terrain with `stage` this frame, valid until the next
    /// `begin_frame`. Call it every frame. `material` is a Terrain-domain instance's
    /// `MaterialId`, or `None` for `standard.terrain` with its default parameters. While the
    /// instance's own pipeline compiles, or when it failed, the draw is `standard.terrain`
    /// with `fallback: true` (`mat.uber_fallback`), or `None`. `None` too for an id that names
    /// no Terrain-domain instance.
    pub fn terrain_draw(
        &mut self,
        material: Option<MaterialId>,
        stage: TerrainStageId,
    ) -> Option<TerrainDraw> {
        let standard = self.terrain_stages.get(stage.0 as usize)?.standard.pipeline;
        if self.refused.contains(&standard) {
            return None;
        }
        let Some(material) = material else {
            return Some(TerrainDraw {
                pipeline: standard,
                bind_group: self.terrain_standard_group().ok()?,
                fallback: false,
            });
        };
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::Terrain {
            return None;
        }
        if let Some(bound) = &entry.bound
            && let Some(module) = self.instance_module(entry)
            && module.serial == bound.serial
            && let Some(pipe) = module.terrain.get(&stage)
            && self.device.pipeline_cache().status(pipe.pipeline) == PipelineStatus::Ready
        {
            return Some(TerrainDraw {
                pipeline: pipe.pipeline,
                bind_group: bound.bind_group,
                fallback: false,
            });
        }
        if !self.settings.uber_fallback {
            return None;
        }
        let bind_group = self.terrain_standard_group().ok()?;
        self.terrain_fallbacks += 1;
        Some(TerrainDraw {
            pipeline: standard,
            bind_group,
            fallback: true,
        })
    }

    /// `standard.terrain`'s group 3 with default parameters, made the first time it is asked
    /// for.
    fn terrain_standard_group(&mut self) -> Result<BindGroup, MaterialError> {
        let Some(standard) = &self.terrain_standard else {
            return Err(MaterialError::Unknown(crate::STANDARD_TERRAIN.into()));
        };
        if let Some((_, group)) = standard.group {
            return Ok(group);
        }
        let (compiled, layout, values) = (
            standard.compiled.clone(),
            standard.layout,
            standard.values.clone(),
        );
        let debug = if self.settings.debug_bins {
            DEBUG_BINS_FLAG
        } else {
            0
        };
        let bytes = self.block_bytes(MaterialId(0), 0, debug, 0, &compiled, &values);
        let size = bytes.len() as u64;
        let block = self
            .blocks
            .alloc(size)
            .ok_or(MaterialError::ParameterBufferFull(
                self.settings.param_buffer_bytes(),
            ))?;
        self.device
            .write_buffer(self.param_buffer, block.offset, &bytes)?;
        let group = self.make_group(
            "materials.fallback.terrain",
            layout,
            block,
            size,
            &compiled,
            &values,
        )?;
        if let Some(standard) = &mut self.terrain_standard {
            standard.group = Some((block, group));
        }
        Ok(group)
    }

    // ---------- Foliage ----------

    /// Registers a stage and compiles the `standard.foliage` pipelines (G-buffer and shadow)
    /// for it, blocking. Starts compiling every Foliage-domain module's pipelines for the
    /// stage. A standard pipeline that does not compile is an error with its diagnostics, and
    /// the stage is not registered.
    pub fn add_foliage_stage(
        &mut self,
        stage: FoliageStage,
    ) -> Result<FoliageStageId, MaterialError> {
        stage.check()?;
        if self.foliage_stage(&stage.name).is_some() {
            return Err(MaterialError::Format(format!(
                "foliage stage {} is registered already",
                stage.name
            )));
        }
        if self.foliage_standard.is_none() {
            let material = standard_foliage_material();
            let compiled = material
                .graph
                .compile(&self.compile_options(&BTreeMap::new()))?;
            self.store.add(&compiled);
            let layout = self
                .device
                .create_bind_group_layout(&material_layout_desc(&compiled.layout))?;
            self.foliage_standard = Some(FoliageStandard {
                compiled: Arc::new(compiled),
                layout,
                values: ParameterBlock::defaults(&material.graph.parameters),
                group: None,
            });
        }
        let Some(base) = self.foliage_standard.as_ref().map(|f| f.compiled.clone()) else {
            return Err(MaterialError::Unknown(crate::STANDARD_FOLIAGE.into()));
        };
        let compiled = Arc::new(foliage::stage_compiled(&base, &stage));
        self.store.add(&compiled);
        let records = foliage_standard_records(&base, &stage, &self.layouts);
        let mut pipes = Vec::with_capacity(2);
        for record in &records {
            let pipeline = self
                .pso
                .get_pinned(&self.device, &self.store, record, true)?;
            let cache = self.device.pipeline_cache();
            if cache.status(pipeline) == PipelineStatus::Failed {
                let message = cache
                    .error(pipeline)
                    .unwrap_or_else(|| "pipeline failed".into());
                let mut diagnostic = compiled.source_map.locate(&message);
                if diagnostic.line.is_none() {
                    diagnostic.message = message;
                }
                let handles: Vec<PipelineHandle> = pipes
                    .iter()
                    .map(|p: &StagePipe| p.pipeline)
                    .chain([pipeline])
                    .collect();
                self.refuse_pinned(&handles);
                return Err(MaterialError::from_diagnostics(vec![diagnostic]));
            }
            pipes.push(StagePipe {
                compiled: compiled.clone(),
                pipeline,
            });
        }
        let Ok(standard) = <[StagePipe; 2]>::try_from(pipes) else {
            return Err(MaterialError::Unknown(crate::STANDARD_FOLIAGE.into()));
        };
        let id = FoliageStageId(self.foliage_stages.len() as u32);
        self.foliage_stages
            .push(FoliageStageEntry { stage, standard });
        self.watch_stage(StageKind::Foliage, id.0 as usize);
        // Every foliage module gets the stage's pipelines.
        let slots: Vec<(String, BTreeMap<String, bool>)> = self
            .materials
            .iter()
            .filter(|(_, m)| m.material.graph.domain == MaterialDomain::Foliage)
            .flat_map(|(name, m)| m.slots.keys().map(move |k| (name.clone(), k.clone())))
            .collect();
        for (material, switches) in slots {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                    .and_then(|s| {
                        if pending {
                            s.pending.take()
                        } else {
                            s.active.take()
                        }
                    })
                else {
                    continue;
                };
                let result = self.add_foliage_pipes(&material, &mut module, id);
                if let Some(slot) = self
                    .materials
                    .get_mut(&material)
                    .and_then(|m| m.slots.get_mut(&switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
                result?;
            }
        }
        Ok(id)
    }

    pub fn foliage_stage(&self, name: &str) -> Option<FoliageStageId> {
        self.foliage_stages
            .iter()
            .position(|s| s.stage.name == name)
            .map(|i| FoliageStageId(i as u32))
    }

    /// The pipeline and group 3 to draw foliage with `stage` in `pass` this frame, valid until
    /// the next `begin_frame`. Call it every frame. `material` is a Foliage-domain instance's
    /// `MaterialId`, or `None` for `standard.foliage` with its default parameters. While the
    /// instance's own pipeline compiles, or when it failed, the draw is `standard.foliage` with
    /// `fallback: true` (`mat.uber_fallback`), or `None`. `None` too for an id that names no
    /// Foliage-domain instance.
    pub fn foliage_draw(
        &mut self,
        material: Option<MaterialId>,
        stage: FoliageStageId,
        pass: FoliagePass,
    ) -> Option<FoliageDraw> {
        let index = usize::from(pass == FoliagePass::Shadow);
        let standard = self.foliage_stages.get(stage.0 as usize)?.standard[index].pipeline;
        if self.refused.contains(&standard) {
            return None;
        }
        let Some(material) = material else {
            return Some(FoliageDraw {
                pipeline: standard,
                bind_group: self.foliage_standard_group().ok()?,
                fallback: false,
            });
        };
        let entry = self.instances.values().find(|i| i.id == Some(material))?;
        let m = self.materials.get(&entry.material)?;
        if m.material.graph.domain != MaterialDomain::Foliage {
            return None;
        }
        if let Some(bound) = &entry.bound
            && let Some(module) = self.instance_module(entry)
            && module.serial == bound.serial
            && let Some(pipe) = module.foliage.get(&(stage, pass))
            && self.device.pipeline_cache().status(pipe.pipeline) == PipelineStatus::Ready
        {
            return Some(FoliageDraw {
                pipeline: pipe.pipeline,
                bind_group: bound.bind_group,
                fallback: false,
            });
        }
        if !self.settings.uber_fallback {
            return None;
        }
        let bind_group = self.foliage_standard_group().ok()?;
        self.foliage_fallbacks += 1;
        Some(FoliageDraw {
            pipeline: standard,
            bind_group,
            fallback: true,
        })
    }

    /// `standard.foliage`'s group 3 with default parameters, made the first time it is asked
    /// for.
    fn foliage_standard_group(&mut self) -> Result<BindGroup, MaterialError> {
        let Some(standard) = &self.foliage_standard else {
            return Err(MaterialError::Unknown(crate::STANDARD_FOLIAGE.into()));
        };
        if let Some((_, group)) = standard.group {
            return Ok(group);
        }
        let (compiled, layout, values) = (
            standard.compiled.clone(),
            standard.layout,
            standard.values.clone(),
        );
        let debug = if self.settings.debug_bins {
            DEBUG_BINS_FLAG
        } else {
            0
        };
        let bytes = self.block_bytes(MaterialId(0), 0, debug, 0, &compiled, &values);
        let size = bytes.len() as u64;
        let block = self
            .blocks
            .alloc(size)
            .ok_or(MaterialError::ParameterBufferFull(
                self.settings.param_buffer_bytes(),
            ))?;
        self.device
            .write_buffer(self.param_buffer, block.offset, &bytes)?;
        let group = self.make_group(
            "materials.fallback.foliage",
            layout,
            block,
            size,
            &compiled,
            &values,
        )?;
        if let Some(standard) = &mut self.foliage_standard {
            standard.group = Some((block, group));
        }
        Ok(group)
    }

    /// Waits until no pipeline of the materials is compiling, then settles them as the frame
    /// boundary would. For tools and tests; the frame never waits.
    pub fn wait_idle(&mut self, timeout: Duration) {
        let cache = self.device.pipeline_cache();
        for material in self.materials.values() {
            for slot in material.slots.values() {
                for module in slot.active.iter().chain(slot.pending.iter()) {
                    for pipe in module.all_pipes() {
                        cache.wait(pipe, timeout);
                    }
                    for part in [&module.resolve, &module.card] {
                        if let Some(ResolvePart::Built { pipeline, .. }) = part {
                            cache.wait(*pipeline, timeout);
                        }
                    }
                }
            }
        }
        for stage in &self.stages {
            for pipe in stage.fallbacks() {
                cache.wait(pipe, timeout);
            }
        }
        for stage in &self.terrain_stages {
            cache.wait(stage.standard.pipeline, timeout);
        }
        for stage in &self.volume_stages {
            cache.wait(stage.standard.pipeline, timeout);
        }
        for stage in &self.foliage_stages {
            for pipe in &stage.standard {
                cache.wait(pipe.pipeline, timeout);
            }
        }
        self.settle_pending();
        self.settle_resolve();
    }

    fn pipes_state(&self, pipes: &[PipelineHandle]) -> Result<bool, String> {
        let cache = self.device.pipeline_cache();
        let mut ready = true;
        for pipe in pipes {
            match cache.status(*pipe) {
                PipelineStatus::Ready => {}
                PipelineStatus::Pending => ready = false,
                PipelineStatus::Failed => {
                    return Err(cache
                        .error(*pipe)
                        .unwrap_or_else(|| "pipeline failed".into()))
                }
            }
        }
        Ok(ready)
    }

    /// Gives back the pinned pipelines of a refused stage, so they do not stay in the PSO cache
    /// (the #908 review's G4).
    fn refuse_pinned(&mut self, handles: &[PipelineHandle]) {
        let cache = self.device.pipeline_cache();
        let before = self.pso.handles.len();
        self.pso.handles.retain(|_, (handle, _)| {
            let refused = handles.contains(handle);
            if refused {
                cache.release(*handle);
            }
            !refused
        });
        self.pso.released += (before - self.pso.handles.len()) as u64;
    }

    /// A stage fallback that failed after its stage was added (on a page the blocking compile
    /// is still `Pending` at the add, so the add accepted it) refuses its stage as the add
    /// would have: said once with the same source-mapped diagnostic, its pinned pipelines given
    /// back, and nothing drawn with them (the #908 review's G4). Only stages added while
    /// `Pending` are looked at, until they settle: a native frame returns at once (H2).
    fn check_stage_fallbacks(&mut self) {
        if self.unsettled.is_empty() {
            return;
        }
        let mut unsettled = std::mem::take(&mut self.unsettled);
        let cache = self.device.pipeline_cache().clone();
        unsettled.retain(|&(kind, index)| {
            let Some((compiled, handles)) = self.stage_fallbacks(kind, index) else {
                return false;
            };
            let status = |h: &PipelineHandle| cache.status(*h);
            if let Some(&failed) = handles.iter().find(|h| status(h) == PipelineStatus::Failed) {
                let message = cache
                    .error(failed)
                    .unwrap_or_else(|| "pipeline failed".into());
                let mut diagnostic = compiled.source_map.locate(&message);
                if diagnostic.line.is_none() {
                    diagnostic.message = message;
                }
                let error = MaterialError::from_diagnostics(vec![diagnostic]);
                euc_rhi::report!("materials: {} stage {index} refused: {error}", kind.name());
                self.refused.extend(handles.iter().copied());
                self.refuse_pinned(&handles);
                return false;
            }
            handles.iter().any(|h| status(h) == PipelineStatus::Pending)
        });
        self.unsettled = unsettled;
    }

    /// Watches a stage just added whose fallbacks are still `Pending` (on a page).
    fn watch_stage(&mut self, kind: StageKind, index: usize) {
        let cache = self.device.pipeline_cache();
        let pending = self
            .stage_fallbacks(kind, index)
            .is_some_and(|(_, handles)| {
                handles
                    .iter()
                    .any(|h| cache.status(*h) == PipelineStatus::Pending)
            });
        if pending {
            self.unsettled.push((kind, index));
        }
    }

    /// A stage's fallback module and its pinned fallback pipelines.
    fn stage_fallbacks(
        &self,
        kind: StageKind,
        index: usize,
    ) -> Option<(Arc<CompiledGraph>, Vec<PipelineHandle>)> {
        Some(match kind {
            StageKind::Particle => {
                let e = self.stages.get(index)?;
                (e.fallback.compiled.clone(), e.fallbacks().collect())
            }
            StageKind::Terrain => {
                let e = &self.terrain_stages.get(index)?.standard;
                (e.compiled.clone(), vec![e.pipeline])
            }
            StageKind::Volume => {
                let e = &self.volume_stages.get(index)?.standard;
                (e.compiled.clone(), vec![e.pipeline])
            }
            StageKind::Foliage => {
                let e = self.foliage_stages.get(index)?;
                let handles = e.standard.iter().map(|p| p.pipeline).collect();
                (e.standard[0].compiled.clone(), handles)
            }
        })
    }

    /// Swaps in pending modules that are ready; drops failed ones and reports their errors.
    fn settle_pending(&mut self) {
        let mut outcomes = Vec::new();
        for (name, material) in &self.materials {
            for (switches, slot) in &material.slots {
                let Some(pending) = &slot.pending else {
                    continue;
                };
                let pipes: Vec<PipelineHandle> = pending.all_pipes().collect();
                match self.pipes_state(&pipes) {
                    Ok(true) => outcomes.push((name.clone(), switches.clone(), None)),
                    Ok(false) => {}
                    Err(message) => {
                        let diagnostic = pending.locate(&self.device, &message);
                        outcomes.push((name.clone(), switches.clone(), Some(diagnostic)));
                    }
                }
            }
        }
        for (name, switches, failure) in outcomes {
            let Some(material) = self.materials.get_mut(&name) else {
                continue;
            };
            let Some(slot) = material.slots.get_mut(&switches) else {
                continue;
            };
            self.pso.touch();
            match failure {
                None => {
                    slot.active = slot.pending.take();
                    self.swaps += 1;
                }
                Some(diagnostic) => {
                    slot.pending = None;
                    self.compile_errors += 1;
                    if !material.diagnostics.contains(&diagnostic) {
                        material.diagnostics.push(diagnostic);
                    }
                }
            }
        }
    }

    fn update_instances(
        &mut self,
        scene: &mut GpuScene,
        record: bool,
    ) -> Result<(), MaterialError> {
        // The instances' names, kept until the set changes (REND-30).
        let mut names = std::mem::take(&mut self.instance_names);
        if !self.instances.keys().eq(names.iter()) {
            names.clear();
            names.extend(self.instances.keys().cloned());
        }
        // Make sure every placed instance's slot exists and has its cull variant. The entry
        // lends its material name and switches for the call (`ensure_slot` reads no instance),
        // so a steady frame clones neither.
        for name in &names {
            let Some(entry) = self.instances.get_mut(name).filter(|i| i.id.is_some()) else {
                continue;
            };
            let material = std::mem::take(&mut entry.material);
            let switches = std::mem::take(&mut entry.switches);
            let two_sided = entry.two_sided;
            let result = self.ensure_slot(&material, &switches, two_sided);
            if let Some(entry) = self.instances.get_mut(name) {
                (entry.material, entry.switches) = (material, switches);
            }
            if let Err(err) = result {
                self.instance_names = names;
                return Err(err);
            }
        }
        // Modules compiled in the caller (`mat.uber_fallback` off) are ready now.
        self.settle_pending();
        self.settle_resolve();
        if record {
            self.frame_draws.clear();
            self.frame_shadow.clear();
            self.frame_translucent.clear();
            self.drawn = 0;
            self.fallback = 0;
            self.resolvable = 0;
        }
        for name in &names {
            if let Err(err) = self.update_instance(name, scene, record) {
                self.instance_names = names;
                return Err(err);
            }
        }
        self.instance_names = names;
        if record {
            scene.set_masked_shadow_draws(self.frame_shadow.clone());
            scene.set_translucent_draws(self.frame_translucent.clone());
            self.update_card_captures(scene);
        }
        Ok(())
    }

    fn ensure_slot(
        &mut self,
        material: &str,
        switches: &BTreeMap<String, bool>,
        two_sided: bool,
    ) -> Result<(), MaterialError> {
        let Some(entry) = self.materials.get_mut(material) else {
            return Ok(());
        };
        let domain = entry.material.graph.domain;
        if !domain.is_drawn() {
            return Ok(());
        }
        // Decal and particle modules have no cull variants.
        let culled = domain.is_deferred() || domain == MaterialDomain::Translucent;
        let slot = entry.slots.entry(switches.clone()).or_default();
        let has = |m: &Option<Module>| {
            m.as_ref()
                .is_some_and(|m| !culled || m.pipes.contains_key(&two_sided))
        };
        let (active_ok, pending_ok) = (has(&slot.active), has(&slot.pending));
        let (has_active, has_pending) = (slot.active.is_some(), slot.pending.is_some());
        if !has_active && !has_pending {
            // It failed and nothing changed since: do not compile it again every frame.
            if !entry.diagnostics.is_empty() {
                return Ok(());
            }
            let culls = BTreeSet::from([two_sided]);
            match self.build_module(material, switches, &culls) {
                Ok(module) => {
                    if let Some(slot) = self
                        .materials
                        .get_mut(material)
                        .and_then(|m| m.slots.get_mut(switches))
                    {
                        slot.pending = Some(module);
                    }
                }
                Err(err) => {
                    self.compile_errors += 1;
                    if let Some(m) = self.materials.get_mut(material) {
                        m.diagnostics = err.diagnostics().to_vec();
                        if m.diagnostics.is_empty() {
                            m.diagnostics.push(ShaderDiagnostic::error(err.to_string()));
                        }
                    }
                }
            }
            return Ok(());
        }
        // Add the cull variant to the modules that lack it.
        for pending in [false, true] {
            let ok = if pending { pending_ok } else { active_ok };
            let present = if pending { has_pending } else { has_active };
            if ok || !present {
                continue;
            }
            let Some(mut module) = self
                .materials
                .get_mut(material)
                .and_then(|m| m.slots.get_mut(switches))
                .and_then(|s| {
                    if pending {
                        s.pending.take()
                    } else {
                        s.active.take()
                    }
                })
            else {
                continue;
            };
            let result = self.add_pipes(material, &mut module, two_sided);
            self.add_resolve(material, &mut module);
            self.add_residency(material, &mut module);
            if let Some(slot) = self
                .materials
                .get_mut(material)
                .and_then(|m| m.slots.get_mut(switches))
            {
                if pending {
                    slot.pending = Some(module);
                } else {
                    slot.active = Some(module);
                }
            }
            result?;
        }
        // Resolve turned on since these modules were built: add their resolve parts.
        self.add_missing_resolves(material, switches);
        Ok(())
    }

    /// Adds resolve parts to a slot's active and pending modules that were built without one.
    fn add_missing_resolves(&mut self, material: &str, switches: &BTreeMap<String, bool>) {
        if self.resolve {
            for pending in [false, true] {
                let Some(mut module) = self
                    .materials
                    .get_mut(material)
                    .and_then(|m| m.slots.get_mut(switches))
                    .and_then(|s| {
                        let m = if pending {
                            &mut s.pending
                        } else {
                            &mut s.active
                        };
                        if m.as_ref().is_some_and(|m| m.resolve.is_none()) {
                            m.take()
                        } else {
                            None
                        }
                    })
                else {
                    continue;
                };
                self.add_resolve(material, &mut module);
                if let Some(slot) = self
                    .materials
                    .get_mut(material)
                    .and_then(|m| m.slots.get_mut(switches))
                {
                    if pending {
                        slot.pending = Some(module);
                    } else {
                        slot.active = Some(module);
                    }
                }
            }
        }
    }

    fn update_instance(
        &mut self,
        name: &str,
        scene: &mut GpuScene,
        record: bool,
    ) -> Result<(), MaterialError> {
        let Some(entry) = self.instances.get(name) else {
            return Ok(());
        };
        let Some(id) = entry.id else {
            return Ok(());
        };
        let on_gpu = scene.material_flags(id) & MATERIAL_FLAG_FEATURE_DRAWN != 0;
        let resolved_on_gpu = scene.material_flags(id) & MATERIAL_FLAG_RESOLVED != 0;
        let material = self.materials.get(&entry.material);
        let domain = material.map(|m| m.material.graph.domain);
        let receiver = material.map_or(DecalReceiver::All, |m| m.material.decal_receiver);
        // The module and pipelines this instance should use, when they are ready: the cull
        // variant's for surface domains, the decal pipeline, or none (a particle instance binds
        // once its module is active; each stage's pipeline readiness is checked when drawn).
        let target = material
            .and_then(|m| m.slots.get(&entry.switches))
            .and_then(|s| s.active.as_ref())
            .and_then(|m| {
                let pipes = match m.compiled.domain {
                    MaterialDomain::Decal => Some(m.decal.map(|p| [p; DRAW_BINS as usize])),
                    MaterialDomain::PostProcess => Some(m.post.map(|p| [p; DRAW_BINS as usize])),
                    MaterialDomain::Particle
                    | MaterialDomain::Terrain
                    | MaterialDomain::Ui
                    | MaterialDomain::Volume
                    | MaterialDomain::Foliage => Some(None),
                    _ => m.pipes.get(&entry.two_sided).map(|p| Some(*p)),
                }?;
                let back = m.back.filter(|_| entry.two_sided);
                if m.compiled.domain == MaterialDomain::Translucent
                    && entry.two_sided
                    && back.is_none()
                {
                    return None;
                }
                Some((
                    m.serial,
                    m.layout,
                    m.bin,
                    m.compiled.clone(),
                    pipes,
                    (m.shadow, back),
                ))
            });
        let target = match target {
            Some(t)
                if t.4.is_none_or(|p| self.pipes_state(&p) == Ok(true))
                    && t.5 .0.is_none_or(|s| self.pipes_state(&s) == Ok(true))
                    && t.5 .1.is_none_or(|b| self.pipes_state(&b) == Ok(true)) =>
            {
                Some(t)
            }
            _ => None,
        };
        if let Some((serial, layout, bin, compiled, pipes, (shadow, back))) = target {
            let entry = &self.instances[name];
            let stale = entry.bound.as_ref().is_none_or(|b| b.serial != serial);
            if stale || entry.rebind {
                self.bind(name, id, serial, layout, bin, &compiled, pipes)?;
            } else if entry.dirty {
                self.write_block(name, id, bin, &compiled)?;
            }
            if let Some(bound) = self.instances.get_mut(name).and_then(|e| e.bound.as_mut()) {
                bound.shadow = shadow;
                bound.back = back;
            }
        }
        // The fallback colours stay current for frames the default material draws.
        let entry = &self.instances[name];
        if entry.dirty {
            scene.set_material_params(id, fallback_params(&entry.values))?;
        }
        let ready = entry.bound.is_some();
        let two_sided = entry.two_sided;
        let resolve = self.ready_resolve(entry);
        let virtual_textures = entry
            .values
            .values
            .values()
            .any(|v| matches!(v, ParameterValue::VirtualTexture(_)));
        let deferred = domain.is_some_and(MaterialDomain::is_deferred);
        let translucent = domain == Some(MaterialDomain::Translucent);
        if record && translucent {
            // Bound means every forward pipeline of its cull state was ready when bound.
            match &entry.bound {
                Some(Bound {
                    pipes: Some(pipes),
                    back,
                    bind_group,
                    ..
                }) if !two_sided || back.is_some() => {
                    self.frame_translucent.push(TranslucentDraw {
                        material: id,
                        bind_group: *bind_group,
                        pipelines: *pipes,
                        back_faces: *back,
                    });
                    self.drawn += 1;
                }
                _ => self.fallback += 1,
            }
        }
        if record && !translucent {
            match (&entry.bound, on_gpu) {
                (
                    Some(
                        bound @ Bound {
                            pipes: Some(pipes), ..
                        },
                    ),
                    true,
                ) if deferred => {
                    let draw_resolve = resolve.filter(|_| resolved_on_gpu);
                    self.resolvable += u32::from(draw_resolve.is_some());
                    // The `vt_residency` view draws a virtual texture material's debug variant
                    // in place of its own pipelines, once they are ready (REND-45).
                    let (pipes, draw_resolve) = match virtual_textures
                        .then(|| self.residency_pipes(&self.instances[name], two_sided))
                        .flatten()
                    {
                        Some((pipes, variant)) => {
                            (pipes, draw_resolve.map(|r| variant.unwrap_or(r)))
                        }
                        None => (*pipes, draw_resolve),
                    };
                    self.frame_draws.push(MaterialDraw {
                        material: id,
                        bind_group: bound.bind_group,
                        pipelines: pipes,
                        two_sided,
                        resolve: draw_resolve,
                        virtual_textures,
                    });
                    if let Some(pipelines) = bound.shadow {
                        self.frame_shadow.push(MaskedShadowDraw {
                            material: id,
                            bind_group: bound.bind_group,
                            pipelines,
                            revision: (!virtual_textures).then_some(bound.written),
                        });
                    }
                    self.drawn += 1;
                }
                _ => {
                    if deferred {
                        self.fallback += 1;
                    }
                }
            }
        }
        // Surface and Masked materials say how they take decals, whether or not the instance
        // is pending. Only they are drawn on meshes by their own pipelines.
        let receiver = if deferred {
            match receiver {
                DecalReceiver::All => 0,
                DecalReceiver::NoNormals => MATERIAL_FLAG_NO_DECAL_NORMALS,
                DecalReceiver::None => MATERIAL_FLAG_NO_DECALS,
            }
        } else {
            0
        };
        let flags = scene.material_flags(id);
        let set = |flags: u32, flag: u32, on: bool| if on { flags | flag } else { flags & !flag };
        let mut wanted = set(flags, MATERIAL_FLAG_FEATURE_DRAWN, ready && deferred);
        wanted = set(
            wanted,
            MATERIAL_FLAG_TWO_SIDED,
            ready && deferred && two_sided,
        );
        wanted = set(wanted, MATERIAL_FLAG_RESOLVED, ready && resolve.is_some());
        wanted = set(wanted, MATERIAL_FLAG_TRANSLUCENT, translucent);
        wanted = (wanted & !(MATERIAL_FLAG_NO_DECALS | MATERIAL_FLAG_NO_DECAL_NORMALS)) | receiver;
        if wanted != flags {
            scene.set_material_flags(id, wanted)?;
        }
        // The renderer's fallback surface takes the same fog and weather while this one compiles.
        let (fog, weather) = self
            .instances
            .get(name)
            .filter(|_| deferred)
            .map_or((1.0, MaterialWeather::default()), |entry| {
                (entry.fog, entry.weather)
            });
        scene.set_material_fog(id, fog)?;
        scene.set_material_weather(id, weather)?;
        if let Some(entry) = self.instances.get_mut(name) {
            entry.dirty = false;
        }
        Ok(())
    }

    /// The header flags of a material's blocks: debug bins, and a particle or translucent
    /// material's options, and whether back faces keep their normal.
    fn header_flags(&self, entry: &InstanceEntry) -> u32 {
        let debug = if self.settings.debug_bins {
            DEBUG_BINS_FLAG
        } else {
            0
        };
        let keep = if entry.keep_normal {
            KEEP_NORMAL_FLAG
        } else {
            0
        };
        let options = match self.materials.get(&entry.material) {
            Some(m) if m.material.graph.domain == MaterialDomain::Particle => {
                option_bits(m.material.particle)
            }
            Some(m) if m.material.graph.domain == MaterialDomain::Translucent => {
                m.material.translucent.bits()
            }
            _ => 0,
        };
        debug | keep | options
    }

    /// The model word a block's header gives its pixels: the leaf model for an instance that lets
    /// light through, or 0 for the standard one. A graph that names a model of its own writes that.
    fn header_model(&self, entry: &InstanceEntry) -> u32 {
        let Some(m) = self.materials.get(&entry.material) else {
            return 0;
        };
        let graph = &m.material.graph;
        if graph.shading_model != ShadingModelId::STANDARD
            || !matches!(
                graph.domain,
                MaterialDomain::Surface | MaterialDomain::Masked
            )
        {
            return 0;
        }
        crate::leaf::leaf_model_word(entry.light_through)
    }

    fn block_bytes(
        &self,
        id: MaterialId,
        bin: u32,
        flags: u32,
        model: u32,
        compiled: &CompiledGraph,
        values: &ParameterBlock,
    ) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(64);
        for word in [id.0, flags, bin, model] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let mut rows = compiled.layout.pack(values);
        rows.resize(compiled.layout.rows.max(1) as usize * 16, 0);
        bytes.extend_from_slice(&rows);
        bytes
    }

    fn write_block(
        &mut self,
        name: &str,
        id: MaterialId,
        bin: u32,
        compiled: &CompiledGraph,
    ) -> Result<(), MaterialError> {
        let entry = &self.instances[name];
        let Some(bound) = &entry.bound else {
            return Ok(());
        };
        let flags = self.header_flags(entry);
        let model = self.header_model(entry);
        let bytes = self.block_bytes(id, bin, flags, model, compiled, &entry.values);
        self.device
            .write_buffer(self.param_buffer, bound.block.offset, &bytes)?;
        self.next_write += 1;
        let written = self.next_write;
        if let Some(bound) = self.instances.get_mut(name).and_then(|e| e.bound.as_mut()) {
            bound.written = written;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn bind(
        &mut self,
        name: &str,
        id: MaterialId,
        serial: u64,
        layout: BindGroupLayout,
        bin: u32,
        compiled: &CompiledGraph,
        pipes: Option<BinPipelines>,
    ) -> Result<(), MaterialError> {
        // The instance's old pipelines may now be unused.
        self.pso.touch();
        let values = self.instances[name].values.clone();
        let flags = self.header_flags(&self.instances[name]);
        let model = self.header_model(&self.instances[name]);
        let bytes = self.block_bytes(id, bin, flags, model, compiled, &values);
        let size = bytes.len() as u64;
        // Reuse the block when it is big enough.
        let old = self.instances[name]
            .bound
            .as_ref()
            .map(|b| (b.block, b.bind_group));
        let block = match old {
            Some((block, _)) if block.size >= size => block,
            _ => {
                let block = self
                    .blocks
                    .alloc(size)
                    .ok_or(MaterialError::ParameterBufferFull(
                        self.settings.param_buffer_bytes(),
                    ))?;
                if let Some((old_block, _)) = old {
                    self.blocks.release(old_block);
                }
                block
            }
        };
        self.device
            .write_buffer(self.param_buffer, block.offset, &bytes)?;
        let bind_group = self.make_group(
            &format!("materials.{name}"),
            layout,
            block,
            size,
            compiled,
            &values,
        )?;
        if let Some((_, old_group)) = old {
            self.device.destroy_bind_group(old_group);
        }
        self.next_write += 1;
        let written = self.next_write;
        if let Some(entry) = self.instances.get_mut(name) {
            entry.bound = Some(Bound {
                serial,
                block,
                bind_group,
                pipes,
                back: None,
                shadow: None,
                written,
            });
            entry.rebind = false;
        }
        Ok(())
    }

    // ---------- Virtual textures (REND-39) ----------

    /// Binds virtual texture parameters to the textures `bindings` holds, by name; usually a
    /// `VirtualTextureFeature`'s ([`euc_renderer_vt::VirtualTextures::bindings`]). Without it,
    /// or for a name it does not hold, a parameter samples a mid-grey placeholder.
    pub fn set_virtual_textures(&mut self, bindings: SharedVtBindings) {
        self.vt = Some(bindings);
        self.vt_revision = None;
    }

    /// Rebinds every instance with a virtual texture parameter when the table's handles
    /// changed: a texture was added or removed, or the feedback buffer grew.
    fn follow_virtual_textures(&mut self) {
        let revision = self
            .vt
            .as_ref()
            .map(|t| t.lock().unwrap_or_else(|p| p.into_inner()).revision);
        if revision == self.vt_revision {
            return;
        }
        self.vt_revision = revision;
        for entry in self.instances.values_mut() {
            if entry
                .values
                .values
                .values()
                .any(|v| matches!(v, ParameterValue::VirtualTexture(_)))
            {
                entry.rebind = true;
            }
        }
    }

    fn vt_placeholder(&mut self) -> Result<&VtPlaceholder, MaterialError> {
        if self.vt_placeholder.is_none() {
            let device = &self.device;
            let params = VtParams {
                size: [1, 1],
                page_texels: 1,
                border: 0,
                mips: 1,
                vt_index: 0,
                slot_texels: 1,
                slots_per_side: 1,
                atlas_texels: 1.0,
                lod_bias: 0.0,
                feedback_bias: 0.0,
                address: 0,
                fallback: VT_PLACEHOLDER_COLOR,
                // Every tap reads the placeholder colour: one is enough.
                anisotropy: 1,
            };
            let params = device.create_buffer_init(
                &BufferDesc::new(
                    "materials.vt_placeholder.params",
                    VtParams::BYTES,
                    BufferUsage::UNIFORM,
                ),
                &params.to_bytes(),
            )?;
            let table = device.create_texture(&TextureDesc::d2(
                "materials.vt_placeholder.table",
                1,
                1,
                Format::R32Uint,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            device.write_texture(table, &TextureRegion::full(1, 1), &[0; 4], None)?;
            let atlas = device.create_texture(&TextureDesc::d2(
                "materials.vt_placeholder.atlas",
                1,
                1,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            device.write_texture(
                atlas,
                &TextureRegion::full(1, 1),
                &[128, 128, 128, 255],
                None,
            )?;
            let mut sampler = SamplerDesc::linear("materials.vt_placeholder.sampler");
            sampler.mip_filter = FilterMode::Nearest;
            let sampler = device.create_sampler(&sampler)?;
            let header = VtFeedbackHeader::default();
            let mut bytes = header.to_bytes().to_vec();
            bytes.extend([0u8; 8]);
            let feedback = device.create_buffer_init(
                &BufferDesc::new(
                    "materials.vt_placeholder.feedback",
                    bytes.len() as u64,
                    BufferUsage::STORAGE,
                ),
                &bytes,
            )?;
            self.vt_placeholder = Some(VtPlaceholder {
                params,
                table,
                atlas,
                sampler,
                feedback,
            });
        }
        Ok(self.vt_placeholder.as_ref().expect("made above"))
    }

    /// Group 3's virtual texture entries from `first`: the atlas sampler, the feedback buffer,
    /// then per parameter its `VtParams`, indirection texture and atlas
    /// ([`crate::shader::material_layout_desc`]).
    fn vt_entries(
        &mut self,
        first: u32,
        compiled: &CompiledGraph,
        values: &ParameterBlock,
    ) -> Result<Vec<BindGroupEntry>, MaterialError> {
        let table = self
            .vt
            .as_ref()
            .map(|t| t.lock().unwrap_or_else(|p| p.into_inner()).clone());
        let placeholder = self.vt_placeholder()?;
        let (sampler, feedback) = match &table {
            Some(t) => (
                t.sampler.unwrap_or(placeholder.sampler),
                t.feedback.unwrap_or(placeholder.feedback),
            ),
            None => (placeholder.sampler, placeholder.feedback),
        };
        let mut entries = vec![
            BindGroupEntry {
                binding: first,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: first + 1,
                resource: BindingResource::buffer(feedback),
            },
        ];
        for (k, name) in compiled
            .layout
            .virtual_texture_names()
            .into_iter()
            .enumerate()
        {
            let bound = match values.get(name) {
                Some(ParameterValue::VirtualTexture(texture)) => table
                    .as_ref()
                    .and_then(|t| t.textures.get(texture))
                    .map(|b| (b.params, b.table, b.atlas)),
                _ => None,
            };
            let (params, table_texture, atlas) =
                bound.unwrap_or((placeholder.params, placeholder.table, placeholder.atlas));
            let b = first + 2 + 3 * k as u32;
            entries.extend([
                BindGroupEntry {
                    binding: b,
                    resource: BindingResource::buffer(params),
                },
                BindGroupEntry {
                    binding: b + 1,
                    resource: BindingResource::Texture(table_texture),
                },
                BindGroupEntry {
                    binding: b + 2,
                    resource: BindingResource::Texture(atlas),
                },
            ]);
        }
        Ok(entries)
    }

    /// Group 3 over a written parameter block: the block, the default sampler, then the
    /// layout's textures and samplers from `values`.
    fn make_group(
        &mut self,
        label: &str,
        layout: BindGroupLayout,
        block: Block,
        size: u64,
        compiled: &CompiledGraph,
        values: &ParameterBlock,
    ) -> Result<BindGroup, MaterialError> {
        // Texture parameters without a sampler of their own: trilinear, with the anisotropy
        // `r.mat.anisotropy` sets.
        let default_sampler = self.sampler(SamplerValue {
            anisotropy: self.settings.anisotropy,
            ..SamplerValue::default()
        })?;
        let mut entries = vec![
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer {
                    buffer: self.param_buffer,
                    offset: block.offset,
                    size: Some(size),
                },
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(default_sampler),
            },
        ];
        let mut binding = 2;
        for texture in compiled.layout.texture_names() {
            entries.push(BindGroupEntry {
                binding,
                resource: BindingResource::Texture(self.texture(values.get(texture))),
            });
            binding += 1;
        }
        let samplers: Vec<SamplerValue> = compiled
            .layout
            .sampler_names()
            .iter()
            .map(|s| match values.get(s) {
                Some(ParameterValue::Sampler(v)) => *v,
                _ => SamplerValue::default(),
            })
            .collect();
        for value in samplers {
            entries.push(BindGroupEntry {
                binding,
                resource: BindingResource::Sampler(self.sampler(value)?),
            });
            binding += 1;
        }
        if compiled.layout.virtual_textures > 0 {
            entries.extend(self.vt_entries(binding, compiled, values)?);
        }
        Ok(self.device.create_bind_group(&BindGroupDesc {
            label: label.to_string(),
            layout,
            entries,
        })?)
    }

    // ---------- Hot reload from files ----------

    /// Loads a material file (RON) now and reloads it whenever it changes.
    pub fn watch_material_file(&mut self, path: impl Into<PathBuf>) -> Result<(), MaterialError> {
        let path = path.into();
        let text = read(&path)?;
        self.update_material(Material::from_ron(&text)?)?;
        self.watches.push(Watch {
            modified: modified(&path),
            path,
            kind: WatchKind::Material,
        });
        Ok(())
    }

    /// Loads a WGSL include now and reloads it whenever it changes.
    pub fn watch_include_file(
        &mut self,
        name: impl Into<String>,
        path: impl Into<PathBuf>,
    ) -> Result<(), MaterialError> {
        let (name, path) = (name.into(), path.into());
        self.set_include(name.clone(), read(&path)?)?;
        self.watches.push(Watch {
            modified: modified(&path),
            path,
            kind: WatchKind::Include(name),
        });
        Ok(())
    }

    /// Errors from the last file reloads; a failed reload keeps the last good version.
    pub fn file_errors(&self) -> &[(PathBuf, MaterialError)] {
        &self.file_errors
    }

    /// Reloads watched files whose modification time changed. Returns how many reloaded.
    pub fn poll_files(&mut self) -> usize {
        let mut changed = Vec::new();
        for watch in &mut self.watches {
            let now = modified(&watch.path);
            if now != watch.modified {
                watch.modified = now;
                changed.push((watch.path.clone(), watch.kind.clone()));
            }
        }
        let mut reloaded = 0;
        for (path, kind) in changed {
            let result = read(&path).and_then(|text| match kind {
                WatchKind::Material => self.update_material(Material::from_ron(&text)?),
                WatchKind::Include(name) => self.set_include(name, text),
            });
            self.file_errors.retain(|(p, _)| p != &path);
            match result {
                Ok(()) => reloaded += 1,
                Err(err) => self.file_errors.push((path, err)),
            }
        }
        reloaded
    }

    // ---------- Cook ----------

    /// Every pipeline the materials can request: each static-switch permutation, both vertex
    /// paths, and the cull states the material and its instances use. Fails over
    /// `mat.max_permutations` for one material or `mat.surface_permutation_budget` in all.
    pub fn pso_manifest(&mut self) -> Result<PsoManifest, MaterialError> {
        let instances = &self.instances;
        let materials = self.materials.iter().map(|(name, entry)| {
            let mut culls = BTreeSet::from([entry.material.two_sided]);
            culls.extend(
                instances
                    .values()
                    .filter(|i| &i.material == name)
                    .map(|i| i.two_sided),
            );
            (&entry.material, culls)
        });
        let stages: Vec<ParticleVertexStage> =
            self.stages.iter().map(|s| s.stage.clone()).collect();
        let terrain_stages: Vec<TerrainStage> = self
            .terrain_stages
            .iter()
            .map(|s| s.stage.clone())
            .collect();
        let volume_stages: Vec<VolumeStage> =
            self.volume_stages.iter().map(|s| s.stage.clone()).collect();
        let foliage_stages: Vec<FoliageStage> = self
            .foliage_stages
            .iter()
            .map(|s| s.stage.clone())
            .collect();
        manifest_for(
            &self.settings,
            &self.includes,
            &self.shading_models.ids(),
            &self.layouts,
            self.resolve,
            self.uses_card_capture(),
            &stages,
            &terrain_stages,
            &volume_stages,
            &foliage_stages,
            &self.ui_targets,
            materials,
            &mut self.store,
        )
    }

    /// Writes the PSO payload folder (`pso_manifest.ron` and `blobs/*.mpso`) for packaging.
    pub fn cook(&mut self, dir: &Path) -> Result<PsoManifest, MaterialError> {
        let manifest = self.pso_manifest()?;
        write_payload(dir, &manifest, &self.store)?;
        Ok(manifest)
    }

    // ---------- Counters ----------

    pub fn counters(&self) -> MaterialCounters {
        MaterialCounters {
            materials: self.materials.len() as u32,
            instances: self.instances.values().filter(|i| i.id.is_some()).count() as u32,
            drawn: self.drawn,
            fallback: self.fallback,
            modules: self
                .materials
                .values()
                .flat_map(|m| m.slots.values())
                .map(|s| u32::from(s.active.is_some()) + u32::from(s.pending.is_some()))
                .sum(),
            pso_hits: self.pso.hits,
            pso_misses: self.pso.misses,
            pso_compiles: self.pso.compiles,
            pso_live: self.pso.handles.len() as u32,
            pso_released: self.pso.released,
            swaps: self.swaps,
            compile_errors: self.compile_errors,
            param_bytes: self.blocks.used,
            resolvable: self.resolvable,
            decals: self.decals.len() as u32,
            decals_drawn: self.decal_counts[0],
            decals_pending: self.decal_counts[1],
            decals_invalid: self.decal_counts[2],
            particle_stages: self.stages.len() as u32,
            unsettled_stages: self.unsettled.len() as u32,
            particle_fallback: self.particle_fallbacks,
            terrain_stages: self.terrain_stages.len() as u32,
            terrain_fallback: self.terrain_fallbacks,
            volume_stages: self.volume_stages.len() as u32,
            volume_fallback: self.volume_fallbacks,
            foliage_stages: self.foliage_stages.len() as u32,
            foliage_fallback: self.foliage_fallbacks,
            post_drawn: self.post_counts[0],
            post_pending: self.post_counts[1],
            ui_targets: self.ui_targets.len() as u32,
            ui_drawn: self.ui_counts[0],
            ui_pending: self.ui_counts[1],
        }
    }

    /// The WGSL of a material's module for the given switches, as last compiled (active first).
    pub fn wgsl(&self, material: &str, switches: &BTreeMap<String, bool>) -> Option<String> {
        let slot = self.materials.get(material)?.slots.get(switches)?;
        slot.active
            .as_ref()
            .or(slot.pending.as_ref())
            .map(|m| m.compiled.wgsl.clone())
    }
}

/// The PSO payload without a device, for a build machine with no GPU: the pipelines a
/// [`MaterialRuntime`] with the same settings, includes, materials and cull states requests,
/// entry for entry, so a payload cooked here prewarms what that runtime draws.
///
/// A runtime learns its cull states from the instances it is given; here the caller names
/// them with [`PsoCook::add_cull`], or covers both when instances come from content at run
/// time.
#[derive(Clone, Debug, Default)]
pub struct PsoCook {
    settings: MaterialSettings,
    includes: BTreeMap<String, String>,
    layouts: SceneLayouts,
    materials: BTreeMap<String, (Material, BTreeSet<bool>)>,
    resolve: bool,
    card_capture: bool,
    stages: Vec<ParticleVertexStage>,
    terrain_stages: Vec<TerrainStage>,
    volume_stages: Vec<VolumeStage>,
    foliage_stages: Vec<FoliageStage>,
    ui_targets: Vec<Format>,
    /// The shading models the runtime registers, which graphs may name.
    shading_models: BTreeSet<ShadingModelId>,
}

impl PsoCook {
    pub fn new(settings: MaterialSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// Cooks the resolve pipelines a runtime with [`MaterialRuntime::set_resolve`] on requests.
    pub fn set_resolve(&mut self, on: bool) {
        self.resolve = on;
    }

    /// Cooks the card-capture pipeline of every Surface and Masked permutation (LGT-43): what a
    /// runtime requests once lighting's surface cache asks it to capture those materials. Off
    /// by default, and the manifest is then unchanged. A project with SDF GI turns it on, which
    /// adds one `materials.<m>.card` record a permutation to its payload.
    pub fn set_card_capture(&mut self, on: bool) {
        self.card_capture = on;
    }

    /// The same include text the runtime is given with `set_include`.
    pub fn set_include(&mut self, name: impl Into<String>, text: impl Into<String>) {
        self.includes.insert(name.into(), text.into());
    }

    /// The shading models the runtime registers ([`MaterialRuntime::register_shading_model`],
    /// such as [`ShadingModelRegistry::ids`]), so graphs that name them cook. The standard
    /// model needs no entry.
    pub fn set_shading_models(&mut self, ids: BTreeSet<ShadingModelId>) {
        self.shading_models = ids;
    }

    /// Adds a material, culled as it says. Its graph compiles in [`PsoCook::manifest`].
    pub fn add_material(&mut self, material: Material) -> Result<(), MaterialError> {
        if self.materials.contains_key(&material.name) {
            return Err(MaterialError::Duplicate(material.name));
        }
        let domain = material.graph.domain;
        if !domain.is_built() {
            return Err(MaterialError::DomainNotBuilt(domain.name()));
        }
        material.check_options()?;
        let culls = BTreeSet::from([material.two_sided]);
        self.materials
            .insert(material.name.clone(), (material, culls));
        Ok(())
    }

    /// A particle stage the runtime registers: its particle records and fallback are cooked.
    pub fn add_particle_stage(&mut self, stage: ParticleVertexStage) -> Result<(), MaterialError> {
        stage.check()?;
        if self.stages.iter().any(|s| s.name == stage.name) {
            return Err(MaterialError::Format(format!(
                "particle stage {} is registered already",
                stage.name
            )));
        }
        self.stages.push(stage);
        Ok(())
    }

    /// A terrain stage the runtime registers: its terrain records and its `standard.terrain`
    /// pipeline are cooked.
    pub fn add_terrain_stage(&mut self, stage: TerrainStage) -> Result<(), MaterialError> {
        stage.check()?;
        if self.terrain_stages.iter().any(|s| s.name == stage.name) {
            return Err(MaterialError::Format(format!(
                "terrain stage {} is registered already",
                stage.name
            )));
        }
        self.terrain_stages.push(stage);
        Ok(())
    }

    /// A volume stage the runtime registers: its volume records and its `standard.volume`
    /// pipeline are cooked.
    pub fn add_volume_stage(&mut self, stage: VolumeStage) -> Result<(), MaterialError> {
        stage.check()?;
        if self.volume_stages.iter().any(|s| s.name == stage.name) {
            return Err(MaterialError::Format(format!(
                "volume stage {} is registered already",
                stage.name
            )));
        }
        self.volume_stages.push(stage);
        Ok(())
    }

    /// A foliage stage the runtime registers: its foliage records (G-buffer and shadow) and its
    /// `standard.foliage` pipelines are cooked.
    pub fn add_foliage_stage(&mut self, stage: FoliageStage) -> Result<(), MaterialError> {
        stage.check()?;
        if self.foliage_stages.iter().any(|s| s.name == stage.name) {
            return Err(MaterialError::Format(format!(
                "foliage stage {} is registered already",
                stage.name
            )));
        }
        self.foliage_stages.push(stage);
        Ok(())
    }

    /// A UI target format the runtime registers ([`MaterialRuntime::add_ui_target`]): every Ui
    /// material is cooked for it. Registering a format again does nothing.
    pub fn add_ui_target(&mut self, format: Format) -> Result<(), MaterialError> {
        if !self.ui_targets.contains(&format) {
            self.ui_targets.push(format);
        }
        Ok(())
    }

    /// A cull state an instance of `material` uses: its `two_sided`.
    pub fn add_cull(&mut self, material: &str, two_sided: bool) -> Result<(), MaterialError> {
        let (_, culls) = self
            .materials
            .get_mut(material)
            .ok_or_else(|| MaterialError::Unknown(material.to_string()))?;
        culls.insert(two_sided);
        Ok(())
    }

    /// Adds a material in both cull states, for instances that come from content at run time
    /// and may override its `two_sided`.
    pub fn add_material_both_sides(&mut self, material: Material) -> Result<(), MaterialError> {
        let name = material.name.clone();
        self.add_material(material)?;
        for two_sided in [false, true] {
            self.add_cull(&name, two_sided)?;
        }
        Ok(())
    }

    /// The engine's standard payload: what a runtime with these settings and the standard
    /// opaque material ([`STANDARD_OPAQUE`](crate::STANDARD_OPAQUE)) requests when its instances
    /// come from content, such as glTF files, which decide at run time which of their materials
    /// are double-sided. That is the standard material in both cull states, on both vertex
    /// paths. A game whose runtime holds more materials adds them to the cook.
    pub fn standard(settings: MaterialSettings) -> Result<Self, MaterialError> {
        let mut cook = Self::new(settings);
        cook.add_material_both_sides(crate::standard_material(crate::MaterialDomain::Surface))?;
        Ok(cook)
    }

    /// The manifest [`MaterialRuntime::pso_manifest`] gives for the same materials and cull
    /// states, with the shaders it names.
    fn build(&self) -> Result<(PsoManifest, ShaderStore), MaterialError> {
        let mut store = ShaderStore::default();
        let materials = self
            .materials
            .values()
            .map(|(material, culls)| (material, culls.clone()));
        let manifest = manifest_for(
            &self.settings,
            &self.includes,
            &self.shading_models,
            &self.layouts,
            self.resolve,
            self.card_capture,
            &self.stages,
            &self.terrain_stages,
            &self.volume_stages,
            &self.foliage_stages,
            &self.ui_targets,
            materials,
            &mut store,
        )?;
        Ok((manifest, store))
    }

    pub fn manifest(&self) -> Result<PsoManifest, MaterialError> {
        self.build().map(|(manifest, _)| manifest)
    }

    /// Writes the PSO payload folder (`pso_manifest.ron` and `blobs/*.mpso`), as
    /// [`MaterialRuntime::cook`] does.
    pub fn cook(&self, dir: &Path) -> Result<PsoManifest, MaterialError> {
        let (manifest, store) = self.build()?;
        write_payload(dir, &manifest, &store)?;
        Ok(manifest)
    }
}

fn compile_options(
    settings: &MaterialSettings,
    includes: &BTreeMap<String, String>,
    shading_models: &BTreeSet<ShadingModelId>,
    switches: &BTreeMap<String, bool>,
) -> CompileOptions {
    CompileOptions {
        switches: switches.clone(),
        includes: includes.clone(),
        limits: Some(settings.cost_limits()),
        variant: ShaderVariant::Raster,
        shading_models: shading_models.clone(),
        vt_residency: false,
        particle_lighting: ParticleLighting::default(),
    }
}

/// [`compile_options`] for the resolve variant.
fn resolve_options(
    settings: &MaterialSettings,
    includes: &BTreeMap<String, String>,
    shading_models: &BTreeSet<ShadingModelId>,
    switches: &BTreeMap<String, bool>,
) -> CompileOptions {
    CompileOptions {
        variant: ShaderVariant::Resolve,
        ..compile_options(settings, includes, shading_models, switches)
    }
}

/// A material's G-buffer pipeline (forward, for a translucent one) of renderer draw bin `bin`
/// and one cull state. A two-sided one is labelled `<material>.two_sided`.
fn record(
    material: &str,
    compiled: &CompiledGraph,
    bin: u32,
    two_sided: bool,
    layouts: &SceneLayouts,
) -> PsoRecord {
    let label = if two_sided {
        format!("{material}.two_sided")
    } else {
        material.to_string()
    };
    // Translucent materials draw in the renderer's translucency pass, not the G-buffer.
    let pass = if compiled.domain == MaterialDomain::Translucent {
        MaterialPass::Forward
    } else {
        MaterialPass::GBuffer
    };
    material_pipeline(
        &label,
        compiled,
        pass,
        VertexPath::of_bin(bin),
        two_sided,
        bin_is_mirrored(bin),
        layouts,
    )
}

/// A two-sided translucent material's back-face forward pipeline of draw bin `bin`, labelled
/// `<material>.two_sided.forward_back`.
fn forward_back_record(
    material: &str,
    compiled: &CompiledGraph,
    bin: u32,
    layouts: &SceneLayouts,
) -> PsoRecord {
    material_pipeline(
        &format!("{material}.two_sided"),
        compiled,
        MaterialPass::ForwardBack,
        VertexPath::of_bin(bin),
        true,
        bin_is_mirrored(bin),
        layouts,
    )
}

/// A masked material's alpha-tested shadow depth pipeline for one vertex path.
fn shadow_record(
    material: &str,
    compiled: &CompiledGraph,
    path: VertexPath,
    layouts: &SceneLayouts,
) -> PsoRecord {
    material_pipeline(
        material,
        compiled,
        MaterialPass::Shadow,
        path,
        true,
        false,
        layouts,
    )
}

/// Every pipeline `materials` can request, each with the cull states it is drawn with:
/// each static-switch permutation in every draw bin (both vertex paths, upright and mirrored),
/// plus the shadow pipelines of masked materials, and with `resolve` the resolve pipeline of
/// each Surface permutation (not counted against the permutation budgets). Decal materials give one decal pipeline per module and
/// particle materials one per module and stage (two for a LitPerPixel material on a stage with a
/// pixel part), and each stage has its fallback. Shared by
/// [`MaterialRuntime::pso_manifest`] and [`PsoCook`], so the two agree. Materials no pass
/// draws are left out.
#[allow(clippy::too_many_arguments)]
fn manifest_for<'a>(
    settings: &MaterialSettings,
    includes: &BTreeMap<String, String>,
    shading_models: &BTreeSet<ShadingModelId>,
    layouts: &SceneLayouts,
    resolve: bool,
    card_capture: bool,
    stages: &[ParticleVertexStage],
    terrain_stages: &[TerrainStage],
    volume_stages: &[VolumeStage],
    foliage_stages: &[FoliageStage],
    ui_targets: &[Format],
    materials: impl IntoIterator<Item = (&'a Material, BTreeSet<bool>)>,
    store: &mut ShaderStore,
) -> Result<PsoManifest, MaterialError> {
    let mut manifest = PsoManifest::default();
    let (mut surface, mut decal, mut particle, mut terrain, mut post, mut ui, mut volume) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    for (material, culls) in materials {
        let domain = material.graph.domain;
        if !domain.is_drawn() {
            continue;
        }
        let permutations = switch_permutations(&material.graph);
        let count = permutation_count(&material.graph);
        if count > settings.max_permutations {
            return Err(MaterialError::PermutationBudget {
                module: material.name.clone(),
                count,
                budget: settings.max_permutations,
            });
        }
        match domain {
            MaterialDomain::Decal => decal += count,
            // A per-pixel lit material has a second pipeline on each stage with a pixel part.
            MaterialDomain::Particle => {
                let pixel = if material.particle.lighting == ParticleLighting::LitPerPixel {
                    stages.iter().filter(|s| s.pixel.is_some()).count()
                } else {
                    0
                };
                particle += count * (stages.len() + pixel) as u32;
            }
            MaterialDomain::Terrain => terrain += count * terrain_stages.len() as u32,
            MaterialDomain::PostProcess => post += count,
            MaterialDomain::Ui => ui += count * ui_targets.len() as u32,
            MaterialDomain::Volume => volume += count * volume_stages.len() as u32,
            // A G-buffer surface: against the Surface budget, as translucent modules are. Each
            // stage has two pipelines of the one module.
            MaterialDomain::Foliage => surface += count * foliage_stages.len() as u32,
            _ => surface += count,
        }
        for switches in permutations {
            let compiled = material.graph.compile(&CompileOptions {
                particle_lighting: material.particle.lighting,
                ..compile_options(settings, includes, shading_models, &switches)
            })?;
            store.add(&compiled);
            match domain {
                MaterialDomain::Decal => {
                    manifest.add(decal_pipeline(
                        &material.name,
                        &compiled,
                        material.decal.channels,
                        layouts,
                    ));
                    continue;
                }
                MaterialDomain::PostProcess => {
                    manifest.add(post_pipeline(&material.name, &compiled, layouts));
                    continue;
                }
                MaterialDomain::Volume => {
                    for stage in volume_stages {
                        let (text, hash) = volume_module(&compiled, stage);
                        store.add_text(hash, &text);
                        manifest.add(volume_pipeline(&material.name, &compiled, stage, layouts));
                    }
                    continue;
                }
                MaterialDomain::Ui => {
                    for format in ui_targets {
                        manifest.add(ui_pipeline(&material.name, &compiled, *format));
                    }
                    continue;
                }
                MaterialDomain::Particle => {
                    for stage in stages {
                        let (text, hash) = particle_module(&compiled, stage);
                        store.add_text(hash, &text);
                        manifest.add(particle_pipeline(
                            &material.name,
                            &compiled,
                            stage,
                            material.particle.lighting,
                            layouts,
                        ));
                        if let Some(record) =
                            particle_pixel_pipeline(&material.name, &compiled, stage, layouts)
                        {
                            manifest.add(record);
                        }
                    }
                    continue;
                }
                MaterialDomain::Terrain => {
                    for stage in terrain_stages {
                        let (text, hash) = terrain_module(&compiled, stage);
                        store.add_text(hash, &text);
                        manifest.add(terrain_pipeline(&material.name, &compiled, stage, layouts));
                    }
                    continue;
                }
                MaterialDomain::Foliage => {
                    for stage in foliage_stages {
                        let (text, hash) = foliage_module(&compiled, stage);
                        store.add_text(hash, &text);
                        for pass in FoliagePass::BOTH {
                            manifest.add(foliage_pipeline(
                                &material.name,
                                &compiled,
                                stage,
                                pass,
                                layouts,
                            ));
                        }
                    }
                    continue;
                }
                _ => {}
            }
            for two_sided in &culls {
                for bin in 0..WINDING_BINS {
                    manifest.add(record(&material.name, &compiled, bin, *two_sided, layouts));
                }
                if *two_sided && compiled.domain == MaterialDomain::Translucent {
                    for bin in 0..WINDING_BINS {
                        manifest.add(forward_back_record(&material.name, &compiled, bin, layouts));
                    }
                }
            }
            if compiled.domain == MaterialDomain::Masked {
                for path in VertexPath::BOTH {
                    manifest.add(shadow_record(&material.name, &compiled, path, layouts));
                }
            }
            if resolve && compiled.domain == MaterialDomain::Surface {
                let resolved = material.graph.compile(&resolve_options(
                    settings,
                    includes,
                    shading_models,
                    &switches,
                ))?;
                store.add(&resolved);
                manifest.add(resolve_pipeline(&material.name, &resolved, layouts));
            }
            if card_capture && card_capture_domain(compiled.domain) {
                let card = material.graph.compile(&CompileOptions {
                    variant: ShaderVariant::CardCapture,
                    ..compile_options(settings, includes, shading_models, &switches)
                })?;
                store.add(&card);
                manifest.add(card_capture_pipeline(&material.name, &card));
            }
        }
    }
    if !stages.is_empty() {
        let fallback = standard_particle_material()
            .graph
            .compile(&compile_options(
                settings,
                includes,
                shading_models,
                &BTreeMap::new(),
            ))?;
        store.add(&fallback);
        for stage in stages {
            let (text, hash) = particle_module(&fallback, stage);
            store.add_text(hash, &text);
            for record in fallback_records(&fallback, stage, layouts) {
                manifest.add(record);
            }
        }
    }
    if !terrain_stages.is_empty() {
        let standard = standard_terrain_material().graph.compile(&compile_options(
            settings,
            includes,
            shading_models,
            &BTreeMap::new(),
        ))?;
        store.add(&standard);
        for stage in terrain_stages {
            let (text, hash) = terrain_module(&standard, stage);
            store.add_text(hash, &text);
            manifest.add(terrain_standard_record(&standard, stage, layouts));
        }
    }
    if !volume_stages.is_empty() {
        let standard = standard_volume_material().graph.compile(&compile_options(
            settings,
            includes,
            shading_models,
            &BTreeMap::new(),
        ))?;
        store.add(&standard);
        for stage in volume_stages {
            let (text, hash) = volume_module(&standard, stage);
            store.add_text(hash, &text);
            manifest.add(volume_standard_record(&standard, stage, layouts));
        }
    }
    if !foliage_stages.is_empty() {
        let standard = standard_foliage_material().graph.compile(&compile_options(
            settings,
            includes,
            shading_models,
            &BTreeMap::new(),
        ))?;
        store.add(&standard);
        for stage in foliage_stages {
            let (text, hash) = foliage_module(&standard, stage);
            store.add_text(hash, &text);
            for record in foliage_standard_records(&standard, stage, layouts) {
                manifest.add(record);
            }
        }
    }
    for (module, count, budget) in [
        (
            "the Terrain domain",
            terrain,
            settings.terrain_permutation_budget,
        ),
        (
            "the Surface domain",
            surface,
            settings.surface_permutation_budget,
        ),
        ("the Decal domain", decal, settings.decal_permutation_budget),
        (
            "the Particle domain",
            particle,
            settings.particle_permutation_budget,
        ),
        (
            "the PostProcess domain",
            post,
            settings.post_permutation_budget,
        ),
        ("the Ui domain", ui, settings.ui_permutation_budget),
        (
            "the Volume domain",
            volume,
            settings.volume_permutation_budget,
        ),
    ] {
        if count > budget {
            return Err(MaterialError::PermutationBudget {
                module: module.into(),
                count,
                budget,
            });
        }
    }
    Ok(manifest)
}

/// The default material's parameters for an instance: the uber fallback while its pipelines
/// compile, read from the usual parameter names.
fn fallback_params(values: &ParameterBlock) -> MaterialParams {
    let mut params = MaterialParams::default();
    let get = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| values.get(n).and_then(ParameterValue::components))
    };
    if let Some(c) = get(&["base_color_factor", "base_color", "color"]) {
        let alpha = match values.get("base_color_factor").or(values.get("base_color")) {
            Some(ParameterValue::Vec3(_)) => 1.0,
            _ => c[3],
        };
        params.base_color = [c[0], c[1], c[2], alpha];
    }
    if let Some(c) = get(&["emissive_factor", "emissive"]) {
        params.emissive = [c[0], c[1], c[2]];
    }
    if let Some(c) = get(&["roughness_factor", "roughness"]) {
        params.roughness = c[0];
    }
    if let Some(c) = get(&["metallic_factor", "metallic"]) {
        params.metallic = c[0];
    }
    params
}

fn uses_include(graph: &MaterialGraph, include: &str) -> bool {
    graph
        .nodes
        .iter()
        .any(|n| matches!(&n.op, NodeOp::Custom { include: i, .. } if i == include))
}

fn read(path: &Path) -> Result<String, MaterialError> {
    std::fs::read_to_string(path)
        .map_err(|err| MaterialError::Io(format!("{}: {err}", path.display())))
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten decals at distinct positions, and their records' bytes relative to the origin.
    fn ten_decals() -> (Decals, Vec<crate::DecalId>) {
        let decals = Decals::new();
        let ids = (0..10)
            .map(|i| {
                let at = WorldPos::ORIGIN.offset(euc_math::Vec3::new(i as f32, 0.0, 0.0));
                decals
                    .add(crate::DecalDesc::new(
                        MaterialId(3),
                        at,
                        euc_math::Quat::IDENTITY,
                    ))
                    .unwrap()
            })
            .collect();
        (decals, ids)
    }

    fn expected(table: &DecalTable) -> Vec<u8> {
        (0..table.slot_count() as u32)
            .flat_map(|slot| {
                table
                    .desc_at(slot)
                    .map_or([0.0; 16], |d| d.record(WorldPos::ORIGIN))
            })
            .flat_map(f32::to_le_bytes)
            .collect()
    }

    /// Uploads into `memory`, failing the `fail_at`-th write (from 0); returns the writes made.
    fn upload(
        table: &mut DecalTable,
        full: bool,
        memory: &mut [u8],
        fail_at: Option<usize>,
    ) -> (Result<(), ()>, usize) {
        let mut writes = 0;
        let result = upload_decal_records(table, full, WorldPos::ORIGIN, |offset, bytes| {
            let k = writes;
            writes += 1;
            if Some(k) == fail_at {
                return Err(());
            }
            memory[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
            Ok(())
        });
        (result, writes)
    }

    #[test]
    fn a_failed_decal_upload_retries_every_unwritten_slot() {
        let (decals, ids) = ten_decals();
        let mut table = decals.lock();
        let mut memory = vec![0u8; 10 * DECAL_RECORD_BYTES as usize];

        // The growth path, through the flag `update_decals` keeps: a new buffer is all zeros
        // and needs a full upload. The first fails after one write, so the flag stays set and
        // the next upload, which nothing marked, is full again and leaves no slot zero.
        let mut needs_full = true;
        let mut writes = 0;
        let failed = sync_decal_records(&mut table, &mut needs_full, WorldPos::ORIGIN, |_, _| {
            writes += 1;
            Err(())
        });
        assert_eq!((failed, writes), (Err(()), 1));
        assert!(needs_full, "a failed full upload keeps the flag");
        assert!(memory.iter().all(|b| *b == 0));
        // The failure marks the unwritten slots again too. Drop those marks, so only the flag
        // can make the retry cover every slot.
        assert_eq!(table.dirty_len(), 10);
        table.take_dirty();
        let mut writes = 0;
        sync_decal_records(
            &mut table,
            &mut needs_full,
            WorldPos::ORIGIN,
            |offset, bytes| {
                writes += 1;
                let at = offset as usize;
                memory[at..at + bytes.len()].copy_from_slice(bytes);
                Ok::<(), ()>(())
            },
        )
        .unwrap();
        assert!(!needs_full);
        assert_eq!(writes, 1, "one write covers every slot");
        assert_eq!(memory, expected(&table));
        assert!(
            memory
                .chunks(DECAL_RECORD_BYTES as usize)
                .all(|record| record.iter().any(|b| *b != 0)),
            "no slot is left at zero"
        );
        assert_eq!(table.dirty_len(), 0);
        drop(table);

        // The incremental path: three ranges, the second write fails.
        for &k in &[2, 3, 5, 7, 8] {
            decals.set_fade(ids[k], 0.25).unwrap();
        }
        let mut table = decals.lock();
        let (result, writes) = upload(&mut table, false, &mut memory, Some(1));
        assert_eq!((result, writes), (Err(()), 2));
        // Slots 5, 7 and 8 were not written and are marked again; 2 and 3 landed.
        assert_eq!(table.dirty_len(), 3);
        assert_ne!(memory, expected(&table));
        assert_eq!(upload(&mut table, false, &mut memory, None), (Ok(()), 2));
        assert_eq!(memory, expected(&table));
        assert_eq!(table.dirty_len(), 0);
    }

    /// A `domain` material with `switches` static switches, each choosing its own colour.
    fn switched(name: &str, domain: MaterialDomain, switches: usize) -> Material {
        let mut g = crate::MaterialGraph::new(domain);
        let mut colour = g.add(crate::NodeOp::Constant {
            value: vec![1.0, 1.0, 1.0],
        });
        for i in 0..switches {
            let switch = format!("s{i}");
            g.static_switches.push(crate::StaticSwitchDecl {
                name: switch.clone(),
                default: false,
            });
            let on = g.add(crate::NodeOp::Constant {
                value: vec![0.5, 0.25, i as f32],
            });
            let node = g.add(crate::NodeOp::StaticSwitch { name: switch });
            g.connect(on, "out", node, "on");
            g.connect(colour, "out", node, "off");
            colour = node;
        }
        // A post material reads its colour from emissive.
        let pin = if domain == MaterialDomain::PostProcess {
            "emissive"
        } else {
            "base_color"
        };
        g.connect_output(colour, "out", pin);
        let opacity = g.add(crate::NodeOp::Constant { value: vec![1.0] });
        g.connect_output(opacity, "out", "opacity");
        Material::new(name, g)
    }

    fn stage() -> ParticleVertexStage {
        ParticleVertexStage {
            name: "unit".into(),
            wgsl: String::new(),
            entry: "vs_unit".into(),
            lit_entry: None,
            volume_entries: None,
            pixel: None,
            layout: euc_rhi::BindGroupLayoutDesc::new("unit", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        }
    }

    #[test]
    fn lit_entry_is_checked() {
        for lit in [String::new(), stage().entry] {
            let mut cook = PsoCook::new(MaterialSettings::default());
            let bad = ParticleVertexStage {
                lit_entry: Some(lit.clone()),
                volume_entries: None,
                ..stage()
            };
            match cook.add_particle_stage(bad) {
                Err(MaterialError::Format(message)) => {
                    assert!(message.contains("particle stage unit"), "{message}")
                }
                other => panic!("{lit:?}: {other:?}"),
            }
        }
        let mut cook = PsoCook::new(MaterialSettings::default());
        cook.add_particle_stage(ParticleVertexStage {
            lit_entry: Some("vs_unit_lit".into()),
            volume_entries: None,
            ..stage()
        })
        .unwrap();
    }

    fn budget_error(cook: &PsoCook) -> (String, u32, u32) {
        match cook.manifest() {
            Err(MaterialError::PermutationBudget {
                module,
                count,
                budget,
            }) => (module, count, budget),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn translucent_counts_against_the_surface_budget() {
        let settings = MaterialSettings {
            max_permutations: 64,
            surface_permutation_budget: 64,
            ..MaterialSettings::default()
        };
        let mut cook = PsoCook::new(settings);
        for i in 0..2 {
            cook.add_material(switched(&format!("s{i}"), MaterialDomain::Surface, 4))
                .unwrap();
        }
        assert!(cook.manifest().is_ok());
        cook.add_material(switched("t", MaterialDomain::Translucent, 4))
            .unwrap();
        // 2^4 switch combinations on two vertex paths each.
        assert_eq!(budget_error(&cook), ("the Surface domain".into(), 96, 64));
    }

    fn terrain_stage(name: &str) -> TerrainStage {
        TerrainStage {
            name: name.into(),
            wgsl: "fn terrain_layer_texel(map: u32, layer: u32, uv: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>) -> vec4<f32> { return vec4<f32>(1.0); }".into(),
            vertex_entry: "vs_unit".into(),
            fragment_entry: "fs_unit".into(),
            layout: euc_rhi::BindGroupLayoutDesc::new("unit.data", Vec::new()),
            layers_layout: euc_rhi::BindGroupLayoutDesc::new("unit.layers", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
            targets: None,
        }
    }

    fn volume_stage(name: &str) -> VolumeStage {
        VolumeStage {
            name: name.into(),
            wgsl: "@compute @workgroup_size(1) fn cs_unit() {}".into(),
            entry: "cs_unit".into(),
            layout: euc_rhi::BindGroupLayoutDesc::new("unit.data", Vec::new()),
            inputs_layout: euc_rhi::BindGroupLayoutDesc::new("unit.inputs", Vec::new()),
        }
    }

    #[test]
    fn volume_permutations_count_once_a_stage_against_their_budget() {
        let cook = |stages: &[&str], materials: usize| {
            let mut cook = PsoCook::new(MaterialSettings {
                volume_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            for i in 0..materials {
                cook.add_material(switched(&format!("v{i}"), MaterialDomain::Volume, 2))
                    .unwrap();
            }
            for stage in stages {
                cook.add_volume_stage(volume_stage(stage)).unwrap();
            }
            cook
        };
        let fits = cook(&["a"], 2).manifest().unwrap();
        let labels: Vec<&str> = fits.records.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 7, "{labels:?}");
        assert_eq!(
            labels
                .iter()
                .filter(|l| **l == "materials.v0.volume.a")
                .count(),
            3
        );
        assert_eq!(labels[6], "materials.fallback.volume.a");
        assert_eq!(
            budget_error(&cook(&["a", "b"], 2)),
            ("the Volume domain".into(), 16, 8)
        );
        assert!(cook(&[], 3).manifest().unwrap().records.is_empty());
        // A stage is registered once.
        let mut twice = cook(&["a"], 0);
        assert!(twice.add_volume_stage(volume_stage("a")).is_err());
        // The pipeline: a compute stage's entry, groups 0 to 3.
        match &fits.records[0].spec {
            crate::PipelineSpec::Compute {
                shader, layouts, ..
            } => {
                assert_eq!(shader.entry, "cs_unit");
                assert_eq!(layouts.len(), 4);
                assert_eq!(layouts[1].label, "unit.data");
                assert_eq!(layouts[2].label, "unit.inputs");
            }
            other => panic!("{other:?}"),
        }
    }

    /// VFX-17: a LitPerPixel material has two pipelines on a stage with a pixel part, and both
    /// count.
    #[test]
    fn per_pixel_particles_count_twice_a_stage_with_a_pixel_part() {
        let stage = |name: &str, pixel: bool| crate::ParticleVertexStage {
            name: name.into(),
            wgsl: "// a stage\n".into(),
            entry: "vs_unit".into(),
            lit_entry: Some("vs_lit".into()),
            volume_entries: None,
            pixel: pixel.then(|| crate::ParticlePixelStage {
                wgsl: "// its pixel part\n".into(),
                entry: "vs_pixel".into(),
            }),
            layout: euc_rhi::BindGroupLayoutDesc::new("unit", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        };
        let cook = |lighting, stages: &[(&str, bool)]| {
            let mut cook = PsoCook::new(MaterialSettings {
                particle_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            // Four permutations.
            let mut material = switched("p", MaterialDomain::Particle, 2);
            material.particle.lighting = lighting;
            cook.add_material(material).unwrap();
            for (name, pixel) in stages {
                cook.add_particle_stage(stage(name, *pixel)).unwrap();
            }
            cook
        };
        let labels = |cook: &PsoCook, label: &str| {
            let manifest = cook.manifest().unwrap();
            manifest.records.iter().filter(|r| r.label == label).count()
        };
        let per_pixel = ParticleLighting::LitPerPixel;
        let one = cook(per_pixel, &[("a", true)]);
        let vertex = labels(&one, "materials.p.particle.a");
        assert!(vertex > 0);
        assert_eq!(labels(&one, "materials.p.particle.a_pixel"), vertex);
        // Eight pipelines fill the budget of eight; another stage of either kind is over.
        assert_eq!(
            budget_error(&cook(per_pixel, &[("a", true), ("b", false)])),
            ("the Particle domain".into(), 12, 8)
        );
        assert_eq!(
            budget_error(&cook(per_pixel, &[("a", true), ("b", true)])),
            ("the Particle domain".into(), 16, 8)
        );
        // Once on a stage without the part, and once for every other lighting.
        let plain = cook(per_pixel, &[("a", false), ("b", false)]);
        assert_eq!(labels(&plain, "materials.p.particle.a_pixel"), 0);
        let lit = cook(ParticleLighting::Lit, &[("a", true), ("b", true)]);
        assert_eq!(labels(&lit, "materials.p.particle.a_pixel"), 0);
    }

    fn foliage_stage(name: &str) -> FoliageStage {
        FoliageStage {
            name: name.into(),
            wgsl: "@vertex fn vs_unit() -> FoliageVarying { var o: FoliageVarying; return o; }\n\
                   @vertex fn vs_unit_shadow() -> FoliageVarying { var o: FoliageVarying; return o; }"
                .into(),
            vertex_entry: "vs_unit".into(),
            shadow_vertex_entry: Some("vs_unit_shadow".into()),
            layout: euc_rhi::BindGroupLayoutDesc::new("unit.data", Vec::new()),
            inputs_layout: euc_rhi::BindGroupLayoutDesc::new("unit.inputs", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        }
    }

    #[test]
    fn foliage_permutations_count_twice_a_stage_against_the_surface_budget() {
        let cook = |stages: &[&str], materials: usize| {
            let mut cook = PsoCook::new(MaterialSettings {
                surface_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            for i in 0..materials {
                cook.add_material(switched(&format!("f{i}"), MaterialDomain::Foliage, 2))
                    .unwrap();
            }
            for stage in stages {
                cook.add_foliage_stage(foliage_stage(stage)).unwrap();
            }
            cook
        };
        let fits = cook(&["a"], 2).manifest().unwrap();
        let labels: Vec<&str> = fits.records.iter().map(|r| r.label.as_str()).collect();
        // Two materials of three modules, each with a G-buffer and a shadow pipeline, then the
        // standard material's two.
        assert_eq!(labels.len(), 2 * 3 * 2 + 2, "{labels:?}");
        for label in ["materials.f0.foliage.a", "materials.f0.foliage_shadow.a"] {
            assert_eq!(labels.iter().filter(|l| **l == label).count(), 3, "{label}");
        }
        assert_eq!(
            labels[labels.len() - 2..],
            [
                "materials.fallback.foliage.a",
                "materials.fallback.foliage_shadow.a"
            ]
        );
        assert_eq!(
            budget_error(&cook(&["a", "b"], 2)),
            ("the Surface domain".into(), 16, 8)
        );
        assert!(cook(&[], 3).manifest().unwrap().records.is_empty());
        let mut twice = cook(&["a"], 0);
        assert!(twice.add_foliage_stage(foliage_stage("a")).is_err());
        // The pipelines: the stage's entries over the G-buffer or depth alone, no culling,
        // groups 0 to 3.
        for (record, entry, fragment, targets) in [
            (&fits.records[0], "vs_unit", crate::FS_FOLIAGE, 5),
            (
                &fits.records[1],
                "vs_unit_shadow",
                crate::FS_FOLIAGE_DEPTH,
                0,
            ),
        ] {
            match &record.spec {
                crate::PipelineSpec::Graphics {
                    vertex,
                    fragment: Some(fs),
                    raster,
                    color_targets,
                    layouts,
                    depth: Some(depth),
                    ..
                } => {
                    assert_eq!(
                        (vertex.entry.as_str(), fs.entry.as_str()),
                        (entry, fragment)
                    );
                    assert_eq!(color_targets.len(), targets);
                    assert_eq!(raster.cull, euc_rhi::CullMode::None);
                    assert!(depth.write);
                    assert_eq!(layouts.len(), 4);
                    assert_eq!(layouts[1].label, "unit.data");
                    assert_eq!(layouts[2].label, "unit.inputs");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn ui_permutations_count_once_a_target_against_their_budget() {
        use euc_rhi::Format;
        let cook = |targets: &[Format], materials: usize| {
            let mut cook = PsoCook::new(MaterialSettings {
                ui_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            for i in 0..materials {
                cook.add_material(switched(&format!("u{i}"), MaterialDomain::Ui, 2))
                    .unwrap();
            }
            for format in targets {
                cook.add_ui_target(*format).unwrap();
                // A second registration of the same format adds nothing.
                cook.add_ui_target(*format).unwrap();
            }
            cook
        };
        // Two materials of four permutations on one target fit; on two targets they do not.
        let fits = cook(&[Format::Rgba8UnormSrgb], 2).manifest().unwrap();
        let labels: Vec<&str> = fits.records.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 6, "{labels:?}");
        assert_eq!(
            labels
                .iter()
                .filter(|l| **l == "materials.u0.ui.rgba8unormsrgb")
                .count(),
            3
        );
        assert_eq!(
            budget_error(&cook(&[Format::Rgba8UnormSrgb, Format::Rgba16Float], 2)),
            ("the Ui domain".into(), 16, 8)
        );
        // With no target there is no UI pipeline to count or cook.
        assert!(cook(&[], 3).manifest().unwrap().records.is_empty());
        // The pipeline: the UI's instance, its groups 0 to 2, one alpha-blended target.
        match &fits.records[0].spec {
            crate::PipelineSpec::Graphics {
                vertex,
                fragment,
                depth,
                color_targets,
                layouts,
                vertex_buffers,
                ..
            } => {
                assert_eq!(vertex.entry, crate::VS_UI);
                assert_eq!(fragment.as_ref().unwrap().entry, crate::FS_UI);
                assert!(depth.is_none());
                assert_eq!(vertex_buffers, &vec![crate::ui_instance_layout()]);
                assert_eq!(color_targets.len(), 1);
                assert_eq!(color_targets[0].format, Format::Rgba8UnormSrgb);
                assert_eq!(color_targets[0].blend, Some(euc_rhi::BlendMode::Alpha));
                assert_eq!(layouts[0], crate::ui_globals_layout_desc());
                assert_eq!(layouts[1], crate::ui_textures_layout_desc());
                assert_eq!(layouts[2], crate::ui_depth_layout_desc());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn post_permutations_count_against_their_budget() {
        let cook = |materials: usize| {
            let mut cook = PsoCook::new(MaterialSettings {
                post_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            for i in 0..materials {
                cook.add_material(switched(&format!("p{i}"), MaterialDomain::PostProcess, 2))
                    .unwrap();
            }
            cook
        };
        // Two materials of four permutations fit; three do not. The second switch hides the
        // first when it is on, so the four permutations are three modules, one record each.
        let fits = cook(2).manifest().unwrap();
        let labels: Vec<&str> = fits.records.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 6, "{labels:?}");
        assert_eq!(
            labels.iter().filter(|l| **l == "materials.p0.post").count(),
            3
        );
        assert_eq!(
            budget_error(&cook(3)),
            ("the PostProcess domain".into(), 12, 8)
        );
        // The pipeline: one triangle into one HDR target, no depth, groups 0 to 3.
        match &fits.records[0].spec {
            crate::PipelineSpec::Graphics {
                vertex,
                fragment,
                depth,
                color_targets,
                layouts,
                vertex_buffers,
                ..
            } => {
                assert_eq!(vertex.entry, crate::VS_POST);
                assert_eq!(fragment.as_ref().unwrap().entry, crate::FS_POST);
                assert!(depth.is_none() && vertex_buffers.is_empty());
                assert_eq!(color_targets.len(), 1);
                assert_eq!(color_targets[0].format, crate::POST_FORMAT);
                assert_eq!(color_targets[0].blend, None);
                assert_eq!(layouts.len(), 4);
                assert_eq!(layouts[1], crate::post_inputs_layout_desc());
                assert_eq!(layouts[2], crate::post_frame_layout_desc());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn terrain_permutations_count_once_a_stage_against_their_budget() {
        let cook = |stages: &[&str], materials: usize| {
            let mut cook = PsoCook::new(MaterialSettings {
                terrain_permutation_budget: 8,
                ..MaterialSettings::default()
            });
            for i in 0..materials {
                cook.add_material(switched(&format!("t{i}"), MaterialDomain::Terrain, 2))
                    .unwrap();
            }
            for stage in stages {
                cook.add_terrain_stage(terrain_stage(stage)).unwrap();
            }
            cook
        };
        // Two materials of four permutations on one stage fit; on two stages they do not.
        // The second switch hides the first when it is on, so the four permutations are
        // three modules, each one record.
        let fits = cook(&["a"], 2).manifest().unwrap();
        let labels: Vec<&str> = fits.records.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 7, "{labels:?}");
        assert_eq!(
            labels
                .iter()
                .filter(|l| **l == "materials.t0.terrain.a")
                .count(),
            3
        );
        assert_eq!(labels[6], "materials.fallback.terrain.a");
        assert_eq!(
            budget_error(&cook(&["a", "b"], 2)),
            ("the Terrain domain".into(), 16, 8)
        );
        assert_eq!(
            budget_error(&cook(&["a"], 3)),
            ("the Terrain domain".into(), 12, 8)
        );
        // With no stage there is no terrain pipeline to count or cook.
        assert!(cook(&[], 3).manifest().unwrap().records.is_empty());
        // The pipeline: the stage's entries over the G-buffer with depth, groups 0 to 3.
        match &fits.records[0].spec {
            crate::PipelineSpec::Graphics {
                vertex,
                fragment,
                depth,
                color_targets,
                layouts,
                raster,
                ..
            } => {
                assert_eq!(vertex.entry, "vs_unit");
                assert_eq!(fragment.as_ref().unwrap().entry, "fs_unit");
                assert!(depth.is_some());
                assert_eq!(color_targets.len(), 5);
                assert_eq!(layouts.len(), 4);
                assert_eq!(layouts[1].label, "unit.data");
                assert_eq!(layouts[2].label, "unit.layers");
                assert_eq!(raster.cull, euc_rhi::CullMode::Back);
            }
            other => panic!("{other:?}"),
        }
        // A stage is checked, and registered once.
        let mut twice = cook(&["a"], 0);
        assert!(twice.add_terrain_stage(terrain_stage("a")).is_err());
        assert!(twice.add_terrain_stage(terrain_stage("Bad Name")).is_err());
    }

    #[test]
    fn decal_and_particle_budgets_fail_the_cook() {
        let mut cook = PsoCook::new(MaterialSettings {
            decal_permutation_budget: 32,
            ..MaterialSettings::default()
        });
        for i in 0..3 {
            cook.add_material(switched(&format!("d{i}"), MaterialDomain::Decal, 4))
                .unwrap();
        }
        assert_eq!(budget_error(&cook), ("the Decal domain".into(), 48, 32));

        let particles = |with_stage: bool| {
            let mut cook = PsoCook::new(MaterialSettings {
                particle_permutation_budget: 64,
                ..MaterialSettings::default()
            });
            for i in 0..5 {
                cook.add_material(switched(&format!("p{i}"), MaterialDomain::Particle, 4))
                    .unwrap();
            }
            if with_stage {
                cook.add_particle_stage(stage()).unwrap();
            }
            cook
        };
        assert_eq!(
            budget_error(&particles(true)),
            ("the Particle domain".into(), 80, 64)
        );
        // With no stage there is no particle pipeline to count.
        assert!(particles(false).manifest().is_ok());

        // A module over mat.max_permutations fails first.
        let mut cook = PsoCook::new(MaterialSettings::default());
        cook.add_material(switched("wide", MaterialDomain::Decal, 5))
            .unwrap();
        let (module, count, budget) = budget_error(&cook);
        assert_eq!((count, budget), (32, 16), "{module}");
        assert!(module.contains("wide"), "{module}");
    }

    #[test]
    fn blocks_are_aligned_and_merge_when_released() {
        let mut blocks = BlockAllocator::new(1024);
        let a = blocks.alloc(48).unwrap();
        let b = blocks.alloc(300).unwrap();
        let c = blocks.alloc(16).unwrap();
        assert_eq!((a.offset, a.size), (0, 256));
        assert_eq!((b.offset, b.size), (256, 512));
        assert_eq!(c.offset, 768);
        assert!(blocks.alloc(16).is_none());
        blocks.release(b);
        blocks.release(a);
        assert_eq!(blocks.free, vec![(0, 768)]);
        assert_eq!(blocks.used, 256);
        assert_eq!(blocks.alloc(700).unwrap().offset, 0);
    }

    #[test]
    fn fallback_params_read_the_usual_names() {
        let mut values = ParameterBlock::default();
        values.values.insert(
            "base_color_factor".into(),
            ParameterValue::Vec4([0.1, 0.2, 0.3, 0.5]),
        );
        values
            .values
            .insert("roughness_factor".into(), ParameterValue::Float(0.25));
        let params = fallback_params(&values);
        assert_eq!(params.base_color, [0.1, 0.2, 0.3, 0.5]);
        assert_eq!(params.roughness, 0.25);
        assert_eq!(params.metallic, 0.0);
    }
}
