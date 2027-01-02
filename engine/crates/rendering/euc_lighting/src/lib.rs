//! Lighting and GI v1: light components in physical units, GPU clustered point, spot and area
//! lights (rectangles, discs and emissive meshes, shaded by LTC), cascaded sun shadows and local
//! light shadows, GTAO, screen-space GI with a temporal and
//! à-trous denoiser, SH light probes, and the deferred resolve that replaces the renderer's basic
//! lighting pass. Spec: `docs/game-engine/modules/rendering/lighting-gi.md`.
//!
//! Add [`LightingFeature`] to a renderer and keep its [`LightingHandle`] to set lights, sky and
//! probes. Other features read what it publishes by the graph names below.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
pub mod baked_cells;
pub mod bench;
pub mod captures;
pub mod card_capture_gpu;
pub mod cluster;
pub mod components;
pub mod denoise;
pub mod emitters;
mod feature;
mod gpu;
pub mod lightmap;
mod lightmap_pass;
pub mod lights;
pub mod ltc;
#[cfg(feature = "reference")]
pub mod ltc_fit;
mod ltc_table;
pub mod mesh_cards;
pub mod mesh_sdf;
mod probe_keys;
pub mod probe_pages;
pub mod probes;
pub mod radiance_cache;
mod radiance_cache_gpu;
#[cfg(feature = "reference")]
pub mod reference;
mod reflections;
mod runtime_captures;
pub mod screen_probes;
mod screen_probes_gpu;
pub mod sdf_clipmap;
pub mod sdf_gi;
pub mod settings;
pub mod shaders;
pub mod shadow;
pub mod shadow_keep;
pub mod streamed_captures;
pub mod surface_cache;
mod surface_cache_gpu;
pub mod time_keys;
pub mod timing;
pub mod units;
pub mod volume;

#[cfg(feature = "tools")]
pub use agent_surface::{light_bake_input, LightBaker, LightSurface};
pub use baked_cells::{
    BakedAtlasLayout, BakedCellLighting, BakedChannelLight, BakedKeyLighting, BakedProbeGrid,
    BakedReceiver, BAKED_LIGHTING_KEY_NAME, BAKED_LIGHTING_NAME,
};
pub use captures::{
    CaptureBox, CaptureDesc, CaptureEncoding, CaptureId, CaptureLight, CaptureRefresh,
    CaptureTerms, ReflectionCapture,
};
pub use card_capture_gpu::{
    CaptureSources, CardCaptureStats, CARD_CAPTURE_MAX_SIDE, CARD_CAPTURE_SUPERSAMPLE_LOG2,
    SURFACE_CACHE_CAPTURE_PASS,
};
pub use cluster::{assign_lights, ClusterConfig, ClusterGrid, ClusterView};
pub use components::{
    AreaLight, AreaShape, CelestialBody, DirectionalLight, EmissiveMeshLight, LightCommon,
    LightDesc, LightImportance, LightKind, LightMobility, LightPlace, PointLight, ShadowBias,
    SkyLight, SpotLight,
};
pub use emitters::{EmitterId, EmitterMesh, EmitterPart};
pub use feature::{
    LightingDebug, LightingExtract, LightingFeature, LightingHandle, LightingStats, SkyCubemap,
    SunOcclusion, SunState,
};
pub use lightmap::{Lightmap, LightmapId, LightmapReceiver};
pub use lightmap_pass::LIGHTMAP_TARGET;
pub use lights::{GpuLight, LightKey, LightList};
pub use mesh_cards::{CardAxis, MeshCard, MeshCards};
pub use mesh_sdf::MeshSdf;
pub use probe_pages::{
    PageTable, PagedCell, PagedProbes, PagedRoom, PlacedLight, ProbeCellDesc, ProbeOpening,
    ProbePageStats, ProbeRoomDesc,
};
pub use probes::{bake_probes, specular_bands, ProbeBakeDesc, ProbeVolume, ShL2};
pub use radiance_cache::{
    CpuRadianceCache, ProbeLevel, RadianceCache, RadianceCacheSettings, RadianceCacheStats,
    RadiancePlan,
};
pub use radiance_cache_gpu::{RadianceCacheGpu, RADIANCE_CACHE_PROBES, RADIANCE_CACHE_UPDATE_PASS};
#[doc(hidden)]
pub use runtime_captures::{gpu_bc6h_encode, gpu_bc6h_encode_nudging};
pub use runtime_captures::{PREFILTER_SAMPLES, RUNTIME_CAPTURE_VIEW};
pub use screen_probes::{
    CpuScreenProbes, ScreenInputs, ScreenProbe, ScreenProbeLayout, ScreenProbeSettings,
    ScreenProbeStats, ScreenView,
};
pub use screen_probes_gpu::{
    ScreenProbeDebug, ScreenProbesGpu, ScreenTextures, SCREEN_PROBE_DEBUG_PASS,
    SCREEN_PROBE_DIFFUSE, SCREEN_PROBE_FILTER_PASS, SCREEN_PROBE_GATHER_PASS,
    SCREEN_PROBE_HZB_PASS, SCREEN_PROBE_PASSES, SCREEN_PROBE_PLACE_PASS, SCREEN_PROBE_SH,
    SCREEN_PROBE_TRACE_PASS,
};
pub use sdf_clipmap::{ClipmapSettings, ClipmapStats, SdfClipmap};
pub use sdf_gi::{
    sdf_gi_diffuse, sdf_gi_reach_m, sdf_gi_specular, sdf_gi_weight, GiMemory, SdfGiPixel,
};
pub use settings::{
    AoMethod, AreaShading, GiDebugView, GiMethod, LightingSettings, ReflectionMethod, ShadowMethod,
};
pub use shadow::cascade_splits;
pub use streamed_captures::{
    StreamedCapture, StreamedCaptures, REFLECTION_CAPTURES_NAME, REFLECTION_CAPTURE_NAME,
};
pub use surface_cache::{
    capture_cards, capture_cards_flat, card_albedo, specular_albedo, CacheLighting, CardAtlas,
    CardCapture, CardMaterial, CardTexel, CpuSurfaceCache, FramePlan, GiInstance, GiMeshDesc,
    GiMeshGpu, GiMeshId, GiMeshPart, RayHit, ResidentCard, SurfaceCache, SurfaceCacheSettings,
    SurfaceCacheStats,
};
pub use surface_cache_gpu::{
    CardAttributes, SurfaceCacheGpu, GI_SDF_CLIPMAP, GI_SDF_CLIPMAP_LISTS,
    SURFACE_CACHE_COMBINE_PASS, SURFACE_CACHE_LIGHT_PASS, SURFACE_CACHE_RADIANCE,
    SURFACE_CACHE_SCENE, SURFACE_CACHE_SDF, SURFACE_CACHE_TRACE_WGSL,
};
pub use time_keys::{KeyBlend, TimeKeyStats};
pub use volume::{ShL1, VolumeData, VolumeGrid, VOLUME_PASS};

