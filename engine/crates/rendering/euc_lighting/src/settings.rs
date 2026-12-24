//! The lighting settings the feature reads, by key, from `lighting-gi.settings.ron`.

use euc_reflect::settings::SettingValue;
use euc_renderer::QualityTier;

use crate::shadow_keep::KeepSettings;

pub const GI_METHOD: &str = "r.gi.method";
pub const SHADOW_METHOD: &str = "r.shadow.method";
pub const AO_METHOD: &str = "r.gi.ao";
pub const MAX_PER_FROXEL: &str = "r.light.max_per_froxel";
pub const SHADOW_RESOLUTION: &str = "r.shadow.resolution";
pub const SHADOW_CASCADES: &str = "r.shadow.cascades";
pub const SHADOW_DISTANCE: &str = "r.shadow.distance_m";
pub const PCF_SAMPLES: &str = "r.shadow.pcf_samples";
pub const LOCAL_RESOLUTION: &str = "r.shadow.local_resolution";
pub const MAX_LOCAL_LIGHTS: &str = "r.shadow.max_local_lights";
pub const KEEP_STILL: &str = "r.shadow.keep_still";
pub const KEEP_MARGIN: &str = "r.shadow.keep_margin";
pub const KEEP_AFTER: &str = "r.shadow.keep_after_frames";
pub const KEEP_SUN: &str = "r.shadow.keep_sun_deg";
pub const AO_DIRECTIONS: &str = "r.gi.ao_directions";
pub const AO_STEPS: &str = "r.gi.ao_steps";
pub const AO_RADIUS: &str = "r.gi.ao_radius_m";
pub const SCREEN_RAYS: &str = "r.gi.screen_rays";
pub const SCREEN_STEPS: &str = "r.gi.screen_steps";
pub const DENOISE_PASSES: &str = "r.gi.denoise_passes";
pub const REFLECTION_METHOD: &str = "r.gi.reflections";
pub const SSR_STEPS: &str = "r.gi.ssr_steps";
pub const SSR_MAX_ROUGHNESS: &str = "r.gi.ssr_max_roughness";
pub const CONTACT_SHADOWS: &str = "r.shadow.contact";
pub const CONTACT_LENGTH: &str = "r.shadow.contact_length_m";
pub const CONTACT_STEPS: &str = "r.shadow.contact_steps";
pub const AREA_SHADING: &str = "r.light.area_shading";
pub const EMISSIVE_MESHES: &str = "r.light.emissive_meshes";
pub const VOLUME: &str = "r.light.volume";
pub const VOLUME_DETAIL: &str = "r.light.volume_detail";
pub const REFLECTION_CAPTURES: &str = "r.gi.reflection_captures";
pub const CAPTURE_SLOTS: &str = "r.gi.capture_slots";
pub const CAPTURES_PER_VIEW: &str = "r.gi.captures_per_view";
pub const CAPTURE_ROUGHNESS_CORRECTION: &str = "r.gi.capture_roughness_correction";
pub const CAPTURE_FROXEL_LISTS: &str = "r.gi.capture_froxel_lists";
pub const RUNTIME_CAPTURES: &str = "r.gi.runtime_captures";
pub const CAPTURE_FACES_PER_FRAME: &str = "r.gi.capture_faces_per_frame";
pub const CAPTURE_RELIGHT_DEG: &str = "r.gi.capture_relight_deg";
pub const CAPTURE_BC6H: &str = "r.gi.capture_bc6h";
pub const CAPTURE_BC6H_TWO_REGION: &str = "r.gi.capture_bc6h_two_region";
pub const RELIT_CAPTURES: &str = "r.gi.relit_captures";
pub const TIME_KEY_BLEND: &str = "r.gi.time_key_blend";
pub const TIME_KEY_HYSTERESIS: &str = "r.gi.time_key_hysteresis_deg";
pub const PROBE_BLEND_STEP: &str = "r.gi.probe_blend_step";
pub const PROBE_PAGE_SEAMS: &str = "r.gi.probe_page_seams";
pub const STREAM_KEY_READS: &str = "r.gi.stream_key_reads";
pub const CAPTURE_STREAM_READS: &str = "r.gi.capture_stream_reads";
pub const CAPTURE_STREAM_HYSTERESIS: &str = "r.gi.capture_stream_hysteresis_m";
pub const SURFACE_CACHE_BUDGET: &str = "r.gi.surface_cache_budget";
pub const SURFACE_CACHE_UPDATE_TEXELS: &str = "r.gi.surface_cache_update_texels";
pub const SURFACE_CACHE_LOD_BIAS: &str = "r.gi.surface_cache_lod_bias";
pub const SURFACE_CACHE_BOUNCE_RAYS: &str = "r.gi.surface_cache_bounce_rays";
pub const SURFACE_CACHE_CAPTURES: &str = "r.gi.surface_cache_captures";
pub const SURFACE_CACHE_LOD_DISTANCE: &str = "r.gi.surface_cache_lod_distance_m";
pub const SDF_CLIPMAP_RESOLUTION: &str = "r.gi.sdf_clipmap_resolution";
pub const SDF_CLIPMAP_VOXEL: &str = "r.gi.sdf_clipmap_voxel_m";
pub const SDF_CLIPMAP_UPDATE_CELLS: &str = "r.gi.sdf_clipmap_update_cells";
pub const RADIANCE_CACHE_PROBES: &str = "r.gi.radiance_cache_probes";
pub const RADIANCE_CACHE_SPACING: &str = "r.gi.radiance_cache_spacing_m";
pub const RADIANCE_CACHE_UPDATE_PROBES: &str = "r.gi.radiance_cache_update_probes";
pub const PROBE_SPACING: &str = "r.gi.probe_spacing";
pub const RAYS_PER_PROBE: &str = "r.gi.rays_per_probe";
pub const SCREEN_PROBE_GTAO: &str = "r.gi.screen_probe_gtao";
pub const GI_DEBUG_VIEW: &str = "r.gi.debug_view";

