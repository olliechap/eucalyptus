//! The sea on the GPU (ENV-07): the queried surface drawn on a projected grid.
//!
//! Two passes a view, after lighting's resolve and before the sky, the fog and the clouds, so
//! all of them see the sea as a surface: `env.ocean_copy` keeps what lies under it (`scene.hdr`
//! and the depth), and `env.ocean` draws the grid over `scene.hdr`, `gbuffer.normal`,
//! `gbuffer.motion` and `gbuffer.depth`, blending the refracted scene in its shader.
//!
//! [`OCEAN_SURFACE_WGSL`] is `WaterQuery`'s function: height over world `(x, z)` by two Newton
//! steps, the water kernel's sine and cosine, and the same mix of two seas
//! (`ocean::twin` is its CPU copy). The waves come in a uniform buffer; the passes add no storage
//! buffer to the four the renderer's forward lighting binds.

use std::collections::HashMap;

use euc_env_water::{OceanSurface, MAX_WAVES};
use euc_lighting::{SkyCubemap, SUN};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_light_layout_entries, BufferRead, BuildContext, DebugView, ForwardLightReads,
    GraphTextureDesc, InsertionPoint, PassKind, PrepareContext, Projection, RenderError,
    RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, GBUFFER_DEPTH,
    GBUFFER_MOTION, GBUFFER_NORMAL, SCENE_HDR,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ColorTarget, DepthState, Device, Format, GraphicsPipelineDesc,
    IndexFormat, LoadOp, PipelineDesc, PipelineHandle, SampleKind, ShaderStages, StoreOp, Texture,
    TextureDesc, TextureDimension, TextureUsage, ViewDimension,
};

use crate::atmosphere_gpu::ENV_PARAMS_WGSL;
use crate::feature::ANALYTIC_SKY_WGSL;
use crate::ocean::{
    anchor, drawable, extent, grid, ocean_uniform, OceanLook, GRID_COLUMNS, GRID_ROWS,
    OCEAN_UNIFORM_BYTES,
};

/// Copies the lit scene and its depth for [`OCEAN_PASS`] to refract.
pub const OCEAN_COPY_PASS: &str = "env.ocean_copy";
/// Draws the sea.
pub const OCEAN_PASS: &str = "env.ocean";
const OCEAN_SCENE: &str = "env.ocean_scene";
const OCEAN_DEPTH: &str = "env.ocean_depth";

const INDEX_COUNT: u32 = 6 * GRID_ROWS * GRID_COLUMNS;

/// The uniform block and the surface over a point.
pub(crate) const OCEAN_SURFACE_WGSL: &str = r#"
struct OceanWave {
    // Wavenumber along world x and z, the phase at the anchor, the wavenumber.
    phase: vec4<f32>,
    // Direction along world x and z, amplitude, chop.
    shape: vec4<f32>,
};
struct OceanView {
    // The anchor on the grid's plane, from the scene origin.
    place: vec4<f32>,
    // From the plane, the level of the sea now and of the one it turns from; that one's share.
    level: vec4<f32>,
    // Waves now, waves of the sea it turns from, mips of the sky cubemap (0: the analytic sky).
    counts: vec4<u32>,
    // Absorption per metre, the surface's roughness.
    absorption: vec4<f32>,
    // Scattering per metre.
    scattering: vec4<f32>,
    // The grid's corners, homogeneous (x, z, w) from the anchor: near left, near right, far
    // left, far right.
    corners: array<vec4<f32>, 4>,
    // The sea now, then the one it turns from.
    waves: array<OceanWave, 64>,
};
@group(1) @binding(0) var<uniform> ocean: OceanView;

const OCEAN_SET: u32 = 32u;

struct OceanPoint {
    height: f32,
    normal: vec3<f32>,
    // The mean square slope of the waves too short for the samples.
    lost: f32,
};

// The water kernel's sine and cosine (`euc_env_water::kernel::sin_cos`): polynomials on a
// quarter turn, and the quadrant.
fn ocean_sin_cos(x: f32) -> vec2<f32> {
    let k = round(x * 0.63661977236);
    let r = (x - k * 1.5703125) - k * 4.838268e-4;
    let r2 = r * r;
    let r4 = r2 * r2;
    let r6 = r4 * r2;
    let sin_lo = r2 * -1.6666667e-1 + r4 * 8.333333e-3;
    let sin_hi = r6 * (r2 * 2.7557319e-6 - 1.984127e-4);
    let sin_r = r + r * (sin_lo + sin_hi);
    let cos_lo = r2 * -0.5 + r4 * 4.1666666e-2;
    let cos_hi = r6 * ((r2 * 2.4801587e-5 - 1.3888889e-3) + r4 * -2.755732e-7);
    let cos_r = 1.0 + (cos_lo + cos_hi);
    let q = i32(k);
    let swapped = select(vec2<f32>(sin_r, cos_r), vec2<f32>(cos_r, sin_r), (q & 1) != 0);
    let s = select(swapped.x, -swapped.x, (q & 2) != 0);
    let c = select(swapped.y, -swapped.y, ((q + 1) & 2) != 0);
    return vec2<f32>(s, c);
}

