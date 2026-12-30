//! The GPU environment pass: the analytic sky where nothing was drawn and height fog over
//! everything, in one fullscreen pass on the lit HDR (`scene.hdr`) at
//! [`InsertionPoint::Lighting`]. Its uses put it after lighting's resolve whatever order the
//! features were added in.
//!
//! The sun comes from lighting's `lighting.sun` uniform when lighting is in the graph, so sky,
//! fog and lit surfaces agree; otherwise from [`EnvironmentHandle::set_sun`]. The sky's
//! brightness follows [`AnalyticSky::brightness`]: the sun's illuminance, two given hemisphere
//! radiances, or lighting's sky light. With a [`LightingHandle`] the feature hands lighting the
//! sky's two-hemisphere ambient, except when the sky follows lighting's own sky light, and with
//! [`AnalyticSky::directional_ambient`] the sky's own colours by direction over it.
//!
//! It reads `r.env.fog_far_m` (fog stops accumulating there), `r.env.competitive_max_extinction`
//! (the density cap under [`EnvironmentHandle::set_competitive`]) and the fog views of
//! `r.env.debug_view`, and uploads the wind volume given to [`EnvironmentHandle::set_wind`].
//! With [`EnvironmentHandle::follow_world_wind`] it builds that volume itself each frame instead,
//! from the world's [`WindField`] (which follows the weather when the world has a grid) at the
//! [`WorldClock`]'s time, around the main view (ENV-12).
//!
//! With [`EnvironmentHandle::set_atmosphere`] the sky is the physically based atmosphere
//! (ENV-03) instead: `env.atmosphere` bakes the view's sky-view table and aerial-perspective
//! volume, `env.sky_fog` reads them (the sky, the sun and moon discs, the lit ground, aerial
//! perspective and then height fog over geometry) and `env.stars` adds the star field. The sun
//! and the moon then come from [`EnvironmentHandle::set_sky_inputs`], not from lighting, and
//! the feature leaves lighting's sky light alone unless [`EnvironmentHandle::set_sky_capture`]
//! is on: then `env.sky_capture` projects the main view's sky onto L2 SH, the feature reads
//! the sums back a frame or two later without waiting, and hands lighting the matching
//! `SkyLight` (ENV-04).
//!
//! With [`EnvironmentHandle::set_fog_media`] fog is volumetric (ENV-05): `env.fog_light`
//! lights the medium at every froxel by the forward-lighting contract lighting publishes (the
//! sun through its cascades, the local lights in its froxel lists, the probes or the sky),
//! `env.fog_integrate` marches it front to back, and `env.fog_apply` lays it over the sky, the
//! aerial perspective and the stars. The analytic height fog is off meanwhile.
//!
//! While the world's wetness clipmap ([`crate::follow_wetness`]) holds water or snow,
//! `env.surface_weather` puts it on the G-buffer at the end of `MaterialResolve`, before
//! lighting (ENV-09; `wetness_gpu.rs`).
//!
//! While it rains or snows at the main view, and while the ground there is wet from it, the
//! feature publishes a map of what stands under a roof, drawn from straight above (ENV-34;
//! `rain_map.rs`).
//!
//! With [`EnvironmentHandle::draw_water`] the sea, the lakes, the pools and the rivers
//! `euc_env_water` answers for are drawn, before the sky and the fog, so both see them as surfaces
//! (ENV-07, ENV-38, ENV-08; `water_gpu.rs`, `ocean_gpu.rs`, `river_gpu.rs`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_lighting::{LightingHandle, ShL2, SkyCubemap, SkyLight, SunOcclusion, SunState, SUN};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, ForwardFog, GraphTextureDesc, InsertionPoint, MediaGrid,
    PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, ResourceUse, TextureRead,
    TextureWrite, UseKind, View, ViewId, ViewKind, FORWARD_FOG, FORWARD_FOG_VOLUME, GBUFFER_DEPTH,
    MEDIA_FROXEL_BYTES, MEDIA_GRID, MEDIA_TARGET, RAIN_OCCLUSION, SCENE_HDR,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage,
    ColorTarget, ComputePassDesc, Device, GraphicsPipelineDesc, LoadOp, PipelineDesc,
    PipelineHandle, Readback, ShaderStages, StoreOp, Texture, TextureState, TimestampPool,
};

use crate::atmosphere::{eye_altitude_km, eye_radius_km, AtmosphereSky, SkyInputs, SkyViewFrame};
use crate::atmosphere::{AERIAL_VOLUME_SIZE, SKY_VIEW_LUT_SIZE};
use crate::atmosphere_gpu::{
    capture_from_sums, cube_target_bytes, view_textures, AtmosphereGpu, FrameValues,
    CAPTURE_SUMS_BYTES, CUBE_TARGET_BYTES, CUBE_TARGET_STRIDE, ENV_FOG_WGSL, ENV_PARAMS_WGSL,
    VIEW_UNIFORM_BYTES,
};
use crate::capture::{cube_mip_size, SkySh, SKY_CAPTURE_GROUPS, SKY_CUBEMAP_MIPS};
use crate::clouds::{
    cloud_update_texel, cloud_update_texel_in, CloudCoverage, CloudLighting, CloudShadowFrame,
    Clouds, CLOUD_UPDATE_BLOCK,
};
use crate::clouds_gpu::{
    cloud_temporal_bytes, target, CloudFrame, CloudGpu, CLOUD_FORMAT, CLOUD_HISTORY_AUX_FORMAT,
    CLOUD_TEMPORAL_BYTES,
};
use crate::fog::fog_jitter;
use crate::fog::{FogMedia, FogVolume, FroxelGrid, FOG_TILE_PX};
use crate::fog_gpu::{
    fog_inject_stage, fog_texture, fog_uniform, inject_target_bytes, FogGpu, FOG_FORMAT,
    FOG_HISTORY_FLAG_OFFSET, FOG_UNIFORM_BYTES, INJECT_TARGET_STRIDE, MEDIA_ACC_BYTES,
};
use crate::fog_share::{all_fog, FogShareGpu, FOG_SHARE, FOG_SHARE_WGSL};
use crate::noise_set::CloudNoiseSet;
use crate::ocean::OceanLook;
use crate::rain_map::RainOcclusion;
use crate::settings::{self, CloudMode, EnvDebugView, EnvSettings};
use crate::sky::{
    sky_ambient, sky_light_sh, sky_scale, AnalyticSky, DistanceFog, FogReference, FogSettings,
    SkyBrightness, Sun, SUN_DISC_MAX_NITS,
};

/// Bytes of the `EnvParams` uniform: ten `vec4<f32>`.
const ENV_PARAMS_BYTES: u64 = 160;
use crate::stars::StarCatalogue;
use crate::water::WaterLook;
use crate::water_gpu::{MirroredSky, Water, WaterFrame};
use crate::wetness::WetnessParams;
use crate::wetness_gpu::Wetness;
use crate::wind::WindTexture;
use crate::wind_gpu::WindGpu;
use crate::{WindVolume, WorldWind};
use euc_env_water::{
    OceanSurface, RiverSurface, StillSurface, WaterBodyId, WaterBodyKind, WaterWorld,
};
use euc_materials::{SharedRuntime, VolumeDispatch, VolumeStageId};
use euc_math::{Vec3, WorldPos};
use euc_renderer::{ForwardLightReads, Projection, RenderWorld};
use euc_weather::{WeatherGrid, WindField, WorldClock};

/// The sky and fog pass, as it appears in the graph and in timings.
pub const SKY_FOG_PASS: &str = "env.sky_fog";
/// The pass that bakes a view's sky-view table and aerial-perspective volume.
pub const ATMOSPHERE_PASS: &str = "env.atmosphere";
/// The star field's pass.
pub const STARS_PASS: &str = "env.stars";
/// The pass that projects the main view's sky onto SH for lighting (ENV-04).
pub const SKY_CAPTURE_PASS: &str = "env.sky_capture";
/// Draws one face of the sky cubemap, every mip (ENV-14).
pub const SKY_CUBEMAP_PASS: &str = "env.sky_cubemap";
/// Marches texels of the cloudy sky table the capture and the cube read while clouds draw
/// (ENV-22).
pub const CLOUD_SKY_PASS: &str = "env.cloud_sky";
const CLOUD_SKY_TABLE: &str = "env.cloud_sky_table";
/// The cached cloud layer the flat mode lays over the sky (ENV-23), beside the table.
const CLOUD_SKY_LAYER: &str = "env.cloud_layer";
/// Lays the cached cloud layer over a view's sky pixels in the flat mode (ENV-23).
pub const CLOUDS_FLAT_PASS: &str = "env.clouds_flat";
/// Draws the `cloud_density` debug view in place of the frame (ENV-25).
pub const CLOUD_DENSITY_PASS: &str = "env.cloud_density";
/// All six faces of the sky cubemap, one bit each.
const ALL_FACES: u8 = 0b11_1111;
/// The pass that lights the fog's medium at every froxel (ENV-05).
pub const FOG_LIGHT_PASS: &str = "env.fog_light";
/// The compute passes, inside `env.fog_light`, that add fog volumes' materials (ENV-15).
pub const FOG_INJECT_PASS: &str = "env.fog_inject";
/// The pass at `PreDepth` that clears a view's media target before any writer adds to it
/// (ENV-18).
pub const FOG_SMOKE_CLEAR_PASS: &str = "env.fog_smoke_clear";
/// The pass that integrates the lit froxels front to back.
pub const FOG_INTEGRATE_PASS: &str = "env.fog_integrate";
/// The pass that lays the integrated fog over the lit HDR.
pub const FOG_APPLY_PASS: &str = "env.fog_apply";
/// The pass that marches the cloud shadow map along the light, in prepare (ENV-06).
pub const CLOUD_SHADOW_PASS: &str = "env.cloud_shadow";
/// The pass that marches a view's clouds at a fraction of its resolution.
pub const CLOUDS_PASS: &str = "env.clouds";
/// The pass that lays a view's clouds over the lit HDR.
pub const CLOUDS_APPLY_PASS: &str = "env.clouds_apply";
const CLOUD_COLOR: &str = "env.cloud_color";
const CLOUD_DISTANCE: &str = "env.cloud_distance";
/// The view's temporal cloud history (ENV-16): last frame's clouds, and their distance and the
/// reach of the march that made them.
const CLOUD_HISTORY: &str = "env.cloud_history";
const CLOUD_HISTORY_AUX: &str = "env.cloud_history_aux";
/// A clock that steps back, or forward by more than this, was set: the clouds do not drift.
const CLOUD_DRIFT_MAX_STEP_S: f64 = 3_600.0;
const FOG_LIT: &str = "env.fog_lit";
/// The integrated volume is published under the renderer's forward-fog name, with its grid
/// in [`FORWARD_FOG`], so translucent surfaces and particles take the fog (ENV-19).
const FOG_INTEGRATED: &str = FORWARD_FOG_VOLUME;
/// The view's temporal fog history (ENV-17): last frame's lit volume, a layer a slice.
const FOG_HISTORY: &str = "env.fog_history";
/// The view's sky-view table and aerial-perspective volume in the graph.
const SKY_VIEW_LUT: &str = "env.sky_view";
const AERIAL_VOLUME: &str = "env.aerial";
/// The seed of the star field drawn until a game sets its own catalogue.
const DEFAULT_STAR_SEED: u64 = 0x5354_4152;
/// A light moving this far (0.1 degrees, as a cosine) bakes the sky-view table again.
const REBAKE_COS: f32 = 0.999_998_5;

/// The atmosphere's textures for one view: what other features read (clouds, fog, the sky
/// light capture). All are [`crate::atmosphere_gpu::LUT_FORMAT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtmosphereOutputs {
    /// Transmittance to the top of the atmosphere, [`crate::TRANSMITTANCE_LUT_SIZE`].
    pub transmittance_lut: Texture,
    /// Multiply scattered luminance per lux, [`crate::MULTI_SCATTER_LUT_SIZE`].
    pub multi_scatter_lut: Texture,
    /// Sky luminance in nits about the view's eye, and the mean transmittance in alpha.
    pub sky_view_lut: Texture,
    /// In-scattered nits and mean transmittance over the view's frustum, a 3D texture.
    pub aerial_perspective: Texture,
}

/// The volumetric fog's volumes for one view (ENV-05), both [`crate::fog_gpu::FOG_FORMAT`]
/// 3D textures of `grid.size`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogOutputs {
    pub grid: FroxelGrid,
    /// Per froxel: the radiance it scatters toward the eye per metre, with its emission
    /// (rgb), and its extinction per metre (a).
    pub lit_media: Texture,
    /// Per froxel: the light scattered toward the eye (rgb) and the transmittance (a) from
    /// the eye to the far side of the froxel's slice.
    pub integrated: Texture,
    /// The froxels the light and integrate passes filled this frame
    /// ([`FroxelGrid::drawn`]): the grid's columns and rows over the render rectangle, which
    /// is smaller than the grid while dynamic resolution draws below its largest scale
    /// (POST-27).
    pub dispatched: [u32; 3],
    /// The frame's jitter in froxels ([`crate::fog_jitter`]); 0 with temporal fog off.
    pub jitter: [f32; 3],
    /// Whether the view published a media target (`euc_renderer::MEDIA_TARGET`) that the
    /// light pass reads (ENV-18): `r.env.fog_smoke` on.
    pub smoke: bool,
    /// Whether the light pass blended last frame's history in (ENV-17): temporal fog on and
    /// the history usable (not the view's first frame, after a camera cut, a resize, a skipped
    /// frame or a change of `r.env.fog_far_m`).
    pub history: bool,
}

/// A view's clouds (ENV-06), at `1 / r.env.cloud_res_div` of its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudOutputs {
    pub size: [u32; 2],
    /// The texels the march covered this frame: those of `size` over the render rectangle,
    /// fewer while dynamic resolution draws below its largest scale (POST-27).
    pub dispatched: [u32; 2],
    /// Scattered light in nits before the air in front (rgb), transmittance (a);
    /// [`crate::clouds_gpu::CLOUD_FORMAT`].
    pub clouds: Texture,
    /// The light-weighted distance of the clouds in metres (`R32Float`).
    pub distance: Texture,
    /// The texel of each [`crate::CLOUD_UPDATE_BLOCK`] block marched this frame
    /// ([`crate::cloud_update_texel`]) with `r.env.cloud_temporal` on; None with it off, when
    /// every texel is marched every frame (ENV-16).
    pub update: Option<[u32; 2]>,
    /// Whether last frame's clouds were reprojected into the texels not marched: temporal on
    /// and the history usable (not the view's first frame, after a camera cut, a resize or a
    /// skipped frame). Without it every texel is marched.
    pub history: bool,
}

const ENV_HEAD_WGSL: &str = r#"
struct SunUniform {
    // Direction to the sun, angular radius.
    dir: vec4<f32>,
    // Linear colour, lux.
    color: vec4<f32>,
};
struct EnvView {
    // Eye height in world metres.
    eye: vec4<f32>,
};

@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var<uniform> params: EnvParams;
@group(1) @binding(2) var<uniform> sun: SunUniform;
@group(1) @binding(3) var<uniform> env_view: EnvView;

"#;

