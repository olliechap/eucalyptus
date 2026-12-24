//! The crowd switch fade (CHAR-31) on whatever adapter is present (lavapipe here): a crowd member
//! that `r.char.lod2_cap` turns, or whose tier makes it an impostor where its distance would not,
//! dissolves between its body and its impostor over `r.char.crowd_switch_frames` decisions with
//! CHAR-28's screen door, and an incoming body waits as its impostor until an outgoing one has
//! faded, so bodies in view never exceed the cap. Each GPU test returns early with no adapter.
//! Generated data only: CHAR-28's bent tube, an atlas built from joint transforms, ids from
//! counters. The impostor column is at 6 m (CHAR-28's rig) except on the street walk (80 m).

use euc_char_render::{
    crowd_posed_mesh, AnimTexture, CharacterFeature, CharacterLodChain, CharacterTier, Characters,
    CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm, CrowdFrame, CrowdId, CrowdMeshId,
    CrowdSwitchStats, Crowds, SkinProfile, CROWD_GROUP_FADE_SHIFT, CROWD_IMPOSTOR_SCOPE,
};
use euc_ecs::{World, WorldDesc};
use euc_geometry::{ImpostorFeature, ImpostorRange, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

/// The LOD table's reference field of view, so a screen-size distance is the distance.
const FOV: f32 = 60.0 * std::f32::consts::PI / 180.0;
const ALBEDO: [f32; 3] = [0.6, 0.5, 0.4];
/// The impostor column these tests use (`r.char.lod_distances_m` "1, 2, 6"), and the default
/// band of 10% past it.
const COLUMN: f32 = 6.0;
const PHASE: f32 = 0.25;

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

/// The impostor of `mesh` posed at `clip` and `PHASE`, in the member's material.
fn bake(mesh: &MeshData, atlas: &AnimTexture, clip: Option<CrowdClip>) -> Impostor {
    let posed = crowd_posed_mesh(mesh, atlas, clip, PHASE).unwrap();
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
    characters: Characters,
    impostors: Impostors,
    material: MaterialId,
    mesh: CrowdMeshId,
    /// A second crowd mesh: the tube again, with the same impostor.
    mesh2: CrowdMeshId,
    clip: Option<CrowdClip>,
}

/// A renderer with the character feature and geometry's impostor feature on one table, one
/// crowd mesh (the tube) with its impostor baked at `PHASE`, and the impostor column at
/// `COLUMN`.
fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let characters = feature.characters();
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
    let impostor = impostors.register(bake(&tube, &atlas, clip)).unwrap();
    let atlas_id = crowds.add_atlas(&device, atlas).unwrap();
    let mesh = crowds
        .add_mesh(&device, r.scene_mut(), &tube, atlas_id)
        .unwrap();
    let mesh2 = crowds
        .add_mesh(&device, r.scene_mut(), &tube, atlas_id)
        .unwrap();
    crowds.use_impostors(impostors.clone());
    crowds.set_impostor(mesh, Some(impostor)).unwrap();
    crowds.set_impostor(mesh2, Some(impostor)).unwrap();
    let rig = Rig {
        r,
        crowds,
        characters,
        impostors,
        material,
        mesh,
        mesh2,
        clip,
    };
    rig.column(COLUMN);
    Some(rig)
}

impl Rig {
    fn column(&self, column: f32) {
        self.characters.set_lod_chain(CharacterLodChain {
            distances_m: [1.0, 2.0, column],
            ..CharacterLodChain::default()
        });
    }

    fn spawn(&mut self, position: WorldPos, tier: CharacterTier) -> CrowdId {
        self.spawn_of(self.mesh, position, tier)
    }

