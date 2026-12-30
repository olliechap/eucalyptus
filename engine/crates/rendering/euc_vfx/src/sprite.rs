//! The sprite stage (VFX-07): every sprite draws through the material system's particle
//! domain. VFX registers one vertex stage, [`sprite_stage`], whose entries pull camera-facing
//! quads from the sorted particle entries; a material's fragment shades them. The unlit entry
//! `vs_vfx_sprite` runs no lighting code. The lit entry `vs_vfx_sprite_lit` lights each corner
//! from the renderer's forward lighting (the sun through its cascades, the froxel's local
//! lights, the probes or sky) along a normal bent toward the corner by `normal_bend`. The
//! stage's pixel part (VFX-17) hands a LitPerPixel material that normal and the quad's tangent
//! instead, and the material lights each pixel.
//!
//! An effect without a material draws one of [`default_sprite_materials`], VFX's soft dot in
//! the emitter's blend. [`twin`] is the CPU copy the goldens compare against.

use euc_materials::{
    Material, MaterialDomain, MaterialGraph, NodeId, NodeOp, ParticleBlend, ParticleLighting,
    ParticleOptions, ParticlePixelStage, ParticleVertexStage, ParticleVolumeEntries,
};
use euc_rhi::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, PrimitiveTopology, ShaderStages,
};
use euc_vfx_graph::SpriteBlend;

/// The sprite stage's name, part of its pipelines' labels.
pub const SPRITE_STAGE: &str = "vfx_sprite";

/// What every VFX particle stage starts with: the group 1 bindings, the parameter block's
/// layout and the helpers the renderers share. Every top-level name starts with `vfx_`, `Vfx`,
/// `VFX_` or `vs_vfx_`, so it never meets a material's names.
pub const STAGE_PRELUDE_WGSL: &str = r#"
const VFX_PAGE: u32 = 4096u;
const VFX_FLIP_RATE: u32 = 1u;
const VFX_FLIP_LOOP: u32 = 2u;
const VFX_FLIP_RANDOM: u32 = 4u;
const VFX_FLIP_BLEND: u32 = 8u;
struct VfxParticle { p0: vec4<f32>, p1: vec4<f32>, p2: vec4<f32> };
struct VfxEmitter {
    shape: vec4<f32>, velocity: vec4<f32>, dir: vec4<f32>, life: vec4<f32>, forces: vec4<f32>,
    collide: vec4<f32>, colors: array<vec4<f32>, 4>, color_t: vec4<f32>, sizes: vec4<f32>,
    size_t: vec4<f32>, render: vec4<f32>, flipbook: vec4<f32>, sprite: vec4<f32>,
    renderer: vec4<f32>, wind: vec4<f32>, wrap: vec4<f32>,
};
// x: seconds since the last step; y: the step length.
struct VfxDraw { lerp: vec4<f32> };
@group(1) @binding(0) var<storage, read> vfx_params: array<VfxEmitter>;
@group(1) @binding(1) var<storage, read> vfx_particles: array<VfxParticle>;
@group(1) @binding(2) var<storage, read> vfx_entries: array<vec2<u32>>;
@group(1) @binding(3) var<storage, read> vfx_page_params: array<u32>;
@group(1) @binding(4) var<uniform> vfx_draw: VfxDraw;

fn vfx_curve4(values: vec4<f32>, times: vec4<f32>, count: f32, t: f32) -> f32 {
    var out = values.x;
    let n = u32(count);
    for (var k = 1u; k < n; k = k + 1u) {
        if (t >= times[k - 1u]) {
            let span = max(times[k] - times[k - 1u], 1e-6);
            out = mix(values[k - 1u], values[k], clamp((t - times[k - 1u]) / span, 0.0, 1.0));
        }
    }
    return out;
}

fn vfx_color_at(index: u32, t: f32) -> vec4<f32> {
    var out = vfx_params[index].colors[0];
    let times = vfx_params[index].color_t;
    let n = u32(vfx_params[index].render.z);
    for (var k = 1u; k < n; k = k + 1u) {
        if (t >= times[k - 1u]) {
            let span = max(times[k] - times[k - 1u], 1e-6);
            let f = clamp((t - times[k - 1u]) / span, 0.0, 1.0);
            out = mix(vfx_params[index].colors[k - 1u], vfx_params[index].colors[k], f);
        }
    }
    return out;
}

