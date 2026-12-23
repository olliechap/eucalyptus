//! Ribbon, beam and mesh particles (VFX-06): three more particle vertex stages beside the
//! sprite's, each [`STAGE_PRELUDE_WGSL`] and its own text, group 1 the sprite's
//! ([`stage_layout`]), so every renderer's lit pipeline binds four vertex-visible storage
//! buffers.
//!
//! - **Ribbon** (`vs_vfx_ribbon`): a trail. Each emitter instance's ribbon is a draw run of
//!   its own whose entries the gather orders by age in spawns, oldest first, so segment `s`
//!   joins sorted entries `s` and `s + 1` when both are in the run. Each point's side is
//!   `cross(next − previous, to camera)`, shared by the two segments that meet there, so the
//!   strip has no gaps at bends. `u` is the point's normalised age, `v` runs across.
//! - **Beam** (`vs_vfx_beam`): a tracer. Each particle is a camera-facing strip from
//!   `length_s` seconds back along its velocity to where it is, at least one width long.
//! - **Mesh** (`vs_vfx_mesh`): shell casings and debris. Each particle is a convex solid,
//!   [`MeshShape::Box`] or [`MeshShape::Prism`], `size` across and `stretch` × `size` along its
//!   velocity, turned about that axis by its seeded random value and `spin_rps`. The stage
//!   collapses back-facing triangles, so the convex solid draws each pixel once without a
//!   depth buffer of its own; particles still sort back to front.
//!
//! [`renderer_stage`] gives each renderer's stage and [`VERTICES`] its vertices per particle.
//! [`twin`] is the CPU copy the goldens compare against.

use euc_materials::{
    Material, MaterialDomain, MaterialGraph, NodeId, NodeOp, ParticleBlend, ParticleLighting,
    ParticleOptions, ParticleVertexStage, ParticleVolumeEntries,
};
use euc_rhi::PrimitiveTopology;
use euc_vfx_graph::{MeshShape, SpriteBlend, VfxRenderer};

use crate::sprite::{default_sprite_instance_name, sprite_stage, stage_layout, STAGE_PRELUDE_WGSL};

pub const RIBBON_STAGE: &str = "vfx_ribbon";
pub const BEAM_STAGE: &str = "vfx_beam";
pub const MESH_STAGE: &str = "vfx_mesh";

/// Vertices one mesh particle draws: the prism's 20 triangles. A box draws 12 and leaves the
/// rest collapsed, 24 vertex invocations it pays for nothing (fine at debris counts; a LOD
/// could draw fewer).
pub const MESH_VERTICES: u32 = 60;

/// Vertices per particle (a ribbon's per segment), by [`VfxRenderer::index`].
pub const VERTICES: [u32; 4] = [6, 6, 6, MESH_VERTICES];

/// The ribbon stage's own text, after [`STAGE_PRELUDE_WGSL`].
pub const RIBBON_STAGE_WGSL: &str = r#"
// The particle at sorted entry k when that entry is in entry `home`'s run, else VFX_NONE.
fn vfx_ribbon_at(k: i32, home: u32) -> u32 {
    if (k < 0 || u32(k) >= arrayLength(&vfx_entries)) { return VFX_NONE; }
    let e = vfx_entries[u32(k)];
    if (e.y == VFX_NONE || (e.x >> 22u) != (vfx_entries[home].x >> 22u)) { return VFX_NONE; }
    return e.y;
}

struct VfxRibbonVertex { out: ParticleVarying, live: bool };

