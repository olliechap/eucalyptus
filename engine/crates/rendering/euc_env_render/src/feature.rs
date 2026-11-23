//! The GPU environment pass: the analytic sky where nothing was drawn and height fog over
//! everything, in one fullscreen pass on the lit HDR (`scene.hdr`) at
//! [`InsertionPoint::Lighting`]. Its uses put it after lighting's resolve whatever order the
//! features were added in.
//!
//! The sun comes from lighting's `lighting.sun` uniform when lighting is in the graph, so sky,
//! fog and lit surfaces agree; otherwise from [`EnvironmentHandle::set_sun`]. The sky's
//! brightness follows [`AnalyticSky::brightness`]: the sun's illuminance, two given hemisphere
//! radiances, or lighting's sky light. With a [`LightingHandle`] the feature hands lighting the
//! sky's two-hemisphere ambient, except when the sky follows lighting's own sky light.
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

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_lighting::{LightingHandle, SkyLight, SunState, SUN};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BuildContext, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, ResourceUse, TextureRead, TextureWrite, UseKind, View, ViewId, ViewKind,
    GBUFFER_DEPTH, SCENE_HDR,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc, Device,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, Readback, ShaderStages, StoreOp,
    Texture, TextureState, TimestampPool,
};

use crate::atmosphere::{eye_altitude_km, eye_radius_km, AtmosphereSky, SkyInputs, SkyViewFrame};
use crate::atmosphere::{AERIAL_VOLUME_SIZE, SKY_VIEW_LUT_SIZE};
use crate::atmosphere_gpu::{
    capture_from_sums, view_textures, AtmosphereGpu, FrameValues, CAPTURE_SUMS_BYTES, ENV_FOG_WGSL,
    ENV_PARAMS_WGSL, VIEW_UNIFORM_BYTES,
};
use crate::capture::{SkySh, SKY_CAPTURE_GROUPS};
use crate::fog::{FogMedia, FogVolume, FroxelGrid};
use crate::fog_gpu::{fog_texture, fog_uniform, FogGpu, FOG_UNIFORM_BYTES};
use crate::settings::{self, EnvDebugView, EnvSettings};
use crate::sky::{
    sky_ambient, sky_scale, AnalyticSky, FogSettings, SkyBrightness, Sun, SUN_DISC_MAX_NITS,
};
use crate::stars::StarCatalogue;
use crate::wind::WindTexture;
use crate::wind_gpu::WindGpu;
use crate::{WindVolume, WorldWind};
use euc_math::{Vec3, WorldPos};
use euc_renderer::{ForwardLightReads, Projection, RenderWorld};
use euc_weather::{WindField, WorldClock};

/// The sky and fog pass, as it appears in the graph and in timings.
pub const SKY_FOG_PASS: &str = "env.sky_fog";
/// The pass that bakes a view's sky-view table and aerial-perspective volume.
pub const ATMOSPHERE_PASS: &str = "env.atmosphere";
/// The star field's pass.
pub const STARS_PASS: &str = "env.stars";
/// The pass that projects the main view's sky onto SH for lighting (ENV-04).
pub const SKY_CAPTURE_PASS: &str = "env.sky_capture";
/// The pass that lights the fog's medium at every froxel (ENV-05).
pub const FOG_LIGHT_PASS: &str = "env.fog_light";
/// The pass that integrates the lit froxels front to back.
pub const FOG_INTEGRATE_PASS: &str = "env.fog_integrate";
/// The pass that lays the integrated fog over the lit HDR.
pub const FOG_APPLY_PASS: &str = "env.fog_apply";
const FOG_LIT: &str = "env.fog_lit";
const FOG_INTEGRATED: &str = "env.fog_integrated";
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
}

const ENV_WGSL: &str = r#"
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

