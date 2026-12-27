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
    // the sun view's width and height (0 when there is none), the sun's slope bias as f32 bits
    // (ISO-40), 0
    sun_size: vec4<u32>,
    // the unit direction toward the sun, the ambient level clamped to 0..1
    light: vec4<f32>,
    // the occlusion radius in pixels (at least 1), the Bayer origin x, y, 0
    ints: vec4<i32>,
    // the occlusion range in metres (above 0), the edge threshold in metres, the scene's dither
    // amount (0 to 1, ISO-26), the ground's slope a row for the edges (ISO-33)
    misc: vec4<f32>,
    // the outline and rim colours as RGBA8 (red in the low byte), the edge flags (1 skips
    // ground, ISO-33), the rim's target colour as RGBA8 (ISO-33)
    edge: vec4<u32>,
    // the shadow receivers (0 all, 1 ground, 2 paints), 1 to keep marks, the paint count, 0
    receive: vec4<u32>,
    // the lights' ambient colour, 0
    ambient: vec4<f32>,
    // the point light count, the bands, the grade's kept paint count (ISO-35), 0
    lights: vec4<u32>,
    // the shadow tint of flat texels (ISO-30), then 1 when the sun has a tint
    tint_flat: vec4<f32>,
    // the shadow tint of ramp texels (ISO-30), then 1 when the tint has one
    tint_ramps: vec4<f32>,
    // the contact mark count (ISO-31), 0, 0, 0
    contact: vec4<u32>,
    // EdgeStyle::outline_tint (ISO-33), 0
    outline_tint: vec4<f32>,
    // EdgeStyle::behind_tint (ISO-33), 0
    behind_tint: vec4<f32>,
    // EdgeStyle::rim_mix (ISO-33), 0
    rim_mix: vec4<f32>,
    // the scene grade's mul (ISO-35), then 1 when there is a grade
    grade_mul: vec4<f32>,
    // the scene grade's add in bytes (ISO-35), 0
    grade_add: vec4<f32>,
    // the shadow tint of ground texels (ISO-43), then 1 when the tint has one
    tint_ground: vec4<f32>,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var surface: texture_2d<u32>;
@group(0) @binding(2) var sun_surface: texture_2d<u32>;
@group(0) @binding(3) var light_tex: texture_2d<f32>;
// Per ramp 25 words: the step count, up to 16 steps as RGBA8, then the grain: 1 when the ramp
// has one, the cell's sides and the strength as f32 bits, and the noise key's low and high words;
// then the finish (ISO-26): the ramp's own dither amount as f32 bits (NO_DITHER for none) and its
// lowest step; then (ISO-32) flags (GLOSS, BOUNCE), the gloss level as f32 bits and its colour,
// and the bounce's floor and growth as f32 bits. 30 words in all.
@group(0) @binding(4) var<storage, read> ramps: array<u32>;
// The paint codes a shadow pass marks (ShadowReceivers::Paints).
@group(0) @binding(5) var<storage, read> receivers: array<u32>;
// Per point light 8 f32s: the position, the radius, the inner share and the colour.
@group(0) @binding(6) var<storage, read> point_lights: array<f32>;
// The colour the light pass multiplies, or the shade pass tints (ISO-30), copied aside.
@group(0) @binding(7) var color_src: texture_2d<f32>;
// Per contact mark (ISO-31) 8 f32s: the base, the half extents and the tint.
@group(0) @binding(9) var<storage, read> contacts: array<f32>;
// The paint codes the scene grade keeps (ISO-35).
@group(0) @binding(10) var<storage, read> kept: array<u32>;

