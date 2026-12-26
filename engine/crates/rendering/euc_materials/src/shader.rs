//! The material shader templates and the pipelines a material needs.
//!
//! Every material module is the renderer's preludes ([`euc_renderer::shaders::VIEW_WGSL`] and,
//! outside particles, [`euc_renderer::shaders::SCENE_WGSL`]), [`MATERIAL_COMMON_WGSL`], one
//! variant's template, the generated `evaluate_material` and the variant's entries. The surface
//! variants add [`MATERIAL_GBUFFER_WGSL`]. The raster variant adds [`MATERIAL_RASTER_WGSL`]:
//! groups 0 to 2 are the renderer's (view, scene, visible list), so its pipelines draw through
//! the renderer's indirect scene draws. The resolve variant (MAT-03) adds the renderer's
//! visibility-buffer preludes and [`MATERIAL_RESOLVE_WGSL`]: group 2 is the visibility buffer and
//! its pipeline draws a material bin's tiles. Decal modules (MAT-07) add [`DECAL_TEMPLATE_WGSL`]
//! and particle modules the renderer's forward lighting, [`FORWARD_WGSL`],
//! [`PARTICLE_VARYING_WGSL`] and [`PARTICLE_TEMPLATE_WGSL`]. Group 3 is the material
//! //! instance in both: its parameter block, the default sampler, then its textures and samplers.
//!
//! Permutations: the vertex path (static or skinned) picks the vertex entry, the domain picks
//! the fragment entry (G-buffer, alpha-tested G-buffer, or forward), and static switches give
//! separate modules. `TWO_SIDED` is pipeline state (no culling). Masked modules also have an
//! alpha-tested shadow depth entry, drawn into lighting's shadow maps (MAT-01); it is a second
//! pipeline of the same module, not another permutation. A Surface module's resolve variant is
//! a separate module of the same graph.

use euc_rhi::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, BlendMode, ColorTarget,
    CompareFunction, CullMode, DepthState, Format, FrontFace, RasterState, SamplerKind,
    ShaderStageRef, ShaderStages, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexStepMode,
};

use crate::compile::{
    CompiledGraph, FS_CARD, FS_DECAL, FS_FORWARD, FS_GBUFFER, FS_PARTICLE, FS_PARTICLE_LIT,
    FS_POST, FS_RESOLVE, FS_SHADOW, FS_UI, VS_CARD, VS_DECAL, VS_POST, VS_SKINNED, VS_STATIC,
    VS_TILE, VS_UI,
};
use crate::decal::decal_layout_desc;
use crate::foliage::{foliage_module, FoliagePass, FoliageStage, FS_FOLIAGE, FS_FOLIAGE_DEPTH};
use crate::graph::MaterialDomain;
use crate::material::{DecalChannels, ParticleLighting};
use crate::params::ParameterLayout;
use crate::particle::{
    particle_module, ParticleInputs, ParticleVertexStage, PARTICLE_PIXEL_SUFFIX,
};
use crate::post::{post_frame_layout_desc, post_inputs_layout_desc, POST_FORMAT};
use crate::pso::{PipelineSpec, PsoRecord};
use crate::terrain::{terrain_module, TerrainStage};
use crate::ui::{
    ui_depth_layout_desc, ui_globals_layout_desc, ui_instance_layout, ui_textures_layout_desc,
};
use crate::volume::{volume_module, VolumeStage};

/// The surface helpers every material module shares: the surface and output structs, normal
/// unpacking and perturbation, the view direction and the debug bin colour.
/// It holds no implicit derivative and no implicit-derivative sample: each variant supplies the
/// surface's one-pixel differences in `SurfaceContext`'s `*_dx` and `*_dy` fields.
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
    // The vertex colour: white outside particles.
    color: vec4<f32>,
    // The particle's data (age, random, and two free lanes): zero outside particles.
    particle: vec4<f32>,
    // One flipbook frame's size in atlas UV: (1, 1) outside particles and without a flipbook.
    frame_size: vec2<f32>,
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
    // Terrain domain: how high the layer stands at the point, 0 to 1.
    height: f32,
    // Volume domain: the medium's extinction per metre.
    density: f32,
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

// Whether back faces keep the mesh's normal (`MaterialInstance::keep_normal`): header.y bit 8.
fn mat_keeps_normal() -> bool {
    return (u_mat.header.y & 256u) != 0u;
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

// Unit vector from `world` to the camera; the view's forward axis for orthographic views.
fn mat_view_dir(world: vec3<f32>) -> vec3<f32> {
    if (u_view.camera_pos.w == 0.0) {
        return normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    }
    return normalize(u_view.camera_pos.xyz - world);
}
"#;

/// The G-buffer encoding both variants of a deferred-path module share (MAT-03): `MatPixel`,
/// `MatGBufferOut`, `mat_gbuffer`. Needs `SCENE_WGSL`.
pub const MATERIAL_GBUFFER_WGSL: &str = r#"
// What the G-buffer encoding needs beyond the material: the instance's slot and LOD, this and
// last frame's clip positions, the world tangent (zero when the mesh has none) and the facing.
struct MatPixel {
    ids: vec2<u32>,
    cur_clip: vec4<f32>,
    prev_clip: vec4<f32>,
    tangent: vec4<f32>,
    front: bool,
    // The mesh's vertex colour: rgb multiplies the base colour, alpha the occlusion.
    color: vec4<f32>,
};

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
    let tint = instance_tint(px.ids.x).rgb;
    let glow = instance_emission(px.ids.x);
    var base = clamp(m.base_color * tint * px.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    var emissive = max(m.emissive + glow, vec3<f32>(0.0));
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        emissive = base;
    }
    var out: MatGBufferOut;
    // Vertex alpha is baked ambient occlusion: like the material's, it darkens ambient light.
    var occlusion = clamp(m.occlusion * px.color.a, 0.0, 1.0);
    if ((u_mat.header.y & 1u) != 0u) {
        occlusion = 1.0;
    }
    // Alpha carries the material occlusion (euc_renderer::deferred's layout).
    out.albedo = vec4<f32>(base, occlusion);
    out.normal_material = vec4<f32>(oct_encode(n), clamp(m.roughness, 0.0, 1.0), clamp(m.metallic, 0.0, 1.0));
    // Alpha is the model word: 0 is the standard model, and a material that lets light through
    // has its own ready in the header.
    out.emissive = vec4<f32>(emissive, f32(u_mat.header.w));
    let cur = px.cur_clip.xy / px.cur_clip.w;
    let prev = px.prev_clip.xy / px.prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    // `ids.y` is the LOD, with a fading instance's share above it (GEOM-25).
    out.ids = (px.ids.x + 1u) | (min(px.ids.y & 0xffu, 15u) << 28u);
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
    // The vertex colour; white on skinned meshes.
    @location(8) color: vec4<f32>,
};

fn mat_finish(entry: u32, world: vec3<f32>, prev_world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, uv1: vec2<f32>, tangent: vec4<f32>, color: vec4<f32>) -> MatVsOut {
    let slot = draw_slot(entry);
    var out: MatVsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(prev_world, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.uv1 = uv1;
    out.tangent = tangent;
    out.color = color;
    out.world = world;
    // The LOD, and the impostor's share of a fading instance above it (GEOM-25).
    out.ids = vec2<u32>(slot, draw_lod(entry) | (draw_fade(entry) << 8u));
    // Instances of other materials: outside every view, dropped before raster.
    if (instance_material(slot) != u_mat.header.x) {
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
    @location(5) color: vec4<f32>,
) -> MatVsOut {
    let entry = visible[instance];
    let slot = draw_slot(entry);
    return mat_finish(entry, instance_point(slot, position), prev_instance_point(slot, position), instance_normal(slot, normal), uv, uv1, instance_tangent(slot, tangent), color);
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
    let slot = draw_slot(entry);
    let base = instance_palette(slot);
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
    return mat_finish(entry, instance_point(slot, local), prev_instance_point(slot, prev_local), instance_normal(slot, local_normal), uv, uv1, instance_tangent(slot, local_tangent), vec4<f32>(1.0));
}

fn mat_surface(in: MatVsOut, front: bool) -> SurfaceContext {
    var s: SurfaceContext;
    var n = normalize(in.normal);
    if (!front && !mat_keeps_normal()) {
        n = -n;
    }
    s.uv = in.uv;
    s.uv1 = in.uv1;
    s.world_position = in.world;
    s.normal = n;
    s.view_dir = mat_view_dir(in.world);
    s.color = in.color;
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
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
    // A fading instance's mesh leaves the impostor's pixels (GEOM-25).
    if (mesh_faded_out(in.clip.xy, in.ids.y >> 8u)) {
        discard;
    }
    // Close to the camera, or in the way of what it follows (REND-59).
    if (view_fades() && view_faded_out(in.clip, instance_flags(in.ids.x))) {
        discard;
    }
    var px: MatPixel;
    px.ids = in.ids;
    px.cur_clip = in.cur_clip;
    px.prev_clip = in.prev_clip;
    px.tangent = in.tangent;
    px.front = front || mat_keeps_normal();
    px.color = in.color;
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
    if (instance_material(c.slot) != u_mat.header.x) {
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
    // A mirrored instance's outer faces wind clockwise (REND-13).
    let front = bary.front != instance_mirrored(c.slot);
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
    r.px.front = front || mat_keeps_normal();
    r.px.color = vis_interp4(b, v0.color, v1.color, v2.color);
    var s: SurfaceContext;
    s.world_position = vis_interp3(b, v0.world, v1.world, v2.world);
    s.uv = vis_interp2(b, v0.uv, v1.uv, v2.uv);
    s.uv1 = vis_interp2(b, v0.uv1, v1.uv1, v2.uv1);
    // The weights' differences sum to zero, so an attribute's difference is theirs times it.
    // Taken at the 2 × 2 quad's top-left pixel on this triangle's plane (MAT-23): the coarse
    // derivative a raster takes for implicit samples, its helper lanes extrapolating the same
    // plane, so the LOD and the anisotropic footprint are the raster's for the whole quad.
    let quad = vis_barycentrics(c0, c1, c2, floor(pos.xy * 0.5) * 2.0 + vec2<f32>(0.5));
    var gx = bary.dx;
    var gy = bary.dy;
    if (quad.ok) {
        gx = quad.dx;
        gy = quad.dy;
    }
    s.world_dx = vis_interp3(gx, v0.world, v1.world, v2.world);
    s.world_dy = vis_interp3(gy, v0.world, v1.world, v2.world);
    s.uv_dx = vis_interp2(gx, v0.uv, v1.uv, v2.uv);
    s.uv_dy = vis_interp2(gy, v0.uv, v1.uv, v2.uv);
    s.uv1_dx = vis_interp2(gx, v0.uv1, v1.uv1, v2.uv1);
    s.uv1_dy = vis_interp2(gy, v0.uv1, v1.uv1, v2.uv1);
    var n = normalize(vis_interp3(b, v0.normal, v1.normal, v2.normal));
    if (!front && !mat_keeps_normal()) {
        n = -n;
    }
    s.normal = n;
    s.view_dir = mat_view_dir(s.world_position);
    s.color = r.px.color;
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    s.time = u_view.params.z;
    r.s = s;
    r.ok = true;
    return r;
}
"#;

/// The card-capture variant (LGT-43): the mesh drawn orthographically along one of lighting's
/// surface cards ([`euc_renderer::card_capture`]), the surface rebuilt in mesh space from its
/// varyings, and the graph's outputs written as the card's attributes. It follows
/// [`euc_renderer::card_capture::CARD_CAPTURE_WGSL`]. No view, scene or visible list: the
/// module's private `u_view` is zero and only its time would read it, which the card's uniform
/// replaces.
pub const MATERIAL_CARD_WGSL: &str = r#"
struct MatCardVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) mesh: vec3<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) uv1: vec2<f32>,
    @location(5) color: vec4<f32>,
};

