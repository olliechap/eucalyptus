//! GPU tests of the deferred path on whatever adapter is present (lavapipe in CI). Each test
//! returns early when there is no adapter.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    DebugView, FrameInput, InstanceDesc, InstanceId, Mat4, MaterialParams, MeshData, PipelineKind,
    Renderer, RendererDesc, RendererSettings, SpriteFeature, View, ViewId, ViewKind,
    MATERIAL_FLAG_TWO_SIDED,
};
use euc_rhi::{Device, Format, SpriteDraw, SpriteVertex};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn renderer() -> Option<Renderer> {
    let device = Device::headless_for_test()?;
    Some(Renderer::new(&device, RendererDesc::default()).expect("renderer"))
}

fn add_cube(r: &mut Renderer, material: MaterialParams, position: WorldPos) -> InstanceId {
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(material);
    let mut desc = InstanceDesc::new(geometry, position);
    desc.material = material;
    scene.spawn(desc).unwrap()
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2], image[i + 3]]
}

fn srgb(linear: f32) -> u8 {
    let c = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0 + 0.5) as u8
}

fn close(a: [u8; 4], b: [u8; 3], tolerance: u8) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= tolerance)
}

fn capture(r: &mut Renderer, views: &[View]) -> Vec<u8> {
    r.render_and_capture(views, views[0].id)
        .expect("frame")
        .to_rgba8()
        .expect("rgba8")
}

