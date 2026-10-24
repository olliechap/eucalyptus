//! The material shader templates and the pipelines a material needs.
//!
//! Every material module is the renderer's preludes ([`euc_renderer::shaders::VIEW_WGSL`] and
//! [`euc_renderer::shaders::SCENE_WGSL`]), [`MATERIAL_COMMON_WGSL`], one variant's template, the
//! generated `evaluate_material` and the variant's entries. The raster variant adds
//! [`MATERIAL_RASTER_WGSL`]: groups 0 to 2 are the renderer's (view, scene, visible list), so its
//! pipelines draw through the renderer's indirect scene draws. The resolve variant (MAT-03) adds
//! the renderer's visibility-buffer preludes and [`MATERIAL_RESOLVE_WGSL`]: group 2 is the
//! visibility buffer and its pipeline draws a material bin's tiles. Group 3 is the material
//! instance in both: its parameter block, the default sampler, then its textures and samplers.
//!
//! Permutations: the vertex path (static or skinned) picks the vertex entry, the domain picks
//! the fragment entry (G-buffer, alpha-tested G-buffer, or forward), and static switches give
//! separate modules. `TWO_SIDED` is pipeline state (no culling). Masked modules also have an
//! alpha-tested shadow depth entry, drawn into lighting's shadow maps (MAT-01); it is a second
//! pipeline of the same module, not another permutation. A Surface module's resolve variant is
//! a separate module of the same graph.

use euc_rhi::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, BlendMode, ColorTarget,
    CompareFunction, CullMode, DepthState, Format, RasterState, SamplerKind, ShaderStageRef,
    ShaderStages, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::compile::{
    CompiledGraph, FS_FORWARD, FS_GBUFFER, FS_RESOLVE, FS_SHADOW, VS_SKINNED, VS_STATIC, VS_TILE,
};
use crate::graph::MaterialDomain;
use crate::params::ParameterLayout;
use crate::pso::{PipelineSpec, PsoRecord};

/// Surface helpers and the G-buffer encoding both variants of a material module share (MAT-03).
/// It holds no implicit derivative and no implicit-derivative sample: each variant supplies the
/// surface's one-pixel differences in [`SurfaceContext`]'s `*_dx` and `*_dy` fields.
pub const MATERIAL_COMMON_WGSL: &str = r#"
struct SurfaceContext {
    uv: vec2<f32>,
    // The second UV set; a copy of the first on meshes without one.
    uv1: vec2<f32>,
    world_position: vec3<f32>,
    // Unit world normal, facing the viewer on two-sided back faces.
    normal: vec3<f32>,
    // Unit vector from the surface to the camera.
    view_dir: vec3<f32>,
    time: f32,
    // One-pixel differences along x and y: the hardware's screen derivatives in the raster
    // variant, analytic in the resolve variant.
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    uv1_dx: vec2<f32>,
    uv1_dy: vec2<f32>,
    world_dx: vec3<f32>,
    world_dy: vec3<f32>,
};

struct MaterialOutput {
    base_color: vec3<f32>,
    // Tangent space; (0, 0, 1) is the surface normal.
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    emissive: vec3<f32>,
    opacity: f32,
    opacity_mask: f32,
    alpha_cutoff: f32,
    // Material ambient occlusion, 1 for none. Lighting multiplies it with screen-space AO.
    occlusion: f32,
};

// What the G-buffer encoding needs beyond the material: the instance's slot and LOD, this and
// last frame's clip positions, the world tangent (zero when the mesh has none) and the facing.
struct MatPixel {
    ids: vec2<u32>,
    cur_clip: vec4<f32>,
    prev_clip: vec4<f32>,
    tangent: vec4<f32>,
    front: bool,
};

fn mat_unpack_normal(texel: vec3<f32>, strength: f32) -> vec3<f32> {
    let t = texel * 2.0 - 1.0;
    return normalize(vec3<f32>(t.xy * strength, max(t.z, 1e-4)));
}

