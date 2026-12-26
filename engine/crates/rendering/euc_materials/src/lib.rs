//! Materials and shaders v1: the material graph, its WGSL compiler, materials and instances
//! with a GPU parameter buffer, the PSO cache and manifest, and shader hot reload.
//!
//! # Shader front end
//!
//! Slang is the long-term shader front end. v1 emits WGSL directly: the graph compiler writes
//! one WGSL module per static-switch permutation, and `naga` (inside `euc_rhi`) validates it
//! when the pipeline is created. The compiler's output is plain text with a source map, so a
//! Slang back end can replace [`compile()`] without changing materials, instances or the cache.
//!
//! # How materials reach the G-buffer
//!
//! A [`MaterialFeature`] draws every ready material instance at
//! `InsertionPoint::MaterialResolve`, after the renderer's G-buffer pass and before lighting.
//! It loads the G-buffer and depth, binds the instance's group 3 (its parameter block, textures
//! and samplers) and replays the renderer's indirect scene draws. The vertex shader keeps only
//! instances of that material. The renderer's own G-buffer pass skips those instances through
//! `MATERIAL_FLAG_FEATURE_DRAWN`, so the G-buffer layout and contents stay what lighting reads.
//! While a pipeline compiles, the flag stays off and the renderer's default material draws the
//! instance with fallback parameters (`mat.uber_fallback`).
//!
//! In resolve mode ([`MaterialRuntime::set_resolve`], MAT-03), every Surface material also
//! compiles a resolve variant from the same graph walk ([`ShaderVariant::Resolve`]): it reads
//! the visibility buffer's ids, rebuilds the triangle and its perspective-correct barycentrics,
//! samples textures with analytic derivatives, and writes the same G-buffer. When a producer
//! has put the visibility buffer in the graph, the feature draws each resolvable material's bin
//! of 8 × 8 tiles in its pass, then raster-draws everything else: masked materials and those
//! whose resolve pipeline is not ready yet. The id raster and the classification into bins are
//! the renderer's (REND-06).
//!
//! In the same insertion point, `MaterialFeature` then draws decals (MAT-07) over the finished
//! G-buffer, resolved and raster pixels alike: each decal box writes only its material's
//! selected channels, and normals merge in a second pass. Particle materials are drawn by their
//! caller's pass with [`MaterialRuntime::particle_draw`], over a vertex stage the caller
//! registers.
//!
//! Terrain materials (MAT-10) shade one layer of the ground at one point ([`terrain`]). The
//! terrain render feature registers a [`TerrainStage`] that blends a point's layers and
//! writes the G-buffer, and draws with [`MaterialRuntime::terrain_draw`].
//!
//! Post-process materials (MAT-17) say what one pixel of a view becomes from its colour and
//! depth ([`post`]). Post draws a view's post materials before its grade, each as one
//! full-screen pass, with [`MaterialRuntime::post_draw`].
//!
//! UI materials (MAT-18) shade one pixel of a UI quad from its uv and tint ([`ui`]). The UI
//! renderer draws a material quad in its place in the draw list with
//! [`MaterialRuntime::ui_draw`].
//!
//! Volume materials (MAT-16) say what a medium (fog, smoke, cloud) is at one point in space
//! ([`volume`]). A caller registers a compute [`VolumeStage`] that evaluates them where it
//! needs and dispatches with [`MaterialRuntime::volume_dispatch`].
//!
//! Foliage materials (TERR-21) shade one point of a blade, card or leaf whose vertices a
//! caller's [`FoliageStage`] makes ([`foliage`]): into the G-buffer, cut by an alpha mask, and
//! into shadow depth with the same cut. Ground cover draws with
//! [`MaterialRuntime::foliage_draw`].
//!
//! The GPU pipeline object lives in `euc_rhi`. This crate does not pick an OpenUSD licence.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
pub mod compile;
pub mod decal;
pub mod feature;
pub mod foliage;
pub mod graph;
pub mod leaf;
pub mod library;
pub mod material;
pub mod mips;
pub mod params;
pub mod particle;
pub mod post;
pub mod pso;
pub mod runtime;
pub mod settings;
pub mod shader;
pub mod shading;
pub mod terrain;
pub mod ui;
pub mod volume;