/// Every key [`LightingSettings::apply`] understands.
pub const KEYS: &[&str] = &[
    GI_METHOD,
    SHADOW_METHOD,
    AO_METHOD,
    MAX_PER_FROXEL,
    SHADOW_RESOLUTION,
    SHADOW_CASCADES,
    SHADOW_DISTANCE,
    PCF_SAMPLES,
    LOCAL_RESOLUTION,
    MAX_LOCAL_LIGHTS,
    KEEP_STILL,
    KEEP_MARGIN,
    KEEP_AFTER,
    KEEP_SUN,
    AO_DIRECTIONS,
    AO_STEPS,
    AO_RADIUS,
    SCREEN_RAYS,
    SCREEN_STEPS,
    DENOISE_PASSES,
    REFLECTION_METHOD,
    SSR_STEPS,
    SSR_MAX_ROUGHNESS,
    CONTACT_SHADOWS,
    CONTACT_LENGTH,
    CONTACT_STEPS,
    AREA_SHADING,
    EMISSIVE_MESHES,
    VOLUME,
    VOLUME_DETAIL,
    REFLECTION_CAPTURES,
    CAPTURE_SLOTS,
    CAPTURES_PER_VIEW,
    CAPTURE_ROUGHNESS_CORRECTION,
    CAPTURE_FROXEL_LISTS,
    RUNTIME_CAPTURES,
    CAPTURE_FACES_PER_FRAME,
    CAPTURE_RELIGHT_DEG,
    CAPTURE_BC6H,
    CAPTURE_BC6H_TWO_REGION,
    RELIT_CAPTURES,
    TIME_KEY_BLEND,
    TIME_KEY_HYSTERESIS,
    PROBE_BLEND_STEP,
    PROBE_PAGE_SEAMS,
    STREAM_KEY_READS,
    CAPTURE_STREAM_READS,
    CAPTURE_STREAM_HYSTERESIS,
    SURFACE_CACHE_BUDGET,
    SURFACE_CACHE_UPDATE_TEXELS,
    SURFACE_CACHE_LOD_BIAS,
    SURFACE_CACHE_BOUNCE_RAYS,
    SURFACE_CACHE_CAPTURES,
    SURFACE_CACHE_LOD_DISTANCE,
    SDF_CLIPMAP_RESOLUTION,
    SDF_CLIPMAP_VOXEL,
    SDF_CLIPMAP_UPDATE_CELLS,
    RADIANCE_CACHE_PROBES,
    RADIANCE_CACHE_SPACING,
    RADIANCE_CACHE_UPDATE_PROBES,
    PROBE_SPACING,
    RAYS_PER_PROBE,
    SCREEN_PROBE_GTAO,
    GI_DEBUG_VIEW,
];

/// How diffuse indirect light is found (`r.gi.method`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GiMethod {
    /// The probe volume, or the sky light where there is none.
    Baked,
    /// Screen-space rays, falling back to the probes on a miss.
    #[default]
    Screen,
    /// SDF GI (LGT-41): the screen probes' diffuse indirect light in the view the GI caches
    /// follow, blended to the baked fallback where they do not serve a pixel. Any other view,
    /// and a frame with no GI instances, runs as [`GiMethod::Screen`].
    Sdf,
}

impl GiMethod {
    /// Parses `r.gi.method`. `hwrt` runs as [`GiMethod::Sdf`] until LGT-10 builds hardware
    /// tracing; `path_traced`, not built yet, runs as [`GiMethod::Screen`].
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "baked" => Some(GiMethod::Baked),
            "screen" | "path_traced" => Some(GiMethod::Screen),
            "sdf" | "hwrt" => Some(GiMethod::Sdf),
            _ => None,
        }
    }
}

/// A lighting debug view chosen by setting (`r.gi.debug_view`). [`GiDebugView::Off`] leaves the
/// view to [`crate::LightingHandle::set_debug`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GiDebugView {
    #[default]
    Off,
    LightComplexity,
    /// The surface cache's radiance at each pixel (LGT-41).
    SurfaceCache,
    /// The radiance cache's light at each pixel in its normal's direction (LGT-41).
    RadianceProbes,
}

impl GiDebugView {
    /// Parses `r.gi.debug_view`. Views not built yet (`shadow_pages`, `hit_types`,
    /// `denoiser_history`) show nothing.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" | "shadow_pages" | "hit_types" | "denoiser_history" => Some(GiDebugView::Off),
            "light_complexity" => Some(GiDebugView::LightComplexity),
            "surface_cache" => Some(GiDebugView::SurfaceCache),
            "radiance_probes" => Some(GiDebugView::RadianceProbes),
            _ => None,
        }
    }
}

/// Ambient occlusion (`r.gi.ao`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AoMethod {
    Off,
    /// GTAO; `from_gi`, not built yet, runs as this.
    #[default]
    Gtao,
}

impl AoMethod {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(AoMethod::Off),
            "gtao" | "from_gi" => Some(AoMethod::Gtao),
            _ => None,
        }
    }
}

/// Specular indirect light (`r.gi.reflections`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReflectionMethod {
    /// The probe volume, or the sky where there is none.
    Probes,
    /// Screen-space reflections, falling back to the probes; `hybrid` and `hwrt` run as this.
    #[default]
    Ssr,
}

