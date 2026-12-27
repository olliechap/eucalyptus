//! The surface cache on the GPU (LGT-09): the atlas layers, the scene and field buffers, and
//! the two compute passes that relight a plan's tiles. [`CpuSurfaceCache`] is the twin: the
//! WGSL below does its arithmetic in the same order.
//!
//! [`CpuSurfaceCache`]: crate::surface_cache::CpuSurfaceCache

use euc_renderer::deferred::create_pipeline;
use euc_renderer::Recorder;
use euc_renderer::RenderError;
use euc_rhi::{
    f16_to_f32, f32_to_f16, BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc,
    BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, Format, PassTimestamps,
    PipelineDesc, PipelineHandle, SampleKind, ShaderLibrary, ShaderStages, StorageAccess, Texture,
    TextureDesc, TextureRegion, TextureUsage, ViewDimension,
};

use crate::card_capture_gpu::{
    CaptureSources, CardCaptureDispatch, CardCaptureGpu, CardCaptureStats,
};
use crate::gpu::layout;
use crate::lights::GpuLight;
use crate::mesh_sdf::{MESH_SDF_BRICK_SAMPLES, MESH_SDF_EMPTY};
use crate::radiance_cache::RadiancePlan;
use crate::sdf_clipmap::{CLIPMAP_CELL_VOXELS, CLIPMAP_LEVELS};
use crate::surface_cache::{
    CacheLighting, FrameInputs, FramePlan, SurfaceCache, BOUNCE_DIRECTIONS, SURFACE_CACHE_TRACE_M,
};
use crate::timing::GpuTimer;
use crate::LightingError;

/// The card attributes of the whole atlas, row-major (LGT-43): albedo (`Rgba8Unorm`, alpha 255
/// on valid texels), normal (mesh space) and depth, and emissive.
#[derive(Clone, Debug, PartialEq)]
pub struct CardAttributes {
    pub size: [u32; 2],
    pub albedo: Vec<[u8; 4]>,
    pub normal_depth: Vec<[f32; 4]>,
    pub emissive: Vec<[f32; 4]>,
}

/// Direct and indirect irradiance per atlas texel, row-major.
pub type Irradiance = (Vec<[f32; 4]>, Vec<[f32; 4]>);

/// The pass that lights a plan's card texels: direct and indirect irradiance.
pub const SURFACE_CACHE_LIGHT_PASS: &str = "lighting.surface_cache_light";
/// The pass that writes their radiance.
pub const SURFACE_CACHE_COMBINE_PASS: &str = "lighting.surface_cache_combine";
/// The radiance atlas (`Rgba16Float`, rgb nits, a = 1 where a valid texel was lit), imported
/// into every view's scope while the cache runs.
pub const SURFACE_CACHE_RADIANCE: &str = "lighting.surface_cache.radiance";
/// The instances and resident cards (`array<vec4<u32>>`, layout in
/// [`SURFACE_CACHE_TRACE_WGSL`]).
pub const SURFACE_CACHE_SCENE: &str = "lighting.surface_cache.scene";
/// The mesh fields: records, brick indices and bricks (`array<u32>`).
pub const SURFACE_CACHE_SDF: &str = "lighting.surface_cache.sdf";

/// Words a field record takes in [`SURFACE_CACHE_SDF`].
const FIELD_WORDS: usize = 16;
/// `vec4<u32>`s an instance takes in [`SURFACE_CACHE_SCENE`].
const INSTANCE_VEC4S: usize = 7;
/// `vec4<u32>`s a card takes.
const CARD_VEC4S: usize = 3;
/// Bytes of the frame uniform: six `vec4`s, the directions, then the clipmap's and the radiance
/// cache's parameters (a `vec4` and four arrays of four).
const FRAME_BYTES: u64 = 16 * (6 + BOUNCE_DIRECTIONS as u64 + 1 + 16);
/// The global distance-field clipmap's voxels (`array<u32>`, four voxels a word, LGT-39).
pub const GI_SDF_CLIPMAP: &str = "lighting.gi.sdf_clipmap";
/// Its cell table and instance lists (`array<u32>`).
pub const GI_SDF_CLIPMAP_LISTS: &str = "lighting.gi.sdf_clipmap_lists";
/// Workgroups along x before the dispatch wraps to y.
const DISPATCH_X: u32 = 32_768;

/// The trace and the card read, for any pass that binds the cache's `frame`, `scene`, `sdf`,
/// `gsdf`, `gsdf_cells`, `probes`, `albedo_tex`, `normal_depth_tex` and `radiance_tex` (the
/// radiance cache, LGT-39, and the screen probes, LGT-40).
///
/// `sdf_trace` sphere-traces the global distance-field clipmap (`gsdf`: per level and toroidal
/// cell, 512 voxels of a lower bound in 32nds of the level's voxel, four a word) and, where the
/// bound is under a voxel, the exact fields of the instances its cell lists (`gsdf_cells`:
/// `offset | count << 24` per level and window cell, then the lists); a ray that leaves the
/// clipmap returns `SC_ESCAPED`. `rc_sample` reads the radiance cache's probes (`probes`: a
/// state word a probe, then 64 RGB9E5 texels a probe).
///
/// `scene`: instance `i` at `7 i`: three rotation columns with scale, inverse scale and voxel
/// in `.w`, the camera-relative position, `(field, first card, cards, 0)`, then the
/// camera-relative bounds of its mesh grown by a voxel (min, max), which its field is never
/// nearer than; card `c` at
/// `frame.counts.z + 3 c`: its box's min and max (mesh space), then `(x | y << 16, w | h << 16,
/// axis | lit << 8, instance)`. `sdf`: field `f`'s 16 words at `16 f` (lattice min, voxel,
/// lattice max, band in voxels, bricks, index offset, brick offset, two-sided), its brick index
/// and its bricks (four snorm samples a word).
pub const SURFACE_CACHE_TRACE_WGSL: &str = r#"
const SC_PI: f32 = 3.14159265;
const SC_NONE: u32 = 0xffffffffu;
const SC_EMPTY: u32 = 0x80000000u;
const SC_INSIDE: u32 = 0x40000000u;
const SC_ESCAPED: u32 = 0xfffffffeu;
const SC_CLIP_STEPS: u32 = 256u;

struct ScFrame {
    // Direction to the sun, w 1 when it shines.
    to_sun: vec4<f32>,
    // Colour times lux.
    sun: vec4<f32>,
    sky_up: vec4<f32>,
    sky_down: vec4<f32>,
    // Lights, instances, first card's vec4, bounce rays.
    counts: vec4<u32>,
    // Frame, atlas width, atlas height, tiles.
    misc: vec4<u32>,
    dirs: array<vec4<f32>, 64>,
    // Clipmap voxels a side, probes a side, radiance cache on, probes traced this frame.
    gi: vec4<u32>,
    // Per clipmap level: the window's lowest corner (camera-relative) and the voxel in w; the
    // window's lowest world cell modulo the cells a side.
    clip_min: array<vec4<f32>, 4>,
    clip_wrap: array<vec4<u32>, 4>,
    // Per probe level: the window's lowest corner and the spacing in w; its lowest world probe
    // modulo the probes a side.
    rc_min: array<vec4<f32>, 4>,
    rc_wrap: array<vec4<u32>, 4>,
};

struct ScInstance {
    c0: vec3<f32>,
    c1: vec3<f32>,
    c2: vec3<f32>,
    scale: f32,
    inv_scale: f32,
    voxel: f32,
    pos: vec3<f32>,
    field: u32,
    card_first: u32,
    card_count: u32,
};

struct ScCard {
    lo: vec3<f32>,
    hi: vec3<f32>,
    at: vec2<u32>,
    size: vec2<u32>,
    axis: u32,
    lit: bool,
    instance: u32,
};

struct ScHit {
    t: f32,
    instance: u32,
};

fn sc_f(w: u32) -> f32 {
    return bitcast<f32>(w);
}

fn sc_v3(v: vec4<u32>) -> vec3<f32> {
    return vec3<f32>(bitcast<f32>(v.x), bitcast<f32>(v.y), bitcast<f32>(v.z));
}

fn sc_instance(i: u32) -> ScInstance {
    let a = scene[i * 7u];
    let b = scene[i * 7u + 1u];
    let c = scene[i * 7u + 2u];
    let d = scene[i * 7u + 3u];
    let e = scene[i * 7u + 4u];
    return ScInstance(sc_v3(a), sc_v3(b), sc_v3(c), sc_f(a.w), sc_f(b.w), sc_f(c.w), sc_v3(d),
        e.x, e.y, e.z);
}