// (a, b, blend): euc_vfx_graph's Flipbook::frame_at, term for term.
fn vfx_flipbook_frame(f: vec4<f32>, rate: f32, age: f32, life: f32, random: f32) -> vec3<f32> {
    let flags = u32(f.w + 0.5);
    let n = max(f.z, 1.0);
    var start = 0.0;
    if ((flags & VFX_FLIP_RANDOM) != 0u) { start = floor(random * n); }
    var p = 0.0;
    if ((flags & VFX_FLIP_RATE) != 0u) {
        p = max(age, 0.0) * rate;
    } else {
        p = clamp(age / max(life, 1e-6), 0.0, 1.0) * rate * n;
    }
    p = p + start;
    var a = 0.0;
    var b = 0.0;
    if ((flags & VFX_FLIP_LOOP) != 0u) {
        p = p - n * floor(p / n);
        if (p >= n) { p = 0.0; }
        a = min(floor(p), n - 1.0);
        b = select(a + 1.0, 0.0, a + 1.0 >= n);
    } else {
        p = min(p, n - 1.0);
        a = floor(p);
        b = min(a + 1.0, n - 1.0);
    }
    let t = select(0.0, p - floor(p), (flags & VFX_FLIP_BLEND) != 0u);
    return vec3<f32>(a, b, t);
}

fn vfx_frame_uv(f: vec4<f32>, frame: f32, uv: vec2<f32>) -> vec2<f32> {
    let cols = max(f.x, 1.0);
    let row = floor(frame / cols);
    let col = frame - row * cols;
    return (vec2<f32>(col, row) + uv) / vec2<f32>(cols, max(f.y, 1.0));
}

fn vfx_bent_normal(to_cam: vec3<f32>, right: vec3<f32>, up: vec3<f32>, c: vec2<f32>, bend: f32) -> vec3<f32> {
    let side = normalize(right * c.x + up * c.y);
    return normalize(mix(to_cam, side, clamp(bend, 0.0, 1.0)));
}

// A quad's six corners: two counter-clockwise triangles over [-1, 1]².
var<private> vfx_quad: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
);
const VFX_NONE: u32 = 0xffffffffu;

// A particle where it draws, `since` seconds past its step (`interpolated_position`).
struct VfxPoint {
    at: vec3<f32>,
    // The velocity the next step uses.
    vel: vec3<f32>,
    // Normalised age, and age in seconds.
    t: f32,
    age: f32,
    size: f32,
    random: f32,
    // Its emitter's parameter block.
    index: u32,
};

fn vfx_point(slot: u32) -> VfxPoint {
    var k: VfxPoint;
    let p = vfx_particles[slot];
    k.index = vfx_page_params[slot / VFX_PAGE];
    let e = vfx_params[k.index];
    let since = vfx_draw.lerp.x;
    let dt = vfx_draw.lerp.y;
    k.vel = (p.p1.xyz + e.forces.xyz * dt) * max(0.0, 1.0 - e.forces.w * dt);
    k.at = p.p0.xyz + k.vel * since;
    k.age = p.p0.w + since;
    k.t = clamp(k.age / max(p.p1.w, 1e-6), 0.0, 1.0);
    k.size = p.p2.x * vfx_curve4(e.sizes, e.size_t, e.render.w, k.t);
    k.random = p.p2.y;
    return k;
}

// The camera's right and up axes.
fn vfx_camera_right() -> vec3<f32> {
    return vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
}

fn vfx_camera_up() -> vec3<f32> {
    return vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
}

// `out` lit at its vertex along `out.normal` from the forward lighting, as the sprite's lit
// entry lights a corner.
fn vfx_light(vertex: ParticleVarying) -> ParticleVarying {
    var out = vertex;
    let n = normalize(out.normal);
    let view_dir = normalize(u_view.camera_pos.xyz - out.world);
    let direct = fwd_direct(out.world, n, view_dir, fwd_pixel_of(out.world), vec3<f32>(1.0), 1.0, 0.0);
    out.lighting = direct.diffuse + fwd_ambient_irradiance(out.world, n) / FWD_PI;
    out.normal = n;
    return out;
}

// `vertex`'s lighting from the renderer's lighting volume (VFX-27) along `vertex.normal`: the
// irradiance over π, or with `isotropic` the mean radiance. Every vertex computes it, live or
// not, so the caller tests liveness after and no uniform load sits in a branch some lanes left
// (GEOM-27's lavapipe fault).
fn vfx_light_volume(vertex: ParticleVarying, isotropic: bool) -> ParticleVarying {
    var out = vertex;
    let n = normalize(out.normal);
    let px = fwd_pixel_of(out.world);
    if (isotropic) {
        out.lighting = fwd_volume_isotropic(out.world, px);
    } else {
        out.lighting = fwd_volume_irradiance(out.world, n, px) / FWD_PI;
    }
    out.normal = n;
    return out;
}

"#;