#[cfg(feature = "tools")]
pub use agent_surface::{MaterialSurface, MATERIALS_DIR};
pub use compile::{
    card_capture_domain, compile, switch_permutations, validate, validate_with_models,
    wgsl_location, CompileOptions, CompiledGraph, CostLimits, LineOrigin, Severity, ShaderCost,
    ShaderDiagnostic, ShaderIncludes, ShaderVariant, SourceMap, FS_CARD, FS_DECAL, FS_FORWARD,
    FS_GBUFFER, FS_PARTICLE, FS_PARTICLE_LIT, FS_POST, FS_RESOLVE, FS_SHADOW, FS_UI, VS_CARD,
    VS_DECAL, VS_POST, VS_SKINNED, VS_STATIC, VS_TILE, VS_UI,
};
pub use decal::{
    decal_layout_desc, decal_merge_layout_desc, DecalDesc, DecalError, DecalId, Decals,
    DECAL_RECORD_BYTES, DEFAULT_ANGLE_FADE,
};
pub use feature::{MaterialFeature, MATERIAL_PASS};
pub use foliage::{
    foliage_module, FoliageDraw, FoliagePass, FoliageStage, FoliageStageId, FS_FOLIAGE,
    FS_FOLIAGE_DEPTH,
};
pub use graph::{
    catalogue, MaterialDomain, MaterialEdge, MaterialGraph, MaterialNode, NodeDesc, NodeId, NodeOp,
    PinRef, ShadingModelId, StaticSwitchDecl, TerrainMap, ValueType, GRAPH_VERSION,
    SURFACE_OUTPUTS,
};
pub use leaf::{leaf_shading_model, LEAF_MODEL_ID};
pub use library::{
    resolve_chain, MaterialLibrary, MaterialPermutations, PermutationCompile, PermutationReport,
    ResolvedInstance,
};
pub use material::{
    standard_decal_material, standard_foliage_material, standard_material,
    standard_particle_flipbook_material, standard_particle_material, standard_post_material,
    standard_terrain_material, standard_ui_material, standard_volume_material, DecalChannels,
    DecalOptions, DecalReceiver, Material, MaterialInstance, ParticleBlend, ParticleLighting,
    ParticleOptions, PbrAlphaMode, PbrMaterialData, TranslucentBlend, TranslucentLighting,
    TranslucentOptions, MAX_INSTANCE_DEPTH, STANDARD_DECAL, STANDARD_FOLIAGE, STANDARD_MASKED,
    STANDARD_OPAQUE, STANDARD_PARTICLE, STANDARD_PARTICLE_FLIPBOOK, STANDARD_POST,
    STANDARD_TERRAIN, STANDARD_TRANSLUCENT, STANDARD_UI, STANDARD_VOLUME,
};
pub use mips::{mip_chain, mip_count, TextureOptions};
pub use params::{
    BuiltinTexture, ParamType, ParameterBlock, ParameterDecl, ParameterLayout, ParameterValue,
    SamplerAddress, SamplerFilter, SamplerValue, TextureRef,
};
pub use particle::{
    particle_inputs_group, particle_inputs_layout_desc, particle_lit_inputs_group,
    particle_lit_inputs_layout_desc, particle_module, particle_volume_inputs_group,
    particle_volume_inputs_layout_desc, ParticleDraw, ParticleInputs, ParticlePixelStage,
    ParticleStageId, ParticleVertexStage, ParticleVolumeEntries,
};
pub use post::{
    post_frame_bytes, post_frame_layout_desc, post_inputs_layout_desc, PostDraw, POST_FORMAT,
    POST_FRAME_BYTES,
};
pub use pso::{
    decode_blob, encode_blob, write_payload, BlobLibrary, PipelineSpec, PrewarmGate, PsoManifest,
    PsoPrewarmer, PsoRecord, MPSO_FORMAT, PSO_FORMAT, PSO_MANIFEST_FILE,
};
pub use runtime::{
    DecalBuffers, DecalRun, InstanceStatus, MaterialCounters, MaterialDraw, MaterialRuntime,
    PsoCook, PsoKey, SharedRuntime,
};
pub use settings::{MaterialSettings, MATERIAL_SETTINGS};
pub use shader::{
    card_capture_pipeline, decal_pipeline, foliage_pipeline, format_label, particle_pipeline,
    particle_pixel_pipeline, post_pipeline, resolve_pipeline, terrain_pipeline, ui_pipeline,
    volume_pipeline, MaterialPass, SceneLayouts, VertexPath, DECAL_MERGE_WGSL,
    DECAL_TARGET_FORMATS, DECAL_TEMPLATE_WGSL, FOLIAGE_TEMPLATE_WGSL, FORWARD_WGSL,
    MATERIAL_CARD_WGSL, MATERIAL_COMMON_WGSL, MATERIAL_GBUFFER_WGSL, MATERIAL_RASTER_WGSL,
    MATERIAL_RESOLVE_WGSL, PARTICLE_DEPTH, PARTICLE_PIXEL_VARYING_WGSL, PARTICLE_TEMPLATE_WGSL,
    PARTICLE_VARYING_WGSL, POST_TEMPLATE_WGSL, TERRAIN_TEMPLATE_WGSL, UI_TEMPLATE_WGSL,
    VOLUME_TEMPLATE_WGSL,
};
pub use shading::{ShadingModelError, ShadingModelRegistry};
pub use terrain::{terrain_module, TerrainDraw, TerrainStage, TerrainStageId};
pub use ui::{
    ui_depth_layout_desc, ui_globals_layout_desc, ui_instance_layout, ui_textures_layout_desc,
    UiMaterialDraw, UI_INSTANCE_BYTES, UI_KIND_MATERIAL,
};
pub use volume::{volume_module, VolumeDispatch, VolumeStage, VolumeStageId};