// Vertex v of segment v / 6, from sorted entry v / 6 to the next. A segment whose next entry
// is in another run, or is none, collapses.
fn vfx_ribbon_vertex(v: u32) -> VfxRibbonVertex {
    var k: VfxRibbonVertex;
    k.out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let s = v / 6u;
    if (s >= arrayLength(&vfx_entries) || vfx_entries[s].y == VFX_NONE) { return k; }
    if (vfx_ribbon_at(i32(s) + 1, s) == VFX_NONE) { return k; }
    let c = vfx_quad[v % 6u];
    let at = s + select(0u, 1u, c.x > 0.0);
    let p = vfx_point(vfx_entries[at].y);
    var prev = p.at;
    var next = p.at;
    let before = vfx_ribbon_at(i32(at) - 1, s);
    if (before != VFX_NONE) { prev = vfx_point(before).at; }
    let after = vfx_ribbon_at(i32(at) + 1, s);
    if (after != VFX_NONE) { next = vfx_point(after).at; }
    let to_cam = u_view.camera_pos.xyz - p.at;
    var side = cross(next - prev, to_cam);
    if (dot(side, side) < 1e-12) { side = vfx_camera_right(); }
    side = normalize(side);
    let world = p.at + side * (c.y * p.size * 0.5);
    let uv = vec2<f32>(p.t, 0.5 - c.y * 0.5);
    k.out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    k.out.uv = uv;
    k.out.uv1 = uv;
    k.out.frame_size = vec2<f32>(1.0);
    k.out.color = vfx_color_at(p.index, p.t);
    k.out.world = world;
    k.out.lighting = vec3<f32>(1.0);
    k.out.normal = normalize(to_cam);
    k.out.misc = vec4<f32>(vfx_params[p.index].render.y, p.age, p.random, 0.0);
    k.live = true;
    return k;
}

@vertex
fn vs_vfx_ribbon(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_ribbon_vertex(v).out;
}

@vertex
fn vs_vfx_ribbon_lit(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_ribbon_vertex(v);
    if (!k.live) { return k.out; }
    return vfx_light(k.out);
}

@vertex
fn vs_vfx_ribbon_volume(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_ribbon_vertex(v);
    let lit = vfx_light_volume(k.out, false);
    if (!k.live) { return k.out; }
    return lit;
}

@vertex
fn vs_vfx_ribbon_volume_isotropic(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_ribbon_vertex(v);
    let lit = vfx_light_volume(k.out, true);
    if (!k.live) { return k.out; }
    return lit;
}
"#;

/// The beam stage's own text, after [`STAGE_PRELUDE_WGSL`].
pub const BEAM_STAGE_WGSL: &str = r#"
struct VfxBeamVertex { out: ParticleVarying, live: bool };

// Corner v % 6 of entry v / 6's beam: x from tail (-1) to head (1), y across.
fn vfx_beam_vertex(v: u32) -> VfxBeamVertex {
    var k: VfxBeamVertex;
    k.out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let entry = vfx_entries[v / 6u];
    if (entry.y == VFX_NONE) { return k; }
    let p = vfx_point(entry.y);
    let e = vfx_params[p.index];
    let c = vfx_quad[v % 6u];
    let speed = length(p.vel);
    var along = vfx_camera_up();
    if (speed > 1e-6) { along = p.vel / speed; }
    let len = max(speed * e.renderer.y, p.size);
    let to_cam = u_view.camera_pos.xyz - p.at;
    var side = cross(along, to_cam);
    if (dot(side, side) < 1e-12) { side = vfx_camera_right(); }
    side = normalize(side);
    let world = p.at + along * (len * (c.x - 1.0) * 0.5) + side * (c.y * p.size * 0.5);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    var uv0 = uv;
    var uv1 = uv;
    var blend = 0.0;
    var frame_size = vec2<f32>(1.0);
    if (e.flipbook.x >= 0.5) {
        let life = vfx_particles[entry.y].p1.w;
        let fr = vfx_flipbook_frame(e.flipbook, e.sprite.x, p.age, life, p.random);
        uv0 = vfx_frame_uv(e.flipbook, fr.x, uv);
        uv1 = vfx_frame_uv(e.flipbook, fr.y, uv);
        blend = fr.z;
        frame_size = vec2<f32>(1.0 / e.flipbook.x, 1.0 / max(e.flipbook.y, 1.0));
    }
    k.out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    k.out.uv = uv0;
    k.out.uv1 = uv1;
    k.out.frame_size = frame_size;
    k.out.color = vfx_color_at(p.index, p.t);
    k.out.world = world;
    k.out.lighting = vec3<f32>(1.0);
    k.out.normal = normalize(to_cam);
    k.out.misc = vec4<f32>(e.render.y, p.age, p.random, blend);
    k.live = true;
    return k;
}

@vertex
fn vs_vfx_beam(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_beam_vertex(v).out;
}

@vertex
fn vs_vfx_beam_lit(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_beam_vertex(v);
    if (!k.live) { return k.out; }
    return vfx_light(k.out);
}

