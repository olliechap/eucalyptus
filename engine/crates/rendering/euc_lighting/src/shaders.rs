//! WGSL for the lighting passes. Every source is prefixed with the renderer's `VIEW_WGSL`
//! (group 0, the view uniforms), [`COMMON_WGSL`] and [`BRDF_WGSL`]; the SSGI, SSR and resolve
//! shaders also take [`AMBIENT_WGSL`].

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
};

const FLAG_AO: u32 = 1u;
const FLAG_GI: u32 = 2u;
const FLAG_PROBES: u32 = 4u;
const FLAG_SUN_SHADOW: u32 = 8u;
const FLAG_LOCAL_SHADOW: u32 = 16u;
const FLAG_SSR: u32 = 32u;
const FLAG_SUN_CONTACT: u32 = 64u;
const FLAG_LOCAL_CONTACT: u32 = 128u;

struct GpuLight {
    pos_range: vec4<f32>,
    color: vec4<f32>,
    dir_kind: vec4<f32>,
    cone: vec4<f32>,
};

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

fn screen_plane(pv: vec3<f32>, nv: vec3<f32>) -> ScreenPlane {
    var n = vec3<f32>(0.0);
    var d = vec3<f32>(0.0);
    for (var i = 0; i < 3; i = i + 1) {
        let px = vec2<f32>(select(0.0, 1.0, i == 1), select(0.0, 1.0, i == 2));
        let a = view_pos(px, 0.0);
        n[i] = dot(nv, pv - a);
        d[i] = dot(nv, view_pos(px, 1.0) - a);
    }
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
    return select(lighting.sky_down.rgb, lighting.sky_up.rgb, d.y >= 0.0);
}

