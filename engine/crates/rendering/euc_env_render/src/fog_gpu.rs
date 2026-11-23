//! The volumetric fog's GPU passes (ENV-05): `env.fog_light` lights the medium at every
//! froxel's centre into the view's lit-media volume, `env.fog_integrate` marches each column
//! front to back into the integrated volume, and `env.fog_apply` lays that over the lit HDR.
//! [`crate::fog`] holds the CPU twin of each.
//!
//! The light pass reads the renderer's forward-lighting contract at group 2 bindings 2..=9,
//! as a translucent surface does: the directional lights (the first through lighting's
//! cascades), the local lights in lighting's froxel at the point, and the probes or the sky.
//! It owns only groups 1 and 2, the shape of a materials `VolumeStage` (ENV-15).

use euc_math::{Vec3, WorldPos};
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{forward_light_layout_entries, PrepareContext, RenderError};
use euc_rhi::{
    AddressMode, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType,
    BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePipelineDesc, Device,
    FilterMode, Format, GraphicsPipelineDesc, PipelineDesc, PipelineHandle, Sampler, SamplerDesc,
    ShaderStages, StorageAccess, Texture, TextureDesc, TextureDimension, TextureUsage,
    ViewDimension,
};

use crate::fog::{FogMedia, FogShape, FogVolume, FroxelGrid, FOG_NOISE_PERIOD, MAX_FOG_VOLUMES};

const TEXTURE_3D: BindingType = BindingType::SampledTexture {
    sample: euc_rhi::SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

/// The lit-media and integrated volumes' format.
pub const FOG_FORMAT: Format = Format::Rgba16Float;
/// Bytes of the per-view fog uniform.
pub(crate) const FOG_UNIFORM_BYTES: u64 = 128;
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

const FOG_LIGHT_WGSL: &str = r#"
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

@group(1) @binding(0) var<uniform> fog: FogUniform;
@group(1) @binding(1) var<storage, read> fog_volumes: array<FogVolumeRecord>;
@group(1) @binding(2) var lit_out: texture_storage_3d<rgba16float, write>;
@group(1) @binding(3) var occlusion_tex: texture_2d<f32>;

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
        let v = fog_volumes[i];
        let local = p - v.centre.xyz;
        var inside = 0.0;
        if (v.centre.w < 0.5) {
            let d = v.extent.xyz - abs(local);
            inside = min(d.x, min(d.y, d.z));
        } else {
            inside = v.extent.x - length(local);
        }
        if (inside <= 0.0) {
            continue;
        }
        var w = 1.0;
        if (v.extent.w > 0.0) {
            w = min(inside / v.extent.w, 1.0);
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
    let pixel = fog_tile_pixel(id.x, id.y);
    let ray = fog_ray(pixel);
    // A froxel before the near plane is sampled on it: nothing nearer is drawn or shadowed.
    let depth = max(fog_slice_depth(f32(id.z) + 0.5), fog.view.x);
    let p = u_view.camera_pos.xyz + ray.xyz * (depth / ray.w);
    let to_eye = -ray.xyz;
    var m = fog_medium(p);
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
    textureStore(lit_out, vec3<i32>(id), vec4<f32>(scattering, m.density));
}
"#;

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

const FOG_APPLY_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;
@group(1) @binding(1) var<uniform> fog: FogUniform;
@group(1) @binding(2) var integrated_tex: texture_3d<f32>;
@group(1) @binding(3) var fog_samp: sampler;

// In-scattered light (rgb) and transmittance (a) from the eye to a view depth.
fn fog_at(px: vec2<f32>, view_depth: f32) -> vec4<f32> {
    let s = fog_slice_of(min(view_depth, fog.frame.x));
    let n = f32(fog.grid.z);
    let u = px / (vec2<f32>(fog.grid.xy) * fog.frame.y);
    let v = textureSampleLevel(integrated_tex, fog_samp, vec3<f32>(u, max(s - 0.5, 0.5) / n), 0.0);
    // Inside the first slice the fog fades to nothing at the eye.
    let k = clamp(s, 0.0, 1.0);
    return vec4<f32>(v.rgb * k, 1.0 - k * (1.0 - v.a));
}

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
    let f = fog_at(pos.xy, view_depth);
    if (fog.frame.w > 1.5) {
        return vec4<f32>(f.rgb, 1.0);
    }
    if (fog.frame.w > 0.5) {
        let a = 1.0 - f.a;
        return vec4<f32>(a, a, a, 1.0);
    }
    // Premultiplied: the fog's light over what of the scene gets through.
    return vec4<f32>(f.rgb, 1.0 - f.a);
}
"#;

/// The fog's pipelines and shared buffers.
pub(crate) struct FogGpu {
    /// One texel of 1, bound when no cloud shadow falls.
    pub no_occlusion: Texture,
    pub light_pipeline: PipelineHandle,
    pub light_layout: BindGroupLayout,
    pub forward_layout: BindGroupLayout,
    pub integrate_pipeline: PipelineHandle,
    pub integrate_layout: BindGroupLayout,
    pub apply_pipeline: PipelineHandle,
    pub apply_layout: BindGroupLayout,
    /// [`MAX_FOG_VOLUMES`] records, relative to the scene origin.
    pub volumes: Buffer,
    pub sampler: Sampler,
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
        let light_layout = layout(
            "env.fog_light",
            comp,
            &[
                BindingType::UniformBuffer,
                BindingType::STORAGE_READ,
                storage,
                BindingType::TEXTURE_2D_UNFILTERED,
            ],
        )?;
        let forward_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "env.fog_forward",
            forward_light_layout_entries(comp),
        ))?;
        let compute = |label: &str, source: &str, entry: &str, layouts: Vec<BindGroupLayout>| {
            ready_pipeline(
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
            &format!("{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{consts}{FOG_COMMON_WGSL}{FOG_LIGHT_WGSL}"),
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
                TEXTURE_3D,
                BindingType::Sampler(euc_rhi::SamplerKind::Filtering),
            ],
        )?;
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{FOG_COMMON_WGSL}{FOG_APPLY_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new("env.fog_apply", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_fog_apply"));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, apply_layout];
        let apply_pipeline = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let volumes = device.create_buffer(&BufferDesc::new(
            "env.fog_volumes",
            VOLUME_BYTES * MAX_FOG_VOLUMES as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?;
        let sampler = device.create_sampler(&SamplerDesc {
            label: "env.fog".into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address: AddressMode::ClampToEdge,
            anisotropy: 1,
            compare: None,
        })?;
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
        Ok(Self {
            no_occlusion,
            light_pipeline,
            light_layout,
            forward_layout,
            integrate_pipeline,
            integrate_layout,
            apply_pipeline,
            apply_layout,
            volumes,
            sampler,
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
