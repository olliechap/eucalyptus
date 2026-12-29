//! Wetness, puddles and snow on the GPU (ENV-09): the clipmap's texture, and the passes that
//! put the weather on the G-buffer.
//!
//! One pass serves every opaque surface, whoever drew it: at the end of
//! [`InsertionPoint::MaterialResolve`], when materials, the visibility buffer, terrain,
//! characters, foliage and decals have all written the G-buffer, `env.surface_copy` copies
//! `gbuffer.albedo` and `gbuffer.normal`, and `env.surface_weather` rewrites both through the
//! renderer's shared `env_wetness` and `env_snow` ([`SURFACE_WEATHER_WGSL`]). It writes no
//! other target and leaves albedo's alpha alone, and it discards the sky and pixels with no water
//! or snow on them.
//!
//! How much of it a pixel takes (ENV-35) comes from its instance's material
//! ([`euc_renderer::MaterialWeather`]), found through `gbuffer.ids` as the fog's share is, or, with
//! no instance, from the standard model's parameter. A pixel of another shading model takes what
//! the model's [`euc_renderer::ModelWeather`] says, and keeps its normal target's alpha, which may
//! not be metallic: skin gets wet, and an eye or a game's own model stays as it was.
//!
//! A dry world draws the same bits by construction: with no clipmap, or with nothing wet in it
//! or in the open-sky sample, no pass is added and no texture is made.
//!
//! Where the view has a rain occlusion map (ENV-34), what stands under open sky is at least as
//! wet and as white as open ground at the eye, so a roof is wet over a floor the shelter mask
//! keeps dry. The puddle byte is left alone.
//!
//! While rain falls at the eye (ENV-47) the same pass rings the puddles and runs water down the
//! walls, where the rain reaches. Its clock is the world's, wrapped here from `f64`; with no rain
//! the shader takes none of it.
//!
//! The clipmap's snow is a share of the model's `snow_cap_m`. The pass turns it into metres, once,
//! so the shared functions know how deep it is.
//!
//! The texture is a layer a clipmap level, `Rgba8Unorm`, toroidal as the clipmap is. A level's
//! rows and its place ([`ClipCopy`]) are uploaded together, so a texel is never read at another
//! texel's position. The puddle byte is used as it is: shelter and capacity are already in it,
//! and nothing here could apply them again.

use std::collections::HashMap;

use euc_ecs::World;
use euc_math::WorldPos;
use euc_renderer::deferred::{create_pipeline, GBUFFER_MODEL_WGSL};
use euc_renderer::shaders::{FULLSCREEN_WGSL, SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    rain_layout_entries, BuildContext, DebugView, GraphTextureDesc, InsertionPoint, PassKind,
    PrepareContext, RainReads, RenderError, RenderGraph, ResourceUse, TextureRead, TextureWrite,
    UseKind, View, ViewId, ViewKind, FLAG_MOVES, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE,
    GBUFFER_IDS, GBUFFER_NORMAL, RAIN_CYCLE_M, RAIN_CYCLE_S, RAIN_OCCLUSION_WGSL, SCENE_HDR,
    SURFACE_WEATHER_WGSL,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, SampleKind, ShaderStages, StoreOp, Texture, TextureDesc,
    TextureRegion, TextureUsage, ViewDimension,
};
use euc_weather::{
    SurfaceWetness, WetnessClipmap, WetnessModel, WorldClock, CLIPMAP_LEVELS, CLIPMAP_SIDE,
    CLIPMAP_TEXEL_M,
};

use crate::wetness::{clipmap_centre, open_sky, ClipCopy, WetnessParams};

/// Copies the albedo and the normal target for [`SURFACE_WEATHER_PASS`] to read.
pub const SURFACE_COPY_PASS: &str = "env.surface_copy";
/// Puts water and snow on the G-buffer.
pub const SURFACE_WEATHER_PASS: &str = "env.surface_weather";
/// The `wetness` debug view: red wetness, green puddle, blue snow over opaque pixels.
pub const WETNESS_DEBUG_PASS: &str = "env.wetness_debug";
const ALBEDO_SRC: &str = "env.surface_albedo_src";
const NORMAL_SRC: &str = "env.surface_normal_src";

