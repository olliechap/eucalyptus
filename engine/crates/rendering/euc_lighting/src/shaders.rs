//! WGSL for the lighting passes. Every source is prefixed with the renderer's `VIEW_WGSL`
//! (group 0, the view uniforms), [`COMMON_WGSL`] and [`BRDF_WGSL`]; the SSGI, SSR and resolve
//! shaders also take [`AMBIENT_WGSL`], and the resolve [`LTC_WGSL`].

/// The flags the lean resolve ([`lean`]) reads: ambient occlusion, the sun's and the local lights'
/// shadow maps, the sun occlusion map, and the sky's SH and cubemap.
pub(crate) const LEAN_FLAGS: u32 = 1 | 8 | 16 | 1024 | 2048 | 4096;

/// A resolve source with every other flag off, and no area lights or debug views, so the
/// shader compiler drops their code (LGT-61). A phone's GPU pays for code a pixel does not run: it
/// needs registers for all of it, and runs fewer pixels at once.
pub(crate) fn lean(source: &str) -> String {
    source
        .replace(
            "lighting.counts.w",
            &format!("(lighting.counts.w & {LEAN_FLAGS}u)"),
        )
        .replace(LEAN_AREA, "if (false) {")
        .replace(LEAN_DEBUG, "let debug = 0u;")
        .replace(LEAN_DEBUG_SWITCH, "switch 0u {")
}

const LEAN_AREA: &str = "if (kind >= KIND_QUAD) {";
const LEAN_DEBUG: &str = "let debug = lighting.misc.w;";
const LEAN_DEBUG_SWITCH: &str = "switch debug {";

/// Shared declarations: the lighting uniform block, packed lights, shadow layers, depth and
/// position helpers, noise and sampling.
pub const COMMON_WGSL: &str = r#"
const PI: f32 = 3.14159265;

struct DirLight {
    // Direction the light travels, angular radius.
    dir: vec4<f32>,
    // Linear colour times lux, 1 when it uses the cascades.
    color: vec4<f32>,
};

struct Cascade {
    view_proj: mat4x4<f32>,
    // Texel size (m), depth range (m), far split, 0.
    params: vec4<f32>,
};

struct Lighting {
    // Directional lights, light slots, cascades, flags.
    counts: vec4<u32>,
    // Froxels x, y, z, most lights per froxel.
    grid: vec4<u32>,
    // Near, far, slice scale, tile size in pixels.
    cluster: vec4<f32>,
    // Index capacity, local shadow layers, filter samples, debug view.
    misc: vec4<u32>,
    sky_up: vec4<f32>,
    sky_down: vec4<f32>,
    splits: vec4<f32>,
    // Cascade resolution, local resolution, cascade fade fraction, filter radius in texels.
    shadow: vec4<f32>,
    // Radius (m), directions, steps, strength.
    ao: vec4<f32>,
    // Rays, steps, trace distance (m), thickness (m).
    gi: vec4<f32>,
    // Frame index, SSR steps, SSR roughness limit, 0.
    frame: vec4<f32>,
    // Probe volume origin (relative to the scene origin), spacing.
    probe_origin: vec4<f32>,
    // Probe counts x, y, z, total.
    probe_dims: vec4<u32>,
    // Sun normal bias and constant bias in texels, contact shadow length (m), contact steps.
    sun_bias: vec4<f32>,
    dirs: array<DirLight, 4>,
    cascades: array<Cascade, 4>,
    // The sun occlusion map's centre (relative to the scene origin; y is its plane) and
    // extent in metres; the direction it was made along and its fade height.
    occlusion_map: vec4<f32>,
    occlusion_dir: vec4<f32>,
    // The sky's radiance as L2 SH when FLAG_SKY_SH is set; .w of the first is the sky
    // cubemap's last mip.
    sky_sh: array<vec4<f32>, 9>,
    // What each of the probe volume's shadow channels holds when FLAG_PROBE_SHADOW is set
    // (LGT-23): 0 none, LIGHTMAP_SUN the shadowed directional light, slot + 1 a local light.
    probe_lights: vec4<u32>,
};

const FLAG_AO: u32 = 1u;
const FLAG_GI: u32 = 2u;
const FLAG_PROBES: u32 = 4u;
const FLAG_SUN_SHADOW: u32 = 8u;
const FLAG_LOCAL_SHADOW: u32 = 16u;
const FLAG_SSR: u32 = 32u;
const FLAG_SUN_CONTACT: u32 = 64u;
const FLAG_LOCAL_CONTACT: u32 = 128u;
// Area lights shade as cosine-lobed points (`r.light.area_shading = point`).
const FLAG_AREA_POINT: u32 = 256u;
// A probe bake: drawn emitters' emission is left out of `scene.hdr` too.
const FLAG_NO_DRAWN_EMISSION: u32 = 512u;
// The first directional light is multiplied by the sun occlusion map (clouds).
const FLAG_SUN_OCCLUSION: u32 = 1024u;
// The sky is `sky_sh`, not the two hemispheres.
const FLAG_SKY_SH: u32 = 2048u;
// The specular sky is the sky cubemap.
const FLAG_SKY_CUBE: u32 = 4096u;
// Lightmapped pixels take their indirect light from `lighting.lightmap` (LGT-21).
const FLAG_LIGHTMAP_GI: u32 = 8192u;
// Lightmapped pixels take static lights' shadows from their lightmap's mask (LGT-21).
const FLAG_LIGHTMAP_SHADOW: u32 = 16384u;
// Pixels without a lightmap take static lights' shadows from the probes' shadow channels, as
// `probe_lights` names them (LGT-23).
const FLAG_PROBE_SHADOW: u32 = 32768u;
// The view has reflection captures (LGT-17): `lighting_captures` lists them.
const FLAG_CAPTURES: u32 = 65536u;
// The probe buffer is paged (LGT-37): probe_origin and probe_dims are its page table.
const FLAG_PROBE_PAGED: u32 = 131072u;
const PAGE_HEADER: u32 = 3u;
const PAGE_SEAMS: u32 = 1u;
// Where the number of the page's place begins in the same word.
const PAGE_PLACE_SHIFT: u32 = 8u;
// How far outside its grid a volume or a page is read, in spacings (LGT-70): half of one, which its
// probes' cells cover, and a little more. Flat ground lies half a spacing under the lowest probes to
// the bit, and a position from the depth buffer falls on both sides of it.
const PROBE_REACH: f32 = 0.55;
const NO_PAGE: u32 = 0xffffffffu;
const ROOMS_PER_CELL: u32 = 16u;
// How far a room's box is drawn in, and how far in front of a surface the box is looked for.
const ROOM_INSET_M: f32 = 0.05;
const ROOM_FRONT_M: f32 = 0.1;
// A room's openings (LGT-69): the most of them, their entries, how far in the other side's light is
// blended in, and how much wider the blend is on each side for each metre in.
const OPENINGS_PER_ROOM: u32 = 4u;
const OPENING_ENTRIES: u32 = 4u;
const ROOM_BLEND_M: f32 = 1.0;
const OPENING_SPREAD: f32 = 0.5;

// Light kinds (`dir_kind.w`) and area light flags (`color.w`), as `lights.rs` packs them.
const KIND_POINT: u32 = 0u;
const KIND_SPOT: u32 = 1u;
const KIND_QUAD: u32 = 2u;
const KIND_DISC: u32 = 3u;
// `ltc::DISC_PLANE_GUARD_M`: a disc gives 0 at points this close to its plane (metres).
const DISC_PLANE_GUARD_M: f32 = 1e-5;
const KIND_TRIANGLE: u32 = 4u;
const AREA_TWO_SIDED: u32 = 1u;
const AREA_DRAWN: u32 = 2u;

struct GpuLight {
    pos_range: vec4<f32>,
    color: vec4<f32>,
    dir_kind: vec4<f32>,
    cone: vec4<f32>,
};

fn light_kind(light: GpuLight) -> u32 {
    return u32(light.dir_kind.w + 0.5);
}

fn area_flags(light: GpuLight) -> u32 {
    return u32(light.color.w + 0.5);
}

// The unit face normal of an area light. Same maths as `GpuLight::face_normal`.
fn area_normal(light: GpuLight) -> vec3<f32> {
    let kind = light_kind(light);
    if (kind == KIND_QUAD) {
        return normalize(cross(light.cone.xyz, light.dir_kind.xyz));
    }
    if (kind == KIND_TRIANGLE) {
        return normalize(cross(light.dir_kind.xyz, light.cone.xyz));
    }
    return normalize(light.dir_kind.xyz);
}

// An area light's centre (a triangle's centroid) and the largest distance from it to the
// emitter's edge. Same maths as `GpuLight::center_extent`.
fn area_center_extent(light: GpuLight) -> vec4<f32> {
    let p = light.pos_range.xyz;
    let kind = light_kind(light);
    if (kind == KIND_QUAD) {
        let u = light.cone.xyz;
        let v = light.dir_kind.xyz;
        return vec4<f32>(p, max(length(u + v), length(u - v)));
    }
    if (kind == KIND_TRIANGLE) {
        let e1 = light.dir_kind.xyz;
        let e2 = light.cone.xyz;
        let g = p + (e1 + e2) * (1.0 / 3.0);
        return vec4<f32>(g, max(max(length(p - g), length(p + e1 - g)), length(p + e2 - g)));
    }
    return vec4<f32>(p, max(light.cone.x, 0.0));
}

struct ShadowLayer {
    view_proj: mat4x4<f32>,
    // Texel size at 1 m, normal bias texels, constant bias texels, 0.
    params: vec4<f32>,
    // Light position, 1 for a cube (point light) on its first layer.
    light: vec4<f32>,
};

fn is_perspective() -> bool {
    return u_view.camera_pos.w > 0.5;
}

// View-space distance from a reverse-Z depth value.
fn linear_from_depth(z: f32) -> f32 {
    if (is_perspective()) {
        return u_view.proj[3][2] / max(z + u_view.proj[2][2], 1e-9);
    }
    return (u_view.proj[3][2] - z) / u_view.proj[2][2];
}

fn ndc_of(px: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(px.x * u_view.viewport.z * 2.0 - 1.0, 1.0 - px.y * u_view.viewport.w * 2.0);
}

// View-space position of pixel `px` at view distance `d`. `proj` carries the TAA jitter in
// [2][0] and [2][1], so `project_view` of the result lands back on `px`.
fn view_pos(px: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = ndc_of(px);
    if (is_perspective()) {
        return vec3<f32>((ndc.x + u_view.proj[2][0]) * d / u_view.proj[0][0], (ndc.y + u_view.proj[2][1]) * d / u_view.proj[1][1], -d);
    }
    return vec3<f32>((ndc.x - u_view.proj[3][0]) / u_view.proj[0][0], (ndc.y - u_view.proj[3][1]) / u_view.proj[1][1], -d);
}

// The plane through view-space `pv` with normal `nv`, as the view distance `P = N / D` at which
// each pixel's ray meets it: `N` and `D` are affine in the pixel position, so they are kept as
// their value at pixel (0, 0) and their steps along x and y.
struct ScreenPlane {
    n: vec3<f32>,
    d: vec3<f32>,
};

// `N` and `D` at pixel position `px`.
fn plane_at(pv: vec3<f32>, nv: vec3<f32>, px: vec2<f32>) -> vec2<f32> {
    let a = view_pos(px, 0.0);
    return vec2<f32>(dot(nv, pv - a), dot(nv, view_pos(px, 1.0) - a));
}

fn screen_plane(pv: vec3<f32>, nv: vec3<f32>) -> ScreenPlane {
    // No loop that writes `n[i]`: Direct3D 12's D3DCompile unrolls the loops around such a write,
    // and gives up on the resolve's loop over the lights.
    let o = plane_at(pv, nv, vec2<f32>(0.0, 0.0));
    let x = plane_at(pv, nv, vec2<f32>(1.0, 0.0));
    let y = plane_at(pv, nv, vec2<f32>(0.0, 1.0));
    let n = vec3<f32>(o.x, x.x, y.x);
    let d = vec3<f32>(o.y, x.y, y.y);
    return ScreenPlane(vec3<f32>(n.x, n.y - n.x, n.z - n.x), vec3<f32>(d.x, d.y - d.x, d.z - d.x));
}

// The plane's view distance at pixel position `px` and its change across one pixel (x plus y);
// a distance of 0 where the pixel's ray misses the plane in front of the camera.
fn plane_depth(plane: ScreenPlane, px: vec2<f32>) -> vec2<f32> {
    let n = plane.n.x + plane.n.y * px.x + plane.n.z * px.y;
    let d = plane.d.x + plane.d.y * px.x + plane.d.z * px.y;
    if (abs(d) < 1e-9) {
        return vec2<f32>(0.0);
    }
    let p = n / d;
    if (!(p > 0.0) || p > 1e9) {
        return vec2<f32>(0.0);
    }
    let step = abs(plane.n.y * d - n * plane.d.y) + abs(plane.n.z * d - n * plane.d.z);
    return vec2<f32>(p, step / (d * d));
}

// The surface's facet normal at pixel `px` (view space, towards the camera) from the linear
// depth of its neighbours, so normal maps and smoothed normals do not tilt it; `fallback`
// where a side has no surface or the result is degenerate.
fn geometric_normal(depth: texture_2d<f32>, px: vec2<f32>, pv: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let size = vec2<i32>(u_view.viewport.xy);
    let c = vec2<i32>(px);
    let d0 = -pv.z;
    var t: array<vec3<f32>, 2>;
    for (var axis = 0; axis < 2; axis = axis + 1) {
        let o = select(vec2<i32>(0, 1), vec2<i32>(1, 0), axis == 0);
        let lo = clamp(c - o, vec2<i32>(0), size - vec2<i32>(1));
        let hi = clamp(c + o, vec2<i32>(0), size - vec2<i32>(1));
        let dl = select(0.0, textureLoad(depth, lo, 0).x, any(lo != c));
        let dh = select(0.0, textureLoad(depth, hi, 0).x, any(hi != c));
        let use_hi = dh > 0.0 && (dl <= 0.0 || abs(dh - d0) <= abs(dl - d0));
        if (use_hi) {
            t[axis] = view_pos(vec2<f32>(hi) + vec2<f32>(0.5), dh) - pv;
        } else if (dl > 0.0) {
            t[axis] = pv - view_pos(vec2<f32>(lo) + vec2<f32>(0.5), dl);
        } else {
            return fallback;
        }
    }
    let g = cross(t[0], t[1]);
    let len = length(g);
    if (len < 1e-12) {
        return fallback;
    }
    var n = g / len;
    var to_eye = vec3<f32>(0.0, 0.0, 1.0);
    if (is_perspective()) {
        to_eye = -pv;
    }
    if (dot(n, to_eye) < 0.0) {
        n = -n;
    }
    return n;
}

fn view_rot() -> mat3x3<f32> {
    return mat3x3<f32>(u_view.view_m[0].xyz, u_view.view_m[1].xyz, u_view.view_m[2].xyz);
}

fn view_to_world(v: vec3<f32>) -> vec3<f32> {
    return transpose(view_rot()) * (v - u_view.view_m[3].xyz);
}

fn dir_to_view(d: vec3<f32>) -> vec3<f32> {
    return view_rot() * d;
}

// Pixel of a view-space point, and whether it is on screen.
fn project_view(v: vec3<f32>) -> vec3<f32> {
    let clip = u_view.proj * vec4<f32>(v, 1.0);
    let ndc = clip.xy / clip.w;
    let px = vec2<f32>((ndc.x * 0.5 + 0.5) * u_view.viewport.x, (0.5 - ndc.y * 0.5) * u_view.viewport.y);
    let inside = all(ndc >= vec2<f32>(-1.0)) && all(ndc <= vec2<f32>(1.0));
    return vec3<f32>(px, select(0.0, 1.0, inside));
}

fn oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// Interleaved gradient noise (Jimenez 2014), shifted per frame.
fn ign(px: vec2<f32>, salt: f32) -> f32 {
    let p = px + vec2<f32>(5.588238 * (u_view.params.w + salt));
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// A low-discrepancy 2D sequence (Roberts' R2).
fn r2(i: f32) -> vec2<f32> {
    return fract(vec2<f32>(0.5) + i * vec2<f32>(0.7548777, 0.5698403));
}

// An orthonormal frame with `n` as its z axis (Duff et al. 2017).
fn tangent_frame(n: vec3<f32>) -> mat3x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let bt = vec3<f32>(b, s + n.y * n.y * a, -n.y);
    return mat3x3<f32>(t, bt, n);
}
"#;

/// The engine's BRDF, shared by the resolve and the path-traced reference so they cannot drift.
/// Self-contained: it declares nothing [`COMMON_WGSL`] does.
pub const BRDF_WGSL: &str = r#"
const BRDF_PI: f32 = 3.14159265;

// Lambert diffuse plus GGX specular (height-correlated Smith, Schlick Fresnel), times n.l.
// Matches `units::brdf_cos`.
fn brdf_cos(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness_in: f32, metallic: f32) -> vec3<f32> {
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let nv = max(abs(dot(n, v)), 1e-4);
    let h = normalize(v + l);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let roughness = clamp(roughness_in, 0.045, 1.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let f = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (BRDF_PI * f * f);
    let gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    let vis = 0.5 / max(gv + gl, 1e-5);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let diffuse = base * (1.0 - metallic) / BRDF_PI;
    return (diffuse + d * vis * fresnel) * nl;
}
"#;

/// Sky and probe lookups. Shaders that include it declare `lighting` and `probes`.
pub const AMBIENT_WGSL: &str = r#"
fn sky_radiance(d: vec3<f32>) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_SKY_SH) != 0u) {
        return sh_radiance(lighting.sky_sh, d);
    }
    return select(lighting.sky_down.rgb, lighting.sky_up.rgb, d.y >= 0.0);
}

fn sky_irradiance(n: vec3<f32>) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_SKY_SH) != 0u) {
        return sh_irradiance(lighting.sky_sh, n);
    }
    let t = 0.5 + 0.5 * clamp(n.y, -1.0, 1.0);
    return PI * (lighting.sky_up.rgb * t + lighting.sky_down.rgb * (1.0 - t));
}

fn sh_basis(d: vec3<f32>) -> array<f32, 9> {
    return array<f32, 9>(
        0.282095,
        0.488603 * d.y, 0.488603 * d.z, 0.488603 * d.x,
        1.092548 * d.x * d.y, 1.092548 * d.y * d.z, 0.315392 * (3.0 * d.z * d.z - 1.0),
        1.092548 * d.x * d.z, 0.546274 * (d.x * d.x - d.y * d.y));
}

// A paged probe buffer (LGT-37): the table at the buffer's head names each streamed cell's
// page; a page is PAGE_HEADER entries (its probe (0, 0, 0) relative to the table's corner and
// spacing; the bits of its dims and flags; the bits of what each shadow channel holds), then its
// probes. The renderer's fwd_paged_sh and fwd_paged_visibility are the same reads, and its
// forward_light::twin is their CPU copy.

// The normal of the surface that is lit, for own_page; zero where nothing has one.
var<private> probe_normal: vec3<f32>;
// A page, and the one across the opening of its room that a point is in, with its share (LGT-69).
struct OwnPage {
    page: u32,
    other: u32,
    w: f32,
};
// What own_page found last, and for what.
var<private> own_known: bool;
var<private> own_q: vec3<f32>;
var<private> own_normal: vec3<f32>;
var<private> own_found: OwnPage;

fn page_at(q: vec3<f32>) -> u32 {
    let cell = lighting.probe_origin.w;
    let t = floor(q.xz / cell);
    let dims = lighting.probe_dims;
    if (t.x < 0.0 || t.y < 0.0 || t.x >= f32(dims.x) || t.y >= f32(dims.z)) {
        return NO_PAGE;
    }
    let i = u32(t.y) * dims.x + u32(t.x);
    if (i >= arrayLength(&probes)) {
        return NO_PAGE;
    }
    return bitcast<u32>(probes[i].x);
}
// The share of the other side's light at q for the opening whose entries begin at `at`.
fn opening_weight(at: u32, q: vec3<f32>) -> f32 {
    let n = probes[at + 1u];
    let u = probes[at + 2u];
    let r = q - probes[at].xyz;
    let d = max(dot(r, n.xyz), 0.0);
    let across = abs(dot(r, u.xyz)) - n.w;
    let up = abs(dot(r, cross(n.xyz, u.xyz))) - u.w;
    let beside = max(max(across, up), 0.0);
    var within = select(1.0, 0.0, beside > 0.0);
    if (d > 0.0) {
        within = max(1.0 - beside / (OPENING_SPREAD * d), 0.0);
    }
    let open = probes[at + 3u];
    return open.x * open.y * max(1.0 - d / ROOM_BLEND_M, 0.0) * within;
}
// A room's page and what comes in at q by the opening that gives the most, from the other room's
// page or the leaf cell's.
fn through_openings(room: u32, leaf: u32, openings: u32, q: vec3<f32>) -> OwnPage {
    var own = OwnPage(room, NO_PAGE, 0.0);
    if (openings == 0u || openings >= arrayLength(&probes)) {
        return own;
    }
    let count = min(bitcast<u32>(probes[openings].x), OPENINGS_PER_ROOM);
    for (var i = 0u; i < count; i = i + 1u) {
        let at = openings + 1u + OPENING_ENTRIES * i;
        if (at + OPENING_ENTRIES > arrayLength(&probes)) {
            break;
        }
        let w = opening_weight(at, q);
        if (w > own.w) {
            let other = bitcast<u32>(probes[at].w);
            own.w = w;
            own.other = select(other, leaf, other == NO_PAGE);
        }
    }
    return own;
}
// The page that a read at q (relative to the table's corner) begins with (LGT-67): the first room
// of its leaf cell's list that holds it, else the cell's own. A room holds what is in its box drawn
// in a little, and what stands on a surface that faces into the box: a wall's face may lie in the
// box's side, and the position alone does not tell its two sides apart.
fn find_own_page(q: vec3<f32>) -> OwnPage {
    let t = floor(q.xz / lighting.probe_origin.w);
    let dims = lighting.probe_dims;
    if (t.x < 0.0 || t.y < 0.0 || t.x >= f32(dims.x) || t.y >= f32(dims.z)) {
        return OwnPage(NO_PAGE, NO_PAGE, 0.0);
    }
    let i = u32(t.y) * dims.x + u32(t.x);
    if (i >= arrayLength(&probes)) {
        return OwnPage(NO_PAGE, NO_PAGE, 0.0);
    }
    let entry = bitcast<vec4<u32>>(probes[i]);
    let faces = any(probe_normal != vec3<f32>(0.0));
    let front = q + probe_normal * ROOM_FRONT_M;
    for (var k = 0u; k < min(entry.z, ROOMS_PER_CELL); k = k + 1u) {
        let at = entry.y + 2u * k;
        if (at + 2u > arrayLength(&probes)) {
            break;
        }
        let lo = probes[at];
        let corner = probes[at + 1u];
        let hi = corner.xyz;
        let inset = vec3<f32>(ROOM_INSET_M);
        let holds = all(q >= lo.xyz + inset) && all(q <= hi - inset);
        if (holds || (faces && all(front >= lo.xyz) && all(front <= hi))) {
            return through_openings(bitcast<u32>(lo.w), entry.x, bitcast<u32>(corner.w), q);
        }
    }
    return OwnPage(entry.x, NO_PAGE, 0.0);
}