fn sky_rgb(e: f32) -> vec3<f32> {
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

fn sky_radiance(d: vec3<f32>, disc: bool) -> vec3<f32> {
    let s = sun_dir();
    let base = sky_rgb(s.y);
    let top = max(base.x, max(base.y, base.z));
    let horizon = mix(base, vec3<f32>(top * 1.3, top * 1.3, top * 1.35), 0.5);
    let up = 1.0 - max(d.y, 0.0);
    let w = up * up * up * up;
    var c = mix(base, horizon, w);
    let cs = clamp(dot(d, s), -1.0, 1.0);
    let h = (cs + 1.0) * 0.5;
    let h2 = h * h;
    let h4 = h2 * h2;
    let h8 = h4 * h4;
    let h16 = h8 * h8;
    let g = params.sky.x * h16 * h16;
    c = c + g * luma(base) * sun.color.rgb;
    let ground = horizon * params.sky.y;
    let below = smoothstep(0.0, 0.1, -d.y);
    c = mix(c, ground, below);
    var out = c * mix(params.lower.rgb, params.upper.rgb, 1.0 - below);
    let r = max(sun.dir.w, 1e-4);
    if (disc && cs >= cos(r) && d.y > -0.01) {
        out = out + min(sun.color.w / (3.14159265 * r * r), params.flags.w) * sun.color.rgb;
    }
    return out;
}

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
    // Fog stops accumulating at the far distance.
    distance = min(distance, params.extra.x);
    var f = 0.0;
    if (fog_on) {
        f = 1.0 - exp(-fog_depth(eye_y, dir.y, distance));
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
    return vec4<f32>(inscatter(dir), f);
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
    sky_captures: u64,
    /// Volumetric fog's medium; `None` is the analytic height fog.
    fog_media: Option<FogMedia>,
    fog_volumes: Vec<FogVolume>,
    fog_outputs: HashMap<ViewId, FogOutputs>,
    fog_frames: u64,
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

/// A view's fog volumes and uniform.
struct FogView {
    grid: FroxelGrid,
    lit: Texture,
    integrated: Texture,
    uniform: Buffer,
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
}

/// The sky and height fog on the GPU: the analytic sky, or the physically based atmosphere
/// with [`EnvironmentHandle::set_atmosphere`]. Keep its [`EnvironmentHandle`] to change them.
pub struct EnvironmentFeature {
    gpu: Option<Gpu>,
    shared: EnvironmentHandle,
    lighting: Option<LightingHandle>,
    fed: Option<(AnalyticSky, Sun)>,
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
    fog_gpu: Option<FogGpu>,
    fog_views: HashMap<ViewId, FogView>,
    frame_fog: Option<FrameFog>,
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
            fog_gpu: None,
            fog_views: HashMap::new(),
            frame_fog: None,
        }
    }

    /// Takes the sun from lighting on the CPU too, and feeds lighting the sky's ambient.
    pub fn with_lighting(mut self, lighting: LightingHandle) -> Self {
        self.lighting = Some(lighting);
        self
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
                // The analytic sky feeds lighting again when it comes back.
                self.fed = None;
            }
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
                            ctx.encoder.bind_transient(
                                0,
                                &BindGroupDesc::sequential(
                                    "env.sky_view",
                                    sky_layout,
                                    vec![
                                        BindingResource::buffer(uniform),
                                        BindingResource::buffer(view_buffer),
                                        BindingResource::Texture(transmittance),
                                        BindingResource::Texture(multi),
                                        BindingResource::Sampler(sampler),
                                        BindingResource::Texture(target),
                                    ],
                                ),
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
                            ctx.encoder.bind_transient(
                                0,
                                &BindGroupDesc::sequential(
                                    "env.view",
                                    view_layout,
                                    vec![BindingResource::buffer(view_uniforms)],
                                ),
                            );
                            ctx.encoder.bind_transient(
                                1,
                                &BindGroupDesc::sequential(
                                    "env.aerial",
                                    aerial_layout,
                                    vec![
                                        BindingResource::buffer(uniform),
                                        BindingResource::buffer(view_buffer),
                                        BindingResource::Texture(transmittance),
                                        BindingResource::Texture(multi),
                                        BindingResource::Sampler(sampler),
                                        BindingResource::Texture(target),
                                    ],
                                ),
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
                    Box::new(move |ctx| {
                        let Some(sky_lut) = sky_lut.and_then(|t| ctx.texture(t)) else {
                            shared.lock().capture_need = true;
                            return;
                        };
                        ctx.encoder.update_buffer(view_buffer, 0, &bytes);
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new(SKY_CAPTURE_PASS));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                SKY_CAPTURE_PASS,
                                layout,
                                vec![
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Texture(multi),
                                    BindingResource::Texture(sky_lut),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::buffer(sums),
                                ],
                            ),
                        );
                        ctx.encoder.dispatch(SKY_CAPTURE_GROUPS, 1, 1);
                        ctx.encoder.end_compute_pass();
                        shared.lock().capture_written = true;
                    })
                },
            );
        }

        let (pipeline, layout) = (gpu.composite_pipeline, gpu.composite_layout);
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
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "env.view",
                                view_layout,
                                vec![BindingResource::buffer(view_uniforms)],
                            ),
                        );
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                "env.sky_atmosphere",
                                layout,
                                vec![
                                    BindingResource::Texture(depth),
                                    BindingResource::buffer(env_params),
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Texture(multi),
                                    BindingResource::Texture(sky_lut),
                                    BindingResource::Texture(aerial_lut),
                                    BindingResource::Sampler(sampler),
                                ],
                            ),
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

        let Some((stars, count)) = gpu.stars else {
            return;
        };
        if !frame.stars_on || !frame.sky_on || frame.debug {
            return;
        }
        let (pipeline, layout) = (gpu.stars_pipeline, gpu.stars_layout);
        let shared = self.shared.clone();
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
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "env.view",
                                view_layout,
                                vec![BindingResource::buffer(view_uniforms)],
                            ),
                        );
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                "env.stars",
                                layout,
                                vec![
                                    BindingResource::Texture(depth),
                                    BindingResource::buffer(env_params),
                                    BindingResource::buffer(uniform),
                                    BindingResource::buffer(view_buffer),
                                    BindingResource::Texture(transmittance),
                                    BindingResource::Sampler(sampler),
                                    BindingResource::buffer(stars),
                                ],
                            ),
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
        let grid = FroxelGrid::for_view(view.width, view.height, frame.slices, frame.far_m);
        let fog_view = match self.fog_views.get(&view.id) {
            Some(v) if v.grid == grid => v,
            _ => {
                if let Some(old) = self.fog_views.remove(&view.id) {
                    ctx.device.destroy_texture(old.lit);
                    ctx.device.destroy_texture(old.integrated);
                    ctx.device.destroy_buffer(old.uniform);
                }
                let made = (|| -> Result<FogView, RenderError> {
                    Ok(FogView {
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
                    })
                })();
                let Ok(made) = made else { return };
                self.fog_views.entry(view.id).or_insert(made)
            }
        };
        let (lit, integrated, uniform) = (fog_view.lit, fog_view.integrated, fog_view.uniform);
        {
            let mut s = self.shared.lock();
            s.fog_frames += 1;
            s.fog_outputs.insert(
                view.id,
                FogOutputs {
                    grid,
                    lit_media: lit,
                    integrated,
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
            match view.projection {
                Projection::Perspective { near, .. } => near,
                _ => 0.0,
            },
        );
        graph.import_texture(FOG_LIT, lit, TextureState::Undefined);
        graph.import_texture(FOG_INTEGRATED, integrated, TextureState::Undefined);
        let view_layout = ctx.view_layout;
        let bindings = ctx.scene.forward_bindings();
        let (light_pipeline, light_layout, forward_layout, volumes) = (
            gpu.light_pipeline,
            gpu.light_layout,
            gpu.forward_layout,
            gpu.volumes,
        );
        let shared = self.shared.clone();
        let name = format!("view{}/{FOG_LIGHT_PASS}", view.id.0);
        graph.add_pass(
            FOG_LIGHT_PASS,
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let reads = ForwardLightReads::declare(pass);
                let out = pass
                    .texture(FOG_LIT)
                    .map(|t| pass.write_texture(t, TextureWrite::Storage));
                Box::new(move |ctx| {
                    let (Some(out), Some(view_uniforms)) =
                        (out.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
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
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new(FOG_LIGHT_PASS));
                    ctx.encoder.set_pipeline(light_pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "env.view",
                            view_layout,
                            vec![BindingResource::buffer(view_uniforms)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(
                            FOG_LIGHT_PASS,
                            light_layout,
                            vec![
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(volumes),
                                BindingResource::Texture(out),
                            ],
                        ),
                    );
                    ctx.encoder.bind_transient(2, &forward);
                    let [x, y, z] = grid.size;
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
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "env.view",
                            view_layout,
                            vec![BindingResource::buffer(view_uniforms)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(
                            FOG_INTEGRATE_PASS,
                            integrate_layout,
                            vec![
                                BindingResource::buffer(uniform),
                                BindingResource::Texture(lit),
                                BindingResource::Texture(out),
                            ],
                        ),
                    );
                    let [x, y, _] = grid.size;
                    ctx.encoder.dispatch(x.div_ceil(8), y.div_ceil(8), 1);
                    ctx.encoder.end_compute_pass();
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot + 1));
                        ctx.encoder.resolve_timestamps(pool, slot, 2);
                    }
                })
            },
        );

        let (apply_pipeline, apply_layout, sampler) =
            (gpu.apply_pipeline, gpu.apply_layout, gpu.sampler);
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
                    let slot = shared.lock().span(&name);
                    if let Some((pool, slot)) = slot {
                        ctx.encoder.write_timestamp(pool.at(slot));
                    }
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(apply_pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "env.view",
                                view_layout,
                                vec![BindingResource::buffer(view_uniforms)],
                            ),
                        );
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                FOG_APPLY_PASS,
                                apply_layout,
                                vec![
                                    BindingResource::Texture(depth),
                                    BindingResource::buffer(uniform),
                                    BindingResource::Texture(fog),
                                    BindingResource::Sampler(sampler),
                                ],
                            ),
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