struct MatCardOut {
    @location(0) base: vec4<f32>,
    @location(1) normal_depth: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) surface: vec4<f32>,
};

@vertex
fn vs_material_card(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) uv1: vec2<f32>,
    @location(5) color: vec4<f32>,
) -> MatCardVsOut {
    var out: MatCardVsOut;
    out.clip = u_card.mesh_to_clip * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.mesh = position;
    out.tangent = tangent;
    out.uv1 = uv1;
    out.color = color;
    return out;
}

// Whether the rasteriser's facing means the surface faces the card: the card's projection may
// mirror (`face.w` bit 1).
fn mat_card_facing(front: bool) -> bool {
    let flip = (u32(u_card.face.w) & 2u) != 0u;
    return front != flip;
}

fn mat_card_two_sided() -> bool {
    return (u32(u_card.face.w) & 1u) != 0u;
}

fn mat_card_surface(in: MatCardVsOut, facing: bool) -> SurfaceContext {
    var s: SurfaceContext;
    var n = normalize(in.normal);
    if (!facing && !mat_keeps_normal()) {
        n = -n;
    }
    s.uv = in.uv;
    s.uv1 = in.uv1;
    s.world_position = in.mesh;
    s.normal = n;
    s.view_dir = -u_card.look.xyz;
    s.color = in.color;
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    s.time = u_card.params.x;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = dpdx(in.uv1);
    s.uv1_dy = dpdy(in.uv1);
    s.world_dx = dpdx(in.mesh);
    s.world_dy = dpdy(in.mesh);
    return s;
}

fn mat_card_out(in: MatCardVsOut, m: MaterialOutput, n: vec3<f32>, facing: bool) -> MatCardOut {
    var out: MatCardOut;
    let base = clamp(m.base_color * in.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    out.base = vec4<f32>(base, 1.0);
    out.normal_depth = vec4<f32>(n, card_depth(in.mesh));
    out.emissive = vec4<f32>(max(m.emissive, vec3<f32>(0.0)), 0.0);
    let occlusion = clamp(m.occlusion * in.color.a, 0.0, 1.0);
    out.surface = vec4<f32>(clamp(m.roughness, 0.0, 1.0), clamp(m.metallic, 0.0, 1.0), occlusion, select(0.0, 1.0, facing || mat_card_two_sided()));
    return out;
}
"#;

/// The decal domain (MAT-07): group 2 holds the decal records, their draw order and the
/// G-buffer's depth, normal and ids. `vs_material_decal` draws the inside faces of each decal's
/// box; `fs_material_decal` rebuilds the surface point under the pixel, maps it into the box and
/// writes the material's channels premultiplied, for the pipeline's write masks to select.
pub const DECAL_TEMPLATE_WGSL: &str = r#"
struct DecalRecord {
    position_fade: vec4<f32>,
    rotation: vec4<f32>,
    size: vec4<f32>,
    angle: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> decal_records: array<DecalRecord>;
@group(2) @binding(1) var<storage, read> decal_order: array<u32>;
@group(2) @binding(2) var decal_depth: texture_depth_2d;
@group(2) @binding(3) var decal_normal: texture_2d<f32>;
@group(2) @binding(4) var decal_ids: texture_2d<u32>;

fn decal_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

struct DecalVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) record: u32,
};

// Corner c of the unit box is (c & 1, (c >> 1) & 1, (c >> 2) & 1) - 0.5. Triangles wind
// counter-clockwise seen from outside; the pipeline culls front faces, so the inside faces draw
// and a camera inside the box still sees it.
@vertex
fn vs_material_decal(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> DecalVsOut {
    var corners = array<u32, 36>(
        1u, 3u, 7u, 1u, 7u, 5u,   0u, 6u, 2u, 0u, 4u, 6u,
        2u, 6u, 7u, 2u, 7u, 3u,   0u, 1u, 5u, 0u, 5u, 4u,
        4u, 5u, 7u, 4u, 7u, 6u,   0u, 2u, 3u, 0u, 3u, 1u);
    let c = corners[vi];
    let corner = vec3<f32>(f32(c & 1u), f32((c >> 1u) & 1u), f32((c >> 2u) & 1u)) - vec3<f32>(0.5);
    let index = decal_order[ii];
    let r = decal_records[index];
    let world = r.position_fade.xyz + decal_rotate(r.rotation, corner * r.size.xyz);
    var out: DecalVsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.record = index;
    return out;
}

struct DecalOut {
    @location(0) albedo: vec4<f32>,
    @location(1) emissive: vec4<f32>,
    @location(2) normal: vec4<f32>,
    @location(3) surface: vec4<f32>,
};

@fragment
fn fs_material_decal(in: DecalVsOut) -> DecalOut {
    let px = vec2<i32>(in.clip.xy);
    // The render size: the depth may be allocated larger (POST-18).
    let size = u_view.viewport.xy;
    let d = textureLoad(decal_depth, px, 0);
    let ids = textureLoad(decal_ids, px, 0).x;
    let packed = textureLoad(decal_normal, px, 0);
    let r = decal_records[in.record];
    // World point at the pixel centre (in.clip.xy is the centre).
    let suv = in.clip.xy / size;
    let h = u_view.inv_view_proj * vec4<f32>(suv.x * 2.0 - 1.0, 1.0 - suv.y * 2.0, d, 1.0);
    let world = h.xyz / h.w;
    let inv = vec4<f32>(-r.rotation.xyz, r.rotation.w);
    let local = decal_rotate(inv, world - r.position_fade.xyz) / r.size.xyz;
    // The receiving instance and material.
    let slot = select(0u, (ids & SLOT_MASK) - 1u, ids != 0u);
    let info = instance_info(slot);
    let receiver = material_flags(info.y);
    let n_s = oct_decode(packed.xy);
    let axis = decal_rotate(r.rotation, vec3<f32>(0.0, 0.0, 1.0));
    let angle = clamp((dot(n_s, axis) - r.angle.y) / (r.angle.x - r.angle.y), 0.0, 1.0);

    var s: SurfaceContext;
    s.uv = vec2<f32>(local.x + 0.5, 0.5 - local.y);
    s.uv1 = s.uv;
    s.world_position = world;
    s.normal = n_s;
    s.view_dir = mat_view_dir(world);
    s.time = u_view.params.z;
    // The hardware differences of the box UV, coarse at depth edges.
    s.uv_dx = dpdx(s.uv);
    s.uv_dy = dpdy(s.uv);
    s.uv1_dx = s.uv_dx;
    s.uv1_dy = s.uv_dy;
    s.world_dx = dpdx(world);
    s.world_dy = dpdy(world);
    s.color = vec4<f32>(1.0);
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    // Evaluate before any discard, so texture sampling stays in uniform control flow.
    let m = evaluate_material(s);

    let a = clamp(m.opacity, 0.0, 1.0) * r.position_fade.w * angle;
    let keep = d > 0.0 && ids != 0u
        && all(abs(local) <= vec3<f32>(0.5))
        && (info.z & INSTANCE_NO_DECALS) == 0u
        && (receiver & MATERIAL_NO_DECALS) == 0u
        && a > 0.0;
    if (!keep) {
        discard;
    }
    var base = clamp(m.base_color, vec3<f32>(0.0), vec3<f32>(1.0));
    var emissive = max(m.emissive, vec3<f32>(0.0));
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        emissive = base;
    }
    // The decal's tangent-space normal onto the surface: U along the box's +X projected onto
    // the surface, V up along its +Y, so a flat map (0, 0, 1) keeps the surface normal.
    let x_axis = decal_rotate(r.rotation, vec3<f32>(1.0, 0.0, 0.0));
    var t = x_axis - n_s * dot(n_s, x_axis);
    if (dot(t, t) < 1e-8) {
        t = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(n_s.x) > 0.9);
        t = t - n_s * dot(n_s, t);
    }
    t = normalize(t);
    let b = cross(n_s, t);
    let n_d = normalize(t * m.normal.x + b * m.normal.y + n_s * m.normal.z);
    let na = select(a, 0.0, (receiver & MATERIAL_NO_DECAL_NORMALS) != 0u);
    var out: DecalOut;
    out.albedo = vec4<f32>(base * a, a);
    out.emissive = vec4<f32>(emissive * a, a);
    out.normal = vec4<f32>(n_d * na, na);
    out.surface = vec4<f32>(clamp(m.roughness, 0.0, 1.0) * a, clamp(m.metallic, 0.0, 1.0) * a, 0.0, a);
    return out;
}
"#;

