//! The lit and flipbook goldens' rig (VFX-07): a renderer with materials, any extra features,
//! VFX and the capture; floor and wall boxes; `ForwardFixture`, a test-local publisher of the
//! forward-lighting contract (as `euc_renderer/tests/forward_light.rs`); and the sprite side of
//! the CPU twin: which particles cover a pixel, where, and in what order they composite.

use std::sync::{Arc, Mutex};

use euc_materials::{
    MaterialDomain, MaterialFeature, MaterialGraph, MaterialRuntime, MaterialSettings, NodeOp,
    ParticleBlend, ParticleLighting, ParticleOptions, SharedRuntime,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, ForwardFroxels, ForwardLight, ForwardLocalLight,
    ForwardProbeGrid, ForwardViewLight, GraphBufferDesc, InsertionPoint, InstanceDesc, InstanceId,
    MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph,
    Renderer, RendererDesc, View, ViewId, ViewKind, FLAG_CAST_SHADOW, FORWARD_FROXEL_GRID,
    FORWARD_FROXEL_LIGHTS, FORWARD_KIND_POINT, FORWARD_KIND_SPOT, FORWARD_LIGHTS, FORWARD_PROBES,
    FORWARD_VIEW_LIGHT,
};
use euc_rhi::{AccessScope, Buffer, BufferDesc, BufferUsage, Device};
use euc_vfx::sprite::twin::SpriteCamera;
use euc_vfx::{sort_key, ParticleSample, Vfx, VfxFeature, VfxInstanceId};

use super::capture::{pixel_ray, Capture, Frame, OrientedBox};
use super::WAIT;

pub const SIZE: u32 = 64;
pub const FIXTURE: &str = "test.forward_fixture";
const STAGING: &str = "test.forward_fixture.staging";
const LIST: [u32; 2] = [0, 1];

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn v3(p: WorldPos) -> Vec3 {
    p.relative_to(WorldPos::ORIGIN)
}

/// What the fixture publishes, relative to the scene origin.
pub struct Published {
    pub view: ForwardViewLight,
    pub lights: Vec<ForwardLocalLight>,
    /// 9 entries per probe; entry 0's w is the probe's validity.
    pub probes: Vec<[f32; 4]>,
}

fn spot_cone(inner_deg: f32, outer_deg: f32) -> [f32; 4] {
    // As euc_lighting's spot_scale_offset.
    let cos_outer = outer_deg.to_radians().cos();
    let cos_inner = inner_deg.to_radians().cos();
    let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
    [cos_outer, scale, -cos_outer * scale, 0.0]
}

/// A point at (0.6, 1.5, 0.2) and a spot at (−0.8, 1.6, 0.5) aimed at the effect, both in
/// the one froxel; probes [2, 2, 2] from (−2, −1, −3), spacing 4, probe 7 invalid; no cascades.
pub fn published(origin: WorldPos) -> Published {
    let rel = |x: f64, y: f64, z: f64| at(x, y, z).relative_to(origin);
    let p = |v: Vec3, range: f32| [v.x, v.y, v.z, range];
    let spot = rel(-0.8, 1.6, 0.5);
    let axis = (rel(0.0, 0.9, -0.6) - spot).normalize_or_zero();
    let lights = vec![
        ForwardLocalLight {
            pos_range: p(rel(0.6, 1.5, 0.2), 6.0),
            color: [40.0, 36.0, 32.0, 0.0],
            dir_kind: [0.0, 0.0, 0.0, FORWARD_KIND_POINT as f32],
            cone: [-1.0, 0.0, 1.0, 0.0],
        },
        ForwardLocalLight {
            pos_range: p(spot, 8.0),
            color: [36.0, 48.0, 60.0, 0.0],
            dir_kind: [axis.x, axis.y, axis.z, FORWARD_KIND_SPOT as f32],
            cone: spot_cone(20.0, 35.0),
        },
    ];
    let mut probes = Vec::new();
    for i in 0..8 {
        let valid = if i == 7 { 0.0 } else { 1.0 };
        probes.push([0.20 + 0.02 * i as f32, 0.18, 0.15, valid]);
        probes.push([0.0; 4]);
        probes.push([0.03, 0.03, 0.05, 0.0]);
        probes.extend([[0.0; 4]; 6]);
    }
    let view = ForwardViewLight {
        froxels: Some(ForwardFroxels {
            dims: [1, 1, 1],
            max_per_froxel: 8,
            near_m: 0.05,
            far_m: 200.0,
            slice_scale: 1.0 / 4000f32.ln(),
            tile_px: 64,
        }),
        cascades: Vec::new(),
        shadow: Default::default(),
        probes: Some(ForwardProbeGrid {
            origin: rel(-2.0, -1.0, -3.0),
            spacing_m: 4.0,
            dims: [2, 2, 2],
            paged: false,
        }),
        sun_occlusion: None,
        probe_sun_shadow: false,
    };
    Published {
        view,
        lights,
        probes,
    }
}