#[test]
fn the_face_toward_the_light_is_brighter() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    // Light travels along -X, so the +X face faces it. Seen from (1.6, 0, 1.6), +X is on the right.
    let mut lit = euc_renderer::DeferredFeature::new();
    lit.light.direction = Vec3::new(-1.0, 0.0, 0.0);
    r.remove_feature(euc_renderer::DeferredFeature::NAME);
    r.add_feature(Box::new(lit)).unwrap();
    let image = capture(&mut r, &[camera(at(1.6, 0.0, 1.6), WorldPos::ORIGIN)]);
    let lit = pixel(&image, SIZE / 2 + 8, SIZE / 2);
    let shaded = pixel(&image, SIZE / 2 - 8, SIZE / 2);
    let corner = pixel(&image, 0, 0);
    let sum = |p: [u8; 4]| p[0] as u32 + p[1] as u32 + p[2] as u32;
    assert!(
        sum(lit) > sum(shaded) + 100,
        "lit {lit:?} shaded {shaded:?}"
    );
    assert!(
        sum(shaded) > sum(corner),
        "ambient {shaded:?} sky {corner:?}"
    );
    let report = r.last_report();
    for pass in [
        "view0/renderer.gbuffer",
        "view0/renderer.lighting",
        "view0/renderer.tonemap",
    ] {
        assert!(
            report.passes.iter().any(|p| p == pass),
            "{:?}",
            report.passes
        );
    }
    assert!(r.graph_json().unwrap().contains("gbuffer.albedo"));
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn gbuffer_debug_views_show_material_values() {
    let Some(mut r) = renderer() else { return };
    let material = MaterialParams {
        base_color: [0.2, 0.4, 0.6, 1.0],
        emissive: [0.25, 0.0, 0.5],
        roughness: 0.3,
        metallic: 0.7,
        occlusion: 0.4,
    };
    add_cube(&mut r, material, WorldPos::ORIGIN);
    // Looking straight at the +Z face from 4 m.
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let centre = |r: &mut Renderer, view: DebugView| {
        r.set_debug_view(view);
        let image = capture(r, &views);
        (pixel(&image, SIZE / 2, SIZE / 2), pixel(&image, 1, 1))
    };
    let (c, bg) = centre(&mut r, DebugView::Albedo);
    assert!(
        close(c, [srgb(0.2), srgb(0.4), srgb(0.6)], 2),
        "albedo {c:?}"
    );
    assert!(close(bg, [0, 0, 0], 0), "background {bg:?}");
    let (c, _) = centre(&mut r, DebugView::Normals);
    assert!(close(c, [srgb(0.5), srgb(0.5), 255], 2), "normal {c:?}");
    let (c, _) = centre(&mut r, DebugView::RoughnessMetal);
    assert!(
        close(c, [srgb(0.3), srgb(0.7), 0], 2),
        "roughness/metal {c:?}"
    );
    let (c, _) = centre(&mut r, DebugView::Emissive);
    assert!(close(c, [srgb(0.25), 0, srgb(0.5)], 2), "emissive {c:?}");
    // The albedo target's alpha holds the material occlusion.
    let (c, _) = centre(&mut r, DebugView::Occlusion);
    assert!(close(c, [srgb(0.4); 3], 2), "occlusion {c:?}");
    // 3.5 m away: 1 - 3.5 / 100.
    let (c, bg) = centre(&mut r, DebugView::Depth);
    assert!(close(c, [srgb(0.965); 3], 2), "depth {c:?}");
    assert!(close(bg, [0, 0, 0], 0));
    let (c, _) = centre(&mut r, DebugView::MotionVectors);
    assert!(
        close(c, [srgb(0.5), srgb(0.5), srgb(0.5)], 2),
        "still {c:?}"
    );
    let (c, bg) = centre(&mut r, DebugView::InstanceIds);
    assert!(c[0] as u32 + c[1] as u32 + c[2] as u32 > 50 && bg[..3] == [0, 0, 0]);
    let (c, _) = centre(&mut r, DebugView::LodIds);
    assert!(close(c, [0, 255, 0], 0), "lod 0 is green: {c:?}");
    let (c, _) = centre(&mut r, DebugView::Overdraw);
    assert!(c[0] > 0 && bg[..3] == [0, 0, 0], "overdraw {c:?}");
    // A debug view replaces the lit image, so lighting and tonemap are culled.
    let report = r.last_report().clone();
    assert!(
        report.culled.iter().any(|p| p == "view0/renderer.lighting"),
        "{report:?}"
    );
    assert!(report.passes.iter().any(|p| p == "view0/renderer.overdraw"));
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn feature_drawn_materials_leave_the_default_gbuffer_pass() {
    let Some(mut r) = renderer() else { return };
    let material = MaterialParams {
        base_color: [0.2, 0.4, 0.6, 1.0],
        ..MaterialParams::default()
    };
    add_cube(&mut r, material, WorldPos::ORIGIN);
    r.set_debug_view(DebugView::Albedo);
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let drawn = pixel(&capture(&mut r, &views), SIZE / 2, SIZE / 2);
    assert!(
        close(drawn, [srgb(0.2), srgb(0.4), srgb(0.6)], 2),
        "{drawn:?}"
    );
    let id = euc_renderer::MaterialId(1);
    r.scene_mut()
        .set_material_flags(id, euc_renderer::MATERIAL_FLAG_FEATURE_DRAWN)
        .unwrap();
    assert_eq!(
        r.scene().material_flags(id),
        euc_renderer::MATERIAL_FLAG_FEATURE_DRAWN
    );
    let skipped = pixel(&capture(&mut r, &views), SIZE / 2, SIZE / 2);
    assert!(close(skipped, [0, 0, 0], 0), "{skipped:?}");
    // Overdraw still counts it.
    r.set_debug_view(DebugView::Overdraw);
    let counted = pixel(&capture(&mut r, &views), SIZE / 2, SIZE / 2);
    assert!(counted[0] > 0, "{counted:?}");
    assert!(r
        .scene_mut()
        .set_material_flags(euc_renderer::MaterialId(9), 1)
        .is_err());
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn motion_vectors_follow_a_moving_instance() {
    let Some(mut r) = renderer() else { return };
    let id = add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    r.set_debug_view(DebugView::MotionVectors);
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    capture(&mut r, &views);
    r.scene_mut()
        .set_transform(id, at(0.1, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE)
        .unwrap();
    let image = capture(&mut r, &views);
    let c = pixel(&image, SIZE / 2, SIZE / 2);
    // Moving right gives positive x motion: red above the 0.5 grey.
    assert!(
        c[0] > srgb(0.5) + 20 && c[1].abs_diff(srgb(0.5)) <= 2,
        "motion {c:?}"
    );
    // Next frame with no movement: no motion.
    let image = capture(&mut r, &views);
    let c = pixel(&image, SIZE / 2, SIZE / 2);
    assert!(
        close(c, [srgb(0.5), srgb(0.5), srgb(0.5)], 2),
        "settled {c:?}"
    );
}

#[test]
fn skinned_meshes_follow_their_joint_palette() {
    let Some(mut r) = renderer() else { return };
    let device = r.device().clone();
    let mut mesh = MeshData::cube(0.5);
    mesh.joints = vec![[0, 0, 0, 0]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    let scene = r.scene_mut();
    let mesh = scene.meshes_mut().upload(&device, &mesh).unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let id = scene
        .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
        .unwrap();
    scene.set_skin(id, &[Mat4::IDENTITY]).unwrap();
    r.set_debug_view(DebugView::InstanceIds);
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let image = capture(&mut r, &views);
    assert_ne!(pixel(&image, SIZE / 2, SIZE / 2)[..3], [0, 0, 0]);
    assert_eq!(pixel(&image, SIZE - 4, SIZE / 2)[..3], [0, 0, 0]);
    // Moving the joint 1.2 m right moves the drawn box with it.
    r.scene_mut()
        .set_skin(id, &[Mat4::from_translation(Vec3::new(1.2, 0.0, 0.0))])
        .unwrap();
    let image = capture(&mut r, &views);
    assert_eq!(pixel(&image, SIZE / 2 - 8, SIZE / 2)[..3], [0, 0, 0]);
    assert_ne!(pixel(&image, SIZE - 12, SIZE / 2)[..3], [0, 0, 0]);
    assert_eq!(
        r.feature_counters("renderer.direct_draws"),
        vec![
            ("draws.static", 0),
            ("draws.skinned", 1),
            ("draws.mirrored", 0),
            ("draws.two_sided", 0)
        ]
    );
}

/// REND-13: a mirroring transform reverses the winding, so mirrored instances draw in their own
/// bins with clockwise front faces. A mirrored cube and its upright twin show the same outer
/// faces: the same coverage, depth and outward normals.
#[test]
fn mirrored_instances_show_their_outer_faces() {
    let Some(mut r) = renderer() else { return };
    let left = at(-0.8, 0.0, 0.0);
    let right = at(0.8, 0.0, 0.0);
    let upright = add_cube(&mut r, MaterialParams::default(), left);
    let mirrored = add_cube(&mut r, MaterialParams::default(), right);
    r.scene_mut()
        .set_transform(mirrored, right, Quat::IDENTITY, Vec3::new(-1.0, 1.0, 1.0))
        .unwrap();
    assert_eq!(r.scene().is_mirrored(upright), Some(false));
    assert_eq!(r.scene().is_mirrored(mirrored), Some(true));
    // Head-on from 4 m: the twins are mirror images across x = 0.
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let mirror = |x: u32| SIZE - 1 - x;

    r.set_debug_view(DebugView::InstanceIds);
    let ids = capture(&mut r, &views);
    let covered = |x: u32, y: u32| pixel(&ids, x, y)[..3] != [0, 0, 0];
    let mut left_px = 0;
    let mut differ = 0;
    for y in 0..SIZE {
        for x in 0..SIZE / 2 {
            left_px += u32::from(covered(x, y));
            differ += u32::from(covered(x, y) != covered(mirror(x), y));
        }
    }
    assert!(left_px > 100, "{left_px} pixels");
    // Rasterisation rules may shift an edge by a pixel.
    assert!(differ <= SIZE, "{differ} of {left_px} pixels differ");
    assert_eq!(
        r.feature_counters("renderer.direct_draws"),
        vec![
            ("draws.static", 2),
            ("draws.skinned", 0),
            ("draws.mirrored", 1),
            ("draws.two_sided", 0)
        ]
    );

    // The +Z faces, 3.5 m away: 1 - 3.5 / 100. Drawing the inner faces would give 4.5 m.
    r.set_debug_view(DebugView::Depth);
    let depth = capture(&mut r, &views);
    // 0.8 m right of centre at 3.5 m.
    let x = SIZE / 2 + 11;
    for p in [
        pixel(&depth, x, SIZE / 2),
        pixel(&depth, mirror(x), SIZE / 2),
    ] {
        assert!(close(p, [srgb(0.965); 3], 2), "depth {p:?}");
    }

    // Outward normals: +Z at both face centres.
    r.set_debug_view(DebugView::Normals);
    let normals = capture(&mut r, &views);
    for p in [
        pixel(&normals, x, SIZE / 2),
        pixel(&normals, mirror(x), SIZE / 2),
    ] {
        assert!(close(p, [srgb(0.5), srgb(0.5), 255], 2), "normal {p:?}");
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn instances_of_one_mesh_draw_as_one_instanced_draw() {
    let Some(mut r) = renderer() else { return };
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.2))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    for i in 0..5 {
        scene
            .spawn(InstanceDesc::new(geometry, at(i as f64 - 2.0, 0.0, 0.0)))
            .unwrap();
    }
    r.set_debug_view(DebugView::InstanceIds);
    let image = capture(&mut r, &[camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)]);
    assert_eq!(
        r.feature_counters("renderer.direct_draws")[0],
        ("draws.static", 1)
    );
    // Five different id colours along the middle row.
    let mut colours: Vec<[u8; 4]> = (0..SIZE)
        .map(|x| pixel(&image, x, SIZE / 2))
        .filter(|p| p[..3] != [0, 0, 0])
        .collect();
    colours.dedup();
    assert_eq!(colours.len(), 5, "{colours:?}");
}

/// REND-59: a browser runs every indirect draw a pass asks for as a call of its own, empty or not,
/// so a pass over lists the CPU made asks for the draws they hold, never for all they have room for.
#[test]
fn passes_ask_only_for_the_draws_the_lists_hold() {
    let Some(mut r) = renderer() else { return };
    let main = camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN);
    let shadow =
        View::shadow(ViewId(1), at(0.0, 5.0, 0.0), 4.0, 10.0, 32).looking_at(WorldPos::ORIGIN);
    let views = [main, shadow];
    let mut asked = |r: &mut Renderer| {
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .unwrap();
        r.last_report().indirect_draws
    };
    assert_eq!(asked(&mut r), 0, "nothing to draw");
    // Each cube is a mesh of its own, so a draw of its own in the G-buffer and in the shadow map.
    let first = add_cube(&mut r, MaterialParams::default(), at(-1.0, 0.0, 0.0));
    assert_eq!(asked(&mut r), 2);
    add_cube(&mut r, MaterialParams::default(), at(1.0, 0.0, 0.0));
    assert_eq!(asked(&mut r), 4);
    r.scene_mut().despawn(first);
    assert_eq!(asked(&mut r), 2, "a draw that went away is not asked for");
}

#[test]
fn shadow_and_main_views_render_in_one_graph() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    let main = camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN);
    let shadow =
        View::shadow(ViewId(1), at(0.0, 5.0, 0.0), 4.0, 10.0, 32).looking_at(WorldPos::ORIGIN);
    assert_eq!(shadow.kind, ViewKind::Shadow);
    r.render(&FrameInput {
        views: &[main, shadow],
        time: 0.0,
    })
    .unwrap();
    let report = r.last_report();
    assert!(
        report
            .passes
            .iter()
            .any(|p| p == "view1/renderer.shadow_depth"),
        "{:?}",
        report.passes
    );
    let depth = r.capture(ViewId(1)).unwrap();
    assert_eq!(depth.format, Format::Depth32Float);
    let centre = depth.texel(16, 16).unwrap()[0];
    let corner = depth.texel(0, 0).unwrap()[0];
    // Top face 4.5 m from the light in a 10 m deep reverse-Z range: 1 - 4.5 / 10.
    assert!((centre - 0.55).abs() < 0.01, "centre depth {centre}");
    assert_eq!(corner, 0.0);
    assert!(r.capture(ViewId(0)).is_ok());
}