/// The integer anchor is a multiple of the coarsest texel, so every level's anchor texel is
/// whole.
const ANCHOR_M: i64 = CLIPMAP_TEXEL_M[CLIPMAP_LEVELS - 1] as i64;
/// `vec4`s in the `WetView` uniform.
const WET_VIEW_VECS: usize = 4 + 2 * CLIPMAP_LEVELS;
const WET_VIEW_BYTES: u64 = WET_VIEW_VECS as u64 * 16;

const WET_VIEW_WGSL: &str = r#"
struct WetView {
    // The anchor in whole world metres (x, z), near the eye.
    anchor: vec4<i32>,
    // The eye from the anchor (x, z), the puddle threshold, the eye's height on the runs' pattern.
    eye: vec4<f32>,
    // Open ground at the eye, past the last level; the metres of snow a full byte stands for.
    open_sky: vec4<f32>,
    // Rain at the eye in mm/h, seconds on its clock.
    rain: vec4<f32>,
    // A level: the anchor's texel from the level's least one (xy) and in the torus (zw).
    place: array<vec4<i32>, 3>,
    // The texel's edge in metres, and 1 once the level is filled.
    size: array<vec4<f32>, 3>,
};
@group(2) @binding(0) var depth_tex: texture_depth_2d;
@group(2) @binding(1) var<uniform> wet: WetView;
@group(2) @binding(2) var clip_tex: texture_2d_array<f32>;

// The surface point of a pixel in metres from the anchor (x, z).
fn wet_point(pos: vec4<f32>, depth: f32) -> vec2<f32> {
    let uv = pos.xy * u_view.viewport.zw;
    let ndc = vec3<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth);
    let p = u_view.inv_view_proj * vec4<f32>(ndc, 1.0);
    let q = p.xz / p.w - u_view.camera_pos.xz + wet.eye.xy;
    return clamp(q, vec2<f32>(-1.0e6), vec2<f32>(1.0e6));
}

// Wetness, puddle and snow: the finest level that holds the point, blended into the next one
// over its last 8 texels, and the open-sky sample past the last.
fn wet_at(q: vec2<f32>) -> vec3<f32> {
    var v = wet.open_sky.xyz;
    for (var i = 2; i >= 0; i = i - 1) {
        let size = wet.size[i];
        if (size.y < 0.5) {
            continue;
        }
        let u = q / size.x;
        let whole = floor(u);
        let at = vec2<i32>(whole);
        let inside = at + wet.place[i].xy;
        if (any(inside < vec2<i32>(0)) || any(inside >= vec2<i32>(256))) {
            continue;
        }
        let texel = textureLoad(clip_tex, (at + wet.place[i].zw) & vec2<i32>(255), i, 0).xyz;
        let near = vec2<f32>(inside) + (u - whole);
        let far = vec2<f32>(256.0) - near;
        let share = min(min(near.x, near.y), min(far.x, far.y)) / 8.0;
        if (share >= 1.0) {
            v = texel;
        } else {
            v = v + (texel - v) * share;
        }
    }
    return v;
}
"#;

const SURFACE_WGSL: &str = r#"
@group(2) @binding(3) var albedo_tex: texture_2d<f32>;
@group(2) @binding(4) var normal_tex: texture_2d<f32>;
@group(2) @binding(5) var emissive_tex: texture_2d<f32>;
@group(2) @binding(6) var ids_tex: texture_2d<u32>;

fn wet_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let wrapped = (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select(wrapped, p, n.z >= 0.0);
}

fn wet_oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// The pixel's instance: its id, 0 for none.
fn wet_instance(px: vec2<i32>) -> u32 {
    return textureLoad(ids_tex, px, 0).x & 0xfffffffu;
}

// Whether the instance is skinned.
fn wet_moves(id: u32) -> bool {
    if (id == 0u) {
        return false;
    }
    let slot = id - 1u;
    return instance_palette(slot) != NO_SKIN || (instance_flags(slot) & INSTANCE_MOVES) != 0u;
}

// What the pixel's surface takes: its material's word, or with no instance the standard model's
// parameter. Another model keeps its parameter to itself.
fn wet_takes(id: u32, moves: bool, model: u32, e: vec4<f32>) -> EnvSurfaceTakes {
    if (id != 0u) {
        return env_takes_material(material_flags(instance_material(id - 1u)), moves);
    }
    if (model != 0u) {
        return env_takes_all();
    }
    return env_takes_param(gb_model_param(e));
}

