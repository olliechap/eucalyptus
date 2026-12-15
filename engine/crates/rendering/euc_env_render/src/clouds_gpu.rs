//! The clouds' GPU passes (ENV-06). The shape and detail noise are baked once by compute, or
//! uploaded from a cooked set (ENV-21);
//! `env.cloud_shadow` marches the shadow map along the light in prepare, on its own
//! submission, so lighting's resolve and the fog read it like an uploaded texture;
//! `env.clouds` marches each view at a fraction of its resolution (with `r.env.cloud_temporal`,
//! one texel in 16 a frame and the rest reprojected from the view's history, ENV-16);
//! `env.clouds_apply` upsamples
//! that over the lit HDR with depth-aware weights and the air in front of the clouds.
//! [`crate::clouds`] holds the CPU twin of each.

use euc_math::WorldPos;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{PrepareContext, RenderError};
use euc_rhi::{
    AddressMode, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    ComputePassDesc, ComputePipelineDesc, Device, FilterMode, Format, GraphicsPipelineDesc,
    PipelineDesc, PipelineHandle, SampleKind, Sampler, SamplerDesc, ShaderStages, StorageAccess,
    Texture, TextureDesc, TextureDimension, TextureRegion, TextureUsage, ViewDimension,
};

use crate::atmosphere_gpu::{constants, ATMO_CORE_WGSL, ATMO_TRANSMITTANCE_WGSL, SKY_LIGHT_WGSL};
use crate::clouds::{
    cover_noise, CloudCover, CloudCoverage, CloudLayer, CloudLighting, CloudShadowFrame,
    CLOUD_ALBEDO, CLOUD_LIGHT_MARCH_M, CLOUD_MIN_TRANSMITTANCE, CLOUD_SHADOW_STEPS,
    COVER_NOISE_SIZE, DETAIL_NOISE_SIZE, MAX_CLOUD_LAYERS, SHAPE_NOISE_SIZE,
};
use crate::noise_set::CloudNoiseSet;
use crate::sky::SUN_DISC_MAX_NITS;

/// The format of a view's clouds: scattered light (rgb) and transmittance (a).
pub const CLOUD_FORMAT: Format = Format::Rgba16Float;
/// Bytes of the clouds' uniform: nine `vec4`s and four per layer.
pub(crate) const CLOUD_UNIFORM_BYTES: u64 = (9 + 4 * MAX_CLOUD_LAYERS as u64) * 16;
/// Bytes of a view's temporal uniform (ENV-16): two `vec4`s.
pub(crate) const CLOUD_TEMPORAL_BYTES: u64 = 32;
/// The format of a view's cloud distance history: the distance (r) and the reach of the march
/// that made the texel (g).
pub(crate) const CLOUD_HISTORY_AUX_FORMAT: Format = Format::Rg32Float;

/// A view's temporal uniform: temporal on, last frame's history usable, the texel of each
/// block marched this frame, and how far the clouds moved since last frame (x, z).
pub(crate) fn cloud_temporal_bytes(
    on: bool,
    history: bool,
    update: [u32; 2],
    moved_m: [f32; 2],
) -> [u8; CLOUD_TEMPORAL_BYTES as usize] {
    let mut out = [0u8; CLOUD_TEMPORAL_BYTES as usize];
    let words = [
        u32::from(on),
        u32::from(on && history),
        update[0],
        update[1],
        moved_m[0].to_bits(),
        moved_m[1].to_bits(),
        0,
        0,
    ];
    for (k, w) in words.iter().enumerate() {
        out[k * 4..k * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

const TEXTURE_3D: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

/// The noise functions of [`crate::clouds`], for the bake.
const CLOUD_NOISE_WGSL: &str = r#"
fn cn_pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn cn_hash3(x: u32, y: u32, z: u32, salt: u32) -> u32 {
    return cn_pcg(x ^ cn_pcg(y ^ cn_pcg(z ^ cn_pcg(salt))));
}

fn cn_unit(h: u32) -> f32 {
    return f32(h >> 8u) / 16777216.0;
}

fn cn_wrap(i: i32, p: u32) -> u32 {
    let q = i32(p);
    return u32(((i % q) + q) % q);
}

fn cn_worley(q: vec3<f32>, period: u32, salt: u32) -> f32 {
    let c = floor(q);
    let f = q - c;
    let ci = vec3<i32>(c);
    var best = 9.0;
    for (var oz = -1; oz <= 1; oz = oz + 1) {
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                let h = cn_hash3(cn_wrap(ci.x + ox, period), cn_wrap(ci.y + oy, period), cn_wrap(ci.z + oz, period), salt);
                let h2 = cn_pcg(h);
                let h3 = cn_pcg(h2);
                let dx = f32(ox) + cn_unit(h) - f.x;
                let dy = f32(oy) + cn_unit(h2) - f.y;
                let dz = f32(oz) + cn_unit(h3) - f.z;
                best = min(best, dx * dx + dy * dy + dz * dz);
            }
        }
    }
    return 1.0 - clamp(sqrt(best), 0.0, 1.0);
}

fn cn_grad(hh: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hh & 15u;
    var u = y;
    if (h < 8u) {
        u = x;
    }
    var v = z;
    if (h < 4u) {
        v = y;
    } else if (h == 12u || h == 14u) {
        v = x;
    }
    var a = u;
    if ((h & 1u) != 0u) {
        a = -u;
    }
    var b = v;
    if ((h & 2u) != 0u) {
        b = -v;
    }
    return a + b;
}

fn cn_fade(t: f32) -> f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn cn_perlin(q: vec3<f32>, period: u32, salt: u32) -> f32 {
    let c = floor(q);
    let f = q - c;
    let ci = vec3<i32>(c);
    var g: array<f32, 8>;
    for (var k = 0; k < 8; k = k + 1) {
        let o = vec3<i32>(k & 1, (k >> 1u) & 1, (k >> 2u) & 1);
        let h = cn_hash3(cn_wrap(ci.x + o.x, period), cn_wrap(ci.y + o.y, period), cn_wrap(ci.z + o.z, period), salt);
        g[k] = cn_grad(h, f.x - f32(o.x), f.y - f32(o.y), f.z - f32(o.z));
    }
    let u = cn_fade(f.x);
    let v = cn_fade(f.y);
    let w = cn_fade(f.z);
    let x00 = mix(g[0], g[1], u);
    let x10 = mix(g[2], g[3], u);
    let x01 = mix(g[4], g[5], u);
    let x11 = mix(g[6], g[7], u);
    return mix(mix(x00, x10, v), mix(x01, x11, v), w);
}

fn cn_perlin_fbm(u: vec3<f32>, freq: u32, salt: u32) -> f32 {
    let p = cn_perlin(u * f32(freq), freq, salt)
        + 0.5 * cn_perlin(u * f32(freq * 2u), freq * 2u, salt)
        + 0.25 * cn_perlin(u * f32(freq * 4u), freq * 4u, salt);
    return clamp(p / 1.75 + 0.5, 0.0, 1.0);
}

fn cn_remap(v: f32, lo: f32, hi: f32) -> f32 {
    return clamp((v - lo) / max(hi - lo, 1e-6), 0.0, 1.0);
}

fn cn_shape(u: vec3<f32>) -> vec2<f32> {
    let w4 = cn_worley(u * 4.0, 4u, SALT_WORLEY);
    let w8 = cn_worley(u * 8.0, 8u, SALT_WORLEY);
    let w16 = cn_worley(u * 16.0, 16u, SALT_WORLEY);
    let w32 = cn_worley(u * 32.0, 32u, SALT_WORLEY);
    let low = w4 * 0.625 + w8 * 0.25 + w16 * 0.125;
    let high = w8 * 0.625 + w16 * 0.25 + w32 * 0.125;
    let p = cn_perlin_fbm(u, 4u, SALT_PERLIN);
    return vec2<f32>(cn_remap(p, low - 1.0, 1.0), high);
}

fn cn_detail(u: vec3<f32>) -> f32 {
    return cn_worley(u * 2.0, 2u, SALT_DETAIL) * 0.625
        + cn_worley(u * 4.0, 4u, SALT_DETAIL) * 0.25
        + cn_worley(u * 8.0, 8u, SALT_DETAIL) * 0.125;
}
"#;

const CLOUD_BAKE_WGSL: &str = r#"
@group(0) @binding(0) var noise_out: texture_storage_3d<rgba8unorm, write>;

@compute @workgroup_size(4, 4, 4)
fn cs_shape_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = SHAPE_NOISE_SIZE;
    if (id.x >= n || id.y >= n || id.z >= n) {
        return;
    }
    let s = cn_shape((vec3<f32>(id) + vec3<f32>(0.5)) / f32(n));
    textureStore(noise_out, id, vec4<f32>(s.x, s.y, 0.0, 1.0));
}

@compute @workgroup_size(4, 4, 4)
fn cs_detail_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = DETAIL_NOISE_SIZE;
    if (id.x >= n || id.y >= n || id.z >= n) {
        return;
    }
    let d = cn_detail((vec3<f32>(id) + vec3<f32>(0.5)) / f32(n));
    textureStore(noise_out, id, vec4<f32>(d, 0.0, 0.0, 1.0));
}
"#;

