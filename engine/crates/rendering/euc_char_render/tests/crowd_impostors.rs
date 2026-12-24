//! Crowd impostors (CHAR-08) on whatever adapter is present (lavapipe here): a far or over-cap
//! crowd member draws as one quad of its mesh's impostor through geometry's impostor feature,
//! never as both forms and never as neither. Each GPU test returns early with no adapter.
//! Generated data only: a bent tube, atlases built from joint transforms, ids from counters.

use euc_char_render::{
    crowd_posed_mesh, AnimTexture, CharacterError, CharacterFeature, CharacterTier, CrowdClip,
    CrowdDesc, CrowdForm, CrowdId, CrowdImpostorStats, CrowdMeshId, CrowdStats, Crowds,
    SkinProfile, CROWD_IMPOSTOR_SCOPE,
};
use euc_geometry::{ImpostorFeature, ImpostorId, ImpostorPlacement, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

/// The LOD table's reference field of view, so a screen-size distance is the distance.
const FOV: f32 = 60.0 * std::f32::consts::PI / 180.0;
const ALBEDO: [f32; 3] = [0.6, 0.5, 0.4];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Looking down -Z from 1 m up.
fn camera(size: u32) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 0.0), FOV, size, size).looking_at(at(0.0, 1.0, -10.0))
}

/// Joint rows: joint 0 lifted by `lift`, joint 1 turned by `angle` about Z at 1 m.
fn rows(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let (s, c) = (angle.sin(), angle.cos());
    [
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, lift, 0.0, 0.0, 1.0, 0.0],
        [c, -s, 0.0, s, s, c, 0.0, 1.0 - c + lift, 0.0, 0.0, 1.0, 0.0],
    ]
}

/// A 2 m tube of twelve sides: the lower half on joint 0, the upper on joint 1.
fn tube() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 6] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.3, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.7, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    const SIDES: u32 = 12;
    for (y, joints, weights) in rings {
        for k in 0..SIDES {
            let a = std::f32::consts::TAU * k as f32 / SIDES as f32;
            mesh.positions.push([0.25 * a.cos(), y, 0.25 * a.sin()]);
            mesh.uvs.push([k as f32 / SIDES as f32, y * 0.5]);
            mesh.joints.push(joints);
            mesh.weights.push(weights);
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

/// `swing` (key 11, 8 frames): the upper half swinging about Z.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| rows(0.6 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(11, 8.0 / 30.0, 8, &swing).unwrap();
    atlas
}

/// The impostor of `mesh` posed at `clip` and `phase`, in the member's material.
fn bake(mesh: &MeshData, atlas: &AnimTexture, clip: Option<CrowdClip>, phase: f32) -> Impostor {
    let posed = crowd_posed_mesh(mesh, atlas, clip, phase).unwrap();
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
        roughness: 0.6,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Sphere,
        frames: 12,
        atlas_px: 1024,
        supersample: 2,
        ..ImpostorSettings::default()
    };
    bake_impostor(&bake_mesh, &[material], &settings).unwrap().0
}

struct Rig {
    r: Renderer,
    crowds: Crowds,
    impostors: Impostors,
    material: MaterialId,
    mesh: CrowdMeshId,
    clip: Option<CrowdClip>,
    impostor: ImpostorId,
}

/// A renderer with the character feature and geometry's impostor feature on one table, one
/// crowd mesh (the tube on `atlas`) and its impostor baked at phase 0.25. `table` false leaves
/// the crowd without a table.
fn rig(table: bool) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    r.add_feature(Box::new(feature)).expect("feature");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .expect("impostor feature");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo(ALBEDO).standard_material());
    let atlas = atlas();
    let clip = atlas.clip(11);
    let tube = tube();
    let impostor = impostors.register(bake(&tube, &atlas, clip, 0.25)).unwrap();
    let atlas_id = crowds.add_atlas(&device, atlas).unwrap();
    let mesh = crowds
        .add_mesh(&device, r.scene_mut(), &tube, atlas_id)
        .unwrap();
    if table {
        crowds.use_impostors(impostors.clone());
        crowds.set_impostor(mesh, Some(impostor)).unwrap();
    }
    Some(Rig {
        r,
        crowds,
        impostors,
        material,
        mesh,
        clip,
        impostor,
    })
}

