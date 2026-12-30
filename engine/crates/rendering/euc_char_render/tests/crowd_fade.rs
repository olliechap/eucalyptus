//! The crowd cross-fade and cap margin (CHAR-28) on whatever adapter is present (lavapipe here):
//! inside a band past the impostor distance a crowd member is drawn as both its body and its
//! impostor, split pixel by pixel by the renderer's screen door so each keeps what the other
//! drops, and casts as its body; a body keeps its place under `r.char.lod2_cap` until a member
//! nearer by the margin needs it. Each GPU test returns early with no adapter. Generated data
//! only: a bent tube, an atlas built from joint transforms, ids from counters.

use euc_char_render::{
    crowd_posed_mesh, AnimTexture, CharacterFeature, CharacterLodChain, CharacterTier, Characters,
    CrowdClip, CrowdDesc, CrowdForm, CrowdId, CrowdMeshId, Crowds, SkinProfile,
    CROWD_GROUP_FADE_SHIFT, CROWD_IMPOSTOR_SCOPE,
};
use euc_geometry::{band_share, ImpostorFeature, ImpostorRange, Impostors};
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
    crowds.use_impostors(impostors.clone());
    crowds.set_impostor(mesh, Some(impostor)).unwrap();
    let rig = Rig {
        r,
        crowds,
        characters,
        impostors,
        material,
        mesh,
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
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc::new(self.mesh, self.material, position),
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

    /// Bodies of the tube mesh drawn last frame.
    fn bodies(&self) -> u32 {
        self.crowds
            .batches()
            .iter()
            .filter(|b| b.mesh == self.mesh)
            .map(|b| b.instances)
            .sum()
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

/// The impostor's share the band gives a member at screen-size distance `d` with the column at
/// `column` and the default band, as the crowd computes it.
fn expected_share(d: f32, column: f32, pct: u32, slot: u32) -> u32 {
    if d < column {
        return 0;
    }
    band_share(d - column, column * pct as f32 / 100.0, slot)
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

#[test]
fn a_member_walking_through_the_band_keeps_its_pixels() {
    let Some([(mut b, bid), (mut i, iid), (mut f, fid)]) = twins() else {
        return;
    };
    const SIZE: u32 = 256;
    let view = camera(SIZE);
    // The empty scenes, before anything is drawn there.
    for (rig, id) in [(&mut b, bid), (&mut i, iid), (&mut f, fid)] {
        rig.place(id, at(0.0, 0.0, 100.0));
    }
    let background = f.capture(&view, DebugView::Albedo);
    let no_ids = f.capture(&view, DebugView::InstanceIds);
    let slot = f.r.scene().slot(f.crowds.instance(fid).unwrap()).unwrap();
    // Half a centimetre off the distances where the share changes: on one of them the rounding of
    // the crowd's screen distance decides, and an optimised build rounds another way.
    let steps: Vec<f32> = (0..=70)
        .chain((0..70).rev())
        .map(|k| 5.605 + 0.02 * k as f32)
        .collect();
    let (mut last_share, mut last_form, mut flips) = (None::<u32>, None::<CrowdForm>, 0);
    let (mut worst_split, mut printed) = (0.0f32, false);
    for d in steps {
        let z = f.place_at(fid, 0.0, d);
        b.place(bid, at(0.0, 0.0, -z));
        i.place(iid, at(0.0, 0.0, -z));
        let fa = f.capture(&view, DebugView::Albedo);
        let fi = f.capture(&view, DebugView::InstanceIds);
        let ba = b.capture(&view, DebugView::Albedo);
        let ia = i.capture(&view, DebugView::Albedo);
        let (fm, bm, im) = (
            covered(&fa, &background),
            covered(&ba, &background),
            covered(&ia, &background),
        );
        let body = covered(&fi, &no_ids);
        let (holes, extras) = holes_and_extras(&fm, &bm, &im);
        assert_eq!((holes, extras), (0, 0), "holes and extras at {d}");
        let dist = f.distance(fid);
        let form = f.crowds.form(fid).unwrap();
        let share = f.crowds.band_share(fid).unwrap();
        assert_eq!(
            share,
            expected_share(dist, COLUMN, 10, slot),
            "share at {dist}"
        );
        assert_eq!(
            form,
            if dist < COLUMN {
                CrowdForm::Body
            } else {
                CrowdForm::Impostor
            }
        );
        // The impostor's share of the pixels in sixteenths: 0 as a body, 16 past the band.
        let step = match (form, share) {
            (CrowdForm::Body, _) => 0,
            (CrowdForm::Impostor, 0) => 16,
            (CrowdForm::Impostor, s) => s,
        };
        if let Some(last) = last_share {
            assert!(
                step.abs_diff(last) <= 1,
                "share step {last} to {step} at {dist}"
            );
        }
        if last_form.is_some_and(|l| l != form) {
            flips += 1;
        }
        last_share = Some(step);
        last_form = Some(form);
        // The split: the share of the twins' common pixels F draws as its body.
        let both: Vec<usize> = (0..fm.len()).filter(|&k| bm[k] && im[k]).collect();
        let want = match (form, share) {
            (CrowdForm::Body, _) => 1.0,
            (CrowdForm::Impostor, 0) => 0.0,
            (CrowdForm::Impostor, s) => (16 - s) as f32 / 16.0,
        };
        if both.len() >= 500 {
            let got = both.iter().filter(|&&k| body[k]).count() as f32 / both.len() as f32;
            worst_split = worst_split.max((got - want).abs());
            assert!(
                (got - want).abs() <= 0.08,
                "split {got} against {want} at {dist}"
            );
        }
        if share > 0 {
            assert_eq!(f.crowds.band_stats().fading, 1);
            assert_eq!(f.crowds.impostor_members(f.mesh), vec![fid]);
            assert_eq!(f.bodies(), 1);
        } else {
            assert_eq!(f.crowds.band_stats().fading, 0);
        }
        if !printed && (6.29..=6.31).contains(&d) {
            printed = true;
            let only_b = (0..fm.len()).filter(|&k| bm[k] && !im[k]).count();
            let only_i = (0..fm.len()).filter(|&k| im[k] && !bm[k]).count();
            println!(
                "at 6.3 m: B and I {} pixels, B only {only_b}, I only {only_i}, share {share}",
                both.len()
            );
        }
    }
    assert_eq!(flips, 2, "Body to Impostor and back");
    println!("worst split error {worst_split:.4}");
}

/// The member stands still while the impostor column walks through it; returns the most pixels
/// lost from one frame to the next and |B △ I|.
fn column_walk(fade_pct: i64) -> Option<(usize, usize)> {
    let [(mut b, bid), (mut i, iid), (mut f, fid)] = twins()?;
    const SIZE: u32 = 384;
    let view = camera(SIZE);
    for (rig, id) in [(&mut b, bid), (&mut i, iid), (&mut f, fid)] {
        rig.place(id, at(0.0, 0.0, 100.0));
    }
    let background = f.capture(&view, DebugView::Albedo);
    assert!(f.set("r.char.crowd_fade_pct", SettingValue::Int(fade_pct)));
    let z = f.place_at(fid, 0.0, 6.2);
    b.place(bid, at(0.0, 0.0, -z));
    i.place(iid, at(0.0, 0.0, -z));
    // A frame first: the decision reads the view the last frame kept.
    b.frame(std::slice::from_ref(&view));
    i.frame(std::slice::from_ref(&view));
    let bm = covered(&b.capture(&view, DebugView::Albedo), &background);
    let im = covered(&i.capture(&view, DebugView::Albedo), &background);
    let n = (0..bm.len()).filter(|&k| bm[k] != im[k]).count();
    assert!(
        n >= 24,
        "the twins differ by {n} pixels: too few to see a pop"
    );
    let columns: Vec<f32> = (0..=80)
        .map(|k| 7.0 - 0.02 * k as f32)
        .chain((0..80).rev().map(|k| 7.0 - 0.02 * k as f32))
        .collect();
    let (mut last, mut worst) = (None::<Vec<bool>>, 0usize);
    for column in columns {
        f.column(column);
        let fm = covered(&f.capture(&view, DebugView::Albedo), &background);
        assert_eq!(holes_and_extras(&fm, &bm, &im), (0, 0), "column {column}");
        if let Some(last) = &last {
            let lost = (0..fm.len()).filter(|&k| last[k] && !fm[k]).count();
            worst = worst.max(lost);
        }
        last = Some(fm);
    }
    Some((worst, n))
}

#[test]
fn the_band_loses_at_most_a_share_a_frame() {
    let Some((worst, n)) = column_walk(10) else {
        return;
    };
    let (hard, _) = column_walk(0).unwrap();
    println!("|B △ I| {n}: most pixels lost in a frame {worst} with the band, {hard} without");
    assert!(worst <= n.div_ceil(8).max(4), "lost {worst} of {n}");
    assert!(
        hard >= n.div_ceil(2),
        "the hard switch lost only {hard} of {n}"
    );
}

#[test]
fn a_fading_member_casts_its_body_and_takes_a_cap_place() {
    let (Some(mut b), Some(mut f)) = (rig(), rig()) else {
        return;
    };
    let view = camera(64);
    let bid = b.spawn(at(0.0, 0.0, -5.0), CharacterTier::Player);
    let fid = f.spawn(at(0.0, 0.0, -5.0), CharacterTier::Active);
    let z = f.place_at(fid, 0.0, 6.3);
    b.place(bid, at(0.0, 0.0, -z));
    // Looking -Z at the member from 5 m in front of it.
    let shadow = View::shadow(ViewId(1), at(0.0, 1.0, 5.0 - z), 3.0, 10.0, 128);
    let views = [view.clone(), shadow.clone()];
    for _ in 0..2 {
        f.frame(&views);
        b.frame(&views);
    }
    // Shadows: the body casts, whole; its fading group casts nothing.
    assert_eq!(f.crowds.band_share(fid), Some(8));
    assert_eq!(f.crowds.shadow_stats().casting, 1);
    assert_eq!(f.crowds.shadow_stats().shadow_drawn, 1);
    let before = f.impostor_counter("impostor.shadow_drawn");
    f.frame(&views);
    b.frame(&views);
    assert_eq!(f.impostor_counter("impostor.shadow_drawn"), before);
    let (fd, bd) = (f.depth(ViewId(1)), b.depth(ViewId(1)));
    assert!(
        bd.iter().filter(|d| **d > 0.0).count() > 100,
        "the body casts"
    );
    assert_eq!(fd, bd, "the fade does not reach the shadow");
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
    // Not casting: still the one fading group, and nothing casts.
    f.crowds.set_cast_shadow(fid, false).unwrap();
    f.frame(&views);
    assert_eq!(f.crowds.shadow_stats().casting, 0);
    assert_eq!(scope.group_count(), 1);
    assert!(scope
        .set_range(key | 8 << CROWD_GROUP_FADE_SHIFT, range)
        .is_ok());
    f.crowds.set_cast_shadow(fid, true).unwrap();
    // Past the band: the impostor alone, casting through its group.
    let z = f.place_at(fid, 0.0, 6.7);
    let shadow = View::shadow(ViewId(1), at(0.0, 1.0, 5.0 - z), 3.0, 10.0, 128);
    let views = [view.clone(), shadow];
    f.frame(&views);
    let before = f.impostor_counter("impostor.shadow_drawn");
    f.frame(&views);
    assert_eq!(f.crowds.band_share(fid), Some(0));
    assert_eq!(f.crowds.shadow_stats().casting, 0);
    assert!(f.impostor_counter("impostor.shadow_drawn") > before);

    // The cap: a fading body takes a place.
    let Some(mut c) = rig() else {
        return;
    };
    let near = c.spawn(at(-0.6, 0.0, -3.0), CharacterTier::Active);
    let fading = c.spawn(at(0.0, 0.0, -5.0), CharacterTier::Active);
    c.place_at(fading, 0.6, 6.3);
    assert!(c.set("r.char.lod2_cap", SettingValue::Int(2)));
    for _ in 0..2 {
        c.frame(std::slice::from_ref(&view));
    }
    assert_eq!(c.crowds.form(near), Some(CrowdForm::Body));
    assert_eq!(c.crowds.band_share(fading), Some(8));
    let (stats, split, band) = (
        c.crowds.stats(),
        c.crowds.impostor_stats(),
        c.crowds.band_stats(),
    );
    assert_eq!(stats.drawn, 2);
    assert_eq!(band.fading, 1);
    assert_eq!(split.impostors, 1);
    assert_eq!(
        stats.drawn + stats.culled + split.impostors,
        stats.members + band.fading
    );
    assert!(c.set("r.char.lod2_cap", SettingValue::Int(1)));
    c.frame(std::slice::from_ref(&view));
    assert_eq!(c.crowds.band_share(fading), Some(0));
    assert_eq!(c.crowds.band_stats().fading, 0);
    assert_eq!(c.crowds.impostor_stats().over_cap, 0);
    assert_eq!(c.crowds.stats().drawn, 1);
    assert!(c.set("r.char.lod2_cap", SettingValue::Int(400)));

    // Tiers: Minimal has no band, a player never fades, Reduced fades as Active does.
    for (tier, form, share) in [
        (CharacterTier::Minimal, CrowdForm::Impostor, 0),
        (CharacterTier::Player, CrowdForm::Body, 0),
        (CharacterTier::Reduced, CrowdForm::Impostor, 8),
    ] {
        c.crowds.set_tier(fading, tier).unwrap();
        c.frame(std::slice::from_ref(&view));
        assert_eq!(c.crowds.form(fading), Some(form), "{tier:?}");
        assert_eq!(c.crowds.band_share(fading), Some(share), "{tier:?}");
    }
    c.crowds.set_tier(fading, CharacterTier::Active).unwrap();

    // Settings: no band switches at once; a wide band reaches 8.9 m.
    assert!(c.set("r.char.crowd_fade_pct", SettingValue::Int(0)));
    c.frame(std::slice::from_ref(&view));
    assert_eq!(c.crowds.form(fading), Some(CrowdForm::Impostor));
    assert_eq!(c.crowds.band_share(fading), Some(0));
    assert!(c.set("r.char.crowd_fade_pct", SettingValue::Int(50)));
    c.place_at(fading, 0.6, 8.9);
    c.frame(std::slice::from_ref(&view));
    assert!(c.crowds.band_share(fading).unwrap() > 0);
    for key in ["r.char.crowd_fade_pct", "r.char.lod2_cap_margin_pct"] {
        assert!(c.set(key, SettingValue::Int(0)), "{key}");
        assert!(c.set(key, SettingValue::Int(50)), "{key}");
        assert!(!c.set(key, SettingValue::Int(-1)), "{key}");
        assert!(!c.set(key, SettingValue::Int(51)), "{key}");
        assert!(!c.set(key, SettingValue::Float(10.0)), "{key}");
    }

    // Counters: CHAR-08's alone until a member fades, then the two stay.
    let Some(mut d) = rig() else {
        return;
    };
    let id = d.spawn(at(0.0, 0.0, -3.0), CharacterTier::Active);
    for _ in 0..2 {
        d.frame(std::slice::from_ref(&view));
    }
    assert_eq!(
        d.crowd_counter_names(),
        [
            "crowd_members",
            "crowd_drawn",
            "crowd_batches",
            "crowd_unbaked",
            "crowd_impostors",
            "crowd_over_cap",
            "crowd_no_impostor"
        ]
    );
    d.place_at(id, 0.0, 6.3);
    d.frame(std::slice::from_ref(&view));
    assert_eq!(d.counter("crowd_fading"), Some(1));
    assert_eq!(d.counter("crowd_cap_held"), Some(0));
    d.place_at(id, 0.0, 7.0);
    d.frame(std::slice::from_ref(&view));
    assert_eq!(d.counter("crowd_fading"), Some(0));
    assert_eq!(d.counter("crowd_cap_held"), Some(0));
}

/// Ten members on a 40 m arc, wobbling by 1%, under a cap of 5: the form changes over 300
/// frames after the first, the most bodies held on a frame, and the rig.
fn cap_run(margin_pct: i64) -> Option<(Vec<u32>, u32, Rig, Vec<CrowdId>)> {
    let mut rig = rig()?;
    rig.column(80.0);
    // CHAR-31: the one-frame switch this test measures.
    assert!(rig.set("r.char.crowd_switch_frames", SettingValue::Int(0)));
    assert!(rig.set("r.char.lod2_cap", SettingValue::Int(5)));
    assert!(rig.set("r.char.lod2_cap_margin_pct", SettingValue::Int(margin_pct)));
    let view = camera(96);
    let ids: Vec<CrowdId> = (0..10)
        .map(|_| rig.spawn(at(0.0, 0.0, -40.0), CharacterTier::Active))
        .collect();
    let place = |rig: &mut Rig, t: u32| {
        for (k, id) in ids.iter().enumerate() {
            let heading = (-13.5 + 3.0 * k as f64).to_radians();
            let wobble = (std::f64::consts::TAU * f64::from(t) / 23.0 + 0.7 * k as f64).sin();
            let r = 40.0 * (1.0 + 0.01 * wobble);
            rig.place(*id, at(r * heading.sin(), 0.0, -r * heading.cos()));
        }
    };
    place(&mut rig, 0);
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    let mut forms: Vec<CrowdForm> = ids.iter().map(|id| rig.crowds.form(*id).unwrap()).collect();
    let mut changes = vec![0u32; ids.len()];
    let mut held = 0u32;
    for t in 1..=300 {
        place(&mut rig, t);
        rig.frame(std::slice::from_ref(&view));
        for (k, id) in ids.iter().enumerate() {
            let form = rig.crowds.form(*id).unwrap();
            if form != forms[k] {
                changes[k] += 1;
                forms[k] = form;
            }
        }
        assert_eq!(rig.crowds.stats().drawn, 5, "frame {t}");
        assert_eq!(rig.crowds.impostor_stats().over_cap, 5, "frame {t}");
        held = held.max(rig.crowds.band_stats().held);
    }
    Some((changes, held, rig, ids))
}

#[test]
fn ten_members_at_the_cap_change_form_at_most_once() {
    let Some((changes, held, mut rig, ids)) = cap_run(10) else {
        return;
    };
    let (loose, _, _, _) = cap_run(0).unwrap();
    let total: u32 = loose.iter().sum();
    println!(
        "form changes with the margin {changes:?}, held at most {held}; without it {total} ({loose:?})"
    );
    assert!(changes.iter().all(|c| *c <= 1), "{changes:?}");
    assert!(held > 0, "the margin kept a body over a nearer member");
    assert!(total > 20, "without the margin only {total} changes");

    // A member far nearer takes a place, and exactly one incumbent leaves.
    let view = camera(96);
    let bodies = |rig: &Rig| -> Vec<CrowdId> {
        ids.iter()
            .copied()
            .filter(|id| rig.crowds.form(*id) == Some(CrowdForm::Body))
            .collect()
    };
    let impostors = |rig: &Rig| -> Vec<CrowdId> {
        ids.iter()
            .copied()
            .filter(|id| rig.crowds.form(*id) == Some(CrowdForm::Impostor))
            .collect()
    };
    let before = bodies(&rig);
    let newcomer = impostors(&rig)[0];
    rig.place(newcomer, at(0.0, 0.0, -30.0));
    rig.frame(std::slice::from_ref(&view));
    let after = bodies(&rig);
    assert!(after.contains(&newcomer));
    assert_eq!(before.iter().filter(|id| !after.contains(id)).count(), 1);
    // One within the margin stays an impostor.
    let close = impostors(&rig)[0];
    rig.place(close, at(0.0, 0.0, -37.0));
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.form(close), Some(CrowdForm::Impostor));
    // A player takes a place at once.
    rig.crowds.set_tier(close, CharacterTier::Player).unwrap();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.crowds.form(close), Some(CrowdForm::Body));
}
