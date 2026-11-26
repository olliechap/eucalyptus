//! The visibility-buffer resolve (MAT-03) against the raster G-buffer, on the shared test scene
//! (`euc_renderer::test_scene`). A test-only id raster ([`common::visbuffer::VisHarness`])
//! stands in for REND-06's. Each test returns early when there is no adapter.
//!
//! Bounds follow the design's rule: the measured value × 1.3, rounded up to two significant
//! figures and never above the design's ceiling. Each assert's comment gives both.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use common::capture::{Frame, GBufferCapture};
use common::visbuffer::VisHarness;
use euc_materials::settings::DEBUG_BINS;
use euc_materials::{
    standard_material, DecalChannels, DecalDesc, InstanceStatus, Material, MaterialDomain,
    MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime, MaterialSettings, NodeOp,
    ParameterDecl, PbrAlphaMode, PbrMaterialData, PsoCook, SamplerValue, SharedRuntime,
    StaticSwitchDecl, TextureOptions, TextureRef, STANDARD_MASKED, STANDARD_OPAQUE,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::test_scene::{grid_plane, SceneRole, SharedScene, SHARED_SCENE_SIZE};
use euc_renderer::vis::decode_vis_id;
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, InstanceOverrides, PipelineKind, Renderer, RendererDesc,
    RendererSettings, View, ViewId, MATERIAL_FLAG_RESOLVED,
};
use euc_rhi::{Device, Format, TextureDesc, TextureUsage};

const WAIT: Duration = Duration::from_secs(120);

/// Anisotropy 1: lavapipe filters `textureSampleGrad` (the resolve) and implicit samples (the
/// raster) differently under anisotropic filtering, by up to 30 steps of albedo on the
/// grazing floor, so the parity tests hold both to plain trilinear filtering (MAT-22).
fn settings() -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        anisotropy: 1,
        ..MaterialSettings::default()
    }
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    capture: GBufferCapture,
}

impl Rig {
    fn new(settings: MaterialSettings) -> Option<Self> {
        Self::on(settings, PipelineKind::Deferred, true)
    }

    /// A rig on `pipeline`, with the test-only id raster or without it.
    fn on(settings: MaterialSettings, pipeline: PipelineKind, harness: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut r = Renderer::new(&device, desc).expect("renderer");
        let runtime = MaterialRuntime::new(&device, settings)
            .expect("runtime")
            .shared();
        let capture = GBufferCapture::new();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        if harness {
            r.add_feature(Box::new(VisHarness::new(runtime.clone())))
                .expect("harness");
        }
        r.add_feature(Box::new(capture.clone())).expect("capture");
        Some(Self {
            r,
            runtime,
            capture,
        })
    }

    fn render(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }

    fn wait(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
    }

    fn read(&self) -> Frame {
        self.capture.read(self.r.device())
    }

    fn resolved_counter(&self) -> u64 {
        self.r
            .feature_counters(MaterialFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == "resolved")
            .map_or(0, |(_, v)| v)
    }

    fn resolvable(&self) -> u32 {
        self.runtime.lock().unwrap().counters().resolvable
    }
}

// ---- Textures and materials ----

fn checker() -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..8u32 {
        for x in 0..8u32 {
            let v = if (x + y) % 2 == 0 { 200 } else { 90 };
            out.extend([v, v, v, 255]);
        }
    }
    out
}

fn ao() -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..4u32 {
        for x in 0..4u32 {
            let v = (120 + 30 * ((x * 3 + y * 5) % 5)) as u8;
            out.extend([v, v, v, 255]);
        }
    }
    out
}

/// A tangent-space normal map of smooth bumps.
fn bumps() -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..16u32 {
        for x in 0..16u32 {
            let (u, v) = (x as f32 / 16.0, y as f32 / 16.0);
            let tau = std::f32::consts::TAU;
            let nx = 0.35 * (u * tau).cos();
            let ny = 0.35 * (v * tau).cos();
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let byte = |c: f32| ((c * 0.5 + 0.5) * 255.0).round() as u8;
            out.extend([byte(nx), byte(ny), byte(nz), 255]);
        }
    }
    out
}

/// The parity tests upload one level each: the raster picks mips by its 2 × 2 quad's finite differences and the resolve
/// by analytic per-pixel gradients, so with mips (MAT-22) they part by a few steps where the
/// level changes. These tests hold the resolve to the raster texel for texel;
/// `mipmapped_resolve_stays_near_the_raster` bounds the mipmapped case.
fn upload_textures_with(rt: &mut MaterialRuntime, options: TextureOptions) {
    rt.upload_texture_with("checker", 8, 8, &checker(), true, options)
        .unwrap();
    rt.upload_texture_with("ao", 4, 4, &ao(), false, options)
        .unwrap();
    rt.upload_texture_with("bumps", 16, 16, &bumps(), false, options)
        .unwrap();
}

fn constant(graph: &mut MaterialGraph, value: &[f32]) -> euc_materials::NodeId {
    graph.add(NodeOp::Constant {
        value: value.to_vec(),
    })
}

fn binary(
    graph: &mut MaterialGraph,
    op: NodeOp,
    a: euc_materials::NodeId,
    b: euc_materials::NodeId,
) -> euc_materials::NodeId {
    let n = graph.add(op);
    graph.connect(a, "out", n, "a");
    graph.connect(b, "out", n, "b");
    n
}

fn unary(graph: &mut MaterialGraph, op: NodeOp, x: euc_materials::NodeId) -> euc_materials::NodeId {
    let n = graph.add(op);
    graph.connect(x, "out", n, "x");
    n
}

fn swizzle(
    graph: &mut MaterialGraph,
    x: euc_materials::NodeId,
    mask: &str,
) -> euc_materials::NodeId {
    unary(graph, NodeOp::Swizzle { mask: mask.into() }, x)
}

/// The sphere's graph: colour by height, roughness by `sin(u)`, and a tiled bump map in the
/// screen-derivative frame (the sphere has no tangents).
fn sphere_graph() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.parameters = vec![ParameterDecl::texture(
        "bumps",
        TextureRef::Named("bumps".into()),
    )];
    let red = g.add(NodeOp::Color {
        value: [0.8, 0.2, 0.1, 1.0],
    });
    let blue = g.add(NodeOp::Color {
        value: [0.1, 0.3, 0.9, 1.0],
    });
    let world = g.add(NodeOp::WorldPosition);
    let height = swizzle(&mut g, world, "y");
    let t = unary(&mut g, NodeOp::Saturate, height);
    let lerp = g.add(NodeOp::Lerp);
    g.connect(red, "out", lerp, "a");
    g.connect(blue, "out", lerp, "b");
    g.connect(t, "out", lerp, "t");
    g.connect_output(lerp, "out", "base_color");
    let uv = g.add(NodeOp::TexCoord);
    let u = swizzle(&mut g, uv, "x");
    let tau = constant(&mut g, &[std::f32::consts::TAU]);
    let phase = binary(&mut g, NodeOp::Multiply, u, tau);
    let sin = unary(&mut g, NodeOp::Sin, phase);
    let amp = constant(&mut g, &[0.25]);
    let wave = binary(&mut g, NodeOp::Multiply, sin, amp);
    let base = constant(&mut g, &[0.45]);
    let rough = binary(&mut g, NodeOp::Add, base, wave);
    g.connect_output(rough, "out", "roughness");
    let tiling = g.add(NodeOp::TilingOffset);
    let scale = constant(&mut g, &[4.0, 2.0]);
    g.connect(uv, "out", tiling, "uv");
    g.connect(scale, "out", tiling, "tiling");
    let tex = g.add(NodeOp::Parameter {
        name: "bumps".into(),
    });
    let sample = g.add(NodeOp::TextureSample);
    g.connect(tex, "out", sample, "texture");
    g.connect(tiling, "out", sample, "uv");
    let unpack = g.add(NodeOp::NormalMapUnpack { two_channel: false });
    g.connect(sample, "rgb", unpack, "texel");
    g.connect_output(unpack, "out", "normal");
    g
}

