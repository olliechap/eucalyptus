//! GPU culling tests on whatever adapter is present (lavapipe in CI). Each test returns early
//! when there is no adapter.

use euc_geometry::{frustum_cull, select_lod, CullStats, CullStatsReader, CullingFeature, Plane};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    DebugView, FrameInput, GeometryId, InstanceDesc, Mat4, Mat4Ext, MaterialParams, MeshData,
    Renderer, RendererDesc, View, ViewId, MATERIAL_FLAG_TWO_SIDED,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn setup() -> Option<(Renderer, CullStatsReader)> {
    setup_with(CullingFeature::new())
}

fn setup_with(culling: CullingFeature) -> Option<(Renderer, CullStatsReader)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let stats = culling.stats();
    r.add_feature(Box::new(culling)).unwrap();
    // The CPU path is replaced, and culling runs before the deferred passes.
    assert!(!r
        .features()
        .iter()
        .any(|(name, _)| *name == "renderer.direct_draws"));
    Some((r, stats))
}

fn cube(r: &mut Renderer, half: f32) -> GeometryId {
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let mesh = meshes.upload(&device, &MeshData::cube(half)).unwrap();
    meshes.single(mesh).unwrap()
}

/// A camera at `position` looking down −Z.
fn camera(position: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE)
}

fn frame(r: &mut Renderer, stats: &CullStatsReader, view: &View) -> CullStats {
    r.render(&FrameInput {
        views: std::slice::from_ref(view),
        time: 0.0,
    })
    .expect("frame");
    stats.read(r.device(), view.id).expect("stats")
}

fn pixel(r: &Renderer, view: ViewId, x: u32, y: u32) -> [u8; 4] {
    let image = r.capture(view).unwrap().to_rgba8().unwrap();
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2], image[i + 3]]
}

