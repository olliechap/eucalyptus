//! GPU tests of the translucent pass (REND-07) on whatever adapter is present (lavapipe in CI).
//! Each test returns early when there is no adapter. The goldens are analytic: each scene is
//! compared texel by texel with `translucency::twin` over the opaque frame captured with the
//! translucent instances hidden.

mod common;

use common::{depth_of, neighbourhood_edge, pixel_ray, within, Capture, Hit, OrientedBox};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::translucency::twin::{self, Surface};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use euc_renderer::forward_light::twin::fog_apply;
use euc_renderer::translucency::{SortItem, DEFAULT_OPTIONS};
use euc_renderer::{
    ForwardFog, ForwardLight, InsertionPoint, InstanceDesc, InstanceId, Mat4, MaterialParams,
    MeshData, RenderError, RenderFeature, Renderer, RendererDesc, ResourceUse, SortView,
    TranslucentItem, TranslucentLayer, UseKind, View, ViewId, FLAG_CAST_SHADOW, FLAG_HIDDEN,
    FORWARD_FOG, FORWARD_FOG_VOLUME, GBUFFER_DEPTH, MATERIAL_FLAG_TRANSLUCENT,
    MATERIAL_FLAG_TWO_SIDED, SCENE_HDR, SHADOW_DEPTH, TRANSLUCENT_QUEUE,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn degrees(d: f32) -> f32 {
    d.to_radians()
}

struct Rig {
    r: Renderer,
    capture: Capture,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).unwrap();
        Some(Self { r, capture })
    }

    fn frame(&mut self, views: &[View]) {
        self.r
            .render_and_capture(views, views[0].id)
            .expect("frame");
        self.r.device().wait_idle().expect("idle");
    }

    fn read(&self, view: ViewId) -> common::Frame {
        self.capture.read(self.r.device(), view)
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters("renderer.translucency")
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }
}

/// A box with its own mesh and material.
#[derive(Clone, Copy, Debug)]
struct Placed {
    id: InstanceId,
    params: MaterialParams,
    shape: OrientedBox,
    /// Two-sided: the far face draws first, facing the camera (REND-16).
    two_sided: bool,
}

fn add_box(
    rig: &mut Rig,
    params: MaterialParams,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    translucent: bool,
) -> Placed {
    add_mesh(
        rig,
        &MeshData::cube(0.5),
        params,
        position,
        rotation,
        scale,
        translucent,
    )
}

fn add_mesh(
    rig: &mut Rig,
    mesh: &MeshData,
    params: MaterialParams,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    translucent: bool,
) -> Placed {
    let device = rig.r.device().clone();
    let scene = rig.r.scene_mut();
    let mesh = scene.meshes_mut().upload(&device, mesh).unwrap();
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
    desc.rotation = rotation;
    desc.scale = scale;
    desc.material = material;
    desc.flags = FLAG_CAST_SHADOW;
    let id = scene.spawn(desc).unwrap();
    Placed {
        id,
        params,
        shape: OrientedBox {
            position,
            rotation,
            scale: Vec3::new(scale.x.abs(), scale.y.abs(), scale.z.abs()),
        },
        two_sided: false,
    }
}

fn glass(base: [f32; 4], roughness: f32, emissive: [f32; 3]) -> MaterialParams {
    MaterialParams {
        base_color: base,
        emissive,
        roughness,
        metallic: 0.0,
        occlusion: 1.0,
    }
}

fn set_hidden(rig: &mut Rig, panes: &[Placed], hidden: bool) {
    for p in panes {
        let flags = if hidden {
            FLAG_CAST_SHADOW | FLAG_HIDDEN
        } else {
            FLAG_CAST_SHADOW
        };
        rig.r.scene_mut().set_flags(p.id, flags).unwrap();
    }
}

fn camera(eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(target)
}

/// Pre (panes hidden) and post (panes shown) frames of `views`, two frames each.
fn pre_post(
    rig: &mut Rig,
    panes: &[Placed],
    views: &[View],
) -> (Vec<common::Frame>, Vec<common::Frame>) {
    set_hidden(rig, panes, true);
    rig.frame(views);
    rig.frame(views);
    let pre = views.iter().map(|v| rig.read(v.id)).collect();
    set_hidden(rig, panes, false);
    rig.frame(views);
    rig.frame(views);
    let post = views.iter().map(|v| rig.read(v.id)).collect();
    (pre, post)
}

/// The twin's result at one pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    /// No pane covers it: the GPU leaves it bit-identical to pre.
    Untouched,
    /// Near an edge or a side face: not compared.
    Skipped,
    /// The panes (indices into the drawn order) that cover it, and the composite.
    Covered(u32, [f32; 4]),
}

/// The twin over `pre` for `panes` in drawing order.
fn twin_frame(
    view: &View,
    pre: &common::Frame,
    panes: &[Placed],
    light: &ForwardLight,
) -> Vec<Expect> {
    twin_frame_with(view, pre, panes, light, None)
}