/// Glow's graph: base 0.1 and emission `(2, 1, 0.5) × gain`.
fn glow_graph() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.parameters = vec![ParameterDecl::float("gain", 1.5)];
    let base = constant(&mut g, &[0.1, 0.1, 0.1]);
    g.connect_output(base, "out", "base_color");
    let colour = g.add(NodeOp::Color {
        value: [2.0, 1.0, 0.5, 1.0],
    });
    let gain = g.add(NodeOp::Parameter {
        name: "gain".into(),
    });
    let emissive = binary(&mut g, NodeOp::Multiply, colour, gain);
    g.connect_output(emissive, "out", "emissive");
    g
}

fn pbr(name: &str) -> PbrMaterialData {
    PbrMaterialData {
        name: name.into(),
        base_color: [1.0; 4],
        ..PbrMaterialData::default()
    }
}

/// Test 1's material for each role (`masked_fence` swaps Fence to the standard masked one).
fn role_instance(role: SceneRole, masked_fence: bool) -> MaterialInstance {
    let instance = match role {
        SceneRole::Floor => PbrMaterialData {
            base_color_texture: Some("checker".into()),
            occlusion_texture: Some("ao".into()),
            occlusion_uv_set: 1,
            occlusion_strength: 1.0,
            roughness: 0.8,
            metallic: 0.0,
            ..pbr("floor")
        },
        SceneRole::Crate => PbrMaterialData {
            base_color: [0.6, 0.35, 0.2, 1.0],
            normal_texture: Some("bumps".into()),
            metallic: 0.1,
            roughness: 0.6,
            ..pbr("crate")
        },
        SceneRole::Sphere => return MaterialInstance::new("sphere", "sphere_graph"),
        SceneRole::Sign => PbrMaterialData {
            base_color_texture: Some("checker".into()),
            double_sided: true,
            ..pbr("sign")
        },
        SceneRole::Bender => PbrMaterialData {
            normal_texture: Some("bumps".into()),
            ..pbr("bender")
        },
        SceneRole::Glow => return MaterialInstance::new("glow", "glow_graph"),
        SceneRole::Fence if masked_fence => PbrMaterialData {
            base_color_texture: Some("checker".into()),
            alpha_mode: PbrAlphaMode::Mask(0.5),
            ..pbr("fence")
        },
        SceneRole::Fence => PbrMaterialData {
            base_color_texture: Some("checker".into()),
            ..pbr("fence")
        },
    };
    instance.to_instance().unwrap()
}

fn role_name(role: SceneRole) -> &'static str {
    match role {
        SceneRole::Floor => "floor",
        SceneRole::Crate => "crate",
        SceneRole::Sphere => "sphere",
        SceneRole::Sign => "sign",
        SceneRole::Bender => "bender",
        SceneRole::Glow => "glow",
        SceneRole::Fence => "fence",
    }
}

/// The shared scene with `roles` given test 1's materials (the others keep their default
/// material). The checker's alpha is the fence's mask, so it is opaque except where the mask
/// cuts it: masked fences use a checker whose dark squares have alpha 0.
fn build_scene(rig: &mut Rig, roles: &[SceneRole], masked_fence: bool) -> SharedScene {
    build_scene_with(rig, roles, masked_fence, TextureOptions::no_mips())
}

fn build_scene_with(
    rig: &mut Rig,
    roles: &[SceneRole],
    masked_fence: bool,
    textures: TextureOptions,
) -> SharedScene {
    let device = rig.r.device().clone();
    let shared = SharedScene::build(&device, rig.r.scene_mut()).expect("shared scene");
    let mut rt = rig.runtime.lock().unwrap();
    upload_textures_with(&mut rt, textures);
    if masked_fence {
        let mut cut = checker();
        for texel in cut.as_chunks_mut::<4>().0 {
            if texel[0] < 128 {
                texel[3] = 0;
            }
        }
        rt.upload_texture_with("checker_cut", 8, 8, &cut, true, TextureOptions::no_mips())
            .unwrap();
    }
    rt.add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    rt.add_material(standard_material(MaterialDomain::Masked))
        .unwrap();
    rt.add_material(Material::new("sphere_graph", sphere_graph()))
        .unwrap();
    rt.add_material(Material::new("glow_graph", glow_graph()))
        .unwrap();
    for role in roles {
        let mut instance = role_instance(*role, masked_fence);
        if masked_fence && *role == SceneRole::Fence {
            instance = PbrMaterialData {
                base_color_texture: Some("checker_cut".into()),
                alpha_mode: PbrAlphaMode::Mask(0.5),
                ..pbr("fence")
            }
            .to_instance()
            .unwrap();
        }
        assert_eq!(instance.name, role_name(*role));
        let id = rt.add_instance(rig.r.scene_mut(), instance).unwrap();
        rig.r
            .scene_mut()
            .set_material(shared.instance(*role), id)
            .unwrap();
    }
    drop(rt);
    if roles.contains(&SceneRole::Glow) {
        rig.r
            .scene_mut()
            .set_overrides(
                shared.instance(SceneRole::Glow),
                InstanceOverrides {
                    tint: [0.5, 1.0, 1.0, 1.0],
                    emissive: [0.0, 1.0, 0.0],
                },
            )
            .unwrap();
    }
    rig.wait();
    shared
}

/// Poses frame `frame` and renders it.
fn frame(rig: &mut Rig, shared: &SharedScene, frame: u32) {
    shared.pose(rig.r.scene_mut(), frame).unwrap();
    rig.render(&SharedScene::view(frame));
}

/// Run A: resolve off, frames 0 and 1, capture frame 1.
fn run_raster(rig: &mut Rig, shared: &SharedScene) -> Frame {
    rig.runtime.lock().unwrap().set_resolve(false);
    frame(rig, shared, 0);
    frame(rig, shared, 1);
    rig.read()
}