// Metres from the GPU scene's origin of what lies at `depth` under the pixel.
fn wet_world(pos: vec2<f32>, depth: f32) -> vec3<f32> {
    let uv = pos * u_view.viewport.zw;
    let ndc = vec3<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth);
    let p = u_view.inv_view_proj * vec4<f32>(ndc, 1.0);
    return p.xyz / p.w;
}

// The rain on the pixel: `up` is the normal of its water or its wall.
fn wet_rain(pos: vec4<f32>, depth: f32, up: vec3<f32>, open: f32) -> EnvRain {
    let p = wet_world(pos.xy, depth);
    let ray = normalize(p - wet_world(pos.xy, min(depth * 2.0, 1.0) + 1e-6));
    let wide = length(wet_world(pos.xy + vec2<f32>(1.0, 0.0), depth) - p);
    let footprint = wide / max(abs(dot(ray, up)), 0.02);
    return EnvRain(wet.rain.x, open, wet.rain.y, wet.eye.w + p.y - u_view.camera_pos.y, footprint);
}

struct SurfaceOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
};

@fragment
fn fs_surface_weather(@builtin(position) pos: vec4<f32>) -> SurfaceOut {
    let px = vec2<i32>(pos.xy);
    let depth = textureLoad(depth_tex, px, 0);
    if (depth <= 0.0) {
        discard;
    }
    let e = textureLoad(emissive_tex, px, 0);
    let model = gb_model_id(e);
    let model_takes = gb_model_weather(model);
    if (model != 0u && all(model_takes == vec3<f32>(0.0))) {
        discard;
    }
    let q = wet_point(pos, depth);
    let id = wet_instance(px);
    let moves = wet_moves(id);
    let takes = wet_takes(id, moves, model, e);
    let sky = wet_sky(pos, depth);
    var v = wet_at(q);
    // Where the sky is known to be open the water and the snow are at least open ground's.
    if (sky.y > 0.5) {
        v = vec3<f32>(max(v.x, wet.open_sky.x * sky.x), v.y, max(v.z, wet.open_sky.z * sky.x));
    }
    // Nothing a surface refuses is worked out, so what takes none of it keeps its bits.
    let some = vec3<bool>(takes.water > 0.0, takes.water > 0.0, takes.snow > 0.0);
    v = select(vec3<f32>(0.0), v, some);
    if (all(v == vec3<f32>(0.0))) {
        discard;
    }
    let whole = floor(q);
    let cell = wet.anchor.xy + vec2<i32>(whole);
    let frac = q - whole;
    let albedo = textureLoad(albedo_tex, px, 0);
    let nm = textureLoad(normal_tex, px, 0);
    var p: EnvSurfacePixel;
    p.albedo = albedo.rgb;
    p.normal = wet_oct_decode(nm.xy);
    p.roughness = nm.z;
    p.metallic = nm.w;
    let w = EnvSurfaceWeather(v.x, v.y, v.z * wet.open_sky.w);
    var out: SurfaceOut;
    if (model != 0u) {
        let o = env_model_weather(p, model_takes, takes, w, cell, frac);
        out.albedo = vec4<f32>(o.albedo, albedo.a);
        out.normal = vec4<f32>(nm.xy, o.roughness, nm.w);
        return out;
    }
    let covered = takes.puddles > 0.0 && env_puddle_cover(w.puddle, p.normal.y, wet.eye.z, cell, frac) > 0.0;
    var o = env_wetness(p, takes, w, wet.eye.z, cell, frac);
    // What moves carries no pattern of the world's.
    if (wet.rain.x > 0.0 && sky.x > 0.0 && !moves) {
        let facing = select(p.normal, vec3<f32>(0.0, 1.0, 0.0), covered);
        let rain = wet_rain(pos, depth, facing, sky.x);
        o = env_rained(o, p.normal.y, takes, w, wet.eye.z, cell, frac, rain);
    }
    o = env_snow(o, takes, w, cell, frac);
    out.albedo = vec4<f32>(o.albedo, albedo.a);
    // Only a puddle, running water and deep snow turn the normal: elsewhere its stored bits go back
    // as they were.
    var oct = nm.xy;
    if (covered || any(o.normal != p.normal)) {
        oct = wet_oct_encode(o.normal);
    }
    out.normal = vec4<f32>(oct, o.roughness, o.metallic);
    return out;
}
"#;

/// `wet_sky`: the share of the rain that reaches the pixel, and 1 where that is known. With no rain
/// map the clipmap is all there is to go by.
const NO_RAIN_WGSL: &str = r#"
fn wet_sky(pos: vec4<f32>, depth: f32) -> vec2<f32> {
    return vec2<f32>(1.0, 0.0);
}
"#;

