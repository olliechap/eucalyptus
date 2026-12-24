//! Skin on crowd bodies (CHAR-33) on whatever adapter is present (lavapipe here): a crowd
//! member with a skin profile draws its first part with the skin model, its family and its
//! bind-pose curvature, as its character twin does; a crowd-only face is lit as the skin model's
//! CPU twin says; members without a profile keep CHAR-35's bytes; a cut skin part keeps its cut;
//! a promoted pedestrian keeps its family; and `r.char.debug_view` `profile` colours crowd skin
//! by family. Each GPU test returns early with no adapter. Generated data only: CHAR-07's bar
//! with a sphere for a head, `tests/skin.rs`'s face, CHAR-20's checker coverage, grey and skin
//! coloured materials, atlases built from joint transforms.

use euc_char_render::{
    appearance_variant, curvature_slot, skin_lut_layer, skin_lut_sample, skin_shading_model,
    AnimTexture, CharacterDesc, CharacterError, CharacterFeature, CharacterId, CharacterMeshId,
    CharacterPose, CharacterSkin, Characters, CrowdCharacter, CrowdClip, CrowdDesc, CrowdFrame,
    CrowdId, CrowdMeshId, CrowdVariant, CrowdVariantTable, Crowds, PartCoverage, SkinProfile,
    SkinnedCharacter, SKIN_MODEL_ID,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_lighting::units::{brdf_cos, SurfaceParams};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, CASCADE_SHADOWS, LIT_HDR,
};
use euc_math::{splitmix64, DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    decode_model_word, DebugView, FrameInput, Mat4Ext, MaterialId, MeshData, Renderer,
    RendererDesc, View, ViewId, GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

/// `tests/skin.rs`'s lit-face bound: the worst relative error measured on lavapipe times 1.3,
/// and a floor well above the worst absolute error left after it.
const FACE_RELATIVE: f32 = 0.0034;
const FACE_FLOOR: f32 = 1e-4;

/// CHAR-07's swing clip, and the still clip (every joint at rest) of the head tests.
const SWING: u64 = 11;
const STILL: u64 = 33;

/// The head: a sphere of this radius, its centre this far above the bar's 2 m top.
const HEAD_R: f32 = 0.09;
const HEAD_Y: f32 = 2.1;

const GREY: [f32; 3] = [0.5, 0.5, 0.5];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn skin(family: u8) -> SkinProfile {
    SkinProfile {
        family,
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    }
}

// ---------------------------------------------------------------------------------------------
// Meshes and atlases

/// A UV sphere of `radius`, counter-clockwise from outside, without pole slivers
/// (`tests/skin.rs`'s).
fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
    let mut mesh = MeshData::default();
    for i in 0..=rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let phi = std::f32::consts::TAU * j as f32 / segments as f32;
            let n = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            mesh.positions.push(n.map(|c| c * radius));
            mesh.normals.push(n);
            mesh.uvs
                .push([j as f32 / segments as f32, i as f32 / rings as f32]);
        }
    }
    let row = segments + 1;
    for i in 0..rings {
        for j in 0..segments {
            let a = i * row + j;
            if i > 0 {
                mesh.indices.extend([a, a + 1, a + row]);
            }
            if i + 1 < rings {
                mesh.indices.extend([a + 1, a + row + 1, a + row]);
            }
        }
    }
    mesh
}

/// `parts` merged into one mesh: (sphere radius, centre, squash along Z) (`tests/skin.rs`'s).
fn merged(parts: &[(f32, Vec3, f32)]) -> MeshData {
    let mut mesh = MeshData::default();
    for &(radius, centre, squash) in parts {
        let part = uv_sphere(radius, 24, 48);
        let base = mesh.positions.len() as u32;
        for (p, n) in part.positions.iter().zip(&part.normals) {
            mesh.positions
                .push([centre.x + p[0], centre.y + p[1], centre.z + p[2] * squash]);
            let n = Vec3::new(n[0], n[1], n[2] / squash).normalize_or_zero();
            mesh.normals.push([n.x, n.y, n.z]);
        }
        mesh.uvs.extend(&part.uvs);
        mesh.indices.extend(part.indices.iter().map(|i| base + i));
    }
    mesh
}

/// CHAR-07's bar, 2 m tall: rings of four vertices; the lower rings follow joint 0, the middle
/// ring is shared, the upper rings follow joint 1, and one ring's weights do not sum to one.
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
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

/// The headed bar: part 0 a sphere of `HEAD_R` (not welded to the bar), its centre at
/// `HEAD_Y`, every vertex on the bar's upper joint; part 1 CHAR-07's bar.
fn headed_bar() -> MeshData {
    let mut mesh = uv_sphere(HEAD_R, 24, 48);
    for p in &mut mesh.positions {
        p[1] += HEAD_Y;
    }
    let n = mesh.positions.len();
    mesh.joints = vec![[1, 0, 0, 0]; n];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; n];
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; n];
    let head = 0..mesh.indices.len() as u32;
    let body = bar();
    let base = mesh.positions.len() as u32;
    mesh.positions.extend(&body.positions);
    mesh.normals.extend(&body.normals);
    mesh.uvs.extend(&body.uvs);
    mesh.joints.extend(&body.joints);
    mesh.weights.extend(&body.weights);
    mesh.tangents.extend(&body.tangents);
    mesh.indices.extend(body.indices.iter().map(|i| base + i));
    mesh.submeshes = vec![head.clone(), head.end..mesh.indices.len() as u32];
    mesh
}

/// CHAR-07's split bar (a second mesh, two parts at 1 m), for the bytes test.
fn split_bar() -> MeshData {
    let mut mesh = bar();
    let mut low = Vec::new();
    let mut high = Vec::new();
    for t in mesh.indices.chunks(3) {
        let y: f32 = t
            .iter()
            .map(|&i| mesh.positions[i as usize][1])
            .sum::<f32>()
            / 3.0;
        if y < 1.0 {
            low.extend_from_slice(t);
        } else {
            high.extend_from_slice(t);
        }
    }
    let cut = low.len() as u32;
    low.extend(high);
    mesh.indices = low;
    mesh.submeshes = vec![0..cut, cut..mesh.indices.len() as u32];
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
        rows_of(&Transform {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }),
        rows_of(&Transform {
            translation: pivot - rotation.rotate(pivot),
            rotation,
            scale: Vec3::ONE,
        }),
    ]
}

