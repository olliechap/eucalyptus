//! The Translucent domain (REND-07) on the GPU: material instances drawn by the renderer's
//! translucency pass, compared texel by texel with `euc_renderer::translucency::twin` over the
//! opaque frame captured with the translucent instances hidden. Each test returns early when
//! there is no adapter.

#[path = "../../euc_renderer/tests/common/mod.rs"]
mod rcommon;

use std::time::Duration;

use euc_materials::{
    standard_decal_material, standard_material, DecalDesc, InstanceStatus, Material,
    MaterialDomain, MaterialFeature, MaterialInstance, MaterialLibrary, MaterialRuntime,
    MaterialSettings, ParameterValue, PsoCook, SharedRuntime, TranslucentBlend,
    TranslucentLighting, TranslucentOptions, STANDARD_TRANSLUCENT,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::translucency::twin::{self, Surface};
use euc_renderer::translucency::{SortItem, DEFAULT_OPTIONS};
use euc_renderer::{
    ForwardLight, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId, FLAG_CAST_SHADOW, FLAG_HIDDEN, GBUFFER_ALBEDO, GBUFFER_DEPTH,
    GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, MATERIAL_FLAG_FEATURE_DRAWN,
    MATERIAL_FLAG_RESOLVED, MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED, SCENE_HDR,
};
use euc_rhi::Device;
use rcommon::{depth_of, neighbourhood_edge, pixel_ray, within, Capture, Frame, OrientedBox};

const SIZE: u32 = 64;
const WAIT: Duration = Duration::from_secs(120);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn yaw(degrees: f32) -> Quat {
    Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), degrees.to_radians())
}

fn settings(uber_fallback: bool) -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        uber_fallback,
        ..MaterialSettings::default()
    }
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    capture: Capture,
}

impl Rig {
    fn new(uber_fallback: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(&device, settings(uber_fallback))
            .expect("runtime")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).expect("capture");
        Some(Self {
            r,
            runtime,
            capture,
        })
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .expect("frame");
        self.r.device().wait_idle().expect("idle");
    }

    fn read(&self, view: &View) -> Frame {
        self.capture.read(self.r.device(), view.id)
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters("renderer.translucency")
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }

    fn wait(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
    }

    fn add_material(&mut self, material: Material) {
        self.runtime.lock().unwrap().add_material(material).unwrap();
    }

    fn add_instance(&mut self, instance: MaterialInstance) -> MaterialId {
        let mut rt = self.runtime.lock().unwrap();
        rt.add_instance(self.r.scene_mut(), instance).unwrap()
    }

    fn spawn(&mut self, material: MaterialId, shape: OrientedBox) -> InstanceId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let p = shape.position;
        let mut desc = InstanceDesc::new(geometry, at(p.x as f64, p.y as f64, p.z as f64));
        desc.rotation = shape.rotation;
        desc.scale = shape.scale;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap()
    }

    fn set_hidden(&mut self, panes: &[Pane], hidden: bool) {
        let flags = if hidden {
            FLAG_CAST_SHADOW | FLAG_HIDDEN
        } else {
            FLAG_CAST_SHADOW
        };
        for p in panes {
            self.r.scene_mut().set_flags(p.id, flags).unwrap();
        }
    }

    /// Pre (panes hidden) and post (panes shown) frames, after the pipelines are ready.
    fn pre_post(&mut self, panes: &[Pane], view: &View) -> (Frame, Frame) {
        self.wait();
        self.set_hidden(panes, true);
        self.frame(view);
        self.frame(view);
        let pre = self.read(view);
        self.set_hidden(panes, false);
        self.frame(view);
        self.frame(view);
        (pre, self.read(view))
    }

    /// `panes` sorted as the translucency pass sorts them for `view`.
    fn sorted(&self, view: &View, panes: &[Pane]) -> Vec<Pane> {
        let scene = self.r.scene();
        let origin = scene.origin();
        let mut items: Vec<SortItem> = panes
            .iter()
            .map(|p| {
                let (centre, radius) = scene.bounds(p.id).unwrap();
                SortItem {
                    slot: 0,
                    id: p.id,
                    centre,
                    radius,
                }
            })
            .collect();
        let planes = euc_renderer::Mat4Ext::frustum_planes(&view.view_proj(origin));
        let eye = view.position.relative_to(origin);
        euc_renderer::translucency::order(
            eye,
            Vec3::new(0.0, 0.0, -1.0),
            false,
            &planes,
            &mut items,
        );
        items
            .iter()
            .map(|item| *panes.iter().find(|p| p.id == item.id).unwrap())
            .collect()
    }
}

