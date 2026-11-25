// The GPU path of euc_iso (ISO-07a): every primitive is an instanced screen-space quad over
// its pixel bounds, and the fragment shader traces the same ray the CPU reference traces
// (frame.rs `hit`): from above the primitive down the view through the pixel's centre.
// Nearer wins through the depth test (Greater, cleared to 0), so of two equal depths the
// earlier instance wins, as on the CPU.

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
// Sprite texels, RGBA8 packed in a u32 with red in the low byte (ISO-07b).
@group(0) @binding(1) var atlas: texture_2d<u32>;

struct Instance {
    @location(0) bbox: vec4<f32>,
    @location(1) info: vec4<u32>,
    @location(2) extra: vec4<f32>,
    @location(3) p0: vec4<f32>,
    @location(4) p1: vec4<f32>,
    @location(5) p2: vec4<f32>,
    @location(6) p3: vec4<f32>,
    @location(7) p4: vec4<f32>,
    @location(8) p5: vec4<f32>,
    // The side paint (ISO-15): code, RGBA8, 1 when there is one, 0.
    @location(9) side: vec4<u32>,
}

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) info: vec4<u32>,
    @location(1) @interpolate(flat) extra: vec4<f32>,
    @location(2) @interpolate(flat) p0: vec4<f32>,
    @location(3) @interpolate(flat) p1: vec4<f32>,
    @location(4) @interpolate(flat) p2: vec4<f32>,
    @location(5) @interpolate(flat) p3: vec4<f32>,
    @location(6) @interpolate(flat) p4: vec4<f32>,
    @location(7) @interpolate(flat) p5: vec4<f32>,
    @location(8) @interpolate(flat) side: vec4<u32>,
}

@vertex
fn vs(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    // Two triangles over the bounds, in pixels with y down.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[vi % 6u];
    let px = mix(inst.bbox.xy, inst.bbox.zw, c);
    var out: VsOut;
    out.clip = vec4<f32>(px.x / g.canvas.x * 2.0 - 1.0, 1.0 - px.y / g.canvas.y * 2.0, 0.0, 1.0);
    out.info = inst.info;
    out.extra = inst.extra;
    out.p0 = inst.p0;
    out.p1 = inst.p1;
    out.p2 = inst.p2;
    out.p3 = inst.p3;
    out.p4 = inst.p4;
    out.p5 = inst.p5;
    out.side = inst.side;
    return out;
}

const BIG: f32 = 3.0e38;
const KIND_PLANES: u32 = 0u;
const KIND_SPHERE: u32 = 1u;
const KIND_CAPSULE: u32 = 2u;
const KIND_CYLINDER: u32 = 3u;
const KIND_SPRITE: u32 = 4u;
const FLAT_PAINT: u32 = 1u;

// A hit: s along the ray (negative for none) and the surface normal (not normalised).
struct Hit {
    s: f32,
    n: vec3<f32>,
}

fn miss() -> Hit {
    return Hit(-1.0, vec3<f32>(0.0));
}

fn depth_of(p: vec3<f32>) -> f32 {
    let v = g.basis.y * p.x + g.basis.x * p.y;
    return v * g.basis.z + p.z * g.basis.w;
}

// The ground point under a pixel's centre (IsoBasis::screen_to_plane at height 0).
fn ground(px: vec2<f32>) -> vec3<f32> {
    let ppm = g.view.x;
    let sx = (px.x - g.view.y) / ppm;
    let sy = (px.y - g.view.z) / ppm;
    let v = sy / g.view.w;
    let cy = g.basis.x;
    let sn = g.basis.y;
    return vec3<f32>(cy * sx + sn * v, -sn * sx + cy * v, 0.0);
}

