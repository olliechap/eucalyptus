//! The screen probes on the GPU (LGT-40): the closest-depth pyramid, placement, the trace, the
//! filter to L1 SH and the gather with its history, five compute passes over buffers and history
//! textures this struct owns. [`CpuScreenProbes`] is the twin; each WGSL function below mirrors
//! the twin's of the same name, step for step.
//!
//! [`CpuScreenProbes`]: crate::screen_probes::CpuScreenProbes

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_renderer::deferred::create_pipeline;
use euc_renderer::RenderError;
use euc_rhi::{
    BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, CommandEncoder,
    ComputePipelineDesc, Device, Format, PassTimestamps, PipelineDesc, PipelineHandle, SampleKind,
    ShaderLibrary, ShaderStages, StorageAccess, Texture, TextureDesc, TextureUsage, ViewDimension,
};

use crate::gpu::layout;
use crate::radiance_cache_gpu::RadianceCacheGpu;
use crate::screen_probes::{
    solid_angle_scale, ScreenProbe, ScreenProbeLayout, ScreenProbeSettings, ScreenView,
    SCREEN_HZB_LEVELS, SCREEN_PROBE_TEXELS,
};
use crate::surface_cache::SURFACE_CACHE_TRACE_M;
use crate::surface_cache_gpu::{SurfaceCacheDispatch, SurfaceCacheGpu, SURFACE_CACHE_TRACE_WGSL};
use crate::timing::GpuTimer;
use crate::LightingError;

/// The closest-depth pyramid's pass.
pub const SCREEN_PROBE_HZB_PASS: &str = "lighting.screen_probes.hzb";
/// Placement: uniform and adaptive probes.
pub const SCREEN_PROBE_PLACE_PASS: &str = "lighting.screen_probes.place";
/// The probes' rays: a workgroup a probe.
pub const SCREEN_PROBE_TRACE_PASS: &str = "lighting.screen_probes.trace";
/// The spatial filter and the projection to L1 SH.
pub const SCREEN_PROBE_FILTER_PASS: &str = "lighting.screen_probes.filter";
/// The full-resolution gather and the history.
pub const SCREEN_PROBE_GATHER_PASS: &str = "lighting.screen_probes.gather";
/// The gather's output (Rgba16Float, render size): diffuse irradiance in rgb, the probes'
/// validity weight in a (0 where no probe serves the pixel). Imported into the view's scope
/// for the resolve (LGT-41).
pub const SCREEN_PROBE_DIFFUSE: &str = "lighting.screen_probes.diffuse";
/// The probes' L1 SH (`array<vec4<f32>>`, three a slot: `[c0, cx, cy, cz]` of r, g, b).
pub const SCREEN_PROBE_SH: &str = "lighting.screen_probes.sh";
/// The GI debug views (LGT-41), after the gather and only while one is shown: overwrites
/// [`SCREEN_PROBE_DIFFUSE`] with what the surface cache or the radiance cache holds at each
/// pixel.
pub const SCREEN_PROBE_DEBUG_PASS: &str = "lighting.screen_probes.debug";

/// What [`SCREEN_PROBE_DEBUG_PASS`] shows (LGT-41).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScreenProbeDebug {
    /// No debug pass.
    #[default]
    Off,
    /// The cached radiance of the card under each pixel; magenta where none is resident.
    SurfaceCache,
    /// The radiance cache's light at each pixel in its normal's direction; magenta outside it.
    RadianceProbes,
}

impl ScreenProbeDebug {
    fn code(self) -> u32 {
        match self {
            ScreenProbeDebug::Off => 0,
            ScreenProbeDebug::SurfaceCache => 1,
            ScreenProbeDebug::RadianceProbes => 2,
        }
    }
}

/// The five passes in order.
pub const SCREEN_PROBE_PASSES: [&str; 5] = [
    SCREEN_PROBE_HZB_PASS,
    SCREEN_PROBE_PLACE_PASS,
    SCREEN_PROBE_TRACE_PASS,
    SCREEN_PROBE_FILTER_PASS,
    SCREEN_PROBE_GATHER_PASS,
];

const DISPATCH_X: u32 = 32_768;
const UNIFORM_BYTES: u64 = 16 * (7 + SCREEN_HZB_LEVELS as u64);

/// The G-buffer textures a frame's probes read: linear depth (R32Float), the G-buffer's normal
/// (Rgba16Float, octahedral in xy) and motion (Rg16Float), and last frame's lit HDR.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTextures {
    pub depth: Texture,
    pub normal: Texture,
    pub motion: Texture,
    pub hdr_history: Option<Texture>,
}

const COMMON_WGSL: &str = r#"
struct SpFrame {
    // Width, height, spacing, tiles across.
    size: vec4<u32>,
    // Tiles down, rays, frame, flags (1 history valid, 2 last frame's HDR bound).
    misc: vec4<u32>,
    // P[0][0], P[1][1], P[2][0], P[2][1].
    proj: vec4<f32>,
    // View from camera-relative world, rows.
    rot0: vec4<f32>,
    rot1: vec4<f32>,
    rot2: vec4<f32>,
    // Solid angle scale, the debug view (0 off, 1 surface cache, 2 radiance probes).
    params: vec4<f32>,
    // Pyramid levels: width, height, offset.
    hzb: array<vec4<u32>, 6>,
};

const SP_FAR: f32 = 1.0e30;
const SP_VALID: u32 = 1u;
const SP_ADAPTIVE: u32 = 2u;
const SP_DISOCCLUDED: u32 = 4u;
const SP_PLANE_TOLERANCE: f32 = 0.1;
const SP_ADAPTIVE_MIN_WEIGHT: f32 = 0.25;
const SP_FALLBACK_VALIDITY: f32 = 1.0 / 64.0;
const SP_COS_CULL: f32 = -0.25;
const SP_TRACE_NEAR: f32 = 0.05;
const SP_BACKOFF_M: f32 = 0.1;
const SP_HISTORY_DEPTH: f32 = 0.1;
const SP_MAX_HISTORY: f32 = 16.0;
const SP_CHANGE_SIGMAS: f32 = 3.0;
const SP_CHANGE_RATIO: f32 = 2.5;
const SP_TILE_VAR0: f32 = 0.0004;
const SP_TILE_VAR_BLEND: f32 = 0.0625;
const SP_SETTLE: f32 = 4.0;
const SP_TILE_DEPTH: f32 = 0.5;
const SP_DRIFT_BLEND: f32 = 0.125;
const SP_DRIFT_SIGMAS: f32 = 2.0;
const SP_DRIFT_HISTORY: f32 = 4.0;

// The frames a history may average `k` frames after its tile's last change (`history_cap`).
fn sp_history_cap(k: f32) -> f32 {
    return clamp(k - SP_SETTLE, 1.0, SP_MAX_HISTORY);
}
const SP_MAX_RAYS: u32 = 256u;
const SP_STEPS: u32 = 64u;
const SP_SH_FIT_MAX: f32 = 4.0;
const SP_RC_TRUST: f32 = 0.5;

struct SpProbe {
    pos: vec3<f32>,
    depth: f32,
    normal: vec3<f32>,
    pixel: vec2<u32>,
    flags: u32,
    rays: u32,
};

struct SpCorners {
    slot: vec4<u32>,
    w: vec4<f32>,
};

fn sp_hash(x0: u32) -> u32 {
    var x = x0;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}

fn sp_unit(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn sp_fract(x: f32) -> f32 {
    return x - floor(x);
}

fn sp_dot(a: vec3<f32>, b: vec3<f32>) -> f32 {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}

fn sp_length(a: vec3<f32>) -> f32 {
    return sqrt(sp_dot(a, a));
}

fn sp_normalize(a: vec3<f32>) -> vec3<f32> {
    let l = sp_length(a);
    if (l > 0.0) {
        return a * (1.0 / l);
    }
    return a;
}

fn sp_luminance(c: vec3<f32>) -> f32 {
    return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
}

fn sp_oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return sp_normalize(n);
}

// The direction through octahedral coordinates (fx, fy), and the octahedron point's length.
fn sp_oct_point(fx: f32, fy: f32) -> vec4<f32> {
    var n = vec3<f32>(fx, 1.0 - abs(fx) - abs(fy), fy);
    if (n.y < 0.0) {
        n.x = (1.0 - abs(fy)) * select(1.0, -1.0, fx < 0.0);
        n.z = (1.0 - abs(fx)) * select(1.0, -1.0, fy < 0.0);
    }
    let l = sp_length(n);
    return vec4<f32>(n * (1.0 / l), l);
}

fn sp_texel_dir(t: u32) -> vec3<f32> {
    let fx = f32(2u * (t % 8u) + 1u) * 0.125 - 1.0;
    let fy = f32(2u * (t / 8u) + 1u) * 0.125 - 1.0;
    return sp_oct_point(fx, fy).xyz;
}