/// One translucent instance as the twin sees it.
#[derive(Clone, Copy, Debug)]
struct Pane {
    id: InstanceId,
    material: MaterialId,
    params: MaterialParams,
    options: u32,
    shape: OrientedBox,
    /// Every face of a box is compared (else only its ±Z faces, as for thin panes).
    solid: bool,
    two_sided: bool,
}

fn params(base: [f32; 4], roughness: f32, emissive: [f32; 3]) -> MaterialParams {
    MaterialParams {
        base_color: base,
        emissive,
        roughness,
        metallic: 0.0,
        occlusion: 1.0,
    }
}

fn instance(name: &str, parent: &str, p: MaterialParams) -> MaterialInstance {
    MaterialInstance::new(name, parent)
        .with("base_color_factor", ParameterValue::Vec4(p.base_color))
        .with("roughness_factor", ParameterValue::Float(p.roughness))
        .with("metallic_factor", ParameterValue::Float(p.metallic))
        .with("emissive_factor", ParameterValue::Vec3(p.emissive))
}

/// A translucent material with `options`, the standard graph under another name.
fn translucent_material(name: &str, options: TranslucentOptions) -> Material {
    let mut material = standard_material(MaterialDomain::Translucent);
    material.name = name.into();
    material.translucent = options;
    material
}

#[allow(clippy::too_many_arguments)]
fn add_pane(
    rig: &mut Rig,
    name: &str,
    parent: &str,
    options: u32,
    p: MaterialParams,
    shape: OrientedBox,
    solid: bool,
    two_sided: bool,
) -> Pane {
    let mut inst = instance(name, parent, p);
    inst.two_sided = Some(two_sided);
    let material = rig.add_instance(inst);
    let id = rig.spawn(material, shape);
    Pane {
        id,
        material,
        params: p,
        options,
        shape,
        solid,
        two_sided,
    }
}