/// The decal merge (MAT-07), a fullscreen pass and not a material module: it composites the
/// accumulated decal normals and roughness/metallic over a copy of `gbuffer.normal` and writes
/// it back, renormalising the octahedral normal. Halves no decal wrote pass through bit for bit.
/// Metallic blends only on standard-model pixels: on any other model `normal.w` is the model's
/// slot, which keeps its bits (CHAR-02). Needs `VIEW_WGSL`, `SCENE_WGSL` (for `oct_encode` and
/// `oct_decode`) and `GBUFFER_MODEL_WGSL`.
pub const DECAL_MERGE_WGSL: &str = r#"
@group(2) @binding(0) var merge_src: texture_2d<f32>;
@group(2) @binding(1) var merge_normal: texture_2d<f32>;
@group(2) @binding(2) var merge_surface: texture_2d<f32>;
@group(2) @binding(3) var merge_emissive: texture_2d<f32>;

@vertex
fn vs_decal_merge(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_decal_merge(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(p.xy);
    let src = textureLoad(merge_src, px, 0);
    let an = textureLoad(merge_normal, px, 0);
    let asf = textureLoad(merge_surface, px, 0);
    if (an.a <= 0.0 && asf.a <= 0.0) {
        discard;
    }
    // f16 -> f32 -> f16 is exact, so untouched halves keep their bits.
    var out = src;
    if (an.a > 0.0) {
        let n0 = oct_decode(src.xy);
        let v = n0 * (1.0 - an.a) + an.xyz;
        let n = select(n0, normalize(v), dot(v, v) > 1e-12);
        out = vec4<f32>(oct_encode(n), out.z, out.w);
    }
    if (asf.a > 0.0) {
        out.z = src.z * (1.0 - asf.a) + asf.x;
        if (gb_model_id(textureLoad(merge_emissive, px, 0)) == 0u) {
            out.w = src.w * (1.0 - asf.a) + asf.y;
        }
    }
    return out;
}
"#;

/// The forward helpers on group 2, binding 1 (the opaque scene depth), used by particle
/// modules. Translucent pipelines (REND-07) use the renderer's `translucent_layout_desc`, whose
/// binding 0 is the visible list and bindings 2..=9 the forward lighting (LGT-14); they do not
/// include this, and binding 1 stays the scene-depth slot for a later depth-fade node.
pub const FORWARD_WGSL: &str = r#"
@group(2) @binding(1) var fwd_scene_depth: texture_depth_2d;

fn fwd_view_depth(world: vec3<f32>) -> f32 {
    return -(u_view.view_m * vec4<f32>(world, 1.0)).z;
}

// View depth of the opaque scene at pixel px, or -1 for the sky (reverse-Z depth 0). The
// forward target and the depth have the same size.
fn fwd_scene_view_depth(px: vec2<i32>) -> f32 {
    let d = textureLoad(fwd_scene_depth, px, 0);
    if (d <= 0.0) {
        return -1.0;
    }
    // The render size: the depth may be allocated larger (POST-18).
    let uv = (vec2<f32>(px) + 0.5) * u_view.viewport.zw;
    let h = u_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return fwd_view_depth(h.xyz / h.w);
}

// 1 in front of the scene by soft_m or more, 0 behind it; a hard cut when soft_m is 0.
fn fwd_soft_fade(px: vec2<i32>, frag_view_depth: f32, soft_m: f32) -> f32 {
    let scene = fwd_scene_view_depth(px);
    if (scene < 0.0) {
        return 1.0;
    }
    let gap = scene - frag_view_depth;
    if (soft_m > 0.0) {
        return clamp(gap / soft_m, 0.0, 1.0);
    }
    return select(0.0, 1.0, gap >= 0.0);
}
"#;

/// The translucent domain's shading (REND-07), after the renderer's `FORWARD_LIGHT_WGSL` and
/// `TRANSLUCENT_WGSL`: the material and the instance's overrides into `translucent_shade`, with
/// the material's options in `u_mat.header.y`. The fragment's position and pixel let
/// `translucent_shade` take the renderer's forward lighting v2 (LGT-14).
pub const MATERIAL_FORWARD_WGSL: &str = r#"
// A translucent surface from the material and the instance's overrides (tint rgb on the base
// colour, tint alpha on the opacity, added emission). r.mat.debug_bins shades it unlit in
// its bin colour. `pixel` is the fragment's @builtin(position).xy.
fn mat_forward(px: MatPixel, s: SurfaceContext, m: MaterialOutput, n: vec3<f32>, pixel: vec2<f32>) -> vec4<f32> {
    let tint = instance_tint(px.ids.x);
    var t: TranslucentSurface;
    t.base_color = m.base_color * tint.rgb * px.color.rgb;
    t.opacity = m.opacity * tint.a;
    t.emissive = m.emissive + instance_emission(px.ids.x);
    t.roughness = m.roughness;
    t.metallic = m.metallic;
    t.normal = n;
    t.view_dir = s.view_dir;
    t.position = s.world_position;
    t.pixel = pixel;
    var options = u_mat.header.y;
    if ((options & 1u) != 0u) {
        t.base_color = mat_bin_color(u_mat.header.z);
        t.emissive = vec3<f32>(0.0);
        options = options & ~TRANSLUCENT_LIT;
    }
    // The fog between the eye and the surface (ENV-19).
    return fwd_fog_apply(translucent_shade(t, options), s.world_position, pixel);
}
"#;

/// What a caller's particle vertex stage returns (`ParticleVarying`, MAT-07). A stage's own
/// tools (VFX's overdraw view) include it without a material.
pub const PARTICLE_VARYING_WGSL: &str = r#"
// What a particle vertex stage returns. world is in the view's (origin-relative) space.
struct ParticleVarying {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
    // Lit materials multiply base colour by this; per vertex or per particle.
    @location(3) lighting: vec3<f32>,
    // x: soft_m, y: age (s), z: random [0, 1), w: frame blend [0, 1].
    @location(4) @interpolate(flat) misc: vec4<f32>,
    @location(5) normal: vec3<f32>,
    // The next flipbook frame's UV; equal to uv without a flipbook.
    @location(6) uv1: vec2<f32>,
    // One frame's size in atlas UV: (1/columns, 1/rows); (1, 1) without a flipbook.
    @location(7) @interpolate(flat) frame_size: vec2<f32>,
};
"#;

/// What a stage's pixel part returns (`ParticlePixelVarying`, VFX-17): `ParticleVarying`'s
/// fields at the same locations, then the tangent frame. Only the module of a
/// `ParticleLighting::LitPerPixel` material has it.
pub const PARTICLE_PIXEL_VARYING_WGSL: &str = r#"
// ParticleVarying's fields, then the tangent frame of a material lit at each pixel.
struct ParticlePixelVarying {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
    // Not read: the fragment lights the pixel.
    @location(3) lighting: vec3<f32>,
    // x: soft_m, y: age (s), z: random [0, 1), w: frame blend [0, 1].
    @location(4) @interpolate(flat) misc: vec4<f32>,
    @location(5) normal: vec3<f32>,
    @location(6) uv1: vec2<f32>,
    @location(7) @interpolate(flat) frame_size: vec2<f32>,
    // xyz: the world direction uv.x increases in. w: the sign that makes cross(normal, xyz) * w
    // point where uv.y decreases (mat_perturb_normal's convention).
    @location(8) tangent: vec4<f32>,
};
"#;

/// The particle domain (MAT-07): `fs_material_particle`, which shades a stage's
/// [`PARTICLE_VARYING_WGSL`] and returns premultiplied colour. Lighting and blend are bits of
/// the parameter block's header, not permutations. It never calls the forward lighting: a lit
/// stage entry lights each vertex (VFX-07), so an unlit pipeline binds the depth-only group 2.
/// `compile`'s `particle_pixel_entry` is this entry lit at the pixel (VFX-17); keep the two the
/// same.
pub const PARTICLE_TEMPLATE_WGSL: &str = r#"
// u_mat.header.y bit 1.
const PARTICLE_LIT: u32 = 2u;
// Bits 2..3: 0 alpha, 1 additive, 2 premultiplied.
const PARTICLE_BLEND_SHIFT: u32 = 2u;

@fragment
fn fs_material_particle(in: ParticleVarying) -> @location(0) vec4<f32> {
    var s: SurfaceContext;
    s.uv = in.uv;
    s.uv1 = in.uv1;
    s.world_position = in.world;
    s.normal = normalize(in.normal);
    s.view_dir = mat_view_dir(in.world);
    s.time = u_view.params.z;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = dpdx(in.uv1);
    s.uv1_dy = dpdy(in.uv1);
    s.world_dx = dpdx(in.world);
    s.world_dy = dpdy(in.world);
    s.color = in.color;
    s.particle = vec4<f32>(in.misc.y, in.misc.z, in.misc.w, 0.0);
    s.frame_size = in.frame_size;
    let m = evaluate_material(s);
    let fade = fwd_soft_fade(vec2<i32>(in.clip.xy), fwd_view_depth(in.world), in.misc.x);
    var base = max(m.base_color, vec3<f32>(0.0));
    var emissive = max(m.emissive, vec3<f32>(0.0));
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        emissive = vec3<f32>(0.0);
    }
    let lit = (u_mat.header.y & PARTICLE_LIT) != 0u;
    let rgb = base * select(vec3<f32>(1.0), max(in.lighting, vec3<f32>(0.0)), lit) + emissive;
    let a = clamp(m.opacity, 0.0, 1.0) * fade;
    let blend = (u_mat.header.y >> PARTICLE_BLEND_SHIFT) & 3u;
    var out = vec4<f32>(rgb * a, a);
    if (blend == 1u) {
        out = vec4<f32>(rgb * a, 0.0);
    } else if (blend == 2u) {
        out = vec4<f32>(rgb * fade, a);
    }
    // The fog between the eye and the sprite (ENV-19); additive sprites only dim (a = 0).
    return fwd_fog_apply(out, in.world, in.clip.xy);
}
"#;