fn sp_view_pos(px: vec2<f32>, d: f32) -> vec3<f32> {
    let nx = px.x / f32(spf.size.x) * 2.0 - 1.0;
    let ny = 1.0 - px.y / f32(spf.size.y) * 2.0;
    return vec3<f32>((nx + spf.proj.z) * d / spf.proj.x, (ny + spf.proj.w) * d / spf.proj.y, -d);
}

fn sp_project(v: vec3<f32>) -> vec2<f32> {
    let w = -v.z;
    let nx = (spf.proj.x * v.x + spf.proj.z * v.z) / w;
    let ny = (spf.proj.y * v.y + spf.proj.w * v.z) / w;
    return vec2<f32>((nx * 0.5 + 0.5) * f32(spf.size.x), (0.5 - ny * 0.5) * f32(spf.size.y));
}

fn sp_to_view(w: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(sp_dot(spf.rot0.xyz, w), sp_dot(spf.rot1.xyz, w), sp_dot(spf.rot2.xyz, w));
}

fn sp_to_world(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        spf.rot0.x * v.x + spf.rot1.x * v.y + spf.rot2.x * v.z,
        spf.rot0.y * v.x + spf.rot1.y * v.y + spf.rot2.y * v.z,
        spf.rot0.z * v.x + spf.rot1.z * v.y + spf.rot2.z * v.z);
}

fn sp_plane_weight(p: vec3<f32>, n: vec3<f32>, depth: f32, q: vec3<f32>, nq: vec3<f32>) -> f32 {
    let d = abs(sp_dot(q - p, n));
    let w = clamp(1.0 - d / (SP_PLANE_TOLERANCE * depth), 0.0, 1.0);
    return w * max(sp_dot(n, nq), 0.0);
}

fn sp_corners(px: vec2<u32>) -> SpCorners {
    let s = f32(spf.size.z);
    let tiles = vec2<u32>(spf.size.w, spf.misc.x);
    var b = vec2<u32>(0u);
    var b1 = vec2<u32>(0u);
    var f = vec2<f32>(0.0);
    for (var k = 0u; k < 2u; k = k + 1u) {
        let t = tiles[k];
        let u = (f32(px[k]) + 0.5) / s - 0.5;
        if (t >= 2u) {
            let base = min(u32(max(floor(u), 0.0)), t - 2u);
            b[k] = base;
            b1[k] = base + 1u;
            f[k] = clamp(u - f32(base), 0.0, 1.0);
        }
    }
    let tx = tiles.x;
    return SpCorners(
        vec4<u32>(b.x + b.y * tx, b1.x + b.y * tx, b.x + b1.y * tx, b1.x + b1.y * tx),
        vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y));
}

fn sp_uniform_count() -> u32 {
    return spf.size.w * spf.misc.x;
}
"#;

/// Reading and writing probe records (three `vec4<u32>` a slot).
const RECORD_WGSL: &str = r#"
fn sp_read(slot: u32) -> SpProbe {
    let a = records[3u * slot];
    let b = records[3u * slot + 1u];
    let c = records[3u * slot + 2u];
    return SpProbe(bitcast<vec3<f32>>(a.xyz), bitcast<f32>(a.w), bitcast<vec3<f32>>(b.xyz),
        vec2<u32>(c.x & 0xffffu, c.x >> 16u), c.y, c.z);
}
"#;

const HZB_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> spf: SpFrame;
@group(0) @binding(1) var depth_tex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> hzb: array<f32>;

// Pyramid texel i (levels 1 to 5 in one buffer): the nearest linear depth of its block of
// pixels, sky as far; the same as reducing level by level.
@compute @workgroup_size(64)
fn sp_hzb(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * 32768u) * 64u + li;
    let last = spf.hzb[5];
    if (i >= last.z + last.x * last.y) {
        return;
    }
    var level = 1u;
    for (var l = 2u; l < 6u; l = l + 1u) {
        if (i >= spf.hzb[l].z) {
            level = l;
        }
    }
    let lv = spf.hzb[level];
    let r = i - lv.z;
    let x = r % lv.x;
    let y = r / lv.x;
    let side = 1u << level;
    var m = SP_FAR;
    for (var dy = 0u; dy < side; dy = dy + 1u) {
        for (var dx = 0u; dx < side; dx = dx + 1u) {
            let p = vec2<u32>(x * side + dx, y * side + dy);
            if (p.x < spf.size.x && p.y < spf.size.y) {
                let d = textureLoad(depth_tex, vec2<i32>(p), 0).x;
                m = min(m, select(SP_FAR, d, d > 0.0));
            }
        }
    }
    hzb[i] = m;
}
"#;

const PLACE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> spf: SpFrame;
@group(0) @binding(1) var depth_tex: texture_2d<f32>;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
@group(0) @binding(3) var motion_tex: texture_2d<f32>;
@group(0) @binding(4) var prev_depth_tex: texture_2d<f32>;
@group(0) @binding(5) var<storage, read_write> records: array<vec4<u32>>;

fn sp_depth(p: vec2<u32>) -> f32 {
    return textureLoad(depth_tex, vec2<i32>(p), 0).x;
}

fn sp_surface(p: vec2<u32>) -> SpProbe {
    let d = sp_depth(p);
    let pv = sp_view_pos(vec2<f32>(f32(p.x) + 0.5, f32(p.y) + 0.5), d);
    let n = sp_oct_decode(textureLoad(normal_tex, vec2<i32>(p), 0).xy);
    return SpProbe(sp_to_world(pv), d, n, p, 0u, 0u);
}

// Whether the pixel's history holds (`reprojected` in the twin).
fn sp_reprojects(p: vec2<u32>, depth: f32) -> bool {
    if ((spf.misc.w & 1u) == 0u) {
        return false;
    }
    let w = spf.size.x;
    let h = spf.size.y;
    let m = textureLoad(motion_tex, vec2<i32>(p), 0).xy;
    let u = (f32(p.x) + 0.5) / f32(w) - m.x;
    let v = (f32(p.y) + 0.5) / f32(h) - m.y;
    if (!(u >= 0.0 && u < 1.0 && v >= 0.0 && v < 1.0)) {
        return false;
    }
    let q = vec2<u32>(min(u32(u * f32(w)), w - 1u), min(u32(v * f32(h)), h - 1u));
    let pd = textureLoad(prev_depth_tex, vec2<i32>(q), 0).x;
    return abs(pd - depth) <= SP_HISTORY_DEPTH * depth;
}

// Tile t's uniform probe pixel, or 0xffff in x where none.
fn sp_uniform_pixel(t: vec2<u32>) -> vec2<u32> {
    let s = spf.size.z;
    let h = sp_hash(spf.misc.z ^ sp_hash(t.x | (t.y << 16u)));
    let o = vec2<u32>(h % s, (h >> 16u) % s);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let c = vec2<u32>((o.x + (k & 1u) * s / 2u) % s, (o.y + (k >> 1u) * s / 2u) % s);
        let p = t * s + c;
        if (p.x < spf.size.x && p.y < spf.size.y && sp_depth(p) > 0.0) {
            return p;
        }
    }
    return vec2<u32>(0xffffu);
}

fn sp_write(slot: u32, p: SpProbe) {
    records[3u * slot] = vec4<u32>(bitcast<vec3<u32>>(p.pos), bitcast<u32>(p.depth));
    records[3u * slot + 1u] = vec4<u32>(bitcast<vec3<u32>>(p.normal), 0u);
    records[3u * slot + 2u] = vec4<u32>(p.pixel.x | (p.pixel.y << 16u), p.flags, p.rays, 0u);
}

fn sp_make(p: vec2<u32>, flags: u32) -> SpProbe {
    var probe = sp_surface(p);
    probe.flags = flags | SP_VALID;
    probe.rays = spf.misc.y;
    if (!sp_reprojects(p, probe.depth)) {
        probe.flags = probe.flags | SP_DISOCCLUDED;
        probe.rays = min(2u * probe.rays, SP_MAX_RAYS);
    }
    return probe;
}

@compute @workgroup_size(64)
fn sp_place(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let slot = (wg.x + wg.y * 32768u) * 64u + li;
    let tx = spf.size.w;
    let uniform = sp_uniform_count();
    if (slot >= 5u * uniform) {
        return;
    }
    let empty = SpProbe(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec2<u32>(0u), 0u, 0u);
    if (slot < uniform) {
        let p = sp_uniform_pixel(vec2<u32>(slot % tx, slot / tx));
        if (p.x == 0xffffu) {
            sp_write(slot, empty);
        } else {
            sp_write(slot, sp_make(p, 0u));
        }
        return;
    }
    let r = slot - uniform;
    let a = r % (2u * tx);
    let b = r / (2u * tx);
    let half = spf.size.z / 2u;
    let p = vec2<u32>(a * half + half / 2u, b * half + half / 2u);
    if (p.x >= spf.size.x || p.y >= spf.size.y || sp_depth(p) <= 0.0) {
        sp_write(slot, empty);
        return;
    }
    let s = sp_surface(p);
    let c = sp_corners(p);
    var served = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let cs = c.slot[k];
        let up = sp_uniform_pixel(vec2<u32>(cs % tx, cs / tx));
        if (up.x == 0xffffu) {
            continue;
        }
        let q = sp_surface(up);
        served = served + c.w[k] * sp_plane_weight(s.pos, s.normal, s.depth, q.pos, q.normal);
    }
    if (served < SP_ADAPTIVE_MIN_WEIGHT) {
        sp_write(slot, sp_make(p, SP_ADAPTIVE));
    } else {
        sp_write(slot, empty);
    }
}
"#;