@vertex
fn vs_vfx_beam_volume(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_beam_vertex(v);
    let lit = vfx_light_volume(k.out, false);
    if (!k.live) { return k.out; }
    return lit;
}

@vertex
fn vs_vfx_beam_volume_isotropic(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_beam_vertex(v);
    let lit = vfx_light_volume(k.out, true);
    if (!k.live) { return k.out; }
    return lit;
}
"#;

/// The mesh stage's own text, after [`STAGE_PRELUDE_WGSL`] and the shape tables
/// ([`mesh_tables_wgsl`]).
pub const MESH_STAGE_WGSL: &str = r#"
// A mesh particle's axes: `axis` along its velocity, `side` and `up` turned about it.
struct VfxMeshFrame { axis: vec3<f32>, side: vec3<f32>, up: vec3<f32> };

fn vfx_mesh_frame(p: VfxPoint, spin_rps: f32) -> VfxMeshFrame {
    var f: VfxMeshFrame;
    let speed = length(p.vel);
    f.axis = vec3<f32>(0.0, 1.0, 0.0);
    if (speed > 1e-6) { f.axis = p.vel / speed; }
    var a = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(f.axis.y) > 0.9) { a = vec3<f32>(1.0, 0.0, 0.0); }
    let t = normalize(cross(a, f.axis));
    let b = cross(f.axis, t);
    let angle = 6.2831853 * fract(p.random + spin_rps * p.age);
    f.side = t * cos(angle) + b * sin(angle);
    f.up = cross(f.axis, f.side);
    return f;
}

fn vfx_mesh_world(p: VfxPoint, f: VfxMeshFrame, stretch: f32, q: vec3<f32>) -> vec3<f32> {
    return p.at + (f.side * q.x + f.up * q.y + f.axis * (q.z * stretch)) * p.size;
}

struct VfxMeshVertex { out: ParticleVarying, live: bool };

// Vertex v % VFX_MESH_VERTICES of entry v / VFX_MESH_VERTICES's solid. A triangle facing away
// from the camera, judged at its first vertex so its three agree, collapses.
fn vfx_mesh_vertex(v: u32) -> VfxMeshVertex {
    var k: VfxMeshVertex;
    k.out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let entry = vfx_entries[v / VFX_MESH_VERTICES];
    if (entry.y == VFX_NONE) { return k; }
    let i = v % VFX_MESH_VERTICES;
    let p = vfx_point(entry.y);
    let e = vfx_params[p.index];
    let local = min(u32(e.renderer.z + 0.5), 1u) * VFX_MESH_VERTICES + i;
    let nl = vfx_mesh_normal[local];
    if (dot(nl, nl) == 0.0) { return k; }
    let f = vfx_mesh_frame(p, e.renderer.w);
    let stretch = e.renderer.y;
    // Exact here because every face normal of both shapes is along the stretch axis or across
    // it. A general mesh needs the inverse transpose, normalize(side·n.x + up·n.y +
    // axis·n.z / stretch).
    let n = normalize(f.side * nl.x + f.up * nl.y + f.axis * nl.z);
    let first = vfx_mesh_world(p, f, stretch, vfx_mesh_pos[local - i % 3u]);
    if (dot(n, u_view.camera_pos.xyz - first) <= 0.0) { return k; }
    let world = vfx_mesh_world(p, f, stretch, vfx_mesh_pos[local]);
    let uv = vfx_mesh_uv[local];
    k.out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    k.out.uv = uv;
    k.out.uv1 = uv;
    k.out.frame_size = vec2<f32>(1.0);
    k.out.color = vfx_color_at(p.index, p.t);
    k.out.world = world;
    k.out.lighting = vec3<f32>(1.0);
    k.out.normal = n;
    k.out.misc = vec4<f32>(e.render.y, p.age, p.random, 0.0);
    k.live = true;
    return k;
}

@vertex
fn vs_vfx_mesh(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_mesh_vertex(v).out;
}

@vertex
fn vs_vfx_mesh_lit(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_mesh_vertex(v);
    if (!k.live) { return k.out; }
    return vfx_light(k.out);
}

@vertex
fn vs_vfx_mesh_volume(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_mesh_vertex(v);
    let lit = vfx_light_volume(k.out, false);
    if (!k.live) { return k.out; }
    return lit;
}

