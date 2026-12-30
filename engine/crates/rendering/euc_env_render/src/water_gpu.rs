//! Water on the GPU (ENV-07, ENV-38): how any water is shaded, and the lakes and pools. Rivers
//! (`river_gpu.rs`, ENV-08) are drawn in the lakes' pass.
//!
//! After lighting's resolve and before the sky, the fog and the clouds, so all of them see water
//! as a surface: `env.ocean_copy` keeps what lies under it (`scene.hdr` and the depth) once a
//! view, `env.ocean` (`ocean_gpu.rs`) draws the sea and `env.water` the still water, over
//! `scene.hdr`, `gbuffer.normal`, `gbuffer.motion` and `gbuffer.depth`, blending the refracted
//! scene in the shader. [`WATER_SHADE_WGSL`] is what both do to a point of their surface; each
//! says what its water is like through `medium`. Neither adds a storage buffer to the four the
//! renderer's forward lighting binds.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

use euc_env_water::{OceanSurface, RiverSurface, StillSurface, WaterBodyId, WaterBodyKind};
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
    IndexFormat, LoadOp, PipelineDesc, PipelineHandle, RhiError, SampleKind, Sampler, SamplerKind,
    ShaderStages, StoreOp, Texture, TextureDesc, TextureDimension, TextureUsage, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode, ViewDimension,
};

use crate::atmosphere_gpu::{ENV_FOG_WGSL, ENV_PARAMS_WGSL};
use crate::feature::ANALYTIC_SKY_WGSL;
use crate::ocean::{anchor, extent, OceanLook};
use crate::ocean_detail::{detail_sampler, no_detail, DETAIL_REACH_M, DETAIL_TEXTURE};
use crate::ocean_gpu::Ocean;
use crate::river::{join, Lakes, Sea};
use crate::river_gpu::Rivers;
use crate::sea_mask::{Basin, SeaMask, SEA_MASK};
use crate::settings::WaterQuality;
use crate::water::{
    body_uniform, by_precedence, drawn_levels, screen_part, seen_from, stood, view_head, Overlaps,
    Shape, Stood, WaterLook, MAX_BODIES, MAX_FALLS, RIPPLES, STILL_UNIFORM_BYTES,
};

/// Copies the lit scene and its depth, once a view, for the water to refract.
pub const OCEAN_COPY_PASS: &str = "env.ocean_copy";
/// Draws the lakes and pools.
pub const WATER_PASS: &str = "env.water";
const WATER_SCENE: &str = "env.water_scene";
pub(crate) const WATER_DEPTH: &str = "env.water_depth";

const WATER_COPY_WGSL: &str = r#"
@group(1) @binding(0) var hdr_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_depth_2d;

struct CopyOut {
    @location(0) scene: vec4<f32>,
    @location(1) depth: f32,
};

@fragment
fn fs_water_copy(@builtin(position) pos: vec4<f32>) -> CopyOut {
    let px = vec2<i32>(pos.xy);
    var out: CopyOut;
    out.scene = textureLoad(hdr_tex, px, 0);
    out.depth = textureLoad(depth_tex, px, 0);
    return out;
}
"#;

/// White water, whoever finds it (ENV-40): how much of a pixel it covers. Its pattern is
/// world noise that repeats each 64 m. `water_shade` lights it (`water_foam_light`).
pub(crate) const WATER_FOAM_WGSL: &str = r#"
fn foam_lattice(at: vec2<i32>, count: i32, seed: u32) -> f32 {
    let wrapped = ((at % vec2<i32>(count)) + vec2<i32>(count)) % vec2<i32>(count);
    var h = (u32(wrapped.x) * 0x8da6b343u) ^ (u32(wrapped.y) * 0xd8163841u) ^ seed;
    h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
    h = (h ^ (h >> 12u)) * 0x297a2d39u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 16777216.0;
}