use euc_renderer::RenderError;
use euc_rhi::RhiError;
use thiserror::Error;

/// Errors at the crate boundary.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum MaterialError {
    /// The graph or its WGSL does not compile. Each diagnostic names a node and pin, or a line.
    #[error("material does not compile: {}", summary(.diagnostics))]
    InvalidGraph { diagnostics: Vec<ShaderDiagnostic> },
    #[error("{module} needs {count} permutations; the budget is {budget}")]
    PermutationBudget {
        module: String,
        count: u32,
        budget: u32,
    },
    #[error("unknown parameter {0}")]
    UnknownParameter(String),
    #[error("parameter {0} is declared twice")]
    DuplicateParameter(String),
    #[error("parameter {name} takes a {expected:?}")]
    ParameterType { name: String, expected: ParamType },
    #[error("parameter {0} is not finite")]
    ParameterNotFinite(String),
    #[error("unknown static switch {0}")]
    UnknownSwitch(String),
    #[error("unknown material or instance {0}")]
    Unknown(String),
    #[error("{name} is still used by {by}")]
    InUse { name: String, by: String },
    #[error("{0} is already defined")]
    Duplicate(String),
    #[error("instance chain of {0} is longer than {MAX_INSTANCE_DEPTH} or loops")]
    ChainTooDeep(String),
    #[error("the {0} domain is not built in v1")]
    DomainNotBuilt(String),
    #[error("shader hot reload is off (mat.hot_reload)")]
    HotReloadOff,
    #[error("the material parameter buffer is full ({0} bytes; mat.param_buffer_mb)")]
    ParameterBufferFull(u64),
    #[error("pipeline {label} failed: {message}")]
    Pipeline { label: String, message: String },
    #[error("bad data: {0}")]
    Format(String),
    #[error("io: {0}")]
    Io(String),
    #[error("gpu: {0}")]
    Gpu(String),
    #[error(transparent)]
    ShadingModel(#[from] ShadingModelError),
}

impl MaterialError {
    /// An [`MaterialError::InvalidGraph`] from compiler diagnostics.
    pub fn from_diagnostics(diagnostics: Vec<ShaderDiagnostic>) -> Self {
        MaterialError::InvalidGraph { diagnostics }
    }

    /// The diagnostics of a compile error, empty for other errors.
    pub fn diagnostics(&self) -> &[ShaderDiagnostic] {
        match self {
            MaterialError::InvalidGraph { diagnostics } => diagnostics,
            _ => &[],
        }
    }
}

fn summary(diagnostics: &[ShaderDiagnostic]) -> String {
    let errors: Vec<String> = diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(ToString::to_string)
        .collect();
    match errors.len() {
        0 => "no errors reported".into(),
        1 => errors[0].clone(),
        n => format!("{} (and {} more)", errors[0], n - 1),
    }
}

impl From<RhiError> for MaterialError {
    fn from(err: RhiError) -> Self {
        MaterialError::Gpu(err.to_string())
    }
}

impl From<RenderError> for MaterialError {
    fn from(err: RenderError) -> Self {
        MaterialError::Gpu(err.to_string())
    }
}

/// A sprite shader for 2D quads.
pub const SPRITE_WGSL: &str = r#"
@vertex
fn vs(@location(0) pos: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(pos, 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}
"#;

/// A shader text with a reload generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderSource {
    pub wgsl: String,
    pub generation: u64,
}

impl ShaderSource {
    pub fn new(wgsl: impl Into<String>) -> Self {
        Self {
            wgsl: wgsl.into(),
            generation: 1,
        }
    }

    pub fn reload(&mut self, wgsl: impl Into<String>) {
        self.wgsl = wgsl.into();
        self.generation = self.generation.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_reload_bumps_generation() {
        assert!(SPRITE_WGSL.contains("fn vs"));
        let mut shader = ShaderSource::new(SPRITE_WGSL);
        shader.reload("fn vs() {}");
        assert_eq!(shader.generation, 2);
    }

    #[test]
    fn invalid_graph_errors_name_the_first_diagnostic() {
        let err = MaterialError::from_diagnostics(vec![
            ShaderDiagnostic::error("first"),
            ShaderDiagnostic::error("second"),
        ]);
        assert!(err.to_string().contains("first"));
        assert!(err.to_string().contains("1 more"));
        assert_eq!(err.diagnostics().len(), 2);
    }
}