#[test]
fn frustum_culling_counts_match_the_cpu_test() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let geometry = cube(&mut r, 0.25);
    let mut positions = Vec::new();
    for i in 0..10 {
        positions.push(Vec3::new(i as f32 * 0.4 - 1.8, 0.0, -6.0));
    }
    for i in 0..6 {
        positions.push(Vec3::new(i as f32, 0.0, 5.0));
    }
    for p in &positions {
        let desc = InstanceDesc::new(geometry, at(p.x as f64, p.y as f64, p.z as f64));
        r.scene_mut().spawn(desc).unwrap();
    }
    let view = camera(WorldPos::ORIGIN);
    let s = frame(&mut r, &stats, &view);
    assert_eq!(
        (s.tested, s.frustum_culled, s.occlusion_culled, s.visible),
        (16, 6, 0, 10),
        "{s:?}"
    );
    // The CPU function agrees, with the same planes.
    let planes: Vec<Plane> = view
        .view_proj(WorldPos::ORIGIN)
        .frustum_planes()
        .iter()
        .map(|p| Plane {
            normal: Vec3::new(p[0], p[1], p[2]),
            distance: p[3],
        })
        .collect();
    let radius = 0.25 * 3f32.sqrt();
    let kept = frustum_cull(&planes, &positions, &vec![radius; positions.len()]);
    assert_eq!(kept, (0..10).collect::<Vec<_>>());
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn hzb_culls_a_hidden_instance_and_keeps_the_visible_ones() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let small = cube(&mut r, 0.3);
    let wall = cube(&mut r, 1.0);
    let scene = r.scene_mut();
    scene
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    let hidden = scene
        .spawn(InstanceDesc::new(small, at(0.0, 0.0, -8.0)))
        .unwrap();
    scene
        .spawn(InstanceDesc::new(small, at(3.5, 0.0, -8.0)))
        .unwrap();
    let view = camera(WorldPos::ORIGIN);
    // First frame: no HZB yet, everything in the frustum is drawn.
    let s = frame(&mut r, &stats, &view);
    assert_eq!((s.visible, s.occlusion_culled), (3, 0), "{s:?}");
    // Second frame: last frame's HZB hides the cube behind the wall.
    let s = frame(&mut r, &stats, &view);
    assert_eq!(
        (s.visible, s.occlusion_culled),
        (2, 1),
        "{s:?} {:?}",
        r.last_report()
    );
    assert!(r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view0/geometry.hzb"));
    // Moved out from behind the wall, it is drawn again (the same frame with two passes).
    r.scene_mut()
        .set_transform(hidden, at(-3.5, 0.0, -8.0), Quat::IDENTITY, Vec3::ONE)
        .unwrap();
    frame(&mut r, &stats, &view);
    let s = frame(&mut r, &stats, &view);
    assert_eq!((s.visible, s.occlusion_culled), (3, 0), "{s:?}");
    // The visible ones are really drawn: instance ids on screen left and right of the wall.
    r.set_debug_view(DebugView::InstanceIds);
    frame(&mut r, &stats, &view);
    assert_ne!(pixel(&r, view.id, SIZE / 2, SIZE / 2)[..3], [0, 0, 0]);
    let right = (SIZE as f32 * (0.5 + 0.5 * (3.5 / 8.0) / 0.5f32.tan())) as u32;
    assert_ne!(pixel(&r, view.id, right, SIZE / 2)[..3], [0, 0, 0]);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// A cube hidden behind a wall, then a camera step sideways that shows it. Returns the stats of
/// the frame after the step and whether the cube's pixel showed an instance id that frame.
fn step_out_from_behind_a_wall(two_pass: bool) -> Option<(CullStats, bool)> {
    let mut culling = CullingFeature::new();
    culling.two_pass = two_pass;
    let (mut r, stats) = setup_with(culling)?;
    let small = cube(&mut r, 0.3);
    let wall = cube(&mut r, 1.0);
    let scene = r.scene_mut();
    scene
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    scene
        .spawn(InstanceDesc::new(small, at(0.0, 0.0, -8.0)))
        .unwrap();
    r.set_debug_view(DebugView::InstanceIds);
    let view = camera(WorldPos::ORIGIN);
    frame(&mut r, &stats, &view);
    let s = frame(&mut r, &stats, &view);
    assert_eq!((s.visible, s.occlusion_culled, s.late), (1, 1, 0), "{s:?}");
    // Three metres right the cube is clear of the wall, 3 m left of the view axis at 8 m.
    let view = camera(at(3.0, 0.0, 0.0));
    let s = frame(&mut r, &stats, &view);
    let x = (SIZE as f32 * (0.5 - 0.5 * (3.0 / 8.0) / 0.5f32.tan())) as u32;
    let drawn = pixel(&r, view.id, x, SIZE / 2)[..3] != [0, 0, 0];
    assert_eq!(r.device().take_validation_errors(), Vec::new());
    Some((s, drawn))
}

#[test]
fn disoccluded_instance_drawn_same_frame() {
    let Some((s, drawn)) = step_out_from_behind_a_wall(true) else {
        return;
    };
    // Last frame's depth hid the cube; this frame's does not, so the second pass draws it.
    assert!(drawn, "{s:?}");
    assert_eq!(
        (s.tested, s.visible, s.occlusion_culled, s.late),
        (2, 2, 0, 1),
        "{s:?}"
    );
    // No double draws: every tested instance is counted once, and the late draw is one of the
    // visible ones rather than an extra.
    assert_eq!(s.frustum_culled + s.occlusion_culled + s.visible, s.tested);
    assert_eq!(s.lods.iter().sum::<u32>(), s.visible);
    // With one pass the cube appears a frame late.
    let Some((s, drawn)) = step_out_from_behind_a_wall(false) else {
        return;
    };
    assert!(!drawn, "{s:?}");
    assert_eq!((s.visible, s.occlusion_culled, s.late), (1, 1, 0), "{s:?}");
}

#[test]
fn lods_change_with_distance() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let lods: Vec<_> = (0..3)
        .map(|_| meshes.upload(&device, &MeshData::cube(0.5)).unwrap())
        .collect();
    let errors = [0.0, 0.01, 0.05];
    let geometry = meshes
        .add_geometry(&[
            (lods[0], errors[0]),
            (lods[1], errors[1]),
            (lods[2], errors[2]),
        ])
        .unwrap();
    r.scene_mut()
        .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
        .unwrap();
    r.set_debug_view(DebugView::LodIds);
    let radius = 0.75f32.sqrt();
    // The debug colours after sRGB encoding: green, yellow, orange.
    let colours = [[0, 255, 0], [255, 255, 0], [255, 188, 0]];
    for (distance, expected) in [(1.2f32, 0usize), (2.5, 1), (6.0, 2)] {
        let view = camera(at(0.0, 0.0, distance as f64));
        let s = frame(&mut r, &stats, &view);
        let mut lods = [0; 4];
        lods[expected] = 1;
        assert_eq!(s.lods, lods, "at {distance} m: {s:?}");
        // The CPU selection agrees.
        let ppm = view.pixels_per_metre(distance - radius);
        assert_eq!(select_lod(&errors, ppm, 1.0), expected);
        let c = pixel(&r, view.id, SIZE / 2, SIZE / 2);
        assert!(
            (0..3).all(|i| c[i].abs_diff(colours[expected][i]) <= 1),
            "at {distance} m: {c:?}"
        );
    }
    // A larger threshold (geo.error_threshold_px) picks the coarser LOD sooner.
    let applied = r.apply_settings(&|key| {
        (key == "geo.error_threshold_px").then_some(euc_reflect::settings::SettingValue::Float(8.0))
    });
    assert!(applied.iter().any(|k| k == "geo.error_threshold_px"));
    let s = frame(&mut r, &stats, &camera(at(0.0, 0.0, 2.5)));
    assert_eq!(s.lods, [0, 0, 1, 0]);
}

