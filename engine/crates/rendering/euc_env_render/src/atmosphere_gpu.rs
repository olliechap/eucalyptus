//! The atmosphere on the GPU (ENV-03): the WGSL twin of [`crate::atmosphere`], the four LUT
//! compute shaders, the sky composite and the star pass, and the textures they share.
//!
//! The transmittance and multi-scattering tables depend on the medium alone and are baked
//! here, outside the render graph, when it changes. The sky-view table and the
//! aerial-perspective volume belong to a view; [`crate::EnvironmentFeature`] bakes them in its
//! `env.atmosphere` pass.

use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{PrepareContext, RenderError};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, Device, Format, GraphicsPipelineDesc, PipelineDesc, PipelineHandle,
    SampleKind, Sampler, SamplerDesc, SamplerKind, ShaderStages, StorageAccess, Texture,
    TextureDesc, TextureDimension, TextureUsage, TextureView, TextureViewDesc, ViewDimension,
};

use crate::atmosphere::{
    AtmosphereParams, AtmosphereSky, SkyInputs, AERIAL_VOLUME_SIZE, MULTI_SCATTER_LUT_SIZE,
    SKY_VIEW_LUT_SIZE, TRANSMITTANCE_LUT_SIZE,
};
use crate::capture::{
    cube_mip_roughness, cube_mip_size, SkySh, GOLDEN_TURN, SKY_CAPTURE_DIRECTIONS,
    SKY_CAPTURE_GROUP, SKY_CAPTURE_GROUPS, SKY_CUBEMAP_MIPS, SKY_CUBEMAP_SIZE,
    SKY_PREFILTER_SAMPLES,
};
use crate::clouds_gpu::cloud_sky_map_wgsl;
use crate::fog_share::FOG_SHARE_WGSL;
use crate::sky::SUN_DISC_MAX_NITS;

// `CAPTURE_MAIN_WGSL` is written for workgroups of 64 (its shared array and first stride).
const _: () = assert!(SKY_CAPTURE_GROUP == 64);
use crate::stars::{star_basis, StarCatalogue};

/// The format of every atmosphere table.
pub const LUT_FORMAT: Format = Format::Rgba16Float;
/// Bytes of the `env.atmosphere` uniform: fifteen `vec4`s.
pub(crate) const ATMOSPHERE_UNIFORM_BYTES: u64 = 240;
/// Bytes of a view's uniform: the eye, then the sky-view table's two level axes.
pub(crate) const VIEW_UNIFORM_BYTES: u64 = 48;
/// The medium is baked again when a value moves by more than this share.
pub(crate) const REBAKE_RELATIVE: f32 = 0.005;

/// The uniform block and the model's functions that need no table.
pub(crate) const ATMO_CORE_WGSL: &str = r#"
struct Atmosphere {
    // Rayleigh scattering per km (rgb), its scale height in km.
    rayleigh: vec4<f32>,
    // Mie scattering, absorption, g, scale height.
    mie: vec4<f32>,
    // Ozone absorption per km (rgb).
    ozone: vec4<f32>,
    // Bottom and top radius in km, the ozone tent's centre and half width.
    planet: vec4<f32>,
    // Ground albedo (rgb).
    albedo: vec4<f32>,
    // Direction to the sun, its angular radius.
    sun_dir: vec4<f32>,
    // The sun's illuminance outside the atmosphere in lux (rgb).
    sun_lux: vec4<f32>,
    // Direction to the moon, its angular radius (0: no disc).
    moon_dir: vec4<f32>,
    // The moon's illuminance in lux (rgb).
    moon_lux: vec4<f32>,
    // The moon disc's linear colour at luminance 1.
    moon_color: vec4<f32>,
    // Sky-view steps, aerial far distance in km, star brightness, aerial perspective on.
    misc: vec4<f32>,
    // The equatorial frame in world space: right ascension 0, six hours, the pole.
    star_x: vec4<f32>,
    star_y: vec4<f32>,
    star_z: vec4<f32>,
    // Luminance limit in nits, the moon disc's nits under a sun overhead, earthshine nits,
    // the sun's limb darkening.
    disc: vec4<f32>,
};
struct EnvView {
    // Eye height in world metres, eye radius in km, eye altitude in km. The altitude is
    // carried beside the radius because the radius, thousands of kilometres, holds it only
    // to half a metre.
    eye: vec4<f32>,
    // The sky-view table's level axes: under the sun, and a quarter turn on.
    lut_x: vec4<f32>,
    lut_z: vec4<f32>,
};

const ATMO_PI: f32 = 3.14159265358979;

struct AtmoMedium {
    rayleigh: vec3<f32>,
    mie: f32,
    extinction: vec3<f32>,
};

fn atmo_ozone(h: f32) -> f32 {
    return max(1.0 - abs(max(h, 0.0) - atmo.planet.z) / atmo.planet.w, 0.0);
}

fn atmo_medium(h_in: f32) -> AtmoMedium {
    let h = max(h_in, 0.0);
    let dr = exp(-h / atmo.rayleigh.w);
    let dm = exp(-h / atmo.mie.w);
    var m: AtmoMedium;
    m.rayleigh = atmo.rayleigh.rgb * dr;
    m.mie = atmo.mie.x * dm;
    m.extinction = m.rayleigh + vec3<f32>(m.mie + atmo.mie.y * dm) + atmo.ozone.rgb * atmo_ozone(h);
    return m;
}

// 1 - exp(-x) per channel. Over a step of metres x is a few millionths, where the plain
// form keeps two digits in single precision; the series keeps them all.
fn atmo_absorbed(x: vec3<f32>) -> vec3<f32> {
    return select(vec3<f32>(1.0) - exp(-x), x * (vec3<f32>(1.0) - 0.5 * x), x < vec3<f32>(1e-3));
}

fn atmo_rayleigh_phase(c: f32) -> f32 {
    return 3.0 / (16.0 * ATMO_PI) * (1.0 + c * c);
}

fn atmo_mie_phase(c: f32, g: f32) -> f32 {
    let k = 3.0 / (8.0 * ATMO_PI) * (1.0 - g * g) / (2.0 + g * g);
    return k * (1.0 + c * c) / pow(max(1.0 + g * g - 2.0 * g * c, 1e-9), 1.5);
}

// r^2 (mu^2 - 1) + radius^2, with the difference of the two radii taken first: they are
// thousands of kilometres and differ by metres.
fn atmo_disc(radius: f32, r: f32, mu: f32) -> f32 {
    return r * r * mu * mu - (r - radius) * (r + radius);
}

fn atmo_dist_shell(radius: f32, r: f32, mu: f32) -> f32 {
    return max(-r * mu + sqrt(max(atmo_disc(radius, r, mu), 0.0)), 0.0);
}

fn atmo_hits_ground(r: f32, mu: f32) -> bool {
    return mu < 0.0 && atmo_disc(atmo.planet.x, r, mu) >= 0.0;
}

// The nearer root as c / (-b + sqrt(b^2 - c)): the plain form subtracts two large numbers
// when the ground is metres away.
fn atmo_dist_ground(r: f32, mu: f32) -> f32 {
    let c = (r - atmo.planet.x) * (r + atmo.planet.x);
    return max(c / max(-r * mu + sqrt(max(r * r * mu * mu - c, 0.0)), 1e-9), 0.0);
}

// The same from the eye, whose altitude h is known better than its radius holds.
fn atmo_eye_hits_ground(r: f32, h: f32, mu: f32) -> bool {
    return mu < 0.0 && r * r * mu * mu - h * (2.0 * atmo.planet.x + h) >= 0.0;
}

fn atmo_eye_dist_ground(r: f32, h: f32, mu: f32) -> f32 {
    let c = h * (2.0 * atmo.planet.x + h);
    return max(c / max(-r * mu + sqrt(max(r * r * mu * mu - c, 0.0)), 1e-9), 0.0);
}

fn atmo_unit_to_coord(x: f32, n: f32) -> f32 {
    return 0.5 / n + x * (1.0 - 1.0 / n);
}

fn atmo_coord_to_unit(u: f32, n: f32) -> f32 {
    return (u - 0.5 / n) / (1.0 - 1.0 / n);
}

fn atmo_transmittance_uv(r: f32, mu: f32) -> vec2<f32> {
    let bottom = atmo.planet.x;
    let top = atmo.planet.y;
    let h = sqrt((top - bottom) * (top + bottom));
    let rho = sqrt(max((r - bottom) * (r + bottom), 0.0));
    let d = atmo_dist_shell(top, r, mu);
    let d_min = top - r;
    let d_max = rho + h;
    var x_mu = 0.0;
    if (d_max > d_min) {
        x_mu = clamp((d - d_min) / (d_max - d_min), 0.0, 1.0);
    }
    let x_r = clamp(rho / h, 0.0, 1.0);
    return vec2<f32>(atmo_unit_to_coord(x_mu, TRANSMITTANCE_W), atmo_unit_to_coord(x_r, TRANSMITTANCE_H));
}