// Noise of `count` cells to 64 m.
fn foam_noise(q: vec2<f32>, count: i32, seed: u32) -> f32 {
    let at = q * (f32(count) / 64.0);
    let whole = floor(at);
    let i = vec2<i32>(whole);
    let f = at - whole;
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = foam_lattice(i, count, seed);
    let b = foam_lattice(i + vec2<i32>(1, 0), count, seed);
    let c = foam_lattice(i + vec2<i32>(0, 1), count, seed);
    let d = foam_lattice(i + vec2<i32>(1, 1), count, seed);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// How much of a pixel `wide` metres wide at `q`, metres on the pattern, is foam where a share
// `amount` of the water about it is. Where the pattern is finer than the pixel it is that share.
fn water_foam(q: vec2<f32>, amount: f32, wide: f32) -> f32 {
    let fine = 1.0 - smoothstep(0.1, 0.4, wide);
    if (amount >= 1.0 || fine <= 0.0) {
        return clamp(amount, 0.0, 1.0);
    }
    // Clumps 90 cm across, strands and bubbles.
    let n = 0.5 * foam_noise(q, 72, 0x9e3779b9u) + 0.3 * foam_noise(q, 200, 0x7f4a7c15u) + 0.2 * foam_noise(q, 556, 0x51a7e3b9u);
    // Spread so that every value from 0 to 1 is about as common.
    let even = smoothstep(0.25, 0.75, n);
    // How far a ramp 0.3 wide comes down those values for its mean to be the share asked for.
    let part = min(amount, 1.0 - amount);
    let down = select(part + 0.15, sqrt(0.6 * part), part < 0.15);
    let cover = clamp((even + select(down, 1.3 - down, amount > 0.5) - 1.0) / 0.3, 0.0, 1.0);
    return mix(amount, cover, fine);
}
"#;

/// Foam that runs over the water it is on.
pub(crate) const WATER_FOAM_RUNNING_WGSL: &str = r#"
// The foam a fall leaves, of `foot` as `water_foot` has it, running out from it: two copies of the
// pattern, each put back every 2 s while the other is all there is. `clock` is where the anchor is on
// the pattern, and seconds.
fn water_foam_running(q: vec2<f32>, foot: vec3<f32>, clock: vec3<f32>, wide: f32) -> f32 {
    var out = 0.0;
    for (var i = 0u; i < 2u; i = i + 1u) {
        let turns = 0.5 * clock.z + 0.5 * f32(i);
        let share = fract(turns);
        let put = f32(i32(floor(turns)) % 8 + 8 * i32(i)) * vec2<f32>(11.3, 7.7);
        let at = q - foot.yz * (2.0 * share - 1.0) + put + clock.xy;
        out = out + (1.0 - abs(2.0 * share - 1.0)) * water_foam(at, foot.x, wide);
    }
    return out;
}
"#;

/// The foam where rivers fall into the water being drawn, over `still.falls`.
pub(crate) const WATER_FALLS_WGSL: &str = r#"
// The share of `body` that is white at `q` metres from the anchor for the falls into it, and the
// way their water runs out there, in m/s.
fn water_foot(body: u32, q: vec2<f32>) -> vec3<f32> {
    var calm = 1.0;
    var most = 0.0;
    var runs = vec2<f32>(0.0);
    for (var i = 0u; i < min(still.counts.z, 16u); i = i + 1u) {
        let fall = still.falls[2u * i];
        if (still.falls[2u * i + 1u].x != f32(body)) {
            continue;
        }
        let off = q - fall.xy;
        let r = length(off);
        if (r >= fall.z) {
            continue;
        }
        let share = fall.w * (1.0 - smoothstep(0.3, 1.0, r / fall.z));
        calm = calm * (1.0 - share);
        if (share > most) {
            most = share;
            runs = 0.6 * off / max(r, 0.5);
        }
    }
    return vec3<f32>(1.0 - calm, runs);
}
"#;

/// The sine and cosine every wave and ripple is summed with.
pub(crate) const WATER_SIN_COS_WGSL: &str = r#"
// The water kernel's sine and cosine (`euc_env_water::kernel::sin_cos`): polynomials on a
// quarter turn, and the quadrant.
fn water_sin_cos(x: f32) -> vec2<f32> {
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
"#;

/// What a surface's shader binds after its own uniform, at binding 0.
const WATER_HEAD_WGSL: &str = r#"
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

// The scene behind the water at texel `px`. Some devices store a light too bright for a half as
// infinity.
fn water_scene(px: vec2<i32>) -> vec3<f32> {
    return min(textureLoad(scene_tex, px, 0).rgb, vec3<f32>(65504.0));
}
"#;

/// How any water is shaded, whatever its surface: the sky and the lights off it, and the
/// scene and the scattered light through it.
const WATER_SHADE_WGSL: &str = r#"
// Water's reflectance facing it, ((n - 1) / (n + 1))^2, and its refractive index.
const WATER_F0: f32 = 0.0204;
const WATER_IOR: f32 = 1.333;
// The length of water with no bed under it.
const NO_BED_M: f32 = 1.0e6;
const WATER_MAX_NITS: f32 = 60000.0;
const WATER_FOAM_ALBEDO: f32 = 0.8;
const WATER_FOAM_ROUGHNESS: f32 = 0.9;
// Places looked at for the bed where a bent look meets it. Two do over a flat one.
const WATER_STEPS: i32 = 12;
// How much of the picture's height the bed's fall is read over, where its track leaves the view.
const WATER_EDGE_SHARE: f32 = 0.05;
// How many times faster than a flat bed's the gap to the bed falls at the edge of a thing on it.
const WATER_EDGE_FALL: f32 = 3.0;
// How many times more than over level ground the depths of four neighbouring pixels may differ and
// still be of one surface.
const WATER_EVEN: f32 = 4.0;
// The most of the way to the picture's edge that the place a colour is taken from is moved.
const WATER_ROOM: f32 = 0.67;
// How far apart along the picture's edge the bed's planes are read, in widths of the picture (or
// heights, along a side), and how far apart the four places are that each is read at, in heights.
const WATER_BESIDE_SHARE: f32 = 0.14;
const WATER_PLANE_SHARE: f32 = 0.04;

// The water being shaded. Each surface's shader fills it in before `water_shade`.
struct WaterMedium {
    absorption: vec3<f32>,
    roughness: f32,
    scattering: vec3<f32>,
    // The share of the light on the surface that shows through it from below.
    underside: f32,
    // The water's own reflection fades in over this depth, in metres; 0 is all of it at once.
    shore_m: f32,
    // The share of the mirrored light that is the sky; the rest is lighting's ambient light.
    sky_share: f32,
    // Which sky: `SKY_FROM_*`; from `SKY_FROM_CUBE` up, the cubemap, whose mips less one it adds.
    sky_from: u32,
    // How much of the pixel is foam, 0 to 1 (ENV-40).
    foam: f32,
};
var<private> medium: WaterMedium;
const SKY_FROM_AMBIENT: u32 = 0u;
const SKY_FROM_ANALYTIC: u32 = 1u;
const SKY_FROM_CUBE: u32 = 2u;

fn water_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let wrapped = (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select(wrapped, p, n.z >= 0.0);
}

// What the water at `p` mirrors along `d`, without the sun's disc, which the direct light
// reflects: the medium's share of the sky, and lighting's ambient light for the rest.
fn water_sky(p: vec3<f32>, d: vec3<f32>, roughness: f32) -> vec3<f32> {
    let share = select(medium.sky_share, 0.0, medium.sky_from == SKY_FROM_AMBIENT);
    var out = vec3<f32>(0.0);
    if (share < 1.0) {
        out = (1.0 - share) * fwd_ambient_radiance(p, d);
    }
    if (share > 0.0) {
        var sky: vec3<f32>;
        if (medium.sky_from > SKY_FROM_ANALYTIC) {
            let lod = roughness * f32(medium.sky_from - SKY_FROM_CUBE);
            sky = textureSampleLevel(sky_cube, fwd_capture_sampler, d, lod).rgb;
        } else {
            sky = sky_radiance(d, false);
        }
        out = out + share * sky;
    }
    return out;
}

// Unit direction from `p` to the eye, or against the view where it is orthographic.
fn water_to_eye(p: vec3<f32>) -> vec3<f32> {
    if (u_view.camera_pos.w == 0.0) {
        return normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    }
    return normalize(u_view.camera_pos.xyz - p);
}

"#;

/// The scene under the water, whichever way it is sought.
const WATER_BED_WGSL: &str = r#"
// The scene under the water at a pixel, from the scene origin; w is 0 where nothing was drawn.
fn water_bed(px: vec2<i32>) -> vec4<f32> {
    let depth = textureLoad(scene_depth, px, 0).r;
    if (depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) * u_view.viewport.zw;
    let h = u_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return vec4<f32>(h.xyz / h.w, 1.0);
}

struct WaterSeen {
    color: vec3<f32>,
    // Metres to it from the surface.
    path: f32,
    found: bool,
};
"#;

/// `water_through` from `medium` up: the bent look is followed to the bed. It and the sun's
/// shadow in the water are what `low` leaves out ([`WATER_THROUGH_LOW_WGSL`]).
const WATER_THROUGH_WGSL: &str = r#"
// The way `t` of a look bent at the surface, on the screen: the point `s` metres on is at
// `origin + s * along` in clip space.
struct WaterTrack {
    origin: vec4<f32>,
    along: vec4<f32>,
    // The height and the depth of the surface point.
    top: f32,
    surface: f32,
    // The most the depth differs between four neighbouring pixels of one surface.
    even: f32,
};

struct WaterGap {
    // How far the point is before what is seen at its place on the screen, below 0 when behind
    // it. Over a flat bed, at any tilt, it falls in a straight line along the track, so a line
    // through two of them finds the bed.
    gap: f32,
    // Whether what is seen there can be the bed: something was drawn, and it is under the water.
    bed: bool,
};

fn water_place(track: WaterTrack, s: f32) -> vec2<f32> {
    let c = track.origin + s * track.along;
    let ndc = c.xy / max(c.w, 1e-4);
    return vec2<f32>(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y) * u_view.viewport.xy;
}

// The gap `s` metres along the track. Depths are straight across the screen where the bed is
// flat, so the four about the point are mixed: seen low, a pixel covers metres of bed.
fn water_gap(track: WaterTrack, s: f32) -> WaterGap {
    let at = water_place(track, s) - vec2<f32>(0.5);
    let corner = clamp(floor(at), vec2<f32>(0.0), u_view.viewport.xy - vec2<f32>(2.0));
    let w = at - corner;
    let i = corner + vec2<f32>(0.5);
    let d = vec4<f32>(
        textureLoad(scene_depth, render_texel(i), 0).r,
        textureLoad(scene_depth, render_texel(i + vec2<f32>(1.0, 0.0)), 0).r,
        textureLoad(scene_depth, render_texel(i + vec2<f32>(0.0, 1.0)), 0).r,
        textureLoad(scene_depth, render_texel(i + vec2<f32>(1.0)), 0).r);
    let c = track.origin + s * track.along;
    let nearest = max(max(d.x, d.y), max(d.z, d.w));
    let farthest = min(min(d.x, d.y), min(d.z, d.w));
    // Never between the edge of one thing and what is behind it: nothing is there.
    let part = select(w, step(vec2<f32>(0.5), w), nearest - farthest > track.even);
    let rows = mix(d.xz, d.yw, part.x);
    var under = nearest <= track.surface;
    if (!under) {
        // Nearer to the eye than the surface point: still the bed, near the eye's own feet, when
        // it is lower than the water.
        let ndc = (at + vec2<f32>(0.5)) * u_view.viewport.zw * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
        let h = u_view.inv_view_proj * vec4<f32>(ndc, nearest, 1.0);
        under = h.y / h.w < track.top;
    }
    return WaterGap(c.z - mix(rows.x, rows.y, part.y) * c.w, farthest > 0.0 && under);
}

// How far along the track leaves the view.
fn water_leaves(track: WaterTrack) -> f32 {
    // Each side as a line that is over 0 inside.
    let inside = vec4<f32>(track.origin.w - track.origin.xy, track.origin.w + track.origin.xy);
    let along = vec4<f32>(track.along.w - track.along.xy, track.along.w + track.along.xy);
    let s = max(inside, vec4<f32>(0.0)) / max(-along, vec4<f32>(1e-9));
    return min(min(s.x, s.y), min(s.z, s.w));
}

// Where the line through two gaps `(s, gap)`, the second further on, comes to 0; far off when it
// does not.
fn water_meets(a: vec2<f32>, b: vec2<f32>) -> f32 {
    let fall = a.y - b.y;
    return select(NO_BED_M, b.x + b.y * (b.x - a.x) / max(fall, 1e-30), fall > 1e-6 * abs(a.y));
}

// The most that depths of one surface differ between four neighbouring pixels: some times what
// they do over level ground at the height `h`.
fn water_even(h: f32) -> f32 {
    let m = u_view.inv_view_proj;
    let c = vec3<f32>(m[0].y, m[1].y, m[2].y) - h * vec3<f32>(m[0].w, m[1].w, m[2].w);
    return WATER_EVEN * 2.0 * dot(abs(c.xy), u_view.viewport.zw) / max(abs(c.z), 1e-30);
}

// Where the colour at `at` is taken from, for the pixel at `eye_px`. Past the picture's edge there is
// none, and its last pixels drawn out would smear. So the move from the one to the other eases off
// where it comes near WATER_ROOM of the way to the edge, across and down apart: things by the edge are
// stretched, and at the edge itself the pixel shows what is straight behind it.
fn water_shown(eye_px: vec2<f32>, at: vec2<f32>) -> vec2<f32> {
    let off = at - eye_px;
    let room = WATER_ROOM * max(select(eye_px, u_view.viewport.xy - eye_px, off > vec2<f32>(0.0)), vec2<f32>(1e-3));
    let x = min(abs(off) / room, vec2<f32>(1.5));
    let bent = max(x - vec2<f32>(0.5), vec2<f32>(0.0));
    return eye_px + sign(off) * room * (x - 0.5 * bent * bent);
}

// Whether what is seen at a place can be under the water.
fn water_under(track: WaterTrack, at: vec2<f32>) -> bool {
    let depth = textureLoad(scene_depth, render_texel(at), 0).r;
    if (depth <= track.surface) {
        return depth > 0.0;
    }
    let ndc = at * u_view.viewport.zw * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let h = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    return h.y / h.w < track.top;
}

// Where a look that leaves the picture `leaves` metres on, `gap` before the bed, meets the bed. `path`
// is where it does if the bed goes on as it came to the edge. A side of the hollow that is in the
// picture further along that edge may rise to the look sooner, so the bed's planes there go on too.
fn water_beside(track: WaterTrack, leaves: f32, gap: f32, path: f32) -> f32 {
    let size = u_view.viewport.xy;
    let last = size - vec2<f32>(1.0);
    let edge = clamp(floor(water_place(track, leaves)), vec2<f32>(0.0), last);
    let depth = textureLoad(scene_depth, vec2<i32>(edge), 0).r;
    let room = min(edge, last - edge);
    // Along the edge, and into the picture off it.
    let along = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), room.y <= room.x);
    let inward = (vec2<f32>(1.0) - along) * select(vec2<f32>(1.0), vec2<f32>(-1.0), edge > 0.5 * size);
    let step = max(floor(WATER_PLANE_SHARE * size.y), 2.0);
    var out = path;
    for (var i = 0; i < 6; i = i + 1) {
        let side = select(-1.0, 1.0, (i & 1) == 1);
        let shift = side * f32(i / 2 + 1) * WATER_BESIDE_SHARE * size;
        let a = clamp(edge + round(shift) * along, vec2<f32>(0.0), last);
        let b = a - side * step * along;
        let c = a + step * inward;
        let d = vec4<f32>(
            textureLoad(scene_depth, vec2<i32>(a), 0).r,
            textureLoad(scene_depth, vec2<i32>(b), 0).r,
            textureLoad(scene_depth, vec2<i32>(c), 0).r,
            textureLoad(scene_depth, vec2<i32>(b + c - a), 0).r);
        if (min(min(d.x, d.y), min(d.z, d.w)) <= 0.0) {
            continue;
        }
        // Four on one plane, or the edge of a thing runs between them. The plane through three:
        // its depth's change by the pixel, then in clip space, where it is 0 on the plane and over
        // 0 before it.
        let slope = ((d.x - d.y) * side * along + (d.z - d.x) * inward) / step;
        let per_ndc = 0.5 * slope * size * vec2<f32>(1.0, -1.0);
        let middle = d.x + dot(slope, 0.5 * size - a - vec2<f32>(0.5));
        let plane = vec4<f32>(-per_ndc, 1.0, -middle);
        let fall = -dot(plane, track.along);
        if (fall <= 0.0) {
            continue;
        }
        // Not the steep side of a rock, nor a plane that lies well over the bed at the edge, as a
        // rock's top does. One a little over it, as on a bumpy bed, is taken to touch it there.
        let up = plane * u_view.view_proj;
        let level = smoothstep(0.75, 0.88, abs(up.y) / length(up.xyz));
        let over = (d.x + dot(slope, edge - a)) / max(depth, 1e-30) - 1.0;
        let before = max(dot(plane, track.origin) - leaves * fall, gap);
        let uneven = abs(d.y + d.z - d.x - d.w) / d.x;
        let share = level * (1.0 - smoothstep(0.0, 0.1, over)) * (1.0 - smoothstep(0.02, 0.06, uneven));
        out = min(out, mix(path, min(leaves + before / fall, path), share));
    }
    return out;
}

