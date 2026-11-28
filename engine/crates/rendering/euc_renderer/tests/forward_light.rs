//! GPU tests of forward lighting v2 (LGT-14) on whatever adapter is present (lavapipe in CI).
//! Each test returns early when there is no adapter. A test-local feature publishes the
//! forward-lighting contract by hand, and the translucent pane is compared texel by texel with
//! `translucency::twin::shade_with` over the opaque frame captured with the pane hidden.

mod common;

use std::sync::{Arc, Mutex};

use common::{depth_of, neighbourhood_edge, pixel_ray, within, Capture, OrientedBox};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::forward_light::twin as fwd;
use euc_renderer::translucency::twin::{self, ForwardInputs, Surface};
use euc_renderer::translucency::DEFAULT_OPTIONS;
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, ForwardFroxels, ForwardLight, ForwardLocalLight,
    ForwardProbeGrid, ForwardViewLight, GraphBufferDesc, InsertionPoint, InstanceDesc, InstanceId,
    MaterialParams, MeshData, PassKind, RenderFeature, RenderGraph, Renderer, RendererDesc, View,
    ViewId, ViewKind, FLAG_CAST_SHADOW, FLAG_HIDDEN, FORWARD_AREA_TWO_SIDED, FORWARD_FROXEL_GRID,
    FORWARD_FROXEL_LIGHTS, FORWARD_KIND_DISC, FORWARD_KIND_POINT, FORWARD_KIND_QUAD,
    FORWARD_KIND_SPOT, FORWARD_LIGHTS, FORWARD_PROBES, FORWARD_VIEW_LIGHT,
    MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{AccessScope, Buffer, BufferDesc, BufferUsage, Device};

const SIZE: u32 = 64;
const FIXTURE: &str = "test.forward_fixture";
const STAGING: &str = "test.forward_fixture.staging";
const LIST: [u32; 4] = [0, 1, 2, 3];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// What the fixture publishes, in world space.
struct Published {
    view: ForwardViewLight,
    lights: Vec<ForwardLocalLight>,
    /// 9 entries per probe; entry 0's w is the probe's validity.
    probes: Vec<[f32; 4]>,
}

fn spot_cone(inner_deg: f32, outer_deg: f32) -> [f32; 4] {
    // As euc_lighting's spot_scale_offset.
    let cos_outer = outer_deg.to_radians().cos();
    let cos_inner = inner_deg.to_radians().cos();
    let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
    [cos_outer, scale, -cos_outer * scale, 0.0]
}