// find_own_page, looked up once for a point and its normal: a surface is read for its light and
// for the shadow of each light that the probes hold.
fn own_page(q: vec3<f32>) -> OwnPage {
    if (!own_known || any(own_q != q) || any(own_normal != probe_normal)) {
        own_found = find_own_page(q);
        own_q = q;
        own_normal = probe_normal;
        own_known = true;
    }
    return own_found;
}
fn page_dims(page: u32) -> vec3<u32> {
    return bitcast<vec4<u32>>(probes[page + 1u]).xyz;
}
fn page_coord(page: u32, q: vec3<f32>) -> vec3<f32> {
    let h = probes[page];
    return (q - h.xyz) / h.w;
}
// An entry index and a weight.
struct PageRead {
    at: u32,
    w: f32,
};
// The page's trilinear corner `corner` around g, clamped to its grid; weight 0 for an invalid
// probe or beyond PROBE_REACH above or below the grid.
fn page_corner(page: u32, g_in: vec3<f32>, corner: u32) -> PageRead {
    let dims = page_dims(page);
    let hi = vec3<f32>(dims) - vec3<f32>(1.0);
    if (any(dims == vec3<u32>(0u)) || g_in.y < -PROBE_REACH || g_in.y > hi.y + PROBE_REACH) {
        return PageRead(0u, 0.0);
    }
    let g = clamp(g_in, vec3<f32>(0.0), hi);
    let base = min(vec3<u32>(floor(g)), max(dims, vec3<u32>(2u)) - vec3<u32>(2u));
    let t = clamp(g - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
    let c = min(base + o, dims - vec3<u32>(1u));
    let entry = page + PAGE_HEADER + ((c.z * dims.y + c.y) * dims.x + c.x) * 9u;
    if (entry + 9u > arrayLength(&probes) || probes[entry].w < 0.5) {
        return PageRead(0u, 0.0);
    }
    let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
    return PageRead(entry, max(w3.x * w3.y * w3.z, 0.0));
}
// The page read for neighbour `k` of q (0 its own; 1 across x, 2 across z, 3 both) and its
// weight: with PAGE_SEAMS a point within half a spacing outside its page's grid on x or z
// blends the neighbouring page by its distance from the border.
fn page_around(q: vec3<f32>, own: u32, k: u32) -> PageRead {
    let dims = vec3<f32>(page_dims(own)) - vec3<f32>(1.0);
    let g = page_coord(own, q);
    var f = vec2<f32>(0.0);
    var d = vec2<f32>(0.0);
    if ((bitcast<u32>(probes[own + 1u].w) & PAGE_SEAMS) != 0u) {
        if (g.x < 0.0) { f.x = min(-g.x, 0.5); d.x = -1.0; } else if (g.x > dims.x) { f.x = min(g.x - dims.x, 0.5); d.x = 1.0; }
        if (g.z < 0.0) { f.y = min(-g.z, 0.5); d.y = -1.0; } else if (g.z > dims.z) { f.y = min(g.z - dims.z, 0.5); d.y = 1.0; }
    }
    let s = vec2<f32>(f32(k & 1u), f32(k >> 1u));
    let w = select(1.0 - f.x, f.x, (k & 1u) == 1u) * select(1.0 - f.y, f.y, (k >> 1u) == 1u);
    if (w <= 0.0) {
        return PageRead(NO_PAGE, 0.0);
    }
    if (k == 0u) {
        return PageRead(own, w);
    }
    let cell = lighting.probe_origin.w;
    return PageRead(page_at(q + vec3<f32>(d.x * s.x * cell, 0.0, d.y * s.y * cell)), w);
}
// One page's probes around q, normalised, the weight in .w of coefficient 0 (0: none).
fn page_sh(page: u32, q: vec3<f32>) -> array<vec4<f32>, 9> {
    var sh: array<vec4<f32>, 9>;
    let g = page_coord(page, q);
    var sum = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let c = page_corner(page, g, corner);
        if (c.w <= 0.0) {
            continue;
        }
        for (var i = 0u; i < 9u; i = i + 1u) {
            sh[i] = sh[i] + vec4<f32>(probes[c.at + i].rgb * c.w, 0.0);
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
fn pages_sh(q: vec3<f32>, own: u32) -> array<vec4<f32>, 9> {
    var total: array<vec4<f32>, 9>;
    if (own == NO_PAGE) {
        return total;
    }
    // Away from the border band a point reads its own page alone.
    if (page_around(q, own, 0u).w >= 1.0) {
        let sh = page_sh(own, q);
        if (sh[0].w > 0.0) {
            total = sh;
            total[0].w = 1.0;
        }
        return total;
    }
    var weight = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let around = page_around(q, own, k);
        if (around.at == NO_PAGE) {
            continue;
        }
        let sh = page_sh(around.at, q);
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
fn paged_sh(p: vec3<f32>) -> array<vec4<f32>, 9> {
    let q = p - lighting.probe_origin.xyz;
    let own = own_page(q);
    // One read in a loop, not two in a row: a second copy of it in the shader costs a software
    // device half as much again on every pixel, also where nothing is paged.
    var light: array<vec4<f32>, 9>;
    var page = own.page;
    for (var side = 0u; side < 2u; side = side + 1u) {
        let sh = pages_sh(q, page);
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
// The static visibility at q of the light whose channel code is `code`, read from the page `own` and
// those it blends with at a border; -1 where no page covers q. Of a light that a page has no channel
// for it says channel_missing. So does one that has it and no valid probe near q, unless `known`: then it does not
// count.
fn pages_visibility(q: vec3<f32>, own: u32, code: u32, known: bool) -> f32 {
    if (own == NO_PAGE) {
        return -1.0;
    }
    var total = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let around = page_around(q, own, k);
        let page = around.at;
        if (page == NO_PAGE) {
            continue;
        }
        let lights = bitcast<vec4<u32>>(probes[page + 2u]);
        var channel = 4u;
        for (var c = 0u; c < 4u; c = c + 1u) {
            if (lights[c] == code && channel == 4u) {
                channel = c;
            }
        }
        var v = channel_missing(page, code);
        if (channel < 4u) {
            let g = page_coord(page, q);
            var sum = 0.0;
            var cw = 0.0;
            for (var corner = 0u; corner < 8u; corner = corner + 1u) {
                let c = page_corner(page, g, corner);
                if (c.w <= 0.0) {
                    continue;
                }
                sum = sum + probes[c.at + 1u + channel].w * c.w;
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
// The paged probes' static visibility of the light whose channel code is `code`: channel_missing from
// a page without a channel for it or without a valid probe near p, and 1 where no page covers p.
fn paged_visibility(p: vec3<f32>, code: u32) -> f32 {
    if (code == 0u) {
        return 1.0;
    }
    let q = p - lighting.probe_origin.xyz;
    let own = own_page(q);
    var seen = -1.0;
    var page = own.page;
    for (var side = 0u; side < 2u; side = side + 1u) {
        let v = pages_visibility(q, page, code, own.w > 0.0);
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
// What each of probe_shadow's channels holds at p: the uniform's, or paged, the channels of the
// page that holds p (LGT-37).
fn probe_shadow_lights(p: vec3<f32>) -> vec4<u32> {
    if ((lighting.counts.w & FLAG_PROBE_PAGED) == 0u) {
        return lighting.probe_lights;
    }
    let own = own_page(p - lighting.probe_origin.xyz).page;
    if (own == NO_PAGE) {
        return vec4<u32>(0u);
    }
    return bitcast<vec4<u32>>(probes[own + 2u]);
}

// Trilinear blend of the valid probes around world point `p` (relative to the scene origin),
// as nine RGB coefficients; the weight is in .w of entry 0 (0 outside the volume).
fn probe_sh(p: vec3<f32>) -> array<vec4<f32>, 9> {
    var out: array<vec4<f32>, 9>;
    let dims = lighting.probe_dims.xyz;
    if (lighting.probe_dims.w == 0u) {
        return out;
    }
    if ((lighting.counts.w & FLAG_PROBE_PAGED) != 0u) {
        return paged_sh(p);
    }
    let g = (p - lighting.probe_origin.xyz) / lighting.probe_origin.w;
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
        let first = probes[index * 9u];
        if (first.w < 0.5) {
            continue;
        }
        let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
        let w = w3.x * w3.y * w3.z;
        if (w <= 0.0) {
            continue;
        }
        for (var k = 0u; k < 9u; k = k + 1u) {
            out[k] = out[k] + vec4<f32>(probes[index * 9u + k].rgb * w, 0.0);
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

fn sh_radiance(sh: array<vec4<f32>, 9>, d: vec3<f32>) -> vec3<f32> {
    let b = sh_basis(d);
    var out = vec3<f32>(0.0);
    for (var k = 0u; k < 9u; k = k + 1u) {
        out = out + sh[k].rgb * b[k];
    }
    return max(out, vec3<f32>(0.0));
}

fn sh_irradiance(sh: array<vec4<f32>, 9>, n: vec3<f32>) -> vec3<f32> {
    let b = sh_basis(n);
    var out = vec3<f32>(0.0);
    for (var k = 0u; k < 9u; k = k + 1u) {
        var a = PI / 4.0;
        if (k == 0u) {
            a = PI;
        } else if (k < 4u) {
            a = 2.0 * PI / 3.0;
        }
        out = out + sh[k].rgb * b[k] * a;
    }
    return max(out, vec3<f32>(0.0));
}

// The probes' shadow channels at `p` (LGT-23), blended with probe_sh's weights over the valid
// probes from the w of coefficients 1 to 4; 1 where no probe covers `p` or the volume has none.
// Each probe covers a cell one spacing wide, so a point up to half a spacing outside the grid
// (the ground under the lowest layer) takes the nearest probes. `lights` says what each channel holds,
// probe_shadow_lights or fewer: paged, one with 0 is not read.
fn probe_shadow(p: vec3<f32>, lights: vec4<u32>) -> vec4<f32> {
    let dims = lighting.probe_dims.xyz;
    if ((lighting.counts.w & FLAG_PROBE_SHADOW) == 0u || lighting.probe_dims.w == 0u) {
        return vec4<f32>(1.0);
    }
    if ((lighting.counts.w & FLAG_PROBE_PAGED) != 0u) {
        // A loop, so the shader holds the read once and not four times; into an array, since Windows'
        // own compiler gives up on a vector's part written by index in a loop (LGT-65).
        var seen: array<f32, 4>;
        for (var c = 0u; c < 4u; c = c + 1u) {
            seen[c] = paged_visibility(p, lights[c]);
        }
        return vec4<f32>(seen[0], seen[1], seen[2], seen[3]);
    }
    let hi = vec3<f32>(dims) - vec3<f32>(1.0);
    let outside = (p - lighting.probe_origin.xyz) / lighting.probe_origin.w;
    if (any(outside < vec3<f32>(-PROBE_REACH)) || any(outside > hi + vec3<f32>(PROBE_REACH))) {
        return vec4<f32>(1.0);
    }
    let g = clamp(outside, vec3<f32>(0.0), hi);
    let base = min(vec3<u32>(floor(g)), max(dims, vec3<u32>(2u)) - vec3<u32>(2u));
    let t = clamp(g - vec3<f32>(base), vec3<f32>(0.0), vec3<f32>(1.0));
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let c = min(base + o, dims - vec3<u32>(1u));
        let index = (c.z * dims.y + c.y) * dims.x + c.x;
        if (probes[index * 9u].w < 0.5) {
            continue;
        }
        let w3 = select(vec3<f32>(1.0) - t, t, o == vec3<u32>(1u));
        let w = w3.x * w3.y * w3.z;
        if (w <= 0.0) {
            continue;
        }
        let v = vec4<f32>(probes[index * 9u + 1u].w, probes[index * 9u + 2u].w,
            probes[index * 9u + 3u].w, probes[index * 9u + 4u].w);
        sum = sum + v * w;
        weight = weight + w;
    }
    if (weight <= 1e-6) {
        return vec4<f32>(1.0);
    }
    return sum / weight;
}

const LIGHTMAP_SUN: u32 = 0xffffffffu;
// The bit of a channel that holds a lamp only for the views where it has no map (LGT-73).
const CHANNEL_UNMAPPED: u32 = 0x80000000u;

// A light's share of its static shadow from the pixel's lightmap mask: 1 unless a channel holds
// `light`.
fn lightmap_mask(lights: vec4<u32>, mask: vec4<f32>, light: u32) -> f32 {
    var v = 1.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (lights[k] == light) {
            v = mask[k];
        }
    }
    return v;
}

// Radiance from direction `d` seen from `p`: the probes where they cover it, else the sky.
fn ambient_radiance(p: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_PROBES) != 0u) {
        let sh = probe_sh(p);
        if (sh[0].w > 0.0) {
            return sh_radiance(sh, d);
        }
    }
    return sky_radiance(d);
}

fn ambient_irradiance(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_PROBES) != 0u) {
        let sh = probe_sh(p);
        if (sh[0].w > 0.0) {
            return sh_irradiance(sh, n);
        }
    }
    return sky_irradiance(n);
}

"#;

/// The captures, the sky and the probes in reflections, for the resolve and SSR. Shaders that
/// include it also include [`AMBIENT_WGSL`] and the renderer's `CAPTURE_WGSL`, declare
/// `lighting_captures` (the view's `ReflectionCaptures`) and `froxel_lights` (the froxel
/// light-index buffer, whose tail holds the capture masks, LGT-26), and define
/// `sky_cube_at(d, lod)`, a read of the sky cubemap, and `capture_at(d, slot, lod)`, a read of
/// the capture array.
pub const SPECULAR_AMBIENT_WGSL: &str = r#"
// The sky in direction `d` for a GGX lobe of `roughness`: the sky cubemap's mip for that
// roughness where one is set, else the sky's SH or hemispheres, seen through the lobe (LGT-56).
fn sky_specular(d: vec3<f32>, roughness: f32) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_SKY_CUBE) != 0u) {
        return sky_cube_at(d, clamp(roughness, 0.0, 1.0) * lighting.sky_sh[0].w);
    }
    if ((lighting.counts.w & FLAG_SKY_SH) != 0u) {
        return sh_specular(lighting.sky_sh, d, roughness);
    }
    return mix(lighting.sky_down.rgb, lighting.sky_up.rgb, refl_sky_share(d.y, roughness));
}

// SH radiance seen by a GGX lobe of `roughness` about `d`: each band times the lobe's, a fit
// within 0.03 that is a mirror at 0 and the cosine lobe (2/3 and 1/4) at 1.
// `euc_lighting::specular_bands` is the CPU twin.
fn sh_specular(sh: array<vec4<f32>, 9>, d: vec3<f32>, roughness: f32) -> vec3<f32> {
    let r = clamp(roughness, 0.0, 1.0);
    let b1 = 1.0 - r * r * (0.452 + r * (0.36333333 - 0.482 * r));
    let b2 = 1.0 - r * r * (1.472 + r * (0.028 - 0.75 * r));
    let b = sh_basis(d);
    var out = sh[0].rgb * b[0];
    for (var k = 1u; k < 9u; k = k + 1u) {
        out = out + sh[k].rgb * (b[k] * select(b2, b1, k < 4u));
    }
    return max(out, vec3<f32>(0.0));
}

// `ambient_radiance` for a reflection: the probes where they cover `p`, else the sky as
// `sky_specular` gives it.
fn probe_specular(p: vec3<f32>, d: vec3<f32>, roughness: f32) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_PROBES) != 0u) {
        let sh = probe_sh(p);
        if (sh[0].w > 0.0) {
            return sh_radiance(sh, d);
        }
    }
    return sky_specular(d, roughness);
}

// The captures that may cover `p` (LGT-26): its froxel's mask when the view's block has the
// lists, else every capture.
fn capture_mask(p: vec3<f32>) -> vec2<u32> {
    if ((lighting_captures.counts.y & REFL_FROXEL_LISTS) == 0u) {
        return vec2<u32>(0xffffffffu);
    }
    let q = (u_view.view_m * vec4<f32>(p, 1.0)).xyz;
    let f = refl_froxel(view_centred(q), vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]), u_view.viewport.xy,
        lighting_captures.froxels, lighting_captures.froxel_maths);
    let at = lighting_captures.counts.z + 2u * f;
    if (at + 1u >= arrayLength(&froxel_lights)) {
        return vec2<u32>(0xffffffffu);
    }
    return vec2<u32>(froxel_lights[at], froxel_lights[at + 1u]);
}

// Reflected radiance along unit `d` from `p` for a GGX lobe of `roughness`: the view's
// reflection captures in order (LGT-17), with the lists only those marked in `p`'s froxel
// (LGT-26), each read at the mip `refl_capture_lod` gives (LGT-28) and adding its share of
// what the ones before it left, then what remains from `probe_specular`. Without captures it
// is `probe_specular`. The renderer's `CaptureBlock::specular_masked` is the CPU twin.
fn ambient_specular(p: vec3<f32>, d: vec3<f32>, roughness: f32) -> vec3<f32> {
    if ((lighting.counts.w & FLAG_CAPTURES) == 0u) {
        return probe_specular(p, d, roughness);
    }
    var color = vec3<f32>(0.0);
    var acc = 0.0;
    let count = min(lighting_captures.counts.x, REFL_MAX_CAPTURES);
    let mask = capture_mask(p);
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
            let c = lighting_captures.captures[i];
            let w = refl_capture_weight(c, p);
            if (w > 0.0) {
                let lod = refl_capture_lod(c, p, d, roughness, lighting_captures.counts.y);
                let s = capture_at(refl_capture_dir(c, p, d), c.slot.x, lod);
                let share = (1.0 - acc) * w;
                color = color + s * share;
                acc = acc + share;
            }
        }
    }
    if (acc < 1.0) {
        color = color + (1.0 - acc) * probe_specular(p, d, roughness);
    }
    return color;
}
"#;

/// Area lights by linearly transformed cosines, for the resolve: the table lookup, the polygon
/// and disc integrals, and one area light's shading. The GPU twin of `ltc.rs`, term for term.
pub const LTC_WGSL: &str = r#"
@group(3) @binding(3) var ltc_1: texture_2d<f32>;
@group(3) @binding(4) var ltc_2: texture_2d<f32>;
@group(3) @binding(5) var ltc_sampler: sampler;

struct Ltc {
    minv: mat3x3<f32>,
    // (1 - F, F) weights.
    w: vec2<f32>,
};

// M^-1 = [[a, 0, b], [0, 1, 0], [c, 0, d]] from the table, as columns.
fn ltc_lookup(roughness: f32, nv: f32) -> Ltc {
    let uv = vec2<f32>(roughness, sqrt(max(1.0 - nv, 0.0))) * (63.0 / 64.0) + vec2<f32>(0.5 / 64.0);
    let t1 = textureSampleLevel(ltc_1, ltc_sampler, uv, 0.0);
    let t2 = textureSampleLevel(ltc_2, ltc_sampler, uv, 0.0);
    let minv = mat3x3<f32>(vec3<f32>(t1.x, 0.0, t1.z), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(t1.y, 0.0, t1.w));
    return Ltc(minv, t2.xy);
}

// Hill's fitted θ/sinθ (it holds Lambert's 1/2π) times a × b, for unit `a` and `b`.
fn edge_integral(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let x = dot(a, b);
    let y = abs(x);
    let t = (0.8543985 + (0.4965155 + 0.0145206 * y) * y) / (3.4175940 + (4.1616724 + y) * y);
    var theta_sin = t;
    if (x <= 0.0) {
        theta_sin = 0.5 / sqrt(max(1.0 - x * x, 1e-7)) - t;
    }
    return cross(a, b) * theta_sin;
}

struct Polygon {
    v: array<vec3<f32>, 6>,
    n: u32,
}

// A polygon clipped to z >= 0 (Sutherland-Hodgman): a quad gives at most five vertices, and a
// clipped quad clipped again at most six.
fn clip_horizon(poly: Polygon) -> Polygon {
    // An array of its own, not a `Polygon`'s: D3DCompile takes a write by index into a struct's
    // array only where it can unroll the loop.
    var v: array<vec3<f32>, 6>;
    var n = 0u;
    for (var k = 0u; k < poly.n; k = k + 1u) {
        let a = poly.v[k];
        let b = poly.v[(k + 1u) % poly.n];
        if (a.z >= 0.0 && n < 6u) {
            v[n] = a;
            n = n + 1u;
        }
        if ((a.z >= 0.0) != (b.z >= 0.0) && n < 6u) {
            var c = a + (b - a) * (a.z / (a.z - b.z));
            c.z = 0.0;
            v[n] = c;
            n = n + 1u;
        }
    }
    return Polygon(v, n);
}

// The clamped-cosine integral over a polygon relative to the shading point in the lobe's
// space, clipped to z >= 0: a form factor.
fn polygon_integral(poly: Polygon) -> f32 {
    let clipped = clip_horizon(poly);
    let n = clipped.n;
    if (n < 3u) {
        return 0.0;
    }
    var sum = 0.0;
    for (var k = 0u; k < n; k = k + 1u) {
        let a = clipped.v[k];
        let b = clipped.v[(k + 1u) % n];
        sum = sum + edge_integral(safe_normalize(a), safe_normalize(b)).z;
    }
    return abs(sum);
}

fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if (len > 0.0) {
        return v / len;
    }
    return v;
}

// The three real roots of x³ + c2 x² + c1 x + c0, smallest first: the largest in magnitude by the
// trigonometric form, the other two from Vieta's formulas, whose trigonometric values cancel
// against `shift` (LGT-18).
fn cubic_roots(c2: f32, c1: f32, c0: f32) -> vec3<f32> {
    let shift = c2 / 3.0;
    let p = c1 - c2 * shift;
    let q = 2.0 * shift * shift * shift - shift * c1 + c0;
    let m = sqrt(max(-p / 3.0, 0.0));
    if (m <= 1e-12) {
        let r = -sign(q) * pow(abs(q), 1.0 / 3.0) - shift;
        return vec3<f32>(r);
    }
    let arg = clamp(-q / (2.0 * m * m * m), -1.0, 1.0);
    let phi = acos(arg) / 3.0;
    let r0 = 2.0 * m * cos(phi) - shift;
    let r1 = 2.0 * m * cos(phi - 2.0 * PI / 3.0) - shift;
    let r2 = 2.0 * m * cos(phi + 2.0 * PI / 3.0) - shift;
    var big = r2;
    if (abs(r0) >= abs(r2)) {
        big = r0;
    }
    if (big == 0.0) {
        return vec3<f32>(r2, r1, r0);
    }
    let prod = -c0 / big;
    let sum = (c1 - prod) / big;
    var root = sqrt(max(sum * sum - 4.0 * prod, 0.0));
    if (sum < 0.0) {
        root = -root;
    }
    let t = 0.5 * (sum + root);
    var s1 = 0.0;
    var s2 = 0.0;
    if (t != 0.0) {
        s1 = t;
        s2 = prod / t;
    }
    let lo = min(s1, s2);
    let hi = max(s1, s2);
    if (big <= lo) {
        return vec3<f32>(big, lo, hi);
    }
    if (big <= hi) {
        return vec3<f32>(lo, big, hi);
    }
    return vec3<f32>(lo, hi, big);
}

// The cosine-weighted share of a spherical cap of `form_factor` (sin² of its half-angle) at
// `cos_elevation` from the normal, cut at the horizon (Snyder 1996).
fn sphere_horizon_clip(form_factor: f32, cos_elevation: f32) -> f32 {
    let s = clamp(form_factor, 0.0, 1.0);
    let z = clamp(cos_elevation, -1.0, 1.0);
    if (s <= 0.0) {
        return 0.0;
    }
    let sigma = asin(sqrt(s));
    let omega = acos(z);
    if (omega >= PI / 2.0 + sigma) {
        return 0.0;
    }
    let e = s * z;
    if (omega < PI / 2.0 - sigma) {
        return e;
    }
    let sin2_omega = 1.0 - z * z;
    let cos2_sigma = 1.0 - s;
    let sin_g = sqrt(clamp(cos2_sigma / max(sin2_omega, 1e-12), 0.0, 1.0));
    let cos_g = sqrt(max(1.0 - sin_g * sin_g, 0.0));
    let gamma = asin(sin_g);
    let g = (-2.0 * sqrt(sin2_omega * cos2_sigma) + sin_g) * cos_g + (PI / 2.0 - gamma);
    let h = z * (cos_g * sqrt(clamp(s - cos_g * cos_g, 0.0, 1.0)) + s * asin(clamp(cos_g / sqrt(s), 0.0, 1.0)));
    if (omega < PI / 2.0) {
        return clamp(e + (g - h) / PI, 0.0, 1.0);
    }
    return clamp((g + h) / PI, 0.0, 1.0);
}

// The same over the ellipse center ± axis1, center ± axis2 in the lobe's space: its equivalent
// sphere (Heitz and Hill 2017), clipped to the horizon.
fn disc_integral(center: vec3<f32>, axis1: vec3<f32>, axis2: vec3<f32>) -> f32 {
    let d11 = dot(axis1, axis1);
    let d22 = dot(axis2, axis2);
    let d12 = dot(axis1, axis2);
    var a = 0.0;
    var b = 0.0;
    var v1 = axis1;
    var v2 = axis2;
    if (abs(d12) / sqrt(max(d11 * d22, 1e-30)) > 1e-4) {
        let tr = d11 + d22;
        let det = sqrt(max(d11 * d22 - d12 * d12, 0.0));
        let u = 0.5 * sqrt(max(tr - 2.0 * det, 0.0));
        let v = 0.5 * sqrt(tr + 2.0 * det);
        let e_max = (u + v) * (u + v);
        let e_min = (u - v) * (u - v);
        var p1 = axis2 * d12 + axis1 * (e_max - d22);
        var p2 = axis2 * d12 + axis1 * (e_min - d22);
        if (d11 > d22) {
            p1 = axis1 * d12 + axis2 * (e_max - d11);
            p2 = axis1 * d12 + axis2 * (e_min - d11);
        }
        a = 1.0 / e_max;
        b = 1.0 / max(e_min, 1e-30);
        v1 = safe_normalize(p1);
        v2 = safe_normalize(p2);
    } else {
        a = 1.0 / max(d11, 1e-30);
        b = 1.0 / max(d22, 1e-30);
        v1 = axis1 * sqrt(a);
        v2 = axis2 * sqrt(b);
    }
    var v3 = cross(v1, v2);
    if (dot(center, v3) < 0.0) {
        v3 = -v3;
    }
    let l = dot(v3, center);
    if (abs(l) < 1e-12) {
        return 0.0;
    }
    let x0 = dot(v1, center) / l;
    let y0 = dot(v2, center) / l;
    a = a * l * l;
    b = b * l * l;
    let c0 = a * b;
    let c1 = a * b * (1.0 + x0 * x0 + y0 * y0) - a - b;
    let c2 = 1.0 - a * (1.0 + x0 * x0) - b * (1.0 + y0 * y0);
    let roots = cubic_roots(c2, c1, c0);
    let e2 = roots.x;
    let e1 = roots.y;
    let e3 = roots.z;
    let avg = safe_normalize(v1 * (a * x0 / (a - e2)) + v2 * (b * y0 / (b - e2)) + v3);
    let l1 = sqrt(max(-e2 / e3, 0.0));
    let l2 = sqrt(max(-e2 / e1, 0.0));
    let ff = l1 * l2 / sqrt((1.0 + l1 * l1) * (1.0 + l2 * l2));
    return sphere_horizon_clip(ff, avg.z);
}