// One sea over the point `q` metres from the anchor. Neighbouring samples are `sa` and `sb`
// away: a wave fades out as they come from 4 a wavelength, along it, to 2.
fn ocean_set(first: u32, count: u32, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> OceanPoint {
    // Each wave's phase at the point, and the share of it kept.
    var at: array<vec2<f32>, 32>;
    for (var i = 0u; i < count; i = i + 1u) {
        let w = ocean.waves[first + i];
        let step = max(abs(dot(w.shape.xy, sa)), abs(dot(w.shape.xy, sb)));
        let keep = clamp(3.14159265 / (w.phase.w * max(step, 1e-6)) - 1.0, 0.0, 1.0);
        at[i] = vec2<f32>(w.phase.z + w.phase.x * q.x + w.phase.y * q.y, keep);
    }
    // Two Newton steps to the undisplaced point whose water stands over `q`.
    var d = vec2<f32>(0.0);
    for (var n = 0; n < 2; n = n + 1) {
        var p = vec2<f32>(0.0);
        var j = vec3<f32>(0.0);
        for (var i = 0u; i < count; i = i + 1u) {
            let w = ocean.waves[first + i];
            let sc = ocean_sin_cos(at[i].x + w.phase.x * d.x + w.phase.y * d.y);
            let chop = w.shape.w * at[i].y;
            p = p + chop * sc.x * w.shape.xy;
            j = j + (chop * w.phase.w * sc.y) * vec3<f32>(w.shape.x * w.shape.x, w.shape.x * w.shape.y, w.shape.y * w.shape.y);
        }
        let f = d - p;
        let a = 1.0 - j.x;
        let b = -j.y;
        let c = 1.0 - j.z;
        let det = max(a * c - b * b, 1e-4);
        d = d - vec2<f32>(c * f.x - b * f.y, a * f.y - b * f.x) / det;
    }
    var out: OceanPoint;
    var slope = vec2<f32>(0.0);
    var j = vec3<f32>(0.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let w = ocean.waves[first + i];
        let sc = ocean_sin_cos(at[i].x + w.phase.x * d.x + w.phase.y * d.y);
        let keep = at[i].y;
        let amplitude = w.shape.z * keep;
        out.height = out.height + amplitude * sc.y;
        slope = slope + (amplitude * sc.x) * w.phase.xy;
        j = j + (w.shape.w * keep * w.phase.w * sc.y) * vec3<f32>(w.shape.x * w.shape.x, w.shape.x * w.shape.y, w.shape.y * w.shape.y);
        let steep = w.shape.z * w.phase.w;
        out.lost = out.lost + 0.5 * steep * steep * (1.0 - keep * keep);
    }
    let tx = vec3<f32>(1.0 - j.x, -slope.x, -j.y);
    let tz = vec3<f32>(-j.y, -slope.y, 1.0 - j.z);
    out.normal = normalize(cross(tz, tx));
    return out;
}

// The sea over `q`: its height over the grid's plane. While a change blends in, the two seas
// are mixed as `WaterQuery` mixes them.
fn ocean_at(q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> OceanPoint {
    var now = ocean_set(0u, min(ocean.counts.x, OCEAN_SET), q, sa, sb);
    now.height = now.height + ocean.level.x;
    let share = ocean.level.z;
    if (share <= 0.0) {
        return now;
    }
    var then = ocean_set(OCEAN_SET, min(ocean.counts.y, OCEAN_SET), q, sa, sb);
    then.height = then.height + ocean.level.y;
    let w = 1.0 - share;
    var out: OceanPoint;
    out.height = then.height + (now.height - then.height) * w;
    out.normal = normalize(then.normal * share + now.normal * w);
    out.lost = then.lost * share + now.lost * w;
    return out;
}
"#;

const OCEAN_COPY_WGSL: &str = r#"
@group(1) @binding(0) var hdr_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_depth_2d;

struct CopyOut {
    @location(0) scene: vec4<f32>,
    @location(1) depth: f32,
};

@fragment
fn fs_ocean_copy(@builtin(position) pos: vec4<f32>) -> CopyOut {
    let px = vec2<i32>(pos.xy);
    var out: CopyOut;
    out.scene = textureLoad(hdr_tex, px, 0);
    out.depth = textureLoad(depth_tex, px, 0);
    return out;
}
"#;

const OCEAN_DRAW_HEAD_WGSL: &str = r#"
struct SunUniform {
    // Direction to the sun, angular radius.
    dir: vec4<f32>,
    // Linear colour, lux.
    color: vec4<f32>,
};
@group(1) @binding(1) var<uniform> params: EnvParams;
@group(1) @binding(2) var<uniform> sun: SunUniform;
@group(1) @binding(3) var scene_tex: texture_2d<f32>;
@group(1) @binding(4) var scene_depth: texture_2d<f32>;
@group(1) @binding(5) var sky_cube: texture_cube<f32>;
"#;

const OCEAN_DRAW_WGSL: &str = r#"
// Water's reflectance facing it, ((n - 1) / (n + 1))^2, and its refractive index.
const WATER_F0: f32 = 0.0204;
const WATER_IOR: f32 = 1.333;
// The length of water with no bed under it.
const NO_BED_M: f32 = 1.0e6;
const OCEAN_MAX_NITS: f32 = 60000.0;

struct OceanVertex {
    @builtin(position) clip: vec4<f32>,
    // From the scene origin.
    @location(0) world: vec3<f32>,
    // From the anchor.
    @location(1) q: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
};

@vertex
fn vs_ocean(@builtin(vertex_index) index: u32) -> OceanVertex {
    let columns = GRID_COLUMNS + 1u;
    let share = vec2<f32>(f32(index % columns) / f32(GRID_COLUMNS), f32(index / columns) / f32(GRID_ROWS));
    let across = ocean.corners[1].xyz - ocean.corners[0].xyz;
    let along = ocean.corners[2].xyz - ocean.corners[0].xyz;
    let h = ocean.corners[0].xyz + across * share.x + along * share.y;
    let q = h.xy / h.z;
    // How far the next vertices across and along are, on the plane.
    let sa = (across.xy - q * across.z) / (h.z * f32(GRID_COLUMNS));
    let sb = (along.xy - q * along.z) / (h.z * f32(GRID_ROWS));
    let p = ocean_at(q, sa, sb);
    var out: OceanVertex;
    out.world = ocean.place.xyz + vec3<f32>(q.x, p.height, q.y);
    out.q = q;
    out.clip = u_view.view_proj * vec4<f32>(out.world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(out.world, 1.0);
    return out;
}

fn ocean_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let wrapped = (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select(wrapped, p, n.z >= 0.0);
}

// The sky along `d`, without the sun's disc, which the direct light reflects.
fn ocean_sky(d: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (ocean.counts.z > 0u) {
        let lod = roughness * f32(ocean.counts.z - 1u);
        return textureSampleLevel(sky_cube, fwd_capture_sampler, d, lod).rgb;
    }
    return sky_radiance(d, false);
}

// The scene under the water at a pixel, from the scene origin; w is 0 where nothing was drawn.
fn ocean_bed(px: vec2<i32>) -> vec4<f32> {
    let depth = textureLoad(scene_depth, px, 0).r;
    if (depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) * u_view.viewport.zw;
    let h = u_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return vec4<f32>(h.xyz / h.w, 1.0);
}

struct OceanSeen {
    color: vec3<f32>,
    // Metres to it from the surface.
    path: f32,
    found: bool,
};

// The way from `bed`, at a pixel, to the nearer of its neighbours one `step` either side: the
// other may lie past an edge. w is 0 where neither was drawn.
fn ocean_bed_step(px: vec2<i32>, step: vec2<i32>, bed: vec3<f32>) -> vec4<f32> {
    let last = vec2<i32>(u_view.viewport.xy) - vec2<i32>(1);
    let a = ocean_bed(min(px + step, last));
    let b = ocean_bed(max(px - step, vec2<i32>(0)));
    let da = select(1e30, distance(a.xyz, bed), a.w > 0.0 && all(px + step <= last));
    let db = select(1e30, distance(b.xyz, bed), b.w > 0.0 && all(px >= step));
    let found = select(0.0, 1.0, min(da, db) < 1e30);
    return vec4<f32>(select(bed - b.xyz, a.xyz - bed, da < db), found);
}

// The bed's plane at a pixel: its normal, of any length, and how far along `t` from the surface
// point `p` it is, below 0 when that is behind `p` or there is no plane.
fn ocean_reach(p: vec3<f32>, t: vec3<f32>, px: vec2<i32>, bed: vec3<f32>) -> vec4<f32> {
    let a = ocean_bed_step(px, vec2<i32>(1, 0), bed);
    let b = ocean_bed_step(px, vec2<i32>(0, 1), bed);
    let n = cross(a.xyz, b.xyz);
    let reach = dot(n, bed - p) / dot(n, t);
    return vec4<f32>(n, select(-1.0, reach, a.w > 0.0 && b.w > 0.0 && reach > 0.0));
}

struct OceanPixel {
    // The nearest pixel of the view to the point.
    px: vec2<i32>,
    // Whether the point is before the eye, and whether it is in the view.
    ahead: bool,
    inside: bool,
};

// The pixel that sees the point `at`.
fn ocean_pixel(at: vec3<f32>) -> OceanPixel {
    let clip = u_view.view_proj * vec4<f32>(at, 1.0);
    if (clip.w < 1e-4) {
        return OceanPixel(vec2<i32>(0), false, false);
    }
    let ndc = clip.xy / clip.w;
    let uv = vec2<f32>(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y);
    return OceanPixel(render_texel(uv * u_view.viewport.xy), true, all(abs(ndc) < vec2<f32>(1.0)));
}

// What lies along `t` past the surface point `p`: one look at the scene where the refracted ray
// meets the bed, or straight behind when that lands in front of the water. The bed is found by
// its plane straight behind and then by its plane nearer that point, as a bed that shelves is
// far shallower under the point than behind it.
fn ocean_through(p: vec3<f32>, t: vec3<f32>, pos: vec4<f32>) -> OceanSeen {
    let px = vec2<i32>(pos.xy);
    let bed = ocean_bed(px);
    var out: OceanSeen;
    out.found = bed.w > 0.0;
    out.path = NO_BED_M;
    out.color = textureLoad(scene_tex, px, 0).rgb;
    if (!out.found) {
        return out;
    }
    let straight = distance(bed.xyz, p);
    var guess = ocean_reach(p, t, px, bed.xyz).w;
    if (guess < 0.0) {
        // No plane to go by: down to the height of what is straight behind.
        let drop = (bed.y - p.y) * sign(t.y);
        guess = select(straight, drop / max(abs(t.y), 0.05), drop > 0.0);
    }
    // Unless the bed is found below, no further than what is straight behind.
    out.path = min(guess, straight);
    // Look for it there, and nearer when something else, such as a rock before it, is there.
    for (var n = 0; n < 3; n = n + 1) {
        let near = ocean_pixel(p + t * guess);
        let last = guess;
        guess = guess * 0.5;
        let at = ocean_bed(near.px);
        if (!near.ahead || at.w <= 0.0) {
            continue;
        }
        let plane = ocean_reach(p, t, near.px, at.xyz);
        let there = ocean_pixel(p + t * plane.w);
        let seen = ocean_bed(there.px);
        if (plane.w < 0.0 || !there.ahead || seen.w <= 0.0) {
            continue;
        }
        // Taken only when the bed is seen where its plane says it is, both along the look through
        // that pixel: a bed seen low is metres long in one pixel.
        let look = normalize(seen.xyz - u_view.camera_pos.xyz);
        let off = dot(plane.xyz, seen.xyz - at.xyz) / dot(plane.xyz, look);
        if (abs(off) < 0.1 * plane.w) {
            if (there.inside) {
                out.path = plane.w;
                break;
            }
            // Past the view's edge only the bed at the edge is known: it may bring the bed
            // nearer, never further.
            out.path = min(out.path, plane.w);
        } else if (plane.w < last) {
            // Another plane cuts this one off: look where they meet.
            guess = plane.w;
        }
    }
    let bent = ocean_pixel(p + t * out.path);
    let depth = textureLoad(scene_depth, bent.px, 0).r;
    if (bent.ahead && depth > 0.0 && depth <= pos.z) {
        out.color = textureLoad(scene_tex, bent.px, 0).rgb;
    }
    return out;
}

// The integral of exp(-sigma c t) over `path` metres.
fn ocean_span(sigma: vec3<f32>, c: f32, path: f32) -> vec3<f32> {
    let k = max(sigma * c, vec3<f32>(1e-7));
    return (vec3<f32>(1.0) - exp(-k * path)) / k;
}

// Light scattered once, evenly in every direction, toward the surface point `p` along `path`
// metres of water that go down by `down` a metre: the directional lights' and the sky's, each
// dimmed by the water over it.
fn ocean_scatter(p: vec3<f32>, down: f32, path: f32, pixel: vec2<f32>) -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let sigma = ocean.absorption.rgb + ocean.scattering.rgb;
    let depth = fwd_view_distance(p);
    let phi = fwd_ign(pixel, 3.0) * 2.0 * FWD_PI;
    var out = vec3<f32>(0.0);
    let lights = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < lights; i = i + 1u) {
        let l = -fwd_light.dirs[i].dir.xyz;
        if (l.y <= 0.0) {
            continue;
        }
        var lit = 1.0 - fwd_env_brdf(vec3<f32>(WATER_F0), ocean.absorption.w, l.y).x;
        if (i == 0u) {
            lit = lit * fwd_sun_shadow(p, up, l, depth, phi) * fwd_sun_occlusion(p) * fwd_probe_sun(p);
        }
        // The light's own way down, bent at the surface.
        let mu = sqrt(1.0 - (1.0 - l.y * l.y) / (WATER_IOR * WATER_IOR));
        let below = fwd_light.dirs[i].color.rgb * (lit * l.y / mu);
        out = out + below / (4.0 * FWD_PI) * ocean_span(sigma, 1.0 + down / mu, path);
    }
    // The sky over the upper half, coming down at 0.83 on average.
    let sky = fwd_ambient_irradiance(p, up) / FWD_PI;
    out = out + 0.5 * sky * ocean_span(sigma, 1.0 + down / 0.83, path);
    return out * ocean.scattering.rgb;
}

struct OceanOut {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) motion: vec2<f32>,
};