// What lies along `t` past the surface point `p`: where the bent look meets the bed, sought along
// its track in the depth copy between a point before the bed and one behind it.
fn water_through(p: vec3<f32>, t: vec3<f32>, pos: vec4<f32>) -> WaterSeen {
    let px = vec2<i32>(pos.xy);
    let bed = water_bed(px);
    var out: WaterSeen;
    out.found = bed.w > 0.0;
    out.path = NO_BED_M;
    out.color = water_scene(px);
    if (!out.found) {
        return out;
    }
    let straight = distance(bed.xyz, p);
    let track = WaterTrack(u_view.view_proj * vec4<f32>(p, 1.0), u_view.view_proj * vec4<f32>(t, 0.0), p.y, pos.z, water_even(bed.y));
    let depth = textureLoad(scene_depth, px, 0).r;
    // The last point known to be before the bed, and the first known to be behind it: a gap of 0
    // there is one that is not known, below 0 a true one.
    var near = vec2<f32>(0.0, max(track.origin.z - depth * track.origin.w, 0.0));
    var far = vec2<f32>(NO_BED_M, 0.0);
    let start = near.y;
    let leaves = water_leaves(track);
    // First, the height of what is straight behind.
    let drop = (bed.y - p.y) * sign(t.y);
    let level = select(straight, min(drop / max(abs(t.y), 0.05), straight), drop > 0.0);
    var s = level;
    var met = false;
    var steps = 0;
    for (var n = 0; n < WATER_STEPS; n = n + 1) {
        s = min(s, leaves);
        steps = n;
        let here = water_gap(track, s);
        if (!here.bed) {
            // Something stands before the water, or nothing is there: look short of it.
            far = vec2<f32>(s, 0.0);
            s = 0.5 * (near.x + s);
            continue;
        }
        if (abs(here.gap) <= 1e-3 * start) {
            near = vec2<f32>(s, here.gap);
            met = true;
            break;
        }
        if (here.gap < 0.0) {
            far = vec2<f32>(s, here.gap);
        } else {
            let before = near;
            near = vec2<f32>(s, here.gap);
            if (s >= leaves) {
                break;
            }
            if (far.x >= NO_BED_M) {
                s = clamp(water_meets(before, near), 1.25 * s, 4.0 * s);
                continue;
            }
        }
        // Between the two: where a flat bed would be, then by halves, which a step cannot slow.
        let share = select(0.5, clamp(near.y / max(near.y - far.y, 1e-30), 0.1, 0.9), far.y < 0.0 && n < 3);
        s = mix(near.x, far.x, share);
    }
    var found = met || far.y < 0.0;
    if (found) {
        out.path = near.x;
        if (!met) {
            out.path = mix(near.x, far.x, near.y / (near.y - far.y));
        }
    }
    // A pixel of the track, in metres, there.
    let c = track.origin + select(near.x, out.path, found) * track.along;
    let pace = 0.5 * length((track.along.xy - c.xy / c.w * track.along.w) * u_view.viewport.xy) / c.w;
    let pixel = 1.0 / max(pace, 1e-3);
    if (found && steps > 1) {
        // Where the gap falls much faster than toward the bed straight behind, that is the edge of
        // something standing on the bed, and the look goes on behind it.
        let clear = max(out.path - 1.5 * pixel, 0.0);
        let past = out.path + 1.5 * pixel;
        let short = water_gap(track, clear);
        let fall = short.gap - water_gap(track, past).gap;
        if (short.bed && fall > WATER_EDGE_FALL * start * (past - clear) / level) {
            found = false;
            near = vec2<f32>(clear, short.gap);
        }
    } else if (!found && near.x < leaves && near.x > 3.0 * pixel) {
        // Clear of the edge of what stands before the water, which the four depths straddle.
        let clear = near.x - 1.5 * pixel;
        let short = water_gap(track, clear);
        if (short.bed) {
            near = vec2<f32>(clear, short.gap);
        }
    }
    if (!found) {
        // Past the view's edge, or behind something, the bed goes on as it came there over the
        // last of the view. That is nearly the same for a pixel and the next, so the path makes no
        // step where it begins.
        // On the screen the track runs the faster the nearer it is to the eye.
        let edge = WATER_EDGE_SHARE * u_view.viewport.y * pixel;
        var back = near.x - min(level, edge * c.w / max(c.w + edge * track.along.w, 1e-6));
        if (u_view.camera_pos.w != 0.0) {
            // Never up to the eye's own height, where the sky begins.
            back = max(back, -0.5 * abs(u_view.camera_pos.y - p.y) / max(abs(t.y), 1e-3));
        }
        let before = water_gap(track, back);
        out.path = level;
        if (before.bed) {
            out.path = water_meets(vec2<f32>(back, before.gap), near);
        } else if (near.x > 0.0) {
            out.path = water_meets(vec2<f32>(0.0, start), near);
        }
        // Held to the way straight on: a guess must not be longer.
        out.path = clamp(out.path, 0.0, straight);
        if (near.x >= leaves) {
            out.path = water_beside(track, leaves, near.y, out.path);
        }
    }
    // The colour is of the pixel there, or the last one on the way that can be the bed.
    for (var n = 0; n < 2; n = n + 1) {
        let on = select(near.x, out.path, n == 0 && (found || near.x >= leaves));
        let shown = water_shown(pos.xy, water_place(track, on));
        if (water_under(track, shown)) {
            out.color = water_scene(render_texel(shown));
            break;
        }
    }
    return out;
}

// How much of the sun reaches the water at `p`.
fn water_sun(p: vec3<f32>, up: vec3<f32>, l: vec3<f32>, depth: f32, phi: f32) -> f32 {
    return fwd_sun_shadow(p, up, l, depth, phi) * fwd_sun_occlusion(p) * fwd_probe_sun(p);
}
"#;

/// `water_through` and `water_sun` on phones: one look, straight on. What is behind the pixel
/// gives the colour, and the bed is taken to be flat at its height, so the way to it is exact over
/// a flat bed. The copy need not reach past the water.
const WATER_THROUGH_LOW_WGSL: &str = r#"
fn water_through(p: vec3<f32>, t: vec3<f32>, pos: vec4<f32>) -> WaterSeen {
    let px = vec2<i32>(pos.xy);
    let bed = water_bed(px);
    var out: WaterSeen;
    out.found = bed.w > 0.0;
    out.path = NO_BED_M;
    out.color = water_scene(px);
    if (out.found) {
        let straight = distance(bed.xyz, p);
        let drop = (bed.y - p.y) * sign(t.y);
        out.path = select(straight, min(drop / max(abs(t.y), 0.05), straight), drop > 0.0);
    }
    return out;
}

// The cascades' shadow is left out. The far shadow map and the probes are not: they are cheap,
// and keep the day out of a pool under a roof.
fn water_sun(p: vec3<f32>, up: vec3<f32>, l: vec3<f32>, depth: f32, phi: f32) -> f32 {
    return fwd_sun_occlusion(p) * fwd_probe_sun(p);
}
"#;

/// What water mirrors when it does not look for the scene: the sky.
const WATER_MIRROR_SKY_WGSL: &str = r#"
fn water_mirror(p: vec3<f32>, plain: vec3<f32>, r: vec3<f32>, roughness: f32, pos: vec4<f32>) -> vec3<f32> {
    return water_sky(p, r, roughness);
}
"#;

/// What still water mirrors at `high`: the scene, as far as it is in the picture, and the sky where
/// it is not (ENV-39).
const WATER_MIRROR_WGSL: &str = r#"
// Places looked at along the mirrored ray, and then halvings of the step it goes behind the scene in.
const MIRROR_STEPS: i32 = 24;
const MIRROR_HALVINGS: i32 = 4;
// How thick what is seen is taken to be, in metres and by the metre from the eye.
const MIRROR_THICK_M: f32 = 0.5;
const MIRROR_THICK_SHARE: f32 = 0.02;
// How much of the picture's height the scene fades out over at its top and bottom, and how far
// past its sides, where half its width is 1.
const MIRROR_EDGE: f32 = 0.1;
const MIRROR_PAST: f32 = 0.1;
// The roughnesses it fades out between.
const MIRROR_ROUGH: vec2<f32> = vec2<f32>(0.25, 0.4);
// Places the light is taken from where the water is rough.
const MIRROR_TAPS: i32 = 8;
// A thing thinner than this share of the picture's height is mirrored at most this many times as
// bright as what is about it, or as the sky.
const MIRROR_LAMP: f32 = 0.008;
const MIRROR_LAMP_OVER: f32 = 4.0;

// A ray on the screen, where it is straight in depth too: `start` to `to` in normalised device
// coordinates.
struct MirrorRay {
    start: vec3<f32>,
    to: vec3<f32>,
};

// Metres along the view to what has the depth `z`; over the horizon where nothing is.
fn mirror_reach(z: f32) -> f32 {
    let m = u_view.proj;
    return (m[3].z - z * m[3].w) / max(m[2].z - z * m[2].w, 1e-9);
}

fn mirror_pixel(at: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(0.5 + 0.5 * at.x, 0.5 - 0.5 * at.y) * u_view.viewport.xy;
}

// The depth seen where the ray is at `at`.
fn mirror_seen(at: vec3<f32>) -> f32 {
    return textureLoad(scene_depth, render_texel(mirror_pixel(at.xy)), 0).r;
}

// How much of what is seen at `at` counts: all of it in the picture, less toward its top and
// bottom. Past a side the picture's last column stands in, for as long as this is over 0. A ray off
// still water runs all but straight up the picture, and by a side it leaves by a few pixels only:
// a fade inside the picture would take the shore out of the water there, and a cut would show.
fn mirror_inside(at: vec2<f32>) -> f32 {
    let out = max(abs(at.x) - 1.0, 0.0);
    let inside = 0.5 - 0.5 * abs(at.y);
    return clamp(1.0 - out / MIRROR_PAST, 0.0, 1.0) * clamp(inside / MIRROR_EDGE, 0.0, 1.0);
}

// How far along the ray leaves the view, a little past its sides.
fn mirror_leaves(o: vec4<f32>, d: vec4<f32>) -> f32 {
    let wide = vec2<f32>(1.0 + MIRROR_PAST, 1.0);
    let inside = vec4<f32>(wide * o.w - o.xy, wide * o.w + o.xy);
    let along = vec4<f32>(wide * d.w - d.xy, wide * d.w + d.xy);
    let s = max(inside, vec4<f32>(0.0)) / max(-along, vec4<f32>(1e-9));
    return min(min(min(s.x, s.y), min(s.z, s.w)), 1e6);
}

// The height of what is seen where the ray is at `at` and has the depth `z`.
fn mirror_height(at: vec2<f32>, z: f32) -> f32 {
    // At the middle of the pixel read, where that depth is.
    let px = vec2<f32>(render_texel(mirror_pixel(at))) + vec2<f32>(0.5);
    let ndc = vec2<f32>(2.0, -2.0) * px * u_view.viewport.zw + vec2<f32>(-1.0, 1.0);
    let row = u_view.inv_view_proj * vec4<f32>(ndc, z, 1.0);
    return row.y / row.w;
}

// Whether what has the depth `zb` at `b` is what has `za` at `a`, a pixel or so before it, run on
// away from the eye. A deck, a roof or a pontoon seen from just over it goes metres further off
// from one pixel to the next, as the step to another thing does. But it keeps its height, where
// that step runs along the look.
fn mirror_runs_on(a: vec2<f32>, za: f32, b: vec2<f32>, zb: f32) -> bool {
    let near = mirror_reach(za);
    if (mirror_reach(zb) - near <= MIRROR_THICK_M + MIRROR_THICK_SHARE * near) {
        return true;
    }
    let height = mirror_height(b, zb);
    return abs(height - mirror_height(a, za)) < 0.5 * abs(height - mirror_height(b, za));
}