/// The analytic sky, `sky_radiance`: it reads the `params` ([`ENV_PARAMS_WGSL`]) and `sun`
/// uniforms its including shader binds.
pub(crate) const ANALYTIC_SKY_WGSL: &str = r#"fn sky_rgb(e: f32) -> vec3<f32> {
    let t = clamp(e, -1.0, 1.0) * 0.5 + 0.5;
    return vec3<f32>(0.15 + 0.55 * t, 0.2 + 0.5 * t, 0.35 + 0.5 * t);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn sun_dir() -> vec3<f32> {
    let d = sun.dir.xyz;
    if (dot(d, d) < 1e-8) {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    return normalize(d);
}

fn flat_unit(v: vec3<f32>) -> vec3<f32> {
    let f = vec3<f32>(v.x, 0.0, v.z);
    if (length(f) < 1e-6) {
        return vec3<f32>(0.0);
    }
    return normalize(f);
}

fn sky_radiance(d: vec3<f32>, disc: bool) -> vec3<f32> {
    let s = sun_dir();
    let cs = clamp(dot(d, s), -1.0, 1.0);
    var c: vec3<f32>;
    var horizon: vec3<f32>;
    if (params.grad_zenith.w > 0.5) {
        // The gradient (`SkyGradient`), mirroring `gradient_parts`.
        let side = pow(clamp((dot(flat_unit(d), flat_unit(s)) + 1.0) * 0.5, 0.0, 1.0),
            params.grad_horizon.w);
        horizon = mix(params.grad_horizon.rgb, params.grad_sun.rgb, side);
        let w = pow(clamp(1.0 - max(d.y, 0.0), 0.0, 1.0), params.grad_sun.w);
        c = mix(params.grad_zenith.rgb, horizon, w);
        let g = params.sky.x * pow((cs + 1.0) * 0.5, params.sky.z);
        c = c + g * params.grad_sun.rgb * sun.color.rgb;
    } else {
        let base = sky_rgb(s.y);
        let top = max(base.x, max(base.y, base.z));
        horizon = mix(base, vec3<f32>(top * 1.3, top * 1.3, top * 1.35), 0.5);
        let up = 1.0 - max(d.y, 0.0);
        let w = up * up * up * up;
        c = mix(base, horizon, w);
        let h = (cs + 1.0) * 0.5;
        let h2 = h * h;
        let h4 = h2 * h2;
        let h8 = h4 * h4;
        let h16 = h8 * h8;
        let g = params.sky.x * h16 * h16;
        c = c + g * luma(base) * sun.color.rgb;
    }
    let ground = horizon * params.sky.y;
    let below = smoothstep(0.0, 0.1, -d.y);
    var out = mix(c * params.upper.rgb, ground * params.lower.rgb, below);
    let r = max(sun.dir.w, 1e-4);
    if (disc && cs >= cos(r) && d.y > -0.01) {
        out = out + min(sun.color.w / (3.14159265 * r * r), params.flags.w) * sun.color.rgb;
    }
    return out;
}

"#;

const ENV_WGSL: &str = r#"@group(1) @binding(4) var fog_share_tex: texture_2d<f32>;

fn inscatter(d: vec3<f32>) -> vec3<f32> {
    var flat = vec3<f32>(d.x, 0.0, d.z);
    if (length(flat) < 1e-6) {
        flat = vec3<f32>(0.0, 0.0, -1.0);
    }
    return sky_radiance(normalize(flat), false) * max(params.fog.z, 0.0);
}

@fragment
fn fs_env(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let depth = textureLoad(depth_tex, p, 0);
    let uv = pos.xy * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = u_view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    let eye_y = env_view.eye.x;
    let fog_on = params.flags.y > 0.5;
    let sky_px = depth <= 0.0;
    var distance = params.fog.w;
    if (!sky_px) {
        let w = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
        distance = length(w.xyz / w.w - u_view.camera_pos.xyz);
    }
    // The distance haze reaches as far as the surface (or the sky distance) does; the height
    // fog stops accumulating at the far distance.
    let haze = haze_depth(distance, dir.y, sky_px);
    distance = min(distance, params.extra.x);
    var f = 0.0;
    if (fog_on) {
        f = 1.0 - exp(-(fog_depth(eye_y, dir.y, distance) + haze));
    }
    if (params.extra.y > 1.5) {
        return vec4<f32>(inscatter(dir), 1.0);
    }
    if (params.extra.y > 0.5) {
        return vec4<f32>(f, f, f, 1.0);
    }
    if (sky_px) {
        if (params.flags.x < 0.5) {
            discard;
        }
        let c = mix(sky_radiance(dir, params.flags.z > 0.5), inscatter(dir), f);
        return vec4<f32>(c, 1.0);
    }
    if (!fog_on) {
        discard;
    }
    // Alpha blending: inscatter * f + lit * (1 - f).
    return vec4<f32>(inscatter(dir), f * fog_share(p));
}
"#;

#[derive(Default)]
struct Shared {
    sky: AnalyticSky,
    sky_enabled: bool,
    sun: Sun,
    fog: FogSettings,
    settings: EnvSettings,
    competitive: bool,
    /// A wind volume to upload in the next prepare.
    wind_pending: Option<WindVolume>,
    wind: Option<Texture>,
    /// The uploaded volume's minimum corner and extent.
    wind_bounds: Option<(WorldPos, Vec3)>,
    /// Build the wind volume from the world's wind each frame.
    world_wind: Option<WorldWind>,
    /// Evaluate the followed wind volume on the CPU instead of the GPU.
    wind_on_cpu: bool,
    /// Followed volumes evaluated on the GPU so far.
    gpu_wind_frames: u64,
    pool: Option<TimestampPool>,
    stamps: u32,
    spans: Vec<(String, u32)>,
    draws: u64,
    atmosphere: Option<AtmosphereSky>,
    sky_inputs: SkyInputs,
    /// A star catalogue to upload in the next prepare.
    stars_pending: Option<StarCatalogue>,
    stars_set: bool,
    outputs: HashMap<ViewId, AtmosphereOutputs>,
    lut_bakes: u64,
    sky_view_bakes: u64,
    star_draws: u64,
    /// Capture the atmosphere's sky for lighting.
    sky_capture: bool,
    /// A capture is due: the sky changed, or none has been read back since capture was
    /// turned on.
    capture_need: bool,
    /// A capture pass ran and its sums wait to be read back.
    capture_written: bool,
    sky_sh: Option<SkySh>,
    /// The clear sky's capture, which lights the clouds (ENV-22).
    clear_sky_sh: Option<SkySh>,
    sky_captures: u64,
    /// Faces of the sky cubemap due to be drawn, one bit each.
    cube_due: u8,
    /// The face drawn after the last one.
    cube_next: u32,
    /// Faces drawn at least once since the feature began.
    cube_drawn: u8,
    /// The sky cubemap's texture, once a face has been drawn.
    cube_texture: Option<Texture>,
    sky_cube_faces: u64,
    /// Volumetric fog's medium; `None` is the analytic height fog.
    fog_media: Option<FogMedia>,
    fog_volumes: Vec<FogVolume>,
    fog_outputs: HashMap<ViewId, FogOutputs>,
    fog_frames: u64,
    /// Material volume dispatches and those that drew `standard.volume` in its place (ENV-15).
    fog_material_dispatches: u64,
    fog_material_fallbacks: u64,
    /// Why the material runtime refused the fog's inject stage, if it did.
    fog_material_error: Option<String>,
    /// The clouds; `None` draws none.
    clouds: Option<Clouds>,
    /// A game's own cover, in place of the world's weather.
    cloud_coverage: Option<CloudCoverage>,
    /// How far the wind has carried the clouds (x, z in metres).
    cloud_drift: [f64; 2],
    cloud_outputs: HashMap<ViewId, CloudOutputs>,
    cloud_shadow: Option<(CloudShadowFrame, Texture)>,
    cloud_frames: u64,
    /// The cloudy sky table once marched whole (ENV-22), and its marches in sixteenths.
    cloud_sky: Option<Texture>,
    cloud_layer: Option<Texture>,
    cloud_sky_marches: u64,
    /// The cooked noise set the clouds sample (ENV-21); `None` bakes it.
    cloud_noise: Option<Arc<CloudNoiseSet>>,
    cloud_noise_source: CloudNoiseSource,
    cloud_noise_textures: Option<[Texture; 3]>,
    wetness: WetnessShared,
    water: WaterState,
}

/// The handle's side of the water (ENV-07, ENV-38).
#[derive(Default)]
struct WaterState {
    ocean: Option<OceanSurface>,
    ocean_look: OceanLook,
    /// The lakes and pools of the last `draw_water`, and its time.
    still: Vec<StillSurface>,
    /// Its rivers.
    rivers: Vec<RiverSurface>,
    time_s: f64,
    looks: HashMap<WaterBodyId, WaterLook>,
    /// Every body of the last `draw_water` and its kind: what is made for one is kept while it is
    /// here.
    in_world: HashMap<WaterBodyId, WaterBodyKind>,
    /// Bodies the last frame could not draw, and why.
    undrawn: Vec<(WaterBodyId, &'static str)>,
}

/// The handle's side of wetness, puddles and snow (ENV-09).
#[derive(Clone, Copy, Debug, Default)]
struct WetnessShared {
    /// As of the last extract, with the puddle threshold in effect.
    params: WetnessParams,
    /// Turned off with [`EnvironmentHandle::set_surface_weather`].
    off: bool,
    /// Clipmap rows uploaded so far.
    rows: u64,
}

/// Which noise the clouds sample (ENV-21).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudNoiseSource {
    /// No cloud has been drawn yet.
    #[default]
    None,
    /// The GPU bake of the procedural noise.
    Baked,
    /// A cooked set given to [`EnvironmentHandle::set_cloud_noise`].
    Cooked,
}

impl Shared {
    /// Two timestamp slots for a span named `name`, when there is room.
    fn span(&mut self, name: &str) -> Option<(TimestampPool, u32)> {
        match self.pool {
            Some(pool) if self.stamps + 2 <= STAMPS => {
                let slot = self.stamps;
                self.stamps += 2;
                self.spans.push((name.to_string(), slot));
                Some((pool, slot))
            }
            _ => None,
        }
    }
}

/// Shared access to an [`EnvironmentFeature`] after it was added to a renderer.
#[derive(Clone)]
pub struct EnvironmentHandle(Arc<Mutex<Shared>>);

impl Default for EnvironmentHandle {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Shared {
            sky_enabled: true,
            ..Shared::default()
        })))
    }
}

impl EnvironmentHandle {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn sky(&self) -> AnalyticSky {
        self.lock().sky
    }

    pub fn set_sky(&self, sky: AnalyticSky) {
        self.lock().sky = sky;
    }

    /// Draws the sky where nothing was drawn (on by default). Off leaves lighting's sky.
    pub fn show_sky(&self, on: bool) {
        self.lock().sky_enabled = on;
    }

    /// The sun used when lighting does not publish one.
    pub fn set_sun(&self, sun: Sun) {
        self.lock().sun = sun;
    }

    pub fn fog(&self) -> FogSettings {
        self.lock().fog
    }

    pub fn set_fog(&self, fog: FogSettings) {
        self.lock().fog = fog;
    }

    /// The `r.env.*` settings in effect.
    pub fn settings(&self) -> EnvSettings {
        self.lock().settings
    }

    /// In a competitive mode fog extinction is capped at `r.env.competitive_max_extinction`,
    /// so fog hides players equally on every quality tier.
    pub fn set_competitive(&self, on: bool) {
        self.lock().competitive = on;
    }

    /// Uploads `volume` to the GPU wind texture in the next prepare.
    pub fn set_wind(&self, volume: WindVolume) {
        self.lock().wind_pending = Some(volume);
    }

    /// The wind volume's GPU texture (see [`WindTexture`]), once one was uploaded.
    pub fn wind_texture(&self) -> Option<Texture> {
        self.lock().wind
    }

    /// Where the uploaded wind volume is: its minimum corner in the world and its extent in
    /// metres, as VFX's wind volume takes them. `None` before the first upload.
    pub fn wind_bounds(&self) -> Option<(WorldPos, Vec3)> {
        self.lock().wind_bounds
    }

    /// With `Some`, the feature builds the wind volume itself each frame: it copies the
    /// world's [`WindField`] resource and the [`WorldClock`]'s game time in extract (time 0
    /// without a clock), samples the field over `wind` around the main view in prepare, and
    /// uploads it. A field that follows a weather grid (the weather plugin makes it follow)
    /// brings the weather's prevailing wind and each region's speed and gust factors with it,
    /// so VFX and foliage read the wind gameplay feels. A frame whose world has no `WindField`
    /// keeps the last volume. While on, a volume given to [`Self::set_wind`] is replaced in
    /// the same prepare. `None` (the default) stops it and leaves the last volume.
    pub fn follow_world_wind(&self, wind: Option<WorldWind>) {
        self.lock().world_wind = wind;
    }

    /// See [`Self::follow_world_wind`].
    pub fn world_wind(&self) -> Option<WorldWind> {
        self.lock().world_wind
    }

    /// The rain, the snow and the open ground's wetness at the main view's eye, as of the last
    /// extract (ENV-09).
    pub fn wetness(&self) -> WetnessParams {
        self.lock().wetness.params
    }

    /// Wets, puddles and snows over opaque surfaces of main and editor views (on by default).
    /// It draws only while the world has a wetness clipmap ([`crate::follow_wetness`]) with
    /// something wet in it; off frees what it holds.
    pub fn set_surface_weather(&self, on: bool) {
        self.lock().wetness.off = !on;
    }

    /// The puddle level at which water starts to show, clamped to 0 to 1 (0.4 by default): lower
    /// for ground that pools readily. NaN is ignored.
    pub fn set_puddle_threshold(&self, t: f32) {
        if !t.is_nan() {
            self.lock().wetness.params.puddle_threshold = t.clamp(0.0, 1.0);
        }
    }

    /// Draws every lake, pool and river of `water`, and its sea, from the next frame on: call it
    /// each frame with the tick being shown and `alpha`, how far the frame is toward the next one,
    /// as for the boats. The water stands where [`euc_env_water::WaterQuery`] answers, in every
    /// kind of view but a shadow's (the sea in perspective ones only). [`Self::set_water_look`]
    /// and [`Self::set_ocean_look`] say how it looks, and [`Self::undrawn_water`] what is missing.
    pub fn draw_water(&self, water: &WaterWorld, tick: u64, alpha: f64) {
        let ocean = water.ocean_surface(tick, alpha);
        let still = water.still_surfaces(tick, alpha).collect();
        let rivers = water.river_surfaces(tick, alpha).collect();
        let part = if alpha.is_nan() { 0.0 } else { alpha };
        let mut s = self.lock();
        s.water.ocean = ocean;
        s.water.still = still;
        s.water.in_world = water.bodies().map(|(id, b)| (id, b.kind())).collect();
        s.water.time_s = (tick as f64 + part.clamp(0.0, 1.0)) / f64::from(water.tick_hz());
        s.water.rivers = rivers;
    }

    /// Draws no water from the next frame on, and frees what it held. Looks are kept.
    pub fn stop_drawing_water(&self) {
        let mut s = self.lock();
        s.water.ocean = None;
        s.water.still.clear();
        s.water.in_world.clear();
        s.water.rivers.clear();
    }

    /// How a lake, pool or river looks, whether or not it is in the world yet. `None` is its kind's own:
    /// [`WaterLook::lake`], [`WaterLook::pool`] or [`WaterLook::river`]. Numbers that are not finite or below 0 count
    /// as 0. The sea has its own, [`Self::set_ocean_look`].
    pub fn set_water_look(&self, id: WaterBodyId, look: Option<WaterLook>) {
        let looks = &mut self.lock().water.looks;
        match look {
            Some(look) => looks.insert(id, look),
            None => looks.remove(&id),
        };
    }

    /// The bodies of the last [`Self::draw_water`] that the last frame did not draw though they
    /// hold water and are visible, by id, and why: an outline that crosses itself or has no area,
    /// or a view with more than 64 bodies in it (the farthest are left out).
    pub fn undrawn_water(&self) -> Vec<(WaterBodyId, &'static str)> {
        let s = self.lock();
        let mut out = s.water.undrawn.clone();
        out.sort_by_key(|(id, _)| *id);
        out.dedup_by_key(|(id, _)| *id);
        out
    }

    /// The sea alone, to draw from the next frame on (ENV-07); [`Self::draw_water`] hands it over
    /// with the lakes. Give it [`euc_env_water::WaterWorld::ocean_surface`] each frame, so the
    /// drawn waves are the ones gameplay reads. `None` (the default) draws none and frees every
    /// view's part of it. One with a number that is not finite is not drawn. Orthographic and
    /// shadow views show no sea.
    pub fn set_ocean(&self, surface: Option<OceanSurface>) {
        self.lock().water.ocean = surface;
    }

    /// How the sea's water looks: clear sea water by default. Values that are not finite or
    /// below 0 count as 0, and the roughness is held in 0.02 to 1.
    pub fn set_ocean_look(&self, look: OceanLook) {
        self.lock().water.ocean_look = look;
    }

    /// Whether the followed wind volume is evaluated on the GPU (the default, ENV-13) or
    /// rebuilt on the CPU with [`WindVolume::rebuild`], its reference. Both give the same
    /// texture within float rounding.
    pub fn set_wind_on_gpu(&self, on: bool) {
        self.lock().wind_on_cpu = !on;
    }

    /// See [`Self::set_wind_on_gpu`].
    pub fn wind_on_gpu(&self) -> bool {
        !self.lock().wind_on_cpu
    }

    /// Followed wind volumes evaluated on the GPU so far.
    pub fn gpu_wind_frames(&self) -> u64 {
        self.lock().gpu_wind_frames
    }

    /// With the atmosphere on, captures its sky for lighting (off by default): whenever the
    /// main view's sky-view table is baked, `env.sky_capture` projects the sky the sky pass
    /// draws, without the sun and moon discs, onto L2 SH; a frame or two later the feature
    /// reads it back without waiting, keeps it ([`Self::sky_sh`]) and, with a lighting
    /// handle, sets lighting's `SkyLight` to its [`SkySh::hemispheres`]. Off leaves lighting's
    /// sky light as it last was.
    pub fn set_sky_capture(&self, on: bool) {
        let mut s = self.lock();
        if on && !s.sky_capture {
            s.capture_need = true;
            s.cube_due = ALL_FACES;
        }
        s.sky_capture = on;
    }

    /// See [`Self::set_sky_capture`].
    pub fn sky_capture(&self) -> bool {
        self.lock().sky_capture
    }

    /// The last sky capture read back.
    pub fn sky_sh(&self) -> Option<SkySh> {
        self.lock().sky_sh
    }

    /// Sky captures read back so far.
    pub fn sky_captures(&self) -> u64 {
        self.lock().sky_captures
    }

    /// The clear sky's last capture (ENV-22): the sky without clouds, which lights the clouds
    /// themselves. While no clouds draw it is [`Self::sky_sh`].
    pub fn clear_sky_sh(&self) -> Option<SkySh> {
        self.lock().clear_sky_sh
    }

    /// The cloudy sky table (ENV-22) once marched whole: with clouds drawing and sky capture
    /// on, `env.cloud_sky` marches the sky with its clouds from the main view's eye in every
    /// direction into [`crate::CLOUD_SKY_SIZE`] texels (`Rgba16Float`: radiance without the
    /// discs, and the clouds' transmittance in alpha), the whole table the first frame and a
    /// sixteenth of it a frame after while anything moves; the sky capture and the cubemap
    /// read it in place of the clear sky.
    pub fn cloud_sky(&self) -> Option<Texture> {
        self.lock().cloud_sky
    }

    /// Texels of the cloudy sky table marched so far: the whole table counts
    /// [`crate::CLOUD_SKY_SIZE`]'s area, a sixteenth of it (ENV-22) or a sixty-fourth (the flat
    /// mode, ENV-23) that share.
    pub fn cloud_sky_marches(&self) -> u64 {
        self.lock().cloud_sky_marches
    }

    /// The cached cloud layer (ENV-23), once marched whole: the clouds' light with the air in
    /// front of them (rgb, premultiplied) and their transmittance (a), on the cloudy sky
    /// table's grid. With `r.env.cloud_mode = flat` every view lays it over its sky pixels in
    /// place of marching; it is marched with the table, so it also exists while sky capture is
    /// on.
    pub fn cloud_layer(&self) -> Option<Texture> {
        self.lock().cloud_layer
    }