@fragment
fn fs_ocean(in: OceanVertex, @builtin(front_facing) above: bool) -> OceanOut {
    let p = in.world;
    let s = ocean_at(in.q, dpdx(in.q), dpdy(in.q));
    let v = normalize(u_view.camera_pos.xyz - p);
    // Toward the eye, whichever side of the surface it is on, and never turned away from it.
    var n = select(-s.normal, s.normal, above);
    n = normalize(n + v * max(1e-3 - dot(n, v), 0.0));
    let nv = clamp(dot(n, v), 1e-4, 1.0);
    // The slopes too fine for the pixel widen the highlight: GGX's alpha squared is their mean
    // square slope.
    let smooth_alpha = ocean.absorption.w * ocean.absorption.w;
    let roughness = clamp(sqrt(sqrt(smooth_alpha * smooth_alpha + s.lost)), 0.02, 1.0);
    let f0 = vec3<f32>(WATER_F0);
    var color: vec3<f32>;
    var r = reflect(-v, n);
    if (above) {
        let fresnel = fwd_env_brdf(f0, roughness, nv).x;
        // The slopes that widened the highlight turn every ray up, never into the sea: ask the
        // sky at their root mean square height, or a rough sea would mirror the ground.
        let alpha = roughness * roughness;
        r = normalize(vec3<f32>(r.x, sqrt(r.y * r.y + 2.0 * alpha * alpha), r.z));
        color = ocean_sky(r, roughness) * fresnel;
        color = color + fwd_direct(p, n, v, in.clip.xy, f0, roughness, 1.0).specular;
        let t = refract(-v, n, 1.0 / WATER_IOR);
        let seen = ocean_through(p, t, in.clip);
        let sigma = ocean.absorption.rgb + ocean.scattering.rgb;
        let through = seen.color * exp(-sigma * seen.path);
        let scattered = ocean_scatter(p, clamp(-t.y, 0.0, 1.0), seen.path, in.clip.xy);
        color = color + (1.0 - fresnel) * (through + scattered);
    } else {
        // From below: the air above through the surface, and the deep water it mirrors, which
        // is all there is past the critical angle.
        let t = refract(-v, n, WATER_IOR);
        var fresnel = 1.0;
        var through = vec3<f32>(0.0);
        if (dot(t, t) > 0.0) {
            fresnel = fwd_env_brdf(f0, roughness, clamp(-dot(t, n), 1e-4, 1.0)).x;
            let seen = ocean_through(p, t, in.clip);
            through = seen.color;
            if (!seen.found) {
                through = ocean_sky(vec3<f32>(t.x, abs(t.y), t.z), roughness);
            }
        }
        let deep = ocean_scatter(p, clamp(-r.y, 0.0, 1.0), NO_BED_M, in.clip.xy);
        color = through * (1.0 - fresnel) + deep * fresnel;
    }
    // Half floats end at 65504: dim the sun's glint whole, so it keeps its colour.
    color = color * min(1.0, OCEAN_MAX_NITS / max(max(color.x, max(color.y, color.z)), 1.0));
    var out: OceanOut;
    out.color = vec4<f32>(color, 1.0);
    out.normal = vec4<f32>(ocean_oct_encode(n), roughness, 0.0);
    // The camera's motion only.
    let cur = in.cur_clip.xy / in.cur_clip.w;
    let prev = in.prev_clip.xy / in.prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    return out;
}
"#;