fn bytes_of_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

struct Buffers {
    view_light: Buffer,
    lights: Buffer,
    grid: Buffer,
    staging: Buffer,
    probes: Buffer,
}

/// A white point light of [`ForwardFixture::lamps`]: radiant intensity `intensity`, 8 m range.
#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub at: WorldPos,
    pub intensity: f32,
}

/// [`published`] with its two lights replaced by at most two `lamps`, and no probes: the
/// ambient light is the scene's hemispheres.
pub fn published_lamps(origin: WorldPos, lamps: &[Lamp]) -> Published {
    assert!(lamps.len() <= LIST.len());
    let mut out = published(origin);
    out.view.probes = None;
    for (k, light) in out.lights.iter_mut().enumerate() {
        let lamp = lamps.get(k);
        let p = lamp.map_or(Vec3::ZERO, |l| l.at.relative_to(origin));
        let i = lamp.map_or(0.0, |l| l.intensity);
        *light = ForwardLocalLight {
            pos_range: [p.x, p.y, p.z, 8.0],
            color: [i, i, i, 0.0],
            dir_kind: [0.0, 0.0, 0.0, FORWARD_KIND_POINT as f32],
            cone: [-1.0, 0.0, 1.0, 0.0],
        };
    }
    out
}

/// Publishes [`published`] for every main view, and copies the froxel light list in from a
/// staging buffer at `PreDepth`, so the pass culls when nothing reads `forward.froxel_lights`.
#[derive(Clone, Default)]
pub struct ForwardFixture {
    buffers: Arc<Mutex<Option<Buffers>>>,
    /// When set, [`published_lamps`] of these is published instead, written again each frame
    /// so a test may move them, with a dim sky and no sun.
    pub lamps: Arc<Mutex<Option<Vec<Lamp>>>>,
}

impl ForwardFixture {
    fn buffers(
        &self,
        device: &Device,
        origin: WorldPos,
    ) -> (Buffer, Buffer, Buffer, Buffer, Buffer) {
        let mut slot = self.buffers.lock().unwrap();
        let b = slot.get_or_insert_with(|| {
            let data = published(origin);
            let make = |label: &str, bytes: &[u8], usage: BufferUsage| {
                let buffer = device
                    .create_buffer(&BufferDesc::new(
                        label,
                        bytes.len() as u64,
                        usage | BufferUsage::COPY_DST,
                    ))
                    .unwrap();
                device.write_buffer(buffer, 0, bytes).unwrap();
                buffer
            };
            let lights: Vec<u8> = data.lights.iter().flat_map(|l| l.to_bytes()).collect();
            let probes: Vec<u8> = data
                .probes
                .iter()
                .flat_map(|c| c.iter().flat_map(|f| f.to_le_bytes()))
                .collect();
            Buffers {
                view_light: make(
                    "test.forward.view_light",
                    &data.view.to_bytes(),
                    BufferUsage::UNIFORM,
                ),
                lights: make("test.forward.lights", &lights, BufferUsage::STORAGE),
                grid: make(
                    "test.forward.froxel_grid",
                    &bytes_of_words(&[0, LIST.len() as u32]),
                    BufferUsage::STORAGE,
                ),
                staging: make(
                    "test.forward.staging",
                    &bytes_of_words(&LIST),
                    BufferUsage::COPY_SRC,
                ),
                probes: make("test.forward.probes", &probes, BufferUsage::STORAGE),
            }
        });
        if let Some(lamps) = &*self.lamps.lock().unwrap() {
            let data = published_lamps(origin, lamps);
            let lights: Vec<u8> = data.lights.iter().flat_map(|l| l.to_bytes()).collect();
            device
                .write_buffer(b.view_light, 0, &data.view.to_bytes())
                .unwrap();
            device.write_buffer(b.lights, 0, &lights).unwrap();
        }
        (b.view_light, b.lights, b.grid, b.staging, b.probes)
    }
}