/// The point is taken 0.2 m off the surface: a wall belongs to what is in front of it.
const RAIN_WGSL: &str = r#"
@group(2) @binding(7) var rain_map_tex: texture_2d<f32>;
@group(2) @binding(8) var<uniform> rain_params: RainParams;

fn wet_sky(pos: vec4<f32>, depth: f32) -> vec2<f32> {
    let n = wet_oct_decode(textureLoad(normal_tex, vec2<i32>(pos.xy), 0).xy);
    let q = wet_world(pos.xy, depth) + 0.2 * n;
    // Past the map nothing is known to be open, so the clipmap's shelter stands.
    if (!rain_mapped(q.xz)) {
        return vec2<f32>(1.0, 0.0);
    }
    return vec2<f32>(1.0 - rain_covered(q), 1.0);
}
"#;

const DEBUG_WGSL: &str = r#"
@fragment
fn fs_wetness_debug(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let depth = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    if (depth <= 0.0) {
        discard;
    }
    return vec4<f32>(wet_at(wet_point(pos, depth)), 1.0);
}
"#;

struct Pipelines {
    /// The [`euc_renderer::ShadingModelTable::generation`] the surface pipelines were made for.
    models: u64,
    surface: PipelineHandle,
    surface_layout: BindGroupLayout,
    /// The same with a rain map to read.
    under_rain: PipelineHandle,
    under_rain_layout: BindGroupLayout,
    debug: PipelineHandle,
    debug_layout: BindGroupLayout,
}

impl Pipelines {
    fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let layout = |label: &str, surface: bool, rain: bool| {
            let clip = BindingType::SampledTexture {
                sample: SampleKind::Float { filterable: true },
                dimension: ViewDimension::D2Array,
                multisampled: false,
            };
            let entries = [BindingType::DEPTH_2D, BindingType::UniformBuffer, clip]
                .into_iter()
                .chain(
                    [
                        BindingType::TEXTURE_2D,
                        BindingType::TEXTURE_2D,
                        BindingType::TEXTURE_2D,
                        BindingType::TEXTURE_2D_UINT,
                    ]
                    .into_iter()
                    .filter(|_| surface),
                )
                .enumerate()
                .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::FRAGMENT, ty))
                .chain(
                    rain_layout_entries(7, ShaderStages::FRAGMENT)
                        .into_iter()
                        .filter(|_| rain),
                )
                .collect();
            ctx.device
                .create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
        };
        let pipeline =
            |mut desc: GraphicsPipelineDesc, source: &str, entry: &str, targets, group| {
                desc.fragment = Some(ctx.shaders.stage(source, entry));
                desc.color_targets = targets;
                desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), group];
                create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
            };
        // Albedo's alpha is the material's occlusion: never written.
        let mut albedo = ColorTarget::new(Format::Rgba8UnormSrgb);
        albedo.write_mask = 0b0111;
        let models = ctx.scene.shading_models();
        let model_weather = models.weather_wgsl();
        let surface_with = |label: &str, open: &str, group| {
            let source = format!(
                "{VIEW_WGSL}{SCENE_WGSL}{FULLSCREEN_WGSL}{GBUFFER_MODEL_WGSL}{model_weather}\
                 {SURFACE_WEATHER_WGSL}{WET_VIEW_WGSL}\
                 const INSTANCE_MOVES: u32 = {FLAG_MOVES}u;\n{SURFACE_WGSL}{open}"
            );
            pipeline(
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&source, "vs_fullscreen")),
                &source,
                "fs_surface_weather",
                vec![albedo, ColorTarget::new(Format::Rgba16Float)],
                group,
            )
        };
        let surface_layout = layout("env.surface_weather", true, false)?;
        let surface = surface_with("env.surface_weather", NO_RAIN_WGSL, surface_layout)?;
        let under_rain_layout = layout("env.surface_weather_rain", true, true)?;
        let under_rain = surface_with(
            "env.surface_weather_rain",
            &format!("{RAIN_OCCLUSION_WGSL}{RAIN_WGSL}"),
            under_rain_layout,
        )?;
        let debug_layout = layout("env.wetness_debug", false, false)?;
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{WET_VIEW_WGSL}{DEBUG_WGSL}");
        let debug = pipeline(
            GraphicsPipelineDesc::new(
                "env.wetness_debug",
                ctx.shaders.stage(&source, "vs_fullscreen"),
            ),
            &source,
            "fs_wetness_debug",
            vec![ColorTarget::new(Format::Rgba16Float)],
            debug_layout,
        )?;
        Ok(Self {
            models: models.generation(),
            surface,
            surface_layout,
            under_rain,
            under_rain_layout,
            debug,
            debug_layout,
        })
    }
}