/// Run B: resolve on, frame 0 sets `RESOLVED`, frame 1 resolves; capture frame 1.
fn run_resolve(rig: &mut Rig, shared: &SharedScene) -> Frame {
    rig.runtime.lock().unwrap().set_resolve(true);
    rig.wait();
    frame(rig, shared, 0);
    frame(rig, shared, 1);
    rig.read()
}

// ---- Metrics ----

/// Rounds `v × 1.3` up to two significant figures.
fn bound(measured: f64, ceiling: f64) -> f64 {
    if measured == 0.0 {
        return 0.0;
    }
    let v = measured * 1.3;
    let scale = 10f64.powi(v.log10().floor() as i32 - 1);
    ((v / scale).ceil() * scale).min(ceiling)
}

fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let i = ((values.len() - 1) as f64 * q).round() as usize;
    values[i]
}

fn max(values: &[f64]) -> f64 {
    values.iter().copied().fold(0.0, f64::max)
}

fn oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

fn srgb_to_linear(byte: u8) -> f64 {
    let c = f64::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The comparison of two frames over Q, the pixels whose ids target is equal and non-zero.
struct Comparison {
    p: usize,
    q: Vec<usize>,
    albedo_p99: f64,
    albedo_max: f64,
    occlusion_max: f64,
    normal_p99: f64,
    normal_max: f64,
    rough_metal_max: f64,
    /// Emissive difference over its allowance `1e-3 × max(1, |e|)`.
    emissive_ratio: f64,
    /// Motion difference over its allowance `2e-4 + 2e-3 × |m|`.
    motion_ratio: f64,
}

impl Comparison {
    fn ids_differ(&self) -> f64 {
        (self.p - self.q.len()) as f64 / self.p.max(1) as f64
    }
}

impl std::fmt::Debug for Comparison {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "|P| {} |Q| {} ids differ {:.5}, albedo p99 {} max {}, occlusion {}, normal p99 {:.2e} \
             max {:.2e}, roughness/metallic {:.2e}, emissive {:.3} and motion {:.3} of their \
             allowance",
            self.p,
            self.q.len(),
            self.ids_differ(),
            self.albedo_p99,
            self.albedo_max,
            self.occlusion_max,
            self.normal_p99,
            self.normal_max,
            self.rough_metal_max,
            self.emissive_ratio,
            self.motion_ratio,
        )
    }
}

fn compare(a: &Frame, b: &Frame) -> Comparison {
    let n = a.len();
    let p = (0..n).filter(|&i| a.ids[i] != 0 || b.ids[i] != 0).count();
    let q: Vec<usize> = (0..n)
        .filter(|&i| a.ids[i] != 0 && a.ids[i] == b.ids[i])
        .collect();
    let mut albedo = Vec::new();
    let mut occlusion = Vec::new();
    let mut normal = Vec::new();
    let mut rough_metal = Vec::new();
    let mut emissive = Vec::new();
    let mut motion = Vec::new();
    for &i in &q {
        let (ca, cb) = (a.albedo[i], b.albedo[i]);
        albedo.push(
            (0..3)
                .map(|c| f64::from(ca[c].abs_diff(cb[c])))
                .fold(0.0, f64::max),
        );
        occlusion.push(f64::from(ca[3].abs_diff(cb[3])));
        let (na, nb) = (a.normal[i], b.normal[i]);
        normal.push(f64::from((na[0] - nb[0]).abs().max((na[1] - nb[1]).abs())));
        rough_metal.push(f64::from((na[2] - nb[2]).abs().max((na[3] - nb[3]).abs())));
        let (ea, eb) = (a.emissive[i], b.emissive[i]);
        emissive.push(
            (0..3)
                .map(|c| f64::from((ea[c] - eb[c]).abs() / (1e-3 * ea[c].abs().max(1.0))))
                .fold(0.0, f64::max),
        );
        let (ma, mb) = (a.motion[i], b.motion[i]);
        motion.push(
            (0..2)
                .map(|c| f64::from((ma[c] - mb[c]).abs() / (2e-4 + 2e-3 * ma[c].abs())))
                .fold(0.0, f64::max),
        );
    }
    Comparison {
        p,
        albedo_max: max(&albedo),
        albedo_p99: quantile(&mut albedo, 0.99),
        occlusion_max: max(&occlusion),
        normal_max: max(&normal),
        normal_p99: quantile(&mut normal, 0.99),
        rough_metal_max: max(&rough_metal),
        emissive_ratio: max(&emissive),
        motion_ratio: max(&motion),
        q,
    }
}

/// The design's ceilings.
fn assert_within_ceilings(c: &Comparison) {
    println!("{c:?}");
    assert!(c.ids_differ() <= 1e-3, "{c:?}");
    assert!(c.albedo_p99 <= 1.0 && c.albedo_max <= 4.0, "{c:?}");
    assert!(c.occlusion_max <= 1.0, "{c:?}");
    assert!(c.normal_p99 <= 1e-3 && c.normal_max <= 1e-2, "{c:?}");
    assert!(c.rough_metal_max <= 2e-3, "{c:?}");
    // Emissive and motion as their allowance, so the ceiling is 1.
    assert!(c.emissive_ratio <= 1.0 && c.motion_ratio <= 1.0, "{c:?}");
}

/// Test 1's bounds: the measured value (lavapipe) × 1.3, never above the ceiling.
fn assert_within_bounds(c: &Comparison) {
    assert_within_ceilings(c);
    // Measured 0 (ceiling 1e-3).
    assert!(c.ids_differ() <= bound(0.0, 1e-3), "{c:?}");
    // Measured 0 / 1 steps (ceilings 1 / 4).
    assert!(c.albedo_p99 <= bound(0.0, 1.0), "{c:?}");
    assert!(c.albedo_max <= bound(1.0, 4.0), "{c:?}");
    // Measured 1 step (ceiling 1).
    assert!(c.occlusion_max <= bound(1.0, 1.0), "{c:?}");
    // Measured 0 / 1.2e-4 (ceilings 1e-3 / 1e-2).
    assert!(c.normal_p99 <= bound(0.0, 1e-3), "{c:?}");
    assert!(c.normal_max <= bound(1.23e-4, 1e-2), "{c:?}");
    // Measured 0 (ceiling 2e-3).
    assert!(c.rough_metal_max <= bound(0.0, 2e-3), "{c:?}");
    // Measured 0 and 0.065 of their allowances (ceiling 1).
    assert!(c.emissive_ratio <= bound(0.0, 1.0), "{c:?}");
    assert!(c.motion_ratio <= bound(0.065, 1.0), "{c:?}");
}

fn slot_of(rig: &Rig, instance: InstanceId) -> u32 {
    rig.r.scene().slot(instance).expect("slot")
}