const RAMP_WORDS: u32 = 30u;
const GRAIN: u32 = 17u;
const OWN_DITHER: u32 = 23u;
const LOWEST: u32 = 24u;
const FINISH: u32 = 25u;
const GLOSS: u32 = 1u;
const BOUNCE: u32 = 2u;
const NO_DITHER: u32 = 0xffffffffu;
const DRAWN: u32 = 1u;
// Texel::GROUND, in the surface's fourth word above bit 8.
const GROUND: u32 = 0x200u;
// shade.rs GROUND_NORMAL_Z (ISO-43): the least normal z, in 127ths, that faces up.
const GROUND_NORMAL_Z: i32 = 115;
const FLAG_DITHER: u32 = 1u;
const RAMP_PAINT: u32 = 2u;
// shade.rs MAX_SLOPE (ISO-40).
const MAX_SLOPE: f32 = 8.0;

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
    return vec4<f32>(select(0.0, 1.0, blocked(q, s)), 0.0, 0.0, 0.0);
}

// Whether the sun view has a caster nearer the sun than the drawn pixel q (SunView::blocks).
fn blocked(q: vec2<i32>, s: vec4<u32>) -> bool {
    if (p.sun_size.x == 0u) {
        return false;
    }
    let w = world_at(q, s);
    let cy = p.sun_basis.x;
    let sn = p.sun_basis.y;
    let u = cy * w.x - sn * w.y;
    let v = sn * w.x + cy * w.y;
    let sx = floor(p.sun_view.y + u * p.sun_view.x);
    let sy = floor(p.sun_view.z + (v * p.sun_basis.w - w.z * p.sun_basis.z) * p.sun_view.x);
    if (sx < 0.0 || sy < 0.0 || sx >= f32(p.sun_size.x) || sy >= f32(p.sun_size.y)) {
        return false;
    }
    let b = textureLoad(sun_surface, vec2<i32>(i32(sx), i32(sy)), 0);
    let sun_depth = v * p.sun_basis.z + w.z * p.sun_basis.w;
    return b.w != 0u && depth_bits(b) > sun_depth + shadow_bias(normal_of(b));
}

// passes.rs shadow_bias (ISO-40): two sun texels, plus the slope bias times tan θ (capped at
// MAX_SLOPE) texels, θ between the blocker's normal and the sun view's direction.
fn shadow_bias(n: vec3<f32>) -> f32 {
    let k = bitcast<f32>(p.sun_size.z);
    var bias = p.sun_view.w;
    if (k > 0.0) {
        bias = bias + k * slope_tan(n) / p.sun_view.x;
    }
    return bias;
}

// passes.rs slope_tan, toward the sun as IsoBasis::toward_camera gives it from the sun view.
fn slope_tan(n: vec3<f32>) -> f32 {
    if (all(n == vec3<f32>(0.0))) {
        return 0.0;
    }
    let cp = p.sun_basis.z;
    let d = vec3<f32>(p.sun_basis.y * cp, p.sun_basis.x * cp, p.sun_basis.w);
    let c = dot(n, d);
    if (!(c > 0.0)) {
        return MAX_SLOPE;
    }
    return min(length(cross(n, d)) / c, MAX_SLOPE);
}

// --- Shadows on chosen receivers (IsoFrame::shadows_with, ISO-13 from ISO-15) ---

// ShadowReceivers::receives for a drawn texel.
fn receives(s: vec4<u32>) -> bool {
    // Not a `switch` that returns from a loop inside it: Direct3D 12's D3DCompile then says that
    // not every path returns.
    if (p.receive.x == 0u) {
        return true;
    }
    if (p.receive.x == 1u) {
        return (s.w & GROUND) != 0u;
    }
    for (var i = 0u; i < p.receive.z; i++) {
        if (receivers[i] == s.z) {
            return true;
        }
    }
    return false;
}