fn sky_irradiance(n: vec3<f32>) -> vec3<f32> {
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

// Trilinear blend of the valid probes around world point `p` (relative to the scene origin),
// as nine RGB coefficients; the weight is in .w of entry 0 (0 outside the volume).
fn probe_sh(p: vec3<f32>) -> array<vec4<f32>, 9> {
    var out: array<vec4<f32>, 9>;
    let dims = lighting.probe_dims.xyz;
    if (lighting.probe_dims.w == 0u) {
        return out;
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
    if (light.dir_kind.w > 0.5) {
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

@compute @workgroup_size(64)
fn build_clusters(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = lighting.grid;
    let total = g.x * g.y * g.z;
    let f = gid.x;
    if (f >= total) {
        return;
    }
    let x = f % g.x;
    let y = (f / g.x) % g.y;
    let z = f / (g.x * g.y);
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
            var v = n / vec2<f32>(u_view.proj[0][0], u_view.proj[1][1]);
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
        if (touches(light_sphere(light), lo, hi)) {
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
        if (touches(light_sphere(light), lo, hi)) {
            froxel_lights[offset + n] = i;
            n = n + 1u;
        }
    }
    froxels[f] = vec2<u32>(offset, kept);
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
                horizon[side] = max(horizon[side], c);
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
            let hp = vec2<i32>(hit.xy);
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
                    if (all(prev >= vec2<f32>(0.0)) && all(prev <= vec2<f32>(1.0))) {
                        let pp = vec2<i32>(prev * u_view.viewport.xy);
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
        return vec4<f32>(ambient_radiance(pw, mirror), 0.0);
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
    let fallback = ambient_radiance(pw, r);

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
    let hit_radiance = textureLoad(history_tex, vec2<i32>(prev_uv * u_view.viewport.xy), 0).rgb;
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
            let pp = vec2<i32>(prev * u_view.viewport.xy);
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

/// The resolve: every light over the G-buffer, shadows, indirect light and emissive into HDR.
pub const RESOLVE_WGSL: &str = r#"
@group(1) @binding(0) var albedo_tex: texture_2d<f32>;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var emissive_tex: texture_2d<f32>;
@group(1) @binding(3) var depth_tex: texture_2d<f32>;
@group(1) @binding(4) var ao_tex: texture_2d<f32>;
@group(1) @binding(5) var gi_tex: texture_2d<f32>;
@group(1) @binding(6) var reflections_tex: texture_2d<f32>;
@group(2) @binding(0) var<uniform> lighting: Lighting;
@group(2) @binding(1) var<storage, read> lights: array<GpuLight>;
@group(2) @binding(2) var<storage, read> froxels: array<vec2<u32>>;
@group(2) @binding(3) var<storage, read> froxel_lights: array<u32>;
@group(2) @binding(4) var<storage, read> layers: array<ShadowLayer>;
@group(2) @binding(5) var<storage, read> shadow_slots: array<u32>;
@group(2) @binding(6) var<storage, read> probes: array<vec4<f32>>;
@group(3) @binding(0) var cascade_tex: texture_depth_2d_array;
@group(3) @binding(1) var local_tex: texture_depth_2d_array;
@group(3) @binding(2) var shadow_sampler: sampler_comparison;

// Contact rays start off their surface: a floor, plus a share of view depth as precision falls.
const CONTACT_NORMAL_OFFSET_M: f32 = 0.005;
const CONTACT_NORMAL_OFFSET_SCALE: f32 = 0.001;
// How deep a depth-buffer surface is assumed to be, so a ray passing behind it stays lit.
const CONTACT_THICKNESS_M: f32 = 0.1;
const CONTACT_THICKNESS_SCALE: f32 = 0.02;
// A sample at or behind the receiver's own plane, less this tolerance, is the receiver itself:
// depth is one value per pixel, so a low ray over a plane would otherwise find the plane in
// front of it by up to half a pixel's depth step. A floor above the error of reverse-Z depth
// and below any relief worth a contact shadow, and one pixel's depth step of the plane, which
// covers the half-pixel offset twice over plus gentle curvature.
const CONTACT_SAME_SURFACE_M: f32 = 0.002;
const CONTACT_SAME_SURFACE_PX: f32 = 1.0;

// Visibility along a short screen-space ray from view-space point `pv` (shading normal `nv`)
// toward the light (`lv`), up to `max_len` metres: 0 at the first sample behind the depth
// buffer that is not the receiver's own `plane`.
fn contact_shadow(pv: vec3<f32>, nv: vec3<f32>, plane: ScreenPlane, lv: vec3<f32>, max_len: f32, pixel: vec2<f32>, salt: f32) -> f32 {
    let d = -pv.z;
    let near = max(u_view.params.x, 1e-3);
    let origin = pv + nv * max(CONTACT_NORMAL_OFFSET_M, CONTACT_NORMAL_OFFSET_SCALE * d);
    let end = origin + lv * max_len;
    if (-end.z > near && length(project_view(end).xy - project_view(origin).xy) < 1.0) {
        return 1.0;
    }
    let steps = max(u32(lighting.sun_bias.w), 1u);
    let jitter = ign(pixel, salt);
    let start = vec2<i32>(pixel);
    for (var k = 0u; k < steps; k = k + 1u) {
        let q = origin + lv * ((f32(k) + jitter) / f32(steps) * max_len);
        if (-q.z <= near) {
            return 1.0;
        }
        let at = project_view(q);
        if (at.z < 0.5) {
            return 1.0;
        }
        let sp = vec2<i32>(at.xy);
        if (all(sp == start)) {
            continue;
        }
        let sd = textureLoad(depth_tex, sp, 0).x;
        if (sd <= 0.0) {
            continue;
        }
        let own = plane_depth(plane, vec2<f32>(sp) + vec2<f32>(0.5));
        let tol = max(CONTACT_SAME_SURFACE_M, CONTACT_SAME_SURFACE_PX * own.y);
        if (own.x > 0.0 && sd >= own.x - tol) {
            continue;
        }
        let gap = -q.z - sd;
        if (gap > 0.0 && gap < max(CONTACT_THICKNESS_M, CONTACT_THICKNESS_SCALE * sd)) {
            return 0.0;
        }
    }
    return 1.0;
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

@fragment
fn fs_resolve(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(pos.xy);
    let d = textureLoad(depth_tex, pixel, 0).x;
    let debug = lighting.misc.w;
    if (d <= 0.0) {
        var ray = vec3<f32>(0.0, 0.0, -1.0);
        if (is_perspective()) {
            ray = normalize(view_pos(pos.xy, 1.0));
        }
        let sky = sky_radiance(transpose(view_rot()) * ray);
        return vec4<f32>(select(sky, vec3<f32>(0.0), debug != 0u), 1.0);
    }
    let albedo = textureLoad(albedo_tex, pixel, 0);
    let base = albedo.rgb;
    let nm = textureLoad(normal_tex, pixel, 0);
    let n = oct_decode(nm.xy);
    let roughness = clamp(nm.z, 0.045, 1.0);
    let metallic = clamp(nm.w, 0.0, 1.0);
    let pv = view_pos(pos.xy, d);
    let p = view_to_world(pv);
    var v = normalize(u_view.camera_pos.xyz - p);
    if (!is_perspective()) {
        v = transpose(view_rot()) * vec3<f32>(0.0, 0.0, 1.0);
    }
    let phi = ign(pos.xy, 3.0) * 2.0 * PI;
    let flags = lighting.counts.w;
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
            shadow = sun_shadow(p, n, l, d, phi);
        }
        if (i == 0u && (flags & FLAG_SUN_CONTACT) != 0u && shadow > 0.0 && dot(n, l) > 0.0) {
            if (!plane_ready) {
                plane = screen_plane(pv, geometric_normal(depth_tex, pos.xy, pv, n_view));
                plane_ready = true;
            }
            sun_contact = contact_shadow(pv, n_view, plane, dir_to_view(l), lighting.sun_bias.z, pos.xy, 53.0);
            shadow = min(shadow, sun_contact);
        }
        if (light.color.w > 0.5) {
            sun_visibility = shadow;
        }
        direct = direct + brdf_cos(n, v, l, base, roughness, metallic) * light.color.rgb * shadow;
    }
    let froxel = froxels[froxel_of(pos.xy, d)];
    let count = min(froxel.y, lighting.grid.w);
    for (var i = 0u; i < count; i = i + 1u) {
        let slot = froxel_lights[froxel.x + i];
        let light = lights[slot];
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
        if (light.dir_kind.w > 0.5) {
            let a = clamp(dot(-l, light.dir_kind.xyz) * light.cone.y + light.cone.z, 0.0, 1.0);
            attenuation = attenuation * a * a;
        }
        if (attenuation <= 0.0) {
            continue;
        }
        var shadow = local_shadow(slot, p, n, l, dist, phi);
        let mapped = slot < arrayLength(&shadow_slots) && shadow_slots[min(slot, arrayLength(&shadow_slots) - 1u)] != 0u;
        if ((flags & FLAG_LOCAL_CONTACT) != 0u && light.cone.w > 0.5 && mapped && shadow > 0.0 && dot(n, l) > 0.0) {
            let len = min(lighting.sun_bias.z, 0.95 * dist);
            if (!plane_ready) {
                plane = screen_plane(pv, geometric_normal(depth_tex, pos.xy, pv, n_view));
                plane_ready = true;
            }
            shadow = min(shadow, contact_shadow(pv, n_view, plane, dir_to_view(l), len, pos.xy, 59.0 + f32(i)));
        }
        direct = direct + brdf_cos(n, v, l, base, roughness, metallic) * light.color.rgb * (attenuation * shadow);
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
    let nv = max(dot(n, v), 1e-4);
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let diffuse_indirect = irradiance * base * (1.0 - metallic) / PI * ao;
    let r = reflect(-v, n);
    let spec_occlusion = clamp(pow(nv + ao, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao, 0.0, 1.0);
    var spec_radiance = ambient_radiance(p, r);
    if ((flags & FLAG_SSR) != 0u && roughness < lighting.frame.z) {
        spec_radiance = textureLoad(reflections_tex, pixel, 0).rgb;
    }
    let specular_indirect = spec_radiance * env_brdf(f0, roughness, nv) * spec_occlusion;
    let emissive = textureLoad(emissive_tex, pixel, 0).rgb;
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
        default: {}
    }
    return vec4<f32>(color, 1.0);
}
"#;