// The radius and zenith cosine at a transmittance texture coordinate.
fn atmo_transmittance_r_mu(uv: vec2<f32>) -> vec2<f32> {
    let bottom = atmo.planet.x;
    let top = atmo.planet.y;
    let x_mu = clamp(atmo_coord_to_unit(uv.x, TRANSMITTANCE_W), 0.0, 1.0);
    let x_r = clamp(atmo_coord_to_unit(uv.y, TRANSMITTANCE_H), 0.0, 1.0);
    let h = sqrt((top - bottom) * (top + bottom));
    let rho = h * x_r;
    let r = sqrt(rho * rho + bottom * bottom);
    let d_min = top - r;
    let d_max = rho + h;
    let d = d_min + x_mu * (d_max - d_min);
    var mu = 1.0;
    if (d > 0.0) {
        mu = clamp((h * h - rho * rho - d * d) / (2.0 * r * d), -1.0, 1.0);
    }
    return vec2<f32>(r, mu);
}

// The angle from the zenith to the horizon for an eye at radius r and altitude h, and the
// angle from straight down.
fn atmo_horizon(r: f32, h: f32) -> vec2<f32> {
    let cos_beta = clamp(sqrt(max(h * (2.0 * atmo.planet.x + h), 0.0)) / r, -1.0, 1.0);
    let beta = acos(cos_beta);
    return vec2<f32>(ATMO_PI - beta, beta);
}

fn atmo_sign(x: f32) -> f32 {
    if (x < 0.0) {
        return -1.0;
    }
    return 1.0;
}

fn atmo_sky_view_uv(
    r: f32,
    h: f32,
    lut_x: vec3<f32>,
    lut_z: vec3<f32>,
    d: vec3<f32>,
) -> vec2<f32> {
    let hz = atmo_horizon(r, h);
    let zenith = acos(clamp(d.y, -1.0, 1.0));
    var v: f32;
    if (zenith < hz.x) {
        v = (1.0 - sqrt(max(1.0 - zenith / hz.x, 0.0))) * 0.5;
    } else {
        v = sqrt(clamp((zenith - hz.x) / max(hz.y, 1e-9), 0.0, 1.0)) * 0.5 + 0.5;
    }
    let azimuth = atan2(dot(d, lut_z), dot(d, lut_x));
    let u = 0.5 + 0.5 * atmo_sign(azimuth) * sqrt(abs(azimuth) / ATMO_PI);
    return vec2<f32>(
        atmo_unit_to_coord(clamp(u, 0.0, 1.0), SKY_VIEW_W),
        atmo_unit_to_coord(clamp(v, 0.0, 1.0), SKY_VIEW_H),
    );
}
"#;

/// Reading the transmittance table (`t_lut`, `lut_samp`).
pub(crate) const ATMO_TRANSMITTANCE_WGSL: &str = r#"
fn atmo_transmittance(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(t_lut, lut_samp, atmo_transmittance_uv(r, mu), 0.0).rgb;
}
"#;

/// The raymarch over both lights (`ms_lut` as well).
const ATMO_SCATTER_WGSL: &str = r#"
fn atmo_multi(r: f32, mu: f32) -> vec3<f32> {
    let uv = vec2<f32>(
        atmo_unit_to_coord(clamp(mu * 0.5 + 0.5, 0.0, 1.0), MULTI_SIZE),
        atmo_unit_to_coord(
            clamp((r - atmo.planet.x) / (atmo.planet.y - atmo.planet.x), 0.0, 1.0),
            MULTI_SIZE,
        ),
    );
    return textureSampleLevel(ms_lut, lut_samp, uv, 0.0).rgb;
}

struct AtmoMarch {
    l: vec3<f32>,
    t: vec3<f32>,
};

// What one light adds to the source term at a sample, per km of path.
fn atmo_light(
    pos: vec3<f32>,
    r: f32,
    dir: vec3<f32>,
    to_light: vec3<f32>,
    lux: vec3<f32>,
    m: AtmoMedium,
) -> vec3<f32> {
    let cos_theta = dot(dir, to_light);
    let mu = dot(pos, to_light) / max(length(pos), 1e-6);
    var lit = vec3<f32>(0.0);
    if (!atmo_hits_ground(r, mu)) {
        lit = atmo_transmittance(r, mu);
    }
    let single = m.rayleigh * atmo_rayleigh_phase(cos_theta)
        + vec3<f32>(m.mie * atmo_mie_phase(cos_theta, atmo.mie.z));
    return lux * (lit * single + atmo_multi(r, mu) * (m.rayleigh + vec3<f32>(m.mie)));
}

fn atmo_segment(
    origin: vec3<f32>,
    dir: vec3<f32>,
    t0: f32,
    t1: f32,
    steps: u32,
    start: AtmoMarch,
) -> AtmoMarch {
    var s = start;
    let dt = max(t1 - t0, 0.0) / f32(steps);
    let moon_on = max(atmo.moon_lux.r, max(atmo.moon_lux.g, atmo.moon_lux.b)) > 0.0;
    for (var i = 0u; i < steps; i = i + 1u) {
        let t = t0 + (f32(i) + 0.3) * dt;
        let pos = origin + dir * t;
        let r = max(length(pos), atmo.planet.x);
        let m = atmo_medium(r - atmo.planet.x);
        var source = atmo_light(pos, r, dir, atmo.sun_dir.xyz, atmo.sun_lux.rgb, m);
        if (moon_on) {
            source = source + atmo_light(pos, r, dir, atmo.moon_dir.xyz, atmo.moon_lux.rgb, m);
        }
        let ext = max(m.extinction, vec3<f32>(1e-9));
        s.l = s.l + s.t * source * atmo_absorbed(ext * dt) / ext;
        s.t = s.t * exp(-ext * dt);
    }
    return s;
}
"#;

const TRANSMITTANCE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> atmo: Atmosphere;
@group(0) @binding(1) var out_tex: texture_storage_2d<rgba16float, write>;

// The mean of exp(-h / scale) over a step between altitudes h0 and h1.
fn layer_mean(h0: f32, h1: f32, scale: f32) -> f32 {
    let a = max(h0, 0.0) / scale;
    let b = max(h1, 0.0) / scale;
    if (abs(b - a) < 1e-3) {
        return exp(-(a + b) * 0.5);
    }
    return (exp(-a) - exp(-b)) / (b - a);
}

@compute @workgroup_size(8, 8, 1)
fn cs_transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= u32(TRANSMITTANCE_W) || id.y >= u32(TRANSMITTANCE_H)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / vec2<f32>(TRANSMITTANCE_W, TRANSMITTANCE_H);
    let rm = atmo_transmittance_r_mu(uv);
    let r = rm.x;
    let mu = rm.y;
    let bottom = atmo.planet.x;
    let dt = atmo_dist_shell(atmo.planet.y, r, mu) / f32(TRANSMITTANCE_STEPS);
    var rayleigh = 0.0;
    var mie = 0.0;
    var ozone = 0.0;
    var h0 = r - bottom;
    for (var i = 0u; i < TRANSMITTANCE_STEPS; i = i + 1u) {
        let t0 = f32(i) * dt;
        let tm = t0 + 0.5 * dt;
        let t1 = t0 + dt;
        let hm = sqrt(max(tm * tm + 2.0 * r * mu * tm + r * r, 0.0)) - bottom;
        let h1 = sqrt(max(t1 * t1 + 2.0 * r * mu * t1 + r * r, 0.0)) - bottom;
        rayleigh = rayleigh
            + 0.5 * dt * (layer_mean(h0, hm, atmo.rayleigh.w) + layer_mean(hm, h1, atmo.rayleigh.w));
        mie = mie + 0.5 * dt * (layer_mean(h0, hm, atmo.mie.w) + layer_mean(hm, h1, atmo.mie.w));
        ozone = ozone + dt * (atmo_ozone(h0) + 4.0 * atmo_ozone(hm) + atmo_ozone(h1)) / 6.0;
        h0 = h1;
    }
    let tau = atmo.rayleigh.rgb * rayleigh
        + vec3<f32>((atmo.mie.x + atmo.mie.y) * mie)
        + atmo.ozone.rgb * ozone;
    textureStore(out_tex, vec2<i32>(id.xy), vec4<f32>(exp(-tau), 1.0));
}
"#;