@vertex
fn vs_vfx_mesh_volume_isotropic(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_mesh_vertex(v);
    let lit = vfx_light_volume(k.out, true);
    if (!k.live) { return k.out; }
    return lit;
}
"#;

/// One vertex of a mesh shape, in the shape's frame: x and y across, z along the velocity,
/// a unit across; `normal` is its face's, outward. A zero normal is padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// The quad corners in triangle order, as `vfx_quad`: (−1,−1),(1,−1),(1,1) and
/// (−1,−1),(1,1),(−1,1).
const QUAD: [[f32; 2]; 6] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
];

/// The hexagon's corners, radius 0.5, counter-clockwise from +x.
const HEX: [[f32; 2]; 6] = [
    [0.5, 0.0],
    [0.25, 0.4330127],
    [-0.25, 0.4330127],
    [-0.5, 0.0],
    [-0.25, -0.4330127],
    [0.25, -0.4330127],
];

/// Outward normals of the hexagon's sides, side k from corner k to k + 1.
const HEX_SIDES: [[f32; 2]; 6] = [
    [0.8660254, 0.5],
    [0.0, 1.0],
    [-0.8660254, 0.5],
    [-0.8660254, -0.5],
    [0.0, -1.0],
    [0.8660254, -0.5],
];

/// `shape`'s [`MESH_VERTICES`] vertices, triangles counter-clockwise seen from outside.
/// Box: six faces of two triangles, then padding. Prism: six sides, then the +z and −z caps
/// as fans from corner 0.
pub fn mesh_vertices(shape: MeshShape) -> Vec<MeshVertex> {
    let mut out = Vec::with_capacity(MESH_VERTICES as usize);
    match shape {
        MeshShape::Box => {
            for axis in 0..3 {
                for sign in [1.0f32, -1.0] {
                    let mut normal = [0.0; 3];
                    normal[axis] = sign;
                    // u × v = normal: the next two axes, swapped on the negative face.
                    let (mut u, mut v) = ((axis + 1) % 3, (axis + 2) % 3);
                    if sign < 0.0 {
                        std::mem::swap(&mut u, &mut v);
                    }
                    for c in QUAD {
                        let mut pos = [0.0; 3];
                        pos[axis] = sign * 0.5;
                        pos[u] = c[0] * 0.5;
                        pos[v] = c[1] * 0.5;
                        out.push(MeshVertex {
                            pos,
                            normal,
                            uv: [c[0] * 0.5 + 0.5, 0.5 - c[1] * 0.5],
                        });
                    }
                }
            }
        }
        MeshShape::Prism => {
            for k in 0..6 {
                let (a, b) = (HEX[k], HEX[(k + 1) % 6]);
                let n = HEX_SIDES[k];
                for c in QUAD {
                    let h = if c[0] < 0.0 { a } else { b };
                    out.push(MeshVertex {
                        pos: [h[0], h[1], c[1] * 0.5],
                        normal: [n[0], n[1], 0.0],
                        uv: [(k as f32 + c[0] * 0.5 + 0.5) / 6.0, 0.5 - c[1] * 0.5],
                    });
                }
            }
            for (z, fan) in [(0.5f32, [0usize, 1, 2]), (-0.5, [0, 2, 1])] {
                for k in 1..5 {
                    let tri = [0, k, k + 1];
                    for corner in fan {
                        let h = HEX[tri[corner]];
                        out.push(MeshVertex {
                            pos: [h[0], h[1], z],
                            normal: [0.0, 0.0, z * 2.0],
                            uv: [h[0] + 0.5, 0.5 - h[1]],
                        });
                    }
                }
            }
        }
    }
    out.resize(
        MESH_VERTICES as usize,
        MeshVertex {
            pos: [0.0; 3],
            normal: [0.0; 3],
            uv: [0.0; 2],
        },
    );
    out
}