// Two-channel (BC5) maps: z is rebuilt from x and y.
fn mat_unpack_normal_rg(texel: vec2<f32>, strength: f32) -> vec3<f32> {
    let xy = texel * 2.0 - 1.0;
    let z = sqrt(max(1.0 - dot(xy, xy), 1e-4));
    return normalize(vec3<f32>(xy * strength, z));
}

// Tangent-space normal to world space. With a stored tangent (xyz, bitangent sign in w) the
// frame is the mesh's: the bitangent is `cross(n, t) * w`, glTF's convention, so +Y in the map
// points where V decreases. Without one the frame comes from the surface's screen differences
// (Schuler's cotangent frame), with the same convention. Back faces of two-sided surfaces flip
// the frame.
fn mat_perturb_normal(s: SurfaceContext, tangent: vec4<f32>, front: bool, tangent_normal: vec3<f32>) -> vec3<f32> {
    let n = s.normal;
    let along = tangent.xyz - n * dot(n, tangent.xyz);
    if (dot(along, along) > 1e-12 && tangent.w != 0.0) {
        var t = normalize(along);
        let b = cross(n, t) * select(-1.0, 1.0, tangent.w >= 0.0);
        if (!front) {
            t = -t;
        }
        return normalize(t * tangent_normal.x + b * tangent_normal.y + n * tangent_normal.z);
    }
    let dp1 = s.world_dx;
    let dp2 = s.world_dy;
    let duv1 = s.uv_dx;
    let duv2 = s.uv_dy;
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    // The gradients of U and V scaled by `dot(n, cross(dp1, dp2))`, which is negative for a
    // surface facing the camera because framebuffer Y runs down.
    var t = dp2perp * duv1.x + dp1perp * duv2.x;
    var b = dp2perp * duv1.y + dp1perp * duv2.y;
    let len2 = max(dot(t, t), dot(b, b));
    if (len2 < 1e-20) {
        return n;
    }
    var scale = inverseSqrt(len2);
    if (dot(n, cross(dp1, dp2)) < 0.0) {
        scale = -scale;
    }
    if (!front) {
        scale = -scale;
    }
    // `b` points where V increases; the map's +Y is the other way.
    return normalize(t * scale * tangent_normal.x - b * scale * tangent_normal.y + n * tangent_normal.z);
}

fn mat_bin_color(bin: u32) -> vec3<f32> {
    var h = (bin + 1u) * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec3<f32>(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0 * 0.8 + 0.2;
}

struct MatGBufferOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

// The renderer's thin G-buffer layout (see euc_renderer::deferred).
fn mat_gbuffer(px: MatPixel, m: MaterialOutput, n: vec3<f32>) -> MatGBufferOut {
    // The instance's overrides: a tint on the base colour and added emission.
    let tint = instance_overrides[px.ids.x * 2u].rgb;
    let glow = instance_overrides[px.ids.x * 2u + 1u].rgb;
    var base = clamp(m.base_color * tint, vec3<f32>(0.0), vec3<f32>(1.0));
    var emissive = max(m.emissive + glow, vec3<f32>(0.0));
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        emissive = base;
    }
    var out: MatGBufferOut;
    var occlusion = clamp(m.occlusion, 0.0, 1.0);
    if ((u_mat.header.y & 1u) != 0u) {
        occlusion = 1.0;
    }
    // Alpha carries the material occlusion (euc_renderer::deferred's layout).
    out.albedo = vec4<f32>(base, occlusion);
    out.normal_material = vec4<f32>(oct_encode(n), clamp(m.roughness, 0.0, 1.0), clamp(m.metallic, 0.0, 1.0));
    out.emissive = vec4<f32>(emissive, 0.0);
    let cur = px.cur_clip.xy / px.cur_clip.w;
    let prev = px.prev_clip.xy / px.prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    out.ids = (px.ids.x + 1u) | (min(px.ids.y, 15u) << 28u);
    return out;
}
"#;

/// The raster variant: the renderer's visible list at group 2, the vertex entries the scene's
/// indirect draws run, and the fragment's surface from interpolated varyings.
pub const MATERIAL_RASTER_WGSL: &str = r#"
@group(2) @binding(0) var<storage, read> visible: array<u32>;

