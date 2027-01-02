//! WGSL sources. [`VIEW_WGSL`] and [`SCENE_WGSL`] are preludes any feature can prepend to its own
//! shaders to read the view uniforms (group 0) and the GPU scene (group 1).

/// A draw entry's flag for an instance in its impostor cross-fade band (GEOM-25): the entry is
/// `slot | fade << 24 | lod << 28 | DRAW_FADE`, where it is otherwise `slot | lod << 28`.
/// [`SCENE_WGSL`]'s `draw_slot`, `draw_lod` and `draw_fade` read both.
pub const DRAW_FADE: u32 = 0x8000_0000;
/// The largest slot a fading draw entry holds; an instance past it switches without fading.
pub const DRAW_FADE_MAX_SLOT: u32 = (1 << 24) - 1;

/// A draw entry: `slot` at `lod` (0..=7), with `fade` (the impostor's share in sixteenths,
/// 1..=15) for an instance in its cross-fade band, or 0. `None` when the values do not fit.
pub fn draw_entry(slot: u32, lod: u32, fade: u32) -> Option<u32> {
    match fade {
        0 if slot <= 0x0fff_ffff && lod <= 7 => Some(slot | lod << 28),
        1..=15 if slot <= DRAW_FADE_MAX_SLOT && lod <= 7 => {
            Some(slot | fade << 24 | lod << 28 | DRAW_FADE)
        }
        _ => None,
    }
}

/// The CPU twins of [`SCENE_WGSL`]'s `draw_slot`, `draw_lod` and `draw_fade`.
pub fn decode_draw_entry(entry: u32) -> (u32, u32, u32) {
    let fading = entry & DRAW_FADE != 0;
    let slot = if fading {
        entry & DRAW_FADE_MAX_SLOT
    } else {
        entry & 0x0fff_ffff
    };
    let fade = if fading { (entry >> 24) & 15 } else { 0 };
    (slot, (entry >> 28) & 7, fade)
}

/// Group 0: the view uniform block ([`crate::ViewUniforms`]).
pub const VIEW_WGSL: &str = r#"
struct ViewUniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    view_m: mat4x4<f32>,
    proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    viewport: vec4<f32>,
    params: vec4<f32>,
    jitter: vec4<f32>,
    info: vec4<u32>,
    planes: array<vec4<f32>, 6>,
    // (output width, output height, render / output per axis)
    output: vec4<f32>,
    // (allocation width, allocation height, render / allocation per axis): render-size textures
    // are allocated at the allocation size and drawn in the top-left render rectangle, so a
    // render-rectangle UV is `uv * alloc.zw` in the texture (POST-18)
    alloc: vec4<f32>,
    // last frame's render size and its reciprocal, for reading render-size histories
    prev_viewport: vec4<f32>,
    // Fading by view (REND-59): (gone m, solid m, sight targets, sight amount); a solid distance
    // of 0 is no near fade
    fade: vec4<f32>,
    // (radius m, feather m, clear m, 0) of the sight fade
    fade_sight: vec4<f32>,
    // each sight target relative to the scene origin
    sight_targets: array<vec4<f32>, 4>,
};
@group(0) @binding(0) var<uniform> u_view: ViewUniforms;

// How far the lens shift moves the picture, in normalised device coordinates: `View::lens_ndc`.
fn view_lens() -> vec2<f32> {
    return unpack2x16snorm(u_view.info.w);
}

// `q` in view space, moved so that a projection without the lens shift lands it where the view's
// own does.
fn view_centred(q: vec3<f32>) -> vec3<f32> {
    let depth = select(1.0, -q.z, u_view.camera_pos.w != 0.0);
    return vec3<f32>(q.xy + view_lens() * depth / vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]), q.z);
}

// `FLAG_NEAR_FADE` and `FLAG_SIGHT_FADE`, in `instance_info.z`.
const INSTANCE_NEAR_FADE: u32 = 16u;
const INSTANCE_SIGHT_FADE: u32 = 32u;
const VIEW_FADE_MIN_RAMP_M: f32 = 1e-4;

// True when this view fades anything, so the others need not read an instance's flags.
fn view_fades() -> bool {
    return u_view.fade.y > 0.0 || u_view.fade.z > 0.0;
}

// The share of its pixels an instance with `flags` loses at the fragment whose
// @builtin(position) is `frag`: `ViewFade::share`.
fn view_fade_share(frag: vec4<f32>, flags: u32) -> f32 {
    let perspective = u_view.camera_pos.w != 0.0;
    let near = (flags & INSTANCE_NEAR_FADE) != 0u && u_view.fade.y > 0.0 && perspective;
    let sight = (flags & INSTANCE_SIGHT_FADE) != 0u && u_view.fade.z > 0.0;
    if (!near && !sight) {
        return 0.0;
    }
    let ndc = vec2<f32>(frag.x * u_view.viewport.z * 2.0 - 1.0, 1.0 - frag.y * u_view.viewport.w * 2.0);
    let h = u_view.inv_view_proj * vec4<f32>(ndc, frag.z, 1.0);
    let eye = u_view.camera_pos.xyz;
    let p = h.xyz / h.w - eye;
    var share = 0.0;
    if (near) {
        let ramp = max(u_view.fade.y - u_view.fade.x, VIEW_FADE_MIN_RAMP_M);
        share = clamp((u_view.fade.y - length(p)) / ramp, 0.0, 1.0);
    }
    if (sight) {
        let radius = u_view.fade_sight.x;
        let ramp = max(u_view.fade_sight.y, VIEW_FADE_MIN_RAMP_M);
        let clear = u_view.fade_sight.z;
        let forward = -vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
        for (var i = 0u; i < min(u32(u_view.fade.z), 4u); i = i + 1u) {
            let t = u_view.sight_targets[i].xyz - eye;
            // Metres before the target along the view, and how far from it the pixel's ray
            // passes.
            var before = 0.0;
            var miss = 0.0;
            if (perspective) {
                let reach = max(length(t), VIEW_FADE_MIN_RAMP_M);
                let depth = dot(p, t) / reach;
                if (depth <= 0.0) {
                    continue;
                }
                before = reach - depth;
                miss = length(p * (reach / depth) - t);
            } else {
                before = dot(t - p, forward);
                miss = length(t - p - forward * before);
            }
            let front = clamp((before - clear) / ramp, 0.0, 1.0);
            let inside = 1.0 - clamp((miss - radius) / ramp, 0.0, 1.0);
            share = max(share, u_view.fade.w * front * inside);
        }
    }
    return share;
}

// True when the fragment is one the instance loses. The pattern moves every frame only while
// the view is jittered, so temporal anti-aliasing blends it; without that it holds still, as
// dots.
fn view_faded_out(frag: vec4<f32>, flags: u32) -> bool {
    let share = view_fade_share(frag, flags);
    if (share <= 0.0) {
        return false;
    }
    let moving = u_view.jitter.x != 0.0 || u_view.jitter.y != 0.0;
    let p = floor(frag.xy) + select(0.0, 5.588238 * (u_view.params.w % 64.0), moving);
    let threshold = fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
    return threshold < share;
}

// The texel of a pixel position in a render-size texture, clamped to the render rectangle.
fn render_texel(px: vec2<f32>) -> vec2<i32> {
    return clamp(vec2<i32>(floor(px)), vec2<i32>(0), vec2<i32>(u_view.viewport.xy) - vec2<i32>(1));
}

// The texel of last frame's render-rectangle UV `uv` in a render-size history, clamped to last
// frame's rectangle.
fn prev_render_texel(uv: vec2<f32>) -> vec2<i32> {
    let size = u_view.prev_viewport.xy;
    return clamp(vec2<i32>(floor(uv * size)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
}

// A render-rectangle UV as a UV of a render-size texture, kept half a texel inside the
// rectangle so a bilinear read never blends in texels past it.
fn render_uv(uv: vec2<f32>) -> vec2<f32> {
    let half = 0.5 * u_view.viewport.zw;
    return clamp(uv, half, vec2<f32>(1.0) - half) * u_view.alloc.zw;
}

// The same for last frame's rectangle in a render-size history.
fn prev_render_uv(uv: vec2<f32>) -> vec2<f32> {
    let half = 0.5 * u_view.prev_viewport.zw;
    return clamp(uv, half, vec2<f32>(1.0) - half) * u_view.prev_viewport.xy / u_view.alloc.xy;
}
"#;

/// Reads the flags kept for the game (REND-69). Include it after [`SCENE_WGSL`], in which it is not:
/// that text is in every material's module, and a change to it means cooking them all again.
pub const USER_FLAGS_WGSL: &str = r#"
// `FLAG_USER_0` to `FLAG_USER_2`: the flags kept for the game, on instances and materials alike.
const INSTANCE_USER_0: u32 = 512u;
const INSTANCE_USER_1: u32 = 1024u;
const INSTANCE_USER_2: u32 = 2048u;

// The game's flags of the instance in `slot`: its own, and those of the material it wears.
fn user_flags(slot: u32) -> u32 {
    let flags = instance_flags(slot) | material_flags(instance_material(slot));
    return flags & (INSTANCE_USER_0 | INSTANCE_USER_1 | INSTANCE_USER_2);
}
"#;

/// Group 1: the GPU scene ([`crate::scene`]), plus helpers for transforms and skinning.
pub const SCENE_WGSL: &str = r#"
struct GeometryEntry {
    header: vec4<u32>,
    lods: array<vec4<u32>, 4>,
    errors: vec4<f32>,
    sphere: vec4<f32>,
};
struct Material {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    params: vec4<f32>,
};
// The per-instance data is private to this prelude: shaders read an instance through the
// accessors below (`instance_transform`, `prev_instance_transform`, `instance_sphere`,
// `instance_info` and its fields, `instance_tint`, `instance_emission`) and a joint through
// `scene_palette` and `scene_prev_palette`, never the binding (REND-32). A slot's record is a
// compact static instance's 32 bytes, decoded in place from its cell's entry, or a full
// instance's index into the full instances (REND-34).
//
// `scene_data` packs five tables into one binding, so the scene takes three storage buffers in a
// stage, within WebGPU's eight (REND-48). Its first entry is the header: where the full
// instances, the cells, the palette and last frame's palette start, in entries. The records
// start at entry 1. Every table but the records holds `f32`s, read with `bitcast`.
//
// Record words (two vec4<u32> a slot): a compact instance's are `StaticInstance`'s; a full
// instance's are [index in the full instances, palette or NO_SKIN, flags, 0, geometry, material,
// SCENE_NO_CELL, 0]. Word 6's low 20 bits are the cell, or SCENE_NO_CELL for a full instance.
// A full instance takes nine entries: transform (3 rows), previous transform (3), sphere, tint,
// emission. A static cell takes two: [frame origin from the scene origin, horizontal step],
// [vertical step]. A joint takes three, its affine rows.
@group(1) @binding(0) var<storage, read> scene_data: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> materials: array<Material>;
@group(1) @binding(2) var<storage, read> geometries: array<GeometryEntry>;

fn scene_record(i: u32) -> vec4<u32> {
    return scene_data[1u + i];
}

fn scene_full(i: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(scene_data[scene_data[0].x + i]);
}

fn scene_cell(i: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(scene_data[scene_data[0].y + i]);
}

// Row `i` of the joint palette: joint `j`'s rows are `3j` to `3j + 2`.
fn scene_palette(i: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(scene_data[scene_data[0].z + i]);
}

// Row `i` of last frame's joint palette.
fn scene_prev_palette(i: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(scene_data[scene_data[0].w + i]);
}

const SCENE_NO_CELL: u32 = 0xfffffu;
const SCENE_FULL_STRIDE: u32 = 9u;

// An instance's world-from-model transform relative to the scene origin: three affine rows.
struct InstanceTransform {
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
};

// True when `slot` holds a compact static instance (REND-10), read in place.
fn instance_compact(slot: u32) -> bool {
    return (scene_record(slot * 2u + 1u).z & SCENE_NO_CELL) != SCENE_NO_CELL;
}

fn scene_smallest(q: u32) -> f32 {
    return (f32(q & 0x7fffu) / 32767.0) * (2.0 * 0.70710678) - 0.70710678;
}

// A compact record's transform: the middle of its position's steps in its cell's frame, plus the
// frame's offset from the scene origin; the smallest-three rotation; the uniform scale.
fn static_transform(lo: vec4<u32>, hi: vec4<u32>) -> InstanceTransform {
    let cell = hi.z & SCENE_NO_CELL;
    let frame = scene_cell(cell * 2u);
    let v_step = scene_cell(cell * 2u + 1u).x;
    // The vertical step number is centred on the frame's reference height first, so heights
    // near it keep every bit.
    let y = i32((lo.x >> 24u) | ((lo.y >> 24u) << 8u) | ((lo.w >> 18u) << 16u)) - (1 << 29);
    let local = vec3<f32>(
        (f32(lo.x & 0xffffffu) + 0.5) * frame.w,
        (f32(y) + 0.5) * v_step,
        (f32(lo.y & 0xffffffu) + 0.5) * frame.w,
    );
    let t = frame.xyz + local;
    // Smallest three: the dropped component is the largest and positive.
    let largest = lo.z & 3u;
    let a = scene_smallest(lo.z >> 2u);
    let b = scene_smallest(lo.z >> 17u);
    let c = scene_smallest(lo.w);
    let d = sqrt(max(1.0 - a * a - b * b - c * c, 0.0));
    var q = vec4<f32>(d, a, b, c);
    if (largest == 1u) {
        q = vec4<f32>(a, d, b, c);
    } else if (largest == 2u) {
        q = vec4<f32>(a, b, d, c);
    } else if (largest == 3u) {
        q = vec4<f32>(a, b, c, d);
    }
    q = normalize(q);
    let s = bitcast<f32>(hi.w);
    let x2 = q.x + q.x;
    let y2 = q.y + q.y;
    let z2 = q.z + q.z;
    return InstanceTransform(
        vec4<f32>(s * (1.0 - q.y * y2 - q.z * z2), s * (q.x * y2 - q.w * z2), s * (q.x * z2 + q.w * y2), t.x),
        vec4<f32>(s * (q.x * y2 + q.w * z2), s * (1.0 - q.x * x2 - q.z * z2), s * (q.y * z2 - q.w * x2), t.y),
        vec4<f32>(s * (q.x * z2 - q.w * y2), s * (q.y * z2 + q.w * x2), s * (1.0 - q.x * x2 - q.y * y2), t.z),
    );
}

fn full_rows(slot: u32, first: u32) -> InstanceTransform {
    let at = scene_record(slot * 2u).x * SCENE_FULL_STRIDE + first;
    return InstanceTransform(scene_full(at), scene_full(at + 1u), scene_full(at + 2u));
}

// The transform of the instance in `slot` this frame.
fn instance_transform(slot: u32) -> InstanceTransform {
    let hi = scene_record(slot * 2u + 1u);
    if ((hi.z & SCENE_NO_CELL) != SCENE_NO_CELL) {
        return static_transform(scene_record(slot * 2u), hi);
    }
    return full_rows(slot, 0u);
}

// The transform of the instance in `slot` at the end of the previous frame. A static instance
// never moves: its previous transform is its transform.
fn prev_instance_transform(slot: u32) -> InstanceTransform {
    let hi = scene_record(slot * 2u + 1u);
    if ((hi.z & SCENE_NO_CELL) != SCENE_NO_CELL) {
        return static_transform(scene_record(slot * 2u), hi);
    }
    return full_rows(slot, 3u);
}

// The world bounding sphere of the instance in `slot`: centre from the scene origin, radius.
fn instance_sphere(slot: u32) -> vec4<f32> {
    let hi = scene_record(slot * 2u + 1u);
    if ((hi.z & SCENE_NO_CELL) != SCENE_NO_CELL) {
        let m = static_transform(scene_record(slot * 2u), hi);
        let sphere = geometries[hi.x].sphere;
        let centre = vec4<f32>(sphere.xyz, 1.0);
        return vec4<f32>(dot(m.r0, centre), dot(m.r1, centre), dot(m.r2, centre), sphere.w * bitcast<f32>(hi.w));
    }
    return scene_full(scene_record(slot * 2u).x * SCENE_FULL_STRIDE + 6u);
}

// `[geometry, material, flags, joint palette offset or NO_SKIN]` of the instance in `slot`.
fn instance_info(slot: u32) -> vec4<u32> {
    let lo = scene_record(slot * 2u);
    let hi = scene_record(slot * 2u + 1u);
    let compact = (hi.z & SCENE_NO_CELL) != SCENE_NO_CELL;
    return vec4<u32>(hi.x, hi.y, select(lo.z, hi.z >> 20u, compact), select(lo.y, 0xffffffffu, compact));
}

fn instance_geometry(slot: u32) -> u32 {
    return scene_record(slot * 2u + 1u).x;
}

fn instance_material(slot: u32) -> u32 {
    return scene_record(slot * 2u + 1u).y;
}

// `FLAG_*` bits of the instance in `slot`, `FLAG_MIRRORED` included.
fn instance_flags(slot: u32) -> u32 {
    return instance_info(slot).z;
}

// The first joint of the instance's palette, or NO_SKIN.
fn instance_palette(slot: u32) -> u32 {
    return instance_info(slot).w;
}

// The instance's tint (InstanceOverrides::tint): multiplies the material's base colour and,
// in alpha, a translucent surface's opacity. A static instance has none.
fn instance_tint(slot: u32) -> vec4<f32> {
    if (instance_compact(slot)) {
        return vec4<f32>(1.0);
    }
    return scene_full(scene_record(slot * 2u).x * SCENE_FULL_STRIDE + 7u);
}

// Linear radiance the instance adds to its material's emission.
fn instance_emission(slot: u32) -> vec3<f32> {
    if (instance_compact(slot)) {
        return vec3<f32>(0.0);
    }
    return scene_full(scene_record(slot * 2u).x * SCENE_FULL_STRIDE + 8u).rgb;
}

const NO_SKIN: u32 = 0xffffffffu;
const SLOT_MASK: u32 = 0x0fffffffu;
// A draw entry (`slot | lod << 28`) with this bit set is an instance in its impostor fade band
// (GEOM-25): `slot | fade << 24 | lod << 28 | DRAW_FADE`, a 24-bit slot and the impostor's share
// in sixteenths (1..15). Its mesh keeps the pixels the impostor drops.
const DRAW_FADE: u32 = 0x80000000u;

fn draw_slot(entry: u32) -> u32 {
    return select(entry & SLOT_MASK, entry & 0x00ffffffu, (entry & DRAW_FADE) != 0u);
}

fn draw_lod(entry: u32) -> u32 {
    return (entry >> 28u) & 7u;
}

// The impostor's share of a fading instance's pixels in sixteenths, or 0.
fn draw_fade(entry: u32) -> u32 {
    return select(0u, (entry >> 24u) & 15u, (entry & DRAW_FADE) != 0u);
}

// A screen-door threshold in 0..1 for the pixel, shared by every screen-door fade so the two
// sides of a cross-fade split each pixel between them.
fn screen_door(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

// True when a mesh pixel of an instance fading out at `fade` (`draw_fade`) is the impostor's.
fn mesh_faded_out(pixel: vec2<f32>, fade: u32) -> bool {
    return fade != 0u && screen_door(pixel) < f32(fade) / 16.0;
}
// `MATERIAL_FLAG_FEATURE_DRAWN`, in `Material.params.z` as raw bits.
const MATERIAL_FEATURE_DRAWN: u32 = 1u;
// `MATERIAL_FLAG_RESOLVED` and `MATERIAL_FLAG_TWO_SIDED`, in the same bits.
const MATERIAL_RESOLVED: u32 = 2u;
const MATERIAL_TWO_SIDED: u32 = 4u;
// `FLAG_NO_DECALS`, in `instance_info.z`.
const INSTANCE_NO_DECALS: u32 = 4u;
// `FLAG_MIRRORED`, in `instance_info.z`: the transform reverses the winding (REND-13).
const INSTANCE_MIRRORED: u32 = 8u;
// `MATERIAL_FLAG_NO_DECALS` and `MATERIAL_FLAG_NO_DECAL_NORMALS`, in the material flag bits.
const MATERIAL_NO_DECALS: u32 = 8u;
const MATERIAL_NO_DECAL_NORMALS: u32 = 16u;
// `MATERIAL_FLAG_TRANSLUCENT`: the translucency feature draws these instances; G-buffer,
// depth-only and shadow pipelines drop them (REND-07).
const MATERIAL_TRANSLUCENT: u32 = 32u;

// True when the instance in `slot` is mirrored, so its counter-clockwise triangles face away.
fn instance_mirrored(slot: u32) -> bool {
    return (instance_flags(slot) & INSTANCE_MIRRORED) != 0u;
}

fn material_flags(material: u32) -> u32 {
    return bitcast<u32>(materials[material].params.z);
}

fn affine_point(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, p: vec3<f32>) -> vec3<f32> {
    let h = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r0, h), dot(r1, h), dot(r2, h));
}

// A direction, such as a tangent, by an affine transform's 3x3 part.
fn affine_vector(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(r0.xyz, v), dot(r1.xyz, v), dot(r2.xyz, v));
}