/// The draw shader's source.
fn draw_wgsl() -> String {
    format!(
        "{VIEW_WGSL}{ENV_PARAMS_WGSL}{OCEAN_DRAW_HEAD_WGSL}{ANALYTIC_SKY_WGSL}\
         {FORWARD_LIGHT_WGSL}{OCEAN_SURFACE_WGSL}\
         const GRID_COLUMNS: u32 = {GRID_COLUMNS}u;\nconst GRID_ROWS: u32 = {GRID_ROWS}u;\n\
         {OCEAN_DRAW_WGSL}"
    )
}

/// What every view's sea shares.
struct Shared {
    copy: PipelineHandle,
    copy_layout: BindGroupLayout,
    draw: PipelineHandle,
    draw_layout: BindGroupLayout,
    forward_layout: BindGroupLayout,
    indices: Buffer,
    /// A black cube, bound while the analytic sky is reflected.
    no_cube: Texture,
}

impl Shared {
    fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        const _: () = assert!(MAX_WAVES == 32, "OCEAN_SET and OceanView.waves");
        let device = ctx.device;
        let layout = |label: &str, entries: Vec<(ShaderStages, BindingType)>| {
            let entries = entries
                .into_iter()
                .enumerate()
                .map(|(i, (stages, ty))| BindGroupLayoutEntry::new(i as u32, stages, ty))
                .collect();
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
        };
        let f = ShaderStages::FRAGMENT;
        let copy_layout = layout(
            OCEAN_COPY_PASS,
            vec![(f, BindingType::TEXTURE_2D), (f, BindingType::DEPTH_2D)],
        )?;
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{OCEAN_COPY_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new(OCEAN_COPY_PASS, ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_ocean_copy"));
        desc.color_targets = vec![
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::R32Float),
        ];
        desc.layouts = vec![ctx.view_layout, copy_layout];
        let copy = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let cube = BindingType::SampledTexture {
            sample: SampleKind::Float { filterable: true },
            dimension: ViewDimension::Cube,
            multisampled: false,
        };
        let draw_layout = layout(
            OCEAN_PASS,
            vec![
                (ShaderStages::VERTEX | f, BindingType::UniformBuffer),
                (f, BindingType::UniformBuffer),
                (f, BindingType::UniformBuffer),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D_UNFILTERED),
                (f, cube),
            ],
        )?;
        let forward_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "env.ocean_forward",
            forward_light_layout_entries(f),
        ))?;
        let source = draw_wgsl();
        let mut desc =
            GraphicsPipelineDesc::new(OCEAN_PASS, ctx.shaders.stage(&source, "vs_ocean"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_ocean"));
        desc.color_targets = [Format::Rgba16Float, Format::Rgba16Float, Format::Rg16Float]
            .map(ColorTarget::new)
            .to_vec();
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        desc.layouts = vec![ctx.view_layout, draw_layout, forward_layout];
        let draw = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;

        let words = grid_indices();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let indices = device.create_buffer(&BufferDesc::new(
            "env.ocean_indices",
            bytes.len() as u64,
            BufferUsage::INDEX | BufferUsage::COPY_DST,
        ))?;
        device.write_buffer(indices, 0, &bytes)?;
        let mut desc = TextureDesc::d2(
            "env.ocean_no_cube",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED,
        );
        desc.dimension = TextureDimension::Cube;
        desc.array_layers = 6;
        Ok(Self {
            copy,
            copy_layout,
            draw,
            draw_layout,
            forward_layout,
            indices,
            no_cube: device.create_texture(&desc)?,
        })
    }
}