const MULTI_SCATTER_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> atmo: Atmosphere;
@group(0) @binding(1) var t_lut: texture_2d<f32>;
@group(0) @binding(2) var lut_samp: sampler;
@group(0) @binding(3) var out_tex: texture_storage_2d<rgba16float, write>;
"#;

const MULTI_SCATTER_MAIN_WGSL: &str = r#"
@compute @workgroup_size(8, 8, 1)
fn cs_multi_scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= u32(MULTI_SIZE) || id.y >= u32(MULTI_SIZE)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / MULTI_SIZE;
    let x_mu = clamp(atmo_coord_to_unit(uv.x, MULTI_SIZE), 0.0, 1.0);
    let x_r = clamp(atmo_coord_to_unit(uv.y, MULTI_SIZE), 0.0, 1.0);
    let bottom = atmo.planet.x;
    let top = atmo.planet.y;
    let mu_s = x_mu * 2.0 - 1.0;
    let r = clamp(bottom + x_r * (top - bottom), bottom + ALTITUDE_MARGIN, top - ALTITUDE_MARGIN);
    let origin = vec3<f32>(0.0, r, 0.0);
    let sun = vec3<f32>(sqrt(max(1.0 - mu_s * mu_s, 0.0)), mu_s, 0.0);
    let isotropic = 1.0 / (4.0 * ATMO_PI);
    var l_sum = vec3<f32>(0.0);
    var f_sum = vec3<f32>(0.0);
    for (var i = 0u; i < MULTI_SQRT_DIRECTIONS; i = i + 1u) {
        for (var j = 0u; j < MULTI_SQRT_DIRECTIONS; j = j + 1u) {
            let theta = 2.0 * ATMO_PI * (f32(i) + 0.5) / f32(MULTI_SQRT_DIRECTIONS);
            let phi = acos(clamp(1.0 - 2.0 * (f32(j) + 0.5) / f32(MULTI_SQRT_DIRECTIONS), -1.0, 1.0));
            let dir = vec3<f32>(sin(phi) * cos(theta), cos(phi), sin(phi) * sin(theta));
            let ground = atmo_hits_ground(r, dir.y);
            var t_max: f32;
            if (ground) {
                t_max = atmo_dist_ground(r, dir.y);
            } else {
                t_max = atmo_dist_shell(top, r, dir.y);
            }
            let dt = t_max / f32(MULTI_STEPS);
            var throughput = vec3<f32>(1.0);
            var l = vec3<f32>(0.0);
            var f = vec3<f32>(0.0);
            for (var s = 0u; s < MULTI_STEPS; s = s + 1u) {
                let t = (f32(s) + 0.3) * dt;
                let pos = origin + dir * t;
                let rp = length(pos);
                let mu_l = dot(pos, sun) / rp;
                var lit = vec3<f32>(0.0);
                if (!atmo_hits_ground(rp, mu_l)) {
                    lit = atmo_transmittance(rp, mu_l);
                }
                let m = atmo_medium(rp - bottom);
                let scat = m.rayleigh + vec3<f32>(m.mie);
                let ext = max(m.extinction, vec3<f32>(1e-9));
                let gone = atmo_absorbed(ext * dt);
                l = l + throughput * lit * scat * isotropic * gone / ext;
                f = f + throughput * scat * gone / ext;
                throughput = throughput * exp(-ext * dt);
            }
            if (ground) {
                let up = normalize(origin + dir * t_max);
                let n_dot_l = max(dot(up, sun), 0.0);
                l = l + throughput * atmo_transmittance(bottom, n_dot_l) * n_dot_l
                    * atmo.albedo.rgb / ATMO_PI;
            }
            l_sum = l_sum + l;
            f_sum = f_sum + f;
        }
    }
    let per = 1.0 / f32(MULTI_SQRT_DIRECTIONS * MULTI_SQRT_DIRECTIONS);
    let psi = l_sum * per / (vec3<f32>(1.0) - min(f_sum * per, vec3<f32>(0.999)));
    textureStore(out_tex, vec2<i32>(id.xy), vec4<f32>(psi, 1.0));
}
"#;

const SKY_VIEW_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> atmo: Atmosphere;
@group(0) @binding(1) var<uniform> env_view: EnvView;
@group(0) @binding(2) var t_lut: texture_2d<f32>;
@group(0) @binding(3) var ms_lut: texture_2d<f32>;
@group(0) @binding(4) var lut_samp: sampler;
@group(0) @binding(5) var out_tex: texture_storage_2d<rgba16float, write>;
"#;

const SKY_VIEW_MAIN_WGSL: &str = r#"
@compute @workgroup_size(8, 8, 1)
fn cs_sky_view(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= u32(SKY_VIEW_W) || id.y >= u32(SKY_VIEW_H)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / vec2<f32>(SKY_VIEW_W, SKY_VIEW_H);
    let u = clamp(atmo_coord_to_unit(uv.x, SKY_VIEW_W), 0.0, 1.0);
    let v = clamp(atmo_coord_to_unit(uv.y, SKY_VIEW_H), 0.0, 1.0);
    let r = env_view.eye.y;
    let hz = atmo_horizon(r, env_view.eye.z);
    let below = v >= 0.5;
    var zenith: f32;
    if (below) {
        let c = v * 2.0 - 1.0;
        zenith = hz.x + hz.y * c * c;
    } else {
        let c = 1.0 - v * 2.0;
        zenith = hz.x * (1.0 - c * c);
    }
    let a = u * 2.0 - 1.0;
    let azimuth = atmo_sign(a) * a * a * ATMO_PI;
    let level = env_view.lut_x.xyz * cos(azimuth) + env_view.lut_z.xyz * sin(azimuth);
    let dir = level * sin(zenith) + vec3<f32>(0.0, cos(zenith), 0.0);
    var t_max: f32;
    if (below) {
        t_max = atmo_eye_dist_ground(r, env_view.eye.z, dir.y);
    } else {
        t_max = atmo_dist_shell(atmo.planet.y, r, dir.y);
    }
    var start: AtmoMarch;
    start.l = vec3<f32>(0.0);
    start.t = vec3<f32>(1.0);
    let end = atmo_segment(vec3<f32>(0.0, r, 0.0), dir, 0.0, t_max, u32(atmo.misc.x), start);
    let mean_t = (end.t.x + end.t.y + end.t.z) / 3.0;
    textureStore(out_tex, vec2<i32>(id.xy), vec4<f32>(min(end.l, vec3<f32>(atmo.disc.x)), mean_t));
}
"#;

const AERIAL_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> atmo: Atmosphere;
@group(1) @binding(1) var<uniform> env_view: EnvView;
@group(1) @binding(2) var t_lut: texture_2d<f32>;
@group(1) @binding(3) var ms_lut: texture_2d<f32>;
@group(1) @binding(4) var lut_samp: sampler;
@group(1) @binding(5) var out_vol: texture_storage_3d<rgba16float, write>;
"#;

const AERIAL_MAIN_WGSL: &str = r#"
@compute @workgroup_size(8, 8, 1)
fn cs_aerial(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= AERIAL_SIZE || id.y >= AERIAL_SIZE) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / f32(AERIAL_SIZE);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = u_view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    let origin = vec3<f32>(0.0, env_view.eye.y, 0.0);
    var state: AtmoMarch;
    state.l = vec3<f32>(0.0);
    state.t = vec3<f32>(1.0);
    var t_prev = 0.0;
    for (var k = 0u; k < AERIAL_SIZE; k = k + 1u) {
        let w = (f32(k) + 0.5) / f32(AERIAL_SIZE);
        let t = atmo.misc.y * w * w;
        state = atmo_segment(origin, dir, t_prev, t, AERIAL_STEPS, state);
        let mean_t = (state.t.x + state.t.y + state.t.z) / 3.0;
        textureStore(
            out_vol,
            vec3<i32>(vec2<i32>(id.xy), i32(k)),
            vec4<f32>(min(state.l, vec3<f32>(atmo.disc.x)), mean_t),
        );
        t_prev = t;
    }
}
"#;

/// The structs and fog functions the analytic and the atmosphere sky passes share.
pub(crate) const ENV_PARAMS_WGSL: &str = r#"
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
    // Fog far distance in metres, debug view (0 off, 1 fog media, 2 fog in-scatter,
    // 3 atmosphere LUTs), the most optical depth the distance haze reaches, unused.
    extra: vec4<f32>,
    // The analytic sky's gradient (`SkyGradient`): zenith rgb and 1 when on; horizon rgb and
    // the sun-side power; the sun-side horizon rgb and the falloff.
    grad_zenith: vec4<f32>,
    grad_horizon: vec4<f32>,
    grad_sun: vec4<f32>,
    // Height fog measured from the camera (1) or the world (0), distance haze density,
    // distance haze start in metres, the sine of the elevation where haze over the sky ends.
    fog2: vec4<f32>,
};
"#;