fn planes_hit(planes: array<vec4<f32>, 6>, count: u32, o: vec3<f32>, u: vec3<f32>) -> Hit {
    var ps = planes;
    var enter = 0.0;
    var exit = BIG;
    var normal = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let n = ps[i].xyz;
        let denom = dot(n, u);
        let dist = ps[i].w - dot(n, o);
        if (abs(denom) < 1e-7) {
            if (dist < 0.0) {
                return miss();
            }
            continue;
        }
        let t = dist / denom;
        if (denom < 0.0) {
            if (t > enter) {
                enter = t;
                normal = n;
            }
        } else if (t < exit) {
            exit = t;
        }
    }
    if (enter <= exit && any(normal != vec3<f32>(0.0))) {
        return Hit(enter, normal);
    }
    return miss();
}

fn sphere_s(c: vec3<f32>, r: f32, o: vec3<f32>, u: vec3<f32>) -> f32 {
    let oc = o - c;
    let b = dot(oc, u);
    let k = dot(oc, oc) - r * r;
    let h = b * b - k;
    if (h < 0.0) {
        return -1.0;
    }
    return -b - sqrt(h);
}

fn capsule_hit(a: vec3<f32>, b: vec3<f32>, r: f32, o: vec3<f32>, u: vec3<f32>) -> Hit {
    let ba = b - a;
    let oa = o - a;
    let baba = dot(ba, ba);
    var best = BIG;
    if (baba > 1e-12) {
        let bard = dot(ba, u);
        let baoa = dot(ba, oa);
        let rdoa = dot(u, oa);
        let oaoa = dot(oa, oa);
        let qa = baba - bard * bard;
        let qb = baba * rdoa - baoa * bard;
        let qc = baba * oaoa - baoa * baoa - r * r * baba;
        let h = qb * qb - qa * qc;
        if (qa > 1e-9 * baba && h >= 0.0) {
            let s = (-qb - sqrt(h)) / qa;
            let y = baoa + s * bard;
            if (y > 0.0 && y < baba && s >= 0.0) {
                best = s;
            }
        }
    }
    let sa = sphere_s(a, r, o, u);
    if (sa >= 0.0 && sa < best) {
        best = sa;
    }
    let sb = sphere_s(b, r, o, u);
    if (sb >= 0.0 && sb < best) {
        best = sb;
    }
    if (best >= BIG) {
        return miss();
    }
    let p = o + u * best;
    var t = 0.0;
    if (baba > 1e-12) {
        t = clamp(dot(p - a, ba) / baba, 0.0, 1.0);
    }
    return Hit(best, p - (a + ba * t));
}

fn cylinder_hit(base: vec3<f32>, r: f32, h: f32, o: vec3<f32>, u: vec3<f32>) -> Hit {
    let ox = o.x - base.x;
    let oy = o.y - base.y;
    let a = u.x * u.x + u.y * u.y;
    var s0 = -BIG;
    var s1 = BIG;
    if (a > 1e-9) {
        let b = ox * u.x + oy * u.y;
        let c = ox * ox + oy * oy - r * r;
        let disc = b * b - a * c;
        if (disc < 0.0) {
            return miss();
        }
        let q = sqrt(disc);
        s0 = (-b - q) / a;
        s1 = (-b + q) / a;
    } else if (ox * ox + oy * oy > r * r) {
        return miss();
    }
    var z0 = -BIG;
    var z1 = BIG;
    if (abs(u.z) > 1e-9) {
        let lo = (base.z - o.z) / u.z;
        let hi = (base.z + h - o.z) / u.z;
        z0 = min(lo, hi);
        z1 = max(lo, hi);
    } else if (o.z < base.z || o.z > base.z + h) {
        return miss();
    }
    let enter = max(s0, z0);
    let exit = min(s1, z1);
    if (enter > exit || enter < 0.0) {
        return miss();
    }
    let p = o + u * enter;
    if (s0 >= z0) {
        return Hit(enter, vec3<f32>(p.x - base.x, p.y - base.y, 0.0));
    }
    return Hit(enter, vec3<f32>(0.0, 0.0, -sign(u.z)));
}

// Rounds half away from zero, as Rust's f32::round does.
fn round_away(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * floor(abs(v) + vec3<f32>(0.5));
}