// Where the ray goes behind what is seen, as the share of its way, or -1.
fn mirror_march(ray: MirrorRay, level: f32) -> f32 {
    let pixels = length((ray.to.xy - ray.start.xy) * 0.5 * u_view.viewport.xy);
    if (pixels < 1.0) {
        return -1.0;
    }
    // The last place where the ray was before all that is seen, and how far off what is seen there
    // is.
    var clear = 0.0;
    var ahead = 1e9;
    var last = 0.0;
    var hidden = false;
    // How far off that is which the ray is behind, and its depth.
    var cover = 0.0;
    var cover_z = 0.0;
    // Where it last went out of sight, and how far off the scenery it was before stood there. If it
    // never comes out, or comes out further off than that scenery, it met it out of sight: the bank
    // behind a tree, where the sky would be a hole.
    var gone = -1.0;
    var beyond = 0.0;
    for (var i = 1; i <= MIRROR_STEPS; i = i + 1) {
        // Closer together near the water, where what stands in it is mirrored.
        let u = f32(i) / f32(MIRROR_STEPS);
        var s = u * (0.5 + 0.5 * u);
        var at = mix(ray.start, ray.to, s);
        if (at.z <= 0.0) {
            break;
        }
        var z = mirror_seen(at);
        if (at.z >= z) {
            let reach = mirror_reach(at.z);
            if (gone >= 0.0 && reach > beyond) {
                return gone;
            }
            // Before all again, but by now further off than what it was before a step ago: it went
            // over the top of that, or behind it just under the top. Look at the top itself.
            var under = false;
            if (!hidden && ahead < reach) {
                var low = clear;
                var high = s;
                for (var n = 0; n < MIRROR_HALVINGS && !under; n = n + 1) {
                    let mid = 0.5 * (low + high);
                    let there = mix(ray.start, ray.to, mid);
                    let zm = mirror_seen(there);
                    if (zm <= 0.0 || mirror_reach(zm) > reach) {
                        high = mid;
                    } else if (there.z >= zm) {
                        low = mid;
                    } else {
                        under = true;
                        s = mid;
                        at = there;
                        z = zm;
                    }
                }
            }
            if (!under) {
                ahead = mirror_reach(z);
                gone = -1.0;
                clear = s;
                last = s;
                hidden = false;
                continue;
            }
        }
        if (!hidden) {
            var behind = s;
            for (var n = 0; n < MIRROR_HALVINGS; n = n + 1) {
                let mid = 0.5 * (clear + behind);
                let there = mix(ray.start, ray.to, mid);
                if (there.z >= mirror_seen(there)) {
                    clear = mid;
                } else {
                    behind = mid;
                }
            }
            let a = mix(ray.start, ray.to, clear);
            let b = mix(ray.start, ray.to, behind);
            let zb = mirror_seen(b);
            cover = mirror_reach(zb);
            cover_z = zb;
            let za = mirror_seen(a);
            let thick = MIRROR_THICK_M + MIRROR_THICK_SHARE * cover;
            if (mirror_reach(a.z) - cover <= thick) {
                // It met this. Where both ends see the one surface, the line between finds it.
                if (mirror_reach(za) - cover > thick) {
                    return behind;
                }
                let before = a.z - za;
                let share = before / max(before + zb - b.z, 1e-30);
                return mix(clear, behind, clamp(share, 0.0, 1.0));
            }
            // It passes behind something nearer to the eye.
            // Scenery, and not the bed: that is seen through the water, and no ray off it goes there.
            let row = u_view.inv_view_proj * vec4<f32>(a.xy, za, 1.0);
            if (za > 0.0 && row.y > level * row.w) {
                gone = clear;
                beyond = mirror_reach(za);
            }
            hidden = true;
            last = behind;
        }
        let far = mirror_reach(z);
        let slack = MIRROR_THICK_M + MIRROR_THICK_SHARE * cover;
        if (far > cover + slack) {
            // Past the edge of what hid it, it is behind the next thing too, which it met out of
            // sight. The nearest of that to be seen stands in, or a gap would show the sky.
            var behind = s;
            var behind_z = z;
            for (var n = 0; n < MIRROR_HALVINGS; n = n + 1) {
                let mid = 0.5 * (last + behind);
                let there = mix(ray.start, ray.to, mid);
                let zm = mirror_seen(there);
                if (zm > there.z && mirror_reach(zm) > cover + slack) {
                    behind = mid;
                    behind_z = zm;
                } else {
                    last = mid;
                    if (zm > there.z) {
                        cover_z = zm;
                    }
                }
            }
            let a = mix(ray.start.xy, ray.to.xy, last);
            let b = mix(ray.start.xy, ray.to.xy, behind);
            if (!mirror_runs_on(a, cover_z, b, behind_z)) {
                return behind;
            }
        }
        cover = far;
        cover_z = z;
        last = s;
    }
    return select(-1.0, gone, mirror_reach(max(ray.to.z, 0.0)) > beyond);
}

fn mirror_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The light at the pixel `px` of the picture. A bulb a few pixels wide would leave single white
// pixels that jump as the ripples move, and lighting draws the glint of its lamp already: what is
// brighter than `enough` is held to what it has about it. A window has itself there.
fn mirror_light(px: vec2<f32>, enough: f32) -> vec3<f32> {
    let here = floor(px) + vec2<f32>(0.5);
    let light = water_scene(render_texel(here));
    let bright = mirror_luma(light);
    if (bright <= enough) {
        return light;
    }
    let off = ceil(MIRROR_LAMP * u_view.viewport.y);
    var about = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let way = vec2<f32>(f32(i & 1), f32(1 - (i & 1))) * select(off, -off, i > 1);
        about = max(about, mirror_luma(water_scene(render_texel(here + way))));
    }
    return light * min(max(enough, MIRROR_LAMP_OVER * about) / bright, 1.0);
}

// The fog between the water at `p` and what is `s` metres on along `d`, as an optical depth: the
// height fog's profile and the distance haze, as the sky's pass has them. The eye's own way to the
// water is that pass's.
fn mirror_fog(p: vec3<f32>, d: vec3<f32>, s: f32) -> f32 {
    if (params.flags.y < 0.5) {
        return 0.0;
    }
    let origin = bitcast<f32>(still.counts.y);
    let eye = distance(p, u_view.camera_pos.xyz);
    let way = clamp(params.extra.x - eye, 0.0, s);
    let floor = params.fog.y + params.fog2.x * (u_view.camera_pos.y + origin);
    let start = p.y + origin - floor;
    let rise = d.y * way;
    var depth = max(params.fog.x, 0.0) * way / (1.0 + abs(start + 0.5 * rise));
    if (abs(rise) >= 1e-3) {
        depth = max(params.fog.x, 0.0) * (log_profile(start + rise) - log_profile(start)) / d.y;
    }
    return depth + haze_depth(eye + s, 0.0, false) - haze_depth(eye, 0.0, false);
}

// What the water at `p` mirrors: the scene along `plain`, the look off the surface itself, where
// the picture has it, and the sky along `r` where it does not.
fn water_mirror(p: vec3<f32>, plain: vec3<f32>, r: vec3<f32>, roughness: f32, pos: vec4<f32>) -> vec3<f32> {
    let sky = water_sky(p, r, roughness);
    let smooth_share = clamp((MIRROR_ROUGH.y - roughness) / (MIRROR_ROUGH.y - MIRROR_ROUGH.x), 0.0, 1.0);
    if (smooth_share <= 0.0) {
        return sky;
    }
    // The slopes too fine for the pixel turn the ray up and down by twice their own lean: this is
    // the root mean square of that. A ray turned into the water comes back up off it.
    let spread = 1.41421356 * roughness * roughness;
    let flat_way = normalize(vec3<f32>(plain.x, 0.0, plain.z) + vec3<f32>(1e-6, 0.0, 0.0));
    // A rough pixel sees more than its middle does: look for the scene a little under it, so the
    // top of a bank does not end in a line.
    let lift = max(abs(plain.y) - max(1.2 * spread - 0.012, 0.0), min(abs(plain.y), 1e-3));
    let d = vec3<f32>(flat_way.x, 0.0, flat_way.z) * sqrt(max(1.0 - lift * lift, 0.0)) + vec3<f32>(0.0, lift, 0.0);
    let start = u_view.view_proj * vec4<f32>(p, 1.0);
    let along = u_view.view_proj * vec4<f32>(d, 0.0);
    let leaves = mirror_leaves(start, along);
    let to = start + 0.9999 * leaves * along;
    let ray = MirrorRay(start.xyz / max(start.w, 1e-6), to.xyz / max(to.w, 1e-6));
    let met = mirror_march(ray, p.y);
    if (met < 0.0) {
        return sky;
    }
    let at = mix(ray.start, ray.to, met);
    let h = u_view.inv_view_proj * vec4<f32>(at, 1.0);
    let s = distance(h.xyz / h.w, p);
    let reach = mirror_reach(at.z);
    let nearest = reach - 2.0 * (MIRROR_THICK_M + MIRROR_THICK_SHARE * reach);
    // How high on the picture the spread is there.
    let e = u_view.view_proj * vec4<f32>(p + s * d + vec3<f32>(0.0, s * spread, 0.0), 1.0);
    let tall = length((e.xy / max(e.w, 1e-6) - at.xy) * 0.5 * u_view.viewport.xy);
    var light = vec3<f32>(0.0);
    var seen = 0.0;
    var all = 0.0;
    var lost = 0.0;
    let enough = MIRROR_LAMP_OVER * mirror_luma(sky);
    if (tall < 1.0) {
        // The four pixels about the place.
        let px = mirror_pixel(at.xy) - vec2<f32>(0.5);
        let corner = floor(px);
        let w = px - corner;
        let inside = mirror_inside(at.xy);
        for (var i = 0; i < 4; i = i + 1) {
            let o = vec2<f32>(f32(i & 1), f32(i >> 1u));
            let place = corner + o + vec2<f32>(0.5);
            let texel = render_texel(place);
            let z = textureLoad(scene_depth, texel, 0).r;
            let share = abs(1.0 - o.x - w.x) * abs(1.0 - o.y - w.y);
            if (z > 0.0 && mirror_reach(z) < nearest) {
                lost = lost + share;
                continue;
            }
            all = all + share;
            if (z > 0.0) {
                seen = seen + share * inside;
                light = light + share * inside * mirror_light(place, enough);
            }
        }
    } else {
        // Each pixel takes its own places in the spread, so eight do not show as eight. Where
        // temporal anti-aliasing runs, which the jitter tells, they are others each frame, moved on
        // as lighting's are (`fwd_ign`), for it to blend. Without it they stay, or they would crawl.
        let jittered = any(u_view.jitter.xy != vec2<f32>(0.0));
        let cell = floor(pos.xy) + vec2<f32>(5.588238 * select(0.0, u_view.params.w, jittered));
        let noise = fract(52.9829189 * fract(dot(cell, vec2<f32>(0.06711056, 0.00583715))));
        for (var i = 0; i < MIRROR_TAPS; i = i + 1) {
            let u = (f32(i) + noise) / f32(MIRROR_TAPS);
            let lean = log(max(u, 0.01) / max(1.0 - u, 0.01)) / 1.702;
            let y = min(abs(abs(plain.y) + spread * lean), 1.0);
            let way = vec3<f32>(flat_way.x, 0.0, flat_way.z) * sqrt(1.0 - y * y) + vec3<f32>(0.0, y, 0.0);
            let q = u_view.view_proj * vec4<f32>(p + s * way, 1.0);
            let there = q.xy / max(q.w, 1e-6);
            let texel = render_texel(mirror_pixel(there));
            let z = textureLoad(scene_depth, texel, 0).r;
            if (z > 0.0 && mirror_reach(z) < nearest) {
                lost = lost + 1.0;
                continue;
            }
            all = all + 1.0;
            if (z > 0.0) {
                let inside = mirror_inside(there);
                seen = seen + inside;
                light = light + inside * mirror_light(mirror_pixel(there), enough);
            }
        }
    }
    if (lost > 0.0) {
        // What stands before it hides these: the place itself stands in for them.
        let share = lost * mirror_inside(at.xy);
        all = all + lost;
        seen = seen + share;
        light = light + share * mirror_light(mirror_pixel(at.xy), enough);
    }
    let share = smooth_share * exp(-mirror_fog(p, d, s)) / all;
    return sky * (1.0 - share * seen) + light * share;
}
"#;

/// The light scattered in the water, and what leaves a point of its surface.
const WATER_LIGHT_WGSL: &str = r#"
// The integral of exp(-sigma c t) over `path` metres.
fn water_span(sigma: vec3<f32>, c: f32, path: f32) -> vec3<f32> {
    let k = max(sigma * c, vec3<f32>(1e-7));
    return (vec3<f32>(1.0) - exp(-k * path)) / k;
}

// Light scattered once, evenly in every direction, toward the surface point `p` along `path`
// metres of water that go down by `down` a metre: the directional lights' and the sky's, each
// dimmed by the water over it.
fn water_scatter(p: vec3<f32>, down: f32, path: f32, pixel: vec2<f32>) -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let sigma = medium.absorption + medium.scattering;
    let depth = fwd_view_distance(p);
    let phi = fwd_ign(pixel, 3.0) * 2.0 * FWD_PI;
    var out = vec3<f32>(0.0);
    let lights = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < lights; i = i + 1u) {
        let l = -fwd_light.dirs[i].dir.xyz;
        if (l.y <= 0.0) {
            continue;
        }
        var lit = 1.0 - fwd_env_brdf(vec3<f32>(WATER_F0), medium.roughness, l.y).x;
        if (i == 0u) {
            lit = lit * water_sun(p, up, l, depth, phi);
        }
        // The light's own way down, bent at the surface.
        let mu = sqrt(1.0 - (1.0 - l.y * l.y) / (WATER_IOR * WATER_IOR));
        let below = fwd_light.dirs[i].color.rgb * (lit * l.y / mu);
        out = out + below / (4.0 * FWD_PI) * water_span(sigma, 1.0 + down / mu, path);
    }
    // The sky over the upper half, coming down at 0.83 on average.
    let sky = fwd_ambient_irradiance(p, up) / FWD_PI;
    out = out + 0.5 * sky * water_span(sigma, 1.0 + down / 0.83, path);
    return out * medium.scattering;
}