#[test]
fn forward2d_draws_sprites_through_the_sprite_feature() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
        output_format: Format::Rgba8Unorm,
    };
    let mut r = Renderer::new(&device, desc).unwrap();
    r.remove_feature(SpriteFeature::NAME);
    let sprites = SpriteFeature::new();
    let queue = sprites.queue();
    r.add_feature(Box::new(sprites)).unwrap();
    let quad = |x: f32, y: f32| SpriteVertex {
        pos: [x, y],
        uv: [0.5, 0.5],
        color: [1.0, 1.0, 1.0, 1.0],
    };
    queue.set(SpriteDraw {
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 255],
        vertices: vec![
            quad(-1.0, -1.0),
            quad(1.0, -1.0),
            quad(1.0, 1.0),
            quad(-1.0, -1.0),
            quad(1.0, 1.0),
            quad(-1.0, 1.0),
        ],
    });
    let image = capture(&mut r, &[camera(WorldPos::ORIGIN, at(0.0, 0.0, -1.0))]);
    assert_eq!(pixel(&image, SIZE / 2, SIZE / 2), [255, 0, 0, 255]);
    assert_eq!(r.features(), vec![(SpriteFeature::NAME, true)]);
}

/// A feature that only declares uses.
struct Toy(&'static str, Vec<euc_renderer::ResourceUse>);

impl euc_renderer::RenderFeature for Toy {
    fn name(&self) -> &'static str {
        self.0
    }

    fn uses(&self) -> Vec<euc_renderer::ResourceUse> {
        self.1.clone()
    }

    fn build(
        &mut self,
        _view: &View,
        _graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
    }
}