fn published(origin: WorldPos) -> Published {
    let rel = |x: f64, y: f64, z: f64| at(x, y, z).relative_to(origin);
    let p = |v: Vec3, range: f32| [v.x, v.y, v.z, range];
    let point = rel(0.8, 1.4, 0.0);
    let spot = rel(-0.9, 1.6, 0.4);
    let axis = (rel(0.0, 0.8, -1.0) - spot).normalize_or_zero();
    let lights = vec![
        ForwardLocalLight {
            pos_range: p(point, 6.0),
            color: [40.0, 36.0, 32.0, 0.0],
            dir_kind: [0.0, 0.0, 0.0, FORWARD_KIND_POINT as f32],
            cone: [-1.0, 0.0, 1.0, 0.0],
        },
        ForwardLocalLight {
            pos_range: p(spot, 8.0),
            color: [48.0, 64.0, 80.0, 0.0],
            dir_kind: [axis.x, axis.y, axis.z, FORWARD_KIND_SPOT as f32],
            cone: spot_cone(15.0, 30.0),
        },
        ForwardLocalLight {
            pos_range: p(rel(0.3, 0.2, -0.3), 4.0),
            color: [30.0, 30.0, 30.0, FORWARD_AREA_TWO_SIDED as f32],
            dir_kind: [0.0, 0.1, 0.0, FORWARD_KIND_QUAD as f32],
            cone: [0.2, 0.0, 0.0, 0.0],
        },
        ForwardLocalLight {
            pos_range: p(rel(-0.4, 1.9, -0.6), 5.0),
            color: [25.0, 25.0, 25.0, 0.0],
            dir_kind: [0.0, -1.0, 0.0, FORWARD_KIND_DISC as f32],
            cone: [0.15, 0.0, 0.0, 0.0],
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

/// Publishes the forward names (all but the cascades; with `all` false only the view light and
/// the froxels) for every main view, and copies the froxel light list in from a staging buffer
/// at `PreDepth`.
#[derive(Clone)]
struct ForwardFixture {
    all: bool,
    buffers: Arc<Mutex<Option<Buffers>>>,
}

impl ForwardFixture {
    fn new(all: bool) -> Self {
        Self {
            all,
            buffers: Arc::default(),
        }
    }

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
        (b.view_light, b.lights, b.grid, b.staging, b.probes)
    }
}

impl RenderFeature for ForwardFixture {
    fn name(&self) -> &'static str {
        FIXTURE
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let (view_light, lights, grid, staging, probes) =
            self.buffers(ctx.device, ctx.scene.origin());
        graph.import_buffer(FORWARD_VIEW_LIGHT, view_light, AccessScope::UNIFORM);
        graph.import_buffer(FORWARD_FROXEL_GRID, grid, AccessScope::SHADER_READ);
        // A graph buffer whose only contents are the fixture pass's copy, so the translucent
        // read depends on a graph write and the pass culls when nothing reads it.
        graph.create_buffer(FORWARD_FROXEL_LIGHTS, GraphBufferDesc { size: 16 });
        graph.import_buffer(STAGING, staging, AccessScope::COPY_SRC);
        if self.all {
            graph.import_buffer(FORWARD_LIGHTS, lights, AccessScope::SHADER_READ);
            graph.import_buffer(FORWARD_PROBES, probes, AccessScope::SHADER_READ);
        }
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
                ctx.encoder.copy_buffer(src, 0, dst, 0, 16);
            })
        });
    }
}

struct Rig {
    r: Renderer,
    capture: Capture,
}

impl Rig {
    fn new(fixture: Option<ForwardFixture>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        if let Some(fixture) = fixture {
            r.add_feature(Box::new(fixture)).unwrap();
        }
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).unwrap();
        Some(Self { r, capture })
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .expect("frame");
        self.r.device().wait_idle().expect("idle");
    }

    fn read(&self) -> common::Frame {
        self.capture.read(self.r.device(), ViewId(0))
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters("renderer.translucency")
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }
}

fn add_box(
    rig: &mut Rig,
    params: MaterialParams,
    position: Vec3,
    scale: Vec3,
    translucent: bool,
) -> InstanceId {
    let device = rig.r.device().clone();
    let scene = rig.r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(params);
    if translucent {
        scene
            .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
    }
    let mut desc = InstanceDesc::new(
        geometry,
        at(position.x as f64, position.y as f64, position.z as f64),
    );
    desc.scale = scale;
    desc.material = material;
    desc.flags = FLAG_CAST_SHADOW;
    scene.spawn(desc).unwrap()
}

const PANE: MaterialParams = MaterialParams {
    base_color: [0.2, 0.5, 0.9, 0.45],
    emissive: [0.0; 3],
    roughness: 0.35,
    metallic: 0.0,
    occlusion: 1.0,
};