impl ReflectionMethod {
    /// Parses `r.gi.reflections`. Methods not built yet (`hybrid`, `hwrt`) run as
    /// [`ReflectionMethod::Ssr`].
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "probes" => Some(ReflectionMethod::Probes),
            "ssr" | "hybrid" | "hwrt" => Some(ReflectionMethod::Ssr),
            _ => None,
        }
    }
}

/// How area lights shade (`r.light.area_shading`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AreaShading {
    /// Linearly transformed cosines: the emitter's shape and size, on diffuse and glossy
    /// surfaces alike.
    #[default]
    Ltc,
    /// A cosine-lobed point at the centre.
    Point,
}

impl AreaShading {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ltc" => Some(AreaShading::Ltc),
            "point" => Some(AreaShading::Point),
            _ => None,
        }
    }
}

/// How shadows are drawn (`r.shadow.method`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowMethod {
    /// Every caster in the shadow maps.
    Cascaded,
    /// Lightmapped surfaces take their shadows from static lights from the lightmap's shadow
    /// mask, and the maps of those lights hold only the casters no lightmap baked (LGT-21).
    Baked,
}

impl ShadowMethod {
    /// Parses `r.shadow.method`. Methods not built yet (`vsm`, `vsm_rt_sun`, `ray_traced`) run
    /// as [`ShadowMethod::Cascaded`].
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "baked" => Some(ShadowMethod::Baked),
            "cascaded" | "vsm" | "vsm_rt_sun" | "ray_traced" => Some(ShadowMethod::Cascaded),
            _ => None,
        }
    }
}

/// Everything the lighting feature reads from settings. Defaults are the High preset, as in the
/// settings file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightingSettings {
    pub gi_method: GiMethod,
    pub shadow_method: ShadowMethod,
    pub ao: AoMethod,
    pub max_per_froxel: u32,
    pub shadow_resolution: u32,
    pub cascades: u32,
    pub shadow_distance_m: f32,
    pub pcf_samples: u32,
    pub local_resolution: u32,
    pub max_local_lights: u32,
    /// Shadow maps keep their still casters and draw only what moves (LGT-60).
    pub keep_still: bool,
    /// How they keep them, while [`Self::keep_still`] is on.
    pub keep: KeepSettings,
    pub ao_directions: u32,
    pub ao_steps: u32,
    pub ao_radius_m: f32,
    pub screen_rays: u32,
    pub screen_steps: u32,
    pub denoise_passes: u32,
    pub reflections: ReflectionMethod,
    /// Depth samples along each screen-space reflection ray.
    pub ssr_steps: u32,
    /// Surfaces rougher than this take reflections from the probes only.
    pub ssr_max_roughness: f32,
    pub contact_shadows: bool,
    pub contact_length_m: f32,
    pub contact_steps: u32,
    pub area_shading: AreaShading,
    /// Emissive-mesh lights light their surroundings; off, they only glow.
    pub emissive_meshes: bool,
    /// Lighting publishes the lighting volume for forward passes (LGT-16).
    pub volume: bool,
    /// The volume's cells per froxel of the light grid along each axis, 1 to 4.
    pub volume_detail: u32,
    /// Reflections read the placed reflection captures (LGT-17).
    pub reflection_captures: bool,
    /// Cubes kept resident for captures, 2 to 256.
    pub capture_slots: u32,
    /// Most captures a view keeps resident for its froxel lists to index, 1 to 64 (LGT-26;
    /// LGT-17's most a view, walked by every pixel, was 16).
    pub captures_per_view: u32,
    /// Captures are read at the roughness corrected for the distance to their box wall
    /// (LGT-28).
    pub capture_roughness_correction: bool,
    /// A point reads the captures marked in its froxel rather than every capture of its view
    /// (LGT-26).
    pub capture_froxel_lists: bool,
    /// Run-time reflection captures are rendered and read (LGT-24); off, they are neither.
    pub runtime_captures: bool,
    /// Faces of run-time captures rendered a frame, 0 to 6 (0 pauses them).
    pub capture_faces_per_frame: u32,
    /// Degrees the sun turns before a run-time capture is rendered again, 0.1 to 45.
    pub capture_relight_deg: f32,
    /// Run-time captures are encoded to BC6H on the GPU, so the capture pool stays BC6H on a
    /// GPU with BC (LGT-32); off, the pool is halves while run-time captures are placed.
    pub capture_bc6h: bool,
    /// The GPU encoder also writes the ten two-region BC6H modes where they have less error, as
    /// the texture cook does (LGT-34); off, mode 11 only (LGT-32), cheaper to encode.
    pub capture_bc6h_two_region: bool,
    /// Baked captures with light terms are relit to the sun and the sky on the GPU when they
    /// change (LGT-31); off, they keep the light of their bake.
    pub relit_captures: bool,
    /// Baked probes and lightmaps of several time keys blend the two keys nearest the sun
    /// (LGT-36); off, they take the nearest key alone.
    pub time_key_blend: bool,
    /// Degrees a better pair of keys must be nearer the sun before it replaces the held pair,
    /// 0 to 10.
    pub time_key_hysteresis_deg: f32,
    /// How far the weight between two keys moves before the probes are blended again, 1/4096
    /// to 1/4.
    pub probe_blend_step: f32,
    /// Streamed cells' probes blend across the border with the neighbouring cell within half a
    /// spacing of it, so cells meet without a seam (LGT-37); off, each cell holds its edge.
    pub probe_page_seams: bool,
    /// Time-key payloads a streamed world may be reading at once, 1 to 64 (LGT-37).
    pub stream_key_reads: u32,
    /// Reflection capture parts a streamed world may be reading at once, 1 to 64 (LGT-27).
    pub capture_stream_reads: u32,
    /// Metres taken off a placed streamed capture's distance from the view when the nearest
    /// `r.gi.capture_slots` are chosen, 0 to 64 (LGT-27), so a view on a border does not swap
    /// two captures back and forth.
    pub capture_stream_hysteresis_m: f32,
    /// `r.gi.method` is `sdf`, or `hwrt` (which falls back to software tracing until LGT-10):
    /// the surface cache runs for registered GI instances (LGT-09). The resolve reads
    /// [`GiMethod::Sdf`] in the view the caches follow (LGT-41).
    pub surface_cache: bool,
    /// GPU memory for the surface cache's atlas, MB (`r.gi.surface_cache_budget`).
    pub surface_cache_budget_mb: u32,
    /// Card texels relit a frame (`r.gi.surface_cache_update_texels`).
    pub surface_cache_update_texels: u32,
    /// Times every card's resolution is halved (`r.gi.surface_cache_lod_bias`).
    pub surface_cache_lod_bias: u32,
    /// Bounce rays a card texel traces each time it is lit (`r.gi.surface_cache_bounce_rays`).
    pub surface_cache_bounce_rays: u32,
    /// Cards captured through their materials' graphs on the GPU a frame
    /// (`r.gi.surface_cache_captures`, LGT-43).
    pub surface_cache_captures: u32,
    /// Distance at which cards drop to half resolution, a level a doubling past it
    /// (`r.gi.surface_cache_lod_distance_m`).
    pub surface_cache_lod_distance_m: f32,
    /// Voxels a side of each level of the global distance-field clipmap
    /// (`r.gi.sdf_clipmap_resolution`, LGT-39).
    pub sdf_clipmap_resolution: u32,
    /// The clipmap's finest voxel, metres (`r.gi.sdf_clipmap_voxel_m`).
    pub sdf_clipmap_voxel_m: f32,
    /// Clipmap cells of 8³ voxels composed a frame (`r.gi.sdf_clipmap_update_cells`).
    pub sdf_clipmap_update_cells: u32,
    /// Radiance cache probes a side of each level (`r.gi.radiance_cache_probes`, LGT-39).
    pub radiance_cache_probes: u32,
    /// The radiance cache's finest probe spacing, metres (`r.gi.radiance_cache_spacing_m`).
    pub radiance_cache_spacing_m: f32,
    /// Radiance cache probes traced a frame (`r.gi.radiance_cache_update_probes`).
    pub radiance_cache_update_probes: u32,
    /// One screen probe a tile of this many pixels square (`r.gi.probe_spacing`, LGT-40).
    pub probe_spacing: u32,
    /// Rays each screen probe traces a frame (`r.gi.rays_per_probe`).
    pub rays_per_probe: u32,
    /// GTAO also darkens SDF GI's diffuse light (`r.gi.screen_probe_gtao`, LGT-41). Off, the
    /// screen probes' own rays, which see the occluders lit, are their only occlusion.
    pub screen_probe_gtao: bool,
    /// The debug view the settings choose (`r.gi.debug_view`).
    pub debug_view: GiDebugView,
}