impl RenderFeature for ForwardFixture {
    fn name(&self) -> &'static str {
        FIXTURE
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        // The renderer's default sun, set before any feature prepares, would shine beside them.
        if self.lamps.lock().unwrap().is_some() {
            ctx.scene.set_forward_light(ForwardLight {
                directional: Vec::new(),
                sky_up: [0.05, 0.06, 0.08],
                sky_down: [0.03, 0.02, 0.01],
            });
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let (view_light, lights, grid, staging, probes) =
            self.buffers(ctx.device, ctx.scene.origin());
        graph.import_buffer(FORWARD_VIEW_LIGHT, view_light, AccessScope::UNIFORM);
        graph.import_buffer(FORWARD_FROXEL_GRID, grid, AccessScope::SHADER_READ);
        graph.create_buffer(
            FORWARD_FROXEL_LIGHTS,
            GraphBufferDesc {
                size: LIST.len() as u64 * 4,
            },
        );
        graph.import_buffer(STAGING, staging, AccessScope::COPY_SRC);
        graph.import_buffer(FORWARD_LIGHTS, lights, AccessScope::SHADER_READ);
        graph.import_buffer(FORWARD_PROBES, probes, AccessScope::SHADER_READ);
        graph.add_pass(FIXTURE, InsertionPoint::PreDepth, PassKind::Copy, |pass| {
            let src = pass
                .buffer(STAGING)
                .map(|b| pass.read_buffer(b, BufferRead::Copy));
            let dst = pass
                .buffer(FORWARD_FROXEL_LIGHTS)
                .map(|b| pass.write_buffer(b, BufferWrite::Copy));
            Box::new(move |ctx| {
                let (Some(src), Some(dst)) = (
                    src.and_then(|b| ctx.buffer(b)),
                    dst.and_then(|b| ctx.buffer(b)),
                ) else {
                    return;
                };
                ctx.encoder
                    .copy_buffer(src, 0, dst, 0, LIST.len() as u64 * 4);
            })
        });
    }
}

pub struct Rig {
    pub r: Renderer,
    pub runtime: SharedRuntime,
    pub vfx: Vfx,
    pub capture: Capture,
    pub boxes: Vec<(OrientedBox, InstanceId)>,
    pub view: View,
}

impl Rig {
    /// Materials, `extra`, VFX, then the capture; the camera of the lit golden.
    pub fn new(extra: Vec<Box<dyn RenderFeature>>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
            .expect("materials")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        for feature in extra {
            r.add_feature(feature).expect("feature");
        }
        let feature = VfxFeature::new(runtime.clone());
        let vfx = feature.vfx();
        r.add_feature(Box::new(feature)).expect("vfx");
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).expect("capture");
        Some(Self {
            r,
            runtime,
            vfx,
            capture,
            boxes: Vec::new(),
            view: camera(),
        })
    }

    /// An opaque `cube(0.5)` scaled by `scale` at `position`.
    pub fn add_box(&mut self, position: Vec3, scale: Vec3) -> InstanceId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            geometry,
            at(position.x as f64, position.y as f64, position.z as f64),
        );
        desc.scale = scale;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        let id = scene.spawn(desc).unwrap();
        self.boxes.push((
            OrientedBox {
                position,
                rotation: Quat::IDENTITY,
                scale,
            },
            id,
        ));
        id
    }

    /// The floor scaled (20, 1, 20) at (0, −0.5, 0) and the wall scaled (6, 3, 1) at
    /// (0, 1.5, −2.5).
    pub fn floor_and_wall(&mut self) {
        self.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0));
        self.add_box(Vec3::new(0.0, 1.5, -2.5), Vec3::new(6.0, 3.0, 1.0));
    }

    /// Renders step `k` (time k / 60) and waits for the GPU.
    pub fn frame(&mut self, k: u32) {
        let view = self.view.clone();
        self.r
            .render_and_capture_at(std::slice::from_ref(&view), view.id, k as f32 / 60.0)
            .expect("frame");
        self.r.device().wait_idle().expect("idle");
    }

    pub fn read(&self) -> Frame {
        self.capture.read(self.r.device(), ViewId(0))
    }

    pub fn wait(&self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
    }

    pub fn counter(&self, feature: &str, name: &str) -> u64 {
        self.r
            .feature_counters(feature)
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }

    pub fn particles(&self, id: VfxInstanceId) -> Vec<ParticleSample> {
        self.vfx.read_particles(self.r.device(), id).expect("read")
    }
}

/// At (0, 1.0, 2.5) looking at (0, 0.9, −0.6).
pub fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 2.5), 1.0, SIZE, SIZE).looking_at(at(0.0, 0.9, -0.6))
}

