//! GPU tests of shadow maps that keep their still casters (LGT-60). The reference for a kept map
//! is the same map in a second renderer that keeps nothing still, so it draws every caster every
//! frame. Without an adapter each test returns early.

use euc_lighting::shadow_keep::KeepSettings;
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    LightingStats, CASCADE_SHADOWS, LOCAL_SHADOWS,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, MeshData, Renderer, RendererDesc, View,
    ViewId,
};
use euc_rhi::Device;

/// Frames before a caster is still in the kept rig, and a count the reference never reaches.
const SETTLE: u32 = 2;
const NEVER: u32 = 600;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    cube: GeometryId,
    boxes: Vec<InstanceId>,
}

impl Rig {
    /// A floor and three boxes under a slanted sun and two shadowed lamps.
    fn new(keep_still: bool, after_frames: u32) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting feature");
        lighting.request_capture(&[CASCADE_SHADOWS, LOCAL_SHADOWS]);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            contact_shadows: false,
            cascades: 2,
            shadow_distance_m: 40.0,
            shadow_resolution: 256,
            local_resolution: 128,
            max_local_lights: 2,
            keep_still,
            keep: KeepSettings {
                margin: 0.25,
                after_frames,
                sun_deg: 0.25,
            },
            ..LightingSettings::default()
        });
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        let mut rig = Self {
            r,
            lighting,
            cube,
            boxes: Vec::new(),
        };
        rig.add(at(0.0, -0.5, 0.0), Vec3::new(60.0, 1.0, 60.0));
        for x in [-3.0, 0.0, 3.0] {
            rig.add(at(x, 0.5, 0.0), Vec3::ONE);
        }
        rig.lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(-0.5, -1.0, -0.3), 20_000.0),
        );
        let down = Vec3::new(0.0, -1.0, 0.0);
        rig.lighting.set_light(
            2,
            LightDesc::spot(at(-3.0, 5.0, 0.0), down, 3000.0, 12.0, 0.4, 0.5).with_shadows(true),
        );
        rig.lighting.set_light(
            3,
            LightDesc::point(at(3.0, 4.0, 1.0), 2000.0, 6.0).with_shadows(true),
        );
        Some(rig)
    }

    fn add(&mut self, position: WorldPos, scale: Vec3) {
        let mut desc = InstanceDesc::new(self.cube, position);
        desc.scale = scale;
        let id = self.r.scene_mut().spawn(desc).expect("instance");
        self.boxes.push(id);
    }

    fn place(&mut self, i: usize, position: WorldPos) {
        let id = self.boxes[i];
        self.r
            .scene_mut()
            .set_transform(id, position, Quat::IDENTITY, Vec3::ONE)
            .expect("moved");
    }

    fn render(&mut self, view: &View) -> LightingStats {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.lighting.stats()
    }

    /// Every layer of both shadow arrays: two cascades, the point light's faces and the spot.
    fn maps(&self, view: &View) -> Vec<Vec<f32>> {
        [(CASCADE_SHADOWS, 2), (LOCAL_SHADOWS, 7)]
            .into_iter()
            .flat_map(|(name, layers)| (0..layers).map(move |l| (name, l)))
            .map(|(name, layer)| {
                self.lighting
                    .read_capture_layer(self.r.device(), view.id, name, layer)
                    .expect("capture")
                    .to_f32()
                    .expect("depth")
                    .iter()
                    .map(|t| t[0])
                    .collect()
            })
            .collect()
    }
}

fn camera(eye: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, 64, 64).looking_at(at(0.0, 0.0, 0.0))
}

const MAPS: u32 = 9;

fn assert_same(kept: &[Vec<f32>], reference: &[Vec<f32>], what: &str) {
    assert_eq!(kept.len(), reference.len());
    for (layer, (a, b)) in kept.iter().zip(reference).enumerate() {
        assert!(b.iter().any(|d| *d > 0.0) || layer > 1, "{what}: empty map");
        let worst = a
            .iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst == 0.0, "{what}: layer {layer} differs by {worst}");
    }
}