// The light that comes down through the surface at `p` and leaves it below spread evenly, as waves
// and foam spread it, in the colour deep water has.
fn water_underside(p: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    if (medium.underside <= 0.0) {
        return vec3<f32>(0.0);
    }
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let phi = fwd_ign(pixel, 3.0) * 2.0 * FWD_PI;
    var light = fwd_ambient_irradiance(p, up);
    let lights = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < lights; i = i + 1u) {
        let l = -fwd_light.dirs[i].dir.xyz;
        if (l.y <= 0.0) {
            continue;
        }
        var lit = l.y * (1.0 - fwd_env_brdf(vec3<f32>(WATER_F0), medium.roughness, l.y).x);
        if (i == 0u) {
            lit = lit * water_sun(p, up, l, fwd_view_distance(p), phi);
        }
        light = light + fwd_light.dirs[i].color.rgb * lit;
    }
    let share = medium.scattering / max(medium.absorption + medium.scattering, vec3<f32>(1e-7));
    let hue = share / max(max(share.r, max(share.g, share.b)), 1e-7);
    return light * hue * (medium.underside / FWD_PI);
}

// The light foam gives back: a rough white solid's, so never more than comes down on it.
fn water_foam_light(p: vec3<f32>, n: vec3<f32>, v: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let white = vec3<f32>(WATER_FOAM_ALBEDO);
    let direct = fwd_direct(p, n, v, pixel, white, WATER_FOAM_ROUGHNESS, 0.0).diffuse;
    return direct + white * fwd_ambient_irradiance(p, n) / FWD_PI;
}

struct WaterOut {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) motion: vec2<f32>,
};

// The water at the surface point `p`, seen at `pos`. `up` is the surface's normal, turned up;
// `lost` the mean square slope of the waves too fine for the pixel; `above` whether the eye is
// on the air's side. `cur` and `prev` are the point's clip positions in this and last frame.
fn water_shade(p: vec3<f32>, up: vec3<f32>, lost: f32, above: bool, pos: vec4<f32>, cur_clip: vec4<f32>, prev_clip: vec4<f32>) -> WaterOut {
    let v = water_to_eye(p);
    // Toward the eye, whichever side of the surface it is on, and never turned away from it.
    var n = select(-up, up, above);
    n = normalize(n + v * max(1e-3 - dot(n, v), 0.0));
    let nv = clamp(dot(n, v), 1e-4, 1.0);
    // The slopes too fine for the pixel widen the highlight: GGX's alpha squared is their mean
    // square slope.
    let smooth_alpha = medium.roughness * medium.roughness;
    let roughness = clamp(sqrt(sqrt(smooth_alpha * smooth_alpha + lost)), 0.02, 1.0);
    let f0 = vec3<f32>(WATER_F0);
    var color: vec3<f32>;
    var foam = 0.0;
    let plain = reflect(-v, n);
    var r = plain;
    if (above) {
        let fresnel = fwd_env_brdf(f0, roughness, nv).x;
        // The slopes that widened the highlight turn every ray up, never into the sea: ask the
        // sky at their root mean square height, or a rough sea would mirror the ground.
        let alpha = roughness * roughness;
        r = normalize(vec3<f32>(r.x, sqrt(r.y * r.y + 2.0 * alpha * alpha), r.z));
        let t = refract(-v, n, 1.0 / WATER_IOR);
        let seen = water_through(p, t, pos);
        // A film of water mirrors nothing yet, so a shore is no hard line.
        var shore = 1.0;
        if (medium.shore_m > 0.0) {
            shore = clamp(-t.y * seen.path / medium.shore_m, 0.0, 1.0);
        }
        color = water_mirror(p, plain, r, roughness, pos) * (fresnel * shore);
        color = color + fwd_direct(p, n, v, pos.xy, f0, roughness, 1.0).specular * shore;
        let sigma = medium.absorption + medium.scattering;
        let through = seen.color * exp(-sigma * seen.path);
        let scattered = water_scatter(p, clamp(-t.y, 0.0, 1.0), seen.path, pos.xy);
        color = color + (1.0 - fresnel * shore) * (through + scattered);
        // Foam hides what is under it and mirrors nothing.
        foam = medium.foam * shore;
        if (foam > 0.0) {
            color = mix(color, water_foam_light(p, n, v, pos.xy), foam);
        }
    } else {
        // From below: the air above through the surface, and the deep water it mirrors, which
        // is all there is past the critical angle.
        let t = refract(-v, n, WATER_IOR);
        var fresnel = 1.0;
        var through = vec3<f32>(0.0);
        if (dot(t, t) > 0.0) {
            fresnel = fwd_env_brdf(f0, roughness, clamp(-dot(t, n), 1e-4, 1.0)).x;
            let seen = water_through(p, t, pos);
            through = seen.color;
            if (!seen.found) {
                through = water_sky(p, vec3<f32>(t.x, abs(t.y), t.z), roughness);
            }
        }
        let deep = water_scatter(p, clamp(-r.y, 0.0, 1.0), NO_BED_M, pos.xy);
        color = through * (1.0 - fresnel) + deep * fresnel + water_underside(p, pos.xy);
    }
    // Half floats end at 65504: dim the sun's glint whole, so it keeps its colour.
    color = color * min(1.0, WATER_MAX_NITS / max(max(color.x, max(color.y, color.z)), 1.0));
    var out: WaterOut;
    out.color = vec4<f32>(color, 1.0);
    out.normal = vec4<f32>(water_oct_encode(n), roughness, 0.0);
    if (foam > 0.0) {
        out.normal.z = mix(roughness, WATER_FOAM_ROUGHNESS, foam);
    }
    // The camera's motion only.
    let cur = cur_clip.xy / cur_clip.w;
    let prev = prev_clip.xy / prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    return out;
}
"#;

/// The ripples, and the still water as `water_shade` takes it.
const STILL_WGSL: &str = r#"
struct StillBody {
    // The body's own origin at its surface, from the scene origin; the sky's share of what it
    // mirrors.
    place: vec4<f32>,
    // The body's origin from the anchor the ripples' phases are at; how steep each ripple is; how
    // much of the white water a fall makes in it shows.
    ripple: vec4<f32>,
    // Absorption per metre, the surface's roughness.
    absorption: vec4<f32>,
    // Scattering per metre, `WaterLook::underside`.
    scattering: vec4<f32>,
    // Each ripple's wavenumber along world x and z, its phase at the anchor, its wavenumber.
    waves: array<vec4<f32>, 16>,
};
struct StillView {
    // The sky the water mirrors (`SKY_FROM_*`), the bits of the scene origin's height, the falls.
    counts: vec4<u32>,
    // The anchor on the foam's pattern, and seconds on its clock.
    foam: vec4<f32>,
    // Each fall's place from the anchor, radius and strength; then the body it is in.
    falls: array<vec4<f32>, 32>,
    bodies: array<StillBody, 64>,
};
@group(1) @binding(0) var<uniform> still: StillView;

struct StillRipples {
    // How far the normal leans along world x and z.
    slope: vec2<f32>,
    // The mean square slope of the ripples too short for the samples.
    lost: f32,
};

// The ripples of `body` at `q` metres from the anchor, where neighbouring samples are `sa` and
// `sb` away: one fades out as they come from 4 a wavelength to 2, as the sea's waves do. The
// samples are taken to be a tenth of their longer side apart at least, whichever way a ripple
// runs. Otherwise the few that run square to the look would stay in the far lake, as spokes.
fn still_ripples(body: u32, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> StillRipples {
    var out: StillRipples;
    let steep = still.bodies[body].ripple.z;
    let least = 0.1 * max(length(sa), length(sb));
    for (var i = 0u; i < 16u; i = i + 1u) {
        let w = still.bodies[body].waves[i];
        let step = max(max(abs(dot(w.xy, sa)), abs(dot(w.xy, sb))), w.w * least);
        let keep = clamp(3.14159265 / max(step, 1e-6) - 1.0, 0.0, 1.0);
        let s = water_sin_cos(w.z + w.x * q.x + w.y * q.y).x;
        out.slope = out.slope + (steep * keep * s / w.w) * w.xy;
        out.lost = out.lost + 0.5 * steep * steep * (1.0 - keep * keep);
    }
    return out;
}
"#;

const STILL_DRAW_WGSL: &str = r#"
// The foam a fall leaves on still water.
fn still_foam(body: u32, q: vec2<f32>, wide: f32) -> f32 {
    let foot = water_foot(body, q);
    let amount = foot.x * still.bodies[body].ripple.w;
    if (amount <= 0.0) {
        return 0.0;
    }
    return water_foam_running(q, vec3<f32>(amount, foot.yz), still.foam.xyz, wide);
}

struct StillVertex {
    @builtin(position) clip: vec4<f32>,
    // On the ground: from the scene origin, then from the ripples' anchor.
    @location(0) ground: vec4<f32>,
    @location(1) cur_clip: vec4<f32>,
    @location(2) prev_clip: vec4<f32>,
    @location(3) @interpolate(flat) body: u32,
};

@vertex
fn vs_still(@location(0) at: vec2<f32>, @builtin(instance_index) body: u32) -> StillVertex {
    let place = still.bodies[body].place;
    let world = vec4<f32>(place.x + at.x, place.y, place.z + at.y, 1.0);
    var out: StillVertex;
    out.clip = u_view.view_proj * world;
    out.ground = vec4<f32>(world.xz, at + still.bodies[body].ripple.xy);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * world;
    out.body = body;
    return out;
}

@fragment
fn fs_still(in: StillVertex) -> WaterOut {
    let q = in.ground.zw;
    let r = still_ripples(in.body, q, dpdx(q), dpdy(q));
    let place = still.bodies[in.body].place;
    let absorption = still.bodies[in.body].absorption;
    medium.absorption = absorption.rgb;
    medium.roughness = absorption.w;
    medium.scattering = still.bodies[in.body].scattering.rgb;
    medium.underside = still.bodies[in.body].scattering.w;
    medium.shore_m = 0.02;
    medium.sky_share = place.w;
    medium.sky_from = still.counts.x;
    if (still.counts.z > 0u) {
        medium.foam = still_foam(in.body, q, max(length(dpdx(q)), length(dpdy(q))));
    }
    let p = vec3<f32>(in.ground.x, place.y, in.ground.y);
    let up = normalize(vec3<f32>(r.slope.x, 1.0, r.slope.y));
    // The eye's side, not the triangle's: one with no area may face either way.
    let above = water_to_eye(p).y >= 0.0;
    return water_shade(p, up, r.lost, above, in.clip, in.cur_clip, in.prev_clip);
}
"#;

/// Where the light a water surface mirrors comes from, as `medium.sky_from` has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MirroredSky {
    /// Lighting's probes or hemispheres.
    Ambient,
    /// The analytic sky, which is drawn.
    Analytic,
    Cube(SkyCubemap),
}

impl MirroredSky {
    pub fn code(self) -> u32 {
        match self {
            MirroredSky::Ambient => 0,
            MirroredSky::Analytic => 1,
            MirroredSky::Cube(cube) => 2 + cube.mips.saturating_sub(1),
        }
    }
}