/// Views whose surfaces take the weather. Captures and the light baked from them stay dry.
fn takes_weather(view: &View) -> bool {
    matches!(view.kind, ViewKind::Main | ViewKind::Editor)
}

/// The feature's wetness: the clipmap's copy, its texture, the pipelines and a uniform a view.
#[derive(Default)]
pub(crate) struct Wetness {
    /// The clipmap as last extracted; `None` with no clipmap, or while turned off.
    copy: Option<Box<ClipCopy>>,
    /// The main view's eye in the last prepare: where extract samples open ground.
    eye: Option<WorldPos>,
    /// Made once a clipmap is there, so the first rain does not wait for them.
    pipelines: Option<Pipelines>,
    /// Made once something is wet.
    texture: Option<Texture>,
    views: HashMap<ViewId, Buffer>,
    /// This frame's threshold, and whether anything draws.
    threshold: f32,
    /// Rain at the eye in mm/h, seconds on its clock wrapped at [`RAIN_CYCLE_S`], and the
    /// metres of snow a full byte stands for.
    rain: [f32; 2],
    snow_cap_m: f32,
    drawing: bool,
}

impl Wetness {
    /// The uses the surface pass adds to the feature's: it reads what every writer at
    /// `MaterialResolve` left, so the feature builds after them all. What it writes back there,
    /// lighting reads at its own point.
    pub fn uses() -> [ResourceUse; 3] {
        [GBUFFER_ALBEDO, GBUFFER_NORMAL, GBUFFER_IDS]
            .map(|name| ResourceUse::new(InsertionPoint::MaterialResolve, name, UseKind::Read))
    }

    /// Copies the open-sky sample at the eye and the clipmap rows that changed, and returns the
    /// frame's parameters. Before the first frame has shown where the eye is, the clipmap's
    /// centre stands in for it.
    pub fn extract(&mut self, world: &World, on: bool, puddle_threshold: f32) -> WetnessParams {
        let clipmap = world.resource::<WetnessClipmap>();
        let eye = self.eye.or_else(|| clipmap.and_then(clipmap_centre));
        let (params, sample) = match eye {
            Some(eye) => open_sky(world, eye, puddle_threshold),
            None => (
                WetnessParams {
                    puddle_threshold,
                    ..WetnessParams::default()
                },
                [0; 3],
            ),
        };
        let seconds = world
            .resource::<WorldClock>()
            .map_or(0.0, WorldClock::seconds);
        self.rain = [
            params.rain_rate_mmph,
            seconds.rem_euclid(RAIN_CYCLE_S) as f32,
        ];
        self.snow_cap_m = world
            .resource::<SurfaceWetness>()
            .map_or_else(WetnessModel::default, |w| *w.model())
            .snow_cap_m;
        match clipmap.filter(|_| on) {
            Some(clipmap) => self
                .copy
                .get_or_insert_with(Box::default)
                .take(clipmap, sample),
            None => self.copy = None,
        }
        params
    }

    pub fn has_clipmap(&self) -> bool {
        self.copy.is_some()
    }

    /// Whether open ground at the eye is wet or white, and drawn so.
    pub fn lies_in_the_open(&self) -> bool {
        let sky = self.copy.as_ref().map_or([0; 3], |copy| copy.open_sky);
        sky[0] | sky[2] != 0
    }