    fn spawn_of(&mut self, mesh: CrowdMeshId, position: WorldPos, tier: CharacterTier) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc::new(mesh, self.material, position),
            )
            .unwrap();
        self.crowds.set_frame(id, self.clip, PHASE).unwrap();
        self.crowds.set_tier(id, tier).unwrap();
        id
    }

    fn place(&mut self, id: CrowdId, position: WorldPos) {
        self.crowds
            .set_transform(self.r.scene_mut(), id, position, Quat::IDENTITY, Vec3::ONE)
            .unwrap();
    }

    /// The screen-size distance of a member from the camera at the origin, 1 m up.
    fn distance(&self, id: CrowdId) -> f32 {
        let (c, _) = self.crowds.bounds(self.r.scene(), id).unwrap();
        let camera = at(0.0, 1.0, 0.0).relative_to(self.r.scene().origin());
        (c - camera).length()
    }

    /// Places `id` straight ahead at screen-size distance `d`; returns the depth it stands at.
    fn place_at(&mut self, id: CrowdId, x: f64, d: f32) -> f64 {
        let mut z = f64::from(d);
        for _ in 0..4 {
            self.place(id, at(x, 0.0, -z));
            z += f64::from(d - self.distance(id));
        }
        self.place(id, at(x, 0.0, -z));
        z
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

    /// The renderer's view `id`'s capture after the last frame, as depth.
    fn depth(&self, id: ViewId) -> Vec<f32> {
        self.r
            .capture(id)
            .unwrap()
            .to_f32()
            .unwrap()
            .iter()
            .map(|t| t[0])
            .collect()
    }

    fn set(&mut self, key: &str, value: SettingValue) -> bool {
        // `apply_settings` also re-reads the renderer's own keys; every capture here sets its
        // debug view, so resetting them to defaults changes nothing.
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        used.iter().any(|k| k == key)
    }

    /// Bodies drawn last frame.
    fn bodies(&self) -> u32 {
        self.crowds.batches().iter().map(|b| b.instances).sum()
    }

    /// The impostor's share of a member's pixels in sixteenths: 0 as a body, its band share
    /// while drawn as both forms, 16 as its impostor alone.
    fn share(&self, id: CrowdId) -> u32 {
        match (
            self.crowds.form(id).unwrap(),
            self.crowds.band_share(id).unwrap(),
        ) {
            (CrowdForm::Body, _) => 0,
            (CrowdForm::Impostor, 0) => 16,
            (CrowdForm::Impostor, s) => s,
        }
    }

    fn switch(&mut self, frames: i64) {
        assert!(self.set("r.char.crowd_switch_frames", SettingValue::Int(frames)));
    }

    /// A frame of the ECS world `world` seen by `view`.
    fn ecs_frame(&mut self, world: &World, view: &View) {
        self.r.extract(world);
        self.frame(std::slice::from_ref(view));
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

    fn impostor_counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(ImpostorFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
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

/// Pixels the fading member shows that neither twin covers, and pixels both twins cover that it
/// does not.
fn holes_and_extras(f: &[bool], b: &[bool], i: &[bool]) -> (usize, usize) {
    let holes = (0..f.len()).filter(|&k| b[k] && i[k] && !f[k]).count();
    let extras = (0..f.len()).filter(|&k| f[k] && !b[k] && !i[k]).count();
    (holes, extras)
}

/// Three rigs in lockstep: B, the body (a `Player`); I, the impostor (a `Minimal`); F, the
/// fading member (`Active`). The same transform, clip, phase and heading in each.
fn twins() -> Option<[(Rig, CrowdId); 3]> {
    let (Some(mut b), Some(mut i), Some(mut f)) = (rig(), rig(), rig()) else {
        return None;
    };
    let bid = b.spawn(at(0.0, 0.0, -5.0), CharacterTier::Player);
    let iid = i.spawn(at(0.0, 0.0, -5.0), CharacterTier::Minimal);
    let fid = f.spawn(at(0.0, 0.0, -5.0), CharacterTier::Active);
    Some([(b, bid), (i, iid), (f, fid)])
}

/// Places `id` in each twin rig where it stands in `f` (depth `z`, across `x`).
fn mirror(rigs: &mut [(&mut Rig, CrowdId)], x: f64, z: f64) {
    for (rig, id) in rigs {
        rig.place(*id, at(x, 0.0, -z));
    }
}

#[test]
fn a_member_the_cap_turns_fades_out_then_the_newcomer_fades_in() {
    let (Some(mut b), Some(mut i), Some(mut f)) = (rig(), rig(), rig()) else {
        return;
    };
    let view = camera(128);
    let far = at(0.0, 0.0, 100.0);
    // I (the incumbent) on the left, N (the newcomer) on the right; players in B, minimal in I.
    let (bi, bn) = (
        b.spawn(far, CharacterTier::Player),
        b.spawn(far, CharacterTier::Player),
    );
    let (ii, in_) = (
        i.spawn(far, CharacterTier::Minimal),
        i.spawn(far, CharacterTier::Minimal),
    );
    let (fi, fn_) = (
        f.spawn(far, CharacterTier::Active),
        f.spawn(far, CharacterTier::Active),
    );
    let background = f.capture(&view, DebugView::Albedo);
    assert!(f.set("r.char.lod2_cap", SettingValue::Int(1)));
    let zi = f.place_at(fi, -0.6, 3.0);
    let zn = f.place_at(fn_, 0.6, 5.0);
    mirror(&mut [(&mut b, bi), (&mut i, ii)], -0.6, zi);
    mirror(&mut [(&mut b, bn), (&mut i, in_)], 0.6, zn);
    for _ in 0..3 {
        f.frame(std::slice::from_ref(&view));
    }
    assert_eq!((f.share(fi), f.share(fn_)), (0, 16));
    // N moves to 2 m: more than the margin nearer than I.
    let zn = f.place_at(fn_, 0.6, 2.0);
    mirror(&mut [(&mut b, bn), (&mut i, in_)], 0.6, zn);
    b.frame(std::slice::from_ref(&view));
    i.frame(std::slice::from_ref(&view));
    let bm = covered(&b.capture(&view, DebugView::Albedo), &background);
    let im = covered(&i.capture(&view, DebugView::Albedo), &background);
    let mut seen = Vec::new();
    for k in 1..=31u32 {
        // One capture is one decision.
        let fm = covered(&f.capture(&view, DebugView::Albedo), &background);
        let (si, sn) = (f.share(fi), f.share(fn_));
        seen.push((si, sn));
        let want_i = k.min(16);
        let want_n = if k <= 15 { 16 } else { 31 - k };
        assert_eq!((si, sn), (want_i, want_n), "decision {k}");
        assert!(f.bodies() <= 1, "decision {k}: {} bodies", f.bodies());
        assert_eq!(holes_and_extras(&fm, &bm, &im), (0, 0), "decision {k}");
        let waiting = u32::from(k <= 15);
        assert_eq!(f.crowds.switch_stats().waiting, waiting, "decision {k}");
        assert_eq!(f.crowds.impostor_stats().over_cap, 1, "decision {k}");
        if (1..=15).contains(&k) {
            assert_eq!(f.crowds.form(fi), Some(CrowdForm::Impostor));
            assert_eq!(f.crowds.switch_share(fi), Some(k));
        }
    }
    println!("cap swap shares (I, N) by decision: {seen:?}");

    // At 0 the same move is CHAR-28's, in one frame.
    let Some(mut h) = rig() else {
        return;
    };
    h.switch(0);
    assert!(h.set("r.char.lod2_cap", SettingValue::Int(1)));
    let (hi, hn) = (
        h.spawn(far, CharacterTier::Active),
        h.spawn(far, CharacterTier::Active),
    );
    h.place_at(hi, -0.6, 3.0);
    h.place_at(hn, 0.6, 5.0);
    for _ in 0..3 {
        h.frame(std::slice::from_ref(&view));
    }
    h.place_at(hn, 0.6, 2.0);
    h.frame(std::slice::from_ref(&view));
    assert_eq!((h.share(hi), h.share(hn)), (16, 0));
    assert_eq!(h.crowds.switch_stats(), CrowdSwitchStats::default());
}

/// Turns `id` to `tier` and returns its share on each of the next `n` decisions, checking
/// holes and extras against the twins' coverage on each.
fn tier_run(
    f: &mut Rig,
    id: CrowdId,
    tier: CharacterTier,
    n: usize,
    twins: Option<(&[bool], &[bool], &[u8])>,
) -> Vec<u32> {
    f.crowds.set_tier(id, tier).unwrap();
    let view = camera(128);
    (0..n)
        .map(|k| {
            if let Some((bm, im, background)) = twins {
                let fm = covered(&f.capture(&view, DebugView::Albedo), background);
                assert_eq!(
                    holes_and_extras(&fm, bm, im),
                    (0, 0),
                    "{tier:?}, decision {k}"
                );
            } else {
                f.frame(std::slice::from_ref(&view));
            }
            let share = f.share(id);
            let form = f.crowds.form(id).unwrap();
            assert_eq!(
                form == CrowdForm::Body,
                share == 0,
                "{tier:?}, decision {k}"
            );
            share
        })
        .collect()
}

#[test]
fn a_member_made_minimal_fades_out_and_back_in() {
    let Some([(mut b, bid), (mut i, iid), (mut f, fid)]) = twins() else {
        return;
    };
    let view = camera(128);
    for (rig, id) in [(&mut b, bid), (&mut i, iid), (&mut f, fid)] {
        rig.place(id, at(0.0, 0.0, 100.0));
    }
    let background = f.capture(&view, DebugView::Albedo);
    let z = f.place_at(fid, 0.0, 4.0);
    mirror(&mut [(&mut b, bid), (&mut i, iid)], 0.0, z);
    for _ in 0..2 {
        f.frame(std::slice::from_ref(&view));
    }
    b.frame(std::slice::from_ref(&view));
    i.frame(std::slice::from_ref(&view));
    let bm = covered(&b.capture(&view, DebugView::Albedo), &background);
    let im = covered(&i.capture(&view, DebugView::Albedo), &background);
    let twins = Some((&bm[..], &im[..], &background[..]));
    let out = tier_run(&mut f, fid, CharacterTier::Minimal, 18, twins);
    let want: Vec<u32> = (1..=18).map(|k: u32| k.min(16)).collect();
    assert_eq!(out, want);
    let back = tier_run(&mut f, fid, CharacterTier::Active, 18, twins);
    let want: Vec<u32> = (1..=18).map(|k: u32| 16u32.saturating_sub(k)).collect();
    assert_eq!(back, want);
    // Four frames.
    f.switch(4);
    assert_eq!(
        tier_run(&mut f, fid, CharacterTier::Minimal, 5, twins),
        [4, 8, 12, 16, 16]
    );
    assert_eq!(
        tier_run(&mut f, fid, CharacterTier::Active, 5, twins),
        [12, 8, 4, 0, 0]
    );
    f.switch(16);
    // Reduced turns as Active does.
    tier_run(&mut f, fid, CharacterTier::Reduced, 2, None);
    assert_eq!(f.share(fid), 0);
    let out = tier_run(&mut f, fid, CharacterTier::Minimal, 17, twins);
    assert_eq!(out, (1..=17).map(|k: u32| k.min(16)).collect::<Vec<_>>());
    // Past the band its distance already makes it an impostor: no fade either way.
    f.place_at(fid, 0.0, 7.0);
    assert_eq!(
        tier_run(&mut f, fid, CharacterTier::Reduced, 3, None),
        [16, 16, 16]
    );
    assert_eq!(
        tier_run(&mut f, fid, CharacterTier::Minimal, 3, None),
        [16, 16, 16]
    );
    assert_eq!(f.crowds.switch_stats().switching, 0);
}

/// The member stands at 4 m while its tier goes Active, Minimal, Active, 20 frames each; returns
/// the most pixels lost from one frame to the next and |B △ I|.
fn tier_walk(frames: i64) -> Option<(usize, usize)> {
    let [(mut b, bid), (mut i, iid), (mut f, fid)] = twins()?;
    const SIZE: u32 = 384;
    let view = camera(SIZE);
    for (rig, id) in [(&mut b, bid), (&mut i, iid), (&mut f, fid)] {
        rig.place(id, at(0.0, 0.0, 100.0));
    }
    let background = f.capture(&view, DebugView::Albedo);
    f.switch(frames);
    let z = f.place_at(fid, 0.0, 4.0);
    mirror(&mut [(&mut b, bid), (&mut i, iid)], 0.0, z);
    b.frame(std::slice::from_ref(&view));
    i.frame(std::slice::from_ref(&view));
    let bm = covered(&b.capture(&view, DebugView::Albedo), &background);
    let im = covered(&i.capture(&view, DebugView::Albedo), &background);
    let n = (0..bm.len()).filter(|&k| bm[k] != im[k]).count();
    assert!(
        n >= 24,
        "the twins differ by {n} pixels: too few to see a pop"
    );
    let (mut last, mut worst) = (None::<Vec<bool>>, 0usize);
    for tier in [
        CharacterTier::Active,
        CharacterTier::Minimal,
        CharacterTier::Active,
    ] {
        f.crowds.set_tier(fid, tier).unwrap();
        for _ in 0..20 {
            let fm = covered(&f.capture(&view, DebugView::Albedo), &background);
            assert_eq!(holes_and_extras(&fm, &bm, &im), (0, 0), "{tier:?}");
            if let Some(last) = &last {
                let lost = (0..fm.len()).filter(|&k| last[k] && !fm[k]).count();
                worst = worst.max(lost);
            }
            last = Some(fm);
        }
    }
    Some((worst, n))
}

#[test]
fn the_switch_loses_at_most_a_share_a_frame() {
    let Some((worst, n)) = tier_walk(16) else {
        return;
    };
    let (hard, _) = tier_walk(0).unwrap();
    println!(
        "|B △ I| {n}: most pixels lost in a frame {worst} with the switch fade, {hard} without"
    );
    assert!(worst <= n.div_ceil(8).max(4), "lost {worst} of {n}");
    assert!(
        hard >= n.div_ceil(2),
        "the hard switch lost only {hard} of {n}"
    );
}

#[test]
fn a_switching_member_casts_its_body_whole() {
    let (Some(mut b), Some(mut f)) = (rig(), rig()) else {
        return;
    };
    let view = camera(64);
    let bid = b.spawn(at(0.0, 0.0, -5.0), CharacterTier::Player);
    let fid = f.spawn(at(0.0, 0.0, -5.0), CharacterTier::Active);
    let z = f.place_at(fid, 0.0, 4.0);
    b.place(bid, at(0.0, 0.0, -z));
    // Looking -Z at the member from 5 m in front of it.
    let shadow = View::shadow(ViewId(1), at(0.0, 1.0, 5.0 - z), 3.0, 10.0, 128);
    let views = [view.clone(), shadow];
    for _ in 0..2 {
        f.frame(&views);
        b.frame(&views);
    }
    f.crowds.set_tier(fid, CharacterTier::Minimal).unwrap();
    for _ in 0..7 {
        f.frame(&views);
    }
    let before = f.impostor_counter("impostor.shadow_drawn");
    f.frame(&views);
    b.frame(&views);
    assert_eq!(f.share(fid), 8);
    assert_eq!(f.crowds.switch_stats().switching, 1);
    assert_eq!(f.crowds.band_stats().fading, 1);
    assert_eq!(f.crowds.shadow_stats().casting, 1);
    assert_eq!(f.crowds.shadow_stats().shadow_drawn, 1);
    assert_eq!(f.impostor_counter("impostor.shadow_drawn"), before);
    let (fd, bd) = (f.depth(ViewId(1)), b.depth(ViewId(1)));
    assert!(
        bd.iter().filter(|d| **d > 0.0).count() > 100,
        "the body casts"
    );
    assert_eq!(fd, bd, "the switch does not reach the shadow");
    // The one group is its share's, casting nothing.
    let scope = f.impostors.scoped(CROWD_IMPOSTOR_SCOPE);
    let range = ImpostorRange {
        min_distance: 0.0,
        max_distance: 0.0,
        shadows: false,
    };
    let key = u64::from(f.mesh.0);
    assert!(scope
        .set_range(key | 8 << CROWD_GROUP_FADE_SHIFT, range)
        .is_ok());
    assert!(scope.set_range(key, range).is_err());
    assert_eq!(scope.group_count(), 1);
    // At 16 its impostor casts through its casting group, and no body does.
    for _ in 0..8 {
        f.frame(&views);
    }
    assert_eq!(f.share(fid), 16);
    let before = f.impostor_counter("impostor.shadow_drawn");
    f.frame(&views);
    assert!(f.impostor_counter("impostor.shadow_drawn") > before);
    assert_eq!(f.crowds.shadow_stats().casting, 0);
    assert_eq!(f.crowds.shadow_stats().shadow_drawn, 0);
}

#[test]
fn players_new_and_unseen_members_switch_at_once() {
    let Some(mut r) = rig() else {
        return;
    };
    let view = camera(96);
    let frame = |r: &mut Rig| r.frame(std::slice::from_ref(&view));
    assert!(r.set("r.char.lod2_cap", SettingValue::Int(1)));
    let a = r.spawn(at(-0.6, 0.0, -3.0), CharacterTier::Active);
    let p = r.spawn(at(0.6, 0.0, -5.0), CharacterTier::Active);
    for _ in 0..3 {
        frame(&mut r);
    }
    assert_eq!((r.share(a), r.share(p)), (0, 16));
    // A fading out, then P made a player: P's body at once, A's out-fade cut.
    r.crowds.set_tier(a, CharacterTier::Minimal).unwrap();
    for _ in 0..4 {
        frame(&mut r);
    }
    assert_eq!(r.share(a), 4);
    r.crowds.set_tier(p, CharacterTier::Player).unwrap();
    frame(&mut r);
    assert_eq!((r.share(a), r.share(p)), (16, 0));
    assert_eq!(r.crowds.switch_stats().cut, 1);
    assert_eq!(r.bodies(), 1);
    // Spawned past the cap: its impostor alone on its first decision.
    let late = r.spawn(at(0.0, 0.0, -4.0), CharacterTier::Active);
    frame(&mut r);
    assert_eq!(r.share(late), 16);
    assert_eq!(r.bodies(), 1);
    // Out of every kept frustum: a tier change switches at once.
    assert!(r.set("r.char.lod2_cap", SettingValue::Int(400)));
    let behind = r.spawn(at(0.0, 0.0, 5.0), CharacterTier::Active);
    for _ in 0..2 {
        frame(&mut r);
    }
    assert_eq!(r.share(behind), 0);
    r.crowds.set_tier(behind, CharacterTier::Minimal).unwrap();
    frame(&mut r);
    assert_eq!(r.share(behind), 16);

    // A lowered cap cuts the farthest out-fades first, and bodies never exceed it.
    let Some(mut c) = rig() else {
        return;
    };
    let ids: Vec<CrowdId> = [2.0, 3.0, 4.0]
        .iter()
        .enumerate()
        .map(|(k, d)| c.spawn(at(0.6 * k as f64 - 0.6, 0.0, -d), CharacterTier::Active))
        .collect();
    for _ in 0..3 {
        frame(&mut c);
    }
    assert_eq!(c.bodies(), 3);
    assert!(c.set("r.char.lod2_cap", SettingValue::Int(2)));
    frame(&mut c);
    let shares: Vec<u32> = ids.iter().map(|id| c.share(*id)).collect();
    assert_eq!(shares, [0, 0, 16]);
    assert_eq!(c.crowds.switch_stats().cut, 1);
    assert_eq!(c.bodies(), 2);
    assert!(c.set("r.char.lod2_cap", SettingValue::Int(1)));
    frame(&mut c);
    let shares: Vec<u32> = ids.iter().map(|id| c.share(*id)).collect();
    assert_eq!(shares, [0, 16, 16]);
    assert_eq!(c.bodies(), 1);

    // No kept view yet: every member is a body, and the first decision switches at once.
    let Some(mut n) = rig() else {
        return;
    };
    let m = n.spawn(at(0.0, 0.0, -3.0), CharacterTier::Minimal);
    frame(&mut n);
    assert_eq!(n.share(m), 0);
    frame(&mut n);
    assert_eq!(n.share(m), 16);
}

#[test]
fn switch_counters_appear_once_a_member_switches() {
    let Some(mut d) = rig() else {
        return;
    };
    let view = camera(64);
    let id = d.spawn(at(0.0, 0.0, -3.0), CharacterTier::Active);
    for _ in 0..2 {
        d.frame(std::slice::from_ref(&view));
    }
    let before = [
        "crowd_members",
        "crowd_drawn",
        "crowd_batches",
        "crowd_unbaked",
        "crowd_impostors",
        "crowd_over_cap",
        "crowd_no_impostor",
    ];
    assert_eq!(d.crowd_counter_names(), before);
    d.crowds.set_tier(id, CharacterTier::Minimal).unwrap();
    d.frame(std::slice::from_ref(&view));
    assert_eq!(d.counter("crowd_switching"), Some(1));
    assert_eq!(d.counter("crowd_switch_waiting"), Some(0));
    assert_eq!(d.counter("crowd_switch_cut"), Some(0));
    for _ in 0..20 {
        d.frame(std::slice::from_ref(&view));
    }
    assert_eq!(d.counter("crowd_switching"), Some(0));
    assert_eq!(d.counter("crowd_switch_waiting"), Some(0));
    assert_eq!(d.counter("crowd_switch_cut"), Some(0));
    // The setting's range.
    for ok in [0, 60] {
        assert!(d.set("r.char.crowd_switch_frames", SettingValue::Int(ok)));
    }
    for bad in [
        SettingValue::Int(-1),
        SettingValue::Int(61),
        SettingValue::Float(16.0),
    ] {
        assert!(!d.set("r.char.crowd_switch_frames", bad));
    }
}

#[test]
fn a_tier_component_change_fades_the_crowd_body() {
    let Some(mut rig) = rig() else {
        return;
    };
    let view = camera(64);
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    world
        .insert(e, CrowdCharacter::new(rig.mesh, rig.material))
        .unwrap();
    world
        .insert(
            e,
            WorldTransform {
                position: at(0.0, 0.0, -4.0),
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    world
        .insert(
            e,
            CrowdFrame {
                clip_key: 11,
                phase: PHASE,
                facing: 0.0,
                fade: None,
            },
        )
        .unwrap();
    world.insert(e, CharacterTier::Active).unwrap();
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let id = CrowdId(0);
    assert_eq!(rig.share(id), 0);
    *world.get_mut::<CharacterTier>(e).unwrap() = CharacterTier::Minimal;
    let mut out = Vec::new();
    for _ in 0..20 {
        rig.ecs_frame(&world, &view);
        out.push(rig.share(id));
    }
    assert_eq!(out, (1..=20).map(|k: u32| k.min(16)).collect::<Vec<_>>());
    *world.get_mut::<CharacterTier>(e).unwrap() = CharacterTier::Active;
    let mut back = Vec::new();
    for _ in 0..20 {
        rig.ecs_frame(&world, &view);
        back.push(rig.share(id));
    }
    assert_eq!(
        back,
        (1..=20)
            .map(|k: u32| 16u32.saturating_sub(k))
            .collect::<Vec<_>>()
    );
}

/// A 320 × 180 view at `t` frames into the walk: 0.5 m a frame down -Z, 1 m up.
fn street_camera(t: u32) -> View {
    let z = -0.5 * f64::from(t);
    View::perspective(ViewId(0), at(0.0, 1.0, z), FOV, 320, 180).looking_at(at(0.0, 1.0, z - 10.0))
}

/// True when the point at `(x, z)` is well inside the street camera at `t`: in front by more
/// than 3 m and within 40° of its axis (the view's half width is about 46°).
fn well_inside(x: f64, z: f64, t: u32) -> bool {
    let ahead = -0.5 * f64::from(t) - z;
    ahead > 3.0 && x.abs() < ahead * 40f64.to_radians().tan()
}

/// 1,000 members of two meshes on a street, 10% Minimal and 20% Reduced, under a cap of 200,
/// while the camera walks 45 m and 20 members toggle Active and Minimal every 10 frames.
/// Returns the most a member well inside the view on consecutive frames changed its share, and
/// whether any frame switched on a timer and kept a member waiting.
fn street_walk(frames: i64) -> Option<(u32, bool, bool)> {
    let mut rig = rig()?;
    rig.column(80.0);
    rig.switch(frames);
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(200)));
    let mut seed = 0x2545_f491_u64;
    let mut next = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut members = Vec::new();
    for k in 0..1000 {
        let d = 5.0 + 195.0 * next();
        let a = (next() * 2.0 - 1.0) * 25f64.to_radians();
        let (x, z) = (d * a.sin(), -d * a.cos());
        let tier = match k % 10 {
            0 => CharacterTier::Minimal,
            1 | 2 => CharacterTier::Reduced,
            _ => CharacterTier::Active,
        };
        let mesh = if k % 2 == 0 { rig.mesh } else { rig.mesh2 };
        let id = rig.spawn_of(mesh, at(x, 0.0, z), tier);
        members.push((id, x, z, tier));
    }
    let toggles: Vec<usize> = (0..members.len())
        .filter(|k| members[*k].3 != CharacterTier::Reduced)
        .collect();
    #[allow(clippy::disallowed_methods)]
    let started = std::time::Instant::now();
    rig.frame(std::slice::from_ref(&street_camera(0)));
    rig.frame(std::slice::from_ref(&street_camera(0)));
    let mut last: Vec<u32> = members.iter().map(|m| rig.share(m.0)).collect();
    let (mut worst, mut switched, mut waited, mut most) = (0u32, false, false, 0u32);
    for t in 1..=90u32 {
        if t % 10 == 0 {
            for n in 0..20 {
                let k = toggles[(t as usize / 10 * 20 + n) % toggles.len()];
                let m = &mut members[k];
                m.3 = if m.3 == CharacterTier::Active {
                    CharacterTier::Minimal
                } else {
                    CharacterTier::Active
                };
                rig.crowds.set_tier(m.0, m.3).unwrap();
            }
        }
        rig.frame(std::slice::from_ref(&street_camera(t)));
        let drawn = rig.crowds.stats().drawn;
        most = most.max(drawn);
        assert!(drawn <= 200, "frame {t}: {drawn} bodies");
        let switches = rig.crowds.switch_stats();
        assert_eq!(switches.cut, 0, "frame {t}");
        switched |= switches.switching > 0;
        waited |= switches.waiting > 0;
        // The decision reads the view the frame before kept, so a member counts when it is
        // well inside the last three cameras.
        for (k, m) in members.iter().enumerate() {
            let share = rig.share(m.0);
            let inside = t >= 2 && (t - 2..=t).all(|c| well_inside(m.1, m.2, c));
            if inside {
                worst = worst.max(share.abs_diff(last[k]));
            }
            last[k] = share;
        }
    }
    println!(
        "street walk at {frames} frames: most bodies {most}, largest share step {worst}, switching seen {switched}, waiting seen {waited}, in {:.1} s",
        started.elapsed().as_secs_f32()
    );
    Some((worst, switched, waited))
}

#[test]
fn a_p5_street_walk_keeps_the_cap_on_every_frame() {
    let Some((worst, switched, waited)) = street_walk(16) else {
        return;
    };
    assert!(worst <= 1, "a member stepped {worst} sixteenths in a frame");
    assert!(switched && waited);
    let (hard, _, _) = street_walk(0).unwrap();
    assert!(hard > 1, "the hard switch never stepped more than {hard}");
}
