// The layer passes of euc_iso on the GPU (ISO-23): full-screen fragment passes over a layered
// IsoGpuFrame that follow the CPU's layers.rs and bake.rs rule for rule.
//
// reveal_anchors and cut_away choose per pixel, from copies of the top's surface and object and
// of the under's surface, whether the pixel stays, takes its under texel or takes the ground
// layer's. fs_top writes the chosen texel into the top (colour, surface, object, and its depth
// under an Always test); fs_under empties the under texels that fell. Both make the same choice
// from the same copies. fs_plain empties the cut pixels of a frame without layers. fs_mask fogs
// unseen pixels, an anchored texel by its anchor; fs_xray colours where the x-rayed primitives
// are hidden.

struct Params {
    // cos_yaw, sin_yaw, cos_pitch, sin_pitch of the frame's view
    basis: vec4<f32>,
    // pixels a metre, origin x, origin y, the pitch's sine clamped as screen_to_plane clamps it
    view: vec4<f32>,
    // the unit direction toward the camera, then 0
    toward: vec4<f32>,
    // canvas width, height, the mode (0 reveal, 1 cut), what the frame keeps (1 under,
    // 2 ground, 4 objects)
    canvas: vec4<u32>,
    // the Bayer origin x, y (the projection's floored origin), the anchor count, 0
    ints: vec4<i32>,
    // the cut's centre x, y and radii x, y, in pixels
    cut: vec4<f32>,
    // the cut's depth, its height `above`, its density, 0
    cut_at: vec4<f32>,
    // the lowest depth the depth target maps, 1 / the range, the x-ray's slack, its density
    range: vec4<f32>,
    // the mask's first cell x, y, its columns and rows
    cells: vec4<i32>,
    // the cell size as f32 bits, the fog and x-ray colours (RGBA8, red low), 0
    mask: vec4<u32>,
}
@group(0) @binding(0) var<uniform> p: Params;
// The top's surface and object: copies in the choosing passes, the frame's own elsewhere.
@group(0) @binding(1) var top_surface: texture_2d<u32>;
@group(0) @binding(2) var top_object: texture_2d<u32>;
// The under layer's colour, surface (a copy) and object.
@group(0) @binding(3) var under_color: texture_2d<f32>;
@group(0) @binding(4) var under_surface: texture_2d<u32>;
@group(0) @binding(5) var under_object: texture_2d<u32>;
// The ground layer, as GroundPaints holds it: depth bits, RGBA8, code | flags << 16, drawn.
@group(0) @binding(6) var ground_layer: texture_2d<u32>;
// Each anchor's seen value, by object id less 1 (ExploreMask::value_at, worked out on the CPU).
@group(0) @binding(7) var<storage, read> anchor_seen: array<u32>;
// The mask's cells under the canvas, one value a texel.
@group(0) @binding(8) var cells: texture_2d<u32>;
// The x-rayed primitives' surface.
@group(0) @binding(9) var xray_surface: texture_2d<u32>;

const DRAWN: u32 = 1u;
const FLAGS_SHIFT: u32 = 8u;
const UNANCHORED: u32 = 0x80000000u;
const GROUND_OBJECT: u32 = 0xffffffffu;
// The normal (0, 0, 1) as three signed bytes, x in the low byte.
const UP: u32 = 0x7f0000u;
const HAS_UNDER: u32 = 1u;
const HAS_GROUND: u32 = 2u;
const HAS_OBJECTS: u32 = 4u;
const MODE_REVEAL: u32 = 0u;
const STAY: u32 = 0u;
const TAKE_UNDER: u32 = 1u;
const TAKE_GROUND: u32 = 2u;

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

fn drawn(s: vec4<u32>) -> bool {
    return (s.w & DRAWN) != 0u;
}

fn anchored(id: u32) -> bool {
    return id != 0u && id < UNANCHORED;
}