    /// The sky cubemap (ENV-14), once all six faces have been drawn: with sky capture on,
    /// `env.sky_cubemap` draws the sky the capture sees into a 128² cube, every mip
    /// prefiltered for GGX roughness (`capture::cube_mip_roughness`), a face a frame after
    /// each sky-view bake and none while the sky holds still. With a lighting handle the
    /// feature hands it to lighting ([`LightingHandle::set_sky_cubemap`]) with the SH
    /// ([`LightingHandle::set_sky_sh`]), for the sky in reflections.
    pub fn sky_cubemap(&self) -> Option<SkyCubemap> {
        let s = self.lock();
        s.cube_texture
            .filter(|_| s.cube_drawn == ALL_FACES)
            .map(|texture| SkyCubemap {
                texture,
                mips: SKY_CUBEMAP_MIPS,
            })
    }

    /// Faces of the sky cubemap drawn so far.
    pub fn sky_cube_faces(&self) -> u64 {
        self.lock().sky_cube_faces
    }

    /// Fog is volumetric with this medium (ENV-05); `None` (the default) is the analytic
    /// height fog of [`Self::set_fog`]. While on, the analytic fog is not drawn: the froxel
    /// volume, lit by lighting's forward contract, replaces it out to `r.env.fog_far_m`.
    pub fn set_fog_media(&self, media: Option<FogMedia>) {
        self.lock().fog_media = media;
    }

    pub fn fog_media(&self) -> Option<FogMedia> {
        self.lock().fog_media
    }

    /// Local media added to the fog's (the first [`crate::MAX_FOG_VOLUMES`]).
    pub fn set_fog_volumes(&self, volumes: Vec<FogVolume>) {
        self.lock().fog_volumes = volumes;
    }

    pub fn fog_volumes(&self) -> Vec<FogVolume> {
        self.lock().fog_volumes.clone()
    }

    /// The volumetric fog's volumes for `view`, once a frame of it was built.
    pub fn fog_outputs(&self, view: ViewId) -> Option<FogOutputs> {
        self.lock().fog_outputs.get(&view).copied()
    }

    /// Views whose volumetric fog was built so far.
    pub fn fog_frames(&self) -> u64 {
        self.lock().fog_frames
    }

    /// Dispatches of fog volumes' materials so far (ENV-15): one a material volume, a view and
    /// a frame, for volumes the view can see.
    pub fn fog_material_dispatches(&self) -> u64 {
        self.lock().fog_material_dispatches
    }

    /// Of [`Self::fog_material_dispatches`], those that drew `standard.volume` while the
    /// volume's own material compiled.
    pub fn fog_material_fallbacks(&self) -> u64 {
        self.lock().fog_material_fallbacks
    }

    /// Why the material runtime refused the fog's inject stage, if it did; material volumes
    /// then keep their own media.
    pub fn fog_material_error(&self) -> Option<String> {
        self.lock().fog_material_error.clone()
    }

    /// Clouds over the atmosphere (ENV-06); `None` (the default) draws none. Clouds draw only
    /// with the atmosphere on ([`Self::set_atmosphere`]). While they draw, the feature hands a
    /// lighting handle the cloud shadow map ([`euc_lighting::SunOcclusion`]), the volumetric
    /// fog's sun goes through it too, and the stars are dimmed by the clouds drawn over them
    /// rather than by the sky inputs' cover.
    pub fn set_clouds(&self, clouds: Option<Clouds>) {
        self.lock().clouds = clouds;
    }

    pub fn clouds(&self) -> Option<Clouds> {
        self.lock().clouds.clone()
    }

    /// A game's own cloud cover; `None` (the default) follows the world's `WeatherGrid` about
    /// the main view, or the sky inputs' `cloud_cover` everywhere in a world without one.
    pub fn set_cloud_coverage(&self, coverage: Option<CloudCoverage>) {
        self.lock().cloud_coverage = coverage;
    }

    /// The clouds' noise (ENV-21): a cooked [`CloudNoiseSet`] (from `euc_env_render_cook`, or a
    /// game's own), uploaded in place of the GPU bake the next frame clouds draw. The GPU then
    /// samples exactly the texels the CPU twin reads. `None` (the default) bakes the
    /// procedural noise on the GPU, as before.
    pub fn set_cloud_noise(&self, set: Option<Arc<CloudNoiseSet>>) {
        self.lock().cloud_noise = set;
    }

    pub fn cloud_noise(&self) -> Option<Arc<CloudNoiseSet>> {
        self.lock().cloud_noise.clone()
    }

    /// Which noise the clouds sampled in the last frame that drew them.
    pub fn cloud_noise_source(&self) -> CloudNoiseSource {
        self.lock().cloud_noise_source
    }

    /// The clouds' noise textures once made: the shape noise (`Rgba8Unorm`, 128³), the detail
    /// noise (`Rgba8Unorm`, 32³) and the coverage noise (`Rgba32Float`, 256²).
    pub fn cloud_noise_textures(&self) -> Option<[Texture; 3]> {
        self.lock().cloud_noise_textures
    }

    /// How far the wind has carried the clouds so far: x and z in metres.
    pub fn cloud_drift(&self) -> [f64; 2] {
        self.lock().cloud_drift
    }

    /// Sets the drift, as a save or a jump in time would.
    pub fn set_cloud_drift(&self, drift: [f64; 2]) {
        self.lock().cloud_drift = drift;
    }

    /// The clouds of `view`, once a frame of them was built.
    pub fn cloud_outputs(&self, view: ViewId) -> Option<CloudOutputs> {
        self.lock().cloud_outputs.get(&view).copied()
    }

    /// The cloud shadow map (`R32Float`, the share of the light let through) and where it
    /// lies, once one was made.
    pub fn cloud_shadow(&self) -> Option<(CloudShadowFrame, Texture)> {
        self.lock().cloud_shadow
    }

    /// Frames whose clouds were prepared so far.
    pub fn cloud_frames(&self) -> u64 {
        self.lock().cloud_frames
    }

    /// Sky and fog draws so far.
    pub fn draws(&self) -> u64 {
        self.lock().draws
    }

    /// Draws the physically based atmosphere instead of the analytic sky; `None` goes back.
    /// The sun and the moon then come from [`Self::set_sky_inputs`], whatever lighting's sun
    /// is: give lighting's directional light [`crate::ground_light`] of the same inputs, so
    /// lit surfaces match the sky. [`AnalyticSky`] and [`Self::set_sun`] are not used.
    pub fn set_atmosphere(&self, sky: Option<AtmosphereSky>) {
        self.lock().atmosphere = sky;
    }

    pub fn atmosphere(&self) -> Option<AtmosphereSky> {
        self.lock().atmosphere
    }

    /// The frame's sun, moon, stars and weather for the atmosphere: from
    /// [`SkyInputs::from_weather`], or a game's own.
    pub fn set_sky_inputs(&self, inputs: SkyInputs) {
        self.lock().sky_inputs = inputs;
    }

    pub fn sky_inputs(&self) -> SkyInputs {
        self.lock().sky_inputs
    }

    /// The stars the atmosphere draws at night. Until a game sets one, a procedural field of
    /// the naked-eye sky's size is drawn; an empty catalogue draws none.
    pub fn set_star_catalogue(&self, stars: StarCatalogue) {
        let mut s = self.lock();
        s.stars_pending = Some(stars);
        s.stars_set = true;
    }

    /// The atmosphere's textures for `view`, once a frame of it was built.
    pub fn atmosphere_outputs(&self, view: ViewId) -> Option<AtmosphereOutputs> {
        self.lock().outputs.get(&view).copied()
    }

    /// Times the transmittance and multi-scattering tables were baked.
    pub fn lut_bakes(&self) -> u64 {
        self.lock().lut_bakes
    }

    /// Times a view's sky-view table was baked.
    pub fn sky_view_bakes(&self) -> u64 {
        self.lock().sky_view_bakes
    }

    /// GPU milliseconds of the last frame's sky and fog pass per view. Empty without encoder
    /// timestamps.
    pub fn pass_timings(&self, device: &Device) -> Vec<(String, f64)> {
        let s = self.lock();
        let Some(pool) = s.pool else {
            return Vec::new();
        };
        if s.stamps == 0 {
            return Vec::new();
        }
        let Ok(times) = device.read_timestamps(pool, 0, s.stamps) else {
            return Vec::new();
        };
        s.spans
            .iter()
            .filter_map(|(name, slot)| {
                let a = times.get(*slot as usize)?;
                let b = times.get(*slot as usize + 1)?;
                Some((name.clone(), (b - a).max(0.0) / 1.0e6))
            })
            .collect()
    }
}

struct Gpu {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    params: Buffer,
    sun: Buffer,
    /// One texel of 1: every surface takes all of the fog.
    all_fog: Texture,
}

/// What a view's sky-view table was baked for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SkyViewBake {
    generation: u64,
    to_sun: euc_math::Vec3,
    to_moon: euc_math::Vec3,
    /// The lights' illuminance, to see the moon's phase or the sun's brightness change.
    lux: [f32; 2],
    r_km: f32,
    /// The eye's altitude in kilometres: the radius less the ground's, kept apart because
    /// an `f32` radius holds it only to half a metre.
    r_km_altitude: f32,
    steps: u32,
}

impl SkyViewBake {
    /// Whether a table baked for `self` still serves `now`.
    fn serves(&self, now: &SkyViewBake, bottom_km: f32) -> bool {
        let close = |a: f32, b: f32| (a - b).abs() <= 0.005 * a.abs().max(b.abs());
        // A metre near the ground, half a percent of the altitude higher up.
        let _ = bottom_km;
        let altitude = self.r_km_altitude.max(0.0);
        self.generation == now.generation
            && self.steps == now.steps
            && self.to_sun.dot(now.to_sun) >= REBAKE_COS
            && self.to_moon.dot(now.to_moon) >= REBAKE_COS
            && close(self.lux[0], now.lux[0])
            && close(self.lux[1], now.lux[1])
            && (self.r_km_altitude - now.r_km_altitude).abs() <= (0.005 * altitude).max(0.001)
    }
}

struct ViewLuts {
    sky_view: Texture,
    aerial: Texture,
    baked: Option<SkyViewBake>,
}

/// The atmosphere as prepared for this frame.
#[derive(Clone, Copy)]
struct FrameAtmosphere {
    sky: AtmosphereSky,
    inputs: SkyInputs,
    values: FrameValues,
    sky_on: bool,
    stars_on: bool,
    /// A debug view replaces the frame, so nothing is added to it.
    debug: bool,
}

/// A view's cloud targets.
struct CloudView {
    size: [u32; 2],
    color: Texture,
    distance: Texture,
    /// The view's temporal uniform (ENV-16), written in the pass once the graph says whether
    /// the history is usable.
    temporal: Buffer,
    /// Made this frame: no history yet.
    fresh: bool,
}

/// The clouds as prepared for this frame.
#[derive(Clone, Copy)]
struct FrameClouds {
    res_div: u32,
    occlusion: SunOcclusion,
    /// `r.env.cloud_temporal` (ENV-16).
    temporal: bool,
    /// How far the clouds moved since last frame's prepare (x, z in metres).
    moved_m: [f32; 2],
    /// `r.env.cloud_mode = flat` (ENV-23): no view marches; the cached layer is laid over the
    /// sky.
    flat: bool,
    /// The `cloud_density` debug view replaces the frame (ENV-25).
    density: bool,
}

/// A view's fog volumes and uniform.
struct FogView {
    grid: FroxelGrid,
    lit: Texture,
    integrated: Texture,
    uniform: Buffer,
    /// The grid as forward passes read it ([`ForwardFog`]), published as [`FORWARD_FOG`].
    forward: Buffer,
    /// The material volumes' medium per froxel, made the first frame one draws.
    media_acc: Option<Buffer>,
    /// The media target and its grid uniform (ENV-18), made the first frame
    /// `r.env.fog_smoke` is on.
    smoke: Option<(Buffer, Buffer)>,
    /// False until the view has built one frame with this grid, so a new far distance (which
    /// the graph's history does not see) drops the history.
    built: bool,
}

impl FogView {
    /// Destroys every volume and buffer the view holds: RHI handles are not freed on drop
    /// (ENV-29).
    fn destroy(self, device: &Device) {
        device.destroy_texture(self.lit);
        device.destroy_texture(self.integrated);
        device.destroy_buffer(self.uniform);
        device.destroy_buffer(self.forward);
        if let Some(acc) = self.media_acc {
            device.destroy_buffer(acc);
        }
        if let Some((target, grid)) = self.smoke {
            device.destroy_buffer(target);
            device.destroy_buffer(grid);
        }
    }
}

/// The volumetric fog as prepared for this frame.
#[derive(Clone, Copy)]
struct FrameFog {
    media: FogMedia,
    volumes: u32,
    origin: WorldPos,
    cap: f32,
    slices: u32,
    far_m: f32,
    /// 0, or the fog debug view's code (1 media, 2 in-scatter).
    debug: f32,
    /// `r.env.fog_temporal` (ENV-17).
    temporal: bool,
    /// `r.env.fog_smoke` (ENV-18).
    smoke: bool,
}

/// The upper and lower hemisphere colours fed to lighting, and the sky's harmonics when it
/// lights by direction.
type FedLight = (([f32; 3], [f32; 3]), Option<ShL2>);

/// The sky and height fog on the GPU: the analytic sky, or the physically based atmosphere
/// with [`EnvironmentHandle::set_atmosphere`]. Keep its [`EnvironmentHandle`] to change them.
pub struct EnvironmentFeature {
    gpu: Option<Gpu>,
    shared: EnvironmentHandle,
    lighting: Option<LightingHandle>,
    fed: Option<(AnalyticSky, Sun)>,
    /// The hemisphere colours and the harmonics of the analytic sky last fed.
    fed_light: Option<FedLight>,
    /// The sky harmonics this feature gave lighting: only these are its own to replace.
    sh_given: Option<ShL2>,
    views: HashMap<ViewId, Buffer>,
    active: bool,
    wind: Option<WindTexture>,
    /// The world's wind and game time as of the last extract, while following it.
    world_wind: Option<(WindField, f64)>,
    /// The volume built from it, kept so its buffers are reused.
    world_volume: Option<WindVolume>,
    /// The followed volume's GPU evaluator (ENV-13).
    wind_gpu: Option<WindGpu>,
    atmosphere: Option<AtmosphereGpu>,
    frame_atmosphere: Option<FrameAtmosphere>,
    view_luts: HashMap<ViewId, ViewLuts>,
    /// The sky capture's sums on their way back.
    capture_readback: Option<Readback>,
    /// A capture pass was added this frame (one view captures).
    captured_this_frame: bool,
    /// A cubemap face was added this frame.
    cubed_this_frame: bool,
    /// The sky cubemap this feature gave lighting.
    cube_given: Option<SkyCubemap>,
    /// The cloudy sky table (ENV-22) and the cloud layer (ENV-23), and whether they have been
    /// marched whole.
    cloud_sky_table: Option<(Texture, Texture)>,
    cloud_sky_whole: bool,
    /// The step of the table's 16-frame cycle due next (0: a cycle may start).
    cloud_sky_step: u64,
    /// What the clouds and the eye were when the last cycle started, and this frame's.
    cloud_sky_key: Vec<u8>,
    cloud_sky_key_now: Vec<u8>,
    /// The sky-view table was baked since the last cycle started.
    cloud_sky_dirty: bool,
    fog_gpu: Option<FogGpu>,
    /// Made when a material first takes less than all of the fog (ENV-45).
    fog_share: Option<FogShareGpu>,
    fog_views: HashMap<ViewId, FogView>,
    frame_fog: Option<FrameFog>,
    cloud_gpu: Option<CloudGpu>,
    cloud_views: HashMap<ViewId, CloudView>,
    frame_clouds: Option<FrameClouds>,
    /// The main view's eye in the last prepare: where extract samples the weather.
    cloud_eye: Option<WorldPos>,
    /// The world's cover about the eye from the last extract, and the grid time it was
    /// sampled at.
    world_coverage: Option<(CloudCoverage, f64)>,
    /// The game time the drift was last advanced to.
    drift_time: Option<f64>,
    /// The drift at the last prepare, from which the next frame's cloud motion is measured.
    prepared_drift: Option<[f64; 2]>,
    /// The flat mode's held shadow frame and the step of its refresh (ENV-23).
    held_shadow: Option<CloudShadowFrame>,
    held_shadow_step: u64,
    /// The sun occlusion this feature gave lighting, to take back when clouds stop.
    occlusion_given: bool,
    /// Evaluates fog volumes' Volume materials (ENV-15).
    materials: Option<SharedRuntime>,
    /// The fog's inject stage once registered; `Some(None)` when the runtime refused it.
    fog_stage: Option<Option<VolumeStageId>>,
    /// This frame's fog volumes, for the material dispatches.
    frame_fog_volumes: Vec<FogVolume>,
    /// Water and snow on surfaces (ENV-09).
    wetness: Wetness,
    rain: RainOcclusion,
    /// The sea, the lakes and the pools (ENV-07, ENV-38).
    water: Water,
}

impl Default for EnvironmentFeature {
    fn default() -> Self {
        Self::new()
    }
}

/// Timestamp slots: two per span, and two spans a view.
const STAMPS: u32 = 32;

fn sun_from_lighting(s: SunState) -> Sun {
    Sun {
        to_sun: s.to_sun,
        angular_radius_rad: s.angular_radius_rad,
        color: s.color,
        illuminance_lux: s.illuminance_lux,
    }
}

impl EnvironmentFeature {
    pub const NAME: &'static str = "env.sky_fog";

    pub fn new() -> Self {
        Self {
            gpu: None,
            shared: EnvironmentHandle::default(),
            lighting: None,
            fed: None,
            fed_light: None,
            sh_given: None,
            views: HashMap::new(),
            active: false,
            wind: None,
            world_wind: None,
            world_volume: None,
            wind_gpu: None,
            atmosphere: None,
            frame_atmosphere: None,
            view_luts: HashMap::new(),
            capture_readback: None,
            captured_this_frame: false,
            cubed_this_frame: false,
            cube_given: None,
            cloud_sky_table: None,
            cloud_sky_whole: false,
            cloud_sky_step: 0,
            cloud_sky_key: Vec::new(),
            cloud_sky_key_now: Vec::new(),
            cloud_sky_dirty: false,
            fog_gpu: None,
            fog_share: None,
            fog_views: HashMap::new(),
            frame_fog: None,
            cloud_gpu: None,
            cloud_views: HashMap::new(),
            held_shadow: None,
            held_shadow_step: 0,
            frame_clouds: None,
            cloud_eye: None,
            prepared_drift: None,
            world_coverage: None,
            drift_time: None,
            occlusion_given: false,
            materials: None,
            fog_stage: None,
            frame_fog_volumes: Vec::new(),
            wetness: Wetness::default(),
            rain: RainOcclusion::default(),
            water: Water::default(),
        }
    }