/// The sprite stage's own text, after [`STAGE_PRELUDE_WGSL`]; [`sprite_stage`] appends both to
/// each particle material's module.
pub const SPRITE_STAGE_WGSL: &str = r#"
struct VfxCorner {
    out: ParticleVarying,
    centre: vec3<f32>,
    c: vec2<f32>,
    right: vec3<f32>,
    up: vec3<f32>,
    bend: f32,
    live: bool,
};

// One sprite corner: vertex v of entry v / 6, six vertices per particle.
fn vfx_corner(v: u32) -> VfxCorner {
    var k: VfxCorner;
    k.out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let entry = vfx_entries[v / 6u];
    if (entry.y == 0xffffffffu) { return k; }
    let p = vfx_particles[entry.y];
    let index = vfx_page_params[entry.y / VFX_PAGE];
    let e = vfx_params[index];
    // Where the next step puts the particle (`interpolated_position`), `since` seconds along.
    let since = vfx_draw.lerp.x;
    let dt = vfx_draw.lerp.y;
    let v_next = (p.p1.xyz + e.forces.xyz * dt) * max(0.0, 1.0 - e.forces.w * dt);
    let at = p.p0.xyz + v_next * since;
    let t = clamp((p.p0.w + since) / max(p.p1.w, 1e-6), 0.0, 1.0);
    let size = p.p2.x * vfx_curve4(e.sizes, e.size_t, e.render.w, t);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[v % 6u];
    let right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    let up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let world = at + (right * c.x + up * c.y) * (size * 0.5);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    let age = p.p0.w + vfx_draw.lerp.x;
    var uv0 = uv;
    var uv1 = uv;
    var blend = 0.0;
    var frame_size = vec2<f32>(1.0);
    if (e.flipbook.x >= 0.5) {
        let fr = vfx_flipbook_frame(e.flipbook, e.sprite.x, age, p.p1.w, p.p2.y);
        uv0 = vfx_frame_uv(e.flipbook, fr.x, uv);
        uv1 = vfx_frame_uv(e.flipbook, fr.y, uv);
        blend = fr.z;
        frame_size = vec2<f32>(1.0 / e.flipbook.x, 1.0 / max(e.flipbook.y, 1.0));
    }
    k.out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    k.out.uv = uv0;
    k.out.uv1 = uv1;
    k.out.frame_size = frame_size;
    k.out.color = vfx_color_at(index, t);
    k.out.world = world;
    k.out.lighting = vec3<f32>(1.0);
    k.out.normal = normalize(u_view.camera_pos.xyz - at);
    k.out.misc = vec4<f32>(e.render.y, age, p.p2.y, blend);
    k.centre = at;
    k.c = c;
    k.right = right;
    k.up = up;
    k.bend = e.sprite.y;
    k.live = true;
    return k;
}

@vertex
fn vs_vfx_sprite(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_corner(v).out;
}

@vertex
fn vs_vfx_sprite_lit(@builtin(vertex_index) v: u32) -> ParticleVarying {
    let k = vfx_corner(v);
    var out = k.out;
    if (!k.live) { return out; }
    let n = vfx_bent_normal(normalize(u_view.camera_pos.xyz - k.centre), k.right, k.up, k.c, k.bend);
    let view_dir = normalize(u_view.camera_pos.xyz - out.world);
    let direct = fwd_direct(out.world, n, view_dir, fwd_pixel_of(out.world), vec3<f32>(1.0), 1.0, 0.0);
    out.lighting = direct.diffuse + fwd_ambient_irradiance(out.world, n) / FWD_PI;
    out.normal = n;
    return out;
}

// The sprite's corner along the lit entry's bent normal, lit from the lighting volume.
fn vfx_sprite_volume(v: u32, isotropic: bool) -> ParticleVarying {
    let k = vfx_corner(v);
    var out = k.out;
    out.normal = vfx_bent_normal(normalize(u_view.camera_pos.xyz - k.centre), k.right, k.up, k.c, k.bend);
    let lit = vfx_light_volume(out, isotropic);
    if (!k.live) { return k.out; }
    return lit;
}

@vertex
fn vs_vfx_sprite_volume(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_sprite_volume(v, false);
}

@vertex
fn vs_vfx_sprite_volume_isotropic(@builtin(vertex_index) v: u32) -> ParticleVarying {
    return vfx_sprite_volume(v, true);
}
"#;

/// `vfx_quad_tangent`, which every stage's pixel part starts with.
pub const QUAD_TANGENT_WGSL: &str = r#"
// The tangent of a quad seen from `to_cam`, whose uv.x increases along `du` and uv.y along
// `dv`: xyz is `du`, and w the sign that makes cross(n, xyz) * w point against `dv` for a
// normal n toward the camera (mat_perturb_normal's convention).
fn vfx_quad_tangent(to_cam: vec3<f32>, du: vec3<f32>, dv: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(normalize(du), select(1.0, -1.0, dot(cross(to_cam, du), dv) > 0.0));
}
"#;