fn sc_card(c: u32) -> ScCard {
    let base = frame.counts.z + c * 3u;
    let a = scene[base];
    let b = scene[base + 1u];
    let m = scene[base + 2u];
    return ScCard(sc_v3(a), sc_v3(b), vec2<u32>(m.x & 0xffffu, m.x >> 16u),
        vec2<u32>(m.y & 0xffffu, m.y >> 16u), m.z & 0xffu, ((m.z >> 8u) & 1u) == 1u, m.w);
}

fn sc_dot(a: vec3<f32>, b: vec3<f32>) -> f32 {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}

fn sc_normalize(a: vec3<f32>) -> vec3<f32> {
    let l = sqrt(sc_dot(a, a));
    if (l > 0.0) {
        return a * (1.0 / l);
    }
    return vec3<f32>(0.0);
}

fn sc_to_world_dir(inst: ScInstance, v: vec3<f32>) -> vec3<f32> {
    return inst.c0 * v.x + inst.c1 * v.y + inst.c2 * v.z;
}

fn sc_to_mesh_dir(inst: ScInstance, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(sc_dot(inst.c0, v), sc_dot(inst.c1, v), sc_dot(inst.c2, v));
}

fn sc_to_world(inst: ScInstance, p: vec3<f32>) -> vec3<f32> {
    return sc_to_world_dir(inst, p * inst.scale) + inst.pos;
}

fn sc_to_mesh(inst: ScInstance, p: vec3<f32>) -> vec3<f32> {
    return sc_to_mesh_dir(inst, p - inst.pos) * inst.inv_scale;
}

fn sc_field_lo(f: u32) -> vec3<f32> {
    let b = f * 16u;
    return vec3<f32>(sc_f(sdf[b]), sc_f(sdf[b + 1u]), sc_f(sdf[b + 2u]));
}

fn sc_field_hi(f: u32) -> vec3<f32> {
    let b = f * 16u;
    return vec3<f32>(sc_f(sdf[b + 4u]), sc_f(sdf[b + 5u]), sc_f(sdf[b + 6u]));
}

fn sc_field_voxel(f: u32) -> f32 {
    return sc_f(sdf[f * 16u + 3u]);
}

// MeshSdf::sample, word for word.
fn sc_field_sample(f: u32, p: vec3<f32>) -> f32 {
    let base = f * 16u;
    let lo = sc_field_lo(f);
    let hi = sc_field_hi(f);
    let voxel = sc_f(sdf[base + 3u]);
    let band = sc_f(sdf[base + 7u]);
    let bricks = vec3<u32>(sdf[base + 8u], sdf[base + 9u], sdf[base + 10u]);
    let index_off = sdf[base + 11u];
    let brick_off = sdf[base + 12u];
    let n = bricks * 7u + vec3<u32>(1u);
    // Whole vectors, not one part at a time: for a write by index Direct3D 12's D3DCompile unrolls
    // the loops around it, and gives up on the caller's.
    let c = clamp(p, lo, hi);
    let away = p - c;
    let outside = away.x * away.x + away.y * away.y + away.z * away.z;
    let u = clamp((c - lo) / voxel, vec3<f32>(0.0), vec3<f32>(n - vec3<u32>(1u)));
    if (outside > 0.0) {
        return sqrt(outside) + band * voxel;
    }
    let b = min(vec3<u32>(u / 7.0), bricks - vec3<u32>(1u));
    let entry = sdf[index_off + b.x + bricks.x * (b.y + bricks.y * b.z)];
    if ((entry & SC_EMPTY) != 0u) {
        let d = f32(entry & 0xffffu) * voxel;
        return select(d, -d, (entry & SC_INSIDE) != 0u);
    }
    let lp = u - vec3<f32>(b * 7u);
    let i0 = min(vec3<u32>(lp), vec3<u32>(6u));
    let fr = lp - vec3<f32>(i0);
    let words = brick_off + entry * 128u;
    var acc = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, corner >> 2u);
        var w = 1.0;
        w = w * select(1.0 - fr.x, fr.x, o.x == 1u);
        w = w * select(1.0 - fr.y, fr.y, o.y == 1u);
        w = w * select(1.0 - fr.z, fr.z, o.z == 1u);
        let q = i0 + o;
        let s = q.x + 8u * (q.y + 8u * q.z);
        let word = sdf[words + s / 4u];
        let shift = 24u - 8u * (s % 4u);
        let v = f32(bitcast<i32>(word << shift) >> 24u);
        acc = acc + w * (v / 127.0 * band * voxel);
    }
    return acc;
}

fn sc_is_hit(h: ScHit) -> bool {
    return h.instance < SC_ESCAPED;
}

struct ScVoxel {
    level: u32,
    iv: vec3<u32>,
    found: bool,
    // The level's voxel and storage wrap, read with constant indices.
    voxel: f32,
    wrap: vec3<u32>,
};

// Level lv's voxel at p (xyz), and w 1 where its window holds p.
fn sc_level_voxel(lv: vec4<f32>, p: vec3<f32>) -> vec4<u32> {
    let u = (p - lv.xyz) / lv.w;
    let n = frame.gi.x;
    let inside = all(u >= vec3<f32>(0.0)) && all(u < vec3<f32>(f32(n)));
    return vec4<u32>(min(vec3<u32>(u), vec3<u32>(n - 1u)), select(0u, 1u, inside));
}

// The finest clipmap level whose window holds p, and the voxel there.
fn sc_locate(p: vec3<f32>) -> ScVoxel {
    let v0 = sc_level_voxel(frame.clip_min[0], p);
    if (v0.w == 1u) {
        return ScVoxel(0u, v0.xyz, true, frame.clip_min[0].w, frame.clip_wrap[0].xyz);
    }
    let v1 = sc_level_voxel(frame.clip_min[1], p);
    if (v1.w == 1u) {
        return ScVoxel(1u, v1.xyz, true, frame.clip_min[1].w, frame.clip_wrap[1].xyz);
    }
    let v2 = sc_level_voxel(frame.clip_min[2], p);
    if (v2.w == 1u) {
        return ScVoxel(2u, v2.xyz, true, frame.clip_min[2].w, frame.clip_wrap[2].xyz);
    }
    let v3 = sc_level_voxel(frame.clip_min[3], p);
    return ScVoxel(3u, v3.xyz, v3.w == 1u, frame.clip_min[3].w, frame.clip_wrap[3].xyz);
}

// The clipmap's lower bound at a voxel, metres.
fn sc_clip_bound(l: u32, iv: vec3<u32>, wrap: vec3<u32>, voxel: f32) -> f32 {
    let c = frame.gi.x / 8u;
    let cell = iv / 8u;
    // (cell + wrap) mod c, both under c: no integer division.
    let sum = cell + wrap;
    let s = select(sum, sum - vec3<u32>(c), sum >= vec3<u32>(c));
    let slot = l * c * c * c + s.x + c * (s.y + c * s.z);
    let w = iv % 8u;
    let at = slot * 512u + w.x + 8u * (w.y + 8u * w.z);
    let q = (gsdf[at / 4u] >> (8u * (at % 4u))) & 0xffu;
    return f32(q) * (1.0 / 32.0) * voxel;
}

// The largest of c and the bounds at p of the levels coarser than l that hold it.
fn sc_coarser_bound(p: vec3<f32>, l: u32, c: f32) -> f32 {
    var best = c;
    if (l < 1u) {
        let v = sc_level_voxel(frame.clip_min[1], p);
        if (v.w == 1u) {
            best = max(best, sc_clip_bound(1u, v.xyz, frame.clip_wrap[1].xyz, frame.clip_min[1].w));
        }
    }
    if (l < 2u) {
        let v = sc_level_voxel(frame.clip_min[2], p);
        if (v.w == 1u) {
            best = max(best, sc_clip_bound(2u, v.xyz, frame.clip_wrap[2].xyz, frame.clip_min[2].w));
        }
    }
    if (l < 3u) {
        let v = sc_level_voxel(frame.clip_min[3], p);
        if (v.w == 1u) {
            best = max(best, sc_clip_bound(3u, v.xyz, frame.clip_wrap[3].xyz, frame.clip_min[3].w));
        }
    }
    return best;
}

