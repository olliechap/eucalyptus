//! The renderer: a render graph over `euc_rhi`, views, the GPU scene, a feature API, the
//! deferred path and debug views. The CPU mesh preview the studio uses lives in [`preview`].
//!
//! A frame: [`Renderer::extract`] runs each feature's extraction hook against the ECS world;
//! [`Renderer::render`] uploads changed GPU scene data, builds one [`RenderGraph`] in which every
//! enabled [`RenderFeature`] adds passes for every view, compiles it (ordering, culling,
//! transient aliasing, barriers) and records it into one command encoder.
#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
pub mod bake;
pub mod bind_cache;
pub mod canvas;
pub mod captures;
pub mod card_capture;
pub mod cards;
pub mod deferred;
pub mod feature;
pub mod forward_light;
pub mod graph;
mod join;
pub mod material_sort;
pub mod math;
pub mod media;
pub mod mesh;
pub mod preview;
pub mod rain_occlusion;
pub mod render_world;
pub mod renderer;
pub mod scene;
mod scene_readback;
pub mod settings;
pub mod shaders;
pub mod shading_model;
mod shapes;
pub mod static_instance;
pub mod surface_weather;
#[cfg(feature = "test-scene")]
pub mod test_scene;
pub mod texture;
pub mod translucency;
pub mod view;
mod view_fade;
pub mod vis;
pub mod visbuffer;

