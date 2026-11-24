//! `geo.freeze_culling` and `geo.debug_view` on whatever adapter is present (lavapipe in CI).
//! Each test returns early when there is no adapter.

use euc_geometry::{CullStats, CullStatsReader, CullingFeature, DEBUG_VIEW, FREEZE_CULLING};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, GeometryId, InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Culling and its debug overlay.
fn setup() -> Option<(Renderer, CullStatsReader)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let culling = CullingFeature::new();
    let stats = culling.stats();
    let debug = culling.debug_feature();
    r.add_feature(Box::new(culling)).unwrap();
    r.add_feature(Box::new(debug)).unwrap();
    Some((r, stats))
}

fn set(r: &mut Renderer, key: &'static str, value: SettingValue) {
    let applied = r.apply_settings(&|k| (k == key).then(|| value.clone()));
    assert!(applied.iter().any(|k| k == key), "{key} not applied");
}

fn cube(r: &mut Renderer, half: f32) -> GeometryId {
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let mesh = meshes.upload(&device, &MeshData::cube(half)).unwrap();
    meshes.single(mesh).unwrap()
}

fn render(r: &mut Renderer, views: &[View]) {
    r.render(&FrameInput { views, time: 0.0 }).expect("frame");
}

fn counts(s: CullStats) -> (u32, u32, u32, u32) {
    (s.tested, s.frustum_culled, s.occlusion_culled, s.visible)
}

fn pixel(r: &Renderer, view: ViewId, x: u32, y: u32) -> [u8; 3] {
    let image = r.capture(view).unwrap().to_rgba8().unwrap();
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2]]
}

#[test]
fn frozen_cull_keeps_counts_when_camera_moves() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let geometry = cube(&mut r, 0.25);
    for i in 0..10 {
        let desc = InstanceDesc::new(geometry, at(i as f64 * 0.4 - 1.8, 0.0, -6.0));
        r.scene_mut().spawn(desc).unwrap();
    }
    for i in 0..6 {
        let desc = InstanceDesc::new(geometry, at(i as f64, 0.0, 5.0));
        r.scene_mut().spawn(desc).unwrap();
    }
    // A caster only the shadow view sees.
    let caster = r
        .scene_mut()
        .spawn(InstanceDesc::new(geometry, at(20.0, 0.0, 0.0)))
        .unwrap();
    let ahead = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let behind = ahead.clone().looking_at(at(0.0, 0.0, 5.0));
    let shadow =
        View::shadow(ViewId(1), at(20.0, 5.0, 0.0), 4.0, 10.0, 32).looking_at(at(20.0, 0.0, 0.0));
    r.set_debug_view(DebugView::InstanceIds);
    render(&mut r, &[ahead.clone(), shadow.clone()]);
    let looking_ahead = (17, 7, 0, 10);
    assert_eq!(
        counts(stats.read(r.device(), ViewId(0)).unwrap()),
        looking_ahead
    );

    set(&mut r, FREEZE_CULLING, SettingValue::Bool(true));
    render(&mut r, &[ahead.clone(), shadow.clone()]);
    assert_eq!(
        counts(stats.read(r.device(), ViewId(0)).unwrap()),
        looking_ahead
    );
    // Turned round, the frozen lists still hold the cubes ahead, so nothing behind is drawn.
    // The shadow view still culls every frame: its caster moves out of it.
    r.scene_mut()
        .set_transform(caster, at(40.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE)
        .unwrap();
    for _ in 0..2 {
        render(&mut r, &[behind.clone(), shadow.clone()]);
    }
    assert_eq!(
        counts(stats.read(r.device(), ViewId(0)).unwrap()),
        looking_ahead
    );
    assert_eq!(stats.read(r.device(), ViewId(1)).unwrap().visible, 0);
    let background = pixel(&r, ViewId(0), 1, 1);
    assert_eq!(pixel(&r, ViewId(0), SIZE / 2, SIZE / 2), background);

    set(&mut r, FREEZE_CULLING, SettingValue::Bool(false));
    render(&mut r, &[behind.clone(), shadow.clone()]);
    let s = stats.read(r.device(), ViewId(0)).unwrap();
    assert!(s.visible > 0 && s.visible < 10, "{s:?}");
    assert_ne!(pixel(&r, ViewId(0), SIZE / 2, SIZE / 2), background);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn debug_views_tint_lods_and_show_occluded_instances() {
    let Some((mut r, stats)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let lods: Vec<_> = (0..3)
        .map(|_| meshes.upload(&device, &MeshData::cube(0.5)).unwrap())
        .collect();
    let geometry = meshes
        .add_geometry(&[(lods[0], 0.0), (lods[1], 0.01), (lods[2], 0.05)])
        .unwrap();
    let id = r
        .scene_mut()
        .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
        .unwrap();
    set(&mut r, DEBUG_VIEW, SettingValue::Text("lod".into()));
    // LOD 0 up close is tinted green, LOD 2 far away orange.
    for (distance, check) in [
        (
            1.2,
            (|c: [u8; 3]| c[1] > c[0] + 40 && c[1] > c[2] + 40) as fn([u8; 3]) -> bool,
        ),
        (6.0, |c: [u8; 3]| c[0] > c[2] + 80 && c[0] >= c[1]),
    ] {
        let view = View::perspective(ViewId(0), at(0.0, 0.0, distance), 1.0, SIZE, SIZE);
        render(&mut r, std::slice::from_ref(&view));
        let c = pixel(&r, view.id, SIZE / 2, SIZE / 2);
        assert!(check(c), "at {distance} m: {c:?}");
    }
    r.scene_mut().despawn(id);

    // Occlusion: the cube behind the wall shows red through it, the wall is tinted green.
    let small = cube(&mut r, 0.3);
    let wall = cube(&mut r, 1.0);
    r.scene_mut()
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    r.scene_mut()
        .spawn(InstanceDesc::new(small, at(0.0, 0.0, -8.0)))
        .unwrap();
    set(&mut r, DEBUG_VIEW, SettingValue::Text("occlusion".into()));
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    for _ in 0..2 {
        render(&mut r, std::slice::from_ref(&view));
    }
    let s = stats.read(r.device(), view.id).unwrap();
    assert_eq!((s.visible, s.occlusion_culled), (1, 1), "{s:?}");
    let hidden = pixel(&r, view.id, SIZE / 2, SIZE / 2);
    assert!(
        hidden[0] > hidden[1] + 60 && hidden[0] > hidden[2] + 60,
        "{hidden:?}"
    );
    let wall = pixel(&r, view.id, SIZE / 2 + 12, SIZE / 2);
    assert!(wall[1] > wall[0] + 40 && wall[1] > wall[2] + 40, "{wall:?}");

    // Off draws nothing over the frame.
    set(&mut r, DEBUG_VIEW, SettingValue::Text("off".into()));
    render(&mut r, std::slice::from_ref(&view));
    let plain = pixel(&r, view.id, SIZE / 2 + 12, SIZE / 2);
    assert!(plain[1].abs_diff(plain[0]) < 20, "{plain:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}