/// The shape tables `vs_vfx_mesh` reads, from [`mesh_vertices`]: box then prism.
pub fn mesh_tables_wgsl() -> String {
    let shapes = [MeshShape::Box, MeshShape::Prism].map(mesh_vertices);
    let all: Vec<&MeshVertex> = shapes.iter().flatten().collect();
    let n = all.len();
    let list = |f: &dyn Fn(&MeshVertex) -> String| {
        all.iter().map(|v| f(v)).collect::<Vec<_>>().join(",\n    ")
    };
    let v3 = |a: [f32; 3]| format!("vec3<f32>({:?}, {:?}, {:?})", a[0], a[1], a[2]);
    format!(
        "const VFX_MESH_VERTICES: u32 = {MESH_VERTICES}u;\n\
         var<private> vfx_mesh_pos: array<vec3<f32>, {n}> = array<vec3<f32>, {n}>(\n    {}\n);\n\
         var<private> vfx_mesh_normal: array<vec3<f32>, {n}> = array<vec3<f32>, {n}>(\n    {}\n);\n\
         var<private> vfx_mesh_uv: array<vec2<f32>, {n}> = array<vec2<f32>, {n}>(\n    {}\n);\n",
        list(&|v| v3(v.pos)),
        list(&|v| v3(v.normal)),
        list(&|v| format!("vec2<f32>({:?}, {:?})", v.uv[0], v.uv[1])),
    )
}

fn stage(name: &str, body: &str, entry: &str) -> ParticleVertexStage {
    ParticleVertexStage {
        name: name.into(),
        wgsl: format!("{STAGE_PRELUDE_WGSL}{body}"),
        entry: entry.into(),
        lit_entry: Some(format!("{entry}_lit")),
        volume_entries: Some(ParticleVolumeEntries {
            irradiance: format!("{entry}_volume"),
            isotropic: format!("{entry}_volume_isotropic"),
        }),
        pixel: None,
        layout: stage_layout(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

/// The ribbon stage: `vs_vfx_ribbon`, lit `vs_vfx_ribbon_lit`, and `vs_vfx_ribbon_volume` and
/// `vs_vfx_ribbon_volume_isotropic` (VFX-27), six vertices per segment.
pub fn ribbon_stage() -> ParticleVertexStage {
    stage(RIBBON_STAGE, RIBBON_STAGE_WGSL, "vs_vfx_ribbon")
}

/// The beam stage: `vs_vfx_beam`, lit `vs_vfx_beam_lit`, and `vs_vfx_beam_volume` and
/// `vs_vfx_beam_volume_isotropic` (VFX-27), six vertices per particle.
pub fn beam_stage() -> ParticleVertexStage {
    stage(BEAM_STAGE, BEAM_STAGE_WGSL, "vs_vfx_beam")
}

/// The mesh stage: `vs_vfx_mesh`, lit `vs_vfx_mesh_lit`, and `vs_vfx_mesh_volume` and
/// `vs_vfx_mesh_volume_isotropic` (VFX-27), [`MESH_VERTICES`] per particle.
pub fn mesh_stage() -> ParticleVertexStage {
    stage(
        MESH_STAGE,
        &format!("{}{MESH_STAGE_WGSL}", mesh_tables_wgsl()),
        "vs_vfx_mesh",
    )
}

/// `renderer`'s stage.
pub fn renderer_stage(renderer: VfxRenderer) -> ParticleVertexStage {
    match renderer {
        VfxRenderer::Sprite => sprite_stage(),
        VfxRenderer::Ribbon => ribbon_stage(),
        VfxRenderer::Beam => beam_stage(),
        VfxRenderer::Mesh => mesh_stage(),
    }
}

/// Every renderer's stage, sprite first: what a PSO cook registers to cover every effect.
pub fn particle_stages() -> Vec<ParticleVertexStage> {
    VfxRenderer::ALL.map(renderer_stage).to_vec()
}

/// The overdraw view's vertex entry for `renderer`.
pub fn unlit_entry(renderer: VfxRenderer) -> &'static str {
    match renderer {
        VfxRenderer::Sprite => "vs_vfx_sprite",
        VfxRenderer::Ribbon => "vs_vfx_ribbon",
        VfxRenderer::Beam => "vs_vfx_beam",
        VfxRenderer::Mesh => "vs_vfx_mesh",
    }
}

/// The default ribbon material for a blend: `vfx.ribbon.alpha`, `.additive` or
/// `.premultiplied`.
pub fn default_ribbon_material_name(blend: SpriteBlend) -> &'static str {
    match blend {
        SpriteBlend::Alpha => "vfx.ribbon.alpha",
        SpriteBlend::Additive => "vfx.ribbon.additive",
        SpriteBlend::Premultiplied => "vfx.ribbon.premultiplied",
    }
}

/// The default mesh material: flat vertex colour, unlit, alpha.
pub const DEFAULT_MESH_MATERIAL: &str = "vfx.mesh.solid";

/// The instance an emitter of `renderer` in `blend` draws when it names no material:
/// `<material>.default`. Beams draw the sprite's soft dot, stretched.
pub fn default_instance_name(renderer: VfxRenderer, blend: SpriteBlend) -> String {
    match renderer {
        VfxRenderer::Sprite | VfxRenderer::Beam => default_sprite_instance_name(blend),
        VfxRenderer::Ribbon => format!("{}.default", default_ribbon_material_name(blend)),
        VfxRenderer::Mesh => format!("{DEFAULT_MESH_MATERIAL}.default"),
    }
}

fn particle_blend(blend: SpriteBlend) -> ParticleBlend {
    match blend {
        SpriteBlend::Alpha => ParticleBlend::Alpha,
        SpriteBlend::Additive => ParticleBlend::Additive,
        SpriteBlend::Premultiplied => ParticleBlend::Premultiplied,
    }
}

/// The soft strip: `across = 1 − SmoothStep(0.5, 1.0, Abs(TexCoord.y · 2 − 1))`, opacity
/// `VertexColor.a · across`, base `VertexColor.rgb` (times `across` premultiplied). Unlit.
fn ribbon_material(blend: SpriteBlend) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let constant =
        |g: &mut MaterialGraph, v: f32| -> NodeId { g.add(NodeOp::Constant { value: vec![v] }) };
    let binary = |g: &mut MaterialGraph, op: NodeOp, a: (NodeId, &str), b: (NodeId, &str)| {
        let n = g.add(op);
        g.connect(a.0, a.1, n, "a");
        g.connect(b.0, b.1, n, "b");
        n
    };
    let uv = g.add(NodeOp::TexCoord);
    let v = g.add(NodeOp::Swizzle { mask: "y".into() });
    g.connect(uv, "out", v, "x");
    let two = constant(&mut g, 2.0);
    let one = constant(&mut g, 1.0);
    let doubled = binary(&mut g, NodeOp::Multiply, (v, "out"), (two, "out"));
    let centred = binary(&mut g, NodeOp::Subtract, (doubled, "out"), (one, "out"));
    let r = g.add(NodeOp::Abs);
    g.connect(centred, "out", r, "x");
    let low = constant(&mut g, 0.5);
    let edge = g.add(NodeOp::SmoothStep);
    g.connect(low, "out", edge, "low");
    g.connect(one, "out", edge, "high");
    g.connect(r, "out", edge, "x");
    let across = g.add(NodeOp::OneMinus);
    g.connect(edge, "out", across, "x");
    let colour = g.add(NodeOp::VertexColor);
    let opacity = binary(&mut g, NodeOp::Multiply, (colour, "a"), (across, "out"));
    g.connect_output(opacity, "out", "opacity");
    if blend == SpriteBlend::Premultiplied {
        let base = binary(&mut g, NodeOp::Multiply, (colour, "rgb"), (across, "out"));
        g.connect_output(base, "out", "base_color");
    } else {
        g.connect_output(colour, "rgb", "base_color");
    }
    let mut material = Material::new(default_ribbon_material_name(blend), g);
    material.particle = ParticleOptions {
        lighting: ParticleLighting::Unlit,
        blend: particle_blend(blend),
    };
    material
}