/// CHAR-07's swing (key 11, 8 frames) and a still clip (key 33, 1 frame at rest).
fn bar_atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| bend(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin()))
        .collect();
    atlas.add_clip(SWING, 8.0 / 30.0, 8, &swing).unwrap();
    atlas.add_clip(STILL, 1.0 / 30.0, 1, &bend(0.0)).unwrap();
    atlas
}

/// One joint at rest, for the face.
fn face_atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    atlas
        .add_clip(
            STILL,
            1.0 / 30.0,
            1,
            &[rows_of(&Transform {
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })],
        )
        .unwrap();
    atlas
}

/// `tests/skin.rs`'s face: a head, a nose and two flattened ears, on one joint.
fn face() -> MeshData {
    let mut mesh = merged(&[
        (0.09, Vec3::ZERO, 1.0),
        (0.018, Vec3::new(0.0, -0.005, 0.088), 1.0),
        (0.03, Vec3::new(-0.088, 0.0, -0.01), 0.4),
        (0.03, Vec3::new(0.088, 0.0, -0.01), 0.4),
    ]);
    mesh.joints = vec![[0; 4]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    mesh
}

/// The face test's profile: family 2, path [1.2, 0.5, 0.3] mm.
fn face_skin() -> SkinProfile {
    SkinProfile {
        family: 2,
        mean_free_path_mm: [1.2, 0.5, 0.3],
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    }
}

/// A seed whose pedestrian wears row `row` of a table of `rows` rows.
fn seed_of(row: u16, rows: u16) -> u64 {
    let mut s = 7;
    loop {
        let seed = splitmix64(&mut s);
        if appearance_variant(seed, rows) == Some(row) {
            return seed;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The rig

/// A renderer with characters, crowds and lighting: a sun without shadows (with its cascade
/// when `shadows`), no AO, a black sky, so a pixel is the sun's direct light alone; the skin
/// model registered.
struct Rig {
    r: Renderer,
    crowds: Crowds,
    characters: Characters,
    lighting: LightingHandle,
    sun: LightDesc,
    grey: MaterialId,
    skin: MaterialId,
}

fn rig(shadows: bool) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let characters = feature.characters();
    let casters = feature.casters();
    r.add_feature(Box::new(feature)).expect("characters");
    let feature = LightingFeature::new().with_casters(casters);
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting");
    lighting.set_settings(LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        cascades: 1,
        shadow_distance_m: 12.0,
        shadow_resolution: 1024,
        ..LightingSettings::default()
    });
    lighting.set_sky(SkyLight {
        intensity_scale: 0.0,
        upper_hemisphere_color: [0.0; 3],
        lower_hemisphere_color: [0.0; 3],
    });
    let mut sun = LightDesc::directional(Vec3::new(1.0, -0.4, -0.5).normalize_or_zero(), 4.0);
    sun.casts_shadows = shadows;
    sun.contact_shadows = false;
    lighting.set_light(1, sun);
    let mut names = vec![LIT_HDR, GBUFFER_ALBEDO, GBUFFER_NORMAL, GBUFFER_EMISSIVE];
    if shadows {
        names.push(CASCADE_SHADOWS);
    }
    lighting.request_capture(&names);
    r.scene_mut().set_shading_models(vec![skin_shading_model()]);
    let grey = r.scene_mut().add_material(euc_renderer::MaterialParams {
        base_color: [GREY[0], GREY[1], GREY[2], 1.0],
        roughness: 0.5,
        ..euc_renderer::MaterialParams::default()
    });
    let skin = r.scene_mut().add_material(skin(0).standard_material());
    Some(Rig {
        r,
        crowds,
        characters,
        lighting,
        sun,
        grey,
        skin,
    })
}

/// A crowd mesh and its clip.
#[derive(Clone, Copy)]
struct Mesh {
    id: CrowdMeshId,
    clip: Option<CrowdClip>,
}

/// One frame's lighting captures.
struct Shot {
    hdr: Vec<[f32; 4]>,
    albedo: Vec<u8>,
    normal: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
}

impl Shot {
    fn model(&self, i: usize) -> (u8, u32) {
        decode_model_word(self.emissive[i][3])
    }

    fn albedo(&self, i: usize) -> [u8; 3] {
        [
            self.albedo[4 * i],
            self.albedo[4 * i + 1],
            self.albedo[4 * i + 2],
        ]
    }

    /// The pixels whose word is skin.
    fn skin_pixels(&self) -> Vec<bool> {
        (0..self.emissive.len())
            .map(|i| self.model(i).0 == SKIN_MODEL_ID)
            .collect()
    }
}

impl Rig {
    fn add_mesh(&mut self, mesh: &MeshData, atlas: AnimTexture, clip_key: u64) -> Mesh {
        let device = self.r.device().clone();
        let atlas_id = self.crowds.add_atlas(&device, atlas).unwrap();
        let id = self
            .crowds
            .add_mesh(&device, self.r.scene_mut(), mesh, atlas_id)
            .unwrap();
        Mesh {
            id,
            clip: self.crowds.clip(id, clip_key),
        }
    }

    /// Binds one row (outfit 0, untinted) with the outfit `[skin, grey]` to `mesh`.
    fn bind_head(&mut self, mesh: CrowdMeshId) {
        let t = CrowdVariantTable {
            version: 1,
            outfits: vec!["outfit_a".into()],
            variants: vec![CrowdVariant {
                outfit: 0,
                tint: (1.0, 1.0, 1.0),
            }],
        };
        let outfits = vec![vec![self.skin, self.grey]];
        let id = self
            .crowds
            .add_part_variants(self.r.scene(), &t, &outfits)
            .unwrap();
        self.crowds
            .set_variants(self.r.scene_mut(), mesh, Some(id))
            .unwrap();
    }

    /// A member of `mesh` at `position` turned by `facing`, posed at `phase`, wearing row 0.
    fn member(&mut self, mesh: Mesh, position: WorldPos, facing: f32, phase: f32) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    seed: Some(seed_of(0, 1)),
                    ..CrowdDesc::new(mesh.id, self.skin, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, mesh.clip, phase).unwrap();
        id
    }

    /// The headed bar's character twin (`spawn_parts([skin, grey])`), posed at `clip_key` and
    /// `phase` of the bar atlas.
    fn twin(
        &mut self,
        mesh: CharacterMeshId,
        position: WorldPos,
        facing: f32,
        clip_key: u64,
        phase: f32,
    ) -> CharacterId {
        let (skin, grey) = (self.skin, self.grey);
        let id = self
            .characters
            .spawn_parts(
                self.r.scene_mut(),
                CharacterDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    ..CharacterDesc::new(mesh, skin, position)
                },
                &[skin, grey],
            )
            .unwrap();
        let atlas = bar_atlas();
        let mut rows = Vec::new();
        atlas.sample_rows(atlas.clip(clip_key), phase, &mut rows);
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, &rows)
            .unwrap();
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

    fn capture(&mut self, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.set_debug_view(debug);
        let image = self
            .r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .unwrap()
            .to_rgba8()
            .unwrap();
        self.r.set_debug_view(DebugView::None);
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        image
    }

    /// Two frames, then the lighting captures of the last.
    fn shoot(&mut self, view: &View) -> Shot {
        self.frame(view);
        self.frame(view);
        self.read(view)
    }

    fn read(&self, view: &View) -> Shot {
        let device = self.r.device();
        let read = |name: &str| {
            self.lighting
                .read_capture(device, view.id, name)
                .expect(name)
        };
        Shot {
            hdr: read(LIT_HDR).to_f32().unwrap(),
            albedo: read(GBUFFER_ALBEDO).to_rgba8().unwrap(),
            normal: read(GBUFFER_NORMAL).to_f32().unwrap(),
            emissive: read(GBUFFER_EMISSIVE).to_f32().unwrap(),
        }
    }

    fn set_debug(&mut self, value: &str) {
        let value = value.to_string();
        self.r.apply_settings(&|key| match key {
            "r.char.debug_view" => Some(SettingValue::Text(value.clone())),
            _ => None,
        });
    }

    fn cascade(&self, view: &View) -> Vec<f32> {
        self.lighting
            .read_capture_layer(self.r.device(), view.id, CASCADE_SHADOWS, 0)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }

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
}