/// The sprite stage's pixel part (VFX-17) after [`QUAD_TANGENT_WGSL`]: the two are appended after
/// [`SPRITE_STAGE_WGSL`] to a LitPerPixel material's module only.
pub const SPRITE_PIXEL_WGSL: &str = r#"
// The lit entry's corner with its bent normal and the quad's tangent, lit by the fragment.
@vertex
fn vs_vfx_sprite_pixel(@builtin(vertex_index) v: u32) -> ParticlePixelVarying {
    let k = vfx_corner(v);
    var out: ParticlePixelVarying;
    out.clip = k.out.clip;
    if (!k.live) { return out; }
    let to_cam = normalize(u_view.camera_pos.xyz - k.centre);
    out.uv = k.out.uv;
    out.color = k.out.color;
    out.world = k.out.world;
    out.lighting = k.out.lighting;
    out.misc = k.out.misc;
    out.normal = vfx_bent_normal(to_cam, k.right, k.up, k.c, k.bend);
    out.uv1 = k.out.uv1;
    out.frame_size = k.out.frame_size;
    // Every flipbook frame is laid out alike, so both of a blend's samples share the frame.
    out.tangent = vfx_quad_tangent(to_cam, k.right, -k.up);
    return out;
}
"#;

/// Group 1 of every VFX particle stage: 0 emitter params, 1 particles, 2 sorted entries, 3 page
/// params (storage, read, VERTEX), 4 draw uniform (VERTEX). Four vertex-visible storage
/// buffers, so a lit pipeline stays inside WebGPU's default limit of eight.
pub fn stage_layout() -> BindGroupLayoutDesc {
    let vertex = ShaderStages::VERTEX;
    let entry = BindGroupLayoutEntry::new;
    BindGroupLayoutDesc::new(
        "vfx.sprite",
        vec![
            entry(0, vertex, BindingType::STORAGE_READ),
            entry(1, vertex, BindingType::STORAGE_READ),
            entry(2, vertex, BindingType::STORAGE_READ),
            entry(3, vertex, BindingType::STORAGE_READ),
            entry(4, vertex, BindingType::UniformBuffer),
        ],
    )
}