/// The axes the sprite stage reads from the view matrix.
pub fn sprite_camera(view: &View) -> SpriteCamera {
    SpriteCamera {
        position: view.position.relative_to(WorldPos::ORIGIN),
        right: view.rotation.rotate(Vec3::new(1.0, 0.0, 0.0)),
        up: view.rotation.rotate(Vec3::new(0.0, 1.0, 0.0)),
    }
}

/// A Particle-domain material: `base = VertexColor.rgb`, `opacity = VertexColor.a`.
pub fn vertex_colour_material(
    name: &str,
    lighting: ParticleLighting,
    blend: ParticleBlend,
) -> euc_materials::Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    g.connect_output(colour, "a", "opacity");
    let mut material = euc_materials::Material::new(name, g);
    material.particle = ParticleOptions { lighting, blend };
    material
}

/// One drawn particle as the twin sees it.
#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    pub centre: Vec3,
    pub size: f32,
    pub sample: ParticleSample,
    /// Its run's slot, which leads its sort key.
    pub slot: u32,
    pub color: [f32; 4],
}

impl Sprite {
    pub fn key(&self, cam: &SpriteCamera) -> u32 {
        sort_key(self.slot, (self.centre - cam.position).length())
    }
}

pub fn sprites(samples: &[ParticleSample], slot: u32, color: [f32; 4]) -> Vec<Sprite> {
    samples
        .iter()
        .map(|s| Sprite {
            centre: s.position,
            size: s.size,
            sample: *s,
            slot,
            color,
        })
        .collect()
}

/// Where the ray through pixel `i` meets sprite `s`'s quad, as quad coordinates in [−1, 1]².
pub fn quad_coord(view: &View, cam: &SpriteCamera, s: &Sprite, i: usize) -> Option<[f32; 2]> {
    let (x, y) = (i as u32 % view.width, i as u32 / view.width);
    let (o, d) = pixel_ray(view, WorldPos::ORIGIN, x, y);
    let back = cam.right.cross(cam.up);
    let denom = d.dot(back);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (s.centre - o).dot(back) / denom;
    if t <= 0.0 {
        return None;
    }
    let q = o + d * t - s.centre;
    let half = s.size * 0.5;
    let c = [q.dot(cam.right) / half, q.dot(cam.up) / half];
    c.iter().all(|v| v.abs() <= 1.0).then_some(c)
}

/// The sprites covering pixel `i`, in composite order (descending sort key), with their quad
/// coordinates; `None` when the pixel is skipped: a cover within 0.1 of its quad's edge, or two
/// covers with equal keys (the bitonic sort is not stable).
pub fn covers(
    view: &View,
    cam: &SpriteCamera,
    sprites: &[Sprite],
    i: usize,
) -> Option<Vec<(usize, [f32; 2])>> {
    let mut out: Vec<(usize, [f32; 2])> = sprites
        .iter()
        .enumerate()
        .filter_map(|(k, s)| quad_coord(view, cam, s, i).map(|c| (k, c)))
        .collect();
    if out
        .iter()
        .any(|(_, c)| c[0].abs() > 0.9 || c[1].abs() > 0.9)
    {
        return None;
    }
    out.sort_by_key(|(k, _)| std::cmp::Reverse(sprites[*k].key(cam)));
    if out
        .windows(2)
        .any(|w| sprites[w[0].0].key(cam) == sprites[w[1].0].key(cam))
    {
        return None;
    }
    Some(out)
}

/// The quad's uv at coordinate c, as the stage writes it.
pub fn uv_of(c: [f32; 2]) -> [f32; 2] {
    [c[0] * 0.5 + 0.5, 0.5 - c[1] * 0.5]
}

/// `|gpu − twin| > tolerance` in some RGB channel.
pub fn differs(a: [f32; 4], b: [f32; 4], tolerance: f32) -> bool {
    (0..3).any(|c| (a[c] - b[c]).abs() > tolerance)
}

/// Pixels covered by no sprite are bit-identical between `post` and `pre`.
pub fn assert_uncovered_unchanged(
    view: &View,
    cam: &SpriteCamera,
    sprites: &[Sprite],
    pre: &[[f32; 4]],
    post: &[[f32; 4]],
) {
    for i in 0..post.len() {
        if sprites
            .iter()
            .all(|s| quad_coord(view, cam, s, i).is_none())
        {
            assert_eq!(
                post[i].map(f32::to_bits),
                pre[i].map(f32::to_bits),
                "uncovered pixel {i} changed"
            );
        }
    }
}