/// The uniform and the density, shared by the shadow and view passes. The including source
/// declares `clouds`, `cover_map`, `cover_noise`, `shape_tex`, `detail_tex` and `noise_samp`.
const CLOUD_COMMON_WGSL: &str = r#"
struct CloudLayerGpu {
    // Base altitude and depth in metres, extinction per metre, kind (0 cumulus, 1 stratus,
    // 2 cirrus).
    shape: vec4<f32>,
    // Weather cover scale, fixed cover (below 0: the weather's), the coverage and shape
    // noise's periods in metres.
    cover: vec4<f32>,
    // The scene origin less the drift in periods of the coverage noise (x, z) and of the
    // shape noise (x, z), each reduced to one period.
    off_a: vec4<f32>,
    // The same for the detail noise (x, z); the detail noise's period; 0.
    off_b: vec4<f32>,
};

struct CloudUniform {
    // Layers, view steps, light steps, resolution divisor.
    counts: vec4<u32>,
    // Direction to the light.
    light_dir: vec4<f32>,
    // The light's illuminance outside the atmosphere (rgb).
    light_lux: vec4<f32>,
    // Sky radiance from above (rgb); the planet's radius in metres.
    ambient_up: vec4<f32>,
    // Ground radiance from below (rgb); the view march's reach in metres.
    ambient_down: vec4<f32>,
    // Sea level's height relative to the scene origin.
    sea: vec4<f32>,
    // The cover map's least corner relative to the scene origin (x, z), texel metres, size.
    cover_map: vec4<f32>,
    // The shadow map's centre relative to the scene origin (x, z), extent, size.
    shadow: vec4<f32>,
    // The shadow map's light direction (y held up), its plane's altitude.
    shadow_dir: vec4<f32>,
    layers: array<CloudLayerGpu, MAX_CLOUD_LAYERS>,
};

const CLOUD_PI: f32 = 3.14159265;

// CloudCoverage::sample: bilinear between texel centres, held at the edge.
fn cloud_cover_at(xz: vec2<f32>) -> vec2<f32> {
    let n = i32(clouds.cover_map.w);
    let top = f32(n - 1);
    let f = clamp((xz - clouds.cover_map.xy) / clouds.cover_map.z - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(top));
    let f0 = floor(f);
    let t = f - f0;
    let i0 = vec2<i32>(f0);
    let i1 = min(i0 + vec2<i32>(1), vec2<i32>(n - 1));
    let a = textureLoad(cover_map, i0, 0).xy;
    let b = textureLoad(cover_map, vec2<i32>(i1.x, i0.y), 0).xy;
    let c = textureLoad(cover_map, vec2<i32>(i0.x, i1.y), 0).xy;
    let d = textureLoad(cover_map, i1, 0).xy;
    let upper = a + (b - a) * t.x;
    let lower = c + (d - c) * t.x;
    return upper + (lower - upper) * t.y;
}

fn cloud_wrap(i: i32, n: i32) -> i32 {
    return ((i % n) + n) % n;
}

// The coverage noise at u periods: bilinear between texel centres, repeating.
fn cloud_cover_noise(u: vec2<f32>) -> f32 {
    let n = i32(COVER_NOISE_SIZE);
    let f = u * f32(n) - vec2<f32>(0.5);
    let f0 = floor(f);
    let t = f - f0;
    let x0 = cloud_wrap(i32(f0.x), n);
    let z0 = cloud_wrap(i32(f0.y), n);
    let x1 = cloud_wrap(x0 + 1, n);
    let z1 = cloud_wrap(z0 + 1, n);
    let a = textureLoad(cover_noise, vec2<i32>(x0, z0), 0).x;
    let b = textureLoad(cover_noise, vec2<i32>(x1, z0), 0).x;
    let c = textureLoad(cover_noise, vec2<i32>(x0, z1), 0).x;
    let d = textureLoad(cover_noise, vec2<i32>(x1, z1), 0).x;
    let upper = a + (b - a) * t.x;
    let lower = c + (d - c) * t.x;
    return upper + (lower - upper) * t.y;
}

fn cloud_column(m: f32, cover: f32) -> f32 {
    if (cover <= 0.0) {
        return 0.0;
    }
    let s = clamp((m - (1.0 - cover)) / COVER_EDGE, 0.0, 1.0);
    return max(s, clamp((cover - 0.95) / 0.05, 0.0, 1.0));
}

fn cloud_profile(kind: f32, hf: f32, s: f32, base: f32) -> f32 {
    if (kind < 0.5) {
        let top = (0.25 + 0.75 * s) * (0.6 + 0.4 * base);
        return smoothstep(0.0, 0.1, hf) * (1.0 - smoothstep(top * 0.7, top, hf));
    }
    if (kind < 1.5) {
        return smoothstep(0.0, 0.15, hf) * (1.0 - smoothstep(0.5, 0.9, hf));
    }
    return 1.0 - abs(2.0 * hf - 1.0);
}

fn cloud_remap(v: f32, lo: f32, hi: f32) -> f32 {
    return clamp((v - lo) / max(hi - lo, 1e-6), 0.0, 1.0);
}

fn cloud_shape_base(shape: vec2<f32>) -> f32 {
    return cloud_remap(cloud_remap(shape.x, shape.y - 1.0, 1.0), BASE_LO, BASE_HI);
}

fn cloud_density_from(d0: f32, shape: vec2<f32>, detail_in: f32, rain: f32) -> f32 {
    let base = cloud_shape_base(shape);
    var d = d0 * (SHAPE_FLOOR + (1.0 - SHAPE_FLOOR) * base);
    let detail = cloud_remap(detail_in, DETAIL_LO, DETAIL_HI);
    d = d * (1.0 - DETAIL_EROSION * detail * max(1.0 - d, 0.0));
    return d * (1.0 + RAIN_THICKENS * clamp(rain / RAIN_FULL_MM_H, 0.0, 1.0));
}

// CloudTwin::density, at xz relative to the scene origin and an altitude above sea level.
fn cloud_density(li: u32, xz: vec2<f32>, alt: f32) -> f32 {
    let l = clouds.layers[li];
    let hf = (alt - l.shape.x) / l.shape.y;
    if (hf < 0.0 || hf > 1.0) {
        return 0.0;
    }
    let w = cloud_cover_at(xz);
    var cover = clamp(w.x * l.cover.x, 0.0, 1.0);
    if (l.cover.y >= 0.0) {
        cover = clamp(l.cover.y, 0.0, 1.0);
    }
    let s = cloud_column(cloud_cover_noise(xz / l.cover.z + l.off_a.xy), cover);
    if (s <= 0.0) {
        return 0.0;
    }
    let sp = l.cover.w;
    let shape = textureSampleLevel(shape_tex, noise_samp, vec3<f32>(xz.x / sp + l.off_a.z, alt / sp, xz.y / sp + l.off_a.w), 0.0).xy;
    let d0 = s * cloud_profile(l.shape.w, hf, s, cloud_shape_base(shape));
    if (d0 <= 0.0) {
        return 0.0;
    }
    let dp = l.off_b.z;
    let detail = textureSampleLevel(detail_tex, noise_samp, vec3<f32>(xz.x / dp + l.off_b.x, alt / dp, xz.y / dp + l.off_b.y), 0.0).x;
    return cloud_density_from(d0, shape, detail, w.y);
}

fn cloud_hg(c: f32, g: f32) -> f32 {
    let d = max(1.0 + g * g - 2.0 * g * c, 1e-6);
    return (1.0 - g * g) / (4.0 * CLOUD_PI * d * sqrt(d));
}

fn cloud_light_energy(od: f32, c: f32) -> f32 {
    var e = 0.0;
    var k = 1.0;
    for (var i = 0; i < 3; i = i + 1) {
        let phase = (1.0 - PHASE_BACK_WEIGHT) * cloud_hg(c, PHASE_FORWARD * k)
            + PHASE_BACK_WEIGHT * cloud_hg(c, PHASE_BACK * k);
        e = e + k * exp(-od * k) * phase;
        k = k * 0.5;
    }
    return e;
}

fn cloud_layer_steps(kind: f32, steps: u32) -> u32 {
    if (kind > 1.5) {
        return max(steps / 8u, 4u);
    }
    return max(steps, 1u);
}

fn cloud_shadow_steps(kind: f32) -> u32 {
    if (kind > 1.5) {
        return CLOUD_SHADOW_STEPS / 4u;
    }
    return CLOUD_SHADOW_STEPS;
}
"#;

const CLOUD_SHADOW_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> clouds: CloudUniform;
@group(0) @binding(1) var cover_map: texture_2d<f32>;
@group(0) @binding(2) var cover_noise: texture_2d<f32>;
@group(0) @binding(3) var shape_tex: texture_3d<f32>;
@group(0) @binding(4) var detail_tex: texture_3d<f32>;
@group(0) @binding(5) var noise_samp: sampler;
@group(0) @binding(6) var shadow_out: texture_storage_2d<r32float, write>;
// The texel stride, then the first texel (x, y): every texel, or one of each block (ENV-23).
@group(0) @binding(7) var<uniform> shadow_pick: vec4<u32>;