/// [`twin_frame`] with a screen-covering premultiplied colour `quad.1` blended in before pane
/// `quad.0` (after every pane when it is `panes.len()`).
fn twin_frame_with(
    view: &View,
    pre: &common::Frame,
    panes: &[Placed],
    light: &ForwardLight,
    quad: Option<(usize, [f32; 4])>,
) -> Vec<Expect> {
    twin_frame_fog(view, pre, panes, light, quad, None)
}

/// [`twin_frame_with`] with every pane's colour under a constant fog (in-scatter rgb,
/// transmittance a) in front of it (ENV-19).
fn twin_frame_fog(
    view: &View,
    pre: &common::Frame,
    panes: &[Placed],
    light: &ForwardLight,
    quad: Option<(usize, [f32; 4])>,
    fog: Option<[f32; 4]>,
) -> Vec<Expect> {
    let fogged = |c: [f32; 4]| fog.map_or(c, |f| fog_apply(c, f));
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
                if let Some((at, q)) = quad
                    && at == k
                {
                    dst = twin::over(dst, q);
                }
                // Near the silhouette: the box grown by 6% in its plane.
                let grown = OrientedBox {
                    scale: Vec3::new(
                        pane.shape.scale.x * 1.06,
                        pane.shape.scale.y * 1.06,
                        pane.shape.scale.z * 1.5,
                    ),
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
                    // Behind the opaque surface.
                    continue;
                }
                // Away from the face's edges; a one-sided pane only through its broad faces.
                let inside = |h: &Hit| {
                    let l = [h.local.x, h.local.y, h.local.z];
                    (0..3).all(|j| j == h.axis || l[j].abs() < 0.47)
                };
                if !inside(&entry) || (!pane.two_sided && entry.axis != 2) {
                    near_edge = true;
                    continue;
                }
                let p = pane.params;
                let surface = |normal: Vec3| Surface {
                    base_color: [p.base_color[0], p.base_color[1], p.base_color[2]],
                    roughness: p.roughness,
                    metallic: p.metallic,
                    emissive: p.emissive,
                    opacity: p.base_color[3],
                    normal,
                    view_dir: Vec3::new(-dir.x, -dir.y, -dir.z),
                };
                if pane.two_sided {
                    // The far face, its own normal turned to the camera, under the near one.
                    if !inside(&exit) || depth_of(view, origin, exit.point) < depth[i] {
                        near_edge = true;
                        continue;
                    }
                    let back = surface(exit.normal * -1.0);
                    dst = twin::over(dst, fogged(twin::shade(light, &back, DEFAULT_OPTIONS)));
                }
                dst = twin::over(
                    dst,
                    fogged(twin::shade(light, &surface(entry.normal), DEFAULT_OPTIONS)),
                );
                mask |= 1 << k;
            }
            if let Some((at, q)) = quad
                && at >= panes.len()
            {
                dst = twin::over(dst, q);
            }
            if near_edge {
                Expect::Skipped
            } else if mask == 0 && quad.is_none() {
                Expect::Untouched
            } else if depth[i] <= 0.0 || neighbourhood_edge(&ids, SIZE, SIZE, i) {
                // Sky, or an opaque edge.
                Expect::Skipped
            } else {
                Expect::Covered(mask, dst)
            }
        })
        .collect()
}

/// Checks the GPU frame against the twin: covered pixels within the tolerance, untouched ones
/// bit-identical to pre. Returns the covered pixels per pane mask.
fn check(expect: &[Expect], pre: &common::Frame, post: &common::Frame) -> Vec<(u32, usize)> {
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

fn sort_order(rig: &Rig, view: &View, panes: &[Placed]) -> Vec<Placed> {
    let scene = rig.r.scene();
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
    euc_renderer::translucency::order(eye, Vec3::new(0.0, 0.0, -1.0), false, &planes, &mut items);
    items
        .iter()
        .map(|item| *panes.iter().find(|p| p.id == item.id).unwrap())
        .collect()
}

/// Test 1's opaque floor and wall.
fn opaque_scene(rig: &mut Rig, wall: bool) {
    add_box(
        rig,
        MaterialParams::default(),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(20.0, 1.0, 20.0),
        false,
    );
    if wall {
        let params = MaterialParams {
            base_color: [0.7, 0.3, 0.2, 1.0],
            roughness: 0.8,
            ..MaterialParams::default()
        };
        add_box(
            rig,
            params,
            Vec3::new(0.0, 1.5, -2.5),
            Quat::IDENTITY,
            Vec3::new(6.0, 3.0, 1.0),
            false,
        );
    }
}

fn pane_a(rig: &mut Rig, scale_x: f32) -> Placed {
    add_box(
        rig,
        glass([0.2, 0.5, 0.9, 0.3], 0.35, [0.0; 3]),
        Vec3::new(-0.3, 0.7, -0.8),
        Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), degrees(20.0)),
        Vec3::new(scale_x, 1.2, 0.02),
        true,
    )
}

fn pane_b(rig: &mut Rig) -> Placed {
    add_box(
        rig,
        glass([0.9, 0.7, 0.2, 0.55], 0.6, [0.04, 0.02, 0.0]),
        Vec3::new(0.4, 0.5, -0.2),
        Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), degrees(-15.0)),
        Vec3::new(1.0, 0.8, 0.02),
        true,
    )
}