// Whether `p` lies on a drawn emitter part: within `tol` of its plane and inside it with a
// margin of `tol` metres. Same maths as `ltc::on_emitter`.
fn on_emitter(light: GpuLight, p: vec3<f32>, tol: f32) -> bool {
    let n = area_normal(light);
    let d = p - light.pos_range.xyz;
    if (abs(dot(n, d)) > tol) {
        return false;
    }
    let kind = light_kind(light);
    if (kind == KIND_DISC) {
        return length(d - n * dot(n, d)) <= light.cone.x + tol;
    }
    var a = light.cone.xyz;
    var b = light.dir_kind.xyz;
    if (kind == KIND_TRIANGLE) {
        a = light.dir_kind.xyz;
        b = light.cone.xyz;
    }
    let aa = dot(a, a);
    let bb = dot(b, b);
    let ab = dot(a, b);
    let det = max(aa * bb - ab * ab, 1e-20);
    let da = dot(d, a);
    let db = dot(d, b);
    let s = (bb * da - ab * db) / det;
    let t = (aa * db - ab * da) / det;
    if (kind == KIND_QUAD) {
        return abs(s) <= 1.0 + tol / sqrt(aa) && abs(t) <= 1.0 + tol / sqrt(bb);
    }
    let m = -tol / max(sqrt(max(max(aa, bb), dot(a - b, a - b))), 1e-12);
    return s >= m && t >= m && 1.0 - s - t >= m;
}

// The light's falloff at `p` from its centre and extent `ce`: 1 near the emitter, 0 at its
// bounding sphere.
fn area_window(ce: vec4<f32>, range: f32, p: vec3<f32>) -> f32 {
    let d = max(length(p - ce.xyz) - ce.w, 0.0);
    let ratio = d * d / max(range * range, 1e-8);
    let w = clamp(1.0 - ratio * ratio, 0.0, 1.0);
    return w * w;
}

// The form factor of an area light's shape seen from `p`, through the lobe `minv` in the frame
// whose rows are `frame`'s columns. A polygon is clipped to the shading horizon before `minv`
// maps it and again after (a deliberate deviation from Heitz et al. 2016: at grazing views the
// lobe reaches below the surface). A disc wholly below the horizon gives 0; one that straddles
// it keeps the single clip. `ltc::integral` is its CPU twin.
fn area_integral(light: GpuLight, p: vec3<f32>, frame: mat3x3<f32>, minv: mat3x3<f32>) -> f32 {
    let to_frame = transpose(frame);
    let to_lobe = minv * to_frame;
    let c = light.pos_range.xyz;
    let kind = light_kind(light);
    if (kind == KIND_DISC) {
        let n_l = area_normal(light);
        // A point in the disc's plane sees it edge-on: the design's guard.
        if (abs(dot(n_l, p - c)) < DISC_PLANE_GUARD_M) {
            return 0.0;
        }
        let tb = tangent_frame(n_l);
        let r = light.cone.x;
        let n = frame[2];
        let cos_nl = dot(n, n_l);
        if (dot(n, c - p) + r * sqrt(max(1.0 - cos_nl * cos_nl, 0.0)) <= 0.0) {
            return 0.0;
        }
        return disc_integral(to_lobe * (c - p), to_lobe * (tb[0] * r), to_lobe * (tb[1] * r));
    }
    var poly: Polygon;
    poly.n = 4u;
    if (kind == KIND_QUAD) {
        let u = light.cone.xyz;
        let v = light.dir_kind.xyz;
        poly.v[0] = to_frame * (c - u - v - p);
        poly.v[1] = to_frame * (c + u - v - p);
        poly.v[2] = to_frame * (c + u + v - p);
        poly.v[3] = to_frame * (c - u + v - p);
    } else {
        poly.v[0] = to_frame * (c - p);
        poly.v[1] = to_frame * (c + light.dir_kind.xyz - p);
        poly.v[2] = to_frame * (c + light.cone.xyz - p);
        poly.n = 3u;
    }
    let clipped = clip_horizon(poly);
    if (clipped.n < 3u) {
        return 0.0;
    }
    var mapped: array<vec3<f32>, 6>;
    for (var k = 0u; k < clipped.n; k = k + 1u) {
        mapped[k] = minv * clipped.v[k];
    }
    return polygon_integral(Polygon(mapped, clipped.n));
}

// The frame the table's lobe lives in: T1 towards the view in the tangent plane, T2 = n × T1.
fn view_frame(n: vec3<f32>, v: vec3<f32>) -> mat3x3<f32> {
    let along = v - n * dot(n, v);
    var t1 = tangent_frame(n)[0];
    if (length(along) >= 1e-4) {
        t1 = normalize(along);
    }
    return mat3x3<f32>(t1, cross(n, t1), n);
}

// What an area light sends towards `v` from `p` by LTC, without its window or shadow: Lambert
// with the frame alone, GGX through the table's lobe.
fn area_ltc(light: GpuLight, p: vec3<f32>, frame: mat3x3<f32>, lobe: Ltc, base: vec3<f32>, metallic: f32) -> vec3<f32> {
    let identity = mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0));
    let fd = area_integral(light, p, frame, identity);
    let fs = area_integral(light, p, frame, lobe.minv);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    return light.color.rgb * (base * (1.0 - metallic) * fd + (f0 * lobe.w.x + lobe.w.y) * fs);
}

// One face's area of an area light.
fn area_size(light: GpuLight) -> f32 {
    let kind = light_kind(light);
    if (kind == KIND_QUAD) {
        return 4.0 * length(cross(light.cone.xyz, light.dir_kind.xyz));
    }
    if (kind == KIND_TRIANGLE) {
        return 0.5 * length(cross(light.dir_kind.xyz, light.cone.xyz));
    }
    return PI * light.cone.x * light.cone.x;
}

// The same light as a cosine-lobed point of L·A candela on axis at its centre, without its
// window or shadow (`r.light.area_shading = point`).
fn area_point(light: GpuLight, p: vec3<f32>, center: vec3<f32>, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, roughness: f32, metallic: f32) -> vec3<f32> {
    let to = center - p;
    let d2 = max(dot(to, to), 1e-8);
    let l = to / sqrt(d2);
    var cos_l = -dot(area_normal(light), l);
    if ((area_flags(light) & AREA_TWO_SIDED) != 0u) {
        cos_l = abs(cos_l);
    } else {
        cos_l = max(cos_l, 0.0);
    }
    return brdf_cos(n, v, l, base, roughness, metallic) * light.color.rgb * (area_size(light) * cos_l / d2);
}
"#;

/// Linear view distance from the G-buffer depth, 0 where nothing was drawn.
pub const PREPARE_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;

@fragment
fn fs_prepare(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let z = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    if (z <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(linear_from_depth(z), 0.0, 0.0, 0.0);
}
"#;

/// Clustered light assignment: one invocation per froxel.
pub const CLUSTER_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> lighting: Lighting;
@group(1) @binding(1) var<storage, read> lights: array<GpuLight>;
@group(1) @binding(2) var<storage, read_write> froxels: array<vec2<u32>>;
@group(1) @binding(3) var<storage, read_write> froxel_lights: array<u32>;
@group(1) @binding(4) var<storage, read_write> counter: array<atomic<u32>, 2>;
// The view's reflection captures (LGT-26): with REFL_FROXEL_LISTS each froxel's mask of them
// goes after the light indices, at counts.z + 2 × froxel.
@group(1) @binding(5) var<uniform> view_captures: ReflectionCaptures;

fn slice_range(k: u32) -> vec2<f32> {
    let near = lighting.cluster.x;
    let far = lighting.cluster.y;
    let z = f32(lighting.grid.z);
    var a = 0.0;
    var b = 1.0e7;
    if (is_perspective()) {
        if (k > 0u) { a = near * pow(far / near, f32(k) / z); }
        if (k + 1u < lighting.grid.z) { b = near * pow(far / near, f32(k + 1u) / z); }
    } else {
        if (k > 0u) { a = near + (far - near) * f32(k) / z; }
        if (k + 1u < lighting.grid.z) { b = near + (far - near) * f32(k + 1u) / z; }
    }
    return vec2<f32>(a, b);
}

// Same maths as `GpuLight::bounding_sphere`, in view space.
fn light_sphere(light: GpuLight) -> vec4<f32> {
    var c = light.pos_range.xyz;
    var r = light.pos_range.w;
    let kind = light_kind(light);
    if (kind >= KIND_QUAD) {
        let ce = area_center_extent(light);
        c = ce.xyz;
        r = r + ce.w;
    } else if (kind == KIND_SPOT) {
        let axis = light.dir_kind.xyz;
        let cos_o = clamp(light.cone.x, -1.0, 1.0);
        if (cos_o <= 0.0) {
        } else if (cos_o < 0.70710678) {
            let sin_o = sqrt(max(1.0 - cos_o * cos_o, 0.0));
            c = c + axis * (r * cos_o);
            r = r * sin_o;
        } else {
            let radius = r / (2.0 * cos_o);
            c = c + axis * radius;
            r = radius;
        }
    }
    return vec4<f32>((u_view.view_m * vec4<f32>(c, 1.0)).xyz, r);
}

fn touches(s: vec4<f32>, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    let d = s.xyz - clamp(s.xyz, lo, hi);
    return dot(d, d) <= s.w * s.w;
}

// Whether the box reaches the half-space a one-sided area light shines into: true for every
// other light. Same maths as `ClusterView::light_half_space` and `box_reaches_half_space`.
fn reaches(light: GpuLight, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    if (light_kind(light) < KIND_QUAD || (area_flags(light) & AREA_TWO_SIDED) != 0u) {
        return true;
    }
    let n = normalize((u_view.view_m * vec4<f32>(area_normal(light), 0.0)).xyz);
    let o = dot(n, (u_view.view_m * vec4<f32>(light.pos_range.xyz, 1.0)).xyz);
    let s = select(lo, hi, n >= vec3<f32>(0.0));
    return dot(n, s) >= o;
}

fn in_froxel(light: GpuLight, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    return touches(light_sphere(light), lo, hi) && reaches(light, lo, hi);
}

@compute @workgroup_size(64)
fn build_clusters(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = lighting.grid;
    // The grid covers the view's allocation; only the columns and rows over the render
    // rectangle are built, the ones its pixels read (POST-27, ClusterGrid::drawn). Without
    // dynamic resolution they are the whole grid and `f` is the invocation.
    let tile_px = max(u32(lighting.cluster.w), 1u);
    let d = min(g.xy, (vec2<u32>(u_view.viewport.xy) + vec2<u32>(tile_px - 1u)) / tile_px);
    let i = gid.x;
    if (i >= d.x * d.y * g.z) {
        return;
    }
    let x = i % d.x;
    let y = (i / d.x) % d.y;
    let z = i / (d.x * d.y);
    let f = (z * g.y + y) * g.x + x;
    let tile = lighting.cluster.w;
    let size = u_view.viewport.xy;
    let x0 = min(f32(x) * tile, size.x) / size.x * 2.0 - 1.0;
    let x1 = min(f32(x + 1u) * tile, size.x) / size.x * 2.0 - 1.0;
    let y0 = 1.0 - min(f32(y + 1u) * tile, size.y) / size.y * 2.0;
    let y1 = 1.0 - min(f32(y) * tile, size.y) / size.y * 2.0;
    let depth = slice_range(z);
    var lo = vec3<f32>(1e30, 1e30, -depth.y);
    var hi = vec3<f32>(-1e30, -1e30, -depth.x);
    for (var i = 0u; i < 2u; i = i + 1u) {
        let d = select(depth.x, depth.y, i == 1u);
        for (var j = 0u; j < 4u; j = j + 1u) {
            let n = vec2<f32>(select(x0, x1, (j & 1u) != 0u), select(y0, y1, (j & 2u) != 0u));
            var v = (n - view_lens()) / vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]);
            if (is_perspective()) {
                v = v * d;
            }
            lo = vec3<f32>(min(lo.xy, v), lo.z);
            hi = vec3<f32>(max(hi.xy, v), hi.z);
        }
    }
    let slots = lighting.counts.y;
    let cap = lighting.grid.w;
    var count = 0u;
    for (var i = 0u; i < slots; i = i + 1u) {
        let light = lights[i];
        if (light.pos_range.w <= 0.0) {
            continue;
        }
        if (in_froxel(light, lo, hi)) {
            count = count + 1u;
            if (count >= cap) {
                break;
            }
        }
    }
    var offset = 0u;
    if (count > 0u) {
        offset = atomicAdd(&counter[0], count);
    }
    let capacity = lighting.misc.x;
    var kept = count;
    if (offset >= capacity) {
        kept = 0u;
    } else if (offset + count > capacity) {
        kept = capacity - offset;
    }
    if (kept < count) {
        atomicAdd(&counter[1], count - kept);
    }
    var n = 0u;
    for (var i = 0u; i < slots && n < kept; i = i + 1u) {
        let light = lights[i];
        if (light.pos_range.w <= 0.0) {
            continue;
        }
        if (in_froxel(light, lo, hi)) {
            froxel_lights[offset + n] = i;
            n = n + 1u;
        }
    }
    froxels[f] = vec2<u32>(offset, kept);
    write_capture_mask(f, x0, x1, y0, y1, depth);
}

// The separating-axis test of crate::cluster::obb_touches_box: the oriented box (centre c,
// unit axes a, half extents h) against the aligned box lo..hi, on the aligned box's axes and
// the oriented box's; conservative.
fn obb_touches_box(c: vec3<f32>, a: mat3x3<f32>, h: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    let bc = (lo + hi) * 0.5;
    let be = (hi - lo) * 0.5;
    let t = c - bc;
    for (var k = 0u; k < 3u; k = k + 1u) {
        let reach = h.x * abs(a[0][k]) + h.y * abs(a[1][k]) + h.z * abs(a[2][k]);
        if (abs(t[k]) > be[k] + reach) {
            return false;
        }
    }
    for (var i = 0u; i < 3u; i = i + 1u) {
        let r = dot(be, abs(a[i]));
        if (abs(dot(t, a[i])) > h[i] + r) {
            return false;
        }
    }
    return true;
}

// Froxel f's capture mask (LGT-26): its box padded by a pixel across and 0.1% of its depth
// range at each end (crate::cluster::ClusterView::capture_froxel_box), against each of the
// view's captures in view space.
fn write_capture_mask(f: u32, x0: f32, x1: f32, y0: f32, y1: f32, depth: vec2<f32>) {
    if ((view_captures.counts.y & REFL_FROXEL_LISTS) == 0u) {
        return;
    }
    let at = view_captures.counts.z + 2u * f;
    if (at + 1u >= arrayLength(&froxel_lights)) {
        return;
    }
    let size = u_view.viewport.xy;
    let pad = 2.0 / size;
    let span = min(depth.y - depth.x, max(depth.x, 1.0));
    let dn = max(depth.x - span * 1e-3, 0.0);
    let df = depth.y + span * 1e-3;
    let nx = vec2<f32>(x0 - pad.x, x1 + pad.x);
    let ny = vec2<f32>(y0 - pad.y, y1 + pad.y);
    var lo = vec3<f32>(1e30, 1e30, -df);
    var hi = vec3<f32>(-1e30, -1e30, -dn);
    for (var i = 0u; i < 2u; i = i + 1u) {
        let d = select(dn, df, i == 1u);
        for (var j = 0u; j < 4u; j = j + 1u) {
            let n = vec2<f32>(select(nx.x, nx.y, (j & 1u) != 0u), select(ny.x, ny.y, (j & 2u) != 0u));
            var v = (n - view_lens()) / vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]);
            if (is_perspective()) {
                v = v * d;
            }
            lo = vec3<f32>(min(lo.xy, v), lo.z);
            hi = vec3<f32>(max(hi.xy, v), hi.z);
        }
    }
    var mask = vec2<u32>(0u);
    let count = min(view_captures.counts.x, REFL_MAX_CAPTURES);
    for (var i = 0u; i < count; i = i + 1u) {
        let c = view_captures.captures[i];
        let centre = (u_view.view_m * vec4<f32>(c.centre.xyz, 1.0)).xyz;
        let axes = mat3x3<f32>(
            (u_view.view_m * vec4<f32>(c.axis_x.xyz, 0.0)).xyz,
            (u_view.view_m * vec4<f32>(c.axis_y.xyz, 0.0)).xyz,
            (u_view.view_m * vec4<f32>(c.axis_z.xyz, 0.0)).xyz,
        );
        let h = vec3<f32>(c.axis_x.w, c.axis_y.w, c.axis_z.w);
        if (obb_touches_box(centre, axes, h, lo, hi)) {
            // Not `mask[i / 32u]`: D3DCompile would unroll this loop, which takes it half a minute.
            let bit = 1u << (i % 32u);
            mask = mask | select(vec2<u32>(bit, 0u), vec2<u32>(0u, bit), i >= 32u);
        }
    }
    froxel_lights[at] = mask.x;
    froxel_lights[at + 1u] = mask.y;
}
"#;

/// GTAO (Jimenez et al. 2016): visibility from horizon angles along a few screen directions.
pub const GTAO_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(2) @binding(0) var<uniform> lighting: Lighting;

fn depth_at(px: vec2<f32>) -> f32 {
    let size = vec2<i32>(u_view.viewport.xy);
    let p = clamp(vec2<i32>(px), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(depth_tex, p, 0).x;
}

@fragment
fn fs_gtao(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let d = textureLoad(depth_tex, vec2<i32>(pos.xy), 0).x;
    if (d <= 0.0) {
        return vec4<f32>(1.0);
    }
    let p = view_pos(pos.xy, d);
    let n = normalize(dir_to_view(oct_decode(textureLoad(normal_tex, vec2<i32>(pos.xy), 0).xy)));
    var v = normalize(-p);
    if (!is_perspective()) {
        v = vec3<f32>(0.0, 0.0, 1.0);
    }
    let radius = lighting.ao.x;
    var radius_px = radius * u_view.proj[1][1] * 0.5 * u_view.viewport.y;
    if (is_perspective()) {
        radius_px = radius_px / d;
    }
    if (radius_px < 1.0) {
        return vec4<f32>(1.0);
    }
    let dirs = max(u32(lighting.ao.y), 1u);
    let steps = max(u32(lighting.ao.z), 1u);
    let noise = ign(pos.xy, 0.0);
    let jitter = ign(pos.xy, 17.0);
    var visibility = 0.0;
    for (var s = 0u; s < dirs; s = s + 1u) {
        let phi = (f32(s) + noise) * PI / f32(dirs);
        let dir2 = vec2<f32>(cos(phi), sin(phi));
        let dirv = vec3<f32>(dir2.x, -dir2.y, 0.0);
        let ortho = dirv - dot(dirv, v) * v;
        let axis = normalize(cross(dirv, v));
        let proj_n = n - axis * dot(n, axis);
        let proj_len = length(proj_n);
        if (proj_len < 1e-4) {
            visibility = visibility + 1.0;
            continue;
        }
        let cos_n = clamp(dot(proj_n, v) / proj_len, -1.0, 1.0);
        let gamma = sign(dot(ortho, proj_n)) * acos(cos_n);
        var horizon = vec2<f32>(-1.0, -1.0);
        for (var k = 0u; k < steps; k = k + 1u) {
            let t = (f32(k) + jitter) / f32(steps);
            let offset = dir2 * max(t * t * radius_px, f32(k) + 1.0);
            for (var side = 0u; side < 2u; side = side + 1u) {
                let sp = pos.xy + select(offset, -offset, side == 1u);
                if (any(sp < vec2<f32>(0.0)) || any(sp >= u_view.viewport.xy)) {
                    continue;
                }
                let sd = depth_at(sp);
                if (sd <= 0.0) {
                    continue;
                }
                let delta = view_pos(sp, sd) - p;
                let len2 = dot(delta, delta);
                if (len2 < 1e-8) {
                    continue;
                }
                let falloff = clamp(1.0 - len2 / (radius * radius), 0.0, 1.0);
                let c = mix(-1.0, dot(delta, v) * inverseSqrt(len2), falloff);
                // Not `horizon[side] = ..`: for a write by index Direct3D 12's D3DCompile unrolls
                // the loops around it, and gives up on these.
                horizon = max(horizon, select(vec2<f32>(c, -1.0), vec2<f32>(-1.0, c), side == 1u));
            }
        }
        // Side 0 searched along +dir (h2), side 1 along -dir (h1).
        var h1 = -acos(clamp(horizon.y, -1.0, 1.0));
        var h2 = acos(clamp(horizon.x, -1.0, 1.0));
        h1 = gamma + max(h1 - gamma, -PI * 0.5);
        h2 = gamma + min(h2 - gamma, PI * 0.5);
        let sin_n = sin(gamma);
        let a1 = -cos(2.0 * h1 - gamma) + cos_n + 2.0 * h1 * sin_n;
        let a2 = -cos(2.0 * h2 - gamma) + cos_n + 2.0 * h2 * sin_n;
        visibility = visibility + proj_len * 0.25 * (a1 + a2);
    }
    let ao = clamp(visibility / f32(dirs), 0.0, 1.0);
    let strong = pow(ao, lighting.ao.w);
    return vec4<f32>(strong, strong, strong, 1.0);
}
"#;

/// Screen-space GI: cosine-distributed rays marched through the depth buffer; hits take last
/// frame's lit HDR, misses the probes or the sky. Output is irradiance and the hit fraction.
pub const SSGI_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var motion_tex: texture_2d<f32>;
@group(1) @binding(3) var history_tex: texture_2d<f32>;
@group(2) @binding(0) var<uniform> lighting: Lighting;
@group(2) @binding(1) var<storage, read> probes: array<vec4<f32>>;
@group(2) @binding(2) var<uniform> pass_params: vec4<f32>;

@fragment
fn fs_ssgi(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth_tex, pixel, 0).x;
    if (d <= 0.0) {
        return vec4<f32>(0.0);
    }
    let n = oct_decode(textureLoad(normal_tex, pixel, 0).xy);
    probe_normal = n;
    let pv = view_pos(pos.xy, d);
    let pw = view_to_world(pv);
    let nv = dir_to_view(n);
    let frame = tangent_frame(n);
    let rays = max(u32(lighting.gi.x), 1u);
    let steps = max(u32(lighting.gi.y), 1u);
    let trace_dist = lighting.gi.z;
    let thickness = max(lighting.gi.w, 0.02 * d);
    let history_ok = pass_params.x > 0.5;
    let near = max(u_view.params.x, 1e-3);
    let start = pv + nv * max(0.02, 0.003 * d);
    let noise = vec2<f32>(ign(pos.xy, 0.0), ign(pos.xy, 31.0));
    var sum = vec3<f32>(0.0);
    var hits = 0.0;
    for (var r = 0u; r < rays; r = r + 1u) {
        let xi = fract(r2(f32(r) + u_view.params.w * f32(rays)) + noise);
        let phi = 2.0 * PI * xi.x;
        let sin_t = sqrt(xi.y);
        let local = vec3<f32>(cos(phi) * sin_t, sin(phi) * sin_t, sqrt(max(1.0 - xi.y, 0.0)));
        let dw = normalize(frame * local);
        let dv = dir_to_view(dw);
        var radiance = ambient_radiance(pw, dw);
        let jitter = ign(pos.xy, 7.0 + f32(r));
        for (var s = 0u; s < steps; s = s + 1u) {
            let t = (f32(s) + jitter) / f32(steps);
            let q = start + dv * (t * t * trace_dist);
            if (-q.z <= near) {
                break;
            }
            let hit = project_view(q);
            if (hit.z < 0.5) {
                break;
            }
            let hp = render_texel(hit.xy);
            if (all(hp == pixel)) {
                continue;
            }
            let sd = textureLoad(depth_tex, hp, 0).x;
            if (sd <= 0.0) {
                continue;
            }
            let qd = -q.z;
            if (qd > sd && qd - sd < thickness) {
                if (history_ok) {
                    let motion = textureLoad(motion_tex, hp, 0).xy;
                    let prev = (vec2<f32>(hp) + vec2<f32>(0.5)) * u_view.viewport.zw - motion;
                    if (all(prev >= vec2<f32>(0.0)) && all(prev < vec2<f32>(1.0))) {
                        // Last frame's rectangle, which a dynamic-resolution step changes.
                        let pp = prev_render_texel(prev);
                        radiance = textureLoad(history_tex, pp, 0).rgb;
                        hits = hits + 1.0;
                    }
                }
                break;
            }
        }
        sum = sum + radiance;
    }
    return vec4<f32>(PI * sum / f32(rays), hits / f32(rays));
}
"#;

/// Screen-space reflections: one GGX visible-normal ray per pixel marched linearly across the
/// screen through the linear depth, refined by bisection. A hit takes last frame's lit HDR; a
/// miss, or a surface past the roughness limit, the probes or the sky in the reflected
/// direction. Output is that radiance and the hit confidence.
pub const SSR_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var motion_tex: texture_2d<f32>;
@group(1) @binding(3) var history_tex: texture_2d<f32>;
@group(2) @binding(0) var<uniform> lighting: Lighting;
@group(2) @binding(1) var<storage, read> probes: array<vec4<f32>>;
// History valid, 0, 0, 0.
@group(2) @binding(2) var<uniform> pass_params: vec4<f32>;
@group(2) @binding(3) var sky_cube: texture_cube<f32>;
@group(2) @binding(4) var sky_cube_samp: sampler;
// The view's reflection captures and the capture array (LGT-17).
@group(2) @binding(5) var<uniform> lighting_captures: ReflectionCaptures;
@group(2) @binding(6) var capture_cubes: texture_cube_array<f32>;
// The froxel light indices, whose tail holds the capture masks (LGT-26).
@group(2) @binding(7) var<storage, read> froxel_lights: array<u32>;