/// `vfx.mesh.solid`: base `VertexColor.rgb`, opacity `VertexColor.a`; unlit, alpha.
fn mesh_material() -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    g.connect_output(colour, "a", "opacity");
    let mut material = Material::new(DEFAULT_MESH_MATERIAL, g);
    material.particle = ParticleOptions {
        lighting: ParticleLighting::Unlit,
        blend: ParticleBlend::Alpha,
    };
    material
}

/// The built-in materials `renderer` draws an emitter without a material with, registered
/// with its stage: none for sprites and beams (the sprite's), the three soft strips for
/// ribbons, `vfx.mesh.solid` for meshes.
pub fn default_materials(renderer: VfxRenderer) -> Vec<Material> {
    match renderer {
        VfxRenderer::Sprite | VfxRenderer::Beam => Vec::new(),
        VfxRenderer::Ribbon => [
            SpriteBlend::Alpha,
            SpriteBlend::Additive,
            SpriteBlend::Premultiplied,
        ]
        .map(ribbon_material)
        .to_vec(),
        VfxRenderer::Mesh => vec![mesh_material()],
    }
}

/// The CPU copy of the ribbon, beam and mesh stages' geometry: the goldens' reference. Every
/// function takes positions relative to the scene origin, as the stages do, and the particle's
/// drawn size (its start size times its size curve).
pub mod twin {
    use euc_math::Vec3;
    use euc_vfx_graph::MeshShape;