// Inverse-transpose of the 3x3 part times n, up to scale: right for non-uniform scale.
fn affine_normal(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, n: vec3<f32>) -> vec3<f32> {
    let c0 = vec3<f32>(r0.x, r1.x, r2.x);
    let c1 = vec3<f32>(r0.y, r1.y, r2.y);
    let c2 = vec3<f32>(r0.z, r1.z, r2.z);
    let m = n.x * cross(c1, c2) + n.y * cross(c2, c0) + n.z * cross(c0, c1);
    return m * sign(dot(c0, cross(c1, c2)));
}

fn instance_point(slot: u32, p: vec3<f32>) -> vec3<f32> {
    let m = instance_transform(slot);
    return affine_point(m.r0, m.r1, m.r2, p);
}

fn prev_instance_point(slot: u32, p: vec3<f32>) -> vec3<f32> {
    let m = prev_instance_transform(slot);
    return affine_point(m.r0, m.r1, m.r2, p);
}

fn instance_normal(slot: u32, n: vec3<f32>) -> vec3<f32> {
    let m = instance_transform(slot);
    return affine_normal(m.r0, m.r1, m.r2, n);
}

// A tangent (xyz, bitangent sign in w) to world space: xyz by the 3x3 part, and w flipped by a
// mirroring transform so `cross(normal, tangent) * w` stays the bitangent. Zero stays zero.
fn instance_tangent(slot: u32, t: vec4<f32>) -> vec4<f32> {
    let m = instance_transform(slot);
    let r0 = m.r0;
    let r1 = m.r1;
    let r2 = m.r2;
    let c0 = vec3<f32>(r0.x, r1.x, r2.x);
    let c1 = vec3<f32>(r0.y, r1.y, r2.y);
    let c2 = vec3<f32>(r0.z, r1.z, r2.z);
    let xyz = vec3<f32>(dot(r0.xyz, t.xyz), dot(r1.xyz, t.xyz), dot(r2.xyz, t.xyz));
    return vec4<f32>(xyz, t.w * select(1.0, -1.0, dot(c0, cross(c1, c2)) < 0.0));
}

fn skin_point(base: u32, joints: vec4<u32>, weights: vec4<f32>, p: vec3<f32>, previous: bool) -> vec3<f32> {
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = (base + joints[i]) * 3u;
        if (previous) {
            out = out + weights[i] * affine_point(scene_prev_palette(j), scene_prev_palette(j + 1u), scene_prev_palette(j + 2u), p);
        } else {
            out = out + weights[i] * affine_point(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), p);
        }
    }
    return out;
}

fn skin_normal(base: u32, joints: vec4<u32>, weights: vec4<f32>, n: vec3<f32>) -> vec3<f32> {
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = (base + joints[i]) * 3u;
        out = out + weights[i] * affine_normal(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), n);
    }
    return out;
}

// A tangent (xyz, bitangent sign in w) skinned as a direction; the sign stays. Zero stays zero.
fn skin_tangent(base: u32, joints: vec4<u32>, weights: vec4<f32>, t: vec4<f32>) -> vec4<f32> {
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = (base + joints[i]) * 3u;
        out = out + weights[i] * affine_vector(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), t.xyz);
    }
    return vec4<f32>(out, t.w);
}

fn oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    return select(oct_wrap(p), p, n.z >= 0.0);
}

fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}
"#;

/// The visibility buffer's fetch ([`crate::vis`]): group 2 bindings 0 to 3 hold the view's
/// cluster records and the mesh pool's static vertices, skinned vertices and indices. It follows
/// [`VIEW_WGSL`] and [`SCENE_WGSL`]: it rebuilds a cluster's triangles in world space as the
/// scene's vertex shaders place them, and computes perspective-correct barycentrics with their
/// one-pixel differences (the CPU twin is [`crate::vis::barycentrics`]).
pub const VIS_FETCH_WGSL: &str = r#"
@group(2) @binding(0) var<storage, read> vis_clusters: array<vec4<u32>>;
@group(2) @binding(1) var<storage, read> vis_static: array<u32>;
@group(2) @binding(2) var<storage, read> vis_skinned: array<u32>;
@group(2) @binding(3) var<storage, read> vis_indices: array<u32>;

const VIS_TRIANGLE_BITS: u32 = 7u;
const VIS_SOURCE_STATIC: u32 = 0u;
const VIS_SOURCE_SKINNED: u32 = 1u;
// Words per vertex in the mesh pool (STATIC_STRIDE and SKINNED_STRIDE over 4).
const VIS_STATIC_WORDS: u32 = 15u;
const VIS_SKINNED_WORDS: u32 = 20u;

struct VisCluster {
    slot: u32,
    lod: u32,
    first_index: u32,
    base_vertex: i32,
    triangles: u32,
    source: u32,
};

fn vis_cluster(index: u32) -> VisCluster {
    let w = vis_clusters[index];
    var c: VisCluster;
    c.slot = w.x & SLOT_MASK;
    c.lod = w.x >> 28u;
    c.first_index = w.y;
    c.base_vertex = bitcast<i32>(w.z);
    c.triangles = w.w & 0xffu;
    c.source = (w.w >> 8u) & 0xfu;
    return c;
}

struct VisVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    uv1: vec2<f32>,
    tangent: vec4<f32>,
    joints: vec4<u32>,
    weights: vec4<f32>,
    // Linear RGB and ambient occlusion; white on skinned vertices.
    color: vec4<f32>,
};

fn vis_word(source: u32, word: u32) -> u32 {
    if (source == VIS_SOURCE_SKINNED) {
        return vis_skinned[word];
    }
    return vis_static[word];
}

fn vis_f2(source: u32, word: u32) -> vec2<f32> {
    return vec2<f32>(bitcast<f32>(vis_word(source, word)), bitcast<f32>(vis_word(source, word + 1u)));
}

fn vis_f3(source: u32, word: u32) -> vec3<f32> {
    return vec3<f32>(vis_f2(source, word), bitcast<f32>(vis_word(source, word + 2u)));
}

fn vis_f4(source: u32, word: u32) -> vec4<f32> {
    return vec4<f32>(vis_f2(source, word), vis_f2(source, word + 2u));
}

// Static: words 0-2 position, 3-5 normal, 6-7 uv, 8-11 tangent, 12-13 uv1, 14 colour
// (unorm8x4). Skinned: 0-2
// position, 3-5 normal, 6-7 uv, 8-9 joints (u16 pairs, low half first), 10-13 weights, 14-15
// uv1, 16-19 tangent.
fn vis_vertex(source: u32, vertex: u32) -> VisVertex {
    var v: VisVertex;
    if (source == VIS_SOURCE_SKINNED) {
        let o = vertex * VIS_SKINNED_WORDS;
        v.position = vis_f3(source, o);
        v.normal = vis_f3(source, o + 3u);
        v.uv = vis_f2(source, o + 6u);
        let j01 = vis_skinned[o + 8u];
        let j23 = vis_skinned[o + 9u];
        v.joints = vec4<u32>(j01 & 0xffffu, j01 >> 16u, j23 & 0xffffu, j23 >> 16u);
        v.weights = vis_f4(source, o + 10u);
        v.uv1 = vis_f2(source, o + 14u);
        v.tangent = vis_f4(source, o + 16u);
        v.color = vec4<f32>(1.0);
    } else {
        let o = vertex * VIS_STATIC_WORDS;
        v.position = vis_f3(source, o);
        v.normal = vis_f3(source, o + 3u);
        v.uv = vis_f2(source, o + 6u);
        v.tangent = vis_f4(source, o + 8u);
        v.uv1 = vis_f2(source, o + 12u);
        v.color = unpack4x8unorm(vis_word(source, o + 14u));
        v.joints = vec4<u32>(0u);
        v.weights = vec4<f32>(0.0);
    }
    return v;
}

struct VisWorldVertex {
    world: vec3<f32>,
    prev_world: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec4<f32>,
    uv: vec2<f32>,
    uv1: vec2<f32>,
    color: vec4<f32>,
};

// One vertex as the scene's vertex shaders place it: skinned when the slot has a palette and the
// source is skinned, then the instance transform. `normal` is `instance_normal`'s unnormalised
// result and `tangent` `instance_tangent`'s, what the raster pipelines pass to their fragments.
fn vis_world_vertex(slot: u32, source: u32, vertex: u32) -> VisWorldVertex {
    let v = vis_vertex(source, vertex);
    let base = instance_palette(slot);
    var local = v.position;
    var prev_local = v.position;
    var local_normal = v.normal;
    var local_tangent = v.tangent;
    if (source == VIS_SOURCE_SKINNED && base != NO_SKIN) {
        local = skin_point(base, v.joints, v.weights, v.position, false);
        prev_local = skin_point(base, v.joints, v.weights, v.position, true);
        local_normal = skin_normal(base, v.joints, v.weights, v.normal);
        local_tangent = skin_tangent(base, v.joints, v.weights, v.tangent);
    }
    var out: VisWorldVertex;
    out.world = instance_point(slot, local);
    out.prev_world = prev_instance_point(slot, prev_local);
    out.normal = instance_normal(slot, local_normal);
    out.tangent = instance_tangent(slot, local_tangent);
    out.uv = v.uv;
    out.uv1 = v.uv1;
    out.color = v.color;
    return out;
}

// Absolute vertex indices of `triangle` in a cluster.
fn vis_triangle(c: VisCluster, triangle: u32) -> vec3<u32> {
    let i = c.first_index + 3u * triangle;
    return vec3<u32>(
        u32(i32(vis_indices[i]) + c.base_vertex),
        u32(i32(vis_indices[i + 1u]) + c.base_vertex),
        u32(i32(vis_indices[i + 2u]) + c.base_vertex),
    );
}