#[test]
fn features_build_in_the_order_their_uses_need() {
    use euc_renderer::{InsertionPoint, RenderError, ResourceUse, UseKind, SCENE_HDR};
    let Some(mut r) = renderer() else {
        return;
    };
    let names = |r: &Renderer| -> Vec<&'static str> {
        r.features().into_iter().map(|(name, _)| name).collect()
    };
    // Added in the wrong order: the sky over the lit image before the lighting that writes it.
    let lighting = ResourceUse::new(InsertionPoint::Lighting, SCENE_HDR, UseKind::Write);
    let over = ResourceUse::new(InsertionPoint::Lighting, SCENE_HDR, UseKind::Modify);
    r.add_feature(Box::new(Toy("test.sky", vec![over])))
        .unwrap();
    r.add_feature(Box::new(Toy("test.lighting", vec![lighting])))
        .unwrap();
    assert_eq!(
        names(&r),
        [
            "renderer.direct_draws",
            "renderer.deferred",
            "renderer.translucency",
            "test.lighting",
            "test.sky"
        ]
    );

    // Uses that contradict the deferred path's are refused and change nothing: this one wants
    // to clear the G-buffer before the deferred path does and to read its stand-in lighting.
    let bad = Toy(
        "test.bad",
        vec![
            ResourceUse::new(
                InsertionPoint::VisibilityBuffer,
                euc_renderer::GBUFFER_ALBEDO,
                UseKind::Fallback,
            ),
            ResourceUse::new(InsertionPoint::Lighting, SCENE_HDR, UseKind::Read),
        ],
    );
    let err = r.add_feature(Box::new(bad)).unwrap_err();
    assert!(matches!(err, RenderError::FeatureOrder(_)), "{err}");
    let text = err.to_string();
    assert!(
        text.contains("test.bad before renderer.deferred (gbuffer.albedo at visibility_buffer)"),
        "{text}"
    );
    assert!(names(&r).len() == 5 && !names(&r).contains(&"test.bad"));
}