#[cfg(feature = "tools")]
pub use agent_surface::{
    RenderDebugView, RenderSurface, MAX_CAPTURE_SIZE, MAX_TIMING_FRAMES, UNBUILT_DEBUG_VIEWS,
};
pub use bind_cache::{
    BindCacheStats, BindGroupCache, Recorder, BIND_GROUP_KEEP_FRAMES, MAX_CACHED_ENTRIES,
};
pub use canvas::{
    canvas_to_window, canvas_viewport, cycle_palette, light_at, soft_disc_rgba, window_to_canvas,
    BitmapFont, Canvas2d, Canvas2dFeature, CanvasBlend, CanvasFont, CanvasFrame, CanvasGrade,
    CanvasLayout, CanvasLight, CanvasLighting, CanvasPaint, CanvasPalette, CanvasQuad, CanvasScale,
    CanvasTexture, DirectionOrder, FontMetrics, InkLayer, Pose2d, SheetClip, SheetFrame,
    SpriteSheet, TextBackground, TextEffect, TextStyle, TickAlphaHold, TickPose2d, TickRecorder2d,
    MAX_BOUNDS_COVERAGE, MAX_FONT_PAGES, MAX_GRID_FRAMES, MAX_INK_LAYERS, MAX_SHEET_ANCHOR,
    PAINTED_FORMAT, PALETTE_ENTRIES, SOFT_DISC_SIZE,
};
pub use captures::{
    capture_roughness, CaptureBlock, CaptureLists, GpuCapture, CAPTURE_FLAG_FROXEL_LISTS,
    CAPTURE_FLAG_ROUGHNESS_CORRECTION, FORWARD_CAPTURES, FORWARD_CAPTURE_CUBES, MAX_VIEW_CAPTURES,
};
pub use cards::{Card, CardAtlas, CardAtlasId, CardFacing, CardFeature, Cards, MAX_CARD_ATLASES};
pub use deferred::{
    any_winding, bin_cull, bin_front_face, bin_is_mirrored, bin_is_skinned, bin_is_two_sided,
    bin_of, decode_model_word, draw_stride, either_side, gbuffer_uses, model_word, BinPipelines,
    DebugView, DeferredFeature, DirectDrawFeature, DirectionalLight, DrawTemplate, SceneDraw,
    ScenePipelines, SpriteFeature, SpriteQueue, DEBUG_SCENE, DRAW_ARGS, DRAW_ARGS_STRIDE,
    DRAW_BINS, DRAW_COUNTS, DRAW_VISIBLE, GBUFFER_ALBEDO, GBUFFER_COLORS, GBUFFER_DEPTH,
    GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_METALLIC_WGSL, GBUFFER_MODEL_WGSL, GBUFFER_MOTION,
    GBUFFER_NORMAL, LATE_DRAW_ARGS, LATE_DRAW_COUNTS, LATE_DRAW_VISIBLE, MAX_TIMING_BARS,
    MIP_REFERENCE_SIZE, MODEL_PARAM_BITS, MODEL_WORD_MAX, OUTPUT, OVERDRAW, SCENE_HDR,
    SHADING_MODEL_EXTENDED, SHADING_MODEL_STANDARD, SHADOW_CONSTANT_BIAS, SHADOW_DEPTH,
    SHADOW_FADE_BINS, SHADOW_SLOPE_BIAS, VT_RESIDENCY_LEGEND, WINDING_BINS,
};
pub use feature::{
    order_features, BuildContext, GpuFrameTime, PrepareContext, QualityTier, RenderFeature,
    ResourceUse, UseKind, VIEW_KEEP_FRAMES,
};
pub use forward_light::{
    forward_fog_layout_entries, forward_light_layout_entries, forward_volume_layout_entries,
    ForwardBindings, ForwardCascade, ForwardDirectional, ForwardFog, ForwardFogReads,
    ForwardFroxels, ForwardLight, ForwardLightReads, ForwardLocalLight, ForwardProbeGrid,
    ForwardShadowFilter, ForwardSunOcclusion, ForwardViewLight, ForwardVolume, ForwardVolumeReads,
    FORWARD_AREA_TWO_SIDED, FORWARD_CASCADES, FORWARD_FLAG_LOCAL_LIGHTS, FORWARD_FLAG_PROBES,
    FORWARD_FLAG_PROBE_SUN_SHADOW, FORWARD_FLAG_SUN_OCCLUSION, FORWARD_FLAG_SUN_SHADOW,
    FORWARD_FOG, FORWARD_FOG_VOLUME, FORWARD_FROXEL_GRID, FORWARD_FROXEL_LIGHTS, FORWARD_KIND_DISC,
    FORWARD_KIND_POINT, FORWARD_KIND_QUAD, FORWARD_KIND_SPOT, FORWARD_KIND_TRIANGLE,
    FORWARD_LIGHTING_VOLUME, FORWARD_LIGHTS, FORWARD_PROBES, FORWARD_SUN_OCCLUSION,
    FORWARD_VIEW_LIGHT, FORWARD_VOLUME, FORWARD_VOLUME_BLOCKS, MAX_FORWARD_CASCADES,
    MAX_FORWARD_DIRECTIONAL,
};
pub use graph::{
    AliasReport, BufferRead, BufferWrite, CompileOptions, CompiledGraph, ExecutedGraph,
    GraphBarrier, GraphBuffer, GraphBufferDesc, GraphCache, GraphCacheStats, GraphTexture,
    GraphTextureDesc, HistoryTexture, InsertionPoint, PassBuilder, PassContext, PassExecutor,
    PassKind, PassTimer, PendingPassTimings, RenderGraph, ResourcePool, TextureRead, TextureWrite,
};
pub use join::{JoinedInstance, JoinedMesh, MeshJoiner};
pub use math::{Mat4, Mat4Ext};
pub use media::{
    media_fixed, media_from_fixed, media_layout_entries, MediaGrid, MediaWrites, MEDIA_FIXED_PER_M,
    MEDIA_FROXEL_BYTES, MEDIA_GRID, MEDIA_TARGET,
};
pub use mesh::{GeometryId, MeshData, MeshHandle, MeshPool, MeshRange, MAX_LODS};
pub use preview::{
    draw_mesh, fit_unit_box, layout_text, mesh_shade, Camera2d, MeshCamera, MeshFrame, MeshLight,
    Sprite, SpriteBatch, MESH_CLEAR,
};
pub use rain_occlusion::{
    rain_covered, rain_layout_entries, rain_surface, RainMap, RainReads, RAIN_COVER_GAP_M,
    RAIN_MAP_M, RAIN_MAP_OPEN, RAIN_MAP_SIDE, RAIN_MAP_TEXEL_M, RAIN_NOWHERE, RAIN_OCCLUSION,
    RAIN_OCCLUSION_WGSL, RAIN_PARAMS,
};
pub use render_world::RenderWorld;
pub use renderer::{CounterRow, FrameInput, FrameReport, PipelineKind, Renderer, RendererDesc};
pub use scene::{
    scene_layout_desc, CardCaptureDraw, GpuScene, InstanceDesc, InstanceId, InstanceOverrides,
    MaskedShadowDraw, MaterialId, MaterialParams, MaterialWeather, SceneRebase, SceneStats,
    SceneTableBytes, StaticCellId, TranslucentDraw, FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_MIRRORED,
    FLAG_MOVES, FLAG_NO_DECALS, FLAG_USER_0, FLAG_USER_1, FLAG_USER_2, FLAG_USER_ALL,
    FULL_INSTANCE_BYTES, MATERIAL_FLAG_FEATURE_DRAWN, MATERIAL_FLAG_NO_DECALS,
    MATERIAL_FLAG_NO_DECAL_NORMALS, MATERIAL_FLAG_RESOLVED, MATERIAL_FLAG_TRANSLUCENT,
    MATERIAL_FLAG_TWO_SIDED, SCENE_STORAGE_BUDGET, SCENE_STORAGE_BUFFERS,
};
pub use scene_readback::{GpuInstance, PendingInstances};
pub use settings::RendererSettings;
pub use shading_model::{ModelWeather, ShadingModelDesc, ShadingModelResource, ShadingModelTable};
pub use static_instance::{
    NotCompact, StaticInstance, MAX_STATIC_CELLS, STATIC_CELL_STRIDE, STATIC_FLAG_MASK,
    STATIC_INSTANCE_BYTES,
};
pub use surface_weather::{
    env_model_weather, env_rain_rings, env_rain_runs, env_rained, env_snow, env_wetness,
    refusal_param, RainFall, RainRings, SurfacePixel, SurfaceTakes, SurfaceWeather,
    PARAM_NO_PUDDLES, RAIN_CYCLE_M, RAIN_CYCLE_S, SURFACE_WEATHER_WGSL,
};
pub use texture::{gpu_format, upload_cooked_texture, UploadedTexture};
pub use translucency::{
    queue_order, queue_order_into, queue_spans, queue_spans_into, translucent_layout_desc,
    SortView, TranslucencyFeature, TranslucentItem, TranslucentLayer, TranslucentOrdered,
    TranslucentQueue, TranslucentRecorder, TranslucentSetup, TranslucentSource, TRANSLUCENT_QUEUE,
};
pub use view::{scaled_size, Projection, View, ViewId, ViewKind, ViewTarget, ViewUniforms};
pub use view_fade::{
    NearFade, SightFade, ViewFade, ViewFadeUniforms, FLAG_NEAR_FADE, FLAG_SIGHT_FADE,
    MAX_SIGHT_TARGETS,
};
pub use vis::{
    MaterialBin, VertexSource, VisCluster, MATERIAL_BINS, MATERIAL_TILES, VIS_CLUSTERS, VIS_IDS,
};
pub use visbuffer::{visbuffer_active, VisBufferFeature, VISBUFFER_FEATURE};

