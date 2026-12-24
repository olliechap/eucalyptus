//! Blob shadows (CHAR-37) on whatever adapter is present (lavapipe here): a soft round shadow
//! darkens the base colour of the ground under a crowd member, a character or a point a game
//! placed, as `blob_coverage` gives it; overlapping blobs darken once; a frame with no blob adds
//! no pass and changes no byte. Captures are the albedo debug view. Each GPU test returns early
//! with no adapter. Generated data only: a bar, a tube, a floor and a wall.

use euc_char_render::{
    blob_coverage, crowd_posed_mesh, AnimTexture, BlobShadow, BlobShadows, CharacterBlobShadow,
    CharacterDesc, CharacterFeature, CharacterLodChain, CharacterMeshId, CharacterPose, Characters,
    CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm, CrowdFrame, CrowdId, CrowdMeshId, Crowds,
    SkinProfile, SkinnedCharacter, BLOB_APPLY_PASS, BLOB_MASK_PASS,
};
use euc_ecs::{World, WorldDesc};
use euc_geometry::{ImpostorFeature, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::ImpostorLayout;
use euc_math::{DVec3, Quat, Transform, Vec3, Vec4, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, InstanceDesc, Mat4Ext, MaterialId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const ALBEDO: [f32; 3] = [0.5, 0.5, 0.5];
const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A bar 2 m tall, its feet at the origin: rings of four vertices on two joints.
fn bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 4] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.15, -0.15), (0.15, -0.15), (0.15, 0.15), (-0.15, 0.15)] {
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
    let top = 12;
    mesh.indices
        .extend([top, top + 1, top + 2, top, top + 2, top + 3]);
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

fn rows_of(t: &Transform) -> [f32; 12] {
    euc_renderer::math::instance_matrix(t, Vec3::ZERO).to_affine_rows()
}

/// `still` (key 11, 2 frames): the bind pose.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let still = rows_of(&Transform::IDENTITY);
    atlas
        .add_clip(11, 2.0 / 30.0, 2, &[still, still, still, still])
        .unwrap();
    atlas
}

const PHASE: f32 = 0.3;

struct Rig {
    r: Renderer,
    characters: Characters,
    crowds: Crowds,
    blobs: BlobShadows,
    impostors: Option<Impostors>,
    material: MaterialId,
    crowd_mesh: CrowdMeshId,
    char_mesh: CharacterMeshId,
    atlas: std::sync::Arc<AnimTexture>,
    clip: Option<CrowdClip>,
}