impl RenderFeature for EnvironmentFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Copies the world's wind and game time while the handle follows the world's wind.
    fn extract(&mut self, world: &euc_ecs::World, _out: &mut RenderWorld) {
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

    /// Draws the sky and blends fog over the lit HDR, after lighting has written it.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Lighting,
            SCENE_HDR,
            UseKind::Modify,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let stages = ShaderStages::FRAGMENT;
        let entries = [
            BindingType::DEPTH_2D,
            BindingType::UniformBuffer,
            BindingType::UniformBuffer,
            BindingType::UniformBuffer,
        ]
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("env.sky_fog", entries))?;
        let source =
            format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{ENV_PARAMS_WGSL}{ENV_WGSL}{ENV_FOG_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new("env.sky_fog", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_env"));
        desc.color_targets = vec![ColorTarget::blended(
            euc_rhi::Format::Rgba16Float,
            BlendMode::Alpha,
        )];
        desc.layouts = vec![ctx.view_layout, layout];
        let pipeline = ready_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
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
            params: uniform("env.params", 96)?,
            sun: uniform("env.sun", 32)?,
        });
        if ctx.device.caps().timestamps_in_encoders {
            self.shared.lock().pool = ctx.device.create_timestamp_pool(STAMPS).ok();
        }
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.captured_this_frame = false;
        self.poll_capture(ctx.device);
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
                    && inputs.cloud_cover < 1.0;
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
                });
                // The froxel volume replaces the analytic height fog.
                fog.enabled = false;
            }
        } else {
            self.fog_views.clear();
            self.shared.lock().fog_outputs.clear();
        }
        let sun = lit_sun.unwrap_or(own_sun);
        let in_atmosphere = self.frame_atmosphere.is_some();
        // The table view needs the atmosphere's tables.
        let debug_view = match settings.debug_view {
            EnvDebugView::AtmosphereLuts if !in_atmosphere => EnvDebugView::Off,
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
        let values: [f32; 24] = [
            sky.glow.max(0.0),
            sky.ground_albedo.max(0.0),
            0.0,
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
            0.0,
            0.0,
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
            self.fed = Some((sky, sun));
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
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
        if let Some(frame) = self.frame_atmosphere {
            self.build_atmosphere(view, graph, ctx, view_buffer, frame);
            if !frame.debug || self.frame_fog.is_some_and(|f| f.debug > 0.0) {
                self.build_fog(view, graph, ctx);
            }
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        let (pipeline, layout, params, own_sun) = (gpu.pipeline, gpu.layout, gpu.params, gpu.sun);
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
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "env.view",
                                view_layout,
                                vec![BindingResource::buffer(view_uniforms)],
                            ),
                        );
                        ctx.encoder.bind_transient(
                            1,
                            &BindGroupDesc::sequential(
                                "env.sky_fog",
                                layout,
                                vec![
                                    BindingResource::Texture(depth),
                                    BindingResource::buffer(params),
                                    BindingResource::buffer(sun),
                                    BindingResource::buffer(view_buffer),
                                ],
                            ),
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
        let s = self.shared.lock();
        vec![
            ("env.sky_fog_draws", s.draws),
            ("env.lut_bakes", s.lut_bakes),
            ("env.sky_view_bakes", s.sky_view_bakes),
            ("env.star_draws", s.star_draws),
            ("env.sky_captures", s.sky_captures),
            ("env.fog_frames", s.fog_frames),
        ]
    }
}