fn sky_cube_at(d: vec3<f32>, lod: f32) -> vec3<f32> {
    return textureSampleLevel(sky_cube, sky_cube_samp, d, lod).rgb;
}

fn capture_at(d: vec3<f32>, slot: u32, lod: f32) -> vec3<f32> {
    return textureSampleLevel(capture_cubes, sky_cube_samp, d, i32(slot), lod).rgb;
}

// The ray starts off its own surface: a floor, plus a share of view depth as precision falls.
const SSR_START_OFFSET_M: f32 = 0.01;
const SSR_START_OFFSET_SCALE: f32 = 0.002;
// Longest ray in view space; clipping to the screen bounds the work, not this.
const SSR_MAX_DISTANCE_M: f32 = 500.0;
// How deep a depth-buffer surface is assumed to be, so rays pass behind thin objects.
const SSR_THICKNESS_M: f32 = 0.15;
const SSR_THICKNESS_SCALE: f32 = 0.02;
// Bisection steps between the last miss and the first candidate step.
const SSR_REFINE_STEPS: u32 = 4u;
// Share of the screen over which hits fade out at its edges, where the trace runs out of data.
const SSR_EDGE_FADE: f32 = 0.06;

// A GGX visible normal around +z for view direction `v` in the same frame (spherical caps,
// Dupuy and Benyoub 2023).
fn sample_vndf(v: vec3<f32>, alpha: f32, u: vec2<f32>) -> vec3<f32> {
    let vh = normalize(vec3<f32>(alpha * v.x, alpha * v.y, v.z));
    let phi = 2.0 * PI * u.x;
    let z = (1.0 - u.y) * (1.0 + vh.z) - vh.z;
    let sin_t = sqrt(clamp(1.0 - z * z, 0.0, 1.0));
    let h = vec3<f32>(sin_t * cos(phi), sin_t * sin(phi), z) + vh;
    return normalize(vec3<f32>(alpha * h.x, alpha * h.y, max(h.z, 0.0)));
}

fn screen_of(ndc: vec2<f32>) -> vec2<f32> {
    return vec2<f32>((ndc.x * 0.5 + 0.5) * u_view.viewport.x, (0.5 - ndc.y * 0.5) * u_view.viewport.y);
}

@fragment
fn fs_ssr(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth_tex, pixel, 0).x;
    if (d <= 0.0) {
        return vec4<f32>(0.0);
    }
    let nm = textureLoad(normal_tex, pixel, 0);
    let n = oct_decode(nm.xy);
    probe_normal = n;
    let roughness = clamp(nm.z, 0.045, 1.0);
    let max_roughness = lighting.frame.z;
    let pv = view_pos(pos.xy, d);
    let pw = view_to_world(pv);
    var v = normalize(u_view.camera_pos.xyz - pw);
    if (!is_perspective()) {
        v = transpose(view_rot()) * vec3<f32>(0.0, 0.0, 1.0);
    }
    let mirror = reflect(-v, n);
    if (roughness >= max_roughness) {
        return vec4<f32>(ambient_specular(pw, mirror, roughness), 0.0);
    }

    // Direction: a visible normal of the same lobe the resolve's BRDF uses.
    let frame = tangent_frame(n);
    var v_local = transpose(frame) * v;
    v_local.z = max(v_local.z, 1e-4);
    let xi = fract(r2(u_view.params.w) + vec2<f32>(ign(pos.xy, 41.0), ign(pos.xy, 43.0)));
    let h = frame * sample_vndf(normalize(v_local), roughness * roughness, xi);
    var r = reflect(-v, h);
    if (dot(n, r) <= 0.0) {
        r = mirror;
    }
    // The ray already follows the lobe: the sharpest sky.
    let fallback = ambient_specular(pw, r, 0.0);

    // The ray in view space, kept in front of the near plane.
    let rv = dir_to_view(r);
    let near = max(u_view.params.x, 1e-3);
    let p0 = pv + dir_to_view(n) * max(SSR_START_OFFSET_M, SSR_START_OFFSET_SCALE * d);
    var len = SSR_MAX_DISTANCE_M;
    if (p0.z + rv.z * len > -near) {
        len = 0.99 * (-near - p0.z) / rv.z;
    }
    if (len <= 0.0) {
        return vec4<f32>(fallback, 0.0);
    }
    let p1 = p0 + rv * len;

    // Screen-space end points; 1/w and P/w interpolate linearly across the screen.
    let h0 = u_view.proj * vec4<f32>(p0, 1.0);
    let h1 = u_view.proj * vec4<f32>(p1, 1.0);
    let k0 = 1.0 / h0.w;
    var k1 = 1.0 / h1.w;
    let q0 = p0 * k0;
    var q1 = p1 * k1;
    let s0 = screen_of(h0.xy * k0);
    var s1 = screen_of(h1.xy * k1);
    let lo = vec2<f32>(0.5);
    let hi = u_view.viewport.xy - vec2<f32>(0.5);
    let delta = s1 - s0;
    var t_end = 1.0;
    for (var a = 0; a < 2; a = a + 1) {
        if (s1[a] > hi[a]) {
            t_end = min(t_end, (hi[a] - s0[a]) / delta[a]);
        }
        if (s1[a] < lo[a]) {
            t_end = min(t_end, (lo[a] - s0[a]) / delta[a]);
        }
    }
    t_end = max(t_end, 0.0);
    s1 = s0 + delta * t_end;
    q1 = mix(q0, q1, t_end);
    k1 = mix(k0, k1, t_end);
    if (length(s1 - s0) < 1.0) {
        return vec4<f32>(fallback, 0.0);
    }

    // March for the first step whose depth interval crosses a surface's assumed thickness.
    let steps = max(u32(lighting.frame.y), 1u);
    let jitter = ign(pos.xy, 47.0);
    var prev_t = 0.0;
    var prev_d = -q0.z / k0;
    var hit_t = -1.0;
    for (var i = 0u; i < steps; i = i + 1u) {
        let t = (f32(i) + jitter) / f32(steps);
        let sp = vec2<i32>(floor(mix(s0, s1, t)));
        let ray_d = -mix(q0.z, q1.z, t) / mix(k0, k1, t);
        let scene_d = textureLoad(depth_tex, sp, 0).x;
        if (scene_d > 0.0 && any(sp != pixel)) {
            let thickness = max(SSR_THICKNESS_M, SSR_THICKNESS_SCALE * scene_d);
            if (max(prev_d, ray_d) >= scene_d && min(prev_d, ray_d) <= scene_d + thickness) {
                hit_t = t;
                break;
            }
        }
        prev_t = t;
        prev_d = ray_d;
    }
    if (hit_t < 0.0) {
        return vec4<f32>(fallback, 0.0);
    }
    var lo_t = prev_t;
    var hi_t = hit_t;
    for (var k = 0u; k < SSR_REFINE_STEPS; k = k + 1u) {
        let mid = 0.5 * (lo_t + hi_t);
        let sp = vec2<i32>(floor(mix(s0, s1, mid)));
        let ray_d = -mix(q0.z, q1.z, mid) / mix(k0, k1, mid);
        let scene_d = textureLoad(depth_tex, sp, 0).x;
        if (scene_d > 0.0 && ray_d >= scene_d) {
            hi_t = mid;
        } else {
            lo_t = mid;
        }
    }
    var hp = vec2<i32>(floor(mix(s0, s1, hi_t)));
    if (textureLoad(depth_tex, hp, 0).x <= 0.0) {
        hp = vec2<i32>(floor(mix(s0, s1, hit_t)));
    }

    // A back face is not what the ray saw.
    let n_hit = oct_decode(textureLoad(normal_tex, hp, 0).xy);
    if (dot(n_hit, -r) <= 0.0) {
        return vec4<f32>(fallback, 0.0);
    }
    if (pass_params.x < 0.5) {
        return vec4<f32>(fallback, 0.0);
    }
    let uv = (vec2<f32>(hp) + vec2<f32>(0.5)) * u_view.viewport.zw;
    let prev_uv = uv - textureLoad(motion_tex, hp, 0).xy;
    if (any(prev_uv < vec2<f32>(0.0)) || any(prev_uv >= vec2<f32>(1.0))) {
        return vec4<f32>(fallback, 0.0);
    }
    let hit_radiance = textureLoad(history_tex, prev_render_texel(prev_uv), 0).rgb;
    let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let edge_fade = clamp(edge / SSR_EDGE_FADE, 0.0, 1.0);
    let rough_fade = 1.0 - smoothstep(0.5 * max_roughness, max_roughness, roughness);
    let conf = edge_fade * rough_fade;
    return vec4<f32>(mix(fallback, hit_radiance, conf), conf);
}
"#;

/// Temporal accumulation for one denoised signal: last frame's history reprojected with motion
/// vectors, dropped where the reprojected depth disagrees. With `params.w` 1 (specular) the
/// history is first clipped to the noisy signal's 3×3 neighbourhood (variance clipping, Salvi
/// 2016), so a reflection that moved does not smear.
pub const TEMPORAL_WGSL: &str = r#"
@group(1) @binding(0) var noisy_tex: texture_2d<f32>;
@group(1) @binding(1) var history_tex: texture_2d<f32>;
@group(1) @binding(2) var depth_tex: texture_2d<f32>;
@group(1) @binding(3) var depth_history_tex: texture_2d<f32>;
@group(1) @binding(4) var motion_tex: texture_2d<f32>;
// Smallest blend weight, longest history, history valid, 1 to clip the history.
@group(2) @binding(0) var<uniform> params: vec4<f32>;

// Standard deviations either side of the neighbourhood mean that history may keep.
const CLIP_GAMMA: f32 = 1.25;

fn clip_to_neighbourhood(pixel: vec2<i32>, history: vec3<f32>) -> vec3<f32> {
    let size = vec2<i32>(u_view.viewport.xy);
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let q = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let c = textureLoad(noisy_tex, q, 0).rgb;
            m1 = m1 + c;
            m2 = m2 + c * c;
        }
    }
    let mean = m1 / 9.0;
    let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    return clamp(history, mean - CLIP_GAMMA * sigma, mean + CLIP_GAMMA * sigma);
}

@fragment
fn fs_temporal(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(pos.xy);
    let current = textureLoad(noisy_tex, pixel, 0);
    let d = textureLoad(depth_tex, pixel, 0).x;
    if (d <= 0.0) {
        return vec4<f32>(current.rgb, 0.0);
    }
    var hist_len = 0.0;
    var history = vec3<f32>(0.0);
    if (params.z > 0.5) {
        let motion = textureLoad(motion_tex, pixel, 0).xy;
        let prev = (pos.xy) * u_view.viewport.zw - motion;
        if (all(prev >= vec2<f32>(0.0)) && all(prev < vec2<f32>(1.0))) {
            // Last frame's rectangle, which a dynamic-resolution step changes.
            let pp = prev_render_texel(prev);
            let world = view_to_world(view_pos(pos.xy, d));
            let clip = u_view.prev_view_proj * vec4<f32>(world, 1.0);
            var expected = clip.w;
            if (!is_perspective()) {
                expected = (u_view.proj[3][2] - clip.z) / u_view.proj[2][2];
            }
            let stored = textureLoad(depth_history_tex, pp, 0).x;
            if (abs(stored - expected) <= 0.05 * expected + 0.01) {
                let h = textureLoad(history_tex, pp, 0);
                history = h.rgb;
                hist_len = h.a;
                if (params.w > 0.5) {
                    history = clip_to_neighbourhood(pixel, history);
                }
            }
        }
    }
    let alpha = max(1.0 / (hist_len + 1.0), params.x);
    let blended = mix(history, current.rgb, alpha);
    return vec4<f32>(blended, min(hist_len + 1.0, params.y));
}
"#;

/// One à-trous wavelet pass (Dammertz et al. 2010) with depth and normal edge stops.
pub const ATROUS_WGSL: &str = r#"
@group(1) @binding(0) var input_tex: texture_2d<f32>;
@group(1) @binding(1) var depth_tex: texture_2d<f32>;
@group(1) @binding(2) var normal_tex: texture_2d<f32>;
// Step in pixels, 0, 0, 0.
@group(2) @binding(0) var<uniform> params: vec4<f32>;

@fragment
fn fs_atrous(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(pos.xy);
    let center = textureLoad(input_tex, pixel, 0);
    let d = textureLoad(depth_tex, pixel, 0).x;
    if (d <= 0.0) {
        return center;
    }
    let n = oct_decode(textureLoad(normal_tex, pixel, 0).xy);
    let l = luma(center.rgb);
    let step = i32(params.x);
    let size = vec2<i32>(u_view.viewport.xy);
    let kernel = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let q = pixel + vec2<i32>(x, y) * step;
            if (any(q < vec2<i32>(0)) || any(q >= size)) {
                continue;
            }
            let dq = textureLoad(depth_tex, q, 0).x;
            if (dq <= 0.0) {
                continue;
            }
            let cq = textureLoad(input_tex, q, 0);
            let nq = oct_decode(textureLoad(normal_tex, q, 0).xy);
            let wz = exp(-abs(dq - d) / max(0.03 * d * f32(step), 1e-3));
            let wn = pow(max(dot(n, nq), 0.0), 32.0);
            let wl = exp(-abs(luma(cq.rgb) - l) / (4.0 * (l + 0.05)));
            let w = kernel[x + 2] * kernel[y + 2] * wz * wn * wl;
            sum = sum + cq.rgb * w;
            total = total + w;
        }
    }
    return vec4<f32>(sum / max(total, 1e-6), center.a);
}
"#;

/// The resolve: every light over the G-buffer, shadows, indirect light and emissive into HDR,
/// and the same without drawn emitters' emission into `lighting.gi_source`. Takes [`LTC_WGSL`],
/// `euc_renderer::GBUFFER_MODEL_WGSL` and [`shading_models_wgsl`]: punctual lights go through
/// `model_cos`, which runs the standard BRDF on standard pixels and dispatches the others on
/// the model word.
/// Shadow lookups the resolve and the lighting volume share: the sun occlusion map, the
/// cascades and the local shadow maps. A shader that includes it declares `lighting`,
/// `layers`, `shadow_slots`, `cascade_tex`, `local_tex`, `shadow_sampler` and `occlusion_tex`.
pub const SHADOW_LOOKUP_WGSL: &str = r#"
// `SunOcclusion::at`: the occlusion map where the light's ray through p crosses its plane,
// bilinear and held at the edge, faded out above the plane.
fn sun_occlusion(p: vec3<f32>) -> f32 {
    if ((lighting.counts.w & FLAG_SUN_OCCLUSION) == 0u) {
        return 1.0;
    }
    let m = lighting.occlusion_map;
    let l = lighting.occlusion_dir;
    let n = i32(textureDimensions(occlusion_tex).x);
    let t = (m.y - p.y) / l.y;
    let q = (p.xz - m.xz) + l.xz * t;
    let top = f32(n - 1);
    let f = clamp(q * (f32(n) / m.w) + vec2<f32>(0.5 * f32(n) - 0.5), vec2<f32>(0.0), vec2<f32>(top));
    let f0 = floor(f);
    let w = f - f0;
    let i0 = vec2<i32>(f0);
    let i1 = min(i0 + vec2<i32>(1), vec2<i32>(n - 1));
    let a = textureLoad(occlusion_tex, i0, 0).r;
    let b = textureLoad(occlusion_tex, vec2<i32>(i1.x, i0.y), 0).r;
    let c = textureLoad(occlusion_tex, vec2<i32>(i0.x, i1.y), 0).r;
    let d = textureLoad(occlusion_tex, i1, 0).r;
    let top_row = a + (b - a) * w.x;
    let v = top_row + ((c + (d - c) * w.x) - top_row) * w.y;
    let above = clamp((p.y - m.y) / l.w, 0.0, 1.0);
    return v + (1.0 - v) * above;
}

fn vogel(i: u32, count: u32, phi: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(count));
    let t = f32(i) * 2.39996323 + phi;
    return r * vec2<f32>(cos(t), sin(t));
}

fn filter_cascade(layer: u32, uv: vec2<f32>, z: f32, phi: f32) -> f32 {
    let samples = max(lighting.misc.z, 1u);
    let radius = lighting.shadow.w / lighting.shadow.x;
    var sum = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let o = select(vogel(i, samples, phi) * radius, vec2<f32>(0.0), samples == 1u);
        sum = sum + textureSampleCompareLevel(cascade_tex, shadow_sampler, uv + o, i32(layer), z);
    }
    return sum / f32(samples);
}

fn filter_local(layer: u32, uv: vec2<f32>, z: f32, phi: f32) -> f32 {
    let samples = max(lighting.misc.z, 1u);
    let radius = lighting.shadow.w / lighting.shadow.y;
    var sum = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let o = select(vogel(i, samples, phi) * radius, vec2<f32>(0.0), samples == 1u);
        sum = sum + textureSampleCompareLevel(local_tex, shadow_sampler, clamp(uv + o, vec2<f32>(0.0), vec2<f32>(1.0)), i32(layer), z);
    }
    return sum / f32(samples);
}

fn cascade_index(view_depth: f32) -> u32 {
    let count = lighting.counts.z;
    for (var i = 0u; i < count; i = i + 1u) {
        if (view_depth < lighting.splits[i]) {
            return i;
        }
    }
    return count;
}

fn sun_shadow(p: vec3<f32>, n: vec3<f32>, l: vec3<f32>, view_depth: f32, phi: f32) -> f32 {
    if ((lighting.counts.w & FLAG_SUN_SHADOW) == 0u) {
        return 1.0;
    }
    let count = lighting.counts.z;
    let index = cascade_index(view_depth);
    if (index >= count) {
        return 1.0;
    }
    let cascade = lighting.cascades[index];
    let texel = cascade.params.x;
    let biased = p + n * (lighting.sun_bias.x * texel) + l * (lighting.sun_bias.y * texel);
    let clip = cascade.view_proj * vec4<f32>(biased, 1.0);
    let uv = clip.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || clip.z <= 0.0 || clip.z >= 1.0) {
        return 1.0;
    }
    let s = filter_cascade(index, uv, clip.z, phi);
    // Fade out over the last tenth of the shadow distance.
    let last = lighting.splits[count - 1u];
    let fade = clamp((view_depth - last * 0.9) / (last * 0.1), 0.0, 1.0);
    return mix(s, 1.0, fade);
}

// The raster slope bias of a shadow map, in texels (euc_renderer's SHADOW_SLOPE_BIAS).
const SHADOW_SLOPE_TEXELS: f32 = 2.0;
const REACH_UNLIMITED: f32 = 1e6;

// How far along a ray toward the light, in metres, a shadow map with texels of `texel` metres may
// miss a caster: it moves its receivers off the surface by `bias` texels (normal, constant) and
// misses more by its own slope bias and blur, and a low light crosses that height slowly.
fn shadow_reach(texel: f32, bias: vec2<f32>, n: vec3<f32>, l: vec3<f32>) -> f32 {
    return texel * (bias.x + bias.y + SHADOW_SLOPE_TEXELS + lighting.shadow.w) / max(dot(n, l), 0.05);
}

// The sun's [`shadow_reach`] at view distance `view_depth`; without end where no cascade is.
fn sun_reach(n: vec3<f32>, l: vec3<f32>, view_depth: f32) -> f32 {
    let index = cascade_index(view_depth);
    if ((lighting.counts.w & FLAG_SUN_SHADOW) == 0u || index >= lighting.counts.z) {
        return REACH_UNLIMITED;
    }
    return shadow_reach(lighting.cascades[index].params.x, lighting.sun_bias.xy, n, l);
}

// A local light's [`shadow_reach`] at `dist` metres from it. Every face of a point light has the
// same texel and bias. For a light with a shadow map.
fn local_reach(slot: u32, dist: f32, n: vec3<f32>, l: vec3<f32>) -> f32 {
    let params = layers[shadow_slots[slot] - 1u].params;
    return shadow_reach(params.x * dist, params.yz, n, l);
}

fn cube_face(v: vec3<f32>) -> u32 {
    let a = abs(v);
    if (a.x >= a.y && a.x >= a.z) {
        return select(1u, 0u, v.x >= 0.0);
    }
    if (a.y >= a.z) {
        return select(3u, 2u, v.y >= 0.0);
    }
    return select(5u, 4u, v.z >= 0.0);
}

// Whether a light has a shadow map in this view.
fn local_mapped(slot: u32) -> bool {
    let count = arrayLength(&shadow_slots);
    return (lighting.counts.w & FLAG_LOCAL_SHADOW) != 0u && slot < count && shadow_slots[min(slot, count - 1u)] != 0u;
}

// Where a light hangs (lights.rs): 0 for not known, 1 for outside, else a room's number.
fn light_place(light: GpuLight) -> u32 {
    return select(0u, u32(light.dir_kind.x), light_kind(light) == KIND_POINT);
}

fn page_place(page: u32) -> u32 {
    return bitcast<u32>(probes[page + 1u].w) >> PAGE_PLACE_SHIFT;
}

// What a page without a channel for a light says of it: 1, but for a lamp without a map, which the walls
// of its place stop (LGT-73).
fn channel_missing(page: u32, code: u32) -> f32 {
    if (code == LIGHTMAP_SUN || (code & CHANNEL_UNMAPPED) == 0u) {
        return 1.0;
    }
    let place = light_place(lights[(code & ~CHANNEL_UNMAPPED) - 1u]);
    return select(0.0, 1.0, place == 0u || place == page_place(page));
}

// What the probes' channels hold at p that counts there: a lamp that they hold for want of a map counts
// only where it has none in this view and reaches p, so its channel is not read in vain.
fn static_lights_at(p: vec3<f32>) -> vec4<u32> {
    let held = probe_shadow_lights(p);
    var out: array<u32, 4>;
    for (var c = 0u; c < 4u; c = c + 1u) {
        out[c] = held[c];
        if (held[c] != LIGHTMAP_SUN && (held[c] & CHANNEL_UNMAPPED) != 0u) {
            let slot = (held[c] & ~CHANNEL_UNMAPPED) - 1u;
            let reach = lights[slot].pos_range;
            let to = reach.xyz - p;
            if (local_mapped(slot) || dot(to, to) >= reach.w * reach.w) {
                out[c] = 0u;
            }
        }
    }
    return vec4<u32>(out[0], out[1], out[2], out[3]);
}

// The places of the page p reads and of the one behind an opening, and that one's share.
struct Places {
    here: u32,
    there: u32,
    w: f32,
};

// 0 for both where nothing is known of p: no pages, or no page there.
fn places_at(p: vec3<f32>) -> Places {
    let wanted = FLAG_PROBE_SHADOW | FLAG_PROBE_PAGED;
    if ((lighting.counts.w & wanted) != wanted) {
        return Places(0u, 0u, 0.0);
    }
    let own = own_page(p - lighting.probe_origin.xyz);
    if (own.page == NO_PAGE) {
        return Places(0u, 0u, 0.0);
    }
    let here = page_place(own.page);
    if (own.w <= 0.0 || own.other == NO_PAGE) {
        return Places(here, here, 0.0);
    }
    return Places(here, page_place(own.other), own.w);
}

// The share of a lamp that p sees past the static casters no map of this view holds, by the channels
// of static_lights_at or of a lightmap (LGT-23, LGT-73). A lamp with neither a channel nor a map lights
// its own place alone, blended at an opening as the light is.
fn static_visibility(slot: u32, light: GpuLight, places: Places, channels: vec4<u32>, mask: vec4<f32>) -> f32 {
    let code = slot + 1u;
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (channels[k] == code || channels[k] == (code | CHANNEL_UNMAPPED)) {
            return mask[k];
        }
    }
    let place = light_place(light);
    if (place == 0u || places.here == 0u || local_mapped(slot)) {
        return 1.0;
    }
    return mix(select(0.0, 1.0, place == places.here), select(0.0, 1.0, place == places.there), places.w);
}