/// The lit HDR colour of a view after the resolve: the renderer's `scene.hdr`, Rgba16Float in
/// linear light (nits). Post and the sky read and add to it.
pub const LIT_HDR: &str = euc_renderer::SCENE_HDR;
/// View distance in metres per pixel (R32Float), 0 where nothing was drawn.
pub const LINEAR_DEPTH: &str = "lighting.linear_depth";
/// Denoised ambient occlusion (Rgba16Float, visibility in `r`), when AO is on.
pub const AO: &str = "lighting.ao";
/// Denoised diffuse irradiance from screen-space GI (Rgba16Float), when it is on.
pub const DIFFUSE_INDIRECT: &str = "lighting.diffuse_indirect";
/// Per-view history of [`LINEAR_DEPTH`]; read `"lighting.depth_history.previous"`.
pub const DEPTH_HISTORY: &str = "lighting.depth_history";
/// Reflected radiance per pixel before the BRDF's scale: SSR where it hit, the probes or the sky
/// where it did not (Rgba16Float), when reflections are `ssr`.
pub const REFLECTIONS: &str = "lighting.reflections";
/// The SSR trace before denoising: rgb as in [`REFLECTIONS`], a = hit confidence.
pub const SSR_TRACE: &str = "lighting.ssr_trace";
/// Per-view history of the lit HDR, which screen-space GI and reflections read one frame late.
pub const HDR_HISTORY: &str = "lighting.hdr_history";
/// The lit HDR as screen-space GI and reflections see it next frame: `scene.hdr` from the
/// resolve, without the emission of surfaces that are lights themselves (emissive-mesh lights),
/// so their light is not counted twice (Rgba16Float, render size).
pub const GI_SOURCE: &str = "lighting.gi_source";
/// Packed point and spot lights and area lights, including emissive-mesh parts (64 bytes each,
/// [`GpuLight`]). The renderer's forward-lighting name, so forward passes read it (LGT-14).
pub const LIGHT_BUFFER: &str = euc_renderer::FORWARD_LIGHTS;
/// Per froxel: `(first index, count)` into [`FROXEL_LIGHTS`]. The renderer's forward-lighting
/// name.
pub const FROXEL_GRID: &str = euc_renderer::FORWARD_FROXEL_GRID;
/// Light slots per froxel, packed. The renderer's forward-lighting name.
pub const FROXEL_LIGHTS: &str = euc_renderer::FORWARD_FROXEL_LIGHTS;
/// The sun for this frame (uniform, 32 bytes): direction to the sun and its angular radius,
/// then linear colour and illuminance in lux. Zero when there is no sun.
pub const SUN: &str = "lighting.sun";
/// The sun's cascades (Depth32Float array, reverse-Z, at least two layers). The renderer's
/// forward-lighting name; the pass that draws them stays `lighting.shadow_cascades`.
pub const CASCADE_SHADOWS: &str = euc_renderer::FORWARD_CASCADES;
/// Local light shadow maps (Depth32Float array, reverse-Z; six layers per point light).
pub const LOCAL_SHADOWS: &str = "lighting.shadow_local";

/// Errors from lighting.
#[derive(Debug, thiserror::Error)]
pub enum LightingError {
    #[error("bad probe volume: {0}")]
    BadProbeVolume(String),
    #[error("capture failed: {0}")]
    Capture(String),
    #[error("bad emitter: {0}")]
    BadEmitter(String),
    /// Bytes or an atlas that are not a sound cooked lightmap (LGT-21).
    #[error("bad lightmap: {0}")]
    BadLightmap(String),
    /// A reflection capture's description or bytes (LGT-17).
    #[error("bad reflection capture: {0}")]
    BadCapture(String),
    /// Bytes that are not a sound mesh distance field (LGT-08).
    #[error("bad mesh distance field: {0}")]
    BadMeshSdf(String),
    /// Bytes that are not sound surface cards (LGT-29).
    #[error("bad surface cards: {0}")]
    BadMeshCards(String),
    #[error(transparent)]
    Render(#[from] euc_renderer::RenderError),
    #[error(transparent)]
    Rhi(#[from] euc_rhi::RhiError),
}