const TRACE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> frame: ScFrame;
@group(0) @binding(1) var<storage, read> scene: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> sdf: array<u32>;
@group(0) @binding(3) var<storage, read> gsdf: array<u32>;
@group(0) @binding(4) var<storage, read> gsdf_cells: array<u32>;
@group(0) @binding(5) var albedo_tex: texture_2d<f32>;
@group(0) @binding(6) var normal_depth_tex: texture_2d<f32>;
@group(0) @binding(7) var radiance_tex: texture_2d<f32>;
@group(0) @binding(8) var<storage, read> probes: array<u32>;
@group(0) @binding(9) var<uniform> spf: SpFrame;
@group(0) @binding(10) var depth_tex: texture_2d<f32>;
@group(0) @binding(11) var motion_tex: texture_2d<f32>;
@group(0) @binding(12) var hdr_tex: texture_2d<f32>;
@group(0) @binding(13) var<storage, read> hzb: array<f32>;
@group(0) @binding(14) var<storage, read> records: array<vec4<u32>>;
@group(0) @binding(15) var<storage, read_write> sp_radiance: array<u32>;

var<workgroup> wg_flags: u32;
var<workgroup> wg_weight: array<f32, 64>;
var<workgroup> wg_count: array<u32, 64>;
var<workgroup> wg_offset: array<u32, 64>;
var<workgroup> wg_rays: array<vec3<f32>, 256>;
var<workgroup> wg_texel: array<vec3<f32>, 64>;

fn sp_sky(d: vec3<f32>) -> vec3<f32> {
    if (d.y >= 0.0) {
        return frame.sky_up.xyz;
    }
    return frame.sky_down.xyz;
}

fn sp_near_field() -> f32 {
    let s = frame.rc_min[0].w;
    if (s > 0.0) {
        return 2.0 * s;
    }
    return TRACE_M;
}

fn sp_level_depth(level: u32, c: vec2<u32>) -> f32 {
    if (level == 0u) {
        let d = textureLoad(depth_tex, vec2<i32>(c), 0).x;
        return select(SP_FAR, d, d > 0.0);
    }
    let lv = spf.hzb[level];
    return hzb[lv.z + c.y * lv.x + c.x];
}

// The screen part of a ray: x y z the radiance and w -1 at a hit, else w the distance it is
// known free to.
fn sp_screen_trace(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> vec4<f32> {
    if ((spf.misc.w & 2u) == 0u) {
        return vec4<f32>(0.0);
    }
    let w = spf.size.x;
    let h = spf.size.y;
    let ov = sp_to_view(o);
    let dv = sp_to_view(d);
    var t_end = tmax;
    if (dv.z > 0.0) {
        t_end = min(t_end, (-SP_TRACE_NEAR - ov.z) / dv.z);
    }
    if (t_end <= 0.0 || -ov.z < SP_TRACE_NEAR) {
        return vec4<f32>(0.0);
    }
    let ev = ov + dv * t_end;
    let s0 = sp_project(ov);
    let s1 = sp_project(ev);
    let iz0 = 1.0 / -ov.z;
    let iz1 = 1.0 / -ev.z;
    let delta = s1 - s0;
    let len = sqrt(delta.x * delta.x + delta.y * delta.y);
    if (len < 1.5) {
        return vec4<f32>(0.0);
    }
    var s = 1.5 / len;
    // How far the ray is known in front of every surface (LGT-42).
    var s_free = 0.0;
    var level = 0u;
    for (var step = 0u; step < SP_STEPS; step = step + 1u) {
        if (s >= 1.0) {
            return vec4<f32>(0.0, 0.0, 0.0, t_end);
        }
        let t_s = t_end * (s * iz1) / (iz0 + (iz1 - iz0) * s);
        let p = s0 + delta * s;
        if (!(p.x >= 0.0 && p.x < f32(w) && p.y >= 0.0 && p.y < f32(h))) {
            return vec4<f32>(0.0, 0.0, 0.0, t_s);
        }
        let size = f32(1u << level);
        var lw = w;
        var lh = h;
        if (level > 0u) {
            lw = spf.hzb[level].x;
            lh = spf.hzb[level].y;
        }
        let cell = vec2<u32>(min(u32(p.x / size), lw - 1u), min(u32(p.y / size), lh - 1u));
        var s_exit = 1.0;
        for (var k = 0u; k < 2u; k = k + 1u) {
            if (delta[k] > 0.0) {
                s_exit = min(s_exit, (f32(cell[k] + 1u) * size - s0[k]) / delta[k]);
            } else if (delta[k] < 0.0) {
                s_exit = min(s_exit, (f32(cell[k]) * size - s0[k]) / delta[k]);
            }
        }
        let za = 1.0 / (iz0 + (iz1 - iz0) * s);
        let zb = 1.0 / (iz0 + (iz1 - iz0) * s_exit);
        let zmin = min(za, zb);
        let hz = sp_level_depth(level, cell);
        if (max(za, zb) < hz) {
            s_free = s_exit;
            s = s_exit + 0.01 / len;
            level = min(level + 1u, 5u);
            continue;
        }
        if (level > 0u) {
            level = level - 1u;
            continue;
        }
        let thick = max(0.15, 0.03 * hz);
        let t_free = t_end * (s_free * iz1) / (iz0 + (iz1 - iz0) * s_free);
        if (zmin > hz + thick) {
            return vec4<f32>(0.0, 0.0, 0.0, t_free);
        }
        let m = textureLoad(motion_tex, vec2<i32>(cell), 0).xy;
        let u = (f32(cell.x) + 0.5) / f32(w) - m.x;
        let v = (f32(cell.y) + 0.5) / f32(h) - m.y;
        if (!(u >= 0.0 && u < 1.0 && v >= 0.0 && v < 1.0)) {
            return vec4<f32>(0.0, 0.0, 0.0, t_free);
        }
        let q = vec2<u32>(min(u32(u * f32(w)), w - 1u), min(u32(v * f32(h)), h - 1u));
        return vec4<f32>(textureLoad(hdr_tex, vec2<i32>(q), 0).xyz, -1.0);
    }
    return vec4<f32>(0.0, 0.0, 0.0, t_end * (s * iz1) / (iz0 + (iz1 - iz0) * s));
}

// The world part of a ray known free to t0 (`World::radiance` in the twin).
fn sp_world(o: vec3<f32>, d: vec3<f32>, t0: f32) -> vec3<f32> {
    let near = sp_near_field();
    if (t0 < near) {
        let start = o + d * t0;
        let hit = sdf_trace(start, d, near - t0);
        if (sc_is_hit(hit)) {
            return card_radiance(start, d, hit);
        }
        if (hit.instance == SC_ESCAPED) {
            let rc = rc_sample(start + d * hit.t, d);
            if (rc.w > 0.0) {
                return rc.xyz;
            }
            return sp_sky(d);
        }
    }
    let end = o + d * max(near, t0);
    let rc = rc_sample(end, d);
    if (rc.w >= SP_RC_TRUST) {
        return rc.xyz;
    }
    let far = sdf_trace(end, d, TRACE_M - near);
    if (sc_is_hit(far)) {
        return card_radiance(end, d, far);
    }
    if (rc.w > 0.0) {
        return rc.xyz;
    }
    return sp_sky(d);
}

@compute @workgroup_size(64)
fn sp_trace(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) t: u32) {
    let slot = wg.x + wg.y * 32768u;
    let total_slots = 5u * sp_uniform_count();
    let in_range = slot < total_slots;
    var probe = SpProbe(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec2<u32>(0u), 0u, 0u);
    if (in_range) {
        probe = sp_read(slot);
    }
    if (t == 0u) {
        wg_flags = select(0u, probe.flags, in_range);
    }
    let flags = workgroupUniformLoad(&wg_flags);
    if ((flags & SP_VALID) == 0u) {
        if (in_range) {
            sp_radiance[slot * 64u + t] = 0u;
        }
        return;
    }
    let o = probe.pos + probe.normal * max(0.05, 0.005 * probe.depth);
    let dt = sp_texel_dir(t);
    var guide = sp_sky(dt);
    let rc = rc_sample(o, dt);
    if (rc.w > 0.0) {
        guide = rc.xyz;
    }
    let c = sp_dot(dt, probe.normal);
    var weight = 0.0;
    if (c >= SP_COS_CULL) {
        weight = (max(c, 0.0) + 0.05) * (sp_luminance(guide) + 1.0);
    }
    wg_weight[t] = weight;
    workgroupBarrier();
    // `allot` in the twin.
    var live = 0u;
    var rank = 0u;
    for (var u = 0u; u < 64u; u = u + 1u) {
        let wu = wg_weight[u];
        if (wu > 0.0) {
            live = live + 1u;
        }
        if (wu > weight || (wu == weight && u < t)) {
            rank = rank + 1u;
        }
    }
    let traced = min(probe.rays, live);
    wg_count[t] = rank;
    workgroupBarrier();
    var wsum = 0.0;
    for (var u = 0u; u < 64u; u = u + 1u) {
        let wu = wg_weight[u];
        if (wg_count[u] < traced && wu > 0.0) {
            wsum = wsum + wu;
        }
    }
    workgroupBarrier();
    let extra = f32(probe.rays - traced);
    var n = 0u;
    if (rank < traced && weight > 0.0) {
        n = 1u + u32(floor(extra * weight / wsum));
    }
    wg_count[t] = n;
    workgroupBarrier();
    var offset = 0u;
    var total = 0u;
    for (var u = 0u; u < 64u; u = u + 1u) {
        if (u < t) {
            offset = offset + wg_count[u];
        }
        total = total + wg_count[u];
    }
    wg_offset[t] = offset;
    workgroupBarrier();
    let seed = sp_hash(spf.misc.z ^ sp_hash(slot));
    for (var r = t; r < total; r = r + 64u) {
        var tex = 0u;
        for (var u = 0u; u < 64u; u = u + 1u) {
            if (wg_count[u] > 0u && wg_offset[u] <= r) {
                tex = u;
            }
        }
        let k = r - wg_offset[tex];
        let hh = sp_hash(seed ^ (tex * 0x9e3779b9u));
        let j0 = sp_unit(hh);
        let j1 = sp_unit(sp_hash(hh));
        let a = sp_fract(j0 + f32(k) * 0.7548777);
        let b = sp_fract(j1 + f32(k) * 0.5698403);
        let fx = (f32(tex % 8u) + a) * 0.25 - 1.0;
        let fy = (f32(tex / 8u) + b) * 0.25 - 1.0;
        let d = sp_oct_point(fx, fy).xyz;
        let st = sp_screen_trace(o, d, TRACE_M);
        if (st.w < 0.0) {
            wg_rays[r] = st.xyz;
        } else {
            wg_rays[r] = sp_world(o, d, max(st.w - SP_BACKOFF_M, 0.0));
        }
    }
    workgroupBarrier();
    var radiance = guide;
    if (n > 0u) {
        var sum = vec3<f32>(0.0);
        for (var k = 0u; k < n; k = k + 1u) {
            let c = wg_rays[offset + k];
            sum = vec3<f32>(sum.x + c.x, sum.y + c.y, sum.z + c.z);
        }
        radiance = sum * (1.0 / f32(n));
    }
    // A texel facing into the probe's surface takes its mirror image in the probe's plane
    // (`trace_probe` in the twin, LGT-46).
    wg_texel[t] = radiance;
    workgroupBarrier();
    if (c < SP_COS_CULL) {
        radiance = wg_texel[rc_texel(dt - probe.normal * (2.0 * c))];
    }
    sp_radiance[slot * 64u + t] = rc_pack(radiance);
}
"#;