fn local_shadow(slot: u32, p: vec3<f32>, n: vec3<f32>, l: vec3<f32>, dist: f32, phi: f32) -> f32 {
    if ((lighting.counts.w & FLAG_LOCAL_SHADOW) == 0u || slot >= arrayLength(&shadow_slots)) {
        return 1.0;
    }
    let mapped = shadow_slots[slot];
    if (mapped == 0u) {
        return 1.0;
    }
    var layer = mapped - 1u;
    let first = layers[layer];
    if (first.light.w > 0.5) {
        layer = layer + cube_face(p - first.light.xyz);
    }
    let shadow = layers[layer];
    let texel = shadow.params.x * dist;
    let biased = p + n * (shadow.params.y * texel) + l * (shadow.params.z * texel);
    let clip = shadow.view_proj * vec4<f32>(biased, 1.0);
    if (clip.w <= 0.0) {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    return filter_local(layer, uv, ndc.z, phi);
}
"#;

/// `channel_missing` for the shaders that take [`AMBIENT_WGSL`] without [`SHADOW_LOOKUP_WGSL`]: they
/// read no lamp's channel.
pub(crate) const NO_LAMP_CHANNELS_WGSL: &str = r#"
fn channel_missing(page: u32, code: u32) -> f32 {
    return 1.0;
}
"#;

/// The lighting volume (LGT-16), after [`COMMON_WGSL`], [`AMBIENT_WGSL`] and
/// [`SHADOW_LOOKUP_WGSL`]: one invocation a cell, writing its four texels. The CPU twin is
/// [`crate::volume::volume_cell`] (lights and ambient) beside the shadow lookups.
pub const VOLUME_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> lighting: Lighting;
@group(1) @binding(1) var<storage, read> lights: array<GpuLight>;
@group(1) @binding(2) var<storage, read> froxels: array<vec2<u32>>;
@group(1) @binding(3) var<storage, read> froxel_lights: array<u32>;
@group(1) @binding(4) var<storage, read> layers: array<ShadowLayer>;
@group(1) @binding(5) var<storage, read> shadow_slots: array<u32>;
@group(1) @binding(6) var<storage, read> probes: array<vec4<f32>>;
// Cells x, y, z, cells per froxel along each axis.
@group(1) @binding(7) var<uniform> volume_dims: vec4<u32>;
@group(2) @binding(0) var cascade_tex: texture_depth_2d_array;
@group(2) @binding(1) var local_tex: texture_depth_2d_array;
@group(2) @binding(2) var shadow_sampler: sampler_comparison;
@group(2) @binding(3) var occlusion_tex: texture_2d<f32>;
@group(2) @binding(4) var volume_out: texture_storage_2d_array<rgba16float, write>;

// `volume::VOLUME_HALF_MAX`.
const VOLUME_HALF_MAX: f32 = 65000.0;
const SH_Y0: f32 = 0.282095;
const SH_Y1: f32 = 0.488603;

struct Incident {
    // Toward the light.
    l: vec3<f32>,
    // Irradiance across a surface facing it; 0 when the light gives nothing.
    e: vec3<f32>,
    dist: f32,
};

// `volume::incident`: point and spot lights by the resolve's windowed inverse square, area
// lights as cosine-lobed points at their centre; no light nearer than sqrt(min2).
fn volume_incident(light: GpuLight, p: vec3<f32>, min2: f32) -> Incident {
    var out = Incident(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0), 1.0);
    let range = light.pos_range.w;
    let kind = light_kind(light);
    if (kind >= KIND_QUAD) {
        let two_sided = (area_flags(light) & AREA_TWO_SIDED) != 0u;
        let normal = area_normal(light);
        if (!two_sided && dot(normal, p - light.pos_range.xyz) <= 0.0) {
            return out;
        }
        let ce = area_center_extent(light);
        let d = max(length(p - ce.xyz) - ce.w, 0.0);
        let ratio = d * d / max(range * range, 1e-8);
        let w = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        let window = w * w;
        let to = ce.xyz - p;
        let d2 = max(dot(to, to), 1e-8);
        let dist = sqrt(d2);
        let l = to / dist;
        var cos_l = -dot(normal, l);
        if (two_sided) {
            cos_l = abs(cos_l);
        } else {
            cos_l = max(cos_l, 0.0);
        }
        var size = 3.14159265 * light.cone.x * light.cone.x;
        if (kind == KIND_QUAD) {
            size = 4.0 * length(cross(light.cone.xyz, light.dir_kind.xyz));
        } else if (kind == KIND_TRIANGLE) {
            size = 0.5 * length(cross(light.dir_kind.xyz, light.cone.xyz));
        }
        let s = size * cos_l / max(d2, min2) * window;
        return Incident(l, light.color.rgb * max(s, 0.0), dist);
    }
    let to = light.pos_range.xyz - p;
    let dist2 = dot(to, to);
    if (dist2 >= range * range) {
        return out;
    }
    let dist = sqrt(dist2);
    let l = to / max(dist, 1e-5);
    let ratio = dist2 / (range * range);
    let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
    var attenuation = window * window / max(dist2, min2);
    if (kind == KIND_SPOT) {
        let a = clamp(dot(-l, light.dir_kind.xyz) * light.cone.y + light.cone.z, 0.0, 1.0);
        attenuation = attenuation * a * a;
    }
    return Incident(l, light.color.rgb * max(attenuation, 0.0), dist);
}

// The centre of the on-screen part of cell i along an axis of `size` pixels.
fn volume_pixel_centre(i: u32, cell: f32, size: f32) -> f32 {
    return 0.5 * (min(f32(i) * cell, size) + min(f32(i + 1u) * cell, size));
}

fn volume_clamp(v: vec3<f32>) -> vec3<f32> {
    return clamp(v, vec3<f32>(-VOLUME_HALF_MAX), vec3<f32>(VOLUME_HALF_MAX));
}

@compute @workgroup_size(64)
fn build_volume(@builtin(global_invocation_id) gid: vec3<u32>) {
    // Every uniform the cell needs is read before anything branches on the invocation, and no
    // invocation returns early: only the store is skipped past the last cell.
    let dims = volume_dims;
    let g = lighting.grid;
    let cluster = lighting.cluster;
    let flags = lighting.counts.w;
    let dir_count = lighting.counts.x;
    let size = u_view.viewport.xy;
    let scale = vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]);
    let perspective = is_perspective();
    let detail = max(dims.w, 1u);
    // One dispatch row a slice of cells: x and y from gid.x, the slice from gid.y.
    let plane = dims.x * dims.y;
    let in_grid = gid.x < plane && gid.y < dims.z;
    let f = min(gid.x, max(plane, 1u) - 1u);
    let x = f % max(dims.x, 1u);
    let y = f / max(dims.x, 1u);
    let z = min(gid.y, max(dims.z, 1u) - 1u);

    // The cell's centre, as `VolumeGrid::cell_centre`.
    let cell = cluster.w / f32(detail);
    let px = vec2<f32>(volume_pixel_centre(x, cell, size.x), volume_pixel_centre(y, cell, size.y));
    let s = (f32(z) + 0.5) / f32(detail);
    let near = cluster.x;
    var d = near + s / cluster.z;
    if (perspective) {
        d = near * exp(s / cluster.z);
    }
    let ndc = vec2<f32>(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0);
    var vxy = (ndc - view_lens()) / scale;
    var width = cell * 2.0 / (size.x * scale.x);
    if (perspective) {
        vxy = vxy * d;
        width = width * d;
    }
    let p = view_to_world(vec3<f32>(vxy, -d));
    let min2 = max(0.25 * width * width, 1e-4);
    // Static lights' shadows the maps leave out under `baked`, from the probes (LGT-23).
    let static_lights = static_lights_at(p);
    let places = places_at(p);
    let static_mask = probe_shadow(p, static_lights);

    // The local lights of the froxel that holds the cell, each shadowed where it has a map.
    var c0 = vec3<f32>(0.0);
    var c1y = vec3<f32>(0.0);
    var c1z = vec3<f32>(0.0);
    var c1x = vec3<f32>(0.0);
    let fx = min(x / detail, max(g.x, 1u) - 1u);
    let fy = min(y / detail, max(g.y, 1u) - 1u);
    let fz = min(z / detail, max(g.z, 1u) - 1u);
    let froxel = froxels[min((fz * g.y + fy) * g.x + fx, arrayLength(&froxels) - 1u)];
    let count = min(froxel.y, g.w);
    let total_slots = arrayLength(&froxel_lights);
    for (var i = 0u; i < count; i = i + 1u) {
        let at = froxel.x + i;
        if (at >= total_slots) {
            break;
        }
        let slot = froxel_lights[at];
        let light = lights[slot];
        let inc = volume_incident(light, p, min2);
        if (all(inc.e <= vec3<f32>(0.0))) {
            continue;
        }
        let baked = static_visibility(slot, light, places, static_lights, static_mask);
        let e = inc.e * local_shadow(slot, p, vec3<f32>(0.0), inc.l, inc.dist, 0.0) * baked;
        c0 = c0 + e * SH_Y0;
        c1y = c1y + e * (SH_Y1 * inc.l.y);
        c1z = c1z + e * (SH_Y1 * inc.l.z);
        c1x = c1x + e * (SH_Y1 * inc.l.x);
    }

    // Ambient: the probes where they cover the cell, else the sky's SH, else the hemispheres.
    var probe = probe_sh(p);
    if ((flags & FLAG_PROBES) != 0u && probe[0].w > 0.0) {
        c0 = c0 + probe[0].rgb;
        c1y = c1y + probe[1].rgb;
        c1z = c1z + probe[2].rgb;
        c1x = c1x + probe[3].rgb;
    } else if ((flags & FLAG_SKY_SH) != 0u) {
        c0 = c0 + lighting.sky_sh[0].rgb;
        c1y = c1y + lighting.sky_sh[1].rgb;
        c1z = c1z + lighting.sky_sh[2].rgb;
        c1x = c1x + lighting.sky_sh[3].rgb;
    } else {
        c0 = c0 + (SH_Y0 * 2.0 * PI) * (lighting.sky_up.rgb + lighting.sky_down.rgb);
        c1y = c1y + (SH_Y1 * PI) * (lighting.sky_up.rgb - lighting.sky_down.rgb);
    }

    // How much of directional light 0 reaches the centre: its cascades, then the sun
    // occlusion map, as the resolve shadows it (with no surface, so no normal bias).
    var visibility = 1.0;
    if (dir_count > 0u) {
        let sun = lighting.dirs[0];
        if (sun.color.w > 0.5) {
            visibility = sun_shadow(p, vec3<f32>(0.0), -sun.dir.xyz, d, 0.0);
        }
        visibility = visibility * sun_occlusion(p) * lightmap_mask(static_lights, static_mask, LIGHTMAP_SUN);
    }

    if (in_grid) {
        let layer = i32(z);
        textureStore(volume_out, vec2<i32>(i32(x), i32(y)), layer, vec4<f32>(volume_clamp(c0), visibility));
        textureStore(volume_out, vec2<i32>(i32(dims.x + x), i32(y)), layer, vec4<f32>(volume_clamp(c1y), 0.0));
        textureStore(volume_out, vec2<i32>(i32(2u * dims.x + x), i32(y)), layer, vec4<f32>(volume_clamp(c1z), 0.0));
        textureStore(volume_out, vec2<i32>(i32(3u * dims.x + x), i32(y)), layer, vec4<f32>(volume_clamp(c1x), 0.0));
    }
}
"#;

/// POST-30: the store rule of the resolve's outputs, standalone so a test can run it. The
/// resolve's source starts with it.
pub const LIT_STORE_WGSL: &str = r#"
// POST-30: the resolve stores only what a half float holds. A lit value past 65504 (a sunlit
// specular core) would be stored as +Inf by some devices (SwiftShader) and 65504 by others
// (lavapipe); an Inf in `lighting.gi_source` then turns to NaN in the reflection and GI
// filters and comes back through the next frame's indirect light. So each channel is clamped
// to the largest finite half float, and NaN (tested from the bits, which a compiler cannot
// assume away) stored as 0: the rule post applies to what it reads (`euc_post::hdr_finite`).
const LIT_HALF_MAX: f32 = 65504.0;

fn lit_store_channel(v: f32) -> f32 {
    let bits = bitcast<u32>(v);
    if ((bits & 0x7f800000u) == 0x7f800000u && (bits & 0x007fffffu) != 0u) {
        return 0.0;
    }
    if ((bits & 0x7fffffffu) >= 0x7f800000u) {
        return select(LIT_HALF_MAX, -LIT_HALF_MAX, (bits & 0x80000000u) != 0u);
    }
    return clamp(v, -LIT_HALF_MAX, LIT_HALF_MAX);
}

fn lit_store(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(lit_store_channel(c.r), lit_store_channel(c.g), lit_store_channel(c.b), c.a);
}

"#;

pub const RESOLVE_WGSL: &str = r#"
@group(1) @binding(0) var albedo_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var emissive_tex: texture_2d<f32>;
@group(1) @binding(3) var depth_tex: texture_2d<f32>;
@group(1) @binding(4) var ao_tex: texture_2d<f32>;
@group(1) @binding(5) var gi_tex: texture_2d<f32>;
@group(1) @binding(6) var reflections_tex: texture_2d<f32>;
// The lightmap pass's target (LGT-21): see `LIGHTMAP_WGSL`.
@group(1) @binding(7) var lightmap_tex: texture_2d<u32>;
@group(2) @binding(0) var<uniform> lighting: Lighting;
@group(2) @binding(1) var<storage, read> lights: array<GpuLight>;
@group(2) @binding(2) var<storage, read> froxels: array<vec2<u32>>;
@group(2) @binding(3) var<storage, read> froxel_lights: array<u32>;
@group(2) @binding(4) var<storage, read> layers: array<ShadowLayer>;
@group(2) @binding(5) var<storage, read> shadow_slots: array<u32>;
@group(2) @binding(6) var<storage, read> probes: array<vec4<f32>>;
// Per lightmap this frame, the light each mask channel holds: 0 none, LIGHTMAP_SUN the shadowed
// directional light, slot + 1 a local light (LGT-21).
@group(2) @binding(7) var<storage, read> lightmap_lights: array<vec4<u32>>;
// The view's reflection captures and the capture array (LGT-17).
@group(2) @binding(8) var<uniform> lighting_captures: ReflectionCaptures;
@group(2) @binding(9) var capture_cubes: texture_cube_array<f32>;
@group(3) @binding(0) var cascade_tex: texture_depth_2d_array;
@group(3) @binding(1) var local_tex: texture_depth_2d_array;
@group(3) @binding(2) var shadow_sampler: sampler_comparison;
// Bindings 3 to 5 of group 3 are the LTC table, declared in `LTC_WGSL`.
@group(3) @binding(6) var occlusion_tex: texture_2d<f32>;
@group(3) @binding(7) var sky_cube: texture_cube<f32>;

fn sky_cube_at(d: vec3<f32>, lod: f32) -> vec3<f32> {
    return textureSampleLevel(sky_cube, ltc_sampler, d, lod).rgb;
}

fn capture_at(d: vec3<f32>, slot: u32, lod: f32) -> vec3<f32> {
    return textureSampleLevel(capture_cubes, ltc_sampler, d, i32(slot), lod).rgb;
}


// Contact rays start off their surface: a floor, plus a share of view depth as precision falls.
const CONTACT_NORMAL_OFFSET_M: f32 = 0.005;
const CONTACT_NORMAL_OFFSET_SCALE: f32 = 0.001;
// How deep a depth-buffer surface is assumed to be, so a ray passing behind it stays lit: this
// many steps, within these bounds, or a share of view depth. A deeper guess darkens ground that
// light reaches behind a raised shoe, and does it by chance where the ray runs about that deep
// (LGT-63). A ray straight away from the camera has to run a step and a quarter behind a surface
// to darken fully, so a shallower guess loses its shadow; the upper bound does that once a step
// passes 8 cm (a long ray in few steps), and is kept because a deeper guess darkens lit ground.
const CONTACT_THICKNESS_STEPS: f32 = 1.5;
const CONTACT_THICKNESS_MIN_M: f32 = 0.03;
const CONTACT_THICKNESS_MAX_M: f32 = 0.1;
const CONTACT_THICKNESS_SCALE: f32 = 0.01;
// A sample at or behind the receiver's own plane, less this tolerance, is the receiver itself:
// depth is one value per pixel, so a low ray over a plane would otherwise find the plane in
// front of it by up to half a pixel's depth step. A floor above the error of reverse-Z depth
// and below any relief worth a contact shadow, and one pixel's depth step of the plane, which
// covers the half-pixel offset twice over plus gentle curvature.
const CONTACT_SAME_SURFACE_M: f32 = 0.002;
const CONTACT_SAME_SURFACE_PX: f32 = 1.0;
// A ray that ends behind the camera has no length on screen: longer than any step count.
const CONTACT_MAX_SPAN: f32 = 1024.0;
// How far past one step a stretch behind a surface runs, in steps, before it darkens fully.
const CONTACT_RAMP: f32 = 0.25;
// Halvings of the step in which a stretch starts or ends: to a 32nd of a step.
const CONTACT_HALVINGS: i32 = 5;

// Whether the ray at `q` is just behind a drawn surface that is not the receiver's own `plane`:
// 1 or 0, or -1 where the ray has left the screen or passed the near plane.
fn contact_hit(q: vec3<f32>, near: f32, start: vec2<i32>, plane: ScreenPlane, thickness: f32) -> f32 {
    if (-q.z <= near) {
        return -1.0;
    }
    let at = project_view(q);
    if (at.z < 0.5) {
        return -1.0;
    }
    let sp = render_texel(at.xy);
    // The pixels round the receiver's: half a pixel either way decides whether the ray is behind
    // what they show, so where two surfaces meet they would answer by chance.
    if (all(abs(sp - start) <= vec2<i32>(1))) {
        return 0.0;
    }
    let sd = textureLoad(depth_tex, sp, 0).x;
    if (sd <= 0.0) {
        return 0.0;
    }
    let own = plane_depth(plane, vec2<f32>(sp) + vec2<f32>(0.5));
    let tol = max(CONTACT_SAME_SURFACE_M, CONTACT_SAME_SURFACE_PX * own.y);
    if (own.x > 0.0 && sd >= own.x - tol) {
        return 0.0;
    }
    let gap = -q.z - sd;
    return select(0.0, 1.0, gap > 0.0 && gap < max(thickness, CONTACT_THICKNESS_SCALE * sd));
}

// Where, in steps along the ray, a stretch behind a surface starts or ends: between `off`, which
// is not behind one, and `on`, which is.
fn contact_edge(origin: vec3<f32>, stride: vec3<f32>, off: f32, on: f32, near: f32, start: vec2<i32>, plane: ScreenPlane, thickness: f32) -> f32 {
    var a = off;
    var b = on;
    for (var i = 0; i < CONTACT_HALVINGS; i = i + 1) {
        let m = 0.5 * (a + b);
        if (contact_hit(origin + stride * m, near, start, plane, thickness) > 0.0) {
            b = m;
        } else {
            a = m;
        }
    }
    return 0.5 * (a + b);
}

// Visibility along a short screen-space ray from view-space point `pv` (shading normal `nv`)
// toward the light (`lv`), up to `max_len` metres: 0 where it runs behind the depth buffer, past
// the receiver's own `plane`, for a step and a quarter or more.
// Steps that catch a stretch behind a surface in one pixel and miss it in the next draw dots: the
// edge of any shadow, a thin hem, the ground a ray leaves to pass behind a raised shoe. So every
// pixel steps at the same places (no jitter), and only a stretch of a step or more, which no
// ray can step over, darkens: by its length, measured to its ends so the steps draw no bands
// (LGT-62).
// A stretch counts in full if it starts within `reach` metres along the ray, less past that, and
// not at all from twice that: beyond what the shadow map misses the map knows better, as what lies
// behind a surface on the screen is a guess (LGT-64).
fn contact_shadow(pv: vec3<f32>, nv: vec3<f32>, plane: ScreenPlane, lv: vec3<f32>, max_len: f32, reach: f32, pixel: vec2<f32>) -> f32 {
    let d = -pv.z;
    let near = max(u_view.params.x, 1e-3);
    let origin = pv + nv * max(CONTACT_NORMAL_OFFSET_M, CONTACT_NORMAL_OFFSET_SCALE * d);
    let end = origin + lv * max_len;
    var span = f32(CONTACT_MAX_SPAN);
    if (-end.z > near) {
        span = length(project_view(end).xy - project_view(origin).xy);
        if (span < 1.0) {
            return 1.0;
        }
    }
    // No more steps than the pixels the ray crosses.
    let steps = clamp(u32(ceil(min(span, CONTACT_MAX_SPAN))), 1u, max(u32(lighting.sun_bias.w), 1u));
    let start = vec2<i32>(pixel);
    let stride = lv * (max_len / f32(steps));
    let thickness = clamp(CONTACT_THICKNESS_STEPS * max_len / f32(steps), CONTACT_THICKNESS_MIN_M, CONTACT_THICKNESS_MAX_M);
    // The reach, in steps.
    let reach_t = reach * f32(steps) / max_len;
    var dark = 0.0;
    // The stretch the march is in: its first and last samples behind a surface, and the clear
    // sample before it.
    var inside = false;
    var first = 0.0;
    var last = 0.0;
    var before = 0.0;
    var clear = 0.0;
    // One step past the end closes a stretch the ray ends in.
    for (var k = 0u; k <= steps; k = k + 1u) {
        let t = min(f32(k) + 0.5, f32(steps));
        var hit = -1.0;
        if (k < steps) {
            hit = contact_hit(origin + stride * t, near, start, plane, thickness);
        }
        if (hit > 0.0) {
            if (!inside) {
                inside = true;
                first = t;
                before = clear;
            }
            last = t;
            // Long enough already, wherever its ends are.
            if (last - first >= 1.0 + CONTACT_RAMP && first <= reach_t) {
                return 0.0;
            }
            continue;
        }
        if (inside) {
            inside = false;
            let from_t = contact_edge(origin, stride, before, first, near, start, plane, thickness);
            var to_t = t;
            if (k < steps || contact_hit(origin + stride * t, near, start, plane, thickness) <= 0.0) {
                to_t = contact_edge(origin, stride, t, last, near, start, plane, thickness);
            }
            let near_enough = clamp(2.0 - from_t / reach_t, 0.0, 1.0);
            dark = max(dark, near_enough * clamp((to_t - from_t - 1.0) / CONTACT_RAMP, 0.0, 1.0));
        }
        // Nor can a stretch that starts past here count.
        if (hit < 0.0 || dark >= 1.0 || t >= 2.0 * reach_t) {
            break;
        }
        clear = t;
    }
    return 1.0 - dark;
}

fn froxel_of(px: vec2<f32>, view_depth: f32) -> u32 {
    let g = lighting.grid;
    let tile = vec2<u32>(px / lighting.cluster.w);
    let near = lighting.cluster.x;
    var k = 0.0;
    if (is_perspective()) {
        k = log(max(view_depth, 1e-6) / near) * lighting.cluster.z;
    } else {
        k = (view_depth - near) * lighting.cluster.z;
    }
    let slice = min(u32(max(floor(k), 0.0)), g.z - 1u);
    return (slice * g.y + min(tile.y, g.y - 1u)) * g.x + min(tile.x, g.x - 1u);
}