/// The sprite stage: group 1 is [`stage_layout`]. Entries `vs_vfx_sprite`, lit
/// `vs_vfx_sprite_lit`, and `vs_vfx_sprite_volume` and `vs_vfx_sprite_volume_isotropic`, which
/// read the lighting volume (VFX-27), and the pixel part's `vs_vfx_sprite_pixel` (VFX-17);
/// TriangleList; no vertex buffers. Six vertices per particle, vertex-pulled
/// (entry = vertex_index / 6).
pub fn sprite_stage() -> ParticleVertexStage {
    ParticleVertexStage {
        name: SPRITE_STAGE.into(),
        wgsl: format!("{STAGE_PRELUDE_WGSL}{SPRITE_STAGE_WGSL}"),
        entry: "vs_vfx_sprite".into(),
        lit_entry: Some("vs_vfx_sprite_lit".into()),
        volume_entries: Some(ParticleVolumeEntries {
            irradiance: "vs_vfx_sprite_volume".into(),
            isotropic: "vs_vfx_sprite_volume_isotropic".into(),
        }),
        pixel: Some(ParticlePixelStage {
            wgsl: format!("{QUAD_TANGENT_WGSL}{SPRITE_PIXEL_WGSL}"),
            entry: "vs_vfx_sprite_pixel".into(),
        }),
        layout: stage_layout(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

/// The default sprite material for a blend: `vfx.sprite.alpha`, `.additive` or
/// `.premultiplied`.
pub fn default_sprite_material_name(blend: SpriteBlend) -> &'static str {
    match blend {
        SpriteBlend::Alpha => "vfx.sprite.alpha",
        SpriteBlend::Additive => "vfx.sprite.additive",
        SpriteBlend::Premultiplied => "vfx.sprite.premultiplied",
    }
}

/// The instance VFX places for a default sprite material: `<material>.default`.
pub fn default_sprite_instance_name(blend: SpriteBlend) -> String {
    format!("{}.default", default_sprite_material_name(blend))
}

/// The soft dot: `radial = 1 − SmoothStep(0.5, 1.0, Length(TexCoord · 2 − 1))`. Alpha and
/// Additive: `base = VertexColor.rgb`, `opacity = VertexColor.a · radial`. Premultiplied:
/// `base = VertexColor.rgb · radial`, `opacity = VertexColor.a · radial`. Particle domain,
/// unlit, in the blend.
fn sprite_material(blend: SpriteBlend) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let constant = |g: &mut MaterialGraph, v: &[f32]| -> NodeId {
        g.add(NodeOp::Constant { value: v.to_vec() })
    };
    let binary = |g: &mut MaterialGraph, op: NodeOp, a: (NodeId, &str), b: (NodeId, &str)| {
        let n = g.add(op);
        g.connect(a.0, a.1, n, "a");
        g.connect(b.0, b.1, n, "b");
        n
    };
    let uv = g.add(NodeOp::TexCoord);
    let two = constant(&mut g, &[2.0]);
    let one = constant(&mut g, &[1.0]);
    let doubled = binary(&mut g, NodeOp::Multiply, (uv, "out"), (two, "out"));
    let centred = binary(&mut g, NodeOp::Subtract, (doubled, "out"), (one, "out"));
    let r = g.add(NodeOp::Length);
    g.connect(centred, "out", r, "x");
    let low = constant(&mut g, &[0.5]);
    let edge = g.add(NodeOp::SmoothStep);
    g.connect(low, "out", edge, "low");
    g.connect(one, "out", edge, "high");
    g.connect(r, "out", edge, "x");
    let radial = g.add(NodeOp::OneMinus);
    g.connect(edge, "out", radial, "x");
    let colour = g.add(NodeOp::VertexColor);
    let opacity = binary(&mut g, NodeOp::Multiply, (colour, "a"), (radial, "out"));
    g.connect_output(opacity, "out", "opacity");
    if blend == SpriteBlend::Premultiplied {
        let base = binary(&mut g, NodeOp::Multiply, (colour, "rgb"), (radial, "out"));
        g.connect_output(base, "out", "base_color");
    } else {
        g.connect_output(colour, "rgb", "base_color");
    }
    let mut material = Material::new(default_sprite_material_name(blend), g);
    material.particle = ParticleOptions {
        lighting: ParticleLighting::Unlit,
        blend: match blend {
            SpriteBlend::Alpha => ParticleBlend::Alpha,
            SpriteBlend::Additive => ParticleBlend::Additive,
            SpriteBlend::Premultiplied => ParticleBlend::Premultiplied,
        },
    };
    material
}

/// `vfx.sprite.alpha`, `vfx.sprite.additive`, `vfx.sprite.premultiplied` (Particle, Unlit,
/// their blend): the sprites of an effect without a material, today's soft dot.
pub fn default_sprite_materials() -> [Material; 3] {
    [
        SpriteBlend::Alpha,
        SpriteBlend::Additive,
        SpriteBlend::Premultiplied,
    ]
    .map(sprite_material)
}

/// The CPU copy of the lit entry and of how the rasteriser interpolates a sprite: the goldens'
/// reference. The fragment twin is `euc_materials::particle::twin`.
pub mod twin {
    use euc_math::Vec3;
    use euc_renderer::forward_light::twin::{
        direct, irradiance_from, volume_irradiance, volume_isotropic, ForwardInputs,
    };
    use euc_renderer::ForwardLight;

    /// The camera axes the stage uses: right and up rows of view_m, position relative to the
    /// origin.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SpriteCamera {
        pub position: Vec3,
        pub right: Vec3,
        pub up: Vec3,
    }

    /// The quad's corners, counter-clockwise from the bottom left.
    pub const CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];

    /// Where corner `c` of a sprite of diameter `size` at `centre` is.
    pub fn corner(cam: &SpriteCamera, centre: Vec3, size: f32, c: [f32; 2]) -> Vec3 {
        centre + (cam.right * c[0] + cam.up * c[1]) * (size * 0.5)
    }

    /// `vfx_bent_normal`: the camera direction bent toward the corner's side by `bend`.
    pub fn bent_normal(to_cam: Vec3, right: Vec3, up: Vec3, c: [f32; 2], bend: f32) -> Vec3 {
        let side = (right * c[0] + up * c[1]).normalize_or_zero();
        to_cam.lerp(side, bend.clamp(0.0, 1.0)).normalize_or_zero()
    }

    /// vs_vfx_sprite_lit's lighting at one corner:
    /// `direct(light, inputs, n, v, [1; 3], 1.0, 0.0).0 + irradiance_from(light, inputs.probe, n) / π`.
    pub fn corner_lighting(
        light: &ForwardLight,
        inputs: &ForwardInputs<'_>,
        n: Vec3,
        v: Vec3,
    ) -> [f32; 3] {
        let (diffuse, _) = direct(light, inputs, n, v, [1.0; 3], 1.0, 0.0);
        let ambient = irradiance_from(light, inputs.probe.as_ref(), n);
        std::array::from_fn(|i| diffuse[i] + ambient[i] / std::f32::consts::PI)
    }

    /// `vfx_quad_tangent` (VFX-17): the tangent, and the sign that makes `cross(n, tangent)`
    /// times it point where `uv.y` decreases, of a quad seen from `to_cam` whose `uv.x`
    /// increases along `du` and `uv.y` along `dv`. A sprite's are the camera's right and down.
    pub fn quad_tangent(to_cam: Vec3, du: Vec3, dv: Vec3) -> (Vec3, f32) {
        let sign = if to_cam.cross(du).dot(dv) > 0.0 {
            -1.0
        } else {
            1.0
        };
        (du.normalize_or_zero(), sign)
    }

    /// The base normal at quad coordinate `c` of a sprite lit at each pixel (VFX-17): the
    /// corners' [`bent_normal`]s interpolated as the rasteriser does, normalised, or `view_dir`
    /// where they cancel.
    pub fn pixel_normal(
        cam: &SpriteCamera,
        to_cam: Vec3,
        bend: f32,
        c: [f32; 2],
        view_dir: Vec3,
    ) -> Vec3 {
        let normals = CORNERS.map(|q| {
            let n = bent_normal(to_cam, cam.right, cam.up, q, bend);
            [n.x, n.y, n.z]
        });
        let [x, y, z] = interpolate(normals, c);
        let n = Vec3::new(x, y, z);
        if n.dot(n) > 1e-12 {
            n.normalize_or_zero()
        } else {
            view_dir
        }
    }

    /// `mat_perturb_normal` with a stored tangent: the material's tangent-space normal `m` in
    /// the frame of the base normal `n` and [`quad_tangent`]'s `(tangent, sign)`. The light at a
    /// pixel is then [`corner_lighting`] along it: the same quantity, evaluated there.
    pub fn perturb_normal(n: Vec3, (tangent, sign): (Vec3, f32), m: [f32; 3]) -> Vec3 {
        let t = (tangent - n * n.dot(tangent)).normalize_or_zero();
        let b = n.cross(t) * sign;
        (t * m[0] + b * m[1] + n * m[2]).normalize_or_zero()
    }

    /// The volume entries' lighting at one vertex (VFX-27), given the lighting volume's
    /// coefficients there (`volume_sample` of the read-back volume at the vertex):
    /// `volume_irradiance(light, cell, n) / π`, or with `isotropic` `volume_isotropic`.
    pub fn corner_lighting_volume(
        light: &ForwardLight,
        cell: &[[f32; 4]; 4],
        n: Vec3,
        isotropic: bool,
    ) -> [f32; 3] {
        if isotropic {
            volume_isotropic(light, cell)
        } else {
            volume_irradiance(light, cell, n).map(|c| c / std::f32::consts::PI)
        }
    }

    /// What the rasteriser gives at quad coordinate c ∈ [-1, 1]² from the four corner values:
    /// the triangle (-1,-1),(1,-1),(1,1) where c.x ≥ c.y, weights ((1−x)/2, (x−y)/2, (1+y)/2);
    /// else (-1,-1),(1,1),(-1,1), weights ((1−y)/2, (1+x)/2, (y−x)/2). Exact because the four
    /// corners share one view depth, so perspective-correct interpolation is affine on the quad.
    pub fn interpolate(values: [[f32; 3]; 4], c: [f32; 2]) -> [f32; 3] {
        let [x, y] = c;
        let (corners, weights) = if x >= y {
            ([0, 1, 2], [(1.0 - x) / 2.0, (x - y) / 2.0, (1.0 + y) / 2.0])
        } else {
            ([0, 2, 3], [(1.0 - y) / 2.0, (1.0 + x) / 2.0, (y - x) / 2.0])
        };
        std::array::from_fn(|i| {
            corners
                .iter()
                .zip(weights)
                .map(|(&k, w)| values[k][i] * w)
                .sum()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::twin::*;
    use super::*;
    use euc_math::Vec3;

    #[test]
    fn twin_interpolates_like_the_rasteriser() {
        let values = [
            [1.0, 0.0, 0.0],
            [0.0, 2.0, 0.0],
            [0.0, 0.0, 3.0],
            [4.0, 4.0, 4.0],
        ];
        for (k, c) in CORNERS.iter().enumerate() {
            assert_eq!(interpolate(values, *c), values[k], "corner {k}");
        }
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5);
        // Continuous across the diagonal.
        for i in 0..=20 {
            let t = i as f32 / 10.0 - 1.0;
            let a = interpolate(values, [t + 1e-7, t]);
            let b = interpolate(values, [t, t + 1e-7]);
            assert!(close(a, b), "{t}: {a:?} {b:?}");
        }
        // Linear along each edge.
        for (from, to) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            let (p, q) = (CORNERS[from], CORNERS[to]);
            for i in 0..=8 {
                let t = i as f32 / 8.0;
                let c = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
                let want: [f32; 3] = std::array::from_fn(|k| {
                    values[from][k] + (values[to][k] - values[from][k]) * t
                });
                assert!(
                    close(interpolate(values, c), want),
                    "edge {from}-{to} at {t}"
                );
            }
        }
        let (to_cam, right, up) = (
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        assert_eq!(bent_normal(to_cam, right, up, [1.0, 1.0], 0.0), to_cam);
        let side = bent_normal(to_cam, right, up, [1.0, -1.0], 1.0);
        let want = Vec3::new(1.0, -1.0, 0.0).normalize_or_zero();
        assert!((side - want).length() < 1e-6, "{side:?}");
    }

    /// Top-level names in `wgsl`: the name after `fn`, `struct`, `const` or `var` on lines that
    /// start in column 0, binding attributes skipped.
    pub(crate) fn top_level_names(wgsl: &str) -> Vec<String> {
        let mut names = Vec::new();
        for line in wgsl.lines() {
            let mut rest = line;
            while let Some(after) = rest.strip_prefix('@') {
                rest = after.split_once(' ').map_or("", |(_, r)| r);
            }
            let rest = match rest.strip_prefix("var<") {
                Some(r) => r.split_once("> ").map_or("", |(_, name)| name),
                None => ["fn ", "struct ", "const ", "var "]
                    .iter()
                    .find_map(|k| rest.strip_prefix(k))
                    .unwrap_or(""),
            };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                names.push(name);
            }
        }
        names
    }

    /// The body of `fn name(` in `wgsl`, to its closing brace in column 0.
    fn body<'a>(wgsl: &'a str, name: &str) -> &'a str {
        let start = wgsl
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("{name}"));
        &wgsl[start..start + wgsl[start..].find("\n}\n").unwrap()]
    }

    #[test]
    fn every_stage_has_volume_entries_that_read_only_the_volume() {
        use crate::renderers::{beam_stage, mesh_stage, ribbon_stage};
        let light = body(STAGE_PRELUDE_WGSL, "vfx_light_volume");
        assert!(light.contains("fwd_volume_irradiance") && light.contains("fwd_volume_isotropic"));
        assert!(!light.contains("fwd_direct"), "{light}");
        for stage in [sprite_stage(), ribbon_stage(), beam_stage(), mesh_stage()] {
            let entries = stage.volume_entries.clone().expect("volume entries");
            assert_eq!(entries.irradiance, format!("{}_volume", stage.entry));
            assert_eq!(
                entries.isotropic,
                format!("{}_volume_isotropic", stage.entry)
            );
            for (entry, isotropic) in [(&entries.irradiance, false), (&entries.isotropic, true)] {
                assert!(
                    stage.wgsl.contains(&format!("@vertex\nfn {entry}(")),
                    "{entry}"
                );
                let text = body(&stage.wgsl, entry);
                assert!(
                    !text.contains("fwd_direct") && !text.contains("vfx_light("),
                    "{text}"
                );
                // The lighting is computed before the liveness test (GEOM-27).
                if stage.entry != "vs_vfx_sprite" {
                    let call = text
                        .find(&format!("vfx_light_volume(k.out, {isotropic})"))
                        .unwrap_or_else(|| panic!("{text}"));
                    assert!(call < text.find("k.live").unwrap(), "{text}");
                }
            }
        }
    }

    #[test]
    fn volume_lighting_twin_is_the_volume_readers() {
        use euc_renderer::forward_light::twin::{volume_irradiance, volume_isotropic};
        use euc_renderer::{ForwardDirectional, ForwardLight};
        let light = ForwardLight {
            directional: vec![ForwardDirectional {
                direction: Vec3::new(0.0, -1.0, 0.0),
                color: [3.0, 2.0, 1.0],
            }],
            ..ForwardLight::default()
        };
        let cell = [
            [1.0, 0.5, 0.25, 0.5],
            [0.1, 0.2, 0.0, 0.0],
            [0.0, -0.1, 0.3, 0.0],
            [0.2, 0.0, 0.1, 0.0],
        ];
        let n = Vec3::new(0.3, 0.8, -0.2).normalize_or_zero();
        let e = volume_irradiance(&light, &cell, n);
        let lit = corner_lighting_volume(&light, &cell, n, false);
        for c in 0..3 {
            assert!((lit[c] - e[c] / std::f32::consts::PI).abs() < 1e-6);
        }
        assert_eq!(
            corner_lighting_volume(&light, &cell, n, true),
            volume_isotropic(&light, &cell)
        );
        // Isotropic lighting does not depend on the normal.
        assert_eq!(
            corner_lighting_volume(&light, &cell, n, true),
            corner_lighting_volume(&light, &cell, n * -1.0, true)
        );
    }

    #[test]
    fn every_stage_has_a_pixel_part_and_none_lights() {
        for stage in crate::renderers::particle_stages() {
            let pixel = stage.pixel.expect("a pixel part");
            assert_eq!(pixel.entry, format!("{}_pixel", stage.entry));
            assert!(pixel
                .wgsl
                .contains(&format!("@vertex\nfn {}(", pixel.entry)));
            let lights = pixel.wgsl.contains("fwd_") || pixel.wgsl.contains("vfx_light");
            assert!(!lights, "{}: the fragment lights it", stage.name);
            // Every other material's module is the stage without it.
            assert!(!stage.wgsl.contains("ParticlePixelVarying"));
            let names = top_level_names(&pixel.wgsl);
            let of_stage = top_level_names(&stage.wgsl);
            for name in &names {
                assert!(
                    ["vfx_", "vs_vfx_"].iter().any(|p| name.starts_with(p)),
                    "{name}"
                );
                assert!(!of_stage.contains(name), "{}: {name} twice", stage.name);
            }
        }
    }

    #[test]
    fn the_pixel_twin_keeps_the_material_convention() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let close = |a: Vec3, b: Vec3| assert!((a - b).length() < 1e-6, "{a:?} {b:?}");
        // Seen from +z: upright, a quarter turn, u flipped, and both.
        for (du, dv) in [(x, y * -1.0), (y, x), (x * -1.0, y * -1.0), (y * -1.0, x)] {
            let frame = quad_tangent(z, du, dv);
            close(perturb_normal(z, frame, [1.0, 0.0, 0.0]), du);
            close(perturb_normal(z, frame, [0.0, 1.0, 0.0]), dv * -1.0);
            close(perturb_normal(z, frame, [0.0, 0.0, 1.0]), z);
        }
        assert_eq!(quad_tangent(z, x, y * -1.0).1, 1.0);
        assert_eq!(quad_tangent(z, x * -1.0, y * -1.0).1, -1.0);
        let cam = SpriteCamera {
            position: z,
            right: x,
            up: y,
        };
        // A flat card faces the camera; a full bend cancels at the centre and faces the viewer.
        close(pixel_normal(&cam, z, 0.0, [0.3, -0.7], x), z);
        assert_eq!(pixel_normal(&cam, z, 1.0, [0.0, 0.0], z), z);
        // At a corner it is the corner's bent normal.
        close(
            pixel_normal(&cam, z, 0.6, CORNERS[2], z),
            bent_normal(z, x, y, CORNERS[2], 0.6),
        );
    }

    #[test]
    fn sprite_stage_identifiers_are_prefixed() {
        let names = top_level_names(&sprite_stage().wgsl);
        assert!(names.len() >= 20, "{names:?}");
        for name in [
            "vfx_params",
            "vfx_draw",
            "VfxCorner",
            "vs_vfx_sprite_lit",
            "VFX_PAGE",
        ] {
            assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
        }
        for name in &names {
            assert!(
                ["vfx_", "Vfx", "VFX_", "vs_vfx_"]
                    .iter()
                    .any(|p| name.starts_with(p)),
                "{name}"
            );
        }
        // The unlit entry runs no lighting code.
        let start = SPRITE_STAGE_WGSL.find("fn vs_vfx_sprite(").unwrap();
        let end = start + SPRITE_STAGE_WGSL[start..].find("\n}\n").unwrap();
        assert!(!SPRITE_STAGE_WGSL[start..end].contains("fwd_"));
        let corner_start = SPRITE_STAGE_WGSL.find("fn vfx_corner(").unwrap();
        let corner_end = corner_start + SPRITE_STAGE_WGSL[corner_start..].find("\n}\n").unwrap();
        assert!(!SPRITE_STAGE_WGSL[corner_start..corner_end].contains("fwd_"));
    }

    #[test]
    fn the_default_sprite_materials_compile_in_their_blends() {
        let blends = [
            ParticleBlend::Alpha,
            ParticleBlend::Additive,
            ParticleBlend::Premultiplied,
        ];
        for (material, blend) in default_sprite_materials().iter().zip(blends) {
            assert_eq!(material.graph.domain, MaterialDomain::Particle);
            assert_eq!(material.particle.lighting, ParticleLighting::Unlit);
            assert_eq!(material.particle.blend, blend);
            material
                .graph
                .compile(&euc_materials::CompileOptions::default())
                .unwrap_or_else(|e| panic!("{}: {e}", material.name));
        }
    }
}