fn glass_view() -> View {
    camera(at(0.2, 1.0, 2.2), at(0.0, 0.6, -1.0))
}

#[test]
fn glass_over_a_lit_scene_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let a = pane_a(&mut rig, 1.6);
    let b = pane_b(&mut rig);
    let view = glass_view();
    let (pre, post) = pre_post(&mut rig, &[a, b], std::slice::from_ref(&view));
    let order = sort_order(&rig, &view, &[b, a]);
    assert_eq!(
        order.iter().map(|p| p.id).collect::<Vec<_>>(),
        [a.id, b.id],
        "A is farther"
    );
    let light = rig.r.scene().forward_light().clone();
    assert_eq!(
        light,
        euc_renderer::DirectionalLight::default().forward_light()
    );
    let expect = twin_frame(&view, &pre[0], &order, &light);
    let masks = check(&expect, &pre[0], &post[0]);
    let (only_a, only_b, both) = (covered(&masks, 1), covered(&masks, 2), covered(&masks, 3));
    println!("A only {only_a}, B only {only_b}, both {both}");
    assert!(only_a >= 250, "{masks:?}");
    assert!(only_b >= 120, "{masks:?}");
    assert!(both >= 80, "{masks:?}");
    assert_eq!(
        (
            rig.counter("translucent.instances"),
            rig.counter("translucent.fallback"),
            rig.counter("translucent.draws")
        ),
        (2, 2, 2)
    );
    let passes = &rig.r.last_report().passes;
    let index = |name: &str| passes.iter().position(|p| p == name);
    let translucency = index("view0/renderer.translucency").expect("translucency pass");
    assert!(index("view0/renderer.lighting").unwrap() < translucency);
    assert!(translucency < index("view0/test.capture").unwrap());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Composites `panes` in `order` with the twin and also in the reverse order, and checks the
/// GPU matches the first and not the second.
fn check_sorted(
    view: &View,
    pre: &common::Frame,
    post: &common::Frame,
    order: &[Placed],
    light: &ForwardLight,
) {
    let expect = twin_frame(view, pre, order, light);
    let masks = check(&expect, pre, post);
    let reversed: Vec<Placed> = order.iter().rev().copied().collect();
    let wrong = twin_frame(view, pre, &reversed, light);
    let gpu = post.hdr();
    let all = (1 << order.len()) - 1;
    let reverse_all = all;
    let mut total = 0;
    let mut differs = 0;
    for (i, (e, w)) in expect.iter().zip(&wrong).enumerate() {
        if let (Expect::Covered(m, _), Expect::Covered(rm, r)) = (e, w)
            && *m == all
            && *rm == reverse_all
        {
            total += 1;
            if (0..3).any(|c| (gpu[i][c] - r[c]).abs() > 0.02) {
                differs += 1;
            }
        }
    }
    println!("{masks:?}: {differs} of {total} three-pane pixels differ from the reverse order");
    assert!(total >= 150, "{total} pixels covered by all three");
    assert!(differs * 10 >= total * 9, "{differs} of {total}");
}

#[test]
fn translucent_sorted_back_to_front() {
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, false);
    let pane = |rig: &mut Rig, base: [f32; 3], position: Vec3| {
        add_box(
            rig,
            glass([base[0], base[1], base[2], 0.5], 0.6, [0.0; 3]),
            position,
            Quat::IDENTITY,
            Vec3::new(1.2, 1.2, 0.02),
            true,
        )
    };
    // Spawned front to back, so slot order is the wrong order.
    let b = pane(&mut rig, [0.1, 0.1, 0.9], Vec3::new(0.3, 0.7, -0.5));
    let g = pane(&mut rig, [0.1, 0.9, 0.1], Vec3::new(0.15, 0.65, -1.0));
    let r = pane(&mut rig, [0.9, 0.1, 0.1], Vec3::new(0.0, 0.6, -1.5));
    let front = camera(at(0.15, 0.65, 0.8), at(0.15, 0.65, -1.0));
    let (pre, post) = pre_post(&mut rig, &[b, g, r], std::slice::from_ref(&front));
    let light = rig.r.scene().forward_light().clone();
    check_sorted(&front, &pre[0], &post[0], &[r, g, b], &light);
    // From behind, the thin boxes' −Z faces face the camera and the order reverses.
    let behind = camera(at(0.15, 0.65, -2.8), at(0.15, 0.65, -1.0));
    let (pre, post) = pre_post(&mut rig, &[b, g, r], std::slice::from_ref(&behind));
    check_sorted(&behind, &pre[0], &post[0], &[b, g, r], &light);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn opaque_output_is_unchanged_by_translucent_instances() {
    let Some(mut rig) = Rig::new() else { return };
    // (a) No translucent material: no pass at all.
    opaque_scene(&mut rig, true);
    let view = glass_view();
    rig.frame(std::slice::from_ref(&view));
    let report = rig.r.last_report();
    let named = |list: &[String]| list.iter().any(|p| p.ends_with("renderer.translucency"));
    assert!(
        !named(&report.passes) && !named(&report.culled),
        "{report:?}"
    );
    assert_eq!(rig.counter("translucent.instances"), 0);

    // (b) and (c): the G-buffer and a shadow map, pre against post.
    let a = pane_a(&mut rig, 1.6);
    let b = pane_b(&mut rig);
    let mut shadow = View::shadow(ViewId(1), at(0.0, 6.0, -0.5), 8.0, 20.0, SIZE);
    shadow.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), degrees(-90.0));
    let views = [view, shadow];
    let (pre, post) = pre_post(&mut rig, &[a, b], &views);
    for name in common::CAPTURED.iter().filter(|n| **n != SCENE_HDR) {
        assert!(
            pre[0].textures[name] == post[0].textures[name],
            "{name} changed"
        );
    }
    let slots: Vec<u32> = rig
        .r
        .scene()
        .draw_items()
        .filter(|(slot, _, _)| {
            let id = rig.r.scene().slot_instance(*slot);
            id == Some(a.id) || id == Some(b.id)
        })
        .map(|(slot, _, _)| slot + 1)
        .collect();
    assert!(post[0]
        .ids()
        .iter()
        .all(|id| !slots.contains(&(id & 0x0fff_ffff))));
    // The panes are in view and drawn.
    assert_eq!(rig.counter("translucent.instances"), 2);
    assert!(pre[0].textures[SCENE_HDR] != post[0].textures[SCENE_HDR]);
    // They cast nothing into the shadow view above them.
    let depth = |f: &common::Frame| f.textures[SHADOW_DEPTH].clone();
    assert!(
        depth(&pre[1]).iter().any(|&b| b != 0),
        "the shadow view draws the scene"
    );
    assert!(depth(&pre[1]) == depth(&post[1]), "shadow depth changed");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