#[test]
fn still_casters_are_drawn_once_and_the_maps_match_drawing_everything() {
    let Some(mut kept) = Rig::new(true, SETTLE) else {
        return;
    };
    let mut whole = Rig::new(true, NEVER).expect("the same adapter");
    let view = camera(at(0.0, 6.0, 6.0));
    let both = |kept: &mut Rig, whole: &mut Rig, view: &View, what: &str| {
        let stats = kept.render(view);
        let all = whole.render(view);
        assert_same(&kept.maps(view), &whole.maps(view), what);
        (stats, all)
    };
    // The boxes settle, then every map is drawn once with them and left alone.
    for frame in 0..6 {
        both(&mut kept, &mut whole, &view, &format!("settling {frame}"));
    }
    let (idle, all) = both(&mut kept, &mut whole, &view, "idle");
    assert_eq!(idle.shadow_maps_idle, MAPS);
    assert_eq!((idle.shadow_maps_redrawn, idle.shadow_draws), (0, 0));
    assert!(all.shadow_draws > 0 && all.shadow_maps_idle == 0, "{all:?}");
    // One box moves: it alone is drawn, over the kept casters. It joins the moving ones, so its
    // maps are drawn again without it on the first frame only.
    for step in 1..=4 {
        for rig in [&mut kept, &mut whole] {
            rig.place(2, at(0.0, 0.5 + 0.2 * f64::from(step), 0.0));
        }
        let (stats, all) = both(&mut kept, &mut whole, &view, &format!("moving {step}"));
        assert_eq!(stats.shadow_maps_redrawn > 0, step == 1, "{stats:?}");
        if step > 1 {
            assert!(stats.shadow_meshes > 0, "{stats:?}");
            assert!(stats.shadow_meshes < all.shadow_meshes, "{stats:?}");
        }
    }
    // It stops, and settles into the kept maps where it now stands.
    for frame in 0..5 {
        both(&mut kept, &mut whole, &view, &format!("stopping {frame}"));
    }
    assert_eq!(kept.lighting.stats().shadow_maps_idle, MAPS);
    // A box goes: the maps it stood in are drawn again once.
    for rig in [&mut kept, &mut whole] {
        let id = rig.boxes[1];
        rig.r.scene_mut().despawn(id);
    }
    let (gone, _) = both(&mut kept, &mut whole, &view, "despawned");
    assert!(gone.shadow_maps_redrawn > 0 && gone.shadow_maps_redrawn < MAPS);
    let (after, _) = both(&mut kept, &mut whole, &view, "after");
    assert_eq!(after.shadow_maps_idle, MAPS);
}

#[test]
fn a_camera_that_turns_or_steps_keeps_its_maps() {
    let Some(mut rig) = Rig::new(true, SETTLE) else {
        return;
    };
    for _ in 0..6 {
        rig.render(&camera(at(0.0, 6.0, 6.0)));
    }
    let turned = View::perspective(ViewId(0), at(0.0, 6.0, 6.0), 1.0, 64, 64)
        .looking_at(at(20.0, 0.0, 10.0));
    let stats = rig.render(&turned);
    assert_eq!(stats.shadow_maps_redrawn, 0, "{stats:?}");
    assert_eq!(
        rig.render(&camera(at(0.2, 6.0, 6.0))).shadow_maps_redrawn,
        0
    );
    // A long step fits both cascades again; the lamps' maps stay.
    let stats = rig.render(&camera(at(20.0, 6.0, 6.0)));
    assert_eq!(stats.shadow_maps_redrawn, 2, "{stats:?}");
}

#[test]
fn turning_the_setting_off_and_on_starts_afresh() {
    let Some(mut rig) = Rig::new(false, SETTLE) else {
        return;
    };
    let view = camera(at(0.0, 6.0, 6.0));
    for _ in 0..4 {
        let off = rig.render(&view);
        assert_eq!((off.shadow_maps_kept, off.shadow_maps_redrawn), (0, 0));
        assert!(off.shadow_draws > 0);
    }
    let set = |rig: &Rig, on: bool| {
        let settings = rig.lighting.settings();
        rig.lighting.set_settings(LightingSettings {
            keep_still: on,
            ..settings
        });
    };
    set(&rig, true);
    assert_eq!(rig.render(&view).shadow_maps_redrawn, MAPS);
    assert_eq!(rig.render(&view).shadow_maps_idle, MAPS);
    let kept = rig.maps(&view);
    let mut whole = Rig::new(true, NEVER).expect("the same adapter");
    whole.render(&view);
    assert_same(&kept, &whole.maps(&view), "after switching on");
    set(&rig, false);
    assert!(rig.render(&view).shadow_draws > 0);
    set(&rig, true);
    assert_eq!(rig.render(&view).shadow_maps_redrawn, MAPS);
}

#[test]
fn a_mesh_put_in_anothers_place_draws_its_own_shadow() {
    let Some(mut rig) = Rig::new(true, SETTLE) else {
        return;
    };
    let view = camera(at(0.0, 6.0, 6.0));
    let device = rig.r.device().clone();
    let put = |rig: &mut Rig, half: f32| {
        let id = rig.boxes[2];
        let meshes = rig.r.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &MeshData::cube(half)).expect("mesh");
        let geometry = meshes.single(mesh).expect("geometry");
        rig.r
            .scene_mut()
            .set_geometry(id, geometry)
            .expect("swapped");
        (mesh, geometry)
    };
    let (mesh, geometry) = put(&mut rig, 0.5);
    for _ in 0..6 {
        rig.render(&view);
    }
    assert_eq!(rig.render(&view).shadow_maps_idle, MAPS);
    // The same vertex and index counts, so it takes the first one's place in the pool.
    let was = rig.r.scene_mut().meshes().range(mesh);
    let (id, cube) = (rig.boxes[2], rig.cube);
    let scene = rig.r.scene_mut();
    scene.set_geometry(id, cube).expect("swapped");
    scene.meshes_mut().remove_geometry(geometry);
    scene.meshes_mut().remove(mesh);
    let (mesh, _) = put(&mut rig, 0.2);
    assert_eq!(rig.r.scene_mut().meshes().range(mesh), was);
    assert!(rig.render(&view).shadow_maps_redrawn > 0);
}