/// RGB9E5 packing, as the radiance cache's update shader's `rc_pack`.
const PACK_WGSL: &str = r#"
fn rc_pack(c0: vec3<f32>) -> u32 {
    let c = vec3<f32>(select(0.0, min(c0.x, 65408.0), c0.x > 0.0),
        select(0.0, min(c0.y, 65408.0), c0.y > 0.0), select(0.0, min(c0.z, 65408.0), c0.z > 0.0));
    let m = max(max(c.x, c.y), c.z);
    if (m <= 0.0) {
        return 0u;
    }
    let fl = max(i32(bitcast<u32>(m) >> 23u) - 127, -16);
    var e = fl + 16;
    var scale = rc_exp2(24 - e);
    if (floor(m * scale + 0.5) >= 512.0) {
        e = e + 1;
        scale = scale * 0.5;
    }
    let q = vec3<u32>(min(u32(floor(c.x * scale + 0.5)), 511u),
        min(u32(floor(c.y * scale + 0.5)), 511u), min(u32(floor(c.z * scale + 0.5)), 511u));
    return q.x | (q.y << 9u) | (q.z << 18u) | (u32(e) << 27u);
}
"#;

const FILTER_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> spf: SpFrame;
@group(0) @binding(1) var<storage, read> records: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> sp_radiance: array<u32>;
@group(0) @binding(3) var<storage, read_write> sp_sh: array<vec4<f32>>;
@group(0) @binding(4) var motion_tex: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> prev_tiles: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> tiles: array<vec4<f32>>;

var<workgroup> wg_flags: u32;
var<workgroup> wg_tile: array<f32, 3>;
var<workgroup> wg_exact: array<vec3<f32>, 64>;
var<workgroup> wg_contrib: array<vec4<f32>, 192>;

fn sp_exp2(e: i32) -> f32 {
    return bitcast<f32>(u32(e + 127) << 23u);
}

fn sp_unpack(v: u32) -> vec3<f32> {
    let s = sp_exp2(i32(v >> 27u) - 24);
    return vec3<f32>(f32(v & 511u) * s, f32((v >> 9u) & 511u) * s, f32((v >> 18u) & 511u) * s);
}

fn sp_texel_solid_angle(t: u32) -> f32 {
    let fx = f32(2u * (t % 8u) + 1u) * 0.125 - 1.0;
    let fy = f32(2u * (t / 8u) + 1u) * 0.125 - 1.0;
    let l = sp_oct_point(fx, fy).w;
    return 0.0625 / (l * l * l);
}

fn sp_weigh(p: SpProbe, q: u32) -> f32 {
    let qp = sp_read(q);
    if ((qp.flags & SP_VALID) == 0u) {
        return 0.0;
    }
    return sp_plane_weight(p.pos, p.normal, p.depth, qp.pos, qp.normal);
}

@compute @workgroup_size(64)
fn sp_filter(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) t: u32) {
    let slot = wg.x + wg.y * 32768u;
    let uniform = sp_uniform_count();
    let in_range = slot < 5u * uniform;
    var p = SpProbe(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec2<u32>(0u), 0u, 0u);
    if (in_range) {
        p = sp_read(slot);
    }
    if (t == 0u) {
        wg_flags = select(0u, p.flags, in_range);
    }
    let flags = workgroupUniformLoad(&wg_flags);
    if ((flags & SP_VALID) == 0u) {
        if (in_range && t < 3u) {
            sp_sh[3u * slot + t] = vec4<f32>(0.0);
        }
        if (in_range && t == 0u && slot < uniform) {
            tiles[2u * slot] = vec4<f32>(0.0);
            tiles[2u * slot + 1u] = vec4<f32>(0.0);
        }
        return;
    }
    // The neighbours: itself, then a uniform probe's eight or an adaptive probe's four.
    var nb: array<u32, 9>;
    var nw: array<f32, 9>;
    for (var k = 0u; k < 9u; k = k + 1u) {
        nb[k] = slot;
        nw[k] = 0.0;
    }
    nw[0] = 1.0;
    let tx = spf.size.w;
    let ty = spf.misc.x;
    if (slot < uniform) {
        let i = i32(slot % tx);
        let j = i32(slot / tx);
        var k = 1u;
        for (var dj = -1; dj <= 1; dj = dj + 1) {
            for (var di = -1; di <= 1; di = di + 1) {
                if (di == 0 && dj == 0) {
                    continue;
                }
                let x = i + di;
                let y = j + dj;
                if (x >= 0 && y >= 0 && x < i32(tx) && y < i32(ty)) {
                    let q = u32(x) + u32(y) * tx;
                    nb[k] = q;
                    nw[k] = sp_weigh(p, q);
                }
                k = k + 1u;
            }
        }
    } else {
        let c = sp_corners(p.pixel);
        for (var k = 0u; k < 4u; k = k + 1u) {
            nb[1u + k] = c.slot[k];
            nw[1u + k] = sp_weigh(p, c.slot[k]);
        }
    }
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var k = 0u; k < 9u; k = k + 1u) {
        let w = nw[k];
        if (w <= 0.0) {
            continue;
        }
        let c = sp_unpack(sp_radiance[nb[k] * 64u + t]);
        sum = vec3<f32>(sum.x + c.x * w, sum.y + c.y * w, sum.z + c.z * w);
        wsum = wsum + w;
    }
    let l = sum * (1.0 / wsum);
    let d = sp_texel_dir(t);
    let sa = sp_texel_solid_angle(t) * spf.params.x;
    for (var ch = 0u; ch < 3u; ch = ch + 1u) {
        let v = l[ch] * sa;
        wg_contrib[3u * t + ch] = vec4<f32>(v * 0.282095, v * 0.488603 * d.x, v * 0.488603 * d.y,
            v * 0.488603 * d.z);
    }
    wg_exact[t] = l * (sa * max(sp_dot(d, p.normal), 0.0));
    workgroupBarrier();
    if (t < 3u) {
        var acc = vec4<f32>(0.0);
        var ex = 0.0;
        for (var u = 0u; u < 64u; u = u + 1u) {
            let c = wg_contrib[3u * u + t];
            acc = vec4<f32>(acc.x + c.x, acc.y + c.y, acc.z + c.z, acc.w + c.w);
            ex = ex + wg_exact[u][t];
        }
        // Fitted to the exact irradiance at the probe's normal (`project_sh_at` in the twin).
        let a0 = 3.14159265 * 0.282095;
        let a1 = 2.0 * 3.14159265 / 3.0 * 0.488603;
        let el1 = a0 * acc.x + a1 * (acc.y * p.normal.x + acc.z * p.normal.y + acc.w * p.normal.z);
        if (el1 > 1e-4) {
            acc = acc * clamp(ex / el1, 0.0, SP_SH_FIT_MAX);
        }
        sp_sh[3u * slot + t] = acc;
        wg_tile[t] = ex;
    }
    workgroupBarrier();
    if (t == 0u && slot < uniform) {
        let x = 0.2126 * wg_tile[0] + 0.7152 * wg_tile[1] + 0.0722 * wg_tile[2];
        let st = sp_tile_update(p, x);
        tiles[2u * slot] = st[0];
        tiles[2u * slot + 1u] = st[1];
    }
}