/// A renderer with the character feature, a 40 m grey floor at y = 0 and the bar as a crowd and
/// a character mesh. With `impostors`, geometry's impostor feature on a table the crowd uses.
fn rig(impostors: bool) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    let blobs = feature.blob_shadows();
    r.add_feature(Box::new(feature)).expect("characters");
    let table = impostors.then(Impostors::new);
    if let Some(table) = &table {
        r.add_feature(Box::new(ImpostorFeature::new(table.clone())))
            .expect("impostor feature");
        crowds.use_impostors(table.clone());
    }
    let scene = r.scene_mut();
    let floor = scene
        .meshes_mut()
        .upload(&device, &MeshData::plane(20.0, 20.0))
        .unwrap();
    let floor = scene.meshes_mut().single(floor).unwrap();
    let grey = scene.add_material(MaterialParams {
        base_color: [0.6, 0.6, 0.6, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(floor, WorldPos::ORIGIN);
    desc.material = grey;
    scene.spawn(desc).unwrap();
    let material = scene.add_material(SkinProfile::with_albedo(ALBEDO).standard_material());
    let mesh = bar();
    let atlas_id = crowds.add_atlas(&device, atlas()).unwrap();
    let crowd_mesh = crowds
        .add_mesh(&device, r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    let char_mesh = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    let atlas = crowds.atlas(atlas_id).unwrap();
    let clip = atlas.clip(11);
    r.set_debug_view(DebugView::Albedo);
    Some(Rig {
        r,
        characters,
        crowds,
        blobs,
        impostors: table,
        material,
        crowd_mesh,
        char_mesh,
        atlas,
        clip,
    })
}

impl Rig {
    fn member(&mut self, position: WorldPos) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc::new(self.crowd_mesh, self.material, position),
            )
            .unwrap();
        self.crowds.set_frame(id, self.clip, PHASE).unwrap();
        id
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    /// The albedo view after a frame, as bytes.
    fn capture(&mut self, view: &View) -> Vec<u8> {
        self.frame(view);
        self.r.capture(view.id).unwrap().to_rgba8().unwrap()
    }

    fn passes(&self) -> Vec<String> {
        self.r.last_report().passes.clone()
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
        // Applying settings puts the renderer's own debug view back.
        self.r.set_debug_view(DebugView::Albedo);
    }

    fn blob_passes(&self) -> usize {
        self.passes()
            .iter()
            .filter(|p| p.ends_with(BLOB_MASK_PASS) || p.ends_with(BLOB_APPLY_PASS))
            .count()
    }
}

/// Looking down at the origin from 6 m up and 2 m south.
fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 6.0, 2.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

/// Where the ray through pixel `(x, y)`'s centre meets the floor, or `None` above the horizon.
fn floor_point(view: &View, x: u32, y: u32) -> Option<Vec3> {
    let inv = view.view_proj(WorldPos::ORIGIN).inverse()?;
    let ndc = [
        (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
        1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
    ];
    let point = |z: f32| {
        let h = inv * Vec4::new(ndc[0], ndc[1], z, 1.0);
        Vec3::new(h.x / h.w, h.y / h.w, h.z / h.w)
    };
    let (a, b) = (point(1.0), point(0.5));
    let t = a.y / (a.y - b.y);
    (t.is_finite() && t > 0.0).then(|| a + (b - a) * t)
}

/// The pixel a world point falls in.
fn pixel_of(view: &View, p: Vec3) -> (u32, u32) {
    let c = view.view_proj(WorldPos::ORIGIN).clip_point(p);
    let (nx, ny) = (c[0] / c[3], c[1] / c[3]);
    (
        ((nx * 0.5 + 0.5) * SIZE as f32) as u32,
        ((0.5 - ny * 0.5) * SIZE as f32) as u32,
    )
}

fn srgb_to_linear(b: u8) -> f32 {
    let c = f32::from(b) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn red(bytes: &[u8], x: u32, y: u32) -> u8 {
    bytes[((y * SIZE + x) * 4) as usize]
}

/// The darkening at a pixel: 1 − after / before, in linear.
fn darkening(before: &[u8], after: &[u8], x: u32, y: u32) -> f32 {
    1.0 - srgb_to_linear(red(after, x, y)) / srgb_to_linear(red(before, x, y)).max(1e-6)
}

/// Checks that every floor pixel of `after` is `before` darkened by `expected`, within one
/// step of the capture, and that undarkened pixels are bit-identical. `skip` drops pixels a body
/// covers. Returns how many pixels were darkened.
fn assert_darkened(
    view: &View,
    before: &[u8],
    after: &[u8],
    expected: impl Fn(Vec3) -> f32,
    skip: impl Fn(u32, u32) -> bool,
) -> usize {
    let mut darkened = 0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            if skip(x, y) {
                continue;
            }
            let Some(p) = floor_point(view, x, y) else {
                continue;
            };
            let c = expected(p);
            if c <= 0.0 {
                assert_eq!(red(before, x, y), red(after, x, y), "({x}, {y}) at {p:?}");
                continue;
            }
            darkened += 1;
            let want = srgb_to_linear(red(before, x, y)) * (1.0 - c);
            let got = srgb_to_linear(red(after, x, y));
            // One sRGB step near the value.
            let step = srgb_to_linear(red(after, x, y).saturating_add(1)) - got;
            assert!(
                (want - got).abs() <= step.max(1.0 / 255.0) * 1.5 + 2e-3,
                "({x}, {y}) at {p:?}: {got} against {want} (c {c})"
            );
        }
    }
    darkened
}

/// Pixels that differ between two captures.
fn changed(a: &[u8], b: &[u8]) -> Vec<(u32, u32)> {
    (0..SIZE * SIZE)
        .filter(|i| {
            a[(*i * 4) as usize..(*i * 4 + 4) as usize]
                != b[(*i * 4) as usize..(*i * 4 + 4) as usize]
        })
        .map(|i| (i % SIZE, i / SIZE))
        .collect()
}

#[test]
fn a_blob_darkens_the_floor_under_a_member() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let view = camera();
    rig.member(WorldPos::ORIGIN);
    let before = rig.capture(&view);
    let blob = BlobShadow::new(1.0);
    rig.crowds
        .set_blob_shadow(rig.crowd_mesh, Some(blob))
        .unwrap();
    let after = rig.capture(&view);
    assert_eq!(rig.blob_passes(), 2, "{:?}", rig.passes());
    // The bar covers the middle: pixels whose albedo differs from the bare floor's colour in
    // both captures are body pixels, skipped.
    let floor_colour = red(&before, 0, 0);
    let body = |x: u32, y: u32| red(&before, x, y) != floor_colour;
    let n = assert_darkened(
        &view,
        &before,
        &after,
        |p| blob_coverage(&blob, Vec3::ZERO, p, UP),
        body,
    );
    assert!(n > 40, "{n} pixels darkened");
    // The bar's own pixels are untouched: its sides face sideways and its top is 2 m up.
    for (x, y) in changed(&before, &after) {
        assert!(!body(x, y), "body pixel ({x}, {y}) changed");
    }
    // A pixel half a radius from the centre is darkened by the twin's amount.
    let (x, y) = pixel_of(&view, Vec3::new(0.5, 0.0, 0.0));
    let p = floor_point(&view, x, y).unwrap();
    let want = blob_coverage(&blob, Vec3::ZERO, p, UP);
    assert!((darkening(&before, &after, x, y) - want).abs() < 0.03);
    let stats = rig_stats(&rig);
    assert_eq!((stats.listed, stats.drawn), (1, 1));
}

fn rig_stats(rig: &Rig) -> euc_char_render::BlobShadowStats {
    let counters = rig.r.feature_counters(CharacterFeature::NAME);
    let get = |name: &str| {
        counters
            .iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| *v as u32)
    };
    euc_char_render::BlobShadowStats {
        listed: get("blob_listed"),
        drawn: get("blob_drawn"),
    }
}