fn pane_shape() -> OrientedBox {
    OrientedBox {
        position: Vec3::new(0.0, 0.8, -1.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::new(1.6, 1.2, 0.02),
    }
}

/// The floor, the wall and the pane; returns the pane.
fn build_scene(rig: &mut Rig) -> InstanceId {
    add_box(
        rig,
        MaterialParams::default(),
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(20.0, 1.0, 20.0),
        false,
    );
    let wall = MaterialParams {
        base_color: [0.7, 0.3, 0.2, 1.0],
        ..MaterialParams::default()
    };
    add_box(
        rig,
        wall,
        Vec3::new(0.0, 1.5, -2.5),
        Vec3::new(6.0, 3.0, 1.0),
        false,
    );
    let s = pane_shape();
    add_box(rig, PANE, s.position, s.scale, true)
}

fn view() -> View {
    View::perspective(ViewId(0), at(0.2, 1.0, 2.2), 1.0, SIZE, SIZE).looking_at(at(0.0, 0.8, -1.0))
}

fn set_hidden(rig: &mut Rig, pane: InstanceId, hidden: bool) {
    let flags = if hidden {
        FLAG_CAST_SHADOW | FLAG_HIDDEN
    } else {
        FLAG_CAST_SHADOW
    };
    rig.r.scene_mut().set_flags(pane, flags).unwrap();
}

/// Pre (pane hidden) and post (pane shown), two frames each.
fn pre_post(rig: &mut Rig, pane: InstanceId, view: &View) -> (common::Frame, common::Frame) {
    set_hidden(rig, pane, true);
    rig.frame(view);
    rig.frame(view);
    let pre = rig.read();
    set_hidden(rig, pane, false);
    rig.frame(view);
    rig.frame(view);
    (pre, rig.read())
}

/// The pane hit, its normal, the view direction, and pre's colour under it.
type PaneHit = (Vec3, Vec3, Vec3, [f32; 4]);

/// Per pixel: None when not compared, else the pane hit and pre's colour under it.
fn pane_pixels(view: &View, pre: &common::Frame) -> Vec<Option<PaneHit>> {
    let hdr = pre.hdr();
    let depth = pre.depth();
    let ids = pre.ids();
    let shape = pane_shape();
    (0..(SIZE * SIZE) as usize)
        .map(|i| {
            let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
            let (eye, dir) = pixel_ray(view, WorldPos::ORIGIN, x, y);
            let (entry, _) = shape.cast(eye, dir)?;
            let in_face =
                entry.axis == 2 && entry.local.x.abs() < 0.47 && entry.local.y.abs() < 0.47;
            let in_front = depth_of(view, WorldPos::ORIGIN, entry.point) >= depth[i];
            let opaque_edge = depth[i] <= 0.0 || neighbourhood_edge(&ids, SIZE, SIZE, i);
            (in_face && in_front && !opaque_edge).then_some((
                entry.point,
                entry.normal,
                dir * -1.0,
                hdr[i],
            ))
        })
        .collect()
}

fn surface(normal: Vec3, view_dir: Vec3) -> Surface {
    let p = PANE;
    Surface {
        base_color: [p.base_color[0], p.base_color[1], p.base_color[2]],
        roughness: p.roughness,
        metallic: p.metallic,
        emissive: p.emissive,
        opacity: p.base_color[3],
        normal,
        view_dir,
    }
}

/// The twin at every compared pixel, for `inputs(hit)`.
fn twin_of<'a>(
    pixels: &[Option<PaneHit>],
    light: &ForwardLight,
    inputs: impl Fn(Vec3) -> ForwardInputs<'a>,
) -> Vec<Option<[f32; 4]>> {
    pixels
        .iter()
        .map(|p| {
            p.map(|(hit, n, v, dst)| {
                let shaded = twin::shade_with(light, &inputs(hit), &surface(n, v), DEFAULT_OPTIONS);
                twin::over(dst, shaded)
            })
        })
        .collect()
}