@fragment
fn fs_shadow_with(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    let keep = p.receive.y != 0u;
    if ((s.w & DRAWN) == 0u) {
        discard;
    }
    if (receives(s)) {
        let b = blocked(q, s);
        // Keeping, a mark already there stays and the pass only adds.
        if (keep && !b) {
            discard;
        }
        return vec4<f32>(select(0.0, 1.0, b), 0.0, 0.0, 0.0);
    }
    if (keep) {
        discard;
    }
    return vec4<f32>(0.0);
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

// A colour times a per-channel factor, as shade.rs `tinted` (ISO-30).
fn tinted(c: vec4<f32>, m: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(scaled(c.x, m.x), scaled(c.y, m.y), scaled(c.z, m.z), c.w);
}

// passes.rs contact_tint (ISO-31): the tint of the first contact mark covering the drawn
// pixel q, in xyz, w 1 when one does.
fn contact_at(q: vec2<i32>, s: vec4<u32>) -> vec4<f32> {
    if (p.contact.x == 0u) {
        return vec4<f32>(0.0);
    }
    let n = normal_of(s);
    if (n.z < 0.7 * length(n)) {
        return vec4<f32>(0.0);
    }
    let w = world_at(q, s);
    for (var i = 0u; i < p.contact.x; i++) {
        let b = i * 8u;
        let half = vec2<f32>(contacts[b + 3u], contacts[b + 4u]);
        if (!(half.x > 0.0 && half.y > 0.0)) {
            continue;
        }
        if (abs(w.z - contacts[b + 2u]) > 1.0 / p.view.x) {
            continue;
        }
        let u = (w.x - contacts[b]) / half.x;
        let v = (w.y - contacts[b + 1u]) / half.y;
        if (u * u + v * v <= 1.0) {
            return vec4<f32>(contacts[b + 5u], contacts[b + 6u], contacts[b + 7u], 1.0);
        }
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_shade(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u || s.z == 0u) {
        discard;
    }
    let lt = textureLoad(light_tex, q, 0);
    let shadowed = lt.x >= 0.5;
    // A contact mark's tint wins over the shadow's, and never stacks with it (ISO-31).
    let contact = contact_at(q, s);
    let in_contact = contact.w != 0.0;
    let lit = !shadowed && !in_contact;
    // ShadowTint::is_ground (ISO-43): the ground pass drew it or its normal faces up.
    let ground_tint = p.tint_ground.w != 0.0
        && ((s.w & GROUND) != 0u || extractBits(i32(s.y), 16u, 8u) >= GROUND_NORMAL_Z);
    if (s.z < RAMP_PAINT) {
        // A flat texel keeps its colour, but in shadow under a tint (ISO-30) or in a contact
        // mark.
        if (in_contact) {
            return tinted(textureLoad(color_src, q, 0), contact.xyz);
        }
        if (!shadowed || p.tint_flat.w == 0.0) {
            discard;
        }
        if (ground_tint) {
            return tinted(textureLoad(color_src, q, 0), p.tint_ground.xyz);
        }
        return tinted(textureLoad(color_src, q, 0), p.tint_flat.xyz);
    }
    let id = s.z - RAMP_PAINT;
    if (id >= p.canvas.z) {
        return vec4<f32>(1.0, 0.0, 1.0, 1.0);
    }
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
    if (ramps[base + GRAIN] != 0u) {
        let steps = grain_offset(base + GRAIN, world_at(q, s), normal_of(s));
        let span = f32(max(n, 2u) - 1u);
        // A non-finite offset moves nothing, as on the CPU.
        if (steps - steps == 0.0) {
            level = level + steps / span;
        }
    }
    // Bounce and gloss (ISO-32).
    let finish = ramps[base + FINISH];
    let nz = normal_of(s).z;
    if ((finish & BOUNCE) != 0u && nz < 0.0) {
        let floor_level = bitcast<f32>(ramps[base + FINISH + 3u])
            + bitcast<f32>(ramps[base + FINISH + 4u]) * -nz;
        level = max(level, floor_level);
    }
    if ((finish & GLOSS) != 0u && lit && level > bitcast<f32>(ramps[base + FINISH + 1u])) {
        return unpack4x8unorm(ramps[base + FINISH + 2u]);
    }
    let f = clamp(level, 0.0, 1.0) * f32(n - 1u);
    let lo = floor(f);
    var step = 0u;
    // dither_threshold (ISO-26): the ramp's own amount wins over the scene's; 0 rounds.
    var amount = p.misc.z;
    let own = ramps[base + OWN_DITHER];
    if (own != NO_DITHER) {
        amount = bitcast<f32>(own);
    }
    if ((p.canvas.w & FLAG_DITHER) != 0u && amount > 0.0) {
        var th = bayer(q);
        if (amount < 1.0) {
            th = 0.5 + (th - 0.5) * amount;
        }
        step = u32(lo) + select(0u, 1u, f - lo > th);
    } else {
        // Round half away from zero; f is never negative.
        step = u32(floor(f + 0.5));
    }
    step = clamp(step, ramps[base + LOWEST], n - 1u);
    let c = unpack4x8unorm(ramps[base + 1u + step]);
    if (in_contact) {
        return tinted(c, contact.xyz);
    }
    if (shadowed && ground_tint) {
        return tinted(c, p.tint_ground.xyz);
    }
    if (shadowed && p.tint_ramps.w != 0.0) {
        return tinted(c, p.tint_ramps.xyz);
    }
    return c;
}

// --- Grain (Grain::offset, ISO-13 from ISO-18) ---
//
// euc_math::Noise::value2 over 64-bit hashes, here as pairs of u32s (low, high): WGSL has no
// u64. The hash is exact; the blend is float, as on the CPU.

// a * b as 64 bits.
fn mul32(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    return vec2<u32>((p00 & 0xffffu) | (mid << 16u), p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u));
}

// a * b wrapping at 64 bits.
fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = mul32(a.x, b.x);
    return vec2<u32>(lo.x, lo.y + a.x * b.y + a.y * b.x);
}