fn env_brdf(f0: vec3<f32>, roughness: f32, nv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

fn heat(t: f32) -> vec3<f32> {
    let x = clamp(t, 0.0, 1.0);
    return clamp(vec3<f32>(x * 3.0, x * 3.0 - 1.0, x * 3.0 - 2.0), vec3<f32>(0.0), vec3<f32>(1.0));
}

// SDF GI (LGT-41): `gi_tex` is the screen probes' gather (irradiance, validity), blended to the
// baked fallback by validity where there is baked light (LGT-42: with only the sky behind them
// the probes are taken wherever any serves the pixel, as `sdf_gi_weight` has it) and by distance
// over the last SDF_GI_FADE of `lighting.frame.w`. Kept here, not in `COMMON_WGSL`, which forward
// materials include.
const FLAG_SDF_GI: u32 = 262144u;
// GTAO also darkens the screen probes' light (`r.gi.screen_probe_gtao`).
const FLAG_SDF_GI_GTAO: u32 = 524288u;
const SDF_GI_FADE: f32 = 0.2;
// A drawn emitter part's own pixels: within this of its plane, or this share of view depth.
const EMITTER_TOLERANCE_M: f32 = 0.01;
const EMITTER_TOLERANCE_SCALE: f32 = 0.005;


struct ResolveOut {
    // `scene.hdr`.
    @location(0) hdr: vec4<f32>,
    // `lighting.gi_source`: the same without the emission of drawn emitters.
    @location(1) gi: vec4<f32>,
};

@fragment
fn fs_resolve(@builtin(position) pos: vec4<f32>) -> ResolveOut {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth_tex, pixel, 0).x;
    let debug = lighting.misc.w;
    if (d <= 0.0) {
        var ray = vec3<f32>(0.0, 0.0, -1.0);
        if (is_perspective()) {
            ray = normalize(view_pos(pos.xy, 1.0));
        }
        let sky = vec4<f32>(select(sky_radiance(transpose(view_rot()) * ray), vec3<f32>(0.0), debug != 0u), 1.0);
        return ResolveOut(lit_store(sky), lit_store(sky));
    }
    let albedo = textureLoad(albedo_tex, pixel, 0);
    let base = albedo.rgb;
    let nm = textureLoad(normal_tex, pixel, 0);
    let n = oct_decode(nm.xy);
    probe_normal = n;
    let roughness = clamp(nm.z, 0.045, 1.0);
    let e = textureLoad(emissive_tex, pixel, 0);
    let model = gb_model_id(e);
    let model_param = gb_model_param(e);
    let metallic = clamp(gb_metallic(nm, e), 0.0, 1.0);
    let pv = view_pos(pos.xy, d);
    let p = view_to_world(pv);
    var v = normalize(u_view.camera_pos.xyz - p);
    if (!is_perspective()) {
        v = transpose(view_rot()) * vec3<f32>(0.0, 0.0, 1.0);
    }
    let phi = ign(pos.xy, 3.0) * 2.0 * PI;
    let flags = lighting.counts.w;
    // The pixel's lightmap (LGT-21): its irradiance, mask and the lights the mask holds.
    var lm_index = 0u;
    var lm_irradiance = vec3<f32>(0.0);
    var lm_mask = vec4<f32>(1.0);
    var lm_lights = vec4<u32>(0u);
    if ((flags & (FLAG_LIGHTMAP_GI | FLAG_LIGHTMAP_SHADOW)) != 0u) {
        let w = textureLoad(lightmap_tex, pixel, 0);
        lm_index = w.y >> 16u;
        if (lm_index > 0u) {
            lm_irradiance = vec3<f32>(unpack2x16float(w.x), unpack2x16float(w.y & 0xffffu).x);
            lm_mask = unpack4x8unorm(w.z);
            if ((flags & FLAG_LIGHTMAP_SHADOW) != 0u) {
                lm_lights = lightmap_lights[min(lm_index - 1u, arrayLength(&lightmap_lights) - 1u)];
            }
        }
    }
    // Without a lightmap, static lights' shadows come from the probes (LGT-23).
    if ((lm_index == 0u || (flags & FLAG_LIGHTMAP_SHADOW) == 0u) && (flags & FLAG_PROBE_SHADOW) != 0u) {
        lm_lights = static_lights_at(p);
        lm_mask = probe_shadow(p, lm_lights);
    }
    let places = places_at(p);
    let n_view = dir_to_view(n);
    var direct = vec3<f32>(0.0);
    var sun_visibility = 1.0;
    var sun_contact = 1.0;
    // The receiver's facet plane, built once by the first contact ray and shared by the rest.
    var plane = ScreenPlane(vec3<f32>(0.0), vec3<f32>(0.0));
    var plane_ready = false;
    for (var i = 0u; i < lighting.counts.x; i = i + 1u) {
        let light = lighting.dirs[i];
        let l = -light.dir.xyz;
        var shadow = 1.0;
        if (light.color.w > 0.5) {
            shadow = sun_shadow(p, shadow_side(model, n, l), l, d, phi);
        }
        if (i == 0u && (flags & FLAG_SUN_CONTACT) != 0u && shadow > 0.0 && dot(n, l) > 0.0) {
            if (!plane_ready) {
                plane = screen_plane(pv, geometric_normal(depth_tex, pos.xy, pv, n_view));
                plane_ready = true;
            }
            // The mask holds the baked casters' shadows, which no cascade does, at a coarse size.
            let reach = select(sun_reach(n, l, d), REACH_UNLIMITED, any(lm_lights == vec4<u32>(LIGHTMAP_SUN)));
            sun_contact = contact_shadow(pv, n_view, plane, dir_to_view(l), lighting.sun_bias.z, reach, pos.xy);
            shadow = min(shadow, sun_contact);
        }
        if (i == 0u) {
            shadow = shadow * sun_occlusion(p) * lightmap_mask(lm_lights, lm_mask, LIGHTMAP_SUN);
        }
        if (light.color.w > 0.5) {
            sun_visibility = shadow;
        }
        direct = direct + model_cos(model, model_param, nm.w, n, v, l, base, roughness, metallic) * light.color.rgb * shadow;
    }
    let froxel = froxels[froxel_of(pos.xy, d)];
    let count = min(froxel.y, lighting.grid.w);
    // Area lights: the table's lobe and its frame, looked up by the first one.
    var lobe = Ltc(mat3x3<f32>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0)), vec2<f32>(0.0));
    var frame = mat3x3<f32>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    var lobe_ready = false;
    var on_drawn = false;
    let emitter_tol = max(EMITTER_TOLERANCE_M, EMITTER_TOLERANCE_SCALE * d);
    for (var i = 0u; i < count; i = i + 1u) {
        let slot = froxel_lights[froxel.x + i];
        let light = lights[slot];
        let kind = light_kind(light);
        if (kind >= KIND_QUAD) {
            let area = area_flags(light);
            if ((area & AREA_DRAWN) != 0u && on_emitter(light, p, emitter_tol)) {
                on_drawn = true;
                continue;
            }
            if ((area & AREA_TWO_SIDED) == 0u && dot(area_normal(light), p - light.pos_range.xyz) <= 0.0) {
                continue;
            }
            let ce = area_center_extent(light);
            let window = area_window(ce, light.pos_range.w, p);
            if (window <= 0.0) {
                continue;
            }
            let to_c = ce.xyz - p;
            let dist_c = max(length(to_c), 1e-5);
            let l_c = to_c / dist_c;
            var shadow = local_shadow(slot, p, n, l_c, dist_c, phi);
            let mapped = slot < arrayLength(&shadow_slots) && shadow_slots[min(slot, arrayLength(&shadow_slots) - 1u)] != 0u;
            if ((flags & FLAG_LOCAL_CONTACT) != 0u && light.cone.w > 0.5 && mapped && shadow > 0.0 && dot(n, l_c) > 0.0) {
                let len = min(lighting.sun_bias.z, 0.95 * dist_c);
                if (!plane_ready) {
                    plane = screen_plane(pv, geometric_normal(depth_tex, pos.xy, pv, n_view));
                    plane_ready = true;
                }
                shadow = min(shadow, contact_shadow(pv, n_view, plane, dir_to_view(l_c), len, local_reach(slot, dist_c, n, l_c), pos.xy));
            }
            if (shadow <= 0.0) {
                continue;
            }
            var radiance = vec3<f32>(0.0);
            if ((flags & FLAG_AREA_POINT) != 0u) {
                radiance = area_point(light, p, ce.xyz, n, v, base, roughness, metallic);
            } else {
                if (!lobe_ready) {
                    lobe = ltc_lookup(roughness, max(dot(n, v), 1e-4));
                    frame = view_frame(n, v);
                    lobe_ready = true;
                }
                radiance = area_ltc(light, p, frame, lobe, base, metallic);
            }
            direct = direct + radiance * (window * shadow);
            continue;
        }
        let to_light = light.pos_range.xyz - p;
        let dist2 = dot(to_light, to_light);
        let range = light.pos_range.w;
        if (dist2 >= range * range) {
            continue;
        }
        let dist = sqrt(dist2);
        let l = to_light / max(dist, 1e-5);
        let ratio = dist2 / (range * range);
        let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        var attenuation = window * window / max(dist2, 1e-4);
        if (kind == KIND_SPOT) {
            let a = clamp(dot(-l, light.dir_kind.xyz) * light.cone.y + light.cone.z, 0.0, 1.0);
            attenuation = attenuation * a * a;
        }
        if (attenuation <= 0.0) {
            continue;
        }
        var shadow = static_visibility(slot, light, places, lm_lights, lm_mask);
        shadow = shadow * local_shadow(slot, p, shadow_side(model, n, l), l, dist, phi);
        let mapped = slot < arrayLength(&shadow_slots) && shadow_slots[min(slot, arrayLength(&shadow_slots) - 1u)] != 0u;
        if ((flags & FLAG_LOCAL_CONTACT) != 0u && light.cone.w > 0.5 && mapped && shadow > 0.0 && dot(n, l) > 0.0) {
            let len = min(lighting.sun_bias.z, 0.95 * dist);
            if (!plane_ready) {
                plane = screen_plane(pv, geometric_normal(depth_tex, pos.xy, pv, n_view));
                plane_ready = true;
            }
            let reach = select(local_reach(slot, dist, n, l), REACH_UNLIMITED, any(lm_lights == vec4<u32>(slot + 1u)));
            shadow = min(shadow, contact_shadow(pv, n_view, plane, dir_to_view(l), len, reach, pos.xy));
        }
        direct = direct + model_cos(model, model_param, nm.w, n, v, l, base, roughness, metallic) * light.color.rgb * (attenuation * shadow);
    }
    // The material's baked occlusion (the albedo target's alpha) times screen-space AO.
    var ao = albedo.a;
    if ((lighting.counts.w & FLAG_AO) != 0u) {
        ao = ao * textureLoad(ao_tex, pixel, 0).r;
    }
    var irradiance = vec3<f32>(0.0);
    if ((lighting.counts.w & FLAG_GI) != 0u) {
        irradiance = textureLoad(gi_tex, pixel, 0).rgb;
    } else {
        irradiance = ambient_irradiance(p, n);
    }
    // `r.gi.method = baked`, and SDF GI's fallback: a lightmapped pixel's indirect light is its
    // lightmap's.
    if ((flags & FLAG_LIGHTMAP_GI) != 0u && lm_index > 0u) {
        irradiance = lm_irradiance;
    }
    var diffuse_indirect = irradiance * base * (1.0 - metallic) / PI * ao;
    var gi_debug = vec3<f32>(1.0, 0.0, 1.0);
    var gi_spec = vec3<f32>(1.0);
    var gi_spec_add = vec3<f32>(0.0);
    if ((flags & FLAG_SDF_GI) != 0u) {
        let sp = textureLoad(gi_tex, pixel, 0);
        gi_debug = sp.rgb;
        var w = clamp(sp.a, 0.0, 1.0);
        var baked = (flags & FLAG_LIGHTMAP_GI) != 0u && lm_index > 0u;
        if (!baked && (lighting.counts.w & FLAG_PROBES) != 0u) {
            baked = probe_sh(p)[0].w > 0.0;
        }
        if (!baked) {
            w = select(0.0, 1.0, w > 0.0);
        }
        let reach = lighting.frame.w;
        if (reach > 0.0) {
            w = w * clamp((reach - length(pv)) / (SDF_GI_FADE * reach), 0.0, 1.0);
        }
        var ao_p = albedo.a;
        if ((flags & FLAG_SDF_GI_GTAO) != 0u) {
            ao_p = ao;
        }
        // Occluded irradiance as `sdf_gi_diffuse` in euc_lighting::sdf_gi has it.
        let occluded = irradiance * (1.0 - w) * ao + sp.rgb * w * ao_p;
        diffuse_indirect = occluded * base * (1.0 - metallic) / PI;
        irradiance = irradiance * (1.0 - w) + sp.rgb * w;
        // Without captures the specular's environment is the probe volume or the sky, which a
        // closed room does not see (LGT-42): scaled by the screen probes' irradiance over that
        // source's own, never brightened, and the probes' irradiance beyond it added as even
        // radiance (LGT-44), as `sdf_gi_specular` has it.
        if ((lighting.counts.w & FLAG_CAPTURES) == 0u) {
            let amb = ambient_irradiance(p, n);
            let ratio = clamp(sp.rgb / max(amb, vec3<f32>(1e-4)), vec3<f32>(0.0), vec3<f32>(1.0));
            gi_spec = mix(vec3<f32>(1.0), ratio, w);
            gi_spec_add = max(sp.rgb - amb, vec3<f32>(0.0)) * (w / PI);
        }
    }
    let nv = max(dot(n, v), 1e-4);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let r = reflect(-v, n);
    let spec_occlusion = clamp(pow(nv + ao, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao, 0.0, 1.0);
    var spec_radiance = ambient_specular(p, r, roughness) * gi_spec + gi_spec_add;
    if ((flags & FLAG_SSR) != 0u && roughness < lighting.frame.z) {
        spec_radiance = textureLoad(reflections_tex, pixel, 0).rgb;
    }
    let specular_indirect = spec_radiance * env_brdf(f0, roughness, nv) * spec_occlusion;
    let emissive = e.rgb;
    var color = emissive + direct + diffuse_indirect + specular_indirect;
    switch debug {
        case 1u: { color = heat(f32(count) / 16.0); }
        case 2u: {
            let colors = array<vec3<f32>, 5>(
                vec3<f32>(1.0, 0.2, 0.2), vec3<f32>(0.2, 1.0, 0.2), vec3<f32>(0.2, 0.4, 1.0),
                vec3<f32>(1.0, 1.0, 0.2), vec3<f32>(0.3, 0.3, 0.3));
            color = colors[min(cascade_index(d), 4u)] * (0.25 + 0.75 * sun_visibility);
        }
        case 3u: { color = vec3<f32>(ao); }
        case 4u: { color = irradiance / PI; }
        case 5u: { color = vec3<f32>(sun_visibility); }
        case 6u: { color = spec_radiance; }
        case 7u: { color = vec3<f32>(sun_contact); }
        case 8u, 9u: { color = gi_debug; }
        default: {}
    }
    // GI and reflections see a drawn emitter's light through its parts, so they read its
    // pixels without their emission; so does a probe bake's `scene.hdr`.
    var gi = color;
    if (debug == 0u && on_drawn) {
        gi = max(color - emissive, vec3<f32>(0.0));
    }
    var hdr = color;
    if ((flags & FLAG_NO_DRAWN_EMISSION) != 0u) {
        hdr = gi;
    }
    return ResolveOut(lit_store(vec4<f32>(hdr, 1.0)), lit_store(vec4<f32>(gi, 1.0)));
}
"#;

/// Run-time reflection captures (LGT-24): what the three compute modules below share, the
/// cube convention (`cube_face_dir` in `euc_lighting::captures`) and the store into halves.
pub const CAPTURE_COMMON_WGSL: &str = r#"
const CAPTURE_PI: f32 = 3.14159265358979;
const CAPTURE_HALF_MAX: f32 = 65504.0;

// The direction through face coordinates (u, v), -1 to 1 with v down, in the GPU's cube
// convention; `cube_face_dir` in euc_lighting::captures.
fn cap_face_dir(face: u32, u: f32, v: f32) -> vec3<f32> {
    switch face {
        case 0u: { return vec3<f32>(1.0, -v, -u); }
        case 1u: { return vec3<f32>(-1.0, -v, u); }
        case 2u: { return vec3<f32>(u, 1.0, v); }
        case 3u: { return vec3<f32>(u, -1.0, -v); }
        case 4u: { return vec3<f32>(u, -v, 1.0); }
        default: { return vec3<f32>(-u, -v, -1.0); }
    }
}

fn cap_texel_dir(face: u32, x: u32, y: u32, size: u32) -> vec3<f32> {
    let s = f32(size);
    let u = (f32(x) + 0.5) / s * 2.0 - 1.0;
    let v = (f32(y) + 0.5) / s * 2.0 - 1.0;
    return cap_face_dir(face, u, v);
}

fn cap_store_value(c: vec3<f32>) -> vec4<f32> {
    // Negative, NaN and over-range values would not survive halves.
    let finite = select(vec3<f32>(0.0), c, c == c);
    return vec4<f32>(clamp(finite, vec3<f32>(0.0), vec3<f32>(CAPTURE_HALF_MAX)), 1.0);
}
"#;

/// After [`CAPTURE_COMMON_WGSL`]: `capture_face` writes a capture view's lit HDR into one face of
/// the staging cube, in the GPU's cube convention (the face camera's image is mirrored against
/// it).
pub const CAPTURE_FACE_WGSL: &str = r#"
struct CaptureFaceParams {
    // Rows of the world-to-camera rotation of the face's capture view.
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
    // x: face, y: face size.
    info: vec4<u32>,
};

@group(0) @binding(0) var<uniform> face_params: CaptureFaceParams;
@group(0) @binding(1) var face_src: texture_2d<f32>;
@group(0) @binding(2) var face_dst: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn capture_face(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = face_params.info.y;
    if (gid.x >= size || gid.y >= size) {
        return;
    }
    let face = face_params.info.x;
    let d = cap_texel_dir(face, gid.x, gid.y, size);
    // Where the face camera saw d: its view-space direction, then its pixel (rows from the top).
    let c = vec3<f32>(dot(face_params.r0.xyz, d), dot(face_params.r1.xyz, d), dot(face_params.r2.xyz, d));
    let s = f32(size);
    let x = c.x / -c.z;
    let y = c.y / -c.z;
    let px = clamp(i32(floor((x + 1.0) * 0.5 * s)), 0, i32(size) - 1);
    let py = clamp(i32(floor((1.0 - y) * 0.5 * s)), 0, i32(size) - 1);
    let radiance = textureLoad(face_src, vec2<i32>(px, py), 0).rgb;
    textureStore(face_dst, vec2<i32>(gid.xy), i32(face), cap_store_value(radiance));
}
"#;

/// After [`CAPTURE_COMMON_WGSL`]: `capture_downsample` box-filters one staging mip into the next,
/// as `Prefilter`'s pyramid.
pub const CAPTURE_DOWNSAMPLE_WGSL: &str = r#"
@group(0) @binding(0) var down_src: texture_2d_array<f32>;
@group(0) @binding(1) var down_dst: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn capture_downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(down_dst);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let face = i32(gid.z);
    let p = vec2<i32>(gid.xy) * 2;
    let sum = textureLoad(down_src, p, face, 0).rgb
        + textureLoad(down_src, p + vec2<i32>(1, 0), face, 0).rgb
        + textureLoad(down_src, p + vec2<i32>(0, 1), face, 0).rgb
        + textureLoad(down_src, p + vec2<i32>(1, 1), face, 0).rgb;
    textureStore(down_dst, vec2<i32>(gid.xy), face, cap_store_value(sum * 0.25));
}
"#;

/// LGT-31: a relightable capture's slot rebuilt from its light terms. One thread a texel of one
/// face of one mip: the terms' texels (layer `6 k + face` of the terms texture) times their
/// weights, summed in term order (`euc_lighting::captures::relight_texel`), stored as halves
/// into the slot (layer `first + face`) or into the encode source.
pub const CAPTURE_RELIGHT_WGSL: &str = r#"
struct CaptureRelightWeights {
    // The colour each term is scaled by: the static term, the upper sky, the lower sky, then
    // one a sun key; `count` of them.
    w: array<vec4<f32>, 16>,
};

struct CaptureRelightMip {
    // x: texels across a face at this mip, y: terms, z: first layer written, w: the mip.
    info: vec4<u32>,
};

@group(0) @binding(0) var<uniform> rel_w: CaptureRelightWeights;
@group(0) @binding(1) var<uniform> rel: CaptureRelightMip;
@group(0) @binding(2) var rel_terms: texture_2d_array<f32>;
@group(0) @binding(3) var rel_dst: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn capture_relight(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = rel.info.x;
    if (gid.x >= size || gid.y >= size) {
        return;
    }
    let face = gid.z;
    let at = vec2<i32>(i32(gid.x), i32(gid.y));
    var sum = vec3<f32>(0.0);
    for (var k = 0u; k < rel.info.y; k = k + 1u) {
        let t = textureLoad(rel_terms, at, i32(6u * k + face), i32(rel.info.w)).rgb;
        sum = sum + rel_w.w[k].rgb * t;
    }
    textureStore(rel_dst, at, i32(rel.info.z + face), cap_store_value(sum));
}
"#;

/// After [`CAPTURE_COMMON_WGSL`]: `capture_prefilter` writes one GGX mip of a slot of the capture
/// array by filtered importance sampling of the staging cube's pyramid: mip `m` is roughness
/// `m / (mips − 1)` with n = v = r, as `Prefilter`; each sample is read at the mip whose texels
/// match its solid angle. Mip 0 is copied, not prefiltered.
pub const CAPTURE_PREFILTER_WGSL: &str = r#"
struct CapturePrefilterParams {
    // x: mip, y: mips, z: first layer (6 × slot), w: texels across a face at this mip.
    info: vec4<u32>,
    // x: texels across a face at mip 0, y: samples.
    base: vec4<f32>,
};

@group(0) @binding(0) var<uniform> pre: CapturePrefilterParams;
@group(0) @binding(1) var pre_src: texture_cube<f32>;
@group(0) @binding(2) var pre_sampler: sampler;
@group(0) @binding(3) var pre_dst: texture_storage_2d_array<rgba16float, write>;

fn cap_hammersley(i: u32, n: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(n), f32(reverseBits(i)) * 2.3283064365386963e-10);
}

@compute @workgroup_size(8, 8, 1)
fn capture_prefilter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = pre.info.w;
    if (gid.x >= size || gid.y >= size) {
        return;
    }
    let face = gid.z;
    let n = normalize(cap_texel_dir(face, gid.x, gid.y, size));
    let roughness = f32(pre.info.x) / f32(max(pre.info.y - 1u, 1u));
    let a = roughness * roughness;
    let a2 = a * a;
    let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.999);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    let base = pre.base.x;
    // The solid angle of a texel of mip 0, and of each sample.
    let texel = 4.0 * CAPTURE_PI / (6.0 * base * base);
    let count = u32(pre.base.y);
    let top = f32(pre.info.y - 1u);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0u; i < count; i = i + 1u) {
        let xi = cap_hammersley(i, count);
        let cos_h = sqrt((1.0 - xi.y) / (1.0 + (a2 - 1.0) * xi.y));
        let sin_h = sqrt(max(1.0 - cos_h * cos_h, 0.0));
        let phi = 2.0 * CAPTURE_PI * xi.x;
        let h = t * (cos(phi) * sin_h) + b * (sin(phi) * sin_h) + n * cos_h;
        let l = 2.0 * dot(n, h) * h - n;
        let nl = dot(n, l);
        if (nl <= 0.0) {
            continue;
        }
        // With n = v the pdf of l is D / 4.
        let k = cos_h * cos_h * (a2 - 1.0) + 1.0;
        let pdf = a2 / (CAPTURE_PI * k * k) * 0.25;
        let sample_angle = 1.0 / (f32(count) * pdf + 1e-6);
        let lod = clamp(0.5 * log2(sample_angle / texel), 0.0, top);
        sum = sum + textureSampleLevel(pre_src, pre_sampler, l, lod).rgb * nl;
        weight = weight + nl;
    }
    let layer = i32(pre.info.z + face);
    textureStore(pre_dst, vec2<i32>(gid.xy), layer, cap_store_value(sum / max(weight, 1e-6)));
}
"#;

/// `capture_encode` (LGT-32, LGT-34): BC6H unsigned, one thread a 4×4 block of one face of a
/// half texture, written to a buffer of blocks laid out for a buffer-to-texture copy. The
/// steps are the texture cook's in its order: `bc6h_encode_block_mode11` (the half patterns,
/// the principal axis and bounding-box candidates, two least-squares refits, endpoint nudges,
/// the first-index swap), then, where the source sets `ENC_TWO_REGION` (see
/// [`capture_encode_wgsl`]), `bc6h_encode_block`'s two-region search and choice. The steps WGSL
/// does not pin down are done in integers so they match the CPU on every GPU: the half
/// patterns, the 64/31 scale (a correctly rounded division), Rust's round-half-away, every
/// palette and the 64-bit error sums and their conversion to f32. The power iteration, the
/// partition score and the least squares keep the CPU's float steps (WGSL's division and
/// `sqrt` are not correctly rounded everywhere).
/// `capture_encode`'s source: [`CAPTURE_ENCODE_WGSL`] with `ENC_TWO_REGION` set (LGT-34) and the
/// two-region search's nudge ratio `ENC_NUDGE_WITHIN` (APIPE-40 review C6): at 5/4 every mode
/// within 5/4 of the best mode's error is nudged, at 1/1 the best block alone. Off, the
/// two-region search is dead code and the encoder is LGT-32's mode 11 encoder. Run-time captures
/// use [`CAPTURE_NUDGE_WITHIN`] (1/1, `bc6h_encode_block_runtime`); 5/4 is the cook's
/// (`bc6h_encode_block`), built only by the parity tests until a setting asks for it.
///
/// # Panics
///
/// If `nudge_within` is neither 1/1 nor 5/4, the two ratios the WGSL computes.
pub fn capture_encode_wgsl(two_region: bool, nudge_within: (u32, u32)) -> String {
    assert!(
        matches!(nudge_within, (1, 1) | (5, 4)),
        "the capture encoder nudges within 1/1 or 5/4, not {nudge_within:?}"
    );
    let (n, d) = nudge_within;
    format!(
        "const ENC_TWO_REGION: bool = {two_region};\n\
         const ENC_NUDGE_WITHIN: vec2<u32> = vec2<u32>({n}u, {d}u);\n{CAPTURE_ENCODE_WGSL}"
    )
}

/// The nudge ratio of the shipping two-region capture encoder (`lighting.capture_encode_two_region`):
/// the best block alone, the first of equal errors in partition-then-mode order, LGT-34's choice
/// and cost (APIPE-40 review C6). The cook nudges within
/// 5/4; a wider run-time nudge is a later setting.
pub const CAPTURE_NUDGE_WITHIN: (u32, u32) = (1, 1);

pub const CAPTURE_ENCODE_WGSL: &str = r#"
struct CaptureEncodeParams {
    // x: blocks across a face, y: buffer row stride in blocks, z: the mip's first block in the
    // buffer, w: rows a face (blocks down).
    info: vec4<u32>,
};

@group(0) @binding(0) var<uniform> enc: CaptureEncodeParams;
@group(0) @binding(1) var enc_src: texture_2d_array<f32>;
@group(0) @binding(2) var<storage, read_write> enc_out: array<vec4<u32>>;

// The block's texels as half bit patterns, and scaled to the interpolation range.
var<private> enc_h: array<vec3<u32>, 16>;
var<private> enc_p: array<vec3<f32>, 16>;
// The indices of the last fit.
var<private> enc_fit: array<u32, 16>;

fn enc_w4(k: u32) -> u32 {
    var w = array<u32, 16>(0u, 4u, 9u, 13u, 17u, 21u, 26u, 30u, 34u, 38u, 43u, 47u, 51u, 55u, 60u, 64u);
    return w[k];
}