struct LaterGlass;

impl RenderFeature for LaterGlass {
    fn name(&self) -> &'static str {
        "test.later_glass"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            SCENE_HDR,
            UseKind::Modify,
        )]
    }

    fn build(
        &mut self,
        view: &View,
        graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
        if view.kind == euc_renderer::ViewKind::Shadow {
            return;
        }
        graph.add_pass(
            "test.later_glass",
            InsertionPoint::Translucency,
            euc_renderer::PassKind::Raster,
            |pass| {
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, euc_rhi::LoadOp::Load, euc_rhi::StoreOp::Store);
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_test(depth);
                }
                Box::new(|ctx| {
                    if ctx.begin_render_pass() {
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }
}

#[test]
fn translucency_builds_before_later_translucent_features() {
    let Some(mut rig) = Rig::new() else { return };
    rig.r.add_feature(Box::new(LaterGlass)).unwrap();
    opaque_scene(&mut rig, false);
    pane_a(&mut rig, 1.6);
    rig.frame(&[glass_view()]);
    let passes = &rig.r.last_report().passes;
    let index = |name: &str| passes.iter().position(|p| p == name);
    let glass = index("view0/renderer.translucency").expect("translucency pass");
    let later = index("view0/test.later_glass").expect("later pass");
    assert!(glass < later, "{passes:?}");
}

#[test]
fn mirrored_and_skinned_translucent_instances_draw() {
    let view = glass_view();
    // The upright pane's frame is the reference.
    let reference = |rig: &mut Rig, pane: Placed| {
        let (pre, post) = pre_post(rig, &[pane], std::slice::from_ref(&view));
        let light = rig.r.scene().forward_light().clone();
        let expect = twin_frame(&view, &pre[0], &[pane], &light);
        let masks = check(&expect, &pre[0], &post[0]);
        assert!(covered(&masks, 1) >= 250, "{masks:?}");
    };
    // Mirrored: the pane at x scale −1.6 covers the same box, and its front faces must draw.
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let mirrored = pane_a(&mut rig, -1.6);
    assert_eq!(rig.r.scene().is_mirrored(mirrored.id), Some(true));
    reference(&mut rig, mirrored);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());

    // Skinned: one joint, identity palette.
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let mut mesh = MeshData::cube(0.5);
    mesh.joints = vec![[0, 0, 0, 0]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    let skinned = add_mesh(
        &mut rig,
        &mesh,
        glass([0.2, 0.5, 0.9, 0.3], 0.35, [0.0; 3]),
        Vec3::new(-0.3, 0.7, -0.8),
        Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), degrees(20.0)),
        Vec3::new(1.6, 1.2, 0.02),
        true,
    );
    rig.r
        .scene_mut()
        .set_skin(skinned.id, &[Mat4::IDENTITY])
        .unwrap();
    reference(&mut rig, skinned);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn two_sided_default_translucent_boxes_draw_their_far_faces_first() {
    let view = glass_view();
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    // A thick box seen across a corner, so its far faces light differently from its near ones.
    let mut cube = add_box(
        &mut rig,
        glass([0.2, 0.5, 0.9, 0.3], 0.35, [0.0; 3]),
        Vec3::new(-0.2, 0.75, -0.6),
        Quat::from_axis_angle(Vec3::new(1.0, 1.0, 0.0).normalize_or_zero(), degrees(40.0)),
        Vec3::new(0.9, 0.9, 0.9),
        true,
    );
    let material = rig.r.scene().material_of(cube.id).unwrap();
    rig.r
        .scene_mut()
        .set_material_flags(
            material,
            MATERIAL_FLAG_TRANSLUCENT | MATERIAL_FLAG_TWO_SIDED,
        )
        .unwrap();
    cube.two_sided = true;
    let (pre, post) = pre_post(&mut rig, &[cube], std::slice::from_ref(&view));
    let light = rig.r.scene().forward_light().clone();
    let expect = twin_frame(&view, &pre[0], &[cube], &light);
    let masks = check(&expect, &pre[0], &post[0]);
    assert!(covered(&masks, 1) >= 250, "{masks:?}");
    // The covered pixels see more than one far face, each lit by its own normal.
    let faces: std::collections::BTreeSet<usize> = (0..(SIZE * SIZE) as usize)
        .filter(|&i| matches!(expect[i], Expect::Covered(..)))
        .filter_map(|i| {
            let (eye, dir) = pixel_ray(&view, WorldPos::ORIGIN, i as u32 % SIZE, i as u32 / SIZE);
            cube.shape.cast(eye, dir).map(|(_, exit)| exit.axis)
        })
        .collect();
    assert!(faces.len() >= 2, "{faces:?}");
    // One draw for the far faces and one for the near ones, both from the default pipelines.
    assert_eq!(rig.counter("translucent.draws"), 2);
    assert_eq!(rig.counter("translucent.fallback"), 1);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// A queue source (REND-14) that blends one screen-covering premultiplied colour per item, nearer
/// than any opaque surface, so only the queue's order decides where it lands.
struct QuadSource {
    /// Per item: the colour and the centre its sort depth is measured at.
    quads: Vec<([f32; 4], Vec3)>,
    pipelines: Vec<euc_rhi::PipelineHandle>,
    on: Arc<AtomicBool>,
}

impl RenderFeature for QuadSource {
    fn name(&self) -> &'static str {
        "test.quads"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            TRANSLUCENT_QUEUE,
            UseKind::Modify,
        )]
    }

    fn register(&mut self, ctx: &mut euc_renderer::PrepareContext<'_>) -> Result<(), RenderError> {
        for (c, _) in &self.quads {
            let source = format!(
                "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
                    let p = array(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
                    return vec4<f32>(p[i], 0.999, 1.0);
                }}
                @fragment fn fs() -> @location(0) vec4<f32> {{
                    return vec4<f32>({:?}, {:?}, {:?}, {:?});
                }}",
                c[0], c[1], c[2], c[3]
            );
            let mut desc =
                euc_rhi::GraphicsPipelineDesc::new("test.quad", ctx.shaders.stage(&source, "vs"));
            desc.fragment = Some(ctx.shaders.stage(&source, "fs"));
            desc.depth = Some(euc_rhi::DepthState::reverse_z(
                euc_rhi::Format::Depth32Float,
                false,
            ));
            desc.color_targets = vec![euc_rhi::ColorTarget::blended(
                euc_rhi::Format::Rgba16Float,
                euc_rhi::BlendMode::Premultiplied,
            )];
            self.pipelines.push(euc_renderer::deferred::create_pipeline(
                ctx.device,
                ctx.shaders,
                euc_rhi::PipelineDesc::Graphics(desc),
            )?);
        }
        Ok(())
    }

    fn build(
        &mut self,
        view: &View,
        _graph: &mut euc_renderer::RenderGraph,
        ctx: &euc_renderer::BuildContext<'_>,
    ) {
        if view.kind == euc_renderer::ViewKind::Shadow || !self.on.load(Ordering::Relaxed) {
            return;
        }
        let sort = SortView::new(view, ctx.scene);
        let items = self
            .quads
            .iter()
            .enumerate()
            .map(|(i, (_, centre))| TranslucentItem {
                layer: TranslucentLayer::Sorted,
                depth: sort.depth(*centre),
                tie: i as u64,
                batch: None,
                payload: i as u32,
            })
            .collect();
        let pipelines = self.pipelines.clone();
        ctx.translucent.submit(
            "test.quads",
            Box::new(move |_pass| {
                Box::new(move |ctx, span| {
                    for &i in span {
                        ctx.encoder.set_pipeline(pipelines[i as usize]);
                        ctx.encoder.draw(3, 1, 0, 0);
                    }
                })
            }),
            items,
        );
    }
}