#[test]
fn mip_level_wireframe_and_gpu_timings_views() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    let far = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let near = [camera(at(0.0, 0.0, 0.9), WorldPos::ORIGIN)];

    // A 1 m face about 15 pixels wide samples a 1024 texture at mip 5 or more (red-orange
    // to red); filling the view, at a low mip (blue through yellow).
    r.set_debug_view(DebugView::MipLevel);
    let image = capture(&mut r, &far);
    let (c, bg) = (pixel(&image, SIZE / 2, SIZE / 2), pixel(&image, 1, 1));
    let high = [[255, srgb(0.3), 0], [255, 0, 0]];
    assert!(high.iter().any(|h| close(c, *h, 1)), "far mip {c:?}");
    assert!(close(bg, [0, 0, 0], 0), "nothing drawn {bg:?}");
    let c = pixel(&capture(&mut r, &near), SIZE / 2, SIZE / 2);
    assert!(c[1] > 200 || c[2] > 200, "near mip {c:?}");
    assert!(r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view0/renderer.mip_level"));

    // Edges in white over the dimmed albedo, where the device draws lines.
    r.set_debug_view(DebugView::Wireframe);
    let image = capture(&mut r, &far);
    let white = (0..SIZE * SIZE)
        .filter(|i| close(pixel(&image, i % SIZE, i / SIZE), [255, 255, 255], 0))
        .count();
    if r.device().caps().wireframe {
        assert!(white > 20, "{white} edge pixels");
        assert!(r
            .last_report()
            .passes
            .iter()
            .any(|p| p == "view0/renderer.wireframe"));
    } else {
        assert_eq!(white, 0);
    }

    // The lit frame stays under the timing bars; timings come back a few frames later.
    r.set_debug_view(DebugView::GpuTimings);
    let lit = capture(&mut r, &far);
    let report = r.last_report().clone();
    assert!(report.passes.iter().any(|p| p == "view0/renderer.lighting"));
    assert!(report
        .passes
        .iter()
        .any(|p| p == "view0/renderer.gpu_timings"));
    let face = pixel(&lit, SIZE / 2, SIZE / 2 + 4);
    assert!(face[0] > 10, "the lit face shows: {face:?}");
    if r.timing_passes() {
        for _ in 0..3 {
            capture(&mut r, &far);
        }
        let rendered = r.frame();
        let (frame, passes) = r.wait_pass_timings().expect("timings");
        assert!(frame < rendered);
        assert!(passes
            .iter()
            .any(|(p, ms)| p == "view0/renderer.gbuffer" && *ms >= 0.0));
        // The panel's corner is drawn over the sky.
        let panel = pixel(&capture(&mut r, &far), 9, 9);
        assert!(
            panel[..3] != pixel(&lit, 9, 30)[..3] || panel[0] < 20,
            "{panel:?}"
        );
    }
    r.set_debug_view(DebugView::None);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn pass_timing_does_not_block_and_lands_later() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    r.set_pass_timing(true);
    if !r.timing_passes() {
        return;
    }
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    for _ in 0..4 {
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .unwrap();
    }
    let report = r.last_report().clone();
    assert_eq!(report.command_lists, 1);
    let (_, passes) = r.wait_pass_timings().expect("timings");
    let names: Vec<&str> = passes.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(names, report.passes, "every executed pass, in order");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// REND-52: `wait_pass_timings` returns each frame once, so a tool that renders and waits frame
/// by frame never counts a frame twice.
#[test]
fn waiting_for_pass_timings_returns_each_frame_once() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    r.set_pass_timing(true);
    if !r.timing_passes() {
        return;
    }
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let frame = |r: &mut Renderer| {
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .unwrap();
    };
    frame(&mut r);
    let (first, _) = r.wait_pass_timings().expect("timings");
    assert!(
        r.wait_pass_timings().is_none(),
        "no frame landed since frame {first}"
    );
    // The landed frame stays readable without waiting.
    assert_eq!(r.pass_timings().map(|(f, _)| f), Some(first));
    frame(&mut r);
    let (second, _) = r.wait_pass_timings().expect("the next frame's timings");
    assert!(second > first, "{second} after {first}");
    assert!(r.wait_pass_timings().is_none());
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// REND-52: each view's GPU timings bars are its own uniform, written as its pass is built, not
/// one buffer every view overwrites before the frame is submitted; a gone view's goes with it.
#[test]
fn every_view_has_its_own_gpu_timings_bars() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    r.set_debug_view(DebugView::GpuTimings);
    if !r.timing_passes() {
        return;
    }
    let first = camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN);
    let mut second = camera(at(4.0, 0.0, 0.0), WorldPos::ORIGIN);
    second.id = ViewId(5);
    let both = [first.clone(), second];
    for _ in 0..3 {
        r.render(&FrameInput {
            views: &both,
            time: 0.0,
        })
        .unwrap();
    }
    let device = r.device().clone();
    let one = device.labelled_bytes("renderer.gpu_timings.view0");
    assert!(one > 0, "view 0 has its bars");
    assert_eq!(device.labelled_bytes("renderer.gpu_timings.view5"), one);
    assert_eq!(device.labelled_bytes("renderer.gpu_timings"), 2 * one);
    // Past the grace the second view's bars are freed; the first keeps its own.
    for _ in 0..=euc_renderer::VIEW_KEEP_FRAMES {
        r.render(&FrameInput {
            views: std::slice::from_ref(&first),
            time: 0.0,
        })
        .unwrap();
    }
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(device.labelled_bytes("renderer.gpu_timings.view5"), 0);
    assert_eq!(device.labelled_bytes("renderer.gpu_timings.view0"), one);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// RHI-26: pass and frame timings are read in the frame's own lists, so a timed frame takes
