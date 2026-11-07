// The GPU shading passes of euc_iso (ISO-07d): full-screen fragment passes over an IsoGpuFrame's
// surface target (depth bits, packed normal, paint code, drawn flag), following the CPU
// reference in shade.rs and passes.rs rule for rule.
//
// fs_shadow and fs_ao write the light target (Rg8Unorm: red 1 where the sun is blocked, green
// the occlusion byte), each through its own write mask. fs_shade then colours every ramp pixel
// into the colour target, and fs_edges recolours the nearer side of depth jumps. Both discard
// the pixels they leave alone, so flat paints keep their colour.

struct Params {
    // cos_yaw, sin_yaw, cos_pitch, sin_pitch of the frame's view
    basis: vec4<f32>,
    // pixels a metre, origin x, origin y, the pitch's sine clamped as screen_to_plane clamps it
    view: vec4<f32>,
    // the unit direction toward the camera, then 0
    toward: vec4<f32>,
    // canvas width, height, the ramp count, flags (1: dither)
    canvas: vec4<u32>,
    // the sun view's cos_yaw, sin_yaw, cos_pitch, sin_pitch
    sun_basis: vec4<f32>,
    // the sun view's pixels a metre, origin x, origin y, and the shadow bias in metres
    sun_view: vec4<f32>,
    // the sun view's width and height (0 when there is none), 0, 0
    sun_size: vec4<u32>,
    // the unit direction toward the sun, the ambient level clamped to 0..1
    light: vec4<f32>,
    // the occlusion radius in pixels (at least 1), the Bayer origin x, y, 0
    ints: vec4<i32>,
    // the occlusion range in metres (above 0), the edge threshold in metres, 0, 0
    misc: vec4<f32>,
    // the outline and rim colours as RGBA8 (red in the low byte), 0, 0
    edge: vec4<u32>,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var surface: texture_2d<u32>;
@group(0) @binding(2) var sun_surface: texture_2d<u32>;
@group(0) @binding(3) var light_tex: texture_2d<f32>;
// Per ramp 17 words: the step count, then up to 16 steps as RGBA8.
@group(0) @binding(4) var<storage, read> ramps: array<u32>;

const RAMP_WORDS: u32 = 17u;
const FLAG_DITHER: u32 = 1u;
const RAMP_PAINT: u32 = 2u;

// One triangle over the whole target.
@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

fn pixel(pos: vec4<f32>) -> vec2<i32> {
    return vec2<i32>(floor(pos.xy));
}

fn inside(q: vec2<i32>) -> bool {
    return q.x >= 0 && q.y >= 0 && q.x < i32(p.canvas.x) && q.y < i32(p.canvas.y);
}

fn depth_bits(s: vec4<u32>) -> f32 {
    return bitcast<f32>(s.x);
}

// Texel::normal: three signed bytes over 127.
fn normal_of(s: vec4<u32>) -> vec3<f32> {
    let w = i32(s.y);
    let q = vec3<i32>(extractBits(w, 0u, 8u), extractBits(w, 8u, 8u), extractBits(w, 16u, 8u));
    return vec3<f32>(q) * (1.0 / 127.0);
}

// IsoFrame::world_at: the pixel's centre on the ground, raised toward the camera to its depth.
fn world_at(q: vec2<i32>, s: vec4<u32>) -> vec3<f32> {
    let c = vec2<f32>(q) + vec2<f32>(0.5);
    let ppm = p.view.x;
    let sx = (c.x - p.view.y) / ppm;
    let sy = (c.y - p.view.z) / ppm;
    let v = sy / p.view.w;
    let cy = p.basis.x;
    let sn = p.basis.y;
    let g = vec3<f32>(cy * sx + sn * v, -sn * sx + cy * v, 0.0);
    let gv = sn * g.x + cy * g.y;
    let gd = gv * p.basis.z;
    return g + p.toward.xyz * (depth_bits(s) - gd);
}

// --- Shadows (IsoFrame::shadows) ---

@fragment
fn fs_shadow(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u || p.sun_size.x == 0u) {
        return vec4<f32>(0.0);
    }
    let w = world_at(q, s);
    let cy = p.sun_basis.x;
    let sn = p.sun_basis.y;
    let u = cy * w.x - sn * w.y;
    let v = sn * w.x + cy * w.y;
    let sx = floor(p.sun_view.y + u * p.sun_view.x);
    let sy = floor(p.sun_view.z + (v * p.sun_basis.w - w.z * p.sun_basis.z) * p.sun_view.x);
    if (sx < 0.0 || sy < 0.0 || sx >= f32(p.sun_size.x) || sy >= f32(p.sun_size.y)) {
        return vec4<f32>(0.0);
    }
    let b = textureLoad(sun_surface, vec2<i32>(i32(sx), i32(sy)), 0);
    let sun_depth = v * p.sun_basis.z + w.z * p.sun_basis.w;
    let shadowed = b.w != 0u && depth_bits(b) > sun_depth + p.sun_view.w;
    return vec4<f32>(select(0.0, 1.0, shadowed), 0.0, 0.0, 0.0);
}