/// Asserts the GPU is within the tolerance of `twin` at every compared pixel; returns the count.
fn check(gpu: &[[f32; 4]], twin: &[Option<[f32; 4]>]) -> usize {
    let mut bad = Vec::new();
    let mut n = 0;
    for (i, t) in twin.iter().enumerate() {
        if let Some(t) = t {
            n += 1;
            if !within(gpu[i], *t) {
                bad.push(format!("pixel {i}: gpu {:?} twin {t:?}", gpu[i]));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {n} pixels differ: {:?}",
        bad.len(),
        &bad[..bad.len().min(8)]
    );
    n
}

#[test]
fn published_forward_lighting_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(Some(ForwardFixture::new(true))) else {
        return;
    };
    let pane = build_scene(&mut rig);
    let view = view();
    let (pre, post) = pre_post(&mut rig, pane, &view);
    assert_eq!(rig.counter("translucent.forward_lit"), 1);
    let passes = &rig.r.last_report().passes;
    let index = |name: &str| passes.iter().position(|p| p == name);
    let fixture = index("view0/test.forward_fixture").expect("fixture pass");
    assert!(fixture < index("view0/renderer.translucency").expect("translucency pass"));
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());

    let data = published(rig.r.scene().origin());
    let light = rig.r.scene().forward_light().clone();
    let pixels = pane_pixels(&view, &pre);
    let probes = data.probes.clone();
    let grid = data.view.clone();
    let twin = twin_of(&pixels, &light, |hit| ForwardInputs {
        position: hit,
        locals: &data.lights,
        sun_visibility: 1.0,
        probe: fwd::probe_sh(&grid, &probes, hit),
    });
    let gpu = post.hdr();
    let n = check(&gpu, &twin);
    println!("{n} compared pane pixels");
    assert!(n >= 400, "{n} compared pixels");
    // Control: the unlit-by-the-contract twin is clearly wrong.
    let none = twin_of(&pixels, &light, |_| ForwardInputs::none());
    let differs = none
        .iter()
        .enumerate()
        .filter(|(i, t)| t.is_some_and(|t| (0..3).any(|c| (gpu[*i][c] - t[c]).abs() > 0.02)))
        .count();
    assert!(
        differs * 10 >= n * 9,
        "{differs} of {n} differ from the unlit twin"
    );

    // Hidden pane: nothing reads the fixture's write, so its pass is culled.
    set_hidden(&mut rig, pane, true);
    rig.frame(&view);
    let report = rig.r.last_report();
    assert!(
        report
            .culled
            .iter()
            .any(|p| p == "view0/test.forward_fixture"),
        "{report:?}"
    );
    assert!(!report
        .passes
        .iter()
        .any(|p| p == "view0/test.forward_fixture"));
}

#[test]
fn missing_forward_inputs_fall_back_per_binding() {
    let Some(mut rig) = Rig::new(Some(ForwardFixture::new(false))) else {
        return;
    };
    let pane = build_scene(&mut rig);
    let view = view();
    let (pre, post) = pre_post(&mut rig, pane, &view);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    assert_eq!(rig.counter("translucent.forward_lit"), 1);
    let light = rig.r.scene().forward_light().clone();
    let pixels = pane_pixels(&view, &pre);
    // Slot 0 reads the zero fallback light, 1 to 3 are past its end, and the fallback probe is
    // invalid: the sky.
    let twin = twin_of(&pixels, &light, |hit| ForwardInputs {
        position: hit,
        locals: &[],
        sun_visibility: 1.0,
        probe: None,
    });
    let n = check(&post.hdr(), &twin);
    assert!(n >= 400, "{n} compared pixels");

    // Without the fixture: nothing published, v1's shade.
    assert!(rig.r.set_feature_enabled(FIXTURE, false));
    let (pre, post) = pre_post(&mut rig, pane, &view);
    assert_eq!(rig.counter("translucent.forward_lit"), 0);
    let pixels = pane_pixels(&view, &pre);
    let twin: Vec<Option<[f32; 4]>> = pixels
        .iter()
        .map(|p| {
            p.map(|(_, n, v, dst)| {
                twin::over(dst, twin::shade(&light, &surface(n, v), DEFAULT_OPTIONS))
            })
        })
        .collect();
    assert!(check(&post.hdr(), &twin) >= 400);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
