//! The volumetric fog's GPU passes (ENV-05): `env.fog_light` lights the medium at every
//! froxel's centre into the view's lit-media volume, `env.fog_integrate` marches each column
//! front to back into the integrated volume, and `env.fog_apply` lays that over the lit HDR.
//! [`crate::fog`] holds the CPU twin of each.
//!
//! The light pass reads the renderer's forward-lighting contract at group 2 bindings 2..=9,
//! as a translucent surface does: the directional lights (the first through lighting's
//! cascades), the local lights in lighting's froxel at the point, and the probes or the sky.
//! It owns only groups 1 and 2.
//!
//! With temporal fog on (ENV-17) the light pass samples each froxel at a point jittered inside
//! it, a Halton step a frame, reprojects the froxel's centre through last frame's camera into
//! the view's history (a 2D array, a layer a slice) and keeps [`FOG_HISTORY_WEIGHT`] of it,
//! unless the froxel left the grid or its extinction or light changed past
//! [`FOG_REJECT_RATIO`]. Off, the jitter is 0 and nothing is read or blended.
//!
//! Fog volumes that name a Volume-domain material (ENV-15) are evaluated first by the
//! `env_fog_inject` stage, a materials `VolumeStage`: one dispatch a volume, over the froxels it
//! can cover, adds the material's medium to the view's accumulator, which the light pass adds
//! to the froxel's own medium before it lights the sum.

use euc_math::{Vec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FORWARD_FOG_WGSL, FORWARD_LIGHT_WGSL, FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_fog_layout_entries, forward_light_layout_entries, PrepareContext, RenderError,
    MEDIA_FIXED_PER_M,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, BlendMode, Buffer,
    BufferDesc, BufferUsage, ColorTarget, ComputePipelineDesc, Device, Format,
    GraphicsPipelineDesc, PipelineDesc, PipelineHandle, ShaderStages, StorageAccess, Texture,
    TextureDesc, TextureDimension, TextureUsage, ViewDimension,
};

use euc_materials::VolumeStage;

use crate::fog::{
    FogMedia, FogShape, FogVolume, FroxelGrid, FOG_HISTORY_WEIGHT, FOG_NOISE_PERIOD,
    FOG_REJECT_FLOOR, FOG_REJECT_RATIO, MAX_FOG_VOLUMES,
};
use crate::fog_share::FOG_SHARE_WGSL;