// A uniform tile's change test (`tile_update` in the twin): its probe's exact irradiance at its
// normal, as luminance, against last frame's statistics of the tile its pixel came from.
fn sp_tile_update(p: SpProbe, x: f32) -> array<vec4<f32>, 2> {
    var prev = vec4<f32>(0.0);
    var drift = 0.0;
    if ((spf.misc.w & 1u) != 0u) {
        let w = spf.size.x;
        let h = spf.size.y;
        let m = textureLoad(motion_tex, vec2<i32>(p.pixel), 0).xy;
        let u = (f32(p.pixel.x) + 0.5) / f32(w) - m.x;
        let v = (f32(p.pixel.y) + 0.5) / f32(h) - m.y;
        if (u >= 0.0 && u < 1.0 && v >= 0.0 && v < 1.0) {
            let qx = min(u32(u * f32(w)), w - 1u) / spf.size.z;
            let qy = min(u32(v * f32(h)), h - 1u) / spf.size.z;
            let q = qx + qy * spf.size.w;
            prev = prev_tiles[2u * q];
            drift = prev_tiles[2u * q + 1u].x;
        }
    }
    let zero = vec4<f32>(0.0);
    if (prev.z < 1.0 || abs(prev.w - p.depth) > SP_TILE_DEPTH * p.depth) {
        return array<vec4<f32>, 2>(vec4<f32>(x, SP_TILE_VAR0, 1.0, p.depth), zero);
    }
    let sd = (x - prev.x) / max(prev.x, 1e-3);
    let r = abs(sd);
    let d = drift + (sd - drift) * SP_DRIFT_BLEND;
    let e = sd - d;
    let rv = prev.y + (min(e * e, SP_CHANGE_SIGMAS * SP_CHANGE_SIGMAS * prev.y) - prev.y)
        * SP_TILE_VAR_BLEND;
    let lr = abs(log(max(x, 1e-6) / max(prev.x, 1e-6)));
    if (r > SP_CHANGE_SIGMAS * sqrt(prev.y) && lr > log(SP_CHANGE_RATIO)) {
        return array<vec4<f32>, 2>(vec4<f32>(x, rv, 1.0, p.depth), zero);
    }
    var k = min(prev.z + 1.0, SP_MAX_HISTORY + SP_SETTLE);
    if (abs(d) > SP_DRIFT_SIGMAS * sqrt(prev.y * SP_DRIFT_BLEND / (2.0 - SP_DRIFT_BLEND))) {
        k = min(k, SP_SETTLE + SP_DRIFT_HISTORY);
    }
    let mean = prev.x + (x - prev.x) / sp_history_cap(k);
    return array<vec4<f32>, 2>(vec4<f32>(mean, rv, k, p.depth), vec4<f32>(d, 0.0, 0.0, 0.0));
}
"#;

const GATHER_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> spf: SpFrame;
@group(0) @binding(1) var depth_tex: texture_2d<f32>;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
@group(0) @binding(3) var motion_tex: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> records: array<vec4<u32>>;
@group(0) @binding(5) var<storage, read> sp_sh: array<vec4<f32>>;
@group(0) @binding(6) var prev_history: texture_2d<f32>;
@group(0) @binding(7) var prev_depth_tex: texture_2d<f32>;
@group(0) @binding(8) var history_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var depth_out: texture_storage_2d<r32float, write>;
@group(0) @binding(10) var diffuse_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(11) var<storage, read> tiles: array<vec4<f32>>;

fn sp_depth(p: vec2<u32>) -> f32 {
    return textureLoad(depth_tex, vec2<i32>(p), 0).x;
}

const SP_ROUND_SALT: u32 = 0x68e31da4u;

// `round_half` in the twin: `v` (at least 0) to one of the two halves around it, the upper
// with the chance that rounds without bias, so the store converts it exactly.
fn sp_round_half(v: f32, u: f32) -> f32 {
    if (v <= 0.0) {
        return 0.0;
    }
    if (v >= 65504.0) {
        return 65504.0;
    }
    let e = i32((bitcast<u32>(v) >> 23u) & 0xffu) - 127;
    var lo = 0.0;
    var step = 0.0;
    if (e < -14) {
        step = bitcast<f32>(u32(-24 + 127) << 23u);
        lo = floor(v / step) * step;
    } else {
        step = bitcast<f32>(u32(e - 10 + 127) << 23u);
        lo = bitcast<f32>(bitcast<u32>(v) & 0xffffe000u);
    }
    return select(lo, lo + step, u * step < v - lo);
}

fn sp_irradiance(slot: u32, n: vec3<f32>) -> vec3<f32> {
    let a0 = 3.14159265 * 0.282095;
    let a1 = 2.0 * 3.14159265 / 3.0 * 0.488603;
    var e = vec3<f32>(0.0);
    for (var c = 0u; c < 3u; c = c + 1u) {
        let s = sp_sh[3u * slot + c];
        e[c] = max(a0 * s.x + a1 * (s.y * n.x + s.z * n.y + s.w * n.z), 0.0);
    }
    return e;
}

@compute @workgroup_size(8, 8, 1)
fn sp_gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = spf.size.x;
    let h = spf.size.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let px = gid.xy;
    let ip = vec2<i32>(px);
    let depth = sp_depth(px);
    if (depth <= 0.0) {
        textureStore(history_out, ip, vec4<f32>(0.0));
        textureStore(depth_out, ip, vec4<f32>(0.0));
        textureStore(diffuse_out, ip, vec4<f32>(0.0));
        return;
    }
    let pos = sp_to_world(sp_view_pos(vec2<f32>(f32(px.x) + 0.5, f32(px.y) + 0.5), depth));
    let n = sp_oct_decode(textureLoad(normal_tex, ip, 0).xy);
    // The probes.
    let c = sp_corners(px);
    let half = spf.size.z / 2u;
    let adaptive = sp_uniform_count() + px.x / half + (px.y / half) * 2u * spf.size.w;
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    // The longest history the tiles it reads allow (`gather` in the twin).
    var cap = SP_MAX_HISTORY;
    for (var k = 0u; k < 5u; k = k + 1u) {
        var slot = adaptive;
        var bw = 1.0;
        if (k < 4u) {
            slot = c.slot[k];
            bw = c.w[k];
        }
        let p = sp_read(slot);
        if ((p.flags & SP_VALID) == 0u || bw <= 0.0) {
            continue;
        }
        let pw = bw * sp_plane_weight(pos, n, depth, p.pos, p.normal);
        if (pw <= 0.0) {
            continue;
        }
        if (k < 4u) {
            cap = min(cap, sp_history_cap(tiles[2u * slot].z));
        }
        let e = sp_irradiance(slot, n);
        sum = sum + e * pw;
        wsum = wsum + pw;
    }
    var e = vec3<f32>(0.0);
    var validity = 0.0;
    if (wsum > 1e-3) {
        e = sum * (1.0 / wsum);
        validity = min(wsum / SP_ADAPTIVE_MIN_WEIGHT, 1.0);
    } else {
        // No probe on the pixel's plane: the nearby ones by distance alone (LGT-42).
        var bsum = 0.0;
        var fsum = vec3<f32>(0.0);
        for (var k = 0u; k < 5u; k = k + 1u) {
            var slot = adaptive;
            var bw = 1.0;
            if (k < 4u) {
                slot = c.slot[k];
                bw = c.w[k];
            }
            let p = sp_read(slot);
            if ((p.flags & SP_VALID) == 0u || bw <= 0.0) {
                continue;
            }
            fsum = fsum + sp_irradiance(slot, n) * bw;
            bsum = bsum + bw;
        }
        if (bsum > 1e-3) {
            e = fsum * (1.0 / bsum);
            validity = SP_FALLBACK_VALIDITY;
        }
    }
    var out = e;
    var count = 1.0;
    // `reprojected` in the twin.
    if ((spf.misc.w & 1u) != 0u && wsum > 1e-3) {
        let m = textureLoad(motion_tex, ip, 0).xy;
        let u = (f32(px.x) + 0.5) / f32(w) - m.x;
        let v = (f32(px.y) + 0.5) / f32(h) - m.y;
        if (u >= 0.0 && u < 1.0 && v >= 0.0 && v < 1.0) {
            let q = vec2<i32>(i32(min(u32(u * f32(w)), w - 1u)), i32(min(u32(v * f32(h)), h - 1u)));
            let pd = textureLoad(prev_depth_tex, q, 0).x;
            if (abs(pd - depth) <= SP_HISTORY_DEPTH * depth) {
                let hist = textureLoad(prev_history, q, 0);
                count = max(min(hist.w + 1.0, cap), 1.0);
                let a = 1.0 / count;
                out = hist.xyz + (e - hist.xyz) * a;
            }
        }
    }
    // An unbiased rounding to the history's halves (`round_half` in the twin).
    let u = sp_unit(sp_hash(spf.misc.z ^ sp_hash((px.x + px.y * w) ^ SP_ROUND_SALT)));
    let hist_out = vec3<f32>(sp_round_half(out.x, u), sp_round_half(out.y, u),
        sp_round_half(out.z, u));
    textureStore(history_out, ip, vec4<f32>(hist_out, count));
    textureStore(depth_out, ip, vec4<f32>(depth, 0.0, 0.0, 0.0));
    textureStore(diffuse_out, ip, vec4<f32>(out, validity));
}
"#;