// CloudTwin::shadow at the texel's centre.
@compute @workgroup_size(8, 8, 1)
fn cs_cloud_shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    let pick = shadow_pick;
    let n = u32(clouds.shadow.w);
    let at = id.xy * pick.x + pick.yz;
    if (at.x >= n || at.y >= n) {
        return;
    }
    let texel = clouds.shadow.z / f32(n);
    let q = clouds.shadow.xy - vec2<f32>(0.5 * clouds.shadow.z) + (vec2<f32>(at) + vec2<f32>(0.5)) * texel;
    let l = clouds.shadow_dir.xyz;
    let plane = clouds.shadow_dir.w;
    var od = 0.0;
    for (var li = 0u; li < clouds.counts.x; li = li + 1u) {
        let layer = clouds.layers[li];
        let t0 = max((layer.shape.x - plane) / l.y, 0.0);
        let t1 = max((layer.shape.x + layer.shape.y - plane) / l.y, 0.0);
        if (t1 <= t0) {
            continue;
        }
        let steps = cloud_shadow_steps(layer.shape.w);
        let ds = (t1 - t0) / f32(steps);
        for (var i = 0u; i < steps; i = i + 1u) {
            let t = t0 + (f32(i) + 0.5) * ds;
            let d = cloud_density(li, q + l.xz * t, plane + l.y * t);
            od = od + layer.shape.z * d * ds;
        }
    }
    textureStore(shadow_out, vec2<i32>(at), vec4<f32>(exp(-od), 0.0, 0.0, 0.0));
}
"#;

const CLOUD_VIEW_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> clouds: CloudUniform;
@group(1) @binding(1) var<uniform> atmo: Atmosphere;
@group(1) @binding(2) var cover_map: texture_2d<f32>;
@group(1) @binding(3) var cover_noise: texture_2d<f32>;
@group(1) @binding(4) var shape_tex: texture_3d<f32>;
@group(1) @binding(5) var detail_tex: texture_3d<f32>;
@group(1) @binding(6) var noise_samp: sampler;
@group(1) @binding(7) var t_lut: texture_2d<f32>;
@group(1) @binding(8) var lut_samp: sampler;
@group(1) @binding(9) var depth_tex: texture_depth_2d;
@group(1) @binding(10) var cloud_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(11) var dist_out: texture_storage_2d<r32float, write>;

// ENV-16: the view's temporal state and its history pair.
struct CloudTemporal {
    // Temporal on, last frame's history usable, the texel of each block marched this frame.
    flags: vec4<u32>,
    // How far the clouds moved since last frame (x, z in metres).
    moved: vec4<f32>,
};
@group(1) @binding(12) var<uniform> temporal: CloudTemporal;
@group(1) @binding(13) var history_color: texture_2d<f32>;
@group(1) @binding(14) var history_aux: texture_2d<f32>;
@group(1) @binding(15) var history_color_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(16) var history_aux_out: texture_storage_2d<rg32float, write>;