/// Two triangles a cell, counter-clockwise from above, the nearest row first so that a crest is
/// drawn before what it hides.
fn grid_indices() -> Vec<u32> {
    let columns = GRID_COLUMNS + 1;
    let mut out = Vec::with_capacity(INDEX_COUNT as usize);
    for row in 0..GRID_ROWS {
        for column in 0..GRID_COLUMNS {
            let a = row * columns + column;
            let (b, c, d) = (a + 1, a + columns, a + columns + 1);
            out.extend([a, b, c, c, b, d]);
        }
    }
    out
}

/// The feature's sea: what the views share, and a uniform a view.
#[derive(Default)]
pub(crate) struct Ocean {
    shared: Option<Shared>,
    views: HashMap<ViewId, Buffer>,
    /// This frame's sea, when there is one that can be drawn.
    frame: Option<(OceanSurface, OceanLook)>,
}

impl Ocean {
    /// The passes read the lit scene and write the surface over it before anything else at
    /// `Lighting` that only reads the G-buffer.
    pub fn uses() -> [ResourceUse; 3] {
        [GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]
            .map(|name| ResourceUse::new(InsertionPoint::Lighting, name, UseKind::Modify))
    }

    /// Takes the frame's sea; without one, frees every view's uniform. Pipelines are made the
    /// first time there is a sea.
    pub fn prepare(
        &mut self,
        ctx: &PrepareContext<'_>,
        surface: Option<OceanSurface>,
        look: OceanLook,
    ) -> Result<(), RenderError> {
        self.frame = surface.filter(drawable).map(|s| (s, look));
        if self.frame.is_none() {
            for (_, buffer) in self.views.drain() {
                ctx.device.destroy_buffer(buffer);
            }
        } else if self.shared.is_none() {
            self.shared = Some(Shared::new(ctx)?);
        }
        Ok(())
    }