/// With mip chains (MAT-22) the resolve's analytic gradients and the raster's implicit ones
/// pick nearly the same levels: both take a quad's coarse differences (MAT-23), and what is
/// left is how each turns them into a LOD.
#[test]
fn mipmapped_resolve_stays_near_the_raster() {
    let Some(mut rig) = Rig::new(settings()) else {
        return;
    };
    let shared = build_scene_with(&mut rig, &SceneRole::ALL, false, TextureOptions::default());
    let a = run_raster(&mut rig, &shared);
    let b = run_resolve(&mut rig, &shared);
    let c = compare(&a, &b);
    println!("{c:?}");
    assert!(c.ids_differ() <= 1e-3, "{c:?}");
    // Measured on lavapipe: albedo max 3 steps, occlusion 2, normal max 1.71e-2 (per-pixel
    // forward differences measured 5, 5 and 4.35e-2).
    assert!(c.albedo_max <= bound(3.0, 255.0), "{c:?}");
    assert!(c.occlusion_max <= bound(2.0, 255.0), "{c:?}");
    assert!(c.normal_max <= bound(1.71e-2, 2.0), "{c:?}");
}

/// True on lavapipe, whose `nir_lower_tex` runs with `lower_txd` (Mesa
/// `src/gallium/frontends/lavapipe/lvp_pipeline.c`): `textureSampleGrad` becomes an
/// explicit-LOD sample, which llvmpipe never filters anisotropically.
fn grad_samples_are_isotropic(rig: &Rig) -> bool {
    rig.r.device().info().name.contains("llvmpipe")
}

/// The resolve of the shared scene, mips on, under `anisotropy`.
fn mipmapped_frames(anisotropy: u8) -> Option<(Frame, Frame, bool)> {
    let mut rig = Rig::new(MaterialSettings {
        anisotropy,
        ..settings()
    })?;
    let shared = build_scene_with(&mut rig, &SceneRole::ALL, false, TextureOptions::default());
    let a = run_raster(&mut rig, &shared);
    let b = run_resolve(&mut rig, &shared);
    Some((a, b, grad_samples_are_isotropic(&rig)))
}

/// The shipped default, mips with `r.mat.anisotropy` 8. A device that filters gradient samples
/// anisotropically, as every hardware Vulkan, D3D12 and Metal driver does, holds the resolve
/// to the design's ceilings (MAT-23). Lavapipe lowers them to explicit-LOD samples, so its
/// resolve is filtered isotropically while its raster is not: there the gap is pinned at its
/// measurement (albedo max 27, occlusion 9, normal max 0.541) × 1.3, and
/// `lavapipe_resolves_gradient_samples_isotropically` shows the cause.
#[test]
fn default_anisotropy_resolve_gap_is_pinned() {
    let Some((a, b, isotropic)) = mipmapped_frames(8) else {
        return;
    };
    let c = compare(&a, &b);
    println!("{c:?}");
    assert!(c.ids_differ() <= 1e-3, "{c:?}");
    if !isotropic {
        assert_within_ceilings(&c);
        return;
    }
    assert!(c.albedo_max <= bound(27.0, 255.0), "{c:?}");
    assert!(c.occlusion_max <= bound(9.0, 255.0), "{c:?}");
    assert!(c.normal_max <= bound(0.541, 2.0), "{c:?}");
}

/// On lavapipe the resolve under anisotropy 8 is the resolve under anisotropy 1, pixel for
/// pixel, while the raster changes: the anisotropic gap there is the driver's lowering of
/// gradient samples, not the resolve's gradients. If a Mesa update filters them
/// anisotropically, this fails and `default_anisotropy_resolve_gap_is_pinned` comes down to
/// the ceilings on lavapipe too.
#[test]
fn lavapipe_resolves_gradient_samples_isotropically() {
    let Some((raster8, resolve8, isotropic)) = mipmapped_frames(8) else {
        return;
    };
    if !isotropic {
        return;
    }
    let (raster1, resolve1, _) = mipmapped_frames(1).expect("the same adapter");
    let same = compare(&resolve1, &resolve8);
    println!("resolve 1 vs 8: {same:?}");
    assert!(
        same.albedo_max == 0.0 && same.occlusion_max == 0.0,
        "{same:?}"
    );
    assert!(same.normal_max == 0.0, "{same:?}");
    let raster = compare(&raster1, &raster8);
    println!("raster 1 vs 8: {raster:?}");
    assert!(raster.albedo_max >= 10.0, "{raster:?}");
}