    /// Takes the sun from lighting on the CPU too, and feeds lighting the sky's ambient.
    pub fn with_lighting(mut self, lighting: LightingHandle) -> Self {
        self.lighting = Some(lighting);
        self
    }

    /// Fog volumes may name Volume-domain materials ([`FogVolume::material`]), evaluated by
    /// this runtime (ENV-15). The fog registers its inject stage with it the first frame a
    /// material volume appears.
    pub fn with_materials(mut self, runtime: SharedRuntime) -> Self {
        self.materials = Some(runtime);
        self
    }

    /// Registers the inject stage when a material volume first needs it.
    fn ensure_fog_stage(&mut self, volumes: &[FogVolume]) {
        if self.fog_stage.is_some() || !volumes.iter().any(|v| v.material.is_some()) {
            return;
        }
        let Some(runtime) = &self.materials else {
            return;
        };
        let registered = match runtime.lock() {
            Ok(mut rt) => match rt.volume_stage(crate::fog_gpu::FOG_INJECT_STAGE) {
                Some(id) => Ok(id),
                None => rt
                    .add_volume_stage(fog_inject_stage())
                    .map_err(|e| e.to_string()),
            },
            Err(_) => Err("the material runtime's lock is poisoned".to_string()),
        };
        match registered {
            Ok(id) => self.fog_stage = Some(Some(id)),
            Err(e) => {
                self.fog_stage = Some(None);
                self.shared.lock().fog_material_error = Some(e);
            }
        }
    }

    pub fn handle(&self) -> EnvironmentHandle {
        self.shared.clone()
    }

    /// Takes a sky capture that has come back, and starts reading back one the last frame
    /// wrote. Never waits on the GPU.
    fn poll_capture(&mut self, device: &Device) {
        if let Some(readback) = &mut self.capture_readback
            && let Some(result) = readback.try_take()
        {
            self.capture_readback = None;
            let sh = result.ok().and_then(|bytes| capture_from_sums(&bytes));
            let feed = {
                let mut s = self.shared.lock();
                let sh = sh.map(|(clear, lit)| {
                    s.clear_sky_sh = Some(clear);
                    lit
                });
                match sh {
                    Some(sh) => {
                        s.sky_sh = Some(sh);
                        s.sky_captures += 1;
                    }
                    None => s.capture_need = true,
                }
                sh.filter(|_| s.sky_capture)
            };
            if let (Some(sh), Some(lighting)) = (feed, &self.lighting) {
                let (upper, lower) = sh.hemispheres();
                lighting.set_sky(SkyLight {
                    intensity_scale: 1.0,
                    upper_hemisphere_color: upper,
                    lower_hemisphere_color: lower,
                });
                let sh = ShL2 {
                    coeffs: sh.coefficients,
                };
                lighting.set_sky_sh(Some(sh));
                self.sh_given = Some(sh);
                // The analytic sky feeds lighting again when it comes back.
                self.fed = None;
            }
        }
        // The cubemap, once whole, goes to lighting with the capture.
        let cube = {
            let s = self.shared.lock();
            if s.sky_capture && s.atmosphere.is_some() {
                drop(s);
                self.shared.sky_cubemap()
            } else {
                None
            }
        };
        if let (Some(cube), Some(lighting)) = (cube, &self.lighting)
            && self.cube_given != Some(cube)
        {
            lighting.set_sky_cubemap(Some(cube));
            self.cube_given = Some(cube);
        }
        let written = std::mem::take(&mut self.shared.lock().capture_written);
        if written && self.capture_readback.is_none() {
            let started = self
                .atmosphere
                .as_ref()
                .map(|gpu| device.read_buffer_async(gpu.capture_sums, 0, CAPTURE_SUMS_BYTES));
            match started {
                Some(Ok(readback)) => self.capture_readback = Some(readback),
                _ => self.shared.lock().capture_need = true,
            }
        }
    }

    /// Keeps lighting's sky harmonics and cubemap in step with the analytic sky (ENV-31).
    /// `analytic` is whether the sky drawn this frame lights by direction, `None` when no
    /// analytic sky draws. Lighting has this feature's harmonics only while it is lit by the
    /// hemisphere colours fed with them: a sky light of the game's own (a `SkyLight` component,
    /// or a later `set_sky`) would be hidden by them. Harmonics or a cubemap a game set itself
    /// are left alone.
    fn feed_directional_sky(&mut self, analytic: Option<bool>) {
        let Some(lighting) = &self.lighting else {
            return;
        };
        let fed = self
            .fed_light
            .filter(|(pair, _)| lighting.sky_radiance() == Some(*pair));
        let now = lighting.sky_sh();
        let want = match analytic {
            Some(on) => {
                // A captured atmosphere's cubemap shows a sky that is no longer drawn.
                if self.cube_given.is_some() {
                    if lighting.sky_cubemap() == self.cube_given {
                        lighting.set_sky_cubemap(None);
                    }
                    self.cube_given = None;
                }
                // An atmosphere that comes back is captured again, whether or not its sun moved.
                self.shared.lock().capture_need = true;
                fed.filter(|_| on).and_then(|(_, sh)| sh)
            }
            // Lighting keeps the last sky's light, unless the game has given it another.
            None if fed.is_none() && now == self.fed_light.and_then(|(_, sh)| sh) => None,
            None => return,
        };
        if now != want && (now.is_none() || now == self.sh_given) {
            lighting.set_sky_sh(want);
            self.sh_given = want;
        }
    }

    fn view_buffer(&mut self, device: &Device, view: ViewId) -> Option<Buffer> {
        if let Some(b) = self.views.get(&view) {
            return Some(*b);
        }
        let b = device
            .create_buffer(&BufferDesc::new(
                format!("env.view{}", view.0),
                VIEW_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        self.views.insert(view, b);
        Some(b)
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

impl EnvironmentFeature {
    /// The atmosphere's passes for one view: the bake of its two tables, the sky and aerial
    /// perspective composite, and the stars.
    fn build_atmosphere(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        view_buffer: Buffer,
        frame: FrameAtmosphere,
    ) {
        let (Some(gpu), Some(env)) = (&self.atmosphere, &self.gpu) else {
            return;
        };
        let Some(params) = gpu.baked() else { return };
        let luts = match self.view_luts.entry(view.id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let Ok((sky_view, aerial)) = view_textures(ctx.device, view.id.0) else {
                    return;
                };
                entry.insert(ViewLuts {
                    sky_view,
                    aerial,
                    baked: None,
                })
            }
        };
        let lights = frame.sky.lights(&frame.inputs);
        let now = SkyViewBake {
            generation: gpu.generation,
            to_sun: lights[0].to_light,
            to_moon: lights[1].to_light,
            lux: [luma(lights[0].illuminance), luma(lights[1].illuminance)],
            r_km: eye_radius_km(&params, frame.sky.altitude_km(view.position.0.y)),
            r_km_altitude: eye_altitude_km(&params, frame.sky.altitude_km(view.position.0.y)),
            steps: frame.values.sky_view_steps,
        };
        let rebake = !luts
            .baked
            .is_some_and(|baked| baked.serves(&now, params.bottom_km()));
        if rebake {
            luts.baked = Some(now);
        }
        // ENV-22: while clouds draw and capture is on, the cloudy sky table is marched before
        // the capture and the cube read it: whole the first frame, then one texel of each 4 × 4
        // block a frame while anything moved, and a full refresh makes both due again. The
        // flat mode (ENV-23) marches it, and the cloud layer beside it, one texel of each 8 × 8
        // block a frame.
        let mut cloud_sky_march: Option<(u32, [u32; 2], bool)> = None;
        if view.kind == ViewKind::Main && !frame.debug && !self.captured_this_frame {
            self.cloud_sky_dirty |= rebake;
            let capture_on = self.shared.lock().sky_capture;
            let flat = self.frame_clouds.is_some_and(|c| c.flat);
            let drawing = self.frame_clouds.is_some() && self.cloud_gpu.is_some();
            if (capture_on || flat) && drawing {
                let fresh = self.cloud_sky_table.is_none();
                if fresh {
                    let made = (|| -> Result<(Texture, Texture), RenderError> {
                        let size = crate::clouds::CLOUD_SKY_SIZE;
                        Ok((
                            target(ctx.device, CLOUD_SKY_TABLE, size, CLOUD_FORMAT)?,
                            target(ctx.device, CLOUD_SKY_LAYER, size, CLOUD_FORMAT)?,
                        ))
                    })();
                    match made {
                        Ok(tables) => self.cloud_sky_table = Some(tables),
                        Err(_) => return,
                    }
                    self.cloud_sky_whole = false;
                }
                let block = if flat {
                    crate::clouds::CLOUD_FLAT_BLOCK
                } else {
                    CLOUD_UPDATE_BLOCK
                };
                let cycle = u64::from(block * block);
                let mut key = self.cloud_sky_key_now.clone();
                for v in [view.position.0.x, view.position.0.y, view.position.0.z] {
                    key.extend_from_slice(&v.to_le_bytes());
                }
                let mut cycle_done = false;
                if !self.cloud_sky_whole {
                    cloud_sky_march = Some((1, [0, 0], fresh));
                    self.cloud_sky_whole = true;
                    self.cloud_sky_step = 0;
                    self.cloud_sky_key = key;
                    self.cloud_sky_dirty = false;
                    cycle_done = true;
                } else if self.cloud_sky_step > 0
                    || key != self.cloud_sky_key
                    || self.cloud_sky_dirty
                {
                    if self.cloud_sky_step == 0 {
                        self.cloud_sky_key = key;
                        self.cloud_sky_dirty = false;
                    }
                    let step = self.cloud_sky_step % cycle;
                    cloud_sky_march = Some((block, cloud_update_texel_in(step, block), false));
                    self.cloud_sky_step = (step + 1) % cycle;
                    cycle_done = self.cloud_sky_step == 0;
                }
                let mut s = self.shared.lock();
                s.cloud_sky = self.cloud_sky_table.map(|t| t.0);
                s.cloud_layer = self.cloud_sky_table.map(|t| t.1);
                if let Some((stride, _, _)) = cloud_sky_march {
                    let [w, h] = crate::clouds::CLOUD_SKY_SIZE;
                    s.cloud_sky_marches += u64::from((w / stride) * (h / stride));
                }
                if cycle_done {
                    s.capture_need = true;
                    s.cube_due = ALL_FACES;
                }
            } else if let Some((table, layer)) = self.cloud_sky_table.take() {
                ctx.device.destroy_texture(table);
                ctx.device.destroy_texture(layer);
                self.cloud_sky_whole = false;
                self.cloud_sky_step = 0;
                self.cloud_sky_key.clear();
                let mut s = self.shared.lock();
                s.cloud_sky = None;
                s.cloud_layer = None;
                if s.sky_capture {
                    s.capture_need = true;
                    s.cube_due = ALL_FACES;
                }
            }
        }
        // The capture and the cube read the table once it is whole.
        let cloud_tables = self
            .cloud_sky_table
            .filter(|_| self.cloud_sky_whole && view.kind == ViewKind::Main && !frame.debug);
        let capture_on = self.shared.lock().sky_capture;
        let cloud_sky = cloud_tables.map(|t| t.0).filter(|_| capture_on);
        let capture = view.kind == ViewKind::Main && !frame.debug && !self.captured_this_frame && {
            let mut s = self.shared.lock();
            s.capture_need |= rebake;
            let go = s.sky_capture
                && s.capture_need
                && !s.capture_written
                && self.capture_readback.is_none();
            if go {
                s.capture_need = false;
            }
            go
        };
        self.captured_this_frame |= capture;
        // The cubemap: a bake marks every face due; one due face a frame is drawn.
        let cube_face = if view.kind == ViewKind::Main && !frame.debug && !self.cubed_this_frame {
            let mut s = self.shared.lock();
            if rebake {
                s.cube_due = ALL_FACES;
            }
            let next = s.cube_next;
            let face = (0..6)
                .map(|k| (next + k) % 6)
                .find(|f| s.cube_due & (1 << f) != 0)
                .filter(|_| s.sky_capture);
            if let Some(f) = face {
                s.cube_due &= !(1u8 << f);
                s.cube_next = (f + 1) % 6;
            }
            face
        } else {
            None
        };
        self.cubed_this_frame |= cube_face.is_some();
        // The table is read with what it was baked for.
        let baked = luts.baked.unwrap_or(now);
        let axes = SkyViewFrame::toward(baked.to_sun);
        let eye_y = view.position.0.y as f32;
        let view_bytes: Vec<u8> = [
            eye_y,
            baked.r_km,
            baked.r_km_altitude,
            0.0,
            axes.x.x,
            axes.x.y,
            axes.x.z,
            0.0,
            axes.z.x,
            axes.z.y,
            axes.z.z,
            0.0,
        ]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
        let (sky_view, aerial) = (luts.sky_view, luts.aerial);
        {
            let mut s = self.shared.lock();
            s.sky_view_bakes += u64::from(rebake);
            s.outputs.insert(
                view.id,
                AtmosphereOutputs {
                    transmittance_lut: gpu.transmittance,
                    multi_scatter_lut: gpu.multi_scatter,
                    sky_view_lut: sky_view,
                    aerial_perspective: aerial,
                },
            );
        }
        let aerial_on = frame.values.aerial;
        let state = |written: bool| {
            if written {
                TextureState::Undefined
            } else {
                TextureState::ShaderRead
            }
        };
        graph.import_texture(SKY_VIEW_LUT, sky_view, state(rebake));
        graph.import_texture(AERIAL_VOLUME, aerial, state(aerial_on));
        let view_layout = ctx.view_layout;
        let (uniform, sampler) = (gpu.uniform, gpu.sampler);
        let (transmittance, multi) = (gpu.transmittance, gpu.multi_scatter);

        if rebake || aerial_on {
            let (sky_pipeline, sky_layout) = (gpu.sky_view_pipeline, gpu.sky_view_layout);
            let (aerial_pipeline, aerial_layout) = (gpu.aerial_pipeline, gpu.aerial_layout);
            let shared = self.shared.clone();
            let bytes = view_bytes.clone();
            let name = format!("view{}/{ATMOSPHERE_PASS}", view.id.0);
            graph.add_pass(
                ATMOSPHERE_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    let mut write = |on: bool, name: &str| {
                        pass.texture(name)
                            .filter(|_| on)
                            .map(|t| pass.write_texture(t, TextureWrite::Storage))
                    };
                    let sky_out = write(rebake, SKY_VIEW_LUT);
                    let aerial_out = write(aerial_on, AERIAL_VOLUME);
                    Box::new(move |ctx| {
                        ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                        let slot = shared.lock().span(&name);
                        if let Some((pool, slot)) = slot {
                            ctx.encoder.write_timestamp(pool.at(slot));
                        }
                        if let Some(target) = sky_out.and_then(|t| ctx.texture(t)) {
                            ctx.encoder
                                .begin_compute_pass(&ComputePassDesc::new("env.sky_view"));
                            ctx.encoder.set_pipeline(sky_pipeline);
                            ctx.bind_sequential(
                                0,
                                "env.sky_view",
                                sky_layout,
                                [
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Texture(multi),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::Texture(target),
                                ],
                            );
                            let [w, h] = SKY_VIEW_LUT_SIZE;
                            ctx.encoder.dispatch(w.div_ceil(8), h.div_ceil(8), 1);
                            ctx.encoder.end_compute_pass();
                        }
                        if let (Some(target), Some(view_uniforms)) =
                            (aerial_out.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                        {
                            ctx.encoder
                                .begin_compute_pass(&ComputePassDesc::new("env.aerial"));
                            ctx.encoder.set_pipeline(aerial_pipeline);
                            ctx.bind_sequential(
                                0,
                                "env.view",
                                view_layout,
                                [BindingResource::buffer(view_uniforms)],
                            );
                            ctx.bind_sequential(
                                1,
                                "env.aerial",
                                aerial_layout,
                                [
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Texture(multi),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::Texture(target),
                                ],
                            );
                            let [w, h, _] = AERIAL_VOLUME_SIZE;
                            ctx.encoder.dispatch(w.div_ceil(8), h.div_ceil(8), 1);
                            ctx.encoder.end_compute_pass();
                        }
                        if let Some((pool, slot)) = slot {
                            ctx.encoder.write_timestamp(pool.at(slot + 1));
                            ctx.encoder.resolve_timestamps(pool, slot, 2);
                        }
                    })
                },
            );
        }

        if let Some((table, layer)) = cloud_tables {
            let fresh = cloud_sky_march.is_some_and(|(_, _, fresh)| fresh);
            let state = if fresh {
                TextureState::Undefined
            } else {
                TextureState::ShaderRead
            };
            graph.import_texture(CLOUD_SKY_TABLE, table, state);
            graph.import_texture(CLOUD_SKY_LAYER, layer, state);
        }
        if let (Some((stride, first, _)), Some(clouds), Some(frame_clouds)) =
            (cloud_sky_march, &self.cloud_gpu, self.frame_clouds)
            && let Some((cover_map, _)) = &clouds.cover_map
        {
            let (pipeline, layout, pick) =
                (clouds.sky_pipeline, clouds.sky_layout, clouds.sky_pick);
            let cloud_resources = [
                BindingResource::buffer(clouds.uniform),
                BindingResource::buffer(uniform),
                BindingResource::buffer(view_buffer),
                BindingResource::Texture(*cover_map),
                BindingResource::Texture(clouds.cover_noise),
                BindingResource::Texture(clouds.shape),
                BindingResource::Texture(clouds.detail),
                BindingResource::Sampler(clouds.noise_sampler),
                BindingResource::Texture(transmittance),
                BindingResource::Texture(multi),
            ];
            let shadow_map = frame_clouds.occlusion.texture;
            let pick_bytes: Vec<u8> = [stride, first[0], first[1], 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let bytes = view_bytes.clone();
            let shared = self.shared.clone();
            let name = format!("view{}/{CLOUD_SKY_PASS}", view.id.0);
            graph.add_pass(
                CLOUD_SKY_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    // The capture and the cube read the table on later frames too.
                    pass.side_effect();
                    let sky_lut = pass
                        .texture(SKY_VIEW_LUT)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled));
                    let out = pass
                        .texture(CLOUD_SKY_TABLE)
                        .map(|t| pass.write_texture(t, TextureWrite::Storage));
                    let layer_out = pass
                        .texture(CLOUD_SKY_LAYER)
                        .map(|t| pass.write_texture(t, TextureWrite::Storage));
                    Box::new(move |ctx| {
                        let (Some(sky_lut), Some(out), Some(layer_out), Some(view_uniforms)) = (
                            sky_lut.and_then(|t| ctx.texture(t)),
                            out.and_then(|t| ctx.texture(t)),
                            layer_out.and_then(|t| ctx.texture(t)),
                            ctx.view_uniforms(),
                        ) else {
                            return;
                        };
                        ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                        ctx.encoder.update_buffer(pick, 0, &pick_bytes);
                        let slot = shared.lock().span(&name);
                        if let Some((pool, slot)) = slot {
                            ctx.encoder.write_timestamp(pool.at(slot));
                        }
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(CLOUD_SKY_PASS));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        let mut resources = cloud_resources.to_vec();
                        resources.extend([
                            BindingResource::Texture(sky_lut),
                            BindingResource::Sampler(sampler),
                            BindingResource::Texture(shadow_map),
                            BindingResource::buffer(pick),
                            BindingResource::Texture(out),
                            BindingResource::Texture(layer_out),
                        ]);
                        ctx.bind_sequential(1, CLOUD_SKY_PASS, layout, resources);
                        let [w, h] = crate::clouds::CLOUD_SKY_SIZE;
                        ctx.encoder
                            .dispatch((w / stride).div_ceil(8), (h / stride).div_ceil(8), 1);
                        ctx.encoder.end_compute_pass();
                        if let Some((pool, slot)) = slot {
                            ctx.encoder.write_timestamp(pool.at(slot + 1));
                            ctx.encoder.resolve_timestamps(pool, slot, 2);
                        }
                    })
                },
            );
        }
        let (no_cloud_sky, capture_clouds) = (gpu.no_cloud_sky, gpu.capture_clouds);
        let clouds_in_sky = cloud_sky.is_some();

        if capture {
            let (pipeline, layout, sums) =
                (gpu.capture_pipeline, gpu.capture_layout, gpu.capture_sums);
            let shared = self.shared.clone();
            let bytes = view_bytes.clone();
            graph.add_pass(
                SKY_CAPTURE_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    // Its result leaves the graph by a readback.
                    pass.side_effect();
                    let sky_lut = pass
                        .texture(SKY_VIEW_LUT)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled));
                    let table = pass
                        .texture(CLOUD_SKY_TABLE)
                        .filter(|_| clouds_in_sky)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled));
                    Box::new(move |ctx| {
                        let Some(sky_lut) = sky_lut.and_then(|t| ctx.texture(t)) else {
                            shared.lock().capture_need = true;
                            return;
                        };
                        let table = table.and_then(|t| ctx.texture(t));
                        ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                        let on = u32::from(table.is_some());
                        let flag: Vec<u8> =
                            [on, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
                        ctx.encoder.update_buffer(capture_clouds, 0, &flag);
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(SKY_CAPTURE_PASS));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            SKY_CAPTURE_PASS,
                            layout,
                            [
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(view_buffer),
                                BindingResource::Texture(transmittance),
                                BindingResource::Texture(multi),
                                BindingResource::Texture(sky_lut),
                                BindingResource::Sampler(sampler),
                                BindingResource::buffer(sums),
                                BindingResource::Texture(table.unwrap_or(no_cloud_sky)),
                                BindingResource::buffer(capture_clouds),
                            ],
                        );
                        ctx.encoder.dispatch(SKY_CAPTURE_GROUPS, 1, 1);
                        ctx.encoder.end_compute_pass();
                        shared.lock().capture_written = true;
                    })
                },
            );
        }

        if let Some(face) = cube_face {
            let (pipeline, layout, targets, cubemap) = (
                gpu.cubemap_pipeline,
                gpu.cubemap_layout,
                gpu.cube_targets,
                gpu.cubemap,
            );
            let mips = SKY_CUBEMAP_MIPS as usize;
            let views = gpu.cube_views[face as usize * mips..(face as usize + 1) * mips].to_vec();
            let target_bytes = cube_target_bytes(face, clouds_in_sky);
            let shared = self.shared.clone();
            let bytes = view_bytes.clone();
            graph.add_pass(
                SKY_CUBEMAP_PASS,
                InsertionPoint::Lighting,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    // It writes a texture the graph does not hold, read by lighting next frame.
                    pass.side_effect();
                    let sky_lut = pass
                        .texture(SKY_VIEW_LUT)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled));
                    let table = pass
                        .texture(CLOUD_SKY_TABLE)
                        .filter(|_| clouds_in_sky)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled));
                    Box::new(move |ctx| {
                        let (Some(sky_lut), true) = (
                            sky_lut.and_then(|t| ctx.texture(t)),
                            table.is_some() == clouds_in_sky,
                        ) else {
                            shared.lock().cube_due |= 1 << face;
                            return;
                        };
                        let table = table.and_then(|t| ctx.texture(t)).unwrap_or(no_cloud_sky);
                        ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                        ctx.encoder.update_buffer(targets, 0, &target_bytes);
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(SKY_CUBEMAP_PASS));
                        ctx.encoder.set_pipeline(pipeline);
                        for (mip, view) in views.iter().enumerate() {
                            ctx.bind_sequential(
                                0,
                                SKY_CUBEMAP_PASS,
                                layout,
                                [
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Texture(multi),
                                    BindingResource::Texture(sky_lut),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::Buffer {
                                        buffer: targets,
                                        offset: CUBE_TARGET_STRIDE * mip as u64,
                                        size: Some(CUBE_TARGET_BYTES),
                                    },
                                    BindingResource::View(*view),
                                    BindingResource::Texture(table),
                                ],
                            );
                            let n = cube_mip_size(mip as u32).div_ceil(8);
                            ctx.encoder.dispatch(n, n, 1);
                        }
                        ctx.encoder.end_compute_pass();
                        let mut s = shared.lock();
                        s.cube_drawn |= 1 << face;
                        s.cube_texture = Some(cubemap);
                        s.sky_cube_faces += 1;
                    })
                },
            );
        }

        let (pipeline, layout) = (gpu.composite_pipeline, gpu.composite_layout);
        let Some(all_fog) = self.gpu.as_ref().map(|g| g.all_fog) else {
            return;
        };
        let env_params = env.params;
        let shared = self.shared.clone();
        let bytes = view_bytes;
        let name = format!("view{}/{SKY_FOG_PASS}", view.id.0);
        graph.add_pass(
            SKY_FOG_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let mut read = |name: &str| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                };
                let depth = read(GBUFFER_DEPTH);
                let sky_lut = read(SKY_VIEW_LUT);
                let aerial_lut = read(AERIAL_VOLUME);
                let share = read(FOG_SHARE);
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(sky_lut), Some(aerial_lut), Some(view_uniforms)) = (
                        depth.and_then(|t| ctx.texture(t)),
                        sky_lut.and_then(|t| ctx.texture(t)),
                        aerial_lut.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let share = share.and_then(|t| ctx.texture(t));
                    ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                    let slot = {
                        let mut s = shared.lock();
                        s.draws += 1;
                        s.span(&name)
                    };
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            "env.sky_atmosphere",
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(env_params),
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(view_buffer),
                                BindingResource::Texture(transmittance),
                                BindingResource::Texture(multi),
                                BindingResource::Texture(sky_lut),
                                BindingResource::Texture(aerial_lut),
                                BindingResource::Sampler(sampler),
                                BindingResource::Texture(share.unwrap_or(all_fog)),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );

        let atmosphere = (gpu.uniform, gpu.sampler, gpu.transmittance);
        if let Some((stars, count)) = gpu.stars
            && frame.stars_on
            && frame.sky_on
            && !frame.debug
        {
            Self::add_stars(
                graph,
                &self.shared,
                (view_layout, gpu.stars_pipeline, gpu.stars_layout),
                (env_params, uniform, view_buffer, transmittance, sampler),
                (stars, count),
            );
        }
        if !frame.debug {
            self.build_clouds(view, graph, ctx, view_buffer, atmosphere);
        } else if self.frame_clouds.is_some_and(|c| c.density) {
            self.build_cloud_density(graph, ctx);
        }
    }

    /// The star field's pass.
    fn add_stars(
        graph: &mut RenderGraph,
        shared: &EnvironmentHandle,
        (view_layout, pipeline, layout): (BindGroupLayout, PipelineHandle, BindGroupLayout),
        (env_params, uniform, view_buffer, transmittance, sampler): (
            Buffer,
            Buffer,
            Buffer,
            Texture,
            euc_rhi::Sampler,
        ),
        (stars, count): (Buffer, u32),
    ) {
        let shared = shared.clone();
        graph.add_pass(
            STARS_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(view_uniforms)) =
                        (depth.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    shared.lock().star_draws += 1;
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            "env.stars",
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(env_params),
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(view_buffer),
                                BindingResource::Texture(transmittance),
                                BindingResource::Sampler(sampler),
                                BindingResource::buffer(stars),
                            ],
                        );
                        ctx.encoder.draw(6, count, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }
}