// The Bayer matrix's entry at q (shade.rs BAYER4, indexed from the projection's floored
// origin): the threshold is (k + 0.5) / 16.
fn bayer_k(q: vec2<i32>) -> u32 {
    var m = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let wx = ((q.x - p.ints.x) % 4 + 4) % 4;
    let wy = ((q.y - p.ints.y) % 4 + 4) % 4;
    return m[wy * 4 + wx];
}

fn bayer(q: vec2<i32>) -> f32 {
    return (f32(bayer_k(q)) + 0.5) / 16.0;
}

// layers.rs `unseen`: v / 255 < (k + 0.5) / 16, as integers, 32 v < 255 (2k + 1). The two
// sides are never equal (one even, one odd), so the float test on the CPU agrees exactly.
fn unseen_value(v: u32, q: vec2<i32>) -> bool {
    return 32u * v < 255u * (2u * bayer_k(q) + 1u);
}

fn unseen_anchor(id: u32, q: vec2<i32>) -> bool {
    return unseen_value(anchor_seen[id - 1u], q);
}

// IsoFrame::world_at: the pixel's centre on the ground, raised toward the camera to `depth`.
fn world_at(q: vec2<i32>, depth: f32) -> vec3<f32> {
    let c = vec2<f32>(q) + vec2<f32>(0.5);
    let ppm = p.view.x;
    let sx = (c.x - p.view.y) / ppm;
    let sy = (c.y - p.view.z) / ppm;
    let v = sy / p.view.w;
    let cy = p.basis.x;
    let sn = p.basis.y;
    let g = vec3<f32>(cy * sx + sn * v, -sn * sx + cy * v, 0.0);
    let gd = (sn * g.x + cy * g.y) * p.basis.z;
    return g + p.toward.xyz * (depth - gd);
}

fn ground_drawn(q: vec2<i32>) -> bool {
    return (p.canvas.w & HAS_GROUND) != 0u && textureLoad(ground_layer, q, 0).w != 0u;
}

// What happens at q: x the choice (STAY, TAKE_UNDER, TAKE_GROUND), y 1 when the under texel
// empties.
fn choose(q: vec2<i32>) -> vec2<u32> {
    let t = textureLoad(top_surface, q, 0);
    let has_under = (p.canvas.w & HAS_UNDER) != 0u;
    if (p.canvas.z == MODE_REVEAL) {
        // reveal_anchors: an unseen anchored top falls through one layer, then to the ground.
        let id = textureLoad(top_object, q, 0).x;
        if (!has_under || !drawn(t) || !anchored(id) || !unseen_anchor(id, q)) {
            return vec2<u32>(STAY, 0u);
        }
        let u_empty = !drawn(textureLoad(under_surface, q, 0));
        let uid = textureLoad(under_object, q, 0).x;
        let under_hidden = u_empty || (anchored(uid) && unseen_anchor(uid, q));
        if (under_hidden && ground_drawn(q)) {
            return vec2<u32>(TAKE_GROUND, 1u);
        }
        if (u_empty) {
            return vec2<u32>(STAY, 0u);
        }
        return vec2<u32>(TAKE_UNDER, 1u);
    }
    // IsoFrame::cut_away: inside the ellipse, on the dither, nearer than the depth and higher
    // than `above`.
    let dx = (f32(q.x) + 0.5 - p.cut.x) / p.cut.z;
    let dy = (f32(q.y) + 0.5 - p.cut.y) / p.cut.w;
    if (dx * dx + dy * dy > 1.0 || bayer(q) >= p.cut_at.z) {
        return vec2<u32>(STAY, 0u);
    }
    if (!drawn(t)) {
        return vec2<u32>(STAY, 0u);
    }
    let depth = bitcast<f32>(t.x);
    if (depth <= p.cut_at.x || world_at(q, depth).z <= p.cut_at.y) {
        return vec2<u32>(STAY, 0u);
    }
    if (has_under && (drawn(textureLoad(under_surface, q, 0)) || !ground_drawn(q))) {
        return vec2<u32>(TAKE_UNDER, 1u);
    }
    return vec2<u32>(TAKE_GROUND, 0u);
}