/// The shader of a water surface: `surface` declares its uniform at group 1 binding 0 and its
/// vertex and pixel stages, which end in `water_shade`.
///
/// The tiers differ in the text and not by a branch, so a phone compiles nothing it does not run.
/// `mirrors_scene` is whether the surface may mirror the scene, at `high`: the sea does not.
pub(crate) fn surface_wgsl(surface: &str, quality: WaterQuality, mirrors_scene: bool) -> String {
    let through = match quality {
        WaterQuality::Low => WATER_THROUGH_LOW_WGSL,
        WaterQuality::Medium | WaterQuality::High => WATER_THROUGH_WGSL,
    };
    let mirror = if mirrors_scene && quality == WaterQuality::High {
        format!("{ENV_FOG_WGSL}{WATER_MIRROR_WGSL}")
    } else {
        WATER_MIRROR_SKY_WGSL.to_string()
    };
    format!(
        "{VIEW_WGSL}{ENV_PARAMS_WGSL}{WATER_HEAD_WGSL}{ANALYTIC_SKY_WGSL}\
         {FORWARD_LIGHT_WGSL}{WATER_SHADE_WGSL}{WATER_BED_WGSL}{through}{mirror}\
         {WATER_FOAM_WGSL}{WATER_LIGHT_WGSL}{surface}"
    )
}

/// What the sea and the still water share: the copy of the scene they refract and the layouts
/// their pipelines are made with.
pub(crate) struct WaterShared {
    copy: PipelineHandle,
    copy_layout: BindGroupLayout,
    draw_layout: BindGroupLayout,
    forward_layout: BindGroupLayout,
    /// A black cube, bound while no cubemap is mirrored.
    no_cube: Texture,
    /// Bound for a surface with no grid of short waves.
    no_short: Texture,
    /// Bound for a surface without the sea's finest waves.
    no_detail: Texture,
    detail_sampler: Sampler,
}

/// One texel for a surface with no grid of short waves.
pub(crate) fn no_short(device: &Device) -> Result<Texture, RhiError> {
    device.create_texture(&TextureDesc::d2(
        "env.ocean_no_short",
        1,
        1,
        Format::R32Float,
        TextureUsage::SAMPLED,
    ))
}

/// Triangles of a surface: `count` indices, into `points` where the shader reads any.
pub(crate) struct SurfaceMesh {
    pub points: Option<Buffer>,
    pub indices: Buffer,
    pub count: u32,
}

/// One pass's draw in one view.
pub(crate) struct SurfaceDraw {
    pub pass: &'static str,
    pub sky: MirroredSky,
    /// The analytic sky's `params`, and its sun for when lighting has none.
    pub env: (Buffer, Buffer),
    /// The sea's grids of short waves (ENV-33).
    pub short: Option<Texture>,
    /// The sea's finest waves (ENV-32).
    pub detail: Option<Texture>,
    /// The view's map of the sea's foam (ENV-32).
    pub foam: Option<Texture>,
    /// Whether the pass reads [`SEA_MASK`] (ENV-42).
    pub masked: bool,
    pub parts: Vec<SurfacePart>,
}

/// What a pass draws with one pipeline and one uniform.
pub(crate) struct SurfacePart {
    pub pipeline: PipelineHandle,
    /// The surface's uniform and what to write to it.
    pub uniform: (Buffer, Vec<u8>),
    /// What is drawn, each with its place in the list as its instance index.
    pub meshes: Vec<SurfaceMesh>,
}

/// Whether `view` can draw water: it is not a shadow's, and it has the targets water writes.
pub(crate) fn has_targets(view: &View, graph: &RenderGraph, ctx: &BuildContext<'_>) -> bool {
    view.kind != ViewKind::Shadow
        && ctx.debug_view != DebugView::Overdraw
        && [SCENE_HDR, GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]
            .iter()
            .all(|name| graph.texture(name).is_some())
}