// a >> n for 0 < n < 32.
fn shr64(a: vec2<u32>, n: u32) -> vec2<u32> {
    return vec2<u32>((a.x >> n) | (a.y << (32u - n)), a.y >> n);
}

// euc_math::mix64 (SplitMix64's finaliser).
fn mix64(z0: vec2<u32>) -> vec2<u32> {
    var z = mul64(z0 ^ shr64(z0, 30u), vec2<u32>(0x1ce4e5b9u, 0xbf58476du));
    z = mul64(z ^ shr64(z, 27u), vec2<u32>(0x133111ebu, 0x94d049bbu));
    return z ^ shr64(z, 31u);
}

// Noise::hash2's value at a lattice point, in -1..1.
fn lattice(key: vec2<u32>, x: i32, y: i32) -> f32 {
    let hx = mul64(vec2<u32>(u32(x), 0u), vec2<u32>(0x7f4a7c15u, 0x9e3779b9u));
    let hy = mul64(vec2<u32>(u32(y), 0u), vec2<u32>(0x27d4eb4fu, 0xc2b2ae3du));
    let h = mix64(key ^ hx ^ hy);
    // h >> 40, 24 bits.
    return f32(h.y >> 8u) / 8388608.0 - 1.0;
}

fn fade(t: f32) -> f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

// Noise::value2.
fn value2(key: vec2<u32>, q: vec2<f32>) -> f32 {
    let f = floor(q);
    let c = vec2<i32>(f);
    let t = q - f;
    let u = fade(t.x);
    let v = fade(t.y);
    let bottom = lerp(lattice(key, c.x, c.y), lattice(key, c.x + 1, c.y), u);
    let top = lerp(lattice(key, c.x, c.y + 1), lattice(key, c.x + 1, c.y + 1), u);
    return clamp(lerp(bottom, top, v), -1.0, 1.0);
}

// Vec3::normalize_or_zero.
fn unit_or_zero(v: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if (len > 1.1920929e-7) {
        return v / len;
    }
    return vec3<f32>(0.0);
}

