// The ground pass on the GPU (ISO-13 from ISO-10): the game's ground, worked out on the CPU a
// pixel at a time as IsoFrame::draw_ground does, written into an IsoGpuFrame with its plane's
// depth. `fs_ground` draws it under what follows (depth test Greater, so on a tie the ground,
// drawn first, wins); `fs_repaint` writes the animated pixels again where the frame's depth still
// equals the ground's (depth test Equal, no write), so ground under a primitive stays hidden.

struct Globals {
    // canvas width, height, then 1 to write only animated pixels, 0
    canvas: vec4<u32>,
    // the lowest depth the depth target maps, 1 / the range, 0, 0
    range: vec4<f32>,
}
@group(0) @binding(0) var<uniform> g: Globals;
// Per pixel: the depth's bits, the colour as RGBA8 (red low), the paint code with the texel's
// flags above bit 16, and 1 where the game gave a paint.
@group(0) @binding(1) var paints: texture_2d<u32>;

// Texel::ANIMATED.
const ANIMATED: u32 = 1u;
// The normal (0, 0, 1) as three signed bytes, x in the low byte.
const UP: u32 = 0x7f0000u;
// As gpu/mod.rs: bit 0 drawn, the texel's flags from bit 8.
const FLAGS_SHIFT: u32 = 8u;

// One triangle over the whole target.
@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

struct FsOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> FsOut {
    return ground_texel(pos);
}

// The ground's texel at the pixel, or a discard: `fs`'s body, which the layered entries share.
fn ground_texel(pos: vec4<f32>) -> FsOut {
    let q = vec2<i32>(floor(pos.xy));
    let t = textureLoad(paints, q, 0);
    let flags = t.z >> 16u;
    if (t.w == 0u || (g.canvas.z != 0u && (flags & ANIMATED) == 0u)) {
        discard;
    }
    let d = bitcast<f32>(t.x);
    var out: FsOut;
    out.color = unpack4x8unorm(t.y);
    out.surface = vec4<u32>(t.x, UP, t.z & 0xffffu, 1u | (flags << FLAGS_SHIFT));
    out.depth = clamp((d - g.range.x) * g.range.y, 0.0, 1.0);
    return out;
}

// ---- Layered frames (ISO-23) ----

// The id the ground pass's texels carry in a layered frame's object target.
const GROUND_OBJECT: u32 = 0xffffffffu;
// The top layer's object target, read by the under pass.
@group(0) @binding(2) var top_object: texture_2d<u32>;

struct LayeredOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) object: u32,
    @builtin(frag_depth) depth: f32,
}

// The ground in a layered frame's top layer.
@fragment
fn fs_layered(@builtin(position) pos: vec4<f32>) -> LayeredOut {
    let f = ground_texel(pos);
    return LayeredOut(f.color, f.surface, GROUND_OBJECT, f.depth);
}

// The ground in the under layer, where the top is not the ground itself.
@fragment
fn fs_under(@builtin(position) pos: vec4<f32>) -> LayeredOut {
    if (textureLoad(top_object, vec2<i32>(floor(pos.xy)), 0).x == GROUND_OBJECT) {
        discard;
    }
    let f = ground_texel(pos);
    return LayeredOut(f.color, f.surface, GROUND_OBJECT, f.depth);
}

// ---- Baked marks (ISO-25) ----

// A layered frame's ground layer repainted: the animated pixels' depth, colour, and code with
// flags. The fourth word (drawn, and a baked shadow mark) is kept by the target's write mask.
@fragment
fn fs_layer_repaint(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let t = textureLoad(paints, vec2<i32>(floor(pos.xy)), 0);
    if (t.w == 0u || ((t.z >> 16u) & ANIMATED) == 0u) {
        discard;
    }
    return t;
}