struct MatVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
    @location(4) world: vec3<f32>,
    @location(5) @interpolate(flat) ids: vec2<u32>,
    // World tangent and bitangent sign; zero when the mesh has none.
    @location(6) tangent: vec4<f32>,
    // The second UV set.
    @location(7) uv1: vec2<f32>,
};

fn mat_finish(entry: u32, world: vec3<f32>, prev_world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, uv1: vec2<f32>, tangent: vec4<f32>) -> MatVsOut {
    let slot = entry & SLOT_MASK;
    var out: MatVsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(prev_world, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.uv1 = uv1;
    out.tangent = tangent;
    out.world = world;
    out.ids = vec2<u32>(slot, entry >> 28u);
    // Instances of other materials: outside every view, dropped before raster.
    if (instance_info[slot].y != u_mat.header.x) {
        out.clip = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return out;
}

@vertex
fn vs_material_static(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) uv1: vec2<f32>,
) -> MatVsOut {
    let entry = visible[instance];
    let slot = entry & SLOT_MASK;
    return mat_finish(entry, instance_point(slot, position), prev_instance_point(slot, position), instance_normal(slot, normal), uv, uv1, instance_tangent(slot, tangent));
}

@vertex
fn vs_material_skinned(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) uv1: vec2<f32>,
    @location(6) tangent: vec4<f32>,
) -> MatVsOut {
    let entry = visible[instance];
    let slot = entry & SLOT_MASK;
    let base = instance_info[slot].w;
    var local = position;
    var prev_local = position;
    var local_normal = normal;
    var local_tangent = tangent;
    if (base != NO_SKIN) {
        local = skin_point(base, joints, weights, position, false);
        prev_local = skin_point(base, joints, weights, position, true);
        local_normal = skin_normal(base, joints, weights, normal);
        local_tangent = skin_tangent(base, joints, weights, tangent);
    }
    return mat_finish(entry, instance_point(slot, local), prev_instance_point(slot, prev_local), instance_normal(slot, local_normal), uv, uv1, instance_tangent(slot, local_tangent));
}

fn mat_surface(in: MatVsOut, front: bool) -> SurfaceContext {
    var s: SurfaceContext;
    var n = normalize(in.normal);
    if (!front) {
        n = -n;
    }
    s.uv = in.uv;
    s.uv1 = in.uv1;
    s.world_position = in.world;
    s.normal = n;
    if (u_view.camera_pos.w == 0.0) {
        s.view_dir = normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    } else {
        s.view_dir = normalize(u_view.camera_pos.xyz - in.world);
    }
    s.time = u_view.params.z;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = dpdx(in.uv1);
    s.uv1_dy = dpdy(in.uv1);
    s.world_dx = dpdx(in.world);
    s.world_dy = dpdy(in.world);
    return s;
}

fn mat_pixel(in: MatVsOut, front: bool) -> MatPixel {
    var px: MatPixel;
    px.ids = in.ids;
    px.cur_clip = in.cur_clip;
    px.prev_clip = in.prev_clip;
    px.tangent = in.tangent;
    px.front = front;
    return px;
}
"#;

/// The resolve variant (MAT-03): a vertex entry that draws a bin's 8 × 8 tiles, and the surface
/// rebuilt from the visibility buffer with analytic one-pixel differences. It follows
/// [`euc_renderer::shaders::VIS_FETCH_WGSL`] and [`euc_renderer::shaders::VIS_RESOLVE_WGSL`].
pub const MATERIAL_RESOLVE_WGSL: &str = r#"
@vertex
fn vs_material_tile(@builtin(vertex_index) corner: u32, @builtin(instance_index) tile: u32) -> @builtin(position) vec4<f32> {
    return vis_tile_corner(tile, corner);
}

struct MatResolved {
    ok: bool,
    px: MatPixel,
    s: SurfaceContext,
};