// For id rasters drawn as `draw(384, clusters, 0, first)`: the clip position of corner `corner`
// (0..383) of record `cluster`; vec4(0) (degenerate) past the record's triangles.
fn vis_cluster_clip(cluster: u32, corner: u32) -> vec4<f32> {
    let c = vis_cluster(cluster);
    if (corner / 3u >= c.triangles) {
        return vec4<f32>(0.0);
    }
    let vertex = u32(i32(vis_indices[c.first_index + corner]) + c.base_vertex);
    let w = vis_world_vertex(c.slot, c.source, vertex);
    return u_view.view_proj * vec4<f32>(w.world, 1.0);
}

struct VisBarycentrics {
    b: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
    front: bool,
    ok: bool,
};

// 2D homogeneous rasterisation (Olano and Greer 1997): right for triangles that cross the
// camera plane. `pixel` is @builtin(position).xy, a pixel centre.
fn vis_barycentrics(c0: vec4<f32>, c1: vec4<f32>, c2: vec4<f32>, pixel: vec2<f32>) -> VisBarycentrics {
    let h0 = c0.xyw;
    let h1 = c1.xyw;
    let h2 = c2.xyw;
    let r0 = cross(h1, h2);
    let r1 = cross(h2, h0);
    let r2 = cross(h0, h1);
    let det = dot(r0, h0);
    let sx = u_view.viewport.z;
    let sy = u_view.viewport.w;
    let q = vec3<f32>(pixel.x * 2.0 * sx - 1.0, 1.0 - pixel.y * 2.0 * sy, 1.0);
    let qx = vec3<f32>(q.x + 2.0 * sx, q.y, 1.0);
    let qy = vec3<f32>(q.x, q.y - 2.0 * sy, 1.0);
    let e = vec3<f32>(dot(r0, q), dot(r1, q), dot(r2, q));
    let ex = vec3<f32>(dot(r0, qx), dot(r1, qx), dot(r2, qx));
    let ey = vec3<f32>(dot(r0, qy), dot(r1, qy), dot(r2, qy));
    let sum = e.x + e.y + e.z;
    var out: VisBarycentrics;
    out.ok = abs(det) >= 1e-20 && abs(sum) >= 1e-20;
    if (!out.ok) {
        return out;
    }
    out.b = e / sum;
    out.dx = ex / (ex.x + ex.y + ex.z) - out.b;
    out.dy = ey / (ey.x + ey.y + ey.z) - out.b;
    out.front = det > 0.0;
    return out;
}

fn vis_interp2(b: vec3<f32>, a0: vec2<f32>, a1: vec2<f32>, a2: vec2<f32>) -> vec2<f32> {
    return a0 * b.x + a1 * b.y + a2 * b.z;
}

fn vis_interp3(b: vec3<f32>, a0: vec3<f32>, a1: vec3<f32>, a2: vec3<f32>) -> vec3<f32> {
    return a0 * b.x + a1 * b.y + a2 * b.z;
}

fn vis_interp4(b: vec3<f32>, a0: vec4<f32>, a1: vec4<f32>, a2: vec4<f32>) -> vec4<f32> {
    return a0 * b.x + a1 * b.y + a2 * b.z;
}
"#;

/// A material resolve's view of the visibility buffer: group 2 bindings 4 (the ids) and 5 (the
/// packed tile list). It follows [`VIS_FETCH_WGSL`].
pub const VIS_RESOLVE_WGSL: &str = r#"
@group(2) @binding(4) var vis_ids: texture_2d<u32>;
@group(2) @binding(5) var<storage, read> material_tiles: array<u32>;

const VIS_TILE_SIZE: u32 = 8u;

// Clip position of corner `corner` (0..5, two counter-clockwise triangles) of the 8x8 tile
// material_tiles[tile]: pixels [8x, 8x + 8) x [8y, 8y + 8) of the render size, at depth 0.
fn vis_tile_corner(tile: u32, corner: u32) -> vec4<f32> {
    let packed = material_tiles[tile];
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(1.0, 0.0));
    let pixel = (vec2<f32>(f32(packed & 0xffffu), f32(packed >> 16u)) + corners[corner % 6u]) * f32(VIS_TILE_SIZE);
    return vec4<f32>(pixel.x * 2.0 * u_view.viewport.z - 1.0, 1.0 - pixel.y * 2.0 * u_view.viewport.w, 0.0, 1.0);
}

fn vis_id_at(pixel: vec2<i32>) -> u32 {
    return textureLoad(vis_ids, pixel, 0).x;
}

// (cluster, triangle) of a non-empty id.
fn vis_decode(id: u32) -> vec2<u32> {
    return vec2<u32>((id >> VIS_TRIANGLE_BITS) - 1u, id & ((1u << VIS_TRIANGLE_BITS) - 1u));
}
"#;

/// The default material's G-buffer texel ([`GBUFFER_PIXEL_WGSL`]): one text for the raster
/// G-buffer pipelines and the visibility buffer's default resolve, so both write the same texel.
macro_rules! gbuffer_pixel_wgsl {
    () => {
        r#"
struct Surface {
    base_color: vec3<f32>,
    roughness: f32,
    metallic: f32,
    emissive: vec3<f32>,
    occlusion: f32,
};

// The default opaque material.
fn material_surface(material: Material, uv: vec2<f32>) -> Surface {
    var s: Surface;
    s.base_color = material.base_color.rgb;
    s.roughness = material.params.x;
    s.metallic = material.params.y;
    s.emissive = material.emissive.rgb;
    s.occlusion = clamp(material.params.w, 0.0, 1.0);
    return s;
}

struct GBufferOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

// The default material's G-buffer texel for instance `slot` at `lod`: `normal` is the
// interpolated, unnormalised world normal, `front` whether the pixel sees the triangle's front,
// and the clip positions this frame's and last frame's.
fn gbuffer_pixel(slot: u32, lod: u32, normal: vec3<f32>, front: bool, uv: vec2<f32>, cur_clip: vec4<f32>, prev_clip: vec4<f32>) -> GBufferOut {
    var s = material_surface(materials[instance_material(slot)], uv);
    s.base_color = s.base_color * instance_tint(slot).rgb;
    s.emissive = s.emissive + instance_emission(slot);
    var n = normalize(normal);
    if (!front) {
        n = -n;
    }
    var out: GBufferOut;
    // Alpha is the material occlusion.
    out.albedo = vec4<f32>(s.base_color, s.occlusion);
    out.normal_material = vec4<f32>(oct_encode(n), s.roughness, s.metallic);
    out.emissive = vec4<f32>(s.emissive, 0.0);
    let cur = cur_clip.xy / cur_clip.w;
    let prev = prev_clip.xy / prev_clip.w;
    // Screen-UV offset from last frame to this one.
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    out.ids = (slot + 1u) | (min(lod, 15u) << 28u);
    return out;
}
"#
    };
}

/// Needs [`SCENE_WGSL`]: `Surface`, the default `material_surface`, `GBufferOut` and
/// `gbuffer_pixel`, which writes the default material's G-buffer texel.
pub const GBUFFER_PIXEL_WGSL: &str = gbuffer_pixel_wgsl!();

/// Scene draws: the G-buffer, depth-only and overdraw pipelines. Group 2 holds the visible list:
/// entry `instance_index` is `slot | lod << 28`. The G-buffer pipelines use `vs_static_default`
/// and `vs_skinned_default`, which drop instances whose material a feature draws.
pub const GBUFFER_WGSL: &str = concat!(
    r#"
@group(2) @binding(0) var<storage, read> visible: array<u32>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
    @location(4) @interpolate(flat) ids: vec2<u32>,
};

fn finish(entry: u32, world: vec3<f32>, prev_world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>) -> VsOut {
    var out: VsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(prev_world, 1.0);
    out.normal = normal;
    out.uv = uv;
    // The LOD, and the impostor's share of a fading instance above it (GEOM-25).
    out.ids = vec2<u32>(draw_slot(entry), draw_lod(entry) | (draw_fade(entry) << 8u));
    return out;
}

fn static_vertex(instance: u32, position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>) -> VsOut {
    let entry = visible[instance];
    let slot = draw_slot(entry);
    return finish(entry, instance_point(slot, position), prev_instance_point(slot, position), instance_normal(slot, normal), uv);
}