#[test]
fn a_source_between_two_panes_blends_between_them() {
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let a = pane_a(&mut rig, 1.6);
    let b = pane_b(&mut rig);
    let view = glass_view();
    let (ca, _) = rig.r.scene().bounds(a.id).unwrap();
    let (cb, _) = rig.r.scene().bounds(b.id).unwrap();
    // A is farther; the quad sorts halfway between the two panes.
    let q = [0.1, 0.05, 0.3, 0.4];
    let on = Arc::new(AtomicBool::new(false));
    rig.r
        .add_feature(Box::new(QuadSource {
            quads: vec![(q, (ca + cb) * 0.5)],
            pipelines: Vec::new(),
            on: on.clone(),
        }))
        .unwrap();
    let (pre, _) = pre_post(&mut rig, &[a, b], std::slice::from_ref(&view));
    on.store(true, Ordering::Relaxed);
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let post = [rig.read(view.id)];
    let light = rig.r.scene().forward_light().clone();
    let base = &pre[0];
    let order = [a, b];
    let expect = twin_frame_with(&view, base, &order, &light, Some((1, q)));
    let masks = check(&expect, base, &post[0]);
    let both = covered(&masks, 3);
    assert!(both >= 80, "{masks:?}");
    // The old order, every other feature after glass, gives a different picture where both
    // panes cover.
    let old = twin_frame_with(&view, base, &order, &light, Some((2, q)));
    let gpu = post[0].hdr();
    let differs = (0..gpu.len())
        .filter(|&i| matches!(expect[i], Expect::Covered(3, _)))
        .filter(|&i| match old[i] {
            Expect::Covered(_, o) => (0..3).any(|c| (gpu[i][c] - o[c]).abs() > 0.01),
            _ => false,
        })
        .count();
    assert!(differs * 10 >= both * 9, "{differs} of {both}");
    assert_eq!(
        (
            rig.counter("translucent.queue_items"),
            rig.counter("translucent.queue_sources"),
            rig.counter("translucent.queue_spans"),
            rig.counter("translucent.draws"),
        ),
        (3, 2, 3, 2)
    );
    assert_eq!(rig.r.last_report().translucent_late, 0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

type Log = Arc<Mutex<Vec<(&'static str, Vec<u32>)>>>;

/// A queue source that draws nothing and logs the spans it is asked to record.
struct LogSource {
    name: &'static str,
    items: Vec<TranslucentItem>,
    log: Log,
    declare: bool,
    /// Submits with `submit_ordered` and logs the spans it is told here (VFX-26).
    ordered: Option<Log>,
}

impl RenderFeature for LogSource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn uses(&self) -> Vec<ResourceUse> {
        if !self.declare {
            return Vec::new();
        }
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            TRANSLUCENT_QUEUE,
            UseKind::Modify,
        )]
    }

    fn build(
        &mut self,
        view: &View,
        _graph: &mut euc_renderer::RenderGraph,
        ctx: &euc_renderer::BuildContext<'_>,
    ) {
        if view.kind == euc_renderer::ViewKind::Shadow {
            return;
        }
        let (name, log) = (self.name, self.log.clone());
        let setup: euc_renderer::TranslucentSetup = Box::new(move |_pass| {
            Box::new(move |_ctx, span| {
                log.lock().unwrap().push((name, span.to_vec()));
            })
        });
        match self.ordered.clone() {
            None => ctx.translucent.submit(name, setup, self.items.clone()),
            Some(told) => ctx.translucent.submit_ordered(
                name,
                setup,
                self.items.clone(),
                Box::new(move |spans| {
                    let mut told = told.lock().unwrap();
                    told.extend(spans.iter().map(|s| (name, s.clone())));
                }),
            ),
        }
    }
}