// The pixel's surface, when the visibility buffer holds a triangle of this material there.
fn mat_resolve(pos: vec4<f32>) -> MatResolved {
    var r: MatResolved;
    r.ok = false;
    let id = vis_id_at(vec2<i32>(pos.xy));
    if (id == 0u) {
        return r;
    }
    let ct = vis_decode(id);
    if (ct.x >= arrayLength(&vis_clusters)) {
        return r;
    }
    let c = vis_cluster(ct.x);
    // Another material's pixel.
    if (instance_info[c.slot].y != u_mat.header.x) {
        return r;
    }
    let tri = vis_triangle(c, ct.y);
    let v0 = vis_world_vertex(c.slot, c.source, tri.x);
    let v1 = vis_world_vertex(c.slot, c.source, tri.y);
    let v2 = vis_world_vertex(c.slot, c.source, tri.z);
    let c0 = u_view.view_proj * vec4<f32>(v0.world, 1.0);
    let c1 = u_view.view_proj * vec4<f32>(v1.world, 1.0);
    let c2 = u_view.view_proj * vec4<f32>(v2.world, 1.0);
    let bary = vis_barycentrics(c0, c1, c2, pos.xy);
    if (!bary.ok) {
        return r;
    }
    let b = bary.b;
    r.px.ids = vec2<u32>(c.slot, c.lod);
    r.px.cur_clip = vis_interp4(b, c0, c1, c2);
    r.px.prev_clip = vis_interp4(
        b,
        u_view.prev_view_proj * vec4<f32>(v0.prev_world, 1.0),
        u_view.prev_view_proj * vec4<f32>(v1.prev_world, 1.0),
        u_view.prev_view_proj * vec4<f32>(v2.prev_world, 1.0),
    );
    r.px.tangent = vis_interp4(b, v0.tangent, v1.tangent, v2.tangent);
    r.px.front = bary.front;
    var s: SurfaceContext;
    s.world_position = vis_interp3(b, v0.world, v1.world, v2.world);
    s.uv = vis_interp2(b, v0.uv, v1.uv, v2.uv);
    s.uv1 = vis_interp2(b, v0.uv1, v1.uv1, v2.uv1);
    // The weights' differences sum to zero, so an attribute's difference is theirs times it.
    s.world_dx = vis_interp3(bary.dx, v0.world, v1.world, v2.world);
    s.world_dy = vis_interp3(bary.dy, v0.world, v1.world, v2.world);
    s.uv_dx = vis_interp2(bary.dx, v0.uv, v1.uv, v2.uv);
    s.uv_dy = vis_interp2(bary.dy, v0.uv, v1.uv, v2.uv);
    s.uv1_dx = vis_interp2(bary.dx, v0.uv1, v1.uv1, v2.uv1);
    s.uv1_dy = vis_interp2(bary.dy, v0.uv1, v1.uv1, v2.uv1);
    var n = normalize(vis_interp3(b, v0.normal, v1.normal, v2.normal));
    if (!bary.front) {
        n = -n;
    }
    s.normal = n;
    if (u_view.camera_pos.w == 0.0) {
        s.view_dir = normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    } else {
        s.view_dir = normalize(u_view.camera_pos.xyz - s.world_position);
    }
    s.time = u_view.params.z;
    r.s = s;
    r.ok = true;
    return r;
}
"#;

/// The renderer's G-buffer formats, in colour-target order.
pub const GBUFFER_FORMATS: [Format; 5] = [
    Format::Rgba8UnormSrgb,
    Format::Rgba16Float,
    Format::Rgba16Float,
    Format::Rg16Float,
    Format::R32Uint,
];

/// Which pass a material pipeline draws in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaterialPass {
    /// The G-buffer, at `MaterialResolve`.
    GBuffer,
    /// Blended over `scene.hdr` (translucent; compiled, not drawn in v1).
    Forward,
    /// Alpha-tested depth into shadow maps (masked), with the renderer's shadow bias.
    Shadow,
}

/// Static or skinned meshes: the renderer's two draw bins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VertexPath {
    Static,
    Skinned,
}