/// as many submits as an untimed one.
#[test]
fn a_timed_frame_is_one_submit() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let submits = |r: &mut Renderer| {
        let before = r.device().submitted_serial();
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .unwrap();
        r.device().submitted_serial() - before
    };
    // Warm up, then an untimed frame's submits.
    for _ in 0..3 {
        submits(&mut r);
    }
    let untimed = submits(&mut r);
    r.set_pass_timing(true);
    r.set_frame_timing(true);
    if !r.timing_passes() || !r.timing_frames() {
        return;
    }
    for frame in 0..4 {
        assert_eq!(submits(&mut r), untimed, "timed frame {frame}");
    }
    assert!(r.wait_pass_timings().is_some(), "pass timings still land");
    assert!(
        r.wait_gpu_frame_time().is_some(),
        "the frame time still lands"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// Records the whole-frame GPU time post's dynamic resolution reads (POST-05).
struct FrameTimeReader {
    seen: std::sync::Arc<std::sync::Mutex<Vec<(u64, euc_renderer::GpuFrameTime)>>>,
}

impl euc_renderer::RenderFeature for FrameTimeReader {
    fn name(&self) -> &'static str {
        "test.frame_time"
    }

    fn wants_gpu_frame_time(&self) -> bool {
        true
    }

    fn prepare(
        &mut self,
        ctx: &mut euc_renderer::PrepareContext<'_>,
    ) -> Result<(), euc_renderer::RenderError> {
        if let Some(t) = ctx.gpu_frame {
            self.seen.lock().unwrap().push((ctx.frame, t));
        }
        Ok(())
    }

    fn build(
        &mut self,
        _view: &View,
        _graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
    }
}