#[test]
fn resolve_matches_the_raster_gbuffer() {
    let Some(mut rig) = Rig::new(settings()) else {
        return;
    };
    let shared = build_scene(&mut rig, &SceneRole::ALL, false);
    let a = run_raster(&mut rig, &shared);
    assert_eq!(rig.resolvable(), 0);
    assert_eq!(rig.resolved_counter(), 0);
    let b = run_resolve(&mut rig, &shared);
    assert_eq!(rig.resolvable(), 7);
    assert_eq!(rig.resolved_counter(), 7);
    let c = compare(&a, &b);
    assert_within_bounds(&c);

    // Every role is drawn.
    let mut per_slot: BTreeMap<u32, usize> = BTreeMap::new();
    for &i in &c.q {
        *per_slot.entry(a.slot(i).unwrap()).or_default() += 1;
    }
    for role in SceneRole::ALL {
        let slot = slot_of(&rig, shared.instance(role));
        let covered = per_slot.get(&slot).copied().unwrap_or(0);
        println!("{role:?}: {covered} pixels");
        assert!(covered >= 20, "{role:?} covers {covered} pixels");
    }
    // Partial tiles.
    let (w, h) = SHARED_SCENE_SIZE;
    assert_eq!((a.width, a.height), (w, h));
    assert!(c.q.iter().any(|&i| i as u32 % w >= 120));
    assert!(c.q.iter().any(|&i| i as u32 / w >= 88));
    // Back faces: the sign's normals face the camera in both runs.
    let sign = slot_of(&rig, shared.instance(SceneRole::Sign));
    let camera = SharedScene::view(1).position.0;
    let to_camera = Vec3::new(
        (camera.x - 0.3) as f32,
        (camera.y - 0.8) as f32,
        (camera.z + 1.5) as f32,
    );
    for frame in [&a, &b] {
        for &i in c.q.iter().filter(|&&i| a.slot(i) == Some(sign)) {
            let n = oct_decode([frame.normal[i][0], frame.normal[i][1]]);
            assert!(n.dot(to_camera) > 0.0, "sign normal {n:?} at {i}");
        }
    }
    // Mirrored instances (REND-13): Glow's normals face the camera in both runs. On a convex
    // cube, a face the camera sees has `n · (camera − centre) > 0`.
    let glow = slot_of(&rig, shared.instance(SceneRole::Glow));
    let to_camera = Vec3::new(
        (camera.x - 0.9) as f32,
        (camera.y - 0.25) as f32,
        (camera.z - 0.9) as f32,
    );
    for frame in [&a, &b] {
        for &i in c.q.iter().filter(|&&i| a.slot(i) == Some(glow)) {
            let n = oct_decode([frame.normal[i][0], frame.normal[i][1]]);
            assert!(n.dot(to_camera) > 0.0, "glow normal {n:?} at {i}");
        }
    }
    // The resolve really ran: every pixel of Q has a visibility id naming its slot.
    let clusters = cluster_slots(&rig);
    for &i in &c.q {
        let (cluster, _) = decode_vis_id(b.vis[i]).unwrap_or_else(|| panic!("no id at {i}"));
        assert_eq!(Some(clusters[cluster as usize]), a.slot(i), "pixel {i}");
    }
    // Motion is not vacuous.
    for role in [SceneRole::Crate, SceneRole::Bender, SceneRole::Floor] {
        let slot = slot_of(&rig, shared.instance(role));
        assert!(
            c.q.iter()
                .filter(|&&i| a.slot(i) == Some(slot))
                .any(|&i| a.motion[i] != [0.0, 0.0]),
            "{role:?} has no motion"
        );
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn the_visbuffer_pipeline_resolves_default_and_graph_materials() {
    // REND-06's own id raster, classification and default resolve, with no harness: the sphere,
    // glow and fence keep graph materials (resolved by the material feature, which the pipeline
    // turns the resolve on for); the others keep default materials (resolved by the renderer).
    let roles = [SceneRole::Sphere, SceneRole::Glow, SceneRole::Fence];
    let Some(mut raster) = Rig::on(settings(), PipelineKind::Deferred, false) else {
        return;
    };
    if !raster.r.device().caps().gpu_driven() {
        return;
    }
    let shared = build_scene(&mut raster, &roles, false);
    let a = run_raster(&mut raster, &shared);

    let mut rig = Rig::on(settings(), PipelineKind::VisBuffer, false).expect("rig");
    let shared = build_scene(&mut rig, &roles, false);
    // The first frame turns the resolve on; its pipelines build before the next.
    frame(&mut rig, &shared, 0);
    assert!(rig.runtime.lock().unwrap().resolve_enabled());
    rig.wait();
    frame(&mut rig, &shared, 0);
    frame(&mut rig, &shared, 1);
    let b = rig.read();
    assert_eq!(rig.resolvable(), 3);
    assert_eq!(rig.resolved_counter(), 3);
    let c = compare(&a, &b);
    assert_within_ceilings(&c);
    // The shading-model word (emissive alpha) survives both resolves bit for bit.
    for &i in &c.q {
        assert_eq!(
            a.emissive[i][3].to_bits(),
            b.emissive[i][3].to_bits(),
            "model word at {i}"
        );
    }
    // Every role is drawn, by whichever path, but the sign: its default material is one-sided
    // and the camera sees its back.
    for role in SceneRole::ALL.into_iter().filter(|r| *r != SceneRole::Sign) {
        let slot = slot_of(&rig, shared.instance(role));
        let covered = c.q.iter().filter(|&&i| a.slot(i) == Some(slot)).count();
        assert!(covered >= 20, "{role:?} covers {covered} pixels");
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// The slot of each cluster record, in the harness's order: one-sided, one-sided mirrored, then
/// two-sided.
fn cluster_slots(rig: &Rig) -> Vec<u32> {
    let scene = rig.r.scene();
    let rt = rig.runtime.lock().unwrap();
    let draws: BTreeMap<u32, bool> = rt
        .frame_draws()
        .iter()
        .filter(|d| d.resolve.is_some())
        .map(|d| (d.material.0, d.two_sided))
        .collect();
    let mut sided: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (slot, geometry, flags) in scene.draw_items() {
        if flags & euc_renderer::FLAG_HIDDEN != 0 {
            continue;
        }
        let Some(two) = scene
            .slot_material(slot)
            .and_then(|m| draws.get(&m.0).copied())
        else {
            continue;
        };
        let range = scene.meshes().lod_range(geometry, 0).unwrap();
        let n = (range.index_count / 3).div_ceil(euc_renderer::vis::VIS_CLUSTER_TRIANGLES);
        let group = match (two, flags & euc_renderer::FLAG_MIRRORED != 0) {
            (true, _) => 2,
            (false, mirrored) => usize::from(mirrored),
        };
        sided[group].extend(std::iter::repeat_n(slot, n as usize));
    }
    sided.concat()
}

// ---- Test 2: derivatives ----

/// Test 2's uv chains, one per floor tile.
fn lod_graph(tile: usize) -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.parameters = vec![
        ParameterDecl::texture("mips", TextureRef::Named("mips".into())),
        ParameterDecl::sampler("trilinear", SamplerValue::default()),
    ];
    let uv = g.add(NodeOp::TexCoord);
    let coords = match tile {
        0 => uv,
        1 => {
            let n = g.add(NodeOp::TilingOffset);
            let tiling = constant(&mut g, &[2.5, 2.5]);
            let offset = constant(&mut g, &[0.3, 0.1]);
            g.connect(uv, "out", n, "uv");
            g.connect(tiling, "out", n, "tiling");
            g.connect(offset, "out", n, "offset");
            n
        }
        2 => {
            let world = g.add(NodeOp::WorldPosition);
            let xz = swizzle(&mut g, world, "xz");
            let k = constant(&mut g, &[0.37]);
            binary(&mut g, NodeOp::Multiply, xz, k)
        }
        3 => {
            let six = constant(&mut g, &[6.0]);
            let phase = binary(&mut g, NodeOp::Multiply, uv, six);
            let sin = unary(&mut g, NodeOp::Sin, phase);
            let k = constant(&mut g, &[0.05]);
            let wobble = binary(&mut g, NodeOp::Multiply, sin, k);
            binary(&mut g, NodeOp::Add, uv, wobble)
        }
        _ => {
            // The smooth part of the every-node chain, continuous and within ±100 on the tile.
            let half = constant(&mut g, &[0.5, 0.5]);
            let centred = binary(&mut g, NodeOp::Subtract, uv, half);
            let abs = unary(&mut g, NodeOp::Abs, centred);
            let floor = constant(&mut g, &[0.05, 0.05]);
            let lifted = binary(&mut g, NodeOp::Max, abs, floor);
            let exponent = constant(&mut g, &[1.5]);
            let power = binary(&mut g, NodeOp::Power, lifted, exponent);
            let two = constant(&mut g, &[2.0]);
            let divided = binary(&mut g, NodeOp::Divide, power, two);
            let cap = constant(&mut g, &[0.4, 0.4]);
            let capped = binary(&mut g, NodeOp::Min, divided, cap);
            let clamped = unary(&mut g, NodeOp::Clamp, capped);
            let one = constant(&mut g, &[1.0, 1.0]);
            let shifted = binary(&mut g, NodeOp::Add, clamped, one);
            let sqrt = unary(&mut g, NodeOp::Sqrt, shifted);
            let u = swizzle(&mut g, uv, "x");
            let v = swizzle(&mut g, uv, "y");
            let cos = unary(&mut g, NodeOp::Cos, u);
            let unit = constant(&mut g, &[1.0]);
            let combined = g.add(NodeOp::Combine);
            g.connect(u, "out", combined, "x");
            g.connect(v, "out", combined, "y");
            g.connect(unit, "out", combined, "z");
            let normal = unary(&mut g, NodeOp::Normalize, combined);
            let axis = constant(&mut g, &[0.3, 0.3, 0.9]);
            let dot = binary(&mut g, NodeOp::Dot, normal, axis);
            let offset = g.add(NodeOp::Combine);
            g.connect(cos, "out", offset, "x");
            g.connect(dot, "out", offset, "y");
            let lerp = g.add(NodeOp::Lerp);
            let t = constant(&mut g, &[0.3]);
            g.connect(uv, "out", lerp, "a");
            g.connect(sqrt, "out", lerp, "b");
            g.connect(t, "out", lerp, "t");
            let tenth = constant(&mut g, &[0.1]);
            let nudge = binary(&mut g, NodeOp::Multiply, offset, tenth);
            binary(&mut g, NodeOp::Add, lerp, nudge)
        }
    };
    let tex = g.add(NodeOp::Parameter {
        name: "mips".into(),
    });
    let sampler = g.add(NodeOp::Parameter {
        name: "trilinear".into(),
    });
    let sample = g.add(NodeOp::TextureSample);
    g.connect(tex, "out", sample, "texture");
    g.connect(sampler, "out", sample, "sampler");
    g.connect(coords, "out", sample, "uv");
    g.connect_output(sample, "rgb", "base_color");
    g
}

/// 64 × 64 with all 7 mips; mip `i` is `(i / 6, 0, 0)`, so trilinear red is `lod / 6`.
fn upload_mips(rig: &mut Rig) {
    let device = rig.r.device().clone();
    let levels: Vec<Vec<u8>> = (0..7u32)
        .map(|i| {
            let size = 64 >> i;
            let red = (i as f32 / 6.0 * 255.0).round() as u8;
            [red, 0, 0, 255].repeat((size * size) as usize)
        })
        .collect();
    let refs: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
    let desc = TextureDesc::d2(
        "test.mips",
        64,
        64,
        Format::Rgba8Unorm,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    )
    .with_mips(7);
    let texture = device.create_texture_with_levels(&desc, &refs).unwrap();
    rig.runtime.lock().unwrap().add_texture("mips", texture);
}

#[test]
fn resolve_derivatives_track_hardware_derivatives() {
    let Some(mut rig) = Rig::new(settings()) else {
        return;
    };
    upload_mips(&mut rig);
    let device = rig.r.device().clone();
    let mut slots = Vec::new();
    {
        let mesh = rig
            .r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &grid_plane(4.0, 8, 1.0))
            .unwrap();
        let geometry = rig.r.scene_mut().meshes_mut().single(mesh).unwrap();
        let mut rt = rig.runtime.lock().unwrap();
        for (tile, x) in [-8.0, -4.0, 0.0, 4.0, 8.0].into_iter().enumerate() {
            let name = format!("lod{tile}");
            rt.add_material(Material::new(name.clone(), lod_graph(tile)))
                .unwrap();
            let id = rt
                .add_instance(
                    rig.r.scene_mut(),
                    MaterialInstance::new(format!("{name}.i"), name),
                )
                .unwrap();
            let mut desc = InstanceDesc::new(geometry, WorldPos(DVec3::new(x, 0.0, -8.0)));
            desc.scale = Vec3::new(1.0, 1.0, 6.0);
            desc.material = id;
            let instance = rig.r.scene_mut().spawn(desc).unwrap();
            slots.push(rig.r.scene().slot(instance).unwrap());
        }
    }
    rig.wait();
    let (w, h) = SHARED_SCENE_SIZE;
    let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, 1.2, 4.0)), 1.0, w, h)
        .looking_at(WorldPos(DVec3::new(0.0, 0.0, -4.0)));
    rig.render(&view);
    rig.render(&view);
    let a = rig.read();
    rig.runtime.lock().unwrap().set_resolve(true);
    rig.wait();
    rig.render(&view);
    rig.render(&view);
    let b = rig.read();
    assert_eq!(rig.resolved_counter(), 5);
    let lod = |f: &Frame, i: usize| 6.0 * srgb_to_linear(f.albedo[i][0]);
    for (tile, slot) in slots.iter().enumerate() {
        let pixels: Vec<usize> = (0..a.len())
            .filter(|&i| a.slot(i) == Some(*slot) && b.slot(i) == Some(*slot))
            .filter(|&i| lod(&a, i) < 5.9)
            .collect();
        let delta = |i: usize| (lod(&b, i) - lod(&a, i)).abs();
        let mut all: Vec<f64> = pixels.iter().map(|&i| delta(i)).collect();
        let all_mean = all.iter().sum::<f64>() / all.len().max(1) as f64;
        let all_p99 = quantile(&mut all, 0.99);
        // The reference samples with implicit LOD, whose derivatives every API lets an
        // implementation take once per 2 × 2 quad; how is implementation-defined. The
        // resolve's are the coarse ones (MAT-23): the forward differences at the quad's
        // top-left pixel, on the triangle's plane, for the whole quad. At that pixel coarse and
        // fine derivatives agree, so the two agree term for term there, and the ceilings are
        // checked there.
        let quad: Vec<usize> = pixels
            .iter()
            .copied()
            .filter(|&i| (i as u32 % w).is_multiple_of(2) && (i as u32 / w).is_multiple_of(2))
            .collect();
        let mut diffs: Vec<f64> = quad.iter().map(|&i| delta(i)).collect();
        let mean = diffs.iter().sum::<f64>() / diffs.len().max(1) as f64;
        let p99 = quantile(&mut diffs, 0.99);
        // Every wholly compared quad: the resolve's LOD spread over its four pixels. Linear
        // chains (tiles 0 to 2) take one LOD per quad, as a coarse raster does; the others
        // scale the quad's differences by the chain's slope at each pixel.
        let set: BTreeSet<usize> = pixels.iter().copied().collect();
        let mut spreads = Vec::new();
        for &i in &quad {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let members: Vec<usize> = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .iter()
                .map(|(dx, dy)| ((y + dy) * w + x + dx) as usize)
                .collect();
            if !members.iter().all(|m| set.contains(m)) {
                continue;
            }
            let lods = members.iter().map(|&m| lod(&b, m));
            let lo = lods.clone().fold(f64::INFINITY, f64::min);
            let hi = lods.fold(f64::NEG_INFINITY, f64::max);
            spreads.push(hi - lo);
        }
        let quad_spread = max(&spreads);
        println!(
            "tile {tile}: {} whole quads, resolve LOD spread max {quad_spread:.4}",
            spreads.len()
        );
        let mut raster: Vec<f64> = pixels.iter().map(|&i| lod(&a, i)).collect();
        let spread = quantile(&mut raster, 0.95) - quantile(&mut raster, 0.05);
        // The floor recedes up the screen: the top third of its rows is its farthest third.
        let mut rows: Vec<usize> = pixels.clone();
        rows.sort_by_key(|&i| i as u32 / w);
        let far = &rows[..rows.len() / 3];
        let far_mean = far.iter().map(|&i| lod(&b, i)).sum::<f64>() / far.len().max(1) as f64;
        println!(
            "tile {tile}: {} quad pixels, mean |Δlod| {mean:.4}, p99 {p99:.4}; all {} pixels, \
             mean {all_mean:.4}, p99 {all_p99:.4}; raster spread {spread:.3}, resolve far mean \
             {far_mean:.3}",
            quad.len(),
            pixels.len()
        );
        assert!(
            quad.len() >= 20,
            "tile {tile} has {} quad pixels",
            quad.len()
        );
        // Measured at most 0.048 (ceiling 0.15).
        assert!(mean <= bound(0.048, 0.15), "tile {tile}: mean {mean}");
        // Measured at most 0.221 (ceiling 0.6).
        assert!(p99 <= bound(0.221, 0.6), "tile {tile}: p99 {p99}");
        assert!(
            spreads.len() >= 5,
            "tile {tile} has {} whole quads",
            spreads.len()
        );
        // Measured 0 on tiles 0 to 2 (one LOD per quad); tiles 3 and 4 at most 0.547.
        if tile <= 2 {
            assert!(
                quad_spread == 0.0,
                "tile {tile}: quad LOD spread {quad_spread}"
            );
        }
        // Every pixel, not only top-left ones: measured at most 0.0539 mean and 0.2501 p99
        // (ceilings 0.15 and 0.6). Per-pixel forward differences measured 0.196 and 0.541.
        assert!(
            all_mean <= bound(0.0539, 0.15),
            "tile {tile}: all mean {all_mean}"
        );
        assert!(
            all_p99 <= bound(0.2501, 0.6),
            "tile {tile}: all p99 {all_p99}"
        );
        assert!(spread >= 1.5, "tile {tile}: raster LOD spread {spread}");
        assert!(far_mean >= 1.0, "tile {tile}: resolve far LOD {far_mean}");
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// ---- Test 3: masked and pending materials ----

fn covered(f: &Frame) -> Vec<usize> {
    (0..f.len()).filter(|&i| f.ids[i] != 0).collect()
}

#[test]
fn resolve_leaves_masked_and_pending_materials_on_the_raster_path() {
    let Some(mut rig) = Rig::new(MaterialSettings {
        uber_fallback: true,
        ..settings()
    }) else {
        return;
    };
    // Pending: resolve on before the first frame, whatever the compile timing. Each frame
    // covers what the same frame of a raster-only rig covers. (The very first frame draws with
    // the default material, which is one-sided, so the raster's own first frame is the
    // reference, not a settled one.)
    let raster_frames = {
        let Some(mut raster) = Rig::new(MaterialSettings {
            uber_fallback: true,
            ..settings()
        }) else {
            return;
        };
        let shared = build_scene(&mut raster, &SceneRole::ALL, true);
        (0..4)
            .map(|_| {
                frame(&mut raster, &shared, 0);
                raster.read()
            })
            .collect::<Vec<_>>()
    };
    let shared = build_scene(&mut rig, &SceneRole::ALL, true);
    rig.runtime.lock().unwrap().set_resolve(true);
    for (n, reference) in raster_frames.iter().enumerate() {
        frame(&mut rig, &shared, 0);
        let f = rig.read();
        let holes = covered(reference)
            .into_iter()
            .filter(|&i| f.ids[i] == 0)
            .count();
        assert_eq!(holes, 0, "frame {n} has {holes} uncovered pixels");
    }

    // Masked: never resolved.
    let a = run_raster(&mut rig, &shared);
    let b = run_resolve(&mut rig, &shared);
    let fence = rig
        .runtime
        .lock()
        .unwrap()
        .material_id("fence")
        .expect("fence");
    assert_eq!(
        rig.r.scene().material_flags(fence) & MATERIAL_FLAG_RESOLVED,
        0
    );
    {
        let rt = rig.runtime.lock().unwrap();
        assert_eq!(rt.resolve_status("fence"), Some(InstanceStatus::NoPass));
        assert_eq!(rt.resolve_status("crate"), Some(InstanceStatus::Ready));
        let draw = rt
            .frame_draws()
            .iter()
            .find(|d| d.material == fence)
            .expect("fence draw");
        assert_eq!(draw.resolve, None);
        assert_eq!(rt.counters().resolvable, 6);
    }
    let c = compare(&a, &b);
    assert_within_ceilings(&c);
    // The fence's cut-out holes show what is behind it, in both runs.
    let fence_slot = slot_of(&rig, shared.instance(SceneRole::Fence));
    for f in [&a, &b] {
        let pixels: Vec<usize> = (0..f.len())
            .filter(|&i| f.slot(i) == Some(fence_slot))
            .collect();
        let (xs, ys): (Vec<u32>, Vec<u32>) = pixels
            .iter()
            .map(|&i| (i as u32 % f.width, i as u32 / f.width))
            .unzip();
        let area = (xs.iter().max().unwrap() - xs.iter().min().unwrap() + 1)
            * (ys.iter().max().unwrap() - ys.iter().min().unwrap() + 1);
        let others = (ys.iter().min().unwrap() * f.width..=ys.iter().max().unwrap() * f.width)
            .map(|i| i as usize)
            .filter(|&i| {
                let x = i as u32 % f.width;
                x >= *xs.iter().min().unwrap() && x <= *xs.iter().max().unwrap()
            })
            .filter(|&i| f.slot(i) != Some(fence_slot))
            .count();
        println!(
            "fence: {} of {area} pixels, {others} through its holes",
            pixels.len()
        );
        assert!(
            others > 0 && pixels.len() < area as usize,
            "the fence has no holes"
        );
    }
    let fence_a: BTreeSet<usize> = (0..a.len())
        .filter(|&i| a.slot(i) == Some(fence_slot))
        .collect();
    let fence_b: BTreeSet<usize> = (0..b.len())
        .filter(|&i| b.slot(i) == Some(fence_slot))
        .collect();
    assert_eq!(fence_a, fence_b);

    // Off: back to the raster.
    rig.runtime.lock().unwrap().set_resolve(false);
    frame(&mut rig, &shared, 0);
    frame(&mut rig, &shared, 1);
    let off = rig.read();
    {
        let rt = rig.runtime.lock().unwrap();
        assert_eq!(rt.counters().resolvable, 0);
        for role in SceneRole::ALL {
            let id = rt.material_id(role_name(role)).unwrap();
            assert_eq!(
                rig.r.scene().material_flags(id) & MATERIAL_FLAG_RESOLVED,
                0,
                "{role:?}"
            );
        }
    }
    assert_eq!(rig.resolved_counter(), 0);
    assert_within_ceilings(&compare(&a, &off));
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// ---- Test 4: the manifest ----

/// A Surface graph with two static switches: four permutations.
fn two_switch_graph() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.static_switches = vec![
        StaticSwitchDecl {
            name: "warm".into(),
            default: false,
        },
        StaticSwitchDecl {
            name: "rough".into(),
            default: false,
        },
    ];
    let warm = constant(&mut g, &[0.9, 0.5, 0.2]);
    let cool = constant(&mut g, &[0.2, 0.5, 0.9]);
    let colour = g.add(NodeOp::StaticSwitch {
        name: "warm".into(),
    });
    g.connect(warm, "out", colour, "on");
    g.connect(cool, "out", colour, "off");
    g.connect_output(colour, "out", "base_color");
    let high = constant(&mut g, &[0.9]);
    let low = constant(&mut g, &[0.2]);
    let rough = g.add(NodeOp::StaticSwitch {
        name: "rough".into(),
    });
    g.connect(high, "out", rough, "on");
    g.connect(low, "out", rough, "off");
    g.connect_output(rough, "out", "roughness");
    g
}

fn manifest_materials() -> Vec<Material> {
    vec![
        standard_material(MaterialDomain::Surface),
        standard_material(MaterialDomain::Masked),
        Material::new("switched", two_switch_graph()),
    ]
}

#[test]
fn resolve_pipelines_enter_the_manifest_only_when_on() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    for material in manifest_materials() {
        runtime.add_material(material).unwrap();
    }
    for (name, parent) in [
        ("opaque", STANDARD_OPAQUE),
        ("masked", STANDARD_MASKED),
        ("switched.i", "switched"),
    ] {
        runtime
            .add_instance(renderer.scene_mut(), MaterialInstance::new(name, parent))
            .unwrap();
    }
    let cook = |resolve: bool| {
        let mut cook = PsoCook::new(settings());
        for material in manifest_materials() {
            cook.add_material(material).unwrap();
        }
        cook.set_resolve(resolve);
        cook.manifest().unwrap()
    };
    let off = runtime.pso_manifest().unwrap();
    assert!(off.records.iter().all(|r| !r.label.ends_with(".resolve")));
    assert_eq!(cook(false).to_ron().unwrap(), off.to_ron().unwrap());

    runtime.set_resolve(true);
    let on = runtime.pso_manifest().unwrap();
    let resolves: Vec<&str> = on
        .records
        .iter()
        .map(|r| r.label.as_str())
        .filter(|l| l.ends_with(".resolve"))
        .collect();
    let count = |prefix: &str| resolves.iter().filter(|l| l.starts_with(prefix)).count();
    assert_eq!(resolves.len(), 5, "{resolves:?}");
    assert_eq!(
        count(&format!("materials.{STANDARD_OPAQUE}.")),
        1,
        "{resolves:?}"
    );
    assert_eq!(count("materials.switched"), 4, "{resolves:?}");
    assert_eq!(
        count(&format!("materials.{STANDARD_MASKED}.")),
        0,
        "{resolves:?}"
    );
    assert_eq!(cook(true).to_ron().unwrap(), on.to_ron().unwrap());
    // Off again: the manifest is today's.
    runtime.set_resolve(false);
    assert_eq!(
        runtime.pso_manifest().unwrap().to_ron().unwrap(),
        off.to_ron().unwrap()
    );
}

