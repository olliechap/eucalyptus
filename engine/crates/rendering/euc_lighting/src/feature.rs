//! The lighting render feature, its shared state and the handle callers keep.
//!
//! Passes per main, capture or editor view (shadow views are left to the renderer):
//!
//! ```text
//! PreDepth         lighting.clusters        compute: point, spot and area lights into froxels
//! VisibilityBuffer lighting.shadow_cascades sun cascades, one depth layer each
//!                  lighting.shadow_local    spot maps and point cube faces
//!                                           With `r.shadow.keep_still`, each after its
//!                                           `*_still` pass (the maps' still casters, when
//!                                           they changed) and `*_copy` (LGT-60)
//! Lighting         lighting.prepare         linear depth from the G-buffer depth
//!                  lighting.gtao            AO, then the denoiser into `lighting.ao`
//!                  lighting.ssgi            screen-space GI, then the denoiser
//!                  lighting.ssr             screen-space reflections into `lighting.ssr_trace`
//!                  lighting.reflections.*   the denoiser's temporal pass and copy for SSR
//!                  lighting.resolve         every light over the G-buffer into `scene.hdr`,
//!                                           reflections from the view's captures (LGT-17),
//!                                           with contact shadows traced inline, and the same
//!                                           without drawn emitters into `lighting.gi_source`
//!                  lighting.hdr_history     `lighting.gi_source` kept for next frame's SSGI
//!                                           and SSR
//!                  lighting.depth_history   linear depth kept for reprojection
//! PostOpaque       lighting.capture         copies requested textures for readback
//!                  lighting.timestamps      resolves the GPU timestamps
//! ```
//!
//! The resolve writes `scene.hdr` from a clear, so the renderer's basic lighting pass has no
//! reader and the graph culls it.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::World;
use euc_geometry::{
    CasterMaps, ImpostorCasterKit, Impostors, MapCasterDraws, MapCasterPass, MapCasters,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::drawn_transform;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{create_pipeline, ScenePipelines};
use euc_renderer::shaders::{CAPTURE_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, CaptureBlock, CaptureLists, ForwardCascade,
    ForwardDirectional, ForwardFroxels, ForwardLight, ForwardProbeGrid, ForwardShadowFilter,
    ForwardSunOcclusion, ForwardViewLight, ForwardVolume, GraphTexture, GraphTextureDesc,
    InsertionPoint, MaskedShadowDraw, Mat4, Mat4Ext, PassKind, PrepareContext, Projection,
    QualityTier, RenderError, RenderFeature, RenderGraph, RenderWorld, ResourceUse,
    ShadingModelTable, TextureRead, TextureWrite, UseKind, View, ViewId, ViewKind, ViewUniforms,
    FORWARD_CAPTURES, FORWARD_CAPTURE_CUBES, FORWARD_LIGHTING_VOLUME, FORWARD_PROBES,
    FORWARD_SUN_OCCLUSION, FORWARD_VIEW_LIGHT, FORWARD_VOLUME, GBUFFER_ALBEDO, GBUFFER_DEPTH,
    GBUFFER_EMISSIVE, GBUFFER_MODEL_WGSL, GBUFFER_MOTION, GBUFFER_NORMAL, SCENE_HDR,
};
use euc_rhi::{
    AccessScope, BindGroup, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc,
    BufferUsage, CompareFunction, ComputePassDesc, ComputePipelineDesc, DepthAttachment, Device,
    FilterMode, Format, IndexFormat, LoadOp, PassTimestamps, PipelineDesc, PipelineHandle,
    RenderPassDesc, SampleKind, Sampler, SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages,
    StorageAccess, StoreOp, Texture, TextureData, TextureDesc, TextureDimension, TextureRegion,
    TextureState, TextureUsage, TextureView, TextureViewDesc, ViewDimension, ViewRef,
};

use crate::captures::{
    capture_coverage, select_view_captures, CaptureDesc, CaptureEncoding, CaptureId, CaptureLight,
    CaptureRefresh, CaptureResidency, PlacedCapture, ReflectionCapture, RuntimeCaptures,
    ScheduledFace, CAPTURE_FACES,
};
use crate::card_capture_gpu::{CaptureSources, CardCaptureStats, SURFACE_CACHE_CAPTURE_PASS};
use crate::cluster::{ClusterConfig, ClusterGrid};
use crate::components::{
    AreaLight, DirectionalLight, EmissiveMeshLight, LightCommon, LightDesc, LightKind, LightPlace,
    PointLight, SkyLight, SpotLight,
};
use crate::denoise::{DenoiseInputs, DenoiseSignal, Denoiser, TemporalAtrous};
use crate::emitters::{decompose, EmitterId, EmitterMesh, EmitterPart};
use crate::gpu::{
    draw_fullscreen, draw_fullscreen_targets, f32_bytes, fullscreen_pipeline,
    fullscreen_pipeline_targets, layout, resolve, sampled,
};
use crate::lightmap::{Lightmap, LightmapId, LightmapReceiver};
use crate::lightmap_pass::{self, LightmapFrame, LightmapGpu, LightmapStore};
use crate::lights::{GpuLight, LightKey, LightList, LIGHT_STRIDE};
use crate::ltc::{LTC_SIZE, LTC_TABLE};
use crate::probe_keys::{KeyedProbeSet, ProbeKeys};
use crate::probe_pages::{
    check_footprint, check_room, check_same_grid, place_openings, PagedFrame, ProbeCell,
    ProbeCellDesc, ProbeOpening, ProbePageStats, ProbePages, ProbePlace, ProbeRoomDesc,
};
use crate::probes::{cube_face_rotation, ProbeVolume, ShL2};
use crate::radiance_cache::{RadianceCache, RadianceCacheSettings, RadianceCacheStats};
use crate::radiance_cache_gpu::{
    RadianceCacheGpu, RADIANCE_CACHE_PROBES, RADIANCE_CACHE_UPDATE_PASS,
};
use crate::reflections::{add_ssr_pass, SsrPass};
use crate::runtime_captures::{
    mip_views, read_bc6h_slot, CaptureUpdate, SlotTarget, SlotWrite, RUNTIME_CAPTURE_VIEW,
};
use crate::screen_probes::{ScreenProbeLayout, ScreenProbeSettings, ScreenView};
use crate::screen_probes_gpu::{
    ScreenProbeDebug, ScreenProbesGpu, ScreenTextures, SCREEN_PROBE_DEBUG_PASS,
    SCREEN_PROBE_DIFFUSE, SCREEN_PROBE_PASSES,
};
use crate::sdf_clipmap::ClipmapStats;
use crate::sdf_gi::{sdf_gi_reach_m, GiMemory};
use crate::settings::{
    AoMethod, AreaShading, GiDebugView, GiMethod, LightingSettings, ReflectionMethod, ShadowMethod,
    KEYS,
};
use crate::shaders::{
    lean, shading_models_wgsl, AMBIENT_WGSL, CLUSTER_WGSL, COMMON_WGSL, GTAO_WGSL, LEAN_FLAGS,
    LIT_STORE_WGSL, LTC_WGSL, NO_LAMP_CHANNELS_WGSL, PREPARE_WGSL, RESOLVE_WGSL,
    SHADOW_LOOKUP_WGSL, SPECULAR_AMBIENT_WGSL, SSGI_WGSL, SSR_WGSL, VOLUME_WGSL,
};
use crate::shadow::{
    build_caster_draws, build_impostor_draws, cascade_splits, collect_casters, fit_cascades,
    group_casters, pick_shadowed, point_shadow, split_near, spot_shadow, switch_groups, Caster,
    ImpostorRuns, ShadowMap,
};
use crate::shadow_keep::{keep_cascades, map_key, split_still, KeptCascade, KeptMap, MapPlan};
use crate::surface_cache::{
    CacheLighting, GiInstance, GiMeshDesc, GiMeshId, ResidentCard, SurfaceCache,
    SurfaceCacheSettings, SurfaceCacheStats,
};
use crate::surface_cache_gpu::{
    CardAttributes, SurfaceCacheGpu, GI_SDF_CLIPMAP, GI_SDF_CLIPMAP_LISTS,
    SURFACE_CACHE_COMBINE_PASS, SURFACE_CACHE_LIGHT_PASS, SURFACE_CACHE_RADIANCE,
    SURFACE_CACHE_SCENE, SURFACE_CACHE_SDF,
};
use crate::time_keys::TimeKeyStats;
use crate::timing::GpuTimer;
use crate::volume::{VolumeData, VolumeGrid, VOLUME_PASS};
use crate::{
    LightingError, AO, CASCADE_SHADOWS, DEPTH_HISTORY, DIFFUSE_INDIRECT, FROXEL_GRID,
    FROXEL_LIGHTS, GI_SOURCE, HDR_HISTORY, LIGHTMAP_TARGET, LIGHT_BUFFER, LINEAR_DEPTH,
    LOCAL_SHADOWS, REFLECTIONS, SSR_TRACE, SUN,
};

/// A filterable float cube array (the reflection captures, LGT-17).
const TEXTURE_CUBE_ARRAY: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::CubeArray,
    multisampled: false,
};

/// A filterable float cube texture (the sky cubemap).
const TEXTURE_CUBE: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::Cube,
    multisampled: false,
};

/// Bytes of the lighting uniform block (`Lighting` in the shaders).
const UNIFORM_SIZE: u64 = 864;
/// Stride of per-layer view uniforms in the shadow view buffer: the block rounded up to the
/// 256-byte dynamic offset alignment.
const VIEW_SLOT: u64 = ViewUniforms::SIZE.div_ceil(256) * 256;
/// How far behind each cascade the sun's eye sits, so casters outside the slice still cast.
const PULLBACK_M: f32 = 100.0;
/// Screen-space GI ray length and assumed surface thickness.
const GI_TRACE_M: f32 = 4.0;
const GI_THICKNESS_M: f32 = 0.25;
/// Shadow filter radius in texels.
const FILTER_RADIUS_TEXELS: f32 = 1.5;
/// Most froxel light indices per view.
const MAX_INDEX_ENTRIES: u64 = 1 << 22;
/// Most directional lights the resolve shades.
const MAX_DIRECTIONAL: usize = 4;
const _: () = assert!(MAX_DIRECTIONAL == euc_renderer::MAX_FORWARD_DIRECTIONAL);
/// Most shadow cascades.
const MAX_CASCADES: u32 = 4;

const AO_RAW: &str = "lighting.ao_raw";
const GI_RAW: &str = "lighting.gi_raw";
const COUNTER: &str = "lighting.froxel_counter";

/// What the lighting debug view shows instead of the lit image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightingDebug {
    #[default]
    None,
    /// Lights per froxel as a heat map (16 is white).
    LightComplexity,
    /// Cascade index as a colour, darkened where the sun is shadowed.
    Cascades,
    Ao,
    /// Diffuse irradiance over π.
    DiffuseIndirect,
    /// Sun visibility.
    SunShadow,
    /// Reflected radiance before the BRDF's scale: SSR, the probes or the sky.
    Reflections,
    /// The sun's contact shadow alone (1 with contact shadows off or no sun).
    ContactShadows,
    /// The surface cache's radiance at each pixel's surface, magenta where no resident card
    /// sees it or outside the SDF GI view (LGT-41).
    SurfaceCache,
    /// The radiance cache's light at each pixel in its normal's direction, magenta outside it
    /// or outside the SDF GI view (LGT-41).
    RadianceProbes,
}

impl LightingDebug {
    pub fn code(self) -> u32 {
        match self {
            LightingDebug::None => 0,
            LightingDebug::LightComplexity => 1,
            LightingDebug::Cascades => 2,
            LightingDebug::Ao => 3,
            LightingDebug::DiffuseIndirect => 4,
            LightingDebug::SunShadow => 5,
            LightingDebug::Reflections => 6,
            LightingDebug::ContactShadows => 7,
            LightingDebug::SurfaceCache => 8,
            LightingDebug::RadianceProbes => 9,
        }
    }

    /// What the screen probes' debug pass shows for this view.
    fn screen_probe_debug(self) -> ScreenProbeDebug {
        match self {
            LightingDebug::SurfaceCache => ScreenProbeDebug::SurfaceCache,
            LightingDebug::RadianceProbes => ScreenProbeDebug::RadianceProbes,
            _ => ScreenProbeDebug::Off,
        }
    }
}

/// The sun this frame: the brightest shadowed directional light. The sky reads it through
/// [`LightingHandle::sun`] or the [`SUN`] uniform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunState {
    /// Unit direction from the ground to the sun.
    pub to_sun: Vec3,
    pub angular_radius_rad: f32,
    /// Linear colour at luminance 1.
    pub color: [f32; 3],
    pub illuminance_lux: f32,
    pub casts_shadows: bool,
}

impl SunState {
    fn from_light(light: &LightDesc) -> Self {
        let angular = match light.kind {
            LightKind::Directional { angular_diameter } => angular_diameter * 0.5,
            _ => 0.0,
        };
        Self {
            to_sun: (light.direction * -1.0).normalize_or_zero(),
            angular_radius_rad: angular,
            color: light.color,
            illuminance_lux: light.intensity,
            casts_shadows: light.casts_shadows,
        }
    }

    /// The [`SUN`] uniform: direction to the sun and angular radius, colour and lux.
    pub fn to_bytes(&self) -> Vec<u8> {
        let d = self.to_sun;
        let c = self.color;
        f32_bytes(&[
            d.x,
            d.y,
            d.z,
            self.angular_radius_rad,
            c[0],
            c[1],
            c[2],
            self.illuminance_lux,
        ])
    }
}

/// Counts from the last frame, for tests and overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightingStats {
    pub local_lights: u32,
    pub directional_lights: u32,
    pub shadowed_local_lights: u32,
    pub cascades: u32,
    pub local_shadow_layers: u32,
    pub shadow_draws: u32,
    /// Casters drawn as their mesh, cross-fading ones included, summed over every shadow map.
    pub shadow_meshes: u32,
    /// Casters drawn as their impostor, summed over every shadow map (LGT-19).
    pub shadow_impostors: u32,
    /// Casters whose mesh was drawn cross-fading with their impostor, summed over every shadow
    /// map (LGT-19). Each is counted in `shadow_impostors` too.
    pub shadow_fading: u32,
    /// Casters other features drew through a [`MapCasters`] hook (impostor placement groups,
    /// HLOD proxies; WPART-31), summed over every shadow map.
    pub shadow_feature_casters: u32,
    pub froxels: u32,
    /// Of [`Self::froxels`], those the cluster pass built: the columns and rows over each
    /// view's render rectangle, which is smaller than the grid while dynamic resolution draws
    /// below its largest scale (POST-27).
    pub cluster_froxels: u32,
    /// Area lights (rectangles, discs, triangles), emissive-mesh parts included.
    pub area_lights: u32,
    /// Whether the last view was lit by the lean resolve (LGT-61).
    pub lean_resolve: bool,
    /// What kept the last view from it, a bit each ([`Self::whole_reasons`]).
    pub whole_for: u32,
    /// Emissive-mesh parts lit this frame.
    pub emitter_parts: u32,
    /// Lightmapped instances the lightmap pass drew, summed over the frame's views (LGT-21).
    pub lightmap_receivers: u32,
    /// Receivers that could not be placed: no instance, lightmap or rect, a skinned mesh, or
    /// an instance placed twice.
    pub lightmap_skipped: u32,
    /// Shadow casters left out of masked lights' maps under `r.shadow.method = baked`, summed
    /// over every shadow map.
    pub shadow_baked_out: u32,
    /// Shadow maps under `r.shadow.keep_still` (LGT-60), summed over the views: those whose
    /// kept still casters were used as they were,
    pub shadow_maps_kept: u32,
    /// those whose still casters were drawn again,
    pub shadow_maps_redrawn: u32,
    /// and of the kept ones, those nothing moved in, which were not touched at all.
    pub shadow_maps_idle: u32,
    /// Lights whose static shadows pixels without a lightmap take from the probes' shadow
    /// channels (LGT-23), the most in any view.
    pub probe_shadow_lights: u32,
}

/// [`LightingStats::whole_for`]'s bits past the resolve's own flags.
const WHOLE_AREA_LIGHTS: u32 = 1 << 30;
const WHOLE_DEBUG: u32 = 1 << 31;

impl LightingStats {
    /// What the last view drew that only the whole lighting program does, in the settings' and the
    /// guide's words. Empty when the lean one lit it (LGT-61, SET-25).
    pub fn whole_reasons(&self) -> Vec<&'static str> {
        const REASONS: [(u32, &str); 9] = [
            (2, "bounced light in screen space"),
            (262_144 | 524_288, "bounced light from distance fields"),
            (32, "screen-space reflections"),
            (64 | 128, "contact shadows"),
            (4 | 32_768 | 131_072, "light probes"),
            (65_536, "reflection captures"),
            (8_192 | 16_384, "lightmaps"),
            (WHOLE_AREA_LIGHTS, "area lights"),
            (512 | WHOLE_DEBUG, "a debug or baking view"),
        ];
        let used = |(bits, _): &&(u32, &str)| self.whole_for & bits != 0;
        REASONS.iter().filter(used).map(|(_, name)| *name).collect()
    }
}

#[derive(Clone, Copy)]
struct FroxelReadback {
    grid: ClusterGrid,
    froxels: Buffer,
    indices: Buffer,
    capacity: u64,
}

/// Lighting's slot of the render world: the ECS's lights and sky as of the last extract.
#[derive(Clone, Debug, Default)]
pub struct LightingExtract {
    /// Each light entity's bits and light.
    pub lights: Vec<(u64, LightDesc)>,
    /// A [`SkyLight`]'s two hemisphere radiances in nits.
    pub sky: Option<([f32; 3], [f32; 3])>,
    /// Each entity's bits and [`EmissiveMeshLight`].
    pub emissive: Vec<(u64, EmissiveMeshLight)>,
    /// Each entity's bits and [`LightmapReceiver`] (LGT-21).
    pub receivers: Vec<(u64, LightmapReceiver)>,
}

/// A registered emitter: its parts in model space and whether both faces emit.
#[derive(Clone)]
struct Emitter {
    parts: Vec<EmitterPart>,
    two_sided: bool,
}

struct Shared {
    /// What occludes the shadowed directional light beyond the cascades (clouds).
    sun_occlusion: Option<SunOcclusion>,
    /// The sky's radiance as L2 SH, in place of the hemispheres where the sky is read.
    sky_sh: Option<ShL2>,
    /// The sky's prefiltered radiance, for the specular sky.
    sky_cubemap: Option<SkyCubemap>,
    settings: LightingSettings,
    cluster: ClusterConfig,
    debug: LightingDebug,
    user: BTreeMap<u64, LightDesc>,
    ecs: Vec<(u64, LightDesc)>,
    emitters: BTreeMap<EmitterId, Emitter>,
    next_emitter: u32,
    user_emissive: BTreeMap<u64, EmissiveMeshLight>,
    ecs_emissive: Vec<(u64, EmissiveMeshLight)>,
    /// A probe bake is running: drawn emitters' emission is left out of `scene.hdr`.
    baking: bool,
    sky: Option<([f32; 3], [f32; 3])>,
    ecs_sky: Option<([f32; 3], [f32; 3])>,
    probes: Option<ProbeVolume>,
    /// The lights of the probe volume's point shadow channels, in order (LGT-23).
    probe_points: Vec<LightKey>,
    probes_dirty: bool,
    /// The probe volume's time keys (LGT-36); `probes` is key 0.
    keyed_probes: Option<KeyedProbeSet>,
    /// Streamed cells' probes (LGT-37), by the caller's cell key; while any has a key loaded
    /// they replace `probes`.
    probe_cells: BTreeMap<ProbePlace, ProbeCell>,
    /// What the pages did, as of the last frame.
    probe_pages: ProbePageStats,
    next_probe_generation: u64,
    /// The direction toward the sun the time keys follow; `None`: the first directional light.
    key_sun: Option<Vec3>,
    /// What the time-key blend did, as of the last frame.
    time_keys: TimeKeyStats,
    captures: Vec<String>,
    captured: HashMap<(ViewId, String), (Texture, GraphTextureDesc)>,
    froxels: HashMap<ViewId, FroxelReadback>,
    /// What each view published to `forward.view_light` in its last build.
    forward_views: BTreeMap<ViewId, ForwardViewLight>,
    /// Each view's lighting volume grid in its last build (LGT-16); absent while it is off.
    volumes: BTreeMap<ViewId, (VolumeGrid, ForwardVolume)>,
    packed: Vec<GpuLight>,
    sun: Option<SunState>,
    stats: LightingStats,
    timer: GpuTimer,
    /// Why the resolve for the scene's current shading models failed to build.
    model_error: Option<String>,
    /// Lights every view with the whole resolve, for the tests that compare the two.
    whole_resolve: bool,
    /// Lightmaps and their receivers (LGT-21).
    lightmaps: LightmapStore,
    /// Placed reflection captures (LGT-17).
    reflection_captures: BTreeMap<CaptureId, PlacedCapture>,
    next_capture_generation: u64,
    /// The captures each view's block listed in its last build, in blend order.
    view_captures: BTreeMap<ViewId, Vec<CaptureId>>,
    /// Which run-time captures render which faces (LGT-24).
    runtime: RuntimeCaptures,
    /// The capture pool and what its slots hold, as of the last view built, for
    /// [`LightingHandle::read_reflection_capture`].
    capture_pool: Option<(CaptureArray, CaptureResidency)>,
    /// SDF GI's surface cache (LGT-09): the scene, the atlas layout and the schedule.
    surface_cache: SurfaceCache,
    /// Its GPU atlas, made the first frame it runs.
    surface_cache_gpu: Option<SurfaceCacheGpu>,
    /// SDF GI's radiance cache (LGT-39): the probe windows and the schedule.
    radiance_cache: RadianceCache,
    /// Its GPU probes, made the first frame it runs.
    radiance_cache_gpu: Option<RadianceCacheGpu>,
    /// SDF GI's screen probes (LGT-40) in the view the caches follow, made the first frame
    /// they run.
    screen_probes_gpu: Option<ScreenProbesGpu>,
    /// The last frame the screen probes ran: a frame that follows another resets their
    /// history (LGT-41).
    screen_probe_frame: Option<u64>,
    /// Views whose resolve read SDF GI in the last frame built (LGT-41).
    sdf_views: u32,
    /// The frame `sdf_views` counts.
    sdf_views_frame: u64,
    /// SDF GI's GPU memory, measured each frame the caches are planned.
    gi_memory: GiMemory,
}

impl Shared {
    /// Whether some cell has a key loaded, so that probes are read from pages. Rooms alone do not
    /// count: they lie over cells.
    fn has_probe_cells(&self) -> bool {
        let mut placed = self.probe_cells.iter();
        placed.any(|(p, c)| matches!(p, ProbePlace::Cell(_)) && c.template().is_some())
    }

    /// Measures SDF GI's GPU memory into `gi_memory` (LGT-41).
    fn measure_gi(&mut self, device: &Device) {
        self.gi_memory = GiMemory {
            surface_cache: self
                .surface_cache_gpu
                .as_ref()
                .map_or(0, |g| g.gpu_bytes(device)),
            radiance_cache: self
                .radiance_cache_gpu
                .as_ref()
                .map_or(0, |g| g.gpu_bytes(device)),
            screen_probes: self
                .screen_probes_gpu
                .as_ref()
                .map_or(0, |g| g.gpu_bytes(device)),
        };
    }

    /// Places `id` with a new generation, once its face size matches the other captures'.
    fn place_capture(
        &mut self,
        id: CaptureId,
        desc: CaptureDesc,
        baked: Option<Arc<ReflectionCapture>>,
    ) -> Result<(), LightingError> {
        let face = desc.face_size;
        if let Some((other, _)) = self
            .reflection_captures
            .iter()
            .find(|(k, c)| **k != id && c.desc.face_size != face)
        {
            return Err(LightingError::BadCapture(format!(
                "capture {} has another face size than {face}",
                other.0
            )));
        }
        if baked.is_some() {
            self.runtime.remove(id);
        }
        self.next_capture_generation += 1;
        let generation = self.next_capture_generation;
        self.reflection_captures.insert(
            id,
            PlacedCapture {
                desc,
                baked,
                generation,
                terms_generation: generation,
            },
        );
        Ok(())
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            settings: LightingSettings::default(),
            cluster: ClusterConfig::default(),
            debug: LightingDebug::None,
            user: BTreeMap::new(),
            ecs: Vec::new(),
            emitters: BTreeMap::new(),
            next_emitter: 0,
            user_emissive: BTreeMap::new(),
            ecs_emissive: Vec::new(),
            baking: false,
            sky: None,
            ecs_sky: None,
            probes: None,
            probe_points: Vec::new(),
            probes_dirty: false,
            keyed_probes: None,
            probe_cells: BTreeMap::new(),
            probe_pages: ProbePageStats::default(),
            next_probe_generation: 0,
            key_sun: None,
            time_keys: TimeKeyStats::default(),
            captures: Vec::new(),
            captured: HashMap::new(),
            froxels: HashMap::new(),
            forward_views: BTreeMap::new(),
            volumes: BTreeMap::new(),
            packed: Vec::new(),
            sun: None,
            stats: LightingStats::default(),
            timer: GpuTimer::default(),
            model_error: None,
            whole_resolve: false,
            sun_occlusion: None,
            sky_sh: None,
            sky_cubemap: None,
            reflection_captures: BTreeMap::new(),
            next_capture_generation: 0,
            view_captures: BTreeMap::new(),
            runtime: RuntimeCaptures::default(),
            capture_pool: None,
            lightmaps: LightmapStore::default(),
            surface_cache: SurfaceCache::new(SurfaceCacheSettings::default()),
            surface_cache_gpu: None,
            radiance_cache: RadianceCache::new(RadianceCacheSettings::default()),
            radiance_cache_gpu: None,
            screen_probes_gpu: None,
            screen_probe_frame: None,
            sdf_views: 0,
            sdf_views_frame: 0,
            gi_memory: GiMemory::default(),
        }
    }
}

/// What a probe bake changed, to put back after it.
pub(crate) struct BakeRestore {
    settings: LightingSettings,
    captures: Vec<String>,
}

/// Shared access to a [`LightingFeature`] after it was added to a renderer.
#[derive(Clone, Default)]
pub struct LightingHandle(Arc<Mutex<Shared>>);

/// A map of how much of the shadowed directional light gets through occluders the shadow
/// cascades do not hold, such as clouds: a square `R32Float` texture of `size` texels a side
/// over `extent_m`, lying on the horizontal plane at `centre`'s height, made along `to_light`
/// (the direction toward the light). The resolve multiplies the light at a surface by the map
/// where the light's ray through the surface crosses that plane (read bilinearly, held at the
/// edge), fading to no occlusion over `fade_m` above the plane, where a surface is among or
/// over the occluders. Another feature owns and fills the texture; lighting only reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunOcclusion {
    pub texture: Texture,
    pub size: u32,
    pub centre: WorldPos,
    pub extent_m: f32,
    pub to_light: Vec3,
    pub fade_m: f32,
}