/// The terrain domain's template (MAT-10). A Terrain material shades one layer of the ground at
/// one point (`evaluate_material(s, layer)`); the caller's [`crate::TerrainStage`] owns the
/// vertex and fragment entries, calls `mat_terrain_layer` for each layer with weight at the
/// point, adds each to a blend by its `mat_terrain_share`, and writes the result with
/// `mat_terrain_gbuffer`. The stage defines `terrain_layer_texel`, which reads a layer's maps.
/// [`crate::terrain::twin`] is this text on the CPU; keep the two the same.
pub const TERRAIN_TEMPLATE_WGSL: &str = r#"
// The maps `terrain_layer_texel(map, layer, uv, uv_dx, uv_dy)` reads; the stage defines it.
const TERRAIN_MAP_BASE_COLOR: u32 = 0u;
const TERRAIN_MAP_NORMAL: u32 = 1u;
const TERRAIN_MAP_SURFACE: u32 = 2u;

// How much a layer's blend contrast steepens its weight, and how much its height counts.
const TERRAIN_CONTRAST_POWER: f32 = 8.0;
const TERRAIN_HEIGHT_POWER: f32 = 16.0;
// The ground where no layer has any weight.
const TERRAIN_UNPAINTED_COLOR: vec3<f32> = vec3<f32>(0.35, 0.35, 0.35);
const TERRAIN_UNPAINTED_ROUGHNESS: f32 = 0.9;

// The layer `evaluate_material` shades.
struct MatTerrainLayer {
    // Its place in the world's layer table.
    index: u32,
    // Its painted weight at the point, 0 to 1.
    weight: f32,
    // The table's colour (linear) and roughness.
    color: vec3<f32>,
    roughness: f32,
    // The ground over the layer's tiling: one unit is one repeat of its maps.
    uv: vec2<f32>,
    // One-pixel differences of `uv` along x and y.
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
};

// One layer's surface, or a blend of them. The normal is in tangent space: +x east (world
// +X), +y towards world -Z, +z the ground's normal.
struct MatTerrainSurface {
    base_color: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    occlusion: f32,
    height: f32,
};

// The material's answer for one layer, each output kept in its range.
fn mat_terrain_layer(s: SurfaceContext, layer: MatTerrainLayer) -> MatTerrainSurface {
    let m = evaluate_material(s, layer);
    var out: MatTerrainSurface;
    out.base_color = clamp(m.base_color, vec3<f32>(0.0), vec3<f32>(1.0));
    out.normal = m.normal;
    out.roughness = clamp(m.roughness, 0.0, 1.0);
    out.metallic = clamp(m.metallic, 0.0, 1.0);
    out.occlusion = clamp(m.occlusion, 0.0, 1.0);
    out.height = clamp(m.height, 0.0, 1.0);
    return out;
}

// A layer's share of a blend. Without contrast it is the weight. With contrast the weight is
// raised to a power, so the layer holds back until its weight is high, and its height counts:
// where it stands above 0.5 it wins over its neighbours, and below it gives way.
fn mat_terrain_share(weight: f32, contrast: f32, height: f32) -> f32 {
    if (weight <= 0.0) {
        return 0.0;
    }
    return pow(weight, 1.0 + TERRAIN_CONTRAST_POWER * contrast)
        * exp2(TERRAIN_HEIGHT_POWER * contrast * (height - 0.5));
}

// A sum of layers by their shares; `total` is the shares' sum.
struct MatTerrainBlend {
    sum: MatTerrainSurface,
    total: f32,
};

fn mat_terrain_add(blend: ptr<function, MatTerrainBlend>, layer: MatTerrainSurface, share: f32) {
    (*blend).sum.base_color += layer.base_color * share;
    (*blend).sum.normal += layer.normal * share;
    (*blend).sum.roughness += layer.roughness * share;
    (*blend).sum.metallic += layer.metallic * share;
    (*blend).sum.occlusion += layer.occlusion * share;
    (*blend).sum.height += layer.height * share;
    (*blend).total += share;
}

// The blend's surface: the layers' average by share, or unpainted ground when nothing has a
// share.
fn mat_terrain_finish(blend: MatTerrainBlend) -> MatTerrainSurface {
    var out: MatTerrainSurface;
    if (blend.total <= 0.0) {
        out.base_color = TERRAIN_UNPAINTED_COLOR;
        out.normal = vec3<f32>(0.0, 0.0, 1.0);
        out.roughness = TERRAIN_UNPAINTED_ROUGHNESS;
        out.metallic = 0.0;
        out.occlusion = 1.0;
        out.height = 0.5;
        return out;
    }
    let inv = 1.0 / blend.total;
    out.base_color = blend.sum.base_color * inv;
    out.normal = blend.sum.normal * inv;
    out.roughness = blend.sum.roughness * inv;
    out.metallic = blend.sum.metallic * inv;
    out.occlusion = blend.sum.occlusion * inv;
    out.height = blend.sum.height * inv;
    return out;
}

// A tangent-space normal on ground whose unit normal is `n`, in world space. The tangent is
// world +X laid on the ground and the bitangent `cross(n, tangent)`, which points to world -Z
// on flat ground: a layer's maps lie with u east and v south (+Z), glTF's convention.
fn mat_terrain_normal(n: vec3<f32>, tangent_normal: vec3<f32>) -> vec3<f32> {
    let along = vec3<f32>(1.0, 0.0, 0.0) - n * n.x;
    let len2 = dot(along, along);
    if (len2 < 1e-12) {
        return n;
    }
    let t = along * inverseSqrt(len2);
    let b = cross(n, t);
    let v = t * tangent_normal.x + b * tangent_normal.y + n * tangent_normal.z;
    let v2 = dot(v, v);
    if (v2 < 1e-12) {
        return n;
    }
    return v * inverseSqrt(v2);
}

fn mat_terrain_oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

// The G-buffer's normal encoding (euc_renderer's `oct_encode`).
fn mat_terrain_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    return select(mat_terrain_oct_wrap(p), p, n.z >= 0.0);
}

struct MatTerrainOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

// The renderer's thin G-buffer layout (see euc_renderer::deferred) for a blended surface
// whose world normal is `n`. Terrain has no emission, the standard shading model, and no
// instance of the GPU scene: its id is 0.
fn mat_terrain_gbuffer(surface: MatTerrainSurface, n: vec3<f32>, cur_clip: vec4<f32>, prev_clip: vec4<f32>) -> MatTerrainOut {
    var base = surface.base_color;
    var occlusion = surface.occlusion;
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        occlusion = 1.0;
    }
    var out: MatTerrainOut;
    out.albedo = vec4<f32>(base, occlusion);
    out.normal_material = vec4<f32>(mat_terrain_oct_encode(n), surface.roughness, surface.metallic);
    out.emissive = vec4<f32>(0.0, 0.0, 0.0, gb_model_word(0u, 0u));
    let cur = cur_clip.xy / cur_clip.w;
    let prev = prev_clip.xy / prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    out.ids = 0u;
    return out;
}
"#;

/// The foliage domain's template (TERR-21): `FoliageVarying`, which a foliage stage's vertex
/// entries return, the surface built from it, and the G-buffer write. The module's fragment
/// entries (`fs_material_foliage`, `fs_material_foliage_depth`) are generated after
/// `evaluate_material`, since the normal they write depends on the graph. Needs
/// `euc_renderer::deferred::GBUFFER_MODEL_WGSL` for the model word.
pub const FOLIAGE_TEMPLATE_WGSL: &str = r#"
// What a foliage stage's vertex entries return. world is in the view's (origin-relative) space.
struct FoliageVarying {
    @builtin(position) clip: vec4<f32>,
    // Across the blade or card, 0 to 1, and from its tip (0) to its root (1).
    @location(0) uv: vec2<f32>,
    // The plant's colour from its stage: what `material.vertex_color` reads.
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
    // The front face's normal; it need not be unit.
    @location(3) normal: vec3<f32>,
    // This and last frame's clip positions, for the motion vector.
    @location(4) cur_clip: vec4<f32>,
    @location(5) prev_clip: vec4<f32>,
};

// The surface at a fragment. A back face mirrors the normal across the vertical, so a blade
// whose normal is bent up stays lit from above on both sides. The screen differences are taken
// here, before any branch.
fn mat_foliage_surface(in: FoliageVarying, front: bool) -> SurfaceContext {
    var n = normalize(in.normal);
    if (!front) {
        n = vec3<f32>(-n.x, n.y, -n.z);
    }
    var s: SurfaceContext;
    s.uv = in.uv;
    s.uv1 = in.uv;
    s.world_position = in.world;
    s.normal = n;
    s.view_dir = mat_view_dir(in.world);
    s.color = in.color;
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    s.time = u_view.params.z;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = s.uv_dx;
    s.uv1_dy = s.uv_dy;
    s.world_dx = dpdx(in.world);
    s.world_dy = dpdy(in.world);
    return s;
}

fn mat_foliage_oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

// The G-buffer's normal encoding (euc_renderer's `oct_encode`).
fn mat_foliage_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    return select(mat_foliage_oct_wrap(p), p, n.z >= 0.0);
}

struct MatFoliageOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

// The renderer's thin G-buffer layout (see euc_renderer::deferred) for a foliage surface whose
// world normal is `n`. Foliage is no instance of the GPU scene: its id is 0. `model` is the
// model word of the graph's shading model.
fn mat_foliage_gbuffer(m: MaterialOutput, n: vec3<f32>, cur_clip: vec4<f32>, prev_clip: vec4<f32>, model: f32) -> MatFoliageOut {
    var base = clamp(m.base_color, vec3<f32>(0.0), vec3<f32>(1.0));
    var emissive = max(m.emissive, vec3<f32>(0.0));
    var occlusion = clamp(m.occlusion, 0.0, 1.0);
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
        emissive = base;
        occlusion = 1.0;
    }
    var out: MatFoliageOut;
    out.albedo = vec4<f32>(base, occlusion);
    out.normal_material = vec4<f32>(mat_foliage_oct_encode(n), clamp(m.roughness, 0.0, 1.0), clamp(m.metallic, 0.0, 1.0));
    out.emissive = vec4<f32>(emissive, model);
    let cur = cur_clip.xy / cur_clip.w;
    let prev = prev_clip.xy / prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    out.ids = 0u;
    return out;
}
"#;