#[test]
fn overlapping_blobs_darken_once() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let view = camera();
    let before = rig.capture(&view);
    let blob = BlobShadow::new(1.0);
    let (a, b) = (Vec3::new(-0.3, 0.0, 0.0), Vec3::new(0.3, 0.0, 0.0));
    rig.blobs.add(at(-0.3, 0.0, 0.0), blob).unwrap();
    rig.blobs.add(at(0.3, 0.0, 0.0), blob).unwrap();
    let after = rig.capture(&view);
    let n = assert_darkened(
        &view,
        &before,
        &after,
        |p| blob_coverage(&blob, a, p, UP).max(blob_coverage(&blob, b, p, UP)),
        |_, _| false,
    );
    assert!(n > 40, "{n}");
    // At the midpoint the overlap is the larger coverage, not both multiplied.
    let (x, y) = pixel_of(&view, Vec3::ZERO);
    let p = floor_point(&view, x, y).unwrap();
    let one = blob_coverage(&blob, a, p, UP).max(blob_coverage(&blob, b, p, UP));
    let both =
        1.0 - (1.0 - blob_coverage(&blob, a, p, UP)) * (1.0 - blob_coverage(&blob, b, p, UP));
    let got = darkening(&before, &after, x, y);
    assert!(
        (got - one).abs() < 0.03,
        "{got} against max {one} (product {both})"
    );
}