// A clip position outside every view when the instance's material has any of `flags`, so its
// triangles are dropped before raster.
fn drop_material(out: VsOut, flags: u32) -> VsOut {
    var result = out;
    if ((material_flags(instance_material(out.ids.x)) & flags) != 0u) {
        result.clip = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return result;
}

// G-buffer pipelines: features draw some materials, and translucent ones are not opaque.
fn drop_feature_drawn(out: VsOut) -> VsOut {
    return drop_material(out, MATERIAL_FEATURE_DRAWN | MATERIAL_TRANSLUCENT);
}

@vertex
fn vs_static(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
) -> VsOut {
    return static_vertex(instance, position, normal, uv);
}

@vertex
fn vs_static_default(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
) -> VsOut {
    return drop_feature_drawn(static_vertex(instance, position, normal, uv));
}

// Depth-only and shadow pipelines: everything opaque.
@vertex
fn vs_static_opaque(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
) -> VsOut {
    return drop_material(static_vertex(instance, position, normal, uv), MATERIAL_TRANSLUCENT);
}

@vertex
fn vs_skinned(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> VsOut {
    return skinned_vertex(instance, position, normal, uv, joints, weights);
}

@vertex
fn vs_skinned_default(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> VsOut {
    return drop_feature_drawn(skinned_vertex(instance, position, normal, uv, joints, weights));
}

@vertex
fn vs_skinned_opaque(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> VsOut {
    return drop_material(skinned_vertex(instance, position, normal, uv, joints, weights), MATERIAL_TRANSLUCENT);
}

fn skinned_vertex(
    instance: u32,
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    joints: vec4<u32>,
    weights: vec4<f32>,
) -> VsOut {
    let entry = visible[instance];
    let slot = draw_slot(entry);
    let base = instance_palette(slot);
    var local = position;
    var prev_local = position;
    var local_normal = normal;
    if (base != NO_SKIN) {
        local = skin_point(base, joints, weights, position, false);
        prev_local = skin_point(base, joints, weights, position, true);
        local_normal = skin_normal(base, joints, weights, normal);
    }
    return finish(entry, instance_point(slot, local), prev_instance_point(slot, prev_local), instance_normal(slot, local_normal), uv);
}

"#,
    gbuffer_pixel_wgsl!(),
    r#"
@fragment
fn fs_gbuffer(in: VsOut, @builtin(front_facing) front: bool) -> GBufferOut {
    // A fading instance's mesh leaves the impostor's pixels (GEOM-25).
    if (mesh_faded_out(in.clip.xy, in.ids.y >> 8u)) {
        discard;
    }
    // Close to the camera, or in the way of what it follows (REND-59).
    if (view_fades() && view_faded_out(in.clip, instance_flags(in.ids.x))) {
        discard;
    }
    return gbuffer_out(in, front);
}

// A shadow view's caster in its impostor cross-fade band (GEOM-26): depth only, leaving the
// impostor's texels. Only the fading bins use it, so other casters keep early depth.
@fragment
fn fs_shadow_fade(in: VsOut) {
    if (mesh_faded_out(in.clip.xy, in.ids.y >> 8u)) {
        discard;
    }
}

// `fs_gbuffer`'s output, for fragment shaders that wrap it.
fn gbuffer_out(in: VsOut, front: bool) -> GBufferOut {
    return gbuffer_pixel(in.ids.x, in.ids.y & 0xffu, in.normal, front, in.uv, in.cur_clip, in.prev_clip);
}

@fragment
fn fs_overdraw(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

// `deferred::MIP_REFERENCE_SIZE`.
const MIP_REFERENCE_SIZE: f32 = 1024.0;

// `DebugView::MipLevel`: one plus the mip a `MIP_REFERENCE_SIZE` texture would sample here, so
// zero is "nothing drawn".
@fragment
fn fs_mip_level(in: VsOut) -> @location(0) vec4<f32> {
    let t = in.uv * MIP_REFERENCE_SIZE;
    let dx = dpdx(t);
    let dy = dpdy(t);
    let rho2 = max(dot(dx, dx), dot(dy, dy));
    let mip = max(0.5 * log2(max(rho2, 1.0e-8)), 0.0);
    return vec4<f32>(mip + 1.0, 0.0, 0.0, 1.0);
}

// `DebugView::Wireframe`: a line-mode draw marks every edge.
@fragment
fn fs_wireframe(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#
);

/// A fullscreen triangle.
pub const FULLSCREEN_WGSL: &str = r#"
@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
"#;

/// One directional light and ambient over the G-buffer, into HDR. Needs
/// [`crate::deferred::GBUFFER_MODEL_WGSL`] and `gb_metallic`; shading models are not
/// evaluated, so every pixel shades as the standard model, with metallic 0 where the model uses
/// the slot or is not registered.
pub const LIGHTING_WGSL: &str = r#"
struct Light {
    direction: vec4<f32>,
    color: vec4<f32>,
    ambient: vec4<f32>,
    sky: vec4<f32>,
};
@group(1) @binding(0) var albedo_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var emissive_tex: texture_2d<f32>;
@group(1) @binding(3) var depth_tex: texture_depth_2d;
@group(1) @binding(4) var<uniform> light: Light;

const PI: f32 = 3.14159265;

@fragment
fn fs_lighting(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let depth = textureLoad(depth_tex, p, 0);
    if (depth <= 0.0) {
        return vec4<f32>(light.sky.rgb, 1.0);
    }
    let albedo = textureLoad(albedo_tex, p, 0).rgb;
    let nm = textureLoad(normal_tex, p, 0);
    let n = oct_decode(nm.xy);
    let roughness = clamp(nm.z, 0.04, 1.0);
    let e = textureLoad(emissive_tex, p, 0);
    let metallic = gb_metallic(nm, e);
    let ndc = vec2<f32>(pos.x * u_view.viewport.z * 2.0 - 1.0, 1.0 - pos.y * u_view.viewport.w * 2.0);
    let world4 = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    let world = world4.xyz / world4.w;
    var v = normalize(u_view.camera_pos.xyz - world);
    if (u_view.camera_pos.w == 0.0) {
        v = normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    }
    let l = normalize(-light.direction.xyz);
    let ndl = max(dot(n, l), 0.0);
    let ndv = max(dot(n, v), 1e-3);
    let h = normalize(l + v);
    let ndh = max(dot(n, h), 0.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let dd = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let k = a * 0.5;
    let g = (ndl / (ndl * (1.0 - k) + k)) * (ndv / (ndv * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    let spec = d * g * f / max(4.0 * ndl * ndv, 1e-3);
    let diffuse = albedo * (1.0 - metallic) / PI;
    let direct = (diffuse + spec) * light.color.rgb * light.color.w * ndl;
    // The albedo target's alpha is the material's occlusion.
    let occlusion = textureLoad(albedo_tex, p, 0).a;
    let ambient = light.ambient.rgb * light.ambient.w * albedo * (1.0 - metallic * 0.5) * occlusion;
    let emissive = e.rgb;
    return vec4<f32>(direct + ambient + emissive, 1.0);
}
"#;

/// Exposure and an ACES fit from HDR to the output.
pub const TONEMAP_WGSL: &str = r#"
@group(1) @binding(0) var hdr_tex: texture_2d<f32>;
@group(1) @binding(1) var<uniform> tonemap: vec4<f32>;

@fragment
fn fs_tonemap(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(hdr_tex, vec2<i32>(pos.xy * u_view.output.zw), 0).rgb * tonemap.x;
    let mapped = clamp((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(mapped, 1.0);
}
"#;

/// Debug views over the G-buffer. The mode is `u_view.info.x` ([`crate::DebugView::code`]).
/// Needs [`crate::deferred::GBUFFER_MODEL_WGSL`] and `gb_metallic`.
pub const DEBUG_WGSL: &str = r#"
@group(2) @binding(0) var albedo_tex: texture_2d<f32>;
@group(2) @binding(1) var normal_tex: texture_2d<f32>;
@group(2) @binding(2) var emissive_tex: texture_2d<f32>;
@group(2) @binding(3) var motion_tex: texture_2d<f32>;
@group(2) @binding(4) var ids_tex: texture_2d<u32>;
@group(2) @binding(5) var depth_tex: texture_depth_2d;
@group(2) @binding(6) var overdraw_tex: texture_2d<f32>;

fn hash_color(id: u32) -> vec3<f32> {
    if (id == 0u) {
        return vec3<f32>(0.0);
    }
    var h = id * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec3<f32>(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0 * 0.8 + 0.2;
}

fn heat(t: f32) -> vec3<f32> {
    let x = clamp(t, 0.0, 1.0);
    return clamp(vec3<f32>(x * 3.0, x * 3.0 - 1.0, x * 3.0 - 2.0), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_debug(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // The output may be larger than the G-buffer under render scale.
    let p = vec2<i32>(pos.xy * u_view.output.zw);
    let mode = u_view.info.x;
    let depth = textureLoad(depth_tex, p, 0);
    let ids = textureLoad(ids_tex, p, 0).x;
    var c = vec3<f32>(0.0);
    switch mode {
        case 1u: { c = textureLoad(albedo_tex, p, 0).rgb; }
        case 2u: {
            if (depth > 0.0) {
                c = oct_decode(textureLoad(normal_tex, p, 0).xy) * 0.5 + 0.5;
            }
        }
        case 3u: {
            let nm = textureLoad(normal_tex, p, 0);
            c = vec3<f32>(nm.z, gb_metallic(nm, textureLoad(emissive_tex, p, 0)), 0.0);
        }
        case 4u: {
            // Linear distance, white at the camera fading to black at 100 m.
            var dist = 0.0;
            if (depth > 0.0) {
                if (u_view.camera_pos.w > 0.0) {
                    dist = u_view.params.x / depth;
                } else {
                    dist = u_view.params.x + (1.0 - depth) * (u_view.params.y - u_view.params.x);
                }
                c = vec3<f32>(1.0 - clamp(dist / 100.0, 0.0, 1.0));
            }
        }
        case 5u: { c = vec3<f32>(textureLoad(motion_tex, p, 0).xy * 50.0 + 0.5, 0.5); }
        case 6u: { c = textureLoad(emissive_tex, p, 0).rgb; }
        case 11u: { c = vec3<f32>(textureLoad(albedo_tex, p, 0).a); }
        case 7u: { c = hash_color(ids & SLOT_MASK); }
        case 8u: {
            if (ids != 0u) {
                let lod = ids >> 28u;
                let colors = array<vec3<f32>, 4>(
                    vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 0.0),
                    vec3<f32>(1.0, 0.5, 0.0), vec3<f32>(1.0, 0.0, 0.0));
                c = colors[min(lod, 3u)];
            }
        }
        case 9u: {
            if (ids != 0u) {
                c = hash_color(instance_material((ids & SLOT_MASK) - 1u) + 1u);
            }
        }
        case 10u: { c = heat(textureLoad(overdraw_tex, p, 0).r / 8.0); }
        case 12u: {
            let v = textureLoad(overdraw_tex, p, 0).r;
            if (v > 0.0) {
                let ramp = array<vec3<f32>, 7>(
                    vec3<f32>(0.0, 0.2, 1.0), vec3<f32>(0.0, 0.8, 1.0), vec3<f32>(0.0, 1.0, 0.2),
                    vec3<f32>(0.9, 1.0, 0.0), vec3<f32>(1.0, 0.6, 0.0), vec3<f32>(1.0, 0.3, 0.0),
                    vec3<f32>(1.0, 0.0, 0.0));
                c = ramp[min(u32(v - 1.0), 6u)];
            }
        }
        case 13u: {
            c = textureLoad(albedo_tex, p, 0).rgb * 0.35;
            if (textureLoad(overdraw_tex, p, 0).r > 0.0) {
                c = vec3<f32>(1.0);
            }
        }
        case 15u: {
            if (depth > 0.0) {
                let e = textureLoad(emissive_tex, p, 0);
                let id = gb_model_id(e);
                if (id == 0u) {
                    c = vec3<f32>(0.5);
                } else {
                    c = hash_color(id) * (0.4 + 0.6 * f32(gb_model_param(e)) / 127.0);
                }
            }
        }
        case 16u: {
            // `DebugView::VtResidency`: the dimmed grey of the albedo; the virtual texture
            // feature colours the pixels that sample a virtual texture over it.
            if (depth > 0.0) {
                c = vec3<f32>(dot(textureLoad(albedo_tex, p, 0).rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) * 0.35);
            }
        }
        default: { c = vec3<f32>(1.0, 0.0, 1.0); }
    }
    return vec4<f32>(c, 1.0);
}
"#;

/// The GPU timings view's bars over the lit output, after [`VIEW_WGSL`]: up to
/// [`crate::MAX_TIMING_BARS`] passes' milliseconds at group 2 binding 0; pixels outside the
/// panel are discarded.
pub const TIMINGS_WGSL: &str = r#"
struct Timings {
    // x: bars in use; y: the frame budget in ms.
    info: vec4<f32>,
    ms: array<vec4<f32>, 4>,
};
@group(2) @binding(0) var<uniform> timings: Timings;

const BAR_H: f32 = 6.0;
const BAR_GAP: f32 = 2.0;
const PANEL_X: f32 = 8.0;
const PANEL_Y: f32 = 8.0;

@fragment
fn fs_gpu_timings(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let count = u32(timings.info.x);
    let width = max(floor(u_view.output.x * 0.4), 16.0);
    let local = pos.xy - vec2<f32>(PANEL_X, PANEL_Y);
    let height = f32(count) * (BAR_H + BAR_GAP) + BAR_GAP;
    if (count == 0u || local.x < 0.0 || local.y < 0.0 || local.x >= width + 2.0 * BAR_GAP || local.y >= height) {
        discard;
    }
    var c = vec3<f32>(0.04);
    let row = u32((local.y - BAR_GAP) / (BAR_H + BAR_GAP));
    let in_row = local.y - BAR_GAP - f32(row) * (BAR_H + BAR_GAP);
    let x = local.x - BAR_GAP;
    if (row < count && in_row >= 0.0 && in_row < BAR_H) {
        let ms = timings.ms[row / 4u][row % 4u];
        let len = clamp(ms / timings.info.y, 0.0, 1.0) * width;
        if (x >= 0.0 && x < len) {
            c = select(select(vec3<f32>(1.0, 0.15, 0.1), vec3<f32>(1.0, 0.7, 0.1), ms < 4.0), vec3<f32>(0.2, 0.85, 0.3), ms < 1.0);
        }
    }
    // The budget's end.
    if (abs(x - width) < 1.0) {
        c = vec3<f32>(1.0);
    }
    return vec4<f32>(c, 1.0);
}
"#;

/// The text of [`CAPTURE_WGSL`], for `concat!` into [`FORWARD_LIGHT_WGSL`].
macro_rules! capture_wgsl {
    () => {
        r#"
// Reflection captures (LGT-17): a view's resident captures as `crate::captures::CaptureBlock`
// packs them, a capture's weight at a point and its parallax-corrected lookup direction.
// `crate::captures::GpuCapture` is the CPU twin.
struct ReflectionCapture {
    // Where its faces were seen from (relative to the scene origin), its last mip.
    position: vec4<f32>,
    // Its box's centre, the blend margin in metres.
    centre: vec4<f32>,
    // The box's unit axes, each with its half extent.
    axis_x: vec4<f32>,
    axis_y: vec4<f32>,
    axis_z: vec4<f32>,
    // The cube in the capture array, 0, 0, 0.
    slot: vec4<u32>,
};
struct ReflectionCaptures {
    // x: captures in use, in the order they blend; y: flags (REFL_ROUGHNESS_CORRECTION,
    // REFL_FROXEL_LISTS); z: with the lists, the word of the froxel light-index buffer where
    // froxel 0's capture mask starts (two words a froxel, low first; bit i is capture i).
    counts: vec4<u32>,
    // The froxel grid (LGT-26): froxels x, y, z, 1 when the slices are linear (orthographic).
    froxels: vec4<u32>,
    // Near (m), slices per unit of ln(depth / near) or of depth − near, tile size (px), 0.
    froxel_maths: vec4<f32>,
    captures: array<ReflectionCapture, 64>,
};
const REFL_MAX_CAPTURES: u32 = 64u;
const REFL_PARALLEL: f32 = 1e-6;
const REFL_ACCUMULATED: f32 = 0.999;
// counts.y: read captures at the roughness corrected for the distance to the box wall.
const REFL_ROUGHNESS_CORRECTION: u32 = 1u;
// counts.y: read each froxel's capture mask rather than every capture (LGT-26).
const REFL_FROXEL_LISTS: u32 = 2u;
const REFL_MIN_DISTANCE: f32 = 1e-3;

// The share of the upper hemisphere in what a GGX lobe of `roughness` sees about a unit
// reflected direction of height `y`, for a two-colour sky (LGT-56): the hard horizon for a
// mirror, the cosine lobe's 0.5 + 0.5 y at roughness 1, and within 0.05 of the lobe's integral
// between them. crate::captures::sky_share is the CPU twin.
fn refl_sky_share(y: f32, roughness: f32) -> f32 {
    let r = clamp(roughness, 0.01, 1.0);
    let a = r * r;
    let h = clamp(y, -1.0, 1.0);
    return 0.5 + 0.5 * h / (a + (1.0 - a) * abs(h));
}

// The froxel of view-space point q (looking down -Z) for a projection of scale
// (proj[0][0], proj[1][1]) on a render rectangle of `viewport` pixels, on the grid `froxels`
// and `maths` describe (the block's): lighting's froxel_of at the pixel q projects to.
// crate::captures::CaptureLists::froxel is the CPU twin.
fn refl_froxel(q: vec3<f32>, scale: vec2<f32>, viewport: vec2<f32>, froxels: vec4<u32>, maths: vec4<f32>) -> u32 {
    let depth = -q.z;
    var ndc = q.xy * scale;
    let ortho = froxels.w != 0u;
    if (!ortho) {
        ndc = ndc / max(depth, 1e-6);
    }
    let px = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * viewport;
    let g = max(froxels.xyz, vec3<u32>(1u));
    let tile = vec2<u32>(max(px, vec2<f32>(0.0)) / max(maths.z, 1.0));
    let near = max(maths.x, 1e-6);
    var k = 0.0;
    if (ortho) {
        k = (depth - near) * maths.y;
    } else {
        k = log(max(depth, 1e-6) / near) * maths.y;
    }
    let slice = min(u32(max(floor(k), 0.0)), g.z - 1u);
    return (slice * g.y + min(tile.y, g.y - 1u)) * g.x + min(tile.x, g.x - 1u);
}

fn refl_capture_local(c: ReflectionCapture, p: vec3<f32>) -> vec3<f32> {
    let q = p - c.centre.xyz;
    return vec3<f32>(dot(q, c.axis_x.xyz), dot(q, c.axis_y.xyz), dot(q, c.axis_z.xyz));
}

// 0 outside the box, rising by smoothstep to 1 at the blend margin inside every face.
fn refl_capture_weight(c: ReflectionCapture, p: vec3<f32>) -> f32 {
    let l = refl_capture_local(c, p);
    let h = vec3<f32>(c.axis_x.w, c.axis_y.w, c.axis_z.w);
    let d = min(min(h.x - abs(l.x), h.y - abs(l.y)), h.z - abs(l.z));
    if (d <= 0.0) {
        return 0.0;
    }
    if (c.centre.w <= 0.0) {
        return 1.0;
    }
    let t = min(d / c.centre.w, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn refl_exit(q: f32, v: f32, half: f32) -> f32 {
    if (abs(v) < REFL_PARALLEL) {
        return 3.0e38;
    }
    return (select(-half, half, v > 0.0) - q) / v;
}

// Where the ray from p along unit d leaves the box, relative to the capture's position (xyz),
// and how far along the ray that is (w).
fn refl_capture_hit(c: ReflectionCapture, p: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let l = refl_capture_local(c, p);
    let dl = vec3<f32>(dot(d, c.axis_x.xyz), dot(d, c.axis_y.xyz), dot(d, c.axis_z.xyz));
    let t = max(min(min(refl_exit(l.x, dl.x, c.axis_x.w), refl_exit(l.y, dl.y, c.axis_y.w)),
        refl_exit(l.z, dl.z, c.axis_z.w)), 0.0);
    return vec4<f32>(p + d * t - c.position.xyz, t);
}

// From the capture's position to where the ray from p along unit d leaves its box.
fn refl_capture_dir(c: ReflectionCapture, p: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let out = refl_capture_hit(c, p, d).xyz;
    if (dot(out, out) < REFL_PARALLEL * REFL_PARALLEL) {
        return d;
    }
    return out;
}

// The mip to read a capture at for a ray from p along unit d on a surface of `roughness`
// (LGT-28): with the block's REFL_ROUGHNESS_CORRECTION flag (`flags`, its counts.y), the
// roughness times the square root of the ratio of the point's distance to where the ray leaves
// the box to the capture's (GGX's alpha scales with the distance its lobe covers), clamped to
// 1; without, the roughness. crate::captures::GpuCapture::lookup is the CPU twin.
fn refl_capture_lod(c: ReflectionCapture, p: vec3<f32>, d: vec3<f32>, roughness: f32, flags: u32) -> f32 {
    let r = clamp(roughness, 0.0, 1.0);
    if ((flags & REFL_ROUGHNESS_CORRECTION) == 0u || r <= 0.0) {
        return r * c.position.w;
    }
    let hit = refl_capture_hit(c, p, d);
    let ratio = max(hit.w, 0.0) / max(length(hit.xyz), REFL_MIN_DISTANCE);
    return min(r * sqrt(ratio), 1.0) * c.position.w;
}
"#
    };
}

/// Reflection captures (LGT-17): the `ReflectionCaptures` block and `refl_capture_weight`,
/// `refl_capture_dir` and `refl_capture_lod` (LGT-28's roughness correction). Part of
/// [`FORWARD_LIGHT_WGSL`]; lighting's passes include it on its own.
pub const CAPTURE_WGSL: &str = capture_wgsl!();

/// Forward lighting (REND-07 v1, LGT-14 v2), after [`VIEW_WGSL`]: the frame's
/// [`crate::ForwardLight`] at group 2 binding 2 and the view's [`crate::ForwardViewLight`] and
/// published inputs at bindings 3..=9, 16 and 17..=19 ([`crate::forward_light_layout_entries`]).
/// `fwd_direct` lights a point by the directional lights (the first through the sun's cascades
/// and its occlusion map) and the
/// local lights in its froxel; `fwd_ambient_irradiance` and `fwd_ambient_radiance` by the
/// probes or the sky; `fwd_specular_radiance` by the reflection captures, then the probes or
/// the sky (LGT-17, [`CAPTURE_WGSL`]). Forward passes (translucent surfaces; later particles and water) prepend
/// it to their shading. [`crate::forward_light::twin`] is its CPU copy.
pub const FORWARD_LIGHT_WGSL: &str = concat!(
    r#"
struct ForwardDirectional {
    // The direction the light travels (unit), 0.
    dir: vec4<f32>,
    // Linear colour times illuminance, 0.
    color: vec4<f32>,
};
struct ForwardLight {
    // x: directional lights in use, 0 to 4.
    counts: vec4<u32>,
    sky_up: vec4<f32>,
    sky_down: vec4<f32>,
    dirs: array<ForwardDirectional, 4>,
};
@group(2) @binding(2) var<uniform> fwd_light: ForwardLight;

fn fwd_sky_radiance(d: vec3<f32>) -> vec3<f32> {
    return select(fwd_light.sky_down.rgb, fwd_light.sky_up.rgb, d.y >= 0.0);
}

fn fwd_sky_irradiance(n: vec3<f32>) -> vec3<f32> {
    let t = 0.5 + 0.5 * clamp(n.y, -1.0, 1.0);
    return 3.14159265 * (fwd_light.sky_up.rgb * t + fwd_light.sky_down.rgb * (1.0 - t));
}

struct ForwardLocalLight {
    pos_range: vec4<f32>,
    color: vec4<f32>,
    dir_kind: vec4<f32>,
    cone: vec4<f32>,
};
struct ForwardCascade {
    view_proj: mat4x4<f32>,
    params: vec4<f32>,
};
struct ForwardViewLight {
    // Cascades, flags, PCF samples, 0.
    counts: vec4<u32>,
    // Froxels x, y, z, most lights per froxel.
    grid: vec4<u32>,
    // Near, far, slice scale, tile size in pixels.
    cluster: vec4<f32>,
    // Cascade resolution, normal bias and constant bias in texels, filter radius in texels.
    shadow: vec4<f32>,
    splits: vec4<f32>,
    probe_origin: vec4<f32>,
    probe_dims: vec4<u32>,
    cascades: array<ForwardCascade, 4>,
    // The sun occlusion map's centre (relative to the scene origin) and extent; the direction
    // toward the light (y at least 1e-3) and the fade above the plane (ENV-26).
    occlusion_map: vec4<f32>,
    occlusion_dir: vec4<f32>,
};
@group(2) @binding(3) var<uniform> fwd_view_light: ForwardViewLight;
@group(2) @binding(4) var<storage, read> fwd_lights: array<ForwardLocalLight>;
@group(2) @binding(5) var<storage, read> fwd_froxels: array<vec2<u32>>;
@group(2) @binding(6) var<storage, read> fwd_froxel_lights: array<u32>;
@group(2) @binding(7) var<storage, read> fwd_probes: array<vec4<f32>>;
@group(2) @binding(8) var fwd_cascades: texture_depth_2d_array;
@group(2) @binding(9) var fwd_shadow_sampler: sampler_comparison;
@group(2) @binding(16) var fwd_occlusion_tex: texture_2d<f32>;

const FWD_PI: f32 = 3.14159265;
const FWD_LOCAL_LIGHTS: u32 = 1u;
const FWD_SUN_SHADOW: u32 = 2u;
const FWD_PROBES: u32 = 4u;
const FWD_SUN_OCCLUSION: u32 = 8u;
const FWD_PROBE_SUN_SHADOW: u32 = 16u;
const FWD_PROBES_PAGED: u32 = 32u;
const FWD_PAGE_HEADER: u32 = 3u;
const FWD_PAGE_SEAMS: u32 = 1u;
// How far outside its grid a volume or a page is read, in spacings (LGT-70): half of one, which its
// probes' cells cover, and a little more. Flat ground lies half a spacing under the lowest probes to
// the bit, and a position from the depth buffer falls on both sides of it.
const FWD_PROBE_REACH: f32 = 0.55;
const FWD_NO_PAGE: u32 = 0xffffffffu;
const FWD_ROOMS_PER_CELL: u32 = 16u;
// How far a room's box is drawn in, and how far in front of a surface the box is looked for.
const FWD_ROOM_INSET_M: f32 = 0.05;
const FWD_ROOM_FRONT_M: f32 = 0.1;
// A room's openings (LGT-69): the most of them, their entries, how far in the other side's light is
// blended in, and how much wider the blend is on each side for each metre in.
const FWD_OPENINGS_PER_ROOM: u32 = 4u;
const FWD_OPENING_ENTRIES: u32 = 4u;
const FWD_ROOM_BLEND_M: f32 = 1.0;
const FWD_OPENING_SPREAD: f32 = 0.5;
const FWD_CHANNEL_SUN: u32 = 0xffffffffu;
const FWD_KIND_SPOT: u32 = 1u;
const FWD_KIND_QUAD: u32 = 2u;
const FWD_KIND_DISC: u32 = 3u;
const FWD_KIND_TRIANGLE: u32 = 4u;
const FWD_AREA_TWO_SIDED: u32 = 1u;

// euc_lighting's brdf_cos split into [diffuse, specular], each times n.l. Their sum is brdf_cos.
fn fwd_brdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness_in: f32, metallic: f32) -> array<vec3<f32>, 2> {
    var out: array<vec3<f32>, 2>;
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) {
        return out;
    }
    let nv = max(abs(dot(n, v)), 1e-4);
    let h = normalize(v + l);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let roughness = clamp(roughness_in, 0.045, 1.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let f = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (FWD_PI * f * f);
    let gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    let vis = 0.5 / max(gv + gl, 1e-5);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    out[0] = base * (1.0 - metallic) / FWD_PI * nl;
    out[1] = d * vis * fresnel * nl;
    return out;
}

// euc_lighting's env_brdf (Karis' analytic fit).
fn fwd_env_brdf(f0: vec3<f32>, roughness: f32, nv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

// View distance of world point p (relative to the scene origin): -z in view space, the
// resolve's linear depth.
fn fwd_view_distance(p: vec3<f32>) -> f32 {
    return -(u_view.view_m * vec4<f32>(p, 1.0)).z;
}

// The render pixel world point p projects to, for vertex-stage callers (VFX-07). Fragment
// callers pass @builtin(position).xy instead.
fn fwd_pixel_of(p: vec3<f32>) -> vec2<f32> {
    let clip = u_view.view_proj * vec4<f32>(p, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-6);
    return vec2<f32>((ndc.x * 0.5 + 0.5) * u_view.viewport.x, (0.5 - ndc.y * 0.5) * u_view.viewport.y);
}

// Lighting's ign and vogel, renamed.
fn fwd_ign(px: vec2<f32>, salt: f32) -> f32 {
    let p = px + vec2<f32>(5.588238 * (u_view.params.w + salt));
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}
fn fwd_vogel(i: u32, count: u32, phi: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(count));
    let t = f32(i) * 2.39996323 + phi;
    return r * vec2<f32>(cos(t), sin(t));
}

fn fwd_cascade_index(view_depth: f32) -> u32 {
    let count = min(fwd_view_light.counts.x, 4u);
    for (var i = 0u; i < count; i = i + 1u) {
        if (view_depth < fwd_view_light.splits[i]) {
            return i;
        }
    }
    return count;
}

// Lighting's sun_shadow and filter_cascade over forward.cascades: 1 lit, 0 shadowed.
fn fwd_sun_shadow(p: vec3<f32>, n: vec3<f32>, l: vec3<f32>, view_depth: f32, phi: f32) -> f32 {
    if ((fwd_view_light.counts.y & FWD_SUN_SHADOW) == 0u) {
        return 1.0;
    }
    let count = min(fwd_view_light.counts.x, 4u);
    let index = fwd_cascade_index(view_depth);
    if (index >= count) {
        return 1.0;
    }
    let cascade = fwd_view_light.cascades[index];
    let texel = cascade.params.x;
    let biased = p + n * (fwd_view_light.shadow.y * texel) + l * (fwd_view_light.shadow.z * texel);
    let clip = cascade.view_proj * vec4<f32>(biased, 1.0);
    let uv = clip.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || clip.z <= 0.0 || clip.z >= 1.0) {
        return 1.0;
    }
    let samples = max(fwd_view_light.counts.z, 1u);
    let radius = fwd_view_light.shadow.w / max(fwd_view_light.shadow.x, 1.0);
    var sum = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let o = select(fwd_vogel(i, samples, phi) * radius, vec2<f32>(0.0), samples == 1u);
        sum = sum + textureSampleCompareLevel(fwd_cascades, fwd_shadow_sampler, uv + o, i32(index), clip.z);
    }
    let s = sum / f32(samples);
    let last = fwd_view_light.splits[count - 1u];
    let fade = clamp((view_depth - last * 0.9) / (last * 0.1), 0.0, 1.0);
    return mix(s, 1.0, fade);
}

// Lighting's sun_occlusion (euc_lighting::SunOcclusion::at) over forward.sun_occlusion: the map
// where the ray toward light 0 through p crosses its plane, bilinear and held at the edge,
// faded out above the plane. 1 without a published map (ENV-26).
fn fwd_sun_occlusion(p: vec3<f32>) -> f32 {
    if ((fwd_view_light.counts.y & FWD_SUN_OCCLUSION) == 0u) {
        return 1.0;
    }
    let m = fwd_view_light.occlusion_map;
    let l = fwd_view_light.occlusion_dir;
    let n = i32(textureDimensions(fwd_occlusion_tex).x);
    let t = (m.y - p.y) / l.y;
    let q = (p.xz - m.xz) + l.xz * t;
    let top = f32(n - 1);
    let f = clamp(q * (f32(n) / m.w) + vec2<f32>(0.5 * f32(n) - 0.5), vec2<f32>(0.0), vec2<f32>(top));
    let f0 = floor(f);
    let w = f - f0;
    let i0 = vec2<i32>(f0);
    let i1 = min(i0 + vec2<i32>(1), vec2<i32>(n - 1));
    let a = textureLoad(fwd_occlusion_tex, i0, 0).r;
    let b = textureLoad(fwd_occlusion_tex, vec2<i32>(i1.x, i0.y), 0).r;
    let c = textureLoad(fwd_occlusion_tex, vec2<i32>(i0.x, i1.y), 0).r;
    let d = textureLoad(fwd_occlusion_tex, i1, 0).r;
    let top_row = a + (b - a) * w.x;
    let v = top_row + ((c + (d - c) * w.x) - top_row) * w.y;
    let above = clamp((p.y - m.y) / l.w, 0.0, 1.0);
    return v + (1.0 - v) * above;
}

// Lighting's froxel_of, with guards that change nothing for lighting's data.
fn fwd_froxel(px: vec2<f32>, view_depth: f32) -> u32 {
    let g = max(fwd_view_light.grid.xyz, vec3<u32>(1u));
    let tile = vec2<u32>(max(px, vec2<f32>(0.0)) / max(fwd_view_light.cluster.w, 1.0));
    let near = max(fwd_view_light.cluster.x, 1e-6);
    var k = 0.0;
    if (u_view.camera_pos.w > 0.5) {
        k = log(max(view_depth, 1e-6) / near) * fwd_view_light.cluster.z;
    } else {
        k = (view_depth - near) * fwd_view_light.cluster.z;
    }
    let slice = min(u32(max(floor(k), 0.0)), g.z - 1u);
    return (slice * g.y + min(tile.y, g.y - 1u)) * g.x + min(tile.x, g.x - 1u);
}

// Lighting's area_normal, area_center_extent and area_size over ForwardLocalLight.
fn fwd_area_normal(light: ForwardLocalLight, kind: u32) -> vec3<f32> {
    if (kind == FWD_KIND_QUAD) {
        return normalize(cross(light.cone.xyz, light.dir_kind.xyz));
    }
    if (kind == FWD_KIND_TRIANGLE) {
        return normalize(cross(light.dir_kind.xyz, light.cone.xyz));
    }
    return normalize(light.dir_kind.xyz);
}
fn fwd_area_center_extent(light: ForwardLocalLight, kind: u32) -> vec4<f32> {
    let p = light.pos_range.xyz;
    if (kind == FWD_KIND_QUAD) {
        let u = light.cone.xyz;
        let v = light.dir_kind.xyz;
        return vec4<f32>(p, max(length(u + v), length(u - v)));
    }
    if (kind == FWD_KIND_TRIANGLE) {
        let e1 = light.dir_kind.xyz;
        let e2 = light.cone.xyz;
        let g = p + (e1 + e2) * (1.0 / 3.0);
        return vec4<f32>(g, max(max(length(p - g), length(p + e1 - g)), length(p + e2 - g)));
    }
    return vec4<f32>(p, max(light.cone.x, 0.0));
}
fn fwd_area_size(light: ForwardLocalLight, kind: u32) -> f32 {
    if (kind == FWD_KIND_QUAD) {
        return 4.0 * length(cross(light.cone.xyz, light.dir_kind.xyz));
    }
    if (kind == FWD_KIND_TRIANGLE) {
        return 0.5 * length(cross(light.dir_kind.xyz, light.cone.xyz));
    }
    return FWD_PI * light.cone.x * light.cone.x;
}

// One local light at p, as the resolve shades it with no shadow map and no contact shadow:
// point and spot lights by the BRDF and the windowed inverse square (and the cone), area
// lights as the resolve's area_point times area_window. [diffuse, specular].
fn fwd_local(light: ForwardLocalLight, p: vec3<f32>, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, roughness: f32, metallic: f32) -> array<vec3<f32>, 2> {
    var out: array<vec3<f32>, 2>;
    let kind = u32(light.dir_kind.w + 0.5);
    let range = light.pos_range.w;
    if (kind >= FWD_KIND_QUAD) {
        let two_sided = (u32(light.color.w + 0.5) & FWD_AREA_TWO_SIDED) != 0u;
        let normal = fwd_area_normal(light, kind);
        if (!two_sided && dot(normal, p - light.pos_range.xyz) <= 0.0) {
            return out;
        }
        let ce = fwd_area_center_extent(light, kind);
        let d = max(length(p - ce.xyz) - ce.w, 0.0);
        let ratio = d * d / max(range * range, 1e-8);
        let w = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        let window = w * w;
        if (window <= 0.0) {
            return out;
        }
        let to = ce.xyz - p;
        let d2 = max(dot(to, to), 1e-8);
        let l = to / sqrt(d2);
        var cos_l = -dot(normal, l);
        if (two_sided) {
            cos_l = abs(cos_l);
        } else {
            cos_l = max(cos_l, 0.0);
        }
        let b = fwd_brdf(n, v, l, base, roughness, metallic);
        let scale = light.color.rgb * (fwd_area_size(light, kind) * cos_l / d2) * window;
        out[0] = b[0] * scale;
        out[1] = b[1] * scale;
        return out;
    }
    let to_light = light.pos_range.xyz - p;
    let dist2 = dot(to_light, to_light);
    if (dist2 >= range * range) {
        return out;
    }
    let dist = sqrt(dist2);
    let l = to_light / max(dist, 1e-5);
    let ratio = dist2 / (range * range);
    let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
    var attenuation = window * window / max(dist2, 1e-4);
    if (kind == FWD_KIND_SPOT) {
        let a = clamp(dot(-l, light.dir_kind.xyz) * light.cone.y + light.cone.z, 0.0, 1.0);
        attenuation = attenuation * a * a;
    }
    if (attenuation <= 0.0) {
        return out;
    }
    let b = fwd_brdf(n, v, l, base, roughness, metallic);
    out[0] = b[0] * light.color.rgb * attenuation;
    out[1] = b[1] * light.color.rgb * attenuation;
    return out;
}

struct ForwardDirect {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
};

// A paged probe buffer (LGT-37): a table over the ground plane at the buffer's head names each
// streamed cell's page; a page is FWD_PAGE_HEADER entries (its probe (0, 0, 0) relative to the
// table's corner and spacing; the bits of its dims and flags; the bits of what each shadow
// channel holds), then its probes. The renderer's forward_light::twin reads it term for term.

// The normal of the surface that is lit, for fwd_own_page: fwd_direct and fwd_ambient_irradiance
// set it; zero where nothing has one.
var<private> fwd_probe_normal: vec3<f32>;
// A page, and the one across the opening of its room that a point is in, with its share (LGT-69).
struct FwdOwnPage {
    page: u32,
    other: u32,
    w: f32,
};
// What fwd_own_page found last, and for what.
var<private> fwd_own_known: bool;
var<private> fwd_own_q: vec3<f32>;
var<private> fwd_own_normal: vec3<f32>;
var<private> fwd_own_found: FwdOwnPage;

fn fwd_page_at(q: vec3<f32>) -> u32 {
    let cell = fwd_view_light.probe_origin.w;
    let t = floor(q.xz / cell);
    let dims = fwd_view_light.probe_dims;
    if (t.x < 0.0 || t.y < 0.0 || t.x >= f32(dims.x) || t.y >= f32(dims.z)) {
        return FWD_NO_PAGE;
    }
    let i = u32(t.y) * dims.x + u32(t.x);
    if (i >= arrayLength(&fwd_probes)) {
        return FWD_NO_PAGE;
    }
    return bitcast<u32>(fwd_probes[i].x);
}
// The share of the other side's light at q for the opening whose entries begin at `at`.
fn fwd_opening_weight(at: u32, q: vec3<f32>) -> f32 {
    let n = fwd_probes[at + 1u];
    let u = fwd_probes[at + 2u];
    let r = q - fwd_probes[at].xyz;
    let d = max(dot(r, n.xyz), 0.0);
    let across = abs(dot(r, u.xyz)) - n.w;
    let up = abs(dot(r, cross(n.xyz, u.xyz))) - u.w;
    let beside = max(max(across, up), 0.0);
    var within = select(1.0, 0.0, beside > 0.0);
    if (d > 0.0) {
        within = max(1.0 - beside / (FWD_OPENING_SPREAD * d), 0.0);
    }
    let open = fwd_probes[at + 3u];
    return open.x * open.y * max(1.0 - d / FWD_ROOM_BLEND_M, 0.0) * within;
}
// A room's page and what comes in at q by the opening that gives the most, from the other room's
// page or the leaf cell's.
fn fwd_through_openings(room: u32, leaf: u32, openings: u32, q: vec3<f32>) -> FwdOwnPage {
    var own = FwdOwnPage(room, FWD_NO_PAGE, 0.0);
    if (openings == 0u || openings >= arrayLength(&fwd_probes)) {
        return own;
    }
    let count = min(bitcast<u32>(fwd_probes[openings].x), FWD_OPENINGS_PER_ROOM);
    for (var i = 0u; i < count; i = i + 1u) {
        let at = openings + 1u + FWD_OPENING_ENTRIES * i;
        if (at + FWD_OPENING_ENTRIES > arrayLength(&fwd_probes)) {
            break;
        }
        let w = fwd_opening_weight(at, q);
        if (w > own.w) {
            let other = bitcast<u32>(fwd_probes[at].w);
            own.w = w;
            own.other = select(other, leaf, other == FWD_NO_PAGE);
        }
    }
    return own;
}
// The page that a read at q (relative to the table's corner) begins with (LGT-67): the first room
// of its leaf cell's list that holds it, else the cell's own. A room holds what is in its box drawn
// in a little, and what stands on a surface that faces into the box: a wall's face may lie in the
// box's side, and the position alone does not tell its two sides apart.
fn fwd_find_own_page(q: vec3<f32>) -> FwdOwnPage {
    let t = floor(q.xz / fwd_view_light.probe_origin.w);
    let dims = fwd_view_light.probe_dims;
    if (t.x < 0.0 || t.y < 0.0 || t.x >= f32(dims.x) || t.y >= f32(dims.z)) {
        return FwdOwnPage(FWD_NO_PAGE, FWD_NO_PAGE, 0.0);
    }
    let i = u32(t.y) * dims.x + u32(t.x);
    if (i >= arrayLength(&fwd_probes)) {
        return FwdOwnPage(FWD_NO_PAGE, FWD_NO_PAGE, 0.0);
    }
    let entry = bitcast<vec4<u32>>(fwd_probes[i]);
    let faces = any(fwd_probe_normal != vec3<f32>(0.0));
    let front = q + fwd_probe_normal * FWD_ROOM_FRONT_M;
    for (var k = 0u; k < min(entry.z, FWD_ROOMS_PER_CELL); k = k + 1u) {
        let at = entry.y + 2u * k;
        if (at + 2u > arrayLength(&fwd_probes)) {
            break;
        }
        let lo = fwd_probes[at];
        let corner = fwd_probes[at + 1u];
        let hi = corner.xyz;
        let inset = vec3<f32>(FWD_ROOM_INSET_M);
        let holds = all(q >= lo.xyz + inset) && all(q <= hi - inset);
        if (holds || (faces && all(front >= lo.xyz) && all(front <= hi))) {
            return fwd_through_openings(bitcast<u32>(lo.w), entry.x, bitcast<u32>(corner.w), q);
        }
    }
    return FwdOwnPage(entry.x, FWD_NO_PAGE, 0.0);
}

// fwd_find_own_page, looked up once for a point and its normal: a surface is read for its light and
// for the shadow of each light that the probes hold.
fn fwd_own_page(q: vec3<f32>) -> FwdOwnPage {
    if (!fwd_own_known || any(fwd_own_q != q) || any(fwd_own_normal != fwd_probe_normal)) {
        fwd_own_found = fwd_find_own_page(q);
        fwd_own_q = q;
        fwd_own_normal = fwd_probe_normal;
        fwd_own_known = true;
    }
    return fwd_own_found;
}
fn fwd_page_dims(page: u32) -> vec3<u32> {
    return bitcast<vec4<u32>>(fwd_probes[page + 1u]).xyz;
}
fn fwd_page_coord(page: u32, q: vec3<f32>) -> vec3<f32> {
    let h = fwd_probes[page];
    return (q - h.xyz) / h.w;
}
// An entry index and a weight.
struct FwdPageRead {
    at: u32,
    w: f32,
};
// The page's trilinear corner `corner` around g, clamped to its grid: the probe's first entry
// and weight, weight 0 for an invalid probe or beyond FWD_PROBE_REACH above or below the grid.
fn fwd_page_corner(page: u32, g_in: vec3<f32>, corner: u32) -> FwdPageRead {
    let dims = fwd_page_dims(page);
    let hi = vec3<f32>(dims) - vec3<f32>(1.0);
    if (any(dims == vec3<u32>(0u)) || g_in.y < -FWD_PROBE_REACH || g_in.y > hi.y + FWD_PROBE_REACH) {
        return FwdPageRead(0u, 0.0);
    }
    let g = clamp(g_in, vec3<f32>(0.0), hi);
    let base = min(vec3<u32>(floor(g)), max(dims, vec3<u32>(2u)) - vec3<u32>(2u));
    let t = clamp(g - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
    let c = min(base + o, dims - vec3<u32>(1u));
    let entry = page + FWD_PAGE_HEADER + ((c.z * dims.y + c.y) * dims.x + c.x) * 9u;
    if (entry + 9u > arrayLength(&fwd_probes) || fwd_probes[entry].w < 0.5) {
        return FwdPageRead(0u, 0.0);
    }
    let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
    return FwdPageRead(entry, max(w3.x * w3.y * w3.z, 0.0));
}
// The page read for neighbour `k` of q (0 its own page; 1 across x, 2 across z, 3 both) and its
// weight: with FWD_PAGE_SEAMS a point within half a spacing outside its page's grid on x or z
// blends the neighbouring page by its distance from the border.
fn fwd_page_around(q: vec3<f32>, own: u32, k: u32) -> FwdPageRead {
    let dims = vec3<f32>(fwd_page_dims(own)) - vec3<f32>(1.0);
    let g = fwd_page_coord(own, q);
    var f = vec2<f32>(0.0);
    var d = vec2<f32>(0.0);
    if ((bitcast<u32>(fwd_probes[own + 1u].w) & FWD_PAGE_SEAMS) != 0u) {
        if (g.x < 0.0) { f.x = min(-g.x, 0.5); d.x = -1.0; } else if (g.x > dims.x) { f.x = min(g.x - dims.x, 0.5); d.x = 1.0; }
        if (g.z < 0.0) { f.y = min(-g.z, 0.5); d.y = -1.0; } else if (g.z > dims.z) { f.y = min(g.z - dims.z, 0.5); d.y = 1.0; }
    }
    let s = vec2<f32>(f32(k & 1u), f32(k >> 1u));
    let w = select(1.0 - f.x, f.x, (k & 1u) == 1u) * select(1.0 - f.y, f.y, (k >> 1u) == 1u);
    if (w <= 0.0) {
        return FwdPageRead(FWD_NO_PAGE, 0.0);
    }
    if (k == 0u) {
        return FwdPageRead(own, w);
    }
    let cell = fwd_view_light.probe_origin.w;
    return FwdPageRead(fwd_page_at(q + vec3<f32>(d.x * s.x * cell, 0.0, d.y * s.y * cell)), w);
}
// One page's probes around q, normalised, the weight in .w of coefficient 0 (0: none).
fn fwd_page_sh(page: u32, q: vec3<f32>) -> array<vec4<f32>, 9> {
    var sh: array<vec4<f32>, 9>;
    let g = fwd_page_coord(page, q);
    var sum = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let c = fwd_page_corner(page, g, corner);
        if (c.w <= 0.0) {
            continue;
        }
        for (var i = 0u; i < 9u; i = i + 1u) {
            sh[i] = sh[i] + vec4<f32>(fwd_probes[c.at + i].rgb * c.w, 0.0);
        }
        sum = sum + c.w;
    }
    if (sum <= 1e-6) {
        return sh;
    }
    for (var i = 0u; i < 9u; i = i + 1u) {
        sh[i] = sh[i] / sum;
    }
    sh[0].w = sum;
    return sh;
}
// The light at q read from the page `own` and those it blends with at a border.
fn fwd_pages_sh(q: vec3<f32>, own: u32) -> array<vec4<f32>, 9> {
    var total: array<vec4<f32>, 9>;
    if (own == FWD_NO_PAGE) {
        return total;
    }
    // Away from the border band a point reads its own page alone.
    if (fwd_page_around(q, own, 0u).w >= 1.0) {
        let sh = fwd_page_sh(own, q);
        if (sh[0].w > 0.0) {
            total = sh;
            total[0].w = 1.0;
        }
        return total;
    }
    var weight = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let around = fwd_page_around(q, own, k);
        if (around.at == FWD_NO_PAGE) {
            continue;
        }
        let sh = fwd_page_sh(around.at, q);
        if (sh[0].w <= 0.0) {
            continue;
        }
        for (var i = 0u; i < 9u; i = i + 1u) {
            total[i] = total[i] + vec4<f32>(sh[i].rgb * around.w, 0.0);
        }
        weight = weight + around.w;
    }
    var out: array<vec4<f32>, 9>;
    if (weight > 1e-6) {
        for (var i = 0u; i < 9u; i = i + 1u) {
            out[i] = total[i] / weight;
        }
        out[0].w = weight;
    }
    return out;
}
// The light at p: from its own page, with the other side's blended in by an opening (LGT-69).
fn fwd_paged_sh(p: vec3<f32>) -> array<vec4<f32>, 9> {
    let q = p - fwd_view_light.probe_origin.xyz;
    let own = fwd_own_page(q);
    // One read in a loop, not two in a row: a second copy of it in the shader costs a software
    // device half as much again on every pixel, also where nothing is paged.
    var light: array<vec4<f32>, 9>;
    var page = own.page;
    for (var side = 0u; side < 2u; side = side + 1u) {
        let sh = fwd_pages_sh(q, page);
        if (side == 0u || light[0].w <= 0.0) {
            light = sh;
        } else if (sh[0].w > 0.0) {
            for (var i = 0u; i < 9u; i = i + 1u) {
                light[i] = light[i] * (1.0 - own.w) + sh[i] * own.w;
            }
        }
        if (own.w <= 0.0) {
            break;
        }
        page = own.other;
    }
    return light;
}
// What a page without a channel for a light says of it: these shaders ask for the sun alone, which such
// a page sees whole. Lighting's resolve has more to say of a lamp (LGT-73).
fn fwd_channel_missing(page: u32, code: u32) -> f32 {
    return 1.0;
}
// The static visibility at q of the light whose channel code is `code`, read from the page `own` and
// those it blends with at a border; -1 where no page covers q. Of a light that a page has no channel
// for it says channel_missing. So does one that has it and no valid probe near q, unless `known`: then it does not
// count.
fn fwd_pages_visibility(q: vec3<f32>, own: u32, code: u32, known: bool) -> f32 {
    if (own == FWD_NO_PAGE) {
        return -1.0;
    }
    var total = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let around = fwd_page_around(q, own, k);
        let page = around.at;
        if (page == FWD_NO_PAGE) {
            continue;
        }
        let lights = bitcast<vec4<u32>>(fwd_probes[page + 2u]);
        var channel = 4u;
        for (var c = 0u; c < 4u; c = c + 1u) {
            if (lights[c] == code && channel == 4u) {
                channel = c;
            }
        }
        var v = fwd_channel_missing(page, code);
        if (channel < 4u) {
            let g = fwd_page_coord(page, q);
            var sum = 0.0;
            var cw = 0.0;
            for (var corner = 0u; corner < 8u; corner = corner + 1u) {
                let c = fwd_page_corner(page, g, corner);
                if (c.w <= 0.0) {
                    continue;
                }
                sum = sum + fwd_probes[c.at + 1u + channel].w * c.w;
                cw = cw + c.w;
            }
            if (cw > 1e-6) {
                v = sum / cw;
            } else if (known) {
                continue;
            }
        }
        total = total + v * around.w;
        weight = weight + around.w;
    }
    if (weight <= 1e-6) {
        return -1.0;
    }
    return total / weight;
}
// The paged probes' static visibility of the light whose channel code is `code`: 1 from a page
// without a channel for it or without a valid probe near p, and where no page covers p.
fn fwd_paged_visibility(p: vec3<f32>, code: u32) -> f32 {
    if (code == 0u) {
        return 1.0;
    }
    let q = p - fwd_view_light.probe_origin.xyz;
    let own = fwd_own_page(q);
    var seen = -1.0;
    var page = own.page;
    for (var side = 0u; side < 2u; side = side + 1u) {
        let v = fwd_pages_visibility(q, page, code, own.w > 0.0);
        if (seen < 0.0) {
            seen = v;
        } else if (v >= 0.0) {
            seen = seen * (1.0 - own.w) + v * own.w;
        }
        if (own.w <= 0.0) {
            break;
        }
        page = own.other;
    }
    return select(seen, 1.0, seen < 0.0);
}

// Light 0's static visibility at p from the probes (LGT-23): coefficient 1's w blended over the
// valid probes as fwd_probe_sh blends them, a point up to half a spacing outside the grid taking
// the nearest probes; 1 without FWD_PROBE_SUN_SHADOW or farther out.
fn fwd_probe_sun(p: vec3<f32>) -> f32 {
    if ((fwd_view_light.counts.y & FWD_PROBE_SUN_SHADOW) == 0u || fwd_view_light.probe_dims.w == 0u) {
        return 1.0;
    }
    if ((fwd_view_light.counts.y & FWD_PROBES_PAGED) != 0u) {
        return fwd_paged_visibility(p, FWD_CHANNEL_SUN);
    }
    let dims = fwd_view_light.probe_dims.xyz;
    let hi = vec3<f32>(dims) - vec3<f32>(1.0);
    let outside = (p - fwd_view_light.probe_origin.xyz) / fwd_view_light.probe_origin.w;
    if (any(outside < vec3<f32>(-FWD_PROBE_REACH)) || any(outside > hi + vec3<f32>(FWD_PROBE_REACH))) {
        return 1.0;
    }
    let g = clamp(outside, vec3<f32>(0.0), hi);
    let base = min(vec3<u32>(floor(g)), max(dims, vec3<u32>(2u)) - vec3<u32>(2u));
    let t = clamp(g - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    var sum = 0.0;
    var weight = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let c = min(base + o, dims - vec3<u32>(1u));
        let index = (c.z * dims.y + c.y) * dims.x + c.x;
        if ((index + 1u) * 9u > arrayLength(&fwd_probes) || fwd_probes[index * 9u].w < 0.5) {
            continue;
        }
        let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
        let w = w3.x * w3.y * w3.z;
        if (w <= 0.0) {
            continue;
        }
        sum = sum + fwd_probes[index * 9u + 1u].w * w;
        weight = weight + w;
    }
    if (weight <= 1e-6) {
        return 1.0;
    }
    return sum / weight;
}

// Direct light at world point p seen along v with normal n, for a fragment at `pixel`
// (render pixels, @builtin(position).xy): ForwardLight's directional lights, light 0 through
// the view's cascades and the sun occlusion map, then the local lights in the pixel's froxel.
// Each times n.l.
fn fwd_direct(p: vec3<f32>, n: vec3<f32>, v: vec3<f32>, pixel: vec2<f32>, base: vec3<f32>, roughness: f32, metallic: f32) -> ForwardDirect {
    var out: ForwardDirect;
    fwd_probe_normal = n;
    let view_depth = fwd_view_distance(p);
    let phi = fwd_ign(pixel, 3.0) * 2.0 * FWD_PI;
    let dirs = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < dirs; i = i + 1u) {
        let light = fwd_light.dirs[i];
        let l = -light.dir.xyz;
        let b = fwd_brdf(n, v, l, base, roughness, metallic);
        var shadow = 1.0;
        if (i == 0u) {
            shadow = fwd_sun_shadow(p, n, l, view_depth, phi) * fwd_sun_occlusion(p) * fwd_probe_sun(p);
        }
        out.diffuse = out.diffuse + b[0] * light.color.rgb * shadow;
        out.specular = out.specular + b[1] * light.color.rgb * shadow;
    }
    if ((fwd_view_light.counts.y & FWD_LOCAL_LIGHTS) == 0u) {
        return out;
    }
    let cells = arrayLength(&fwd_froxels);
    let froxel = fwd_froxels[min(fwd_froxel(pixel, view_depth), cells - 1u)];
    let total = arrayLength(&fwd_froxel_lights);
    let slots = arrayLength(&fwd_lights);
    let count = min(froxel.y, fwd_view_light.grid.w);
    for (var i = 0u; i < count; i = i + 1u) {
        let at = froxel.x + i;
        if (at >= total) {
            break;
        }
        let slot = fwd_froxel_lights[at];
        if (slot >= slots) {
            continue;
        }
        let b = fwd_local(fwd_lights[slot], p, n, v, base, roughness, metallic);
        out.diffuse = out.diffuse + b[0];
        out.specular = out.specular + b[1];
    }
    return out;
}

// Lighting's sh_basis, probe_sh, sh_radiance and sh_irradiance over forward.probes: the probe
// blend is gated by FWD_PROBES and skips probes past the buffer's end.
fn fwd_sh_basis(d: vec3<f32>) -> array<f32, 9> {
    return array<f32, 9>(
        0.282095,
        0.488603 * d.y, 0.488603 * d.z, 0.488603 * d.x,
        1.092548 * d.x * d.y, 1.092548 * d.y * d.z, 0.315392 * (3.0 * d.z * d.z - 1.0),
        1.092548 * d.x * d.z, 0.546274 * (d.x * d.x - d.y * d.y));
}
fn fwd_probe_sh(p: vec3<f32>) -> array<vec4<f32>, 9> {
    var out: array<vec4<f32>, 9>;
    if ((fwd_view_light.counts.y & FWD_PROBES) == 0u) {
        return out;
    }
    let dims = fwd_view_light.probe_dims.xyz;
    if (fwd_view_light.probe_dims.w == 0u) {
        return out;
    }
    if ((fwd_view_light.counts.y & FWD_PROBES_PAGED) != 0u) {
        return fwd_paged_sh(p);
    }
    let g = (p - fwd_view_light.probe_origin.xyz) / fwd_view_light.probe_origin.w;
    let hi = vec3<f32>(dims) - vec3<f32>(1.0);
    if (any(g < vec3<f32>(0.0)) || any(g > hi)) {
        return out;
    }
    let base = min(vec3<u32>(floor(g)), max(dims, vec3<u32>(2u)) - vec3<u32>(2u));
    let t = clamp(g - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    var weight = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let c = min(base + o, dims - vec3<u32>(1u));
        let index = (c.z * dims.y + c.y) * dims.x + c.x;
        if ((index + 1u) * 9u > arrayLength(&fwd_probes)) {
            continue;
        }
        let first = fwd_probes[index * 9u];
        if (first.w < 0.5) {
            continue;
        }
        let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
        let w = w3.x * w3.y * w3.z;
        if (w <= 0.0) {
            continue;
        }
        for (var k = 0u; k < 9u; k = k + 1u) {
            out[k] = out[k] + vec4<f32>(fwd_probes[index * 9u + k].rgb * w, 0.0);
        }
        weight = weight + w;
    }
    if (weight > 1e-6) {
        for (var k = 0u; k < 9u; k = k + 1u) {
            out[k] = out[k] / weight;
        }
        out[0].w = weight;
    }
    return out;
}
fn fwd_sh_radiance(sh: array<vec4<f32>, 9>, d: vec3<f32>) -> vec3<f32> {
    let b = fwd_sh_basis(d);
    var out = vec3<f32>(0.0);
    for (var k = 0u; k < 9u; k = k + 1u) {
        out = out + sh[k].rgb * b[k];
    }
    return max(out, vec3<f32>(0.0));
}
fn fwd_sh_irradiance(sh: array<vec4<f32>, 9>, n: vec3<f32>) -> vec3<f32> {
    let b = fwd_sh_basis(n);
    var out = vec3<f32>(0.0);
    for (var k = 0u; k < 9u; k = k + 1u) {
        var a = FWD_PI / 4.0;
        if (k == 0u) {
            a = FWD_PI;
        } else if (k < 4u) {
            a = 2.0 * FWD_PI / 3.0;
        }
        out = out + sh[k].rgb * b[k] * a;
    }
    return max(out, vec3<f32>(0.0));
}

// The probes where they cover the point (sh[0].w > 0), else the sky: lighting's
// ambient_irradiance and ambient_radiance, given the blend once.
fn fwd_irradiance_from(sh: array<vec4<f32>, 9>, n: vec3<f32>) -> vec3<f32> {
    if (sh[0].w > 0.0) {
        return fwd_sh_irradiance(sh, n);
    }
    return fwd_sky_irradiance(n);
}
fn fwd_radiance_from(sh: array<vec4<f32>, 9>, d: vec3<f32>) -> vec3<f32> {
    if (sh[0].w > 0.0) {
        return fwd_sh_radiance(sh, d);
    }
    return fwd_sky_radiance(d);
}
// fwd_radiance_from for a reflection: the sky as a lobe of `roughness` sees it (LGT-56).
fn fwd_reflection_from(sh: array<vec4<f32>, 9>, d: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (sh[0].w > 0.0) {
        return fwd_sh_radiance(sh, d);
    }
    return mix(fwd_light.sky_down.rgb, fwd_light.sky_up.rgb, refl_sky_share(d.y, roughness));
}
fn fwd_ambient_irradiance(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    fwd_probe_normal = n;
    return fwd_irradiance_from(fwd_probe_sh(p), n);
}
fn fwd_ambient_radiance(p: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return fwd_radiance_from(fwd_probe_sh(p), d);
}
"#,
    capture_wgsl!(),
    r#"
@group(2) @binding(17) var<uniform> fwd_captures: ReflectionCaptures;
@group(2) @binding(18) var fwd_capture_cubes: texture_cube_array<f32>;
@group(2) @binding(19) var fwd_capture_sampler: sampler;

// The view's capture mask at p (LGT-26): its froxel's two words when the block has lists and
// they are in the index buffer, else every capture.
fn fwd_capture_mask(p: vec3<f32>) -> vec2<u32> {
    if ((fwd_captures.counts.y & REFL_FROXEL_LISTS) == 0u) {
        return vec2<u32>(0xffffffffu);
    }
    let q = (u_view.view_m * vec4<f32>(p, 1.0)).xyz;
    let f = refl_froxel(view_centred(q), vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]), u_view.viewport.xy,
        fwd_captures.froxels, fwd_captures.froxel_maths);
    let at = fwd_captures.counts.z + 2u * f;
    if (at + 1u >= arrayLength(&fwd_froxel_lights)) {
        return vec2<u32>(0xffffffffu);
    }
    return vec2<u32>(fwd_froxel_lights[at], fwd_froxel_lights[at + 1u]);
}

// Reflected radiance along unit d from p for a surface of `roughness` (LGT-17): the view's
// reflection captures in order, each adding its share of what the ones before it left, then
// what remains from the probes `sh` or the sky (fwd_reflection_from). With the lists (LGT-26)
// only the captures marked in p's froxel. With no capture it is fwd_reflection_from exactly.
// crate::captures::CaptureBlock::specular_masked is the CPU twin.
fn fwd_specular_radiance(p: vec3<f32>, d: vec3<f32>, roughness: f32, sh: array<vec4<f32>, 9>) -> vec3<f32> {
    var color = vec3<f32>(0.0);
    var acc = 0.0;
    let count = min(fwd_captures.counts.x, REFL_MAX_CAPTURES);
    var mask = vec2<u32>(0u);
    if (count > 0u) {
        mask = fwd_capture_mask(p);
    }
    for (var word = 0u; word < 2u; word = word + 1u) {
        var bits = mask[word];
        loop {
            if (bits == 0u || acc >= REFL_ACCUMULATED) {
                break;
            }
            let i = word * 32u + countTrailingZeros(bits);
            bits = bits & (bits - 1u);
            if (i >= count) {
                break;
            }
            let c = fwd_captures.captures[i];
            let w = refl_capture_weight(c, p);
            if (w > 0.0) {
                let lod = refl_capture_lod(c, p, d, roughness, fwd_captures.counts.y);
                let s = textureSampleLevel(fwd_capture_cubes, fwd_capture_sampler, refl_capture_dir(c, p, d), i32(c.slot.x), lod).rgb;
                let share = (1.0 - acc) * w;
                color = color + s * share;
                acc = acc + share;
            }
        }
    }
    if (acc < 1.0) {
        color = color + (1.0 - acc) * fwd_reflection_from(sh, d, roughness);
    }
    return color;
}
"#
);

/// The participating-media contract (ENV-18), after [`VIEW_WGSL`]: the grid a view's media
/// target is laid on and the fog's sample point in each froxel, for a writer
/// ([`crate::media`]). The including shader declares `media_grid` (a uniform `MediaGrid`) and,
/// to call `media_add`, `media_target` (`array<atomic<u32>>`, read-write storage), at bindings
/// of its own group ([`crate::media::media_layout_entries`]), and calls `media_frame()` once
/// before any invocation branches. `media_froxel_point` is the fog's `fog_froxel_point_at` with
/// the grid's jitter, term for term; [`crate::media::MediaGrid::froxel_point`] is its CPU copy.
pub const MEDIA_WGSL: &str = r#"
struct MediaGrid {
    // Tiles x, y, slices (0: no target), tile size in render pixels.
    grid: vec4<u32>,
    // Far distance in metres, near plane in metres, fixed-point units a metre, 0.
    depth: vec4<f32>,
    // This frame's jitter in froxels, 0.
    jitter: vec4<f32>,
};

const MEDIA_FIXED_PER_M: f32 = 65536.0;

// The grid and the view as the helpers below need them, loaded once (`media_frame()`) before
// any invocation branches or returns, so no uniform is read in a branch a whole group may skip.
struct MediaFrame {
    grid: MediaGrid,
    inv_view_proj: mat4x4<f32>,
    view_m: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,
    eye: vec3<f32>,
};

fn media_frame() -> MediaFrame {
    var f: MediaFrame;
    f.grid = media_grid;
    f.inv_view_proj = u_view.inv_view_proj;
    f.view_m = u_view.view_m;
    f.view_proj = u_view.view_proj;
    f.viewport = u_view.viewport;
    f.eye = u_view.camera_pos.xyz;
    return f;
}

fn media_slice_depth(f: MediaFrame, s: f32) -> f32 {
    let u = s / f32(f.grid.grid.z);
    return f.grid.depth.x * u * u;
}

// The continuous slice coordinate of a view depth (slice s spans [s, s + 1)).
fn media_slice_of(f: MediaFrame, view_depth: f32) -> f32 {
    return f32(f.grid.grid.z) * sqrt(max(view_depth, 0.0) / f.grid.depth.x);
}

fn media_index(f: MediaFrame, id: vec3<u32>) -> u32 {
    return (id.z * f.grid.grid.y + id.y) * f.grid.grid.x + id.x;
}

// Where the fog samples froxel id this frame, relative to the scene origin.
fn media_froxel_point(f: MediaFrame, id: vec3<u32>) -> vec3<f32> {
    let c = (vec2<f32>(f32(id.x), f32(id.y)) + vec2<f32>(0.5) + f.grid.jitter.xy)
        * f32(f.grid.grid.w);
    let pixel = min(c, f.viewport.xy - vec2<f32>(0.5));
    let uv = pixel * f.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = f.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = f.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    let cos = max(-(f.view_m * vec4<f32>(dir, 0.0)).z, 1e-4);
    let depth = max(media_slice_depth(f, f32(id.z) + 0.5 + f.grid.jitter.z), f.grid.depth.y);
    return f.eye + dir * (depth / cos);
}

// crate::media::media_fixed.
fn media_fixed(per_m: f32) -> u32 {
    if (!(per_m > 0.0)) {
        return 0u;
    }
    let v = floor(per_m * MEDIA_FIXED_PER_M + 0.5);
    if (v >= 4294967040.0) {
        return 0xffffffffu;
    }
    return u32(v);
}

// Adds a medium (extinction and scattering coefficient, per metre) to froxel `i`.
fn media_add(i: u32, extinction: f32, scattering: vec3<f32>) {
    let at = i * 4u;
    if (at + 3u >= arrayLength(&media_target)) {
        return;
    }
    atomicAdd(&media_target[at], media_fixed(extinction));
    atomicAdd(&media_target[at + 1u], media_fixed(scattering.x));
    atomicAdd(&media_target[at + 2u], media_fixed(scattering.y));
    atomicAdd(&media_target[at + 3u], media_fixed(scattering.z));
}
"#;

/// The fog part of the forward contract (ENV-19), after [`VIEW_WGSL`]: group 2 bindings
/// 10..=12 ([`crate::forward_light::forward_fog_layout_entries`]). `fwd_fog_at` is the fog
/// between the eye and a view depth at a render pixel, as the environment's opaque composite
/// reads it; `fwd_fog_apply` puts it in front of a premultiplied colour drawn with the blend
/// `src + dst·(1 − src.a)`. [`crate::forward_light::twin::fog_apply`] is its CPU copy.
pub const FORWARD_FOG_WGSL: &str = r#"
struct ForwardFog {
    // Tiles x, y, slices (0: no fog), tile size in render pixels.
    grid: vec4<u32>,
    // Far distance in metres, 0, 0, 0.
    params: vec4<f32>,
};
@group(2) @binding(10) var<uniform> fwd_fog: ForwardFog;
@group(2) @binding(11) var fwd_fog_volume: texture_3d<f32>;
@group(2) @binding(12) var fwd_fog_sampler: sampler;

// In-scattered light (rgb) and transmittance (a) from the eye to `view_depth` (clamped to the
// far distance) at render pixel `px`. The volume holds each slice's far side, so it is read
// half a slice back; inside the first slice the fog fades to nothing at the eye.
fn fwd_fog_at(px: vec2<f32>, view_depth: f32) -> vec4<f32> {
    let n = f32(fwd_fog.grid.z);
    let far = fwd_fog.params.x;
    let s = n * sqrt(max(min(view_depth, far), 0.0) / far);
    let u = px / (vec2<f32>(fwd_fog.grid.xy) * f32(fwd_fog.grid.w));
    let v = textureSampleLevel(fwd_fog_volume, fwd_fog_sampler, vec3<f32>(u, max(s - 0.5, 0.5) / n), 0.0);
    let k = clamp(s, 0.0, 1.0);
    return vec4<f32>(v.rgb * k, 1.0 - k * (1.0 - v.a));
}

// A premultiplied colour (c, a) at `position` (relative to the scene origin) and render pixel
// `px`, with the fog in front of it: (T c + a S, a). What lies behind already holds the fog up
// to its own depth, so the blend needs nothing else. Unchanged when the view has no fog.
fn fwd_fog_apply(color: vec4<f32>, position: vec3<f32>, px: vec2<f32>) -> vec4<f32> {
    if (fwd_fog.grid.z == 0u) {
        return color;
    }
    let f = fwd_fog_at(px, -(u_view.view_m * vec4<f32>(position, 1.0)).z);
    return vec4<f32>(color.rgb * f.a + f.rgb * color.a, color.a);
}
"#;

/// The volume part of the forward contract (LGT-16), after [`FORWARD_LIGHT_WGSL`]: group 2
/// bindings 13..=15 ([`crate::forward_light::forward_volume_layout_entries`]); the sampler at 15 is
/// the renderer's linear clamping one, as the fog part's at 12.
/// `fwd_volume_irradiance` is the diffuse light for a normal at a point and
/// `fwd_volume_isotropic` the mean radiance there, each from the directional lights and the
/// volume's coefficients, four reads of the volume a block; without a published volume they
/// are the directional lights unshadowed and the forward ambient.
/// [`crate::forward_light::twin::volume_irradiance`] and its neighbours are the CPU copy.
pub const FORWARD_VOLUME_WGSL: &str = r#"
struct ForwardVolume {
    // Cells x, y, z (0: no volume), 0.
    grid: vec4<u32>,
    // Near distance (m), slices per unit of ln(d / near) or per metre, cell size in render
    // pixels, 0.
    params: vec4<f32>,
};
@group(2) @binding(13) var<uniform> fwd_volume: ForwardVolume;
@group(2) @binding(14) var fwd_volume_tex: texture_2d_array<f32>;
@group(2) @binding(15) var fwd_volume_sampler: sampler;

const FWD_SH_Y0: f32 = 0.282095;
const FWD_SH_Y1: f32 = 0.488603;

// Continuous cell coordinates of world point p (relative to the scene origin) at render pixel
// px: cell (x, y, z) spans [x, x + 1) and so on.
fn fwd_volume_coord(p: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
    let near = max(fwd_volume.params.x, 1e-6);
    let depth = fwd_view_distance(p);
    var k = (depth - near) * fwd_volume.params.y;
    if (u_view.camera_pos.w > 0.5) {
        k = log(max(depth, 1e-6) / near) * fwd_volume.params.y;
    }
    return vec3<f32>(max(px, vec2<f32>(0.0)) / max(fwd_volume.params.z, 1e-6), k);
}

// Block b at coordinates c: bilinear within the block, held half a texel inside it, and
// linear between the two nearest layers.
fn fwd_volume_block(b: u32, c: vec3<f32>) -> vec4<f32> {
    let dims = vec3<f32>(max(fwd_volume.grid.xyz, vec3<u32>(1u)));
    let xy = clamp(c.xy, vec2<f32>(0.5), dims.xy - vec2<f32>(0.5));
    let uv = vec2<f32>((xy.x + f32(b) * dims.x) / (4.0 * dims.x), xy.y / dims.y);
    let z = clamp(c.z - 0.5, 0.0, dims.z - 1.0);
    let z0 = floor(z);
    let z1 = min(z0 + 1.0, dims.z - 1.0);
    let a = textureSampleLevel(fwd_volume_tex, fwd_volume_sampler, uv, i32(z0), 0.0);
    let n = textureSampleLevel(fwd_volume_tex, fwd_volume_sampler, uv, i32(z1), 0.0);
    return mix(a, n, z - z0);
}

// The volume's coefficients at p: [0] L0 rgb and the visibility of directional light 0, [1],
// [2], [3] the L1 coefficients of y, z and x.
fn fwd_volume_at(p: vec3<f32>, px: vec2<f32>) -> array<vec4<f32>, 4> {
    let c = fwd_volume_coord(p, px);
    return array<vec4<f32>, 4>(
        fwd_volume_block(0u, c), fwd_volume_block(1u, c),
        fwd_volume_block(2u, c), fwd_volume_block(3u, c));
}

// The directional lights on normal n by max(n.l, 0), light 0 times `visibility`.
fn fwd_volume_directional(n: vec3<f32>, visibility: f32) -> vec3<f32> {
    var out = vec3<f32>(0.0);
    let dirs = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < dirs; i = i + 1u) {
        let light = fwd_light.dirs[i];
        let s = select(1.0, visibility, i == 0u);
        out = out + light.color.rgb * (max(dot(n, -light.dir.xyz), 0.0) * s);
    }
    return out;
}

// Diffuse irradiance on normal n (unit) at p: the directional lights (light 0 shadowed by the
// volume) and the volume's L0 and L1 convolved with the cosine lobe, clamped at 0.
fn fwd_volume_irradiance(p: vec3<f32>, n: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
    if (fwd_volume.grid.z == 0u) {
        return fwd_volume_directional(n, 1.0) + fwd_ambient_irradiance(p, n);
    }
    let c = fwd_volume_at(p, px);
    let l1 = 2.0 * FWD_PI / 3.0 * FWD_SH_Y1;
    let sh = FWD_PI * FWD_SH_Y0 * c[0].rgb + l1 * (c[1].rgb * n.y + c[2].rgb * n.z + c[3].rgb * n.x);
    return max(sh, vec3<f32>(0.0)) + fwd_volume_directional(n, c[0].w);
}

// The mean radiance over the sphere at p, for scatterers that send light every way alike.
fn fwd_volume_isotropic(p: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
    var ambient = vec3<f32>(0.0);
    var visibility = 1.0;
    if (fwd_volume.grid.z == 0u) {
        let sh = fwd_probe_sh(p);
        ambient = select(0.5 * (fwd_light.sky_up.rgb + fwd_light.sky_down.rgb), max(FWD_SH_Y0 * sh[0].rgb, vec3<f32>(0.0)), sh[0].w > 0.0);
    } else {
        let c0 = fwd_volume_block(0u, fwd_volume_coord(p, px));
        ambient = max(FWD_SH_Y0 * c0.rgb, vec3<f32>(0.0));
        visibility = c0.w;
    }
    var out = ambient;
    let dirs = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < dirs; i = i + 1u) {
        let s = select(1.0, visibility, i == 0u);
        out = out + fwd_light.dirs[i].color.rgb * (s / (4.0 * FWD_PI));
    }
    return out;
}
"#;

/// Forward shading of translucent surfaces (REND-07), after [`FORWARD_LIGHT_WGSL`]:
/// `translucent_shade`, which the default translucent pipelines and materials' translucent
/// modules share. [`crate::translucency::twin`] is its CPU copy.
pub const TRANSLUCENT_WGSL: &str = r#"
const TRANSLUCENT_PI: f32 = 3.14159265;
const TRANSLUCENT_LIT: u32 = 2u;
const TRANSLUCENT_BLEND_SHIFT: u32 = 2u;
const TRANSLUCENT_PRESERVE_SPECULAR: u32 = 16u;
const TRANSLUCENT_DEFAULT_OPTIONS: u32 = 18u;

struct TranslucentSurface {
    base_color: vec3<f32>,
    roughness: f32,
    metallic: f32,
    emissive: vec3<f32>,
    opacity: f32,
    // Unit; facing the viewer on two-sided back faces.
    normal: vec3<f32>,
    // Unit, from the surface to the camera.
    view_dir: vec3<f32>,
    // World position relative to the scene origin (LGT-14).
    position: vec3<f32>,
    // The fragment's @builtin(position).xy: its froxel and the shadow filter's rotation.
    pixel: vec2<f32>,
};

// Unit vector from `world` to the camera; the view's forward axis for orthographic views.
fn tl_view_dir(world: vec3<f32>) -> vec3<f32> {
    if (u_view.camera_pos.w == 0.0) {
        return normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    }
    return normalize(u_view.camera_pos.xyz - world);
}

// Premultiplied colour for the pass's blend (src + dst * (1 - src.a)).
// Lit: D = direct diffuse (directional lights, light 0 shadowed; local lights)
//          + ambient irradiance (probes or sky) * base * (1 - metallic) / pi,
//      S = direct specular + reflected radiance (captures, then probes or sky) * env_brdf,
//      F = mean of env_brdf, the share of light the surface reflects.
// Unlit: D = base, S = 0, F = 0.
// Alpha with preserve specular: (a D + S + E, a + (1 - a) F): reflection and emission do not
// fade with opacity, and the reflected share no longer passes through.
// Alpha without it: ((D + S + E) a, a). Additive: ((D + S + E) a, 0).
fn translucent_shade(s: TranslucentSurface, options: u32) -> vec4<f32> {
    let a = clamp(s.opacity, 0.0, 1.0);
    let base = clamp(s.base_color, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive = max(s.emissive, vec3<f32>(0.0));
    var diffuse = base;
    var specular = vec3<f32>(0.0);
    var reflectance = 0.0;
    if ((options & TRANSLUCENT_LIT) != 0u) {
        let n = s.normal;
        let v = s.view_dir;
        let roughness = clamp(s.roughness, 0.0, 1.0);
        let metallic = clamp(s.metallic, 0.0, 1.0);
        let direct = fwd_direct(s.position, n, v, s.pixel, base, roughness, metallic);
        diffuse = direct.diffuse;
        specular = direct.specular;
        let nv = max(dot(n, v), 1e-4);
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let env = fwd_env_brdf(f0, roughness, nv);
        let sh = fwd_probe_sh(s.position);
        diffuse = diffuse + fwd_irradiance_from(sh, n) * base * (1.0 - metallic) / TRANSLUCENT_PI;
        specular = specular + fwd_specular_radiance(s.position, reflect(-v, n), roughness, sh) * env;
        reflectance = clamp((env.x + env.y + env.z) / 3.0, 0.0, 1.0);
    }
    let blend = (options >> TRANSLUCENT_BLEND_SHIFT) & 3u;
    if (blend == 1u) {
        return vec4<f32>((diffuse + specular + emissive) * a, 0.0);
    }
    if ((options & TRANSLUCENT_PRESERVE_SPECULAR) != 0u) {
        return vec4<f32>(diffuse * a + specular + emissive, a + (1.0 - a) * reflectance);
    }
    return vec4<f32>((diffuse + specular + emissive) * a, a);
}
"#;

/// The renderer's default translucent material (REND-07), after [`GBUFFER_WGSL`],
/// [`FORWARD_FOG_WGSL`] and [`TRANSLUCENT_WGSL`]; the fog in front of it since ENV-19.
pub const TRANSLUCENT_DEFAULT_WGSL: &str = r#"
// The renderer's default translucent material: the GPU scene's entry (base colour alpha is the
// opacity) and the instance's overrides, with the default options.
@fragment
fn fs_translucent_default(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let slot = in.ids.x;
    if (view_fades() && view_faded_out(in.clip, instance_flags(slot))) {
        discard;
    }
    let material = materials[instance_material(slot)];
    let tint = instance_tint(slot);
    var s: TranslucentSurface;
    s.base_color = material.base_color.rgb * tint.rgb;
    s.opacity = material.base_color.a * tint.a;
    s.emissive = material.emissive.rgb + instance_emission(slot);
    s.roughness = material.params.x;
    s.metallic = material.params.y;
    var n = normalize(in.normal);
    if (!front) {
        n = -n;
    }
    s.normal = n;
    // The world position from the fragment's own depth, as the deferred lighting rebuilds it.
    let ndc = vec2<f32>(in.clip.x * u_view.viewport.z * 2.0 - 1.0, 1.0 - in.clip.y * u_view.viewport.w * 2.0);
    let h = u_view.inv_view_proj * vec4<f32>(ndc, in.clip.z, 1.0);
    let world = h.xyz / h.w;
    s.view_dir = tl_view_dir(world);
    s.position = world;
    s.pixel = in.clip.xy;
    return fwd_fog_apply(translucent_shade(s, TRANSLUCENT_DEFAULT_OPTIONS), world, in.clip.xy);
}
"#;

#[cfg(test)]
mod draw_entry_tests {
    use super::*;

    #[test]
    fn draw_entries_round_trip() {
        for (slot, lod, fade) in [
            (0, 0, 0),
            (0x0fff_ffff, 3, 0),
            (17, 7, 0),
            (0, 0, 1),
            (DRAW_FADE_MAX_SLOT, 2, 15),
            (123_456, 1, 8),
        ] {
            let entry = draw_entry(slot, lod, fade).unwrap();
            assert_eq!(decode_draw_entry(entry), (slot, lod, fade));
            assert_eq!(entry & DRAW_FADE != 0, fade != 0);
        }
        // An entry without the flag reads as it always has: `slot | lod << 28`.
        assert_eq!(draw_entry(5, 2, 0), Some(5 | 2 << 28));
        assert_eq!(draw_entry(DRAW_FADE_MAX_SLOT + 1, 0, 3), None);
        assert_eq!(draw_entry(0, 8, 0), None);
        assert_eq!(draw_entry(0, 0, 16), None);
    }

    #[test]
    fn the_scene_prelude_has_the_helpers() {
        for name in [
            "fn draw_slot(",
            "fn draw_lod(",
            "fn draw_fade(",
            "fn screen_door(",
            "fn mesh_faded_out(",
        ] {
            assert!(SCENE_WGSL.contains(name), "{name}");
        }
    }
}