// `bc6h_half` of euc_asset_pipeline: f32_to_f16, negative and NaN to 0, capped at 0x7bff.
fn enc_half(v: f32) -> u32 {
    let bits = bitcast<u32>(v);
    if ((bits & 0x7fffffffu) > 0x7f800000u || (bits >> 31u) == 1u || bits == 0u) {
        return 0u;
    }
    let exp = i32((bits >> 23u) & 0xffu);
    let mant = bits & 0x007fffffu;
    let unbiased = exp - 127;
    if (unbiased > 15) {
        return 0x7bffu;
    }
    if (unbiased >= -14) {
        let half_mant = mant >> 13u;
        let rest = mant & 0x1fffu;
        var out = (u32(unbiased + 15) << 10u) | half_mant;
        if (rest > 0x1000u || (rest == 0x1000u && (half_mant & 1u) == 1u)) {
            out = out + 1u;
        }
        return min(out, 0x7bffu);
    }
    if (unbiased < -25) {
        return 0u;
    }
    let m = mant | 0x00800000u;
    let shift = u32(-14 - unbiased + 13);
    let half_mant = m >> shift;
    let rest = m & ((1u << shift) - 1u);
    let halfway = 1u << (shift - 1u);
    var out = half_mant;
    if (rest > halfway || (rest == halfway && (half_mant & 1u) == 1u)) {
        out = out + 1u;
    }
    return out;
}

// f32(h) * 64 / 31, correctly rounded as the CPU's f32 division is: a = 64h < 2^21, so the
// quotient's 24-bit mantissa is an integer division of a shifted a.
fn enc_scale(h: u32) -> f32 {
    let a = h << 6u;
    if (a == 0u) {
        return 0.0;
    }
    var k = firstLeadingBit(a / 31u);
    let n = a << (23u - k);
    var m = n / 31u;
    if (2u * (n % 31u) > 31u) {
        m = m + 1u;
    }
    if (m == 0x01000000u) {
        m = 0x00800000u;
        k = k + 1u;
    }
    return bitcast<f32>(((k + 127u) << 23u) | (m & 0x007fffffu));
}

fn enc_unquantize(q: u32) -> u32 {
    if (q == 0u) {
        return 0u;
    }
    if (q == 1023u) {
        return 0xffffu;
    }
    return ((q << 16u) + 0x8000u) >> 10u;
}

// Rust's f32::round (half away from zero) of x >= 0.
fn enc_round(x: f32) -> f32 {
    let f = floor(x);
    return select(f, f + 1.0, x - f >= 0.5);
}

// `bc6h_quantize`: the nearest 10-bit endpoint to t (0 to 65535), the first of equals.
fn enc_quantize1(t: f32) -> u32 {
    let x = (t - 32.0) * 0.015625;
    var guess = 0u;
    if (x > 0.0) {
        guess = u32(min(enc_round(x), 1023.0));
    }
    let lo = select(guess - 1u, 0u, guess == 0u);
    let hi = min(guess + 1u, 1023u);
    var best = lo;
    var best_d = abs(f32(enc_unquantize(lo)) - t);
    for (var q = lo + 1u; q <= hi; q = q + 1u) {
        let d = abs(f32(enc_unquantize(q)) - t);
        if (d < best_d) {
            best = q;
            best_d = d;
        }
    }
    return best;
}

fn enc_quantize(e: vec3<f32>) -> vec3<u32> {
    let c = clamp(e, vec3<f32>(0.0), vec3<f32>(65535.0));
    return vec3<u32>(enc_quantize1(c.x), enc_quantize1(c.y), enc_quantize1(c.z));
}

// A 64-bit error as (high, low).
fn enc_less(a: vec2<u32>, b: vec2<u32>) -> bool {
    return a.x < b.x || (a.x == b.x && a.y < b.y);
}

// `bc6h_indices`: each texel's nearest palette entry (the first of equals) into `enc_fit`, and
// the block's total squared error over the half patterns.
fn enc_indices(a: vec3<u32>, b: vec3<u32>) -> vec2<u32> {
    var palette: array<vec3<u32>, 16>;
    let ua = vec3<u32>(enc_unquantize(a.x), enc_unquantize(a.y), enc_unquantize(a.z));
    let ub = vec3<u32>(enc_unquantize(b.x), enc_unquantize(b.y), enc_unquantize(b.z));
    for (var k = 0u; k < 16u; k = k + 1u) {
        let w = enc_w4(k);
        let v = ((64u - w) * ua + w * ub + vec3<u32>(32u)) >> vec3<u32>(6u);
        palette[k] = (v * 31u) >> vec3<u32>(6u);
    }
    var total = vec2<u32>(0u, 0u);
    for (var i = 0u; i < 16u; i = i + 1u) {
        let t = vec3<i32>(enc_h[i]);
        var best_k = 0u;
        var best_e = 0xffffffffu;
        for (var k = 0u; k < 16u; k = k + 1u) {
            let d = t - vec3<i32>(palette[k]);
            // Each square is below 2^30 and their sum below 2^32.
            let e = u32(d.x * d.x) + u32(d.y * d.y) + u32(d.z * d.z);
            if (e < best_e) {
                best_e = e;
                best_k = k;
            }
        }
        enc_fit[i] = best_k;
        let lo = total.y + best_e;
        total = vec2<u32>(total.x + select(0u, 1u, lo < best_e), lo);
    }
    return total;
}

fn enc_at(mean: vec3<f32>, axis: vec3<f32>, s: f32) -> vec3<f32> {
    return vec3<f32>(mean.x + axis.x * s, mean.y + axis.y * s, mean.z + axis.z * s);
}

fn enc_corner(low: vec3<f32>, high: vec3<f32>, mask: u32, flip: bool) -> vec3<f32> {
    var out: vec3<f32>;
    for (var c = 0u; c < 3u; c = c + 1u) {
        out[c] = select(low[c], high[c], (((mask >> c) & 1u) == 1u) != flip);
    }
    return out;
}

// --- Two-region modes (LGT-34) ---
//
// `bc6h_two_region` of euc_asset_pipeline step for step, after the mode 11 search and only when
// the pipeline's source sets ENC_TWO_REGION: every partition scored by a line through each
// region (from the region's sums, in the CPU's order of additions), the best two (the lower
// partition on equal scores) fitted in the ten modes when the best score is below mode 11's
// error, two least-squares refits, the anchors' swaps, two rounds of nudges for the modes
// ENC_NUDGE_WITHIN allows (APIPE-40 review C6: at 1/1, the shipping pipeline's, the best block
// alone, the first of equal errors in partition-then-mode order, LGT-34's choice and cost; at
// 5/4, the cook's, every mode within 5/4 of the best, in a variant the parity tests build); the
// block with less error than mode 11's is written. Integers where WGSL leaves floats loose: quantisation's
// rounding, palettes, errors (64 bits as two words), the first of equal errors and the 64-bit
// error's conversion to f32. The power iteration, the score and the least squares keep the CPU's
// float steps, as the mode 11 search does.
//
// Modes 1 to 10. ENC_MODES: x code | code bits << 8, y base bits, z delta bits r | g << 8 |
// b << 16, w transformed | first run << 8 | runs << 16. ENC_RUNS: field (endpoint w, x, y, z
// × 3 + channel) | first bit << 8 | count << 16. Written from euc_asset_format's BC6H_MODES,
// BC6H_PARTITIONS and BC6H_ANCHORS (`capture_encode_tables_match_the_format` holds them equal).
const ENC_MODES = array<vec4<u32>, 10>(
    vec4<u32>(0x200u, 10u, 0x50505u, 0x130001u),
    vec4<u32>(0x201u, 7u, 0x60606u, 0x171301u),
    vec4<u32>(0x502u, 11u, 0x40405u, 0x122a01u),
    vec4<u32>(0x506u, 11u, 0x40504u, 0x143c01u),
    vec4<u32>(0x50au, 11u, 0x50404u, 0x145001u),
    vec4<u32>(0x50eu, 9u, 0x50505u, 0x136401u),
    vec4<u32>(0x512u, 8u, 0x50506u, 0x137701u),
    vec4<u32>(0x516u, 8u, 0x50605u, 0x158a01u),
    vec4<u32>(0x51au, 8u, 0x60505u, 0x159f01u),
    vec4<u32>(0x51eu, 6u, 0x60606u, 0x17b400u),
);
const ENC_RUNS = array<u32, 203>(
    0x10407u, 0x10408u, 0x1040bu, 0xa0000u, 0xa0001u, 0xa0002u, 0x50003u, 0x1040au,
    0x40007u, 0x50004u, 0x1000bu, 0x4000au, 0x50005u, 0x1010bu, 0x40008u, 0x50006u,
    0x1020bu, 0x50009u, 0x1030bu, 0x10507u, 0x1040au, 0x1050au, 0x70000u, 0x1000bu,
    0x1010bu, 0x10408u, 0x70001u, 0x10508u, 0x1020bu, 0x10407u, 0x70002u, 0x1030bu,
    0x1050bu, 0x1040bu, 0x60003u, 0x40007u, 0x60004u, 0x4000au, 0x60005u, 0x40008u,
    0x60006u, 0x60009u, 0xa0000u, 0xa0001u, 0xa0002u, 0x50003u, 0x10a00u, 0x40007u,
    0x40004u, 0x10a01u, 0x1000bu, 0x4000au, 0x40005u, 0x10a02u, 0x1010bu, 0x40008u,
    0x50006u, 0x1020bu, 0x50009u, 0x1030bu, 0xa0000u, 0xa0001u, 0xa0002u, 0x40003u,
    0x10a00u, 0x1040au, 0x40007u, 0x50004u, 0x10a01u, 0x4000au, 0x40005u, 0x10a02u,
    0x1010bu, 0x40008u, 0x40006u, 0x1000bu, 0x1020bu, 0x40009u, 0x10407u, 0x1030bu,
    0xa0000u, 0xa0001u, 0xa0002u, 0x40003u, 0x10a00u, 0x10408u, 0x40007u, 0x40004u,
    0x10a01u, 0x1000bu, 0x4000au, 0x50005u, 0x10a02u, 0x40008u, 0x40006u, 0x1010bu,
    0x1020bu, 0x40009u, 0x1040bu, 0x1030bu, 0x90000u, 0x10408u, 0x90001u, 0x10407u,
    0x90002u, 0x1040bu, 0x50003u, 0x1040au, 0x40007u, 0x50004u, 0x1000bu, 0x4000au,
    0x50005u, 0x1010bu, 0x40008u, 0x50006u, 0x1020bu, 0x50009u, 0x1030bu, 0x80000u,
    0x1040au, 0x10408u, 0x80001u, 0x1020bu, 0x10407u, 0x80002u, 0x1030bu, 0x1040bu,
    0x60003u, 0x40007u, 0x50004u, 0x1000bu, 0x4000au, 0x50005u, 0x1010bu, 0x40008u,
    0x60006u, 0x60009u, 0x80000u, 0x1000bu, 0x10408u, 0x80001u, 0x10507u, 0x10407u,
    0x80002u, 0x1050au, 0x1040bu, 0x50003u, 0x1040au, 0x40007u, 0x60004u, 0x4000au,
    0x50005u, 0x1010bu, 0x40008u, 0x50006u, 0x1020bu, 0x50009u, 0x1030bu, 0x80000u,
    0x1010bu, 0x10408u, 0x80001u, 0x10508u, 0x10407u, 0x80002u, 0x1050bu, 0x1040bu,
    0x50003u, 0x1040au, 0x40007u, 0x50004u, 0x1000bu, 0x4000au, 0x60005u, 0x40008u,
    0x50006u, 0x1020bu, 0x50009u, 0x1030bu, 0x60000u, 0x1040au, 0x1000bu, 0x1010bu,
    0x10408u, 0x60001u, 0x10507u, 0x10508u, 0x1020bu, 0x10407u, 0x60002u, 0x1050au,
    0x1030bu, 0x1050bu, 0x1040bu, 0x60003u, 0x40007u, 0x60004u, 0x4000au, 0x60005u,
    0x40008u, 0x60006u, 0x60009u,
);
const ENC_PARTITIONS = array<u32, 32>(
    0xccccu, 0x8888u, 0xeeeeu, 0xecc8u, 0xc880u, 0xfeecu, 0xfec8u, 0xec80u,
    0xc800u, 0xffecu, 0xfe80u, 0xe800u, 0xffe8u, 0xff00u, 0xfff0u, 0xf000u,
    0xf710u, 0x8eu, 0x7100u, 0x8ceu, 0x8cu, 0x7310u, 0x3100u, 0x8cceu,
    0x88cu, 0x3110u, 0x6666u, 0x366cu, 0x17e8u, 0xff0u, 0x718eu, 0x399cu,
);
const ENC_ANCHORS = array<u32, 32>(
    15u, 15u, 15u, 15u, 15u, 15u, 15u, 15u,
    15u, 15u, 15u, 15u, 15u, 15u, 15u, 15u,
    15u, 2u, 8u, 2u, 2u, 8u, 8u, 15u,
    2u, 8u, 2u, 2u, 8u, 8u, 2u, 2u,
);
const ENC_W3 = array<u32, 8>(0u, 9u, 18u, 27u, 37u, 46u, 55u, 64u);

// The last two-region fit: its indices, and its endpoints swapped for the anchors.
var<private> enc_fit2: array<u32, 16>;
var<private> enc_ends2: array<vec3<u32>, 4>;

fn enc_region(p: u32, i: u32) -> u32 {
    return (ENC_PARTITIONS[p] >> i) & 1u;
}

fn enc_delta_bits(m: vec4<u32>, c: u32) -> u32 {
    return (m.z >> (8u * c)) & 0xffu;
}

// `bc6h_unquantize_bits` at the base precisions of modes 1 to 10 (6 to 11 bits).
fn enc_unquantize_bits(q: u32, bits: u32) -> u32 {
    if (q == 0u) {
        return 0u;
    }
    if (q == (1u << bits) - 1u) {
        return 0xffffu;
    }
    return ((q << 16u) + 0x8000u) >> bits;
}

// `bc6h_quantize_bits`: the nearest `bits`-bit endpoint to t (0 to 65535), the first of equals.
fn enc_quantize_bits(t: f32, bits: u32) -> u32 {
    let max_q = (1u << bits) - 1u;
    // t × 2^(bits - 16) is exact; then less a half, correctly rounded.
    let x = t * bitcast<f32>((bits + 111u) << 23u) - 0.5;
    var guess = 0u;
    if (x > 0.0) {
        guess = u32(min(enc_round(x), f32(max_q)));
    }
    let lo = select(guess - 1u, 0u, guess == 0u);
    let hi = min(guess + 1u, max_q);
    var best = lo;
    var best_d = abs(f32(enc_unquantize_bits(lo, bits)) - t);
    for (var q = lo + 1u; q <= hi; q = q + 1u) {
        let d = abs(f32(enc_unquantize_bits(q, bits)) - t);
        if (d < best_d) {
            best = q;
            best_d = d;
        }
    }
    return best;
}

// `bc6h_quantize_ends`: four endpoints at mode `mode`'s base precision, x, y and z kept within
// a delta of w where the mode stores deltas.
fn enc_quantize_ends(mode: u32, ends: array<vec3<f32>, 4>) -> array<vec3<u32>, 4> {
    let m = ENC_MODES[mode];
    var e = ends;
    var q: array<vec3<u32>, 4>;
    for (var k = 0u; k < 4u; k = k + 1u) {
        for (var c = 0u; c < 3u; c = c + 1u) {
            q[k][c] = enc_quantize_bits(e[k][c], m.y);
        }
    }
    if ((m.w & 1u) == 1u) {
        let max_q = i32((1u << m.y) - 1u);
        for (var k = 1u; k < 4u; k = k + 1u) {
            for (var c = 0u; c < 3u; c = c + 1u) {
                let half = i32(1u << (enc_delta_bits(m, c) - 1u));
                let w = i32(q[0][c]);
                q[k][c] = u32(clamp(i32(q[k][c]), max(w - half, 0), min(w + half - 1, max_q)));
            }
        }
    }
    return q;
}

// `bc6h_two_region_fit`: the indices (into enc_fit2) and error of two-region endpoints `ends`
// (absolute, at the mode's base precision), each region's endpoints swapped (into enc_ends2)
// where its anchor would need an index's top bit. x: 1 when the swapped endpoints fit the mode;
// y, z: the error as (high, low).
fn enc_two_fit(mode: u32, p: u32, ends: array<vec3<u32>, 4>) -> vec3<u32> {
    let m = ENC_MODES[mode];
    var e = ends;
    // Region r's entry k at r * 8 + k.
    var palette: array<vec3<u32>, 16>;
    for (var r = 0u; r < 2u; r = r + 1u) {
        let a = e[2u * r];
        let b = e[2u * r + 1u];
        let ua = vec3<u32>(enc_unquantize_bits(a.x, m.y), enc_unquantize_bits(a.y, m.y), enc_unquantize_bits(a.z, m.y));
        let ub = vec3<u32>(enc_unquantize_bits(b.x, m.y), enc_unquantize_bits(b.y, m.y), enc_unquantize_bits(b.z, m.y));
        for (var k = 0u; k < 8u; k = k + 1u) {
            let w = ENC_W3[k];
            let v = ((64u - w) * ua + w * ub + vec3<u32>(32u)) >> vec3<u32>(6u);
            palette[r * 8u + k] = (v * 31u) >> vec3<u32>(6u);
        }
    }
    var total = vec2<u32>(0u, 0u);
    for (var i = 0u; i < 16u; i = i + 1u) {
        let base = enc_region(p, i) * 8u;
        let t = vec3<i32>(enc_h[i]);
        var best_k = 0u;
        var best_e = 0xffffffffu;
        for (var k = 0u; k < 8u; k = k + 1u) {
            let d = t - vec3<i32>(palette[base + k]);
            let err = u32(d.x * d.x) + u32(d.y * d.y) + u32(d.z * d.z);
            if (err < best_e) {
                best_e = err;
                best_k = k;
            }
        }
        enc_fit2[i] = best_k;
        let lo = total.y + best_e;
        total = vec2<u32>(total.x + select(0u, 1u, lo < best_e), lo);
    }
    let anchor = ENC_ANCHORS[p];
    if (enc_fit2[0] >= 4u) {
        let t = e[0];
        e[0] = e[1];
        e[1] = t;
        for (var i = 0u; i < 16u; i = i + 1u) {
            if (enc_region(p, i) == 0u) {
                enc_fit2[i] = 7u - enc_fit2[i];
            }
        }
    }
    if (enc_fit2[anchor] >= 4u) {
        let t = e[2];
        e[2] = e[3];
        e[3] = t;
        for (var i = 0u; i < 16u; i = i + 1u) {
            if (enc_region(p, i) == 1u) {
                enc_fit2[i] = 7u - enc_fit2[i];
            }
        }
    }
    enc_ends2 = e;
    var fits = 1u;
    if ((m.w & 1u) == 1u) {
        for (var k = 1u; k < 4u; k = k + 1u) {
            for (var c = 0u; c < 3u; c = c + 1u) {
                let half = i32(1u << (enc_delta_bits(m, c) - 1u));
                let d = i32(e[k][c]) - i32(e[0][c]);
                if (d < -half || d >= half) {
                    fits = 0u;
                }
            }
        }
    }
    return vec3<u32>(fits, total.x, total.y);
}

// `RegionLine`: a line through one region's points, its extent along its axis and the
// estimate of the error 3-bit indices between its ends would leave.
struct EncLine {
    mean: vec3<f32>,
    axis: vec3<f32>,
    lo: f32,
    hi: f32,
    estimate: f32,
};

// `RegionLine::fit` for region r of partition p, from the region's sums in the CPU's order.
fn enc_line(p: u32, r: u32) -> EncLine {
    var n = 0.0;
    var s = vec3<f32>(0.0);
    var xx = 0.0;
    var xy = 0.0;
    var xz = 0.0;
    var yy = 0.0;
    var yz = 0.0;
    var zz = 0.0;
    for (var i = 0u; i < 16u; i = i + 1u) {
        if (enc_region(p, i) == r) {
            let q = enc_p[i];
            n = n + 1.0;
            s = s + q;
            xx = xx + q.x * q.x;
            xy = xy + q.x * q.y;
            xz = xz + q.x * q.z;
            yy = yy + q.y * q.y;
            yz = yz + q.y * q.z;
            zz = zz + q.z * q.z;
        }
    }
    let mean = vec3<f32>(s.x / n, s.y / n, s.z / n);
    let cxx = xx - n * mean.x * mean.x;
    let cxy = xy - n * mean.x * mean.y;
    let cxz = xz - n * mean.x * mean.z;
    let cyy = yy - n * mean.y * mean.y;
    let cyz = yz - n * mean.y * mean.z;
    let czz = zz - n * mean.z * mean.z;
    var cov = array<vec3<f32>, 3>(
        vec3<f32>(cxx, cxy, cxz),
        vec3<f32>(cxy, cyy, cyz),
        vec3<f32>(cxz, cyz, czz),
    );
    var axis = vec3<f32>(1.0);
    for (var it = 0; it < 8; it = it + 1) {
        var next: vec3<f32>;
        for (var row = 0; row < 3; row = row + 1) {
            next[row] = cov[row].x * axis.x + cov[row].y * axis.y + cov[row].z * axis.z;
        }
        let len = sqrt(next.x * next.x + next.y * next.y + next.z * next.z);
        if (len < 1e-12) {
            break;
        }
        axis = next / len;
    }
    var lo = 3.4028234663852886e38;
    var hi = -3.4028234663852886e38;
    var off = 0.0;
    for (var i = 0u; i < 16u; i = i + 1u) {
        if (enc_region(p, i) == r) {
            let q = enc_p[i];
            let d = q - mean;
            let t = d.x * axis.x + d.y * axis.y + d.z * axis.z;
            lo = min(lo, t);
            hi = max(hi, t);
            let ox = q.x - mean.x - axis.x * t;
            let oy = q.y - mean.y - axis.y * t;
            let oz = q.z - mean.z - axis.z * t;
            off = off + (ox * ox + oy * oy + oz * oz);
        }
    }
    let step = (hi - lo) / 7.0;
    // (31 / 64)², exact.
    let estimate = (off + n * step * step / 12.0) * 0.234619140625;
    return EncLine(mean, axis, lo, hi, estimate);
}

// `RegionLine::ends`: the line's ends, the one nearer `anchor` first.
fn enc_line_ends(l: EncLine, anchor: vec3<f32>) -> array<vec3<f32>, 2> {
    let e0 = clamp(l.mean + l.axis * l.lo, vec3<f32>(0.0), vec3<f32>(65535.0));
    let e1 = clamp(l.mean + l.axis * l.hi, vec3<f32>(0.0), vec3<f32>(65535.0));
    let d0 = anchor - e0;
    let d1 = anchor - e1;
    if (d1.x * d1.x + d1.y * d1.y + d1.z * d1.z < d0.x * d0.x + d0.y * d0.y + d0.z * d0.z) {
        return array<vec3<f32>, 2>(e1, e0);
    }
    return array<vec3<f32>, 2>(e0, e1);
}

// `bc6h_two_region_refit`: least-squares endpoints for each region from its indices; a region
// whose fit is degenerate keeps `ends`.
fn enc_refit(p: u32, indices: array<u32, 16>, ends: array<vec3<f32>, 4>) -> array<vec3<f32>, 4> {
    var out = ends;
    var idx = indices;
    for (var r = 0u; r < 2u; r = r + 1u) {
        var aa = 0.0;
        var ab = 0.0;
        var bb = 0.0;
        var ax = vec3<f32>(0.0);
        var bx = vec3<f32>(0.0);
        for (var i = 0u; i < 16u; i = i + 1u) {
            if (enc_region(p, i) != r) {
                continue;
            }
            let v = f32(ENC_W3[idx[i]]) * 0.015625;
            let u = 1.0 - v;
            aa = aa + u * u;
            ab = ab + u * v;
            bb = bb + v * v;
            ax = ax + u * enc_p[i];
            bx = bx + v * enc_p[i];
        }
        let det = aa * bb - ab * ab;
        if (abs(det) < 1e-6) {
            continue;
        }
        out[2u * r] = clamp((ax * bb - bx * ab) / det, vec3<f32>(0.0), vec3<f32>(65535.0));
        out[2u * r + 1u] = clamp((bx * aa - ax * ab) / det, vec3<f32>(0.0), vec3<f32>(65535.0));
    }
    return out;
}

// A 64-bit (high, low) as f32, rounded to nearest even as Rust's `u64 as f32`.
fn enc_u64_f32(v: vec2<u32>) -> f32 {
    if (v.x == 0u && v.y < 0x01000000u) {
        return f32(v.y);
    }
    // The leading bit (24 to 63); keep 24 bits.
    var l = firstLeadingBit(v.y);
    if (v.x != 0u) {
        l = 32u + firstLeadingBit(v.x);
    }
    let sh = l - 23u;
    var m: u32;
    if (sh < 32u) {
        m = (v.y >> sh) | (v.x << (32u - sh));
    } else {
        m = v.x >> (sh - 32u);
    }
    // The first bit shifted out, and whether any below it is set.
    let k = sh - 1u;
    var round_bit: u32;
    var sticky: bool;
    if (k < 32u) {
        round_bit = (v.y >> k) & 1u;
        sticky = (v.y & ((1u << k) - 1u)) != 0u;
    } else {
        round_bit = (v.x >> (k - 32u)) & 1u;
        sticky = v.y != 0u || (v.x & ((1u << (k - 32u)) - 1u)) != 0u;
    }
    if (round_bit == 1u && (sticky || (m & 1u) == 1u)) {
        m = m + 1u;
        if (m == 0x01000000u) {
            m = 0x00800000u;
            l = l + 1u;
        }
    }
    return bitcast<f32>(((l + 127u) << 23u) | (m & 0x007fffffu));
}

struct EncBlock {
    better: bool,
    words: vec4<u32>,
};