// The window cell's instance list: (offset, count) into gsdf_cells.
fn sc_clip_list(l: u32, iv: vec3<u32>) -> vec2<u32> {
    let c = frame.gi.x / 8u;
    let cell = iv / 8u;
    let e = gsdf_cells[l * c * c * c + cell.x + c * (cell.y + c * cell.z)];
    return vec2<u32>(e & 0xffffffu, e >> 24u);
}

// The squared distance from p to instance i's bounds.
fn sc_instance_near2(i: u32, p: vec3<f32>) -> f32 {
    let lo = sc_v3(scene[i * 7u + 5u]);
    let hi = sc_v3(scene[i * 7u + 6u]);
    let e = max(max(lo - p, p - hi), vec3<f32>(0.0));
    return e.x * e.x + e.y * e.y + e.z * e.z;
}

// Instance i's field distance at camera-relative p, metres, and its hit threshold.
fn sc_instance_distance(i: u32, p: vec3<f32>) -> vec2<f32> {
    let inst = sc_instance(i);
    return vec2<f32>(sc_field_sample(inst.field, sc_to_mesh(inst, p)) * inst.scale,
        0.25 * inst.voxel);
}

// The first hit of o + t d for t in [0, tmax] through the clipmap: SC_NONE past tmax or out of
// steps, SC_ESCAPED where the ray leaves the clipmap first.
fn sdf_trace(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> ScHit {
    var t = 0.0;
    for (var s = 0u; s < SC_CLIP_STEPS; s = s + 1u) {
        if (t > tmax) {
            return ScHit(t, SC_NONE);
        }
        let p = o + d * t;
        let v = sc_locate(p);
        if (!v.found) {
            return ScHit(t, SC_ESCAPED);
        }
        let voxel = v.voxel;
        let c = sc_clip_bound(v.level, v.iv, v.wrap, voxel);
        if (c >= voxel) {
            // Every level holding p bounds the distance from below: the coarser ones reach
            // farther in open space.
            t = t + sc_coarser_bound(p, v.level, c);
            continue;
        }
        let list = sc_clip_list(v.level, v.iv);
        var best = 2.0 * voxel;
        var eps = best;
        for (var e = 0u; e < list.y; e = e + 1u) {
            let i = gsdf_cells[list.x + e];
            if (sc_instance_near2(i, p) >= best * best) {
                continue;
            }
            let de = sc_instance_distance(i, p);
            if (de.x < de.y) {
                return ScHit(t, i);
            }
            if (de.x < best) {
                best = de.x;
                eps = de.y;
            }
        }
        t = t + max(best, eps);
    }
    return ScHit(t, SC_NONE);
}

// Whether camera-relative p is inside an instance the clipmap lists there.
fn sc_inside(p: vec3<f32>) -> bool {
    let v = sc_locate(p);
    if (!v.found) {
        return false;
    }
    let list = sc_clip_list(v.level, v.iv);
    for (var e = 0u; e < list.y; e = e + 1u) {
        if (sc_instance_distance(gsdf_cells[list.x + e], p).x < 0.0) {
            return true;
        }
    }
    return false;
}

fn rc_exp2(e: i32) -> f32 {
    return bitcast<f32>(u32(e + 127) << 23u);
}

fn rc_unpack(v: u32) -> vec3<f32> {
    let s = rc_exp2(i32(v >> 27u) - 24);
    return vec3<f32>(f32(v & 511u) * s, f32((v >> 9u) & 511u) * s, f32((v >> 18u) & 511u) * s);
}

fn rc_sgn(v: f32) -> f32 {
    return select(1.0, -1.0, v < 0.0);
}

// The octahedral texel (x + 8 y, y up) holding direction d.
fn rc_texel(d: vec3<f32>) -> u32 {
    let s = abs(d.x) + abs(d.y) + abs(d.z);
    var o = vec2<f32>(d.x / s, d.z / s);
    if (d.y < 0.0) {
        o = vec2<f32>((1.0 - abs(o.y)) * rc_sgn(o.x), (1.0 - abs(o.x)) * rc_sgn(o.y));
    }
    let i = min(u32((o.x * 0.5 + 0.5) * 8.0), 7u);
    let j = min(u32((o.y * 0.5 + 0.5) * 8.0), 7u);
    return i + 8u * j;
}

// `PROBE_VISIBILITY_RAMP` in euc_lighting::radiance_cache.
const RC_VISIBILITY_RAMP: f32 = 0.5;

// Radiance arriving at camera-relative p from d out of the radiance cache: trilinear over the
// traced probes outside geometry of the finest level whose window holds the eight around p
// (else the coarsest, clamped), each weighted by whether p is in its view (its texel toward p
// hit nothing nearer, LGT-42); w is the share of the trilinear weight so kept where any was
// read (LGT-44), else 0.
fn rc_sample(p: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let n = frame.gi.y;
    let nf = f32(n);
    var pp = p;
    var level = 3u;
    for (var l = 0u; l < 4u; l = l + 1u) {
        var lv = frame.rc_min[l];
        if (lv.w <= 0.0) {
            return vec4<f32>(0.0);
        }
        var fits = true;
        for (var k = 0u; k < 3u; k = k + 1u) {
            let u = (pp[k] - lv[k]) / lv.w - 0.5;
            if (!(u >= 0.0 && u < nf - 1.0)) {
                fits = false;
            }
        }
        if (fits) {
            level = l;
            break;
        }
    }
    var lv = frame.rc_min[level];
    let wrap = frame.rc_wrap[level].xyz;
    // Whole vectors for D3DCompile, as in `sc_field_sample`.
    let u = clamp((pp - lv.xyz) / lv.w - 0.5, vec3<f32>(0.0), vec3<f32>(nf - 1.0));
    let base = min(vec3<u32>(floor(u)), vec3<u32>(n - 2u));
    let frac = clamp(u - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    let texel = rc_texel(d);
    let total = 4u * n * n * n;
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, corner >> 2u);
        var w = 1.0;
        w = w * select(1.0 - frac.x, frac.x, o.x == 1u);
        w = w * select(1.0 - frac.y, frac.y, o.y == 1u);
        w = w * select(1.0 - frac.z, frac.z, o.z == 1u);
        let s = (base + o + wrap) % vec3<u32>(n);
        let slot = level * n * n * n + s.x + n * (s.y + n * s.z);
        if (probes[slot] != 1u || w <= 0.0) {
            continue;
        }
        // Visibility (LGT-42): the probe's ray toward p against p's distance from it.
        let q = vec3<f32>(lv.x + (f32(base.x + o.x) + 0.5) * lv.w,
            lv.y + (f32(base.y + o.y) + 0.5) * lv.w, lv.z + (f32(base.z + o.z) + 0.5) * lv.w);
        let v = pp - q;
        let dist = sqrt(v.x * v.x + v.y * v.y + v.z * v.z);
        if (dist > 1e-4) {
            let inv = 1.0 / dist;
            let tq = rc_texel(v * inv);
            let packed = probes[total * 65u + slot * 8u + tq / 8u];
            let code = (packed >> (4u * (tq % 8u))) & 15u;
            if (code < 15u) {
                let hit = f32(code) * (1.0 / 8.0) * lv.w;
                w = w * clamp(1.0 - (dist - hit) / (RC_VISIBILITY_RAMP * lv.w), 0.0, 1.0);
            }
        }
        if (w <= 0.0) {
            continue;
        }
        let c = rc_unpack(probes[total + slot * 64u + texel]);
        sum = vec3<f32>(sum.x + c.x * w, sum.y + c.y * w, sum.z + c.z * w);
        weight = weight + w;
    }
    if (weight > 1e-4) {
        return vec4<f32>(sum * (1.0 / weight), weight);
    }
    return vec4<f32>(0.0);
}

fn sc_field_normal(f: u32, p: vec3<f32>) -> vec3<f32> {
    let e = 0.5 * sc_field_voxel(f);
    return sc_normalize(vec3<f32>(
        sc_field_sample(f, vec3<f32>(p.x + e, p.y, p.z)) - sc_field_sample(f, vec3<f32>(p.x - e, p.y, p.z)),
        sc_field_sample(f, vec3<f32>(p.x, p.y + e, p.z)) - sc_field_sample(f, vec3<f32>(p.x, p.y - e, p.z)),
        sc_field_sample(f, vec3<f32>(p.x, p.y, p.z + e)) - sc_field_sample(f, vec3<f32>(p.x, p.y, p.z - e)),
    ));
}

