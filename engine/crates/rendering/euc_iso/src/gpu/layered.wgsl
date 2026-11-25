
// ---- Layered frames (ISO-23), appended to iso.wgsl ----
//
// A layered frame keeps an object target beside the colour and surface: 0 where nothing is
// drawn, an anchor's index plus 1 for an anchored draw, 0x80000000 plus the draw's index for an
// unanchored one, and 0xffffffff for the ground pass. Equal ids are one object (or one draw), so
// the under layer is the nearest fragment whose id differs from the top's at its pixel, which is
// the CPU's order-independent `insert` rule. The id rides in the instance's fourth side word.

// The top layer's object target, read by the peeling pass.
@group(0) @binding(2) var top_object: texture_2d<u32>;

struct LayeredOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) object: u32,
    @builtin(frag_depth) depth: f32,
}

// The top layer: the plain fragment and its object id.
@fragment
fn fs_layered(in: VsOut) -> LayeredOut {
    let f = prim(in);
    return LayeredOut(f.color, f.surface, in.side.w, f.depth);
}

// The under layer: every fragment but the top's own object's, nearest winning.
@fragment
fn fs_under(in: VsOut) -> LayeredOut {
    let q = vec2<i32>(floor(in.clip.xy));
    if (textureLoad(top_object, q, 0).x == in.side.w) {
        discard;
    }
    let f = prim(in);
    return LayeredOut(f.color, f.surface, in.side.w, f.depth);
}