pub(crate) const ENV_FOG_WGSL: &str = r#"
fn log_profile(u: f32) -> f32 {
    return sign(u) * log(1.0 + abs(u));
}

fn fog_depth(eye_y: f32, dir_y: f32, distance: f32) -> f32 {
    let density = max(params.fog.x, 0.0);
    // Measured from the camera, the layer is at the eye plus the height.
    let u0 = eye_y - (params.fog.y + params.fog2.x * eye_y);
    let rise = dir_y * distance;
    if (abs(rise) < 1e-3) {
        let mid = u0 + rise * 0.5;
        return density / (1.0 + abs(mid)) * distance;
    }
    return density * (log_profile(u0 + rise) - log_profile(u0)) / dir_y;
}

// Distance haze (`DistanceFog`), not limited by the fog's far distance. Over the sky it is the
// haze at the sky distance, faded by elevation from all of it at the horizon to none at
// `fog2.w` (a sine) and above, mirroring `DistanceFog::sky_optical_depth`.
fn haze_depth(distance: f32, dir_y: f32, sky: bool) -> f32 {
    var d = min(params.fog2.y * max(distance - params.fog2.z, 0.0), params.extra.z);
    if (sky) {
        let t = clamp(dir_y / max(params.fog2.w, 1e-4), 0.0, 1.0);
        d = d * (1.0 - t * t * (3.0 - 2.0 * t));
    }
    return d;
}
"#;

const COMPOSITE_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var<uniform> params: EnvParams;
@group(1) @binding(2) var<uniform> atmo: Atmosphere;
@group(1) @binding(3) var<uniform> env_view: EnvView;
@group(1) @binding(4) var t_lut: texture_2d<f32>;
@group(1) @binding(5) var ms_lut: texture_2d<f32>;
@group(1) @binding(6) var sky_lut: texture_2d<f32>;
@group(1) @binding(7) var aerial_tex: texture_3d<f32>;
@group(1) @binding(8) var lut_samp: sampler;
@group(1) @binding(9) var fog_share_tex: texture_2d<f32>;
"#;

/// The sky's light without the discs, which the sky pass and the sky light capture share:
/// the scattering from the sky-view table and, below the horizon, the lit ground. It needs
/// `atmo`, `env_view`, `ms_lut`, `sky_lut` and `lut_samp`.
pub(crate) const SKY_LIGHT_WGSL: &str = r#"
fn atmo_multi_ground(mu: f32) -> vec3<f32> {
    let uv = vec2<f32>(
        atmo_unit_to_coord(clamp(mu * 0.5 + 0.5, 0.0, 1.0), MULTI_SIZE),
        atmo_unit_to_coord(0.0, MULTI_SIZE),
    );
    return textureSampleLevel(ms_lut, lut_samp, uv, 0.0).rgb;
}

fn atmo_sky(d: vec3<f32>) -> vec4<f32> {
    let uv = atmo_sky_view_uv(
        env_view.eye.y,
        env_view.eye.z,
        env_view.lut_x.xyz,
        env_view.lut_z.xyz,
        d,
    );
    return textureSampleLevel(sky_lut, lut_samp, uv, 0.0);
}

// Scales a colour so no channel passes the limit, keeping its hue.
fn atmo_limit(c: vec3<f32>) -> vec3<f32> {
    let top = max(c.x, max(c.y, c.z));
    if (top > atmo.disc.x) {
        return c * (atmo.disc.x / top);
    }
    return c;
}

fn atmo_ground_light(up: vec3<f32>, to_light: vec3<f32>, lux: vec3<f32>) -> vec3<f32> {
    let mu = dot(up, to_light);
    var direct = vec3<f32>(0.0);
    if (mu > 0.0) {
        direct = atmo_transmittance(atmo.planet.x, mu) * mu / ATMO_PI;
    }
    return lux * atmo.albedo.rgb * (direct + atmo_multi_ground(mu));
}

fn atmo_sky_light(d: vec3<f32>) -> vec3<f32> {
    let r = env_view.eye.y;
    let sky = atmo_sky(d);
    if (atmo_eye_hits_ground(r, env_view.eye.z, d.y)) {
        let reach = atmo_eye_dist_ground(r, env_view.eye.z, d.y);
        let up = normalize(vec3<f32>(0.0, r, 0.0) + d * reach);
        let lit = atmo_ground_light(up, atmo.sun_dir.xyz, atmo.sun_lux.rgb)
            + atmo_ground_light(up, atmo.moon_dir.xyz, atmo.moon_lux.rgb);
        return atmo_limit(sky.rgb + lit * sky.a);
    }
    return sky.rgb;
}
"#;

const COMPOSITE_MAIN_WGSL: &str = r#"
fn atmo_sky_pixel(d: vec3<f32>) -> vec3<f32> {
    let r = env_view.eye.y;
    if (atmo_eye_hits_ground(r, env_view.eye.z, d.y)) {
        return atmo_sky_light(d);
    }
    var out = atmo_sky(d).rgb;
    let view_t = atmo_transmittance(r, d.y);
    let s = atmo.sun_dir.xyz;
    let sr = max(atmo.sun_dir.w, 1e-4);
    let sin_s = length(cross(d, s));
    if (params.flags.z > 0.5 && dot(d, s) > 0.0 && sin_s < sin(sr)) {
        let x = sin_s / sin(sr);
        let u = atmo.disc.w;
        let limb = (1.0 - u * (1.0 - sqrt(max(1.0 - x * x, 0.0)))) / (1.0 - u / 3.0);
        out = out + atmo_limit(atmo.sun_lux.rgb * (limb / (ATMO_PI * sr * sr)) * view_t);
    }
    let m = atmo.moon_dir.xyz;
    let mr = atmo.moon_dir.w;
    let sin_m = length(cross(d, m));
    if (mr > 0.0 && dot(d, m) > 0.0 && sin_m < sin(mr)) {
        // The point of the moon's sphere this ray meets, and its normal toward the eye.
        let across = (d - m * dot(d, m)) / sin(mr);
        let x2 = min(dot(across, across), 1.0);
        let normal = across - m * sqrt(1.0 - x2);
        let nits = atmo.disc.y * max(dot(normal, s), 0.0) + atmo.disc.z;
        out = out + atmo.moon_color.rgb * nits * view_t;
    }
    return atmo_limit(out);
}

// The fog's colour: the sky a little above the horizon in the view's azimuth.
fn atmo_fog_color(d: vec3<f32>) -> vec3<f32> {
    var flat = vec3<f32>(d.x, 0.0, d.z);
    if (length(flat) < 1e-6) {
        flat = vec3<f32>(0.0, 0.0, -1.0);
    }
    flat = normalize(flat);
    let level = normalize(vec3<f32>(flat.x, 0.03, flat.z));
    return atmo_sky(level).rgb * max(params.fog.z, 0.0);
}

// Scattered light (rgb) and the share of the surface's light that arrives (a) over a distance.
fn atmo_aerial(uv: vec2<f32>, distance_km: f32) -> vec4<f32> {
    let w = sqrt(clamp(distance_km / atmo.misc.y, 0.0, 1.0));
    let half_slice = 0.5 / f32(AERIAL_SIZE);
    let s = textureSampleLevel(aerial_tex, lut_samp, vec3<f32>(uv, max(w, half_slice)), 0.0);
    // Before the first slice's centre the volume fades to nothing at the eye.
    let k = clamp(w / half_slice, 0.0, 1.0);
    return vec4<f32>(s.rgb * k, 1.0 - k * (1.0 - s.a));
}

// The three tables side by side: the sky view over the transmittance and the multi-scattering.
fn atmo_debug(uv: vec2<f32>) -> vec3<f32> {
    if (uv.y < 0.5) {
        return textureSampleLevel(sky_lut, lut_samp, vec2<f32>(uv.x, uv.y * 2.0), 0.0).rgb;
    }
    let v = uv.y * 2.0 - 1.0;
    if (uv.x < 0.5) {
        return textureSampleLevel(t_lut, lut_samp, vec2<f32>(uv.x * 2.0, v), 0.0).rgb * 10000.0;
    }
    return textureSampleLevel(ms_lut, lut_samp, vec2<f32>(uv.x * 2.0 - 1.0, v), 0.0).rgb
        * atmo.sun_lux.rgb;
}