// ---------------------------------------------------------------------------------------------
// Views and measures

/// A view of `size` from 0.9 m in front of `target`, looking at it.
fn near(target: Vec3, size: u32) -> View {
    let t = at(
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z),
    );
    let eye = at(
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z) + 0.9,
    );
    View::perspective(ViewId(0), eye, 1.0, size, size).looking_at(t)
}

/// The head's posed centre: the swing clip's joint 1 at `phase`, turned by `facing` about Y.
fn head_centre(phase: f32, facing: f32) -> Vec3 {
    let atlas = bar_atlas();
    let mut rows = Vec::new();
    atlas.sample_rows(atlas.clip(SWING), phase, &mut rows);
    let r = rows[1];
    let p = Vec3::new(0.0, HEAD_Y, 0.0);
    let posed = Vec3::new(
        r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3],
        r[4] * p.x + r[5] * p.y + r[6] * p.z + r[7],
        r[8] * p.x + r[9] * p.y + r[10] * p.z + r[11],
    );
    Quat::from_axis_angle(Vec3::Y, facing).rotate(posed)
}

/// CHAR-25's renderer shadow view, looking down -Z at the bar from 5 m south.
fn shadow_view() -> View {
    View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 3.0, 10.0, 128)
}

fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .chunks(4)
        .zip(background.chunks(4))
        .map(|(a, b)| a != b)
        .collect()
}

fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|m| **m).count()
}

/// CHAR-07's `compare`.
fn compare(a: &[u8], a_cover: &[bool], b: &[u8], b_cover: &[bool]) -> (f32, u8) {
    let any = a_cover
        .iter()
        .zip(b_cover)
        .filter(|(x, y)| **x || **y)
        .count();
    let differ = a_cover.iter().zip(b_cover).filter(|(x, y)| x != y).count();
    let mut worst = 0u8;
    for (i, (x, y)) in a_cover.iter().zip(b_cover).enumerate() {
        if *x && *y {
            for c in 0..3 {
                worst = worst.max(a[i * 4 + c].abs_diff(b[i * 4 + c]));
            }
        }
    }
    (differ as f32 / any.max(1) as f32, worst)
}

/// The slot's error against `curvature_slot(1 / HEAD_R)`, in f16 steps of the expected slot.
fn slot_steps(w: f32) -> f32 {
    let slot = curvature_slot(1.0 / HEAD_R);
    let half = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(slot));
    let step = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(slot) + 1) - half;
    (w - half).abs() / step
}

fn oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

fn srgb_decode(byte: u8) -> f32 {
    let s = f32::from(byte) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// The world direction from pixel `(x, y)` towards the eye.
fn to_eye(view: &View, x: u32, y: u32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let ray = view
        .rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0));
    (ray * -1.0).normalize_or_zero()
}

/// One skin pixel against the skin model's CPU twin (`tests/skin.rs`'s `lit_face` loop).
struct FacePixel {
    nl: f32,
    got: [f32; 3],
    expected: [f32; 3],
}

impl FacePixel {
    fn error(&self) -> f32 {
        (0..3)
            .map(|c| {
                ((self.got[c] - self.expected[c]).abs() - FACE_FLOOR).max(0.0)
                    / self.expected[c].max(1e-6)
            })
            .fold(0.0, f32::max)
    }

    fn within(&self) -> bool {
        (0..3).all(|c| {
            (self.got[c] - self.expected[c]).abs() <= FACE_RELATIVE * self.expected[c] + FACE_FLOOR
        })
    }

