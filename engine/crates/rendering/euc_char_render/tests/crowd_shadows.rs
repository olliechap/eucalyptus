//! Crowd shadows (CHAR-25) on whatever adapter is present (lavapipe here): crowd bodies cast
//! depth only into the renderer's shadow views and, through the character hook, into lighting's
//! maps, as their character twins do; impostor members cast through their group. Captures are
//! reverse-Z depth, 0 where nothing cast. Each GPU test returns early with no adapter. Generated
//! data only: a bar, a tube, atlases built from joint transforms.

use euc_char_render::{
    crowd_posed_mesh, AnimTexture, CharacterDesc, CharacterFeature, CharacterLodChain,
    CharacterMeshId, CharacterPose, Characters, CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm,
    CrowdFrame, CrowdId, CrowdMeshId, CrowdShadowStats, Crowds, SkinProfile, SkinnedCharacter,
    CROWD_GROUP_NO_SHADOW, CROWD_IMPOSTOR_SCOPE,
};
use euc_ecs::{World, WorldDesc};
use euc_geometry::{ImpostorFeature, ImpostorId, ImpostorRange, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::ImpostorLayout;
use euc_lighting::shadow_keep::KeepSettings;
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    CASCADE_SHADOWS,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, Mat4Ext, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const ALBEDO: [f32; 3] = [0.5, 0.5, 0.5];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A bar 2 m tall: rings of four vertices; the lower rings follow joint 0, the middle ring is
/// shared, the upper rings follow joint 1 (CHAR-07's bar).
fn bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 6] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.25, [0, 1, 0, 0], [0.1, 0.3, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push(joints);
            mesh.weights.push(weights);
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    // Caps, so the bar's shadow from above is solid.
    for top in [0u32, 20] {
        mesh.indices
            .extend([top, top + 1, top + 2, top, top + 2, top + 3]);
    }
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

fn rows_of(t: &Transform) -> [f32; 12] {
    euc_renderer::math::instance_matrix(t, Vec3::ZERO).to_affine_rows()
}

/// The bar's two joints with the upper one bent by `angle` about Z at 1 m.
fn bend(angle: f32) -> [[f32; 12]; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    [
        rows_of(&Transform::IDENTITY),
        rows_of(&Transform {
            translation: pivot - rotation.rotate(pivot),
            rotation,
            scale: Vec3::ONE,
        }),
    ]
}

/// `swing` (key 11, 8 frames): the upper joint swinging.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| bend(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin()))
        .collect();
    atlas.add_clip(11, 8.0 / 30.0, 8, &swing).unwrap();
    atlas
}

const PHASE: f32 = 0.3;

/// How lighting is wired.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lighting {
    /// No lighting feature: the renderer's shadow views only.
    Off,
    /// Lighting with the character hook.
    Hook,
    /// Lighting with no hook.
    NoHook,
}

struct Rig {
    r: Renderer,
    characters: Characters,
    crowds: Crowds,
    lighting: Option<LightingHandle>,
    impostors: Option<Impostors>,
    material: MaterialId,
    crowd_mesh: CrowdMeshId,
    char_mesh: CharacterMeshId,
    atlas: std::sync::Arc<AnimTexture>,
    clip: Option<CrowdClip>,
}

/// A renderer with the character feature, the bar as a crowd mesh and as a character mesh, and
/// lighting as `lighting` says. With `impostors`, geometry's impostor feature on one table
/// that the crowd uses, and that lighting takes too.
fn rig(lighting: Lighting, impostors: bool, shadow_distance_m: f32) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    let casters = feature.casters();
    r.add_feature(Box::new(feature)).expect("characters");
    let table = impostors.then(Impostors::new);
    if let Some(table) = &table {
        r.add_feature(Box::new(ImpostorFeature::new(table.clone())))
            .expect("impostor feature");
        crowds.use_impostors(table.clone());
    }
    let handle = (lighting != Lighting::Off).then(|| {
        let mut feature = LightingFeature::new();
        if lighting == Lighting::Hook {
            feature = feature.with_casters(casters);
        }
        if let Some(table) = &table {
            feature = feature.with_impostors(table.clone());
        }
        let handle = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        handle.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            cascades: 1,
            shadow_distance_m,
            shadow_resolution: 1024,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        let mut sun = LightDesc::directional(Vec3::new(0.1, -1.0, 0.05).normalize_or_zero(), 5.0);
        sun.contact_shadows = false;
        handle.set_light(1, sun);
        handle.request_capture(&[CASCADE_SHADOWS]);
        handle
    });
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo(ALBEDO).standard_material());
    let mesh = bar();
    let atlas_id = crowds.add_atlas(&device, atlas()).unwrap();
    let crowd_mesh = crowds
        .add_mesh(&device, r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    let char_mesh = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    let atlas = crowds.atlas(atlas_id).unwrap();
    let clip = atlas.clip(11);
    Some(Rig {
        r,
        characters,
        crowds,
        lighting: handle,
        impostors: table,
        material,
        crowd_mesh,
        char_mesh,
        atlas,
        clip,
    })
}

