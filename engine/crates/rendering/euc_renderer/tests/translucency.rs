//! GPU tests of the translucent pass (REND-07) on whatever adapter is present (lavapipe in CI).
//! Each test returns early when there is no adapter. The goldens are analytic: each scene is
//! compared texel by texel with `translucency::twin` over the opaque frame captured with the
//! translucent instances hidden.

mod common;

use common::{depth_of, neighbourhood_edge, pixel_ray, within, Capture, Hit, OrientedBox};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::translucency::twin::{self, Surface};
use euc_renderer::translucency::{SortItem, DEFAULT_OPTIONS};
use euc_renderer::{
    ForwardLight, InsertionPoint, InstanceDesc, InstanceId, Mat4, MaterialParams, MeshData,
    RenderFeature, Renderer, RendererDesc, ResourceUse, UseKind, View, ViewId, FLAG_CAST_SHADOW,
    FLAG_HIDDEN, GBUFFER_DEPTH, MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED, SCENE_HDR,
    SHADOW_DEPTH,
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
        let device = Device::headless().ok()?;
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
                    dst = twin::over(dst, twin::shade(light, &back, DEFAULT_OPTIONS));
                }
                dst = twin::over(
                    dst,
                    twin::shade(light, &surface(entry.normal), DEFAULT_OPTIONS),
                );
                mask |= 1 << k;
            }
            if near_edge {
                Expect::Skipped
            } else if mask == 0 {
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