impl SunOcclusion {
    /// The map's reading at world point `p` (bilinear, held at the edge), faded above the
    /// plane, from texels `texels` (`size`², x fastest): the resolve's `sun_occlusion`.
    pub fn at(&self, texels: &[f32], p: WorldPos) -> f32 {
        let n = self.size.max(1) as i32;
        if texels.len() < (n * n) as usize {
            return 1.0;
        }
        let l = self.to_light;
        let ly = l.y.max(1e-3);
        let t = ((self.centre.0.y - p.0.y) as f32) / ly;
        let qx = (p.0.x - self.centre.0.x) as f32 + l.x * t;
        let qz = (p.0.z - self.centre.0.z) as f32 + l.z * t;
        let scale = n as f32 / self.extent_m.max(1e-3);
        let top = (n - 1) as f32;
        let fx = (qx * scale + 0.5 * n as f32 - 0.5).clamp(0.0, top);
        let fz = (qz * scale + 0.5 * n as f32 - 0.5).clamp(0.0, top);
        let (x0, z0) = (fx.floor(), fz.floor());
        let (tx, tz) = (fx - x0, fz - z0);
        let (x0, z0) = (x0 as i32, z0 as i32);
        let at = |x: i32, z: i32| texels[(z.min(n - 1) * n + x.min(n - 1)) as usize];
        let a = at(x0, z0) + (at(x0 + 1, z0) - at(x0, z0)) * tx;
        let b = at(x0, z0 + 1) + (at(x0 + 1, z0 + 1) - at(x0, z0 + 1)) * tx;
        let v = a + (b - a) * tz;
        let above = ((p.0.y - self.centre.0.y) as f32 / self.fade_m.max(1e-3)).clamp(0.0, 1.0);
        v + (1.0 - v) * above
    }
}

/// A cube texture of the sky's radiance in nits (six layers, `Rgba16Float` or another filterable
/// float format), mip `m` prefiltered for GGX roughness `m / (mips − 1)` (the split-sum
/// approximation, n = v = r). The resolve reads it for the sky in reflections where no probe
/// covers the point; another feature owns and fills it, lighting only reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyCubemap {
    pub texture: Texture,
    pub mips: u32,
}

impl SkyCubemap {
    /// The mip the resolve reads for `roughness` (fractional: it blends two).
    pub fn lod(&self, roughness: f32) -> f32 {
        roughness.clamp(0.0, 1.0) * self.mips.saturating_sub(1) as f32
    }
}

impl LightingHandle {
    /// The sky's radiance as L2 spherical harmonics in nits (the basis of [`ShL2`]). While set
    /// it replaces the two hemispheres wherever the resolve, SSGI and SSR read the sky: diffuse
    /// ambient is its irradiance and the sky in a direction its radiance, so a low sun lights
    /// the side facing it. `None` (the default) keeps the hemispheres. The forward-lighting
    /// contract (translucent surfaces) keeps the hemispheres either way. The environment's sky
    /// capture sets it.
    pub fn set_sky_sh(&self, sh: Option<ShL2>) {
        self.lock().sky_sh = sh;
    }

    /// See [`Self::set_sky_sh`].
    pub fn sky_sh(&self) -> Option<ShL2> {
        self.lock().sky_sh
    }

    /// The sky's prefiltered radiance (see [`SkyCubemap`]): where no probe covers a point, the
    /// resolve's indirect specular reads it at the surface's roughness and an SSR ray that
    /// leaves the screen reads its sharpest mip, in place of the SH or hemispheres. `None` (the
    /// default) keeps them. The environment's sky capture sets it.
    pub fn set_sky_cubemap(&self, cube: Option<SkyCubemap>) {
        self.lock().sky_cubemap = cube;
    }

    /// See [`Self::set_sky_cubemap`].
    pub fn sky_cubemap(&self) -> Option<SkyCubemap> {
        self.lock().sky_cubemap
    }

    /// Places, replaces (`Some`) or removes (`None`) the reflection capture `id` (LGT-17).
    /// Reflections read the captures nearest each view's camera, at most
    /// `r.gi.captures_per_view`, blended smallest box first, before the probes and the sky:
    /// the resolve's indirect specular, SSR where its ray finds nothing, and translucent
    /// surfaces through the forward contract. Every capture in a handle has the same face size;
    /// one of another size is [`LightingError::BadCapture`], as is a bad description. So is
    /// one of another [`crate::CaptureEncoding`] (LGT-25): the slots are one texture of one
    /// format.
    pub fn set_reflection_capture(
        &self,
        id: CaptureId,
        capture: Option<Arc<ReflectionCapture>>,
    ) -> Result<(), LightingError> {
        let mut s = self.lock();
        let Some(capture) = capture else {
            s.reflection_captures.remove(&id);
            s.runtime.remove(id);
            return Ok(());
        };
        capture.desc.check()?;
        if capture.mips() != capture.desc.mips() {
            return Err(LightingError::BadCapture(
                "the capture's mips do not match its face size".into(),
            ));
        }
        let encoding = capture.encoding();
        if let Some((other, c)) = s
            .reflection_captures
            .iter()
            .find(|(k, c)| **k != id && c.baked.as_ref().is_some_and(|b| b.encoding() != encoding))
        {
            let other_encoding = c.baked.as_ref().map_or("", |b| b.encoding().as_str());
            return Err(LightingError::BadCapture(format!(
                "capture {} is {other_encoding}, not {}",
                other.0,
                encoding.as_str()
            )));
        }
        let desc = capture.desc;
        s.place_capture(id, desc, Some(capture))
    }

    /// Replaces the placed baked capture `id` with `capture`, the same capture with other light
    /// terms (LGT-31), in place (LGT-27): it keeps its generation and slot, so it is not
    /// uploaded again, and its slot is relit with the new terms by the next relight that
    /// reaches it. A streamed capture holds the sun terms of the keys the sun's pair names only,
    /// and swaps them so as the pair moves. An error when `id` is not a placed baked capture with
    /// terms, or `capture` has no terms or other mips ([`ReflectionCapture::same_mips`]).
    pub fn set_reflection_capture_terms(
        &self,
        id: CaptureId,
        capture: Arc<ReflectionCapture>,
    ) -> Result<(), LightingError> {
        let mut s = self.lock();
        let not_placed =
            || LightingError::BadCapture(format!("capture {} is not a placed relit capture", id.0));
        let fits = s
            .reflection_captures
            .get(&id)
            .and_then(|c| c.baked.as_ref())
            .filter(|b| b.terms().is_some())
            .ok_or_else(not_placed)?
            .same_mips(&capture);
        if !fits || capture.terms().is_none() {
            return Err(LightingError::BadCapture(format!(
                "capture {} is replaced in place only by its own mips with light terms",
                id.0
            )));
        }
        s.next_capture_generation += 1;
        let terms_generation = s.next_capture_generation;
        let placed = s.reflection_captures.get_mut(&id).ok_or_else(not_placed)?;
        placed.baked = Some(capture);
        placed.terms_generation = terms_generation;
        Ok(())
    }

    /// Places, replaces (`Some`) or removes (`None`) the run-time reflection capture `id`
    /// (LGT-24): a capture with no baked texels, rendered from `desc`'s position as six capture
    /// views of the scene through the renderer, a few faces a frame under
    /// `r.gi.capture_faces_per_frame`, prefiltered on the GPU and written into a slot of the
    /// same pool baked captures use, so every reader reads it as it reads them. It is read only
    /// once all six faces are in its slot, and rendered again as `refresh` says
    /// ([`CaptureRefresh`]). Its face size must be that of the other captures; while one is
    /// placed the pool holds halves and BC6H captures are decoded at upload.
    pub fn set_runtime_capture(
        &self,
        id: CaptureId,
        capture: Option<(CaptureDesc, CaptureRefresh)>,
    ) -> Result<(), LightingError> {
        let mut s = self.lock();
        let Some((desc, refresh)) = capture else {
            s.reflection_captures.remove(&id);
            s.runtime.remove(id);
            return Ok(());
        };
        desc.check()?;
        s.place_capture(id, desc, None)?;
        let generation = s.next_capture_generation;
        s.runtime.place(id, desc, refresh, generation);
        Ok(())
    }

    /// Renders the run-time capture `id` again (LGT-24), for a scene that changed; it keeps
    /// being read as it is until its new faces are in. Nothing for a baked capture.
    pub fn refresh_reflection_capture(&self, id: CaptureId) {
        self.lock().runtime.refresh(id);
    }

    /// The capture `id` as it is read: a baked capture as placed; a run-time capture (LGT-24)
    /// read back from its slot, every mip, as a capture of halves or, from a BC6H pool
    /// (LGT-32), of its blocks, so a tool can save it as a baked one. An error for a run-time
    /// capture whose faces are not all in its slot yet.
    pub fn read_reflection_capture(
        &self,
        device: &Device,
        id: CaptureId,
    ) -> Result<ReflectionCapture, LightingError> {
        let (placed, rendered, pool) = {
            let s = self.lock();
            let placed = s.reflection_captures.get(&id).cloned().ok_or_else(|| {
                LightingError::BadCapture(format!("no capture {} is placed", id.0))
            })?;
            let rendered = s.runtime.rendered(id, placed.generation);
            (placed, rendered, s.capture_pool.clone())
        };
        // A relightable capture (LGT-31) resident in a pool written on the GPU is read from
        // its slot, as relit; any other baked capture as placed.
        let relit_slot = placed.baked.as_ref().and_then(|b| {
            let (array, residency) = pool.as_ref()?;
            b.terms()?;
            array
                .storage
                .then(|| residency.slot_of(id, placed.generation))
                .flatten()
        });
        if let Some(baked) = &placed.baked
            && relit_slot.is_none()
        {
            return Ok((**baked).clone());
        }
        let not_yet = || LightingError::Capture(format!("capture {} is not rendered yet", id.0));
        let (array, residency) = pool.ok_or_else(not_yet)?;
        let slot = match relit_slot {
            Some(slot) => slot,
            None => rendered
                .map(|r| r.0)
                .filter(|slot| residency.slot_of(id, placed.generation) == Some(*slot))
                .ok_or_else(not_yet)?,
        };
        if array.face != placed.desc.face_size {
            return Err(not_yet());
        }
        if array.format == Format::Bc6hRgbUfloat {
            let blocks = read_bc6h_slot(device, array.texture, array.face, array.mips, slot)
                .map_err(|e| LightingError::Capture(e.to_string()))?;
            return ReflectionCapture::from_bc6h(placed.desc, blocks);
        }
        if array.format != Format::Rgba16Float {
            return Err(not_yet());
        }
        let mut levels = Vec::with_capacity(array.mips as usize);
        for mip in 0..array.mips {
            let mut level = Vec::new();
            for face in 0..CAPTURE_FACES {
                let data = device.read_texture(array.texture, mip, CAPTURE_FACES * slot + face)?;
                let texels = data
                    .to_f32()
                    .ok_or_else(|| LightingError::Capture("the capture is not float".into()))?;
                level.extend(texels.iter().map(|t| [t[0], t[1], t[2]]));
            }
            levels.push(level);
        }
        ReflectionCapture::from_levels(placed.desc, levels)
    }

    /// The placed reflection captures, by id.
    pub fn reflection_captures(&self) -> Vec<CaptureId> {
        self.lock().reflection_captures.keys().copied().collect()
    }

    /// The captures `view` read in its last frame, in the order it blended them (resident in
    /// the capture slots); empty while captures are off or none is placed.
    pub fn view_captures(&self, view: ViewId) -> Vec<CaptureId> {
        self.lock()
            .view_captures
            .get(&view)
            .cloned()
            .unwrap_or_default()
    }

    /// Multiplies the shadowed directional light by `occlusion` (see [`SunOcclusion`]); `None`
    /// (the default) leaves it as the cascades give it. The environment's clouds set it.
    pub fn set_sun_occlusion(&self, occlusion: Option<SunOcclusion>) {
        self.lock().sun_occlusion = occlusion;
    }

    /// See [`Self::set_sun_occlusion`].
    pub fn sun_occlusion(&self) -> Option<SunOcclusion> {
        self.lock().sun_occlusion
    }