#[test]
fn shadow_views_cull_without_occlusion_and_skip_non_casters() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let geometry = cube(&mut r, 0.5);
    let scene = r.scene_mut();
    scene
        .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
        .unwrap();
    let mut desc = InstanceDesc::new(geometry, at(1.5, 0.0, 0.0));
    desc.flags = 0;
    scene.spawn(desc).unwrap();
    let main = camera(at(0.0, 0.0, 5.0));
    let shadow =
        View::shadow(ViewId(1), at(0.0, 5.0, 0.0), 6.0, 10.0, 32).looking_at(WorldPos::ORIGIN);
    r.render(&FrameInput {
        views: &[main.clone(), shadow.clone()],
        time: 0.0,
    })
    .unwrap();
    let s = stats.read(r.device(), ViewId(1)).unwrap();
    assert_eq!((s.tested, s.visible), (1, 1), "{s:?}");
    let s = stats.read(r.device(), ViewId(0)).unwrap();
    assert_eq!((s.tested, s.visible), (2, 2), "{s:?}");
    // Only the two-pass main view keeps room for candidates, one word a scene slot, after its
    // 16 stats words and the candidates' count and padding.
    let capacity = u64::from(r.scene().capacity());
    assert_eq!(stats.stats_bytes(r.device(), ViewId(1)), Some(20 * 4));
    assert_eq!(
        stats.stats_bytes(r.device(), ViewId(0)),
        Some((20 + capacity) * 4)
    );
    assert!(!r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view1/geometry.hzb"));
}