    /// Uploads the changed rows; the first time anything is wet, makes the texture and uploads
    /// it whole. Returns the rows uploaded.
    pub fn prepare(
        &mut self,
        ctx: &PrepareContext<'_>,
        puddle_threshold: f32,
    ) -> Result<u64, RenderError> {
        let of = |kind| ctx.views.iter().find(|v| v.kind == kind);
        if let Some(view) = of(ViewKind::Main).or_else(|| of(ViewKind::Editor)) {
            self.eye = Some(view.position);
        }
        self.threshold = puddle_threshold;
        self.drawing = false;
        let Some(copy) = self.copy.as_deref_mut() else {
            self.free(ctx.device);
            return Ok(0);
        };
        let models = ctx.scene.shading_models().generation();
        if self.pipelines.as_ref().is_none_or(|p| p.models != models) {
            self.pipelines = Some(Pipelines::new(ctx)?);
        }
        self.drawing = !copy.dry();
        let (texture, whole) = match self.texture {
            Some(texture) => (texture, false),
            None if !self.drawing => return Ok(0),
            None => {
                let mut desc = TextureDesc::d2(
                    "env.wetness",
                    CLIPMAP_SIDE,
                    CLIPMAP_SIDE,
                    Format::Rgba8Unorm,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                );
                desc.array_layers = CLIPMAP_LEVELS as u16;
                (
                    *self.texture.insert(ctx.device.create_texture(&desc)?),
                    true,
                )
            }
        };
        let mut rows = 0;
        for (layer, level) in copy.levels.iter_mut().enumerate() {
            for (first, count) in level.take_runs(whole) {
                let mut region = TextureRegion::full(CLIPMAP_SIDE, count);
                region.origin = [0, first, layer as u32];
                let from = (first * CLIPMAP_SIDE) as usize;
                let texels = &level.texels[from..from + (count * CLIPMAP_SIDE) as usize];
                ctx.device
                    .write_texture(texture, &region, texels.as_flattened(), None)?;
                rows += u64::from(count);
            }
        }
        Ok(rows)
    }