impl WaterShared {
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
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
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{WATER_COPY_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new(OCEAN_COPY_PASS, ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_water_copy"));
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
            "env.water_surface",
            vec![
                (ShaderStages::VERTEX | f, BindingType::UniformBuffer),
                (f, BindingType::UniformBuffer),
                (f, BindingType::UniformBuffer),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D_UNFILTERED),
                (f, cube),
                (ShaderStages::VERTEX | f, BindingType::TEXTURE_2D_UNFILTERED),
                (ShaderStages::VERTEX | f, DETAIL_TEXTURE),
                (
                    ShaderStages::VERTEX | f,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
                (f, BindingType::TEXTURE_2D_UNFILTERED),
                (f, BindingType::TEXTURE_2D_UNFILTERED),
            ],
        )?;
        let forward_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "env.water_forward",
            forward_light_layout_entries(f),
        ))?;
        let mut desc = TextureDesc::d2(
            "env.water_no_cube",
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
            draw_layout,
            forward_layout,
            no_cube: device.create_texture(&desc)?,
            no_short: no_short(device)?,
            no_detail: no_detail(device)?,
            detail_sampler: detail_sampler(device)?,
        })
    }

    /// Repeats and filters, for the sea's layers.
    pub fn detail_sampler(&self) -> Sampler {
        self.detail_sampler
    }

    /// The pipeline of a surface: `source` is [`surface_wgsl`]'s, and `stages` its entry points.
    pub fn pipeline(
        &self,
        ctx: &PrepareContext<'_>,
        label: &str,
        source: &str,
        [vertex, fragment]: [&str; 2],
        vertex_buffers: Vec<VertexBufferLayout>,
    ) -> Result<PipelineHandle, RenderError> {
        let mut desc = GraphicsPipelineDesc::new(label, ctx.shaders.stage(source, vertex));
        desc.fragment = Some(ctx.shaders.stage(source, fragment));
        desc.vertex_buffers = vertex_buffers;
        desc.color_targets = [Format::Rgba16Float, Format::Rgba16Float, Format::Rg16Float]
            .map(ColorTarget::new)
            .to_vec();
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        desc.layouts = vec![ctx.view_layout, self.draw_layout, self.forward_layout];
        create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
    }

    /// `env.ocean_copy`, once a view: the lit scene and its depth, for every surface to refract.
    /// `part` is the only part of the picture a surface reads, `[x, y, width, height]` in pixels;
    /// `None` is all of it. Outside it the copy is as if nothing had been drawn.
    pub fn add_copy(
        &self,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        part: Option<[u32; 4]>,
    ) {
        let hdr = graph.texture(SCENE_HDR).and_then(|t| graph.texture_desc(t));
        let (Some(hdr), None) = (hdr, graph.texture(WATER_SCENE)) else {
            return;
        };
        let like = |format: Format| GraphTextureDesc {
            format,
            mips: 1,
            layers: 1,
            ..hdr
        };
        graph.create_texture(WATER_SCENE, like(Format::Rgba16Float));
        graph.create_texture(WATER_DEPTH, like(Format::R32Float));
        let view_layout = ctx.view_layout;
        let (pipeline, layout) = (self.copy, self.copy_layout);
        graph.add_pass(
            OCEAN_COPY_PASS,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let reads = [SCENE_HDR, GBUFFER_DEPTH].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                for (slot, name) in [WATER_SCENE, WATER_DEPTH].into_iter().enumerate() {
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
                        if let Some([x, y, width, height]) = part {
                            ctx.encoder.set_scissor(x, y, width, height);
                        }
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
    }

    /// One surface over the lit scene, its depth, normals and motion.
    pub fn add_draw(&self, graph: &mut RenderGraph, ctx: &BuildContext<'_>, draw: SurfaceDraw) {
        self.add_copy(graph, ctx, None);
        let view_layout = ctx.view_layout;
        let (layout, forward_layout) = (self.draw_layout, self.forward_layout);
        let cube = match draw.sky {
            MirroredSky::Cube(cube) => cube.texture,
            _ => self.no_cube,
        };
        let short = draw.short.unwrap_or(self.no_short);
        let detail = draw.detail.unwrap_or(self.no_detail);
        let detail_sampler = self.detail_sampler;
        let foam = draw.foam.unwrap_or(self.no_short);
        let no_mask = self.no_short;
        let bindings = ctx.scene.forward_bindings();
        graph.add_pass(
            draw.pass,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let reads = [WATER_SCENE, WATER_DEPTH].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                let lit_sun = pass
                    .buffer(SUN)
                    .map(|b| pass.read_buffer(b, BufferRead::Uniform));
                let mask = (pass.texture(SEA_MASK))
                    .filter(|_| draw.masked)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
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
                    let (params, own_sun) = draw.env;
                    let mask = mask.and_then(|t| ctx.texture(t)).unwrap_or(no_mask);
                    let sun = lit_sun.and_then(|b| ctx.buffer(b)).unwrap_or(own_sun);
                    for part in &draw.parts {
                        let (uniform, bytes) = &part.uniform;
                        ctx.encoder.update_buffer(*uniform, 0, bytes);
                    }
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    for part in &draw.parts {
                        ctx.encoder.set_pipeline(part.pipeline);
                        ctx.bind_sequential(
                            0,
                            "env.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.bind_sequential(
                            1,
                            draw.pass,
                            layout,
                            [
                                BindingResource::buffer(part.uniform.0),
                                BindingResource::buffer(params),
                                BindingResource::buffer(sun),
                                BindingResource::Texture(scene),
                                BindingResource::Texture(depth),
                                BindingResource::Texture(cube),
                                BindingResource::Texture(short),
                                BindingResource::Texture(detail),
                                BindingResource::Sampler(detail_sampler),
                                BindingResource::Texture(foam),
                                BindingResource::Texture(mask),
                            ],
                        );
                        let entries = forward.bind_entries(ctx, &bindings);
                        ctx.bind(2, "env.water_forward", forward_layout, entries);
                        for (instance, mesh) in part.meshes.iter().enumerate() {
                            if let Some(points) = mesh.points {
                                ctx.encoder.set_vertex_buffer(0, points, 0);
                            }
                            ctx.encoder
                                .set_index_buffer(mesh.indices, 0, IndexFormat::U32);
                            ctx.encoder
                                .draw_indexed(mesh.count, 1, 0, 0, instance as u32);
                        }
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    /// Handles are not freed on drop.
    pub fn destroy(self, device: &Device) {
        device.destroy_texture(self.no_cube);
        device.destroy_texture(self.no_short);
        device.destroy_texture(self.no_detail);
    }
}

/// A buffer of a mesh.
pub(crate) fn filled_buffer(
    device: &Device,
    label: &str,
    bytes: Vec<u8>,
    usage: BufferUsage,
) -> Result<Buffer, RenderError> {
    let desc = BufferDesc::new(label, bytes.len() as u64, usage | BufferUsage::COPY_DST);
    let buffer = device.create_buffer(&desc)?;
    device.write_buffer(buffer, 0, &bytes)?;
    Ok(buffer)
}

/// A body's triangles, or why there are none.
struct Mesh {
    /// What it was made from.
    outline: Arc<[[f64; 2]]>,
    made: Result<MeshBuffers, &'static str>,
}

struct MeshBuffers {
    shape: Shape,
    points: Buffer,
    indices: Buffer,
}

impl Mesh {
    fn new(device: &Device, outline: Arc<[[f64; 2]]>) -> Result<Self, RenderError> {
        let buffer = |label, bytes, usage| filled_buffer(device, label, bytes, usage);
        let made = match Shape::new(&outline) {
            Err(why) => Err(why),
            Ok(shape) => {
                let points = shape.points.iter().flatten();
                let points = points.flat_map(|v| v.to_le_bytes()).collect();
                let indices = shape.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                Ok(MeshBuffers {
                    points: buffer("env.water_points", points, BufferUsage::VERTEX)?,
                    indices: buffer("env.water_indices", indices, BufferUsage::INDEX)?,
                    shape,
                })
            }
        };
        Ok(Self { outline, made })
    }

    fn destroy(self, device: &Device) {
        if let Ok(made) = self.made {
            device.destroy_buffer(made.points);
            device.destroy_buffer(made.indices);
        }
    }
}

/// A body to draw this frame.
struct Drawn {
    id: WaterBodyId,
    level_m: f64,
    look: WaterLook,
}

/// Why a body that could be drawn is not: more of them are in view than a view draws.
const CROWDED: &str = "more than 64 bodies are in view and nearer";

/// The feature's lakes and pools: a mesh a body, and a uniform a view.
#[derive(Default)]
struct Still {
    pipeline: Option<(WaterQuality, PipelineHandle)>,
    meshes: HashMap<WaterBodyId, Mesh>,
    /// Whether two bodies overlap in plan, once asked. A body's go with its mesh.
    overlaps: Overlaps,
    /// The bodies last set apart, by priority and level, and the heights they are drawn at.
    /// Emptied when a mesh changes.
    settled: (Vec<Stood>, Vec<f64>),
    /// The bodies whose mesh went since the rivers last looked.
    changed: Vec<WaterBodyId>,
    views: HashMap<ViewId, Buffer>,
    frame: Vec<Drawn>,
    time_s: f64,
}

impl Still {
    /// The lakes and pools that a query prefers to a sea of this priority and that stand lower than
    /// `highest_m` (ENV-42).
    fn basins(&self, priority: i16, highest_m: f64) -> impl Iterator<Item = Basin> + '_ {
        let preferred = move |id: &WaterBodyId| {
            let stood = self.settled.0.iter().find(|s| s.0 == *id);
            stood.is_some_and(|s| s.1 > priority)
        };
        (self.frame.iter())
            .filter(move |d| d.level_m < highest_m && preferred(&d.id))
            .filter_map(|d| self.meshes.get(&d.id)?.made.as_ref().ok())
            .map(|mesh| Basin {
                low: mesh.shape.low,
                high: mesh.shape.high,
                origin: mesh.shape.origin,
                points: mesh.points,
                river_rise_m: None,
                indices: mesh.indices,
                count: mesh.shape.indices.len() as u32,
            })
    }

    /// Takes the frame's bodies: makes the meshes of new outlines, frees those of bodies that
    /// are not in the world any more, and says which cannot be drawn. `in_world` has the ids of
    /// all bodies that are, also of those that are hidden or drained: they may come back. A river
    /// in a lake's place is not that lake.
    fn set(
        &mut self,
        device: &Device,
        mut surfaces: Vec<(StillSurface, WaterLook)>,
        in_world: &HashMap<WaterBodyId, WaterBodyKind>,
        time_s: f64,
    ) -> Result<Vec<(WaterBodyId, &'static str)>, RenderError> {
        surfaces.retain(|(_, look)| look.visible);
        let changed = surfaces.iter().filter_map(|(s, _)| {
            let mesh = self.meshes.get(&s.id)?;
            let same = Arc::ptr_eq(&s.outline, &mesh.outline) || s.outline == mesh.outline;
            (!same).then_some(s.id)
        });
        let still = |id: &WaterBodyId| in_world.get(id).is_some_and(|k| *k != WaterBodyKind::River);
        let left = self.meshes.keys().filter(|id| !still(id));
        let gone: Vec<WaterBodyId> = changed.chain(left.copied()).collect();
        for id in gone {
            self.overlaps.retain(|(a, b), _| *a != id && *b != id);
            self.settled.0.clear();
            self.changed.push(id);
            if let Some(mesh) = self.meshes.remove(&id) {
                mesh.destroy(device);
            }
        }
        let mut undrawn = Vec::new();
        for (surface, _) in &surfaces {
            let mesh = match self.meshes.entry(surface.id) {
                Entry::Occupied(mesh) => mesh.into_mut(),
                Entry::Vacant(none) => none.insert(Mesh::new(device, surface.outline.clone())?),
            };
            if let Err(why) = mesh.made {
                undrawn.push((surface.id, why));
            }
        }
        let shape = |id: &WaterBodyId| self.meshes[id].made.as_ref().ok().map(|m| &m.shape);
        surfaces.retain(|(s, _)| shape(&s.id).is_some());
        surfaces.sort_by(|a, b| by_precedence(&a.0, &b.0));
        let (surfaces, looks): (Vec<_>, Vec<_>) = surfaces.into_iter().unzip();
        // While no level moves there is nothing to do.
        let asked = surfaces.iter().map(stood);
        if !asked.clone().eq(self.settled.0.iter().copied()) {
            let shapes: Vec<_> = surfaces.iter().filter_map(|s| shape(&s.id)).collect();
            let asked: Vec<Stood> = asked.collect();
            let levels = drawn_levels(&asked, &shapes, &mut self.overlaps);
            self.settled = (asked, levels);
        }
        self.frame = (surfaces.iter().zip(looks).zip(&self.settled.1))
            .map(|((s, look), level_m)| Drawn {
                id: s.id,
                level_m: *level_m,
                look,
            })
            .collect();
        self.time_s = time_s;
        if self.frame.is_empty() {
            for (_, buffer) in self.views.drain() {
                device.destroy_buffer(buffer);
            }
        }
        Ok(undrawn)
    }

    fn make(
        &mut self,
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<(), RenderError> {
        const _: () = assert!(
            RIPPLES == 16 && MAX_BODIES == 64 && MAX_FALLS == 16,
            "StillView"
        );
        if self.pipeline.is_none_or(|(made, _)| made != quality) {
            let surface = format!(
                "{WATER_SIN_COS_WGSL}{STILL_WGSL}{WATER_FALLS_WGSL}\
                     {WATER_FOAM_RUNNING_WGSL}{STILL_DRAW_WGSL}"
            );
            let source = surface_wgsl(&surface, quality, true);
            let points = VertexBufferLayout {
                stride: 8,
                step: VertexStepMode::Vertex,
                attributes: vec![VertexAttribute {
                    location: 0,
                    offset: 0,
                    format: VertexFormat::Float32x2,
                }],
            };
            let stages = ["vs_still", "fs_still"];
            let pipeline = water.pipeline(ctx, WATER_PASS, &source, stages, vec![points])?;
            self.pipeline = Some((quality, pipeline));
        }
        Ok(())
    }

    /// `env.water` for a view that has bodies in it, the nearest first and the rivers after the
    /// lakes. Returns those left out.
    #[allow(clippy::too_many_arguments)]
    fn build(
        &mut self,
        rivers: &mut Rivers,
        water: &WaterShared,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        sky: MirroredSky,
        env: (Buffer, Buffer),
        quality: WaterQuality,
    ) -> Vec<WaterBodyId> {
        let mut seen: Vec<(f64, &Drawn, &MeshBuffers)> = self
            .frame
            .iter()
            .filter_map(|drawn| {
                let mesh = self.meshes.get(&drawn.id)?.made.as_ref().ok()?;
                let Shape { low, high, .. } = mesh.shape;
                Some((seen_from(view, low, high, drawn.level_m)?, drawn, mesh))
            })
            .collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
        // The nearest of the lakes and the rivers together.
        let mut nearest = rivers.seen(view);
        let mut flowing: Vec<WaterBodyId> = nearest.iter().map(|(_, id)| *id).collect();
        nearest.extend(seen.iter().map(|(far, drawn, _)| (*far, drawn.id)));
        nearest.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let left_out = nearest.split_off(nearest.len().min(MAX_BODIES));
        let left_out: Vec<_> = left_out.into_iter().map(|(_, id)| id).collect();
        seen.retain(|(_, drawn, _)| !left_out.contains(&drawn.id));
        flowing.retain(|id| !left_out.contains(id));

        let (anchor, origin) = (anchor(view.position), ctx.scene.origin());
        // Of a fall's water, in either uniform, only what this view draws counts.
        let still_at = |id| seen.iter().position(|(_, drawn, _)| drawn.id == id);
        let feet = rivers.feet(view.position, |into| {
            into.is_some_and(|id| flowing.contains(&id) || still_at(id).is_some())
        });
        let river = rivers.part(
            ctx.device,
            view,
            &flowing,
            sky.code(),
            &feet,
            anchor,
            origin,
        );
        let (river, river_covers) = river.unzip();
        let mut parts: Vec<SurfacePart> = river.into_iter().collect();
        let pipeline = self.pipeline.filter(|_| !seen.is_empty());
        if pipeline.is_none() && parts.is_empty() {
            return left_out;
        }
        let mut lanes = view_head(sky.code(), origin, anchor, self.time_s, &feet, still_at);
        for (_, drawn, mesh) in &seen {
            let (level, look) = (drawn.level_m, &drawn.look);
            let body = body_uniform(&mesh.shape, level, look, self.time_s, anchor, origin);
            lanes.extend(body);
        }
        let bytes = lanes
            .iter()
            .flatten()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .collect();
        let meshes = seen
            .iter()
            .map(|(_, _, m)| SurfaceMesh {
                points: Some(m.points),
                indices: m.indices,
                count: m.shape.indices.len() as u32,
            })
            .collect();
        if let Some((_, pipeline)) = pipeline {
            let label = "env.water_view";
            let views = &mut self.views;
            if let Some(uniform) =
                view_buffer(views, ctx.device, view.id, label, STILL_UNIFORM_BYTES)
            {
                let still = SurfacePart {
                    pipeline,
                    uniform: (uniform, bytes),
                    meshes,
                };
                parts.insert(0, still);
            }
        }
        let draw = SurfaceDraw {
            pass: WATER_PASS,
            sky,
            env,
            short: None,
            detail: None,
            foam: None,
            masked: false,
            parts,
        };
        if quality == WaterQuality::Low {
            // At `low` a pixel of water reads the copy at its own place only. The sea's pass has
            // copied everything already when there is one.
            let seen = seen.iter();
            let parts = seen.filter_map(|(_, d, m)| screen_part(view, &m.shape, d.level_m));
            let part = parts.chain(river_covers.flatten()).reduce(join);
            water.add_copy(graph, ctx, part);
        }
        water.add_draw(graph, ctx, draw);
        left_out
    }

    fn destroy(&mut self, device: &Device) {
        for (_, mesh) in self.meshes.drain() {
            mesh.destroy(device);
        }
    }
}

/// The view's uniform for its lakes and pools, or for its rivers.
pub(crate) fn view_buffer(
    views: &mut HashMap<ViewId, Buffer>,
    device: &Device,
    view: ViewId,
    label: &str,
    bytes: u64,
) -> Option<Buffer> {
    if let Some(buffer) = views.get(&view) {
        return Some(*buffer);
    }
    let buffer = device
        .create_buffer(&BufferDesc::new(
            format!("{label}{}", view.0),
            bytes,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))
        .ok()?;
    views.insert(view, buffer);
    Some(buffer)
}

/// The feature's water: what every surface shares, and each surface.
#[derive(Default)]
pub(crate) struct Water {
    shared: Option<WaterShared>,
    ocean: Ocean,
    still: Still,
    rivers: Rivers,
    quality: WaterQuality,
    mask: SeaMask,
    /// The frame's basins that the sea stays out of.
    basins: Vec<Basin>,
}

/// The water to draw this frame.
pub(crate) struct WaterFrame {
    pub ocean: Option<OceanSurface>,
    pub ocean_look: OceanLook,
    pub still: Vec<(StillSurface, WaterLook)>,
    pub rivers: Vec<(RiverSurface, WaterLook)>,
    /// Every body in the world, drawn or not, and its kind.
    pub in_world: HashMap<WaterBodyId, WaterBodyKind>,
    pub time_s: f64,
    pub quality: WaterQuality,
    /// Layers of the sea's finest waves.
    pub ocean_layers: u32,
    /// Draw those layers in place of the sea.
    pub show_layers: bool,
}

impl Water {
    /// The passes read the lit scene and write the surface over it before anything else at
    /// `Lighting` that only reads the G-buffer.
    pub fn uses() -> [ResourceUse; 3] {
        [GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]
            .map(|name| ResourceUse::new(InsertionPoint::Lighting, name, UseKind::Modify))
    }

    /// Takes the frame's water and says which bodies cannot be drawn, and why. Pipelines are
    /// made the first time there is something to draw with them.
    pub fn prepare(
        &mut self,
        ctx: &PrepareContext<'_>,
        frame: WaterFrame,
    ) -> Result<Vec<(WaterBodyId, &'static str)>, RenderError> {
        let sea = frame.ocean.as_ref().map(|sea| {
            let look = frame.ocean_look;
            let look = WaterLook {
                absorption_per_m: look.absorption_per_m,
                scattering_per_m: look.scattering_per_m,
                roughness: look.roughness,
                underside: look.underside,
                foam: 0.0,
                ..WaterLook::river()
            };
            let [_, highest_m] = extent(sea);
            Sea {
                priority: sea.priority,
                level_m: sea.now.sea_level_m,
                highest_m,
                look,
            }
        });
        let seas_reach = frame.ocean.as_ref().map(|s| (extent(s), s.priority));
        self.ocean.set(ctx.device, frame.ocean, frame.ocean_look);
        let undrawn = self
            .still
            .set(ctx.device, frame.still, &frame.in_world, frame.time_s)?;
        self.set_rivers(ctx.device, frame.rivers, &frame.in_world, sea, frame.time_s)?;
        self.quality = frame.quality;
        self.basins.clear();
        if let Some(([_, highest_m], priority)) = seas_reach.filter(|_| self.ocean.has_sea()) {
            self.basins
                .extend(self.still.basins(priority, highest_m + DETAIL_REACH_M));
            self.basins
                .extend(self.rivers.basins(priority, highest_m + DETAIL_REACH_M));
        }
        let masked = !self.basins.is_empty();
        self.mask.make(ctx, masked)?;
        let (sea, still) = (self.ocean.has_sea(), !self.still.frame.is_empty());
        let rivers = !self.rivers.is_empty();
        if sea || still || rivers {
            let shared = match &mut self.shared {
                Some(shared) => shared,
                none => none.insert(WaterShared::new(ctx)?),
            };
            if sea {
                self.ocean
                    .make(ctx, shared, frame.quality, frame.ocean_layers, masked)?;
                self.ocean.show_layers(frame.show_layers);
            }
            if still {
                self.still.make(ctx, shared, frame.quality)?;
            }
            if rivers {
                self.rivers.make(ctx, shared, frame.quality)?;
            }
        }
        Ok(undrawn)
    }

    /// Takes the frame's rivers, once the lakes are set, and sets apart the lakes that come within
    /// 2 cm of one.
    fn set_rivers(
        &mut self,
        device: &Device,
        flowing: Vec<(RiverSurface, WaterLook)>,
        in_world: &HashMap<WaterBodyId, WaterBodyKind>,
        sea: Option<Sea>,
        time_s: f64,
    ) -> Result<(), RenderError> {
        let still = &mut self.still;
        let rivers = &mut self.rivers;
        rivers.forget_meetings(&std::mem::take(&mut still.changed));
        // `settled` has the bodies of `frame`, in its order.
        let (frame, meshes) = (&still.frame, &still.meshes);
        let shape = |i: usize| -> &Shape {
            let made = meshes.get(&frame[i].id).and_then(|m| m.made.as_ref().ok());
            &made.expect("a body of the frame has a mesh").shape
        };
        let lakes = Lakes {
            stood: &still.settled.0,
            levels: &still.settled.1,
            look: &|i| frame[i].look,
            shape: &shape,
        };
        let known = &mut still.overlaps;
        let levels = rivers.set(device, flowing, in_world, lakes, known, sea, time_s)?;
        if let Some(levels) = levels {
            for (drawn, level_m) in still.frame.iter_mut().zip(levels) {
                drawn.level_m = *level_m;
            }
        }
        Ok(())
    }

    /// The water's passes for one view. `env` is the analytic sky's uniforms. Returns the bodies
    /// in view that were left out, and why.
    pub fn build(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        sky: MirroredSky,
        env: (Buffer, Buffer),
    ) -> Vec<(WaterBodyId, &'static str)> {
        let Some(shared) = &self.shared else {
            return Vec::new();
        };
        if !has_targets(view, graph, ctx) {
            return Vec::new();
        }
        let rivers = &mut self.rivers;
        let feet = rivers.feet(view.position, |into| into.is_none());
        let at = anchor(view.position);
        let eye = (view.id, view.position);
        let perspective = matches!(view.projection, Projection::Perspective { .. });
        let mask = (!self.basins.is_empty() && perspective)
            .then(|| self.mask.build(&self.basins, eye, at, graph, ctx))
            .flatten();
        self.ocean
            .build(shared, view, graph, ctx, sky, env, &feet, mask);
        let quality = self.quality;
        let still = &mut self.still;
        let left_out = still.build(rivers, shared, view, graph, ctx, sky, env, quality);
        left_out.into_iter().map(|id| (id, CROWDED)).collect()
    }

    pub fn views(&self) -> impl Iterator<Item = &ViewId> {
        let still = self.still.views.keys().chain(self.rivers.views());
        self.ocean.views().chain(still).chain(self.mask.views())
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        self.ocean.forget_view(device, view);
        self.mask.forget_view(device, view);
        self.rivers.forget_view(device, view);
        if let Some(buffer) = self.still.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees what the views share: handles are not freed on drop.
    pub fn destroy(&mut self, device: &Device) {
        self.ocean.destroy(device);
        self.still.destroy(device);
        self.rivers.destroy(device);
        if let Some(shared) = self.shared.take() {
            shared.destroy(device);
        }
    }
}

/// One point [`probe`] takes or gives. Named, because `xtask web-storage` ends an item at its first
/// `;`, so with the array written out it would read the body of `probe` as code that ships.
#[cfg(test)]
type Point = [f32; 4];

/// Runs the compute shader `source`, whose `main` takes a point of `probe_in` at a time to one of
/// `probe_out`, over `points` (`vec4`s) with `uniform` at group 1. The surface's own functions are
/// held against their CPU copies this way. `short` is the sea's grids, for a source that reads them.
#[cfg(test)]
pub(crate) fn probe(
    device: &Device,
    source: &str,
    uniform: &[u8],
    short: Option<Texture>,
    points: &[u8],
) -> Vec<Point> {
    use euc_rhi::{
        BindGroupDesc, BindGroupEntry, ComputePassDesc, ComputePipelineDesc, ShaderLibrary,
    };

    const POINTS: &str = "\
        @group(0) @binding(0) var<storage, read> probe_in: array<vec4<f32>>;
        @group(0) @binding(1) var<storage, read_write> probe_out: array<vec4<f32>>;
        ";
    let layout = |types: &[(u32, BindingType)]| {
        let entries = types
            .iter()
            .map(|(i, ty)| BindGroupLayoutEntry::new(*i, ShaderStages::COMPUTE, *ty))
            .collect();
        device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("test.probe", entries))
            .unwrap()
    };
    let storage = |read_only| BindingType::StorageBuffer { read_only };
    let mut own = vec![(0, BindingType::UniformBuffer)];
    own.extend(short.map(|_| (6, BindingType::TEXTURE_2D_UNFILTERED)));
    let layouts = [
        layout(&[(0, storage(true)), (1, storage(false))]),
        layout(&own),
    ];
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "test.probe".into(),
            shader: library.stage(&format!("{POINTS}{source}"), "main"),
            layouts: layouts.to_vec(),
            push_constant_bytes: 0,
        }),
        &library,
    );
    let buffer = |size: usize, usage| {
        device
            .create_buffer(&BufferDesc::new("test.probe", size as u64, usage))
            .unwrap()
    };
    let input = buffer(points.len(), BufferUsage::STORAGE | BufferUsage::COPY_DST);
    let output = buffer(points.len(), BufferUsage::STORAGE | BufferUsage::COPY_SRC);
    let own = buffer(uniform.len(), BufferUsage::UNIFORM | BufferUsage::COPY_DST);
    let result = output;
    device.write_buffer(input, 0, points).unwrap();
    device.write_buffer(own, 0, uniform).unwrap();
    let group = |layout, bound: Vec<(u32, BindingResource)>| {
        let entries = bound.into_iter();
        let entry = |(binding, resource)| BindGroupEntry { binding, resource };
        let desc = BindGroupDesc {
            label: "test.probe".into(),
            layout,
            entries: entries.map(entry).collect(),
        };
        device.create_bind_group(&desc).unwrap()
    };
    let [input, output, own] = [input, output, own].map(BindingResource::buffer);
    let mut second = vec![(0, own)];
    second.extend(short.map(|t| (6, BindingResource::Texture(t))));
    let groups = [
        group(layouts[0], vec![(0, input), (1, output)]),
        group(layouts[1], second),
    ];
    device.submit_with("test.probe", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("test.probe"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, groups[0]);
        encoder.set_bind_group(1, groups[1]);
        encoder.dispatch((points.len() as u32 / 16).div_ceil(64), 1, 1);
        encoder.end_compute_pass();
    });
    let read = device.read_buffer(result, 0, points.len() as u64).unwrap();
    let floats: Vec<f32> = read
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    floats.as_chunks::<4>().0.to_vec()
}

