//! The decal and particle rig (MAT-07): a renderer with the material feature and a G-buffer
//! capture, axis-aligned boxes to place and ray-cast, the decoding the CPU twins need, and
//! decal A's graph, which `tests/visbuffer.rs` also draws.

use std::time::Duration;

use euc_materials::{
    MaterialDomain, MaterialFeature, MaterialGraph, MaterialRuntime, MaterialSettings, NodeId,
    NodeOp, SharedRuntime,
};
use euc_math::{DVec3, Quat, Vec3, Vec4, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialId, MeshData, RenderFeature, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

use super::capture::{Frame, GBufferCapture};

pub const SIZE: u32 = 64;
pub const WAIT: Duration = Duration::from_secs(120);

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn settings() -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    }
}

/// −90° about X: a decal box whose −Z points down, projecting onto floors.
pub fn down() -> Quat {
    Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2)
}

/// An axis-aligned box in the scene, for ray casting.
#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
    pub instance: InstanceId,
}

pub struct Scene {
    pub r: Renderer,
    pub runtime: SharedRuntime,
    pub capture: GBufferCapture,
    pub boxes: Vec<Aabb>,
}

impl Scene {
    /// The renderer with the material feature, any `extra` features, then the capture.
    pub fn new(
        settings: MaterialSettings,
        hdr: bool,
        extra: impl FnOnce(&SharedRuntime) -> Vec<Box<dyn RenderFeature>>,
    ) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(&device, settings)
            .expect("runtime")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        for feature in extra(&runtime) {
            r.add_feature(feature).expect("feature");
        }
        let capture = if hdr {
            GBufferCapture::new().with_hdr()
        } else {
            GBufferCapture::new()
        };
        r.add_feature(Box::new(capture.clone())).expect("capture");
        Some(Self {
            r,
            runtime,
            capture,
            boxes: Vec::new(),
        })
    }

    /// A `cube(0.5)` scaled by `scale` at `centre`, drawn with `material`.
    pub fn spawn_box(&mut self, centre: Vec3, scale: Vec3, material: MaterialId) -> InstanceId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let mut desc = InstanceDesc::new(
            geometry,
            at(
                f64::from(centre.x),
                f64::from(centre.y),
                f64::from(centre.z),
            ),
        );
        desc.scale = scale;
        desc.material = material;
        let instance = scene.spawn(desc).unwrap();
        let half = scale * 0.5;
        self.boxes.push(Aabb {
            min: centre - half,
            max: centre + half,
            instance,
        });
        instance
    }

    pub fn slot(&self, instance: InstanceId) -> u32 {
        self.r.scene().slot(instance).expect("slot")
    }

    pub fn render(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }

    pub fn wait(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
    }

    pub fn read(&self) -> Frame {
        self.capture.read(self.r.device())
    }

    /// Waits for pipelines, renders two frames and reads the second.
    pub fn settle(&mut self, view: &View) -> Frame {
        self.wait();
        self.render(view);
        self.render(view);
        self.read()
    }
}

pub fn view(eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(target)
}

/// The world-space ray through pixel `(x, y)`'s centre, with positions relative to `origin`.
pub fn ray(view: &View, origin: WorldPos, x: u32, y: u32) -> (Vec3, Vec3) {
    let inv = view.view_proj(origin).inverse().expect("invertible");
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let point = |z: f32| {
        let h = inv.mul_vec4(Vec4::new(ndc_x, ndc_y, z, 1.0));
        Vec3::new(h.x / h.w, h.y / h.w, h.z / h.w)
    };
    // Reverse-Z: 1 is the near plane.
    let near = point(1.0);
    let far = point(0.5);
    (near, (far - near).normalize_or_zero())
}

/// The pixel a world point (relative to the world origin) projects to.
pub fn pixel_of(view: &View, point: Vec3) -> (u32, u32) {
    let ndc = view.view_proj(WorldPos::ORIGIN).project_point(point);
    let x = ((ndc.x * 0.5 + 0.5) * view.width as f32) as u32;
    let y = ((0.5 - ndc.y * 0.5) * view.height as f32) as u32;
    (x.min(view.width - 1), y.min(view.height - 1))
}