impl VertexPath {
    pub const BOTH: [VertexPath; 2] = [VertexPath::Static, VertexPath::Skinned];

    pub fn entry(self) -> &'static str {
        match self {
            VertexPath::Static => VS_STATIC,
            VertexPath::Skinned => VS_SKINNED,
        }
    }
}

/// The renderer's group 0 layout (view uniforms), as `euc_renderer::Renderer` creates it.
pub fn view_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.view",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::ALL,
            BindingType::UniformBuffer,
        )],
    )
}

/// The renderer's group 1 layout (GPU scene), as `euc_renderer::GpuScene` creates it.
pub fn scene_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.scene",
        (0..9)
            .map(|b| BindGroupLayoutEntry::new(b, ShaderStages::ALL, BindingType::STORAGE_READ))
            .collect(),
    )
}

/// The renderer's group 2 layout (visible list), as `euc_renderer::ScenePipelines` creates it.
pub fn visible_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.visible",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::VERTEX,
            BindingType::STORAGE_READ,
        )],
    )
}

/// Group 3 for a parameter layout: the parameter block, the default sampler, textures, samplers.
pub fn material_layout_desc(layout: &ParameterLayout) -> BindGroupLayoutDesc {
    let fragment = ShaderStages::FRAGMENT;
    let mut entries = vec![
        BindGroupLayoutEntry::new(0, ShaderStages::VERTEX_FRAGMENT, BindingType::UniformBuffer),
        BindGroupLayoutEntry::new(1, fragment, BindingType::Sampler(SamplerKind::Filtering)),
    ];
    for i in 0..layout.textures {
        entries.push(BindGroupLayoutEntry::new(
            2 + i,
            fragment,
            BindingType::TEXTURE_2D,
        ));
    }
    for i in 0..layout.samplers {
        entries.push(BindGroupLayoutEntry::new(
            2 + layout.textures + i,
            fragment,
            BindingType::Sampler(SamplerKind::Filtering),
        ));
    }
    BindGroupLayoutDesc::new("materials.instance", entries)
}

/// The renderer's vertex layouts: position, normal, UV; static adds the tangent, skinned adds
/// joints and weights; both then have the second UV set, and skinned ends with its tangent.
pub fn vertex_layout(path: VertexPath) -> VertexBufferLayout {
    let attr = |location, format, offset| VertexAttribute {
        location,
        format,
        offset,
    };
    let mut attributes = vec![
        attr(0, VertexFormat::Float32x3, 0),
        attr(1, VertexFormat::Float32x3, 12),
        attr(2, VertexFormat::Float32x2, 24),
    ];
    match path {
        VertexPath::Static => attributes.push(attr(
            3,
            VertexFormat::Float32x4,
            euc_renderer::mesh::STATIC_TANGENT_OFFSET,
        )),
        VertexPath::Skinned => {
            attributes.push(attr(3, VertexFormat::Uint16x4, 32));
            attributes.push(attr(4, VertexFormat::Float32x4, 40));
        }
    }
    attributes.push(match path {
        VertexPath::Static => attr(
            4,
            VertexFormat::Float32x2,
            euc_renderer::mesh::STATIC_UV1_OFFSET,
        ),
        VertexPath::Skinned => attr(
            5,
            VertexFormat::Float32x2,
            euc_renderer::mesh::SKINNED_UV1_OFFSET,
        ),
    });
    if path == VertexPath::Skinned {
        attributes.push(attr(
            6,
            VertexFormat::Float32x4,
            euc_renderer::mesh::SKINNED_TANGENT_OFFSET,
        ));
    }
    VertexBufferLayout {
        stride: match path {
            VertexPath::Static => euc_renderer::mesh::STATIC_STRIDE,
            VertexPath::Skinned => euc_renderer::mesh::SKINNED_STRIDE,
        },
        step: VertexStepMode::Vertex,
        attributes,
    }
}

