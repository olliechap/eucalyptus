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

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_lighting::{LightingHandle, SkyLight, SunState, SUN};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BuildContext, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, GBUFFER_DEPTH,
    SCENE_HDR,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget, Device,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, ShaderStages, StoreOp, Texture,
    TimestampPool,
};

use crate::settings::{self, EnvDebugView, EnvSettings};
use crate::sky::{
    sky_ambient, sky_scale, AnalyticSky, FogSettings, SkyBrightness, Sun, SUN_DISC_MAX_NITS,
};
use crate::wind::WindTexture;
use crate::WindVolume;

/// The sky and fog pass, as it appears in the graph and in timings.
pub const SKY_FOG_PASS: &str = "env.sky_fog";

const ENV_WGSL: &str = r#"
struct EnvParams {
    // Glow, ground albedo, unused, unused.
    sky: vec4<f32>,
    // Density, fog height, inscatter, sky distance.
    fog: vec4<f32>,
    // Sky on, fog on, sun disc on, disc limit in nits.
    flags: vec4<f32>,
    // The shape's scale to nits above the horizon (rgb), and below it.
    upper: vec4<f32>,
    lower: vec4<f32>,
    // Fog far distance in metres, debug view (0 off, 1 fog media, 2 fog in-scatter), unused.
    extra: vec4<f32>,
};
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

fn log_profile(u: f32) -> f32 {
    return sign(u) * log(1.0 + abs(u));
}

fn fog_depth(eye_y: f32, dir_y: f32, distance: f32) -> f32 {
    let density = max(params.fog.x, 0.0);
    let u0 = eye_y - params.fog.y;
    let rise = dir_y * distance;
    if (abs(rise) < 1e-3) {
        let mid = u0 + rise * 0.5;
        return density / (1.0 + abs(mid)) * distance;
    }
    return density * (log_profile(u0 + rise) - log_profile(u0)) / dir_y;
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
    pool: Option<TimestampPool>,
    stamps: u32,
    spans: Vec<(String, u32)>,
    draws: u64,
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

    /// Sky and fog draws so far.
    pub fn draws(&self) -> u64 {
        self.lock().draws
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

/// Analytic sky and height fog on the GPU. Keep its [`EnvironmentHandle`] to change them.
pub struct EnvironmentFeature {
    gpu: Option<Gpu>,
    shared: EnvironmentHandle,
    lighting: Option<LightingHandle>,
    fed: Option<(AnalyticSky, Sun)>,
    views: HashMap<ViewId, Buffer>,
    active: bool,
    wind: Option<WindTexture>,
}

impl Default for EnvironmentFeature {
    fn default() -> Self {
        Self::new()
    }
}

/// Timestamp slots: two per view.
const STAMPS: u32 = 16;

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

    fn view_buffer(&mut self, device: &Device, view: ViewId) -> Option<Buffer> {
        if let Some(b) = self.views.get(&view) {
            return Some(*b);
        }
        let b = device
            .create_buffer(&BufferDesc::new(
                format!("env.view{}", view.0),
                16,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        self.views.insert(view, b);
        Some(b)
    }
}

impl RenderFeature for EnvironmentFeature {
    fn name(&self) -> &'static str {
        Self::NAME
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
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{ENV_WGSL}");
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
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let lit_sun = self
            .lighting
            .as_ref()
            .and_then(|l| l.sun())
            .map(sun_from_lighting);
        let (sky, sky_on, own_sun, mut fog, settings, competitive, wind) = {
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
            )
        };
        if let Some(volume) = wind {
            let reuse = self.wind.as_ref().filter(|t| t.size() == volume.size());
            match reuse {
                Some(texture) => texture.upload(ctx.device, &volume)?,
                None => self.wind = Some(WindTexture::new(ctx.device, &volume)?),
            }
            self.shared.lock().wind = self.wind.as_ref().map(WindTexture::texture);
        }
        if competitive {
            let cap = settings.competitive_max_extinction;
            fog.height_fog.density = fog.height_fog.density.min(cap);
        }
        let sun = lit_sun.unwrap_or(own_sun);
        self.active = sky_on
            || (fog.enabled && fog.height_fog.density > 0.0)
            || settings.debug_view != EnvDebugView::Off;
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
            if sky.sun_disc { 1.0 } else { 0.0 },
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
            settings.debug_view.code(),
            0.0,
            0.0,
        ];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        ctx.device.write_buffer(gpu.params, 0, &bytes)?;
        ctx.device.write_buffer(gpu.sun, 0, &own_sun.to_bytes())?;
        if let Some(lighting) = &self.lighting {
            if sky_on && !follows_lighting && self.fed != Some((sky, sun)) {
                let (upper, lower) = sky_ambient(&sky, &sun);
                lighting.set_sky(SkyLight {
                    intensity_scale: 1.0,
                    upper_hemisphere_color: upper,
                    lower_hemisphere_color: lower,
                });
                self.fed = Some((sky, sun));
            }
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
    }

    fn settings(&self) -> &'static [&'static str] {
        settings::KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.shared.lock().settings.apply(key, value)
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![("env.sky_fog_draws", self.shared.draws())]
    }
}