/// The nearest box the ray hits: `(t, point, outward normal, box index)`.
pub fn hit(boxes: &[Aabb], (o, d): (Vec3, Vec3)) -> Option<(f32, Vec3, Vec3, usize)> {
    let mut best: Option<(f32, Vec3, Vec3, usize)> = None;
    for (index, b) in boxes.iter().enumerate() {
        let (mut t0, mut t1) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut normal = Vec3::ZERO;
        let axes = [
            (o.x, d.x, b.min.x, b.max.x, Vec3::new(1.0, 0.0, 0.0)),
            (o.y, d.y, b.min.y, b.max.y, Vec3::new(0.0, 1.0, 0.0)),
            (o.z, d.z, b.min.z, b.max.z, Vec3::new(0.0, 0.0, 1.0)),
        ];
        let mut ok = true;
        for (o, d, lo, hi, axis) in axes {
            if d.abs() < 1e-9 {
                if o < lo || o > hi {
                    ok = false;
                }
                continue;
            }
            let (a, c) = ((lo - o) / d, (hi - o) / d);
            let (near, far, n) = if a < c {
                (a, c, axis * -1.0)
            } else {
                (c, a, axis)
            };
            if near > t0 {
                t0 = near;
                normal = n;
            }
            t1 = t1.min(far);
        }
        if !ok || t0 > t1 || t0 <= 0.0 {
            continue;
        }
        if best.is_none_or(|(t, ..)| t0 < t) {
            best = Some((t0, o + d * t0, normal, index));
        }
    }
    best
}

/// True when the 3 × 3 ids around `(x, y)` differ (or reach the image edge).
pub fn neighbourhood_edge(frame: &Frame, x: u32, y: u32) -> bool {
    if x == 0 || y == 0 || x + 1 >= frame.width || y + 1 >= frame.height {
        return true;
    }
    let id = frame.ids[(y * frame.width + x) as usize];
    (y - 1..=y + 1)
        .any(|yy| (x - 1..=x + 1).any(|xx| frame.ids[(yy * frame.width + xx) as usize] != id))
}

pub fn srgb_decode(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn srgb_encode(linear: f32) -> u8 {
    let l = linear.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0 + 0.5) as u8
}

pub fn oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

/// The f32 bits of decoded f16 texels: f16 to f32 is exact and injective.
pub fn bits(v: [f32; 4]) -> [u32; 4] {
    v.map(f32::to_bits)
}

/// The particle tests' vertex stage: camera-facing quads from a storage buffer of
/// `TestParticle`s at group 1, six vertices each, drawn one instance per particle.
pub const TEST_QUADS_WGSL: &str = r#"
struct TestParticle {
    centre_size: vec4<f32>,
    color: vec4<f32>,
    // rgb lighting, soft_m
    lighting_soft: vec4<f32>,
    // age, random, frame blend, 0
    misc: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> test_particles: array<TestParticle>;

@vertex
fn vs_test_quads(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticleVarying {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5));
    let c = corners[vi];
    let p = test_particles[ii];
    let right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    let up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let back = vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    let world = p.centre_size.xyz + (right * c.x + up * c.y) * p.centre_size.w;
    var out: ParticleVarying;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(c.x + 0.5, 0.5 - c.y);
    out.uv1 = out.uv;
    out.color = p.color;
    out.world = world;
    out.lighting = p.lighting_soft.xyz;
    out.misc = vec4<f32>(p.lighting_soft.w, p.misc.x, p.misc.y, p.misc.z);
    out.normal = back;
    return out;
}
"#;

pub fn test_quads() -> euc_materials::ParticleVertexStage {
    use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ShaderStages};
    euc_materials::ParticleVertexStage {
        name: "test_quads".into(),
        wgsl: TEST_QUADS_WGSL.into(),
        entry: "vs_test_quads".into(),
        lit_entry: None,
        volume_entries: None,
        pixel: None,
        layout: BindGroupLayoutDesc::new(
            "test.particles",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX,
                BindingType::STORAGE_READ,
            )],
        ),
        topology: euc_rhi::PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