/// The post-process domain's template (MAT-17): one triangle over the target
/// (`vs_material_post`) and `fs_material_post`, which fills the surface from the view's colour
/// and depth, calls the material and blends its `emissive` over the scene by `opacity` and the
/// draw's weight. Group 1 is the inputs ([`crate::post::post_inputs_layout_desc`]), group 2 the
/// draw's block ([`crate::post::post_frame_layout_desc`]). [`crate::post::twin`] is this text on
/// the CPU; keep the two the same.
pub const POST_TEMPLATE_WGSL: &str = r#"
// The view's HDR colour (linear, before exposure and the grade), the opaque scene's depth
// (reverse-Z, 0 for the sky, at the render size) and a linear, clamped sampler.
@group(1) @binding(0) var post_color: texture_2d<f32>;
@group(1) @binding(1) var post_depth: texture_depth_2d;
@group(1) @binding(2) var post_sampler: sampler;

// This draw: x is the weight the view's stack gives the material, 0 to 1; yzw are reserved.
struct MatPostFrame {
    params: vec4<f32>,
};
@group(2) @binding(0) var<uniform> u_post: MatPostFrame;

// How far along the view the sky is, in metres.
const POST_SKY_DEPTH_M: f32 = 1000000.0;

struct MatPostVsOut {
    @builtin(position) clip: vec4<f32>,
    // The pixel's place on the target: 0 to 1, top left at 0.
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_material_post(@builtin(vertex_index) i: u32) -> MatPostVsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: MatPostVsOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// The target's size in pixels.
fn mat_post_size() -> vec2<f32> {
    return vec2<f32>(textureDimensions(post_color));
}

// The device depth at uv, from the nearest texel: the depth may be at a smaller render size.
fn mat_post_raw_depth(uv: vec2<f32>) -> f32 {
    // The render size: the depth may be allocated larger (POST-18).
    let size = vec2<i32>(u_view.viewport.xy);
    let px = clamp(vec2<i32>(floor(uv * vec2<f32>(size))), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(post_depth, px, 0);
}

fn mat_post_unproject(uv: vec2<f32>, raw: f32) -> vec3<f32> {
    let h = u_view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, raw, 1.0);
    return h.xyz / h.w;
}

fn mat_post_depth_of(world: vec3<f32>) -> f32 {
    return -(u_view.view_m * vec4<f32>(world, 1.0)).z;
}

// The point the depth puts at uv, in the view's world space. On the sky it is the point
// POST_SKY_DEPTH_M along the view through uv.
fn mat_post_point(uv: vec2<f32>, raw: f32) -> vec3<f32> {
    if (raw > 0.0) {
        return mat_post_unproject(uv, raw);
    }
    let near = mat_post_unproject(uv, 1.0);
    let dir = -mat_view_dir(near);
    let along = max(-(u_view.view_m * vec4<f32>(dir, 0.0)).z, 1e-6);
    return near + dir * ((POST_SKY_DEPTH_M - mat_post_depth_of(near)) / along);
}

// Metres along the view to the point at uv whose device depth is raw.
fn mat_post_view_depth(uv: vec2<f32>, raw: f32) -> f32 {
    if (raw <= 0.0) {
        return POST_SKY_DEPTH_M;
    }
    return mat_post_depth_of(mat_post_unproject(uv, raw));
}

// The material's colour over the scene: by its opacity and the draw's weight, never negative;
// the scene's alpha stays.
fn mat_post_blend(scene: vec4<f32>, emissive: vec3<f32>, opacity: f32, weight: f32) -> vec4<f32> {
    let t = clamp(opacity, 0.0, 1.0) * clamp(weight, 0.0, 1.0);
    return vec4<f32>(mix(scene.rgb, max(emissive, vec3<f32>(0.0)), t), scene.a);
}

@fragment
fn fs_material_post(in: MatPostVsOut) -> @location(0) vec4<f32> {
    let raw = mat_post_raw_depth(in.uv);
    let world = mat_post_point(in.uv, raw);
    var s: SurfaceContext;
    s.uv = in.uv;
    s.uv1 = in.uv;
    s.world_position = world;
    s.view_dir = mat_view_dir(world);
    s.normal = s.view_dir;
    s.time = u_view.params.z;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = s.uv_dx;
    s.uv1_dy = s.uv_dy;
    s.world_dx = dpdx(world);
    s.world_dy = dpdy(world);
    s.color = vec4<f32>(1.0);
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    let m = evaluate_material(s);
    let scene = textureSampleLevel(post_color, post_sampler, in.uv, 0.0);
    var emissive = m.emissive;
    var opacity = m.opacity;
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        emissive = mat_bin_color(u_mat.header.z);
        opacity = 1.0;
    }
    return mat_post_blend(scene, emissive, opacity, u_post.params.x);
}
"#;

/// The UI domain's template (MAT-18): `vs_material_ui` covers a UI quad's region from the UI's
/// own instance, and `fs_material_ui` fills the surface, calls the material and writes its
/// `base_color` and `opacity` as the UI writes a colour. Group 0 is the UI's globals; groups 1
/// and 2 are the UI's and unread ([`crate::ui`]). [`crate::ui::twin`] is this text on the CPU;
/// keep the two the same.
pub const UI_TEMPLATE_WGSL: &str = r#"
// The UI's globals (euc_ui's `Globals`).
struct MatUiGlobals {
    // Target size in pixels.
    size: vec2<f32>,
    // 0: write sRGB values (plain Unorm targets). 1: write linear values (sRGB or float).
    mode: u32,
    // Linear white in mode 1: 1.0, or on a float target the paper white over 80 nits.
    white: f32,
    proj: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u_ui: MatUiGlobals;

// The UI's instance kind for a material quad.
const UI_KIND_MATERIAL: f32 = 10.0;

// One UI quad: the UI's instance format.
struct MatUiInstance {
    // The quad: x, y, w, h in pixels.
    @location(0) a: vec4<f32>,
    // The uv rect laid over it: u, v, w, h.
    @location(1) b: vec4<f32>,
    // The drawn area inside the clip: x0, y0, x1, y1.
    @location(2) region: vec4<f32>,
    // The tint: straight-alpha sRGB, as in the draw list.
    @location(3) color: vec4<f32>,
    @location(4) color2: vec4<f32>,
    @location(5) params: vec4<f32>,
    @location(6) occluder: vec4<f32>,
    // The rounded clips in force, x, y, w, h each, and their radii in `clip_radii.xy`; a radius
    // of 0 is no clip.
    @location(7) clip_a: vec4<f32>,
    @location(8) clip_b: vec4<f32>,
    @location(9) clip_radii: vec4<f32>,
};

struct MatUiVsOut {
    @builtin(position) pos: vec4<f32>,
    // The pixel, in target pixels.
    @location(0) px: vec2<f32>,
    @location(1) uv: vec2<f32>,
    // The tint, linear, straight alpha.
    @location(2) @interpolate(flat) color: vec4<f32>,
    @location(3) @interpolate(flat) clip_a: vec4<f32>,
    @location(4) @interpolate(flat) clip_b: vec4<f32>,
    @location(5) @interpolate(flat) clip_radii: vec4<f32>,
};

// How much of the pixel at `p` a rounded clip lets through: one pixel of anti-aliasing.
fn mat_ui_clip(r: vec4<f32>, radius: f32, p: vec2<f32>) -> f32 {
    if (radius <= 0.0) {
        return 1.0;
    }
    let q = abs(p - r.xy - r.zw * 0.5) - r.zw * 0.5 + vec2<f32>(radius);
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
    return clamp(0.5 - d, 0.0, 1.0);
}

fn mat_ui_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn mat_ui_srgb(c: f32) -> f32 {
    if (c <= 0.0031308) {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// A linear colour and its coverage as the UI writes them, straight alpha: linear times the
// white on sRGB and float targets, sRGB values between 0 and 1 on plain Unorm ones.
fn mat_ui_shade(color: vec3<f32>, opacity: f32) -> vec4<f32> {
    let a = clamp(opacity, 0.0, 1.0);
    if (u_ui.mode == 1u) {
        return vec4<f32>(max(color, vec3<f32>(0.0)) * u_ui.white, a);
    }
    let c = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(mat_ui_srgb(c.r), mat_ui_srgb(c.g), mat_ui_srgb(c.b), a);
}

@vertex
fn vs_material_ui(@builtin(vertex_index) index: u32, inst: MatUiInstance) -> MatUiVsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let px = mix(inst.region.xy, inst.region.zw, corners[index]);
    var out: MatUiVsOut;
    out.pos = vec4<f32>(px.x / u_ui.size.x * 2.0 - 1.0, 1.0 - px.y / u_ui.size.y * 2.0, 0.0, 1.0);
    out.px = px;
    out.uv = inst.b.xy + (px - inst.a.xy) / max(inst.a.zw, vec2<f32>(1e-6)) * inst.b.zw;
    out.color = vec4<f32>(
        mat_ui_linear(inst.color.r),
        mat_ui_linear(inst.color.g),
        mat_ui_linear(inst.color.b),
        inst.color.a,
    );
    out.clip_a = inst.clip_a;
    out.clip_b = inst.clip_b;
    out.clip_radii = inst.clip_radii;
    return out;
}

@fragment
fn fs_material_ui(in: MatUiVsOut) -> @location(0) vec4<f32> {
    let world = vec3<f32>(in.px, 0.0);
    var s: SurfaceContext;
    s.uv = in.uv;
    s.uv1 = in.uv;
    s.world_position = world;
    s.normal = vec3<f32>(0.0, 0.0, 1.0);
    s.view_dir = vec3<f32>(0.0, 0.0, 1.0);
    s.time = 0.0;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = s.uv_dx;
    s.uv1_dy = s.uv_dy;
    s.world_dx = dpdx(world);
    s.world_dy = dpdy(world);
    s.color = in.color;
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    let m = evaluate_material(s);
    var base = m.base_color;
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        base = mat_bin_color(u_mat.header.z);
    }
    let clip = mat_ui_clip(in.clip_a, in.clip_radii.x, in.px) * mat_ui_clip(in.clip_b, in.clip_radii.y, in.px);
    return mat_ui_shade(base, clamp(m.opacity, 0.0, 1.0) * clip);
}
"#;

/// The volume domain's template (MAT-16). A Volume material says what a medium is at one point
/// (`evaluate_material(s)`); the caller's [`crate::VolumeStage`] owns the compute entry, calls
/// `mat_volume_medium` where it needs and may march with `mat_volume_begin` and
/// `mat_volume_add`. [`crate::volume::twin`] is this text on the CPU; keep the two the same.
pub const VOLUME_TEMPLATE_WGSL: &str = r#"
// Below this density a step is treated as empty of extinction.
const VOLUME_MIN_DENSITY: f32 = 1e-6;

// What the medium is at one point.
struct MatVolumeMedium {
    // Extinction per metre.
    density: f32,
    // Single-scattering albedo: the share of what it takes out that it scatters, per channel.
    albedo: vec3<f32>,
    // Radiance given off per metre.
    emission: vec3<f32>,
};

// The material at `world` (the view's world space) at `time` seconds, each output kept in its
// range. A compute stage has no screen differences: they are zero, and samples take the finest
// level.
fn mat_volume_medium(world: vec3<f32>, time: f32) -> MatVolumeMedium {
    var s: SurfaceContext;
    s.uv = world.xz;
    s.uv1 = world.xz;
    s.world_position = world;
    s.normal = vec3<f32>(0.0, 1.0, 0.0);
    s.view_dir = mat_view_dir(world);
    s.time = time;
    s.uv_dx = vec2<f32>(0.0);
    s.uv_dy = vec2<f32>(0.0);
    s.uv1_dx = vec2<f32>(0.0);
    s.uv1_dy = vec2<f32>(0.0);
    s.world_dx = vec3<f32>(0.0);
    s.world_dy = vec3<f32>(0.0);
    s.color = vec4<f32>(1.0);
    s.particle = vec4<f32>(0.0);
    s.frame_size = vec2<f32>(1.0);
    let m = evaluate_material(s);
    var out: MatVolumeMedium;
    out.density = max(m.density, 0.0);
    out.albedo = clamp(m.base_color, vec3<f32>(0.0), vec3<f32>(1.0));
    out.emission = max(m.emissive, vec3<f32>(0.0));
    // r.mat.debug_bins: colour by material bin.
    if ((u_mat.header.y & 1u) != 0u) {
        out.albedo = mat_bin_color(u_mat.header.z);
    }
    return out;
}

// How much light gets through `step_m` metres of a medium of `density`.
fn mat_volume_transmittance(density: f32, step_m: f32) -> f32 {
    return exp(-density * max(step_m, 0.0));
}

// A march front to back from the eye: the light from the media so far that reaches the start,
// and how much of what lies beyond still gets through.
struct MatVolumeIntegration {
    radiance: vec3<f32>,
    transmittance: f32,
};

fn mat_volume_begin() -> MatVolumeIntegration {
    var out: MatVolumeIntegration;
    out.radiance = vec3<f32>(0.0);
    out.transmittance = 1.0;
    return out;
}

// One step of `step_m` metres through `medium`, lit by `light` (the light arriving at the step
// times the phase function, per unit of scattering). The source (in-scatter and emission) is
// integrated exactly for a medium constant over the step.
fn mat_volume_add(acc: ptr<function, MatVolumeIntegration>, medium: MatVolumeMedium, light: vec3<f32>, step_m: f32) {
    let step = max(step_m, 0.0);
    let t = mat_volume_transmittance(medium.density, step);
    let source = medium.albedo * medium.density * light + medium.emission;
    var through = source * step;
    if (medium.density > VOLUME_MIN_DENSITY) {
        through = source * (1.0 - t) / medium.density;
    }
    (*acc).radiance += (*acc).transmittance * through;
    (*acc).transmittance *= t;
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
    /// Blended over `scene.hdr` by the renderer's translucency pass (REND-07): a translucent
    /// material's only pass, or a two-sided one's front faces. Culls back faces.
    Forward,
    /// A two-sided translucent material's back faces, drawn before its front faces. Culls
    /// front faces.
    ForwardBack,
    /// Alpha-tested depth into shadow maps (masked), with the renderer's shadow bias.
    Shadow,
}

/// Static or skinned meshes. The renderer's draw bins are each path, upright then mirrored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VertexPath {
    Static,
    Skinned,
}