    fn wrapped(&self) -> bool {
        self.nl < -0.02 && self.got[0] > 1e-3
    }
}

/// The CPU twin at each skin pixel of `shot` in `mask` (every skin pixel with `None`), for
/// `profile`'s path.
fn twin_pixels(
    rig: &Rig,
    view: &View,
    shot: &Shot,
    path: [f32; 3],
    mask: Option<&[bool]>,
) -> Vec<FacePixel> {
    let layer = skin_lut_layer(path);
    let l = rig.sun.direction.normalize_or_zero() * -1.0;
    let mut pixels = Vec::new();
    for y in 0..view.height {
        for x in 0..view.width {
            let i = (y * view.width + x) as usize;
            if shot.model(i).0 != SKIN_MODEL_ID || mask.is_some_and(|m| !m[i]) {
                continue;
            }
            let [nx, ny, roughness, slot] = shot.normal[i];
            let n = oct_decode([nx, ny]);
            let v = to_eye(view, x, y);
            let base = shot.albedo(i).map(srgb_decode);
            let falloff = skin_lut_sample(&layer, n.dot(l), slot);
            let specular = brdf_cos(
                n,
                v,
                l,
                &SurfaceParams {
                    base_color: [0.0; 3],
                    roughness,
                    metallic: 0.0,
                },
            );
            let expected = std::array::from_fn(|c| {
                let direct = base[c] / std::f32::consts::PI * falloff[c] + specular[c];
                direct * rig.sun.intensity * rig.sun.color[c]
            });
            let got = shot.hdr[i];
            pixels.push(FacePixel {
                nl: n.dot(l),
                got: [got[0], got[1], got[2]],
                expected,
            });
        }
    }
    pixels
}

/// The pixel `target` projects to in `view`.
fn pixel_of(view: &View, target: Vec3) -> usize {
    let p = view.view_proj(WorldPos::ORIGIN).clip_point(target);
    let x = ((p[0] / p[3] * 0.5 + 0.5) * view.width as f32) as u32;
    let y = ((0.5 - p[1] / p[3] * 0.5) * view.height as f32) as u32;
    (y * view.width + x) as usize
}

// ---------------------------------------------------------------------------------------------
// Coverage (CHAR-20's checker)

const MAP: u32 = 32;

fn checker(rig: &Rig) -> PartCoverage {
    let check = MAP / 4;
    let mut texels = Vec::new();
    for y in 0..MAP {
        for x in 0..MAP {
            let a = if (x / check + y / check).is_multiple_of(2) {
                255
            } else {
                0
            };
            texels.extend([255, 255, 255, a]);
        }
    }
    let texture: Texture = rig
        .r
        .device()
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.coverage",
                MAP,
                MAP,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&texels],
        )
        .unwrap();
    PartCoverage::cut(texture, 0.5)
}

// ---------------------------------------------------------------------------------------------
// Tests

#[test]
fn crowd_skin_is_validated_and_kept_per_member() {
    let Some(mut rig) = rig(false) else { return };
    let mesh = rig.add_mesh(&headed_bar(), bar_atlas(), STILL);
    rig.bind_head(mesh.id);
    let a = rig.member(mesh, at(-0.3, 0.0, 0.0), 0.0, 0.0);
    let b = rig.member(mesh, at(0.3, 0.0, 0.0), 0.0, 0.0);
    let unknown = CrowdId(999);
    // Refusals: the path first, then the member.
    for path in [[f32::NAN, 0.5, 0.3], [0.0, 0.5, 0.3], [-1.0, 0.5, 0.3]] {
        let bad = SkinProfile {
            mean_free_path_mm: path,
            ..skin(1)
        };
        assert!(matches!(
            rig.crowds.set_skin(a, Some(bad)),
            Err(CharacterError::InvalidSkin)
        ));
        assert!(matches!(
            rig.crowds.set_skin(unknown, Some(bad)),
            Err(CharacterError::InvalidSkin)
        ));
    }
    assert!(matches!(
        rig.crowds.set_skin(unknown, Some(skin(1))),
        Err(CharacterError::UnknownCrowd(x)) if x == unknown
    ));
    // Read-back, and `None` removes it.
    assert_eq!(rig.crowds.skin(a), None);
    rig.crowds.set_skin(a, Some(skin(1))).unwrap();
    assert_eq!(rig.crowds.skin(a), Some(skin(1)));
    rig.crowds.set_skin(a, None).unwrap();
    assert_eq!(rig.crowds.skin(a), None);
    // Batches: with no profile every batch is plain; with one, part 0's is skin.
    let view =
        View::perspective(ViewId(0), at(0.0, 1.2, 4.0), 1.0, 64, 64).looking_at(at(0.0, 1.2, 0.0));
    rig.frame(&view);
    let plain = rig.crowds.batches();
    let stats = rig.crowds.stats();
    assert!(plain.iter().all(|b| !b.skin));
    rig.crowds.set_skin(b, Some(skin(1))).unwrap();
    rig.frame(&view);
    let skinned = rig.crowds.batches();
    for batch in &skinned {
        assert_eq!(batch.skin, batch.part == 0, "{batch:?}");
    }
    let key = |b: &euc_char_render::CrowdRenderBatch| {
        (b.mesh, b.part, b.first_instance, b.instances, b.cut)
    };
    assert_eq!(
        plain.iter().map(key).collect::<Vec<_>>(),
        skinned.iter().map(key).collect::<Vec<_>>()
    );
    assert_eq!(rig.crowds.stats().batches, stats.batches);
    // A despawned member's id is refused.
    rig.crowds.despawn(rig.r.scene_mut(), b);
    assert!(matches!(
        rig.crowds.set_skin(b, Some(skin(1))),
        Err(CharacterError::UnknownCrowd(x)) if x == b
    ));
    // The table: a family's new path through the crowd is waited for by the characters.
    let long = SkinProfile {
        family: 6,
        mean_free_path_mm: [3.0, 1.5, 0.8],
        ..skin(6)
    };
    rig.crowds.set_skin(a, Some(long)).unwrap();
    rig.characters.wait_for_skin_lut();
    assert_eq!(rig.characters.skin_lut_pending(), 0);
}