/// The renderer translucency test's floor and wall, drawn by the default material.
fn opaque_scene(rig: &mut Rig) {
    let floor = rig.r.scene_mut().add_material(MaterialParams::default());
    rig.spawn(
        floor,
        OrientedBox {
            position: Vec3::new(0.0, -0.5, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(20.0, 1.0, 20.0),
        },
    );
    let wall = rig.r.scene_mut().add_material(MaterialParams {
        base_color: [0.7, 0.3, 0.2, 1.0],
        roughness: 0.8,
        ..MaterialParams::default()
    });
    rig.spawn(
        wall,
        OrientedBox {
            position: Vec3::new(0.0, 1.5, -2.5),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(6.0, 3.0, 1.0),
        },
    );
}

fn pane_a_shape() -> OrientedBox {
    OrientedBox {
        position: Vec3::new(-0.3, 0.7, -0.8),
        rotation: yaw(20.0),
        scale: Vec3::new(1.6, 1.2, 0.02),
    }
}

fn pane_b_shape() -> OrientedBox {
    OrientedBox {
        position: Vec3::new(0.4, 0.5, -0.2),
        rotation: yaw(-15.0),
        scale: Vec3::new(1.0, 0.8, 0.02),
    }
}

fn pane_a_params() -> MaterialParams {
    params([0.2, 0.5, 0.9, 0.3], 0.35, [0.0; 3])
}

fn pane_b_params() -> MaterialParams {
    params([0.9, 0.7, 0.2, 0.55], 0.6, [0.04, 0.02, 0.0])
}

fn camera(eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(target)
}

fn glass_view() -> View {
    camera(at(0.2, 1.0, 2.2), at(0.0, 0.6, -1.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    /// No pane covers it: bit-identical to pre.
    Untouched,
    /// Near an edge: not compared.
    Skipped,
    /// The panes (bits of indices into the drawn order) over it, and the composite.
    Covered(u32, [f32; 4]),
}

fn interior(hit: &rcommon::Hit) -> bool {
    let l = [hit.local.x, hit.local.y, hit.local.z];
    (0..3).all(|i| i == hit.axis || l[i].abs() < 0.47)
}

fn surface(p: &Pane, normal: Vec3, dir: Vec3) -> Surface {
    let c = p.params.base_color;
    Surface {
        base_color: [c[0], c[1], c[2]],
        roughness: p.params.roughness,
        metallic: p.params.metallic,
        emissive: p.params.emissive,
        opacity: c[3],
        normal,
        view_dir: Vec3::new(-dir.x, -dir.y, -dir.z),
    }
}

/// The twin over `pre` for `panes` in drawing order. A two-sided pane composites its exit face
/// (normal toward the viewer) then its entry face, or the reverse with `front_first`.
fn twin_frame(
    view: &View,
    pre: &Frame,
    panes: &[Pane],
    light: &ForwardLight,
    front_first: bool,
) -> Vec<Expect> {
    let hdr = pre.hdr();
    let depth = pre.depth();
    let ids = pre.ids();
    let origin = WorldPos::ORIGIN;
    (0..(SIZE * SIZE) as usize)
        .map(|i| {
            let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
            let (eye, dir) = pixel_ray(view, origin, x, y);
            let mut dst = hdr[i];
            let mut mask = 0;
            let mut near_edge = false;
            for (k, pane) in panes.iter().enumerate() {
                let s = pane.shape.scale;
                let grown = OrientedBox {
                    scale: if pane.solid {
                        s * 1.06
                    } else {
                        Vec3::new(s.x * 1.06, s.y * 1.06, s.z * 1.5)
                    },
                    ..pane.shape
                };
                let Some((entry, exit)) = pane.shape.cast(eye, dir) else {
                    if let Some((g, _)) = grown.cast(eye, dir)
                        && depth_of(view, origin, g.point) >= depth[i] - 1e-4
                    {
                        near_edge = true;
                    }
                    continue;
                };
                if depth_of(view, origin, entry.point) < depth[i] {
                    continue;
                }
                let flat = |h: &rcommon::Hit| pane.solid || h.axis == 2;
                if !interior(&entry) || !flat(&entry) {
                    near_edge = true;
                    continue;
                }
                let front = twin::shade(light, &surface(pane, entry.normal, dir), pane.options);
                if pane.two_sided {
                    if !interior(&exit)
                        || !flat(&exit)
                        || depth_of(view, origin, exit.point) < depth[i] + 1e-4
                    {
                        near_edge = true;
                        continue;
                    }
                    let back =
                        twin::shade(light, &surface(pane, exit.normal * -1.0, dir), pane.options);
                    if front_first {
                        dst = twin::over(twin::over(dst, front), back);
                    } else {
                        dst = twin::over(twin::over(dst, back), front);
                    }
                } else {
                    dst = twin::over(dst, front);
                }
                mask |= 1 << k;
            }
            if near_edge {
                Expect::Skipped
            } else if mask == 0 {
                Expect::Untouched
            } else if depth[i] <= 0.0 || neighbourhood_edge(&ids, SIZE, SIZE, i) {
                Expect::Skipped
            } else {
                Expect::Covered(mask, dst)
            }
        })
        .collect()
}

/// Covered pixels within the tolerance, untouched ones bit-identical. Returns the covered
/// pixels per pane mask.
fn check(expect: &[Expect], pre: &Frame, post: &Frame) -> Vec<(u32, usize)> {
    let gpu = post.hdr();
    let pre_bytes = &pre.textures[SCENE_HDR];
    let post_bytes = &post.textures[SCENE_HDR];
    let mut masks = std::collections::BTreeMap::new();
    let mut bad = Vec::new();
    for (i, e) in expect.iter().enumerate() {
        match *e {
            Expect::Untouched => {
                if pre_bytes[i * 8..i * 8 + 8] != post_bytes[i * 8..i * 8 + 8] {
                    bad.push(format!("pixel {i} changed: {:?}", gpu[i]));
                }
            }
            Expect::Skipped => {}
            Expect::Covered(mask, twin) => {
                *masks.entry(mask).or_insert(0) += 1;
                if !within(gpu[i], twin) {
                    bad.push(format!("pixel {i}: gpu {:?} twin {twin:?}", gpu[i]));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} pixels differ: {:?}",
        bad.len(),
        &bad[..bad.len().min(8)]
    );
    masks.into_iter().collect()
}

fn covered(masks: &[(u32, usize)], mask: u32) -> usize {
    masks.iter().find(|m| m.0 == mask).map_or(0, |m| m.1)
}

const GBUFFER: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
];

#[test]
fn translucent_material_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.add_material(standard_material(MaterialDomain::Translucent));
    opaque_scene(&mut rig);
    let a = add_pane(
        &mut rig,
        "a",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_a_params(),
        pane_a_shape(),
        false,
        false,
    );
    let b = add_pane(
        &mut rig,
        "b",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_b_params(),
        pane_b_shape(),
        false,
        false,
    );
    let view = glass_view();
    let (pre, post) = rig.pre_post(&[a, b], &view);
    let order = rig.sorted(&view, &[b, a]);
    assert_eq!(order[0].id, a.id, "A is farther");
    let light = rig.r.scene().forward_light().clone();
    let expect = twin_frame(&view, &pre, &order, &light, false);
    let masks = check(&expect, &pre, &post);
    let (only_a, only_b, both) = (covered(&masks, 1), covered(&masks, 2), covered(&masks, 3));
    println!("A only {only_a}, B only {only_b}, both {both}");
    assert!(only_a >= 250, "{masks:?}");
    assert!(only_b >= 120, "{masks:?}");
    assert!(both >= 80, "{masks:?}");
    assert_eq!(
        (
            rig.counter("translucent.instances"),
            rig.counter("translucent.fallback")
        ),
        (2, 0)
    );
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.drawn, counters.fallback), (2, 0));
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

fn bottle(rig: &mut Rig) -> Pane {
    rig.add_material(standard_material(MaterialDomain::Translucent));
    opaque_scene(rig);
    add_pane(
        rig,
        "bottle",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        params([0.3, 0.8, 0.4, 0.35], 0.5, [0.0; 3]),
        OrientedBox {
            position: Vec3::new(0.0, 0.6, -1.0),
            // Turned 45°, so most rays leave through a side the entry face is not parallel
            // to. A back face's normal is flipped toward the viewer, so a ray through two
            // parallel faces shades both alike and their order changes nothing there.
            rotation: yaw(45.0),
            scale: Vec3::new(0.8, 0.8, 0.8),
        },
        true,
        true,
    )
}

#[test]
fn two_sided_translucent_draws_back_faces_first() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    let cube = bottle(&mut rig);
    let view = camera(at(0.6, 1.2, 1.5), at(0.0, 0.6, -1.0));
    let (pre, post) = rig.pre_post(&[cube], &view);
    let light = rig.r.scene().forward_light().clone();
    let expect = twin_frame(&view, &pre, &[cube], &light, false);
    let masks = check(&expect, &pre, &post);
    let compared = covered(&masks, 1);
    let wrong = twin_frame(&view, &pre, &[cube], &light, true);
    let gpu = post.hdr();
    let differing = expect
        .iter()
        .zip(&wrong)
        .enumerate()
        .filter(|(i, (e, w))| match (e, w) {
            (Expect::Covered(..), Expect::Covered(_, w)) => {
                (0..3).any(|c| (gpu[*i][c] - w[c]).abs() > 0.02)
            }
            _ => false,
        })
        .count();
    println!("{compared} compared, {differing} differ from front-then-back");
    assert!(compared >= 300, "{masks:?}");
    assert!(differing * 5 >= compared * 4, "{differing} of {compared}");
    let draw = rig
        .r
        .scene()
        .translucent_draws()
        .iter()
        .find(|d| d.material == cube.material)
        .copied()
        .expect("registered");
    assert!(draw.back_faces.is_some());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn translucent_options_shade_like_the_twin() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    let unlit = TranslucentOptions {
        lighting: TranslucentLighting::Unlit,
        ..TranslucentOptions::default()
    };
    let additive = TranslucentOptions {
        blend: TranslucentBlend::Additive,
        ..TranslucentOptions::default()
    };
    let plain = TranslucentOptions {
        preserve_specular: false,
        ..TranslucentOptions::default()
    };
    opaque_scene(&mut rig);
    let mut panes = Vec::new();
    for (k, (name, options)) in [("unlit", unlit), ("additive", additive), ("plain", plain)]
        .into_iter()
        .enumerate()
    {
        rig.add_material(translucent_material(name, options));
        let x = -0.75 + 0.75 * k as f32;
        panes.push(add_pane(
            &mut rig,
            &format!("{name}.i"),
            name,
            options.bits(),
            params(
                [0.3 + 0.2 * k as f32, 0.6, 0.8, 0.45],
                0.4,
                [0.05, 0.0, 0.02],
            ),
            OrientedBox {
                position: Vec3::new(x, 0.6, -0.8),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(0.6, 0.8, 0.02),
            },
            false,
            false,
        ));
    }
    let view = camera(at(0.0, 0.8, 1.4), at(0.0, 0.6, -0.8));
    let (pre, post) = rig.pre_post(&panes, &view);
    let light = rig.r.scene().forward_light().clone();
    let order = rig.sorted(&view, &panes);
    let expect = twin_frame(&view, &pre, &order, &light, false);
    let masks = check(&expect, &pre, &post);
    for (k, pane) in order.iter().enumerate() {
        let n = covered(&masks, 1 << k);
        println!("options {:#x}: {n} pixels", pane.options);
        assert!(n >= 80, "{masks:?}");
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn translucent_options_add_no_permutations() {
    let glass = translucent_material("glass", TranslucentOptions::default());
    let fire = translucent_material(
        "fire",
        TranslucentOptions {
            lighting: TranslucentLighting::Unlit,
            blend: TranslucentBlend::Additive,
            preserve_specular: false,
        },
    );
    assert_ne!(glass.translucent.bits(), fire.translucent.bits());
    let options = Default::default();
    assert_eq!(
        glass.graph.compile(&options).unwrap().hash,
        fire.graph.compile(&options).unwrap().hash,
        "one module"
    );
    let mut cook = PsoCook::new(settings(false));
    cook.add_material(glass.clone()).unwrap();
    cook.add_material(fire.clone()).unwrap();
    let manifest = cook.manifest().unwrap();
    let of = |name: &str| -> Vec<_> {
        manifest
            .records
            .iter()
            .filter(|r| r.label.starts_with(&format!("materials.{name}.")))
            .collect()
    };
    let (g, f) = (of("glass"), of("fire"));
    assert_eq!(g.len(), 4);
    assert_eq!(f.len(), 4);
    for (a, b) in g.iter().zip(&f) {
        assert_eq!(a.spec, b.spec, "{} and {}", a.label, b.label);
    }
    let mut library = MaterialLibrary::new(settings(false));
    library.add_material(glass).unwrap();
    library.add_material(fire).unwrap();
    let report = library.permutation_report();
    let row = |name: &str| {
        report
            .materials
            .iter()
            .find(|m| m.material == name)
            .unwrap()
    };
    let alone = standard_material(MaterialDomain::Translucent);
    let mut single = MaterialLibrary::new(settings(false));
    single.add_material(alone).unwrap();
    let one = single.permutation_report().surface;
    assert_eq!(row("glass").count, one);
    assert_eq!(row("fire").count, one);
    assert_eq!(report.surface, 2 * one);
}

#[test]
fn translucent_fallback_draws_while_compiling() {
    let Some(mut rig) = Rig::new(true) else {
        return;
    };
    opaque_scene(&mut rig);
    let view = glass_view();
    rig.frame(&view);
    rig.frame(&view);
    let pre = rig.read(&view);
    rig.add_material(standard_material(MaterialDomain::Translucent));
    let pane = add_pane(
        &mut rig,
        "a",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_a_params(),
        pane_a_shape(),
        false,
        false,
    );
    rig.frame(&view);
    assert_eq!(rig.counter("translucent.fallback"), 1);
    assert_eq!(rig.runtime.lock().unwrap().counters().fallback, 1);
    let light = rig.r.scene().forward_light().clone();
    // The fallback draws `fallback_params`: the instance's own factors here.
    let expect = twin_frame(&view, &pre, &[pane], &light, false);
    let masks = check(&expect, &pre, &rig.read(&view));
    assert!(covered(&masks, 1) >= 250, "{masks:?}");

    rig.wait();
    rig.frame(&view);
    rig.frame(&view);
    assert_eq!(rig.counter("translucent.fallback"), 0);
    assert_eq!(rig.counter("translucent.instances"), 1);
    assert_eq!(
        rig.runtime.lock().unwrap().status("a"),
        Some(InstanceStatus::Ready)
    );

    // With mat.uber_fallback off, the material's own pipelines draw in the first frame.
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    opaque_scene(&mut rig);
    rig.add_material(standard_material(MaterialDomain::Translucent));
    add_pane(
        &mut rig,
        "a",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_a_params(),
        pane_a_shape(),
        false,
        false,
    );
    rig.frame(&view);
    assert_eq!(rig.counter("translucent.fallback"), 0);
    assert_eq!(rig.counter("translucent.instances"), 1);
}

#[test]
fn translucent_instances_leave_the_gbuffer() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.add_material(standard_material(MaterialDomain::Translucent));
    rig.add_material(standard_decal_material());
    opaque_scene(&mut rig);
    let pane = add_pane(
        &mut rig,
        "a",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_a_params(),
        pane_a_shape(),
        false,
        false,
    );
    // Set before the first upload, and nothing a G-buffer draw would read.
    let flags = rig.r.scene().material_flags(pane.material);
    assert_eq!(flags & MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TRANSLUCENT);
    let view = glass_view();
    let gbuffer = |frame: &Frame| -> Vec<Vec<u8>> {
        GBUFFER
            .iter()
            .map(|name| frame.textures[name].clone())
            .collect()
    };
    let (pre, post) = rig.pre_post(&[pane], &view);
    let flags = rig.r.scene().material_flags(pane.material);
    assert_eq!(
        flags & (MATERIAL_FLAG_FEATURE_DRAWN | MATERIAL_FLAG_TWO_SIDED | MATERIAL_FLAG_RESOLVED),
        0
    );
    assert_eq!(flags & MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TRANSLUCENT);
    assert!(gbuffer(&pre) == gbuffer(&post), "the G-buffer is unchanged");
    assert_ne!(pre.textures[SCENE_HDR], post.textures[SCENE_HDR]);

    // A decal box around the pane and the floor below it marks the floor, never the pane.
    let decal = rig.add_instance(MaterialInstance::new("mark", "standard.decal"));
    let decals = rig.runtime.lock().unwrap().decals();
    let down = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    let mut desc = DecalDesc::new(decal, at(-0.3, 0.6, -0.8), down);
    desc.size_m = Vec3::new(1.4, 1.4, 1.6);
    decals.add(desc).unwrap();
    let (decal_only, decal_and_pane) = rig.pre_post(&[pane], &view);
    assert!(
        gbuffer(&decal_only) == gbuffer(&decal_and_pane),
        "the pane takes no decal"
    );
    let marked = decal_only.textures[GBUFFER_ALBEDO]
        .chunks(4)
        .zip(pre.textures[GBUFFER_ALBEDO].chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(marked >= 50, "the decal marks the floor: {marked}");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn removing_a_translucent_instance_drops_its_draw() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.add_material(standard_material(MaterialDomain::Translucent));
    opaque_scene(&mut rig);
    let pane = add_pane(
        &mut rig,
        "a",
        STANDARD_TRANSLUCENT,
        DEFAULT_OPTIONS,
        pane_a_params(),
        pane_a_shape(),
        false,
        false,
    );
    let view = glass_view();
    rig.wait();
    rig.frame(&view);
    assert!(rig.r.scene().translucent_draw(pane.material).is_some());
    rig.r.scene_mut().despawn(pane.id);
    {
        let mut rt = rig.runtime.lock().unwrap();
        rt.remove_instance(rig.r.scene_mut(), "a").unwrap();
    }
    assert!(rig.r.scene().translucent_draw(pane.material).is_none());
    assert!(rig.r.scene().translucent_draws().is_empty());
    rig.frame(&view);
    assert_eq!(rig.counter("translucent.instances"), 0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