impl Rig {
    fn spawn(&mut self, position: WorldPos, rotation: Quat) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    rotation,
                    ..CrowdDesc::new(self.mesh, self.material, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, self.clip, 0.25).unwrap();
        id
    }

    fn frame(&mut self, views: &[View]) {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    fn capture(&mut self, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.set_debug_view(debug);
        self.r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .unwrap()
            .to_rgba8()
            .unwrap()
    }

    fn counter(&self, feature: &str, name: &str) -> Option<u64> {
        self.r
            .feature_counters(feature)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    }

    fn set(&mut self, key: &str, value: SettingValue) -> bool {
        // `apply_settings` also re-reads the renderer's own keys; every render here sets
        // its debug view, so resetting them to defaults changes nothing.
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        used.iter().any(|k| k == key)
    }

    /// Bodies of the tube mesh drawn last frame.
    fn bodies(&self) -> u32 {
        self.crowds
            .batches()
            .iter()
            .filter(|b| b.mesh == self.mesh)
            .map(|b| b.instances)
            .sum()
    }

    /// The screen-size distance of a member from the camera at the origin, 1 m up.
    fn distance(&self, id: CrowdId) -> f32 {
        let (c, _) = self.crowds.bounds(self.r.scene(), id).unwrap();
        let camera = at(0.0, 1.0, 0.0).relative_to(self.r.scene().origin());
        (c - camera).length()
    }
}

/// Pixels that differ from `background`.
fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .chunks(4)
        .zip(background.chunks(4))
        .map(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2))
        .collect()
}

/// Intersection over union of two masks, the mean absolute RGB difference over the
/// intersection, and the pixels of the union.
fn compare(a: &[u8], b: &[u8], background: &[u8]) -> (f32, f32, usize) {
    let (ma, mb) = (covered(a, background), covered(b, background));
    let both = ma.iter().zip(&mb).filter(|(x, y)| **x && **y).count();
    let either = ma.iter().zip(&mb).filter(|(x, y)| **x || **y).count();
    let mut diff = 0.0f64;
    for (k, (x, y)) in ma.iter().zip(&mb).enumerate() {
        if *x && *y {
            diff += (0..3)
                .map(|i| f64::from(a[k * 4 + i].abs_diff(b[k * 4 + i])))
                .sum::<f64>()
                / 3.0;
        }
    }
    (
        both as f32 / either.max(1) as f32,
        (diff / both.max(1) as f64) as f32,
        either,
    )
}

#[test]
fn an_impostor_member_looks_like_its_body() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    // CHAR-31: the one-frame switch this test measures.
    assert!(rig.set("r.char.crowd_switch_frames", SettingValue::Int(0)));
    const SIZE: u32 = 160;
    let view = camera(SIZE).looking_at(at(0.0, 1.0, -4.0));
    let background = rig.capture(&view, DebugView::Albedo);
    for (k, heading) in [0.3f32, 1.9, 4.0].into_iter().enumerate() {
        let rotation = Quat::from_axis_angle(Vec3::UP, heading);
        let id = rig.spawn(at(0.0, 0.0, -4.0), rotation);
        rig.crowds.set_tier(id, CharacterTier::Active).unwrap();
        let body = rig.capture(&view, DebugView::Albedo);
        assert_eq!(rig.crowds.form(id), Some(CrowdForm::Body));
        rig.crowds.set_tier(id, CharacterTier::Minimal).unwrap();
        rig.frame(std::slice::from_ref(&view));
        let faked = rig.capture(&view, DebugView::Albedo);
        assert_eq!(rig.crowds.form(id), Some(CrowdForm::Impostor));
        assert_eq!(rig.bodies(), 0);
        rig.crowds.despawn(rig.r.scene_mut(), id);
        let (iou, diff, pixels) = compare(&body, &faked, &background);
        let rows_tall = covered(&body, &background)
            .chunks(SIZE as usize)
            .filter(|row| row.iter().any(|c| *c))
            .count();
        println!(
            "heading {k}: {pixels} pixels, {rows_tall} rows tall, IoU {iou:.3}, mean difference {diff:.2}"
        );
        assert!(rows_tall >= 60, "{rows_tall} rows");
        assert!(iou >= 0.9, "heading {k}: IoU {iou}");
        assert!(diff <= 12.0, "heading {k}: mean difference {diff}");
    }
}