    /// `env.ocean_copy` and `env.ocean` for a perspective view that the sea is in. `sky` is the
    /// sky cubemap to reflect, `params` and `own_sun` the analytic sky's uniforms.
    pub fn build(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        sky: Option<SkyCubemap>,
        (params, own_sun): (Buffer, Buffer),
    ) {
        if view.kind == ViewKind::Shadow
            || ctx.debug_view == DebugView::Overdraw
            || !matches!(view.projection, Projection::Perspective { .. })
            || [GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]
                .iter()
                .any(|name| graph.texture(name).is_none())
        {
            return;
        }
        let Some(hdr) = graph.texture(SCENE_HDR).and_then(|t| graph.texture_desc(t)) else {
            return;
        };
        let (Some((surface, look)), Some(_)) = (&self.frame, &self.shared) else {
            return;
        };
        let [low, high] = extent(surface);
        let anchor = anchor(view.position);
        let Some(corners) = grid(view, low, high, anchor) else {
            return;
        };
        let bytes = ocean_uniform(
            surface,
            look,
            &corners,
            anchor,
            ctx.scene.origin(),
            sky.map_or(0, |s| s.mips),
        );
        let Some(uniform) = self.view_buffer(ctx.device, view.id) else {
            return;
        };
        let Some(shared) = &self.shared else { return };
        let like = |format: Format| GraphTextureDesc {
            format,
            mips: 1,
            layers: 1,
            ..hdr
        };
        graph.create_texture(OCEAN_SCENE, like(Format::Rgba16Float));
        graph.create_texture(OCEAN_DEPTH, like(Format::R32Float));
        let view_layout = ctx.view_layout;
        let (pipeline, layout) = (shared.copy, shared.copy_layout);
        graph.add_pass(
            OCEAN_COPY_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let reads = [SCENE_HDR, GBUFFER_DEPTH].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                for (slot, name) in [OCEAN_SCENE, OCEAN_DEPTH].into_iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                }
                Box::new(move |ctx| {
                    let ([Some(hdr), Some(depth)], Some(view)) = (
                        reads.map(|t| t.and_then(|t| ctx.texture(t))),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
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
                            OCEAN_COPY_PASS,
                            layout,
                            [
                                BindingResource::Texture(hdr),
                                BindingResource::Texture(depth),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
        let (pipeline, layout, forward_layout, indices) = (
            shared.draw,
            shared.draw_layout,
            shared.forward_layout,
            shared.indices,
        );
        let cube = sky.map_or(shared.no_cube, |s| s.texture);
        let bindings = ctx.scene.forward_bindings();
        graph.add_pass(
            OCEAN_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let reads = [OCEAN_SCENE, OCEAN_DEPTH].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                let lit_sun = pass
                    .buffer(SUN)
                    .map(|b| pass.read_buffer(b, BufferRead::Uniform));
                let forward = ForwardLightReads::declare(pass);
                let targets = [SCENE_HDR, GBUFFER_NORMAL, GBUFFER_MOTION];
                for (slot, name) in targets.into_iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(t) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(t, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let ([Some(scene), Some(depth)], Some(view)) = (
                        reads.map(|t| t.and_then(|t| ctx.texture(t))),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let sun = lit_sun.and_then(|b| ctx.buffer(b)).unwrap_or(own_sun);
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
                            OCEAN_PASS,
                            layout,
                            [
                                BindingResource::buffer(uniform),
                                BindingResource::buffer(params),
                                BindingResource::buffer(sun),
                                BindingResource::Texture(scene),
                                BindingResource::Texture(depth),
                                BindingResource::Texture(cube),
                            ],
                        );
                        let entries = forward.bind_entries(ctx, &bindings);
                        ctx.bind(2, "env.ocean_forward", forward_layout, entries);
                        ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                        ctx.encoder.draw_indexed(INDEX_COUNT, 1, 0, 0, 0);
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
                format!("env.ocean_view{}", view.0),
                OCEAN_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        self.views.insert(view, buffer);
        Some(buffer)
    }

    pub fn views(&self) -> impl Iterator<Item = &ViewId> {
        self.views.keys()
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees what the views share: handles are not freed on drop.
    pub fn destroy(&mut self, device: &Device) {
        if let Some(shared) = self.shared.take() {
            device.destroy_buffer(shared.indices);
            device.destroy_texture(shared.no_cube);
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterQuery, WaterShape, WaterWorld,
    };
    use euc_math::{DVec3, Rng, StreamId, Vec2, WorldPos};
    use euc_rhi::{BindGroupDesc, ComputePassDesc, ComputePipelineDesc, ShaderLibrary};

    use super::*;

    const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> probe_in: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> probe_out: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < arrayLength(&probe_in)) {
        let p = ocean_at(probe_in[id.x].xy, vec2<f32>(0.0), vec2<f32>(0.0));
        probe_out[id.x] = vec4<f32>(p.normal, p.height);
    }
}
"#;

    fn sea(level_m: f64, seed: u64, wind: [f32; 2]) -> OceanSettings {
        // The sea takes any length of direction.
        let wind = OceanWind {
            direction: Vec2::new(wind[0], wind[1]),
            speed_mps: wind[0].hypot(wind[1]),
        };
        OceanSettings::wind_sea(level_m, seed, wind)
    }

    /// The shader's height and normal at 10,000 seeded points within 1 km of the anchor, against
    /// `WaterQuery` at the same places. Prints and asserts the greatest differences.
    fn assert_agrees(name: &str, world: &WaterWorld, tick: u64, eye: WorldPos) {
        const N: usize = 10_000;
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let surface = world.ocean_surface(tick, 0.0).expect("a sea");
        let anchor = anchor(eye);
        let uniform = ocean_uniform(
            &surface,
            &OceanLook::default(),
            &Default::default(),
            anchor,
            WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            0,
        );
        // Heights come from the grid's plane, `place.y`.
        let plane = f64::from(f32::from_le_bytes(uniform[4..8].try_into().unwrap()));
        let mut rng = Rng::stream(7, StreamId::from_name("env07.points"));
        let points: Vec<[f32; 2]> =
            std::iter::repeat_with(|| [0, 1].map(|_| rng.f32() * 2e3 - 1e3))
                .filter(|q| q[0].hypot(q[1]) <= 1e3)
                .take(N)
                .collect();
        let bytes: Vec<u8> = points
            .iter()
            .flat_map(|q| [q[0], q[1], 0.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();

        let layout = |label: &str, types: &[BindingType]| {
            let entries = types
                .iter()
                .enumerate()
                .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty))
                .collect();
            device
                .create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
                .unwrap()
        };
        let probe = layout(
            "test.ocean_probe",
            &[
                BindingType::StorageBuffer { read_only: true },
                BindingType::StorageBuffer { read_only: false },
            ],
        );
        let own = layout("test.ocean_view", &[BindingType::UniformBuffer]);
        let library = ShaderLibrary::new();
        let pipeline = device.pipeline_cache().get_or_create_blocking(
            &PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.ocean_surface".into(),
                shader: library.stage(&format!("{OCEAN_SURFACE_WGSL}{PROBE}"), "main"),
                layouts: vec![probe, own],
                push_constant_bytes: 0,
            }),
            &library,
        );
        let buffer = |label: &str, size: usize, usage| {
            device
                .create_buffer(&BufferDesc::new(label, size as u64, usage))
                .unwrap()
        };
        let input = buffer(
            "test.ocean.in",
            bytes.len(),
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        );
        let view = buffer(
            "test.ocean.view",
            uniform.len(),
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        );
        let output = buffer(
            "test.ocean.out",
            bytes.len(),
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        );
        device.write_buffer(input, 0, &bytes).unwrap();
        device.write_buffer(view, 0, &uniform).unwrap();
        let group = |layout, buffers: &[Buffer]| {
            let bound = buffers
                .iter()
                .map(|b| BindingResource::buffer(*b))
                .collect();
            device
                .create_bind_group(&BindGroupDesc::sequential("test.ocean", layout, bound))
                .unwrap()
        };
        let groups = [group(probe, &[input, output]), group(own, &[view])];
        device.submit_with("test.ocean", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("test.ocean"));
            encoder.set_pipeline(pipeline);
            encoder.set_bind_group(0, groups[0]);
            encoder.set_bind_group(1, groups[1]);
            encoder.dispatch((N as u32).div_ceil(64), 1, 1);
            encoder.end_compute_pass();
        });
        let read = device.read_buffer(output, 0, bytes.len() as u64).unwrap();
        let got: Vec<f32> = read
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();

        let sum = |waves: &[euc_env_water::GerstnerWave]| -> f64 {
            waves.iter().map(|w| f64::from(w.amplitude_m)).sum()
        };
        let amplitudes = sum(&surface.now.waves).max(
            surface
                .from
                .as_ref()
                .map_or(0.0, |(from, _)| sum(&from.waves)),
        );
        let bound = 1e-3 * (1.0 + amplitudes);
        let mut worst = [0.0f64; 2];
        for (q, got) in points.iter().zip(got.as_chunks::<4>().0) {
            let at = DVec3::new(
                anchor[0] + f64::from(q[0]),
                0.0,
                anchor[1] + f64::from(q[1]),
            );
            let want = world.sample(WorldPos(at), tick).unwrap();
            let height = (plane + f64::from(got[3]) - want.surface_height_m).abs();
            let normal = (euc_math::Vec3::new(got[0], got[1], got[2]) - want.normal).length();
            worst = [worst[0].max(height), worst[1].max(f64::from(normal))];
        }
        println!(
            "{name}: height within {:.2e} m of the query (bound {bound:.2e}), normal {:.2e}",
            worst[0], worst[1]
        );
        assert!(worst[0] <= bound && worst[1] <= 2e-3, "{name}: {worst:?}");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    fn world(settings: OceanSettings) -> WaterWorld {
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(settings, 0, 0).unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
            .unwrap();
        world
    }

    #[test]
    fn the_shader_sea_is_the_queried_sea() {
        let world = world(sea(2.0, 5, [8.0, 6.0]));
        for eye in [[3.5, -7.25], [90_000.3, -64_000.9]] {
            let eye = WorldPos(DVec3::new(eye[0], 5.0, eye[1]));
            // Three days in at 60 ticks a second: phases are reduced before they are `f32`.
            for tick in [4_321, 15_552_007] {
                assert_agrees("settled", &world, tick, eye);
            }
        }
    }

    #[test]
    fn a_blending_sea_agrees_too() {
        let mut world = world(sea(2.0, 5, [8.0, 6.0]));
        world
            .set_ocean(sea(2.5, 9, [-4.0, 5.0]), 1_000, 600)
            .unwrap();
        let surface = world.ocean_surface(1_300, 0.0).unwrap();
        assert_eq!(surface.from.as_ref().map(|(_, share)| *share), Some(0.5));
        let eye = WorldPos(DVec3::new(40.0, 5.0, -12.0));
        assert_agrees("half way through a change", &world, 1_300, eye);
    }

    /// Every cell is drawn once: each inner edge is used once each way.
    #[test]
    fn the_grid_is_whole() {
        let indices = grid_indices();
        assert_eq!(indices.len(), INDEX_COUNT as usize);
        assert_eq!(
            indices.iter().max(),
            Some(&((GRID_ROWS + 1) * (GRID_COLUMNS + 1) - 1))
        );
        let mut edges = std::collections::BTreeMap::new();
        for [a, b, c] in indices.as_chunks::<3>().0 {
            for edge in [(a, b), (b, c), (c, a)] {
                *edges.entry(edge).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|n| *n == 1));
        let open = edges.keys().filter(|(a, b)| !edges.contains_key(&(*b, *a)));
        assert_eq!(open.count() as u32, 2 * (GRID_ROWS + GRID_COLUMNS));
    }
}