// The GI debug views (LGT-41). `card_radiance` as in `SURFACE_CACHE_TRACE_WGSL`, but with w 0
// where no resident card sees the hit, so the view can mark it.
const DEBUG_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> frame: ScFrame;
@group(0) @binding(1) var<storage, read> scene: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> sdf: array<u32>;
@group(0) @binding(3) var<storage, read> gsdf: array<u32>;
@group(0) @binding(4) var<storage, read> gsdf_cells: array<u32>;
@group(0) @binding(5) var albedo_tex: texture_2d<f32>;
@group(0) @binding(6) var normal_depth_tex: texture_2d<f32>;
@group(0) @binding(7) var radiance_tex: texture_2d<f32>;
@group(0) @binding(8) var<storage, read> probes: array<u32>;
@group(0) @binding(9) var<uniform> spf: SpFrame;
@group(0) @binding(10) var depth_tex: texture_2d<f32>;
@group(0) @binding(11) var normal_tex: texture_2d<f32>;
@group(0) @binding(12) var diffuse_out: texture_storage_2d<rgba16float, write>;

const SP_DEBUG_MISS: vec3<f32> = vec3<f32>(1.0, 0.0, 1.0);

fn sp_debug_card(o: vec3<f32>, d: vec3<f32>, hit: ScHit) -> vec4<f32> {
    let inst = sc_instance(hit.instance);
    let pm = sc_to_mesh(inst, o + d * hit.t);
    let nm = sc_field_normal(inst.field, pm);
    let voxel = sc_field_voxel(inst.field);
    var best = -1.0;
    var best_at = SC_NONE;
    for (var c = inst.card_first; c < inst.card_first + inst.card_count; c = c + 1u) {
        let card = sc_card(c);
        if (!card.lit) {
            continue;
        }
        let facing = sc_dot(nm, sc_axis_dir(card.axis));
        if (facing <= 0.1 || (best_at != SC_NONE && facing <= best)) {
            continue;
        }
        let at = sc_card_texel(card, pm, voxel);
        if (at == SC_NONE) {
            continue;
        }
        best = facing;
        best_at = at;
    }
    if (best_at == SC_NONE) {
        return vec4<f32>(0.0);
    }
    let w = frame.misc.y;
    let r = textureLoad(radiance_tex, vec2<i32>(i32(best_at % w), i32(best_at / w)), 0).rgb;
    return vec4<f32>(r, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn sp_debug(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= spf.size.x || gid.y >= spf.size.y) {
        return;
    }
    let ip = vec2<i32>(gid.xy);
    let depth = textureLoad(depth_tex, ip, 0).x;
    if (depth <= 0.0) {
        textureStore(diffuse_out, ip, vec4<f32>(0.0));
        return;
    }
    let pos = sp_to_world(sp_view_pos(vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5), depth));
    let n = sp_oct_decode(textureLoad(normal_tex, ip, 0).xy);
    // Two of the clipmap's finest voxels off the surface, back into it.
    let off = max(2.0 * frame.clip_min[0].w, 0.05);
    var c = SP_DEBUG_MISS;
    if (u32(spf.params.y) == 1u) {
        let o = pos + n * off;
        let hit = sdf_trace(o, -n, 2.0 * off);
        if (sc_is_hit(hit)) {
            let r = sp_debug_card(o, -n, hit);
            if (r.w > 0.0) {
                c = r.xyz;
            }
        }
    } else {
        let rc = rc_sample(pos + n * off, n);
        if (rc.w > 0.0) {
            c = rc.xyz;
        }
    }
    textureStore(diffuse_out, ip, vec4<f32>(c, 1.0));
}
"#;

type Pipeline = (PipelineHandle, BindGroupLayout);

struct Pipelines {
    hzb: Pipeline,
    place: Pipeline,
    trace: Pipeline,
    filter: Pipeline,
    gather: Pipeline,
    debug: Pipeline,
}

/// The screen probes' GPU resources for one view size.
pub struct ScreenProbesGpu {
    layout: ScreenProbeLayout,
    rays: u32,
    uniform: Buffer,
    hzb: Buffer,
    records: Buffer,
    radiance: Buffer,
    sh: Buffer,
    history: [Texture; 2],
    depth: [Texture; 2],
    /// Each uniform tile's change statistics (LGT-46), this frame's and last frame's by parity.
    tiles: [Buffer; 2],
    diffuse: Texture,
    dummy: Texture,
    /// The history written this frame: the other is last frame's.
    parity: usize,
    history_valid: bool,
    /// Frames run without a history: the first, and each after a reset (a camera cut).
    history_resets: Arc<AtomicU64>,
    pipelines: Pipelines,
}

/// One frame's five dispatches, copyable into a graph pass; the G-buffer textures are bound
/// when recorded.
#[derive(Clone)]
pub(crate) struct ScreenProbeDispatch {
    uniform: Buffer,
    hzb: Buffer,
    records: Buffer,
    radiance: Buffer,
    sh: Buffer,
    prev_history: Texture,
    prev_depth: Texture,
    history: Texture,
    depth: Texture,
    prev_tiles: Buffer,
    tiles: Buffer,
    diffuse: Texture,
    dummy: Texture,
    surface: Vec<BindingResource>,
    pipelines: [Pipeline; 5],
    groups: [[u32; 2]; 5],
    /// The debug pass, when a debug view is shown.
    debug: Option<Pipeline>,
    /// The uniform's flags word as prepared, and the reset counter, for [`Self::record_cut`].
    flags: u32,
    resets: Arc<AtomicU64>,
}

fn groups_for(n: u32) -> [u32; 2] {
    [n.clamp(1, DISPATCH_X), n.div_ceil(DISPATCH_X).max(1)]
}

impl ScreenProbeDispatch {
    /// Records the five passes, each timed by `timer` when given.
    pub(crate) fn record(
        &self,
        encoder: &mut CommandEncoder,
        inputs: &ScreenTextures,
        timer: Option<&GpuTimer>,
    ) {
        for (stage, name) in SCREEN_PROBE_PASSES.into_iter().enumerate() {
            self.record_stage(stage, encoder, inputs, timer.and_then(|t| t.pass(name)));
        }
        self.record_debug(
            encoder,
            inputs,
            timer.and_then(|t| t.pass(SCREEN_PROBE_DEBUG_PASS)),
        );
    }

    /// A camera cut found at record time (the graph's history of the view was dropped: the
    /// renderer's `reset_history`, a resize): this frame runs without the probes' history or
    /// last frame's lit HDR. Recorded before the first pass.
    pub(crate) fn record_cut(&self, encoder: &mut CommandEncoder) {
        if self.flags & 1 != 0 {
            self.resets.fetch_add(1, Ordering::Relaxed);
        }
        // The flags are the eighth word: `misc.w`.
        encoder.update_buffer(self.uniform, 28, &(self.flags & !3).to_le_bytes());
    }

    /// Whether this frame runs [`SCREEN_PROBE_DEBUG_PASS`].
    pub(crate) fn has_debug(&self) -> bool {
        self.debug.is_some()
    }

    /// Records [`SCREEN_PROBE_DEBUG_PASS`], after the gather, when a debug view is shown.
    pub(crate) fn record_debug(
        &self,
        encoder: &mut CommandEncoder,
        inputs: &ScreenTextures,
        stamps: Option<PassTimestamps>,
    ) {
        let Some(pipeline) = self.debug else {
            return;
        };
        let mut bindings = self.surface.clone();
        bindings.extend([
            BindingResource::buffer(self.uniform),
            BindingResource::Texture(inputs.depth),
            BindingResource::Texture(inputs.normal),
            BindingResource::TextureMip {
                texture: self.diffuse,
                mip: 0,
            },
        ]);
        SurfaceCacheDispatch::record(
            encoder,
            SCREEN_PROBE_DEBUG_PASS,
            pipeline,
            &bindings,
            self.groups[4],
            stamps,
        );
    }