    use crate::sprite::twin::SpriteCamera;

    use super::mesh_vertices;

    /// `cross(along, to camera)` normalised, or the camera's right when they are parallel.
    fn side(cam: &SpriteCamera, along: Vec3, at: Vec3) -> Vec3 {
        let side = along.cross(cam.position - at);
        if side.dot(side) < 1e-12 {
            cam.right.normalize_or_zero()
        } else {
            side.normalize_or_zero()
        }
    }

    /// A beam's corners in [`crate::sprite::twin::CORNERS`] order: x from tail (−1) to head
    /// (1), y across.
    pub fn beam_corners(
        cam: &SpriteCamera,
        at: Vec3,
        velocity: Vec3,
        size: f32,
        length_s: f32,
    ) -> [Vec3; 4] {
        let speed = velocity.length();
        let along = if speed > 1e-6 {
            velocity * (1.0 / speed)
        } else {
            cam.up
        };
        let len = (speed * length_s).max(size);
        let side = side(cam, along, at);
        crate::sprite::twin::CORNERS
            .map(|c| at + along * (len * (c[0] - 1.0) * 0.5) + side * (c[1] * size * 0.5))
    }

    /// Ribbon segment `s`'s corners, from point `s` (x = −1) to `s + 1` (x = 1), in
    /// [`crate::sprite::twin::CORNERS`] order; `points` oldest first with their sizes.
    pub fn ribbon_corners(cam: &SpriteCamera, points: &[(Vec3, f32)], s: usize) -> [Vec3; 4] {
        let edge = |k: usize, y: f32| {
            let (at, size) = points[k];
            let prev = if k > 0 { points[k - 1].0 } else { at };
            let next = points.get(k + 1).map_or(at, |p| p.0);
            at + side(cam, next - prev, at) * (y * size * 0.5)
        };
        [
            edge(s, -1.0),
            edge(s + 1, -1.0),
            edge(s + 1, 1.0),
            edge(s, 1.0),
        ]
    }

    /// One drawn mesh triangle: its corners and its face's world normal.
    #[derive(Clone, Copy, Debug)]
    pub struct MeshTriangle {
        pub corners: [Vec3; 3],
        pub normal: Vec3,
        /// Its corners' uvs, as the stage writes them.
        pub uvs: [[f32; 2]; 3],
        /// Its index among the shape's triangles.
        pub index: usize,
    }