#[test]
fn walls_and_ground_out_of_reach_are_untouched() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let view = camera();
    // A wall facing the camera through the blob's centre, 2 m wide and 1 m tall.
    let device = rig.r.device().clone();
    let scene = rig.r.scene_mut();
    let wall = scene
        .meshes_mut()
        .upload(&device, &MeshData::plane(1.0, 0.5))
        .unwrap();
    let wall = scene.meshes_mut().single(wall).unwrap();
    let white = scene.add_material(MaterialParams {
        base_color: [0.9, 0.9, 0.9, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(wall, at(0.0, 0.5, 0.0));
    desc.material = white;
    desc.rotation = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
    scene.spawn(desc).unwrap();
    let before = rig.capture(&view);
    let wall_colour = red(&before, SIZE / 2, SIZE / 2);
    // A blob 1 m over the floor: the floor is out of its reach (0.5 m below), and the wall
    // through it faces sideways.
    rig.blobs
        .add(at(0.0, 1.0, 0.0), BlobShadow::new(1.0))
        .unwrap();
    let after = rig.capture(&view);
    assert_eq!(rig.blob_passes(), 2);
    let changed = changed(&before, &after);
    assert!(
        changed.is_empty(),
        "{} pixels changed: {:?}",
        changed.len(),
        &changed[..changed.len().min(8)]
    );
    assert_eq!(red(&after, SIZE / 2, SIZE / 2), wall_colour);
}

#[test]
fn no_blob_adds_no_pass_and_changes_no_byte() {
    let (Some(mut plain), Some(mut off)) = (rig(false), rig(false)) else {
        return;
    };
    let view = camera();
    plain.member(WorldPos::ORIGIN);
    off.member(WorldPos::ORIGIN);
    let reference = plain.capture(&view);
    assert_eq!(plain.blob_passes(), 0, "{:?}", plain.passes());
    // A blob drawn nowhere: past the distance.
    plain
        .blobs
        .add(at(500.0, 0.0, 0.0), BlobShadow::new(1.0))
        .unwrap();
    assert_eq!(plain.capture(&view), reference);
    assert_eq!(plain.blob_passes(), 0);
    assert_eq!(rig_stats(&plain).drawn, 0);
    // The setting off: blobs everywhere, none drawn.
    off.set("r.char.blob_shadows", SettingValue::Bool(false));
    off.crowds
        .set_blob_shadow(off.crowd_mesh, Some(BlobShadow::new(1.0)))
        .unwrap();
    off.blobs
        .add(WorldPos::ORIGIN, BlobShadow::new(1.0))
        .unwrap();
    assert_eq!(off.capture(&view), reference);
    assert_eq!(off.blob_passes(), 0);
    // And back on.
    off.set("r.char.blob_shadows", SettingValue::Bool(true));
    assert_ne!(off.capture(&view), reference);
    assert_eq!(off.blob_passes(), 2);
}

/// The tube as a crowd mesh with its impostor in `rig`'s table.
fn tube_with_impostor(rig: &mut Rig) -> (CrowdMeshId, Option<CrowdClip>) {
    let device = rig.r.device().clone();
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
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    let still = rows_of(&Transform::IDENTITY);
    atlas.add_clip(7, 2.0 / 30.0, 2, &[still, still]).unwrap();
    let clip = atlas.clip(7);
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
        atlas_px: 512,
        supersample: 1,
        ..ImpostorSettings::default()
    };
    let baked = bake_impostor(&bake_mesh, &[material], &settings).unwrap().0;
    let impostor = rig.impostors.clone().unwrap().register(baked).unwrap();
    let atlas_id = rig.crowds.add_atlas(&device, atlas).unwrap();
    let tube = rig
        .crowds
        .add_mesh(&device, rig.r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    rig.crowds.set_impostor(tube, Some(impostor)).unwrap();
    (tube, clip)
}

#[test]
fn every_crowd_form_has_its_blob() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let (tube, clip) = tube_with_impostor(&mut rig);
    let blob = BlobShadow::new(1.0);
    rig.crowds.set_blob_shadow(tube, Some(blob)).unwrap();
    let view = camera();
    // The blob's reference: a game blob at the same place, alone.
    let probe = Vec3::new(0.6, 0.0, 0.0);
    let (x, y) = pixel_of(&view, probe);
    let bare = rig.capture(&view);
    let id = rig.blobs.add(WorldPos::ORIGIN, blob).unwrap();
    let reference = darkening(&bare, &rig.capture(&view), x, y);
    assert!(reference > 0.1, "{reference}");
    rig.blobs.remove(id);
    let member = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(tube, rig.material, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.crowds.set_frame(member, clip, PHASE).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    // A body; then an impostor, the camera past the impostor distance; then the band between.
    for (distances, frames) in [
        ([20.0, 40.0, 80.0], 3),
        ([1.0, 2.0, 3.0], 3),
        ([1.0, 2.0, 6.2], 3),
    ] {
        rig.characters.set_lod_chain(CharacterLodChain {
            distances_m: distances,
            ..CharacterLodChain::default()
        });
        for _ in 0..frames {
            let after = rig.capture(&view);
            let form = (
                rig.crowds.form(member).unwrap(),
                rig.crowds.band_share(member).unwrap_or(0),
            );
            seen.insert(format!("{form:?}"));
            let got = darkening(&bare, &after, x, y);
            assert!(
                (got - reference).abs() < 0.03,
                "{form:?}: {got} against {reference}"
            );
        }
    }
    assert!(seen.iter().any(|f| f.contains("Body")), "{seen:?}");
    assert!(seen.iter().any(|f| f.contains("Impostor")), "{seen:?}");

    // A body out of view whose blob is in view still draws it: the camera looks at x = 1.2 and
    // the member stands at x = -1.0, its 2.5 m blob reaching in.
    let side = View::perspective(ViewId(0), at(1.6, 1.0, 1.2), 0.6, SIZE, SIZE)
        .looking_at(at(1.6, 0.0, 0.0));
    let big = BlobShadow::new(2.5);
    rig.crowds.set_blob_shadow(tube, Some(big)).unwrap();
    rig.characters.set_lod_chain(CharacterLodChain::default());
    rig.crowds
        .set_transform(
            rig.r.scene_mut(),
            member,
            at(-1.0, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    rig.crowds.set_blob_shadow(tube, None).unwrap();
    let side_bare = rig.capture(&side);
    rig.crowds.set_blob_shadow(tube, Some(big)).unwrap();
    let side_after = rig.capture(&side);
    assert_eq!(rig.crowds.stats().drawn, 0, "the body is out of view");
    assert!(
        !changed(&side_bare, &side_after).is_empty(),
        "its blob still draws"
    );
}

#[test]
fn a_pedestrian_keeps_its_blob_through_promotion() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let blob = BlobShadow::new(1.0);
    rig.crowds
        .set_blob_shadow(rig.crowd_mesh, Some(blob))
        .unwrap();
    let view = camera();
    let probe = Vec3::new(0.6, 0.0, 0.0);
    let (x, y) = pixel_of(&view, probe);
    let bare = rig.capture(&view);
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
    let mut first = None;
    for k in 0..18 {
        let as_crowd = (k / 3) % 2 == 0;
        if as_crowd {
            if world.get::<CrowdFrame>(entity).is_none() {
                world.insert(entity, crowd_frame).unwrap();
            }
        } else if world.get::<CrowdFrame>(entity).is_some() {
            world.remove::<CrowdFrame>(entity).unwrap();
        }
        rig.r.extract(&world);
        let after = rig.capture(&view);
        let got = darkening(&bare, &after, x, y);
        let want = *first.get_or_insert(got);
        assert!(got > 0.1, "frame {k}: {got}");
        assert!(
            (got - want).abs() < 0.01,
            "frame {k} ({as_crowd}): {got} against {want}"
        );
    }
    // Its own blob wins over the mesh's.
    world
        .insert(
            entity,
            CharacterBlobShadow(BlobShadow {
                strength: 0.2,
                ..blob
            }),
        )
        .unwrap();
    world.remove::<CrowdFrame>(entity).ok();
    rig.r.extract(&world);
    rig.capture(&view);
    rig.r.extract(&world);
    let got = darkening(&bare, &rig.capture(&view), x, y);
    assert!(got < first.unwrap() * 0.5, "{got}");
}

#[test]
fn characters_and_game_blobs_draw() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let view = camera();
    let probe = Vec3::new(0.6, 0.0, 0.0);
    let (x, y) = pixel_of(&view, probe);
    let bare = rig.capture(&view);
    let blob = BlobShadow::new(1.0);
    // A character with a blob.
    let id = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(rig.char_mesh, rig.material, WorldPos::ORIGIN),
        )
        .unwrap();
    let with_body = rig.capture(&view);
    rig.characters.set_blob_shadow(id, Some(blob)).unwrap();
    let whole = darkening(&with_body, &rig.capture(&view), x, y);
    assert!(whole > 0.1, "{whole}");
    // Half faded: half the coverage.
    rig.characters.set_fade(id, 0.5).unwrap();
    rig.characters.set_blob_shadow(id, Some(blob)).unwrap();
    let mut half_bare = rig.capture(&view);
    rig.characters.set_blob_shadow(id, None).unwrap();
    half_bare = {
        let _ = half_bare;
        rig.capture(&view)
    };
    rig.characters.set_blob_shadow(id, Some(blob)).unwrap();
    let half = darkening(&half_bare, &rig.capture(&view), x, y);
    assert!((half - whole * 0.5).abs() < 0.03, "{half} against {whole}");
    rig.characters.despawn(rig.r.scene_mut(), id);
    // A game's blob: added, moved away, moved back and removed.
    let g = rig.blobs.add(WorldPos::ORIGIN, blob).unwrap();
    let game = darkening(&bare, &rig.capture(&view), x, y);
    assert!((game - whole).abs() < 0.03, "{game} against {whole}");
    rig.blobs.set_position(g, at(-5.0, 0.0, 0.0)).unwrap();
    assert_eq!(darkening(&bare, &rig.capture(&view), x, y), 0.0);
    rig.blobs.set_position(g, WorldPos::ORIGIN).unwrap();
    assert!(darkening(&bare, &rig.capture(&view), x, y) > 0.1);
    assert!(rig.blobs.remove(g));
    assert_eq!(rig.capture(&view), bare);
}

#[test]
fn the_distance_setting_fades_and_culls() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let view = camera();
    let probe = Vec3::new(0.6, 0.0, 0.0);
    let (x, y) = pixel_of(&view, probe);
    let bare = rig.capture(&view);
    rig.blobs
        .add(WorldPos::ORIGIN, BlobShadow::new(1.0))
        .unwrap();
    let whole = darkening(&bare, &rig.capture(&view), x, y);
    // The camera is sqrt(40) = 6.32 m from the blob: at a 10 m limit it is whole (inside 9 m);
    // the limit can't go under 10, so move the blob instead.
    rig.set("r.char.blob_shadow_distance_m", SettingValue::Int(10));
    assert!((darkening(&bare, &rig.capture(&view), x, y) - whole).abs() < 0.01);
    // A blob 9.5 m away is half faded, one 10 m away is gone.
    let far = |rig: &mut Rig, d: f64| {
        let id = rig
            .blobs
            .add(at(0.0, 0.0, 2.0 - d), BlobShadow::new(1.0))
            .unwrap();
        rig.capture(&view);
        let s = rig_stats(rig);
        rig.blobs.remove(id);
        s.drawn
    };
    let h = 6.0f64;
    let horizontal = |d: f64| (d * d - h * h).sqrt();
    assert_eq!(far(&mut rig, horizontal(9.5)), 2);
    assert_eq!(far(&mut rig, horizontal(10.2)), 1);
    rig.set("r.char.blob_shadow_distance_m", SettingValue::Int(100));
    assert_eq!(far(&mut rig, horizontal(10.2)), 2);
}