impl Default for LightingSettings {
    fn default() -> Self {
        Self::for_tier(QualityTier::High)
    }
}

impl LightingSettings {
    /// The values the settings file gives each preset. `Cinematic` uses Ultra's.
    pub fn for_tier(tier: QualityTier) -> Self {
        // (low, medium, high, ultra)
        let pick = |values: [u32; 4]| match tier {
            QualityTier::Low => values[0],
            QualityTier::Medium => values[1],
            QualityTier::High => values[2],
            QualityTier::Ultra | QualityTier::Cinematic => values[3],
        };
        Self {
            // Medium is `sdf`; High and Ultra are `hwrt`, which runs as `sdf` until LGT-10.
            gi_method: if tier == QualityTier::Low {
                GiMethod::Baked
            } else {
                GiMethod::Sdf
            },
            // Every tier's method (VSM, ray traced) runs as cascades until it is built.
            shadow_method: ShadowMethod::Cascaded,
            ao: AoMethod::Gtao,
            max_per_froxel: 256,
            shadow_resolution: pick([1024, 2048, 2048, 4096]),
            cascades: pick([2, 3, 4, 4]),
            shadow_distance_m: pick([60, 100, 150, 250]) as f32,
            pcf_samples: pick([4, 8, 16, 16]),
            local_resolution: pick([512, 512, 1024, 2048]),
            max_local_lights: pick([1, 2, 4, 8]),
            keep_still: false,
            keep: KeepSettings {
                margin: 0.25,
                after_frames: 30,
                sun_deg: 0.25,
            },
            ao_directions: pick([1, 2, 3, 4]),
            ao_steps: pick([4, 6, 8, 8]),
            ao_radius_m: 1.0,
            screen_rays: pick([1, 2, 4, 8]),
            screen_steps: pick([8, 12, 16, 24]),
            denoise_passes: pick([1, 2, 3, 4]),
            reflections: ReflectionMethod::Ssr,
            ssr_steps: pick([8, 16, 24, 32]),
            ssr_max_roughness: 0.6,
            contact_shadows: tier != QualityTier::Low,
            contact_length_m: 0.3,
            contact_steps: pick([6, 8, 12, 16]),
            area_shading: if tier == QualityTier::Low {
                AreaShading::Point
            } else {
                AreaShading::Ltc
            },
            emissive_meshes: true,
            volume: true,
            volume_detail: pick([1, 1, 2, 2]),
            reflection_captures: true,
            capture_slots: pick([8, 16, 32, 64]),
            captures_per_view: pick([8, 16, 32, 64]),
            capture_roughness_correction: true,
            capture_froxel_lists: true,
            runtime_captures: true,
            capture_faces_per_frame: pick([1, 1, 2, 3]),
            capture_relight_deg: 2.0,
            capture_bc6h: true,
            capture_bc6h_two_region: pick([0, 0, 1, 1]) == 1,
            relit_captures: true,
            time_key_blend: true,
            time_key_hysteresis_deg: 1.0,
            probe_blend_step: 1.0 / 256.0,
            probe_page_seams: true,
            stream_key_reads: 8,
            capture_stream_reads: 8,
            capture_stream_hysteresis_m: 2.0,
            // Medium is `sdf`; High and Ultra are `hwrt`, which runs as `sdf` until LGT-10.
            surface_cache: tier != QualityTier::Low,
            surface_cache_budget_mb: pick([64, 128, 256, 256]),
            surface_cache_update_texels: pick([131_072, 131_072, 524_288, 524_288]),
            surface_cache_lod_bias: pick([1, 1, 0, 0]),
            surface_cache_bounce_rays: pick([4, 4, 8, 8]),
            surface_cache_captures: pick([16, 16, 64, 64]),
            surface_cache_lod_distance_m: 16.0,
            // Both tiers' clipmaps and probe windows reach 256 m a side at their coarsest.
            sdf_clipmap_resolution: pick([64, 64, 128, 128]),
            sdf_clipmap_voxel_m: if pick([0, 0, 1, 1]) == 1 { 0.25 } else { 0.5 },
            sdf_clipmap_update_cells: pick([32, 32, 64, 64]),
            radiance_cache_probes: pick([16, 16, 32, 32]),
            radiance_cache_spacing_m: if pick([0, 0, 1, 1]) == 1 { 1.0 } else { 2.0 },
            // About an eighth of the probes a frame.
            radiance_cache_update_probes: pick([2048, 2048, 16_384, 16_384]),
            probe_spacing: pick([32, 16, 16, 16]),
            rays_per_probe: 64,
            screen_probe_gtao: false,
            debug_view: GiDebugView::Off,
        }
    }