const TEXTURE_3D: BindingType = BindingType::SampledTexture {
    sample: euc_rhi::SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

/// The lit-media and integrated volumes' format.
pub const FOG_FORMAT: Format = Format::Rgba16Float;
/// Bytes of the per-view fog uniform.
pub(crate) const FOG_UNIFORM_BYTES: u64 = 176;
/// Where the uniform's "history usable" word sits (ENV-17), set when the light pass records.
pub(crate) const FOG_HISTORY_FLAG_OFFSET: usize = 164;
/// Bytes a froxel of the material accumulator: two `vec4`s of halves packed in a `vec4<u32>`.
pub(crate) const MEDIA_ACC_BYTES: u64 = 16;
/// Bytes between the inject stage's per-volume targets.
pub(crate) const INJECT_TARGET_STRIDE: u64 = 256;
/// The name the fog's inject stage is registered under with the material runtime.
pub const FOG_INJECT_STAGE: &str = "env_fog_inject";
/// Bytes of one volume record.
const VOLUME_BYTES: u64 = 64;

const FOG_COMMON_WGSL: &str = r#"
struct FogUniform {
    // Froxels x, y, z; fog volumes in use.
    grid: vec4<u32>,
    // Far distance in metres, tile size in pixels, extinction cap per metre, debug view.
    frame: vec4<f32>,
    // Density per metre, base height relative to the scene origin, scale height, anisotropy.
    layer: vec4<f32>,
    // Albedo, noise share.
    albedo: vec4<f32>,
    // The scene origin's noise lattice coordinate, one over the noise cell.
    noise: vec4<f32>,
    // The view's near plane in metres; the cloud shadow on (1) or off; unused.
    view: vec4<f32>,
    // The cloud shadow map's centre relative to the scene origin (y is its plane), extent.
    occlusion_map: vec4<f32>,
    // The direction it was made along, its fade height.
    occlusion_dir: vec4<f32>,
    // Volumes whose medium comes from the material accumulator (a bit each, volumes 0 to 31
    // then 32 to 63); the accumulator on (1) or off; the media target (smoke, ENV-18) on (1)
    // or off.
    materials: vec4<u32>,
    // This frame's jitter in froxels (ENV-17; 0 with temporal fog off); unused.
    temporal: vec4<f32>,
    // Temporal fog on (1) or off; last frame's history usable (1); unused.
    temporal_flags: vec4<u32>,
};

const FOG_PI: f32 = 3.14159265;
const FOG_MIN_DENSITY: f32 = 1e-6;

fn fog_slice_depth(s: f32) -> f32 {
    let u = s / f32(fog.grid.z);
    return fog.frame.x * u * u;
}

fn fog_slice_of(view_depth: f32) -> f32 {
    return f32(fog.grid.z) * sqrt(max(view_depth, 0.0) / fog.frame.x);
}

// The render pixel at the centre of tile (x, y), kept inside the render.
fn fog_tile_pixel(x: u32, y: u32) -> vec2<f32> {
    let c = (vec2<f32>(f32(x), f32(y)) + vec2<f32>(0.5)) * fog.frame.y;
    return min(c, u_view.viewport.xy - vec2<f32>(0.5));
}

// The world direction through a render pixel, and its cosine to the view's axis.
fn fog_ray(px: vec2<f32>) -> vec4<f32> {
    let uv = px * u_view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = u_view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = u_view.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    let c = max(-(u_view.view_m * vec4<f32>(dir, 0.0)).z, 1e-4);
    return vec4<f32>(dir, c);
}
"#;

/// A fog volume's record and its weight at a point, shared by the light pass and the inject
/// stage.
const FOG_VOLUME_WGSL: &str = r#"
struct FogVolumeRecord {
    // Centre relative to the scene origin, shape (0 box, 1 sphere).
    centre: vec4<f32>,
    // Half extents (or the radius in x), falloff in metres.
    extent: vec4<f32>,
    // Albedo, extinction per metre.
    medium: vec4<f32>,
    // Emission per metre.
    emission: vec4<f32>,
};

// FogVolume::weight: 0 outside, ramping over the falloff inside.
fn fog_volume_weight(v: FogVolumeRecord, p: vec3<f32>) -> f32 {
    let local = p - v.centre.xyz;
    var inside = 0.0;
    if (v.centre.w < 0.5) {
        let d = v.extent.xyz - abs(local);
        inside = min(d.x, min(d.y, d.z));
    } else {
        inside = v.extent.x - length(local);
    }
    if (inside <= 0.0) {
        return 0.0;
    }
    if (v.extent.w > 0.0) {
        return min(inside / v.extent.w, 1.0);
    }
    return 1.0;
}

// Volume i takes its medium from the material accumulator.
fn fog_volume_from_material(i: u32) -> bool {
    if (fog.materials.z == 0u) {
        return false;
    }
    let bits = select(fog.materials.y, fog.materials.x, i < 32u);
    return ((bits >> (i % 32u)) & 1u) != 0u;
}

// The froxel's index in the accumulator.
fn fog_froxel_index(id: vec3<u32>) -> u32 {
    return (id.z * fog.grid.y + id.y) * fog.grid.x + id.x;
}

// Where the light pass samples froxel id: FroxelGrid::froxel_centre, relative to the scene
// origin, and the ray's direction.
struct FogFroxelPoint {
    p: vec3<f32>,
    depth: f32,
    ray: vec4<f32>,
    pixel: vec2<f32>,
};
// FroxelGrid::froxel_point: the centre moved `j` froxels across the tile and along the slice.
// At j = 0 every sum below adds an exact 0, so the point is the centre to the bit.
fn fog_froxel_point_at(id: vec3<u32>, j: vec3<f32>) -> FogFroxelPoint {
    var out: FogFroxelPoint;
    let c = (vec2<f32>(f32(id.x), f32(id.y)) + vec2<f32>(0.5) + j.xy) * fog.frame.y;
    out.pixel = min(c, u_view.viewport.xy - vec2<f32>(0.5));
    out.ray = fog_ray(out.pixel);
    // A froxel before the near plane is sampled on it: nothing nearer is drawn or shadowed.
    out.depth = max(fog_slice_depth(f32(id.z) + 0.5 + j.z), fog.view.x);
    out.p = u_view.camera_pos.xyz + out.ray.xyz * (out.depth / out.ray.w);
    return out;
}

// Where the light pass samples froxel id this frame: jittered with temporal fog on (ENV-17).
fn fog_froxel_point(id: vec3<u32>) -> FogFroxelPoint {
    return fog_froxel_point_at(id, fog.temporal.xyz);
}
"#;

const FOG_LIGHT_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> fog: FogUniform;
@group(1) @binding(1) var<storage, read> fog_volumes: array<FogVolumeRecord>;
@group(1) @binding(2) var lit_out: texture_storage_3d<rgba16float, write>;
@group(1) @binding(3) var occlusion_tex: texture_2d<f32>;
// The material volumes' medium per froxel (`fog.materials.z`): scattering colour times density
// and density, then emission, as packed halves.
@group(1) @binding(4) var<storage, read> fog_media_acc: array<vec4<u32>>;
// Last frame's lit volume and this frame's (ENV-17): a layer a slice.
@group(1) @binding(5) var history_tex: texture_2d_array<f32>;
@group(1) @binding(6) var history_out: texture_storage_2d_array<rgba16float, write>;
// The media target (ENV-18, `fog.materials.w`): what writers such as VFX's smoke added this
// frame, a froxel's extinction and scattering r, g, b per metre in fixed point.
@group(1) @binding(7) var<storage, read> fog_smoke: array<vec4<u32>>;

// Clip coordinates through last frame's camera to continuous froxel coordinates (centres on
// whole numbers), with w 1 inside the grid and 0 outside or behind the eye: the
// reprojection FroxelGrid::froxel_coord makes.
fn fog_reproject(clip: vec4<f32>) -> vec4<f32> {
    let w = clip.w;
    if (!(w > 1e-6)) {
        return vec4<f32>(0.0);
    }
    let tile = fog.frame.y;
    // Last frame's render size: the grid covers the allocation, and last frame's froxels are
    // those of its own rectangle (POST-18).
    let size = u_view.prev_viewport.xy;
    let px = (clip.x / w * 0.5 + 0.5) * size.x;
    let py = (0.5 - clip.y / w * 0.5) * size.y;
    let f = vec3<f32>(px / tile - 0.5, py / tile - 0.5, fog_slice_of(w) - 0.5);
    let drawn = min(vec2<f32>(fog.grid.xy), ceil(size / tile));
    let top = vec3<f32>(drawn, f32(fog.grid.z)) - vec3<f32>(0.5);
    if (any(f < vec3<f32>(-0.5)) || any(f > top)) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(f, 1.0);
}

// The history at continuous froxel coordinates, filtered trilinearly from eight loads.
fn fog_history_at(f: vec3<f32>) -> vec4<f32> {
    let top = vec3<f32>(fog.grid.xyz - vec3<u32>(1u));
    let c = clamp(f, vec3<f32>(0.0), top);
    let f0 = floor(c);
    let t = c - f0;
    let i0 = vec3<i32>(f0);
    let i1 = min(i0 + vec3<i32>(1), vec3<i32>(fog.grid.xyz - vec3<u32>(1u)));
    var out = vec4<f32>(0.0);
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<bool>((corner & 1u) != 0u, (corner & 2u) != 0u, (corner & 4u) != 0u);
        let i = select(i0, i1, o);
        let w3 = select(vec3<f32>(1.0) - t, t, o);
        out = out + w3.x * w3.y * w3.z * textureLoad(history_tex, i.xy, i.z, 0);
    }
    return out;
}