    /// `env.surface_copy` and `env.surface_weather` for a wet view, and with `debug` the
    /// `wetness` view over its lit image. Nothing while everything is dry.
    pub fn build(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        debug: bool,
    ) {
        if !self.drawing || !takes_weather(view) || ctx.debug_view == DebugView::Overdraw {
            return;
        }
        let Some(albedo) = graph
            .texture(GBUFFER_ALBEDO)
            .and_then(|t| graph.texture_desc(t))
        else {
            return;
        };
        let Some(uniform) = self.view_buffer(ctx.device, view.id) else {
            return;
        };
        let (Some(copy), Some(pipelines), Some(clip)) = (&self.copy, &self.pipelines, self.texture)
        else {
            return;
        };
        let bytes = view_bytes(
            copy,
            view.position,
            self.threshold,
            self.rain,
            self.snow_cap_m,
        );
        let debug_bytes = debug.then(|| bytes.clone());
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let no_map = (pipelines.surface, pipelines.surface_layout);
        let with_map = (pipelines.under_rain, pipelines.under_rain_layout);
        let [w, h] = albedo.drawn_size();
        let like = |format: Format| GraphTextureDesc {
            format,
            mips: 1,
            layers: 1,
            ..albedo
        };
        graph.create_texture(ALBEDO_SRC, like(Format::Rgba8UnormSrgb));
        graph.create_texture(NORMAL_SRC, like(Format::Rgba16Float));
        graph.add_pass(
            SURFACE_COPY_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Copy,
            move |pass| {
                let copies = [(GBUFFER_ALBEDO, ALBEDO_SRC), (GBUFFER_NORMAL, NORMAL_SRC)].map(
                    |(from, to)| {
                        let src = pass
                            .texture(from)
                            .map(|t| pass.read_texture(t, TextureRead::Copy));
                        let dst = pass
                            .texture(to)
                            .map(|t| pass.write_texture(t, TextureWrite::Copy));
                        (src, dst)
                    },
                );
                Box::new(move |ctx| {
                    for (src, dst) in copies {
                        if let (Some(src), Some(dst)) = (
                            src.and_then(|t| ctx.texture(t)),
                            dst.and_then(|t| ctx.texture(t)),
                        ) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    }
                })
            },
        );
        graph.add_pass(
            SURFACE_WEATHER_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                for (slot, name) in [GBUFFER_ALBEDO, GBUFFER_NORMAL].into_iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                let reads = [
                    GBUFFER_DEPTH,
                    ALBEDO_SRC,
                    NORMAL_SRC,
                    GBUFFER_EMISSIVE,
                    GBUFFER_IDS,
                ]
                .map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                let rain = RainReads::declare(pass);
                Box::new(move |ctx| {
                    let rain = rain.resolve(ctx);
                    let (pipeline, layout) = if rain.is_some() { with_map } else { no_map };
                    let [Some(depth), Some(albedo), Some(normal), Some(emissive), Some(ids)] =
                        reads.map(|t| t.and_then(|t| ctx.texture(t)))
                    else {
                        return;
                    };
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    ctx.encoder.update_buffer(uniform, 0, &bytes);
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.bind_sequential(
                            2,
                            "env.surface_weather",
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(uniform),
                                BindingResource::Texture(clip),
                                BindingResource::Texture(albedo),
                                BindingResource::Texture(normal),
                                BindingResource::Texture(emissive),
                                BindingResource::Texture(ids),
                            ]
                            .into_iter()
                            .chain(rain.into_iter().flat_map(|(map, params)| {
                                [
                                    BindingResource::Texture(map),
                                    BindingResource::buffer(params),
                                ]
                            })),
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
        let Some(bytes) = debug_bytes.filter(|_| graph.texture(SCENE_HDR).is_some()) else {
            return;
        };
        let (pipeline, layout) = (pipelines.debug, pipelines.debug_layout);
        // After the sky and the fog, so neither lies over it.
        graph.add_pass(
            WETNESS_DEBUG_PASS,
            InsertionPoint::PostOpaque,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(view)) =
                        (depth.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    ctx.encoder.update_buffer(uniform, 0, &bytes);
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.bind_sequential(
                            1,
                            "env.wetness_debug",
                            layout,
                            [
                                BindingResource::Texture(depth),
                                BindingResource::buffer(uniform),
                                BindingResource::Texture(clip),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }

    fn view_buffer(&mut self, device: &Device, view: ViewId) -> Option<Buffer> {
        if let Some(buffer) = self.views.get(&view) {
            return Some(*buffer);
        }
        let buffer = device
            .create_buffer(&BufferDesc::new(
                format!("env.wetness_view{}", view.0),
                WET_VIEW_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        self.views.insert(view, buffer);
        Some(buffer)
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees the texture and every view's uniform: handles are not freed on drop.
    pub fn free(&mut self, device: &Device) {
        if let Some(texture) = self.texture.take() {
            device.destroy_texture(texture);
        }
        for (_, buffer) in self.views.drain() {
            device.destroy_buffer(buffer);
        }
    }
}

/// The `WetView` uniform for a view at `eye`. Every world texel index starts from an integer
/// anchor within a coarse texel of the eye, worked out in `f64`, so nothing is lost far from
/// the origin.
fn view_bytes(
    copy: &ClipCopy,
    eye: WorldPos,
    threshold: f32,
    rain: [f32; 2],
    snow_cap_m: f32,
) -> Vec<u8> {
    // `as` saturates far outside any world, and is 0 for a position that is not finite.
    let anchor =
        [eye.0.x, eye.0.z].map(|v| ((v / ANCHOR_M as f64).floor() as i64).saturating_mul(ANCHOR_M));
    let from = |v: f64, anchor: i64| ((v - anchor as f64) as f32).to_bits();
    // The shader's metres wrap as its `i32`s do, and so do the twin's.
    let mut words: Vec<u32> = vec![anchor[0] as u32, anchor[1] as u32, 0, 0];
    words.extend([
        from(eye.0.x, anchor[0]),
        from(eye.0.z, anchor[1]),
        threshold.to_bits(),
        (eye.0.y.rem_euclid(RAIN_CYCLE_M).max(0.0) as f32).to_bits(),
    ]);
    words.extend(copy.open_sky.map(|b| (f32::from(b) / 255.0).to_bits()));
    words.push(snow_cap_m.to_bits());
    words.extend([rain[0].to_bits(), rain[1].to_bits(), 0, 0]);
    let side = i64::from(CLIPMAP_SIDE);
    for (level, texel_m) in copy.levels.iter().zip(CLIPMAP_TEXEL_M) {
        let at = anchor.map(|a| a / texel_m as i64);
        // A level left far behind (a teleport before its refresh) holds nothing in view:
        // clamped past any point a pixel can be at.
        let place = |axis: usize| {
            at[axis]
                .saturating_sub(level.min_texel[axis])
                .clamp(-(1 << 24), 1 << 24) as i32 as u32
        };
        words.extend([place(0), place(1)]);
        words.extend(at.map(|a| a.rem_euclid(side) as u32));
    }
    for (level, texel_m) in copy.levels.iter().zip(CLIPMAP_TEXEL_M) {
        let filled = if level.filled() { 1.0f32 } else { 0.0 };
        words.extend([(texel_m as f32).to_bits(), filled.to_bits(), 0, 0]);
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}