#[test]
fn a_member_is_a_body_or_an_impostor_never_both() {
    // Two rigs in lockstep: in `a` the member walks out past 80 m and back; in `b` its twin
    // is a `Player`, a body throughout. Their scenes are otherwise the same.
    let (Some(mut a), Some(mut b)) = (rig(true), rig(true)) else {
        return;
    };
    // The hard switch: no cross-fade band past 80 m (CHAR-28).
    assert!(a.set("r.char.crowd_fade_pct", SettingValue::Int(0)));
    assert!(b.set("r.char.crowd_fade_pct", SettingValue::Int(0)));
    const SIZE: u32 = 128;
    let view = camera(SIZE);
    let walker = a.spawn(at(0.0, 0.0, -60.0), Quat::IDENTITY);
    let twin = b.spawn(at(0.0, 0.0, -60.0), Quat::IDENTITY);
    b.crowds.set_tier(twin, CharacterTier::Player).unwrap();
    a.frame(std::slice::from_ref(&view));
    b.frame(std::slice::from_ref(&view));
    let steps: Vec<f64> = (0..=20)
        .map(|k| 60.0 + 2.0 * k as f64)
        .chain((0..20).rev().map(|k| 60.0 + 2.0 * k as f64))
        .collect();
    let (mut was, mut returns, mut flips) = (CrowdForm::Body, 0, 0);
    for (step, z) in steps.into_iter().enumerate() {
        let phase = 0.25 + 0.03 * step as f32;
        for (rig, id) in [(&mut a, walker), (&mut b, twin)] {
            rig.crowds
                .set_transform(
                    rig.r.scene_mut(),
                    id,
                    at(0.0, 0.0, -z),
                    Quat::IDENTITY,
                    Vec3::ONE,
                )
                .unwrap();
            rig.crowds.set_frame(id, rig.clip, phase).unwrap();
        }
        let d = a.distance(walker);
        let mv_a = a.capture(&view, DebugView::MotionVectors);
        let mv_b = b.capture(&view, DebugView::MotionVectors);
        let form = a.crowds.form(walker).unwrap();
        // The view of the last frame is this one's (the camera does not move), so the form
        // follows the table at this frame's distance.
        let want = if d >= 80.0 {
            CrowdForm::Impostor
        } else {
            CrowdForm::Body
        };
        assert_eq!(form, want, "step {step} at {d} m");
        let placed = a.crowds.impostor_members(a.mesh);
        match form {
            CrowdForm::Body => {
                assert_eq!((a.bodies(), placed.len()), (1, 0), "step {step}");
            }
            CrowdForm::Impostor => {
                assert_eq!(
                    (a.bodies(), placed.as_slice()),
                    (0, &[walker][..]),
                    "step {step}"
                );
            }
        }
        assert_eq!(b.crowds.form(twin), Some(CrowdForm::Body));
        if form != was {
            flips += 1;
        }
        if form == CrowdForm::Body && was == CrowdForm::Impostor {
            // Its first body frame moves as a body that stayed a body does.
            returns += 1;
            let worst = mv_a
                .iter()
                .zip(&mv_b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0);
            assert!(worst <= 1, "step {step}: motion differs by {worst}/255");
        }
        was = form;
    }
    assert_eq!((flips, returns), (2, 1));

    // Tiers: Minimal is an impostor at 10 m; a Player never is.
    a.crowds
        .set_transform(
            a.r.scene_mut(),
            walker,
            at(0.0, 0.0, -10.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    a.crowds.set_tier(walker, CharacterTier::Minimal).unwrap();
    a.frame(std::slice::from_ref(&view));
    assert_eq!(a.crowds.form(walker), Some(CrowdForm::Impostor));
    a.crowds.set_tier(walker, CharacterTier::Player).unwrap();
    a.crowds
        .set_transform(
            a.r.scene_mut(),
            walker,
            at(0.0, 0.0, -150.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    a.frame(std::slice::from_ref(&view));
    assert_eq!(a.crowds.form(walker), Some(CrowdForm::Body));
    assert_eq!(a.crowds.tier(walker), Some(CharacterTier::Player));
}

/// Members in view at `distances` along -Z, spread across the view.
fn row_of(rig: &mut Rig, distances: &[f64]) -> Vec<CrowdId> {
    distances
        .iter()
        .enumerate()
        .map(|(k, z)| {
            let x = (k as f64 - distances.len() as f64 / 2.0) * z * 0.05;
            rig.spawn(at(x, 0.0, -z), Quat::IDENTITY)
        })
        .collect()
}

#[test]
fn the_cap_keeps_the_nearest_bodies() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    // CHAR-31: the one-frame switch this test measures.
    assert!(rig.set("r.char.crowd_switch_frames", SettingValue::Int(0)));
    let view = camera(96);
    // Two at 40 m: the lower id is nearer in the order.
    let distances = [75.0, 25.0, 40.0, 70.0, 40.0, 55.0, 30.0, 65.0, 50.0, 60.0];
    let members = row_of(&mut rig, &distances);
    // The two 40 m members mirror each other, so they are the same distance away.
    rig.crowds
        .set_transform(
            rig.r.scene_mut(),
            members[4],
            at(6.0, 0.0, -40.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(4)));
    for _ in 0..2 {
        rig.frame(std::slice::from_ref(&view));
    }
    let bodies: Vec<usize> = (0..members.len())
        .filter(|k| rig.crowds.form(members[*k]) == Some(CrowdForm::Body))
        .collect();
    // 25, 30 and both 40s, in that order.
    assert_eq!(bodies, vec![1, 2, 4, 6]);
    assert_eq!(
        rig.crowds.impostor_stats(),
        CrowdImpostorStats {
            impostors: 6,
            over_cap: 6,
            no_impostor: 0
        }
    );
    assert_eq!(rig.bodies(), 4);
    // Equal distance: the lower id wins the last place.
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(3)));
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.form(members[2]), Some(CrowdForm::Body));
    assert_eq!(rig.crowds.form(members[4]), Some(CrowdForm::Impostor));
    // A player stays a body however far, and takes a place under the cap first.
    rig.crowds
        .set_tier(members[0], CharacterTier::Player)
        .unwrap();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.form(members[0]), Some(CrowdForm::Body));
    assert_eq!(rig.crowds.form(members[6]), Some(CrowdForm::Body));
    assert_eq!(rig.crowds.form(members[2]), Some(CrowdForm::Impostor));
    rig.crowds
        .set_tier(members[0], CharacterTier::Active)
        .unwrap();
    // 0: every member an impostor; 2000: none.
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(0)));
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.impostor_stats().impostors, 10);
    assert_eq!(rig.bodies(), 0);
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(2000)));
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.impostor_stats().impostors, 0);
    assert_eq!(rig.bodies(), 10);
    for bad in [
        SettingValue::Int(-1),
        SettingValue::Int(2001),
        SettingValue::Float(4.0),
    ] {
        assert!(!rig.set("r.char.lod2_cap", bad));
    }
    assert_eq!(
        rig.counter(CharacterFeature::NAME, "crowd_impostors"),
        Some(0)
    );
    assert_eq!(
        rig.counter(CharacterFeature::NAME, "crowd_over_cap"),
        Some(0)
    );
    assert_eq!(
        rig.counter(CharacterFeature::NAME, "crowd_no_impostor"),
        Some(0)
    );
}