// ---- Test 5: debug bins ----

#[test]
fn debug_bins_colour_resolved_pixels_as_raster_does() {
    let Some(mut rig) = Rig::new(settings()) else {
        return;
    };
    let shared = build_scene(&mut rig, &[SceneRole::Crate, SceneRole::Sphere], false);
    for role in [
        SceneRole::Floor,
        SceneRole::Sign,
        SceneRole::Bender,
        SceneRole::Glow,
        SceneRole::Fence,
    ] {
        rig.r
            .scene_mut()
            .set_flags(shared.instance(role), euc_renderer::FLAG_HIDDEN)
            .unwrap();
    }
    assert!(rig
        .runtime
        .lock()
        .unwrap()
        .apply_setting(DEBUG_BINS, &SettingValue::Bool(true)));
    rig.wait();
    let a = run_raster(&mut rig, &shared);
    let b = run_resolve(&mut rig, &shared);
    assert_eq!(rig.resolved_counter(), 2);
    let c = compare(&a, &b);
    println!("{c:?}");
    assert!(c.q.len() > 100, "{c:?}");
    assert!(c.albedo_p99 <= 1.0 && c.albedo_max <= 4.0, "{c:?}");
    assert!(c.occlusion_max <= 1.0, "{c:?}");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Addendum 7: decals draw after `materials.gbuffer`, so they land on resolved pixels exactly
/// as on raster ones. The decal is centred on Bender, at (0.3, 0, 1.0) and 2 × 2 × 1.4 m: the
/// design's (0.2, 0, 1.6) and 1.6 × 1.6 × 1 m changed only 14 Bender pixels. Glow is mirrored:
/// since REND-13 its normals face out, so it takes the decal too.
#[test]
fn decals_apply_after_the_resolve() {
    let Some(mut rig) = Rig::new(settings()) else {
        return;
    };
    let shared = build_scene(&mut rig, &SceneRole::ALL, false);
    // The coverage baseline: raster with no decal.
    let none = run_raster(&mut rig, &shared);
    let decals = {
        let mut rt = rig.runtime.lock().unwrap();
        let mut material = Material::new("decal_a", common::rig::graph_a());
        material.decal.channels = DecalChannels::ALL;
        rt.add_material(material).unwrap();
        let id = rt
            .add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new("decal_a.i", "decal_a"),
            )
            .unwrap();
        let mut desc = DecalDesc::new(id, WorldPos(DVec3::new(0.3, 0.0, 1.0)), common::rig::down());
        desc.size_m = Vec3::new(2.0, 2.0, 1.4);
        let decals = rt.decals();
        decals.add(desc).unwrap();
        decals
    };
    rig.wait();
    let a = run_raster(&mut rig, &shared);
    let b = run_resolve(&mut rig, &shared);
    assert_eq!(rig.resolved_counter(), 7);
    assert_eq!(rig.runtime.lock().unwrap().counters().decals_drawn, 1);
    assert_eq!(decals.len(), 1);
    assert_within_ceilings(&compare(&a, &b));

    let changed = |role: SceneRole| {
        let slot = slot_of(&rig, shared.instance(role));
        (0..a.len())
            .filter(|&i| a.slot(i) == Some(slot) && none.slot(i) == Some(slot))
            .filter(|&i| a.albedo[i][..3] != none.albedo[i][..3])
            .count()
    };
    let (floor, bender, glow) = (
        changed(SceneRole::Floor),
        changed(SceneRole::Bender),
        changed(SceneRole::Glow),
    );
    println!("decal albedo: floor {floor}, bender {bender}, glow {glow} pixels");
    assert!(floor >= 300, "{floor} floor pixels");
    assert!(bender >= 20, "{bender} bender pixels");
    assert!(glow >= 20, "{glow} glow pixels");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