    /// Why the resolve for the GPU scene's current shading models failed to build, such as a
    /// model's WGSL that does not compile. Lighting then keeps the last resolve that built (at
    /// registration, the standard model alone), where unknown model ids shade as the standard
    /// dielectric, and does not try that table again. `None` when the resolve matches the
    /// table.
    pub fn shading_model_error(&self) -> Option<String> {
        self.lock().model_error.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Adds or replaces a light under `key`. Lights from ECS components are kept apart.
    pub fn set_light(&self, key: u64, light: LightDesc) {
        self.lock().user.insert(key, light);
    }

    pub fn remove_light(&self, key: u64) {
        self.lock().user.remove(&key);
    }

    /// The light set under `key`.
    pub fn light(&self, key: u64) -> Option<LightDesc> {
        self.lock().user.get(&key).copied()
    }

    /// Removes the caller's lights and emissive meshes (not the registered emitters). A streamed
    /// world's lamps (`euc_world_render::WorldLamps`) go too, and come back at its next sync.
    pub fn clear_lights(&self) {
        let mut s = self.lock();
        s.user.clear();
        s.user_emissive.clear();
    }

    /// Registers the emitting triangles of a mesh, merged into parts once, for emissive-mesh
    /// lights to use.
    pub fn add_emitter(&self, mesh: &EmitterMesh) -> Result<EmitterId, LightingError> {
        let parts = decompose(mesh)?;
        let mut s = self.lock();
        let id = EmitterId(s.next_emitter);
        s.next_emitter += 1;
        s.emitters.insert(
            id,
            Emitter {
                parts,
                two_sided: mesh.two_sided,
            },
        );
        Ok(id)
    }

    /// Lights that use it stop shining.
    pub fn remove_emitter(&self, id: EmitterId) {
        self.lock().emitters.remove(&id);
    }

    /// An emitter's parts in model space.
    pub fn emitter_parts(&self, id: EmitterId) -> Option<Vec<EmitterPart>> {
        self.lock().emitters.get(&id).map(|e| e.parts.clone())
    }

    /// Adds or replaces an emissive-mesh light under `key`. ECS ones are kept apart.
    pub fn set_emissive_mesh(&self, key: u64, light: EmissiveMeshLight) {
        self.lock().user_emissive.insert(key, light);
    }

    pub fn remove_emissive_mesh(&self, key: u64) {
        self.lock().user_emissive.remove(&key);
    }

    /// Adds a cooked lightmap atlas (LGT-21), uploaded at the next prepare. `points` names the
    /// lights of the mask's point channels, in order (the bake scene's first point lights);
    /// its sun channel, when it has one, is the shadowed directional light. Refused when the
    /// atlas is unsound or `points` does not match its channels.
    pub fn add_lightmap(
        &self,
        lightmap: Lightmap,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        self.lock().lightmaps.add(lightmap, points)
    }

    /// Adds a lightmap atlas baked at several times of day (LGT-36): `lightmaps[k]` was baked
    /// at the time whose sun is toward unit `keys[k]` (below the horizon for a night key), all
    /// with the same size, rects and mask channels, and `points` names the mask's point lights
    /// as for [`Self::add_lightmap`]. The lightmap pass reads the two keys nearest the sun
    /// blended ([`crate::time_keys::key_blend`]), with only those two on the GPU. One key is
    /// [`Self::add_lightmap`]. Receivers place it by the id as any atlas.
    pub fn add_keyed_lightmap(
        &self,
        keys: &[Vec3],
        lightmaps: Vec<Lightmap>,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        self.lock().lightmaps.add_keyed(keys, lightmaps, points)
    }

    /// Adds a lightmap atlas baked at several times of day with no key loaded yet (LGT-37), for a
    /// streamer that loads only the keys the sun wants: `layout` gives the size, rects and mask
    /// channels every key has (its texels are not read), `keys` and `points` as for
    /// [`Self::add_keyed_lightmap`]. Keys come and go with [`Self::set_lightmap_key`]; the pass
    /// blends the two loaded keys nearest the sun, and while none is loaded its receivers take
    /// the probes.
    pub fn add_streamed_lightmap(
        &self,
        keys: &[Vec3],
        layout: Lightmap,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        self.lock().lightmaps.add_streamed(keys, layout, points)
    }

    /// Loads (`Some`) or drops (`None`) key `key` of a keyed atlas (LGT-37); a loaded key has the
    /// atlas's size, rects and mask channels.
    pub fn set_lightmap_key(
        &self,
        id: LightmapId,
        key: usize,
        lightmap: Option<Lightmap>,
    ) -> Result<(), LightingError> {
        self.lock().lightmaps.set_key(id, key, lightmap)
    }

    /// The direction toward the sun that baked time keys follow (LGT-36); `None`, the default,
    /// takes the first directional light's. A game whose night light is the moon sets it from
    /// its clock each frame. Without either, the keys stay where they were.
    pub fn set_key_sun(&self, to_sun: Option<Vec3>) {
        self.lock().key_sun = to_sun.map(|d| d.normalize_or_zero());
    }

    /// What the time-key blend did as of the last frame (LGT-36).
    pub fn time_key_stats(&self) -> TimeKeyStats {
        self.lock().time_keys.clone()
    }

    /// Removes an atlas; its receivers fall back to probes until it or another is placed.
    pub fn remove_lightmap(&self, id: LightmapId) {
        self.lock().lightmaps.remove(id);
    }

    /// Adds or replaces a receiver under `key`. [`LightmapReceiver`] components are kept apart.
    pub fn set_receiver(&self, key: u64, receiver: LightmapReceiver) {
        self.lock().lightmaps.user.insert(key, receiver);
    }

    pub fn remove_receiver(&self, key: u64) {
        self.lock().lightmaps.user.remove(&key);
    }

    /// The sky's two hemispheres. A [`SkyLight`] component overrides it; without either the
    /// sky is black.
    pub fn set_sky(&self, sky: SkyLight) {
        self.lock().sky = Some(sky.radiance());
    }

    /// Replaces the probe volume the resolve and SSGI sample for ambient light. Its sun shadow
    /// channel, if it has one, is the shadowed directional light; its point channels name no
    /// light ([`Self::set_baked_probes`] names them).
    pub fn set_probes(&self, probes: Option<ProbeVolume>) {
        let mut s = self.lock();
        s.keyed_probes = None;
        s.probes = probes;
        s.probe_points.clear();
        s.probes_dirty = true;
    }

    /// Replaces the probe volume with a baked one and the lights its point shadow channels
    /// hold, in order (the bake scene's first point lights, as for [`Self::add_lightmap`]).
    /// Under `r.shadow.method = baked`, pixels without a lightmap and forward surfaces take
    /// the static shadows of the lights whose maps leave baked casters out from these channels
    /// (LGT-23). Refused when `points` does not match the channels or the channels do not
    /// match the probes.
    pub fn set_baked_probes(
        &self,
        probes: ProbeVolume,
        points: &[LightKey],
    ) -> Result<(), LightingError> {
        Self::check_baked_probes(&probes, points)?;
        let mut s = self.lock();
        s.keyed_probes = None;
        s.probes = Some(probes);
        s.probe_points = points.to_vec();
        s.probes_dirty = true;
        Ok(())
    }

    /// Replaces the probe volume with one baked at several times of day (LGT-36):
    /// `volumes[k]` was baked at the time whose sun is toward unit `keys[k]`, all over the same
    /// grid with the same validity and shadow channels (one cell's keys, as LGT-22 bakes them),
    /// and `points` names the channels' point lights as for [`Self::set_baked_probes`]. Every
    /// reader samples the two keys nearest the sun blended ([`crate::time_keys::key_blend`]),
    /// written into the probe buffer by `lighting.probe_blend` when the pair or its weight
    /// moves, with only those two keys on the GPU. One key is [`Self::set_baked_probes`].
    pub fn set_keyed_probes(
        &self,
        keys: &[Vec3],
        mut volumes: Vec<ProbeVolume>,
        points: &[LightKey],
    ) -> Result<(), LightingError> {
        crate::lightmap_pass::check_keys(keys, volumes.len())
            .map_err(LightingError::BadProbeVolume)?;
        if volumes.len() == 1 {
            return self.set_baked_probes(volumes.remove(0), points);
        }
        let first = &volumes[0];
        for (k, v) in volumes.iter().enumerate() {
            Self::check_baked_probes(v, points)?;
            let same = v.origin == first.origin
                && v.spacing_m == first.spacing_m
                && v.dims == first.dims
                && v.probes.len() == first.probes.len()
                && v.valid == first.valid
                && v.shadow_sun == first.shadow_sun
                && v.shadow_points == first.shadow_points
                && v.shadow.len() == first.shadow.len();
            if !same {
                return Err(LightingError::BadProbeVolume(format!(
                    "key {k}'s volume does not match key 0's grid, validity or shadow channels"
                )));
            }
        }
        let mut s = self.lock();
        s.probes = Some(volumes[0].clone());
        s.probe_points = points.to_vec();
        s.probes_dirty = true;
        s.next_probe_generation += 1;
        let generation = s.next_probe_generation;
        s.keyed_probes = Some(KeyedProbeSet {
            keys: keys.iter().map(|k| k.normalize_or_zero()).collect(),
            volumes,
            generation,
        });
        Ok(())
    }

    /// Places a streamed cell's probes (LGT-37) under `cell`, the caller's key (world
    /// partition's cell bits), with no key loaded yet; it replaces what `cell` held. While any
    /// placed cell has a key loaded, every reader samples the cells' volumes, each found by
    /// position (the probe buffer is paged), instead of the volume of [`Self::set_probes`];
    /// a point within half a spacing of its cell's grid blends in the neighbouring cell
    /// (`r.gi.probe_page_seams`). Every cell's footprint must be the same square on one lattice.
    pub fn set_probe_cell(&self, cell: u64, desc: ProbeCellDesc) -> Result<(), LightingError> {
        let bad = LightingError::BadProbeVolume;
        check_footprint(desc.footprint_min, desc.footprint_max).map_err(bad)?;
        self.place_probes(ProbePlace::Cell(cell), desc)
    }

    /// Places a room's own probes (LGT-67) under `room`, the caller's key, with no key loaded yet;
    /// it replaces what `room` held. While it has a key loaded and is over a leaf cell of
    /// [`Self::set_probe_cell`], whatever is in its box is lit by its probes and by no others: the
    /// smallest room that holds a point, of at most 16 over one leaf cell. The light steps where
    /// the box ends, but not behind [`Self::set_probe_room_openings`]. Without cells rooms wait.
    pub fn set_probe_room(&self, room: u64, desc: ProbeRoomDesc) -> Result<(), LightingError> {
        check_room(desc.bounds_min, desc.bounds_max).map_err(LightingError::BadProbeVolume)?;
        let desc = ProbeCellDesc {
            footprint_min: desc.bounds_min,
            footprint_max: desc.bounds_max,
            keys: desc.keys,
            points: desc.points,
        };
        self.place_probes(ProbePlace::Room(room), desc)
    }

    /// The openings of a placed room, in place of those it had (LGT-69): for a metre behind each the
    /// light of the other side is blended in, as far as it is open. The four largest of those within
    /// half a metre of the box's sides are read, shut or not. Placing the room again takes them away.
    /// Two rooms that share a door should both have it, each naming the other, with boxes that touch;
    /// then each blends to one half. A room whose other side has it not blends the whole way.
    pub fn set_probe_room_openings(
        &self,
        room: u64,
        openings: &[ProbeOpening],
    ) -> Result<(), LightingError> {
        let bad = |why: String| LightingError::BadProbeVolume(format!("room {room:#x}: {why}"));
        let mut s = self.lock();
        s.next_probe_generation += 1;
        let now = s.next_probe_generation;
        let entry = s
            .probe_cells
            .get_mut(&ProbePlace::Room(room))
            .ok_or_else(|| bad("not placed".into()))?;
        let (min, max) = (entry.desc.footprint_min, entry.desc.footprint_max);
        entry.openings = place_openings(min, max, openings).map_err(bad)?;
        entry.openings_set = now;
        Ok(())
    }

    fn place_probes(&self, place: ProbePlace, desc: ProbeCellDesc) -> Result<(), LightingError> {
        let bad = LightingError::BadProbeVolume;
        crate::lightmap_pass::check_keys(&desc.keys, desc.keys.len()).map_err(bad)?;
        let mut s = self.lock();
        s.next_probe_generation += 1;
        let generation = s.next_probe_generation;
        let keys = desc.keys.len();
        s.probe_cells.insert(
            place,
            ProbeCell {
                desc: ProbeCellDesc {
                    keys: desc.keys.iter().map(|k| k.normalize_or_zero()).collect(),
                    ..desc
                },
                volumes: vec![None; keys],
                generation,
                openings: Vec::new(),
                openings_set: generation,
            },
        );
        Ok(())
    }

    /// Loads (`Some`) or drops (`None`) key `key` of a placed cell's probes. Every key's volume
    /// has the same grid, validity and shadow channels, whose point lights are the cell's
    /// `points`. The cell's page samples the two loaded keys nearest the sun blended (LGT-36);
    /// a cell with no key loaded has no page.
    pub fn set_probe_cell_key(
        &self,
        cell: u64,
        key: usize,
        volume: Option<ProbeVolume>,
    ) -> Result<(), LightingError> {
        self.set_probes_key(ProbePlace::Cell(cell), key, volume)
    }

    /// [`Self::set_probe_cell_key`] for a room.
    pub fn set_probe_room_key(
        &self,
        room: u64,
        key: usize,
        volume: Option<ProbeVolume>,
    ) -> Result<(), LightingError> {
        self.set_probes_key(ProbePlace::Room(room), key, volume)
    }

    fn set_probes_key(
        &self,
        place: ProbePlace,
        key: usize,
        volume: Option<ProbeVolume>,
    ) -> Result<(), LightingError> {
        let bad = |why: String| {
            LightingError::BadProbeVolume(match place {
                ProbePlace::Cell(cell) => format!("cell {cell:#x}: {why}"),
                ProbePlace::Room(room) => format!("room {room:#x}: {why}"),
            })
        };
        if let Some(v) = &volume
            && (v.is_empty() || v.spacing_m <= 0.0)
        {
            return Err(bad("an empty volume".into()));
        }
        let mut s = self.lock();
        let Some(entry) = s.probe_cells.get(&place) else {
            return Err(bad("not placed".into()));
        };
        if key >= entry.volumes.len() {
            return Err(bad(format!("no key {key}")));
        }
        if let Some(v) = &volume {
            Self::check_baked_probes(v, &entry.desc.points)?;
            if let Some(t) = entry
                .volumes
                .iter()
                .enumerate()
                .find_map(|(k, t)| t.as_ref().filter(|_| k != key))
            {
                check_same_grid(t, v).map_err(bad)?;
            }
        }
        let entry = s.probe_cells.get_mut(&place).expect("found above");
        entry.volumes[key] = volume;
        Ok(())
    }

    /// Takes a streamed cell's probes away.
    pub fn remove_probe_cell(&self, cell: u64) {
        self.lock().probe_cells.remove(&ProbePlace::Cell(cell));
    }

    /// Takes a room's probes away.
    pub fn remove_probe_room(&self, room: u64) {
        self.lock().probe_cells.remove(&ProbePlace::Room(room));
    }

    /// The keys of a placed cell that are loaded, in key order.
    pub fn probe_cell_keys(&self, cell: u64) -> Option<Vec<bool>> {
        self.lock()
            .probe_cells
            .get(&ProbePlace::Cell(cell))
            .map(|c| c.volumes.iter().map(Option::is_some).collect())
    }

    /// A placed cell's key `key` volume, while it is loaded (a copy).
    pub fn probe_cell_volume(&self, cell: u64, key: usize) -> Option<ProbeVolume> {
        self.lock()
            .probe_cells
            .get(&ProbePlace::Cell(cell))
            .and_then(|c| c.volumes.get(key).cloned().flatten())
    }

    /// What the streamed cells' pages did, as of the last frame (LGT-37).
    pub fn probe_page_stats(&self) -> ProbePageStats {
        self.lock().probe_pages
    }

    fn check_baked_probes(probes: &ProbeVolume, points: &[LightKey]) -> Result<(), LightingError> {
        let bad = |why: String| Err(LightingError::BadProbeVolume(why));
        let channels = probes.shadow_channels();
        if channels > crate::probes::PROBE_SHADOW_LIGHTS {
            return bad(format!("{channels} shadow channels; at most 4"));
        }
        if channels > 0 && probes.shadow.len() != probes.len() {
            return bad(format!(
                "{} shadow entries for {} probes",
                probes.shadow.len(),
                probes.len()
            ));
        }
        if points.len() != probes.shadow_points as usize {
            return bad(format!(
                "the channels hold {} point lights and {} were named",
                probes.shadow_points,
                points.len()
            ));
        }
        Ok(())
    }

    /// Registers a mesh for SDF GI's surface cache (LGT-09): its cards, its distance field and
    /// the cards' captures ([`crate::surface_cache::capture_cards`]).
    pub fn add_gi_mesh(&self, desc: GiMeshDesc) -> Result<GiMeshId, LightingError> {
        self.lock().surface_cache.add_mesh(desc)
    }

    /// Removes a GI mesh and every instance of it.
    pub fn remove_gi_mesh(&self, id: GiMeshId) {
        self.lock().surface_cache.remove_mesh(id);
    }

    /// Places (or moves) a GI instance under `key`. The surface cache lights its cards while
    /// `r.gi.method` is `sdf` (or `hwrt`, until LGT-10).
    pub fn set_gi_instance(&self, key: u64, instance: GiInstance) -> Result<(), LightingError> {
        self.lock().surface_cache.set_instance(key, instance)
    }

    pub fn remove_gi_instance(&self, key: u64) {
        self.lock().surface_cache.remove_instance(key);
    }

    /// What the surface cache held and did as of the last frame it ran.
    pub fn surface_cache_stats(&self) -> SurfaceCacheStats {
        self.lock().surface_cache.stats()
    }

    /// The card capture's counts (LGT-43): cards captured through their materials on the GPU,
    /// CPU captures uploaded while waiting, and cards still waiting.
    pub fn surface_cache_capture_stats(&self) -> CardCaptureStats {
        self.lock()
            .surface_cache_gpu
            .as_ref()
            .map(|g| g.capture_stats())
            .unwrap_or_default()
    }

    /// The surface cache's card attributes (albedo, normal and depth, emissive), once it ran
    /// (tests and tools).
    pub fn read_surface_cache_attributes(
        &self,
        device: &Device,
    ) -> Result<CardAttributes, LightingError> {
        match &self.lock().surface_cache_gpu {
            Some(gpu) => gpu.read_attributes(device),
            None => Err(LightingError::BadMeshCards(
                "the surface cache has not run".into(),
            )),
        }
    }

    /// What the radiance cache held and did as of the last frame it ran (LGT-39).
    pub fn radiance_cache_stats(&self) -> RadianceCacheStats {
        self.lock().radiance_cache.stats()
    }

    /// Refreshes the radiance cache's probes near `bounds` first at the next frame (after a
    /// change the surface cache cannot see, such as a light switched off).
    pub fn invalidate_gi(&self, bounds: crate::sdf_clipmap::WorldBounds) {
        self.lock().radiance_cache.invalidate(bounds);
    }

    /// What the global distance-field clipmap held and did as of the last frame it ran.
    pub fn sdf_clipmap_stats(&self) -> ClipmapStats {
        self.lock().surface_cache.clipmap().stats()
    }

    /// The radiance cache's probe buffer words, read back from the GPU; empty before it first
    /// ran. A tool's read that waits for the GPU: a page refuses it with `WouldBlock` (RHI-35).
    pub fn read_radiance_cache(&self, device: &Device) -> Result<Vec<u32>, LightingError> {
        match &self.lock().radiance_cache_gpu {
            Some(gpu) => gpu.read(device),
            None => Ok(Vec::new()),
        }
    }

    /// The screen probes' layout (LGT-40) while they run; `None` before they first ran.
    pub fn screen_probe_layout(&self) -> Option<ScreenProbeLayout> {
        self.lock().screen_probes_gpu.as_ref().map(|g| g.layout())
    }

    /// The screen probes' gather (irradiance and validity a pixel, row-major), read back from
    /// the GPU; empty before they first ran.
    pub fn read_screen_probes(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError> {
        match &self.lock().screen_probes_gpu {
            Some(gpu) => gpu.read_diffuse(device),
            None => Ok(Vec::new()),
        }
    }

    /// Frames the screen probes ran without a history: the first, and each after a camera
    /// cut (the renderer's `reset_history`, a resize, a frame they skipped; LGT-41).
    pub fn screen_probe_history_resets(&self) -> u64 {
        self.lock()
            .screen_probes_gpu
            .as_ref()
            .map_or(0, |g| g.history_resets())
    }

    /// SDF GI's GPU memory as of the last frame built (LGT-41): the surface cache, the
    /// radiance cache and the screen probes, 0 for each not made.
    pub fn gi_memory(&self) -> GiMemory {
        self.lock().gi_memory
    }

    /// Views whose resolve read SDF GI's screen probes in the last frame built (LGT-41).
    pub fn sdf_gi_views(&self) -> u32 {
        self.lock().sdf_views
    }

    /// The surface cache's resident cards as of the last frame it ran.
    pub fn surface_cache_cards(&self) -> Vec<ResidentCard> {
        self.lock().surface_cache.cards().to_vec()
    }

    /// The surface cache's radiance atlas, row-major, read back from the GPU; empty before it
    /// first ran.
    pub fn read_surface_cache(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError> {
        match &self.lock().surface_cache_gpu {
            Some(gpu) => gpu.read_radiance(device),
            None => Ok(Vec::new()),
        }
    }

    pub fn settings(&self) -> LightingSettings {
        self.lock().settings
    }

    pub fn set_settings(&self, settings: LightingSettings) {
        self.lock().settings = settings;
    }

    pub fn cluster_config(&self) -> ClusterConfig {
        self.lock().cluster
    }

    /// What lighting published to `forward.view_light` for `view` in its last build (LGT-14).
    pub fn forward_view_light(&self, view: ViewId) -> Option<ForwardViewLight> {
        self.lock().forward_views.get(&view).cloned()
    }

    pub fn set_cluster_config(&self, config: ClusterConfig) {
        self.lock().cluster = config;
    }

    pub fn set_debug(&self, debug: LightingDebug) {
        self.lock().debug = debug;
    }

    /// Lights every view with the whole resolve, never the lean one (LGT-61): the tests hold the
    /// two to the same picture.
    #[doc(hidden)]
    pub fn use_whole_resolve(&self, whole: bool) {
        self.lock().whole_resolve = whole;
    }

    /// Keeps a copy of each named graph texture of every view after lighting, for
    /// [`Self::read_capture`]. Names such as [`crate::LIT_HDR`] and [`LINEAR_DEPTH`].
    pub fn request_capture(&self, names: &[&str]) {
        let mut s = self.lock();
        for name in names {
            if !s.captures.iter().any(|n| n == name) {
                s.captures.push(name.to_string());
            }
        }
    }

    pub fn clear_captures(&self) {
        self.lock().captures.clear();
    }

    /// The captured copy of `name` from the last frame that rendered `view`.
    pub fn read_capture(
        &self,
        device: &Device,
        view: ViewId,
        name: &str,
    ) -> Result<TextureData, LightingError> {
        self.read_capture_layer(device, view, name, 0)
    }

    /// Layer `layer` of the captured copy of `name`: an array texture's, such as a cascade of
    /// [`crate::CASCADE_SHADOWS`] or a local map of [`crate::LOCAL_SHADOWS`] (depth, reverse-Z, 0 where
    /// nothing was drawn).
    pub fn read_capture_layer(
        &self,
        device: &Device,
        view: ViewId,
        name: &str,
        layer: u32,
    ) -> Result<TextureData, LightingError> {
        let texture = self
            .lock()
            .captured
            .get(&(view, name.to_string()))
            .map(|(t, _)| *t)
            .ok_or_else(|| LightingError::Capture(format!("{name} was not captured")))?;
        Ok(device.read_texture(texture, 0, layer)?)
    }

    /// The lighting volume of `view` (LGT-16) as of its last frame, decoded: captured when
    /// [`FORWARD_LIGHTING_VOLUME`] is in [`Self::request_capture`]'s names (which also keeps the
    /// volume pass from being culled). An error while the volume is off or was not captured.
    pub fn read_volume(&self, device: &Device, view: ViewId) -> Result<VolumeData, LightingError> {
        let (captured, grid) = {
            let s = self.lock();
            (
                s.captured
                    .get(&(view, FORWARD_LIGHTING_VOLUME.to_string()))
                    .copied(),
                s.volumes.get(&view).copied(),
            )
        };
        let (Some((texture, desc)), Some((grid, forward))) = (captured, grid) else {
            return Err(LightingError::Capture(format!(
                "{FORWARD_LIGHTING_VOLUME} was not captured for that view"
            )));
        };
        if (desc.width, desc.height, desc.layers as u32) != forward.texture_size() {
            return Err(LightingError::Capture(
                "the captured volume is from another grid".into(),
            ));
        }
        let layers = (0..grid.dims[2])
            .map(|layer| {
                let data = device.read_texture(texture, 0, layer)?;
                data.to_f32().ok_or_else(|| {
                    LightingError::Capture("the volume's texels did not decode".into())
                })
            })
            .collect::<Result<Vec<_>, LightingError>>()?;
        Ok(VolumeData::from_layers(grid, forward, &layers))
    }

    /// The lighting volume grid `view` was given in its last build; `None` while it is off.
    pub fn volume_grid(&self, view: ViewId) -> Option<(VolumeGrid, ForwardVolume)> {
        self.lock().volumes.get(&view).copied()
    }

    /// The froxel grid of `view` and each froxel's light slots, read back from the GPU.
    pub fn read_froxels(
        &self,
        device: &Device,
        view: ViewId,
    ) -> Result<(ClusterGrid, Vec<Vec<u32>>), LightingError> {
        let readback = self
            .lock()
            .froxels
            .get(&view)
            .copied()
            .ok_or_else(|| LightingError::Capture("no froxels for that view".into()))?;
        let count = readback.grid.len() as u64;
        let grid = device.read_buffer(readback.froxels, 0, count * 8)?;
        let indices = device.read_buffer(readback.indices, 0, readback.capacity * 4)?;
        let word = |bytes: &[u8], i: usize| {
            bytes
                .get(i * 4..i * 4 + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0)
        };
        let lists = (0..count as usize)
            .map(|f| {
                let (first, n) = (word(&grid, f * 2), word(&grid, f * 2 + 1));
                (first..first + n)
                    .map(|i| word(&indices, i as usize))
                    .collect()
            })
            .collect();
        Ok((readback.grid, lists))
    }

    /// Each froxel's mask of the reflection captures `view` listed in its last frame (LGT-26;
    /// bit `i` is capture `i` of [`Self::view_captures`]), read back from the GPU: all zero
    /// while the lists are off.
    pub fn read_capture_masks(
        &self,
        device: &Device,
        view: ViewId,
    ) -> Result<(ClusterGrid, Vec<u64>), LightingError> {
        let readback = self
            .lock()
            .froxels
            .get(&view)
            .copied()
            .ok_or_else(|| LightingError::Capture("no froxels for that view".into()))?;
        let count = readback.grid.len() as u64;
        let bytes = device.read_buffer(readback.indices, readback.capacity * 4, count * 8)?;
        let masks = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();
        Ok((readback.grid, masks))
    }

    /// The packed point and spot lights by slot, as of the last frame.
    pub fn packed_lights(&self) -> Vec<GpuLight> {
        self.lock().packed.clone()
    }

    /// The sky's two hemisphere radiances in nits that the resolve uses: a [`SkyLight`]
    /// component's (from the last extract), else [`Self::set_sky`]'s. `None` without either.
    pub fn sky_radiance(&self) -> Option<([f32; 3], [f32; 3])> {
        let s = self.lock();
        s.ecs_sky.or(s.sky)
    }

    /// The sun of the last frame, if any.
    pub fn sun(&self) -> Option<SunState> {
        self.lock().sun
    }

    pub fn stats(&self) -> LightingStats {
        self.lock().stats
    }

    /// GPU milliseconds per lighting pass of the last frame. Empty without timestamps, and on a
    /// page, where the wait for them is refused (RHI-35); benches and tools call it.
    pub fn pass_timings(&self, device: &Device) -> Vec<(String, f64)> {
        let timer = self.lock().timer.clone();
        timer.read(device)
    }

    /// Bake mode: probes only, no AO or screen-space effects (they depend on the view and break
    /// at cube-face seams), and the lit HDR and linear depth captured.
    pub(crate) fn begin_bake(&self) -> BakeRestore {
        let mut s = self.lock();
        let restore = BakeRestore {
            settings: s.settings,
            captures: s.captures.clone(),
        };
        s.baking = true;
        s.settings.gi_method = GiMethod::Baked;
        s.settings.ao = AoMethod::Off;
        s.settings.reflections = ReflectionMethod::Probes;
        s.settings.contact_shadows = false;
        for name in [crate::LIT_HDR, LINEAR_DEPTH] {
            if !s.captures.iter().any(|n| n == name) {
                s.captures.push(name.to_string());
            }
        }
        restore
    }

    pub(crate) fn end_bake(&self, restore: BakeRestore) {
        let mut s = self.lock();
        s.settings = restore.settings;
        s.captures = restore.captures;
        s.baking = false;
    }
}

#[derive(Clone, Copy)]
struct ShadowArray {
    texture: Texture,
    view: TextureView,
    res: u32,
    layers: u32,
}

/// A buffer that grows to fit.
#[derive(Clone, Copy)]
struct Grown {
    buffer: Buffer,
    size: u64,
}

fn grow(
    device: &Device,
    slot: &mut Option<Grown>,
    label: &str,
    size: u64,
    usage: BufferUsage,
) -> Result<(Buffer, bool), RenderError> {
    let size = size.max(16);
    if let Some(g) = slot {
        if g.size >= size {
            return Ok((g.buffer, false));
        }
        device.destroy_buffer(g.buffer);
    }
    let size = size.next_power_of_two();
    let buffer = device.create_buffer(&BufferDesc::new(label, size, usage))?;
    *slot = Some(Grown { buffer, size });
    Ok((buffer, true))
}

struct ViewState {
    last_frame: u64,
    uniform: Buffer,
    sun: Buffer,
    /// The view's `forward.view_light` (LGT-14).
    forward: Buffer,
    /// The view's `forward.volume` and the volume pass's cell counts (LGT-16).
    volume: Buffer,
    /// The view's capture block, `forward.captures` (LGT-17).
    captures: Buffer,
    volume_dims: Buffer,
    pass_params: Buffer,
    counter: Buffer,
    froxels: Option<Grown>,
    indices: Option<Grown>,
    shadow_views: Option<Grown>,
    visible: Option<Grown>,
    /// Impostor casters' draw entries, every map's runs (LGT-19).
    impostor_entries: Option<Grown>,
    /// What other features' casters read (WPART-31).
    feature_casters: Option<Grown>,
    layers: Option<Grown>,
    slot_map: Option<Grown>,
    cascades: Option<ShadowArray>,
    local: Option<ShadowArray>,
    /// The cascades' and the local maps' kept still casters (LGT-60).
    keep_cascades: KeptMaps,
    keep_local: KeptMaps,
    /// What the kept cascades were fitted to.
    fits: Vec<KeptCascade>,
    /// The lightmap pass's receivers (LGT-21).
    lightmap_receivers: Option<(Buffer, u64)>,
    /// The resolve's lightmap mask channels (LGT-21).
    lightmap_channels: Option<Grown>,
}

impl ViewState {
    fn new(device: &Device, frame: u64) -> Result<Self, RenderError> {
        let uniform = |label: &str, size: u64| {
            device.create_buffer(&BufferDesc::new(
                label,
                size,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
        };
        Ok(Self {
            last_frame: frame,
            uniform: uniform("lighting.uniform", UNIFORM_SIZE)?,
            sun: uniform("lighting.sun", 32)?,
            forward: uniform("lighting.forward_view_light", ForwardViewLight::BYTES)?,
            volume: uniform("lighting.forward_volume", ForwardVolume::BYTES)?,
            captures: uniform("lighting.captures", CaptureBlock::BYTES)?,
            volume_dims: uniform("lighting.volume_dims", 16)?,
            // SSGI's slot at 0, SSR's at 256.
            pass_params: uniform("lighting.pass_params", 512)?,
            counter: device.create_buffer(&BufferDesc::new(
                "lighting.froxel_counter",
                16,
                BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
            ))?,
            froxels: None,
            indices: None,
            shadow_views: None,
            visible: None,
            impostor_entries: None,
            feature_casters: None,
            layers: None,
            slot_map: None,
            cascades: None,
            local: None,
            keep_cascades: KeptMaps::default(),
            keep_local: KeptMaps::default(),
            fits: Vec::new(),
            lightmap_receivers: None,
            lightmap_channels: None,
        })
    }

    fn destroy(self, device: &Device) {
        for b in [
            self.uniform,
            self.sun,
            self.forward,
            self.volume,
            self.captures,
            self.volume_dims,
            self.pass_params,
            self.counter,
        ] {
            device.destroy_buffer(b);
        }
        for g in [
            self.froxels,
            self.indices,
            self.shadow_views,
            self.visible,
            self.impostor_entries,
            self.feature_casters,
            self.layers,
            self.slot_map,
            self.lightmap_channels,
        ]
        .into_iter()
        .flatten()
        {
            device.destroy_buffer(g.buffer);
        }
        if let Some((b, _)) = self.lightmap_receivers {
            device.destroy_buffer(b);
        }
        for a in [
            self.cascades,
            self.local,
            self.keep_cascades.array,
            self.keep_local.array,
        ]
        .into_iter()
        .flatten()
        {
            device.destroy_texture_view(a.view);
            device.destroy_texture(a.texture);
        }
    }
}

/// A shadow array's kept layers: one per map, holding its still casters alone (LGT-60).
#[derive(Default)]
struct KeptMaps {
    array: Option<ShadowArray>,
    /// The array the maps themselves are in, as of the last frame.
    live: Option<Texture>,
    maps: Vec<KeptMap>,
    /// The last frame planned passes, and whether they ran: a frame that failed before it was
    /// recorded drew none of what `maps` say it did.
    planned: bool,
    recorded: Arc<AtomicBool>,
}

impl KeptMaps {
    /// Readies the kept array for `count` maps of `live`. What was kept is forgotten when either
    /// array is new or the last frame's passes never ran.
    fn ready(
        &mut self,
        device: &Device,
        label: &str,
        live: &ShadowArray,
        count: usize,
    ) -> Result<ShadowArray, RenderError> {
        let before = self.array.map(|a| a.texture);
        let array = shadow_array(device, &mut self.array, label, live.res, live.layers)?;
        let ran = self.recorded.swap(false, Ordering::Relaxed) || !self.planned;
        if before != Some(array.texture) || self.live != Some(live.texture) || !ran {
            self.maps.clear();
        }
        self.live = Some(live.texture);
        self.planned = false;
        self.maps.resize(count, KeptMap::default());
        Ok(array)
    }

    /// Frees the kept array, when the setting is off.
    fn drop_array(&mut self, device: &Device) {
        // Only when there is one: this runs every frame the setting is off.
        if let Some(a) = self.array.take() {
            device.destroy_texture_view(a.view);
            device.destroy_texture(a.texture);
            *self = Self::default();
        }
    }
}

/// One shadow array's frame: its maps and, with `r.shadow.keep_still`, their kept layers.
struct ShadowFrame {
    array: ShadowArray,
    /// What is drawn into the maps; no layers when nothing is.
    job: ShadowJob,
    keep: Option<KeptFrame>,
}

struct KeptFrame {
    array: ShadowArray,
    /// Still casters drawn into the kept layers; no layers when none changed.
    job: ShadowJob,
    /// Layers copied from the kept array to the maps.
    copies: Vec<u32>,
    /// Neither array held anything before this frame.
    fresh: bool,
    recorded: Arc<AtomicBool>,
}

fn shadow_array(
    device: &Device,
    slot: &mut Option<ShadowArray>,
    label: &str,
    res: u32,
    layers: u32,
) -> Result<ShadowArray, RenderError> {
    if let Some(a) = slot {
        if a.res == res && a.layers >= layers {
            return Ok(*a);
        }
        device.destroy_texture_view(a.view);
        device.destroy_texture(a.texture);
    }
    let texture = device.create_texture(
        &TextureDesc::d2(
            label,
            res,
            res,
            Format::Depth32Float,
            // Copied out by captures (LGT-19's tests and tools).
            // COPY_DST takes the kept still casters (LGT-60).
            TextureUsage::DEPTH_STENCIL
                | TextureUsage::SAMPLED
                | TextureUsage::COPY_SRC
                | TextureUsage::COPY_DST,
        )
        .with_layers(layers.max(1) as u16),
    )?;
    let view = device.create_texture_view(
        texture,
        &TextureViewDesc {
            dimension: Some(ViewDimension::D2Array),
            ..TextureViewDesc::default()
        },
    )?;
    let array = ShadowArray {
        texture,
        view,
        res,
        layers: layers.max(1),
    };
    *slot = Some(array);
    Ok(array)
}

#[derive(Clone, Copy)]
struct Gpu {
    view_layout: BindGroupLayout,
    prepare: PipelineHandle,
    prepare_layout: BindGroupLayout,
    cluster: PipelineHandle,
    cluster_layout: BindGroupLayout,
    /// The lighting volume pass (LGT-16): the lighting data, then the shadow maps and its target.
    volume: PipelineHandle,
    volume_data_layout: BindGroupLayout,
    volume_maps_layout: BindGroupLayout,
    gtao: PipelineHandle,
    tex2_layout: BindGroupLayout,
    uniform_layout: BindGroupLayout,
    ssgi: PipelineHandle,
    tex4_layout: BindGroupLayout,
    ssgi_layout: BindGroupLayout,
    /// SSGI's group and the froxel light-index buffer, whose tail holds the capture masks
    /// (LGT-26).
    ssr_layout: BindGroupLayout,
    ssr: PipelineHandle,
    /// The whole resolve, and the lean one ([`lean`]).
    resolve: [PipelineHandle; 2],
    resolve_tex_layout: BindGroupLayout,
    ltc: [Texture; 2],
    ltc_sampler: Sampler,
    data_layout: BindGroupLayout,
    shadow_layout: BindGroupLayout,
    scene: ScenePipelines,
    sampler: Sampler,
    dummy_shadow: ShadowArray,
    dummy_color: Texture,
    /// What the resolve binds for a shading-model resource no feature put in the graph.
    model_fallback: Texture,
    /// One texel of 1, bound in place of a sun occlusion map.
    occlusion_fallback: Texture,
    /// A black cube, bound in place of a sky cubemap.
    cube_fallback: Texture,
    /// Two black cubes, bound in place of the capture array (LGT-17).
    capture_fallback: Texture,
    /// The lightmap pass (LGT-21).
    lightmap: LightmapGpu,
}

/// One drawn instance range in a shadow layer.
#[derive(Clone, Copy)]
struct ShadowDraw {
    /// 0 for solid casters; `k + 1` for the casters of masked draw `k`.
    group: usize,
    skinned: bool,
    /// Solid casters cross-fading with their impostor (LGT-19), drawn with
    /// `ScenePipelines::shadow_fade`.
    fading: bool,
    index_count: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

/// One layer of a shadow array to draw.
struct ShadowLayer {
    layer: u32,
    /// Its view uniform slot, which is the map's index.
    slot: u32,
    /// Draw over what the layer holds (its kept still casters, LGT-60) rather than clear it.
    over: bool,
    draws: Vec<ShadowDraw>,
    runs: ImpostorRuns,
}

/// What a shadow pass records.
struct ShadowJob {
    texture: Texture,
    layers: Vec<ShadowLayer>,
    /// Geometry's impostor pipeline and the buffer of the runs' draw entries (LGT-19).
    impostors: Option<(ImpostorCasterKit, Buffer)>,
    /// Other features' casters and the buffer they read (WPART-31).
    casters: Option<(Vec<Arc<dyn MapCasterDraws>>, Buffer)>,
    views: Buffer,
    visible: Buffer,
    pipelines: ScenePipelines,
    /// Alpha-tested casters, by material (MAT-01).
    masked: Vec<MaskedShadowDraw>,
    scene_group: BindGroup,
    vertices: [Buffer; 2],
    indices: Buffer,
    timer: GpuTimer,
}

impl ShadowJob {
    /// Every graph buffer other features' casters read as vertices, once each.
    fn feature_reads(&self) -> Vec<&'static str> {
        let mut reads: Vec<&'static str> = self
            .casters
            .iter()
            .flat_map(|(casters, _)| casters.iter().flat_map(|c| c.reads()))
            .collect();
        reads.sort_unstable();
        reads.dedup();
        reads
    }

    fn record(&self, ctx: &mut euc_renderer::PassContext<'_>) {
        let stamps = self.timer.pass(ctx.pass_name());
        let last = self.layers.len().saturating_sub(1);
        for (
            i,
            ShadowLayer {
                layer,
                slot,
                over,
                draws,
                runs,
            },
        ) in self.layers.iter().enumerate()
        {
            let timestamps = stamps.map(|s| PassTimestamps {
                begin: if i == 0 { s.begin } else { None },
                end: if i == last { s.end } else { None },
            });
            let target = ViewRef::Mip {
                texture: self.texture,
                mip: 0,
                layer: *layer,
            };
            ctx.encoder.begin_render_pass(&RenderPassDesc {
                label: ctx.pass_name().into(),
                color: Vec::new(),
                depth: Some(if *over {
                    DepthAttachment::load(target)
                } else {
                    DepthAttachment::clear(target, 0.0)
                }),
                timestamps,
            });
            let view_entry = BindingResource::Buffer {
                buffer: self.views,
                offset: *slot as u64 * VIEW_SLOT,
                size: Some(ViewUniforms::SIZE),
            };
            let view_layout = self.pipelines.view_layout;
            // Solid, then cross-fading (LGT-19), then each masked material's casters.
            let order = [
                (0, false, false),
                (0, true, false),
                (0, false, true),
                (0, true, true),
            ]
            .into_iter()
            .chain((1..=self.masked.len()).flat_map(|g| [(g, false, false), (g, true, false)]));
            for (group, skinned, fading) in order {
                let bin = skinned as usize;
                let mut bound = false;
                for d in draws
                    .iter()
                    .filter(|d| d.group == group && d.skinned == skinned && d.fading == fading)
                {
                    if !bound {
                        let masked = group.checked_sub(1).map(|k| &self.masked[k]);
                        let solid = if fading {
                            self.pipelines.shadow_fade[bin]
                        } else {
                            self.pipelines.shadow[bin]
                        };
                        ctx.encoder
                            .set_pipeline(masked.map_or(solid, |m| m.pipelines[bin]));
                        if let Some(m) = masked {
                            ctx.encoder.set_bind_group(3, m.bind_group);
                        }
                        ctx.bind_sequential(
                            0,
                            "lighting.shadow_view",
                            view_layout,
                            [view_entry.clone()],
                        );
                        ctx.encoder.set_bind_group(1, self.scene_group);
                        ctx.bind_sequential(
                            2,
                            "lighting.shadow_visible",
                            self.pipelines.draw_layout,
                            [BindingResource::buffer(self.visible)],
                        );
                        ctx.encoder.set_vertex_buffer(0, self.vertices[bin], 0);
                        ctx.encoder
                            .set_index_buffer(self.indices, 0, IndexFormat::U32);
                        bound = true;
                    }
                    ctx.encoder.draw_indexed(
                        d.index_count,
                        d.instances,
                        d.first_index,
                        d.base_vertex,
                        d.first_instance,
                    );
                }
            }
            // Casters past their impostor distance, and the impostor half of those in the band:
            // six vertices a caster from geometry's depth-only impostor pipeline (LGT-19).
            if let Some((kit, entries)) = self.impostors.as_ref().filter(|_| !runs.is_empty()) {
                ctx.encoder.set_pipeline(kit.pipeline());
                ctx.bind_sequential(0, "lighting.shadow_view", view_layout, [view_entry.clone()]);
                ctx.encoder.set_bind_group(1, self.scene_group);
                for (impostor, first, count) in runs {
                    if kit.bind(ctx, 2, *impostor, *entries) {
                        ctx.encoder.draw(6 * count, 1, 6 * first, 0);
                    }
                }
            }
            // Other features' casters: impostor placement groups, HLOD proxies (WPART-31).
            if let Some((casters, data)) = &self.casters {
                for c in casters {
                    c.record(&mut MapCasterPass {
                        ctx: &mut *ctx,
                        map: *slot as usize,
                        view_layout,
                        view: view_entry.clone(),
                        scene: self.scene_group,
                        data: *data,
                    });
                }
            }
            ctx.encoder.end_render_pass();
        }
    }
}

/// Lighting and GI as a render feature. See the module docs for its passes.
pub struct LightingFeature {
    shared: LightingHandle,
    gpu: Option<Gpu>,
    lights: LightList,
    light_buffer: Option<Grown>,
    probe_buffer: Option<Grown>,
    directional: Vec<LightDesc>,
    shadow_candidates: Vec<(u32, LightDesc)>,
    casters: Vec<Caster>,
    /// Geometry's impostors, whose switch the shadow maps follow (LGT-19).
    impostors: Option<Impostors>,
    /// Other features' casters in the shadow maps (WPART-31).
    map_casters: Vec<Arc<dyn MapCasters>>,
    views: HashMap<ViewId, ViewState>,
    denoiser: TemporalAtrous,
    timer: GpuTimer,
    /// This frame's lightmaps, receivers and baked casters (LGT-21).
    lightmap_frame: LightmapFrame,
    /// The shading-model table the resolve was last asked to build for: its generation, and
    /// the graph names of the resources of the table the resolve was built with, in binding
    /// order.
    models: (u64, Vec<String>),
    /// A resolve for a newer table, with its shadow layout and resource names, drawn once it is
    /// `Ready`; until then the last one draws (the #908 review's G2).
    replacing: Option<(u64, [PipelineHandle; 2], BindGroupLayout, Vec<String>)>,
    /// The reflection captures' cube array and what each slot holds (LGT-17).
    capture_array: Option<CaptureArray>,
    residency: CaptureResidency,
    /// A storage view of each mip of the cube array while run-time captures write it (LGT-24).
    pool_views: Vec<TextureView>,
    /// The run-time capture faces this frame renders, by the capture view rendering each.
    capture_faces: Vec<(ViewId, ScheduledFace)>,
    /// Run-time captures' pipelines and staging cube, made when the first renders.
    capture_update: Option<CaptureUpdate>,
    /// The light each relightable capture's slot holds (LGT-31): its generation, its slot and
    /// the light.
    /// The terms generation it was relit with (LGT-27) is last.
    relit: BTreeMap<CaptureId, (u64, u32, CaptureLight, u64)>,
    /// The last frame a capture was relit in: one a frame, as the terms texture holds one.
    relit_frame: Option<u64>,
    /// Keyed probes' resident keys and blend pass (LGT-36).
    probe_keys: ProbeKeys,
    /// Streamed cells' pages (LGT-37).
    probe_pages: ProbePages,
    /// What the pages hold this frame; `None` while the buffer holds the flat volume.
    paged: Option<PagedFrame>,
    /// This frame's point and spot lights, for the surface cache (LGT-09).
    surface_cache_lights: Vec<LightDesc>,
    /// The frame the surface cache last planned, so it runs once a frame.
    surface_cache_frame: Option<u64>,
    /// The view and frame the GI caches were planned from: the screen probes run there.
    gi_view: Option<(ViewId, u64)>,
}

/// The generation of `id` among `placed`, if it is there.
fn placed_generation(placed: &BTreeMap<CaptureId, PlacedCapture>, id: CaptureId) -> Option<u64> {
    placed.get(&id).map(|c| c.generation)
}

/// The resident reflection captures: a cube array of `slots` cubes, `face` texels across with
/// `mips` mips (LGT-17), in `format`: `Bc6hRgbUfloat` for BC6H captures on a GPU with BC,
/// else `Rgba16Float` (LGT-25); run-time captures keep it BC6H (LGT-32).
#[derive(Clone, Copy, Debug)]
struct CaptureArray {
    texture: Texture,
    face: u32,
    mips: u32,
    slots: u32,
    format: Format,
    /// Run-time captures are written into it (LGT-24): storage use for halves, blocks copied in
    /// for BC6H (LGT-32).
    storage: bool,
}

impl Default for LightingFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl LightingFeature {
    pub const NAME: &'static str = "lighting.clustered";

    /// Shadow maps switch casters to their impostors as geometry's instance cull does (LGT-19):
    /// in a view with a perspective projection, an instance at or past its impostor distance
    /// from the view's camera ([`euc_geometry::InstanceCullData::imposter_distance`]) whose
    /// geometry has an impostor in `impostors` casts its impostor, and inside the cross-fade
    /// band (`geo.imposter_fade_m`) both. The switch is the one the [`euc_geometry::CullingFeature`]
    /// with this table and its instance culling lays out, and the impostors are drawn with the
    /// [`euc_geometry::ImpostorFeature`]'s pipeline while it draws impostor shadows; without
    /// those, or with `geo.imposters` off, every caster is its mesh.
    ///
    /// The table's placement groups cast into the maps too ([`Impostors::group_casters`],
    /// WPART-31), as they cast in the renderer's shadow views.
    pub fn with_impostors(mut self, impostors: Impostors) -> Self {
        self.map_casters.push(impostors.group_casters());
        self.impostors = Some(impostors);
        self
    }

    /// Casters another feature draws into every shadow map (WPART-31): once a view and frame
    /// `casters` culls its own against the maps and records them in each map's depth pass,
    /// after the GPU scene's casters and their impostors. World partition's HLOD proxy meshes
    /// cast this way (`euc_world_render::HlodFeature::casters`).
    pub fn with_casters(mut self, casters: Arc<dyn MapCasters>) -> Self {
        self.map_casters.push(casters);
        self
    }

    pub fn new() -> Self {
        Self {
            shared: LightingHandle::default(),
            gpu: None,
            lights: LightList::new(),
            light_buffer: None,
            probe_buffer: None,
            directional: Vec::new(),
            shadow_candidates: Vec::new(),
            casters: Vec::new(),
            impostors: None,
            map_casters: Vec::new(),
            views: HashMap::new(),
            denoiser: TemporalAtrous::new(),
            timer: GpuTimer::default(),
            lightmap_frame: LightmapFrame::default(),
            models: (0, Vec::new()),
            replacing: None,
            capture_array: None,
            residency: CaptureResidency::default(),
            pool_views: Vec::new(),
            capture_faces: Vec::new(),
            capture_update: None,
            relit: BTreeMap::new(),
            relit_frame: None,
            probe_keys: ProbeKeys::default(),
            probe_pages: ProbePages::default(),
            paged: None,
            surface_cache_lights: Vec::new(),
            surface_cache_frame: None,
            gi_view: None,
        }
    }

    /// Group 3 of the resolve for `models`, and the resolve on it: the shadow maps, the LTC
    /// table, then each model resource (CHAR-02).
    /// The capture pool for `placed` (LGT-17): their face size and mips; BC6H blocks where the
    /// GPU samples BC and the baked captures are BC6H (LGT-25), run-time captures encoded into
    /// it on the GPU while `r.gi.capture_bc6h` is on (LGT-32), even with no baked capture;
    /// else `Rgba16Float`, with storage use while a run-time capture is placed and read
    /// (LGT-24). Made, or made again (every slot emptied), when that changes; `None` with
    /// nothing placed.
    fn capture_array(
        &mut self,
        device: &Device,
        settings: &LightingSettings,
        placed: &BTreeMap<CaptureId, PlacedCapture>,
    ) -> Result<Option<CaptureArray>, RenderError> {
        let Some(first) = placed.values().next() else {
            return Ok(None);
        };
        let (face, mips) = (first.desc.face_size, first.desc.mips());
        // Written on the GPU: run-time captures render into it (LGT-24), relightable baked
        // captures are relit into it (LGT-31).
        let relit = settings.relit_captures
            && placed
                .values()
                .any(|c| c.baked.as_ref().is_some_and(|b| b.terms().is_some()));
        let storage =
            relit || (settings.runtime_captures && placed.values().any(|c| c.baked.is_none()));
        let baked = placed.values().find_map(|c| c.baked.as_ref());
        // BC6H blocks go up as they are where the GPU samples BC; elsewhere, decoded (LGT-25).
        // Run-time captures are encoded into a BC6H pool on the GPU (LGT-32).
        let bc6h = |b: &Arc<ReflectionCapture>| b.encoding() == CaptureEncoding::Bc6h;
        let blocks = device.caps().texture_compression_bc
            && if storage {
                settings.capture_bc6h && baked.is_none_or(bc6h)
            } else {
                baked.is_some_and(bc6h)
            };
        let format = if blocks {
            Format::Bc6hRgbUfloat
        } else {
            Format::Rgba16Float
        };
        let slots = settings.capture_slots.clamp(2, 256);
        if let Some(a) = self.capture_array
            && a.face == face
            && a.mips == mips
            && a.slots == slots
            && a.format == format
            && a.storage == storage
        {
            return Ok(Some(a));
        }
        if let Some(a) = self.capture_array.take() {
            for v in self.pool_views.drain(..) {
                device.destroy_texture_view(v);
            }
            device.destroy_texture(a.texture);
        }
        let mut usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
        if format == Format::Rgba16Float || storage {
            usage |= TextureUsage::COPY_SRC;
        }
        if storage && !blocks {
            usage |= TextureUsage::STORAGE;
        }
        let mut desc = TextureDesc::d2("lighting.reflection_captures", face, face, format, usage)
            .with_mips(mips as u16);
        desc.dimension = TextureDimension::Cube;
        desc.array_layers = (6 * slots) as u16;
        let array = CaptureArray {
            texture: device.create_texture(&desc)?,
            face,
            mips,
            slots,
            format,
            storage,
        };
        if storage && !blocks {
            self.pool_views = mip_views(device, array.texture, mips)?;
        }
        self.capture_array = Some(array);
        self.residency = CaptureResidency::new(slots);
        Ok(Some(array))
    }

    /// Relights at most one capture this frame (LGT-31): the first of `view`'s captures, in its
    /// blend order, that has light terms and whose slot holds a light the frame's light has
    /// moved from by `r.gi.capture_relight_deg` or 1/32 of a colour ([`CaptureLight::moved_from`]).
    fn relight_captures(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        view: ViewId,
        settings: &LightingSettings,
        frame: u64,
    ) -> Result<(), RenderError> {
        if !settings.relit_captures || self.relit_frame == Some(frame) {
            return Ok(());
        }
        let Some(array) = self.capture_array.filter(|a| a.storage) else {
            return Ok(());
        };
        let (light, candidates) = {
            let s = self.shared.lock();
            let ids = s.view_captures.get(&view).cloned().unwrap_or_default();
            let candidates: Vec<(CaptureId, u64, u64, Arc<ReflectionCapture>)> = ids
                .into_iter()
                .filter_map(|id| {
                    let c = s.reflection_captures.get(&id)?;
                    let baked = c.baked.clone().filter(|b| b.terms().is_some())?;
                    Some((id, c.generation, c.terms_generation, baked))
                })
                .collect();
            (self.capture_light(&s), candidates)
        };
        for (id, generation, terms_generation, baked) in candidates {
            let Some(slot) = self.residency.slot_of(id, generation) else {
                continue;
            };
            let Some(&(g, s, held, tg)) = self.relit.get(&id) else {
                continue;
            };
            // Terms swapped in place (LGT-27) relight the slot under the same light.
            if g != generation
                || s != slot
                || (tg == terms_generation
                    && !light.moved_from(&held, settings.capture_relight_deg))
            {
                continue;
            }
            let Some(terms) = baked.terms() else {
                continue;
            };
            let write = if array.format == Format::Bc6hRgbUfloat {
                SlotWrite::Bc6h {
                    two_region: settings.capture_bc6h_two_region,
                }
            } else {
                SlotWrite::Halves(self.pool_views.clone())
            };
            let blocks =
                device.caps().texture_compression_bc && baked.encoding() == CaptureEncoding::Bc6h;
            if self.capture_update.is_none() {
                self.capture_update =
                    Some(CaptureUpdate::new(device, shaders, self.timer.clone())?);
            }
            let update = self.capture_update.as_mut().expect("made above");
            update.add_relight_pass(
                device,
                shaders,
                graph,
                &baked,
                &terms.weights(&light),
                SlotTarget {
                    texture: array.texture,
                    write,
                    slot,
                },
                blocks,
            )?;
            self.relit
                .insert(id, (generation, slot, light, terms_generation));
            self.relit_frame = Some(frame);
            break;
        }
        Ok(())
    }

    /// Shares the pool and its slots with the handle.
    fn publish_pool(&self) {
        self.shared.lock().capture_pool = self.capture_array.map(|a| (a, self.residency.clone()));
    }

    /// This frame's reflection captures for `view` (LGT-17): picks those in its frustum that
    /// cover most of it (LGT-26), makes them resident (uploading the baked ones that are not)
    /// and returns the view's block and the capture array, or `None` while captures are off,
    /// being baked over, or none is placed. A run-time capture (LGT-24) is read once all six
    /// faces are in the slot it still holds, from the frame after they first went in.
    fn view_captures(
        &mut self,
        device: &Device,
        render_view: &View,
        origin: WorldPos,
        settings: &LightingSettings,
        frame: u64,
    ) -> Result<Option<(CaptureBlock, Texture)>, RenderError> {
        let (view, eye) = (render_view.id, render_view.position);
        // The view's frustum, relative to its eye.
        let planes = render_view.view_proj(eye).frustum_planes();
        let (placed, runtime) = {
            let mut s = self.shared.lock();
            if !settings.reflection_captures || s.baking || s.reflection_captures.is_empty() {
                s.view_captures.remove(&view);
                return Ok(None);
            }
            (s.reflection_captures.clone(), s.runtime.clone())
        };
        let Some(array) = self.capture_array(device, settings, &placed)? else {
            return Ok(None);
        };
        self.residency
            .retain(|id, g| placed.get(&id).is_some_and(|c| c.generation == g));
        let mut lost = Vec::new();
        let readable: BTreeMap<CaptureId, PlacedCapture> = placed
            .into_iter()
            .filter(|(id, c)| {
                if c.baked.is_some() {
                    return true;
                }
                match runtime.rendered(*id, c.generation) {
                    Some((slot, since))
                        if self.residency.slot_of(*id, c.generation) == Some(slot) =>
                    {
                        settings.runtime_captures && array.storage && since < frame
                    }
                    Some(_) => {
                        lost.push(*id);
                        false
                    }
                    None => false,
                }
            })
            .collect();
        if !lost.is_empty() {
            let mut s = self.shared.lock();
            for id in lost {
                s.runtime.forget_slot(id);
            }
        }
        let picked = select_view_captures(
            &readable,
            eye,
            Some(&planes),
            settings.captures_per_view as usize,
        );
        if picked.is_empty() {
            self.shared.lock().view_captures.insert(view, Vec::new());
            return Ok(None);
        }
        let (face, mips) = (array.face, array.mips);
        let blocks = array.format == Format::Bc6hRgbUfloat;
        self.relit
            .retain(|id, r| placed_generation(&readable, *id) == Some(r.0));
        let mut block = CaptureBlock {
            roughness_correction: settings.capture_roughness_correction,
            ..CaptureBlock::default()
        };
        let mut ids = Vec::with_capacity(picked.len());
        for id in picked {
            let c = &readable[&id];
            if c.desc.face_size != face {
                continue;
            }
            let Some((slot, upload)) = self.residency.request(id, c.generation, frame) else {
                continue;
            };
            // A relightable capture's slot holds a relit capture while relighting was on; off,
            // it goes back to the bake's own mips (LGT-31).
            let terms = c.baked.as_ref().and_then(|b| b.terms());
            let unrelit = terms.is_some_and(|t| {
                !settings.relit_captures
                    && self
                        .relit
                        .get(&id)
                        .is_some_and(|r| r.1 == slot && r.2 != t.bake_light)
            });
            if upload || unrelit {
                // A run-time capture is only readable while it holds its slot.
                let Some(baked) = &c.baked else {
                    continue;
                };
                if let Some(t) = terms {
                    self.relit
                        .insert(id, (c.generation, slot, t.bake_light, c.terms_generation));
                }
                for mip in 0..mips {
                    let size = (face >> mip).max(1);
                    let region = TextureRegion {
                        mip,
                        origin: [0, 0, 6 * slot],
                        extent: [size, size, 6],
                        ..TextureRegion::full(size, size)
                    };
                    match baked.bc6h(mip).filter(|_| blocks) {
                        Some(bytes) => device.write_texture(array.texture, &region, bytes, None)?,
                        None => device.write_texture(
                            array.texture,
                            &region,
                            &baked.rgba16f(mip),
                            None,
                        )?,
                    }
                }
            }
            block.captures.push(c.desc.gpu(origin, slot));
            ids.push(id);
        }
        self.shared.lock().view_captures.insert(view, ids);
        self.publish_pool();
        Ok(Some((block, array.texture)))
    }

    /// The light run-time captures are rendered under and relit captures are relit to: the
    /// first directional light (as of the last prepare) and the sky's two hemispheres.
    fn capture_light(&self, s: &Shared) -> CaptureLight {
        let sun = self.directional.first();
        let sky = s.ecs_sky.or(s.sky);
        CaptureLight {
            sun_direction: sun.map(|d| d.direction),
            sun: sun.map_or([0.0; 3], |d| d.color.map(|c| c * d.intensity)),
            sky: sky.map_or([0.0; 3], |k| k.0),
            sky_lower: sky.map_or([0.0; 3], |k| k.1),
        }
    }

    /// Adds the pass that writes run-time capture face `f` from `view` (LGT-24), and after its
    /// last face prefilters it into the slot it takes in the pool.
    fn add_capture_face(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        view: &View,
        f: &ScheduledFace,
        frame: u64,
    ) -> Result<(), RenderError> {
        if self.capture_update.is_none() {
            self.capture_update = Some(CaptureUpdate::new(device, shaders, self.timer.clone())?);
        }
        let mut target = None;
        if f.last {
            let (settings, placed) = {
                let s = self.shared.lock();
                (s.settings, s.reflection_captures.clone())
            };
            if placed
                .get(&f.id)
                .is_some_and(|c| c.generation == f.generation)
                && let Some(array) = self.capture_array(device, &settings, &placed)?
                && array.storage
                && array.face == f.desc.face_size
            {
                self.residency
                    .retain(|id, g| placed.get(&id).is_some_and(|c| c.generation == g));
                if let Some((slot, _)) = self.residency.request(f.id, f.generation, frame) {
                    let write = if array.format == Format::Bc6hRgbUfloat {
                        SlotWrite::Bc6h {
                            two_region: settings.capture_bc6h_two_region,
                        }
                    } else {
                        SlotWrite::Halves(self.pool_views.clone())
                    };
                    target = Some(SlotTarget {
                        texture: array.texture,
                        write,
                        slot,
                    });
                }
            }
        }
        let update = self.capture_update.as_mut().expect("made above");
        update.add_pass(device, shaders, graph, view, f, target.clone())?;
        if let Some(t) = target {
            self.shared
                .lock()
                .runtime
                .finished(f.id, f.generation, t.slot, frame, f.light);
            self.publish_pool();
        }
        Ok(())
    }

    fn resolve_pipeline(
        device: &Device,
        shaders: &ShaderLibrary,
        layouts: [BindGroupLayout; 3],
        models: &ShadingModelTable,
    ) -> Result<([PipelineHandle; 2], BindGroupLayout), RenderError> {
        let f = ShaderStages::FRAGMENT;
        let depth_array = BindingType::SampledTexture {
            sample: SampleKind::Depth,
            dimension: ViewDimension::D2Array,
            multisampled: false,
        };
        let model_array = BindingType::SampledTexture {
            sample: SampleKind::Float { filterable: false },
            dimension: ViewDimension::D2Array,
            multisampled: false,
        };
        let mut entries = vec![
            (f, depth_array),
            (f, depth_array),
            (f, BindingType::Sampler(SamplerKind::Comparison)),
            (f, BindingType::TEXTURE_2D),
            (f, BindingType::TEXTURE_2D),
            (f, BindingType::Sampler(SamplerKind::Filtering)),
            (f, BindingType::TEXTURE_2D_UNFILTERED),
            (f, TEXTURE_CUBE),
        ];
        entries.extend(models.resources().map(|_| (f, model_array)));
        let shadow_layout = layout(device, "lighting.shadow_maps", &entries)?;
        let model_part = shading_models_wgsl(models);
        let [view, resolve_tex_layout, data_layout] = layouts;
        let build = |label: &str, parts: &[&str]| {
            fullscreen_pipeline_targets(
                device,
                shaders,
                label,
                parts,
                "fs_resolve",
                vec![view, resolve_tex_layout, data_layout, shadow_layout],
                &[Format::Rgba16Float, Format::Rgba16Float],
            )
        };
        let parts = [
            AMBIENT_WGSL,
            CAPTURE_WGSL,
            SPECULAR_AMBIENT_WGSL,
            LTC_WGSL,
            GBUFFER_MODEL_WGSL,
            &model_part,
            SHADOW_LOOKUP_WGSL,
            LIT_STORE_WGSL,
            RESOLVE_WGSL,
        ];
        let lean_parts = parts.map(lean);
        let resolve = [
            build("lighting.resolve", &parts)?,
            build(
                "lighting.resolve_lean",
                &lean_parts.each_ref().map(String::as_str),
            )?,
        ];
        Ok((resolve, shadow_layout))
    }

    /// The handle to keep for setting lights, sky, probes and settings.
    pub fn handle(&self) -> LightingHandle {
        self.shared.clone()
    }
}

struct Uniform(Vec<u8>);

impl Uniform {
    fn f(&mut self, v: [f32; 4]) {
        self.0.extend(f32_bytes(&v));
    }

    fn u(&mut self, v: [u32; 4]) {
        for x in v {
            self.0.extend(x.to_le_bytes());
        }
    }

    fn mat(&mut self, m: &Mat4) {
        for c in m.to_cols_array() {
            self.f(c);
        }
    }
}

fn rgb(c: [f32; 3]) -> [f32; 4] {
    [c[0], c[1], c[2], 0.0]
}

impl RenderFeature for LightingFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees what a gone view holds (REND-46): its buffers and shadow maps, denoiser
    /// parameters, stage captures and lighting volume grid. The renderer's one grace
    /// ([`euc_renderer::VIEW_KEEP_FRAMES`]) governs all of them (REND-50).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(state) = self.views.remove(&view) {
            state.destroy(device);
        }
        self.denoiser.forget_view(device, view);
        let mut s = self.shared.lock();
        s.captured.retain(|(id, _), (texture, _)| {
            let keep = *id != view;
            if !keep {
                device.destroy_texture(*texture);
            }
            keep
        });
        s.froxels.remove(&view);
        s.forward_views.remove(&view);
        s.volumes.remove(&view);
        s.view_captures.remove(&view);
    }

    /// Frees every view's state, then the feature-wide resources: the light and probe
    /// buffers, the capture array and its views, the probe pages, the denoiser's parameters,
    /// the fallbacks, look-up tables and samplers, and the shared GI caches and captures
    /// (REND-55).
    fn destroy(&mut self, device: &Device) {
        let views: Vec<ViewId> = self.views.keys().copied().collect();
        for view in views {
            self.forget_view(device, view);
        }
        self.denoiser.destroy(device);
        for grown in [self.light_buffer.take(), self.probe_buffer.take()]
            .into_iter()
            .flatten()
        {
            device.destroy_buffer(grown.buffer);
        }
        for view in self.pool_views.drain(..) {
            device.destroy_texture_view(view);
        }
        if let Some(array) = self.capture_array.take() {
            device.destroy_texture(array.texture);
        }
        self.probe_pages.destroy(device);
        if let Some(gpu) = self.gpu.take() {
            for texture in gpu.ltc.into_iter().chain([
                gpu.dummy_color,
                gpu.model_fallback,
                gpu.occlusion_fallback,
                gpu.cube_fallback,
                gpu.capture_fallback,
                gpu.lightmap.no_target,
            ]) {
                device.destroy_texture(texture);
            }
            device.destroy_texture_view(gpu.dummy_shadow.view);
            device.destroy_texture(gpu.dummy_shadow.texture);
            for sampler in [gpu.ltc_sampler, gpu.sampler, gpu.lightmap.sampler] {
                device.destroy_sampler(sampler);
            }
        }
        let mut s = self.shared.lock();
        for (_, (texture, _)) in s.captured.drain() {
            device.destroy_texture(texture);
        }
        if let Some((array, _)) = s.capture_pool.take() {
            device.destroy_texture(array.texture);
        }
        if let Some(gpu) = s.surface_cache_gpu.take() {
            gpu.destroy(device);
        }
        if let Some(gpu) = s.radiance_cache_gpu.take() {
            gpu.destroy(device);
        }
        if let Some(gpu) = s.screen_probes_gpu.take() {
            gpu.destroy(device);
        }
    }

    fn rebuilding(&self) -> bool {
        self.replacing.is_some()
    }

    /// Its resolve writes the lit HDR in place of the deferred path's stand-in.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Lighting,
            SCENE_HDR,
            UseKind::Write,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let f = ShaderStages::FRAGMENT;
        let c = ShaderStages::COMPUTE;
        let tex = BindingType::TEXTURE_2D_UNFILTERED;
        let read = BindingType::STORAGE_READ;
        let rw = BindingType::STORAGE_RW;
        let uniform = BindingType::UniformBuffer;
        let view = ctx.view_layout;
        let prepare_layout = layout(device, "lighting.prepare", &[(f, BindingType::DEPTH_2D)])?;
        let cluster_layout = layout(
            device,
            "lighting.clusters",
            // The view's capture block last (LGT-26).
            &[
                (c, uniform),
                (c, read),
                (c, rw),
                (c, rw),
                (c, rw),
                (c, uniform),
            ],
        )?;
        let tex2_layout = layout(device, "lighting.tex2", &[(f, tex); 2])?;
        let tex4_layout = layout(device, "lighting.tex4", &[(f, tex); 4])?;
        // The resolve's G-buffer and screen-space inputs, then the lightmap pass's target (LGT-21).
        let resolve_tex_layout = layout(
            device,
            "lighting.resolve_textures",
            &[
                (f, tex),
                (f, tex),
                (f, tex),
                (f, tex),
                (f, tex),
                (f, tex),
                (f, tex),
                (f, BindingType::TEXTURE_2D_UINT),
            ],
        )?;
        let uniform_layout = layout(device, "lighting.uniform", &[(f, uniform)])?;
        let ssgi_layout = layout(
            device,
            "lighting.ssgi",
            &[
                (f, uniform),
                (f, read),
                (f, uniform),
                (f, TEXTURE_CUBE),
                (f, BindingType::Sampler(SamplerKind::Filtering)),
                // The view's capture block and the capture array (LGT-17).
                (f, uniform),
                (f, TEXTURE_CUBE_ARRAY),
            ],
        )?;
        let ssr_layout = layout(
            device,
            "lighting.ssr",
            &[
                (f, uniform),
                (f, read),
                (f, uniform),
                (f, TEXTURE_CUBE),
                (f, BindingType::Sampler(SamplerKind::Filtering)),
                (f, uniform),
                (f, TEXTURE_CUBE_ARRAY),
                // The froxel light indices and, after them, the capture masks (LGT-26).
                (f, read),
            ],
        )?;
        // The lightmaps' mask channels (LGT-21), then the view's capture block and the
        // capture array (LGT-17).
        let data_layout = layout(
            device,
            "lighting.data",
            &[
                (f, uniform),
                (f, read),
                (f, read),
                (f, read),
                (f, read),
                (f, read),
                (f, read),
                (f, read),
                (f, uniform),
                (f, TEXTURE_CUBE_ARRAY),
            ],
        )?;
        let cluster_source = format!("{VIEW_WGSL}{COMMON_WGSL}{CAPTURE_WGSL}{CLUSTER_WGSL}");
        let cluster = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "lighting.clusters".into(),
                shader: ctx.shaders.stage(&cluster_source, "build_clusters"),
                layouts: vec![view, cluster_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let volume_data_layout = layout(
            device,
            "lighting.volume_data",
            &[
                (c, uniform),
                (c, read),
                (c, read),
                (c, read),
                (c, read),
                (c, read),
                (c, read),
                (c, uniform),
            ],
        )?;
        let depth_array = BindingType::SampledTexture {
            sample: SampleKind::Depth,
            dimension: ViewDimension::D2Array,
            multisampled: false,
        };
        let volume_maps_layout = layout(
            device,
            "lighting.volume_maps",
            &[
                (c, depth_array),
                (c, depth_array),
                (c, BindingType::Sampler(SamplerKind::Comparison)),
                (c, tex),
                (
                    c,
                    BindingType::StorageTexture {
                        format: Format::Rgba16Float,
                        access: StorageAccess::WriteOnly,
                        dimension: ViewDimension::D2Array,
                    },
                ),
            ],
        )?;
        let volume_source =
            format!("{VIEW_WGSL}{COMMON_WGSL}{AMBIENT_WGSL}{SHADOW_LOOKUP_WGSL}{VOLUME_WGSL}");
        let volume = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: VOLUME_PASS.into(),
                shader: ctx.shaders.stage(&volume_source, "build_volume"),
                layouts: vec![view, volume_data_layout, volume_maps_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let hdr = Format::Rgba16Float;
        let prepare = fullscreen_pipeline(
            device,
            ctx.shaders,
            "lighting.prepare",
            &[PREPARE_WGSL],
            "fs_prepare",
            vec![view, prepare_layout],
            Format::R32Float,
        )?;
        let gtao = fullscreen_pipeline(
            device,
            ctx.shaders,
            "lighting.gtao",
            &[GTAO_WGSL],
            "fs_gtao",
            vec![view, tex2_layout, uniform_layout],
            hdr,
        )?;
        let ssgi = fullscreen_pipeline(
            device,
            ctx.shaders,
            "lighting.ssgi",
            &[AMBIENT_WGSL, NO_LAMP_CHANNELS_WGSL, SSGI_WGSL],
            "fs_ssgi",
            vec![view, tex4_layout, ssgi_layout],
            hdr,
        )?;
        let ssr = fullscreen_pipeline(
            device,
            ctx.shaders,
            "lighting.ssr",
            &[
                AMBIENT_WGSL,
                NO_LAMP_CHANNELS_WGSL,
                CAPTURE_WGSL,
                SPECULAR_AMBIENT_WGSL,
                SSR_WGSL,
            ],
            "fs_ssr",
            vec![view, tex4_layout, ssr_layout],
            hdr,
        )?;
        // The shadow maps, the LTC table for area lights, then the shading models' resources.
        // A table whose models do not build leaves the standard resolve.
        let models = ctx.scene.shading_models();
        let layouts = [view, resolve_tex_layout, data_layout];
        let (resolve, shadow_layout) =
            match Self::resolve_pipeline(device, ctx.shaders, layouts, models) {
                Ok(built) => {
                    self.models = (
                        models.generation(),
                        models.resources().map(|r| r.graph_name.clone()).collect(),
                    );
                    self.shared.lock().model_error = None;
                    built
                }
                Err(err) => {
                    self.models = (models.generation(), Vec::new());
                    self.shared.lock().model_error = Some(err.to_string());
                    Self::resolve_pipeline(
                        device,
                        ctx.shaders,
                        layouts,
                        &ShadingModelTable::default(),
                    )?
                }
            };
        // The LTC table as two textures: M⁻¹ (a, b, c, d) and the Fresnel weights.
        let size = LTC_SIZE as u32;
        let ltc_texture = |label: &str, texel: fn(&[f32; 6]) -> [f32; 4]| {
            let texture = device.create_texture(&TextureDesc::d2(
                label,
                size,
                size,
                hdr,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            let texels: Vec<u8> = LTC_TABLE
                .iter()
                .flat_map(|c| texel(c).map(|v| euc_rhi::f32_to_f16(v).to_le_bytes()))
                .flatten()
                .collect();
            device.write_texture(texture, &TextureRegion::full(size, size), &texels, None)?;
            Ok::<Texture, RenderError>(texture)
        };
        let ltc_1 = ltc_texture("lighting.ltc_1", |c| [c[0], c[1], c[2], c[3]])?;
        let ltc_2 = ltc_texture("lighting.ltc_2", |c| [c[4], c[5], 0.0, 0.0])?;
        let ltc_sampler = device.create_sampler(&SamplerDesc::linear("lighting.ltc"))?;
        let scene = ScenePipelines::new(device, ctx.shaders, view, ctx.scene.layout())?;
        let sampler = device.create_sampler(&SamplerDesc {
            label: "lighting.shadow".into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address: Default::default(),
            anisotropy: 1,
            compare: Some(CompareFunction::GreaterEqual),
        })?;
        let mut dummy = None;
        let dummy_shadow = shadow_array(device, &mut dummy, "lighting.no_shadow", 1, 1)?;
        let dummy_color = device.create_texture(&TextureDesc::d2(
            "lighting.no_signal",
            1,
            1,
            hdr,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        // Two layers, so its whole-texture view is an array like a model resource's.
        let model_fallback = device.create_texture(
            &TextureDesc::d2(
                "lighting.no_model_resource",
                1,
                1,
                hdr,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_layers(2),
        )?;
        let occlusion_fallback = device.create_texture(&TextureDesc::d2(
            "lighting.no_sun_occlusion",
            1,
            1,
            Format::R32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(
            occlusion_fallback,
            &TextureRegion::full(1, 1),
            &1.0f32.to_le_bytes(),
            None,
        )?;
        let mut cube = TextureDesc::d2(
            "lighting.no_sky_cubemap",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED,
        );
        cube.dimension = TextureDimension::Cube;
        cube.array_layers = 6;
        let cube_fallback = device.create_texture(&cube)?;
        // Twelve layers: the default view of a cube texture with more than six is a cube array.
        let mut cubes = cube.clone();
        cubes.label = "lighting.no_captures".into();
        cubes.array_layers = 12;
        cubes.usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
        let capture_fallback = device.create_texture(&cubes)?;
        device.write_texture(
            capture_fallback,
            &TextureRegion {
                extent: [1, 1, 12],
                ..TextureRegion::full(1, 1)
            },
            &[0u8; 96],
            None,
        )?;
        let lightmap = LightmapGpu::new(device, ctx.shaders, view, ctx.scene.layout())?;
        self.denoiser.register(ctx)?;
        self.timer = GpuTimer::new(device);
        self.shared.lock().timer = self.timer.clone();
        self.gpu = Some(Gpu {
            view_layout: view,
            prepare,
            prepare_layout,
            cluster,
            cluster_layout,
            volume,
            volume_data_layout,
            volume_maps_layout,
            gtao,
            tex2_layout,
            uniform_layout,
            ssgi,
            tex4_layout,
            ssgi_layout,
            ssr_layout,
            ssr,
            resolve,
            resolve_tex_layout,
            ltc: [ltc_1, ltc_2],
            ltc_sampler,
            data_layout,
            shadow_layout,
            scene,
            sampler,
            dummy_shadow,
            dummy_color,
            model_fallback,
            occlusion_fallback,
            cube_fallback,
            capture_fallback,
            lightmap,
        });
        Ok(())
    }

    // `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
    #[allow(deprecated)]
    fn extract(&mut self, world: &World, out: &mut RenderWorld) {
        let mut ecs = Vec::new();
        for e in world.entities_with::<PointLight>() {
            let (Some(light), Some(t)) = (world.get::<PointLight>(e), drawn_transform(world, e))
            else {
                continue;
            };
            let common = world.get::<LightCommon>(e).copied().unwrap_or_default();
            ecs.push((
                e.to_bits(),
                LightDesc::from_point(light, &common, t.position),
            ));
        }
        for e in world.entities_with::<SpotLight>() {
            let (Some(light), Some(t)) = (world.get::<SpotLight>(e), drawn_transform(world, e))
            else {
                continue;
            };
            let common = world.get::<LightCommon>(e).copied().unwrap_or_default();
            ecs.push((
                e.to_bits(),
                LightDesc::from_spot(light, &common, t.position, t.rotation),
            ));
        }
        for e in world.entities_with::<AreaLight>() {
            let (Some(light), Some(t)) = (world.get::<AreaLight>(e), drawn_transform(world, e))
            else {
                continue;
            };
            let common = world.get::<LightCommon>(e).copied().unwrap_or_default();
            ecs.push((
                e.to_bits(),
                LightDesc::from_area(light, &common, t.position, t.rotation),
            ));
        }
        for e in world.entities_with::<DirectionalLight>() {
            let Some(light) = world.get::<DirectionalLight>(e) else {
                continue;
            };
            let rotation = drawn_transform(world, e)
                .map(|t| t.rotation)
                .unwrap_or(Quat::IDENTITY);
            let common = world.get::<LightCommon>(e).copied().unwrap_or_default();
            ecs.push((
                e.to_bits(),
                LightDesc::from_directional(light, &common, rotation),
            ));
        }
        let sky = world
            .entities_with::<SkyLight>()
            .into_iter()
            .find_map(|e| world.get::<SkyLight>(e).map(|s| s.radiance()));
        let emissive = world
            .entities_with::<EmissiveMeshLight>()
            .into_iter()
            .filter_map(|e| world.get::<EmissiveMeshLight>(e).map(|l| (e.to_bits(), *l)))
            .collect();
        let receivers = world
            .entities_with::<LightmapReceiver>()
            .into_iter()
            .filter_map(|e| world.get::<LightmapReceiver>(e).map(|r| (e.to_bits(), *r)))
            .collect();
        out.insert(LightingExtract {
            lights: ecs,
            sky,
            emissive,
            receivers,
        });
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if self.gpu.is_none() {
            return Ok(());
        }
        self.timer.begin_frame();
        self.refresh_models(ctx.device, ctx.shaders, ctx.scene.shading_models());
        let device = ctx.device;
        let origin = ctx.scene.origin();
        // The materials whose card captures the surface cache wants (LGT-43); the material
        // feature compiles and publishes them.
        let wanted = {
            let s = self.shared.lock();
            if s.settings.surface_cache {
                s.surface_cache.gpu_materials()
            } else {
                Default::default()
            }
        };
        if *ctx.scene.card_capture_requests() != wanted {
            ctx.scene.request_card_captures(wanted);
        }
        let (lights, probes, emitter_parts) = {
            let mut s = self.shared.lock();
            // The ECS lights and sky from this frame's extract; none without one.
            let extracted = ctx.render_world.get::<LightingExtract>();
            s.ecs = extracted.map(|x| x.lights.clone()).unwrap_or_default();
            s.ecs_sky = extracted.and_then(|x| x.sky);
            s.ecs_emissive = extracted.map(|x| x.emissive.clone()).unwrap_or_default();
            s.lightmaps.ecs = extracted.map(|x| x.receivers.clone()).unwrap_or_default();
            let mut all: Vec<(LightKey, LightDesc)> = s
                .user
                .iter()
                .map(|(k, d)| (LightKey::User(*k), *d))
                .collect();
            all.extend(s.ecs.iter().map(|(k, d)| (LightKey::Entity(*k), *d)));
            // Emissive-mesh parts, posed by their instances this frame.
            let before = all.len();
            if s.settings.emissive_meshes {
                let meshes = s
                    .user_emissive
                    .iter()
                    .map(|(k, l)| (*k, *l, true))
                    .chain(s.ecs_emissive.iter().map(|(k, l)| (*k, *l, false)));
                for (key, light, user) in meshes {
                    let Some(emitter) = s.emitters.get(&light.emitter) else {
                        continue;
                    };
                    for (k, desc) in emitter_lights(ctx.scene, emitter, &light, origin)
                        .into_iter()
                        .enumerate()
                    {
                        let k = k as u32;
                        let key = if user {
                            LightKey::UserPart(key, k)
                        } else {
                            LightKey::EntityPart(key, k)
                        };
                        all.push((key, desc));
                    }
                }
            }
            let emitter_parts = (all.len() - before) as u32;
            for (_, light) in &mut all {
                light.place = self.probe_pages.light_place(light.place, &s.probe_cells);
            }
            // Streamed cells' pages replace the flat volume while any has a key loaded
            // (LGT-37); the flat volume is written again the frame they go.
            let paged = s.has_probe_cells();
            let probes = if paged {
                None
            } else if s.probes_dirty || self.paged.is_some() {
                s.probes_dirty = false;
                Some(s.probes.clone())
            } else {
                None
            };
            if !paged {
                self.paged = None;
            }
            (all, probes, emitter_parts)
        };
        // The surface cache's lights (LGT-09): point and spot lights, by key order.
        self.surface_cache_lights = lights
            .iter()
            .filter(|(_, d)| matches!(d.kind, LightKind::Point | LightKind::Spot { .. }))
            .map(|(_, d)| *d)
            .collect();
        self.lights.begin_frame();
        self.directional.clear();
        self.shadow_candidates.clear();
        let mut area_lights = 0;
        for (key, desc) in lights {
            if desc.is_directional() {
                self.directional.push(desc);
                continue;
            }
            area_lights += desc.is_area() as u32;
            if let Some(packed) = GpuLight::pack(&desc, origin) {
                let slot = self.lights.set(key, packed);
                // Triangles and emitter parts never cast shadows.
                let shadowed = !matches!(desc.kind, LightKind::Triangle { .. });
                if desc.casts_shadows && shadowed {
                    self.shadow_candidates.push((slot, desc));
                }
            }
        }
        self.lights.end_frame();
        // Shadowed lights first, then the brightest.
        self.directional.sort_by(|a, b| {
            b.casts_shadows
                .cmp(&a.casts_shadows)
                .then(b.intensity.total_cmp(&a.intensity))
        });
        self.directional.truncate(MAX_DIRECTIONAL);

        let needed = self.lights.len().max(1) as u64 * LIGHT_STRIDE;
        let (buffer, fresh) = grow(
            device,
            &mut self.light_buffer,
            "lighting.lights",
            needed,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        if fresh {
            self.lights.mark_all_dirty();
        }
        for (offset, bytes) in self.lights.take_dirty() {
            device.write_buffer(buffer, offset, &bytes)?;
        }

        let probes_reuploaded = probes.is_some();
        if let Some(volume) = probes {
            let mut bytes = Vec::new();
            if let Some(volume) = &volume {
                for c in volume.gpu_coefficients() {
                    bytes.extend(f32_bytes(&c));
                }
            }
            if bytes.is_empty() {
                bytes = vec![0; 144];
            }
            let (buffer, _) = grow(
                device,
                &mut self.probe_buffer,
                "lighting.probes",
                bytes.len() as u64,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(buffer, 0, &bytes)?;
        }
        if self.probe_buffer.is_none() {
            let (buffer, _) = grow(
                device,
                &mut self.probe_buffer,
                "lighting.probes",
                144,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(buffer, 0, &[0; 144])?;
        }

        self.casters = collect_casters(ctx.scene);
        // Lightmaps (LGT-21): uploaded whenever they are added, drawn while a method is baked.
        let lightmap_skipped = {
            let mut s = self.shared.lock();
            s.lightmaps.upload(device)?;
            let settings = s.settings;
            // Baked time keys (LGT-36): the probes and every keyed atlas follow one sun.
            let to_sun = s
                .key_sun
                .or_else(|| self.directional.first().map(|d| d.direction * -1.0))
                .filter(|d| *d != Vec3::ZERO);
            let atlas_uploads = s.lightmaps.update_keys(
                device,
                to_sun,
                settings.time_key_blend,
                settings.time_key_hysteresis_deg,
            )?;
            let probe_uploads = self.probe_keys.uploads;
            let paging = s.has_probe_cells();
            self.probe_keys.update(
                device,
                s.keyed_probes.as_ref().filter(|_| !paging),
                to_sun,
                &settings,
                probes_reuploaded,
            )?;
            let (lightmap_keys, atlas_resident) = s.lightmaps.key_state();
            let stats = &mut s.time_keys;
            stats.key_uploads += atlas_uploads + (self.probe_keys.uploads - probe_uploads);
            stats.lightmap_keys = lightmap_keys;
            stats.resident_keys = atlas_resident.max(self.probe_keys.resident());
            stats.probe_keys = self.probe_keys.pair();
            stats.to_sun = to_sun;
            let baked_shadows = settings.shadow_method == ShadowMethod::Baked;
            self.lightmap_frame = if baked_shadows || settings.gi_method == GiMethod::Baked {
                let sun = self.directional.first().is_some_and(|d| d.casts_shadows);
                LightmapFrame::new(&s.lightmaps, ctx.scene, &self.lights, sun, baked_shadows)
            } else {
                LightmapFrame::default()
            };
            // Streamed cells' pages (LGT-37), after the lightmap frame, which says which
            // lights' maps leave baked casters out.
            let casting: BTreeSet<u32> = self.shadow_candidates.iter().map(|c| c.0).collect();
            if paging {
                let lights_list = &self.lights;
                let frame = &self.lightmap_frame;
                let casting = &casting;
                let codes = |cell: &ProbeCell, v: &ProbeVolume| -> [u32; 4] {
                    if v.shadow_channels() == 0 || v.shadow.len() != v.len() {
                        return [0; 4];
                    }
                    let slots: Vec<Option<u32>> = cell
                        .desc
                        .points
                        .iter()
                        .map(|k| lights_list.slot(*k))
                        .collect();
                    frame.probe_lights(v.shadow_sun, &slots, casting)
                };
                let slot = &mut self.probe_buffer;
                let mut buffer = |device: &Device, size: u64| {
                    grow(
                        device,
                        slot,
                        "lighting.probes",
                        size,
                        BufferUsage::STORAGE | BufferUsage::COPY_DST,
                    )
                };
                self.paged = self.probe_pages.update(
                    device,
                    &s.probe_cells,
                    to_sun,
                    &settings,
                    &codes,
                    &mut buffer,
                )?;
            } else if !self.probe_pages.is_empty() {
                self.probe_pages.clear(device);
            }
            s.probe_pages = self.probe_pages.stats;
            let cells = s.probe_cells.keys();
            let cells = cells.filter(|p| matches!(p, ProbePlace::Cell(_))).count() as u32;
            s.probe_pages.cells = cells;
            s.probe_pages.rooms = s.probe_cells.len() as u32 - cells;
            self.lightmap_frame.skipped
        };
        // A gone view's state is freed in `forget_view`, after the renderer's one grace
        // (REND-50).
        self.denoiser.begin_frame();
        let mut s = self.shared.lock();
        s.sun = self.directional.first().map(SunState::from_light);
        // Translucent surfaces are lit by the same sun and sky as the opaque scene (REND-07).
        let (sky_up, sky_down) = s.ecs_sky.or(s.sky).unwrap_or(([0.0; 3], [0.0; 3]));
        ctx.scene.set_forward_light(ForwardLight {
            directional: self
                .directional
                .iter()
                .map(|d| ForwardDirectional {
                    direction: d.direction,
                    color: d.color.map(|c| c * d.intensity),
                })
                .collect(),
            sky_up,
            sky_down,
        });
        s.packed = self.lights.slots().to_vec();
        s.stats = LightingStats {
            local_lights: self.lights.count(),
            directional_lights: self.directional.len() as u32,
            area_lights,
            emitter_parts,
            lightmap_skipped,
            ..LightingStats::default()
        };
        Ok(())
    }

    /// The faces of run-time reflection captures this frame renders (LGT-24), as capture views
    /// from each capture's position: the capture in flight, else the stale capture the frame's
    /// main and editor views would read that covers most of them, at most
    /// `r.gi.capture_faces_per_frame` faces.
    fn extra_views(&mut self, views: &[View], _frame: u64, out: &mut Vec<View>) {
        self.capture_faces.clear();
        if self.gpu.is_none() {
            return;
        }
        let mut s = self.shared.lock();
        let settings = s.settings;
        if s.baking
            || !settings.reflection_captures
            || !settings.runtime_captures
            || s.runtime.is_empty()
        {
            return;
        }
        // The run-time captures the frame's cameras would read, each at its largest coverage.
        let mut wanted: BTreeMap<CaptureId, f32> = BTreeMap::new();
        for v in views
            .iter()
            .filter(|v| matches!(v.kind, ViewKind::Main | ViewKind::Editor))
        {
            let picked = select_view_captures(
                &s.reflection_captures,
                v.position,
                None,
                settings.captures_per_view as usize,
            );
            for id in picked.into_iter().filter(|id| s.runtime.contains(*id)) {
                let coverage =
                    capture_coverage(&s.reflection_captures[&id].desc.bounds, v.position);
                let e = wanted.entry(id).or_insert(0.0);
                *e = e.max(coverage);
            }
        }
        let wanted: Vec<(CaptureId, f32)> = wanted.into_iter().collect();
        let light = self.capture_light(&s);
        let plan = s.runtime.plan(
            &wanted,
            light,
            settings.capture_faces_per_frame,
            settings.capture_relight_deg,
        );
        drop(s);
        for f in plan {
            let id = ViewId(RUNTIME_CAPTURE_VIEW.0 + f.face);
            let size = f.desc.face_size;
            let mut view =
                View::perspective(id, f.desc.position, std::f32::consts::FRAC_PI_2, size, size)
                    .with_kind(ViewKind::Capture);
            view.rotation = cube_face_rotation(f.face as usize);
            out.push(view);
            self.capture_faces.push((id, f));
        }
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow || graph.texture(GBUFFER_DEPTH).is_none() {
            return;
        }
        if let Err(e) = self.build_view(view, graph, ctx) {
            // A failed allocation leaves the renderer's own lighting in place for this view.
            let _ = e;
        }
    }

    fn settings(&self) -> &'static [&'static str] {
        KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.shared.lock().settings.apply(key, value)
    }

    fn set_quality(&mut self, tier: QualityTier) {
        self.shared.lock().settings = LightingSettings::for_tier(tier);
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let (s, sdf_views, gi_bytes) = {
            let shared = self.shared.lock();
            (shared.stats, shared.sdf_views, shared.gi_memory.total())
        };
        vec![
            ("lights.local", s.local_lights as u64),
            ("lights.directional", s.directional_lights as u64),
            ("shadows.local_lights", s.shadowed_local_lights as u64),
            ("shadows.cascades", s.cascades as u64),
            ("shadows.local_layers", s.local_shadow_layers as u64),
            ("shadows.draws", s.shadow_draws as u64),
            ("shadows.meshes", s.shadow_meshes as u64),
            ("shadows.impostors", s.shadow_impostors as u64),
            ("shadows.fading", s.shadow_fading as u64),
            ("shadows.feature_casters", s.shadow_feature_casters as u64),
            ("shadows.maps_kept", s.shadow_maps_kept as u64),
            ("shadows.maps_redrawn", s.shadow_maps_redrawn as u64),
            ("shadows.maps_idle", s.shadow_maps_idle as u64),
            ("froxels", s.froxels as u64),
            ("lights.area", s.area_lights as u64),
            ("lights.emitter_parts", s.emitter_parts as u64),
            // SDF GI (LGT-41): views whose resolve read it, and its GPU memory.
            ("gi.sdf_views", u64::from(sdf_views)),
            ("gi.memory_bytes", gi_bytes),
        ]
    }
}

impl LightingFeature {
    /// Plans the surface cache and adds its two passes in the first main view built a frame,
    /// while it is on and holds instances; imports its radiance atlas and scene into every
    /// view's scope then. Off, or empty, it adds nothing.
    fn surface_cache_passes(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        scene: &euc_renderer::GpuScene,
        graph: &mut RenderGraph,
        view: &View,
        frame: u64,
    ) -> Result<(), RenderError> {
        let mut s = self.shared.lock();
        if !s.settings.surface_cache || s.surface_cache.is_empty() {
            // Off, the atlas goes back; it is made again when the cache next runs.
            if !s.settings.surface_cache {
                if let Some(old) = s.surface_cache_gpu.take() {
                    old.destroy(device);
                }
                if let Some(old) = s.radiance_cache_gpu.take() {
                    old.destroy(device);
                }
                if let Some(old) = s.screen_probes_gpu.take() {
                    old.destroy(device);
                }
                s.gi_memory = GiMemory::default();
            }
            return Ok(());
        }
        let lighting_err = |e: LightingError| RenderError::BadTexture(e.to_string());
        // Planned from the frame's first main (or editor) view: run-time capture views build
        // before it, and their positions are not where the player is.
        if self.surface_cache_frame != Some(frame) && view.kind != ViewKind::Capture {
            self.surface_cache_frame = Some(frame);
            self.gi_view = Some((view.id, frame));
            let settings = SurfaceCacheSettings::from_lighting(&s.settings);
            s.surface_cache.set_settings(settings);
            let stale = s
                .surface_cache_gpu
                .as_ref()
                .is_some_and(|g| g.size() != s.surface_cache.atlas_size());
            if stale && let Some(old) = s.surface_cache_gpu.take() {
                old.destroy(device);
            }
            let plan = s.surface_cache.plan(view.position);
            let lighting = CacheLighting {
                sun: s.sun,
                sky: s.ecs_sky.or(s.sky).unwrap_or_default(),
                lights: self.surface_cache_lights.clone(),
            };
            // The radiance cache (LGT-39) follows the same camera and the same changes.
            let rc_settings = RadianceCacheSettings::from_lighting(&s.settings);
            s.radiance_cache.set_settings(rc_settings);
            let rc_plan = s.radiance_cache.plan(&plan);
            let shared = &mut *s;
            if shared
                .radiance_cache_gpu
                .as_ref()
                .is_some_and(|g| !g.fits(&shared.radiance_cache))
                && let Some(old) = shared.radiance_cache_gpu.take()
            {
                old.destroy(device);
            }
            if shared.radiance_cache_gpu.is_none() {
                shared.radiance_cache_gpu = Some(
                    RadianceCacheGpu::new(device, shaders, &shared.radiance_cache)
                        .map_err(lighting_err)?,
                );
            }
            if shared.surface_cache_gpu.is_none() {
                shared.surface_cache_gpu = Some(
                    SurfaceCacheGpu::new(device, shaders, &shared.surface_cache)
                        .map_err(lighting_err)?,
                );
            }
            let gpu = shared.surface_cache_gpu.as_mut().expect("made above");
            let rc_gpu = shared.radiance_cache_gpu.as_mut().expect("made above");
            rc_gpu.begin_frame(device, &rc_plan).map_err(lighting_err)?;
            let sources = CaptureSources {
                draws: scene.card_capture_draws(),
                meshes: scene.meshes(),
                limit: shared.settings.surface_cache_captures,
            };
            let (capture, dispatch) = gpu
                .prepare(
                    device,
                    &shared.surface_cache,
                    &plan,
                    &lighting,
                    Some(rc_gpu.binding(&rc_plan)),
                    Some(&sources),
                )
                .map_err(lighting_err)?;
            // Cards captured through their materials (LGT-43), before they are lit.
            if let Some(capture) = capture {
                let timer = self.timer.clone();
                graph.add_pass(
                    SURFACE_CACHE_CAPTURE_PASS,
                    InsertionPoint::PreDepth,
                    PassKind::Compute { async_ok: false },
                    move |pass| {
                        pass.side_effect();
                        Box::new(move |ctx| {
                            capture.record(ctx, timer.pass(SURFACE_CACHE_CAPTURE_PASS));
                        })
                    },
                );
            }
            let rc_dispatch = rc_gpu
                .prepare(device, gpu, &rc_plan)
                .map_err(lighting_err)?;
            if let Some(dispatch) = dispatch {
                for (name, combine) in [
                    (SURFACE_CACHE_LIGHT_PASS, false),
                    (SURFACE_CACHE_COMBINE_PASS, true),
                ] {
                    let dispatch = dispatch.clone();
                    let timer = self.timer.clone();
                    graph.add_pass(
                        name,
                        InsertionPoint::PreDepth,
                        PassKind::Compute { async_ok: false },
                        move |pass| {
                            pass.side_effect();
                            Box::new(move |ctx| {
                                let stamps = timer.pass(name);
                                if combine {
                                    dispatch.record_combine(ctx, stamps);
                                } else {
                                    dispatch.record_light(ctx, stamps);
                                }
                            })
                        },
                    );
                }
            }
            shared.measure_gi(device);
            if let Some(rc) = rc_dispatch {
                let timer = self.timer.clone();
                graph.add_pass(
                    RADIANCE_CACHE_UPDATE_PASS,
                    InsertionPoint::PreDepth,
                    PassKind::Compute { async_ok: false },
                    move |pass| {
                        pass.side_effect();
                        Box::new(move |ctx| {
                            rc.record(ctx.encoder, timer.pass(RADIANCE_CACHE_UPDATE_PASS));
                        })
                    },
                );
            }
        }
        if let Some(gpu) = &s.radiance_cache_gpu {
            graph.import_buffer(
                RADIANCE_CACHE_PROBES,
                gpu.probes_buffer(),
                AccessScope::SHADER_READ,
            );
        }
        if let Some(gpu) = &s.surface_cache_gpu {
            if let Some((voxels, lists)) = gpu.clipmap_buffers() {
                graph.import_buffer(GI_SDF_CLIPMAP, voxels, AccessScope::SHADER_READ);
                graph.import_buffer(GI_SDF_CLIPMAP_LISTS, lists, AccessScope::SHADER_READ);
            }
            graph.import_texture(
                SURFACE_CACHE_RADIANCE,
                gpu.radiance_texture(),
                TextureState::Undefined,
            );
            if let (Some(scene), Some(sdf)) = (gpu.scene_buffer(), gpu.sdf_buffer()) {
                graph.import_buffer(SURFACE_CACHE_SCENE, scene, AccessScope::SHADER_READ);
                graph.import_buffer(SURFACE_CACHE_SDF, sdf, AccessScope::SHADER_READ);
            }
        }
        Ok(())
    }

    /// Adds the screen probes' five passes after `lighting.prepare` in the view the GI caches
    /// were planned from this frame (and the debug pass while `debug` shows one), and imports
    /// their output as [`SCREEN_PROBE_DIFFUSE`]. Any other view, an orthographic one, or a
    /// frame the caches did not run adds nothing. Returns whether the passes were added. The
    /// probes' history resets when they did not run the frame before, and at record time when
    /// the graph dropped the view's history (`hdr_history` invalid: a camera cut, LGT-41).
    #[allow(clippy::too_many_arguments)]
    fn screen_probe_passes(
        gi_view: Option<(ViewId, u64)>,
        shared: &LightingHandle,
        timer: &GpuTimer,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        view: &View,
        frame: u64,
        hdr_history: Option<GraphTexture>,
        debug: ScreenProbeDebug,
    ) -> Result<bool, RenderError> {
        if gi_view != Some((view.id, frame)) {
            return Ok(false);
        }
        let Some(screen_view) = ScreenView::new(view, frame) else {
            return Ok(false);
        };
        let lighting_err = |e: LightingError| RenderError::BadTexture(e.to_string());
        let mut s = shared.lock();
        if !s.settings.surface_cache {
            return Ok(false);
        }
        let settings = ScreenProbeSettings::from_lighting(&s.settings);
        let shared = &mut *s;
        let (Some(surface), Some(radiance)) = (
            shared.surface_cache_gpu.as_ref(),
            shared.radiance_cache_gpu.as_ref(),
        ) else {
            return Ok(false);
        };
        let (w, h) = (screen_view.width, screen_view.height);
        if shared
            .screen_probes_gpu
            .as_ref()
            .is_some_and(|g| !g.fits(settings, w, h))
            && let Some(old) = shared.screen_probes_gpu.take()
        {
            old.destroy(device);
        }
        let made = shared.screen_probes_gpu.is_none();
        if made {
            shared.screen_probes_gpu =
                Some(ScreenProbesGpu::new(device, shaders, settings, w, h).map_err(lighting_err)?);
        }
        let gpu = shared.screen_probes_gpu.as_mut().expect("made above");
        // A frame that does not follow the last one the probes ran starts over.
        if shared.screen_probe_frame.is_some_and(|f| f + 1 != frame) {
            gpu.reset_history();
        }
        let Some(dispatch) = gpu
            .prepare(
                device,
                &screen_view,
                hdr_history.is_some(),
                surface,
                radiance,
                debug,
            )
            .map_err(lighting_err)?
        else {
            return Ok(false);
        };
        shared.screen_probe_frame = Some(frame);
        let diffuse = graph.import_texture(
            SCREEN_PROBE_DIFFUSE,
            gpu.diffuse_texture(),
            TextureState::Undefined,
        );
        if made {
            shared.measure_gi(device);
        }
        drop(s);
        let dispatch = Arc::new(dispatch);
        let debug_pass = dispatch.has_debug().then_some(SCREEN_PROBE_DEBUG_PASS);
        for (stage, name) in SCREEN_PROBE_PASSES
            .into_iter()
            .chain(debug_pass)
            .enumerate()
        {
            let dispatch = dispatch.clone();
            let timer = timer.clone();
            graph.add_pass(
                name,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    pass.side_effect();
                    let inputs = sampled(pass, &[LINEAR_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]);
                    let hdr = hdr_history.map(|t| pass.read_texture(t, TextureRead::Sampled));
                    if stage >= SCREEN_PROBE_PASSES.len() - 1 {
                        pass.write_texture(diffuse, TextureWrite::Storage);
                    }
                    Box::new(move |ctx| {
                        let (Some(depth), Some(normal), Some(motion)) = (
                            inputs[0].and_then(|t| ctx.texture(t)),
                            inputs[1].and_then(|t| ctx.texture(t)),
                            inputs[2].and_then(|t| ctx.texture(t)),
                        ) else {
                            return;
                        };
                        // The view's graph history was dropped (a camera cut, a resize):
                        // no probe history, no last frame's HDR.
                        if stage == 0 && hdr.is_some_and(|t| !ctx.resources.history_valid(t)) {
                            dispatch.record_cut(ctx.encoder);
                        }
                        let textures = ScreenTextures {
                            depth,
                            normal,
                            motion,
                            hdr_history: hdr.and_then(|t| ctx.texture(t)),
                        };
                        if stage < SCREEN_PROBE_PASSES.len() {
                            dispatch.record_stage(stage, ctx.encoder, &textures, timer.pass(name));
                        } else {
                            dispatch.record_debug(ctx.encoder, &textures, timer.pass(name));
                        }
                    })
                },
            );
        }
        Ok(true)
    }

    /// Rebuilds the resolve for a changed shading model table, once per table: a resolve that
    /// fails keeps the last good one, whose resources stay bound. Run from `prepare`, so on a
    /// page the new pipeline is the feature's own and the frame holds it while it is pending
    /// (REND-47; the #908 review's F4).
    fn refresh_models(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        models: &ShadingModelTable,
    ) {
        let Some(mut gpu) = self.gpu else {
            return;
        };
        let generation = models.generation();
        let asked = self
            .replacing
            .as_ref()
            .is_some_and(|(g, ..)| *g == generation);
        if self.models.0 != generation && !asked {
            let made = euc_renderer::deferred::replacing(|| {
                Self::resolve_pipeline(
                    device,
                    shaders,
                    [gpu.view_layout, gpu.resolve_tex_layout, gpu.data_layout],
                    models,
                )
            });
            match made {
                Ok((resolve, shadow_layout)) => {
                    let names = models.resources().map(|r| r.graph_name.clone()).collect();
                    self.replacing = Some((generation, resolve, shadow_layout, names));
                }
                Err(err) => {
                    (self.models.0, self.replacing) = (generation, None);
                    self.shared.lock().model_error = Some(err.to_string());
                }
            }
        }
        // The last resolve draws until the new one is ready; natively that is now.
        let Some((generation, resolve, _, _)) =
            self.replacing.as_ref().map(|r| (r.0, r.1, r.2, ()))
        else {
            return;
        };
        match euc_renderer::deferred::replacement_status(device, &resolve) {
            (euc_rhi::PipelineStatus::Ready, _) => {
                if let Some((_, resolve, shadow_layout, names)) = self.replacing.take() {
                    gpu.resolve = resolve;
                    gpu.shadow_layout = shadow_layout;
                    self.gpu = Some(gpu);
                    euc_renderer::deferred::adopt(&resolve);
                    self.models = (generation, names);
                    self.shared.lock().model_error = None;
                }
            }
            (euc_rhi::PipelineStatus::Failed, error) => {
                (self.models.0, self.replacing) = (generation, None);
                self.shared.lock().model_error = Some(error.unwrap_or_default());
            }
            (euc_rhi::PipelineStatus::Pending, _) => {}
        }
    }

    fn build_view(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) -> Result<(), RenderError> {
        // Made in `prepare` once the table changes; here only if it changed after that.
        self.refresh_models(ctx.device, ctx.shaders, ctx.scene.shading_models());
        let Some(gpu) = self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        let model_names = self.models.1.clone();
        // SDF GI's surface cache (LGT-09), once a frame, before any view's passes.
        self.surface_cache_passes(device, ctx.shaders, ctx.scene, graph, view, ctx.frame)?;
        let origin = ctx.scene.origin();
        let (w, h) = (view.width, view.height);
        let paged = self.paged;
        let (mut settings, config, debug, sky, probes, captures, baking, probe_lights) = {
            let s = self.shared.lock();
            // Paged (LGT-37), the readers' grid is the page table.
            let probes = match paged {
                Some(p) => Some((
                    p.table.origin,
                    p.table.cell_m as f32,
                    [p.table.dims[0], 1, p.table.dims[1]],
                    p.table.len() as u32,
                )),
                None => s
                    .probes
                    .as_ref()
                    .map(|p| (p.origin, p.spacing_m, p.dims, p.len() as u32)),
            };
            // What the probes' shadow channels hold this frame: only lights whose maps leave
            // baked casters out (LGT-23).
            let probe_lights = s
                .probes
                .as_ref()
                .filter(|_| paged.is_none())
                .filter(|p| p.shadow_channels() > 0 && p.shadow.len() == p.len())
                .map_or([0; 4], |p| {
                    let slots: Vec<Option<u32>> = s
                        .probe_points
                        .iter()
                        .map(|k| self.lights.slot(*k))
                        .collect();
                    let casting = self.shadow_candidates.iter().map(|c| c.0).collect();
                    self.lightmap_frame
                        .probe_lights(p.shadow_sun, &slots, &casting)
                });
            (
                s.settings,
                s.cluster,
                s.debug,
                s.ecs_sky.or(s.sky).unwrap_or(([0.0; 3], [0.0; 3])),
                probes,
                s.captures.clone(),
                s.baking,
                probe_lights,
            )
        };
        // A run-time capture's face renders as the bake does: GI from the probes, no AO, SSR or
        // contact shadows (they depend on the view and break at the cube's seams), and no
        // capture read (LGT-24).
        let capture_face = self
            .capture_faces
            .iter()
            .find(|(v, _)| *v == view.id)
            .map(|(_, f)| *f);
        if capture_face.is_some() {
            settings.gi_method = GiMethod::Baked;
            settings.ao = AoMethod::Off;
            settings.reflections = ReflectionMethod::Probes;
            settings.contact_shadows = false;
            settings.reflection_captures = false;
        }
        let sun_occlusion = self.shared.lock().sun_occlusion;
        let occlusion = sun_occlusion.map_or(gpu.occlusion_fallback, |o| o.texture);
        let (sky_sh, sky_cubemap) = {
            let s = self.shared.lock();
            (s.sky_sh, s.sky_cubemap)
        };
        let sky_cube = sky_cubemap.map_or(gpu.cube_fallback, |c| c.texture);
        // Reflection captures (LGT-17).
        let view_captures = self.view_captures(device, view, origin, &settings, ctx.frame)?;
        if view_captures.is_some() {
            self.relight_captures(device, ctx.shaders, graph, view.id, &settings, ctx.frame)?;
        }
        // The keyed probes' blend (LGT-36), once a frame, before the first view reads them.
        if let Some(probes) = &self.probe_buffer {
            let blends = self.probe_keys.blends;
            self.probe_keys.add_pass(
                device,
                ctx.shaders,
                graph,
                probes.buffer,
                self.timer.clone(),
            )?;
            if self.probe_keys.blends != blends {
                self.shared.lock().time_keys.probe_blends = self.probe_keys.blends;
            }
            // Streamed cells' pages blend their keys at their offsets (LGT-37).
            self.probe_pages.add_pass(
                device,
                ctx.shaders,
                graph,
                probes.buffer,
                self.timer.clone(),
            )?;
        }
        // SDF GI (LGT-41): the screen probes in the view the caches follow this frame; any
        // other view, or a frame the caches hold nothing, runs as `screen`.
        let debug = match settings.debug_view {
            GiDebugView::Off => debug,
            GiDebugView::LightComplexity => LightingDebug::LightComplexity,
            GiDebugView::SurfaceCache => LightingDebug::SurfaceCache,
            GiDebugView::RadianceProbes => LightingDebug::RadianceProbes,
        };
        let sdf_view = settings.gi_method == GiMethod::Sdf
            && settings.surface_cache
            && self.gi_view == Some((view.id, ctx.frame))
            && matches!(view.projection, Projection::Perspective { .. })
            && {
                let s = self.shared.lock();
                s.surface_cache_gpu.is_some() && s.radiance_cache_gpu.is_some()
            };
        if settings.gi_method == GiMethod::Sdf && !sdf_view {
            settings.gi_method = GiMethod::Screen;
        }
        let gi_screen = settings.gi_method == GiMethod::Screen;
        let ao_on = settings.ao == AoMethod::Gtao;
        let ssr_on = settings.reflections == ReflectionMethod::Ssr;
        let state = match self.views.entry(view.id) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(ViewState::new(device, ctx.frame)?),
        };
        state.last_frame = ctx.frame;

        // Froxel buffers.
        // Over the allocation, so a dynamic-resolution step keeps the grid and its buffers;
        // froxels past the render rectangle collapse onto its edge (POST-18).
        let [aw, ah] = view.alloc_size();
        let grid = ClusterGrid::for_view(&config, aw.max(w), ah.max(h));
        let max_per = settings.max_per_froxel.clamp(1, 1024);
        let capacity = (grid.len() as u64 * max_per as u64).clamp(1, MAX_INDEX_ENTRIES);
        let storage = BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC;
        let (froxels, _) = grow(
            device,
            &mut state.froxels,
            "lighting.froxels",
            grid.len() as u64 * 8,
            storage,
        )?;
        // The light indices, then two words a froxel of capture masks (LGT-26).
        let (indices, _) = grow(
            device,
            &mut state.indices,
            "lighting.froxel_lights",
            (capacity + 2 * grid.len() as u64) * 4,
            storage,
        )?;

        // Capture views change place from frame to frame, so only cameras keep their maps.
        let keep_still =
            settings.keep_still && matches!(view.kind, ViewKind::Main | ViewKind::Editor);
        if !keep_still {
            state.keep_cascades.drop_array(device);
            state.keep_local.drop_array(device);
            state.fits.clear();
        }

        // Sun cascades.
        let main_near = match view.projection {
            Projection::Perspective { near, .. } | Projection::Orthographic { near, .. } => near,
        };
        let sun = self
            .directional
            .first()
            .filter(|d| d.casts_shadows)
            .copied();
        let mut cascades: Vec<ShadowMap> = Vec::new();
        let mut splits = Vec::new();
        let cascade_res = settings.shadow_resolution.clamp(16, 8192);
        if let Some(sun) = sun {
            let count = settings.cascades.min(MAX_CASCADES);
            let distance = settings.shadow_distance_m.max(main_near * 2.0);
            if count > 0 {
                splits = cascade_splits(split_near(main_near, distance), distance, count);
                cascades = if keep_still {
                    keep_cascades(
                        &mut state.fits,
                        view,
                        origin,
                        sun.direction,
                        &splits,
                        main_near,
                        cascade_res,
                        PULLBACK_M,
                        &settings.keep,
                    )
                } else {
                    fit_cascades(
                        view,
                        origin,
                        sun.direction,
                        &splits,
                        main_near,
                        cascade_res,
                        PULLBACK_M,
                    )
                };
            }
        }

        // Local shadows: the best lights in reach of the view.
        let view_proj = view.view_proj(origin);
        let planes = view_proj.frustum_planes();
        let eye = view.position.relative_to(origin);
        let local_res = settings.local_resolution.clamp(16, 4096);
        // Every one that reaches the view, the best first.
        let mut picked = pick_shadowed(
            self.shadow_candidates.iter().map(|(slot, d)| {
                (
                    (*slot, *d),
                    d.position.relative_to(origin),
                    d.range_m,
                    d.peak_intensity_cd(),
                    d.importance.weight(),
                )
            }),
            &planes,
            eye,
            u32::MAX,
        );
        // Whether a lamp of the view stays without a map and the probes may say more of it: that it is
        // in a channel, or where it hangs (LGT-73).
        let with_maps = picked.len().min(settings.max_local_lights as usize);
        let bare_lamp = picked[with_maps..].iter().any(|(_, d)| {
            let placed = d.kind == LightKind::Point && d.place != LightPlace::Unknown;
            match paged {
                Some(p) => p.unmapped || placed,
                None => probe_lights.iter().any(|c| lightmap_pass::is_unmapped(*c)),
            }
        });
        picked.truncate(with_maps);
        if keep_still {
            // By slot, not by score, so a light keeps its layers while the same ones are picked.
            picked.sort_by_key(|(slot, d)| (matches!(d.kind, LightKind::Spot { .. }), *slot));
        }
        let mut local: Vec<(ShadowMap, [f32; 4], [f32; 4])> = Vec::new();
        // The light slot of each local map, for the baked casters each leaves out (LGT-21).
        let mut local_lights: Vec<u32> = Vec::new();
        let mut slot_map = vec![0u32; self.lights.len().max(1) as usize];
        for (slot, d) in &picked {
            let first = local.len() as u32;
            let p = d.position.relative_to(origin);
            let bias = d.shadow_bias;
            let maps: Vec<ShadowMap> = match d.kind {
                LightKind::Spot { outer, .. } => vec![spot_shadow(
                    d.position,
                    origin,
                    d.direction,
                    outer,
                    d.range_m,
                    local_res,
                )],
                // Area lights shadow from their centre, as lamps do.
                LightKind::Point | LightKind::Quad { .. } | LightKind::Disc { .. } => {
                    let extent = GpuLight::pack(d, origin).map_or(0.0, |l| l.center_extent().1);
                    point_shadow(d.position, origin, d.range_m + extent, local_res).to_vec()
                }
                LightKind::Directional { .. } | LightKind::Triangle { .. } => Vec::new(),
            };
            let cube = matches!(
                d.kind,
                LightKind::Point | LightKind::Quad { .. } | LightKind::Disc { .. }
            );
            let point = if cube { 1.0 } else { 0.0 };
            for map in maps {
                let params = [map.texel_m, bias.normal, bias.constant, 0.0];
                local.push((map, params, [p.x, p.y, p.z, point]));
                local_lights.push(*slot);
            }
            if let Some(entry) = slot_map.get_mut(*slot as usize) {
                *entry = first + 1;
            }
        }

        // Shadow views, caster culling and draws.
        let all_maps: Vec<&ShadowMap> = cascades.iter().chain(local.iter().map(|l| &l.0)).collect();
        let mut shadow_draws = 0u32;
        let mut shadow_meshes = 0u32;
        let mut shadow_impostors = 0u32;
        let mut shadow_fading = 0u32;
        let mut shadow_feature_casters = 0u32;
        let mut shadow_baked_out = 0u32;
        let (mut maps_kept, mut maps_redrawn, mut maps_idle) = (0u32, 0u32, 0u32);
        let mut cascade_job: Option<ShadowFrame> = None;
        let mut local_job: Option<ShadowFrame> = None;
        if !all_maps.is_empty() {
            let mut view_bytes = Vec::with_capacity(all_maps.len() * VIEW_SLOT as usize);
            for map in &all_maps {
                let mut bytes =
                    ViewUniforms::new(&map.view, origin, None, ctx.frame, 0.0, 0).to_bytes();
                bytes.resize(VIEW_SLOT as usize, 0);
                view_bytes.extend(bytes);
            }
            let (views_buffer, _) = grow(
                device,
                &mut state.shadow_views,
                "lighting.shadow_views",
                view_bytes.len() as u64,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(views_buffer, 0, &view_bytes)?;
            let plane_sets: Vec<[[f32; 4]; 6]> = all_maps
                .iter()
                .map(|m| m.view_proj.frustum_planes())
                .collect();
            let mut args = Vec::new();
            let mut visible = Vec::new();
            // Casters of a material with an alpha-tested shadow pipeline draw with it; the rest
            // draw solid with the renderer's shadow pipelines.
            let masked: Vec<MaskedShadowDraw> = ctx.scene.masked_shadow_draws().to_vec();
            let materials: Vec<euc_renderer::MaterialId> =
                masked.iter().map(|m| m.material).collect();
            // The impostor switch (LGT-19), in a perspective view from its camera, as the
            // instance cull measures it; orthographic views cast meshes, as its orthographic
            // main views draw them.
            let switch = match (&self.impostors, view.projection) {
                (Some(impostors), Projection::Perspective { .. }) => {
                    impostors.caster_switch(ctx.scene, ctx.frame)
                }
                _ => Default::default(),
            };
            // Other features' casters (WPART-31): each culls against the maps and appends
            // what it reads to one buffer.
            let mut feature_data = Vec::new();
            let feature_maps = CasterMaps {
                frame: ctx.frame,
                origin,
                eye,
                perspective: matches!(view.projection, Projection::Perspective { .. }),
                planes: &plane_sets,
            };
            let hooked: Vec<Arc<dyn MapCasterDraws>> = self
                .map_casters
                .iter()
                .filter_map(|c| c.cast(&feature_maps, &mut feature_data))
                .collect();
            shadow_feature_casters = hooked.iter().map(|h| h.casters()).sum();
            let casters_job: Option<(Vec<Arc<dyn MapCasterDraws>>, Buffer)> = if hooked.is_empty() {
                None
            } else {
                let (buffer, _) = grow(
                    device,
                    &mut state.feature_casters,
                    "lighting.shadow_feature_casters",
                    feature_data.len() as u64,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                )?;
                if !feature_data.is_empty() {
                    device.write_buffer(buffer, 0, &feature_data)?;
                }
                Some((hooked, buffer))
            };
            // Whether another feature draws in a map.
            let hooks_cast = |map: usize| {
                casters_job
                    .iter()
                    .any(|(hooks, _)| hooks.iter().any(|h| h.casts_in(map)))
            };
            // The maps' arrays, and which maps draw what (LGT-60). With nothing kept every map
            // draws every caster.
            let cascade_array = (!cascades.is_empty())
                .then(|| {
                    shadow_array(
                        device,
                        &mut state.cascades,
                        "lighting.shadow_cascades",
                        cascade_res,
                        // Two at least, so its default view is a 2D array for forward passes.
                        cascades.len().max(2) as u32,
                    )
                })
                .transpose()?;
            let local_array = (!local.is_empty())
                .then(|| {
                    shadow_array(
                        device,
                        &mut state.local,
                        "lighting.shadow_local",
                        local_res,
                        local.len() as u32,
                    )
                })
                .transpose()?;
            // Each map's light: `None` for a cascade, the light's slot for a local map.
            let map_lights: Vec<Option<u32>> = (0..cascades.len())
                .map(|_| None)
                .chain(local_lights.iter().map(|l| Some(*l)))
                .collect();
            let lightmaps = &self.lightmap_frame;
            // Per map, or empty with nothing kept: every map is drawn whole, and this frame
            // allocates nothing for the choice.
            let mut plans = Vec::new();
            // Each array's kept one, and whether it is new.
            let mut kept_arrays: [Option<(ShadowArray, bool)>; 2] = [None; 2];
            let (mut still, mut moving) = (Vec::new(), Vec::new());
            if keep_still {
                plans = vec![MapPlan::Whole; all_maps.len()];
                (still, moving) = split_still(
                    &self.casters,
                    ctx.scene,
                    &masked,
                    settings.keep.after_frames,
                );
                let holds = |c: &Caster, map: usize| {
                    crate::shadow::sphere_in_frustum(&plane_sets[map], c.center, c.radius)
                        && (lightmaps.baked.is_empty() || lightmaps.casts(c.slot, map_lights[map]))
                };
                let arrays = [
                    (
                        cascade_array,
                        &mut state.keep_cascades,
                        "lighting.shadow_cascades_still",
                        0..cascades.len(),
                    ),
                    (
                        local_array,
                        &mut state.keep_local,
                        "lighting.shadow_local_still",
                        cascades.len()..all_maps.len(),
                    ),
                ];
                for (k, (live, keep, label, range)) in arrays.into_iter().enumerate() {
                    let Some(live) = live else { continue };
                    let array = keep.ready(device, label, &live, range.len())?;
                    let fresh = keep.maps.iter().all(|m| *m == KeptMap::default());
                    kept_arrays[k] = Some((array, fresh));
                    for (state, map) in keep.maps.iter_mut().zip(range) {
                        let key = map_key(
                            all_maps[map],
                            still
                                .iter()
                                .filter(|s| holds(&s.caster, map))
                                .map(|s| s.hash),
                        );
                        let moves = moving.iter().any(|c| holds(c, map)) || hooks_cast(map);
                        plans[map] = state.plan(key, moves);
                        if let MapPlan::Kept { redraw, copy } = plans[map] {
                            maps_redrawn += u32::from(redraw);
                            maps_kept += u32::from(!redraw);
                            maps_idle += u32::from(!redraw && !copy && !moves);
                        }
                    }
                }
            }
            // The planes of the maps `plan` picks; any other map's hold nothing.
            let planes_of = |pick: &dyn Fn(&MapPlan) -> bool| -> Cow<[[[f32; 4]; 6]]> {
                const NOTHING: [f32; 4] = [0.0, 0.0, 0.0, f32::NEG_INFINITY];
                if plans.iter().all(pick) {
                    return Cow::Borrowed(&plane_sets);
                }
                plane_sets
                    .iter()
                    .zip(&plans)
                    .map(|(planes, plan)| if pick(plan) { *planes } else { [NOTHING; 6] })
                    .collect()
            };
            let whole = |p: &MapPlan| *p == MapPlan::Whole;
            let redrawn = |p: &MapPlan| matches!(p, MapPlan::Kept { redraw: true, .. });
            // The casters drawn, each list into its maps: everything into the maps drawn whole,
            // what moves into the kept ones, and what is still into the kept layers, always as
            // meshes, since a layer outlives the camera distance an impostor was picked at.
            type CasterSet<'a> = (Cow<'a, [Caster]>, bool, Cow<'a, [[[f32; 4]; 6]]>);
            let mut sets: [Option<CasterSet>; 3] = [None, None, None];
            if plans.is_empty() || plans.iter().any(whole) {
                sets[0] = Some((Cow::Borrowed(&self.casters), false, planes_of(&whole)));
            }
            if !moving.is_empty() && !plans.iter().all(whole) {
                sets[1] = Some((Cow::Owned(moving), false, planes_of(&|p| !whole(p))));
            }
            if plans.iter().any(redrawn) {
                let still = still.iter().map(|s| s.caster).collect();
                sets[2] = Some((Cow::Owned(still), true, planes_of(&redrawn)));
            }
            // `(into the kept layers, material group, cross-fading, draws per map)`.
            let mut groups = Vec::new();
            let mut entries = Vec::new();
            let mut runs: Vec<ImpostorRuns> = Vec::new();
            for (casters, still, planes) in sets.into_iter().flatten() {
                let grouped = group_casters(&casters, &materials);
                let (switched, impostor_casters) = if still {
                    switch_groups(grouped, &Default::default(), eye)
                } else {
                    switch_groups(grouped, &switch, eye)
                };
                let mut build = |list: &[Caster]| {
                    let (draws, out) = caster_draws(
                        list,
                        &planes,
                        &map_lights,
                        lightmaps,
                        &mut args,
                        &mut visible,
                    );
                    shadow_baked_out += out;
                    draws
                };
                for (group, (list, fading)) in switched.into_iter().enumerate() {
                    if group > 0 && list.is_empty() {
                        continue;
                    }
                    groups.push((still, group, false, build(&list)));
                    if !fading.is_empty() {
                        groups.push((still, group, true, build(&fading)));
                    }
                }
                let set_runs = build_impostor_draws(&impostor_casters, &planes, &mut entries);
                if runs.is_empty() {
                    runs = set_runs;
                } else {
                    for (all, set) in runs.iter_mut().zip(set_runs) {
                        all.extend(set);
                    }
                }
            }
            runs.resize(all_maps.len(), Vec::new());
            shadow_impostors = (entries.len() / 4) as u32;
            let kit = self
                .impostors
                .as_ref()
                .and_then(|i| i.caster_kit(ctx.frame));
            let impostor_job = match kit {
                Some(kit) if !entries.is_empty() => {
                    let (buffer, _) = grow(
                        device,
                        &mut state.impostor_entries,
                        "lighting.shadow_impostors",
                        entries.len() as u64,
                        BufferUsage::STORAGE | BufferUsage::COPY_DST,
                    )?;
                    device.write_buffer(buffer, 0, &entries)?;
                    Some((kit, buffer))
                }
                _ => None,
            };
            if visible.is_empty() {
                visible.extend(0u32.to_le_bytes());
            }
            let (visible_buffer, _) = grow(
                device,
                &mut state.visible,
                "lighting.shadow_visible",
                visible.len() as u64,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(visible_buffer, 0, &visible)?;
            let word =
                |i: usize| u32::from_le_bytes([args[i], args[i + 1], args[i + 2], args[i + 3]]);
            let draws_of = |into_kept: bool, map: usize| -> Vec<ShadowDraw> {
                let into = || groups.iter().filter(|g| g.0 == into_kept);
                let count: u32 = into().flat_map(|g| g.3[map].iter()).map(|d| d.1).sum();
                let mut out = Vec::with_capacity(count as usize);
                for (_, group, fading, per_map) in into() {
                    for (bin, (offset, count)) in per_map[map].iter().enumerate() {
                        for k in 0..*count as usize {
                            let base = *offset as usize + k * 20;
                            out.push(ShadowDraw {
                                group: *group,
                                skinned: bin == 1,
                                fading: *fading,
                                index_count: word(base),
                                instances: word(base + 4),
                                first_index: word(base + 8),
                                base_vertex: word(base + 12) as i32,
                                first_instance: word(base + 16),
                            });
                        }
                    }
                }
                out
            };
            shadow_draws = groups
                .iter()
                .flat_map(|g| g.3.iter().flatten())
                .map(|(_, count)| *count)
                .sum();
            // Instances over every map: the second word of each draw.
            let instances = |fading_only: bool| -> u32 {
                groups
                    .iter()
                    .filter(|g| g.2 || !fading_only)
                    .flat_map(|g| g.3.iter().flatten())
                    .map(|(offset, count)| {
                        (0..*count as usize)
                            .map(|k| word(*offset as usize + k * 20 + 4))
                            .sum::<u32>()
                    })
                    .sum()
            };
            shadow_meshes = instances(false);
            shadow_fading = instances(true);
            let template = |texture: Texture, layers: Vec<ShadowLayer>, still: bool| ShadowJob {
                texture,
                layers,
                impostors: impostor_job.clone().filter(|_| !still),
                casters: casters_job.clone().filter(|_| !still),
                views: views_buffer,
                visible: visible_buffer,
                pipelines: gpu.scene,
                masked: masked.clone(),
                scene_group: ctx.scene_group,
                vertices: [
                    ctx.scene.meshes().static_vertices(),
                    ctx.scene.meshes().skinned_vertices(),
                ],
                indices: ctx.scene.meshes().indices(),
                timer: self.timer.clone(),
            };
            // One array's frame: `count` maps from map `base`.
            let frame = |array: ShadowArray,
                         kept: Option<(ShadowArray, bool)>,
                         keep: &mut KeptMaps,
                         base: usize,
                         count: usize| {
                let mut layers = Vec::with_capacity(count);
                let (mut still, mut copies) = (Vec::new(), Vec::new());
                for i in 0..count {
                    let map = base + i;
                    let layer = |over, draws, runs| ShadowLayer {
                        layer: i as u32,
                        slot: map as u32,
                        over,
                        draws,
                        runs,
                    };
                    let (draws, runs) = (draws_of(false, map), runs[map].clone());
                    match plans.get(map).copied().unwrap_or(MapPlan::Whole) {
                        MapPlan::Whole => layers.push(layer(false, draws, runs)),
                        MapPlan::Kept { redraw, copy } => {
                            if redraw {
                                still.push(layer(false, draws_of(true, map), Vec::new()));
                            }
                            if copy {
                                copies.push(i as u32);
                            }
                            if !draws.is_empty() || !runs.is_empty() || hooks_cast(map) {
                                layers.push(layer(true, draws, runs));
                            }
                        }
                    }
                }
                let keep = kept.map(|(kept, fresh)| {
                    keep.planned = !(layers.is_empty() && still.is_empty() && copies.is_empty());
                    KeptFrame {
                        array: kept,
                        job: template(kept.texture, still, true),
                        copies,
                        fresh,
                        recorded: keep.recorded.clone(),
                    }
                });
                ShadowFrame {
                    array,
                    job: template(array.texture, layers, false),
                    keep,
                }
            };
            if let Some(array) = cascade_array {
                cascade_job = Some(frame(
                    array,
                    kept_arrays[0],
                    &mut state.keep_cascades,
                    0,
                    cascades.len(),
                ));
            }
            if let Some(array) = local_array {
                local_job = Some(frame(
                    array,
                    kept_arrays[1],
                    &mut state.keep_local,
                    cascades.len(),
                    local.len(),
                ));
            }
        }

        // Local shadow layers and the slot map.
        let mut layer_bytes = Vec::with_capacity(local.len().max(1) * 96);
        for (map, params, light) in &local {
            let mut u = Uniform(Vec::new());
            u.mat(&map.view_proj);
            u.f(*params);
            u.f(*light);
            layer_bytes.extend(u.0);
        }
        if layer_bytes.is_empty() {
            layer_bytes = vec![0; 96];
        }
        let (layers_buffer, _) = grow(
            device,
            &mut state.layers,
            "lighting.shadow_layers",
            layer_bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(layers_buffer, 0, &layer_bytes)?;
        let slot_bytes: Vec<u8> = slot_map.iter().flat_map(|v| v.to_le_bytes()).collect();
        let (slot_buffer, _) = grow(
            device,
            &mut state.slot_map,
            "lighting.shadow_slots",
            slot_bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(slot_buffer, 0, &slot_bytes)?;

        // The lightmap pass (LGT-21), and the resolve's table of what each mask channel holds.
        let lightmap_drawn = lightmap_pass::add_pass(
            graph,
            device,
            view,
            &planes,
            &self.lightmap_frame,
            gpu.lightmap,
            gpu.view_layout,
            &mut state.lightmap_receivers,
            (
                ctx.scene_group,
                ctx.scene.meshes().static_vertices(),
                ctx.scene.meshes().indices(),
            ),
            self.timer.clone(),
        )?;
        let channel_bytes = self.lightmap_frame.channel_bytes();
        let (channels_buffer, _) = grow(
            device,
            &mut state.lightmap_channels,
            "lighting.lightmap_channels",
            channel_bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(channels_buffer, 0, &channel_bytes)?;

        // The lighting uniform.
        let orthographic = matches!(view.projection, Projection::Orthographic { .. });
        let near = config.near_m.max(1e-4);
        let far = config.far_m.max(near * 1.001);
        let slice_scale = if orthographic {
            grid.z as f32 / (far - near)
        } else {
            grid.z as f32 / (far / near).ln()
        };
        let mut flags = 0u32;
        if ao_on {
            flags |= 1;
        }
        if gi_screen {
            flags |= 2;
        }
        if sdf_view {
            flags |= 262_144;
            if settings.screen_probe_gtao {
                flags |= 524_288;
            }
        }
        if probes.is_some() {
            flags |= 4;
        }
        if !cascades.is_empty() {
            flags |= 8;
        }
        if !local.is_empty() {
            flags |= 16;
        }
        if ssr_on {
            flags |= 32;
        }
        // Contact shadows for the first directional light, whether or not it has cascades.
        if settings.contact_shadows && sun.is_some_and(|s| s.contact_shadows) {
            flags |= 64;
        }
        if settings.contact_shadows && !local.is_empty() {
            flags |= 128;
        }
        if settings.area_shading == AreaShading::Point {
            flags |= 256;
        }
        if baking {
            flags |= 512;
        }
        if sun_occlusion.is_some() {
            flags |= 1024;
        }
        if sky_sh.is_some() {
            flags |= 2048;
        }
        if sky_cubemap.is_some() {
            flags |= 4096;
        }
        // A lightmapped pixel's indirect light is its lightmap's under `baked`, and SDF GI's
        // fallback there (LGT-41).
        if lightmap_drawn.is_some() && (settings.gi_method == GiMethod::Baked || sdf_view) {
            flags |= 8192;
        }
        if lightmap_drawn.is_some() && settings.shadow_method == ShadowMethod::Baked {
            flags |= 16384;
        }
        let probe_shadow = probes.is_some()
            && (bare_lamp
                || probe_lights.iter().any(|c| lightmap_pass::is_masked(*c))
                || paged.is_some_and(|p| p.masked));
        if probe_shadow {
            flags |= 32768;
        }
        if paged.is_some() {
            flags |= 131072;
        }
        let capture_count = view_captures.as_ref().map_or(0, |(b, _)| b.captures.len());
        if capture_count > 0 {
            flags |= 65536;
        }
        // A view that uses none of the dearer features is lit by the lean resolve (LGT-61). How area
        // lights are shaded (256) does not matter without one.
        let mut whole_for = flags & !(LEAN_FLAGS | 256);
        if self.lights.slots().iter().any(GpuLight::is_area) {
            whole_for |= WHOLE_AREA_LIGHTS;
        }
        let lean_view = {
            let mut s = self.shared.lock();
            if debug.code() != 0 || s.whole_resolve {
                whole_for |= WHOLE_DEBUG;
            }
            // A reflection capture's own faces say nothing of the view the player sees.
            if view.kind != ViewKind::Capture {
                s.stats.lean_resolve = whole_for == 0;
                s.stats.whole_for = whole_for;
            }
            whole_for == 0
        };
        let mut u = Uniform(Vec::with_capacity(UNIFORM_SIZE as usize));
        u.u([
            self.directional.len() as u32,
            self.lights.len(),
            cascades.len() as u32,
            flags,
        ]);
        u.u([grid.x, grid.y, grid.z, max_per]);
        u.f([near, far, slice_scale, config.tile_px.max(1) as f32]);
        u.u([
            capacity as u32,
            local.len() as u32,
            settings.pcf_samples.max(1),
            debug.code(),
        ]);
        u.f(rgb(sky.0));
        u.f(rgb(sky.1));
        let mut split4 = [0.0; 4];
        for (i, s) in splits.iter().take(4).enumerate() {
            split4[i] = *s;
        }
        u.f(split4);
        u.f([
            cascade_res as f32,
            local_res as f32,
            0.0,
            FILTER_RADIUS_TEXELS,
        ]);
        u.f([
            settings.ao_radius_m,
            settings.ao_directions as f32,
            settings.ao_steps as f32,
            1.0,
        ]);
        u.f([
            settings.screen_rays as f32,
            settings.screen_steps as f32,
            GI_TRACE_M,
            GI_THICKNESS_M,
        ]);
        u.f([
            ctx.frame as f32,
            settings.ssr_steps as f32,
            settings.ssr_max_roughness,
            // SDF GI's reach, metres (LGT-41): it fades to the fallback over its last fifth.
            if sdf_view {
                sdf_gi_reach_m(&settings)
            } else {
                0.0
            },
        ]);
        match probes {
            Some((p_origin, spacing, dims, count)) => {
                let o = p_origin.relative_to(origin);
                u.f([o.x, o.y, o.z, spacing]);
                u.u([dims[0], dims[1], dims[2], count]);
            }
            None => {
                u.f([0.0, 0.0, 0.0, 1.0]);
                u.u([0; 4]);
            }
        }
        let sun_bias = sun.map(|s| s.shadow_bias).unwrap_or_default();
        u.f([
            sun_bias.normal,
            sun_bias.constant,
            settings.contact_length_m,
            settings.contact_steps as f32,
        ]);
        for i in 0..MAX_DIRECTIONAL {
            match self.directional.get(i) {
                Some(d) => {
                    let angular = match d.kind {
                        LightKind::Directional { angular_diameter } => angular_diameter * 0.5,
                        _ => 0.0,
                    };
                    let dir = d.direction.normalize_or_zero();
                    let shadowed = i == 0 && !cascades.is_empty();
                    u.f([dir.x, dir.y, dir.z, angular]);
                    u.f([
                        d.color[0] * d.intensity,
                        d.color[1] * d.intensity,
                        d.color[2] * d.intensity,
                        if shadowed { 1.0 } else { 0.0 },
                    ]);
                }
                None => {
                    u.f([0.0; 4]);
                    u.f([0.0; 4]);
                }
            }
        }
        for i in 0..MAX_CASCADES as usize {
            match (cascades.get(i), splits.get(i)) {
                (Some(map), Some(split)) => {
                    u.mat(&map.view_proj);
                    u.f([map.texel_m, map.depth_m, *split, 0.0]);
                }
                _ => {
                    u.mat(&Mat4::IDENTITY);
                    u.f([0.0; 4]);
                }
            }
        }
        match sun_occlusion {
            Some(o) => {
                let c = o.centre.relative_to(origin);
                let l = o.to_light;
                u.f([c.x, c.y, c.z, o.extent_m.max(1e-3)]);
                u.f([l.x, l.y.max(1e-3), l.z, o.fade_m.max(1e-3)]);
            }
            None => {
                u.f([0.0, 0.0, 0.0, 1.0]);
                u.f([0.0, 1.0, 0.0, 1.0]);
            }
        }
        // The sky's SH, nine RGB coefficients; .w of the first is the cubemap's last mip.
        let coeffs = sky_sh.map_or([[0.0; 3]; 9], |sh| sh.coeffs);
        for (k, c) in coeffs.iter().enumerate() {
            let w = if k == 0 {
                sky_cubemap.map_or(0.0, |c| c.mips.saturating_sub(1) as f32)
            } else {
                0.0
            };
            u.f([c[0], c[1], c[2], w]);
        }
        u.u(if probe_shadow { probe_lights } else { [0; 4] });
        debug_assert_eq!(u.0.len() as u64, UNIFORM_SIZE);
        device.write_buffer(state.uniform, 0, &u.0)?;
        let sun_bytes = self
            .directional
            .first()
            .map(|d| SunState::from_light(d).to_bytes())
            .unwrap_or_else(|| vec![0; 32]);
        device.write_buffer(state.sun, 0, &sun_bytes)?;
        let forward = ForwardViewLight {
            froxels: Some(ForwardFroxels {
                dims: [grid.x, grid.y, grid.z],
                max_per_froxel: max_per,
                near_m: near,
                far_m: far,
                slice_scale,
                tile_px: config.tile_px.max(1),
            }),
            cascades: cascades
                .iter()
                .zip(&splits)
                .map(|(map, split)| ForwardCascade {
                    view_proj: map.view_proj,
                    texel_m: map.texel_m,
                    depth_m: map.depth_m,
                    far_m: *split,
                })
                .collect(),
            shadow: ForwardShadowFilter {
                resolution: cascade_res,
                normal_bias_texels: sun_bias.normal,
                constant_bias_texels: sun_bias.constant,
                radius_texels: FILTER_RADIUS_TEXELS,
                samples: settings.pcf_samples.max(1),
            },
            probes: probes.map(|(p_origin, spacing, dims, _)| ForwardProbeGrid {
                origin: p_origin.relative_to(origin),
                spacing_m: spacing,
                dims,
                paged: paged.is_some(),
            }),
            // The sun's static shadow on translucent surfaces from the probes' first channel
            // under `baked` (LGT-23); paged, each page's channel that holds the sun (LGT-37).
            probe_sun_shadow: probe_shadow
                && (probe_lights[0] == lightmap_pass::SUN_CHANNEL
                    || paged.is_some_and(|p| p.sun_channel)),
            // The cloud shadow on translucent surfaces (ENV-26): the frame the resolve reads.
            sun_occlusion: sun_occlusion.map(|o| ForwardSunOcclusion {
                centre: o.centre.relative_to(origin),
                extent_m: o.extent_m,
                to_light: o.to_light,
                fade_m: o.fade_m,
            }),
        };
        device.write_buffer(state.forward, 0, &forward.to_bytes())?;
        let mut capture_block = view_captures
            .as_ref()
            .map(|(b, _)| b.clone())
            .unwrap_or_default();
        // Per-froxel capture lists (LGT-26): the masks after the light indices.
        if settings.capture_froxel_lists && !capture_block.captures.is_empty() {
            capture_block.lists = Some(CaptureLists {
                mask_base: capacity as u32,
                grid: [grid.x, grid.y, grid.z],
                orthographic,
                near_m: near,
                slice_scale,
                tile_px: config.tile_px.max(1) as f32,
            });
        }
        device.write_buffer(state.captures, 0, &capture_block.to_bytes())?;
        let capture_buffer = state.captures;
        let capture_cubes = view_captures
            .as_ref()
            .map_or(gpu.capture_fallback, |(_, t)| *t);

        {
            let mut s = self.shared.lock();
            s.forward_views.insert(view.id, forward);
            s.froxels.insert(
                view.id,
                FroxelReadback {
                    grid,
                    froxels,
                    indices,
                    capacity,
                },
            );
            s.stats.shadowed_local_lights = s.stats.shadowed_local_lights.max(picked.len() as u32);
            s.stats.cascades = s.stats.cascades.max(cascades.len() as u32);
            s.stats.local_shadow_layers = s.stats.local_shadow_layers.max(local.len() as u32);
            s.stats.shadow_draws += shadow_draws;
            s.stats.shadow_meshes += shadow_meshes;
            s.stats.shadow_impostors += shadow_impostors;
            s.stats.shadow_fading += shadow_fading;
            s.stats.shadow_feature_casters += shadow_feature_casters;
            s.stats.shadow_baked_out += shadow_baked_out;
            s.stats.shadow_maps_kept += maps_kept;
            s.stats.shadow_maps_redrawn += maps_redrawn;
            s.stats.shadow_maps_idle += maps_idle;
            s.stats.lightmap_receivers += lightmap_drawn.unwrap_or(0) as u32;
            if probe_shadow {
                s.stats.probe_shadow_lights = s
                    .stats
                    .probe_shadow_lights
                    .max(probe_lights.iter().filter(|c| **c != 0).count() as u32);
            }
            s.stats.froxels += grid.len();
            s.stats.cluster_froxels += grid.drawn(&config, w, h).len();
        }

        let uniform = state.uniform;
        let counter = state.counter;
        let pass_params = state.pass_params;
        let lights_buffer = self.light_buffer.map(|g| g.buffer);
        let probes_buffer = self.probe_buffer.map(|g| g.buffer);
        let (Some(lights_buffer), Some(probes_buffer)) = (lights_buffer, probes_buffer) else {
            return Ok(());
        };
        graph.import_buffer(SUN, state.sun, AccessScope::UNIFORM);
        graph.import_buffer(FORWARD_VIEW_LIGHT, state.forward, AccessScope::UNIFORM);
        graph.import_buffer(FORWARD_PROBES, probes_buffer, AccessScope::SHADER_READ);
        if capture_count > 0 {
            // Filled by queue writes before the frame's graph (LGT-17).
            graph.import_buffer(FORWARD_CAPTURES, capture_buffer, AccessScope::UNIFORM);
            graph.import_texture(
                FORWARD_CAPTURE_CUBES,
                capture_cubes,
                TextureState::ShaderRead,
            );
        }
        if let Some(o) = sun_occlusion {
            // Its owner filled it before the frame's graph (ENV-26).
            graph.import_texture(FORWARD_SUN_OCCLUSION, o.texture, TextureState::ShaderRead);
        }
        graph.import_buffer(LIGHT_BUFFER, lights_buffer, AccessScope::SHADER_READ);
        graph.import_buffer(FROXEL_GRID, froxels, AccessScope::SHADER_READ);
        graph.import_buffer(FROXEL_LIGHTS, indices, AccessScope::SHADER_READ);
        graph.import_buffer(COUNTER, counter, AccessScope::SHADER_READ);
        let view_layout = gpu.view_layout;

        // 1. Clustered light assignment.
        let timer = self.timer.clone();
        // Only the froxels over the render rectangle (POST-27); `build_clusters` maps the
        // invocations onto the grid the same way.
        let groups = grid.drawn(&config, w, h).len().div_ceil(64);
        graph.add_pass(
            "lighting.clusters",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pass| {
                let mut buffer = |name: &str, write: bool| {
                    pass.buffer(name).map(|b| {
                        if write {
                            pass.write_buffer(b, BufferWrite::Storage)
                        } else {
                            pass.read_buffer(b, BufferRead::Storage)
                        }
                    })
                };
                let lights = buffer(LIGHT_BUFFER, false);
                let grid_b = buffer(FROXEL_GRID, true);
                let list_b = buffer(FROXEL_LIGHTS, true);
                let counter_b = buffer(COUNTER, true);
                Box::new(move |ctx| {
                    let (Some(lights), Some(grid_b), Some(list_b), Some(counter_b), Some(view)) = (
                        lights.and_then(|b| ctx.buffer(b)),
                        grid_b.and_then(|b| ctx.buffer(b)),
                        list_b.and_then(|b| ctx.buffer(b)),
                        counter_b.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    ctx.encoder.clear_buffer(counter_b, 0, None);
                    let timestamps = timer.pass(ctx.pass_name());
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().into(),
                        timestamps,
                    });
                    ctx.encoder.set_pipeline(gpu.cluster);
                    ctx.bind_sequential(
                        0,
                        "lighting.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.bind_sequential(
                        1,
                        "lighting.clusters",
                        gpu.cluster_layout,
                        [
                            BindingResource::buffer(uniform),
                            BindingResource::buffer(lights),
                            BindingResource::buffer(grid_b),
                            BindingResource::buffer(list_b),
                            BindingResource::buffer(counter_b),
                            BindingResource::buffer(capture_buffer),
                        ],
                    );
                    ctx.encoder.dispatch(groups, 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );

        // 2. Shadow maps.
        for (name, pass_name, frame) in [
            (CASCADE_SHADOWS, "lighting.shadow_cascades", cascade_job),
            (LOCAL_SHADOWS, "lighting.shadow_local", local_job),
        ] {
            if let Some(frame) = frame {
                add_shadow_passes(graph, name, pass_name, frame);
            }
        }
        let cascade_view = state.cascades.filter(|_| !cascades.is_empty());
        let local_view = state.local.filter(|_| !local.is_empty());
        let shadow_arrays = (cascade_view, local_view);

        // 3. Linear depth.
        graph.create_texture(LINEAR_DEPTH, view.render_desc(Format::R32Float));
        let timer = self.timer.clone();
        graph.add_pass(
            "lighting.prepare",
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let inputs = sampled(pass, &[GBUFFER_DEPTH]);
                let target = target(pass, LINEAR_DEPTH);
                Box::new(move |ctx| {
                    let (Some(target), Some(resources)) = (target, resolve(ctx, &inputs)) else {
                        return;
                    };
                    let stamps = timer.pass(ctx.pass_name());
                    draw_fullscreen(
                        ctx,
                        target,
                        gpu.prepare,
                        view_layout,
                        &[(1, gpu.prepare_layout, resources)],
                        stamps,
                    );
                })
            },
        );

        let denoise = ao_on || gi_screen || ssr_on;
        if denoise {
            graph.history_texture(view.id, DEPTH_HISTORY, view.render_desc(Format::R32Float));
        }

        // 4. GTAO.
        if ao_on {
            graph.create_texture(AO_RAW, view.render_desc(Format::Rgba16Float));
            let timer = self.timer.clone();
            graph.add_pass(
                "lighting.gtao",
                InsertionPoint::Lighting,
                PassKind::Raster,
                move |pass| {
                    let inputs = sampled(pass, &[LINEAR_DEPTH, GBUFFER_NORMAL]);
                    let target = target(pass, AO_RAW);
                    Box::new(move |ctx| {
                        let (Some(target), Some(resources)) = (target, resolve(ctx, &inputs))
                        else {
                            return;
                        };
                        let stamps = timer.pass(ctx.pass_name());
                        draw_fullscreen(
                            ctx,
                            target,
                            gpu.gtao,
                            view_layout,
                            &[
                                (1, gpu.tex2_layout, resources),
                                (
                                    2,
                                    gpu.uniform_layout,
                                    vec![BindingResource::buffer(uniform)],
                                ),
                            ],
                            stamps,
                        );
                    })
                },
            );
            self.denoiser.add_passes(
                view,
                graph,
                ctx,
                &DenoiseInputs {
                    signal: DenoiseSignal::Ao,
                    noisy: AO_RAW,
                    output: AO,
                    spatial_passes: settings.denoise_passes.min(2),
                    min_blend: 0.2,
                    timer: Some(&self.timer),
                },
            );
        }

        // Last frame's lit HDR, which SSGI, SSR and SDF GI's screen probes read.
        let hdr_history = (gi_screen || ssr_on || sdf_view).then(|| {
            graph.history_texture(view.id, HDR_HISTORY, view.render_desc(Format::Rgba16Float))
        });

        // SDF GI's screen probes (LGT-40), in the view the caches follow.
        let probes_ran = Self::screen_probe_passes(
            self.gi_view,
            &self.shared,
            &self.timer,
            device,
            ctx.shaders,
            graph,
            view,
            ctx.frame,
            hdr_history.map(|h| h.previous),
            if sdf_view {
                debug.screen_probe_debug()
            } else {
                ScreenProbeDebug::Off
            },
        )?;
        // The resolve reads the probes' output; a frame they could not run (no scene on the
        // GPU yet) takes the fallback alone.
        let sdf_read = sdf_view && probes_ran;
        if sdf_view && !probes_ran {
            // The flags are the uniform's fourth word.
            let fallback = flags & !(262_144 | 524_288);
            device.write_buffer(uniform, 12, &fallback.to_le_bytes())?;
        }
        {
            let mut s = self.shared.lock();
            if s.sdf_views_frame != ctx.frame {
                s.sdf_views_frame = ctx.frame;
                s.sdf_views = 0;
            }
            s.sdf_views += u32::from(sdf_read);
        }

        // 5. Screen-space GI.
        if let Some(hdr_history) = hdr_history.filter(|_| gi_screen) {
            graph.create_texture(GI_RAW, view.render_desc(Format::Rgba16Float));
            let timer = self.timer.clone();
            graph.add_pass(
                "lighting.ssgi",
                InsertionPoint::Lighting,
                PassKind::Raster,
                move |pass| {
                    let mut inputs = sampled(pass, &[LINEAR_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]);
                    inputs.push(Some(
                        pass.read_texture(hdr_history.previous, TextureRead::Sampled),
                    ));
                    let target = target(pass, GI_RAW);
                    Box::new(move |ctx| {
                        let valid = ctx.resources.history_valid(hdr_history.previous);
                        let flag = if valid { 1.0 } else { 0.0 };
                        ctx.encoder.update_buffer(
                            pass_params,
                            0,
                            &f32_bytes(&[flag, 0.0, 0.0, 0.0]),
                        );
                        let (Some(target), Some(resources)) = (target, resolve(ctx, &inputs))
                        else {
                            return;
                        };
                        let stamps = timer.pass(ctx.pass_name());
                        draw_fullscreen(
                            ctx,
                            target,
                            gpu.ssgi,
                            view_layout,
                            &[
                                (1, gpu.tex4_layout, resources),
                                (
                                    2,
                                    gpu.ssgi_layout,
                                    vec![
                                        BindingResource::buffer(uniform),
                                        BindingResource::buffer(probes_buffer),
                                        BindingResource::Buffer {
                                            buffer: pass_params,
                                            offset: 0,
                                            size: Some(16),
                                        },
                                        BindingResource::Texture(sky_cube),
                                        BindingResource::Sampler(gpu.ltc_sampler),
                                        BindingResource::buffer(capture_buffer),
                                        BindingResource::Texture(capture_cubes),
                                    ],
                                ),
                            ],
                            stamps,
                        );
                    })
                },
            );
            self.denoiser.add_passes(
                view,
                graph,
                ctx,
                &DenoiseInputs {
                    signal: DenoiseSignal::DiffuseIndirect,
                    noisy: GI_RAW,
                    output: DIFFUSE_INDIRECT,
                    spatial_passes: settings.denoise_passes,
                    min_blend: 0.1,
                    timer: Some(&self.timer),
                },
            );
        }

        // 6. Screen-space reflections.
        if let Some(hdr_history) = hdr_history.filter(|_| ssr_on) {
            graph.create_texture(SSR_TRACE, view.render_desc(Format::Rgba16Float));
            add_ssr_pass(
                graph,
                SsrPass {
                    pipeline: gpu.ssr,
                    view_layout,
                    textures_layout: gpu.tex4_layout,
                    data_layout: gpu.ssr_layout,
                    uniform,
                    probes: probes_buffer,
                    pass_params,
                    sky_cube,
                    sampler: gpu.ltc_sampler,
                    captures: capture_buffer,
                    capture_cubes,
                },
                hdr_history,
                self.timer.clone(),
            );
            self.denoiser.add_passes(
                view,
                graph,
                ctx,
                &DenoiseInputs {
                    signal: DenoiseSignal::Specular,
                    noisy: SSR_TRACE,
                    output: REFLECTIONS,
                    spatial_passes: 0,
                    min_blend: 0.1,
                    timer: Some(&self.timer),
                },
            );
        }

        // 7. The resolve.
        graph.create_texture(GI_SOURCE, view.render_desc(Format::Rgba16Float));
        let timer = self.timer.clone();
        let dummy = gpu.dummy_color;
        let cascade_view = cascade_view
            .map(|a| a.view)
            .unwrap_or(gpu.dummy_shadow.view);
        let local_view = local_view.map(|a| a.view).unwrap_or(gpu.dummy_shadow.view);
        graph.add_pass(
            "lighting.resolve",
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let inputs = sampled(
                    pass,
                    &[
                        GBUFFER_ALBEDO,
                        GBUFFER_NORMAL,
                        GBUFFER_EMISSIVE,
                        LINEAR_DEPTH,
                    ],
                );
                let ao = if ao_on { sampled(pass, &[AO])[0] } else { None };
                let gi = if gi_screen {
                    sampled(pass, &[DIFFUSE_INDIRECT])[0]
                } else if sdf_read {
                    sampled(pass, &[SCREEN_PROBE_DIFFUSE])[0]
                } else {
                    None
                };
                let reflections = if ssr_on {
                    sampled(pass, &[REFLECTIONS])[0]
                } else {
                    None
                };
                let lightmap_target = if lightmap_drawn.is_some() {
                    sampled(pass, &[LIGHTMAP_TARGET])[0]
                } else {
                    None
                };
                for name in [CASCADE_SHADOWS, LOCAL_SHADOWS] {
                    if let Some(t) = pass.texture(name) {
                        pass.read_texture(t, TextureRead::Sampled);
                    }
                }
                let model_reads: Vec<Option<GraphTexture>> = model_names
                    .iter()
                    .map(|name| {
                        pass.texture(name)
                            .map(|t| pass.read_texture(t, TextureRead::Sampled))
                    })
                    .collect();
                let mut buffer = |name: &str| {
                    pass.buffer(name)
                        .map(|b| pass.read_buffer(b, BufferRead::Storage))
                };
                let lights = buffer(LIGHT_BUFFER);
                let grid_b = buffer(FROXEL_GRID);
                let list_b = buffer(FROXEL_LIGHTS);
                let target = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store));
                let gi_target = pass
                    .texture(GI_SOURCE)
                    .map(|t| pass.color_target(1, t, LoadOp::Clear([0.0; 4]), StoreOp::Store));
                Box::new(move |ctx| {
                    let (Some(target), Some(gi_target), Some(mut textures)) =
                        (target, gi_target, resolve(ctx, &inputs))
                    else {
                        return;
                    };
                    for (wanted, t) in [
                        (ao_on, ao),
                        (gi_screen || sdf_read, gi),
                        (ssr_on, reflections),
                    ] {
                        let texture = if wanted {
                            t.and_then(|t| ctx.texture(t))
                        } else {
                            None
                        };
                        textures.push(BindingResource::Texture(texture.unwrap_or(dummy)));
                    }
                    textures.push(BindingResource::Texture(
                        lightmap_target
                            .and_then(|t| ctx.texture(t))
                            .unwrap_or(gpu.lightmap.no_target),
                    ));
                    let (Some(lights), Some(grid_b), Some(list_b)) = (
                        lights.and_then(|b| ctx.buffer(b)),
                        grid_b.and_then(|b| ctx.buffer(b)),
                        list_b.and_then(|b| ctx.buffer(b)),
                    ) else {
                        return;
                    };
                    let mut group3 = vec![
                        BindingResource::View(cascade_view),
                        BindingResource::View(local_view),
                        BindingResource::Sampler(gpu.sampler),
                        BindingResource::Texture(gpu.ltc[0]),
                        BindingResource::Texture(gpu.ltc[1]),
                        BindingResource::Sampler(gpu.ltc_sampler),
                        BindingResource::Texture(occlusion),
                        BindingResource::Texture(sky_cube),
                    ];
                    group3.extend(model_reads.iter().map(|t| {
                        BindingResource::Texture(
                            t.and_then(|t| ctx.texture(t)).unwrap_or(gpu.model_fallback),
                        )
                    }));
                    let stamps = timer.pass(ctx.pass_name());
                    draw_fullscreen_targets(
                        ctx,
                        &[target, gi_target],
                        gpu.resolve[usize::from(lean_view)],
                        view_layout,
                        &[
                            (1, gpu.resolve_tex_layout, textures),
                            (
                                2,
                                gpu.data_layout,
                                vec![
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(lights),
                                    BindingResource::buffer(grid_b),
                                    BindingResource::buffer(list_b),
                                    BindingResource::buffer(layers_buffer),
                                    BindingResource::buffer(slot_buffer),
                                    BindingResource::buffer(probes_buffer),
                                    BindingResource::buffer(channels_buffer),
                                    BindingResource::buffer(capture_buffer),
                                    BindingResource::Texture(capture_cubes),
                                ],
                            ),
                            (3, gpu.shadow_layout, group3),
                        ],
                        stamps,
                    );
                })
            },
        );

        // 7b. The lighting volume (LGT-16): a transient that forward passes read by name, so
        // the pass is culled with it in a view where nothing reads it.
        let volume_grid = settings
            .volume
            .then(|| VolumeGrid::for_grid(&config, &grid, settings.volume_detail));
        if let Some(volume_grid) = volume_grid {
            let forward_volume = volume_grid.forward(&config, orthographic);
            let (tw, th, tl) = forward_volume.texture_size();
            device.write_buffer(state.volume, 0, &forward_volume.to_bytes())?;
            let dims = [
                volume_grid.dims[0],
                volume_grid.dims[1],
                volume_grid.dims[2],
                volume_grid.detail,
            ];
            let dims_bytes: Vec<u8> = dims.iter().flat_map(|v| v.to_le_bytes()).collect();
            device.write_buffer(state.volume_dims, 0, &dims_bytes)?;
            graph.import_buffer(FORWARD_VOLUME, state.volume, AccessScope::UNIFORM);
            let mut desc = GraphTextureDesc::new(tw, th, Format::Rgba16Float);
            desc.layers = tl as u16;
            graph.create_texture(FORWARD_LIGHTING_VOLUME, desc);
            self.shared
                .lock()
                .volumes
                .insert(view.id, (volume_grid, forward_volume));
            let volume_dims = state.volume_dims;
            let timer = self.timer.clone();
            let groups = [
                (volume_grid.dims[0] * volume_grid.dims[1]).div_ceil(64),
                volume_grid.dims[2],
            ];
            graph.add_pass(
                VOLUME_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: true },
                move |pass| {
                    let mut buffer = |name: &str| {
                        pass.buffer(name)
                            .map(|b| pass.read_buffer(b, BufferRead::Storage))
                    };
                    let lights = buffer(LIGHT_BUFFER);
                    let grid_b = buffer(FROXEL_GRID);
                    let list_b = buffer(FROXEL_LIGHTS);
                    for name in [CASCADE_SHADOWS, LOCAL_SHADOWS] {
                        if let Some(t) = pass.texture(name) {
                            pass.read_texture(t, TextureRead::Sampled);
                        }
                    }
                    let out = pass
                        .texture(FORWARD_LIGHTING_VOLUME)
                        .map(|t| pass.write_texture(t, TextureWrite::Storage));
                    Box::new(move |ctx| {
                        let (Some(lights), Some(grid_b), Some(list_b), Some(out), Some(view)) = (
                            lights.and_then(|b| ctx.buffer(b)),
                            grid_b.and_then(|b| ctx.buffer(b)),
                            list_b.and_then(|b| ctx.buffer(b)),
                            out.and_then(|t| ctx.texture(t)),
                            ctx.view_uniforms(),
                        ) else {
                            return;
                        };
                        let timestamps = timer.pass(ctx.pass_name());
                        ctx.encoder.begin_compute_pass(&ComputePassDesc {
                            label: ctx.pass_name().into(),
                            timestamps,
                        });
                        ctx.encoder.set_pipeline(gpu.volume);
                        ctx.bind_sequential(
                            0,
                            "lighting.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.bind_sequential(
                            1,
                            "lighting.volume_data",
                            gpu.volume_data_layout,
                            [
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(lights),
                                BindingResource::buffer(grid_b),
                                BindingResource::buffer(list_b),
                                BindingResource::buffer(layers_buffer),
                                BindingResource::buffer(slot_buffer),
                                BindingResource::buffer(probes_buffer),
                                BindingResource::buffer(volume_dims),
                            ],
                        );
                        ctx.bind_sequential(
                            2,
                            "lighting.volume_maps",
                            gpu.volume_maps_layout,
                            [
                                BindingResource::View(cascade_view),
                                BindingResource::View(local_view),
                                BindingResource::Sampler(gpu.sampler),
                                BindingResource::Texture(occlusion),
                                BindingResource::Texture(out),
                            ],
                        );
                        ctx.encoder.dispatch(groups[0], groups[1], 1);
                        ctx.encoder.end_compute_pass();
                    })
                },
            );
        } else {
            self.shared.lock().volumes.remove(&view.id);
        }

        // 8. Histories for next frame.
        let mut copies = Vec::new();
        if hdr_history.is_some() {
            copies.push((
                "lighting.hdr_history",
                GI_SOURCE,
                format!("{HDR_HISTORY}.current"),
            ));
        }
        if denoise {
            copies.push((
                "lighting.depth_history",
                LINEAR_DEPTH,
                format!("{DEPTH_HISTORY}.current"),
            ));
        }
        for (pass_name, from, to) in copies {
            graph.add_pass(
                pass_name,
                InsertionPoint::Lighting,
                PassKind::Copy,
                move |pass| {
                    let src = pass
                        .texture(from)
                        .map(|t| pass.read_texture(t, TextureRead::Copy));
                    let dst = pass
                        .texture(&to)
                        .map(|t| pass.write_texture(t, TextureWrite::Copy));
                    Box::new(move |ctx| {
                        if let (Some(src), Some(dst)) = (
                            src.and_then(|t| ctx.texture(t)),
                            dst.and_then(|t| ctx.texture(t)),
                        ) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    })
                },
            );
        }

        // 9. Captures for readback.
        if !captures.is_empty() {
            let mut targets = Vec::new();
            {
                let mut s = self.shared.lock();
                for name in &captures {
                    // The shadow maps are imported, so their description is the array's.
                    let array = match name.as_str() {
                        CASCADE_SHADOWS => shadow_arrays.0,
                        LOCAL_SHADOWS => shadow_arrays.1,
                        _ => None,
                    };
                    let imported = array.map(|a| GraphTextureDesc {
                        layers: a.layers as u16,
                        ..GraphTextureDesc::new(a.res, a.res, Format::Depth32Float)
                    });
                    let Some(desc) = graph
                        .texture(name)
                        .and_then(|t| graph.texture_desc(t).or(imported))
                    else {
                        continue;
                    };
                    // Depth with a stencil cannot be read back; plain depth (the shadow maps) can.
                    if desc.format.is_depth() && desc.format != Format::Depth32Float {
                        continue;
                    }
                    // The rectangle drawn this frame, not the allocation (POST-18).
                    let [cw, ch] = desc.drawn_size();
                    let desc = GraphTextureDesc {
                        width: cw,
                        height: ch,
                        mips: 1,
                        viewport: None,
                        ..desc
                    };
                    let key = (view.id, name.clone());
                    let existing = s.captured.get(&key).copied();
                    let texture = match existing {
                        Some((t, d)) if d == desc => t,
                        other => {
                            if let Some((t, _)) = other {
                                device.destroy_texture(t);
                            }
                            let t = device.create_texture(
                                &TextureDesc::d2(
                                    format!("lighting.capture.{name}"),
                                    desc.width,
                                    desc.height,
                                    desc.format,
                                    TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                                )
                                .with_layers(desc.layers.max(1)),
                            )?;
                            s.captured.insert(key, (t, desc));
                            t
                        }
                    };
                    targets.push((
                        name.clone(),
                        texture,
                        desc.width,
                        desc.height,
                        desc.layers.max(1) as u32,
                    ));
                }
            }
            graph.add_pass(
                "lighting.capture",
                InsertionPoint::PostOpaque,
                PassKind::Copy,
                move |pass| {
                    pass.side_effect();
                    let copies: Vec<_> = targets
                        .into_iter()
                        .map(|(name, dst, w, h, layers)| {
                            let src = pass
                                .texture(&name)
                                .map(|t| pass.read_texture(t, TextureRead::Copy));
                            (src, dst, w, h, layers)
                        })
                        .collect();
                    Box::new(move |ctx| {
                        for (src, dst, w, h, layers) in copies {
                            if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                                let mut region = TextureRegion::full(w, h);
                                region.extent[2] = layers;
                                ctx.encoder.copy_texture(src, &region, dst, &region);
                            }
                        }
                    })
                },
            );
        }

        // 9b. A run-time capture's face into its staging cube, and its prefilter after the last.
        if let Some(f) = capture_face {
            self.add_capture_face(device, ctx.shaders, graph, view, &f, ctx.frame)?;
        }

        // 10. Timestamps.
        if self.timer.enabled() {
            let timer = self.timer.clone();
            graph.add_pass(
                "lighting.timestamps",
                InsertionPoint::PostOpaque,
                PassKind::Copy,
                move |pass| {
                    pass.side_effect();
                    Box::new(move |ctx| timer.resolve(ctx.encoder))
                },
            );
        }
        Ok(())
    }
}

/// One shadow array's passes: the still casters that changed into the kept layers, those layers
/// into the maps (LGT-60), then the maps' own draws. Nothing is kept without
/// `r.shadow.keep_still`: one pass draws every map from a clear.
fn add_shadow_passes(
    graph: &mut RenderGraph,
    name: &'static str,
    pass_name: &'static str,
    frame: ShadowFrame,
) {
    let ShadowFrame { array, job, keep } = frame;
    let mut recorded = None;
    let mut over = false;
    match keep {
        None => {
            graph.import_texture(name, array.texture, TextureState::Undefined);
        }
        Some(keep) => {
            let state = |held| {
                if keep.fresh {
                    TextureState::Undefined
                } else {
                    held
                }
            };
            // Both arrays outlive the frame, in the states the next one finds them in.
            let live = graph.import_texture(name, array.texture, state(TextureState::ShaderRead));
            graph.export_texture(live, TextureState::ShaderRead);
            let still_name = format!("{name}_still");
            let still = graph.import_texture(
                &still_name,
                keep.array.texture,
                state(TextureState::CopySrc),
            );
            graph.export_texture(still, TextureState::CopySrc);
            let load = if keep.fresh {
                LoadOp::Clear(0.0)
            } else {
                LoadOp::Load
            };
            over = !keep.fresh || !keep.copies.is_empty();
            if !keep.job.layers.is_empty() {
                let (job, recorded) = (keep.job, keep.recorded.clone());
                graph.add_pass(
                    &format!("{pass_name}_still"),
                    InsertionPoint::VisibilityBuffer,
                    PassKind::Raster,
                    move |pass| {
                        pass.depth_target(still, load, StoreOp::Store);
                        Box::new(move |ctx| {
                            recorded.store(true, Ordering::Relaxed);
                            job.record(ctx);
                        })
                    },
                );
            }
            if !keep.copies.is_empty() {
                let (copies, recorded) = (keep.copies, keep.recorded.clone());
                let (from, to, res) = (keep.array.texture, array.texture, array.res);
                graph.add_pass(
                    &format!("{pass_name}_copy"),
                    InsertionPoint::VisibilityBuffer,
                    PassKind::Copy,
                    move |pass| {
                        let still = pass.latest(still);
                        pass.read_texture(still, TextureRead::Copy);
                        pass.write_texture(live, TextureWrite::Copy);
                        Box::new(move |ctx| {
                            recorded.store(true, Ordering::Relaxed);
                            for layer in &copies {
                                let mut region = TextureRegion::full(res, res);
                                region.origin[2] = *layer;
                                ctx.encoder.copy_texture(from, &region, to, &region);
                            }
                        })
                    },
                );
            }
            recorded = Some(keep.recorded);
        }
    }
    if job.layers.is_empty() {
        return;
    }
    graph.add_pass(
        pass_name,
        InsertionPoint::VisibilityBuffer,
        PassKind::Raster,
        move |pass| {
            if let Some(t) = pass.texture(name) {
                if over {
                    let t = pass.latest(t);
                    pass.depth_target(t, LoadOp::Load, StoreOp::Store);
                } else {
                    pass.write_texture(t, TextureWrite::DepthTarget);
                }
            }
            // Graph buffers other features' casters draw from, such as the skinned vertices
            // characters cast with (CHAR-21): read after their writer.
            for read in job.feature_reads() {
                if let Some(b) = pass.buffer(read) {
                    pass.read_buffer(b, BufferRead::Vertex);
                }
            }
            Box::new(move |ctx| {
                if let Some(recorded) = &recorded {
                    recorded.store(true, Ordering::Relaxed);
                }
                job.record(ctx);
            })
        },
    );
}

/// Declares `name` as the pass's cleared colour target.
/// `casters`' draws in every map (`planes`, with each map's light in `lights`: `None` for a
/// cascade). Under `r.shadow.method = baked` a map leaves out the casters a lightmap baked for
/// its light (LGT-21); the second value counts those it left out that were in the map.
fn caster_draws(
    casters: &[Caster],
    planes: &[[[f32; 4]; 6]],
    lights: &[Option<u32>],
    lightmaps: &LightmapFrame,
    args: &mut Vec<u8>,
    visible: &mut Vec<u8>,
) -> (Vec<crate::shadow::LayerDraws>, u32) {
    if lightmaps.baked.is_empty() {
        return (build_caster_draws(casters, planes, args, visible), 0);
    }
    let mut out = 0;
    let draws = planes
        .iter()
        .zip(lights)
        .map(|(map, light)| {
            let (kept, left): (Vec<Caster>, Vec<Caster>) = casters
                .iter()
                .partition(|c| lightmaps.casts(c.slot, *light));
            out += left
                .iter()
                .filter(|c| crate::shadow::sphere_in_frustum(map, c.center, c.radius))
                .count() as u32;
            build_caster_draws(&kept, std::slice::from_ref(map), args, visible)
                .pop()
                .unwrap_or_default()
        })
        .collect();
    (draws, out)
}

pub(crate) fn target(pass: &mut euc_renderer::PassBuilder<'_>, name: &str) -> Option<GraphTexture> {
    pass.texture(name)
        .map(|t| pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store))
}

/// The lights an emissive-mesh light's parts make this frame: posed by its instance's transform
/// (scale and mirroring included) and lit by its emission (material plus override) times
/// `scale`. None when the instance is gone, hidden or dark.
fn emitter_lights(
    scene: &euc_renderer::GpuScene,
    emitter: &Emitter,
    light: &EmissiveMeshLight,
    origin: euc_math::WorldPos,
) -> Vec<LightDesc> {
    let id = light.instance;
    let (Some(flags), Some(m)) = (scene.flags(id), scene.transform(id)) else {
        return Vec::new();
    };
    if flags & euc_renderer::FLAG_HIDDEN != 0 {
        return Vec::new();
    }
    let material = scene
        .material_of(id)
        .and_then(|mat| scene.material(mat))
        .map_or([0.0; 3], |p| p.emissive);
    let extra = scene.overrides(id).map_or([0.0; 3], |o| o.emissive);
    let radiance: [f32; 3] = [0, 1, 2].map(|i| (material[i] + extra[i]) * light.scale[i]);
    if radiance.iter().all(|c| *c <= 0.0) {
        return Vec::new();
    }
    let nits = crate::units::luminance(radiance.map(|c| c.max(0.0)));
    if nits <= 0.0 {
        return Vec::new();
    }
    let color = radiance.map(|c| c.max(0.0) / nits);
    let (x, y, z) = (
        m.transform_vector(Vec3::X),
        m.transform_vector(Vec3::Y),
        m.transform_vector(Vec3::Z),
    );
    let mirrored = x.dot(y.cross(z)) < 0.0;
    emitter
        .parts
        .iter()
        .map(|part| {
            let mut desc = match *part {
                EmitterPart::Quad {
                    center,
                    half_u,
                    half_v,
                } => {
                    let (mut u, mut v) = (m.transform_vector(half_u), m.transform_vector(half_v));
                    if mirrored {
                        std::mem::swap(&mut u, &mut v);
                    }
                    LightDesc::quad(
                        origin.offset(m.transform_point(center)),
                        u,
                        v,
                        nits,
                        light.range_m,
                    )
                }
                EmitterPart::Triangle { a, edge1, edge2 } => {
                    let (mut e1, mut e2) = (m.transform_vector(edge1), m.transform_vector(edge2));
                    if mirrored {
                        std::mem::swap(&mut e1, &mut e2);
                    }
                    LightDesc::triangle(
                        origin.offset(m.transform_point(a)),
                        e1,
                        e2,
                        nits,
                        light.range_m,
                    )
                }
            };
            desc.color = color;
            desc.two_sided = emitter.two_sided;
            desc.emitter_drawn = true;
            desc.casts_shadows = false;
            desc
        })
        .collect()
}