fn item(layer: TranslucentLayer, depth: f32, batch: Option<u64>, payload: u32) -> TranslucentItem {
    TranslucentItem {
        layer,
        depth,
        tie: 0,
        batch,
        payload,
    }
}

#[test]
fn queue_records_sources_back_to_front_between_its_layers() {
    use TranslucentLayer::{After, Before, Sorted};
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, false);
    let log: Log = Arc::default();
    let told: Log = Arc::default();
    let source = |name, items| LogSource {
        name,
        items,
        log: log.clone(),
        declare: true,
        ordered: (name == "test.x").then(|| told.clone()),
    };
    rig.r
        .add_feature(Box::new(source(
            "test.x",
            vec![
                item(Sorted, 30.0, Some(1), 0),
                item(Sorted, 20.0, Some(1), 1),
                item(After, 99.0, None, 2),
                item(Sorted, 5.0, Some(1), 3),
            ],
        )))
        .unwrap();
    rig.r
        .add_feature(Box::new(source(
            "test.y",
            vec![
                item(Sorted, 10.0, Some(7), 0),
                item(Before, 0.0, None, 1),
                item(Sorted, 40.0, Some(7), 2),
                item(Sorted, 9.0, Some(7), 3),
            ],
        )))
        .unwrap();
    rig.frame(&[glass_view()]);
    let got = log.lock().unwrap().clone();
    assert_eq!(
        got,
        vec![
            ("test.y", vec![1]),
            ("test.y", vec![2]),
            ("test.x", vec![0, 1]),
            ("test.y", vec![0, 3]),
            ("test.x", vec![3]),
            ("test.x", vec![2]),
        ]
    );
    // A source that asks is told its own spans, in draw order, before they are recorded.
    assert_eq!(
        told.lock().unwrap().clone(),
        vec![
            ("test.x", vec![0, 1]),
            ("test.x", vec![3]),
            ("test.x", vec![2]),
        ]
    );
    assert_eq!(
        (
            rig.counter("translucent.queue_items"),
            rig.counter("translucent.queue_sources"),
            rig.counter("translucent.queue_spans"),
            rig.counter("translucent.instances"),
        ),
        (8, 2, 6, 0)
    );
    // The queue's pass draws though no glass is in view.
    let passes = &rig.r.last_report().passes;
    assert!(passes.iter().any(|p| p == "view0/renderer.translucency"));
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn items_from_a_feature_that_builds_late_are_dropped_and_counted() {
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, false);
    let log: Log = Arc::default();
    // No `TRANSLUCENT_QUEUE` use: it builds after the queue is drawn.
    rig.r
        .add_feature(Box::new(LogSource {
            name: "test.late",
            items: vec![item(TranslucentLayer::Sorted, 1.0, None, 0); 3],
            log: log.clone(),
            declare: false,
            ordered: None,
        }))
        .unwrap();
    rig.frame(&[glass_view()]);
    assert!(log.lock().unwrap().is_empty());
    assert_eq!(rig.r.last_report().translucent_late, 3);
    let report = rig.r.last_report();
    let named = |list: &[String]| list.iter().any(|p| p.ends_with("renderer.translucency"));
    assert!(!named(&report.passes) && !named(&report.culled));
}