    /// Records pass `stage` of [`SCREEN_PROBE_PASSES`].
    pub(crate) fn record_stage(
        &self,
        stage: usize,
        encoder: &mut CommandEncoder,
        inputs: &ScreenTextures,
        stamps: Option<PassTimestamps>,
    ) {
        let tex = BindingResource::Texture;
        let buf = BindingResource::buffer;
        let hdr = inputs.hdr_history.unwrap_or(self.dummy);
        let bindings = match stage {
            0 => vec![buf(self.uniform), tex(inputs.depth), buf(self.hzb)],
            1 => vec![
                buf(self.uniform),
                tex(inputs.depth),
                tex(inputs.normal),
                tex(inputs.motion),
                tex(self.prev_depth),
                buf(self.records),
            ],
            2 => {
                let mut trace = self.surface.clone();
                trace.extend([
                    buf(self.uniform),
                    tex(inputs.depth),
                    tex(inputs.motion),
                    tex(hdr),
                    buf(self.hzb),
                    buf(self.records),
                    buf(self.radiance),
                ]);
                trace
            }
            3 => vec![
                buf(self.uniform),
                buf(self.records),
                buf(self.radiance),
                buf(self.sh),
                tex(inputs.motion),
                buf(self.prev_tiles),
                buf(self.tiles),
            ],
            _ => vec![
                buf(self.uniform),
                tex(inputs.depth),
                tex(inputs.normal),
                tex(inputs.motion),
                buf(self.records),
                buf(self.sh),
                tex(self.prev_history),
                tex(self.prev_depth),
                BindingResource::TextureMip {
                    texture: self.history,
                    mip: 0,
                },
                BindingResource::TextureMip {
                    texture: self.depth,
                    mip: 0,
                },
                BindingResource::TextureMip {
                    texture: self.diffuse,
                    mip: 0,
                },
                buf(self.tiles),
            ],
        };
        let stage = stage.min(4);
        SurfaceCacheDispatch::record(
            encoder,
            SCREEN_PROBE_PASSES[stage],
            self.pipelines[stage],
            &bindings,
            self.groups[stage],
            stamps,
        );
    }
}