    /// Applies one setting. Returns false for an unknown key or a value of the wrong kind;
    /// numbers are clamped to the ranges in the settings file.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: u32, max: u32| {
            value
                .as_f64()
                .map(|v| (v.round().max(0.0) as u32).clamp(min, max))
        };
        let set = |slot: &mut u32, v: Option<u32>| v.map(|v| *slot = v).is_some();
        match key {
            GI_METHOD => value
                .as_str()
                .and_then(|v| GiMethod::parse(v).map(|m| (m, matches!(v, "sdf" | "hwrt"))))
                .map(|(m, cache)| {
                    self.gi_method = m;
                    self.surface_cache = cache;
                })
                .is_some(),
            SURFACE_CACHE_BUDGET => set(&mut self.surface_cache_budget_mb, int(32, 1024)),
            SURFACE_CACHE_UPDATE_TEXELS => {
                set(&mut self.surface_cache_update_texels, int(4096, 4_194_304))
            }
            SURFACE_CACHE_LOD_BIAS => set(&mut self.surface_cache_lod_bias, int(0, 3)),
            SURFACE_CACHE_BOUNCE_RAYS => set(&mut self.surface_cache_bounce_rays, int(1, 16)),
            SURFACE_CACHE_CAPTURES => set(&mut self.surface_cache_captures, int(1, 1024)),
            SURFACE_CACHE_LOD_DISTANCE => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.surface_cache_lod_distance_m = (v as f32).clamp(1.0, 1000.0))
                .is_some(),
            SDF_CLIPMAP_RESOLUTION => set(&mut self.sdf_clipmap_resolution, int(32, 128)),
            SDF_CLIPMAP_VOXEL => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.sdf_clipmap_voxel_m = (v as f32).clamp(0.0625, 4.0))
                .is_some(),
            SDF_CLIPMAP_UPDATE_CELLS => set(&mut self.sdf_clipmap_update_cells, int(1, 16_384)),
            RADIANCE_CACHE_PROBES => set(&mut self.radiance_cache_probes, int(8, 32)),
            RADIANCE_CACHE_SPACING => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.radiance_cache_spacing_m = (v as f32).clamp(0.25, 8.0))
                .is_some(),
            RADIANCE_CACHE_UPDATE_PROBES => {
                set(&mut self.radiance_cache_update_probes, int(64, 131_072))
            }
            SHADOW_METHOD => value
                .as_str()
                .and_then(ShadowMethod::parse)
                .map(|m| self.shadow_method = m)
                .is_some(),
            AO_METHOD => value
                .as_str()
                .and_then(AoMethod::parse)
                .map(|m| self.ao = m)
                .is_some(),
            MAX_PER_FROXEL => set(&mut self.max_per_froxel, int(16, 1024)),
            SHADOW_RESOLUTION => set(&mut self.shadow_resolution, int(256, 8192)),
            SHADOW_CASCADES => set(&mut self.cascades, int(1, 4)),
            SHADOW_DISTANCE => int(10, 2000)
                .map(|v| self.shadow_distance_m = v as f32)
                .is_some(),
            PCF_SAMPLES => set(&mut self.pcf_samples, int(1, 32)),
            LOCAL_RESOLUTION => set(&mut self.local_resolution, int(128, 4096)),
            MAX_LOCAL_LIGHTS => set(&mut self.max_local_lights, int(0, 16)),
            KEEP_STILL => value.as_bool().map(|on| self.keep_still = on).is_some(),
            KEEP_MARGIN => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.keep.margin = (v as f32).clamp(0.05, 1.0))
                .is_some(),
            KEEP_AFTER => set(&mut self.keep.after_frames, int(1, 600)),
            KEEP_SUN => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.keep.sun_deg = (v as f32).clamp(0.0, 5.0))
                .is_some(),
            AO_DIRECTIONS => set(&mut self.ao_directions, int(1, 8)),
            AO_STEPS => set(&mut self.ao_steps, int(2, 16)),
            AO_RADIUS => value
                .as_f64()
                .map(|v| self.ao_radius_m = (v as f32).clamp(0.1, 5.0))
                .is_some(),
            SCREEN_RAYS => set(&mut self.screen_rays, int(1, 16)),
            PROBE_SPACING => set(&mut self.probe_spacing, int(8, 64)),
            SCREEN_PROBE_GTAO => value
                .as_bool()
                .map(|v| self.screen_probe_gtao = v)
                .is_some(),
            GI_DEBUG_VIEW => value
                .as_str()
                .and_then(GiDebugView::parse)
                .map(|v| self.debug_view = v)
                .is_some(),
            RAYS_PER_PROBE => set(&mut self.rays_per_probe, int(8, 256)),
            SCREEN_STEPS => set(&mut self.screen_steps, int(4, 64)),
            DENOISE_PASSES => set(&mut self.denoise_passes, int(0, 5)),
            REFLECTION_METHOD => value
                .as_str()
                .and_then(ReflectionMethod::parse)
                .map(|m| self.reflections = m)
                .is_some(),
            SSR_STEPS => set(&mut self.ssr_steps, int(4, 64)),
            SSR_MAX_ROUGHNESS => value
                .as_f64()
                .map(|v| self.ssr_max_roughness = (v as f32).clamp(0.0, 1.0))
                .is_some(),
            CONTACT_SHADOWS => value
                .as_bool()
                .map(|on| self.contact_shadows = on)
                .is_some(),
            CONTACT_LENGTH => value
                .as_f64()
                .map(|v| self.contact_length_m = (v as f32).clamp(0.05, 0.5))
                .is_some(),
            CONTACT_STEPS => set(&mut self.contact_steps, int(4, 32)),
            AREA_SHADING => value
                .as_str()
                .and_then(AreaShading::parse)
                .map(|m| self.area_shading = m)
                .is_some(),
            EMISSIVE_MESHES => value
                .as_bool()
                .map(|on| self.emissive_meshes = on)
                .is_some(),
            VOLUME => value.as_bool().map(|on| self.volume = on).is_some(),
            VOLUME_DETAIL => set(&mut self.volume_detail, int(1, 4)),
            REFLECTION_CAPTURES => value
                .as_bool()
                .map(|on| self.reflection_captures = on)
                .is_some(),
            CAPTURE_SLOTS => set(&mut self.capture_slots, int(2, 256)),
            CAPTURES_PER_VIEW => set(&mut self.captures_per_view, int(1, 64)),
            CAPTURE_ROUGHNESS_CORRECTION => value
                .as_bool()
                .map(|on| self.capture_roughness_correction = on)
                .is_some(),
            CAPTURE_FROXEL_LISTS => value
                .as_bool()
                .map(|on| self.capture_froxel_lists = on)
                .is_some(),
            RUNTIME_CAPTURES => value
                .as_bool()
                .map(|on| self.runtime_captures = on)
                .is_some(),
            CAPTURE_FACES_PER_FRAME => set(&mut self.capture_faces_per_frame, int(0, 6)),
            CAPTURE_BC6H => value.as_bool().map(|on| self.capture_bc6h = on).is_some(),
            CAPTURE_BC6H_TWO_REGION => value
                .as_bool()
                .map(|on| self.capture_bc6h_two_region = on)
                .is_some(),
            RELIT_CAPTURES => value.as_bool().map(|on| self.relit_captures = on).is_some(),
            TIME_KEY_BLEND => value.as_bool().map(|on| self.time_key_blend = on).is_some(),
            TIME_KEY_HYSTERESIS => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.time_key_hysteresis_deg = (v as f32).clamp(0.0, 10.0))
                .is_some(),
            PROBE_BLEND_STEP => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.probe_blend_step = (v as f32).clamp(1.0 / 4096.0, 0.25))
                .is_some(),
            PROBE_PAGE_SEAMS => value
                .as_bool()
                .map(|on| self.probe_page_seams = on)
                .is_some(),
            STREAM_KEY_READS => set(&mut self.stream_key_reads, int(1, 64)),
            CAPTURE_STREAM_READS => set(&mut self.capture_stream_reads, int(1, 64)),
            CAPTURE_STREAM_HYSTERESIS => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.capture_stream_hysteresis_m = (v as f32).clamp(0.0, 64.0))
                .is_some(),
            CAPTURE_RELIGHT_DEG => value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| self.capture_relight_deg = (v as f32).clamp(0.1, 45.0))
                .is_some(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::settings::{ModuleSettings, Tier};

    fn module() -> ModuleSettings {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../docs/game-engine/modules/rendering/lighting-gi.settings.ron"
        );
        let text = std::fs::read_to_string(path).expect("settings file");
        ModuleSettings::from_ron(&text).expect("settings parse")
    }

    #[test]
    fn tiers_match_the_settings_file() {
        let module = module();
        for (tier, quality) in [
            (Tier::Low, QualityTier::Low),
            (Tier::Medium, QualityTier::Medium),
            (Tier::High, QualityTier::High),
            (Tier::Ultra, QualityTier::Ultra),
        ] {
            let mut from_file = LightingSettings::for_tier(QualityTier::Medium);
            for key in KEYS {
                let setting = module
                    .settings
                    .iter()
                    .find(|s| s.key == *key)
                    .unwrap_or_else(|| panic!("{key} missing from the settings file"));
                assert!(setting.live, "{key} is read but not live");
                assert!(from_file.apply(key, setting.at_tier(tier)), "{key}");
            }
            assert_eq!(from_file, LightingSettings::for_tier(quality), "{tier:?}");
        }
    }

    #[test]
    fn methods_not_built_fall_back_and_bad_values_are_ignored() {
        let mut s = LightingSettings::default();
        assert!(s.apply(GI_METHOD, &SettingValue::Text("hwrt".into())));
        assert_eq!(s.gi_method, GiMethod::Sdf);
        assert!(s.surface_cache);
        assert!(s.apply(GI_METHOD, &SettingValue::Text("path_traced".into())));
        assert_eq!(s.gi_method, GiMethod::Screen);
        assert!(!s.surface_cache);
        assert!(s.apply(GI_METHOD, &SettingValue::Text("baked".into())));
        assert_eq!(s.gi_method, GiMethod::Baked);
        assert!(!s.apply(GI_METHOD, &SettingValue::Text("nonsense".into())));
        assert!(s.apply(SHADOW_METHOD, &SettingValue::Text("baked".into())));
        assert_eq!(s.shadow_method, ShadowMethod::Baked);
        assert!(s.apply(SHADOW_METHOD, &SettingValue::Text("vsm_rt_sun".into())));
        assert_eq!(s.shadow_method, ShadowMethod::Cascaded);
        assert!(!s.apply(SHADOW_METHOD, &SettingValue::Text("nonsense".into())));
        assert!(s.apply(AO_METHOD, &SettingValue::Text("from_gi".into())));
        assert_eq!(s.ao, AoMethod::Gtao);
        assert!(s.apply(SHADOW_CASCADES, &SettingValue::Int(9)));
        assert_eq!(s.cascades, 4);
        assert!(!s.apply(SHADOW_CASCADES, &SettingValue::Text("x".into())));
        assert!(!s.apply("r.unknown", &SettingValue::Int(1)));
    }

    #[test]
    fn screen_space_settings_parse_clamp_and_fall_back() {
        let mut s = LightingSettings::default();
        for (value, method) in [
            ("hwrt", ReflectionMethod::Ssr),
            ("probes", ReflectionMethod::Probes),
            ("hybrid", ReflectionMethod::Ssr),
        ] {
            assert!(s.apply(REFLECTION_METHOD, &SettingValue::Text(value.into())));
            assert_eq!(s.reflections, method, "{value}");
        }
        assert!(!s.apply(REFLECTION_METHOD, &SettingValue::Text("nonsense".into())));
        assert!(s.apply(SSR_STEPS, &SettingValue::Int(1000)));
        assert_eq!(s.ssr_steps, 64);
        assert!(s.apply(SSR_MAX_ROUGHNESS, &SettingValue::Float(2.0)));
        assert_eq!(s.ssr_max_roughness, 1.0);
        assert!(s.apply(CONTACT_LENGTH, &SettingValue::Float(0.0)));
        assert_eq!(s.contact_length_m, 0.05);
        assert!(s.apply(CONTACT_STEPS, &SettingValue::Int(1)));
        assert_eq!(s.contact_steps, 4);
        assert!(s.apply(CONTACT_SHADOWS, &SettingValue::Bool(false)));
        assert!(!s.contact_shadows);
        assert!(!s.apply(CONTACT_SHADOWS, &SettingValue::Int(1)));
    }

    #[test]
    fn volume_settings_are_read_and_clamped() {
        let mut s = LightingSettings::for_tier(QualityTier::Medium);
        assert!(s.volume);
        assert_eq!(s.volume_detail, 1);
        assert_eq!(LightingSettings::default().volume_detail, 2);
        assert!(s.apply(VOLUME_DETAIL, &SettingValue::Int(9)));
        assert_eq!(s.volume_detail, 4);
        assert!(s.apply(VOLUME_DETAIL, &SettingValue::Int(0)));
        assert_eq!(s.volume_detail, 1);
        assert!(s.apply(VOLUME, &SettingValue::Bool(false)));
        assert!(!s.volume);
        assert!(!s.apply(VOLUME, &SettingValue::Int(1)));
        assert!(!s.apply(VOLUME_DETAIL, &SettingValue::Text("x".into())));
    }

    #[test]
    fn capture_roughness_correction_toggles() {
        for tier in [QualityTier::Low, QualityTier::Ultra] {
            assert!(LightingSettings::for_tier(tier).capture_roughness_correction);
        }
        let mut s = LightingSettings::default();
        assert!(s.apply(CAPTURE_ROUGHNESS_CORRECTION, &SettingValue::Bool(false)));
        assert!(!s.capture_roughness_correction);
        assert!(!s.apply(CAPTURE_ROUGHNESS_CORRECTION, &SettingValue::Int(1)));
        assert!(!s.capture_roughness_correction);
    }

    #[test]
    fn capture_froxel_lists_toggle_and_the_resident_set_reaches_64() {
        for tier in [QualityTier::Low, QualityTier::Ultra] {
            let s = LightingSettings::for_tier(tier);
            assert!(s.capture_froxel_lists);
            assert_eq!(s.captures_per_view, s.capture_slots);
        }
        let mut s = LightingSettings::default();
        assert!(s.apply(CAPTURE_FROXEL_LISTS, &SettingValue::Bool(false)));
        assert!(!s.capture_froxel_lists);
        assert!(!s.apply(CAPTURE_FROXEL_LISTS, &SettingValue::Int(1)));
        assert!(s.apply(CAPTURES_PER_VIEW, &SettingValue::Int(100)));
        assert_eq!(s.captures_per_view, 64);
        assert!(s.apply(CAPTURES_PER_VIEW, &SettingValue::Int(0)));
        assert_eq!(s.captures_per_view, 1);
    }

    #[test]
    fn area_settings_parse_and_fall_back() {
        let mut s = LightingSettings::for_tier(QualityTier::Low);
        assert_eq!(s.area_shading, AreaShading::Point);
        assert!(s.apply(AREA_SHADING, &SettingValue::Text("ltc".into())));
        assert_eq!(s.area_shading, AreaShading::Ltc);
        assert!(s.apply(AREA_SHADING, &SettingValue::Text("point".into())));
        assert_eq!(s.area_shading, AreaShading::Point);
        assert!(!s.apply(AREA_SHADING, &SettingValue::Text("nonsense".into())));
        assert_eq!(s.area_shading, AreaShading::Point);
        assert!(s.emissive_meshes);
        assert!(s.apply(EMISSIVE_MESHES, &SettingValue::Bool(false)));
        assert!(!s.emissive_meshes);
        assert!(!s.apply(EMISSIVE_MESHES, &SettingValue::Text("on".into())));
    }

    #[test]
    fn competitive_rules_cap_the_screen_space_passes() {
        let module = module();
        let medium = |key: &str| -> Option<SettingValue> {
            if key == "gameplay.competitive" {
                return Some(SettingValue::Bool(true));
            }
            module
                .settings
                .iter()
                .find(|s| s.key == key)
                .map(|s| s.at_tier(Tier::Medium).clone())
        };
        let screen_keys = [
            SHADOW_METHOD,
            REFLECTION_METHOD,
            CONTACT_SHADOWS,
            SSR_STEPS,
            CONTACT_STEPS,
            AREA_SHADING,
            // SDF GI at the Medium preset (LGT-41).
            GI_METHOD,
            PROBE_SPACING,
            RAYS_PER_PROBE,
            SURFACE_CACHE_UPDATE_TEXELS,
            RADIANCE_CACHE_UPDATE_PROBES,
            SCREEN_PROBE_GTAO,
        ];
        for key in screen_keys {
            let rule = module
                .rules
                .iter()
                .find(|r| r.when.holds(&medium) && r.then.keys().contains(&key))
                .unwrap_or_else(|| panic!("no competitive rule on {key}"));
            assert!(rule.then.holds(&medium), "{key} breaks its rule at Medium");
        }
    }

    #[test]
    fn runtime_capture_settings_parse_and_clamp() {
        let faces: Vec<u32> = [
            QualityTier::Low,
            QualityTier::Medium,
            QualityTier::High,
            QualityTier::Ultra,
        ]
        .map(|t| LightingSettings::for_tier(t).capture_faces_per_frame)
        .to_vec();
        assert_eq!(faces, [1, 1, 2, 3]);
        let mut s = LightingSettings::default();
        assert!(s.runtime_captures);
        assert!(s.apply(RUNTIME_CAPTURES, &SettingValue::Bool(false)));
        assert!(!s.runtime_captures);
        assert!(s.apply(CAPTURE_FACES_PER_FRAME, &SettingValue::Int(9)));
        assert_eq!(s.capture_faces_per_frame, 6);
        assert!(s.apply(CAPTURE_FACES_PER_FRAME, &SettingValue::Int(0)));
        assert_eq!(s.capture_faces_per_frame, 0);
        assert!(s.apply(CAPTURE_RELIGHT_DEG, &SettingValue::Float(90.0)));
        assert_eq!(s.capture_relight_deg, 45.0);
        assert!(!s.apply(CAPTURE_RELIGHT_DEG, &SettingValue::Float(f64::NAN)));
        assert!(!s.apply(CAPTURE_FACES_PER_FRAME, &SettingValue::Bool(true)));
        assert!(s.capture_bc6h);
        assert!(s.apply(CAPTURE_BC6H, &SettingValue::Bool(false)));
        assert!(!s.capture_bc6h);
        assert!(!s.apply(CAPTURE_BC6H, &SettingValue::Int(1)));
        assert!(s.capture_bc6h_two_region);
        assert!(s.apply(CAPTURE_BC6H_TWO_REGION, &SettingValue::Bool(false)));
        assert!(!s.capture_bc6h_two_region);
        assert!(!s.apply(CAPTURE_BC6H_TWO_REGION, &SettingValue::Int(1)));
        assert!(s.relit_captures);
        assert!(s.apply(RELIT_CAPTURES, &SettingValue::Bool(false)));
        assert!(!s.relit_captures);
        assert!(!s.apply(RELIT_CAPTURES, &SettingValue::Int(1)));
    }

    #[test]
    fn time_key_settings_parse_and_clamp() {
        let mut s = LightingSettings::default();
        assert!(s.time_key_blend);
        assert_eq!(s.time_key_hysteresis_deg, 1.0);
        assert_eq!(s.probe_blend_step, 1.0 / 256.0);
        assert!(s.apply(TIME_KEY_BLEND, &SettingValue::Bool(false)));
        assert!(!s.time_key_blend);
        assert!(!s.apply(TIME_KEY_BLEND, &SettingValue::Int(1)));
        assert!(s.apply(TIME_KEY_HYSTERESIS, &SettingValue::Float(30.0)));
        assert_eq!(s.time_key_hysteresis_deg, 10.0);
        assert!(s.apply(TIME_KEY_HYSTERESIS, &SettingValue::Float(-1.0)));
        assert_eq!(s.time_key_hysteresis_deg, 0.0);
        assert!(!s.apply(TIME_KEY_HYSTERESIS, &SettingValue::Float(f64::NAN)));
        assert!(s.apply(PROBE_BLEND_STEP, &SettingValue::Float(1.0)));
        assert_eq!(s.probe_blend_step, 0.25);
        assert!(s.apply(PROBE_BLEND_STEP, &SettingValue::Float(0.0)));
        assert_eq!(s.probe_blend_step, 1.0 / 4096.0);
    }
}