@fragment
fn fs_env_atmo(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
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
    var surface_m = params.fog.w;
    if (!sky_px) {
        let w = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
        surface_m = length(w.xyz / w.w - u_view.camera_pos.xyz);
    }
    // Fog stops accumulating at the far distance.
    var f = 0.0;
    if (fog_on) {
        f = 1.0 - exp(-(fog_depth(eye_y, dir.y, min(surface_m, params.extra.x))
            + haze_depth(surface_m, dir.y, sky_px)));
    }
    if (params.extra.y > 3.5) {
        // The cloud density view (ENV-25) draws over black.
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    if (params.extra.y > 2.5) {
        return vec4<f32>(atmo_debug(uv), 1.0);
    }
    if (params.extra.y > 1.5) {
        return vec4<f32>(atmo_fog_color(dir), 1.0);
    }
    if (params.extra.y > 0.5) {
        return vec4<f32>(f, f, f, 1.0);
    }
    if (sky_px) {
        if (params.flags.x < 0.5) {
            discard;
        }
        return vec4<f32>(mix(atmo_sky_pixel(dir), atmo_fog_color(dir), f), 1.0);
    }
    var ap = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if (atmo.misc.w > 0.5) {
        ap = atmo_aerial(uv, surface_m * 0.001);
    }
    // Premultiplied: the air's light, then the fog's, over what is left of the surface's.
    let keep = ap.a * (1.0 - f);
    return vec4<f32>(ap.rgb * (1.0 - f) + atmo_fog_color(dir) * f, 1.0 - keep) * fog_share(p);
}
"#;

const CAPTURE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> atmo: Atmosphere;
@group(0) @binding(1) var<uniform> env_view: EnvView;
@group(0) @binding(2) var t_lut: texture_2d<f32>;
@group(0) @binding(3) var ms_lut: texture_2d<f32>;
@group(0) @binding(4) var sky_lut: texture_2d<f32>;
@group(0) @binding(5) var lut_samp: sampler;
@group(0) @binding(6) var<storage, read_write> sums: array<vec4<f32>>;
// ENV-22: the cloudy sky table, read in place of the sky while x is not 0.
@group(0) @binding(7) var cloud_sky: texture_2d<f32>;
@group(0) @binding(8) var<uniform> cloud_sky_on: vec4<u32>;
"#;

/// One invocation a direction of the capture's set: the sky's light there times the nine SH
/// basis functions, summed per workgroup in shared memory; each workgroup writes nine RGB
/// partial sums of the clear sky, then nine of the sky the capture hands lighting (the cloudy
/// sky table while clouds draw, ENV-22; else the clear sky again). The CPU adds the workgroups
/// and weighs by 4π / n.
const CAPTURE_MAIN_WGSL: &str = r#"
var<workgroup> part: array<vec4<f32>, 576>;

fn capture_dir(i: u32) -> vec3<f32> {
    let y = 1.0 - (2.0 * f32(i) + 1.0) / f32(CAPTURE_DIRECTIONS);
    let ring = sqrt(max(1.0 - y * y, 0.0));
    let phi = fract(f32(i) * CAPTURE_GOLDEN_TURN) * 2.0 * ATMO_PI;
    return vec3<f32>(ring * cos(phi), y, ring * sin(phi));
}

@compute @workgroup_size(64, 1, 1)
fn cs_sky_capture(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    let clouds_on = cloud_sky_on.x != 0u;
    let d = capture_dir(id.x);
    let l = atmo_sky_light(d);
    var lit = l;
    if (clouds_on) {
        lit = cloud_sky_read(d).rgb;
    }
    var y = array<f32, 9>(
        0.2820948,
        0.4886025 * d.y,
        0.4886025 * d.z,
        0.4886025 * d.x,
        1.0925484 * d.x * d.y,
        1.0925484 * d.y * d.z,
        0.31539157 * (3.0 * d.z * d.z - 1.0),
        1.0925484 * d.x * d.z,
        0.5462742 * (d.x * d.x - d.y * d.y),
    );
    for (var half = 0u; half < 2u; half = half + 1u) {
        var c = l;
        if (half == 1u) {
            c = lit;
        }
        for (var k = 0u; k < 9u; k = k + 1u) {
            part[li * 9u + k] = vec4<f32>(c * y[k], 0.0);
        }
        workgroupBarrier();
        var stride = 32u;
        loop {
            if (stride == 0u) {
                break;
            }
            if (li < stride) {
                for (var k = 0u; k < 9u; k = k + 1u) {
                    part[li * 9u + k] = part[li * 9u + k] + part[(li + stride) * 9u + k];
                }
            }
            workgroupBarrier();
            stride = stride / 2u;
        }
        if (li < 9u) {
            sums[(group.x * 2u + half) * 9u + li] = part[li];
        }
        workgroupBarrier();
    }
}
"#;

const CUBEMAP_WGSL: &str = r#"
struct CubeTarget {
    // Face (0 to 5: +X, -X, +Y, -Y, +Z, -Z), mip, texels across.
    face: u32,
    mip: u32,
    size: u32,
    // GGX roughness the mip is prefiltered for.
    roughness: f32,
    // ENV-22: the cloudy sky table is read in place of the sky while x is not 0.
    clouds: vec4<u32>,
};
@group(0) @binding(0) var<uniform> atmo: Atmosphere;
@group(0) @binding(1) var<uniform> env_view: EnvView;
@group(0) @binding(2) var t_lut: texture_2d<f32>;
@group(0) @binding(3) var ms_lut: texture_2d<f32>;
@group(0) @binding(4) var sky_lut: texture_2d<f32>;
@group(0) @binding(5) var lut_samp: sampler;
@group(0) @binding(6) var<uniform> cube: CubeTarget;
@group(0) @binding(7) var cube_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var cloud_sky: texture_2d<f32>;
"#;

/// One invocation a texel of one mip of one face of the sky cubemap: `capture::prefilter_sky`
/// of `atmo_sky_light`, term for term (mip 0 is the sky itself).
const CUBEMAP_MAIN_WGSL: &str = r#"
// `capture::cube_face_direction`.
fn cube_face_dir(face: u32, u: f32, v: f32) -> vec3<f32> {
    let s = 2.0 * u - 1.0;
    let t = 2.0 * v - 1.0;
    var d = vec3<f32>(-s, -t, -1.0);
    switch face {
        case 0u: { d = vec3<f32>(1.0, -t, -s); }
        case 1u: { d = vec3<f32>(-1.0, -t, s); }
        case 2u: { d = vec3<f32>(s, 1.0, t); }
        case 3u: { d = vec3<f32>(s, -1.0, -t); }
        case 4u: { d = vec3<f32>(s, -t, 1.0); }
        default: {}
    }
    return normalize(d);
}

// `capture::ggx_half_vector`.
fn cube_ggx_half(i: u32, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let xi = vec2<f32>(f32(i) / f32(PREFILTER_SAMPLES), f32(reverseBits(i)) * 2.3283064e-10);
    let a = roughness * roughness;
    let phi = 2.0 * ATMO_PI * xi.x;
    let cos_t = sqrt(max((1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y), 0.0));
    let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
    var up = vec3<f32>(1.0, 0.0, 0.0);
    if (abs(n.z) < 0.999) {
        up = vec3<f32>(0.0, 0.0, 1.0);
    }
    let tx = normalize(cross(up, n));
    let ty = cross(n, tx);
    return normalize(tx * (sin_t * cos(phi)) + ty * (sin_t * sin(phi)) + n * cos_t);
}

// The sky the cube shows: the cloudy sky table while clouds draw (ENV-22), else the sky.
fn cube_sky(d: vec3<f32>, clouds_on: bool) -> vec3<f32> {
    if (clouds_on) {
        return cloud_sky_read(d).rgb;
    }
    return atmo_sky_light(d);
}

@compute @workgroup_size(8, 8, 1)
fn cs_sky_cubemap(@builtin(global_invocation_id) id: vec3<u32>) {
    let clouds_on = cube.clouds.x != 0u;
    if (id.x >= cube.size || id.y >= cube.size) {
        return;
    }
    let size = f32(cube.size);
    let n = cube_face_dir(cube.face, (f32(id.x) + 0.5) / size, (f32(id.y) + 0.5) / size);
    var c = vec3<f32>(0.0);
    if (cube.roughness <= 0.0) {
        c = cube_sky(n, clouds_on);
    } else {
        var weight = 0.0;
        for (var i = 0u; i < PREFILTER_SAMPLES; i = i + 1u) {
            let h = cube_ggx_half(i, n, cube.roughness);
            let l = h * (2.0 * dot(n, h)) - n;
            let nl = dot(n, l);
            if (nl > 0.0) {
                c = c + cube_sky(normalize(l), clouds_on) * nl;
                weight = weight + nl;
            }
        }
        if (weight > 0.0) {
            c = c / weight;
        } else {
            c = cube_sky(n, clouds_on);
        }
    }
    textureStore(cube_out, vec2<i32>(id.xy), vec4<f32>(c, 1.0));
}
"#;

/// Bytes between the sky cubemap's per-mip targets in [`AtmosphereGpu::cube_targets`]: a
/// uniform offset every adapter accepts.
pub(crate) const CUBE_TARGET_STRIDE: u64 = 256;

/// Bytes of one mip's `CubeTarget`.
pub(crate) const CUBE_TARGET_BYTES: u64 = 32;

/// The per-mip targets of one face of the sky cubemap, as `CubeTarget` reads them; `clouds`:
/// read the cloudy sky table (ENV-22).
pub(crate) fn cube_target_bytes(face: u32, clouds: bool) -> Vec<u8> {
    let mut out = vec![0u8; (CUBE_TARGET_STRIDE * u64::from(SKY_CUBEMAP_MIPS)) as usize];
    for mip in 0..SKY_CUBEMAP_MIPS {
        let at = (CUBE_TARGET_STRIDE * u64::from(mip)) as usize;
        out[at..at + 4].copy_from_slice(&face.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&mip.to_le_bytes());
        out[at + 8..at + 12].copy_from_slice(&cube_mip_size(mip).to_le_bytes());
        out[at + 12..at + 16].copy_from_slice(&cube_mip_roughness(mip).to_le_bytes());
        out[at + 16..at + 20].copy_from_slice(&u32::from(clouds).to_le_bytes());
    }
    out
}

const STARS_WGSL: &str = r#"
struct StarRecord {
    // Unit direction in the equatorial frame.
    dir: vec4<f32>,
    // Linear colour times illuminance in lux.
    lux: vec4<f32>,
};
@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var<uniform> params: EnvParams;
@group(1) @binding(2) var<uniform> atmo: Atmosphere;
@group(1) @binding(3) var<uniform> env_view: EnvView;
@group(1) @binding(4) var t_lut: texture_2d<f32>;
@group(1) @binding(5) var lut_samp: sampler;
@group(1) @binding(6) var<storage, read> stars: array<StarRecord>;
"#;

const STARS_MAIN_WGSL: &str = r#"
struct StarOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local: vec2<f32>,
};