#[test]
fn another_source_between_glass_items_changes_no_glass_pixel() {
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let a = pane_a(&mut rig, 1.6);
    let b = pane_b(&mut rig);
    let view = glass_view();
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let alone = rig.read(view.id);
    let alone_draws = rig.counter("translucent.draws");
    // A source that draws nothing, with items before, between and after the panes.
    let (ca, _) = rig.r.scene().bounds(a.id).unwrap();
    let (cb, _) = rig.r.scene().bounds(b.id).unwrap();
    let sort = |c: Vec3| {
        let d = c - view.position.relative_to(rig.r.scene().origin());
        d.dot(d)
    };
    let log: Log = Arc::default();
    rig.r
        .add_feature(Box::new(LogSource {
            name: "test.between",
            items: vec![
                item(TranslucentLayer::Sorted, sort(ca) * 4.0, None, 0),
                item(TranslucentLayer::Sorted, sort((ca + cb) * 0.5), None, 1),
                item(TranslucentLayer::Sorted, 0.0, None, 2),
            ],
            log: log.clone(),
            declare: true,
            ordered: None,
        }))
        .unwrap();
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let with = rig.read(view.id);
    assert!(alone.textures[SCENE_HDR] == with.textures[SCENE_HDR]);
    assert_eq!(rig.counter("translucent.draws"), alone_draws);
    let got: Vec<u32> = log
        .lock()
        .unwrap()
        .iter()
        .flat_map(|(_, s)| s.clone())
        .collect();
    assert_eq!(&got[got.len() - 3..], [0, 1, 2]);
    assert_eq!(rig.counter("translucent.queue_spans"), 5);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Publishes a constant fog for every main view, as the environment publishes its integrated
/// volume (ENV-19): 4³ texels of one value, and a far distance of a centimetre, so everything
/// drawn takes the whole of it.
struct ConstantFog {
    fog: Arc<Mutex<Option<[f32; 4]>>>,
    gpu: Option<(euc_rhi::Buffer, euc_rhi::Texture)>,
}

/// An `f32` as half-float bits (normal values and 0; truncates).
fn half_bits(v: f32) -> u16 {
    if v == 0.0 {
        return 0;
    }
    let b = v.to_bits();
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    (((b >> 16) & 0x8000) | ((exp as u32) << 10) | ((b >> 13) & 0x3ff)) as u16
}

impl RenderFeature for ConstantFog {
    fn name(&self) -> &'static str {
        "test.fog"
    }

    fn register(&mut self, ctx: &mut euc_renderer::PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let buffer = device.create_buffer(&euc_rhi::BufferDesc::new(
            "test.fog",
            ForwardFog::BYTES,
            euc_rhi::BufferUsage::UNIFORM | euc_rhi::BufferUsage::COPY_DST,
        ))?;
        let grid = ForwardFog {
            dims: [4; 3],
            tile_px: 16,
            far_m: 0.01,
        };
        device.write_buffer(buffer, 0, &grid.to_bytes())?;
        let mut desc = euc_rhi::TextureDesc::d2(
            "test.fog_volume",
            4,
            4,
            euc_rhi::Format::Rgba16Float,
            euc_rhi::TextureUsage::SAMPLED | euc_rhi::TextureUsage::COPY_DST,
        );
        desc.dimension = euc_rhi::TextureDimension::D3;
        desc.extent = [4; 3];
        self.gpu = Some((buffer, device.create_texture(&desc)?));
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut euc_renderer::PrepareContext<'_>) -> Result<(), RenderError> {
        if let (Some((_, volume)), Some(value)) = (self.gpu, *self.fog.lock().unwrap()) {
            let texel: Vec<u8> = value
                .iter()
                .flat_map(|v| half_bits(*v).to_le_bytes())
                .collect();
            let mut region = euc_rhi::TextureRegion::full(4, 4);
            region.extent[2] = 4;
            ctx.device
                .write_texture(volume, &region, &texel.repeat(64), None)?;
        }
        Ok(())
    }

    fn build(
        &mut self,
        view: &View,
        graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
        if view.kind == euc_renderer::ViewKind::Shadow || self.fog.lock().unwrap().is_none() {
            return;
        }
        if let Some((buffer, volume)) = self.gpu {
            graph.import_buffer(FORWARD_FOG, buffer, euc_rhi::AccessScope::UNIFORM);
            graph.import_texture(
                FORWARD_FOG_VOLUME,
                volume,
                euc_rhi::TextureState::ShaderRead,
            );
        }
    }
}