fn sc_axis_dir(axis: u32) -> vec3<f32> {
    let side = select(-1.0, 1.0, axis % 2u == 0u);
    return select(vec3<f32>(0.0), vec3<f32>(side), vec3<u32>(0u, 1u, 2u) == vec3<u32>(axis / 2u));
}

// The atlas texel of `card` that sees mesh-space `pm`, if its capture there is valid and within
// two voxels of it along the card's axis; SC_NONE otherwise. Texels as x + y * width.
fn sc_card_texel(card: ScCard, pm: vec3<f32>, voxel: f32) -> u32 {
    let k = card.axis / 2u;
    let ua = (k + 1u) % 3u;
    let va = (k + 2u) % 3u;
    var lo = card.lo;
    var hi = card.hi;
    var p = pm;
    let fu = (p[ua] - lo[ua]) / max(hi[ua] - lo[ua], 1e-6);
    let fv = (p[va] - lo[va]) / max(hi[va] - lo[va], 1e-6);
    let i = min(u32(max(floor(fu * f32(card.size.x)), 0.0)), card.size.x - 1u);
    let j = min(u32(max(floor(fv * f32(card.size.y)), 0.0)), card.size.y - 1u);
    let at = card.at + vec2<u32>(i, j);
    let a = textureLoad(albedo_tex, vec2<i32>(at), 0);
    if (a.a < 0.5) {
        return SC_NONE;
    }
    let depth = textureLoad(normal_depth_tex, vec2<i32>(at), 0).w;
    let extent = hi[k] - lo[k];
    var hit_depth = p[k] - lo[k];
    if (card.axis % 2u == 0u) {
        hit_depth = hi[k] - p[k];
    }
    if (abs(depth * extent - hit_depth) <= 2.0 * voxel) {
        return at.x + at.y * frame.misc.y;
    }
    return SC_NONE;
}

// The radiance at a hit: its instance's lit card facing the field's normal best that sees it
// and faces the ray. A card facing along the ray is the far side of a surface thinner than the
// field resolves, never what the ray hit (LGT-42).
fn card_radiance(o: vec3<f32>, d: vec3<f32>, hit: ScHit) -> vec3<f32> {
    let inst = sc_instance(hit.instance);
    let pm = sc_to_mesh(inst, o + d * hit.t);
    let dm = pm - sc_to_mesh(inst, o + d * (hit.t - 1.0));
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
        if (facing <= 0.1 || (best_at != SC_NONE && facing <= best)
            || sc_dot(dm, sc_axis_dir(card.axis)) >= 0.0) {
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
        return vec3<f32>(0.0);
    }
    let w = frame.misc.y;
    return textureLoad(radiance_tex, vec2<i32>(i32(best_at % w), i32(best_at / w)), 0).rgb;
}
"#;

/// The light pass's bindings and entry.
const LIGHT_WGSL: &str = r#"
struct ScLight {
    pos_range: vec4<f32>,
    color: vec4<f32>,
    dir_kind: vec4<f32>,
    cone: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: ScFrame;
@group(0) @binding(1) var<storage, read> lights: array<ScLight>;
@group(0) @binding(2) var<storage, read> scene: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> sdf: array<u32>;
@group(0) @binding(4) var<storage, read> tiles: array<vec4<u32>>;
@group(0) @binding(5) var albedo_tex: texture_2d<f32>;
@group(0) @binding(6) var normal_depth_tex: texture_2d<f32>;
@group(0) @binding(7) var radiance_tex: texture_2d<f32>;
@group(0) @binding(8) var<storage, read_write> lighting: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read> gsdf: array<u32>;
@group(0) @binding(10) var<storage, read> gsdf_cells: array<u32>;
@group(0) @binding(11) var<storage, read> probes: array<u32>;

fn sc_card_point(card: ScCard, i: u32, j: u32, depth: f32) -> vec3<f32> {
    let k = card.axis / 2u;
    let ua = (k + 1u) % 3u;
    let va = (k + 2u) % 3u;
    let lo = card.lo;
    let extent = card.hi - lo;
    // Every axis as each of the three, then the right one: D3DCompile takes no write by index here.
    let across = lo + (f32(i) + 0.5) / f32(card.size.x) * extent;
    let up = lo + (f32(j) + 0.5) / f32(card.size.y) * extent;
    let into = select(lo + depth * extent, card.hi - depth * extent, card.axis % 2u == 0u);
    let axes = vec3<u32>(0u, 1u, 2u);
    return select(select(into, across, axes == vec3<u32>(ua)), up, axes == vec3<u32>(va));
}

fn sc_bounce_rotation(x: u32, y: u32) -> vec2<f32> {
    let k = (x * 37u + y * 101u + frame.misc.x * 29u) % 64u;
    let e = frame.dirs[16u + k / 2u];
    return select(e.xy, e.zw, (k % 2u) == 1u);
}

@compute @workgroup_size(8, 8, 1)
fn surface_cache_light(@builtin(workgroup_id) wg: vec3<u32>,
                       @builtin(local_invocation_id) lid: vec3<u32>) {
    let index = wg.x + wg.y * 32768u;
    if (index >= frame.misc.w) {
        return;
    }
    let tile = tiles[index];
    let card = sc_card(tile.z);
    let x = tile.x + lid.x;
    let y = tile.y + lid.y;
    if (x >= card.at.x + card.size.x || y >= card.at.y + card.size.y) {
        return;
    }
    let at = x + y * frame.misc.y;
    let albedo = textureLoad(albedo_tex, vec2<i32>(i32(x), i32(y)), 0);
    if (albedo.a < 0.5) {
        lighting[at * 2u] = vec4<f32>(0.0);
        lighting[at * 2u + 1u] = vec4<f32>(0.0);
        return;
    }
    let inst = sc_instance(card.instance);
    let nd = textureLoad(normal_depth_tex, vec2<i32>(i32(x), i32(y)), 0);
    let pm = sc_card_point(card, x - card.at.x, y - card.at.y, nd.w);
    let p = sc_to_world(inst, pm);
    let n = sc_normalize(sc_to_world_dir(inst, nd.xyz));
    let bias = inst.voxel;
    let o = p + n * bias;
    var direct = vec3<f32>(0.0);
    if (frame.to_sun.w > 0.5) {
        let ndl = sc_dot(n, frame.to_sun.xyz);
        if (ndl > 0.0 && !sc_is_hit(sdf_trace(o, frame.to_sun.xyz, TRACE_M))) {
            direct = direct + frame.sun.xyz * ndl;
        }
    }
    for (var li = 0u; li < frame.counts.x; li = li + 1u) {
        let light = lights[li];
        let to_light = light.pos_range.xyz - p;
        let dist2 = sc_dot(to_light, to_light);
        let range = light.pos_range.w;
        if (dist2 >= range * range) {
            continue;
        }
        let dist = sqrt(dist2);
        let l = to_light * (1.0 / max(dist, 1e-5));
        let ndl = sc_dot(n, l);
        if (ndl <= 0.0) {
            continue;
        }
        let ratio = dist2 / (range * range);
        let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        var attenuation = window * window / max(dist2, 1e-4);
        if (u32(light.dir_kind.w) == 1u) {
            let a = clamp(sc_dot(-l, light.dir_kind.xyz) * light.cone.y + light.cone.z, 0.0, 1.0);
            attenuation = attenuation * (a * a);
        }
        if (attenuation <= 0.0) {
            continue;
        }
        if (sc_is_hit(sdf_trace(o, l, max(dist - bias, 0.0)))) {
            continue;
        }
        direct = direct + light.color.xyz * (attenuation * ndl);
    }
    // One bounce.
    let sgn = select(-1.0, 1.0, n.z >= 0.0);
    let fa = -1.0 / (sgn + n.z);
    let fb = n.x * n.y * fa;
    let t0 = vec3<f32>(1.0 + sgn * n.x * n.x * fa, sgn * fb, -sgn * n.x);
    let b0 = vec3<f32>(fb, sgn + n.y * n.y * fa, -n.y);
    let cs = sc_bounce_rotation(x, y);
    let t = t0 * cs.x + b0 * cs.y;
    let b = b0 * cs.x - t0 * cs.y;
    let rays = max(frame.counts.w, 1u);
    var sum = vec3<f32>(0.0);
    for (var r = 0u; r < rays; r = r + 1u) {
        let s = frame.dirs[r];
        let d = sc_normalize(t * s.x + b * s.y + n * s.z);
        let hit = sdf_trace(o, d, TRACE_M);
        var radiance = frame.sky_down.xyz;
        if (d.y >= 0.0) {
            radiance = frame.sky_up.xyz;
        }
        if (sc_is_hit(hit)) {
            radiance = card_radiance(o, d, hit);
        } else if (hit.instance == SC_ESCAPED && frame.gi.z == 1u) {
            // Beyond the clipmap: the radiance cache where it has probes, else the sky.
            let far = rc_sample(o + d * hit.t, d);
            if (far.w > 0.0) {
                radiance = far.xyz;
            }
        }
        sum = sum + radiance;
    }
    let estimate = sum * (SC_PI / f32(rays));
    var indirect = estimate;
    if (tile.w == 0u) {
        let old = lighting[at * 2u + 1u].xyz;
        // `bounce_blend` in the twin (LGT-44).
        let le = 0.2126 * estimate.x + 0.7152 * estimate.y + 0.0722 * estimate.z;
        let lo = 0.2126 * old.x + 0.7152 * old.y + 0.0722 * old.z;
        let blend = min(max(abs(le - lo) / max(le + lo, 1e-4), BOUNCE_BLEND), 1.0);
        indirect = old + (estimate - old) * blend;
    }
    lighting[at * 2u] = vec4<f32>(direct, 0.0);
    lighting[at * 2u + 1u] = vec4<f32>(indirect, 0.0);
}
"#;

/// The combine pass.
const COMBINE_WGSL: &str = r#"
@group(0) @binding(0) var<uniform> frame: ScFrame;
@group(0) @binding(1) var<storage, read> scene: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> tiles: array<vec4<u32>>;
@group(0) @binding(3) var albedo_tex: texture_2d<f32>;
@group(0) @binding(4) var emissive_tex: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> lighting: array<vec4<f32>>;
@group(0) @binding(6) var radiance_out: texture_storage_2d<rgba16float, write>;

fn sc_card(c: u32) -> ScCard {
    let base = frame.counts.z + c * 3u;
    let m = scene[base + 2u];
    return ScCard(vec3<f32>(0.0), vec3<f32>(0.0), vec2<u32>(m.x & 0xffffu, m.x >> 16u),
        vec2<u32>(m.y & 0xffffu, m.y >> 16u), m.z & 0xffu, ((m.z >> 8u) & 1u) == 1u, m.w);
}

@compute @workgroup_size(8, 8, 1)
fn surface_cache_combine(@builtin(workgroup_id) wg: vec3<u32>,
                         @builtin(local_invocation_id) lid: vec3<u32>) {
    let index = wg.x + wg.y * 32768u;
    if (index >= frame.misc.w) {
        return;
    }
    let tile = tiles[index];
    let card = sc_card(tile.z);
    let x = tile.x + lid.x;
    let y = tile.y + lid.y;
    if (x >= card.at.x + card.size.x || y >= card.at.y + card.size.y) {
        return;
    }
    let at = x + y * frame.misc.y;
    let a = textureLoad(albedo_tex, vec2<i32>(i32(x), i32(y)), 0);
    var result = vec4<f32>(0.0);
    if (a.a >= 0.5) {
        let e = lighting[at * 2u].xyz + lighting[at * 2u + 1u].xyz;
        let emissive = textureLoad(emissive_tex, vec2<i32>(i32(x), i32(y)), 0).xyz;
        result = vec4<f32>(a.xyz * e * (1.0 / SC_PI) + emissive, 1.0);
    }
    textureStore(radiance_out, vec2<i32>(i32(x), i32(y)), result);
}
"#;

/// The struct and constants the combine pass shares with the trace (it binds no `sdf`).
const COMBINE_PRELUDE: &str = r#"
const SC_PI: f32 = 3.14159265;
struct ScFrame {
    to_sun: vec4<f32>,
    sun: vec4<f32>,
    sky_up: vec4<f32>,
    sky_down: vec4<f32>,
    counts: vec4<u32>,
    misc: vec4<u32>,
    dirs: array<vec4<f32>, 64>,
};
struct ScCard {
    lo: vec3<f32>,
    hi: vec3<f32>,
    at: vec2<u32>,
    size: vec2<u32>,
    axis: u32,
    lit: bool,
    instance: u32,
};
"#;

/// A compute pipeline and its one group's layout.
type Pipeline = (PipelineHandle, BindGroupLayout);

/// A growable GPU buffer.
#[derive(Default)]
pub(crate) struct Grown {
    buffer: Option<(Buffer, u64)>,
}

impl Grown {
    pub(crate) fn ensure(
        &mut self,
        device: &Device,
        label: &str,
        bytes: u64,
        usage: BufferUsage,
    ) -> Result<Buffer, LightingError> {
        let bytes = bytes.max(16);
        if let Some((b, size)) = self.buffer {
            if size >= bytes {
                return Ok(b);
            }
            device.destroy_buffer(b);
        }
        let size = bytes.next_power_of_two();
        let b = device.create_buffer(&BufferDesc::new(label, size, usage))?;
        self.buffer = Some((b, size));
        Ok(b)
    }