#[test]
fn members_without_an_impostor_stay_bodies() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let view = camera(96);
    let members = row_of(&mut rig, &[30.0, 40.0, 90.0, 120.0]);
    rig.crowds.set_impostor(rig.mesh, None).unwrap();
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(1)));
    for _ in 0..2 {
        rig.frame(std::slice::from_ref(&view));
    }
    assert!(members
        .iter()
        .all(|m| rig.crowds.form(*m) == Some(CrowdForm::Body)));
    // Two past 80 m and one past the cap.
    assert_eq!(rig.crowds.impostor_stats().no_impostor, 3);
    assert_eq!(rig.bodies(), 4);
    // With the impostor, then the impostor removed from the table: bodies again next frame.
    rig.crowds
        .set_impostor(rig.mesh, Some(rig.impostor))
        .unwrap();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.impostor_stats().impostors, 3);
    rig.impostors.remove(rig.impostor);
    rig.frame(std::slice::from_ref(&view));
    assert!(members
        .iter()
        .all(|m| rig.crowds.form(*m) == Some(CrowdForm::Body)));
    assert_eq!(
        rig.crowds.impostor_stats(),
        CrowdImpostorStats {
            impostors: 0,
            over_cap: 0,
            no_impostor: 3
        }
    );
    assert_eq!(rig.bodies(), 4);
    // Errors before a table and for an unknown mesh.
    let lone = Crowds::default();
    assert!(matches!(
        lone.set_impostor(CrowdMeshId(0), None),
        Err(CharacterError::NoImpostorTable)
    ));
    assert!(matches!(
        rig.crowds.set_impostor(CrowdMeshId(9), None),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    assert!(matches!(
        rig.crowds.set_tier(CrowdId(999), CharacterTier::Minimal),
        Err(CharacterError::UnknownCrowd(_))
    ));
}

#[test]
fn no_table_draws_as_char_07() {
    let (Some(mut with), Some(mut without)) = (rig(false), rig(false)) else {
        return;
    };
    let view = camera(96);
    let distances = [10.0, 30.0, 90.0, 150.0];
    let a = row_of(&mut with, &distances);
    row_of(&mut without, &distances);
    with.crowds.set_tier(a[0], CharacterTier::Minimal).unwrap();
    for _ in 0..2 {
        with.frame(std::slice::from_ref(&view));
        without.frame(std::slice::from_ref(&view));
    }
    assert!(a
        .iter()
        .all(|m| with.crowds.form(*m) == Some(CrowdForm::Body)));
    assert_eq!(with.crowds.stats(), without.crowds.stats());
    assert_eq!(with.crowds.batches(), without.crowds.batches());
    let stats: CrowdStats = with.crowds.stats();
    assert_eq!(stats.drawn + stats.culled, 4);
    let names: Vec<&str> = with
        .r
        .feature_counters(CharacterFeature::NAME)
        .into_iter()
        .map(|(k, _)| k)
        .filter(|k| k.starts_with("crowd_"))
        .collect();
    assert_eq!(
        names,
        [
            "crowd_members",
            "crowd_drawn",
            "crowd_batches",
            "crowd_unbaked"
        ]
    );
}

#[test]
fn impostor_groups_cast_no_shadow_and_go_on_destroy() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let view = camera(96);
    let members = row_of(&mut rig, &[90.0, 100.0]);
    // CHAR-25: members that do not cast.
    members
        .iter()
        .for_each(|m| rig.crowds.set_cast_shadow(*m, false).unwrap());
    let shadow = View::shadow(ViewId(1), at(0.0, 30.0, -95.0), 20.0, 60.0, 64)
        .looking_at(at(0.0, 0.0, -95.0));
    for _ in 0..3 {
        rig.frame(&[view.clone(), shadow.clone()]);
    }
    assert!(members
        .iter()
        .all(|m| rig.crowds.form(*m) == Some(CrowdForm::Impostor)));
    assert!(
        rig.counter(ImpostorFeature::NAME, "impostor.drawn")
            .unwrap_or(0)
            > 0
    );
    assert_eq!(
        rig.counter(ImpostorFeature::NAME, "impostor.shadow_drawn"),
        Some(0)
    );
    // The crowd's groups are in their own scope: scope 0's group of the same key stays.
    let scope = rig.impostors.scoped(CROWD_IMPOSTOR_SCOPE);
    assert_eq!(scope.group_count(), 1);
    rig.impostors
        .set_group(
            u64::from(rig.mesh.0),
            vec![ImpostorPlacement::new(rig.impostor, at(5.0, 0.0, -20.0))],
        )
        .unwrap();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.impostors.group_count(), 1);
    assert_eq!(scope.group_count(), 1);
    assert_eq!(rig.impostors.placement_count(), 3);
    // A second table takes the groups; the first keeps only its own.
    let second = Impostors::new();
    let again = second
        .register(bake(&tube(), &atlas(), atlas().clip(11), 0.25))
        .unwrap();
    rig.crowds.use_impostors(second.clone());
    rig.crowds.set_impostor(rig.mesh, Some(again)).unwrap();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(scope.group_count(), 0);
    assert_eq!(rig.impostors.placement_count(), 1);
    assert_eq!(second.scoped(CROWD_IMPOSTOR_SCOPE).placement_count(), 2);
    // Destroying the feature removes them.
    drop(rig.r);
    assert_eq!(second.scoped(CROWD_IMPOSTOR_SCOPE).group_count(), 0);
}