// --- Ambient occlusion (IsoFrame::ambient_occlusion) ---

@fragment
fn fs_ao(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u) {
        return vec4<f32>(0.0);
    }
    let pt = world_at(q, s);
    let n = normal_of(s);
    let r = p.ints.x;
    let range = p.misc.x;
    var dirs = array<vec2<i32>, 8>(
        vec2<i32>(r, 0), vec2<i32>(-r, 0), vec2<i32>(0, r), vec2<i32>(0, -r),
        vec2<i32>(r, r), vec2<i32>(-r, r), vec2<i32>(r, -r), vec2<i32>(-r, -r),
    );
    var sum = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let nq = q + dirs[i];
        if (!inside(nq)) {
            continue;
        }
        let ns = textureLoad(surface, nq, 0);
        if (ns.w == 0u) {
            continue;
        }
        let v = world_at(nq, ns) - pt;
        let dist = length(v);
        if (dist <= 1e-4 || dist > range) {
            continue;
        }
        let rise = max(dot(n, v) / dist, 0.0);
        sum += rise * (1.0 - dist / range);
    }
    let o = floor(min(sum / 2.0, 1.0) * 255.0 + 0.5);
    return vec4<f32>(0.0, o / 255.0, 0.0, 0.0);
}

// --- Shading (IsoFrame::shade) ---

fn bayer(q: vec2<i32>) -> f32 {
    var m = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let wx = ((q.x - p.ints.y) % 4 + 4) % 4;
    let wy = ((q.y - p.ints.z) % 4 + 4) % 4;
    return (f32(m[wy * 4 + wx]) + 0.5) / 16.0;
}

@fragment
fn fs_shade(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u || s.z < RAMP_PAINT) {
        discard;
    }
    let id = s.z - RAMP_PAINT;
    if (id >= p.canvas.z) {
        return vec4<f32>(1.0, 0.0, 1.0, 1.0);
    }
    let lt = textureLoad(light_tex, q, 0);
    let lit = lt.x < 0.5;
    let occlusion = floor(lt.y * 255.0 + 0.5);
    let ambient = p.light.w;
    var level = ambient;
    if (lit) {
        let d = max(dot(normal_of(s), p.light.xyz), 0.0);
        level = ambient + (1.0 - ambient) * d;
    }
    level = level * (1.0 - occlusion / 255.0);
    let base = id * RAMP_WORDS;
    let n = ramps[base];
    let f = clamp(level, 0.0, 1.0) * f32(n - 1u);
    let lo = floor(f);
    var step = 0u;
    if ((p.canvas.w & FLAG_DITHER) != 0u) {
        step = u32(lo) + select(0u, 1u, f - lo > bayer(q));
    } else {
        // Round half away from zero; f is never negative.
        step = u32(floor(f + 0.5));
    }
    return unpack4x8unorm(ramps[base + 1u + min(step, n - 1u)]);
}

// --- Edges (IsoFrame::edges) ---

// Whether the neighbour at q is farther than the threshold, an empty or outside one always.
fn far(d: f32, q: vec2<i32>) -> bool {
    if (!inside(q)) {
        return true;
    }
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u) {
        return true;
    }
    return d - depth_bits(s) > p.misc.y;
}

@fragment
fn fs_edges(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u) {
        discard;
    }
    let d = depth_bits(s);
    let rim = far(d, q + vec2<i32>(0, -1));
    let outline = far(d, q + vec2<i32>(-1, 0)) || far(d, q + vec2<i32>(1, 0))
        || far(d, q + vec2<i32>(0, 1));
    if (!rim && !outline) {
        discard;
    }
    return unpack4x8unorm(select(p.edge.x, p.edge.y, rim));
}