// cloud_history_at: last frame's image at continuous texel g, bilinear, held at the edge.
fn cloud_history_at(g: vec2<f32>, n: vec2<i32>) -> vec4<f32> {
    let g0 = floor(g);
    let t = g - g0;
    let i0 = vec2<i32>(g0);
    let hi = n - vec2<i32>(1);
    let a = textureLoad(history_color, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(history_color, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(history_color, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(history_color, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    let upper = a + (b - a) * t.x;
    let lower = c + (d - c) * t.x;
    return upper + (lower - upper) * t.y;
}

// The world direction through a render pixel (fractional): from the eye to the pixel's point
// 10,000 near distances out (reverse-Z depth 1e-4), not between two points by the near plane,
// whose difference loses the direction to rounding a kilometre from the scene origin (ENV-16).
fn cloud_ray(px: vec2<f32>) -> vec3<f32> {
    let uv = px * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 1e-4, 1.0);
    return normalize(b.xyz / b.w - u_view.camera_pos.xyz);
}

// The distance from the eye to the surface at a render pixel; 0 for the sky.
fn cloud_surface_m(p: vec2<i32>) -> f32 {
    let depth = textureLoad(depth_tex, p, 0);
    if (depth <= 0.0) {
        return 0.0;
    }
    let uv = (vec2<f32>(p) + vec2<f32>(0.5)) * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let w = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    return length(w.xyz / w.w - u_view.camera_pos.xyz);
}

@compute @workgroup_size(8, 8, 1)
fn cs_clouds(@builtin(global_invocation_id) id: vec3<u32>) {
    // The temporal state and last frame's camera are read before any invocation leaves or
    // branches (a uniform load in a branch no lane takes faults on lavapipe; GEOM-27).
    let tflags = temporal.flags;
    let moved = temporal.moved.xy;
    let prev_view_proj = u_view.prev_view_proj;
    let viewport = u_view.viewport.xy;
    let prev_viewport = u_view.prev_viewport.xy;
    let div = clouds.counts.w;
    // The targets cover the view's allocation; this frame draws the texels over its render
    // rectangle, and last frame's history holds those over its own (POST-18).
    let dims = textureDimensions(cloud_out);
    let size = min(dims, (vec2<u32>(viewport) + vec2<u32>(div - 1u)) / div);
    let prev_size = min(dims, (vec2<u32>(prev_viewport) + vec2<u32>(div - 1u)) / div);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let vp = vec2<i32>(u_view.viewport.xy);
    // The farthest surface under the texel's block; the sky reaches the march's end.
    let reach = clouds.ambient_down.w;
    var far_m = 0.0;
    for (var by = 0u; by < div; by = by + 1u) {
        for (var bx = 0u; bx < div; bx = bx + 1u) {
            let p = min(vec2<i32>(id.xy * div + vec2<u32>(bx, by)), vp - vec2<i32>(1));
            let s = cloud_surface_m(p);
            if (s <= 0.0) {
                far_m = reach;
            } else {
                far_m = max(far_m, s);
            }
        }
    }
    let max_m = min(far_m, reach);
    let dir = cloud_ray((vec2<f32>(id.xy) + vec2<f32>(0.5)) * f32(div));
    let eye = u_view.camera_pos.xyz;
    let h0 = eye.y - clouds.sea.x;
    let jitter = cloud_jitter(id.xy);
    // ENV-16: off the frame's texel of its block, keep last frame's clouds reprojected through
    // last frame's camera and the wind, where they were marched to the same reach.
    var march = true;
    var kept = vec4<f32>(0.0);
    var kept_aux = vec2<f32>(0.0);
    if (tflags.y != 0u && any((id.xy % vec2<u32>(CLOUD_UPDATE_BLOCK)) != tflags.zw)) {
        let n = vec2<i32>(prev_size);
        let d0 = textureLoad(history_aux, vec2<i32>(id.xy), 0).x;
        let p = eye + dir * d0 - vec3<f32>(moved.x, 0.0, moved.y);
        let clip = prev_view_proj * vec4<f32>(p, 1.0);
        if (clip.w > 0.0) {
            let ndc = clip.xy / clip.w;
            let g = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * prev_viewport / f32(div) - vec2<f32>(0.5);
            if (all(g >= vec2<f32>(-0.5)) && all(g <= vec2<f32>(n) - vec2<f32>(0.5))) {
                let near = floor(g + vec2<f32>(0.5));
                var gs = g;
                if (all(abs(g - near) < vec2<f32>(CLOUD_SNAP_TEXELS))) {
                    gs = near;
                }
                let ni = clamp(vec2<i32>(floor(gs + vec2<f32>(0.5))), vec2<i32>(0), n - vec2<i32>(1));
                let aux = textureLoad(history_aux, ni, 0).xy;
                if (max(max_m, aux.y) <= CLOUD_REACH_RATIO * min(max_m, aux.y)) {
                    kept = cloud_history_at(gs, n);
                    kept_aux = aux;
                    march = false;
                }
            }
        }
    }
    let m = cloud_march(eye.xz, h0, dir, max_m, jitter, march);
    var dist = m.dist;
    var color = m.color;
    var reach_m = max_m;
    if (!march) {
        color = kept;
        dist = kept_aux.x;
        reach_m = kept_aux.y;
    }
    textureStore(cloud_out, vec2<i32>(id.xy), color);
    textureStore(dist_out, vec2<i32>(id.xy), vec4<f32>(dist, 0.0, 0.0, 0.0));
    if (tflags.x != 0u) {
        textureStore(history_color_out, vec2<i32>(id.xy), color);
        textureStore(history_aux_out, vec2<i32>(id.xy), vec4<f32>(dist, reach_m, 0.0, 0.0));
    }
}
"#;

/// The march's functions, shared by the view pass and the cloudy sky table (ENV-22). The
/// including source declares `clouds`, the noise and `t_lut` and `lut_samp` for the
/// atmosphere's transmittance.
const CLOUD_MARCH_WGSL: &str = r#"
// layer_span: the first stretch of t >= 0 within base..top of h0 + t mu + t^2 k.
fn cloud_under(h0: f32, mu: f32, k: f32, h: f32) -> vec3<f32> {
    // (start, end, found)
    let c = h0 - h;
    if (k <= 1e-12) {
        if (abs(mu) < 1e-9) {
            return vec3<f32>(-1e30, 1e30, select(0.0, 1.0, c <= 0.0));
        }
        let t = -c / mu;
        if (mu > 0.0) {
            return vec3<f32>(-1e30, t, 1.0);
        }
        return vec3<f32>(t, 1e30, 1.0);
    }
    let disc = mu * mu - 4.0 * k * c;
    if (disc < 0.0) {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let sign = select(-1.0, 1.0, mu >= 0.0);
    let q = -0.5 * (mu + sign * sqrt(disc));
    var a = -mu / (2.0 * k);
    var b = a;
    if (abs(q) >= 1e-30) {
        a = q / k;
        b = c / q;
    }
    return vec3<f32>(min(a, b), max(a, b), 1.0);
}

fn cloud_span(h0: f32, mu: f32, k: f32, base: f32, top: f32) -> vec2<f32> {
    let a = cloud_under(h0, mu, k, top);
    if (a.z < 0.5) {
        return vec2<f32>(0.0, 0.0);
    }
    var a1 = a.y;
    if (h0 >= 0.0 && mu < 0.0) {
        let g = cloud_under(h0, mu, k, 0.0);
        if (g.z > 0.5 && g.x >= 0.0) {
            a1 = min(a1, g.x);
        }
    }
    let start = max(a.x, 0.0);
    if (a1 <= start) {
        return vec2<f32>(0.0, 0.0);
    }
    let b = cloud_under(h0, mu, k, base);
    if (b.z < 0.5 || b.y <= start || b.x >= a1) {
        return vec2<f32>(start, a1);
    }
    if (b.x > start) {
        return vec2<f32>(start, b.x);
    }
    return vec2<f32>(max(b.y, start), a1);
}

fn cloud_light_depth(li: u32, xz: vec2<f32>, alt: f32, l: vec3<f32>, steps: u32) -> f32 {
    let layer = clouds.layers[li];
    let n = max(steps, 1u);
    var od = 0.0;
    for (var i = 0u; i < n; i = i + 1u) {
        let a = f32(i) / f32(n);
        let b = f32(i + 1u) / f32(n);
        let e0 = CLOUD_LIGHT_MARCH_M * a * a;
        let e1 = CLOUD_LIGHT_MARCH_M * b * b;
        let mid = 0.5 * (e0 + e1);
        let d = cloud_density(li, xz + l.xz * mid, alt + l.y * mid);
        od = od + layer.shape.z * d * (e1 - e0);
    }
    return od;
}

fn cloud_jitter(p: vec2<u32>) -> f32 {
    let v = 0.06711056 * f32(p.x) + 0.00583715 * f32(p.y);
    let w = 52.982918 * (v - floor(v));
    return w - floor(w);
}


// One march's result: scattered light (rgb) and transmittance (a), and the light-weighted
// distance (the march's end when nothing was hit).
struct CloudMarch {
    color: vec4<f32>,
    dist: f32,
};

// CloudTwin::march from a point at h0 above sea level (x, z relative to the scene origin)
// along dir to max_m, each step at jitter within it. With march false the layers get no
// spans, so nothing is marched and nothing branches (GEOM-27).
fn cloud_march(eye_xz: vec2<f32>, h0: f32, dir: vec3<f32>, max_m: f32, jitter: f32, march: bool) -> CloudMarch {
    let mu = dir.y;
    let k = max(1.0 - mu * mu, 0.0) / (2.0 * clouds.ambient_up.w);
    let l = clouds.light_dir.xyz;
    let cos_theta = dot(dir, l);
    let r_bottom_km = clouds.ambient_up.w * 0.001;
    // The layers front to back.
    var spans: array<vec3<f32>, MAX_CLOUD_LAYERS>;
    var count = 0u;
    for (var li = 0u; li < clouds.counts.x; li = li + 1u) {
        let layer = clouds.layers[li];
        let s = cloud_span(h0, mu, k, layer.shape.x, layer.shape.x + layer.shape.y);
        let t1 = min(s.y, max_m);
        if (march && t1 > s.x) {
            spans[count] = vec3<f32>(s.x, t1, f32(li));
            count = count + 1u;
        }
    }
    if (count == 2u && spans[1].x < spans[0].x) {
        let first = spans[0];
        spans[0] = spans[1];
        spans[1] = first;
    }
    var scattered = vec3<f32>(0.0);
    var transmittance = 1.0;
    var dist_sum = 0.0;
    var dist_weight = 0.0;
    var done = false;
    for (var si = 0u; si < count && !done; si = si + 1u) {
        let span = spans[si];
        let li = u32(span.z);
        let layer = clouds.layers[li];
        let n = cloud_layer_steps(layer.shape.w, clouds.counts.y);
        let ds = (span.y - span.x) / f32(n);
        for (var i = 0u; i < n; i = i + 1u) {
            let t = span.x + (f32(i) + jitter) * ds;
            let alt = h0 + t * mu + t * t * k;
            let xz = eye_xz + dir.xz * t;
            let d = cloud_density(li, xz, alt);
            if (d <= 0.0) {
                continue;
            }
            let sigma = layer.shape.z * d;
            let od = cloud_light_depth(li, xz, alt, l, clouds.counts.z);
            let air = atmo_transmittance(r_bottom_km + alt * 0.001, l.y);
            let e = cloud_light_energy(od, cos_theta);
            let hf = clamp((alt - layer.shape.x) / layer.shape.y, 0.0, 1.0);
            let step_t = exp(-sigma * ds);
            let share = transmittance * CLOUD_ALBEDO * (1.0 - step_t);
            let ambient = clouds.ambient_down.rgb + (clouds.ambient_up.rgb - clouds.ambient_down.rgb) * hf;
            scattered = scattered + share * (clouds.light_lux.rgb * air * e + ambient);
            let w = transmittance * (1.0 - step_t);
            dist_sum = dist_sum + w * t;
            dist_weight = dist_weight + w;
            transmittance = transmittance * step_t;
            if (transmittance < CLOUD_MIN_TRANSMITTANCE) {
                done = true;
                break;
            }
        }
    }
    let top = max(scattered.x, max(scattered.y, scattered.z));
    if (top > CLOUD_MAX_NITS) {
        scattered = scattered * (CLOUD_MAX_NITS / top);
    }
    var dist = max_m;
    if (dist_weight > 0.0) {
        dist = dist_sum / dist_weight;
    }
    return CloudMarch(vec4<f32>(scattered, transmittance), dist);
}
"#;

const CLOUD_APPLY_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> clouds: CloudUniform;
@group(1) @binding(1) var<uniform> atmo: Atmosphere;
@group(1) @binding(2) var<uniform> env_view: EnvView;
@group(1) @binding(3) var depth_tex: texture_depth_2d;
@group(1) @binding(4) var cloud_tex: texture_2d<f32>;
@group(1) @binding(5) var dist_tex: texture_2d<f32>;
@group(1) @binding(6) var t_lut: texture_2d<f32>;
@group(1) @binding(7) var sky_lut: texture_2d<f32>;
@group(1) @binding(8) var lut_samp: sampler;

@fragment
fn fs_clouds_apply(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let depth = textureLoad(depth_tex, p, 0);
    let uv = pos.xy * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = u_view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    var surface = 1e30;
    if (depth > 0.0) {
        let w = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
        surface = length(w.xyz / w.w - u_view.camera_pos.xyz);
    }
    // Depth-aware bilinear upsampling: a texel whose clouds lie beyond the surface does not
    // cover it.
    // The texels over the render rectangle: the targets cover the allocation (POST-18).
    let div = clouds.counts.w;
    let drawn = (vec2<u32>(u_view.viewport.xy) + vec2<u32>(div - 1u)) / div;
    let size = vec2<i32>(min(textureDimensions(cloud_tex), drawn));
    let g = pos.xy / f32(div) - vec2<f32>(0.5);
    let g0 = floor(g);
    let t = g - g0;
    var acc = vec4<f32>(0.0);
    var dist = 0.0;
    var weight = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<i32>(k & 1, (k >> 1u) & 1);
        let q = clamp(vec2<i32>(g0) + o, vec2<i32>(0), size - vec2<i32>(1));
        let wx = select(1.0 - t.x, t.x, o.x == 1);
        let wy = select(1.0 - t.y, t.y, o.y == 1);
        let c = textureLoad(cloud_tex, q, 0);
        let d = textureLoad(dist_tex, q, 0).x;
        if (c.a >= 0.9999 || d > surface * 1.02) {
            // Clear, or behind the surface: counts as no cloud.
            let wgt = wx * wy;
            acc = acc + vec4<f32>(0.0, 0.0, 0.0, 1.0) * wgt;
            weight = weight + wgt;
            continue;
        }
        let wgt = wx * wy;
        acc = acc + c * wgt;
        dist = dist + d * wgt * (1.0 - c.a);
        weight = weight + wgt;
    }
    if (weight <= 0.0) {
        discard;
    }
    let c = acc / weight;
    if (c.a >= 0.9999) {
        discard;
    }
    let dist_m = dist / max(weight * (1.0 - c.a), 1e-6);
    let air = cloud_air(dir, dist_m);
    // Premultiplied: what is behind keeps the clouds' transmittance.
    return vec4<f32>(air[0] * c.rgb + (1.0 - c.a) * air[1], 1.0 - c.a);
}
"#;

/// The cloudy sky table's mapping and read (ENV-22), as [`crate::clouds::cloud_sky_direction`],
/// [`crate::clouds::cloud_sky_coord`] and [`crate::clouds::cloud_sky_at`] do it. The read needs
/// a `cloud_sky` texture declared by the including source; `read` false leaves it out.
pub(crate) fn cloud_sky_map_wgsl(read: bool) -> String {
    let [w, h] = crate::clouds::CLOUD_SKY_SIZE;
    let read = if read { CLOUD_SKY_READ_WGSL } else { "" };
    format!(
        "const CLOUD_SKY_W: u32 = {w}u;\nconst CLOUD_SKY_H: u32 = {h}u;\n{CLOUD_SKY_MAP_WGSL}{read}"
    )
}

const CLOUD_SKY_MAP_WGSL: &str = r#"
const CLOUD_SKY_TAU: f32 = 6.28318530718;
const CLOUD_SKY_HALF_PI: f32 = 1.57079632679;

fn cloud_sky_dir(texel: vec2<u32>) -> vec3<f32> {
    let u = (f32(texel.x) + 0.5) / f32(CLOUD_SKY_W);
    let v = (f32(texel.y) + 0.5) / f32(CLOUD_SKY_H);
    let phi = u * CLOUD_SKY_TAU;
    let a = 0.5 - v;
    let e = sign(a) * 4.0 * a * a * CLOUD_SKY_HALF_PI;
    return vec3<f32>(cos(e) * cos(phi), sin(e), cos(e) * sin(phi));
}

fn cloud_sky_coord(dir: vec3<f32>) -> vec2<f32> {
    let d = normalize(dir);
    var u = atan2(d.z, d.x) / CLOUD_SKY_TAU;
    if (u < 0.0) {
        u = u + 1.0;
    }
    let s = asin(clamp(d.y, -1.0, 1.0)) / CLOUD_SKY_HALF_PI;
    let v = 0.5 - 0.5 * sign(s) * sqrt(abs(s));
    return vec2<f32>(u * f32(CLOUD_SKY_W) - 0.5, v * f32(CLOUD_SKY_H) - 0.5);
}
"#;

const CLOUD_SKY_READ_WGSL: &str = r#"
// The table at dir: bilinear by four loads, wrapping in azimuth, held at the poles.
fn cloud_sky_read(dir: vec3<f32>) -> vec4<f32> {
    let g = cloud_sky_coord(dir);
    let gy = clamp(g.y, 0.0, f32(CLOUD_SKY_H - 1u));
    let g0 = floor(vec2<f32>(g.x, gy));
    let t = vec2<f32>(g.x, gy) - g0;
    let w = i32(CLOUD_SKY_W);
    let xa = ((i32(g0.x) % w) + w) % w;
    let xb = (xa + 1) % w;
    let ya = i32(g0.y);
    let yb = min(ya + 1, i32(CLOUD_SKY_H) - 1);
    let a = textureLoad(cloud_sky, vec2<i32>(xa, ya), 0);
    let b = textureLoad(cloud_sky, vec2<i32>(xb, ya), 0);
    let c = textureLoad(cloud_sky, vec2<i32>(xa, yb), 0);
    let d = textureLoad(cloud_sky, vec2<i32>(xb, yb), 0);
    let upper = a + (b - a) * t.x;
    let lower = c + (d - c) * t.x;
    return upper + (lower - upper) * t.y;
}
"#;

/// `env.cloud_sky` (ENV-22): texels of the cloudy sky table marched from the main view's eye.
const CLOUD_SKY_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> clouds: CloudUniform;
@group(1) @binding(1) var<uniform> atmo: Atmosphere;
@group(1) @binding(2) var<uniform> env_view: EnvView;
@group(1) @binding(3) var cover_map: texture_2d<f32>;
@group(1) @binding(4) var cover_noise: texture_2d<f32>;
@group(1) @binding(5) var shape_tex: texture_3d<f32>;
@group(1) @binding(6) var detail_tex: texture_3d<f32>;
@group(1) @binding(7) var noise_samp: sampler;
@group(1) @binding(8) var t_lut: texture_2d<f32>;
@group(1) @binding(9) var ms_lut: texture_2d<f32>;
@group(1) @binding(10) var sky_lut: texture_2d<f32>;
@group(1) @binding(11) var lut_samp: sampler;
@group(1) @binding(12) var shadow_map: texture_2d<f32>;
// The texel stride, then the first texel (x, y) of the frame's set.
@group(1) @binding(13) var<uniform> sky_pick: vec4<u32>;
@group(1) @binding(14) var cloud_sky_out: texture_storage_2d<rgba16float, write>;
// ENV-23: the clouds' part alone, the layer the flat mode lays over the sky.
@group(1) @binding(15) var cloud_layer_out: texture_storage_2d<rgba16float, write>;

// SunOcclusion::at for a point on the ground (sea level): the shadow map where the light's
// ray from it crosses the map's plane, bilinear, held at the edge.
fn cloud_ground_shadow(p: vec2<f32>, shadow: vec4<f32>, shadow_dir: vec4<f32>) -> f32 {
    let n = i32(shadow.w);
    let l = shadow_dir.xyz;
    let t = shadow_dir.w / max(l.y, 1e-3);
    let q = p - shadow.xy + l.xz * t;
    let scale = f32(n) / max(shadow.z, 1e-3);
    let top = f32(n - 1);
    let f = clamp(q * scale + vec2<f32>(0.5 * f32(n) - 0.5), vec2<f32>(0.0), vec2<f32>(top));
    let f0 = floor(f);
    let tt = f - f0;
    let i0 = vec2<i32>(f0);
    let i1 = min(i0 + vec2<i32>(1), vec2<i32>(n - 1));
    let a = textureLoad(shadow_map, i0, 0).x;
    let b = textureLoad(shadow_map, vec2<i32>(i1.x, i0.y), 0).x;
    let c = textureLoad(shadow_map, vec2<i32>(i0.x, i1.y), 0).x;
    let d = textureLoad(shadow_map, i1, 0).x;
    let upper = a + (b - a) * tt.x;
    let lower = c + (d - c) * tt.x;
    return upper + (lower - upper) * tt.y;
}

// atmo_ground_light with the direct light times the clouds' shadow, without a branch.
fn cloud_ground_light(up: vec3<f32>, to_light: vec3<f32>, lux: vec3<f32>, shade: f32, bottom: f32, albedo: vec3<f32>) -> vec3<f32> {
    let mu = dot(up, to_light);
    let m = max(mu, 0.0);
    let direct = atmo_transmittance(bottom, m) * (m / ATMO_PI * shade);
    return lux * albedo * (select(vec3<f32>(0.0), direct, mu > 0.0) + atmo_multi_ground(mu));
}

@compute @workgroup_size(8, 8, 1)
fn cs_cloud_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    // Every uniform the texel needs is read here, before anything branches (GEOM-27).
    let pick = sky_pick;
    let eye = u_view.camera_pos.xyz;
    let sea = clouds.sea.x;
    let reach = clouds.ambient_down.w;
    let shadow = clouds.shadow;
    let shadow_dir = clouds.shadow_dir;
    let r = env_view.eye.y;
    let h = env_view.eye.z;
    let bottom = atmo.planet.x;
    let albedo = atmo.albedo.rgb;
    let sun_dir = atmo.sun_dir.xyz;
    let sun_lux = atmo.sun_lux.rgb;
    let moon_dir = atmo.moon_dir.xyz;
    let moon_lux = atmo.moon_lux.rgb;
    let texel = id.xy * pick.x + pick.yz;
    let d = cloud_sky_dir(texel);
    let m = cloud_march(eye.xz, eye.y - sea, d, reach, cloud_jitter(texel), true);
    let air = cloud_air(d, m.dist);
    // The clear sky without discs, its ground's direct light under the clouds' shadow.
    let sky = atmo_sky(d);
    let hits = atmo_eye_hits_ground(r, h, d.y);
    let along = atmo_eye_dist_ground(r, h, d.y);
    let up = normalize(vec3<f32>(0.0, r, 0.0) + d * along);
    let ground = eye.xz + d.xz * (along * 1000.0);
    let shade = cloud_ground_shadow(ground, shadow, shadow_dir);
    let lit = cloud_ground_light(up, sun_dir, sun_lux, shade, bottom, albedo)
        + cloud_ground_light(up, moon_dir, moon_lux, shade, bottom, albedo);
    let clear = select(sky.rgb, atmo_limit(sky.rgb + lit * sky.a), hits);
    let t = m.color.a;
    let out = atmo_limit(clear * t + air[0] * m.color.rgb + (1.0 - t) * air[1]);
    textureStore(cloud_sky_out, vec2<i32>(texel), vec4<f32>(out, t));
    let layer = air[0] * m.color.rgb + (1.0 - t) * air[1];
    textureStore(cloud_layer_out, vec2<i32>(texel), vec4<f32>(atmo_limit(layer), t));
}
"#;

/// `env.cloud_density` (ENV-25): density slices through the layers, `cloud_density_point`'s.
const CLOUD_DENSITY_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> clouds: CloudUniform;
@group(1) @binding(1) var cover_map: texture_2d<f32>;
@group(1) @binding(2) var cover_noise: texture_2d<f32>;
@group(1) @binding(3) var shape_tex: texture_3d<f32>;
@group(1) @binding(4) var detail_tex: texture_3d<f32>;
@group(1) @binding(5) var noise_samp: sampler;

@fragment
fn fs_cloud_density(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let n = max(min(clouds.counts.x, MAX_CLOUD_LAYERS), 1u);
    let size = u_view.viewport.xy;
    let eye = u_view.camera_pos.xyz;
    let column = size.x / f32(n);
    let li = min(u32(max(floor(pos.x / column), 0.0)), n - 1u);
    let u = (pos.x - f32(li) * column) / column;
    let split = size.y * 2.0 / 3.0;
    let layer = clouds.layers[li];
    let x = eye.x + (u - 0.5) * CLOUD_DENSITY_SPAN_M;
    var z = eye.z;
    var alt = layer.shape.x + 0.5 * layer.shape.y;
    if (pos.y < split) {
        z = eye.z + (pos.y / split - 0.5) * CLOUD_DENSITY_SPAN_M;
    } else {
        alt = layer.shape.x + layer.shape.y - (pos.y - split) / (size.y - split) * layer.shape.y;
    }
    let g = min(cloud_density(li, vec2<f32>(x, z), alt), 1.0);
    return vec4<f32>(g, g, g, 1.0);
}
"#;

/// `env.clouds_flat` (ENV-23): the cached cloud layer over the view's sky pixels.
const CLOUD_FLAT_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var cloud_sky: texture_2d<f32>;

@fragment
fn fs_clouds_flat(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // The ray as env.clouds takes it (ENV-16): to the pixel's point far out.
    let uv = pos.xy * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 1e-4, 1.0);
    let dir = normalize(b.xyz / b.w - u_view.camera_pos.xyz);
    let depth = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    if (depth > 0.0) {
        discard;
    }
    let c = cloud_sky_read(dir);
    if (c.a >= 0.9999) {
        discard;
    }
    // Premultiplied: the sky behind keeps the clouds' transmittance.
    return vec4<f32>(c.rgb, 1.0 - c.a);
}
"#;

/// The air between the eye and a point `dist_m` along `dir` (ENV-06's composite; ENV-22's
/// table): its transmittance from the table, its light the sky's along the ray in the share
/// that distance holds of the whole path. `air_in_front` is the twin. The including source
/// declares `atmo`, `env_view`, `t_lut`, `sky_lut` and `lut_samp`.
const CLOUD_AIR_WGSL: &str = r#"
fn cloud_air(dir: vec3<f32>, dist_m: f32) -> array<vec3<f32>, 2> {
    let r0 = env_view.eye.y;
    let mu0 = clamp(dir.y, -1.0, 1.0);
    let dkm = dist_m * 0.001;
    let r1 = sqrt(max(r0 * r0 + dkm * dkm + 2.0 * r0 * dkm * mu0, 1e-6));
    let mu1 = clamp((r0 * mu0 + dkm) / r1, -1.0, 1.0);
    var t_air: vec3<f32>;
    if (atmo_hits_ground(r0, mu0)) {
        t_air = atmo_transmittance(r1, -mu1) / max(atmo_transmittance(r0, -mu0), vec3<f32>(1e-6));
    } else {
        t_air = atmo_transmittance(r0, mu0) / max(atmo_transmittance(r1, mu1), vec3<f32>(1e-6));
    }
    t_air = clamp(t_air, vec3<f32>(0.0), vec3<f32>(1.0));
    let sky_uv = atmo_sky_view_uv(env_view.eye.y, env_view.eye.z, env_view.lut_x.xyz, env_view.lut_z.xyz, dir);
    let sky = textureSampleLevel(sky_lut, lut_samp, sky_uv, 0.0).rgb;
    let t_top = atmo_transmittance(r0, mu0);
    let s_air = min(sky * (vec3<f32>(1.0) - t_air) / max(vec3<f32>(1.0) - t_top, vec3<f32>(1e-4)), sky);
    return array<vec3<f32>, 2>(t_air, s_air);
}
"#;

/// The WGSL constants the cloud shaders share with [`crate::clouds`].
fn cloud_constants() -> String {
    use crate::clouds as c;
    format!(
        "const MAX_CLOUD_LAYERS: u32 = {}u;\nconst SHAPE_NOISE_SIZE: u32 = {}u;\n\
         const DETAIL_NOISE_SIZE: u32 = {}u;\nconst COVER_NOISE_SIZE: u32 = {}u;\n\
         const CLOUD_SHADOW_STEPS: u32 = {}u;\nconst CLOUD_ALBEDO: f32 = {:?};\n\
         const CLOUD_LIGHT_MARCH_M: f32 = {:?};\nconst CLOUD_MIN_TRANSMITTANCE: f32 = {:?};\n\
         const CLOUD_MAX_NITS: f32 = {:?};\nconst CLOUD_UPDATE_BLOCK: u32 = {}u;\n\
         const CLOUD_REACH_RATIO: f32 = {:?};\nconst CLOUD_SNAP_TEXELS: f32 = {:?};\n{}",
        MAX_CLOUD_LAYERS,
        SHAPE_NOISE_SIZE,
        DETAIL_NOISE_SIZE,
        COVER_NOISE_SIZE,
        CLOUD_SHADOW_STEPS,
        CLOUD_ALBEDO,
        CLOUD_LIGHT_MARCH_M,
        CLOUD_MIN_TRANSMITTANCE,
        SUN_DISC_MAX_NITS,
        c::CLOUD_UPDATE_BLOCK,
        c::CLOUD_REACH_RATIO,
        c::CLOUD_SNAP_TEXELS,
        c::wgsl_constants(),
    )
}

/// What the cloud passes take for one frame.
#[derive(Clone, Debug)]
pub(crate) struct CloudFrame {
    pub layers: Vec<CloudLayer>,
    pub steps: u32,
    pub light_steps: u32,
    pub res_div: u32,
    pub lighting: CloudLighting,
    pub origin: WorldPos,
    pub sea_level_m: f64,
    pub planet_radius_m: f32,
    pub drift: [f64; 2],
    pub shadow: CloudShadowFrame,
}

/// The clouds' uniform bytes for `frame` over `coverage`.
pub(crate) fn cloud_uniform(frame: &CloudFrame, coverage: &CloudCoverage) -> Vec<u8> {
    let o = frame.origin.0;
    let mut f: Vec<f32> = Vec::with_capacity(CLOUD_UNIFORM_BYTES as usize / 4);
    let mut u: Vec<u32> = vec![
        frame.layers.len().min(MAX_CLOUD_LAYERS) as u32,
        frame.steps.max(1),
        frame.light_steps.max(1),
        frame.res_div.max(1),
    ];
    let l = frame.lighting;
    f.extend_from_slice(&[l.to_light.x, l.to_light.y, l.to_light.z, 0.0]);
    f.extend_from_slice(&[l.illuminance[0], l.illuminance[1], l.illuminance[2], 0.0]);
    f.extend_from_slice(&[
        l.ambient_up[0],
        l.ambient_up[1],
        l.ambient_up[2],
        frame.planet_radius_m,
    ]);
    f.extend_from_slice(&[
        l.ambient_down[0],
        l.ambient_down[1],
        l.ambient_down[2],
        crate::clouds::CLOUD_MAX_DISTANCE_M,
    ]);
    f.extend_from_slice(&[(frame.sea_level_m - o.y) as f32, 0.0, 0.0, 0.0]);
    let (cx, cz) = coverage.corner();
    f.extend_from_slice(&[
        (cx - o.x) as f32,
        (cz - o.z) as f32,
        coverage.texel_m(),
        coverage.size() as f32,
    ]);
    let s = &frame.shadow;
    f.extend_from_slice(&[
        (s.centre.0.x - o.x) as f32,
        (s.centre.0.z - o.z) as f32,
        s.extent_m,
        s.size as f32,
    ]);
    f.extend_from_slice(&[s.to_light.x, s.to_light.y, s.to_light.z, s.plane_m]);
    let reduce = |v: f64, period: f32| (v / f64::from(period)).rem_euclid(1.0) as f32;
    for i in 0..MAX_CLOUD_LAYERS {
        match frame.layers.get(i) {
            Some(layer) => {
                let (scale, fixed) = match layer.cover {
                    CloudCover::Weather { scale } => (scale, -1.0),
                    CloudCover::Fixed(c) => (0.0, c),
                };
                let (dx, dz) = (o.x - frame.drift[0], o.z - frame.drift[1]);
                let (cp, sp, dp) = (
                    layer.cover_period_m(),
                    layer.shape_period_m(),
                    layer.detail_period_m(),
                );
                f.extend_from_slice(&[
                    layer.base_m,
                    layer.thickness_m,
                    layer.extinction_per_m,
                    layer.kind.code(),
                    scale,
                    fixed,
                    cp,
                    sp,
                    reduce(dx, cp),
                    reduce(dz, cp),
                    reduce(dx, sp),
                    reduce(dz, sp),
                    reduce(dx, dp),
                    reduce(dz, dp),
                    dp,
                    0.0,
                ]);
            }
            None => f.extend_from_slice(&[0.0; 16]),
        }
    }
    let mut out: Vec<u8> = Vec::with_capacity(CLOUD_UNIFORM_BYTES as usize);
    for v in u.drain(..) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in f {
        out.extend_from_slice(&v.to_le_bytes());
    }
    debug_assert_eq!(out.len() as u64, CLOUD_UNIFORM_BYTES);
    out
}

/// The clouds' pipelines, noise and maps.
pub(crate) struct CloudGpu {
    pub uniform: Buffer,
    pub noise_sampler: Sampler,
    pub shape: Texture,
    pub detail: Texture,
    pub cover_noise: Texture,
    /// Where the three noises came from: the bake, or the cooked set uploaded (ENV-21).
    pub noise: Option<std::sync::Arc<CloudNoiseSet>>,
    /// The bake's pipelines and layout, to bake again when a set goes.
    bake: (PipelineHandle, PipelineHandle, BindGroupLayout),
    /// The cover map and what it holds.
    pub cover_map: Option<(Texture, CloudCoverage)>,
    /// The shadow map and its size.
    pub shadow: Option<(Texture, u32)>,
    shadow_pipeline: PipelineHandle,
    shadow_layout: BindGroupLayout,
    pub view_pipeline: PipelineHandle,
    pub view_layout: BindGroupLayout,
    pub apply_pipeline: PipelineHandle,
    pub apply_layout: BindGroupLayout,
    /// `env.cloud_sky` (ENV-22).
    pub sky_pipeline: PipelineHandle,
    pub sky_layout: BindGroupLayout,
    /// The texels `env.cloud_sky` marches: the stride and the first texel.
    pub sky_pick: Buffer,
    /// The shadow pass's texels (ENV-23).
    shadow_pick: Buffer,
    /// `env.clouds_flat` (ENV-23).
    pub flat_pipeline: PipelineHandle,
    pub flat_layout: BindGroupLayout,
    /// `env.cloud_density` (ENV-25).
    pub density_pipeline: PipelineHandle,
    pub density_layout: BindGroupLayout,
    /// Stand-ins for a view's history pair while `r.env.cloud_temporal` is off: colour and
    /// distance to read, colour and distance to write (never written: the flag is off).
    pub no_history: [Texture; 4],
}

impl CloudGpu {
    /// Frees its noises, cover and shadow maps, history stand-ins, buffers and sampler
    /// (REND-55).
    pub(crate) fn destroy(self, device: &Device) {
        let maps = [
            self.cover_map.map(|(texture, _)| texture),
            self.shadow.map(|(texture, _)| texture),
        ];
        for texture in [self.shape, self.detail, self.cover_noise]
            .into_iter()
            .chain(maps.into_iter().flatten())
            .chain(self.no_history)
        {
            device.destroy_texture(texture);
        }
        for buffer in [self.uniform, self.sky_pick, self.shadow_pick] {
            device.destroy_buffer(buffer);
        }
        device.destroy_sampler(self.noise_sampler);
    }
}

fn layout(
    device: &Device,
    label: &str,
    stages: ShaderStages,
    types: &[BindingType],
) -> Result<BindGroupLayout, RenderError> {
    let entries = types
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
    Ok(device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))?)
}