    pub(crate) fn get(&self) -> Option<Buffer> {
        self.buffer.map(|(b, _)| b)
    }

    /// Bytes allocated, 0 before the first `ensure`.
    pub(crate) fn bytes(&self) -> u64 {
        self.buffer.map_or(0, |(_, size)| size)
    }

    pub(crate) fn destroy(&mut self, device: &Device) {
        if let Some((b, _)) = self.buffer.take() {
            device.destroy_buffer(b);
        }
    }
}

/// What one frame's two dispatches bind, copyable into a graph pass.
#[derive(Clone)]
pub(crate) struct SurfaceCacheDispatch {
    light: (PipelineHandle, BindGroupLayout),
    combine: (PipelineHandle, BindGroupLayout),
    light_bindings: Vec<BindingResource>,
    combine_bindings: Vec<BindingResource>,
    groups: [u32; 2],
}

impl SurfaceCacheDispatch {
    pub(crate) fn record_light(&self, rec: &mut impl Recorder, stamps: Option<PassTimestamps>) {
        Self::record(
            rec,
            SURFACE_CACHE_LIGHT_PASS,
            self.light,
            &self.light_bindings,
            self.groups,
            stamps,
        );
    }

    pub(crate) fn record_combine(&self, rec: &mut impl Recorder, stamps: Option<PassTimestamps>) {
        Self::record(
            rec,
            SURFACE_CACHE_COMBINE_PASS,
            self.combine,
            &self.combine_bindings,
            self.groups,
            stamps,
        );
    }