/// The renderer layouts a material pipeline shares (groups 0 to 2).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneLayouts {
    pub view: BindGroupLayoutDesc,
    pub scene: BindGroupLayoutDesc,
    pub visible: BindGroupLayoutDesc,
    /// Group 2 of resolve pipelines: the renderer's visibility buffer.
    pub vis: BindGroupLayoutDesc,
}

impl Default for SceneLayouts {
    fn default() -> Self {
        Self {
            view: view_layout_desc(),
            scene: scene_layout_desc(),
            visible: visible_layout_desc(),
            vis: euc_renderer::vis::vis_resolve_layout_desc(),
        }
    }
}

/// The resolve pipeline of one Surface module, labelled `materials.<label>.resolve`: the tile
/// vertex entry and the resolve fragment entry, no vertex buffers and no culling. It shares the
/// material pass's depth attachment without testing or writing it.
pub fn resolve_pipeline(label: &str, compiled: &CompiledGraph, scene: &SceneLayouts) -> PsoRecord {
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.resolve"),
        PipelineSpec::Graphics {
            vertex: stage(VS_TILE),
            fragment: Some(stage(FS_RESOLVE)),
            vertex_buffers: Vec::new(),
            raster: RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: Some(DepthState {
                format: Format::Depth32Float,
                write: false,
                compare: CompareFunction::Always,
                bias: 0,
                bias_slope_scale: 0.0,
            }),
            color_targets: GBUFFER_FORMATS
                .iter()
                .map(|f| ColorTarget::new(*f))
                .collect(),
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                scene.scene.clone(),
                scene.vis.clone(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The pipeline record for one material permutation, pass and vertex path.
pub fn material_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    pass: MaterialPass,
    path: VertexPath,
    two_sided: bool,
    scene: &SceneLayouts,
) -> PsoRecord {
    let (fragment, targets, depth) = match pass {
        MaterialPass::GBuffer => (
            FS_GBUFFER,
            GBUFFER_FORMATS
                .iter()
                .map(|f| ColorTarget::new(*f))
                .collect(),
            DepthState::reverse_z(Format::Depth32Float, true),
        ),
        MaterialPass::Forward => (
            FS_FORWARD,
            vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )],
            DepthState {
                format: Format::Depth32Float,
                write: false,
                compare: CompareFunction::GreaterEqual,
                bias: 0,
                bias_slope_scale: 0.0,
            },
        ),
        // Reverse-Z, so the renderer's shadow pipelines negate their bias the same way.
        MaterialPass::Shadow => (
            FS_SHADOW,
            Vec::new(),
            DepthState {
                bias: -euc_renderer::SHADOW_CONSTANT_BIAS,
                bias_slope_scale: -euc_renderer::SHADOW_SLOPE_BIAS,
                ..DepthState::reverse_z(Format::Depth32Float, true)
            },
        ),
    };
    let pass_name = match pass {
        MaterialPass::GBuffer => "gbuffer",
        MaterialPass::Forward => "forward",
        MaterialPass::Shadow => "shadow",
    };
    let path_name = match path {
        VertexPath::Static => "static",
        VertexPath::Skinned => "skinned",
    };
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.{pass_name}.{path_name}"),
        PipelineSpec::Graphics {
            vertex: stage(path.entry()),
            fragment: Some(stage(fragment)),
            vertex_buffers: vec![vertex_layout(path)],
            raster: RasterState {
                // Shadow casters draw both faces, as the renderer's shadow pipelines do.
                cull: if two_sided || pass == MaterialPass::Shadow {
                    CullMode::None
                } else {
                    CullMode::Back
                },
                ..RasterState::default()
            },
            depth: Some(depth),
            color_targets: targets,
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                scene.scene.clone(),
                scene.visible.clone(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The passes a domain draws in.
pub fn domain_passes(domain: MaterialDomain) -> &'static [MaterialPass] {
    match domain {
        MaterialDomain::Surface => &[MaterialPass::GBuffer],
        MaterialDomain::Masked => &[MaterialPass::GBuffer, MaterialPass::Shadow],
        MaterialDomain::Translucent => &[MaterialPass::Forward],
        _ => &[],
    }
}