fn mapped(depth: f32) -> f32 {
    return clamp((depth - p.range.x) * p.range.y, 0.0, 1.0);
}

struct TopOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) object: u32,
    @builtin(frag_depth) depth: f32,
}

fn empty_top() -> TopOut {
    return TopOut(vec4<f32>(0.0), vec4<u32>(0u), 0u, 0.0);
}

@fragment
fn fs_top(@builtin(position) pos: vec4<f32>) -> TopOut {
    let q = pixel(pos);
    let c = choose(q);
    if (c.x == STAY) {
        discard;
    }
    if (c.x == TAKE_UNDER) {
        let s = textureLoad(under_surface, q, 0);
        if (!drawn(s)) {
            return empty_top();
        }
        let o = textureLoad(under_object, q, 0).x;
        return TopOut(textureLoad(under_color, q, 0), s, o, mapped(bitcast<f32>(s.x)));
    }
    if (!ground_drawn(q)) {
        return empty_top();
    }
    let g = textureLoad(ground_layer, q, 0);
    let flags = g.z >> 16u;
    // The ground texel's baked shadow mark (ISO-25) rides along in bit 16 of the fourth word.
    let s = vec4<u32>(g.x, UP, g.z & 0xffffu, DRAWN | (flags << FLAGS_SHIFT) | (g.w & 0x10000u));
    return TopOut(unpack4x8unorm(g.y), s, GROUND_OBJECT, mapped(bitcast<f32>(g.x)));
}

struct UnderOut {
    @location(0) surface: vec4<u32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_under(@builtin(position) pos: vec4<f32>) -> UnderOut {
    if (choose(pixel(pos)).y == 0u) {
        discard;
    }
    return UnderOut(vec4<u32>(0u), 0.0);
}

struct PlainOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @builtin(frag_depth) depth: f32,
}

// A cut on a frame without layers empties the pixel.
@fragment
fn fs_plain(@builtin(position) pos: vec4<f32>) -> PlainOut {
    if (choose(pixel(pos)).x == STAY) {
        discard;
    }
    return PlainOut(vec4<f32>(0.0), vec4<u32>(0u), 0.0);
}

// bake.rs draw_explore_mask: a drawn pixel whose anchor (when it has one) or world point the
// mask has not seen takes the fog colour.
@fragment
fn fs_mask(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(top_surface, q, 0);
    if (!drawn(s)) {
        discard;
    }
    var value = 0u;
    var id = 0u;
    if ((p.canvas.w & HAS_OBJECTS) != 0u) {
        id = textureLoad(top_object, q, 0).x;
    }
    if (anchored(id)) {
        value = anchor_seen[id - 1u];
    } else {
        let w = world_at(q, bitcast<f32>(s.x));
        let size = bitcast<f32>(p.mask.x);
        let cell = vec2<i32>(floor(w.xy / size)) - p.cells.xy;
        if (cell.x >= 0 && cell.y >= 0 && cell.x < p.cells.z && cell.y < p.cells.w) {
            value = textureLoad(cells, cell, 0).x;
        }
    }
    if (!unseen_value(value, q)) {
        discard;
    }
    return unpack4x8unorm(p.mask.y);
}

// IsoFrame::xray: where the frame's surface is nearer than the x-rayed primitive's by more than
// the slack, on the dither, the x-ray's colour.
@fragment
fn fs_xray(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let t = textureLoad(top_surface, q, 0);
    let s = textureLoad(xray_surface, q, 0);
    if (!drawn(s) || !drawn(t) || bitcast<f32>(t.x) <= bitcast<f32>(s.x) + p.range.z) {
        discard;
    }
    if (bayer(q) >= p.range.w) {
        discard;
    }
    return unpack4x8unorm(p.mask.z);
}