    pub(crate) fn record(
        rec: &mut impl Recorder,
        label: &str,
        (pipeline, group): (PipelineHandle, BindGroupLayout),
        bindings: &[BindingResource],
        groups: [u32; 2],
        timestamps: Option<PassTimestamps>,
    ) {
        if groups[0] == 0 {
            return;
        }
        rec.encoder().begin_compute_pass(&ComputePassDesc {
            label: label.into(),
            timestamps,
        });
        rec.encoder().set_pipeline(pipeline);
        rec.bind_sequential(0, label, group, bindings.to_vec());
        rec.encoder().dispatch(groups[0], groups[1], 1);
        rec.encoder().end_compute_pass();
    }
}

/// The surface cache's GPU resources: the atlas layers, the buffers and the two pipelines.
pub struct SurfaceCacheGpu {
    size: [u32; 2],
    albedo: Texture,
    normal_depth: Texture,
    emissive: Texture,
    radiance: Texture,
    lighting: Buffer,
    frame: Buffer,
    lights: Grown,
    scene: Grown,
    sdf: Grown,
    tiles: Grown,
    /// The cache's mesh generation the field buffer holds.
    sdf_generation: Option<u64>,
    /// The clipmap's voxels ([`GI_SDF_CLIPMAP`]), whole once uploaded.
    gsdf: Option<(Buffer, u64)>,
    gsdf_whole: bool,
    /// Its cell table and lists ([`GI_SDF_CLIPMAP_LISTS`]), and the generation they hold.
    gsdf_cells: Grown,
    gsdf_cells_generation: Option<u64>,
    /// Bound for the probes when no radiance cache runs.
    no_probes: Buffer,
    light: (PipelineHandle, BindGroupLayout),
    combine: (PipelineHandle, BindGroupLayout),
    /// Card capture through the material graph (LGT-43).
    capture: CardCaptureGpu,
}

impl SurfaceCacheGpu {
    /// The atlas and pipelines for `cache`'s atlas size.
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        cache: &SurfaceCache,
    ) -> Result<Self, LightingError> {
        let size = cache.atlas_size();
        let texture = |label: &str, format: Format, usage: TextureUsage| {
            device.create_texture(&TextureDesc::d2(label, size[0], size[1], format, usage))
        };
        let sampled = TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC;
        // The attributes are also written by the GPU card capture (LGT-43).
        let attributes = sampled | TextureUsage::STORAGE;
        let albedo = texture(
            "lighting.surface_cache.albedo",
            Format::Rgba8Unorm,
            attributes,
        )?;
        let normal_depth = texture(
            "lighting.surface_cache.normal_depth",
            Format::Rgba16Float,
            attributes,
        )?;
        let emissive = texture(
            "lighting.surface_cache.emissive",
            Format::Rgba16Float,
            attributes,
        )?;
        let radiance = texture(
            SURFACE_CACHE_RADIANCE,
            Format::Rgba16Float,
            sampled | TextureUsage::STORAGE,
        )?;
        let lighting = device.create_buffer(&BufferDesc::new(
            "lighting.surface_cache.lighting",
            u64::from(size[0]) * u64::from(size[1]) * 32,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))?;
        let frame = device.create_buffer(&BufferDesc::new(
            "lighting.surface_cache.frame",
            FRAME_BYTES,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let (light, combine) = pipelines(device, shaders)?;
        let capture = CardCaptureGpu::new(device, shaders)?;
        let no_probes = device.create_buffer(&BufferDesc::new(
            "lighting.surface_cache.no_probes",
            16,
            BufferUsage::STORAGE,
        ))?;
        Ok(Self {
            size,
            albedo,
            normal_depth,
            emissive,
            radiance,
            lighting,
            frame,
            lights: Grown::default(),
            scene: Grown::default(),
            sdf: Grown::default(),
            tiles: Grown::default(),
            sdf_generation: None,
            gsdf: None,
            gsdf_whole: false,
            gsdf_cells: Grown::default(),
            gsdf_cells_generation: None,
            no_probes,
            light,
            combine,
            capture,
        })
    }

    /// The frame uniform (the clipmap's and radiance cache's parameters included).
    pub(crate) fn frame_buffer(&self) -> Buffer {
        self.frame
    }

    pub(crate) fn albedo_texture(&self) -> Texture {
        self.albedo
    }

    pub(crate) fn normal_depth_texture(&self) -> Texture {
        self.normal_depth
    }

    /// The clipmap's voxels and lists, once a frame was prepared.
    pub fn clipmap_buffers(&self) -> Option<(Buffer, Buffer)> {
        Some((self.gsdf?.0, self.gsdf_cells.get()?))
    }

    /// Uploads the clipmap's cells composed by `plan`, or all of it into a new buffer.
    fn upload_clipmap(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
    ) -> Result<(), LightingError> {
        let clip = cache.clipmap();
        let bytes = clip.voxels().len() as u64;
        if self.gsdf.is_none_or(|(_, size)| size != bytes) {
            if let Some((b, _)) = self.gsdf.take() {
                device.destroy_buffer(b);
            }
            let b = device.create_buffer(&BufferDesc::new(
                GI_SDF_CLIPMAP,
                bytes,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            self.gsdf = Some((b, bytes));
            self.gsdf_whole = false;
        }
        let (buffer, _) = self.gsdf.expect("made above");
        if !self.gsdf_whole {
            device.write_buffer(buffer, 0, clip.voxels())?;
            self.gsdf_whole = true;
        } else {
            // Runs of consecutive slots, one write each.
            let mut i = 0;
            let d = &plan.clip_dirty;
            while i < d.len() {
                let mut j = i + 1;
                while j < d.len() && d[j] == d[j - 1] + 1 {
                    j += 1;
                }
                let from = d[i] as usize * CLIPMAP_CELL_VOXELS;
                let to = (d[j - 1] as usize + 1) * CLIPMAP_CELL_VOXELS;
                device.write_buffer(buffer, from as u64, &clip.voxels()[from..to])?;
                i = j;
            }
        }
        if self.gsdf_cells_generation != Some(clip.lists_generation()) {
            let words = clip.lists();
            let b = self.gsdf_cells.ensure(
                device,
                GI_SDF_CLIPMAP_LISTS,
                words.len() as u64 * 4,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(b, 0, &u32_bytes(words))?;
            self.gsdf_cells_generation = Some(clip.lists_generation());
        }
        Ok(())
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The radiance atlas ([`SURFACE_CACHE_RADIANCE`]).
    pub fn radiance_texture(&self) -> Texture {
        self.radiance
    }

    /// The scene buffer ([`SURFACE_CACHE_SCENE`]), once a frame was prepared.
    pub fn scene_buffer(&self) -> Option<Buffer> {
        self.scene.get()
    }

    /// The field buffer ([`SURFACE_CACHE_SDF`]), once a frame was prepared.
    pub fn sdf_buffer(&self) -> Option<Buffer> {
        self.sdf.get()
    }

    /// The card capture's counts (LGT-43).
    pub fn capture_stats(&self) -> CardCaptureStats {
        self.capture.stats()
    }

    /// Plans the frame's card captures (LGT-43), then uploads the CPU captures of the plan's
    /// new cards that are not captured on the GPU this frame, and the frame's scene. The GPU
    /// captures to record before the light pass, and the light and combine dispatches, or
    /// `None` when the plan relights nothing.
    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
        radiance: Option<(&RadiancePlan, Buffer, u32)>,
        sources: Option<&CaptureSources<'_>>,
    ) -> Result<(Option<CardCaptureDispatch>, Option<SurfaceCacheDispatch>), LightingError> {
        let (uploads, capture) = self.capture.plan(
            device,
            cache,
            plan,
            sources,
            [self.albedo, self.normal_depth, self.emissive],
        )?;
        let dispatch = self.prepare_cache(device, cache, plan, lighting, radiance, &uploads)?;
        Ok((capture, dispatch))
    }

    /// Uploads the CPU captures of cards `uploads` and the frame's scene.
    fn prepare_cache(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
        radiance: Option<(&RadiancePlan, Buffer, u32)>,
        uploads: &[usize],
    ) -> Result<Option<SurfaceCacheDispatch>, LightingError> {
        if cache.atlas_size() != self.size {
            return Err(LightingError::BadMeshCards(format!(
                "an atlas of {:?} for a cache of {:?}",
                self.size,
                cache.atlas_size()
            )));
        }
        // Card attributes.
        for &i in uploads {
            let card = cache.cards()[i];
            let capture = cache.card_attributes(i);
            let region = TextureRegion {
                origin: [card.at[0], card.at[1], 0],
                extent: [card.size[0], card.size[1], 1],
                ..TextureRegion::full(card.size[0], card.size[1])
            };
            let mut albedo = Vec::with_capacity(capture.texels.len() * 4);
            let mut normal_depth = Vec::with_capacity(capture.texels.len() * 8);
            let mut emissive = Vec::with_capacity(capture.texels.len() * 8);
            let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let half = |v: f32| f32_to_f16(v).to_le_bytes();
            for t in &capture.texels {
                if t.valid {
                    albedo.extend([
                        unorm(t.albedo[0]),
                        unorm(t.albedo[1]),
                        unorm(t.albedo[2]),
                        255,
                    ]);
                } else {
                    albedo.extend([0u8; 4]);
                }
                for v in [t.normal[0], t.normal[1], t.normal[2], t.depth] {
                    normal_depth.extend(half(v));
                }
                for v in [t.emissive[0], t.emissive[1], t.emissive[2], 0.0] {
                    emissive.extend(half(v));
                }
            }
            device.write_texture(self.albedo, &region, &albedo, None)?;
            device.write_texture(self.normal_depth, &region, &normal_depth, None)?;
            device.write_texture(self.emissive, &region, &emissive, None)?;
        }
        self.upload_clipmap(device, cache, plan)?;
        if plan.tiles.is_empty() && radiance.is_none() {
            return Ok(None);
        }
        // Fields, when the set of meshes changed.
        if self.sdf_generation != Some(cache.mesh_generation()) {
            let words = pack_fields(cache);
            let sdf = self.sdf.ensure(
                device,
                SURFACE_CACHE_SDF,
                words.len() as u64 * 4,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            )?;
            device.write_buffer(sdf, 0, &u32_bytes(&words))?;
            self.sdf_generation = Some(cache.mesh_generation());
        }
        // The scene.
        let packed = cache.pack(plan.origin);
        let mut scene: Vec<[u32; 4]> = Vec::with_capacity(
            packed.instances.len() * INSTANCE_VEC4S + cache.cards().len() * CARD_VEC4S,
        );
        let mut instance_index = std::collections::BTreeMap::new();
        for (i, inst) in packed.instances.iter().enumerate() {
            instance_index.insert(inst.key, i as u32);
            let c = inst.columns;
            let f = f32::to_bits;
            scene.push([f(c[0][0]), f(c[0][1]), f(c[0][2]), f(inst.scale)]);
            scene.push([f(c[1][0]), f(c[1][1]), f(c[1][2]), f(inst.inv_scale)]);
            scene.push([f(c[2][0]), f(c[2][1]), f(c[2][2]), f(inst.voxel)]);
            scene.push([
                f(inst.position[0]),
                f(inst.position[1]),
                f(inst.position[2]),
                0,
            ]);
            scene.push([inst.field, inst.card_first, inst.card_count, 0]);
            scene.push([f(inst.lo[0]), f(inst.lo[1]), f(inst.lo[2]), 0]);
            scene.push([f(inst.hi[0]), f(inst.hi[1]), f(inst.hi[2]), 0]);
        }
        let cards_at = scene.len() as u32;
        for card in cache.cards() {
            let inst = &packed.instances[instance_index[&card.instance] as usize];
            let mesh_card = cache
                .field_cards(&packed, inst.field)
                .card(card.axis)
                .copied()
                .expect("a resident card is one of its mesh's");
            let f = f32::to_bits;
            let (lo, hi) = (mesh_card.obb_min, mesh_card.obb_max);
            scene.push([f(lo[0]), f(lo[1]), f(lo[2]), 0]);
            scene.push([f(hi[0]), f(hi[1]), f(hi[2]), 0]);
            scene.push([
                card.at[0] | card.at[1] << 16,
                card.size[0] | card.size[1] << 16,
                card.axis.index() as u32 | u32::from(card.lit) << 8,
                instance_index[&card.instance],
            ]);
        }
        let scene_buffer = self.scene.ensure(
            device,
            SURFACE_CACHE_SCENE,
            scene.len() as u64 * 16,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(scene_buffer, 0, &u32_bytes(scene.as_flattened()))?;
        // The frame.
        let inputs = FrameInputs::new(plan, lighting, cache.settings().bounce_rays);
        let mut lights: Vec<GpuLight> = inputs.lights.clone();
        let light_count = lights.len() as u32;
        if lights.is_empty() {
            lights.push(GpuLight::EMPTY);
        }
        let light_bytes: Vec<u8> = lights
            .iter()
            .flat_map(|l| [l.pos_range, l.color, l.dir_kind, l.cone])
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        let lights_buffer = self.lights.ensure(
            device,
            "lighting.surface_cache.lights",
            light_bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        device.write_buffer(lights_buffer, 0, &light_bytes)?;
        let tiles = plan.tiles.len() as u32;
        let tile_buffer = self.tiles.ensure(
            device,
            "lighting.surface_cache.tiles",
            u64::from(tiles) * 16,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        if tiles > 0 {
            device.write_buffer(tile_buffer, 0, &u32_bytes(plan.tiles.as_flattened()))?;
        }
        let mut record: Vec<u8> = Vec::with_capacity(FRAME_BYTES as usize);
        let v4 = |out: &mut Vec<u8>, v: [f32; 3], w: f32| {
            for x in [v[0], v[1], v[2], w] {
                out.extend(x.to_le_bytes());
            }
        };
        v4(
            &mut record,
            inputs.to_sun,
            if inputs.sun_on { 1.0 } else { 0.0 },
        );
        v4(&mut record, inputs.sun, 0.0);
        v4(&mut record, inputs.sky_up, 0.0);
        v4(&mut record, inputs.sky_down, 0.0);
        for v in [
            light_count,
            packed.instances.len() as u32,
            cards_at,
            inputs.rays,
        ] {
            record.extend(v.to_le_bytes());
        }
        for v in [plan.frame as u32, self.size[0], self.size[1], tiles] {
            record.extend(v.to_le_bytes());
        }
        for d in &inputs.dirs {
            for x in d {
                record.extend(x.to_le_bytes());
            }
        }
        // The clipmap and the radiance cache (LGT-39).
        let clip = cache.clipmap();
        let levels = clip.levels(plan.origin);
        let (probes_per_side, rc_on, rc_count) = match radiance {
            Some((rp, _, n)) => (n, 1, rp.probes.len() as u32),
            None => (0, 0, 0),
        };
        for v in [clip.settings().resolution, probes_per_side, rc_on, rc_count] {
            record.extend(v.to_le_bytes());
        }
        for l in &levels {
            v4(&mut record, l.min, l.voxel);
        }
        for l in &levels {
            for v in [l.wrap[0], l.wrap[1], l.wrap[2], 0] {
                record.extend(v.to_le_bytes());
            }
        }
        let probe_levels = radiance.map(|(rp, _, _)| rp.levels).unwrap_or_default();
        for l in &probe_levels {
            v4(&mut record, l.min, l.spacing);
        }
        for l in &probe_levels {
            for v in [l.wrap[0], l.wrap[1], l.wrap[2], 0] {
                record.extend(v.to_le_bytes());
            }
        }
        debug_assert_eq!(record.len() as u64, FRAME_BYTES);
        debug_assert_eq!(levels.len(), CLIPMAP_LEVELS);
        device.write_buffer(self.frame, 0, &record)?;
        let sdf = self.sdf.get().expect("written above");
        let (gsdf, gsdf_cells) = self.clipmap_buffers().expect("uploaded above");
        let probes = radiance.map_or(self.no_probes, |(_, b, _)| b);
        let groups = [tiles.min(DISPATCH_X), tiles.div_ceil(DISPATCH_X)];
        Ok(Some(SurfaceCacheDispatch {
            light: self.light,
            combine: self.combine,
            light_bindings: vec![
                BindingResource::buffer(self.frame),
                BindingResource::buffer(lights_buffer),
                BindingResource::buffer(scene_buffer),
                BindingResource::buffer(sdf),
                BindingResource::buffer(tile_buffer),
                BindingResource::Texture(self.albedo),
                BindingResource::Texture(self.normal_depth),
                BindingResource::Texture(self.radiance),
                BindingResource::buffer(self.lighting),
                BindingResource::buffer(gsdf),
                BindingResource::buffer(gsdf_cells),
                BindingResource::buffer(probes),
            ],
            combine_bindings: vec![
                BindingResource::buffer(self.frame),
                BindingResource::buffer(scene_buffer),
                BindingResource::buffer(tile_buffer),
                BindingResource::Texture(self.albedo),
                BindingResource::Texture(self.emissive),
                BindingResource::buffer(self.lighting),
                BindingResource::Texture(self.radiance),
            ],
            groups,
        }))
    }

    /// Prepares and runs a frame's update on its own submission (tests and tools; the feature
    /// adds the same dispatches to its graph).
    pub fn update(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
    ) -> Result<(), LightingError> {
        self.update_timed(device, cache, plan, lighting, None)
    }

    /// [`Self::update`] with the scene's card-capture sources (LGT-43): cards whose meshes
    /// have a GPU source are captured through their materials first.
    pub fn update_with_captures(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
        sources: &CaptureSources<'_>,
    ) -> Result<(), LightingError> {
        let (capture, dispatch) =
            self.prepare(device, cache, plan, lighting, None, Some(sources))?;
        if capture.is_none() && dispatch.is_none() {
            return Ok(());
        }
        device.submit_with("lighting.surface_cache", |encoder| {
            if let Some(capture) = &capture {
                capture.record(encoder, None);
            }
            if let Some(dispatch) = &dispatch {
                dispatch.record_light(encoder, None);
                dispatch.record_combine(encoder, None);
            }
        });
        Ok(())
    }

    /// [`Self::update`], with each pass timed by `timer` when given (read it with
    /// [`GpuTimer::read`] after).
    pub fn update_timed(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
        timer: Option<&GpuTimer>,
    ) -> Result<(), LightingError> {
        if let (_, Some(dispatch)) = self.prepare(device, cache, plan, lighting, None, None)? {
            if let Some(t) = timer {
                t.begin_frame();
            }
            device.submit_with("lighting.surface_cache", |encoder| {
                dispatch.record_light(
                    encoder,
                    timer.and_then(|t| t.pass(SURFACE_CACHE_LIGHT_PASS)),
                );
                dispatch.record_combine(
                    encoder,
                    timer.and_then(|t| t.pass(SURFACE_CACHE_COMBINE_PASS)),
                );
                if let Some(t) = timer {
                    t.resolve(encoder);
                }
            });
        }
        Ok(())
    }

    /// The card attributes the atlas holds, row-major (tests and tools).
    pub fn read_attributes(&self, device: &Device) -> Result<CardAttributes, LightingError> {
        let halves = |t: Texture| -> Result<Vec<[f32; 4]>, LightingError> {
            let data = device.read_texture(t, 0, 0)?;
            Ok(data
                .bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| {
                    let h = |i: usize| f16_to_f32(u16::from_le_bytes([c[i], c[i + 1]]));
                    [h(0), h(2), h(4), h(6)]
                })
                .collect())
        };
        let albedo = device.read_texture(self.albedo, 0, 0)?;
        Ok(CardAttributes {
            size: self.size,
            albedo: albedo.bytes.as_chunks::<4>().0.to_vec(),
            normal_depth: halves(self.normal_depth)?,
            emissive: halves(self.emissive)?,
        })
    }

    /// The radiance atlas, row-major.
    pub fn read_radiance(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError> {
        let data = device.read_texture(self.radiance, 0, 0)?;
        Ok(data
            .bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| {
                let h = |i: usize| f16_to_f32(u16::from_le_bytes([c[i], c[i + 1]]));
                [h(0), h(2), h(4), h(6)]
            })
            .collect())
    }

    /// Direct and indirect irradiance per texel, row-major.
    pub fn read_irradiance(&self, device: &Device) -> Result<Irradiance, LightingError> {
        let n = u64::from(self.size[0]) * u64::from(self.size[1]);
        let bytes = device.read_buffer(self.lighting, 0, n * 32)?;
        let mut direct = Vec::with_capacity(n as usize);
        let mut indirect = Vec::with_capacity(n as usize);
        for (i, c) in bytes.as_chunks::<16>().0.iter().enumerate() {
            let v =
                [0, 1, 2, 3].map(|k| f32::from_le_bytes(c[k * 4..k * 4 + 4].try_into().unwrap()));
            if i % 2 == 0 {
                direct.push(v);
            } else {
                indirect.push(v);
            }
        }
        Ok((direct, indirect))
    }

    /// GPU bytes held: the atlas layers and every buffer (LGT-41's memory report).
    pub fn gpu_bytes(&self, device: &Device) -> u64 {
        let textures: u64 = [self.albedo, self.normal_depth, self.emissive, self.radiance]
            .into_iter()
            .map(|t| crate::sdf_gi::texture_bytes(device, t))
            .sum();
        let buffers: u64 = [self.lighting, self.frame, self.no_probes]
            .into_iter()
            .map(|b| crate::sdf_gi::buffer_bytes(device, b))
            .sum();
        let grown: u64 = [
            &self.lights,
            &self.scene,
            &self.sdf,
            &self.tiles,
            &self.gsdf_cells,
        ]
        .iter()
        .map(|g| g.bytes())
        .sum();
        textures
            + buffers
            + grown
            + self.gsdf.map_or(0, |(_, size)| size)
            + self.capture.gpu_bytes()
    }

    pub fn destroy(mut self, device: &Device) {
        for t in [self.albedo, self.normal_depth, self.emissive, self.radiance] {
            device.destroy_texture(t);
        }
        device.destroy_buffer(self.lighting);
        device.destroy_buffer(self.frame);
        device.destroy_buffer(self.no_probes);
        if let Some((b, _)) = self.gsdf.take() {
            device.destroy_buffer(b);
        }
        for g in [
            &mut self.lights,
            &mut self.scene,
            &mut self.sdf,
            &mut self.tiles,
            &mut self.gsdf_cells,
        ] {
            g.destroy(device);
        }
        self.capture.destroy(device);
    }
}

pub(crate) fn u32_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Every field as one word array: 16-word records in field order, then each field's index
/// (stored brick numbers unchanged: its records say where its bricks start), then its bricks.
fn pack_fields(cache: &SurfaceCache) -> Vec<u32> {
    let fields = cache.fields_in_order();
    let mut records = Vec::with_capacity(fields.len() * FIELD_WORDS);
    let mut tail: Vec<u32> = Vec::new();
    let base = (fields.len() * FIELD_WORDS) as u32;
    for f in &fields {
        let index_off = base + tail.len() as u32;
        tail.extend(&f.index);
        let brick_off = base + tail.len() as u32;
        for brick in f.data.as_chunks::<MESH_SDF_BRICK_SAMPLES>().0 {
            for w in brick.as_chunks::<4>().0 {
                tail.push(u32::from_le_bytes([
                    w[0] as u8, w[1] as u8, w[2] as u8, w[3] as u8,
                ]));
            }
        }
        let hi = f.lattice_max();
        let b = f32::to_bits;
        records.extend([
            b(f.lattice_min[0]),
            b(f.lattice_min[1]),
            b(f.lattice_min[2]),
            b(f.voxel),
            b(hi[0]),
            b(hi[1]),
            b(hi[2]),
            b(f.band_voxels),
            f.bricks[0],
            f.bricks[1],
            f.bricks[2],
            index_off,
            brick_off,
            u32::from(f.two_sided),
            0,
            0,
        ]);
    }
    debug_assert!(fields.iter().all(|f| {
        f.index.iter().all(|e| {
            e & MESH_SDF_EMPTY != 0 || (*e as usize) < f.data.len() / MESH_SDF_BRICK_SAMPLES
        })
    }));
    records.extend(tail);
    records
}

fn pipelines(
    device: &Device,
    shaders: &ShaderLibrary,
) -> Result<(Pipeline, Pipeline), RenderError> {
    let c = ShaderStages::COMPUTE;
    let texture = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: false },
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    let light_layout = layout(
        device,
        SURFACE_CACHE_LIGHT_PASS,
        &[
            (c, BindingType::UniformBuffer),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, texture),
            (c, texture),
            (c, texture),
            (c, BindingType::STORAGE_RW),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
        ],
    )?;
    // Module-scope declarations are order-free in WGSL: the trace reads the light pass's
    // bindings.
    let light_source = format!(
        "const TRACE_M: f32 = {SURFACE_CACHE_TRACE_M:?};\nconst BOUNCE_BLEND: f32 = {:?};\n{LIGHT_WGSL}{SURFACE_CACHE_TRACE_WGSL}",
        crate::surface_cache::BOUNCE_BLEND,
    );
    let light = create_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: SURFACE_CACHE_LIGHT_PASS.into(),
            shader: shaders.stage(&light_source, "surface_cache_light"),
            layouts: vec![light_layout],
            push_constant_bytes: 0,
        }),
    )?;
    let combine_layout = layout(
        device,
        SURFACE_CACHE_COMBINE_PASS,
        &[
            (c, BindingType::UniformBuffer),
            (c, BindingType::STORAGE_READ),
            (c, BindingType::STORAGE_READ),
            (c, texture),
            (c, texture),
            (c, BindingType::STORAGE_READ),
            (
                c,
                BindingType::StorageTexture {
                    format: Format::Rgba16Float,
                    access: StorageAccess::WriteOnly,
                    dimension: ViewDimension::D2,
                },
            ),
        ],
    )?;
    let combine = create_pipeline(
        device,
        shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: SURFACE_CACHE_COMBINE_PASS.into(),
            shader: shaders.stage(
                &format!("{COMBINE_PRELUDE}{COMBINE_WGSL}"),
                "surface_cache_combine",
            ),
            layouts: vec![combine_layout],
            push_constant_bytes: 0,
        }),
    )?;
    Ok(((light, light_layout), (combine, combine_layout)))
}
