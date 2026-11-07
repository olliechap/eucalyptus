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