#[test]
fn a_p5_street_splits_by_the_table_and_the_cap() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    // A second mesh with its own impostor.
    let device = rig.r.device().clone();
    let atlas = rig.crowds.atlas(euc_char_render::CrowdAtlasId(0)).unwrap();
    let wide = {
        let mut m = tube();
        for p in &mut m.positions {
            p[0] *= 1.6;
        }
        m
    };
    let second = rig
        .crowds
        .add_mesh(
            &device,
            rig.r.scene_mut(),
            &wide,
            euc_char_render::CrowdAtlasId(0),
        )
        .unwrap();
    let wide_impostor = rig
        .impostors
        .register(bake(&wide, &atlas, rig.clip, 0.25))
        .unwrap();
    rig.crowds
        .set_impostor(second, Some(wide_impostor))
        .unwrap();
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(200)));
    let view = View::perspective(ViewId(0), at(0.0, 1.0, 0.0), FOV, 640, 360)
        .looking_at(at(0.0, 1.0, -10.0));
    let mut members = Vec::new();
    for k in 0..1000u32 {
        // Seeded spread from 5 to 200 m, inside the view's width.
        let h = (k.wrapping_mul(2_654_435_761) >> 8) as f64 / (1u32 << 24) as f64;
        let z = 5.0 + 195.0 * h;
        let x = ((k % 37) as f64 / 36.0 - 0.5) * z * 1.2;
        let mesh = if k % 2 == 0 { rig.mesh } else { second };
        let id = rig
            .crowds
            .spawn(
                rig.r.scene_mut(),
                CrowdDesc::new(mesh, rig.material, at(x, 0.0, -z)),
            )
            .unwrap();
        rig.crowds
            .set_frame(id, rig.clip, (k as f32 * 0.37).fract())
            .unwrap();
        if k % 10 == 0 {
            rig.crowds.set_tier(id, CharacterTier::Minimal).unwrap();
        }
        members.push(id);
    }
    rig.frame(std::slice::from_ref(&view));
    let started = std::time::Instant::now();
    rig.frame(std::slice::from_ref(&view));
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let stats = rig.crowds.stats();
    let split = rig.crowds.impostor_stats();
    println!("P5 street on this adapter: {ms:.1} ms a frame; {stats:?}; {split:?}");
    assert!(stats.drawn <= 200, "{stats:?}");
    assert_eq!(stats.members, 1000);
    assert_eq!(stats.drawn + stats.culled + split.impostors, 1000);
    let distance = |id| rig.distance(id);
    let nearest_over = members
        .iter()
        .filter(|m| {
            rig.crowds.form(**m) == Some(CrowdForm::Impostor)
                && rig.crowds.tier(**m) == Some(CharacterTier::Active)
                && distance(**m) < 80.0
        })
        .map(|m| distance(*m))
        .fold(f32::INFINITY, f32::min);
    for m in &members {
        let (form, tier, d) = (
            rig.crowds.form(*m).unwrap(),
            rig.crowds.tier(*m).unwrap(),
            distance(*m),
        );
        if d >= 80.0 || tier == CharacterTier::Minimal {
            assert_eq!(form, CrowdForm::Impostor, "{m:?} at {d} m");
        }
        if form == CrowdForm::Body && tier == CharacterTier::Active {
            assert!(
                d <= nearest_over,
                "a body at {d} m beyond an over-cap impostor at {nearest_over} m"
            );
        }
    }
    assert!(split.over_cap > 0, "{split:?}");
    assert_eq!(split.no_impostor, 0);
    let counter = |name| rig.counter(CharacterFeature::NAME, name).unwrap();
    assert_eq!(counter("crowd_impostors"), u64::from(split.impostors));
    assert_eq!(counter("crowd_over_cap"), u64::from(split.over_cap));
    assert_eq!(counter("crowd_drawn"), u64::from(stats.drawn));
    assert_eq!(
        rig.impostors.scoped(CROWD_IMPOSTOR_SCOPE).placement_count(),
        split.impostors as usize
    );
}