impl EnvironmentFeature {
    /// The volumetric fog's passes for one view: light the froxels, integrate them, lay the
    /// result over the lit HDR. Perspective views only: an orthographic view keeps no fog.
    fn build_fog(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let (Some(frame), Some(gpu)) = (self.frame_fog, &self.fog_gpu) else {
            return;
        };
        if !matches!(view.projection, Projection::Perspective { .. }) {
            return;
        }
        // Over the view's allocation, so a dynamic-resolution step keeps the grid, its textures
        // and its history; froxels past the render rectangle clamp to its edge (POST-18).
        let [alloc_w, alloc_h] = view.alloc_size();
        let grid = FroxelGrid::for_view(
            alloc_w.max(view.width),
            alloc_h.max(view.height),
            frame.slices,
            frame.far_m,
        );
        // The light and integrate passes fill only the froxels over the render rectangle
        // (POST-27).
        let drawn = grid.drawn(view.width, view.height);
        let fog_view = match self.fog_views.get(&view.id) {
            Some(v) if v.grid == grid => v,
            _ => {
                if let Some(old) = self.fog_views.remove(&view.id) {
                    old.destroy(ctx.device);
                }
                let made = (|| -> Result<FogView, RenderError> {
                    let forward = ctx.device.create_buffer(&BufferDesc::new(
                        format!("env.fog_forward{}", view.id.0),
                        ForwardFog::BYTES,
                        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                    ))?;
                    let published = ForwardFog {
                        dims: grid.size,
                        tile_px: FOG_TILE_PX,
                        far_m: grid.far_m,
                    };
                    ctx.device.write_buffer(forward, 0, &published.to_bytes())?;
                    Ok(FogView {
                        forward,
                        grid,
                        lit: fog_texture(ctx.device, &format!("env.fog_lit{}", view.id.0), &grid)?,
                        integrated: fog_texture(
                            ctx.device,
                            &format!("env.fog_integrated{}", view.id.0),
                            &grid,
                        )?,
                        uniform: ctx.device.create_buffer(&BufferDesc::new(
                            format!("env.fog{}", view.id.0),
                            FOG_UNIFORM_BYTES,
                            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                        ))?,
                        media_acc: None,
                        smoke: None,
                        built: false,
                    })
                })();
                let Ok(made) = made else { return };
                self.fog_views.entry(view.id).or_insert(made)
            }
        };
        let (lit, integrated, uniform, forward_fog) = (
            fog_view.lit,
            fog_view.integrated,
            fog_view.uniform,
            fog_view.forward,
        );
        let fresh = !fog_view.built;
        let near_m = match view.projection {
            Projection::Perspective { near, .. } => near,
            _ => 0.0,
        };
        // Material volumes: each one's dispatch, and the froxels it can cover in this view.
        let mut material_mask = 0u64;
        let mut injects: Vec<(u32, VolumeDispatch, [u32; 3], [u32; 3])> = Vec::new();
        if let (Some(runtime), Some(Some(stage))) = (&self.materials, self.fog_stage)
            && let Ok(mut rt) = runtime.lock()
        {
            for (i, v) in self
                .frame_fog_volumes
                .iter()
                .enumerate()
                .take(frame.volumes as usize)
            {
                let Some(dispatch) = v.material.and_then(|m| rt.volume_dispatch(Some(m), stage))
                else {
                    continue;
                };
                material_mask |= 1 << i;
                if let Some((lo, hi)) = grid.volume_range(view, v, near_m) {
                    injects.push((i as u32, dispatch, lo, hi));
                }
            }
        }
        let media_acc = if material_mask != 0 {
            let fog_view = self.fog_views.get_mut(&view.id).expect("the view's fog");
            if fog_view.media_acc.is_none() {
                fog_view.media_acc = ctx
                    .device
                    .create_buffer(&BufferDesc::new(
                        format!("env.fog_media{}", view.id.0),
                        grid.froxels().max(1) * MEDIA_ACC_BYTES,
                        BufferUsage::STORAGE | BufferUsage::COPY_DST,
                    ))
                    .ok();
            }
            fog_view.media_acc
        } else {
            None
        };
        let material_mask = media_acc.map(|_| material_mask);
        if material_mask.is_some() {
            let mut s = self.shared.lock();
            s.fog_material_dispatches += injects.len() as u64;
            s.fog_material_fallbacks += injects.iter().filter(|d| d.1.fallback).count() as u64;
        }
        let mut target_bytes = vec![0u8; injects.len() * INJECT_TARGET_STRIDE as usize];
        for (k, (index, _, lo, hi)) in injects.iter().enumerate() {
            let at = k * INJECT_TARGET_STRIDE as usize;
            target_bytes[at..at + 32].copy_from_slice(&inject_target_bytes(*index, *lo, *hi));
        }
        // Temporal fog (ENV-17): this frame's jitter and the view's history pair, a layer a
        // slice.
        let temporal = frame.temporal.then(|| fog_jitter(ctx.frame));
        let history = temporal.map(|_| {
            let mut desc = GraphTextureDesc::new(grid.size[0], grid.size[1], FOG_FORMAT);
            desc.layers = grid.size[2] as u16;
            graph.history_texture(view.id, FOG_HISTORY, desc)
        });
        // The media target (ENV-18): made on first use, its grid written each frame (the
        // jitter moves).
        let smoke = if frame.smoke {
            let fog_view = self.fog_views.get_mut(&view.id).expect("the view's fog");
            if fog_view.smoke.is_none() {
                let made = (|| -> Result<(Buffer, Buffer), RenderError> {
                    let target = ctx.device.create_buffer(&BufferDesc::new(
                        format!("env.fog_smoke{}", view.id.0),
                        grid.froxels().max(1) * MEDIA_FROXEL_BYTES,
                        BufferUsage::STORAGE | BufferUsage::COPY_DST,
                    ))?;
                    let uniform = ctx.device.create_buffer(&BufferDesc::new(
                        format!("env.fog_smoke_grid{}", view.id.0),
                        MediaGrid::BYTES,
                        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                    ))?;
                    Ok((target, uniform))
                })();
                fog_view.smoke = made.ok();
            }
            fog_view.smoke.filter(|(_, uniform)| {
                let published = MediaGrid {
                    dims: grid.size,
                    tile_px: FOG_TILE_PX,
                    far_m: grid.far_m,
                    near_m,
                    jitter: temporal.unwrap_or([0.0; 3]),
                };
                ctx.device
                    .write_buffer(*uniform, 0, &published.to_bytes())
                    .is_ok()
            })
        } else {
            None
        };
        if let Some(v) = self.fog_views.get_mut(&view.id) {
            v.built = true;
        }
        {
            let mut s = self.shared.lock();
            s.fog_frames += 1;
            s.fog_outputs.insert(
                view.id,
                FogOutputs {
                    grid,
                    dispatched: drawn,
                    lit_media: lit,
                    integrated,
                    jitter: temporal.unwrap_or([0.0; 3]),
                    smoke: smoke.is_some(),
                    history: false,
                },
            );
        }
        let bytes = fog_uniform(
            &grid,
            frame.volumes,
            &frame.media,
            frame.origin,
            frame.cap,
            frame.debug,
            near_m,
            self.frame_clouds.as_ref().map(|c| &c.occlusion),
            material_mask,
            temporal,
            smoke.is_some(),
        );
        let occlusion = self
            .frame_clouds
            .map_or(gpu.no_occlusion, |c| c.occlusion.texture);
        graph.import_texture(FOG_LIT, lit, TextureState::Undefined);
        graph.import_texture(FOG_INTEGRATED, integrated, TextureState::Undefined);
        graph.import_buffer(FORWARD_FOG, forward_fog, AccessScope::UNIFORM);
        if let Some((target, grid_uniform)) = smoke {
            // Cleared before anything writes it: writers add at `MaterialResolve`, so the
            // insertion points order the three passes whatever order the features build in.
            graph.import_buffer(MEDIA_TARGET, target, AccessScope::SHADER_READ);
            graph.import_buffer(MEDIA_GRID, grid_uniform, AccessScope::UNIFORM);
            graph.add_pass(
                FOG_SMOKE_CLEAR_PASS,
                InsertionPoint::PreDepth,
                PassKind::Copy,
                move |pass| {
                    let target = pass
                        .buffer(MEDIA_TARGET)
                        .map(|b| pass.write_buffer(b, BufferWrite::Copy));
                    Box::new(move |ctx| {
                        if let Some(b) = target.and_then(|t| ctx.buffer(t)) {
                            ctx.encoder.clear_buffer(b, 0, None);
                        }
                    })
                },
            );
        }
        let view_layout = ctx.view_layout;
        let bindings = ctx.scene.forward_bindings();
        let (light_pipeline, light_layout, forward_layout, volumes) = (
            gpu.light_pipeline,
            gpu.light_layout,
            gpu.forward_layout,
            gpu.volumes,
        );
        let (inject_layout, inject_target_layout, inject_targets) = (
            gpu.inject_layout,
            gpu.inject_target_layout,
            gpu.inject_targets,
        );
        let media = media_acc.unwrap_or(gpu.no_media);
        let (no_history, no_history_out) = (gpu.no_history, gpu.no_history_out);
        let view_id = view.id;
        let shared = self.shared.clone();
        let name = format!("view{}/{FOG_LIGHT_PASS}", view.id.0);
        graph.add_pass(
            FOG_LIGHT_PASS,
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let reads = ForwardLightReads::declare(pass);
                let smoke_read = smoke
                    .and_then(|_| pass.buffer(MEDIA_TARGET))
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                let out = pass
                    .texture(FOG_LIT)
                    .map(|t| pass.write_texture(t, TextureWrite::Storage));
                let history = history.map(|h| {
                    (
                        pass.read_texture(h.previous, TextureRead::Sampled),
                        pass.write_texture(h.current, TextureWrite::Storage),
                    )
                });
                let mut bytes = bytes;
                Box::new(move |ctx| {
                    let (Some(out), Some(view_uniforms)) =
                        (out.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    let (history_in, history_out, blend) = match history {
                        Some((previous, current)) => {
                            let (Some(p), Some(c)) = (ctx.texture(previous), ctx.texture(current))
                            else {
                                return;
                            };
                            (p, c, !fresh && ctx.resources.history_valid(previous))
                        }
                        None => (no_history, no_history_out, false),
                    };
                    let smoke_target = smoke_read.and_then(|b| ctx.buffer(b)).unwrap_or(media);
                    let at = FOG_HISTORY_FLAG_OFFSET;
                    bytes[at..at + 4].copy_from_slice(&u32::from(blend).to_le_bytes());
                    if let Some(o) = shared.lock().fog_outputs.get_mut(&view_id) {
                        o.history = blend;
                    }
                    ctx.encoder.update_buffer(uniform, 0, &bytes);
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    let forward = BindGroupDesc {
                        label: "env.fog_forward".into(),
                        layout: forward_layout,
                        entries: reads.entries(ctx, &bindings),
                    };
                    let view_group = BindGroupDesc::sequential(
                        "env.view",
                        view_layout,
                        vec![BindingResource::buffer(view_uniforms)],
                    );
                    // The material volumes' media first, each dispatch in its own pass so the
                    // next sees what it added.
                    if let Some(acc) = media_acc {
                        ctx.encoder.clear_buffer(acc, 0, None);
                        if !target_bytes.is_empty() {
                            ctx.encoder.update_buffer(inject_targets, 0, &target_bytes);
                        }
                        for (k, (_, dispatch, lo, hi)) in injects.iter().enumerate() {
                            ctx.encoder
                                .begin_compute_pass(&ComputePassDesc::new(FOG_INJECT_PASS));
                            ctx.encoder.set_pipeline(dispatch.pipeline);
                            ctx.bind_desc(0, &view_group);
                            ctx.bind_sequential(
                                1,
                                FOG_INJECT_PASS,
                                inject_layout,
                                [
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(volumes),
                                    BindingResource::buffer(acc),
                                ],
                            );
                            ctx.bind_sequential(
                                2,
                                FOG_INJECT_PASS,
                                inject_target_layout,
                                [BindingResource::Buffer {
                                    buffer: inject_targets,
                                    offset: k as u64 * INJECT_TARGET_STRIDE,
                                    size: Some(32),
                                }],
                            );
                            ctx.encoder.set_bind_group(3, dispatch.bind_group);
                            let n = [0, 1, 2].map(|a| (hi[a] - lo[a]).div_ceil(4));
                            ctx.encoder.dispatch(n[0], n[1], n[2]);
                            ctx.encoder.end_compute_pass();
                        }
                    }
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new(FOG_LIGHT_PASS));
                    ctx.encoder.set_pipeline(light_pipeline);
                    ctx.bind_desc(0, &view_group);
                    ctx.bind_sequential(
                        1,
                        FOG_LIGHT_PASS,
                        light_layout,
                        [
                            BindingResource::buffer(uniform),
                            BindingResource::buffer(volumes),
                            BindingResource::Texture(out),
                            BindingResource::Texture(occlusion),
                            BindingResource::buffer(media),
                            BindingResource::Texture(history_in),
                            BindingResource::Texture(history_out),
                            BindingResource::buffer(smoke_target),
                        ],
                    );
                    ctx.bind_desc(2, &forward);
                    let [x, y, z] = drawn;
                    ctx.encoder
                        .dispatch(x.div_ceil(4), y.div_ceil(4), z.div_ceil(4));
                    ctx.encoder.end_compute_pass();
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );

        let (integrate_pipeline, integrate_layout) = (gpu.integrate_pipeline, gpu.integrate_layout);
        let shared = self.shared.clone();
        let name = format!("view{}/{FOG_INTEGRATE_PASS}", view.id.0);
        graph.add_pass(
            FOG_INTEGRATE_PASS,
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let lit = pass
                    .texture(FOG_LIT)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let out = pass
                    .texture(FOG_INTEGRATED)
                    .map(|t| pass.write_texture(t, TextureWrite::Storage));
                Box::new(move |ctx| {
                    let (Some(lit), Some(out), Some(view_uniforms)) = (
                        lit.and_then(|t| ctx.texture(t)),
                        out.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new(FOG_INTEGRATE_PASS));
                    ctx.encoder.set_pipeline(integrate_pipeline);
                    ctx.bind_sequential(
                        0,
                        "env.view",
                        view_layout,
                        [BindingResource::buffer(view_uniforms)],
                    );
                    ctx.bind_sequential(
                        1,
                        FOG_INTEGRATE_PASS,
                        integrate_layout,
                        [
                            BindingResource::buffer(uniform),
                            BindingResource::Texture(lit),
                            BindingResource::Texture(out),
                        ],
                    );
                    let [x, y, _] = drawn;
                    ctx.encoder.dispatch(x.div_ceil(8), y.div_ceil(8), 1);
                    ctx.encoder.end_compute_pass();
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );

        let (apply_pipeline, apply_layout, apply_fog_layout) =
            (gpu.apply_pipeline, gpu.apply_layout, gpu.apply_fog_layout);
        let fog_sampler = ctx.scene.forward_bindings().fog_sampler;
        let Some(all_fog) = self.gpu.as_ref().map(|g| g.all_fog) else {
            return;
        };
        let shared = self.shared.clone();
        let name = format!("view{}/{FOG_APPLY_PASS}", view.id.0);
        graph.add_pass(
            FOG_APPLY_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let fog = pass
                    .texture(FOG_INTEGRATED)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let share = pass
                    .texture(FOG_SHARE)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(fog), Some(view_uniforms)) = (
                        depth.and_then(|t| ctx.texture(t)),
                        fog.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let share = share.and_then(|t| ctx.texture(t));
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(apply_pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            FOG_APPLY_PASS,
                            apply_layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(uniform),
                                BindingResource::Texture(share.unwrap_or(all_fog)),
                            ],
                        );
                        ctx.bind(
                            2,
                            "env.fog_apply.forward",
                            apply_fog_layout,
                            [
                                BindGroupEntry {
                                    binding: 10,
                                    resource: BindingResource::buffer(forward_fog),
                                },
                                BindGroupEntry {
                                    binding: 11,
                                    resource: BindingResource::Texture(fog),
                                },
                                BindGroupEntry {
                                    binding: 12,
                                    resource: BindingResource::Sampler(fog_sampler),
                                },
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );
    }
}

/// Uploads `volume` into the wind texture `wind`, a new one if its size changed, and tells
/// the handle where it is.
fn upload_wind(
    wind: &mut Option<WindTexture>,
    shared: &EnvironmentHandle,
    device: &Device,
    volume: &WindVolume,
) -> Result<(), RenderError> {
    match wind.as_ref().filter(|t| t.size() == volume.size()) {
        Some(texture) => texture.upload(device, volume)?,
        None => {
            if let Some(old) = wind.take() {
                device.destroy_texture(old.texture());
            }
            *wind = Some(WindTexture::new(device, volume)?);
        }
    }
    let mut s = shared.lock();
    s.wind = wind.as_ref().map(WindTexture::texture);
    s.wind_bounds = Some((volume.min_corner(), volume.extent_m()));
    Ok(())
}

impl EnvironmentFeature {
    /// Evaluates the world's wind (from the last extract) around the main view on the GPU,
    /// straight into the wind texture (ENV-13).
    fn follow_wind_gpu(
        &mut self,
        ctx: &PrepareContext<'_>,
        follow: WorldWind,
    ) -> Result<(), RenderError> {
        let eye = ctx
            .views
            .iter()
            .find(|view| view.kind == ViewKind::Main)
            .or(ctx.views.first())
            .map(|view| view.position);
        let (Some((field, t)), Some(eye)) = (self.world_wind.as_ref(), eye) else {
            return Ok(());
        };
        self.world_volume = None;
        let size = follow.size.map(|s| s.max(1));
        let extent = follow.extent_m;
        let corner = WorldPos(euc_math::DVec3::new(
            eye.0.x - f64::from(extent.x) * 0.5,
            follow.ground_y_m,
            eye.0.z - f64::from(extent.z) * 0.5,
        ));
        let reuse = self
            .wind
            .as_ref()
            .is_some_and(|w| w.is_storage() && w.size() == size);
        if !reuse {
            if let Some(old) = self.wind.take() {
                ctx.device.destroy_texture(old.texture());
            }
            self.wind = Some(WindTexture::storage(ctx.device, size)?);
        }
        if self.wind_gpu.is_none() {
            self.wind_gpu = Some(WindGpu::new(ctx)?);
        }
        let (Some(gpu), Some(texture)) = (self.wind_gpu.as_mut(), self.wind.as_ref()) else {
            return Ok(());
        };
        gpu.run(
            ctx.device,
            field,
            *t,
            corner,
            size,
            extent,
            texture.texture(),
        )?;
        let mut s = self.shared.lock();
        s.wind = Some(texture.texture());
        s.wind_bounds = Some((corner, extent));
        s.gpu_wind_frames += 1;
        Ok(())
    }
}

/// Samples the world's wind (`world_wind`, from the last extract) around the main view into
/// the followed volume `kept`, reused while its size holds, and uploads it.
fn follow_wind(
    ctx: &PrepareContext<'_>,
    follow: WorldWind,
    world_wind: Option<&(WindField, f64)>,
    kept: &mut Option<WindVolume>,
    wind: &mut Option<WindTexture>,
    shared: &EnvironmentHandle,
) -> Result<(), RenderError> {
    let eye = ctx
        .views
        .iter()
        .find(|view| view.kind == ViewKind::Main)
        .or(ctx.views.first())
        .map(|view| view.position);
    let (Some((field, t)), Some(eye)) = (world_wind, eye) else {
        return Ok(());
    };
    let size = follow.size.map(|s| s.max(1));
    let volume = match kept {
        Some(volume) if volume.size() == size && volume.extent_m() == follow.extent_m => volume,
        _ => kept.insert(WindVolume::new(follow.size, follow.extent_m)),
    };
    volume.rebuild(field, eye, follow.ground_y_m, *t);
    upload_wind(wind, shared, ctx.device, volume)
}

impl EnvironmentFeature {
    /// Takes the clipmap's changed rows and the frame's [`WetnessParams`] (ENV-09).
    fn extract_wetness(&mut self, world: &euc_ecs::World) {
        let WetnessShared { params, off, .. } = self.shared.lock().wetness;
        let params = self.wetness.extract(world, !off, params.puddle_threshold);
        self.rain.extract(
            world.resource::<WeatherGrid>().is_some() || self.wetness.has_clipmap(),
            &params,
            self.wetness.lies_in_the_open(),
            world.resource::<WorldClock>(),
        );
        // A threshold set since this one was read stays.
        let held = &mut self.shared.lock().wetness.params;
        *held = WetnessParams {
            puddle_threshold: held.puddle_threshold,
            ..params
        };
    }

    /// Uploads them.
    fn prepare_wetness(&mut self, ctx: &PrepareContext<'_>) -> Result<(), RenderError> {
        let threshold = self.shared.lock().wetness.params.puddle_threshold;
        let rows = self.wetness.prepare(ctx, threshold)?;
        self.shared.lock().wetness.rows += rows;
        Ok(())
    }
}

impl EnvironmentFeature {
    /// Takes the frame's water (ENV-07, ENV-38).
    fn prepare_water(&mut self, ctx: &PrepareContext<'_>) -> Result<(), RenderError> {
        let frame = {
            let shared = self.shared.lock();
            let water = &shared.water;
            let look = |id: &WaterBodyId, kind| {
                let own = water.looks.get(id).copied();
                own.unwrap_or_else(|| WaterLook::of_kind(kind))
            };
            let still = water.still.iter();
            let rivers = water.rivers.iter();
            WaterFrame {
                ocean: water.ocean.clone(),
                ocean_look: water.ocean_look,
                still: still.map(|s| (s.clone(), look(&s.id, s.kind))).collect(),
                rivers: rivers
                    .map(|r| (r.clone(), look(&r.id, WaterBodyKind::River)))
                    .collect(),
                in_world: water.in_world.clone(),
                time_s: water.time_s,
                quality: shared.settings.water_quality,
                ocean_layers: shared.settings.ocean_cascades,
                show_layers: shared.settings.debug_view == EnvDebugView::OceanCascades,
            }
        };
        let undrawn = self.water.prepare(ctx, frame)?;
        self.shared.lock().water.undrawn = undrawn;
        Ok(())
    }

    /// The sky that water mirrors: the captured cubemap; one the game gave lighting; the analytic
    /// sky while it is shown; else lighting's ambient light.
    fn mirrored_sky(&self) -> MirroredSky {
        // The cube is the atmosphere's sky, and goes stale without it or with capture off.
        let own = self
            .frame_atmosphere
            .filter(|_| self.shared.sky_capture())
            .and_then(|_| self.shared.sky_cubemap());
        // Lighting may still hold the one it got from here.
        let given = || {
            let cube = self.lighting.as_ref()?.sky_cubemap()?;
            (self.cube_given != Some(cube)).then_some(cube)
        };
        match own.or_else(given) {
            Some(cube) => MirroredSky::Cube(cube),
            None if self.shared.lock().sky_enabled => MirroredSky::Analytic,
            None => MirroredSky::Ambient,
        }
    }

    /// The water's passes for one view: before the sky's and the fog's.
    fn build_water(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(env) = self.gpu.as_ref().map(|g| (g.params, g.sun)) else {
            return;
        };
        let sky = self.mirrored_sky();
        let left_out = self.water.build(view, graph, ctx, sky, env);
        self.shared.lock().water.undrawn.extend(left_out);
    }
}

impl EnvironmentFeature {
    /// While clouds draw: the world's weather cover about the last main view, and the drift
    /// advanced by the wind at the lowest layer's middle over the clock's step.
    fn extract_clouds(&mut self, world: &euc_ecs::World) {
        let Some(clouds) = self.shared.lock().clouds.clone() else {
            self.world_coverage = None;
            self.drift_time = None;
            return;
        };
        match (world.resource::<WeatherGrid>(), self.cloud_eye) {
            (Some(grid), Some(eye)) => {
                let now = grid.now_s();
                let fresh = CloudCoverage::from_grid_corner(eye);
                let stale = match &self.world_coverage {
                    Some((held, at)) => held.corner() != fresh || (now - at).abs() >= 1.0,
                    None => true,
                };
                if stale {
                    self.world_coverage = Some((CloudCoverage::from_grid(grid, eye), now));
                }
            }
            _ => self.world_coverage = None,
        }
        let Some(t) = world.resource::<WorldClock>().map(WorldClock::seconds) else {
            self.drift_time = None;
            return;
        };
        let last = self.drift_time.replace(t);
        let Some(last) = last else { return };
        let step = t - last;
        if !(0.0..=CLOUD_DRIFT_MAX_STEP_S).contains(&step) || step == 0.0 {
            return;
        }
        let wind = match clouds.wind_m_s {
            Some(v) => v,
            None => {
                let Some(field) = world.resource::<WindField>() else {
                    return;
                };
                let altitude = clouds
                    .used()
                    .iter()
                    .map(|l| l.base_m + 0.5 * l.thickness_m)
                    .reduce(f32::min)
                    .unwrap_or(0.0);
                let at = self.cloud_eye.unwrap_or_default();
                field.sample(at, altitude, t).velocity_m_s
            }
        };
        if !(wind.x.is_finite() && wind.z.is_finite()) {
            return;
        }
        let mut s = self.shared.lock();
        s.cloud_drift[0] += f64::from(wind.x) * step;
        s.cloud_drift[1] += f64::from(wind.z) * step;
    }

    /// Prepares the frame's clouds: the cover map, the uniform, the shadow map (marched now,
    /// on its own submission) and lighting's sun occlusion.
    fn prepare_clouds(
        &mut self,
        ctx: &PrepareContext<'_>,
        settings: &EnvSettings,
    ) -> Result<(), RenderError> {
        self.frame_clouds = None;
        let (clouds, coverage, drift, sky_sh, noise) = {
            let s = self.shared.lock();
            (
                s.clouds.clone(),
                s.cloud_coverage.clone(),
                s.cloud_drift,
                s.clear_sky_sh,
                s.cloud_noise.clone(),
            )
        };
        let frame = self.frame_atmosphere;
        let eye = ctx
            .views
            .iter()
            .find(|view| view.kind == ViewKind::Main)
            .or(ctx.views.first())
            .map(|view| view.position);
        if let Some(eye) = eye {
            self.cloud_eye = Some(eye);
        }
        let ready = match (&clouds, frame, eye) {
            (Some(c), Some(f), Some(eye)) if !c.used().is_empty() => Some((c.clone(), f, eye)),
            _ => None,
        };
        let Some((clouds, frame, eye)) = ready else {
            if self.occlusion_given
                && let Some(lighting) = &self.lighting
            {
                lighting.set_sun_occlusion(None);
            }
            self.occlusion_given = false;
            for (_, old) in self.cloud_views.drain() {
                ctx.device.destroy_texture(old.color);
                ctx.device.destroy_texture(old.distance);
                ctx.device.destroy_buffer(old.temporal);
            }
            self.prepared_drift = None;
            self.held_shadow = None;
            self.drop_cloud_sky(ctx.device);
            let mut s = self.shared.lock();
            s.cloud_outputs.clear();
            s.cloud_shadow = None;
            return Ok(());
        };
        let first = self.cloud_gpu.is_none();
        if first {
            self.cloud_gpu = Some(CloudGpu::new(ctx)?);
        }
        if let Some(gpu) = self.cloud_gpu.as_mut() {
            // A new set (or the bake again) re-marches what holds the old noise: the cloudy
            // sky table and the held shadow map. A view's history reaches it within 16 frames.
            if gpu.set_noise(ctx.device, noise.as_ref(), first)? && !first {
                self.cloud_sky_dirty = true;
                self.cloud_sky_whole = false;
                self.held_shadow = None;
            }
            let mut s = self.shared.lock();
            s.cloud_noise_source = if noise.is_some() {
                CloudNoiseSource::Cooked
            } else {
                CloudNoiseSource::Baked
            };
            s.cloud_noise_textures = Some([gpu.shape, gpu.detail, gpu.cover_noise]);
        }
        let coverage = coverage
            .or_else(|| self.world_coverage.as_ref().map(|(c, _)| c.clone()))
            .unwrap_or_else(|| CloudCoverage::uniform(frame.inputs.cloud_cover, 0.0));
        let sky_light = sky_sh.map(|sh| sh.hemispheres()).or_else(|| {
            self.lighting
                .as_ref()
                .and_then(LightingHandle::sky_radiance)
        });
        let lighting = CloudLighting::new(&frame.sky, &frame.inputs, sky_light);
        let layers = clouds.used();
        let shell = clouds.shell_m().unwrap_or((0.0, 1.0));
        let now = CloudShadowFrame::new(
            eye,
            frame.sky.sea_level_m,
            shell,
            lighting.to_light,
            settings.cloud_shadow_res,
        );
        // The flat mode (ENV-23) holds the shadow map's frame while it serves, and marches one
        // texel of each 8 × 8 block of it a frame; a new frame is marched whole.
        let flat = settings.cloud_mode == CloudMode::Flat;
        let (shadow, shadow_pick) = match self.held_shadow {
            Some(held) if flat && held.holds(&now) => {
                let block = crate::clouds::CLOUD_FLAT_BLOCK;
                let step = self.held_shadow_step % u64::from(block * block);
                self.held_shadow_step = step + 1;
                (held, Some((block, cloud_update_texel_in(step, block))))
            }
            _ => {
                self.held_shadow = flat.then_some(now);
                self.held_shadow_step = 0;
                (now, None)
            }
        };
        let cloud_frame = CloudFrame {
            layers,
            steps: settings.cloud_steps,
            light_steps: settings.cloud_light_steps,
            res_div: settings.cloud_res_div,
            lighting,
            origin: ctx.scene.origin(),
            sea_level_m: frame.sky.sea_level_m,
            planet_radius_m: frame.sky.params.planet_radius_km * 1000.0,
            drift,
            shadow,
        };
        let Some(gpu) = self.cloud_gpu.as_mut() else {
            return Ok(());
        };
        gpu.set_coverage(ctx.device, &coverage)?;
        let uniform = crate::clouds_gpu::cloud_uniform(&cloud_frame, &coverage);
        ctx.device.write_buffer(gpu.uniform, 0, &uniform)?;
        // What the cloudy sky table depends on, less the eye (ENV-22).
        self.cloud_sky_key_now = uniform;
        let map = gpu.run_shadow(ctx.device, shadow.size, shadow_pick)?;
        let occlusion = shadow.occlusion(map);
        if let Some(lighting) = &self.lighting {
            lighting.set_sun_occlusion(Some(occlusion));
            self.occlusion_given = true;
        }
        let moved_m = self.prepared_drift.map_or([0.0; 2], |p| {
            [(drift[0] - p[0]) as f32, (drift[1] - p[1]) as f32]
        });
        self.prepared_drift = Some(drift);
        self.frame_clouds = Some(FrameClouds {
            res_div: settings.cloud_res_div.max(1),
            occlusion,
            temporal: settings.cloud_temporal,
            moved_m,
            flat,
            density: false,
        });
        let mut s = self.shared.lock();
        s.cloud_shadow = Some((shadow, map));
        s.cloud_frames += 1;
        Ok(())
    }

    /// Lets the cloudy sky table go (ENV-22): the clouds or the capture stopped. With capture
    /// on, the clear sky is captured again.
    fn drop_cloud_sky(&mut self, device: &Device) {
        let Some((table, layer)) = self.cloud_sky_table.take() else {
            return;
        };
        device.destroy_texture(table);
        device.destroy_texture(layer);
        self.cloud_sky_whole = false;
        self.cloud_sky_step = 0;
        self.cloud_sky_key.clear();
        let mut s = self.shared.lock();
        s.cloud_sky = None;
        s.cloud_layer = None;
        if s.sky_capture {
            s.capture_need = true;
            s.cube_due = ALL_FACES;
        }
    }

    /// The `cloud_density` debug view (ENV-25): slices of the layers' density in place of the
    /// frame, after the sky pass drew it black.
    fn build_cloud_density(&self, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.cloud_gpu else { return };
        let Some((cover_map, _)) = &gpu.cover_map else {
            return;
        };
        let resources = vec![
            BindingResource::buffer(gpu.uniform),
            BindingResource::Texture(*cover_map),
            BindingResource::Texture(gpu.cover_noise),
            BindingResource::Texture(gpu.shape),
            BindingResource::Texture(gpu.detail),
            BindingResource::Sampler(gpu.noise_sampler),
        ];
        let (pipeline, layout) = (gpu.density_pipeline, gpu.density_layout);
        let view_layout = ctx.view_layout;
        graph.add_pass(
            CLOUD_DENSITY_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(view_uniforms) = ctx.view_uniforms() else {
                        return;
                    };
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(1, CLOUD_DENSITY_PASS, layout, resources);
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }

    /// The flat mode's composite for a view (ENV-23): the cached cloud layer over its sky
    /// pixels. The view's march targets and history go.
    fn build_flat_clouds(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if let Some(old) = self.cloud_views.remove(&view.id) {
            ctx.device.destroy_texture(old.color);
            ctx.device.destroy_texture(old.distance);
            ctx.device.destroy_buffer(old.temporal);
        }
        self.shared.lock().cloud_outputs.remove(&view.id);
        let (Some(gpu), Some((_, layer))) = (&self.cloud_gpu, self.cloud_sky_table) else {
            return;
        };
        if !self.cloud_sky_whole {
            return;
        }
        // The main view imported the layer with the table it marched.
        if view.kind != ViewKind::Main {
            graph.import_texture(CLOUD_SKY_LAYER, layer, TextureState::ShaderRead);
        }
        let (pipeline, layout) = (gpu.flat_pipeline, gpu.flat_layout);
        let view_layout = ctx.view_layout;
        let shared = self.shared.clone();
        let name = format!("view{}/{CLOUDS_FLAT_PASS}", view.id.0);
        graph.add_pass(
            CLOUDS_FLAT_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let layer = pass
                    .texture(CLOUD_SKY_LAYER)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(layer), Some(view_uniforms)) = (
                        depth.and_then(|t| ctx.texture(t)),
                        layer.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            CLOUDS_FLAT_PASS,
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::Texture(layer),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );
    }

    /// A view's cloud passes: the march at a fraction of its size and the composite.
    fn build_clouds(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        view_buffer: Buffer,
        atmosphere: (Buffer, euc_rhi::Sampler, Texture),
    ) {
        let (Some(frame), Some(gpu)) = (self.frame_clouds, &self.cloud_gpu) else {
            return;
        };
        if !matches!(view.projection, Projection::Perspective { .. }) {
            return;
        }
        if frame.flat {
            self.build_flat_clouds(view, graph, ctx);
            return;
        }
        let Some((cover_map, _)) = &gpu.cover_map else {
            return;
        };
        let cover_map = *cover_map;
        let div = frame.res_div;
        // Over the view's allocation, so a dynamic-resolution step keeps the targets and the
        // history; the shaders draw the texels over the render rectangle (POST-18).
        let [alloc_w, alloc_h] = view.alloc_size();
        let size = [
            alloc_w.max(view.width).div_ceil(div).max(1),
            alloc_h.max(view.height).div_ceil(div).max(1),
        ];
        // The march covers only the texels over the render rectangle, as `cs_clouds` draws
        // (POST-27).
        let drawn = [
            view.width.div_ceil(div).clamp(1, size[0]),
            view.height.div_ceil(div).clamp(1, size[1]),
        ];
        let cloud_view = match self.cloud_views.get(&view.id) {
            Some(v) if v.size == size => v,
            _ => {
                if let Some(old) = self.cloud_views.remove(&view.id) {
                    ctx.device.destroy_texture(old.color);
                    ctx.device.destroy_texture(old.distance);
                    ctx.device.destroy_buffer(old.temporal);
                }
                let made = (|| -> Result<CloudView, RenderError> {
                    Ok(CloudView {
                        size,
                        color: target(
                            ctx.device,
                            &format!("env.clouds{}", view.id.0),
                            size,
                            CLOUD_FORMAT,
                        )?,
                        distance: target(
                            ctx.device,
                            &format!("env.cloud_distance{}", view.id.0),
                            size,
                            euc_rhi::Format::R32Float,
                        )?,
                        temporal: ctx.device.create_buffer(&BufferDesc::new(
                            format!("env.cloud_temporal{}", view.id.0),
                            CLOUD_TEMPORAL_BYTES,
                            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                        ))?,
                        fresh: true,
                    })
                })();
                let Ok(made) = made else { return };
                self.cloud_views.entry(view.id).or_insert(made)
            }
        };
        let (color, distance, temporal_buffer, fresh) = (
            cloud_view.color,
            cloud_view.distance,
            cloud_view.temporal,
            cloud_view.fresh,
        );
        if let Some(v) = self.cloud_views.get_mut(&view.id) {
            v.fresh = false;
        }
        // Temporal clouds (ENV-16): the frame's texel of each block and the view's history
        // pair.
        let update = frame.temporal.then(|| cloud_update_texel(ctx.frame));
        let history = update.map(|_| {
            let desc = GraphTextureDesc::new(size[0], size[1], CLOUD_FORMAT);
            let aux = GraphTextureDesc::new(size[0], size[1], CLOUD_HISTORY_AUX_FORMAT);
            (
                graph.history_texture(view.id, CLOUD_HISTORY, desc),
                graph.history_texture(view.id, CLOUD_HISTORY_AUX, aux),
            )
        });
        let moved_m = frame.moved_m;
        let no_history = gpu.no_history;
        self.shared.lock().cloud_outputs.insert(
            view.id,
            CloudOutputs {
                size,
                dispatched: drawn,
                clouds: color,
                distance,
                update,
                history: false,
            },
        );
        graph.import_texture(CLOUD_COLOR, color, TextureState::Undefined);
        graph.import_texture(CLOUD_DISTANCE, distance, TextureState::Undefined);
        let (atmo_uniform, lut_sampler, transmittance) = atmosphere;
        let view_layout = ctx.view_layout;
        let (uniform, noise_sampler, cover_noise, shape, detail) = (
            gpu.uniform,
            gpu.noise_sampler,
            gpu.cover_noise,
            gpu.shape,
            gpu.detail,
        );
        let (pipeline, layout) = (gpu.view_pipeline, gpu.view_layout);
        let shared = self.shared.clone();
        let view_id = view.id;
        let name = format!("view{}/{CLOUDS_PASS}", view.id.0);
        graph.add_pass(
            CLOUDS_PASS,
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let color_out = pass
                    .texture(CLOUD_COLOR)
                    .map(|t| pass.write_texture(t, TextureWrite::Storage));
                let distance_out = pass
                    .texture(CLOUD_DISTANCE)
                    .map(|t| pass.write_texture(t, TextureWrite::Storage));
                let history = history.map(|(c, a)| {
                    [
                        pass.read_texture(c.previous, TextureRead::Sampled),
                        pass.read_texture(a.previous, TextureRead::Sampled),
                        pass.write_texture(c.current, TextureWrite::Storage),
                        pass.write_texture(a.current, TextureWrite::Storage),
                    ]
                });
                Box::new(move |ctx| {
                    let (Some(depth), Some(color_out), Some(distance_out), Some(view_uniforms)) = (
                        depth.and_then(|t| ctx.texture(t)),
                        color_out.and_then(|t| ctx.texture(t)),
                        distance_out.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let (textures, usable) = match history {
                        Some(h) => {
                            let found = h.map(|t| ctx.texture(t));
                            let [Some(a), Some(b), Some(c), Some(d)] = found else {
                                return;
                            };
                            let usable = !fresh
                                && ctx.resources.history_valid(h[0])
                                && ctx.resources.history_valid(h[1]);
                            ([a, b, c, d], usable)
                        }
                        None => (no_history, false),
                    };
                    if let Some(o) = shared.lock().cloud_outputs.get_mut(&view_id) {
                        o.history = usable;
                    }
                    ctx.encoder.update_buffer(
                        temporal_buffer,
                        0,
                        &cloud_temporal_bytes(
                            update.is_some(),
                            usable,
                            update.unwrap_or([0; 2]),
                            moved_m,
                        ),
                    );
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new(CLOUDS_PASS));
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "env.view",
                        view_layout,
                        [BindingResource::buffer(view_uniforms)],
                    );
                    ctx.bind_sequential(
                        1,
                        CLOUDS_PASS,
                        layout,
                        [
                            BindingResource::buffer(uniform),
                            BindingResource::buffer(atmo_uniform),
                            BindingResource::Texture(cover_map),
                            BindingResource::Texture(cover_noise),
                            BindingResource::Texture(shape),
                            BindingResource::Texture(detail),
                            BindingResource::Sampler(noise_sampler),
                            BindingResource::Texture(transmittance),
                            BindingResource::Sampler(lut_sampler),
                            BindingResource::Texture(depth),
                            BindingResource::Texture(color_out),
                            BindingResource::Texture(distance_out),
                            BindingResource::buffer(temporal_buffer),
                            BindingResource::Texture(textures[0]),
                            BindingResource::Texture(textures[1]),
                            BindingResource::Texture(textures[2]),
                            BindingResource::Texture(textures[3]),
                        ],
                    );
                    ctx.encoder
                        .dispatch(drawn[0].div_ceil(8), drawn[1].div_ceil(8), 1);
                    ctx.encoder.end_compute_pass();
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );

        let (pipeline, layout) = (gpu.apply_pipeline, gpu.apply_layout);
        let shared = self.shared.clone();
        let name = format!("view{}/{CLOUDS_APPLY_PASS}", view.id.0);
        graph.add_pass(
            CLOUDS_APPLY_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let mut read = |name: &str| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                };
                let depth = read(GBUFFER_DEPTH);
                let clouds = read(CLOUD_COLOR);
                let distances = read(CLOUD_DISTANCE);
                let sky_lut = read(SKY_VIEW_LUT);
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (
                        Some(depth),
                        Some(clouds),
                        Some(distances),
                        Some(sky_lut),
                        Some(view_uniforms),
                    ) = (
                        depth.and_then(|t| ctx.texture(t)),
                        clouds.and_then(|t| ctx.texture(t)),
                        distances.and_then(|t| ctx.texture(t)),
                        sky_lut.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    )
                    else {
                        return;
                    };
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            CLOUDS_APPLY_PASS,
                            layout,
                            [
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(atmo_uniform),
                                BindingResource::buffer(view_buffer),
                                BindingResource::Texture(depth),
                                BindingResource::Texture(clouds),
                                BindingResource::Texture(distances),
                                BindingResource::Texture(transmittance),
                                BindingResource::Texture(sky_lut),
                                BindingResource::Sampler(lut_sampler),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );
    }
}

impl RenderFeature for EnvironmentFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees a gone view's sky uniform, atmosphere tables, cloud targets and fog (REND-46),
    /// and drops its outputs. One grace ([`euc_renderer::VIEW_KEEP_FRAMES`]) governs all of
    /// them, so a view drawn round-robin keeps its fog (REND-50).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
        if let Some(luts) = self.view_luts.remove(&view) {
            device.destroy_texture(luts.sky_view);
            device.destroy_texture(luts.aerial);
        }
        if let Some(old) = self.cloud_views.remove(&view) {
            device.destroy_texture(old.color);
            device.destroy_texture(old.distance);
            device.destroy_buffer(old.temporal);
        }
        if let Some(old) = self.fog_views.remove(&view) {
            old.destroy(device);
        }
        self.wetness.forget_view(device, view);
        self.water.forget_view(device, view);
        let mut s = self.shared.lock();
        s.outputs.remove(&view);
        s.fog_outputs.remove(&view);
        s.cloud_outputs.remove(&view);
    }

    /// Frees every view's resources, then the sky's buffers, the wind volume and its pass,
    /// the atmosphere, fog and cloud resources and the cloudy sky tables (REND-55).
    fn destroy(&mut self, device: &Device) {
        let views: Vec<ViewId> = self
            .views
            .keys()
            .chain(self.view_luts.keys())
            .chain(self.cloud_views.keys())
            .chain(self.fog_views.keys())
            .chain(self.water.views())
            .copied()
            .collect();
        for view in views {
            self.forget_view(device, view);
        }
        if let Some(gpu) = self.gpu.take() {
            device.destroy_buffer(gpu.params);
            device.destroy_buffer(gpu.sun);
            device.destroy_texture(gpu.all_fog);
        }
        if let Some(wind) = self.wind.take() {
            device.destroy_texture(wind.texture());
        }
        if let Some(gpu) = self.wind_gpu.take() {
            gpu.destroy(device);
        }
        if let Some(gpu) = self.atmosphere.take() {
            gpu.destroy(device);
        }
        if let Some((a, b)) = self.cloud_sky_table.take() {
            device.destroy_texture(a);
            device.destroy_texture(b);
        }
        if let Some(gpu) = self.fog_gpu.take() {
            gpu.destroy(device);
        }
        if let Some(gpu) = self.cloud_gpu.take() {
            gpu.destroy(device);
        }
        self.wetness.free(device);
        self.rain.free(device);
        self.water.destroy(device);
    }

    /// Copies the world's wetness, its clouds' cover, and the world's wind and game time while the handle follows the world's wind.
    fn extract(&mut self, world: &euc_ecs::World, _out: &mut RenderWorld) {
        self.extract_wetness(world);
        self.extract_clouds(world);
        if self.shared.lock().world_wind.is_none() {
            self.world_wind = None;
            return;
        }
        let Some(field) = world.resource::<WindField>() else {
            self.world_wind = None;
            return;
        };
        let t = world
            .resource::<WorldClock>()
            .map_or(0.0, WorldClock::seconds);
        match &mut self.world_wind {
            Some((copy, time)) => {
                copy.clone_from(field);
                *time = t;
            }
            None => self.world_wind = Some((field.clone(), t)),
        }
    }

    /// The view the rain occlusion map is drawn from, when it is time for one (ENV-34).
    fn extra_views(&mut self, views: &[View], _frame: u64, out: &mut Vec<View>) {
        self.rain.extra_views(views, out);
    }

    /// Draws the sky and blends fog over the lit HDR, after lighting has written it, and wets
    /// the G-buffer after its last writer at `MaterialResolve`.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = vec![ResourceUse::new(
            InsertionPoint::Lighting,
            SCENE_HDR,
            UseKind::Modify,
        )];
        uses.push(ResourceUse::creates(RAIN_OCCLUSION));
        uses.extend(Wetness::uses());
        uses.extend(Water::uses());
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let stages = ShaderStages::FRAGMENT;
        let entries = [
            BindingType::DEPTH_2D,
            BindingType::UniformBuffer,
            BindingType::UniformBuffer,
            BindingType::UniformBuffer,
            BindingType::TEXTURE_2D_UNFILTERED,
        ]
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("env.sky_fog", entries))?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{ENV_PARAMS_WGSL}{ENV_HEAD_WGSL}{ANALYTIC_SKY_WGSL}\
             {FOG_SHARE_WGSL}{ENV_WGSL}{ENV_FOG_WGSL}"
        );
        let mut desc =
            GraphicsPipelineDesc::new("env.sky_fog", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_env"));
        desc.color_targets = vec![ColorTarget::blended(
            euc_rhi::Format::Rgba16Float,
            BlendMode::Alpha,
        )];
        desc.layouts = vec![ctx.view_layout, layout];
        let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let uniform = |label: &str, size: u64| {
            ctx.device.create_buffer(&BufferDesc::new(
                label,
                size,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
        };
        self.gpu = Some(Gpu {
            pipeline,
            layout,
            params: uniform("env.params", ENV_PARAMS_BYTES)?,
            sun: uniform("env.sun", 32)?,
            all_fog: all_fog(ctx.device)?,
        });
        if ctx.device.caps().timestamps_in_encoders {
            self.shared.lock().pool = ctx.device.create_timestamp_pool(STAMPS).ok();
        }
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.captured_this_frame = false;
        self.cubed_this_frame = false;
        self.poll_capture(ctx.device);
        self.rain.prepare(ctx)?;
        self.prepare_wetness(ctx)?;
        self.prepare_water(ctx)?;
        if self.fog_share.is_none() && ctx.scene.has_material_fog() {
            self.fog_share = Some(FogShareGpu::new(ctx)?);
        }
        let Some((params_buffer, sun_buffer)) = self.gpu.as_ref().map(|g| (g.params, g.sun)) else {
            return Ok(());
        };
        let lit_sun = self
            .lighting
            .as_ref()
            .and_then(|l| l.sun())
            .map(sun_from_lighting);
        let wind_on_cpu = self.shared.lock().wind_on_cpu;
        let (sky, sky_on, own_sun, mut fog, settings, competitive, wind, world_wind) = {
            let mut s = self.shared.lock();
            s.stamps = 0;
            s.spans.clear();
            (
                s.sky,
                s.sky_enabled,
                s.sun,
                s.fog,
                s.settings,
                s.competitive,
                s.wind_pending.take(),
                s.world_wind,
            )
        };
        let (atmosphere, inputs, stars_pending, stars_set) = {
            let mut s = self.shared.lock();
            (
                s.atmosphere,
                s.sky_inputs,
                s.stars_pending.take(),
                s.stars_set,
            )
        };
        self.frame_atmosphere = None;
        if let Some(atmosphere) = atmosphere {
            if self.atmosphere.is_none() {
                self.atmosphere = Some(AtmosphereGpu::new(ctx)?);
            }
            if let Some(gpu) = self.atmosphere.as_mut() {
                let values = FrameValues {
                    sky_view_steps: settings.sky_view_steps,
                    aerial_far_km: settings.aerial_far_km,
                    aerial: settings.aerial_perspective,
                    clouds: self
                        .shared
                        .lock()
                        .clouds
                        .as_ref()
                        .is_some_and(|c| !c.used().is_empty()),
                };
                let baked = gpu.update(ctx.device, &atmosphere, &inputs, &values)?;
                let first = !stars_set && gpu.stars.is_none();
                let stars = stars_pending.or_else(|| {
                    first.then(|| {
                        StarCatalogue::procedural(DEFAULT_STAR_SEED, StarCatalogue::NAKED_EYE_COUNT)
                    })
                });
                if let Some(stars) = stars {
                    gpu.set_stars(ctx.device, &stars)?;
                }
                let stars_on = gpu.stars.is_some()
                    && atmosphere.star_brightness > 0.0
                    && (inputs.cloud_cover < 1.0 || values.clouds);
                let mut s = self.shared.lock();
                s.lut_bakes += u64::from(baked);
                // The catalogue was only taken, not lost, if it could not be uploaded yet.
                s.stars_set = true;
                self.frame_atmosphere = Some(FrameAtmosphere {
                    sky: atmosphere,
                    inputs,
                    values,
                    sky_on,
                    stars_on,
                    debug: false,
                });
            }
        } else if let Some(stars) = stars_pending {
            // Kept for when the atmosphere is turned on.
            self.shared.lock().stars_pending = Some(stars);
        }
        if let Some(volume) = wind {
            upload_wind(&mut self.wind, &self.shared, ctx.device, &volume)?;
        }
        match world_wind {
            Some(follow) if !wind_on_cpu => self.follow_wind_gpu(ctx, follow)?,
            Some(follow) => follow_wind(
                ctx,
                follow,
                self.world_wind.as_ref(),
                &mut self.world_volume,
                &mut self.wind,
                &self.shared,
            )?,
            None => {
                self.world_wind = None;
                self.world_volume = None;
            }
        }
        if competitive {
            let cap = settings.competitive_max_extinction;
            fog.height_fog.density = fog.height_fog.density.min(cap);
            if let Some(haze) = fog.distance.as_mut() {
                haze.density = haze.density.min(cap);
            }
        }
        let (fog_media, fog_volumes) = {
            let s = self.shared.lock();
            (s.fog_media, s.fog_volumes.clone())
        };
        self.frame_fog = None;
        if let Some(media) = fog_media {
            if self.fog_gpu.is_none() {
                self.fog_gpu = Some(FogGpu::new(ctx)?);
            }
            if let Some(fog_gpu) = &self.fog_gpu {
                let origin = ctx.scene.origin();
                let volumes = fog_gpu.write_volumes(ctx.device, &fog_volumes, origin)?;
                self.ensure_fog_stage(&fog_volumes);
                self.frame_fog_volumes = fog_volumes;
                let debug = match settings.debug_view {
                    EnvDebugView::FogMedia | EnvDebugView::FogInscatter => {
                        settings.debug_view.code()
                    }
                    _ => 0.0,
                };
                self.frame_fog = Some(FrameFog {
                    media: media.cleaned(),
                    volumes,
                    origin,
                    cap: if competitive {
                        settings.competitive_max_extinction
                    } else {
                        f32::MAX
                    },
                    slices: settings.fog_slices,
                    far_m: settings.fog_far_m,
                    debug,
                    temporal: settings.fog_temporal,
                    smoke: settings.fog_smoke,
                });
                // The froxel volume replaces the analytic height fog.
                fog.enabled = false;
            }
        }
        // Fog off frees every view's fog (ENV-29). A view not drawn keeps its fog until the
        // renderer's grace frees it in `forget_view` (REND-50).
        if self.frame_fog.is_none() {
            for (_, old) in std::mem::take(&mut self.fog_views) {
                old.destroy(ctx.device);
            }
            self.shared.lock().fog_outputs.clear();
        }
        let sun = lit_sun.unwrap_or(own_sun);
        let in_atmosphere = self.frame_atmosphere.is_some();
        // The table view needs the atmosphere's tables.
        // The density view needs clouds, which need the atmosphere.
        let clouds_drawn = self
            .shared
            .lock()
            .clouds
            .as_ref()
            .is_some_and(|c| !c.used().is_empty());
        let debug_view = match settings.debug_view {
            EnvDebugView::AtmosphereLuts if !in_atmosphere => EnvDebugView::Off,
            EnvDebugView::CloudDensity if !in_atmosphere || !clouds_drawn => EnvDebugView::Off,
            // Drawn over the lit image by a pass of its own (ENV-09), and by the sea itself (ENV-32).
            EnvDebugView::Wetness | EnvDebugView::OceanCascades => EnvDebugView::Off,
            view => view,
        };
        self.active = sky_on
            || self.frame_fog.is_some()
            || (fog.enabled && fog.height_fog.density > 0.0)
            || debug_view != EnvDebugView::Off
            || (in_atmosphere && settings.aerial_perspective);
        if let Some(frame) = self.frame_atmosphere.as_mut() {
            frame.debug = debug_view != EnvDebugView::Off;
        }
        self.prepare_clouds(ctx, &settings)?;
        if let Some(clouds) = self.frame_clouds.as_mut() {
            clouds.density = debug_view == EnvDebugView::CloudDensity;
        }
        // Lighting's sky light, as the hemispheres to match; before lighting has one, the sun.
        let follows_lighting = sky.brightness == SkyBrightness::Lighting;
        let sky = match sky.brightness {
            SkyBrightness::Lighting => AnalyticSky {
                brightness: match self.lighting.as_ref().and_then(|l| {
                    // This frame's extracted sky light, whichever feature prepares first.
                    ctx.render_world
                        .get::<euc_lighting::LightingExtract>()
                        .and_then(|x| x.sky)
                        .or_else(|| l.sky_radiance())
                }) {
                    Some((upper, lower)) => SkyBrightness::Hemispheres { upper, lower },
                    None => SkyBrightness::default(),
                },
                ..sky
            },
            _ => sky,
        };
        let scale = sky_scale(&sky, &sun);
        let gradient = sky.gradient.map(|g| g.cleaned());
        let (glow, glow_power) =
            gradient.map_or((sky.glow.max(0.0), 32.0), |g| (g.glow, g.glow_power));
        let gradient_on = if gradient.is_some() { 1.0 } else { 0.0 };
        let g = gradient.unwrap_or_default();
        let haze = fog.distance.map_or(
            DistanceFog {
                start_m: 0.0,
                density: 0.0,
                sky_fade_deg: 90.0,
                max_opacity: 1.0,
            },
            |d| d.cleaned(),
        );
        let haze_density = haze.density;
        let values: [f32; ENV_PARAMS_BYTES as usize / 4] = [
            glow,
            sky.ground_albedo.max(0.0),
            glow_power,
            0.0,
            fog.height_fog.density.max(0.0),
            fog.height_fog.height,
            fog.inscatter.max(0.0),
            fog.sky_distance_m.max(0.0),
            if sky_on { 1.0 } else { 0.0 },
            if fog.enabled { 1.0 } else { 0.0 },
            if atmosphere.map_or(sky.sun_disc, |a| a.sun_disc) {
                1.0
            } else {
                0.0
            },
            SUN_DISC_MAX_NITS,
            scale.upper[0],
            scale.upper[1],
            scale.upper[2],
            0.0,
            scale.lower[0],
            scale.lower[1],
            scale.lower[2],
            0.0,
            settings.fog_far_m,
            debug_view.code(),
            haze.max_depth(),
            0.0,
            g.zenith[0],
            g.zenith[1],
            g.zenith[2],
            gradient_on,
            g.horizon[0],
            g.horizon[1],
            g.horizon[2],
            g.sun_side_power,
            g.horizon_sun[0],
            g.horizon_sun[1],
            g.horizon_sun[2],
            g.falloff,
            if fog.reference == FogReference::Camera {
                1.0
            } else {
                0.0
            },
            haze_density,
            haze.start_m,
            haze.sky_fade_deg.to_radians().sin(),
        ];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        ctx.device.write_buffer(params_buffer, 0, &bytes)?;
        ctx.device
            .write_buffer(sun_buffer, 0, &own_sun.to_bytes())?;
        if let Some(lighting) = &self.lighting
            && sky_on
            && !in_atmosphere
            && !follows_lighting
            && self.fed != Some((sky, sun))
        {
            let (upper, lower) = sky_ambient(&sky, &sun);
            lighting.set_sky(SkyLight {
                intensity_scale: 1.0,
                upper_hemisphere_color: upper,
                lower_hemisphere_color: lower,
            });
            let sh = sky.directional_ambient.then(|| ShL2 {
                coeffs: sky_light_sh(&sky, &sun).coefficients,
            });
            self.fed_light = Some(((upper, lower), sh));
            self.fed = Some((sky, sun));
        }
        self.feed_directional_sky(
            (sky_on && !in_atmosphere).then_some(sky.directional_ambient && !follows_lighting),
        );
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let wetness_view = self.shared.lock().settings.debug_view == EnvDebugView::Wetness;
        self.rain.build(view, graph, ctx);
        self.wetness.build(view, graph, ctx, wetness_view);
        self.build_water(view, graph, ctx);
        if view.kind == ViewKind::Shadow
            || !self.active
            || graph.texture(SCENE_HDR).is_none()
            || graph.texture(GBUFFER_DEPTH).is_none()
        {
            return;
        }
        let Some(view_buffer) = self.view_buffer(ctx.device, view.id) else {
            return;
        };
        if let Some(gpu) = &self.fog_share
            && ctx.scene.has_material_fog()
        {
            gpu.build(graph, ctx);
        }
        if let Some(frame) = self.frame_atmosphere {
            self.build_atmosphere(view, graph, ctx, view_buffer, frame);
            if !frame.debug || self.frame_fog.is_some_and(|f| f.debug > 0.0) {
                self.build_fog(view, graph, ctx);
            }
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        let (pipeline, layout, params, own_sun) = (gpu.pipeline, gpu.layout, gpu.params, gpu.sun);
        let all_fog = gpu.all_fog;
        let view_layout = ctx.view_layout;
        let eye_y = view.position.0.y as f32;
        let shared = self.shared.clone();
        let name = format!("view{}/{SKY_FOG_PASS}", view.id.0);
        graph.add_pass(
            SKY_FOG_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                let lit_sun = pass
                    .buffer(SUN)
                    .map(|b| pass.read_buffer(b, BufferRead::Uniform));
                let share = pass
                    .texture(FOG_SHARE)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(view_uniforms)) =
                        (depth.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    let sun = lit_sun.and_then(|b| ctx.buffer(b)).unwrap_or(own_sun);
                    let share = share.and_then(|t| ctx.texture(t)).unwrap_or(all_fog);
                    let eye: Vec<u8> = [eye_y, 0.0, 0.0, 0.0]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect();
                    ctx.encoder.update_buffer(view_buffer, 0, &eye);
                    let slot = {
                        let mut s = shared.lock();
                        s.draws += 1;
                        match s.pool {
                            Some(pool) if s.stamps + 2 <= STAMPS => {
                                let slot = s.stamps;
                                s.stamps += 2;
                                s.spans.push((name.clone(), slot));
                                Some((pool, slot))
                            }
                            _ => None,
                        }
                    };
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view_uniforms)],
                        );
                        ctx.bind_sequential(
                            1,
                            "env.sky_fog",
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(params),
                                BindingResource::buffer(sun),
                                BindingResource::buffer(view_buffer),
                                BindingResource::Texture(share),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );
        self.build_fog(view, graph, ctx);
    }

    fn settings(&self) -> &'static [&'static str] {
        settings::KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.shared.lock().settings.apply(key, value)
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let [maps, map_bytes] = self.rain.counters();
        let s = self.shared.lock();
        vec![
            ("env.sky_fog_draws", s.draws),
            ("env.lut_bakes", s.lut_bakes),
            ("env.sky_view_bakes", s.sky_view_bakes),
            ("env.star_draws", s.star_draws),
            ("env.sky_captures", s.sky_captures),
            ("env.sky_cube_faces", s.sky_cube_faces),
            ("env.fog_frames", s.fog_frames),
            ("env.fog_material_dispatches", s.fog_material_dispatches),
            ("env.fog_material_fallbacks", s.fog_material_fallbacks),
            ("env.cloud_frames", s.cloud_frames),
            ("env.wetness_rows", s.wetness.rows),
            maps,
            map_bytes,
        ]
    }
}