// Grain::offset of the grain record at word g, at world point pt with normal n, in steps.
fn grain_offset(g: u32, pt: vec3<f32>, n: vec3<f32>) -> f32 {
    let cell = vec2<f32>(bitcast<f32>(ramps[g + 1u]), bitcast<f32>(ramps[g + 2u]));
    let strength = bitcast<f32>(ramps[g + 3u]);
    let key = vec2<u32>(ramps[g + 4u], ramps[g + 5u]);
    // Along the face: z × n; up it: n × along.
    var along = unit_or_zero(vec3<f32>(-n.y, n.x, 0.0));
    if (all(along == vec3<f32>(0.0))) {
        along = vec3<f32>(1.0, 0.0, 0.0);
    }
    var up = unit_or_zero(cross(n, along));
    if (all(up == vec3<f32>(0.0))) {
        up = vec3<f32>(0.0, 1.0, 0.0);
    }
    let q = vec2<f32>(dot(pt, along) / cell.x, dot(pt, up) / cell.y);
    return value2(key, q) * strength;
}

// --- Darkness and pools of light (IsoFrame::light, ISO-13 from ISO-14) ---

// PointLight::strength of light i at world point pt.
fn strength(i: u32, pt: vec3<f32>) -> f32 {
    let b = i * 8u;
    let pos = vec3<f32>(point_lights[b], point_lights[b + 1u], point_lights[b + 2u]);
    let radius = point_lights[b + 3u];
    if (!(radius > 0.0)) {
        return 0.0;
    }
    let d = length(pt - pos);
    let inner = clamp(point_lights[b + 4u], 0.0, 1.0) * radius;
    if (d <= inner) {
        return 1.0;
    }
    let t = clamp((radius - d) / max(radius - inner, 1e-6), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// A colour byte times k, rounded half away from zero and clamped (light.rs `scale`).
fn scaled(v: f32, k: f32) -> f32 {
    let byte = floor(v * 255.0 + 0.5);
    return clamp(floor(byte * k + 0.5), 0.0, 255.0) / 255.0;
}

@fragment
fn fs_lights(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if ((s.w & DRAWN) == 0u) {
        discard;
    }
    let pt = world_at(q, s);
    var m = p.ambient.xyz;
    let bands = f32(p.lights.y);
    var strongest = 0.0;
    for (var i = 0u; i < p.lights.x; i++) {
        var k = strength(i, pt);
        if (k <= 0.0) {
            continue;
        }
        if (p.lights.y > 0u) {
            let f = k * bands;
            let lo = floor(f);
            k = min((lo + select(0.0, 1.0, f - lo > bayer(q))) / bands, 1.0);
        }
        strongest = max(strongest, k);
        let b = i * 8u;
        let c = vec3<f32>(point_lights[b + 5u], point_lights[b + 6u], point_lights[b + 7u]);
        m = max(m, c * k);
    }
    let c = textureLoad(color_src, q, 0);
    if (graded(s.z)) {
        return vec4<f32>(
            grade(c.x, m.x, 0u, strongest),
            grade(c.y, m.y, 1u, strongest),
            grade(c.z, m.z, 2u, strongest),
            c.w,
        );
    }
    return vec4<f32>(scaled(c.x, m.x), scaled(c.y, m.y), scaled(c.z, m.z), c.w);
}

// Whether the scene grade applies to a pixel painted with `code` (ISO-35).
fn graded(code: u32) -> bool {
    if (p.grade_mul.w == 0.0) {
        return false;
    }
    for (var i = 0u; i < p.lights.z; i++) {
        if (kept[i] == code) {
            return false;
        }
    }
    return true;
}

// light.rs SceneGrade::channel then rounding: a colour byte lit by k, graded on channel i,
// faded by the strongest pool's strength s.
fn grade(v: f32, k: f32, i: u32, s: f32) -> f32 {
    let byte = floor(v * 255.0 + 0.5);
    let mul = p.grade_mul[i];
    let g = byte * k * (mul + (1.0 - mul) * s) + p.grade_add[i] * (1.0 - s);
    return clamp(floor(g + 0.5), 0.0, 255.0) / 255.0;
}

// --- Edges (IsoFrame::edges) ---

const EDGE_SKIP_GROUND: u32 = 1u;
const KIND_EMPTY: u32 = 0u;
const KIND_GROUND: u32 = 1u;
const KIND_OBJECT: u32 = 2u;

// A neighbour of an edge pixel: the depth jump to it with the ground's slope removed (passes.rs
// edges), and whether it is empty (or outside), ground or an object.
struct Neighbour {
    jump: f32,
    kind: u32,
}

// The neighbour at q of a pixel at depth d; `slope` is the ground's own jump to it.
fn neighbour(d: f32, q: vec2<i32>, slope: f32) -> Neighbour {
    if (!inside(q)) {
        return Neighbour(0.0, KIND_EMPTY);
    }
    let s = textureLoad(surface, q, 0);
    if (s.w == 0u) {
        return Neighbour(0.0, KIND_EMPTY);
    }
    return Neighbour(d - depth_bits(s) - slope, select(KIND_OBJECT, KIND_GROUND, (s.w & GROUND) != 0u));
}

// Whether a neighbour is farther than the threshold, an empty one always.
fn is_far(n: Neighbour) -> bool {
    return n.kind == KIND_EMPTY || n.jump > p.misc.y;
}

// The four neighbours up, left, right and down of the drawn pixel q.
fn neighbours(q: vec2<i32>, s: vec4<u32>) -> array<Neighbour, 4> {
    let d = depth_bits(s);
    let g = p.misc.w;
    return array<Neighbour, 4>(
        neighbour(d, q + vec2<i32>(0, -1), g),
        neighbour(d, q + vec2<i32>(-1, 0), 0.0),
        neighbour(d, q + vec2<i32>(1, 0), 0.0),
        neighbour(d, q + vec2<i32>(0, 1), -g),
    );
}

// Whether the pass leaves pixel q alone: empty, or ground with skip_ground (ISO-33).
fn edge_skips(s: vec4<u32>) -> bool {
    return s.w == 0u || ((p.edge.z & EDGE_SKIP_GROUND) != 0u && (s.w & GROUND) != 0u);
}

@fragment
fn fs_edges(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (edge_skips(s)) {
        discard;
    }
    let n = neighbours(q, s);
    let rim = is_far(n[0]);
    let outline = is_far(n[1]) || is_far(n[2]) || is_far(n[3]);
    if (!rim && !outline) {
        discard;
    }
    return unpack4x8unorm(select(p.edge.x, p.edge.y, rim));
}

// A colour byte mixed toward `toward` by m, rounded half away from zero and clamped (passes.rs
// `mixed`).
fn mixed_byte(v: f32, toward: f32, m: f32) -> f32 {
    let a = floor(v * 255.0 + 0.5);
    let b = floor(toward * 255.0 + 0.5);
    return clamp(floor(a + (b - a) * m + 0.5), 0.0, 255.0) / 255.0;
}

// EdgeMode::Tint (ISO-33): the pixel's own colour, from a copy, outlined, behind or rimmed.
@fragment
fn fs_edges_tint(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pixel(pos);
    let s = textureLoad(surface, q, 0);
    if (edge_skips(s)) {
        discard;
    }
    let n = neighbours(q, s);
    var open = false;
    var behind = false;
    for (var k = 0u; k < 4u; k++) {
        open = open || (is_far(n[k]) && n[k].kind != KIND_OBJECT);
        behind = behind || (n[k].kind == KIND_OBJECT && -n[k].jump > p.misc.y);
    }
    let c = textureLoad(color_src, q, 0);
    if (open) {
        return tinted(c, p.outline_tint.xyz);
    }
    if (behind) {
        return tinted(c, p.behind_tint.xyz);
    }
    let rim = (n[0].kind == KIND_OBJECT && is_far(n[0])) || (n[1].kind == KIND_OBJECT && is_far(n[1]));
    if (!rim) {
        discard;
    }
    let t = unpack4x8unorm(p.edge.w);
    let m = p.rim_mix.xyz;
    return vec4<f32>(mixed_byte(c.x, t.x, m.x), mixed_byte(c.y, t.y, m.y), mixed_byte(c.z, t.z, m.z), c.w);
}