/// ENV-19: each glass face takes the fog in front of it, `(T·c + a·S, a)` of the twin's shade,
/// over an opaque scene the fog (here no environment's) leaves as it was.
#[test]
fn glass_takes_the_fog_in_front_of_it() {
    let Some(mut rig) = Rig::new() else { return };
    let value = [0.25, 0.5, 0.125, 0.5];
    let fog = Arc::new(Mutex::new(Some(value)));
    rig.r
        .add_feature(Box::new(ConstantFog {
            fog: fog.clone(),
            gpu: None,
        }))
        .unwrap();
    opaque_scene(&mut rig, true);
    let a = pane_a(&mut rig, 1.6);
    let b = pane_b(&mut rig);
    let view = glass_view();
    let (pre, post) = pre_post(&mut rig, &[a, b], std::slice::from_ref(&view));
    let light = rig.r.scene().forward_light().clone();
    let order = sort_order(&rig, &view, &[b, a]);
    let expect = twin_frame_fog(&view, &pre[0], &order, &light, None, Some(value));
    let masks = check(&expect, &pre[0], &post[0]);
    assert!(covered(&masks, 1) >= 250, "{masks:?}");
    assert!(covered(&masks, 3) >= 80, "{masks:?}");
    // Without the fog the same panes are the unfogged twin: the fog did change them.
    let plain = twin_frame(&view, &pre[0], &order, &light);
    let gpu = post[0].hdr();
    let differs = (0..gpu.len())
        .filter(|&i| match plain[i] {
            Expect::Covered(_, o) => (0..3).any(|c| (gpu[i][c] - o[c]).abs() > 0.02),
            _ => false,
        })
        .count();
    assert!(
        differs >= 300,
        "{differs} fogged pixels differ from the plain twin"
    );
    // A fog that lets everything through and adds nothing draws the image without fog, bit
    // for bit: the fog part bound to nothing is the old shading.
    *fog.lock().unwrap() = Some([0.0, 0.0, 0.0, 1.0]);
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let clear = rig.read(view.id);
    *fog.lock().unwrap() = None;
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let none = rig.read(view.id);
    assert!(
        clear.hdr() == none.hdr(),
        "a clear fog changed the glass image"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Live textures and buffers once the GPU is idle and freed handles are gone.
fn live(r: &Renderer) -> (u32, u32) {
    let device = r.device();
    device.wait_idle().expect("idle");
    device.collect_garbage();
    let m = device.memory_report();
    (m.textures, m.buffers)
}

/// REND-50: a second view drawn every `VIEW_KEEP_FRAMES` frames keeps its sorted translucent
/// list (the same live counts, nothing new made), and once it is no longer drawn its list is
/// freed on the renderer's grace, back to the one-view counts.
#[test]
fn a_view_drawn_every_eighth_frame_keeps_its_translucent_list() {
    use euc_renderer::{FrameInput, VIEW_KEEP_FRAMES};
    let Some(mut rig) = Rig::new() else { return };
    opaque_scene(&mut rig, true);
    let a = pane_a(&mut rig, 1.6);
    pane_b(&mut rig);
    let first = glass_view();
    let mut second = camera(at(-0.4, 1.2, 2.4), at(0.0, 0.6, -1.0));
    second.id = ViewId(7);
    let render = |r: &mut Renderer, views: &[View]| {
        r.render(&FrameInput { views, time: 0.0 }).expect("frame");
    };
    // The view's grace, then the graph pool's for the textures it gave back.
    let only_first = |r: &mut Renderer| {
        for _ in 0..2 * VIEW_KEEP_FRAMES + 2 {
            render(r, std::slice::from_ref(&first));
        }
        live(r)
    };
    let one_view = only_first(&mut rig.r);
    let cycle = |r: &mut Renderer| {
        for i in 0..VIEW_KEEP_FRAMES {
            if i == 0 {
                render(r, &[first.clone(), second.clone()]);
            } else {
                render(r, std::slice::from_ref(&first));
            }
        }
    };
    for _ in 0..2 {
        cycle(&mut rig.r);
    }
    assert!(
        rig.counter("translucent.instances") >= 1,
        "pane A ({:?}) is drawn",
        a.id
    );
    let settled = live(&rig.r);
    let made = {
        let m = rig.r.device().memory_report();
        (m.textures_created, m.buffers_created)
    };
    for round in 0..3 {
        cycle(&mut rig.r);
        assert_eq!(live(&rig.r), settled, "round {round}: the same live counts");
        let m = rig.r.device().memory_report();
        assert_eq!(
            (m.textures_created, m.buffers_created),
            made,
            "round {round}: nothing new was made"
        );
    }
    // Buffers only: the test's capture feature keeps per-view textures of its own.
    assert_eq!(
        only_first(&mut rig.r).1,
        one_view.1,
        "the second view's list is freed"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