#[cfg(test)]
mod tests {
    use euc_math::{DVec3, Rng, StreamId, WorldPos};

    use super::*;
    use crate::water::{
        body_uniform, twin, Shape, WaterLook, STILL_UNIFORM_BYTES, VIEW_HEAD_BYTES,
    };

    #[test]
    fn the_shaders_ripples_are_the_twins() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        const MAIN: &str = "
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                if (id.x < arrayLength(&probe_in)) {
                    let q = probe_in[id.x];
                    let r = still_ripples(1u, q.xy, vec2<f32>(q.z, 0.0), vec2<f32>(0.0, q.w));
                    probe_out[id.x] = vec4<f32>(r.slope, r.lost, 0.0);
                }
            }";
        let shape = Shape::new(&[[0.0, 0.0], [900.0, 0.0], [900.0, 900.0]]).unwrap();
        let origin = WorldPos(DVec3::new(0.0, 0.0, 0.0));
        let mut rng = Rng::stream(3, StreamId::from_name("env38.ripples"));
        // On the ground, then how far the next samples are: a tenth of a millimetre to metres.
        let points: Vec<[f32; 4]> = (0..10_000)
            .map(|_| {
                let q = [0, 1].map(|_| rng.f32() * 2e3 - 1e3);
                let s = [0, 1].map(|_| 10f32.powf(rng.f32() * 5.0 - 4.0));
                [q[0], q[1], s[0], s[1]]
            })
            .collect();
        let bytes = |lanes: &[[f32; 4]]| -> Vec<u8> {
            lanes
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        for look in [WaterLook::lake(), WaterLook::pool()] {
            let body = body_uniform(&shape, 2.0, &look, 9_876.5, [40.0, 70.0], origin);
            // The second body of the block, the first left empty.
            let mut uniform = vec![0u8; VIEW_HEAD_BYTES as usize + 16 * body.len()];
            uniform.extend(bytes(&body));
            uniform.resize(STILL_UNIFORM_BYTES as usize, 0);
            let source = format!("{WATER_SIN_COS_WGSL}{STILL_WGSL}{MAIN}");
            let got = probe(&device, &source, &uniform, None, &bytes(&points));
            let mut worst = 0.0f32;
            for ([x, z, sx, sz], got) in points.iter().zip(got) {
                let (slope, lost) = twin::ripples(&body, [*x, *z], [[*sx, 0.0], [0.0, *sz]]);
                for (a, b) in [slope[0], slope[1], lost].into_iter().zip(got) {
                    worst = worst.max((a - b).abs());
                }
            }
            println!("the shader's ripples are within {worst:.2e} of the twin's");
            assert!(worst <= 1e-3, "{worst}");
        }
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