impl ScreenProbesGpu {
    /// The buffers, textures and pipelines for `settings` at a render size.
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        settings: ScreenProbeSettings,
        width: u32,
        height: u32,
    ) -> Result<Self, LightingError> {
        let settings = settings.clamped();
        let layout = ScreenProbeLayout::new(settings, width, height);
        let storage = BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC;
        let total = u64::from(layout.total());
        let buffer = |label: &str, bytes: u64, usage| {
            device.create_buffer(&BufferDesc::new(label, bytes.max(16), usage))
        };
        let uniform = buffer(
            "lighting.screen_probes.frame",
            UNIFORM_BYTES,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        )?;
        let hzb = buffer(
            "lighting.screen_probes.hzb",
            u64::from(layout.hzb_len()) * 4,
            storage,
        )?;
        let records = buffer("lighting.screen_probes.records", total * 48, storage)?;
        let radiance = buffer(
            "lighting.screen_probes.radiance",
            total * SCREEN_PROBE_TEXELS as u64 * 4,
            storage,
        )?;
        let sh = buffer(SCREEN_PROBE_SH, total * 48, storage)?;
        let tile_bytes = u64::from(layout.uniform()) * 32;
        let tiles = [
            buffer("lighting.screen_probes.tiles", tile_bytes, storage)?,
            buffer("lighting.screen_probes.tiles", tile_bytes, storage)?,
        ];
        let usage = TextureUsage::STORAGE | TextureUsage::SAMPLED | TextureUsage::COPY_SRC;
        let texture = |label: &str, format| {
            device.create_texture(&TextureDesc::d2(
                label,
                layout.width,
                layout.height,
                format,
                usage,
            ))
        };
        let history = [
            texture("lighting.screen_probes.history", Format::Rgba16Float)?,
            texture("lighting.screen_probes.history", Format::Rgba16Float)?,
        ];
        let depth = [
            texture("lighting.screen_probes.depth", Format::R32Float)?,
            texture("lighting.screen_probes.depth", Format::R32Float)?,
        ];
        let diffuse = texture(SCREEN_PROBE_DIFFUSE, Format::Rgba16Float)?;
        let dummy = device.create_texture(&TextureDesc::d2(
            "lighting.screen_probes.no_history",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        Ok(Self {
            layout,
            rays: settings.rays,
            uniform,
            hzb,
            records,
            radiance,
            sh,
            history,
            depth,
            tiles,
            diffuse,
            dummy,
            parity: 0,
            history_valid: false,
            history_resets: Arc::new(AtomicU64::new(0)),
            pipelines: pipelines(device, shaders)?,
        })
    }

    /// Whether this GPU state holds `settings` at this render size.
    pub fn fits(&self, settings: ScreenProbeSettings, width: u32, height: u32) -> bool {
        let s = settings.clamped();
        self.layout == ScreenProbeLayout::new(s, width, height) && self.rays == s.rays
    }

    /// Forgets the history (a camera cut).
    pub fn reset_history(&mut self) {
        self.history_valid = false;
    }

    /// Frames prepared without a history: the first, and each after
    /// [`ScreenProbesGpu::reset_history`].
    pub fn history_resets(&self) -> u64 {
        self.history_resets.load(Ordering::Relaxed)
    }

    /// GPU bytes held: buffers and textures (LGT-41's memory report).
    pub fn gpu_bytes(&self, device: &Device) -> u64 {
        let buffers: u64 = [self.uniform, self.hzb, self.records, self.radiance, self.sh]
            .into_iter()
            .chain(self.tiles)
            .map(|b| crate::sdf_gi::buffer_bytes(device, b))
            .sum();
        let textures: u64 = self
            .history
            .into_iter()
            .chain(self.depth)
            .chain([self.diffuse, self.dummy])
            .map(|t| crate::sdf_gi::texture_bytes(device, t))
            .sum();
        buffers + textures
    }

    /// The gather's output ([`SCREEN_PROBE_DIFFUSE`]), written by the last frame recorded.
    pub fn diffuse_texture(&self) -> Texture {
        self.diffuse
    }

    /// The probes' SH ([`SCREEN_PROBE_SH`]).
    pub fn sh_buffer(&self) -> Buffer {
        self.sh
    }

    pub fn layout(&self) -> ScreenProbeLayout {
        self.layout
    }

    /// Writes the frame's uniform and returns its dispatch; flips the history for the next
    /// frame. `None` when the surface cache holds no scene.
    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        view: &ScreenView,
        hdr_history: bool,
        surface: &SurfaceCacheGpu,
        radiance: &RadianceCacheGpu,
        debug: ScreenProbeDebug,
    ) -> Result<Option<ScreenProbeDispatch>, LightingError> {
        let (Some(scene), Some(sdf), Some((gsdf, gsdf_cells))) = (
            surface.scene_buffer(),
            surface.sdf_buffer(),
            surface.clipmap_buffers(),
        ) else {
            return Ok(None);
        };
        let l = self.layout;
        let mut flags = 0u32;
        if self.history_valid {
            flags |= 1;
        } else {
            self.history_resets.fetch_add(1, Ordering::Relaxed);
        }
        if hdr_history {
            flags |= 2;
        }
        let mut words: Vec<u32> = vec![
            l.width,
            l.height,
            l.spacing,
            l.tiles[0],
            l.tiles[1],
            self.rays,
            view.frame as u32,
            flags,
        ];
        let f = |v: f32| v.to_bits();
        words.extend(view.proj.map(f));
        for r in view.rotation {
            words.extend([f(r[0]), f(r[1]), f(r[2]), 0]);
        }
        words.extend([f(solid_angle_scale()), f(debug.code() as f32), 0, 0]);
        for (size, offset) in l.hzb_levels() {
            words.extend([size[0], size[1], offset, 0]);
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        device.write_buffer(self.uniform, 0, &bytes)?;
        let (cur, prev) = (self.parity, 1 - self.parity);
        let total = l.total();
        let dispatch = ScreenProbeDispatch {
            uniform: self.uniform,
            hzb: self.hzb,
            records: self.records,
            radiance: self.radiance,
            sh: self.sh,
            prev_history: self.history[prev],
            prev_depth: self.depth[prev],
            history: self.history[cur],
            depth: self.depth[cur],
            prev_tiles: self.tiles[prev],
            tiles: self.tiles[cur],
            diffuse: self.diffuse,
            dummy: self.dummy,
            surface: vec![
                BindingResource::buffer(surface.frame_buffer()),
                BindingResource::buffer(scene),
                BindingResource::buffer(sdf),
                BindingResource::buffer(gsdf),
                BindingResource::buffer(gsdf_cells),
                BindingResource::Texture(surface.albedo_texture()),
                BindingResource::Texture(surface.normal_depth_texture()),
                BindingResource::Texture(surface.radiance_texture()),
                BindingResource::buffer(radiance.probes_buffer()),
            ],
            pipelines: [
                self.pipelines.hzb,
                self.pipelines.place,
                self.pipelines.trace,
                self.pipelines.filter,
                self.pipelines.gather,
            ],
            groups: [
                groups_for(l.hzb_len().div_ceil(64)),
                groups_for(total.div_ceil(64)),
                groups_for(total),
                groups_for(total),
                [l.width.div_ceil(8), l.height.div_ceil(8)],
            ],
            debug: (debug != ScreenProbeDebug::Off).then_some(self.pipelines.debug),
            flags,
            resets: self.history_resets.clone(),
        };
        self.parity = prev;
        self.history_valid = true;
        Ok(Some(dispatch))
    }

    /// Runs a frame of the probes on its own submission, after the caches' update of the same
    /// frame (tests and tools; the feature adds the same dispatches to its graph). Each pass is
    /// timed by `timer` when given.
    pub fn update(
        &mut self,
        device: &Device,
        view: &ScreenView,
        inputs: &ScreenTextures,
        surface: &SurfaceCacheGpu,
        radiance: &RadianceCacheGpu,
        timer: Option<&GpuTimer>,
    ) -> Result<(), LightingError> {
        self.update_with_debug(
            device,
            view,
            inputs,
            surface,
            radiance,
            ScreenProbeDebug::Off,
            timer,
        )
    }

    /// [`ScreenProbesGpu::update`] with a debug view's pass after the gather (LGT-41).
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_debug(
        &mut self,
        device: &Device,
        view: &ScreenView,
        inputs: &ScreenTextures,
        surface: &SurfaceCacheGpu,
        radiance: &RadianceCacheGpu,
        debug: ScreenProbeDebug,
        timer: Option<&GpuTimer>,
    ) -> Result<(), LightingError> {
        let Some(dispatch) = self.prepare(
            device,
            view,
            inputs.hdr_history.is_some(),
            surface,
            radiance,
            debug,
        )?
        else {
            return Ok(());
        };
        if let Some(t) = timer {
            t.begin_frame();
        }
        device.submit_with("lighting.screen_probes", |encoder| {
            dispatch.record(encoder, inputs, timer);
            if let Some(t) = timer {
                t.resolve(encoder);
            }
        });
        Ok(())
    }

    fn words(
        &self,
        device: &Device,
        buffer: Buffer,
        bytes: u64,
    ) -> Result<Vec<u32>, LightingError> {
        let bytes = device.read_buffer(buffer, 0, bytes)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect())
    }

    /// The probe records as placed by the last frame.
    pub fn read_probes(&self, device: &Device) -> Result<Vec<ScreenProbe>, LightingError> {
        let total = u64::from(self.layout.total());
        let w = self.words(device, self.records, total * 48)?;
        let f = f32::from_bits;
        Ok(w.as_chunks::<12>()
            .0
            .iter()
            .map(|r| ScreenProbe {
                pos: [f(r[0]), f(r[1]), f(r[2])],
                depth: f(r[3]),
                normal: [f(r[4]), f(r[5]), f(r[6])],
                pixel: [r[8] & 0xffff, r[8] >> 16],
                flags: r[9],
                rays: r[10],
            })
            .collect())
    }

    /// The probes' RGB9E5 radiance, 64 words a slot.
    pub fn read_radiance(&self, device: &Device) -> Result<Vec<u32>, LightingError> {
        let total = u64::from(self.layout.total());
        self.words(
            device,
            self.radiance,
            total * SCREEN_PROBE_TEXELS as u64 * 4,
        )
    }

    /// The probes' L1 SH.
    pub fn read_sh(&self, device: &Device) -> Result<Vec<[[f32; 4]; 3]>, LightingError> {
        let total = u64::from(self.layout.total());
        let w = self.words(device, self.sh, total * 48)?;
        Ok(w.as_chunks::<12>()
            .0
            .iter()
            .map(|r| std::array::from_fn(|c| std::array::from_fn(|k| f32::from_bits(r[4 * c + k]))))
            .collect())
    }

    /// Each uniform tile's change statistics as the last frame recorded wrote them
    /// ([`crate::screen_probes::tile_update`]'s layout).
    pub fn read_tiles(&self, device: &Device) -> Result<Vec<[f32; 8]>, LightingError> {
        let n = u64::from(self.layout.uniform());
        let w = self.words(device, self.tiles[1 - self.parity], n * 32)?;
        Ok(w.as_chunks::<8>()
            .0
            .iter()
            .map(|r| r.map(f32::from_bits))
            .collect())
    }

    /// The gather's output.
    pub fn read_diffuse(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError> {
        Ok(device.read_texture_f32(self.diffuse)?)
    }

    pub fn destroy(self, device: &Device) {
        for b in [self.uniform, self.hzb, self.records, self.radiance, self.sh]
            .into_iter()
            .chain(self.tiles)
        {
            device.destroy_buffer(b);
        }
        for t in self
            .history
            .into_iter()
            .chain(self.depth)
            .chain([self.diffuse, self.dummy])
        {
            device.destroy_texture(t);
        }
    }
}

fn pipelines(device: &Device, shaders: &ShaderLibrary) -> Result<Pipelines, RenderError> {
    let c = ShaderStages::COMPUTE;
    let tex = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: false },
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    let store = |format| BindingType::StorageTexture {
        format,
        access: StorageAccess::WriteOnly,
        dimension: ViewDimension::D2,
    };
    let u = BindingType::UniformBuffer;
    let ro = BindingType::STORAGE_READ;
    let rw = BindingType::STORAGE_RW;
    let make = |label: &str,
                entries: &[(ShaderStages, BindingType)],
                source: String,
                entry: &str|
     -> Result<Pipeline, RenderError> {
        let group = layout(device, label, entries)?;
        let handle = create_pipeline(
            device,
            shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: label.into(),
                shader: shaders.stage(&source, entry),
                layouts: vec![group],
                push_constant_bytes: 0,
            }),
        )?;
        Ok((handle, group))
    };
    let hzb = make(
        SCREEN_PROBE_HZB_PASS,
        &[(c, u), (c, tex), (c, rw)],
        format!("{COMMON_WGSL}{HZB_WGSL}"),
        "sp_hzb",
    )?;
    let place = make(
        SCREEN_PROBE_PLACE_PASS,
        &[(c, u), (c, tex), (c, tex), (c, tex), (c, tex), (c, rw)],
        format!("{COMMON_WGSL}{PLACE_WGSL}"),
        "sp_place",
    )?;
    let trace = make(
        SCREEN_PROBE_TRACE_PASS,
        &[
            (c, u),
            (c, ro),
            (c, ro),
            (c, ro),
            (c, ro),
            (c, tex),
            (c, tex),
            (c, tex),
            (c, ro),
            (c, u),
            (c, tex),
            (c, tex),
            (c, tex),
            (c, ro),
            (c, ro),
            (c, rw),
        ],
        format!(
            "const TRACE_M: f32 = {SURFACE_CACHE_TRACE_M:?};\n{COMMON_WGSL}{TRACE_WGSL}{RECORD_WGSL}{PACK_WGSL}{SURFACE_CACHE_TRACE_WGSL}"
        ),
        "sp_trace",
    )?;
    let filter = make(
        SCREEN_PROBE_FILTER_PASS,
        &[
            (c, u),
            (c, ro),
            (c, ro),
            (c, rw),
            (c, tex),
            (c, ro),
            (c, rw),
        ],
        format!("{COMMON_WGSL}{FILTER_WGSL}{RECORD_WGSL}"),
        "sp_filter",
    )?;
    let gather = make(
        SCREEN_PROBE_GATHER_PASS,
        &[
            (c, u),
            (c, tex),
            (c, tex),
            (c, tex),
            (c, ro),
            (c, ro),
            (c, tex),
            (c, tex),
            (c, store(Format::Rgba16Float)),
            (c, store(Format::R32Float)),
            (c, store(Format::Rgba16Float)),
            (c, ro),
        ],
        format!("{COMMON_WGSL}{GATHER_WGSL}{RECORD_WGSL}"),
        "sp_gather",
    )?;
    let debug = make(
        SCREEN_PROBE_DEBUG_PASS,
        &[
            (c, u),
            (c, ro),
            (c, ro),
            (c, ro),
            (c, ro),
            (c, tex),
            (c, tex),
            (c, tex),
            (c, ro),
            (c, u),
            (c, tex),
            (c, tex),
            (c, store(Format::Rgba16Float)),
        ],
        format!(
            "const TRACE_M: f32 = {SURFACE_CACHE_TRACE_M:?};\n{COMMON_WGSL}{DEBUG_WGSL}{SURFACE_CACHE_TRACE_WGSL}"
        ),
        "sp_debug",
    )?;
    Ok(Pipelines {
        hzb,
        place,
        trace,
        filter,
        gather,
        debug,
    })
}