#[test]
fn a_crowd_skin_part_writes_its_character_twin_s_word_and_curvature() {
    let (Some(mut crowd), Some(mut twin)) = (rig(false), rig(false)) else {
        return;
    };
    let mesh_data = headed_bar();
    let mesh = crowd.add_mesh(&mesh_data, bar_atlas(), SWING);
    crowd.bind_head(mesh.id);
    let device = twin.r.device().clone();
    let char_mesh = twin
        .characters
        .add_mesh(&device, twin.r.scene_mut(), &mesh_data)
        .unwrap();
    let mut worst = (0.0f32, 0u8, 0.0f32, 0.0f32);
    for (phase, facing) in [(0.3, 0.0), (0.71, 0.0), (0.3, 2.2), (0.55, -0.8)] {
        let view = near(head_centre(phase, facing), 128);
        let background = crowd.capture(&view, DebugView::Albedo);
        let _ = twin.capture(&view, DebugView::Albedo);
        let id = crowd.member(mesh, WorldPos::ORIGIN, facing, phase);
        crowd.crowds.set_skin(id, Some(skin(5))).unwrap();
        crowd.characters.wait_for_skin_lut();
        let character = twin.twin(char_mesh, WorldPos::ORIGIN, facing, SWING, phase);
        twin.characters.set_skin(character, Some(skin(5))).unwrap();
        twin.characters.wait_for_skin_lut();
        let mut shots = Vec::new();
        for debug in [DebugView::Albedo, DebugView::Normals, DebugView::Depth] {
            shots.push((crowd.capture(&view, debug), twin.capture(&view, debug)));
        }
        let dc = |d: &[u8]| -> Vec<bool> { d.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect() };
        let (a, b) = (dc(&shots[2].0), dc(&shots[2].1));
        assert!(count(&covered(&shots[0].0, &background)) > 0);
        for (k, (x, y)) in shots.iter().enumerate() {
            let (share, channel) = compare(x, &a, y, &b);
            worst.0 = worst.0.max(share);
            worst.1 = worst.1.max(channel);
            assert!(
                share <= 0.01,
                "{phase} {facing} capture {k}: {share} differ"
            );
            assert!(
                channel <= 2,
                "{phase} {facing} capture {k}: channels by {channel}"
            );
        }
        // Words and slots, from the G-buffer of a frame of each.
        let (sc, st) = (crowd.shoot(&view), twin.shoot(&view));
        let head = st.skin_pixels();
        assert!(
            count(&head) > 400,
            "{phase} {facing}: head of {} pixels",
            count(&head)
        );
        let (mut both, mut differ) = (0, 0);
        for i in 0..a.len() {
            if !(a[i] && b[i]) {
                continue;
            }
            both += 1;
            if sc.model(i) != st.model(i) {
                differ += 1;
            }
            for shot in [&sc, &st] {
                match shot.model(i) {
                    (0, 0) => {}
                    word => assert_eq!(word, (SKIN_MODEL_ID, 5), "{phase} {facing} pixel {i}"),
                }
            }
        }
        let words = differ as f32 / both.max(1) as f32;
        worst.2 = worst.2.max(words);
        assert!(words <= 0.01, "{phase} {facing}: words differ on {words}");
        for shot in [&sc, &st] {
            for i in 0..head.len() {
                if shot.model(i).0 == SKIN_MODEL_ID {
                    let steps = slot_steps(shot.normal[i][3]);
                    worst.3 = worst.3.max(steps);
                    assert!(
                        steps <= 1.0,
                        "{phase} {facing} pixel {i}: slot {steps} steps off"
                    );
                }
            }
        }
        crowd.crowds.despawn(crowd.r.scene_mut(), id);
        twin.characters.despawn(twin.r.scene_mut(), character);
    }
    println!(
        "crowd skin part against its character twin: {:.4} of covered pixels differ, channels by {}, words differ on {:.4}, slot within {:.2} f16 steps",
        worst.0, worst.1, worst.2, worst.3
    );
}