impl Rig {
    /// A crowd member of the bar at `position`, turned by `facing`, frozen at the clip's `PHASE`.
    fn member(&mut self, position: WorldPos, facing: f32) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    ..CrowdDesc::new(self.crowd_mesh, self.material, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, self.clip, PHASE).unwrap();
        id
    }

    /// The member's character twin: the same mesh posed with `sample_rows` at the same phase.
    fn twin(&mut self, position: WorldPos, facing: f32) {
        let id = self
            .characters
            .spawn(
                self.r.scene_mut(),
                CharacterDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    ..CharacterDesc::new(self.char_mesh, self.material, position)
                },
            )
            .unwrap();
        let mut rows = Vec::new();
        self.atlas.sample_rows(self.clip, PHASE, &mut rows);
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, &rows)
            .unwrap();
    }

    fn frame(&mut self, views: &[View]) {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    /// The renderer's shadow view `id`'s depth after the last frame.
    fn shadow_depth(&self, id: ViewId) -> Vec<f32> {
        self.r
            .capture(id)
            .unwrap()
            .to_f32()
            .unwrap()
            .iter()
            .map(|t| t[0])
            .collect()
    }

    /// The cascade of `view` after the last frame.
    fn cascade(&self, view: &View) -> Vec<f32> {
        self.lighting
            .as_ref()
            .unwrap()
            .read_capture_layer(self.r.device(), view.id, CASCADE_SHADOWS, 0)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }

    fn counter(&self, name: &str) -> Option<u64> {
        self.r
            .feature_counters(CharacterFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    }

    fn crowd_counter_names(&self) -> Vec<&'static str> {
        self.r
            .feature_counters(CharacterFeature::NAME)
            .into_iter()
            .map(|(k, _)| k)
            .filter(|k| k.starts_with("crowd_"))
            .collect()
    }

    fn passes(&self) -> Vec<String> {
        self.r.last_report().passes.clone()
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
    }
}

/// Looking at the bar at the origin from the south, 1 m up.
fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 4.0), 1.0, 64, 64).looking_at(at(0.0, 1.0, 0.0))
}

/// Looking down at the origin from above, as the sun does.
fn high_camera() -> View {
    View::perspective(ViewId(0), at(0.0, 5.0, 7.0), 1.0, 96, 64).looking_at(at(0.0, 0.5, 0.0))
}

/// A shadow view looking down -Z at the bar from 5 m south: 3 m tall over 128 texels, so the
/// bar spans about 85 texels.
fn shadow_view() -> View {
    View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 3.0, 10.0, 128)
}

fn covered(depth: &[f32]) -> Vec<bool> {
    depth.iter().map(|d| *d > 0.0).collect()
}