struct FsOut {
    // The pixel's colour (straight alpha, unshaded).
    @location(0) color: vec4<f32>,
    // Depth bits, the normal packed as three signed bytes, the paint code, and 1 where drawn.
    @location(1) surface: vec4<u32>,
    @builtin(frag_depth) depth: f32,
}

// An upright sprite as the CPU draws it (frame.rs `hit`): the texel under the pixel, a hole
// under alpha 128, and depth rising row by row above the feet.
fn sprite(in: VsOut) -> FsOut {
    let px = vec2<i32>(floor(in.clip.xy));
    let t = px - vec2<i32>(in.p0.xy);
    let c = textureLoad(atlas, vec2<i32>(in.p0.zw) + t, 0).x;
    if ((c >> 24u) < 128u) {
        discard;
    }
    let up = f32(max(i32(in.p1.z) - px.y, 0));
    let d = in.p1.w + in.p2.w * up;
    let q = vec3<i32>(round_away(clamp(in.p2.xyz, vec3<f32>(-1.0), vec3<f32>(1.0)) * 127.0));
    let packed = (u32(q.x) & 0xffu) | ((u32(q.y) & 0xffu) << 8u) | ((u32(q.z) & 0xffu) << 16u);
    var out: FsOut;
    out.color = vec4<f32>(unpack4x8unorm(c).rgb, 1.0);
    out.surface = vec4<u32>(bitcast<u32>(d), packed, FLAT_PAINT, 1u);
    out.depth = clamp((d - g.canvas.z) * g.canvas.w, 0.0, 1.0);
    return out;
}

@fragment
fn fs(in: VsOut) -> FsOut {
    return prim(in);
}

// The primitive's surface under the pixel, or a discard where its ray misses: `fs`'s body,
// which the layered entries (layered.wgsl, ISO-23) share.
fn prim(in: VsOut) -> FsOut {
    if (in.info.x == KIND_SPRITE) {
        return sprite(in);
    }
    let toward = g.toward.xyz;
    let down = -toward;
    let top = in.extra.x;
    let gp = ground(in.clip.xy);
    let start = top - depth_of(gp);
    let o = gp + toward * start;
    var hit = miss();
    switch in.info.x {
        case KIND_PLANES: {
            let planes = array<vec4<f32>, 6>(in.p0, in.p1, in.p2, in.p3, in.p4, in.p5);
            hit = planes_hit(planes, in.info.y, o, down);
        }
        case KIND_SPHERE: {
            let s = sphere_s(in.p0.xyz, in.p0.w, o, down);
            if (s >= 0.0) {
                hit = Hit(s, ((o + down * s) - in.p0.xyz) * (1.0 / in.p0.w));
            }
        }
        case KIND_CAPSULE: {
            hit = capsule_hit(in.p0.xyz, in.p1.xyz, in.p0.w, o, down);
        }
        case KIND_CYLINDER: {
            hit = cylinder_hit(in.p0.xyz, in.p0.w, in.p1.x, o, down);
        }
        default: {}
    }
    if (hit.s < 0.0) {
        discard;
    }
    let d = top - hit.s;
    let len = length(hit.n);
    var n = vec3<f32>(0.0);
    if (len > 0.0) {
        n = hit.n * (1.0 / len);
    }
    let q = vec3<i32>(round_away(clamp(n, vec3<f32>(-1.0), vec3<f32>(1.0)) * 127.0));
    let packed = (u32(q.x) & 0xffu) | ((u32(q.y) & 0xffu) << 8u) | ((u32(q.z) & 0xffu) << 16u);
    // Upright faces take the side paint when the draw has one (ISO-15).
    var code = in.info.z;
    var color = in.info.w;
    if (in.side.z != 0u && abs(n.z) < 1e-3) {
        code = in.side.x;
        color = in.side.y;
    }
    var out: FsOut;
    out.color = unpack4x8unorm(color);
    out.surface = vec4<u32>(bitcast<u32>(d), packed, code, 1u);
    out.depth = clamp((d - g.canvas.z) * g.canvas.w, 0.0, 1.0);
    return out;
}
