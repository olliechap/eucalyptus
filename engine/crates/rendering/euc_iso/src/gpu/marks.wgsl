
// ---- Marks written into baked rasters after the bake (ISO-25) ----
//
// Appended to passes.wgsl, whose Params, surface, sun_surface, receivers, world_at, blocked and
// receives these share. `surface` is a copy of the layer being written, since a pass cannot read
// the target it writes. A layer is either a surface (depth bits, normal, paint code, drawn | flags
// << 8) or a ground layer as GroundPaints holds it (depth bits, RGBA8, code | flags << 16, drawn);
// `p.edge.w` says which. In both the shadow mark is bit 16 of the fourth word.
//
// Params slots the passes here use: `ints` the decal's pixel rectangle (x0, y0, x1, y1),
// `misc` its centre on the ground, its radius and its highest z, `edge` its colour (RGBA8), its
// paint code, 1 for an image, and the layer kind, `ambient` the image's corner on the ground and
// 1 / its metres a texel, `lights` the image's width and height.

// The image a decal lays on the ground: RGBA8 per texel, red low.
@group(0) @binding(8) var decal_image: texture_2d<u32>;

const MARK: u32 = 0x10000u;
// Texel::ANIMATED and Texel::SHADED.
const ANIMATED_FLAG: u32 = 1u;
const SHADED_FLAG: u32 = 4u;
// The normal (0, 0, 1) as three signed bytes, x in the low byte.
const UP_NORMAL: u32 = 0x7f0000u;
const LAYER_GROUND: u32 = 1u;

// The layer's texel at q as a surface texel, for `receives` and `world_at`.
fn as_surface(t: vec4<u32>) -> vec4<u32> {
    if (p.edge.w != LAYER_GROUND) {
        return t;
    }
    if (t.w == 0u) {
        return vec4<u32>(0u);
    }
    return vec4<u32>(t.x, UP_NORMAL, t.z & 0xffffu, DRAWN | (((t.z >> 16u) & 0xffu) << 8u));
}

// passes.rs mark_shadows, not keeping: a receiver the sun cannot see takes the mark, every
// other drawn texel loses it. Writes only the fourth word.
@fragment
fn fs_mark(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let q = pixel(pos);
    let t = textureLoad(surface, q, 0);
    if (t.w == 0u) {
        discard;
    }
    let s = as_surface(t);
    let marked = receives(s) && blocked(q, s);
    return vec4<u32>(0u, 0u, 0u, (t.w & ~MARK) | select(0u, MARK, marked));
}

// bake.rs Decal::paint_at at the world point under q: the colour (RGBA8) and paint code in x
// and y, z 1 where the decal paints.
fn decal_at(q: vec2<i32>, s: vec4<u32>) -> vec3<u32> {
    if (q.x < p.ints.x || q.y < p.ints.y || q.x >= p.ints.z || q.y >= p.ints.w) {
        return vec3<u32>(0u);
    }
    let w = world_at(q, s);
    if (w.z > p.misc.w) {
        return vec3<u32>(0u);
    }
    if (p.edge.z == 0u) {
        let d = w.xy - p.misc.xy;
        if (length(d) <= p.misc.z) {
            return vec3<u32>(p.edge.x, p.edge.y, 1u);
        }
        return vec3<u32>(0u);
    }
    let local = (w.xy - p.ambient.xy) * p.ambient.z;
    let x = floor(local.x);
    let y = floor(local.y);
    if (!(x >= 0.0 && y >= 0.0 && x < f32(p.lights.x) && y < f32(p.lights.y))) {
        return vec3<u32>(0u);
    }
    let c = textureLoad(decal_image, vec2<i32>(i32(x), i32(y)), 0).x;
    if ((c >> 24u) < 128u) {
        return vec3<u32>(0u);
    }
    // Opaque and flat (Texel::FLAT_PAINT).
    return vec3<u32>(c | 0xff000000u, p.edge.y, 1u);
}

struct DecalOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
}

// A decal into a surface layer: the colour, and the code and flags (ANIMATED and SHADED
// cleared, the mark kept) through a write mask on the third and fourth words.
@fragment
fn fs_decal(@builtin(position) pos: vec4<f32>) -> DecalOut {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u) {
        discard;
    }
    let d = decal_at(q, s);
    if (d.z == 0u) {
        discard;
    }
    let cleared = s.w & ~((ANIMATED_FLAG | SHADED_FLAG) << 8u);
    return DecalOut(unpack4x8unorm(d.x), vec4<u32>(0u, 0u, d.y, cleared));
}

// A decal into a ground layer: the colour and the code with its flags, through a write mask
// on the second and third words.
@fragment
fn fs_decal_ground(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let q = pixel(pos);
    let t = textureLoad(surface, q, 0);
    if (t.w == 0u) {
        discard;
    }
    let d = decal_at(q, as_surface(t));
    if (d.z == 0u) {
        discard;
    }
    let flags = (t.z >> 16u) & ~(ANIMATED_FLAG | SHADED_FLAG);
    return vec4<u32>(0u, d.x, d.y | (flags << 16u), 0u);
}

// The light target's shadow flag from the frame's marks: 1 on a marked drawn pixel, 0 on every
// other. Written through a write mask on red, so the occlusion stays.
@fragment
fn fs_seed(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let s = textureLoad(surface, pixel(pos), 0);
    let marked = (s.w & DRAWN) != 0u && (s.w & MARK) != 0u;
    return vec4<f32>(select(0.0, 1.0, marked), 0.0, 0.0, 0.0);
}