fn storage(format: Format, dimension: ViewDimension) -> BindingType {
    BindingType::StorageTexture {
        format,
        access: StorageAccess::WriteOnly,
        dimension,
    }
}

fn texture_3d(device: &Device, label: &str, n: u32) -> Result<Texture, RenderError> {
    let mut desc = TextureDesc::d2(
        label,
        n,
        n,
        Format::Rgba8Unorm,
        TextureUsage::SAMPLED
            | TextureUsage::STORAGE
            | TextureUsage::COPY_SRC
            | TextureUsage::COPY_DST,
    );
    desc.dimension = TextureDimension::D3;
    desc.extent = [n, n, n];
    Ok(device.create_texture(&desc)?)
}

/// A 2D `Rgba32Float` texture of `size`² texels, uploaded from `texels`.
fn upload_rgba32(
    device: &Device,
    label: &str,
    size: u32,
    texels: impl Iterator<Item = [f32; 4]>,
) -> Result<Texture, RenderError> {
    let texture = device.create_texture(&TextureDesc::d2(
        label,
        size,
        size,
        Format::Rgba32Float,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
    ))?;
    let bytes: Vec<u8> = texels
        .flat_map(|t| t.into_iter().flat_map(f32::to_le_bytes))
        .collect();
    device.write_texture(texture, &TextureRegion::full(size, size), &bytes, None)?;
    Ok(texture)
}