#[test]
fn a_lit_crowd_face_matches_the_skin_model_twin() {
    let Some(mut rig) = rig(false) else { return };
    let mesh = rig.add_mesh(&face(), face_atlas(), STILL);
    let material = rig
        .r
        .scene_mut()
        .add_material(face_skin().standard_material());
    let id = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(mesh.id, material, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.crowds.set_frame(id, mesh.clip, 0.0).unwrap();
    rig.crowds.set_skin(id, Some(face_skin())).unwrap();
    rig.characters.wait_for_skin_lut();
    let view =
        View::perspective(ViewId(0), at(0.05, 0.03, 0.4), 1.0, 64, 64).looking_at(WorldPos::ORIGIN);
    let shot = rig.shoot(&view);
    let pixels = twin_pixels(&rig, &view, &shot, face_skin().mean_free_path_mm, None);
    let worst = pixels.iter().map(FacePixel::error).fold(0.0, f32::max);
    for p in &pixels {
        assert!(
            p.within(),
            "got {:?}, expected {:?} (n·l {})",
            p.got,
            p.expected,
            p.nl
        );
    }
    let wrapped = pixels.iter().filter(|p| p.wrapped()).count();
    assert!(pixels.len() > 400, "{} skin pixels", pixels.len());
    assert!(wrapped > 5, "{wrapped} pixels lit past the terminator");
    // The same face as a character, in a run of its own.
    let Some(mut other) = rig_for_character() else {
        return;
    };
    let device = other.r.device().clone();
    let char_mesh = other
        .characters
        .add_mesh(&device, other.r.scene_mut(), &face())
        .unwrap();
    let material = other
        .r
        .scene_mut()
        .add_material(face_skin().standard_material());
    let character = other
        .characters
        .spawn(
            other.r.scene_mut(),
            CharacterDesc::new(char_mesh, material, WorldPos::ORIGIN),
        )
        .unwrap();
    other
        .characters
        .set_pose(
            other.r.scene_mut(),
            character,
            &[euc_renderer::Mat4::IDENTITY],
        )
        .unwrap();
    other
        .characters
        .set_skin(character, Some(face_skin()))
        .unwrap();
    other.characters.wait_for_skin_lut();
    let theirs = count(&other.shoot(&view).skin_pixels());
    let ours = pixels.len();
    assert!(
        (ours as f32 - theirs as f32).abs() <= 0.01 * theirs as f32,
        "{ours} crowd skin pixels against {theirs} as a character"
    );
    println!(
        "crowd face against the skin model twin: worst relative error {worst:.5}, {ours} skin pixels ({theirs} as a character), {wrapped} past the terminator"
    );
}

fn rig_for_character() -> Option<Rig> {
    rig(false)
}

/// The captures the bytes test compares: Albedo, Normals, Depth, Emissive and InstanceIds of
/// `main`, the renderer's shadow view and the cascade.
fn shots(rig: &mut Rig, main: &View) -> (Vec<Vec<u8>>, Vec<f32>, Vec<f32>, Shot) {
    let mut images = Vec::new();
    for debug in [
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::Depth,
        DebugView::Emissive,
        DebugView::InstanceIds,
    ] {
        images.push(rig.capture(main, debug));
    }
    let shadow = shadow_view();
    rig.r
        .render(&FrameInput {
            views: &[main.clone(), shadow.clone()],
            time: 0.0,
        })
        .unwrap();
    let depth = rig.shadow_depth(shadow.id);
    let cascade = rig.cascade(main);
    let gbuffer = rig.read(main);
    (images, depth, cascade, gbuffer)
}

#[test]
fn crowd_skin_leaves_every_other_byte_alone() {
    let main = View::perspective(ViewId(0), at(0.0, 1.2, 4.0), 1.0, 192, 192)
        .looking_at(at(0.0, 1.2, 0.0));
    // First: no profile, never given one, and given one then `None`, with the debug view off
    // and `profile`.
    for debug in ["off", "profile"] {
        let mut runs = Vec::new();
        for given in [false, true] {
            let Some(mut rig) = rig(true) else { return };
            let mesh = rig.add_mesh(&headed_bar(), bar_atlas(), STILL);
            rig.bind_head(mesh.id);
            let id = rig.member(mesh, WorldPos::ORIGIN, 0.0, 0.0);
            rig.set_debug(debug);
            if given {
                rig.crowds.set_skin(id, Some(skin(4))).unwrap();
                rig.frame(&main);
                rig.crowds.set_skin(id, None).unwrap();
            }
            let s = shots(&mut rig, &main);
            let batches = rig.crowds.batches();
            assert!(batches.iter().all(|b| !b.skin));
            runs.push((s, batches, rig.crowds.shadow_stats()));
        }
        assert!(runs[0].0 .0 == runs[1].0 .0, "{debug}: captures differ");
        let words = |s: &Shot| -> Vec<(u32, u32)> {
            s.emissive
                .iter()
                .zip(&s.normal)
                .map(|(e, n)| (e[3].to_bits(), n[3].to_bits()))
                .collect()
        };
        assert!(
            words(&runs[0].0 .3) == words(&runs[1].0 .3),
            "{debug}: words differ"
        );
        assert!(runs[0].0 .1 == runs[1].0 .1, "{debug}: shadow view differs");
        assert!(runs[0].0 .2 == runs[1].0 .2, "{debug}: cascade differs");
        assert_eq!(runs[0].1, runs[1].1);
        assert_eq!(runs[0].2, runs[1].2);
    }
    // Then: A and B side by side, C (the split bar) apart; A with a profile and without.
    let mut runs = Vec::new();
    for skinned in [true, false] {
        let Some(mut rig) = rig(true) else { return };
        let mesh = rig.add_mesh(&headed_bar(), bar_atlas(), STILL);
        rig.bind_head(mesh.id);
        let split = rig.add_mesh(&split_bar(), bar_atlas(), STILL);
        let a = rig.member(mesh, at(-0.5, 0.0, 0.0), 0.0, 0.0);
        let _b = rig.member(mesh, at(0.5, 0.0, 0.0), 0.0, 0.0);
        let c = rig
            .crowds
            .spawn(
                rig.r.scene_mut(),
                CrowdDesc::new(split.id, rig.grey, at(1.5, 0.0, -1.0)),
            )
            .unwrap();
        rig.crowds.set_frame(c, split.clip, 0.0).unwrap();
        if skinned {
            rig.crowds.set_skin(a, Some(skin(4))).unwrap();
            rig.characters.wait_for_skin_lut();
        }
        let s = shots(&mut rig, &main);
        let batches = rig.crowds.batches();
        if skinned {
            let head = batches.iter().find(|b| b.mesh == mesh.id && b.part == 0);
            assert_eq!(head.map(|b| (b.skin, b.instances)), Some((true, 2)));
        }
        let c_batches: Vec<_> = batches.into_iter().filter(|b| b.mesh == split.id).collect();
        runs.push((s, c_batches));
    }
    // A's pixels: where the G-buffer's word is skin in the run with the profile; every other
    // pixel of every capture, and of the G-buffer's word and slot, is the same.
    let ((with, with_depth, with_cascade, with_g), with_c) = &runs[0];
    let ((without, without_depth, without_cascade, without_g), without_c) = &runs[1];
    let a_pixels = with_g.skin_pixels();
    assert!(count(&a_pixels) > 0, "A's skin is in the G-buffer");
    let gbuffer_outside = (0..a_pixels.len())
        .filter(|&k| {
            !a_pixels[k]
                && (with_g.emissive[k][3].to_bits() != without_g.emissive[k][3].to_bits()
                    || with_g.normal[k][3].to_bits() != without_g.normal[k][3].to_bits())
        })
        .count();
    assert_eq!(
        gbuffer_outside, 0,
        "words or slots outside A's skin changed"
    );
    let mut outside = 0;
    for (x, y) in with.iter().zip(without) {
        for k in 0..a_pixels.len() {
            if !a_pixels[k] && x[k * 4..k * 4 + 4] != y[k * 4..k * 4 + 4] {
                outside += 1;
            }
        }
    }
    let inside = (0..a_pixels.len())
        .filter(|&k| a_pixels[k] && with[0][k * 4..k * 4 + 4] != without[0][k * 4..k * 4 + 4])
        .count();
    assert_eq!(outside, 0, "pixels outside A's skin changed");
    assert!(with_depth == without_depth, "the shadow view changed");
    assert!(with_cascade == without_cascade, "the cascade changed");
    assert_eq!(with_c, without_c);
    println!(
        "A's skin: {} pixels change word, {inside} change albedo, 0 outside; shadow view and cascade unchanged",
        count(&a_pixels)
    );
}

#[test]
fn a_cut_skin_part_keeps_its_cut_and_its_word() {
    let (Some(mut crowd), Some(mut twin)) = (rig(false), rig(false)) else {
        return;
    };
    let mesh_data = headed_bar();
    let mesh = crowd.add_mesh(&mesh_data, bar_atlas(), STILL);
    crowd.bind_head(mesh.id);
    let device = twin.r.device().clone();
    let char_mesh = twin
        .characters
        .add_mesh(&device, twin.r.scene_mut(), &mesh_data)
        .unwrap();
    let view = near(Vec3::new(0.0, HEAD_Y, 0.0), 128);
    // The uncut head in each, to measure the cut against.
    let id = crowd.member(mesh, WorldPos::ORIGIN, 0.0, 0.0);
    crowd.crowds.set_skin(id, Some(skin(5))).unwrap();
    crowd.characters.wait_for_skin_lut();
    let character = twin.twin(char_mesh, WorldPos::ORIGIN, 0.0, STILL, 0.0);
    twin.characters.set_skin(character, Some(skin(5))).unwrap();
    twin.characters.wait_for_skin_lut();
    let uncut = (
        crowd.shoot(&view).skin_pixels(),
        twin.shoot(&view).skin_pixels(),
    );
    assert!(count(&uncut.1) > 400, "head of {} pixels", count(&uncut.1));
    let (cc, tc) = (checker(&crowd), checker(&twin));
    crowd
        .crowds
        .set_part_coverage(mesh.id, 0, Some(cc))
        .unwrap();
    twin.characters
        .set_part_coverage(character, 0, Some(tc))
        .unwrap();
    let mut shots = Vec::new();
    for debug in [DebugView::Albedo, DebugView::Normals, DebugView::Depth] {
        shots.push((crowd.capture(&view, debug), twin.capture(&view, debug)));
    }
    let dc = |d: &[u8]| -> Vec<bool> { d.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect() };
    let (a, b) = (dc(&shots[2].0), dc(&shots[2].1));
    for (k, (x, y)) in shots.iter().enumerate() {
        let (share, channel) = compare(x, &a, y, &b);
        assert!(share <= 0.01, "capture {k}: {share} differ");
        assert!(channel <= 2, "capture {k}: channels by {channel}");
    }
    let (sc, st) = (crowd.shoot(&view), twin.shoot(&view));
    let mut kept = Vec::new();
    for (shot, head) in [(&sc, &uncut.0), (&st, &uncut.1)] {
        let n = count(head);
        let mut k = 0;
        for (i, &in_head) in head.iter().enumerate() {
            if in_head && shot.model(i).0 == SKIN_MODEL_ID {
                k += 1;
                assert_eq!(shot.model(i), (SKIN_MODEL_ID, 5));
                assert!(slot_steps(shot.normal[i][3]) <= 1.0, "pixel {i}: slot");
            }
        }
        let share = k as f32 / n as f32;
        assert!((0.3..=0.7).contains(&share), "the cut keeps {share}");
        kept.push(share);
    }
    let batch = crowd
        .crowds
        .batches()
        .into_iter()
        .find(|b| b.part == 0)
        .unwrap();
    assert!(batch.cut && batch.skin, "{batch:?}");
    println!(
        "cut skin head: crowd keeps {:.3}, twin {:.3}",
        kept[0], kept[1]
    );
}

/// An ECS pedestrian of the headed bar at `position`, still, in crowd form, with `skin`.
fn pedestrian(
    rig: &Rig,
    world: &mut World,
    (mesh, char_mesh): (CrowdMeshId, CharacterMeshId),
    position: WorldPos,
    skin: Option<SkinProfile>,
) -> Entity {
    let e = world.spawn();
    world
        .insert(e, SkinnedCharacter::new(char_mesh, rig.skin))
        .unwrap();
    let atlas = bar_atlas();
    let mut rows = Vec::new();
    atlas.sample_rows(atlas.clip(STILL), 0.0, &mut rows);
    world.insert(e, CharacterPose { rows }).unwrap();
    world
        .insert(
            e,
            CrowdCharacter {
                seed: Some(seed_of(0, 1)),
                ..CrowdCharacter::new(mesh, rig.skin)
            },
        )
        .unwrap();
    world
        .insert(
            e,
            WorldTransform {
                position,
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    world.insert(e, still_frame()).unwrap();
    if let Some(skin) = skin {
        world.insert(e, CharacterSkin(skin)).unwrap();
    }
    e
}

fn still_frame() -> CrowdFrame {
    CrowdFrame {
        clip_key: STILL,
        phase: 0.0,
        facing: 0.0,
    }
}

#[test]
fn a_promoted_pedestrian_keeps_its_family() {
    let Some(mut rig) = rig(false) else { return };
    let mesh_data = headed_bar();
    let mesh = rig.add_mesh(&mesh_data, bar_atlas(), STILL);
    rig.bind_head(mesh.id);
    let device = rig.r.device().clone();
    let char_mesh = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &mesh_data)
        .unwrap();
    let families: [Option<u8>; 5] = [Some(3), Some(7), Some(11), Some(15), None];
    let xs = [-0.6f32, -0.3, 0.0, 0.3, 0.6];
    let mut world = World::new(WorldDesc::default());
    let entities: Vec<Entity> = families
        .iter()
        .zip(xs)
        .map(|(f, x)| {
            pedestrian(
                &rig,
                &mut world,
                (mesh.id, char_mesh),
                at(f64::from(x), 0.0, 0.0),
                f.map(skin),
            )
        })
        .collect();
    let view = View::perspective(ViewId(0), at(0.0, HEAD_Y.into(), 1.6), 1.0, 192, 192)
        .looking_at(at(0.0, HEAD_Y.into(), 0.0));
    let centres: Vec<usize> = xs
        .iter()
        .map(|&x| pixel_of(&view, Vec3::new(x, HEAD_Y, HEAD_R * 0.5)))
        .collect();
    rig.characters.wait_for_skin_lut();
    let shoot = |rig: &mut Rig, world: &World| {
        rig.r.extract(world);
        rig.frame(&view);
        rig.r.extract(world);
        rig.frame(&view);
        rig.read(&view)
    };
    let mut mismatches = 0;
    let mut promotions = 0;
    let (mut last_crowd, mut first_character) = (None, None);
    for crowd in [true, false, true, false, true] {
        for &e in &entities {
            if crowd {
                world.insert(e, still_frame()).unwrap();
            } else {
                world.remove::<CrowdFrame>(e).unwrap();
            }
        }
        if !crowd {
            promotions += entities.len();
        }
        let shot = shoot(&mut rig, &world);
        for (k, f) in families.iter().enumerate() {
            let want = f.map_or((0, 0), |f| (SKIN_MODEL_ID, u32::from(f)));
            if shot.model(centres[k]) != want {
                mismatches += 1;
            }
        }
        // The family-7 head's pixels on the last crowd frame and the first character frame.
        let head = (0..shot.emissive.len())
            .map(|i| shot.model(i) == (SKIN_MODEL_ID, 7))
            .collect::<Vec<_>>();
        let pixels = twin_pixels(&rig, &view, &shot, skin(7).mean_free_path_mm, Some(&head));
        if crowd && last_crowd.is_none() {
            last_crowd = Some(pixels);
        } else if !crowd && first_character.is_none() {
            first_character = Some(pixels);
        }
    }
    assert_eq!(mismatches, 0, "{mismatches} family mismatches");
    for (form, pixels) in [("crowd", &last_crowd), ("character", &first_character)] {
        let pixels = pixels.as_ref().unwrap();
        assert!(!pixels.is_empty(), "{form}: no family-7 head");
        for p in pixels {
            assert!(
                p.within(),
                "{form}: got {:?}, expected {:?}",
                p.got,
                p.expected
            );
        }
    }
    // As a crowd body: family 9 shows the next frame, and no component shows the standard model.
    let e = entities[1];
    world.insert(e, CharacterSkin(skin(9))).unwrap();
    rig.characters.wait_for_skin_lut();
    let shot = shoot(&mut rig, &world);
    assert_eq!(shot.model(centres[1]), (SKIN_MODEL_ID, 9));
    world.remove::<CharacterSkin>(e).unwrap();
    let shot = shoot(&mut rig, &world);
    assert_eq!(shot.model(centres[1]), (0, 0));
    println!(
        "{promotions} promotions, {mismatches} family mismatches; the family-7 head is within the twin's bound on the last crowd frame ({} pixels) and the first character frame ({} pixels)",
        last_crowd.map_or(0, |p| p.len()),
        first_character.map_or(0, |p| p.len())
    );
}

#[test]
fn profile_colours_crowd_skin_by_family() {
    let Some(mut rig) = rig(false) else { return };
    let mesh_data = headed_bar();
    let mesh = rig.add_mesh(&mesh_data, bar_atlas(), STILL);
    rig.bind_head(mesh.id);
    let device = rig.r.device().clone();
    let char_mesh = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &mesh_data)
        .unwrap();
    let xs = [-0.6f32, -0.2, 0.2, 0.6];
    let two = rig.member(mesh, at(f64::from(xs[0]), 0.0, 0.0), 0.0, 0.0);
    let nine = rig.member(mesh, at(f64::from(xs[1]), 0.0, 0.0), 0.0, 0.0);
    let _plain = rig.member(mesh, at(f64::from(xs[2]), 0.0, 0.0), 0.0, 0.0);
    rig.crowds.set_skin(two, Some(skin(2))).unwrap();
    rig.crowds.set_skin(nine, Some(skin(9))).unwrap();
    let character = rig.twin(char_mesh, at(f64::from(xs[3]), 0.0, 0.0), 0.0, STILL, 0.0);
    rig.characters.set_skin(character, Some(skin(2))).unwrap();
    rig.characters.wait_for_skin_lut();
    let view = View::perspective(ViewId(0), at(0.0, HEAD_Y.into(), 1.6), 1.0, 192, 192)
        .looking_at(at(0.0, HEAD_Y.into(), 0.0));
    let centre = |x: f32| pixel_of(&view, Vec3::new(x, HEAD_Y, HEAD_R * 0.5));
    let before = rig.shoot(&view).albedo;
    rig.set_debug("profile");
    let shot = rig.shoot(&view);
    let (a, b, plain, c) = (
        shot.albedo(centre(xs[0])),
        shot.albedo(centre(xs[1])),
        shot.albedo(centre(xs[2])),
        shot.albedo(centre(xs[3])),
    );
    assert_eq!(shot.model(centre(xs[0])), (SKIN_MODEL_ID, 2));
    assert_eq!(shot.model(centre(xs[3])), (SKIN_MODEL_ID, 2));
    assert!(
        (0..3).all(|k| a[k].abs_diff(c[k]) <= 2),
        "family 2: crowd {a:?}, character {c:?}"
    );
    assert_ne!(a, b, "families 2 and 9 have their own colours");
    assert!(plain.iter().all(|v| v.abs_diff(188) <= 2), "grey {plain:?}");
    rig.set_debug("off");
    let after = rig.shoot(&view).albedo;
    assert!(before == after, "`off` restores the crowd's own albedo");
    println!(
        "profile: family 2 crowd {a:?}, character {c:?}; family 9 {b:?}; no profile {plain:?}"
    );
}