#[test]
fn frame_timing_measures_the_whole_frame_a_feature_asks_for() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    let views = [camera(at(0.0, 0.0, 4.0), WorldPos::ORIGIN)];
    let frame = |r: &mut Renderer| {
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .unwrap()
        .clone()
    };
    // Off unless asked for, and nothing lands.
    assert!(!r.timing_frames());
    let plain = frame(&mut r);
    assert!(r.wait_gpu_frame_time().is_none());
    let seen = std::sync::Arc::default();
    r.add_feature(Box::new(FrameTimeReader {
        seen: std::sync::Arc::clone(&seen),
    }))
    .unwrap();
    if !r.device().caps().timestamps_in_encoders {
        assert!(!r.timing_frames(), "no stamps without encoder timestamps");
        return;
    }
    assert!(r.timing_frames());
    r.set_pass_timing(true);
    for _ in 0..6 {
        frame(&mut r);
    }
    // The stamps add lists of their own: the frame's own count is unchanged.
    assert_eq!(r.last_report().command_lists, plain.command_lists);
    let whole = r.wait_gpu_frame_time().expect("a frame time");
    let current = r.last_report().frame;
    assert!(whole.frame <= current && whole.gpu_ms > 0.0, "{whole:?}");
    // The whole frame spans every timed pass of its frame.
    if let Some((f, passes)) = r.wait_pass_timings()
        && f == whole.frame
    {
        let sum: f64 = passes.iter().map(|(_, ms)| ms).sum();
        assert!(whole.gpu_ms >= sum * 0.99, "{} vs {sum}", whole.gpu_ms);
    }
    // The feature saw earlier frames' times, never its own frame's.
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|(now, t)| t.frame < *now && t.gpu_ms > 0.0),
        "{seen:?}"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn two_sided_default_materials_draw_their_back_faces() {
    let Some(mut r) = renderer() else { return };
    // The camera sits inside the cube, so it sees only back faces.
    let id = add_cube(
        &mut r,
        MaterialParams {
            base_color: [1.0, 0.0, 0.0, 1.0],
            ..MaterialParams::default()
        },
        WorldPos::ORIGIN,
    );
    r.set_debug_view(DebugView::Albedo);
    let view = camera(at(0.0, 0.0, 0.1), at(0.0, 0.0, -1.0));
    let image = capture(&mut r, std::slice::from_ref(&view));
    assert_eq!(pixel(&image, SIZE / 2, SIZE / 2)[..3], [0, 0, 0]);
    let material = r.scene().material_of(id).unwrap();
    r.scene_mut()
        .set_material_flags(material, MATERIAL_FLAG_TWO_SIDED)
        .unwrap();
    let image = capture(&mut r, std::slice::from_ref(&view));
    let inside = pixel(&image, SIZE / 2, SIZE / 2);
    assert!(inside[0] > 200 && inside[1] < 30, "{inside:?}");
    let counters = r.feature_counters("renderer.direct_draws");
    assert!(counters.contains(&("draws.two_sided", 1)), "{counters:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// What `upload_parts` takes, `release_geometry` gives back: the rollback a failed scene load
/// (`euc_client::Client::spawn_scene`) uses for the geometry it added.
#[test]
fn released_parts_give_their_pool_space_back() {
    let Some(mut r) = renderer() else { return };
    let device = r.device().clone();
    let mut cube = MeshData::cube(0.5);
    let half = (cube.indices.len() / 2) as u32;
    cube.submeshes = vec![0..half, half..cube.indices.len() as u32];
    let meshes = r.scene_mut().meshes_mut();
    let before = meshes.usage();
    let parts = meshes.upload_parts(&device, &cube).unwrap();
    assert_eq!(parts.len(), 2);
    assert!(meshes.usage()[0].0 > before[0].0 && meshes.usage()[2].0 > before[2].0);
    for &part in &parts {
        meshes.release_geometry(part);
        assert!(meshes.geometry(part).is_none());
    }
    assert_eq!(meshes.usage(), before);
}

/// The capture a page starts without waiting (RHI-35) lands the same image as the blocking one.
#[test]
fn a_started_capture_lands_the_same_image() {
    let Some(mut r) = renderer() else { return };
    add_cube(&mut r, MaterialParams::default(), WorldPos::ORIGIN);
    let views = [camera(at(1.6, 0.8, 1.6), WorldPos::ORIGIN)];
    let blocking = capture(&mut r, &views);
    let mut read = r.start_capture(views[0].id).expect("start");
    let device = r.device().clone();
    let mut landed = None;
    for _ in 0..100 {
        device.poll();
        if let Some(result) = read.try_take() {
            landed = Some(result.expect("capture"));
            break;
        }
        device.wait_idle().unwrap();
    }
    let landed = landed.expect("the capture never landed");
    assert_eq!(landed.to_rgba8().expect("rgba8"), blocking);
    assert!(
        r.start_capture(ViewId(9)).is_err(),
        "a view without output is refused"
    );
}
