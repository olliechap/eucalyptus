// Baked chunks on the GPU (ISO-07e): the compose pass copies a chunk's cached colour and
// surface into the frame with the depth test, and the mask pass dithers unseen ground to fog.

struct Globals {
    // cos_yaw, sin_yaw, cos_pitch, sin_pitch
    basis: vec4<f32>,
    // pixels a metre, origin x, origin y, the pitch's sine clamped for picking
    view: vec4<f32>,
    // the unit direction toward the camera, then 0
    toward: vec4<f32>,
    // canvas width, height, the lowest depth drawn, 1 / the depth range
    canvas: vec4<f32>,
}
@group(0) @binding(0) var<uniform> g: Globals;

fn to_clip(px: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(px.x / g.canvas.x * 2.0 - 1.0, 1.0 - px.y / g.canvas.y * 2.0, 0.0, 1.0);
}

// ---- compose ----

// The raster's corner in the frame's pixels, then its width and height.
struct Rect {
    r: vec4<f32>,
}
@group(0) @binding(1) var<uniform> rect: Rect;
@group(0) @binding(2) var src_color: texture_2d<f32>;
@group(0) @binding(3) var src_surface: texture_2d<u32>;

@vertex
fn compose_vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    return to_clip(rect.r.xy + corners[vi % 6u] * rect.r.zw);
}

struct ComposeOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn compose_fs(@builtin(position) pos: vec4<f32>) -> ComposeOut {
    let p = vec2<i32>(floor(pos.xy)) - vec2<i32>(rect.r.xy);
    let s = textureLoad(src_surface, p, 0);
    if (s.w == 0u) {
        discard;
    }
    let d = bitcast<f32>(s.x);
    var out: ComposeOut;
    out.color = textureLoad(src_color, p, 0);
    out.surface = s;
    out.depth = clamp((d - g.canvas.z) * g.canvas.w, 0.0, 1.0);
    return out;
}

// ---- exploration mask ----

struct Mask {
    // the first cell's x and y, then the Bayer origin (the projection's floored origin)
    cells: vec4<i32>,
    // cell size, fog colour (RGBA8, red low), cell columns, cell rows
    info: vec4<u32>,
}
@group(0) @binding(1) var<uniform> m: Mask;
@group(0) @binding(2) var surface: texture_2d<u32>;
@group(0) @binding(3) var seen: texture_2d<u32>;

@vertex
fn mask_vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn depth_of(p: vec3<f32>) -> f32 {
    let v = g.basis.y * p.x + g.basis.x * p.y;
    return v * g.basis.z + p.z * g.basis.w;
}

// IsoBasis::screen_to_plane at height 0.
fn ground(px: vec2<f32>) -> vec3<f32> {
    let ppm = g.view.x;
    let sx = (px.x - g.view.y) / ppm;
    let sy = (px.y - g.view.z) / ppm;
    let v = sy / g.view.w;
    let cy = g.basis.x;
    let sn = g.basis.y;
    return vec3<f32>(cy * sx + sn * v, -sn * sx + cy * v, 0.0);
}

fn bayer(x: i32, y: i32) -> f32 {
    var b = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let wx = ((x % 4) + 4) % 4;
    let wy = ((y % 4) + 4) % 4;
    return (f32(b[wy * 4 + wx]) + 0.5) / 16.0;
}

@fragment
fn mask_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(floor(pos.xy));
    let s = textureLoad(surface, px, 0);
    if (s.w == 0u) {
        discard;
    }
    // The pixel's world point, as IsoFrame::world_at rebuilds it.
    let gp = ground(floor(pos.xy) + vec2<f32>(0.5));
    let p = gp + g.toward.xyz * (bitcast<f32>(s.x) - depth_of(gp));
    let cell_size = bitcast<f32>(m.info.x);
    let cell = vec2<i32>(floor(p.xy / cell_size)) - m.cells.xy;
    var value = 0u;
    if (cell.x >= 0 && cell.y >= 0 && cell.x < i32(m.info.z) && cell.y < i32(m.info.w)) {
        value = textureLoad(seen, cell, 0).x;
    }
    if (f32(value) / 255.0 >= bayer(px.x - m.cells.z, px.y - m.cells.w)) {
        discard;
    }
    return unpack4x8unorm(m.info.y);
}

// ---- layered compose (ISO-24) ----
//
// A raster of a layered chunk carries its own object ids (ISO-23's numbering). Compose numbers
// the frame's objects again: an unanchored id moves past the rasters before it, an anchored one
// maps through the frame's table, and the ground's stays. The top pass keeps the nearest texel;
// the under pass discards the texels of the top's own object at their pixel, so the nearest of
// the rest wins: ISO-23's peeling, which is the CPU's `insert` rule.

// The raster's corner in the frame's pixels, its width and height; then the first of its
// anchors in the table, the first unanchored id it moves to, and its anchors' count.
struct Part {
    r: vec4<f32>,
    map: vec4<u32>,
}
@group(0) @binding(1) var<uniform> part: Part;
@group(0) @binding(4) var src_object: texture_2d<u32>;
// The frame's id of every anchored id of every raster, the rasters one after another.
@group(0) @binding(5) var<storage, read> table: array<u32>;
// The frame's top objects, read by the under pass.
@group(0) @binding(6) var top_ids: texture_2d<u32>;
// A chunk's ground layer, as GroundPaints holds it.
@group(0) @binding(2) var src_ground: texture_2d<u32>;

const GROUND_OBJECT: u32 = 0xffffffffu;
const UNANCHORED: u32 = 0x80000000u;

@vertex
fn part_vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    return to_clip(part.r.xy + corners[vi % 6u] * part.r.zw);
}

struct LayeredOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) object: u32,
    @builtin(frag_depth) depth: f32,
}

// The frame's id for a raster's id.
fn frame_id(o: u32) -> u32 {
    if (o == GROUND_OBJECT) {
        return o;
    }
    if ((o & UNANCHORED) != 0u) {
        return UNANCHORED | ((o & ~UNANCHORED) + part.map.y);
    }
    if (o == 0u || o > part.map.z) {
        return 0u;
    }
    return table[part.map.x + o - 1u];
}

fn part_texel(pos: vec4<f32>) -> LayeredOut {
    let p = vec2<i32>(floor(pos.xy)) - vec2<i32>(part.r.xy);
    let s = textureLoad(src_surface, p, 0);
    if (s.w == 0u) {
        discard;
    }
    let d = bitcast<f32>(s.x);
    var out: LayeredOut;
    out.color = textureLoad(src_color, p, 0);
    out.surface = s;
    out.object = frame_id(textureLoad(src_object, p, 0).x);
    out.depth = clamp((d - g.canvas.z) * g.canvas.w, 0.0, 1.0);
    return out;
}

// A raster's layer into the frame's top.
@fragment
fn compose_layered_fs(@builtin(position) pos: vec4<f32>) -> LayeredOut {
    return part_texel(pos);
}

// A raster's layer into the frame's under layer: all but the top's own object.
@fragment
fn compose_under_fs(@builtin(position) pos: vec4<f32>) -> LayeredOut {
    let out = part_texel(pos);
    if (textureLoad(top_ids, vec2<i32>(floor(pos.xy)), 0).x == out.object) {
        discard;
    }
    return out;
}

// A chunk's ground layer into the frame's.
@fragment
fn compose_ground_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let p = vec2<i32>(floor(pos.xy)) - vec2<i32>(part.r.xy);
    let t = textureLoad(src_ground, p, 0);
    if (t.w == 0u) {
        discard;
    }
    return t;
}