// A two-region fit: its endpoints (swapped for the anchors), indices and error (high, low).
struct EncFit {
    ends: array<vec3<u32>, 4>,
    idx: array<u32, 16>,
    err: vec2<u32>,
};

// `x * 5 / 4` rounded down, for a 64-bit error as (high, low); the errors stay far below 2^62.
fn enc_five_quarters(x: vec2<u32>) -> vec2<u32> {
    let hi4 = (x.x << 2u) | (x.y >> 30u);
    let lo4 = x.y << 2u;
    let lo5 = lo4 + x.y;
    let hi5 = hi4 + x.x + select(0u, 1u, lo5 < lo4);
    return vec2<u32>(hi5 >> 2u, (lo5 >> 2u) | (hi5 << 30u));
}

// The error up to which a mode is nudged at 5/4: `x * 5 / 4` rounded down. ENC_NUDGE_WITHIN is
// 1/1 or 5/4 (`capture_encode_wgsl` allows no other); 1/1 nudges the best block alone instead.
fn enc_nudge_limit(x: vec2<u32>) -> vec2<u32> {
    if (ENC_NUDGE_WITHIN.x == ENC_NUDGE_WITHIN.y) {
        return x;
    }
    return enc_five_quarters(x);
}

// `bc6h_two_region_nudge`: each endpoint channel a step or two, at the mode's precision, while
// that lowers the error, for two rounds.
fn enc_nudge(mode: u32, p: u32, start: EncFit) -> EncFit {
    var best = start;
    let max_q = i32((1u << ENC_MODES[mode].y) - 1u);
    for (var pass_ = 0; pass_ < 2; pass_ = pass_ + 1) {
        var improved = false;
        for (var e = 0u; e < 4u; e = e + 1u) {
            for (var c = 0u; c < 3u; c = c + 1u) {
                for (var di = 0; di < 4; di = di + 1) {
                    let delta = select(di - 2, di - 1, di >= 2);
                    let moved = i32(best.ends[e][c]) + delta;
                    if (moved < 0 || moved > max_q) {
                        continue;
                    }
                    var ends = best.ends;
                    ends[e][c] = u32(moved);
                    let f = enc_two_fit(mode, p, ends);
                    if (f.x == 1u && enc_less(f.yz, best.err)) {
                        best = EncFit(enc_ends2, enc_fit2, f.yz);
                        improved = true;
                    }
                }
            }
        }
        if (!improved) {
            break;
        }
    }
    return best;
}

// `bc6h_two_region`, then the choice: `better` when the best two-region block has less error
// than mode 11's `mode11`, with that block in `words`.
fn enc_two_region(mode11: vec2<u32>) -> EncBlock {
    var none = EncBlock(false, vec4<u32>(0u));
    // The best two partitions by the estimate; equal estimates keep the lower partition.
    var est = array<f32, 2>(3.4028234663852886e38, 3.4028234663852886e38);
    var part = array<u32, 2>(0u, 0u);
    var lines: array<EncLine, 4>;
    for (var p = 0u; p < 32u; p = p + 1u) {
        let l0 = enc_line(p, 0u);
        let l1 = enc_line(p, 1u);
        let e = l0.estimate + l1.estimate;
        if (e < est[0]) {
            est[1] = est[0];
            part[1] = part[0];
            lines[2] = lines[0];
            lines[3] = lines[1];
            est[0] = e;
            part[0] = p;
            lines[0] = l0;
            lines[1] = l1;
        } else if (e < est[1]) {
            est[1] = e;
            part[1] = p;
            lines[2] = l0;
            lines[3] = l1;
        }
    }
    if (est[0] >= enc_u64_f32(mode11)) {
        return none;
    }
    // The best fit in each mode over the two partitions; equal errors keep the first partition.
    var has = array<bool, 10>();
    var parts = array<u32, 10>();
    var ranks = array<u32, 10>();
    var fits: array<EncFit, 10>;
    for (var t = 0u; t < 2u; t = t + 1u) {
        let p = part[t];
        let r0 = enc_line_ends(lines[2u * t], enc_p[0]);
        let r1 = enc_line_ends(lines[2u * t + 1u], enc_p[ENC_ANCHORS[p]]);
        let ends = array<vec3<f32>, 4>(r0[0], r0[1], r1[0], r1[1]);
        for (var mode = 0u; mode < 10u; mode = mode + 1u) {
            var f = enc_two_fit(mode, p, enc_quantize_ends(mode, ends));
            var f_idx = enc_fit2;
            var f_ends = enc_ends2;
            // Two least-squares refits from the chosen indices, while they lower the error.
            var current = ends;
            for (var refit = 0; refit < 2; refit = refit + 1) {
                if (f.x == 0u) {
                    break;
                }
                current = enc_refit(p, f_idx, current);
                let next = enc_two_fit(mode, p, enc_quantize_ends(mode, current));
                if (next.x == 1u && enc_less(next.yz, f.yz)) {
                    f = next;
                    f_idx = enc_fit2;
                    f_ends = enc_ends2;
                } else {
                    break;
                }
            }
            if (f.x == 1u && (!has[mode] || enc_less(f.yz, fits[mode].err))) {
                has[mode] = true;
                parts[mode] = p;
                ranks[mode] = t;
                fits[mode] = EncFit(f_ends, f_idx, f.yz);
            }
        }
    }
    var any = false;
    var least = vec2<u32>(0u);
    for (var mode = 0u; mode < 10u; mode = mode + 1u) {
        if (has[mode] && (!any || enc_less(fits[mode].err, least))) {
            any = true;
            least = fits[mode].err;
        }
    }
    if (!any) {
        return none;
    }
    // The modes to nudge, lowest first, listed before any is nudged so that every thread calls
    // `enc_nudge` at the same place in its loop. At 1/1 the best block alone: the first of equal
    // errors in partition-then-mode order, as LGT-34 chose it. At 5/4 every mode within 5/4 of
    // the best mode's error (rounded down, APIPE-40); the least error after the nudges wins,
    // then the least before them, then the lower mode: the CPU's stable sort and its first of
    // equal errors.
    var queue = array<u32, 10>();
    var queued = 0u;
    if (ENC_NUDGE_WITHIN.x == ENC_NUDGE_WITHIN.y) {
        var first = 0u;
        var found = false;
        for (var mode = 0u; mode < 10u; mode = mode + 1u) {
            if (has[mode] && all(fits[mode].err == least) && (!found || ranks[mode] < ranks[first])) {
                found = true;
                first = mode;
            }
        }
        queue[0] = first;
        queued = 1u;
    } else {
        let limit = enc_nudge_limit(least);
        for (var mode = 0u; mode < 10u; mode = mode + 1u) {
            if (has[mode] && !enc_less(limit, fits[mode].err)) {
                queue[queued] = mode;
                queued = queued + 1u;
            }
        }
    }
    var b_has = false;
    var b_mode = 0u;
    var b_part = 0u;
    var b_pre = vec2<u32>(0u);
    var b_ends: array<vec3<u32>, 4>;
    var b_idx: array<u32, 16>;
    var b_err = vec2<u32>(0u);
    for (var k = 0u; k < queued; k = k + 1u) {
        let mode = queue[k];
        let n = enc_nudge(mode, parts[mode], fits[mode]);
        let tie = all(n.err == b_err) && enc_less(fits[mode].err, b_pre);
        if (!b_has || enc_less(n.err, b_err) || tie) {
            b_has = true;
            b_mode = mode;
            b_part = parts[mode];
            b_pre = fits[mode].err;
            b_ends = n.ends;
            b_idx = n.idx;
            b_err = n.err;
        }
    }
    let m = ENC_MODES[b_mode];
    if (!enc_less(b_err, mode11)) {
        return none;
    }
    // `bc6h_pack_block`: the mode code, the endpoint fields by the mode's runs (x, y and z as
    // deltas from w in the transformed modes), the partition, then the indices from bit 82,
    // each anchor's with one bit fewer.
    var fields: array<vec3<u32>, 4>;
    fields[0] = b_ends[0];
    for (var k = 1u; k < 4u; k = k + 1u) {
        for (var c = 0u; c < 3u; c = c + 1u) {
            if ((m.w & 1u) == 1u) {
                fields[k][c] = (b_ends[k][c] - b_ends[0][c]) & ((1u << enc_delta_bits(m, c)) - 1u);
            } else {
                fields[k][c] = b_ends[k][c];
            }
        }
    }
    var words = vec4<u32>(m.x & 0xffu, 0u, 0u, 0u);
    var at = (m.x >> 8u) & 0xffu;
    let first = (m.w >> 8u) & 0xffu;
    let runs = m.w >> 16u;
    for (var j = 0u; j < runs + 17u; j = j + 1u) {
        var v: u32;
        var len: u32;
        if (j < runs) {
            let run = ENC_RUNS[first + j];
            let field = run & 0xffu;
            len = run >> 16u;
            v = (fields[field / 3u][field % 3u] >> ((run >> 8u) & 0xffu)) & ((1u << len) - 1u);
        } else if (j == runs) {
            v = b_part;
            len = 5u;
        } else {
            let i = j - runs - 1u;
            len = select(3u, 2u, i == 0u || i == ENC_ANCHORS[b_part]);
            v = b_idx[i] & ((1u << len) - 1u);
        }
        let word = at / 32u;
        let shift = at % 32u;
        words[word] = words[word] | (v << shift);
        if (shift + len > 32u) {
            words[word + 1u] = words[word + 1u] | (v >> (32u - shift));
        }
        at = at + len;
    }
    return EncBlock(true, words);
}

@compute @workgroup_size(8, 8, 1)
fn capture_encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let across = enc.info.x;
    if (gid.x >= across || gid.y >= enc.info.w) {
        return;
    }
    let layer = i32(gid.z);
    let origin = vec2<i32>(gid.xy) * 4;
    for (var i = 0; i < 16; i = i + 1) {
        let c = textureLoad(enc_src, origin + vec2<i32>(i % 4, i / 4), layer, 0).rgb;
        let h = vec3<u32>(enc_half(c.x), enc_half(c.y), enc_half(c.z));
        enc_h[i] = h;
        enc_p[i] = vec3<f32>(enc_scale(h.x), enc_scale(h.y), enc_scale(h.z));
    }
    // The mean, in the CPU's order of additions.
    var mean = vec3<f32>(0.0);
    for (var i = 0; i < 16; i = i + 1) {
        mean = mean + enc_p[i];
    }
    mean = mean * 0.0625;
    var cov: array<vec3<f32>, 3>;
    for (var i = 0; i < 16; i = i + 1) {
        let d = enc_p[i] - mean;
        for (var r = 0; r < 3; r = r + 1) {
            cov[r] = cov[r] + d[r] * d;
        }
    }
    // The principal axis by power iteration, from the grey diagonal.
    var axis = vec3<f32>(1.0);
    for (var it = 0; it < 8; it = it + 1) {
        var next: vec3<f32>;
        for (var r = 0; r < 3; r = r + 1) {
            next[r] = cov[r].x * axis.x + cov[r].y * axis.y + cov[r].z * axis.z;
        }
        let len = sqrt(next.x * next.x + next.y * next.y + next.z * next.z);
        if (len < 1e-12) {
            break;
        }
        axis = next / len;
    }
    var lo = 3.4028234663852886e38;
    var hi = -3.4028234663852886e38;
    var low = vec3<f32>(3.4028234663852886e38);
    var high = vec3<f32>(-3.4028234663852886e38);
    for (var i = 0; i < 16; i = i + 1) {
        let d = enc_p[i] - mean;
        let s = d.x * axis.x + d.y * axis.y + d.z * axis.z;
        lo = min(lo, s);
        hi = max(hi, s);
        low = min(low, enc_p[i]);
        high = max(high, enc_p[i]);
    }
    // The principal axis, two insets of it, and the four diagonals of the bounding box.
    var a = vec3<u32>(0u);
    var b = vec3<u32>(0u);
    var best = vec2<u32>(0xffffffffu, 0xffffffffu);
    var indices: array<u32, 16>;
    for (var cand = 0u; cand < 7u; cand = cand + 1u) {
        var e0: vec3<f32>;
        var e1: vec3<f32>;
        if (cand < 3u) {
            let inset = select(select(0.85, 0.94, cand == 1u), 1.0, cand == 0u);
            e0 = enc_at(mean, axis, select(lo * inset, lo, cand == 0u));
            e1 = enc_at(mean, axis, select(hi * inset, hi, cand == 0u));
        } else {
            e0 = enc_corner(low, high, cand - 3u, false);
            e1 = enc_corner(low, high, cand - 3u, true);
        }
        let qa = enc_quantize(e0);
        let qb = enc_quantize(e1);
        let error = enc_indices(qa, qb);
        if (enc_less(error, best)) {
            a = qa;
            b = qb;
            indices = enc_fit;
            best = error;
        }
    }
    // Least squares: the endpoints that best fit the chosen indices, then indices again.
    for (var refit = 0; refit < 2; refit = refit + 1) {
        var aa = 0.0;
        var ab = 0.0;
        var bb = 0.0;
        var ax = vec3<f32>(0.0);
        var bx = vec3<f32>(0.0);
        for (var i = 0; i < 16; i = i + 1) {
            let w = f32(enc_w4(indices[i])) * 0.015625;
            let u = 1.0 - w;
            let v = w;
            aa = aa + u * u;
            ab = ab + u * v;
            bb = bb + v * v;
            ax = ax + u * enc_p[i];
            bx = bx + v * enc_p[i];
        }
        let det = aa * bb - ab * ab;
        if (abs(det) < 1e-6) {
            break;
        }
        let e0 = (ax * bb - bx * ab) / det;
        let e1 = (bx * aa - ax * ab) / det;
        let qa = enc_quantize(e0);
        let qb = enc_quantize(e1);
        let error = enc_indices(qa, qb);
        if (!enc_less(error, best)) {
            break;
        }
        a = qa;
        b = qb;
        indices = enc_fit;
        best = error;
    }
    // Endpoint nudges: a step or two either way on each channel while the error falls.
    for (var nudge = 0; nudge < 4; nudge = nudge + 1) {
        var improved = false;
        for (var side = 0u; side < 2u; side = side + 1u) {
            for (var c = 0u; c < 3u; c = c + 1u) {
                for (var di = 0; di < 4; di = di + 1) {
                    let delta = select(di - 2, di - 1, di >= 2);
                    var ta = a;
                    var tb = b;
                    let old = select(tb[c], ta[c], side == 0u);
                    let moved = i32(old) + delta;
                    if (moved < 0 || moved > 1023) {
                        continue;
                    }
                    if (side == 0u) {
                        ta[c] = u32(moved);
                    } else {
                        tb[c] = u32(moved);
                    }
                    let error = enc_indices(ta, tb);
                    if (enc_less(error, best)) {
                        a = ta;
                        b = tb;
                        indices = enc_fit;
                        best = error;
                        improved = true;
                    }
                }
            }
        }
        if (!improved) {
            break;
        }
    }
    // The first texel's index has no top bit: swap the endpoints if it would need one.
    if (indices[0] >= 8u) {
        let t = a;
        a = b;
        b = t;
        for (var i = 0; i < 16; i = i + 1) {
            indices[i] = 15u - indices[i];
        }
    }
    // Mode 00011, the endpoints' 10-bit channels, then the indices from bit 65.
    var words = vec4<u32>(0u);
    words.x = 3u | (a.x << 5u) | (a.y << 15u) | (a.z << 25u);
    words.y = (a.z >> 7u) | (b.x << 3u) | (b.y << 13u) | (b.z << 23u);
    words.z = (b.z >> 9u) | (indices[0] << 1u);
    var bit = 68u;
    for (var i = 1; i < 16; i = i + 1) {
        let v = indices[i];
        let word = bit / 32u;
        let off = bit % 32u;
        words[word] = words[word] | (v << off);
        if (off > 28u) {
            words[word + 1u] = words[word + 1u] | (v >> (32u - off));
        }
        bit = bit + 4u;
    }
    // Every score is at least 0, so a block mode 11 fits exactly never tries the partitions
    // (the CPU's own rule: no score below mode 11's error), and skips their cost.
    if (ENC_TWO_REGION && (best.x != 0u || best.y != 0u)) {
        let two = enc_two_region(best);
        if (two.better) {
            words = two.words;
        }
    }
    let index = enc.info.z + (u32(layer) * enc.info.w + gid.y) * enc.info.y + gid.x;
    enc_out[index] = words;
}
"#;

/// The lightmap pass (LGT-21), after `euc_renderer`'s `VIEW_WGSL` and `SCENE_WGSL`: each
/// receiver drawn from the static vertex buffer (position and the second UV set), tested
/// against the G-buffer's depth, keeping only fragments of the instance the G-buffer holds. It
/// writes `lighting.lightmap` (Rgba32Uint): `pack2x16float(E.rg)`; `pack2x16float(E.b, 0)` in
/// the low half and the lightmap's index + 1 in the high half; `pack4x8unorm(mask)`; 0. `E` is
/// the atlas's irradiance turned toward the G-buffer's normal by the directional term
/// ([`crate::lightmap::lightmap_irradiance`]).
/// `lighting.probe_blend` (LGT-36): the probe buffer's entries as two time keys' blended,
/// `a·(1−w) + b·w`, a thread an entry; weight 0 copies `a` and 1 copies `b`, bit for bit
/// (`time_keys::blend_probe_entries` is the twin).
pub const PROBE_BLEND_WGSL: &str = r#"
struct ProbeBlend {
    entries: u32,
    weight: f32,
    // Where the blend is written in the probe buffer: 0 for a flat volume, a page's first probe
    // entry for a streamed cell's (LGT-37).
    offset: u32,
    pad1: u32,
};

@group(0) @binding(0) var<uniform> blend: ProbeBlend;
@group(0) @binding(1) var<storage, read> key_a: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> key_b: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> blended: array<vec4<f32>>;

@compute @workgroup_size(256)
fn probe_blend(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= blend.entries) {
        return;
    }
    let w = blend.weight;
    let o = blend.offset + i;
    if (w <= 0.0) {
        blended[o] = key_a[i];
    } else if (w >= 1.0) {
        blended[o] = key_b[i];
    } else {
        blended[o] = key_a[i] * (1.0 - w) + key_b[i] * w;
    }
}
"#;

pub const LIGHTMAP_WGSL: &str = r#"
struct Receiver {
    // Its GPU-scene slot, its lightmap's index this frame, the LOD drawn, and the second time
    // key's weight as f32 bits (LGT-36; 0 for a plain atlas).
    ids: vec4<u32>,
    // The atlas rect: uv1 * xy + zw.
    scale_offset: vec4<f32>,
};

@group(2) @binding(0) var<storage, read> receivers: array<Receiver>;
@group(2) @binding(1) var gbuffer_normal: texture_2d<f32>;
@group(2) @binding(2) var gbuffer_ids: texture_2d<u32>;
@group(2) @binding(3) var lm_irradiance: texture_2d<f32>;
@group(2) @binding(4) var lm_direction: texture_2d<f32>;
@group(2) @binding(5) var lm_shadow: texture_2d<f32>;
@group(2) @binding(6) var lm_sampler: sampler;
// The second time key's atlas (LGT-36); a plain atlas binds its own textures here.
@group(2) @binding(7) var lm_irradiance_b: texture_2d<f32>;
@group(2) @binding(8) var lm_direction_b: texture_2d<f32>;
@group(2) @binding(9) var lm_shadow_b: texture_2d<f32>;

const LIGHTMAP_MIN_REBALANCE: f32 = 0.25;

struct LightmapVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) entry: u32,
};

@vertex
fn vs_lightmap(
    @builtin(instance_index) entry: u32,
    @location(0) position: vec3<f32>,
    @location(1) uv1: vec2<f32>,
) -> LightmapVsOut {
    let r = receivers[entry];
    var out: LightmapVsOut;
    out.clip = u_view.view_proj * vec4<f32>(instance_point(r.ids.x, position), 1.0);
    out.uv = uv1 * r.scale_offset.xy + r.scale_offset.zw;
    out.entry = entry;
    return out;
}

@fragment
fn fs_lightmap(in: LightmapVsOut) -> @location(0) vec4<u32> {
    let pixel = vec2<i32>(in.clip.xy);
    let r = receivers[in.entry];
    // The slot and the LOD this draw is (LGT-23): only pixels the G-buffer holds at both.
    if (textureLoad(gbuffer_ids, pixel, 0).x != ((r.ids.x + 1u) | (min(r.ids.z, 15u) << 28u))) {
        discard;
    }
    let n = oct_decode(textureLoad(gbuffer_normal, pixel, 0).xy);
    // Each time key lit for the normal, then blended (LGT-36): the directional term is not
    // linear in the texels. A key with no share is not read, so weight 0 is the first key's
    // value bit for bit and 1 the second's (`blend_lightmap_texel` is the twin).
    let w = bitcast<f32>(r.ids.w);
    var lit = vec3<f32>(0.0);
    var mask = vec4<f32>(0.0);
    if (w < 1.0) {
        let e = textureSampleLevel(lm_irradiance, lm_sampler, in.uv, 0.0).rgb;
        let d = textureSampleLevel(lm_direction, lm_sampler, in.uv, 0.0);
        let q = d.xyz * 2.0 - vec3<f32>(1.0);
        let k = max(0.5 + 0.5 * dot(n, q), 0.0) / max(d.w, LIGHTMAP_MIN_REBALANCE);
        lit = e * k * (1.0 - w);
        mask = textureSampleLevel(lm_shadow, lm_sampler, in.uv, 0.0) * (1.0 - w);
    }
    if (w > 0.0) {
        let e = textureSampleLevel(lm_irradiance_b, lm_sampler, in.uv, 0.0).rgb;
        let d = textureSampleLevel(lm_direction_b, lm_sampler, in.uv, 0.0);
        let q = d.xyz * 2.0 - vec3<f32>(1.0);
        let k = max(0.5 + 0.5 * dot(n, q), 0.0) / max(d.w, LIGHTMAP_MIN_REBALANCE);
        lit = lit + e * k * w;
        mask = mask + textureSampleLevel(lm_shadow_b, lm_sampler, in.uv, 0.0) * w;
    }
    return vec4<u32>(
        pack2x16float(lit.rg),
        (pack2x16float(vec2<f32>(lit.b, 0.0)) & 0xffffu) | ((r.ids.y + 1u) << 16u),
        pack4x8unorm(mask),
        0u,
    );
}
"#;

/// The first binding of group 3 that holds shading-model resources in the resolve; the shadow
/// maps, the LTC table, the sun occlusion map and the sky cubemap come before it.
pub const MODEL_RESOURCE_BINDING: u32 = 8;

/// The resolve's shading-model part for `models`: their `gb_metallic` mask, resources (group 3
/// from [`MODEL_RESOURCE_BINDING`]) and evaluation WGSL, and `model_cos`, the direct light of a
/// pixel by its model id. The standard model and every id not in the table run `brdf_cos`; an
/// unregistered id has metallic 0 through `gb_metallic`.
pub fn shading_models_wgsl(models: &euc_renderer::ShadingModelTable) -> String {
    use std::fmt::Write as _;
    let mut out = models.metallic_wgsl();
    let _ = writeln!(
        out,
        "// The normal a light's shadow is looked up with: a model lit from behind takes the \
         side the light is on.\nfn shadow_side(model: u32, n: vec3<f32>, l: vec3<f32>) -> \
         vec3<f32> {{\n    let behind = (({}u >> model) & 1u) != 0u && dot(n, l) < 0.0;\n    \
         return select(n, -n, behind);\n}}",
        models.lit_from_behind_mask()
    );
    for (k, resource) in models.resources().enumerate() {
        let _ = writeln!(
            out,
            "@group(3) @binding({}) var {}: texture_2d_array<f32>;",
            MODEL_RESOURCE_BINDING as usize + k,
            resource.wgsl_name
        );
    }
    for model in models.models() {
        let _ = writeln!(out, "// shading model {} ({})", model.id, model.name);
        out.push_str(&model.wgsl);
        out.push('\n');
    }
    out.push_str(
        "fn model_cos(id: u32, param: u32, slot: f32, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, metallic: f32) -> vec3<f32> {\n    if (id == 0u) {\n        return brdf_cos(n, v, l, base, roughness, metallic);\n    }\n    switch id {\n",
    );
    for model in models.models() {
        let _ = writeln!(
            out,
            "        case {}u: {{ return {}(n, v, l, base, roughness, slot, param); }}",
            model.id, model.direct_entry
        );
    }
    out.push_str(
        "        default: {}\n    }\n    return brdf_cos(n, v, l, base, roughness, metallic);\n}\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LGT-61: the lines [`lean`] rewrites are still in the resolve, once each, and it leaves no
    /// read of the flags unmasked.
    #[test]
    fn the_lean_resolve_leaves_out_what_it_says() {
        for line in [LEAN_AREA, LEAN_DEBUG, LEAN_DEBUG_SWITCH] {
            assert_eq!(RESOLVE_WGSL.matches(line).count(), 1, "{line}");
            assert!(!lean(RESOLVE_WGSL).contains(line), "{line}");
        }
        for source in [
            AMBIENT_WGSL,
            SPECULAR_AMBIENT_WGSL,
            SHADOW_LOOKUP_WGSL,
            RESOLVE_WGSL,
        ] {
            let lean = lean(source);
            let reads = lean.matches("lighting.counts.w").count();
            assert!(reads > 0);
            assert_eq!(reads, lean.matches("(lighting.counts.w & ").count());
        }
    }
}