// fog::temporal_blend: the history's share unless the extinction or the light changed by more
// than FOG_REJECT_RATIO either way.
fn fog_similar(a: f32, b: f32, floor_value: f32) -> bool {
    let lo = max(min(a, b), floor_value);
    let hi = max(max(a, b), floor_value);
    return hi <= FOG_REJECT_RATIO * lo;
}
fn fog_temporal_blend(c: vec4<f32>, h: vec4<f32>) -> vec4<f32> {
    let lc = max(c.r, 0.0) + max(c.g, 0.0) + max(c.b, 0.0);
    let lh = max(h.r, 0.0) + max(h.g, 0.0) + max(h.b, 0.0);
    if (!fog_similar(max(c.a, 0.0), max(h.a, 0.0), FOG_MIN_DENSITY)
        || !fog_similar(lc, lh, FOG_REJECT_FLOOR)) {
        return c;
    }
    return c + (h - c) * FOG_HISTORY_WEIGHT;
}

// Lighting's sun_occlusion (euc_lighting::SunOcclusion::at) over the clouds' shadow map.
fn fog_cloud_shadow(p: vec3<f32>) -> f32 {
    if (fog.view.y < 0.5) {
        return 1.0;
    }
    let m = fog.occlusion_map;
    let l = fog.occlusion_dir;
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
    let upper = a + (b - a) * w.x;
    let v = upper + ((c + (d - c) * w.x) - upper) * w.y;
    let above = clamp((p.y - m.y) / l.w, 0.0, 1.0);
    return v + (1.0 - v) * above;
}

fn fog_hash(c: vec3<i32>) -> f32 {
    let m = FOG_NOISE_MASK;
    let u = vec3<u32>(bitcast<u32>(c.x) & m, bitcast<u32>(c.y) & m, bitcast<u32>(c.z) & m);
    var h = u.x * 0x8da6b343u + u.y * 0xd8163841u + u.z * 0xcb1ab31fu;
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

fn fog_value_noise(q: vec3<f32>) -> f32 {
    let f = floor(q);
    let t = q - f;
    let s = t * t * (vec3<f32>(3.0) - 2.0 * t);
    let i = vec3<i32>(f);
    var out = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let o = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let w3 = select(vec3<f32>(1.0) - s, s, o == vec3<i32>(1));
        out = out + w3.x * w3.y * w3.z * fog_hash(i + o);
    }
    return out;
}

struct FogMedium {
    density: f32,
    albedo: vec3<f32>,
    emission: vec3<f32>,
};