use std::sync::Arc;

use euc_kernel::{JobSystem, Zone};
use euc_rhi::{Buffer, RhiError};

/// Renderer errors. None of them panic; a bad frame is reported and skipped.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("render graph is invalid: {0}")]
    GraphInvalid(String),
    #[error("transient resources need {need} bytes but the budget is {have}")]
    TransientBudget { need: u64, have: u64 },
    #[error("the GPU scene is full ({capacity} instances, r.max_instances)")]
    SceneFull { capacity: u32 },
    /// The scene's packed instance data would outgrow one storage binding on this device
    /// (REND-48): the spawn or palette that needed it was refused and the scene draws as before.
    #[error(
        "the GPU scene's instance data would take {} bytes ({tables}), over this device's \
         {limit}-byte limit for one storage binding",
        tables.total()
    )]
    SceneTooLarge { tables: SceneTableBytes, limit: u64 },
    #[error("unknown handle: {0}")]
    UnknownHandle(String),
    #[error("bad mesh data: {0}")]
    BadMesh(String),
    #[error("bad texture data: {0}")]
    BadTexture(String),
    #[error("feature {0} is already registered")]
    DuplicateFeature(String),
    /// Features whose [`RenderFeature::uses`] contradict each other: each pair says which
    /// feature has to build first, for which resource, at which point.
    #[error("features cannot be ordered: {0}")]
    FeatureOrder(String),
    /// The backend refused a resource a pass needed while the frame was recorded, so that
    /// pass's commands were skipped (REND-54): the frame was submitted but did not draw whole.
    /// `refused` counts every refusal in the frame; the fields name the first.
    #[error(
        "the frame's pass {pass:?} was not recorded whole: the backend refused {label:?}: \
         {message} ({refused} refused in the frame)"
    )]
    Refused {
        pass: String,
        label: String,
        message: String,
        refused: u32,
    },
    #[error(transparent)]
    Rhi(#[from] RhiError),
}

/// What every pass executor can see about the frame being recorded.
#[derive(Clone, Default)]
pub struct FrameContext {
    /// The views drawn this frame, in order.
    pub views: Vec<View>,
    /// Frames rendered before this one.
    pub frame_index: u64,
    /// Seconds since the renderer started, from [`FrameInput::time`].
    pub time: f32,
    view_buffers: Vec<(ViewId, Buffer)>,
    /// Where `euc.render.*` profiler zones open ([`Renderer::set_jobs`]).
    jobs: Option<Arc<JobSystem>>,
}

impl std::fmt::Debug for FrameContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameContext")
            .field("views", &self.views)
            .field("frame_index", &self.frame_index)
            .field("time", &self.time)
            .field("view_buffers", &self.view_buffers)
            .finish_non_exhaustive()
    }
}

impl FrameContext {
    /// A context for `views`, with one uniform buffer per view.
    pub fn new(views: Vec<View>, frame_index: u64, view_buffers: Vec<(ViewId, Buffer)>) -> Self {
        Self {
            views,
            frame_index,
            time: 0.0,
            view_buffers,
            jobs: None,
        }
    }

    /// Opens profiler zones on `jobs`' profiler from now on.
    pub fn with_jobs(mut self, jobs: Option<Arc<JobSystem>>) -> Self {
        self.jobs = jobs;
        self
    }

    /// A profiler zone named `name` on this thread, open until the guard drops; nothing without
    /// a job system or a profiler on it.
    pub fn zone(&self, name: &'static str) -> Option<Zone> {
        self.jobs.as_ref().map(|jobs| jobs.zone(name))
    }

    /// The uniform buffer holding [`ViewUniforms`] for `view`.
    pub fn view_buffer(&self, view: ViewId) -> Option<Buffer> {
        self.view_buffers
            .iter()
            .find(|(id, _)| *id == view)
            .map(|(_, buffer)| *buffer)
    }
}