impl VertexPath {
    pub const BOTH: [VertexPath; 2] = [VertexPath::Static, VertexPath::Skinned];

    /// The vertex path of renderer draw bin `bin`.
    pub fn of_bin(bin: u32) -> Self {
        if euc_renderer::bin_is_skinned(bin) {
            VertexPath::Skinned
        } else {
            VertexPath::Static
        }
    }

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
    euc_renderer::scene_layout_desc()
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
    // Virtual textures (REND-39), only in layouts that have them: the atlas sampler, the
    // resolve's feedback buffer, then per parameter its `VtParams`, indirection texture and
    // atlas. A layout without one is what it was.
    if layout.virtual_textures > 0 {
        let base = layout.virtual_texture_binding();
        entries.push(BindGroupLayoutEntry::new(
            base,
            fragment,
            BindingType::Sampler(SamplerKind::Filtering),
        ));
        entries.push(BindGroupLayoutEntry::new(
            base + 1,
            fragment,
            BindingType::STORAGE_RW,
        ));
        for k in 0..layout.virtual_textures {
            let b = base + 2 + 3 * k;
            entries.push(BindGroupLayoutEntry::new(
                b,
                fragment,
                BindingType::UniformBuffer,
            ));
            entries.push(BindGroupLayoutEntry::new(
                b + 1,
                fragment,
                BindingType::TEXTURE_2D_UINT,
            ));
            entries.push(BindGroupLayoutEntry::new(
                b + 2,
                fragment,
                BindingType::TEXTURE_2D,
            ));
        }
    }
    BindGroupLayoutDesc::new("materials.instance", entries)
}

/// Group 3 of a volume module's compute pipelines: [`material_layout_desc`] with every binding
/// visible to every stage, so a compute stage can read the instance.
pub fn volume_material_layout_desc(layout: &ParameterLayout) -> BindGroupLayoutDesc {
    let mut desc = material_layout_desc(layout);
    desc.label = "materials.volume_instance".into();
    for entry in &mut desc.entries {
        entry.visibility = ShaderStages::ALL;
    }
    desc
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
    if path == VertexPath::Static {
        attributes.push(attr(
            5,
            VertexFormat::Unorm8x4,
            euc_renderer::mesh::STATIC_COLOR_OFFSET,
        ));
    }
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
    /// Group 2 of forward (translucent) pipelines: the renderer's sorted instance list and
    /// forward light.
    pub translucent: BindGroupLayoutDesc,
}