    /// The front-facing triangles of a mesh particle at `at` moving at `velocity`, `age`
    /// seconds old with seeded random value `random`.
    #[allow(clippy::too_many_arguments)]
    pub fn mesh_triangles(
        camera: Vec3,
        shape: MeshShape,
        at: Vec3,
        velocity: Vec3,
        size: f32,
        stretch: f32,
        spin_rps: f32,
        age: f32,
        random: f32,
    ) -> Vec<MeshTriangle> {
        let speed = velocity.length();
        let axis = if speed > 1e-6 {
            velocity * (1.0 / speed)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let a = if axis.y.abs() > 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let t = a.cross(axis).normalize_or_zero();
        let b = axis.cross(t);
        let turns = random + spin_rps * age;
        let angle = std::f32::consts::TAU * (turns - turns.floor());
        let side = t * angle.cos() + b * angle.sin();
        let up = axis.cross(side);
        let world = |q: [f32; 3]| at + (side * q[0] + up * q[1] + axis * (q[2] * stretch)) * size;
        let vertices = mesh_vertices(shape);
        let mut out = Vec::new();
        for (index, tri) in vertices.chunks(3).enumerate() {
            let nl = tri[0].normal;
            if nl == [0.0; 3] {
                continue;
            }
            let normal = (side * nl[0] + up * nl[1] + axis * nl[2]).normalize_or_zero();
            let corners = [world(tri[0].pos), world(tri[1].pos), world(tri[2].pos)];
            if normal.dot(camera - corners[0]) <= 0.0 {
                continue;
            }
            out.push(MeshTriangle {
                corners,
                normal,
                uvs: [tri[0].uv, tri[1].uv, tri[2].uv],
                index,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sprite::tests::top_level_names;

    #[test]
    fn mesh_shapes_are_closed_and_wound_outward() {
        for shape in [MeshShape::Box, MeshShape::Prism] {
            let vertices = mesh_vertices(shape);
            assert_eq!(vertices.len(), MESH_VERTICES as usize);
            let triangles: Vec<&[MeshVertex]> = vertices
                .chunks(3)
                .filter(|t| t[0].normal != [0.0; 3])
                .collect();
            let want = if shape == MeshShape::Box { 12 } else { 20 };
            assert_eq!(triangles.len(), want, "{shape:?}");
            let v = |a: [f32; 3]| euc_math::Vec3::new(a[0], a[1], a[2]);
            let mut volume = 0.0;
            for t in &triangles {
                let (a, b, c) = (v(t[0].pos), v(t[1].pos), v(t[2].pos));
                let n = (b - a).cross(c - a);
                // Counter-clockwise seen from outside: the winding's normal is the face's.
                assert!(
                    n.normalize_or_zero().dot(v(t[0].normal)) > 0.999,
                    "{shape:?}"
                );
                assert!(t.iter().all(|x| x.normal == t[0].normal));
                // The face's plane is outside the centre.
                assert!(a.dot(v(t[0].normal)) > 0.4);
                volume += a.dot(b.cross(c)) / 6.0;
            }
            // Closed: the signed volume is the solid's (a unit cube; a hexagon of radius 0.5
            // times length 1).
            let want = if shape == MeshShape::Box {
                1.0
            } else {
                1.5 * 3f32.sqrt() * 0.25
            };
            assert!((volume - want).abs() < 1e-5, "{shape:?} {volume}");
        }
    }

    #[test]
    fn every_stage_shares_group_one_and_prefixes_its_names() {
        for renderer in VfxRenderer::ALL {
            let stage = renderer_stage(renderer);
            assert_eq!(stage.layout, stage_layout());
            let storage = stage
                .layout
                .entries
                .iter()
                .filter(|e| e.ty == euc_rhi::BindingType::STORAGE_READ)
                .count();
            assert_eq!(storage, 4, "{renderer:?}");
            assert_eq!(stage.entry, unlit_entry(renderer));
            assert!(stage.lit_entry.is_some());
            for name in top_level_names(&stage.wgsl) {
                assert!(
                    ["vfx_", "Vfx", "VFX_", "vs_vfx_"]
                        .iter()
                        .any(|p| name.starts_with(p)),
                    "{renderer:?}: {name}"
                );
            }
            // The unlit entry and what it calls run no lighting code.
            let body = |from: &str| {
                let start = stage.wgsl.find(from).unwrap();
                let end = start + stage.wgsl[start..].find("\n}\n").unwrap();
                stage.wgsl[start..end].to_string()
            };
            let entry = body(&format!("fn {}(", stage.entry));
            assert!(!entry.contains("fwd_") && !entry.contains("vfx_light"));
            if renderer != VfxRenderer::Sprite {
                let vertex = body(&format!(
                    "fn {}_vertex(",
                    stage.entry.trim_start_matches("vs_")
                ));
                assert!(!vertex.contains("fwd_") && !vertex.contains("vfx_light"));
            }
        }
        assert_eq!(VERTICES, [6, 6, 6, MESH_VERTICES]);
    }

    #[test]
    fn the_default_materials_compile() {
        for renderer in VfxRenderer::ALL {
            for material in default_materials(renderer) {
                assert_eq!(material.graph.domain, MaterialDomain::Particle);
                material
                    .graph
                    .compile(&euc_materials::CompileOptions::default())
                    .unwrap_or_else(|e| panic!("{}: {e}", material.name));
            }
            for blend in [SpriteBlend::Alpha, SpriteBlend::Premultiplied] {
                let instance = default_instance_name(renderer, blend);
                let parent = instance.trim_end_matches(".default");
                let builtin = default_materials(renderer)
                    .iter()
                    .chain(crate::sprite::default_sprite_materials().iter())
                    .any(|m| m.name == parent);
                assert!(builtin, "{renderer:?}: {instance}");
            }
        }
    }
}