// The medium at p (relative to the scene origin): fog::medium_at.
fn fog_medium(p: vec3<f32>) -> FogMedium {
    var m: FogMedium;
    var density = 0.0;
    var scatter = vec3<f32>(0.0);
    if (fog.layer.x > 0.0) {
        let above = max(p.y - fog.layer.y, 0.0);
        var sigma = fog.layer.x * exp(-above / fog.layer.z);
        if (fog.albedo.w > 0.0) {
            let q = p * fog.noise.w + fog.noise.xyz;
            sigma = sigma * (1.0 + fog.albedo.w * (2.0 * fog_value_noise(q) - 1.0));
        }
        density = sigma;
        scatter = fog.albedo.rgb * sigma;
    }
    let count = min(fog.grid.w, arrayLength(&fog_volumes));
    for (var i = 0u; i < count; i = i + 1u) {
        if (fog_volume_from_material(i)) {
            continue;
        }
        let v = fog_volumes[i];
        let w = fog_volume_weight(v, p);
        if (w <= 0.0) {
            continue;
        }
        let sigma = v.medium.w * w;
        density = density + sigma;
        scatter = scatter + v.medium.rgb * sigma;
        m.emission = m.emission + v.emission.rgb * w;
    }
    m.density = density;
    if (density > FOG_MIN_DENSITY) {
        m.albedo = clamp(scatter / density, vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        m.albedo = fog.albedo.rgb;
    }
    return m;
}

fn fog_hg(cos_theta: f32, g: f32) -> f32 {
    let gg = clamp(g, -0.99, 0.99);
    let denom = max(1.0 + gg * gg - 2.0 * gg * clamp(cos_theta, -1.0, 1.0), 1e-6);
    return (1.0 - gg * gg) / (4.0 * FOG_PI * denom * sqrt(denom));
}

// The light a local light brings to p, with the unit direction toward it in w's place: the
// record's windowed attenuation as fwd_local has it, without a surface.
struct FogLocal {
    light: vec3<f32>,
    to_light: vec3<f32>,
};
fn fog_local(light: ForwardLocalLight, p: vec3<f32>) -> FogLocal {
    var out: FogLocal;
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
        out.light = light.color.rgb * (fwd_area_size(light, kind) * cos_l / d2) * window;
        out.to_light = l;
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
    out.light = light.color.rgb * attenuation;
    out.to_light = l;
    return out;
}

@compute @workgroup_size(4, 4, 4)
fn cs_fog_light(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id >= fog.grid.xyz)) {
        return;
    }
    let at = fog_froxel_point(id);
    let pixel = at.pixel;
    let ray = at.ray;
    let depth = at.depth;
    let p = at.p;
    let to_eye = -ray.xyz;
    var m = fog_medium(p);
    // The material volumes' medium, added as `fog::medium_at_with` adds it.
    if (fog.materials.z != 0u) {
        let packed = fog_media_acc[min(fog_froxel_index(id), arrayLength(&fog_media_acc) - 1u)];
        let a = vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y));
        let e = vec4<f32>(unpack2x16float(packed.z), unpack2x16float(packed.w));
        let scatter = m.albedo * m.density + a.rgb;
        m.density = m.density + a.w;
        if (m.density > FOG_MIN_DENSITY) {
            m.albedo = clamp(scatter / m.density, vec3<f32>(0.0), vec3<f32>(1.0));
        }
        m.emission = m.emission + e.rgb;
    }
    // The media target's medium (ENV-18), added as `fog::add_smoke` adds it.
    if (fog.materials.w != 0u) {
        let w = fog_smoke[min(fog_froxel_index(id), arrayLength(&fog_smoke) - 1u)];
        if (w.x != 0u) {
            let s = vec4<f32>(w) * (1.0 / FOG_MEDIA_FIXED_PER_M);
            let scatter = m.albedo * m.density + s.yzw;
            m.density = m.density + s.x;
            m.albedo = clamp(scatter / m.density, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    // The competitive cap scales the extinction; the albedo stays.
    m.density = min(m.density, fog.frame.z);
    let g = fog.layer.w;
    var light = vec3<f32>(0.0);
    let phi = fwd_ign(pixel, 3.0) * 2.0 * FOG_PI;
    let dirs = min(fwd_light.counts.x, 4u);
    for (var i = 0u; i < dirs; i = i + 1u) {
        let d = fwd_light.dirs[i];
        let travel = d.dir.xyz;
        var shadow = 1.0;
        if (i == 0u) {
            shadow = fwd_sun_shadow(p, -travel, -travel, depth, phi) * fog_cloud_shadow(p);
        }
        light = light + d.color.rgb * (shadow * fog_hg(dot(travel, to_eye), g));
    }
    if ((fwd_view_light.counts.y & FWD_LOCAL_LIGHTS) != 0u) {
        let cells = arrayLength(&fwd_froxels);
        let froxel = fwd_froxels[min(fwd_froxel(pixel, depth), cells - 1u)];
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
            let l = fog_local(fwd_lights[slot], p);
            light = light + l.light * fog_hg(dot(-l.to_light, to_eye), g);
        }
    }
    // Ambient: the probes' mean radiance where they cover the point, else the sky's.
    let sh = fwd_probe_sh(p);
    var ambient = 0.5 * (fwd_light.sky_up.rgb + fwd_light.sky_down.rgb);
    if (sh[0].w > 0.0) {
        ambient = max(sh[0].rgb * 0.282095, vec3<f32>(0.0));
    }
    let scattering = m.albedo * m.density * (light + ambient) + m.emission;
    var lit = vec4<f32>(scattering, m.density);
    if (fog.temporal_flags.x != 0u) {
        if (fog.temporal_flags.y != 0u) {
            // The froxel's centre, not its jittered point, so a still camera reads its own.
            let centre = fog_froxel_point_at(id, vec3<f32>(0.0));
            let f = fog_reproject(u_view.prev_view_proj * vec4<f32>(centre.p, 1.0));
            if (f.w > 0.5) {
                lit = fog_temporal_blend(lit, fog_history_at(f.xyz));
            }
        }
        textureStore(history_out, vec2<i32>(id.xy), i32(id.z), lit);
    }
    textureStore(lit_out, vec3<i32>(id), lit);
}
"#;

/// The inject stage's own WGSL after the shared parts: group 1 holds the fog's uniform, the
/// volume records and the accumulator; group 2 the dispatch's target. One invocation a froxel
/// of the target's range adds the material's medium there, weighted by the volume's falloff.
const FOG_INJECT_WGSL: &str = r#"
struct FogInjectTarget {
    // The range's first froxel and the volume's index.
    lo: vec4<u32>,
    // The range's end (exclusive).
    hi: vec4<u32>,
};
@group(1) @binding(0) var<uniform> fog: FogUniform;
@group(1) @binding(1) var<storage, read> fog_volumes: array<FogVolumeRecord>;
@group(1) @binding(2) var<storage, read_write> fog_media_acc: array<vec4<u32>>;
@group(2) @binding(0) var<uniform> fog_inject: FogInjectTarget;

@compute @workgroup_size(4, 4, 4)
fn cs_fog_inject(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = gid + fog_inject.lo.xyz;
    if (any(id >= fog_inject.hi.xyz) || any(id >= fog.grid.xyz)) {
        return;
    }
    let at = fog_froxel_point(id);
    let w = fog_volume_weight(fog_volumes[fog_inject.lo.w], at.p);
    if (w <= 0.0) {
        return;
    }
    // The material's medium at the point, clamped by mat_volume_medium, at the frame's time.
    let m = mat_volume_medium(at.p, u_view.params.z);
    let i = fog_froxel_index(id);
    let old = fog_media_acc[i];
    let a = vec4<f32>(unpack2x16float(old.x), unpack2x16float(old.y))
        + vec4<f32>(m.albedo * m.density * w, m.density * w);
    let e = vec4<f32>(unpack2x16float(old.z), unpack2x16float(old.w)).rgb + m.emission * w;
    fog_media_acc[i] = vec4<u32>(
        pack2x16float(a.xy),
        pack2x16float(a.zw),
        pack2x16float(e.xy),
        pack2x16float(vec2<f32>(e.z, 0.0)),
    );
}
"#;

/// The fog's inject stage for the material runtime (MAT-16's `VolumeStage`).
pub fn fog_inject_stage() -> VolumeStage {
    let comp = ShaderStages::COMPUTE;
    let consts = format!("const FOG_NOISE_MASK: u32 = {}u;\n", FOG_NOISE_PERIOD - 1);
    VolumeStage {
        name: FOG_INJECT_STAGE.into(),
        wgsl: format!("{consts}{FOG_COMMON_WGSL}{FOG_VOLUME_WGSL}{FOG_INJECT_WGSL}"),
        entry: "cs_fog_inject".into(),
        layout: BindGroupLayoutDesc::new(
            "env.fog_inject",
            vec![
                BindGroupLayoutEntry::new(0, comp, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(1, comp, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(2, comp, BindingType::STORAGE_RW),
            ],
        ),
        inputs_layout: BindGroupLayoutDesc::new(
            "env.fog_inject_target",
            vec![BindGroupLayoutEntry::new(
                0,
                comp,
                BindingType::UniformBuffer,
            )],
        ),
    }
}

/// One material volume's target: its froxel range and index, as `FogInjectTarget` reads it.
pub(crate) fn inject_target_bytes(index: u32, lo: [u32; 3], hi: [u32; 3]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (k, v) in [lo[0], lo[1], lo[2], index, hi[0], hi[1], hi[2], 0]
        .iter()
        .enumerate()
    {
        out[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

const FOG_INTEGRATE_WGSL: &str = r#"
@group(1) @binding(0) var<uniform> fog: FogUniform;
@group(1) @binding(1) var lit_tex: texture_3d<f32>;
@group(1) @binding(2) var integrated_out: texture_storage_3d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_fog_integrate(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= fog.grid.x || id.y >= fog.grid.y) {
        return;
    }
    let ray = fog_ray(fog_tile_pixel(id.x, id.y));
    var radiance = vec3<f32>(0.0);
    var transmittance = 1.0;
    for (var k = 0u; k < fog.grid.z; k = k + 1u) {
        let step = (fog_slice_depth(f32(k + 1u)) - fog_slice_depth(f32(k))) / ray.w;
        let m = textureLoad(lit_tex, vec3<i32>(vec3<u32>(id.xy, k)), 0);
        let sigma = max(m.a, 0.0);
        let t = exp(-sigma * step);
        var through = m.rgb * step;
        if (sigma > FOG_MIN_DENSITY) {
            through = (m.rgb - m.rgb * t) / sigma;
        }
        radiance = radiance + transmittance * through;
        transmittance = transmittance * t;
        textureStore(integrated_out, vec3<i32>(vec3<u32>(id.xy, k)), vec4<f32>(radiance, transmittance));
    }
}
"#;

// The integrated volume is read through the renderer's forward fog (group 2 bindings 10..=12,
// ENV-19), the one lookup translucent surfaces and particles make too.
const FOG_APPLY_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var<uniform> fog: FogUniform;
@group(1) @binding(2) var fog_share_tex: texture_2d<f32>;

@fragment
fn fs_fog_apply(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let depth = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    var view_depth = fog.frame.x;
    if (depth > 0.0) {
        let uv = pos.xy * u_view.viewport.zw;
        let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let w = u_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
        view_depth = -(u_view.view_m * vec4<f32>(w.xyz / w.w, 1.0)).z;
    }
    let f = fwd_fog_at(pos.xy, view_depth);
    if (fog.frame.w > 1.5) {
        return vec4<f32>(f.rgb, 1.0);
    }
    if (fog.frame.w > 0.5) {
        let a = 1.0 - f.a;
        return vec4<f32>(a, a, a, 1.0);
    }
    // Premultiplied: the fog's light over what of the scene gets through.
    let out = vec4<f32>(f.rgb, 1.0 - f.a);
    if (depth > 0.0) {
        return out * fog_share(vec2<i32>(pos.xy));
    }
    return out;
}
"#;

/// The fog's pipelines and shared buffers.
pub(crate) struct FogGpu {
    /// One texel of 1, bound when no cloud shadow falls.
    pub no_occlusion: Texture,
    /// Bound for the history's two halves while temporal fog is off (ENV-17).
    pub no_history: Texture,
    pub no_history_out: Texture,
    pub light_pipeline: PipelineHandle,
    pub light_layout: BindGroupLayout,
    /// The inject stage's group 1 and group 2, as the material runtime's pipelines expect.
    pub inject_layout: BindGroupLayout,
    pub inject_target_layout: BindGroupLayout,
    /// [`MAX_FOG_VOLUMES`] inject targets, [`INJECT_TARGET_STRIDE`] apart.
    pub inject_targets: Buffer,
    /// Bound in place of a view's accumulator while no material volume draws, and of its
    /// media target while it has none (ENV-18).
    pub no_media: Buffer,
    pub forward_layout: BindGroupLayout,
    pub integrate_pipeline: PipelineHandle,
    pub integrate_layout: BindGroupLayout,
    pub apply_pipeline: PipelineHandle,
    pub apply_layout: BindGroupLayout,
    /// The apply pass's group 2: the renderer's forward fog (ENV-19).
    pub apply_fog_layout: BindGroupLayout,
    /// [`MAX_FOG_VOLUMES`] records, relative to the scene origin.
    pub volumes: Buffer,
}

impl FogGpu {
    /// Frees its stand-ins and buffers (REND-55).
    pub(crate) fn destroy(self, device: &Device) {
        for texture in [self.no_occlusion, self.no_history, self.no_history_out] {
            device.destroy_texture(texture);
        }
        for buffer in [self.inject_targets, self.no_media, self.volumes] {
            device.destroy_buffer(buffer);
        }
    }
}

impl FogGpu {
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let device = ctx.device;
        let comp = ShaderStages::COMPUTE;
        let layout = |label: &str, stages: ShaderStages, types: &[BindingType]| {
            let entries = types
                .iter()
                .enumerate()
                .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
                .collect();
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
        };
        let storage = BindingType::StorageTexture {
            format: FOG_FORMAT,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D3,
        };
        let consts = format!("const FOG_NOISE_MASK: u32 = {}u;\n", FOG_NOISE_PERIOD - 1);
        let temporal_consts = format!(
            "const FOG_HISTORY_WEIGHT: f32 = {FOG_HISTORY_WEIGHT:?};\n\
             const FOG_REJECT_RATIO: f32 = {FOG_REJECT_RATIO:?};\n\
             const FOG_REJECT_FLOOR: f32 = {FOG_REJECT_FLOOR:?};\n\
             const FOG_MEDIA_FIXED_PER_M: f32 = {MEDIA_FIXED_PER_M:?};\n"
        );
        let history_read = BindingType::SampledTexture {
            sample: euc_rhi::SampleKind::Float { filterable: false },
            dimension: ViewDimension::D2Array,
            multisampled: false,
        };
        let history_write = BindingType::StorageTexture {
            format: FOG_FORMAT,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2Array,
        };
        let light_layout = layout(
            "env.fog_light",
            comp,
            &[
                BindingType::UniformBuffer,
                BindingType::STORAGE_READ,
                storage,
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::STORAGE_READ,
                history_read,
                history_write,
                BindingType::STORAGE_READ,
            ],
        )?;
        let stage = fog_inject_stage();
        let inject_layout = device.create_bind_group_layout(&stage.layout)?;
        let inject_target_layout = device.create_bind_group_layout(&stage.inputs_layout)?;
        let forward_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "env.fog_forward",
            forward_light_layout_entries(comp),
        ))?;
        let compute = |label: &str, source: &str, entry: &str, layouts: Vec<BindGroupLayout>| {
            create_pipeline(
                device,
                ctx.shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: label.to_string(),
                    shader: ctx.shaders.stage(source, entry),
                    layouts,
                    push_constant_bytes: 0,
                }),
            )
        };
        let light_pipeline = compute(
            "env.fog_light",
            &format!(
                "{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{consts}{temporal_consts}{FOG_COMMON_WGSL}\
                 {FOG_LIGHT_WGSL}{FOG_VOLUME_WGSL}"
            ),
            "cs_fog_light",
            vec![ctx.view_layout, light_layout, forward_layout],
        )?;
        let integrate_layout = layout(
            "env.fog_integrate",
            comp,
            &[BindingType::UniformBuffer, TEXTURE_3D, storage],
        )?;
        let integrate_pipeline = compute(
            "env.fog_integrate",
            &format!("{VIEW_WGSL}{FOG_COMMON_WGSL}{FOG_INTEGRATE_WGSL}"),
            "cs_fog_integrate",
            vec![ctx.view_layout, integrate_layout],
        )?;
        let apply_layout = layout(
            "env.fog_apply",
            ShaderStages::FRAGMENT,
            &[
                BindingType::DEPTH_2D,
                BindingType::UniformBuffer,
                BindingType::TEXTURE_2D_UNFILTERED,
            ],
        )?;
        let apply_fog_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "env.fog_apply.forward",
            forward_fog_layout_entries(ShaderStages::FRAGMENT),
        ))?;
        let source = format!(
            "{VIEW_WGSL}{FULLSCREEN_WGSL}{FOG_COMMON_WGSL}{FORWARD_FOG_WGSL}{FOG_SHARE_WGSL}{FOG_APPLY_WGSL}"
        );
        let mut desc =
            GraphicsPipelineDesc::new("env.fog_apply", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_fog_apply"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, apply_layout, apply_fog_layout];
        let apply_pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let volumes = device.create_buffer(&BufferDesc::new(
            "env.fog_volumes",
            VOLUME_BYTES * MAX_FOG_VOLUMES as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?;
        let no_occlusion = device.create_texture(&euc_rhi::TextureDesc::d2(
            "env.fog_no_cloud_shadow",
            1,
            1,
            Format::R32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(
            no_occlusion,
            &euc_rhi::TextureRegion::full(1, 1),
            &1.0f32.to_le_bytes(),
            None,
        )?;
        let inject_targets = device.create_buffer(&BufferDesc::new(
            "env.fog_inject_targets",
            INJECT_TARGET_STRIDE * MAX_FOG_VOLUMES as u64,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        // Bound in place of a view's history while temporal fog is off: two layers, so their
        // default views are 2D arrays.
        let history_dummy = |label: &str, usage: TextureUsage| {
            device.create_texture(&TextureDesc::d2(label, 1, 1, FOG_FORMAT, usage).with_layers(2))
        };
        let no_history = history_dummy("env.fog_no_history", TextureUsage::SAMPLED)?;
        let no_history_out = history_dummy("env.fog_no_history_out", TextureUsage::STORAGE)?;
        let no_media = device.create_buffer(&BufferDesc::new(
            "env.fog_no_media",
            MEDIA_ACC_BYTES,
            BufferUsage::STORAGE,
        ))?;
        Ok(Self {
            no_occlusion,
            no_history,
            no_history_out,
            light_pipeline,
            light_layout,
            inject_layout,
            inject_target_layout,
            inject_targets,
            no_media,
            forward_layout,
            integrate_pipeline,
            integrate_layout,
            apply_pipeline,
            apply_layout,
            apply_fog_layout,
            volumes,
        })
    }

    /// Writes the volumes relative to `origin`; returns how many the pass reads.
    pub fn write_volumes(
        &self,
        device: &Device,
        volumes: &[FogVolume],
        origin: WorldPos,
    ) -> Result<u32, RenderError> {
        let used = &volumes[..volumes.len().min(MAX_FOG_VOLUMES)];
        let mut words: Vec<f32> = Vec::with_capacity(used.len() * 16);
        for v in used {
            let c = v.centre.relative_to(origin);
            let (kind, extent) = match v.shape {
                FogShape::Box { half_extents } => (
                    0.0,
                    [
                        half_extents.x.abs(),
                        half_extents.y.abs(),
                        half_extents.z.abs(),
                    ],
                ),
                FogShape::Sphere { radius } => (1.0, [radius.abs(), 0.0, 0.0]),
            };
            let albedo = v.albedo.map(|a| a.clamp(0.0, 1.0));
            let emission = v.emission.map(|e| e.max(0.0));
            words.extend_from_slice(&[
                c.x,
                c.y,
                c.z,
                kind,
                extent[0],
                extent[1],
                extent[2],
                v.falloff_m.max(0.0),
                albedo[0],
                albedo[1],
                albedo[2],
                v.extinction_per_m.max(0.0),
                emission[0],
                emission[1],
                emission[2],
                0.0,
            ]);
        }
        if !words.is_empty() {
            let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
            device.write_buffer(self.volumes, 0, &bytes)?;
        }
        Ok(used.len() as u32)
    }
}

/// The per-view fog uniform's bytes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fog_uniform(
    grid: &FroxelGrid,
    volumes: u32,
    media: &FogMedia,
    origin: WorldPos,
    cap: f32,
    debug: f32,
    near_m: f32,
    occlusion: Option<&euc_lighting::SunOcclusion>,
    material_mask: Option<u64>,
    temporal: Option<[f32; 3]>,
    smoke: bool,
) -> Vec<u8> {
    let m = media.cleaned();
    let base = (m.base_y_m - origin.0.y) as f32;
    let q: Vec3 = m.noise_origin(origin);
    let mut out = Vec::with_capacity(FOG_UNIFORM_BYTES as usize);
    for u in [grid.size[0], grid.size[1], grid.size[2], volumes] {
        out.extend_from_slice(&u.to_le_bytes());
    }
    let floats = [
        grid.far_m,
        crate::fog::FOG_TILE_PX as f32,
        cap,
        debug,
        m.density,
        base,
        m.scale_height_m,
        m.anisotropy,
        m.albedo[0],
        m.albedo[1],
        m.albedo[2],
        m.noise,
        q.x,
        q.y,
        q.z,
        1.0 / m.noise_cell_m,
        near_m,
        if occlusion.is_some() { 1.0 } else { 0.0 },
        0.0,
        0.0,
    ];
    let occlusion_values = match occlusion {
        Some(o) => {
            let c = o.centre.relative_to(origin);
            [
                c.x,
                c.y,
                c.z,
                o.extent_m.max(1e-3),
                o.to_light.x,
                o.to_light.y.max(1e-3),
                o.to_light.z,
                o.fade_m.max(1e-3),
            ]
        }
        None => [0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
    };
    let floats: Vec<f32> = floats.into_iter().chain(occlusion_values).collect();
    for f in floats {
        out.extend_from_slice(&f.to_le_bytes());
    }
    let mask = material_mask.unwrap_or(0);
    for u in [
        mask as u32,
        (mask >> 32) as u32,
        u32::from(material_mask.is_some()),
        u32::from(smoke),
    ] {
        out.extend_from_slice(&u.to_le_bytes());
    }
    // The temporal block (ENV-17): the jitter, then the flags; history usable is set when the
    // light pass records ([`FOG_HISTORY_FLAG_OFFSET`]).
    let jitter = temporal.unwrap_or([0.0; 3]);
    for f in [jitter[0], jitter[1], jitter[2], 0.0] {
        out.extend_from_slice(&f.to_le_bytes());
    }
    for u in [u32::from(temporal.is_some()), 0, 0, 0] {
        out.extend_from_slice(&u.to_le_bytes());
    }
    debug_assert_eq!(out.len() as u64, FOG_UNIFORM_BYTES);
    out
}

/// A view's lit-media or integrated volume.
pub(crate) fn fog_texture(
    device: &Device,
    label: &str,
    grid: &FroxelGrid,
) -> Result<Texture, RenderError> {
    let mut desc = TextureDesc::d2(
        label,
        grid.size[0],
        grid.size[1],
        FOG_FORMAT,
        TextureUsage::SAMPLED | TextureUsage::STORAGE | TextureUsage::COPY_SRC,
    );
    desc.dimension = TextureDimension::D3;
    desc.extent = grid.size;
    Ok(device.create_texture(&desc)?)
}