/// Writes the coverage noise's values into its `Rgba32Float` texture.
fn write_cover(device: &Device, texture: Texture, values: &[f32]) -> Result<(), RenderError> {
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|v| [*v, 0.0, 0.0, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    device.write_texture(
        texture,
        &TextureRegion::full(COVER_NOISE_SIZE, COVER_NOISE_SIZE),
        &bytes,
        None,
    )?;
    Ok(())
}

/// A per-view or shadow target.
pub(crate) fn target(
    device: &Device,
    label: &str,
    size: [u32; 2],
    format: Format,
) -> Result<Texture, RenderError> {
    Ok(device.create_texture(&TextureDesc::d2(
        label,
        size[0].max(1),
        size[1].max(1),
        format,
        TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
    ))?)
}

impl CloudGpu {
    /// Builds the pipelines and the noise textures; [`Self::set_noise`] fills them.
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let device = ctx.device;
        let comp = ShaderStages::COMPUTE;
        let consts = format!("{}{}", constants(), cloud_constants());
        let compute = |label: &str, source: &str, entry: &str, layouts: Vec<BindGroupLayout>| {
            create_pipeline(
                device,
                ctx.shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: label.to_string(),
                    shader: ctx.shaders.stage(source, entry),
                    layouts,
                    push_constant_bytes: 0,
                }),
            )
        };
        let bake_layout = layout(
            device,
            "env.cloud_noise",
            comp,
            &[storage(Format::Rgba8Unorm, ViewDimension::D3)],
        )?;
        let bake_source = format!("{consts}{CLOUD_NOISE_WGSL}{CLOUD_BAKE_WGSL}");
        let shape_pipeline = compute(
            "env.cloud_shape_noise",
            &bake_source,
            "cs_shape_noise",
            vec![bake_layout],
        )?;
        let detail_pipeline = compute(
            "env.cloud_detail_noise",
            &bake_source,
            "cs_detail_noise",
            vec![bake_layout],
        )?;
        let shape = texture_3d(device, "env.cloud_shape", SHAPE_NOISE_SIZE)?;
        let detail = texture_3d(device, "env.cloud_detail", DETAIL_NOISE_SIZE)?;
        let bake = (shape_pipeline, detail_pipeline, bake_layout);
        let cover_noise = upload_rgba32(
            device,
            "env.cloud_cover_noise",
            COVER_NOISE_SIZE,
            std::iter::repeat_n([0.0; 4], (COVER_NOISE_SIZE * COVER_NOISE_SIZE) as usize),
        )?;

        let maps = [
            BindingType::UniformBuffer,
            BindingType::TEXTURE_2D_UNFILTERED,
            BindingType::TEXTURE_2D_UNFILTERED,
            TEXTURE_3D,
            TEXTURE_3D,
            BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
        ];
        let mut shadow_types = maps.to_vec();
        shadow_types.push(storage(Format::R32Float, ViewDimension::D2));
        shadow_types.push(BindingType::UniformBuffer);
        let shadow_layout = layout(device, "env.cloud_shadow", comp, &shadow_types)?;
        let shadow_pipeline = compute(
            "env.cloud_shadow",
            &format!("{consts}{CLOUD_COMMON_WGSL}{CLOUD_SHADOW_WGSL}"),
            "cs_cloud_shadow",
            vec![shadow_layout],
        )?;

        let view_layout = layout(
            device,
            "env.clouds",
            comp,
            &[
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::TEXTURE_2D_UNFILTERED,
                TEXTURE_3D,
                TEXTURE_3D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
                BindingType::TEXTURE_2D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
                BindingType::DEPTH_2D,
                storage(CLOUD_FORMAT, ViewDimension::D2),
                storage(Format::R32Float, ViewDimension::D2),
                BindingType::UniformBuffer,
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::TEXTURE_2D_UNFILTERED,
                storage(CLOUD_FORMAT, ViewDimension::D2),
                storage(CLOUD_HISTORY_AUX_FORMAT, ViewDimension::D2),
            ],
        )?;
        let view_pipeline = compute(
            "env.clouds",
            &format!(
                "{VIEW_WGSL}{consts}{ATMO_CORE_WGSL}{CLOUD_COMMON_WGSL}{CLOUD_VIEW_WGSL}\
                 {CLOUD_MARCH_WGSL}{ATMO_TRANSMITTANCE_WGSL}"
            ),
            "cs_clouds",
            vec![ctx.view_layout, view_layout],
        )?;

        let frag = ShaderStages::FRAGMENT;
        let apply_layout = layout(
            device,
            "env.clouds_apply",
            frag,
            &[
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::DEPTH_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
            ],
        )?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{consts}{ATMO_CORE_WGSL}{CLOUD_COMMON_DECL_WGSL}\
             {CLOUD_APPLY_WGSL}{CLOUD_AIR_WGSL}{ATMO_TRANSMITTANCE_WGSL}"
        );
        let mut desc = GraphicsPipelineDesc::new(
            "env.clouds_apply",
            ctx.shaders.stage(&source, "vs_fullscreen"),
        );
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_clouds_apply"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, apply_layout];
        let apply_pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let sky_layout = layout(
            device,
            crate::feature::CLOUD_SKY_PASS,
            comp,
            &[
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::TEXTURE_2D_UNFILTERED,
                TEXTURE_3D,
                TEXTURE_3D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::UniformBuffer,
                storage(CLOUD_FORMAT, ViewDimension::D2),
                storage(CLOUD_FORMAT, ViewDimension::D2),
            ],
        )?;
        let sky_pipeline = compute(
            crate::feature::CLOUD_SKY_PASS,
            &format!(
                "{VIEW_WGSL}{consts}{ATMO_CORE_WGSL}{CLOUD_COMMON_WGSL}{CLOUD_SKY_WGSL}\
                 {CLOUD_MARCH_WGSL}{CLOUD_AIR_WGSL}{ATMO_TRANSMITTANCE_WGSL}{SKY_LIGHT_WGSL}{}",
                cloud_sky_map_wgsl(false)
            ),
            "cs_cloud_sky",
            vec![ctx.view_layout, sky_layout],
        )?;

        let flat_layout = layout(
            device,
            "env.clouds_flat",
            frag,
            &[BindingType::DEPTH_2D, BindingType::TEXTURE_2D_UNFILTERED],
        )?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{}{CLOUD_FLAT_WGSL}",
            cloud_sky_map_wgsl(true)
        );
        let mut desc = GraphicsPipelineDesc::new(
            "env.clouds_flat",
            ctx.shaders.stage(&source, "vs_fullscreen"),
        );
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_clouds_flat"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, flat_layout];
        let flat_pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let density_layout = layout(device, "env.cloud_density", frag, &maps)?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{consts}const CLOUD_DENSITY_SPAN_M: f32 = {:?};\n\
             {CLOUD_COMMON_WGSL}{CLOUD_DENSITY_WGSL}",
            crate::clouds::CLOUD_DENSITY_SPAN_M
        );
        let mut desc = GraphicsPipelineDesc::new(
            "env.cloud_density",
            ctx.shaders.stage(&source, "vs_fullscreen"),
        );
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_cloud_density"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
        desc.layouts = vec![ctx.view_layout, density_layout];
        let density_pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let stand_in = |label: &str, format: Format, usage: TextureUsage| {
            device.create_texture(&TextureDesc::d2(label, 1, 1, format, usage))
        };
        let no_history = [
            stand_in("env.cloud_no_history", CLOUD_FORMAT, TextureUsage::SAMPLED)?,
            stand_in(
                "env.cloud_no_history_aux",
                CLOUD_HISTORY_AUX_FORMAT,
                TextureUsage::SAMPLED,
            )?,
            stand_in(
                "env.cloud_no_history_out",
                CLOUD_FORMAT,
                TextureUsage::STORAGE,
            )?,
            stand_in(
                "env.cloud_no_history_aux_out",
                CLOUD_HISTORY_AUX_FORMAT,
                TextureUsage::STORAGE,
            )?,
        ];
        Ok(Self {
            no_history,
            uniform: device.create_buffer(&BufferDesc::new(
                "env.clouds",
                CLOUD_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            noise_sampler: device.create_sampler(&SamplerDesc {
                label: "env.cloud_noise".into(),
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                mip_filter: FilterMode::Nearest,
                address: AddressMode::Repeat,
                anisotropy: 1,
                compare: None,
            })?,
            shape,
            detail,
            cover_noise,
            noise: None,
            bake,
            cover_map: None,
            shadow: None,
            shadow_pipeline,
            shadow_layout,
            view_pipeline,
            view_layout,
            apply_pipeline,
            apply_layout,
            sky_pipeline,
            sky_layout,
            sky_pick: device.create_buffer(&BufferDesc::new(
                "env.cloud_sky_pick",
                16,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            shadow_pick: device.create_buffer(&BufferDesc::new(
                "env.cloud_shadow_pick",
                16,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            flat_pipeline,
            flat_layout,
            density_pipeline,
            density_layout,
        })
    }

    /// Fills the three noises from `set`, or bakes them when there is none (ENV-21), unless they
    /// already hold it. Returns whether they changed.
    pub fn set_noise(
        &mut self,
        device: &Device,
        set: Option<&std::sync::Arc<CloudNoiseSet>>,
        first: bool,
    ) -> Result<bool, RenderError> {
        let same = match (&self.noise, set) {
            (None, None) => true,
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        };
        if same && !first {
            return Ok(false);
        }
        match set {
            Some(set) => self.upload_noise(device, set)?,
            None => self.bake_noise(device)?,
        }
        self.noise = set.cloned();
        Ok(true)
    }

    /// Bakes the shape and detail noise on the GPU, on its own submission, and uploads the
    /// coverage noise made on the CPU.
    fn bake_noise(&self, device: &Device) -> Result<(), RenderError> {
        let (shape_pipeline, detail_pipeline, bake_layout) = self.bake;
        device.submit_with("env.cloud_noise", |encoder| {
            for (pipeline, texture, n, label) in [
                (
                    shape_pipeline,
                    self.shape,
                    SHAPE_NOISE_SIZE,
                    "env.cloud_shape",
                ),
                (
                    detail_pipeline,
                    self.detail,
                    DETAIL_NOISE_SIZE,
                    "env.cloud_detail",
                ),
            ] {
                encoder.begin_compute_pass(&ComputePassDesc::new(label));
                encoder.set_pipeline(pipeline);
                encoder.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        label,
                        bake_layout,
                        vec![BindingResource::Texture(texture)],
                    ),
                );
                encoder.dispatch(n.div_ceil(4), n.div_ceil(4), n.div_ceil(4));
                encoder.end_compute_pass();
            }
        });
        write_cover(device, self.cover_noise, &cover_noise())
    }

    /// Uploads a cooked set: shape pairs as the bake stores them, `(r, g, 0, 1)`, detail as
    /// `(d, 0, 0, 1)`, a slice at a time; the coverage noise's values in `f32`, as the bake path
    /// uploads its own.
    fn upload_noise(&self, device: &Device, set: &CloudNoiseSet) -> Result<(), RenderError> {
        let slice = |n: u32, z: u32| TextureRegion {
            origin: [0, 0, z],
            extent: [n, n, 1],
            ..TextureRegion::full(n, n)
        };
        let n = SHAPE_NOISE_SIZE as usize;
        for (z, texels) in set.shape().chunks_exact(n * n).enumerate() {
            let bytes: Vec<u8> = texels.iter().flat_map(|p| [p[0], p[1], 0, 255]).collect();
            device.write_texture(self.shape, &slice(n as u32, z as u32), &bytes, None)?;
        }
        let n = DETAIL_NOISE_SIZE as usize;
        for (z, texels) in set.detail().chunks_exact(n * n).enumerate() {
            let bytes: Vec<u8> = texels.iter().flat_map(|d| [*d, 0, 0, 255]).collect();
            device.write_texture(self.detail, &slice(n as u32, z as u32), &bytes, None)?;
        }
        write_cover(device, self.cover_noise, &set.cover_values())
    }

    /// Uploads `coverage` unless it is what the cover map holds; returns the texture.
    pub fn set_coverage(
        &mut self,
        device: &Device,
        coverage: &CloudCoverage,
    ) -> Result<Texture, RenderError> {
        if let Some((texture, held)) = &self.cover_map
            && held == coverage
        {
            return Ok(*texture);
        }
        if let Some((old, _)) = self.cover_map.take() {
            device.destroy_texture(old);
        }
        let texture = upload_rgba32(
            device,
            "env.cloud_cover",
            coverage.size(),
            coverage.texels().iter().map(|t| [t[0], t[1], 0.0, 0.0]),
        )?;
        self.cover_map = Some((texture, coverage.clone()));
        Ok(texture)
    }

    /// Marches the shadow map for the frame whose uniform was written, on its own
    /// submission: every texel, or with `pick` one texel of each block (the stride and the
    /// block's texel, ENV-23), unless the map is new. Returns the map.
    pub fn run_shadow(
        &mut self,
        device: &Device,
        size: u32,
        pick: Option<(u32, [u32; 2])>,
    ) -> Result<Texture, RenderError> {
        let size = size.max(1);
        let mut pick = pick;
        let texture = match self.shadow {
            Some((t, n)) if n == size => t,
            _ => {
                pick = None;
                if let Some((old, _)) = self.shadow.take() {
                    device.destroy_texture(old);
                }
                let t = target(device, "env.cloud_shadow", [size, size], Format::R32Float)?;
                self.shadow = Some((t, size));
                t
            }
        };
        let Some((cover_map, _)) = &self.cover_map else {
            return Ok(texture);
        };
        let group = BindGroupDesc::sequential(
            "env.cloud_shadow",
            self.shadow_layout,
            vec![
                BindingResource::buffer(self.uniform),
                BindingResource::Texture(*cover_map),
                BindingResource::Texture(self.cover_noise),
                BindingResource::Texture(self.shape),
                BindingResource::Texture(self.detail),
                BindingResource::Sampler(self.noise_sampler),
                BindingResource::Texture(texture),
                BindingResource::buffer(self.shadow_pick),
            ],
        );
        let (stride, first) = pick.unwrap_or((1, [0, 0]));
        let bytes: Vec<u8> = [stride.max(1), first[0], first[1], 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        device.write_buffer(self.shadow_pick, 0, &bytes)?;
        let groups = size.div_ceil(stride.max(1)).div_ceil(8);
        let pipeline = self.shadow_pipeline;
        device.submit_with(crate::feature::CLOUD_SHADOW_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(crate::feature::CLOUD_SHADOW_PASS));
            encoder.set_pipeline(pipeline);
            encoder.bind_transient(0, &group);
            encoder.dispatch(groups, groups, 1);
            encoder.end_compute_pass();
        });
        Ok(texture)
    }
}

/// The uniform's declaration alone, for the composite, which reads only its counts.
const CLOUD_COMMON_DECL_WGSL: &str = r#"
struct CloudLayerGpu {
    shape: vec4<f32>,
    cover: vec4<f32>,
    off_a: vec4<f32>,
    off_b: vec4<f32>,
};
struct CloudUniform {
    counts: vec4<u32>,
    light_dir: vec4<f32>,
    light_lux: vec4<f32>,
    ambient_up: vec4<f32>,
    ambient_down: vec4<f32>,
    sea: vec4<f32>,
    cover_map: vec4<f32>,
    shadow: vec4<f32>,
    shadow_dir: vec4<f32>,
    layers: array<CloudLayerGpu, MAX_CLOUD_LAYERS>,
};
"#;