impl Default for SceneLayouts {
    fn default() -> Self {
        Self {
            view: view_layout_desc(),
            scene: scene_layout_desc(),
            visible: visible_layout_desc(),
            vis: euc_renderer::vis::vis_resolve_layout_desc(),
            translucent: euc_renderer::translucent_layout_desc(),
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

/// The card-capture pipeline of one Surface or Masked module (LGT-43), labelled
/// `materials.<label>.card`: the static vertex layout, no culling (one-sided back faces write
/// that they are back faces; a two-sided material's count as front), the capture targets and
/// depth of [`euc_renderer::card_capture`], nearest first. Group 0 is the card's uniform, groups 1
/// and 2 are empty, group 3 is the material's.
pub fn card_capture_pipeline(label: &str, compiled: &CompiledGraph) -> PsoRecord {
    use euc_renderer::card_capture::{
        card_capture_layout_desc, CARD_CAPTURE_DEPTH, CARD_CAPTURE_FORMATS,
    };
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.card"),
        PipelineSpec::Graphics {
            vertex: stage(VS_CARD),
            fragment: Some(stage(FS_CARD)),
            vertex_buffers: vec![vertex_layout(VertexPath::Static)],
            raster: RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: Some(DepthState {
                format: CARD_CAPTURE_DEPTH,
                write: true,
                compare: CompareFunction::Less,
                bias: 0,
                bias_slope_scale: 0.0,
            }),
            color_targets: CARD_CAPTURE_FORMATS
                .iter()
                .map(|f| ColorTarget::new(*f))
                .collect(),
            samples: 1,
            layouts: vec![
                card_capture_layout_desc(),
                BindGroupLayoutDesc::new("materials.card.empty", Vec::new()),
                BindGroupLayoutDesc::new("materials.card.empty", Vec::new()),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The decal pass's colour targets in slot order: `gbuffer.albedo`, `gbuffer.emissive`, then the
/// transient normal and roughness/metallic accumulators the merge reads.
pub const DECAL_TARGET_FORMATS: [Format; 4] = [
    Format::Rgba8UnormSrgb,
    Format::Rgba16Float,
    Format::Rgba16Float,
    Format::Rgba8Unorm,
];

/// The decal pipeline of one Decal module, labelled `materials.<label>.decal`: the inside faces
/// of each decal's box, no depth attachment, and premultiplied blending into the targets its
/// channels select. Albedo and emission write RGB only; an unselected target gets mask 0.
pub fn decal_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    channels: DecalChannels,
    scene: &SceneLayouts,
) -> PsoRecord {
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    let masks = [
        if channels.base_color { 0b0111 } else { 0 },
        if channels.emissive { 0b0111 } else { 0 },
        if channels.normal { 0b1111 } else { 0 },
        if channels.roughness_metallic {
            0b1111
        } else {
            0
        },
    ];
    PsoRecord::new(
        format!("materials.{label}.decal"),
        PipelineSpec::Graphics {
            vertex: stage(VS_DECAL),
            fragment: Some(stage(FS_DECAL)),
            vertex_buffers: Vec::new(),
            raster: RasterState {
                cull: CullMode::Front,
                ..RasterState::default()
            },
            depth: None,
            color_targets: DECAL_TARGET_FORMATS
                .iter()
                .zip(masks)
                .map(|(format, write_mask)| ColorTarget {
                    write_mask,
                    ..ColorTarget::blended(*format, BlendMode::Premultiplied)
                })
                .collect(),
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                scene.scene.clone(),
                decal_layout_desc(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// One Foliage module's pipeline for a stage and pass, labelled
/// `materials.<label>.foliage.<stage>` (the G-buffer's targets and its reverse-Z depth) or
/// `materials.<label>.foliage_shadow.<stage>` (a shadow view's depth only, the stage's shadow
/// vertex entry). No culling: foliage is seen from both sides. Groups: the view, the stage's
/// data, the stage's inputs, the material instance.
pub fn foliage_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    stage: &FoliageStage,
    pass: FoliagePass,
    scene: &SceneLayouts,
) -> PsoRecord {
    let (_, hash) = foliage_module(compiled, stage);
    let shader = |entry: &str| ShaderStageRef {
        bytecode: hash,
        entry: entry.to_string(),
    };
    let (fragment, color_targets, depth) = match pass {
        FoliagePass::GBuffer => (
            FS_FOLIAGE,
            GBUFFER_FORMATS
                .iter()
                .map(|f| ColorTarget::new(*f))
                .collect(),
            DepthState::reverse_z(Format::Depth32Float, true),
        ),
        // Reverse-Z, so the bias is negated as the renderer's shadow pipelines negate it.
        FoliagePass::Shadow => (
            FS_FOLIAGE_DEPTH,
            Vec::new(),
            DepthState {
                bias: -euc_renderer::SHADOW_CONSTANT_BIAS,
                bias_slope_scale: -euc_renderer::SHADOW_SLOPE_BIAS,
                ..DepthState::reverse_z(Format::Depth32Float, true)
            },
        ),
    };
    PsoRecord::new(
        format!("materials.{label}.{}.{}", pass.label(), stage.name),
        PipelineSpec::Graphics {
            vertex: shader(stage.entry(pass)),
            fragment: Some(shader(fragment)),
            vertex_buffers: stage.vertex_buffers.clone(),
            raster: RasterState {
                topology: stage.topology,
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: Some(depth),
            color_targets,
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                stage.layout.clone(),
                stage.inputs_layout.clone(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The pipeline of one Particle module drawn with one stage, labelled
/// `materials.<label>.particle.<stage>`: the stage's vertex entry and buffers, no culling, no
/// depth attachment, and one premultiplied `Rgba16Float` target (`scene.hdr`). A `Lit`
/// material on a stage with a `lit_entry` draws with that entry and the lit group 2, a Volume
/// or VolumeIsotropic one on a stage with volume entries with its entry and the volume group 2
/// ([`ParticleInputs::of`], [`ParticleInputs::entry`]); otherwise the stage's `entry` and the
/// depth-only group 2.
/// One Terrain module's pipeline for a stage, labelled `materials.<label>.terrain.<stage>`: the
/// stage's entries over the G-buffer's targets and its reverse-Z depth, back faces culled.
/// Groups: the view, the stage's data, the stage's layer inputs, the material instance.
pub fn terrain_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    stage: &TerrainStage,
    scene: &SceneLayouts,
) -> PsoRecord {
    let (_, hash) = terrain_module(compiled, stage);
    let shader = |entry: &str| ShaderStageRef {
        bytecode: hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.terrain.{}", stage.name),
        PipelineSpec::Graphics {
            vertex: shader(&stage.vertex_entry),
            fragment: Some(shader(&stage.fragment_entry)),
            vertex_buffers: stage.vertex_buffers.clone(),
            raster: RasterState {
                topology: stage.topology,
                cull: CullMode::Back,
                ..RasterState::default()
            },
            depth: stage
                .targets
                .is_none()
                .then(|| DepthState::reverse_z(Format::Depth32Float, true)),
            color_targets: match &stage.targets {
                Some(formats) => formats.iter().map(|f| ColorTarget::new(*f)).collect(),
                None => GBUFFER_FORMATS
                    .iter()
                    .map(|f| ColorTarget::new(*f))
                    .collect(),
            },
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                stage.layout.clone(),
                stage.layers_layout.clone(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The depth state of every particle pipeline: the translucency queue's read-only
/// `Depth32Float`, never written and never failing (VFX-26). Sprites test and fade against the
/// depth they sample, so the image is the same as with no depth attachment.
pub const PARTICLE_DEPTH: DepthState = DepthState {
    format: Format::Depth32Float,
    write: false,
    compare: CompareFunction::Always,
    bias: 0,
    bias_slope_scale: 0.0,
};

pub fn particle_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
    lighting: ParticleLighting,
    scene: &SceneLayouts,
) -> PsoRecord {
    particle_record(
        format!("materials.{label}.particle.{}", stage.name),
        compiled,
        stage,
        ParticleInputs::entry(lighting, stage),
        FS_PARTICLE,
        ParticleInputs::of(lighting, stage),
        scene,
    )
}

/// The per-pixel lit pipeline of a `ParticleLighting::LitPerPixel` module drawn with one stage
/// (VFX-17), labelled `materials.<label>.particle.<stage>_pixel`: the stage's pixel entry and
/// [`FS_PARTICLE_LIT`] of the same module, with the lit group 2. `None` when the module was
/// compiled for another lighting or the stage has no pixel part: the material then has only its
/// [`particle_pipeline`], as it does on every stage for `vfx.tier` Low.
pub fn particle_pixel_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
    scene: &SceneLayouts,
) -> Option<PsoRecord> {
    let pixel = stage.pixel.as_ref().filter(|_| compiled.pixel_lit)?;
    Some(particle_record(
        format!(
            "materials.{label}.particle.{}{PARTICLE_PIXEL_SUFFIX}",
            stage.name
        ),
        compiled,
        stage,
        &pixel.entry,
        FS_PARTICLE_LIT,
        ParticleInputs::ForwardLit,
        scene,
    ))
}

fn particle_record(
    label: String,
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
    vertex: &str,
    fragment: &str,
    inputs: ParticleInputs,
    scene: &SceneLayouts,
) -> PsoRecord {
    let (_, hash) = particle_module(compiled, stage);
    let shader = |entry: &str| ShaderStageRef {
        bytecode: hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        label,
        PipelineSpec::Graphics {
            vertex: shader(vertex),
            fragment: Some(shader(fragment)),
            vertex_buffers: stage.vertex_buffers.clone(),
            raster: RasterState {
                topology: stage.topology,
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: Some(PARTICLE_DEPTH),
            color_targets: vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )],
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                stage.layout.clone(),
                inputs.layout_desc(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The pipeline of one PostProcess module, labelled `materials.<label>.post`: one triangle
/// over one [`POST_FORMAT`] target, written whole, with no vertex buffers, no culling and no
/// depth. Groups: the view, the inputs, the draw's block, the material instance.
pub fn post_pipeline(label: &str, compiled: &CompiledGraph, scene: &SceneLayouts) -> PsoRecord {
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.post"),
        PipelineSpec::Graphics {
            vertex: stage(VS_POST),
            fragment: Some(stage(FS_POST)),
            vertex_buffers: Vec::new(),
            raster: RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: None,
            color_targets: vec![ColorTarget::new(POST_FORMAT)],
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                post_inputs_layout_desc(),
                post_frame_layout_desc(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// One Volume module's compute pipeline for a stage, labelled `materials.<label>.volume.<stage>`:
/// the stage's entry. Groups: the view, the stage's data, the stage's inputs, the material
/// instance.
pub fn volume_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    stage: &VolumeStage,
    scene: &SceneLayouts,
) -> PsoRecord {
    let (_, hash) = volume_module(compiled, stage);
    PsoRecord::new(
        format!("materials.{label}.volume.{}", stage.name),
        PipelineSpec::Compute {
            shader: ShaderStageRef {
                bytecode: hash,
                entry: stage.entry.clone(),
            },
            layouts: vec![
                scene.view.clone(),
                stage.layout.clone(),
                stage.inputs_layout.clone(),
                volume_material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// A target format's name in pipeline labels: `Rgba8UnormSrgb` is `rgba8unormsrgb`.
pub fn format_label(format: Format) -> String {
    format!("{format:?}").to_lowercase()
}

/// The pipeline of one Ui module for targets of `format`, labelled
/// `materials.<label>.ui.<format>`: six vertices a UI instance, no culling, no depth, one
/// alpha-blended target. Groups: the UI's globals, textures and scene depth, then the material
/// instance.
pub fn ui_pipeline(label: &str, compiled: &CompiledGraph, format: Format) -> PsoRecord {
    let stage = |entry: &str| ShaderStageRef {
        bytecode: compiled.hash,
        entry: entry.to_string(),
    };
    PsoRecord::new(
        format!("materials.{label}.ui.{}", format_label(format)),
        PipelineSpec::Graphics {
            vertex: stage(VS_UI),
            fragment: Some(stage(FS_UI)),
            vertex_buffers: vec![ui_instance_layout()],
            raster: RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            },
            depth: None,
            color_targets: vec![ColorTarget::blended(format, BlendMode::Alpha)],
            samples: 1,
            layouts: vec![
                ui_globals_layout_desc(),
                ui_textures_layout_desc(),
                ui_depth_layout_desc(),
                material_layout_desc(&compiled.layout),
            ],
            push_constant_bytes: 0,
        },
    )
}

/// The pipeline record for one material permutation, pass and vertex path.
/// `mirrored` pipelines draw the renderer's mirrored draw bins with clockwise front faces
/// (REND-13); their labels end `.mirrored`.
#[allow(clippy::too_many_arguments)]
pub fn material_pipeline(
    label: &str,
    compiled: &CompiledGraph,
    pass: MaterialPass,
    path: VertexPath,
    two_sided: bool,
    mirrored: bool,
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
        MaterialPass::Forward | MaterialPass::ForwardBack => (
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
        MaterialPass::ForwardBack => "forward_back",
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
    let mirrored_name = if mirrored { ".mirrored" } else { "" };
    PsoRecord::new(
        format!("materials.{label}.{pass_name}.{path_name}{mirrored_name}"),
        PipelineSpec::Graphics {
            vertex: stage(path.entry()),
            fragment: Some(stage(fragment)),
            vertex_buffers: vec![vertex_layout(path)],
            raster: RasterState {
                // Shadow casters draw both faces, as the renderer's shadow pipelines do. A
                // two-sided translucent material draws its faces in two passes, back then front.
                cull: match pass {
                    MaterialPass::Forward => CullMode::Back,
                    MaterialPass::ForwardBack => CullMode::Front,
                    MaterialPass::Shadow => CullMode::None,
                    MaterialPass::GBuffer if two_sided => CullMode::None,
                    MaterialPass::GBuffer => CullMode::Back,
                },
                front_face: if mirrored {
                    FrontFace::Cw
                } else {
                    FrontFace::Ccw
                },
                ..RasterState::default()
            },
            depth: Some(depth),
            color_targets: targets,
            samples: 1,
            layouts: vec![
                scene.view.clone(),
                scene.scene.clone(),
                match pass {
                    MaterialPass::Forward | MaterialPass::ForwardBack => scene.translucent.clone(),
                    _ => scene.visible.clone(),
                },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::CompileOptions;
    use crate::material::{standard_particle_material, ParticleOptions};
    use crate::particle::{particle_inputs_layout_desc, particle_lit_inputs_layout_desc};

    fn stage(lit_entry: Option<&str>) -> ParticleVertexStage {
        ParticleVertexStage {
            name: "unit".into(),
            wgsl: "// a stage\n".into(),
            entry: "vs_unit".into(),
            lit_entry: lit_entry.map(Into::into),
            volume_entries: None,
            pixel: None,
            layout: BindGroupLayoutDesc::new("unit", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        }
    }

    fn parts(record: &PsoRecord) -> (&str, &BindGroupLayoutDesc) {
        match &record.spec {
            PipelineSpec::Graphics {
                vertex, layouts, ..
            } => (vertex.entry.as_str(), &layouts[2]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn decal_pipelines_never_write_emissive_alpha() {
        // The model word lives in gbuffer.emissive alpha (CHAR-02); a decal never touches it.
        let compiled = crate::material::standard_decal_material()
            .graph
            .compile(&CompileOptions::default())
            .unwrap();
        let scene = SceneLayouts::default();
        for bits in 0..16u8 {
            let channels = DecalChannels {
                base_color: bits & 1 != 0,
                emissive: bits & 2 != 0,
                normal: bits & 4 != 0,
                roughness_metallic: bits & 8 != 0,
            };
            let record = decal_pipeline("d", &compiled, channels, &scene);
            let PipelineSpec::Graphics { color_targets, .. } = &record.spec else {
                panic!("{record:?}");
            };
            assert_eq!(color_targets[1].format, Format::Rgba16Float);
            assert_eq!(color_targets[1].write_mask & 0b1000, 0, "{channels:?}");
            assert_eq!(
                color_targets[1].write_mask,
                if channels.emissive { 0b0111 } else { 0 }
            );
        }
    }

    #[test]
    fn lit_stage_pipelines_pick_entry_and_group_2() {
        let compiled = standard_particle_material()
            .graph
            .compile(&CompileOptions::default())
            .unwrap();
        let scene = SceneLayouts::default();
        let lit = stage(Some("vs_lit"));
        let unlit_record = particle_pipeline("m", &compiled, &lit, ParticleLighting::Unlit, &scene);
        let (entry, group) = parts(&unlit_record);
        assert_eq!(entry, "vs_unit");
        assert_eq!(*group, particle_inputs_layout_desc());
        // The scene depth, then the renderer's fog (ENV-19).
        let bindings: Vec<u32> = group.entries.iter().map(|e| e.binding).collect();
        assert_eq!(bindings, [1, 10, 11, 12]);

        let lit_record = particle_pipeline("m", &compiled, &lit, ParticleLighting::Lit, &scene);
        let (entry, group) = parts(&lit_record);
        assert_eq!(entry, "vs_lit");
        assert_eq!(*group, particle_lit_inputs_layout_desc());
        let mut bindings: Vec<u32> = group.entries.iter().map(|e| e.binding).collect();
        bindings.sort_unstable();
        // The forward lighting includes the sun occlusion map at 16 (ENV-26) and the
        // reflection captures at 17..=19 (LGT-17).
        assert_eq!(
            bindings,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 16, 17, 18, 19]
        );
        assert!(group
            .entries
            .iter()
            .all(|e| e.visibility == ShaderStages::VERTEX_FRAGMENT));
        assert_eq!(unlit_record.label, lit_record.label);

        // Without a lit entry, a Lit material draws as an Unlit one.
        let plain = stage(None);
        let lit_plain = particle_pipeline("lit", &compiled, &plain, ParticleLighting::Lit, &scene);
        let unlit_plain =
            particle_pipeline("unlit", &compiled, &plain, ParticleLighting::Unlit, &scene);
        assert_ne!(lit_plain.label, unlit_plain.label);
        assert_eq!(lit_plain.spec, unlit_plain.spec);
        assert_eq!(
            ParticleInputs::of(ParticleOptions::default().lighting, &lit),
            ParticleInputs::Depth
        );
    }

    #[test]
    fn pixel_pipelines_pick_entries_and_group_2() {
        use crate::particle::ParticlePixelStage;
        let graph = standard_particle_material().graph;
        let compile = |particle_lighting| {
            graph
                .compile(&CompileOptions {
                    particle_lighting,
                    ..CompileOptions::default()
                })
                .unwrap()
        };
        let compiled = compile(ParticleLighting::LitPerPixel);
        let scene = SceneLayouts::default();
        let lit = stage(Some("vs_lit"));
        let mut full = lit.clone();
        full.pixel = Some(ParticlePixelStage {
            wgsl: "// its pixel part\n".into(),
            entry: "vs_pixel".into(),
        });
        full.check().unwrap();

        let record = particle_pixel_pipeline("m", &compiled, &full, &scene).unwrap();
        assert_eq!(record.label, "materials.m.particle.unit_pixel");
        let (entry, group) = parts(&record);
        assert_eq!(entry, "vs_pixel");
        assert_eq!(*group, particle_lit_inputs_layout_desc());
        // The per-vertex pipeline is the lit one, and the two share all but their entries.
        let vertex =
            particle_pipeline("m", &compiled, &full, ParticleLighting::LitPerPixel, &scene);
        assert_eq!(parts(&vertex).0, "vs_lit");
        assert_eq!(*parts(&vertex).1, particle_lit_inputs_layout_desc());
        let fragment = |r: &PsoRecord| match &r.spec {
            PipelineSpec::Graphics { fragment, .. } => fragment.clone().unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(fragment(&vertex).entry, FS_PARTICLE);
        assert_eq!(fragment(&record).entry, FS_PARTICLE_LIT);
        assert_eq!(fragment(&vertex).bytecode, fragment(&record).bytecode);

        // The pixel part goes into a per-pixel module only.
        let (text, _) = particle_module(&compiled, &full);
        assert!(text.ends_with("// particle stage unit_pixel\n// its pixel part\n"));
        let plain = compile(ParticleLighting::Lit);
        assert_eq!(
            particle_module(&plain, &full),
            particle_module(&plain, &lit)
        );
        // None without the pixel part, and none for another lighting.
        assert!(particle_pixel_pipeline("m", &compiled, &lit, &scene).is_none());
        assert!(particle_pixel_pipeline("m", &plain, &full, &scene).is_none());
    }

    #[test]
    fn volume_stage_pipelines_pick_entry_and_group_2() {
        use crate::particle::{particle_volume_inputs_layout_desc, ParticleVolumeEntries};
        let compiled = standard_particle_material()
            .graph
            .compile(&CompileOptions::default())
            .unwrap();
        let scene = SceneLayouts::default();
        let mut full = stage(Some("vs_lit"));
        full.volume_entries = Some(ParticleVolumeEntries {
            irradiance: "vs_volume".into(),
            isotropic: "vs_volume_iso".into(),
        });
        full.check().unwrap();
        let pick = |lighting| {
            let record = particle_pipeline("m", &compiled, &full, lighting, &scene);
            let (entry, group) = parts(&record);
            (entry.to_string(), group.clone())
        };
        let (entry, group) = pick(ParticleLighting::Volume);
        assert_eq!(entry, "vs_volume");
        assert_eq!(group, particle_volume_inputs_layout_desc());
        // The scene depth, the forward lighting, the fog, then the lighting volume (LGT-16).
        let mut bindings: Vec<u32> = group.entries.iter().map(|e| e.binding).collect();
        bindings.sort_unstable();
        let want: Vec<u32> = (1..=19).collect();
        assert_eq!(bindings, want);
        assert!(group
            .entries
            .iter()
            .all(|e| e.visibility == ShaderStages::VERTEX_FRAGMENT));
        let (entry, iso_group) = pick(ParticleLighting::VolumeIsotropic);
        assert_eq!(entry, "vs_volume_iso");
        assert_eq!(iso_group, group);
        // Lit and Unlit are as before on a stage with volume entries.
        assert_eq!(pick(ParticleLighting::Lit).0, "vs_lit");
        assert_eq!(
            pick(ParticleLighting::Lit).1,
            particle_lit_inputs_layout_desc()
        );
        assert_eq!(pick(ParticleLighting::Unlit).0, "vs_unit");
        assert_eq!(
            pick(ParticleLighting::Unlit).1,
            particle_inputs_layout_desc()
        );

        // A stage with only a lit entry lights a volume material per vertex; one with neither
        // draws it unlit.
        let lit = stage(Some("vs_lit"));
        let plain = stage(None);
        for lighting in [ParticleLighting::Volume, ParticleLighting::VolumeIsotropic] {
            assert_eq!(
                ParticleInputs::of(lighting, &full),
                ParticleInputs::ForwardVolume
            );
            assert_eq!(
                ParticleInputs::of(lighting, &lit),
                ParticleInputs::ForwardLit
            );
            assert_eq!(ParticleInputs::entry(lighting, &lit), "vs_lit");
            assert_eq!(ParticleInputs::of(lighting, &plain), ParticleInputs::Depth);
            assert_eq!(ParticleInputs::entry(lighting, &plain), "vs_unit");
        }

        // Volume entries must be two names of their own.
        for (irradiance, isotropic) in [
            ("vs_volume", "vs_volume"),
            ("vs_unit", "vs_volume_iso"),
            ("vs_volume", "vs_lit"),
            ("", "vs_volume_iso"),
        ] {
            let mut bad = full.clone();
            bad.volume_entries = Some(ParticleVolumeEntries {
                irradiance: irradiance.into(),
                isotropic: isotropic.into(),
            });
            assert!(bad.check().is_err(), "{irradiance} {isotropic}");
        }
    }
}