/// `test_quads` with its entry's body as `test_quad`, so other entries can call it.
pub fn test_quads_callable() -> euc_materials::ParticleVertexStage {
    let mut stage = test_quads();
    stage.wgsl = stage
        .wgsl
        .replace(
            "@vertex\nfn vs_test_quads(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32)",
            "fn test_quad(vi: u32, ii: u32)",
        )
        + r#"
@vertex
fn vs_test_quads(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticleVarying {
    return test_quad(vi, ii);
}
"#;
    stage
}

/// `test_quads` with a lit entry that lights every vertex (2, 2, 2) and reads the forward
/// lighting, so the lit group 2 must be bound.
pub fn lit_test_quads() -> euc_materials::ParticleVertexStage {
    let mut stage = test_quads_callable();
    stage.name = "test_quads_lit".into();
    stage.wgsl.push_str(
        r#"
@vertex
fn vs_test_quads_lit(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticleVarying {
    var out = test_quad(vi, ii);
    let ambient = fwd_ambient_irradiance(out.world, out.normal);
    out.lighting = vec3<f32>(2.0) + min(ambient, vec3<f32>(0.0));
    return out;
}
"#,
    );
    stage.lit_entry = Some("vs_test_quads_lit".into());
    stage
}

/// [`lit_test_quads`] with a pixel part (VFX-17) that turns its quad by a particle's `lighting`
/// lanes: x is the roll in quarter turns, y is 1 to flip `u`.
pub fn pixel_test_quads() -> euc_materials::ParticleVertexStage {
    let mut stage = lit_test_quads();
    stage.name = "test_quads_turned".into();
    stage.pixel = Some(euc_materials::ParticlePixelStage {
        wgsl: r#"
@vertex
fn vs_test_quads_pixel(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticlePixelVarying {
    let flat_quad = test_quad(vi, ii);
    let p = test_particles[ii];
    let c = vec2<f32>(flat_quad.uv.x - 0.5, 0.5 - flat_quad.uv.y);
    let right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    let up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let roll = p.lighting_soft.x * 1.5707964;
    let ax = right * cos(roll) + up * sin(roll);
    let ay = up * cos(roll) - right * sin(roll);
    let flip = 1.0 - 2.0 * p.lighting_soft.y;
    var out: ParticlePixelVarying;
    out.world = p.centre_size.xyz + (ax * c.x + ay * c.y) * p.centre_size.w;
    out.clip = u_view.view_proj * vec4<f32>(out.world, 1.0);
    out.uv = vec2<f32>(c.x * flip + 0.5, 0.5 - c.y);
    out.uv1 = out.uv;
    out.color = flat_quad.color;
    out.lighting = vec3<f32>(0.0);
    out.misc = flat_quad.misc;
    out.normal = flat_quad.normal;
    out.frame_size = vec2<f32>(1.0);
    out.tangent = vec4<f32>(ax * flip, flip);
    return out;
}
"#
        .into(),
        entry: "vs_test_quads_pixel".into(),
    });
    stage
}

// ---- Graphs ----

pub fn constant(g: &mut MaterialGraph, value: &[f32]) -> NodeId {
    g.add(NodeOp::Constant {
        value: value.to_vec(),
    })
}

pub fn binary(g: &mut MaterialGraph, op: NodeOp, a: NodeId, b: NodeId) -> NodeId {
    let n = g.add(op);
    g.connect(a, "out", n, "a");
    g.connect(b, "out", n, "b");
    n
}

pub fn unary(g: &mut MaterialGraph, op: NodeOp, x: NodeId) -> NodeId {
    let n = g.add(op);
    g.connect(x, "out", n, "x");
    n
}

pub fn swizzle(g: &mut MaterialGraph, x: NodeId, mask: &str) -> NodeId {
    unary(g, NodeOp::Swizzle { mask: mask.into() }, x)
}

/// Decal A: a blue-to-red ramp along U, a tilted normal, glowing towards V = 1, and a soft
/// disc of opacity.
pub fn graph_a() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    let uv = g.add(NodeOp::TexCoord);
    let u = swizzle(&mut g, uv, "x");
    let v = swizzle(&mut g, uv, "y");
    let red = constant(&mut g, &[0.9, 0.2, 0.1]);
    let blue = constant(&mut g, &[0.1, 0.3, 0.9]);
    let base = g.add(NodeOp::Lerp);
    g.connect(red, "out", base, "a");
    g.connect(blue, "out", base, "b");
    g.connect(u, "out", base, "t");
    g.connect_output(base, "out", "base_color");
    let half = constant(&mut g, &[0.5, 0.5]);
    let centred = binary(&mut g, NodeOp::Subtract, uv, half);
    let tilt = constant(&mut g, &[0.8]);
    let scaled = binary(&mut g, NodeOp::Multiply, centred, tilt);
    let sx = swizzle(&mut g, scaled, "x");
    let sy = swizzle(&mut g, scaled, "y");
    let one = constant(&mut g, &[1.0]);
    let combined = g.add(NodeOp::Combine);
    g.connect(sx, "out", combined, "x");
    g.connect(sy, "out", combined, "y");
    g.connect(one, "out", combined, "z");
    let normal = unary(&mut g, NodeOp::Normalize, combined);
    g.connect_output(normal, "out", "normal");
    let rough = constant(&mut g, &[0.2]);
    g.connect_output(rough, "out", "roughness");
    let metal = constant(&mut g, &[0.7]);
    g.connect_output(metal, "out", "metallic");
    let glow = constant(&mut g, &[0.5, 0.2, 0.0]);
    let emissive = binary(&mut g, NodeOp::Multiply, glow, v);
    g.connect_output(emissive, "out", "emissive");
    let length = unary(&mut g, NodeOp::Length, centred);
    let edge = constant(&mut g, &[0.5]);
    let inside = binary(&mut g, NodeOp::Subtract, edge, length);
    let eight = constant(&mut g, &[8.0]);
    let sharp = binary(&mut g, NodeOp::Multiply, inside, eight);
    let opacity = unary(&mut g, NodeOp::Saturate, sharp);
    g.connect_output(opacity, "out", "opacity");
    g
}