fn count(covered: &[bool]) -> usize {
    covered.iter().filter(|c| **c).count()
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

/// The largest depth difference where both cover.
fn depth_gap(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .filter(|(x, y)| **x > 0.0 && **y > 0.0)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

#[test]
fn crowd_bodies_cast_into_shadow_views() {
    let (Some(mut crowd), Some(mut twin)) = (
        rig(Lighting::Off, false, 12.0),
        rig(Lighting::Off, false, 12.0),
    ) else {
        return;
    };
    let facing = 0.4;
    let id = crowd.member(WorldPos::ORIGIN, facing);
    twin.twin(WorldPos::ORIGIN, facing);
    let views = [camera(), shadow_view()];
    for _ in 0..2 {
        crowd.frame(&views);
        twin.frame(&views);
    }
    let (a, b) = (crowd.shadow_depth(ViewId(1)), twin.shadow_depth(ViewId(1)));
    let (ca, cb) = (covered(&a), covered(&b));
    let overlap = iou(&ca, &cb);
    let gap = depth_gap(&a, &b);
    println!(
        "shadow view: crowd {} texels, character {} texels, IoU {overlap:.4}, depth gap {gap:e}",
        count(&ca),
        count(&cb)
    );
    assert!(count(&cb) > 500, "the twin casts");
    assert!(overlap >= 0.995, "IoU {overlap}");
    assert!(gap <= 1e-4, "depth gap {gap}");
    assert!(crowd
        .passes()
        .iter()
        .any(|p| p == "view1/char.crowd_shadow"));
    assert_eq!(
        crowd.crowds.shadow_stats(),
        CrowdShadowStats {
            casting: 1,
            shadow_drawn: 1
        }
    );
    let with_shadow = (crowd.crowds.stats(), crowd.crowds.batches());

    // A second member outside the shadow view's frustum is not in its list.
    let other = crowd.member(at(10.0, 0.0, 0.0), 0.0);
    crowd.frame(&views);
    assert_eq!(
        crowd.crowds.shadow_stats(),
        CrowdShadowStats {
            casting: 2,
            shadow_drawn: 1
        }
    );
    crowd.crowds.despawn(crowd.r.scene_mut(), other);

    // The G-buffer list is the same with no shadow view.
    crowd.frame(std::slice::from_ref(&views[0]));
    assert_eq!((crowd.crowds.stats(), crowd.crowds.batches()), with_shadow);

    // A member that does not cast: nothing in the shadow view, and no pass.
    crowd.crowds.set_cast_shadow(id, false).unwrap();
    assert_eq!(crowd.crowds.cast_shadow(id), Some(false));
    crowd.frame(&views);
    assert_eq!(count(&covered(&crowd.shadow_depth(ViewId(1)))), 0);
    assert!(!crowd
        .passes()
        .iter()
        .any(|p| p.ends_with("char.crowd_shadow")));
    assert_eq!(crowd.crowds.shadow_stats(), CrowdShadowStats::default());
    assert_eq!(crowd.crowds.stats(), with_shadow.0);
    assert_eq!(crowd.crowds.cast_shadow(CrowdId(99)), None);
    assert!(crowd.crowds.set_cast_shadow(CrowdId(99), true).is_err());
}

#[test]
fn crowd_bodies_cast_like_their_character_twin() {
    let (Some(mut crowd), Some(mut twin)) = (
        rig(Lighting::Hook, false, 12.0),
        rig(Lighting::Hook, false, 12.0),
    ) else {
        return;
    };
    let facing = 0.4;
    let id = crowd.member(WorldPos::ORIGIN, facing);
    twin.twin(WorldPos::ORIGIN, facing);
    let view = high_camera();
    for _ in 0..3 {
        crowd.frame(std::slice::from_ref(&view));
        twin.frame(std::slice::from_ref(&view));
    }
    let (a, b) = (crowd.cascade(&view), twin.cascade(&view));
    let (ca, cb) = (covered(&a), covered(&b));
    let overlap = iou(&ca, &cb);
    let gap = depth_gap(&a, &b);
    println!(
        "cascade: crowd {} texels, character {} texels, IoU {overlap:.4}, depth gap {gap:e}",
        count(&ca),
        count(&cb)
    );
    assert!(count(&cb) > 200, "the twin casts");
    assert!(overlap >= 0.995, "IoU {overlap}");
    assert!(gap <= 1e-4, "depth gap {gap}");
    let casters = |rig: &Rig| {
        rig.lighting
            .as_ref()
            .unwrap()
            .stats()
            .shadow_feature_casters
    };
    assert_eq!(casters(&crowd), 1);
    assert_eq!(casters(&twin), 1);

    // A member that does not cast casts nothing.
    crowd.crowds.set_cast_shadow(id, false).unwrap();
    crowd.frame(std::slice::from_ref(&view));
    assert_eq!(count(&covered(&crowd.cascade(&view))), 0);
    assert_eq!(casters(&crowd), 0);

    // With no hook, nothing casts.
    let Some(mut without) = rig(Lighting::NoHook, false, 12.0) else {
        return;
    };
    without.member(WorldPos::ORIGIN, facing);
    for _ in 0..2 {
        without.frame(std::slice::from_ref(&view));
    }
    assert_eq!(count(&covered(&without.cascade(&view))), 0);
}

#[test]
fn a_crowd_only_scene_casts_and_out_of_view_members_too() {
    let Some(mut rig) = rig(Lighting::Hook, false, 12.0) else {
        return;
    };
    let view = high_camera();
    // No character at all: the member casts on its first frame.
    let seen = rig.member(WorldPos::ORIGIN, 0.0);
    rig.frame(std::slice::from_ref(&view));
    let first = covered(&rig.cascade(&view));
    assert!(count(&first) > 100, "{} texels", count(&first));
    assert_eq!(rig.crowds.stats().culled, 0);
    rig.crowds.despawn(rig.r.scene_mut(), seen);

    // Above the camera's frustum, inside the cascade: culled from the G-buffer, still cast in
    // the same frame.
    rig.member(at(2.0, 8.0, -1.0), 0.0);
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.stats().culled, 1);
    assert_eq!(rig.crowds.stats().drawn, 0);
    let above = covered(&rig.cascade(&view));
    println!("out of view: {} texels in the cascade", count(&above));
    assert!(count(&above) > 100, "{} texels", count(&above));
    assert!(rig.counter("crowd_map_drawn").unwrap_or(0) >= 1);
}

/// A 2 m tube of twelve sides, every vertex on joint 0, and a one-clip atlas, for an impostor.
fn tube() -> MeshData {
    let mut mesh = MeshData::default();
    const SIDES: u32 = 12;
    let rings = [0.0f32, 1.0, 2.0];
    for y in rings {
        for k in 0..SIDES {
            let a = std::f32::consts::TAU * k as f32 / SIDES as f32;
            mesh.positions.push([0.25 * a.cos(), y, 0.25 * a.sin()]);
            mesh.uvs.push([k as f32 / SIDES as f32, y * 0.5]);
            mesh.joints.push([0; 4]);
            mesh.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for k in 0..SIDES {
            let a = ring * SIDES + k;
            let b = ring * SIDES + (k + 1) % SIDES;
            mesh.indices
                .extend([a, b, a + SIDES, b, b + SIDES, a + SIDES]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

/// The tube as a crowd mesh with its impostor in `rig`'s table.
fn tube_with_impostor(rig: &mut Rig) -> (CrowdMeshId, ImpostorId, Option<CrowdClip>) {
    let device = rig.r.device().clone();
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    let still = Transform::IDENTITY;
    atlas
        .add_clip(7, 2.0 / 30.0, 2, &[rows_of(&still), rows_of(&still)])
        .unwrap();
    let clip = atlas.clip(7);
    let mesh = tube();
    let posed = crowd_posed_mesh(&mesh, &atlas, clip, PHASE).unwrap();
    let sections = [BakeSection {
        first_index: 0,
        index_count: posed.indices.len() as u32,
        material: 0,
    }];
    let bake_mesh = BakeMesh {
        positions: &posed.positions,
        normals: &posed.normals,
        indices: &posed.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let material = BakeMaterial {
        base_color: [ALBEDO[0], ALBEDO[1], ALBEDO[2], 1.0],
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Sphere,
        frames: 12,
        atlas_px: 1024,
        supersample: 2,
        ..ImpostorSettings::default()
    };
    let baked = bake_impostor(&bake_mesh, &[material], &settings).unwrap().0;
    let table = rig.impostors.clone().unwrap();
    let impostor = table.register(baked).unwrap();
    let atlas_id = rig.crowds.add_atlas(&device, atlas).unwrap();
    let tube_mesh = rig
        .crowds
        .add_mesh(&device, rig.r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    rig.crowds.set_impostor(tube_mesh, Some(impostor)).unwrap();
    (tube_mesh, impostor, clip)
}

fn spawn_tube(rig: &mut Rig, mesh: CrowdMeshId, clip: Option<CrowdClip>, at: WorldPos) -> CrowdId {
    let id = rig
        .crowds
        .spawn(rig.r.scene_mut(), CrowdDesc::new(mesh, rig.material, at))
        .unwrap();
    rig.crowds.set_frame(id, clip, PHASE).unwrap();
    id
}

fn impostor_counter(rig: &Rig, name: &str) -> u64 {
    rig.r
        .feature_counters(ImpostorFeature::NAME)
        .into_iter()
        .find(|(k, _)| *k == name)
        .map_or(0, |(_, v)| v)
}

/// The impostor column at 3 m, so the camera's 4 m makes the member an impostor.
fn near_impostors(rig: &Rig) {
    rig.characters.set_lod_chain(CharacterLodChain {
        distances_m: [1.0, 2.0, 3.0],
        ..CharacterLodChain::default()
    });
}

#[test]
fn crowd_impostors_cast_as_their_members_do() {
    let (Some(mut far), Some(mut near)) = (
        rig(Lighting::Hook, true, 12.0),
        rig(Lighting::Hook, true, 12.0),
    ) else {
        return;
    };
    let (far_mesh, _, clip) = tube_with_impostor(&mut far);
    let (near_mesh, _, near_clip) = tube_with_impostor(&mut near);
    near_impostors(&far);
    let id = spawn_tube(&mut far, far_mesh, clip, WorldPos::ORIGIN);
    spawn_tube(&mut near, near_mesh, near_clip, WorldPos::ORIGIN);
    // From the south, as the bar's shadow view: the tube's side.
    let shadow = shadow_view();
    let views = [camera(), shadow.clone()];
    for _ in 0..3 {
        far.frame(&views);
        near.frame(&views);
    }
    assert_eq!(far.crowds.form(id), Some(CrowdForm::Impostor));
    assert!(impostor_counter(&far, "impostor.shadow_drawn") > 0);
    let (a, b) = (far.shadow_depth(ViewId(1)), near.shadow_depth(ViewId(1)));
    let (ca, cb) = (covered(&a), covered(&b));
    let overlap = iou(&ca, &cb);
    println!(
        "impostor shadow {} texels against its body's {} texels: IoU {overlap:.4}",
        count(&ca),
        count(&cb)
    );
    assert!(count(&cb) > 100, "the body casts");
    assert!(overlap >= 0.85, "IoU {overlap}");
    // Lighting takes the same table: the impostor casts in the cascade.
    let cascade = covered(&far.cascade(&views[0]));
    println!("impostor in the cascade: {} texels", count(&cascade));
    assert!(count(&cascade) > 0);

    // Not casting: its group's key has the no-shadow bit, and nothing casts (geometry's
    // counters add up over frames). The first frame's decision moves it.
    far.crowds.set_cast_shadow(id, false).unwrap();
    far.frame(&views);
    let before = impostor_counter(&far, "impostor.shadow_drawn");
    far.frame(&views);
    assert_eq!(impostor_counter(&far, "impostor.shadow_drawn"), before);
    let scope = far.impostors.as_ref().unwrap().scoped(CROWD_IMPOSTOR_SCOPE);
    let range = ImpostorRange {
        min_distance: 0.0,
        max_distance: 0.0,
        shadows: false,
    };
    let key = u64::from(far_mesh.0);
    assert!(scope.set_range(key | CROWD_GROUP_NO_SHADOW, range).is_ok());
    assert!(scope.set_range(key, range).is_err());
    assert_eq!(scope.group_count(), 1);

    // One casting and one not: two groups, two placements.
    spawn_tube(&mut far, far_mesh, clip, at(0.5, 0.0, 0.0));
    for _ in 0..2 {
        far.frame(&views);
    }
    assert_eq!(scope.group_count(), 2);
    assert_eq!(far.impostors.as_ref().unwrap().placement_count(), 2);
    assert!(impostor_counter(&far, "impostor.shadow_drawn") > before);
    // Destroying the feature removes both groups.
    let table = far.impostors.clone().unwrap();
    drop(far);
    assert_eq!(table.scoped(CROWD_IMPOSTOR_SCOPE).group_count(), 0);
}

#[test]
fn shadow_counters_appear_once_a_crowd_casts() {
    let Some(mut rig) = rig(Lighting::Off, false, 12.0) else {
        return;
    };
    rig.member(WorldPos::ORIGIN, 0.0);
    let view = camera();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(
        rig.crowd_counter_names(),
        [
            "crowd_members",
            "crowd_drawn",
            "crowd_batches",
            "crowd_unbaked"
        ]
    );
    rig.frame(&[view.clone(), shadow_view()]);
    assert_eq!(rig.counter("crowd_shadow_drawn"), Some(1));
    assert_eq!(rig.counter("crowd_map_drawn"), Some(0));
    // They stay, at 0, when the shadow view goes.
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.counter("crowd_shadow_drawn"), Some(0));
    assert_eq!(rig.counter("crowd_map_drawn"), Some(0));
}

#[test]
fn a_demoted_pedestrian_keeps_its_shadow() {
    let Some(mut rig) = rig(Lighting::Hook, false, 12.0) else {
        return;
    };
    let view = high_camera();
    let mut rows = Vec::new();
    rig.atlas.sample_rows(rig.clip, PHASE, &mut rows);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(rig.char_mesh, rig.material))
        .unwrap();
    world.insert(entity, CharacterPose { rows }).unwrap();
    world
        .insert(entity, CrowdCharacter::new(rig.crowd_mesh, rig.material))
        .unwrap();
    world
        .insert(
            entity,
            WorldTransform {
                position: WorldPos::ORIGIN,
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    let crowd_frame = CrowdFrame {
        clip_key: 11,
        phase: PHASE,
        facing: 0.0,
    };
    let frame = |rig: &mut Rig, world: &World| {
        rig.r.extract(world);
        rig.frame(std::slice::from_ref(&view));
        rig.cascade(&view)
    };
    // The character form's shadow, settled.
    let mut character = Vec::new();
    for _ in 0..3 {
        character = covered(&frame(&mut rig, &world));
    }
    let reference = count(&character);
    assert!(reference > 100, "{reference} texels");
    let mut worst = 1.0f32;
    let mut crowd_form = Vec::new();
    for k in 0..18 {
        let as_crowd = (k / 3) % 2 == 0;
        if as_crowd {
            if world.get::<CrowdFrame>(entity).is_none() {
                world.insert(entity, crowd_frame).unwrap();
            }
        } else if world.get::<CrowdFrame>(entity).is_some() {
            world.remove::<CrowdFrame>(entity).unwrap();
        }
        let cast = covered(&frame(&mut rig, &world));
        let share = count(&cast) as f32 / reference as f32;
        worst = worst.min(share);
        assert!(
            share >= 0.95,
            "frame {k} ({as_crowd}): {share} of the character's shadow"
        );
        if as_crowd {
            crowd_form = cast;
        }
    }
    let overlap = iou(&crowd_form, &character);
    println!("demotions: worst frame {worst:.4} of the character's shadow, forms IoU {overlap:.4}");
    assert!(overlap >= 0.995, "IoU {overlap}");

    // A crowd character that casts nothing.
    world.get_mut::<CrowdCharacter>(entity).unwrap().cast_shadow = false;
    if world.get::<CrowdFrame>(entity).is_none() {
        world.insert(entity, crowd_frame).unwrap();
    }
    for _ in 0..2 {
        frame(&mut rig, &world);
    }
    assert_eq!(count(&covered(&frame(&mut rig, &world))), 0);
}

#[test]
fn shadows_change_no_form_on_a_p5_street() {
    let run = |shadows: bool| {
        let mut rig = rig(Lighting::Hook, true, 40.0)?;
        let (tube_mesh, _, tube_clip) = tube_with_impostor(&mut rig);
        // The bar draws the tube's impostor too, so both meshes have one.
        let (bar_mesh, bar_clip) = (rig.crowd_mesh, rig.clip);
        let bar_impostor = rig.crowds.impostor(tube_mesh);
        rig.crowds.set_impostor(bar_mesh, bar_impostor).unwrap();
        rig.set("r.char.lod2_cap", SettingValue::Int(200));
        let mut members = Vec::new();
        let mut seed = 0x2545_f491_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        for k in 0..1000 {
            let d = 5.0 + 195.0 * next();
            let x = (next() - 0.5) * d;
            let (mesh, clip) = if k % 2 == 0 {
                (tube_mesh, tube_clip)
            } else {
                (bar_mesh, bar_clip)
            };
            let id = rig
                .crowds
                .spawn(
                    rig.r.scene_mut(),
                    CrowdDesc::new(mesh, rig.material, at(f64::from(x), 0.0, -f64::from(d))),
                )
                .unwrap();
            rig.crowds.set_frame(id, clip, next()).unwrap();
            members.push(id);
        }
        let view = View::perspective(ViewId(0), at(0.0, 1.0, 0.0), 60f32.to_radians(), 640, 360)
            .looking_at(at(0.0, 1.0, -10.0));
        let shadow = View::shadow(ViewId(1), at(0.0, 30.0, -20.0), 40.0, 60.0, 256)
            .looking_at(at(0.0, 0.0, -20.0));
        let views = if shadows {
            vec![view, shadow]
        } else {
            vec![view]
        };
        let mut ms = 0.0;
        for _ in 0..3 {
            #[allow(clippy::disallowed_methods)]
            let start = std::time::Instant::now();
            rig.frame(&views);
            ms = start.elapsed().as_secs_f64() * 1000.0;
        }
        let forms: Vec<Option<CrowdForm>> = members.iter().map(|m| rig.crowds.form(*m)).collect();
        println!(
            "street, shadows {shadows}: {ms:.1} ms a frame on this adapter; {:?}; {:?}; {:?}",
            rig.crowds.stats(),
            rig.crowds.impostor_stats(),
            rig.crowds.shadow_stats()
        );
        Some((
            forms,
            rig.crowds.impostor_stats(),
            rig.crowds.stats(),
            rig.crowds.batches(),
            rig.crowds.shadow_stats(),
        ))
    };
    let Some(with) = run(true) else {
        return;
    };
    let without = run(false).unwrap();
    assert_eq!(with.0, without.0, "forms");
    assert_eq!(with.1, without.1, "impostor stats");
    assert_eq!(with.2, without.2, "crowd stats");
    assert_eq!(with.3, without.3, "batches");
    let bodies = with
        .0
        .iter()
        .filter(|f| **f == Some(CrowdForm::Body))
        .count() as u32;
    assert_eq!(with.4.casting, bodies);
    assert!(with.4.shadow_drawn > 0);
    assert_eq!(without.4.shadow_drawn, 0);
}

/// `r.char.crowd_cast_shadows` (CHAR-38): off, crowd bodies and impostors cast into no shadow
/// view and no map, whatever their own flag; back on, CHAR-25's shadows exactly.
#[test]
fn the_crowd_cast_setting_turns_crowd_shadows_off_and_back() {
    let Some(mut rig) = rig(Lighting::Hook, true, 12.0) else {
        return;
    };
    let (tube, _, clip) = tube_with_impostor(&mut rig);
    near_impostors(&rig);
    // A bar member close by is a body; a tube 8 m away is an impostor.
    let body = rig.member(WorldPos::ORIGIN, 0.0);
    let far = spawn_tube(&mut rig, tube, clip, at(0.0, 0.0, -8.0));
    let shadow = shadow_view();
    let views = [high_camera(), shadow.clone()];
    let settle = |rig: &mut Rig| {
        for _ in 0..3 {
            rig.frame(&views);
        }
    };
    settle(&mut rig);
    assert_eq!(rig.crowds.form(body), Some(CrowdForm::Body));
    assert_eq!(rig.crowds.form(far), Some(CrowdForm::Impostor));
    let on_view = rig.shadow_depth(ViewId(1));
    let on_cascade = rig.cascade(&views[0]);
    let on_casting = rig.crowds.shadow_stats().casting;
    let on_group = rig.crowds.impostor_group(far).unwrap();
    assert!(count(&covered(&on_view)) > 100);
    assert!(count(&covered(&on_cascade)) > 0);
    assert_eq!(on_casting, 1);
    assert_eq!(on_group & CROWD_GROUP_NO_SHADOW, 0);
    assert!(rig
        .passes()
        .iter()
        .any(|p| p.ends_with("char.crowd_shadow")));

    rig.set("r.char.crowd_cast_shadows", SettingValue::Bool(false));
    settle(&mut rig);
    assert_eq!(count(&covered(&rig.shadow_depth(ViewId(1)))), 0);
    assert_eq!(count(&covered(&rig.cascade(&views[0]))), 0);
    assert_eq!(rig.crowds.shadow_stats().casting, 0);
    assert_ne!(
        rig.crowds.impostor_group(far).unwrap() & CROWD_GROUP_NO_SHADOW,
        0
    );
    assert!(!rig
        .passes()
        .iter()
        .any(|p| p.ends_with("char.crowd_shadow")));
    // The members' own flags are kept.
    assert_eq!(rig.crowds.cast_shadow(body), Some(true));
    // A blob still draws with crowd map shadows off.
    rig.crowds
        .set_blob_shadow(rig.crowd_mesh, Some(euc_char_render::BlobShadow::new(1.0)))
        .unwrap();
    rig.frame(&views);
    assert!(rig
        .passes()
        .iter()
        .any(|p| p.ends_with(euc_char_render::BLOB_MASK_PASS)));
    rig.crowds.set_blob_shadow(rig.crowd_mesh, None).unwrap();

    // Back on: CHAR-25's shadows, groups and casting exactly.
    rig.set("r.char.crowd_cast_shadows", SettingValue::Bool(true));
    settle(&mut rig);
    assert_eq!(rig.shadow_depth(ViewId(1)), on_view);
    assert_eq!(rig.cascade(&views[0]), on_cascade);
    assert_eq!(rig.crowds.shadow_stats().casting, on_casting);
    assert_eq!(rig.crowds.impostor_group(far), Some(on_group));
    // A member set not to cast stays so with the setting on.
    rig.crowds.set_cast_shadow(body, false).unwrap();
    settle(&mut rig);
    assert_eq!(rig.crowds.shadow_stats().casting, 0);
    assert_eq!(rig.crowds.cast_shadow(body), Some(false));
}

/// Lighting's settings on `rig` with still casters kept (`r.shadow.keep_still`), a caster
/// counting as still after `after_frames` frames without a change.
fn keep_still(rig: &Rig, after_frames: u32) {
    let lighting = rig.lighting.as_ref().unwrap();
    lighting.set_settings(LightingSettings {
        keep_still: true,
        keep: KeepSettings {
            margin: 0.25,
            after_frames,
            sun_deg: 0.25,
        },
        ..lighting.settings()
    });
}

#[test]
fn a_crowd_casts_into_kept_maps_as_into_redrawn_ones() {
    // Two rigs with `r.shadow.keep_still`: one keeps its maps once nothing in the scene moves,
    // the other never counts a caster as still and draws every map each frame. The crowd
    // member is drawn through the character hook, so a kept map must still take it.
    let Some(mut kept) = rig(Lighting::Hook, false, 12.0) else {
        return;
    };
    let mut whole = rig(Lighting::Hook, false, 12.0).expect("the same adapter");
    keep_still(&kept, 2);
    keep_still(&whole, 600);
    let view = high_camera();
    let ids: Vec<CrowdId> = [&mut kept, &mut whole]
        .into_iter()
        .map(|rig| rig.member(WorldPos::ORIGIN, 0.0))
        .collect();
    let mut first: Option<Vec<bool>> = None;
    let mut compare = |kept: &mut Rig, whole: &mut Rig, what: &str| {
        kept.frame(std::slice::from_ref(&view));
        whole.frame(std::slice::from_ref(&view));
        let a = kept.cascade(&view);
        let b = whole.cascade(&view);
        let shadow = covered(&a);
        assert!(count(&shadow) > 100, "{what}: {} texels", count(&shadow));
        let worst = a
            .iter()
            .zip(&b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst == 0.0, "{what}: the kept cascade differs by {worst}");
        first.get_or_insert(shadow).clone()
    };
    // The scene settles: the kept rig keeps its map, and the member is drawn over it.
    for frame in 0..6 {
        compare(&mut kept, &mut whole, &format!("settling {frame}"));
    }
    let stats = kept.lighting.as_ref().unwrap().stats();
    assert!(stats.shadow_maps_kept > 0, "{stats:?}");
    assert!(stats.shadow_feature_casters > 0, "{stats:?}");
    // The member walks: its shadow follows it in the kept maps too.
    for step in 1..=4 {
        for (rig, id) in [&mut kept, &mut whole].into_iter().zip(&ids) {
            let at = at(0.3 * f64::from(step), 0.0, 0.0);
            rig.crowds
                .set_transform(rig.r.scene_mut(), *id, at, Quat::IDENTITY, Vec3::ONE)
                .unwrap();
        }
        let start = compare(&mut kept, &mut whole, &format!("walking {step}"));
        let now = covered(&kept.cascade(&view));
        assert_ne!(now, start, "walking {step}: the shadow moved");
    }
    // It stops, and stays cast while the maps are kept.
    for frame in 0..4 {
        compare(&mut kept, &mut whole, &format!("stopped {frame}"));
    }
    assert!(kept.counter("crowd_map_drawn").unwrap_or(0) >= 1);
}