#[test]
fn blobs_change_no_form_on_a_p5_street() {
    let run = |blobs: bool| {
        let mut rig = rig(false)?;
        rig.set("r.char.lod2_cap", SettingValue::Int(200));
        if blobs {
            rig.crowds
                .set_blob_shadow(rig.crowd_mesh, Some(BlobShadow::new(0.4)))
                .unwrap();
        }
        let mut ids = Vec::new();
        for k in 0..1000u32 {
            let (row, col) = (k / 50, k % 50);
            ids.push(rig.member(at(f64::from(col) * 1.5 - 37.0, 0.0, -f64::from(row) * 1.5)));
        }
        let view = View::perspective(ViewId(0), at(0.0, 1.7, 6.0), 1.0, 640, 360)
            .looking_at(at(0.0, 1.0, -10.0));
        let start = std::time::Instant::now();
        for _ in 0..3 {
            rig.frame(&view);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / 3.0;
        let forms: Vec<Option<CrowdForm>> = ids.iter().map(|id| rig.crowds.form(*id)).collect();
        let stats = rig.crowds.stats();
        let batches = rig.crowds.batches();
        let impostor = rig.crowds.impostor_stats();
        let blob = rig_stats(&rig);
        Some((forms, stats, batches, impostor, blob, ms))
    };
    let (Some(plain), Some(with)) = (run(false), run(true)) else {
        return;
    };
    assert_eq!(plain.0, with.0);
    assert_eq!(plain.1, with.1);
    assert_eq!(plain.2, with.2);
    assert_eq!(plain.3, with.3);
    assert_eq!(plain.4.listed, 0);
    assert_eq!(with.4.listed, 1000);
    assert!(with.4.drawn > 0 && with.4.drawn <= 1000, "{:?}", with.4);
    println!(
        "a 1,000-member street on this adapter: {:.1} ms a frame without blobs, {:.1} ms with {} drawn",
        plain.5, with.5, with.4.drawn
    );
}