@vertex
fn vs_star(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> StarOut {
    var out: StarOut;
    // Off the clip volume until the star is known to show.
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.color = vec3<f32>(0.0);
    out.local = vec2<f32>(0.0);
    let s = stars[ii];
    let d = normalize(
        atmo.star_x.xyz * s.dir.x + atmo.star_y.xyz * s.dir.y + atmo.star_z.xyz * s.dir.z,
    );
    let r = env_view.eye.y;
    if (atmo_eye_hits_ground(r, env_view.eye.z, d.y)) {
        return out;
    }
    let far = 100.0;
    let clip = u_view.view_proj * vec4<f32>(u_view.camera_pos.xyz + d * far, 1.0);
    if (clip.w <= 1e-3) {
        return out;
    }
    var corners = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
    let corner = corners[vi];
    let c = vec2<f32>(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - vec2<f32>(1.0);
    // A quad two pixels across; the fragment's tent weights sum to one over pixel centres.
    out.pos = vec4<f32>(clip.xy / clip.w + c * 2.0 * u_view.viewport.zw, 0.5, 1.0);
    out.local = c;
    // The solid angle of a pixel where the star is: the centre's, less by cos^3 off axis.
    let cos_v = clamp(clip.w / far, 1e-3, 1.0);
    let pixel_sr = (2.0 * u_view.viewport.z / u_view.proj[0][0])
        * (2.0 * u_view.viewport.w / u_view.proj[1][1]) * cos_v * cos_v * cos_v;
    var f = 0.0;
    if (params.flags.y > 0.5) {
        f = 1.0 - exp(-(fog_depth(env_view.eye.x, d.y, min(params.fog.w, params.extra.x))
            + haze_depth(params.fog.w, d.y, true)));
    }
    out.color = s.lux.rgb * atmo.misc.z * atmo_transmittance(r, d.y) * (1.0 - f) / pixel_sr;
    return out;
}

@fragment
fn fs_star(in: StarOut) -> @location(0) vec4<f32> {
    if (textureLoad(depth_tex, vec2<i32>(in.pos.xy), 0) > 0.0) {
        discard;
    }
    let w = max(1.0 - abs(in.local.x), 0.0) * max(1.0 - abs(in.local.y), 0.0);
    return vec4<f32>(in.color * w, 0.0);
}
"#;

/// The sizes and step counts the shaders share with [`crate::atmosphere`], as WGSL constants.
pub(crate) fn constants() -> String {
    use crate::atmosphere as a;
    format!(
        "const TRANSMITTANCE_W: f32 = {}.0;\nconst TRANSMITTANCE_H: f32 = {}.0;\n\
         const MULTI_SIZE: f32 = {}.0;\nconst SKY_VIEW_W: f32 = {}.0;\nconst SKY_VIEW_H: f32 = {}.0;\n\
         const AERIAL_SIZE: u32 = {}u;\nconst TRANSMITTANCE_STEPS: u32 = {}u;\n\
         const MULTI_SQRT_DIRECTIONS: u32 = {}u;\nconst MULTI_STEPS: u32 = {}u;\n\
         const AERIAL_STEPS: u32 = {}u;\nconst ALTITUDE_MARGIN: f32 = {:?};\n",
        TRANSMITTANCE_LUT_SIZE[0],
        TRANSMITTANCE_LUT_SIZE[1],
        MULTI_SCATTER_LUT_SIZE[0],
        SKY_VIEW_LUT_SIZE[0],
        SKY_VIEW_LUT_SIZE[1],
        AERIAL_VOLUME_SIZE[0],
        a::TRANSMITTANCE_STEPS,
        a::MULTI_SCATTER_SQRT_DIRECTIONS,
        a::MULTI_SCATTER_STEPS,
        a::AERIAL_STEPS_PER_SLICE,
        a::ALTITUDE_MARGIN_KM,
    )
}

const LINEAR: BindingType = BindingType::Sampler(SamplerKind::Filtering);
const UNIFORM: BindingType = BindingType::UniformBuffer;
const TEXTURE_3D: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

fn storage(dimension: ViewDimension) -> BindingType {
    BindingType::StorageTexture {
        format: LUT_FORMAT,
        access: StorageAccess::WriteOnly,
        dimension,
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

fn lut_texture(device: &Device, label: &str, size: [u32; 3]) -> Result<Texture, RenderError> {
    let mut desc = TextureDesc::d2(
        label,
        size[0],
        size[1],
        LUT_FORMAT,
        TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
    );
    if size[2] > 1 {
        desc.dimension = TextureDimension::D3;
        desc.extent = size;
    }
    Ok(device.create_texture(&desc)?)
}

/// A view's sky-view table and aerial-perspective volume.
pub(crate) fn view_textures(device: &Device, view: u32) -> Result<(Texture, Texture), RenderError> {
    let [w, h] = SKY_VIEW_LUT_SIZE;
    Ok((
        lut_texture(device, &format!("env.sky_view{view}"), [w, h, 1])?,
        lut_texture(device, &format!("env.aerial{view}"), AERIAL_VOLUME_SIZE)?,
    ))
}

/// Bytes of the capture's partial sums: two sets of nine `vec4<f32>` for each workgroup (the
/// clear sky, then the sky lighting takes).
pub(crate) const CAPTURE_SUMS_BYTES: u64 = SKY_CAPTURE_GROUPS as u64 * 2 * 9 * 16;

/// The capture's partial sums as read back, added up into SH: the clear sky and the sky
/// lighting takes (the cloudy sky table while clouds draw, ENV-22; else the clear sky).
pub(crate) fn capture_from_sums(bytes: &[u8]) -> Option<(SkySh, SkySh)> {
    if bytes.len() as u64 != CAPTURE_SUMS_BYTES {
        return None;
    }
    let floats: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let mut sums = [[[0.0f64; 3]; 9]; 2];
    for group in floats.as_chunks::<72>().0 {
        for (set, sums) in sums.iter_mut().enumerate() {
            for (k, sum) in sums.iter_mut().enumerate() {
                for c in 0..3 {
                    sum[c] += f64::from(group[set * 36 + k * 4 + c]);
                }
            }
        }
    }
    let weight = 4.0 * std::f64::consts::PI / f64::from(SKY_CAPTURE_DIRECTIONS);
    let [clear, lit] = sums.map(|set| set.map(|sum| sum.map(|v| (v * weight) as f32)));
    [clear, lit]
        .iter()
        .flatten()
        .flatten()
        .all(|v| v.is_finite())
        .then_some((
            SkySh {
                coefficients: clear,
            },
            SkySh { coefficients: lit },
        ))
}

/// What every atmosphere pass shares.
pub(crate) struct AtmosphereGpu {
    pub uniform: Buffer,
    pub sampler: Sampler,
    pub transmittance: Texture,
    pub multi_scatter: Texture,
    transmittance_pipeline: PipelineHandle,
    transmittance_layout: BindGroupLayout,
    multi_pipeline: PipelineHandle,
    multi_layout: BindGroupLayout,
    pub sky_view_pipeline: PipelineHandle,
    pub sky_view_layout: BindGroupLayout,
    pub aerial_pipeline: PipelineHandle,
    pub aerial_layout: BindGroupLayout,
    pub composite_pipeline: PipelineHandle,
    pub composite_layout: BindGroupLayout,
    pub stars_pipeline: PipelineHandle,
    pub stars_layout: BindGroupLayout,
    pub capture_pipeline: PipelineHandle,
    pub capture_layout: BindGroupLayout,
    /// The capture's partial sums: nine `vec4`s a workgroup.
    pub capture_sums: Buffer,
    pub cubemap_pipeline: PipelineHandle,
    pub cubemap_layout: BindGroupLayout,
    /// The sky cubemap: six layers of [`SKY_CUBEMAP_SIZE`]², [`SKY_CUBEMAP_MIPS`] mips.
    pub cubemap: Texture,
    /// A 2D view of each face's mips, face-major (`face * mips + mip`), for storage writes.
    pub cube_views: Vec<TextureView>,
    /// One face's per-mip `CubeTarget`s, [`CUBE_TARGET_STRIDE`] apart.
    pub cube_targets: Buffer,
    /// The capture's switch for the cloudy sky table (ENV-22): one `vec4<u32>`.
    pub capture_clouds: Buffer,
    /// A 1 × 1 stand-in for the cloudy sky table while no clouds draw.
    pub no_cloud_sky: Texture,
    /// The star buffer and how many stars it holds.
    pub stars: Option<(Buffer, u32)>,
    /// The medium the two tables hold.
    baked: Option<AtmosphereParams>,
    /// Counts bakes of the medium, so views know their sky-view table is stale.
    pub generation: u64,
}

impl AtmosphereGpu {
    /// Frees its tables, cubemap and its views, stars and buffers (REND-55).
    pub(crate) fn destroy(self, device: &Device) {
        for view in self.cube_views {
            device.destroy_texture_view(view);
        }
        for texture in [
            self.transmittance,
            self.multi_scatter,
            self.cubemap,
            self.no_cloud_sky,
        ] {
            device.destroy_texture(texture);
        }
        for buffer in [
            self.uniform,
            self.capture_sums,
            self.cube_targets,
            self.capture_clouds,
        ] {
            device.destroy_buffer(buffer);
        }
        if let Some((stars, _)) = self.stars {
            device.destroy_buffer(stars);
        }
        device.destroy_sampler(self.sampler);
    }
}

impl AtmosphereGpu {
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let device = ctx.device;
        let comp = ShaderStages::COMPUTE;
        let consts = constants();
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

        let transmittance_layout = layout(
            device,
            "env.transmittance",
            comp,
            &[UNIFORM, storage(ViewDimension::D2)],
        )?;
        let transmittance_pipeline = compute(
            "env.transmittance",
            &format!("{consts}{ATMO_CORE_WGSL}{TRANSMITTANCE_WGSL}"),
            "cs_transmittance",
            vec![transmittance_layout],
        )?;

        let multi_layout = layout(
            device,
            "env.multi_scatter",
            comp,
            &[
                UNIFORM,
                BindingType::TEXTURE_2D,
                LINEAR,
                storage(ViewDimension::D2),
            ],
        )?;
        let multi_pipeline = compute(
            "env.multi_scatter",
            &format!(
                "{consts}{ATMO_CORE_WGSL}{MULTI_SCATTER_WGSL}{ATMO_TRANSMITTANCE_WGSL}\
                 {MULTI_SCATTER_MAIN_WGSL}"
            ),
            "cs_multi_scatter",
            vec![multi_layout],
        )?;

        let sky_view_layout = layout(
            device,
            "env.sky_view",
            comp,
            &[
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                LINEAR,
                storage(ViewDimension::D2),
            ],
        )?;
        let sky_view_pipeline = compute(
            "env.sky_view",
            &format!(
                "{consts}{ATMO_CORE_WGSL}{SKY_VIEW_WGSL}{ATMO_TRANSMITTANCE_WGSL}\
                 {ATMO_SCATTER_WGSL}{SKY_VIEW_MAIN_WGSL}"
            ),
            "cs_sky_view",
            vec![sky_view_layout],
        )?;

        let aerial_layout = layout(
            device,
            "env.aerial",
            comp,
            &[
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                LINEAR,
                storage(ViewDimension::D3),
            ],
        )?;
        let aerial_pipeline = compute(
            "env.aerial",
            &format!(
                "{VIEW_WGSL}{consts}{ATMO_CORE_WGSL}{AERIAL_WGSL}{ATMO_TRANSMITTANCE_WGSL}\
                 {ATMO_SCATTER_WGSL}{AERIAL_MAIN_WGSL}"
            ),
            "cs_aerial",
            vec![ctx.view_layout, aerial_layout],
        )?;

        let composite_layout = layout(
            device,
            "env.sky_atmosphere",
            ShaderStages::FRAGMENT,
            &[
                BindingType::DEPTH_2D,
                UNIFORM,
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                TEXTURE_3D,
                LINEAR,
                BindingType::TEXTURE_2D_UNFILTERED,
            ],
        )?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{consts}{ENV_PARAMS_WGSL}{ATMO_CORE_WGSL}{COMPOSITE_WGSL}\
             {FOG_SHARE_WGSL}{ENV_FOG_WGSL}{ATMO_TRANSMITTANCE_WGSL}{SKY_LIGHT_WGSL}{COMPOSITE_MAIN_WGSL}"
        );
        let mut desc = GraphicsPipelineDesc::new(
            "env.sky_atmosphere",
            ctx.shaders.stage(&source, "vs_fullscreen"),
        );
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_env_atmo"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, composite_layout];
        let composite_pipeline =
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let capture_layout = layout(
            device,
            "env.sky_capture",
            comp,
            &[
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                LINEAR,
                BindingType::STORAGE_RW,
                BindingType::TEXTURE_2D_UNFILTERED,
                UNIFORM,
            ],
        )?;
        let capture_consts = format!(
            "const CAPTURE_DIRECTIONS: u32 = {}u;\nconst CAPTURE_GOLDEN_TURN: f32 = {:?};\n",
            SKY_CAPTURE_DIRECTIONS, GOLDEN_TURN,
        );
        let capture_pipeline = compute(
            "env.sky_capture",
            &format!(
                "{consts}{capture_consts}{ATMO_CORE_WGSL}{CAPTURE_WGSL}{ATMO_TRANSMITTANCE_WGSL}\
                 {SKY_LIGHT_WGSL}{}{CAPTURE_MAIN_WGSL}",
                cloud_sky_map_wgsl(true)
            ),
            "cs_sky_capture",
            vec![capture_layout],
        )?;

        let cubemap_layout = layout(
            device,
            "env.sky_cubemap",
            comp,
            &[
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                LINEAR,
                UNIFORM,
                storage(ViewDimension::D2),
                BindingType::TEXTURE_2D_UNFILTERED,
            ],
        )?;
        let cubemap_consts = format!("const PREFILTER_SAMPLES: u32 = {SKY_PREFILTER_SAMPLES}u;\n");
        let cubemap_pipeline = compute(
            "env.sky_cubemap",
            &format!(
                "{consts}{cubemap_consts}{ATMO_CORE_WGSL}{CUBEMAP_WGSL}{ATMO_TRANSMITTANCE_WGSL}\
                 {SKY_LIGHT_WGSL}{}{CUBEMAP_MAIN_WGSL}",
                cloud_sky_map_wgsl(true)
            ),
            "cs_sky_cubemap",
            vec![cubemap_layout],
        )?;
        let mut cube_desc = TextureDesc::d2(
            "env.sky_cubemap",
            SKY_CUBEMAP_SIZE,
            SKY_CUBEMAP_SIZE,
            LUT_FORMAT,
            TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
        )
        .with_mips(SKY_CUBEMAP_MIPS as u16);
        cube_desc.dimension = TextureDimension::Cube;
        cube_desc.array_layers = 6;
        let cubemap = device.create_texture(&cube_desc)?;
        let mut cube_views = Vec::with_capacity(6 * SKY_CUBEMAP_MIPS as usize);
        for face in 0..6 {
            for mip in 0..SKY_CUBEMAP_MIPS {
                cube_views.push(
                    device.create_texture_view(cubemap, &TextureViewDesc::single(mip, face))?,
                );
            }
        }

        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let stars_layout = layout(
            device,
            "env.stars",
            stages,
            &[
                BindingType::DEPTH_2D,
                UNIFORM,
                UNIFORM,
                UNIFORM,
                BindingType::TEXTURE_2D,
                LINEAR,
                BindingType::STORAGE_READ,
            ],
        )?;
        let source = format!(
            "{VIEW_WGSL}{consts}{ENV_PARAMS_WGSL}{ATMO_CORE_WGSL}{STARS_WGSL}{ENV_FOG_WGSL}\
             {ATMO_TRANSMITTANCE_WGSL}{STARS_MAIN_WGSL}"
        );
        let mut desc =
            GraphicsPipelineDesc::new("env.stars", ctx.shaders.stage(&source, "vs_star"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_star"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Additive,
        )];
        desc.layouts = vec![ctx.view_layout, stars_layout];
        let stars_pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let [tw, th] = TRANSMITTANCE_LUT_SIZE;
        let [mw, mh] = MULTI_SCATTER_LUT_SIZE;
        Ok(Self {
            uniform: device.create_buffer(&BufferDesc::new(
                "env.atmosphere",
                ATMOSPHERE_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            sampler: device.create_sampler(&SamplerDesc::linear("env.lut"))?,
            transmittance: lut_texture(device, "env.transmittance", [tw, th, 1])?,
            multi_scatter: lut_texture(device, "env.multi_scatter", [mw, mh, 1])?,
            transmittance_pipeline,
            transmittance_layout,
            multi_pipeline,
            multi_layout,
            sky_view_pipeline,
            sky_view_layout,
            aerial_pipeline,
            aerial_layout,
            composite_pipeline,
            composite_layout,
            stars_pipeline,
            stars_layout,
            capture_pipeline,
            capture_layout,
            capture_sums: device.create_buffer(&BufferDesc::new(
                "env.sky_capture",
                CAPTURE_SUMS_BYTES,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            ))?,
            cubemap_pipeline,
            cubemap_layout,
            cubemap,
            cube_views,
            cube_targets: device.create_buffer(&BufferDesc::new(
                "env.sky_cubemap",
                CUBE_TARGET_STRIDE * u64::from(SKY_CUBEMAP_MIPS),
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            capture_clouds: device.create_buffer(&BufferDesc::new(
                "env.sky_capture_clouds",
                16,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            no_cloud_sky: device.create_texture(&TextureDesc::d2(
                "env.no_cloud_sky",
                1,
                1,
                crate::clouds_gpu::CLOUD_FORMAT,
                TextureUsage::SAMPLED,
            ))?,
            stars: None,
            baked: None,
            generation: 0,
        })
    }

    /// Writes the frame's uniform and bakes the two medium tables when the medium moved by
    /// more than [`REBAKE_RELATIVE`] since they were baked. True when it baked.
    pub fn update(
        &mut self,
        device: &Device,
        sky: &AtmosphereSky,
        inputs: &SkyInputs,
        frame: &FrameValues,
    ) -> Result<bool, RenderError> {
        let wanted = sky.params_for(inputs);
        let bake = self
            .baked
            .is_none_or(|baked| !baked.close_to(&wanted, REBAKE_RELATIVE));
        if bake {
            self.baked = Some(wanted);
            self.generation += 1;
        }
        let params = self.baked.unwrap_or(wanted);
        device.write_buffer(self.uniform, 0, &uniform_bytes(&params, sky, inputs, frame))?;
        if bake {
            let (t_pipeline, t_layout) = (self.transmittance_pipeline, self.transmittance_layout);
            let (m_pipeline, m_layout) = (self.multi_pipeline, self.multi_layout);
            let (uniform, sampler) = (self.uniform, self.sampler);
            let (transmittance, multi) = (self.transmittance, self.multi_scatter);
            device.submit_with("env.atmosphere_luts", |encoder| {
                encoder.begin_compute_pass(&ComputePassDesc::new("env.transmittance"));
                encoder.set_pipeline(t_pipeline);
                encoder.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "env.transmittance",
                        t_layout,
                        vec![
                            BindingResource::buffer(uniform),
                            BindingResource::Texture(transmittance),
                        ],
                    ),
                );
                let [w, h] = TRANSMITTANCE_LUT_SIZE;
                encoder.dispatch(w.div_ceil(8), h.div_ceil(8), 1);
                encoder.end_compute_pass();

                encoder.begin_compute_pass(&ComputePassDesc::new("env.multi_scatter"));
                encoder.set_pipeline(m_pipeline);
                encoder.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "env.multi_scatter",
                        m_layout,
                        vec![
                            BindingResource::buffer(uniform),
                            BindingResource::Texture(transmittance),
                            BindingResource::Sampler(sampler),
                            BindingResource::Texture(multi),
                        ],
                    ),
                );
                let [w, h] = MULTI_SCATTER_LUT_SIZE;
                encoder.dispatch(w.div_ceil(8), h.div_ceil(8), 1);
                encoder.end_compute_pass();
            });
        }
        Ok(bake)
    }

    /// The medium the tables hold.
    pub fn baked(&self) -> Option<AtmosphereParams> {
        self.baked
    }

    /// Uploads a catalogue. An empty one draws no stars.
    pub fn set_stars(&mut self, device: &Device, stars: &StarCatalogue) -> Result<(), RenderError> {
        if let Some((old, _)) = self.stars.take() {
            device.destroy_buffer(old);
        }
        if stars.is_empty() {
            return Ok(());
        }
        let bytes = stars.to_gpu();
        let buffer = device.create_buffer_init(
            &BufferDesc::new(
                "env.stars",
                bytes.len() as u64,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ),
            &bytes,
        )?;
        self.stars = Some((buffer, stars.len() as u32));
        Ok(())
    }
}

/// The settings a frame's uniform carries beside the sky itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameValues {
    pub sky_view_steps: u32,
    pub aerial_far_km: f32,
    pub aerial: bool,
    /// Clouds are drawn over the stars, so the cover no longer dims them (ENV-06).
    pub clouds: bool,
}

fn uniform_bytes(
    params: &AtmosphereParams,
    sky: &AtmosphereSky,
    inputs: &SkyInputs,
    frame: &FrameValues,
) -> Vec<u8> {
    let lights = sky.lights(inputs);
    let (sun, moon) = (lights[0], lights[1]);
    let basis = star_basis(inputs.celestial_pole, inputs.sidereal_angle_rad);
    // Without drawn clouds the cover hides its share of the stars; drawn clouds dim them by
    // what they let through instead.
    let hidden = if frame.clouds {
        0.0
    } else {
        inputs.cloud_cover.clamp(0.0, 1.0)
    };
    let stars = sky.star_brightness.max(0.0) * (1.0 - hidden);
    let moon_color = sky.moon_color.map(|c| c.max(0.0));
    let mut values: Vec<f32> = params.gpu_values().to_vec();
    values.extend_from_slice(&[
        sun.to_light.x,
        sun.to_light.y,
        sun.to_light.z,
        sky.sun_angular_radius_rad.max(1e-4),
        sun.illuminance[0],
        sun.illuminance[1],
        sun.illuminance[2],
        0.0,
        moon.to_light.x,
        moon.to_light.y,
        moon.to_light.z,
        if sky.moon_disc {
            sky.moon_angular_radius_rad.max(1e-4)
        } else {
            0.0
        },
        moon.illuminance[0],
        moon.illuminance[1],
        moon.illuminance[2],
        0.0,
        moon_color[0],
        moon_color[1],
        moon_color[2],
        0.0,
        frame.sky_view_steps as f32,
        frame.aerial_far_km,
        if stars.is_finite() { stars } else { 0.0 },
        if frame.aerial { 1.0 } else { 0.0 },
    ]);
    for axis in basis {
        values.extend_from_slice(&[axis.x, axis.y, axis.z, 0.0]);
    }
    values.extend_from_slice(&[
        SUN_DISC_MAX_NITS,
        sky.moon_disc_nits(),
        sky.earthshine_nits.max(0.0),
        sky.sun_limb_darkening.clamp(0.0, 1.0),
    ]);
    debug_assert_eq!(values.len() as u64 * 4, ATMOSPHERE_UNIFORM_BYTES);
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