#[test]
fn skinned_and_static_instances_draw_through_culling() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut skinned = MeshData::cube(0.4);
    skinned.joints = vec![[0, 0, 0, 0]; skinned.positions.len()];
    skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; skinned.positions.len()];
    let meshes = r.scene_mut().meshes_mut();
    let mesh = meshes.upload(&device, &skinned).unwrap();
    let skinned_geometry = meshes.single(mesh).unwrap();
    let static_geometry = cube(&mut r, 0.4);
    let red = r.scene_mut().add_material(MaterialParams {
        base_color: [1.0, 0.0, 0.0, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(skinned_geometry, at(-1.0, 0.0, 0.0));
    desc.material = red;
    let id = r.scene_mut().spawn(desc).unwrap();
    r.scene_mut()
        .set_skin(id, &[Mat4::from_translation(Vec3::new(0.0, 0.6, 0.0))])
        .unwrap();
    r.scene_mut()
        .spawn(InstanceDesc::new(static_geometry, at(1.0, 0.0, 0.0)))
        .unwrap();
    r.set_debug_view(DebugView::Albedo);
    let view = camera(at(0.0, 0.0, 4.0));
    let s = frame(&mut r, &stats, &view);
    assert_eq!(s.visible, 2);
    // The skinned cube is lifted 0.6 m by its joint: red above the centre line on the left.
    let x = SIZE / 2 - (SIZE as f32 * 0.5 * (1.0 / 4.0) / 0.5f32.tan()) as u32;
    let up = SIZE / 2 - (SIZE as f32 * 0.5 * (0.6 / 4.0) / 0.5f32.tan()) as u32;
    let lifted = pixel(&r, view.id, x, up);
    assert!(lifted[0] > 200 && lifted[1] < 30, "{lifted:?}");
    let below = pixel(
        &r,
        view.id,
        x,
        SIZE / 2 + (SIZE as f32 * 0.5 * (0.3 / 4.0) / 0.5f32.tan()) as u32,
    );
    assert_eq!(below[..3], [0, 0, 0]);
}

#[test]
fn two_sided_materials_draw_their_back_faces_through_culling() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    // The camera sits inside a cube, so it sees only back faces.
    let geometry = cube(&mut r, 1.0);
    let red = r.scene_mut().add_material(MaterialParams {
        base_color: [1.0, 0.0, 0.0, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(geometry, at(0.0, 0.0, 0.0));
    desc.material = red;
    r.scene_mut().spawn(desc).unwrap();
    r.set_debug_view(DebugView::Albedo);
    let view = camera(at(0.0, 0.0, 0.0));
    let s = frame(&mut r, &stats, &view);
    assert_eq!(s.visible, 1);
    assert_eq!(pixel(&r, view.id, SIZE / 2, SIZE / 2)[..3], [0, 0, 0]);
    // Two-sided, the cull pass puts it in a bin whose pipeline does not cull (REND-16).
    r.scene_mut()
        .set_material_flags(red, MATERIAL_FLAG_TWO_SIDED)
        .unwrap();
    frame(&mut r, &stats, &view);
    let inside = pixel(&r, view.id, SIZE / 2, SIZE / 2);
    assert!(inside[0] > 200 && inside[1] < 30, "{inside:?}");
}

/// Answers a scripted render scale under a largest scale of 1, as dynamic resolution does.
struct Sweeper(std::sync::Arc<std::sync::Mutex<f32>>);

impl euc_renderer::RenderFeature for Sweeper {
    fn name(&self) -> &'static str {
        "test.sweeper"
    }

    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(*self.0.lock().unwrap())
    }

    fn max_render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(1.0)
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
fn the_hzb_survives_every_dynamic_resolution_step() {
    // POST-18: the pyramid is allocated once over the view's allocation and tested with the
    // render size it was built at, so every frame of a sweep through the 1/32 steps culls the
    // hidden cube with last frame's pyramid, and nothing is allocated after the first pass.
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let scale = std::sync::Arc::new(std::sync::Mutex::new(1.0));
    r.add_feature(Box::new(Sweeper(scale.clone()))).unwrap();
    let small = cube(&mut r, 0.3);
    let wall = cube(&mut r, 1.0);
    let scene = r.scene_mut();
    scene
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    scene
        .spawn(InstanceDesc::new(small, at(0.0, 0.0, -8.0)))
        .unwrap();
    scene
        .spawn(InstanceDesc::new(small, at(3.5, 0.0, -8.0)))
        .unwrap();
    let view = camera(WorldPos::ORIGIN);
    frame(&mut r, &stats, &view);
    let down: Vec<f32> = (16..=32).rev().map(|k| k as f32 / 32.0).collect();
    let steps: Vec<f32> = down
        .iter()
        .chain(down.iter().rev().skip(1))
        .copied()
        .collect();
    let mut after = Vec::new();
    for _ in 0..3 {
        for &s in &steps {
            *scale.lock().unwrap() = s;
            let c = frame(&mut r, &stats, &view);
            assert_eq!((c.visible, c.occlusion_culled), (2, 1), "at {s}: {c:?}");
        }
        let memory = r.device().memory_report();
        after.push([
            r.pool().created(),
            r.pool().buffers_created(),
            memory.textures_created,
            memory.buffers_created,
        ]);
    }
    assert_eq!(after[0], after[1], "nothing allocated in the second pass");
    assert_eq!(after[1], after[2]);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}
