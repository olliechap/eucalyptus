//! The skin shading model (CHAR-02) on whatever adapter is present (lavapipe here): the model
//! word and curvature slot a skinned character writes, standard frames unchanged by
//! registering the model, a lit face against the CPU twin of the model, and the profile debug
//! view. Each test returns early when there is no adapter.

use euc_char_render::{
    curvature_slot, skin_lut_layer, skin_lut_sample, skin_shading_model, CharacterDesc,
    CharacterFeature, CharacterId, Characters, SkinProfile, SKIN_MODEL_ID,
};
use euc_lighting::units::{brdf_cos, SurfaceParams};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    decode_model_word, FrameInput, InstanceDesc, Mat4, Mat4Ext, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId, GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

/// The face test's bound: the worst relative error measured on lavapipe (0.26 %, the f16
/// rounding of the HDR target and the table) times 1.3, as `euc_materials`' visibility-buffer
/// tests set theirs, and a floor well above the worst absolute error left after it (6e-8).
const FACE_RELATIVE: f32 = 0.0034;
const FACE_FLOOR: f32 = 1e-4;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer with characters and lighting: a sun from the upper left without shadows, no AO,
/// no reflections but the (black) sky, so each pixel is the sun's direct light alone.
struct Rig {
    r: Renderer,
    characters: Characters,
    lighting: LightingHandle,
    sun: LightDesc,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        r.add_feature(Box::new(feature)).expect("characters");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&[LIT_HDR, GBUFFER_ALBEDO, GBUFFER_NORMAL, GBUFFER_EMISSIVE]);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            reflections: ReflectionMethod::Probes,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        lighting.set_sky(SkyLight {
            intensity_scale: 0.0,
            upper_hemisphere_color: [0.0; 3],
            lower_hemisphere_color: [0.0; 3],
        });
        let mut sun = LightDesc::directional(Vec3::new(1.0, -0.4, -0.5).normalize_or_zero(), 4.0);
        sun.casts_shadows = false;
        sun.contact_shadows = false;
        lighting.set_light(1, sun);
        Some(Self {
            r,
            characters,
            lighting,
            sun,
        })
    }

    /// Spawns a character of `mesh` (made skinned to one joint) at `position`, with `skin`.
    fn spawn(
        &mut self,
        mesh: &MeshData,
        position: WorldPos,
        skin: Option<SkinProfile>,
    ) -> CharacterId {
        let mut mesh = mesh.clone();
        mesh.joints = vec![[0; 4]; mesh.positions.len()];
        mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
        let device = self.r.device().clone();
        let mesh = self
            .characters
            .add_mesh(&device, self.r.scene_mut(), &mesh)
            .unwrap();
        let profile = skin.unwrap_or(SkinProfile::with_albedo([0.7, 0.5, 0.4]));
        let material = self.r.scene_mut().add_material(profile.standard_material());
        let id = self
            .characters
            .spawn(
                self.r.scene_mut(),
                CharacterDesc::new(mesh, material, position),
            )
            .unwrap();
        self.characters
            .set_pose(self.r.scene_mut(), id, &[Mat4::IDENTITY])
            .unwrap();
        self.characters.set_skin(id, skin).unwrap();
        self.characters.wait_for_skin_lut();
        id
    }

    /// A static standard cube beside the characters.
    fn cube(&mut self, position: WorldPos) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.1))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(MaterialParams {
            base_color: [0.3, 0.6, 0.9, 1.0],
            roughness: 0.3,
            metallic: 1.0,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(geometry, position);
        desc.material = material;
        scene.spawn(desc).unwrap();
    }

    fn shoot(&mut self, view: &View) -> Shot {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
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
}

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

    fn bits(&self) -> (Vec<u32>, Vec<u8>, Vec<u32>, Vec<u32>) {
        let flat = |v: &[[f32; 4]]| v.iter().flatten().map(|f| f.to_bits()).collect();
        (
            flat(&self.hdr),
            self.albedo.clone(),
            flat(&self.normal),
            flat(&self.emissive),
        )
    }
}

fn camera(eye: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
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

/// A UV sphere of `radius`, counter-clockwise from outside, without pole slivers.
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

/// `parts` merged into one mesh: (sphere radius, centre, squash along Z).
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

#[test]
fn skin_word_carries_family_and_curvature() {
    let Some(mut rig) = Rig::new() else { return };
    rig.r
        .scene_mut()
        .set_shading_models(vec![skin_shading_model()]);
    let skin = SkinProfile {
        family: 5,
        ..SkinProfile::with_albedo([0.8, 0.55, 0.45])
    };
    let sphere = merged(&[(0.05, Vec3::ZERO, 1.0)]);
    rig.spawn(&sphere, WorldPos::ORIGIN, Some(skin));
    let shot = rig.shoot(&camera(at(0.0, 0.0, 0.2)));
    // r = 0.05 m: curvature 20/m, slot 0.05, within one f16 step.
    let slot = curvature_slot(20.0);
    let mut skinned = 0;
    for i in 0..shot.normal.len() {
        match shot.model(i) {
            (0, 0) => continue,
            (id, param) => {
                assert_eq!((id, param), (SKIN_MODEL_ID, 5), "word at {i}");
                let w = shot.normal[i][3];
                let half = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(slot));
                let step = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(slot) + 1) - half;
                assert!(
                    (w - half).abs() <= step,
                    "slot {w} at {i}, expected {half} (one f16 step {step})"
                );
                skinned += 1;
            }
        }
    }
    assert!(skinned > 500, "{skinned} skin pixels");
}

#[test]
fn registering_a_model_leaves_standard_frames_identical() {
    let render = |models: bool| {
        let mut rig = Rig::new()?;
        if models {
            rig.r
                .scene_mut()
                .set_shading_models(vec![skin_shading_model()]);
        }
        let sphere = merged(&[(0.08, Vec3::ZERO, 1.0)]);
        rig.spawn(&sphere, at(-0.06, 0.0, 0.0), None);
        rig.cube(at(0.1, 0.0, -0.05));
        let shot = rig.shoot(&camera(at(0.0, 0.1, 0.4)));
        assert!((0..shot.emissive.len()).all(|i| shot.model(i) == (0, 0)));
        Some(shot.bits())
    };
    let Some(before) = render(false) else { return };
    let after = render(true).unwrap();
    assert!(
        before == after,
        "registering the skin model changed a standard frame"
    );
}

/// One skin pixel of the lit face: `n·l`, the frame's colour and the twin's.
struct FacePixel {
    x: u32,
    y: u32,
    nl: f32,
    slot: f32,
    got: [f32; 3],
    expected: [f32; 3],
}

impl FacePixel {
    fn within(&self, c: usize) -> bool {
        (self.got[c] - self.expected[c]).abs() <= FACE_RELATIVE * self.expected[c] + FACE_FLOOR
    }

    /// Past the terminator, scattering still brings red light.
    fn wrapped(&self) -> bool {
        self.nl < -0.02 && self.got[0] > 1e-3
    }
}

/// A head with a nose and two flattened ears in skin family 2, lit by the sun alone (with its
/// shadow map when `shadows`, and a cube in its way when `occluder`), and the CPU twin of the
/// skin model at each skin pixel.
fn lit_face(shadows: bool, occluder: bool) -> Option<Vec<FacePixel>> {
    let mut rig = Rig::new()?;
    if shadows {
        rig.sun.casts_shadows = true;
        rig.lighting.set_light(1, rig.sun);
    }
    if occluder {
        // Between the sun and the face.
        rig.cube(at(-0.3, 0.12, 0.15));
    }
    rig.r
        .scene_mut()
        .set_shading_models(vec![skin_shading_model()]);
    let skin = SkinProfile {
        family: 2,
        mean_free_path_mm: [1.2, 0.5, 0.3],
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    };
    let face = merged(&[
        (0.09, Vec3::ZERO, 1.0),
        (0.018, Vec3::new(0.0, -0.005, 0.088), 1.0),
        (0.03, Vec3::new(-0.088, 0.0, -0.01), 0.4),
        (0.03, Vec3::new(0.088, 0.0, -0.01), 0.4),
    ]);
    rig.spawn(&face, WorldPos::ORIGIN, Some(skin));
    let view = camera(at(0.05, 0.03, 0.4));
    let shot = rig.shoot(&view);
    let layer = skin_lut_layer(skin.mean_free_path_mm);
    let l = rig.sun.direction.normalize_or_zero() * -1.0;
    let mut pixels = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            if shot.model(i).0 != SKIN_MODEL_ID {
                continue;
            }
            let [nx, ny, roughness, slot] = shot.normal[i];
            let n = oct_decode([nx, ny]);
            let v = to_eye(&view, x, y);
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
                x,
                y,
                nl: n.dot(l),
                slot,
                got: [got[0], got[1], got[2]],
                expected,
            });
        }
    }
    Some(pixels)
}

#[test]
fn lit_face_matches_the_skin_model_twin() {
    let Some(pixels) = lit_face(false, false) else {
        return;
    };
    for p in &pixels {
        for c in 0..3 {
            assert!(
                p.within(c),
                "pixel {},{} channel {c}: got {}, expected {} (n·l {}, slot {})",
                p.x,
                p.y,
                p.got[c],
                p.expected[c],
                p.nl,
                p.slot
            );
        }
    }
    let wrapped = pixels.iter().filter(|p| p.wrapped()).count();
    assert!(pixels.len() > 400, "{} skin pixels", pixels.len());
    assert!(wrapped > 5, "{wrapped} pixels lit past the terminator");
}

/// One face frame with the sun's shadow map on (review note N7). Pre-integrated skin can lose
/// its wrap where the shadow map clips the band past the terminator. At face scale the
/// cascades' slope-scaled bias keeps the head from shadowing its own terminator, so the frame
/// still matches the twin and keeps its wrap; a cube between the sun and the face shows the
/// shadow does reach skin pixels.
#[test]
fn shadowed_face_keeps_the_twin_and_its_wrap() {
    let (Some(open), Some(shadowed), Some(blocked)) = (
        lit_face(false, false),
        lit_face(true, false),
        lit_face(true, true),
    ) else {
        return;
    };
    assert_eq!(open.len(), shadowed.len(), "the same skin pixels");
    for p in &shadowed {
        assert!(
            (0..3).all(|c| p.within(c)),
            "pixel {},{}: got {:?}, expected {:?} (n·l {})",
            p.x,
            p.y,
            p.got,
            p.expected,
            p.nl
        );
    }
    let wrapped = shadowed.iter().filter(|p| p.wrapped()).count();
    assert!(wrapped > 5, "{wrapped} pixels lit past the terminator");
    let red = |pixels: &[FacePixel]| -> f32 { pixels.iter().map(|p| p.got[0]).sum() };
    assert!(
        red(&blocked) < 0.5 * red(&shadowed),
        "the cube's shadow falls on the skin: {} against {}",
        red(&blocked),
        red(&shadowed)
    );
}

#[test]
fn profile_debug_view_colours_by_family() {
    let Some(mut rig) = Rig::new() else { return };
    rig.r
        .scene_mut()
        .set_shading_models(vec![skin_shading_model()]);
    let sphere = merged(&[(0.05, Vec3::ZERO, 1.0)]);
    let family = |family| SkinProfile {
        family,
        ..SkinProfile::with_albedo([0.7, 0.5, 0.4])
    };
    rig.spawn(&sphere, at(-0.12, 0.0, 0.0), Some(family(2)));
    rig.spawn(&sphere, at(0.0, 0.0, 0.0), Some(family(9)));
    rig.spawn(&sphere, at(0.12, 0.0, 0.0), None);
    rig.r.apply_settings(&|key| match key {
        "r.char.debug_view" => Some(SettingValue::Text("profile".into())),
        _ => None,
    });
    let view = camera(at(0.0, 0.0, 0.35));
    let shot = rig.shoot(&view);
    let centre = |x: f32| {
        let p = view
            .view_proj(WorldPos::ORIGIN)
            .clip_point(Vec3::new(x, 0.0, 0.05));
        let px = ((p[0] / p[3] * 0.5 + 0.5) * SIZE as f32) as u32;
        (SIZE / 2 * SIZE + px) as usize
    };
    let (a, b, plain) = (centre(-0.12), centre(0.0), centre(0.12));
    assert_eq!(shot.model(a), (SKIN_MODEL_ID, 2));
    assert_eq!(shot.model(b), (SKIN_MODEL_ID, 9));
    assert_eq!(shot.model(plain), (0, 0));
    assert_ne!(
        shot.albedo(a),
        shot.albedo(b),
        "families have their own colours"
    );
    // A character without skin is the neutral grey.
    let grey = shot.albedo(plain);
    assert!(grey.iter().all(|c| c.abs_diff(188) <= 2), "grey {grey:?}");
}

/// `r.debug_view` `shading_model` (review note N10): grey where the standard model is, and a
/// colour per model id, brighter for a larger parameter.
#[test]
fn shading_model_debug_view_colours_by_model() {
    let Some(mut rig) = Rig::new() else { return };
    rig.r
        .scene_mut()
        .set_shading_models(vec![skin_shading_model()]);
    let sphere = merged(&[(0.05, Vec3::ZERO, 1.0)]);
    let family = |family| SkinProfile {
        family,
        ..SkinProfile::with_albedo([0.7, 0.5, 0.4])
    };
    rig.spawn(&sphere, at(-0.12, 0.0, 0.0), Some(family(2)));
    rig.spawn(&sphere, at(0.0, 0.0, 0.0), Some(family(12)));
    rig.spawn(&sphere, at(0.12, 0.0, 0.0), None);
    rig.r.apply_settings(&|key| match key {
        "r.debug_view" => Some(SettingValue::Text("shading_model".into())),
        _ => None,
    });
    let view = camera(at(0.0, 0.0, 0.35));
    rig.shoot(&view);
    let image = rig.r.capture(view.id).unwrap().to_rgba8().unwrap();
    let colour = |x: f32| {
        let p = view
            .view_proj(WorldPos::ORIGIN)
            .clip_point(Vec3::new(x, 0.0, 0.05));
        let px = ((p[0] / p[3] * 0.5 + 0.5) * SIZE as f32) as u32;
        let i = ((SIZE / 2 * SIZE + px) * 4) as usize;
        [image[i], image[i + 1], image[i + 2]]
    };
    let (low, high, plain) = (colour(-0.12), colour(0.0), colour(0.12));
    // The standard model is the neutral grey.
    assert!(
        plain.iter().all(|c| c.abs_diff(plain[0]) <= 2),
        "standard {plain:?}"
    );
    assert_ne!(low, plain, "skin has its own colour");
    // The same id with a larger parameter is brighter.
    let sum = |c: [u8; 3]| c.iter().map(|v| u32::from(*v)).sum::<u32>();
    assert!(
        sum(high) > sum(low),
        "param 12 {high:?} against param 2 {low:?}"
    );
}

/// Review note N3: layers are made off the render thread and rewritten only when a family's
/// path changes, and families whose characters disagree are reported.
#[test]
fn a_changed_family_relights_and_conflicts_are_reported() {
    let Some(mut rig) = Rig::new() else { return };
    rig.r
        .scene_mut()
        .set_shading_models(vec![skin_shading_model()]);
    let profile = |path: [f32; 3]| SkinProfile {
        family: 4,
        mean_free_path_mm: path,
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    };
    let sphere = merged(&[(0.01, Vec3::ZERO, 1.0)]);
    let a = rig.spawn(
        &sphere,
        at(-0.012, 0.0, 0.0),
        Some(profile([1.0, 0.45, 0.25])),
    );
    let b = rig.spawn(
        &sphere,
        at(0.012, 0.0, 0.0),
        Some(profile([1.0, 0.45, 0.25])),
    );
    assert!(rig.characters.skin_family_conflicts().is_empty());
    assert_eq!(rig.characters.skin_lut_pending(), 0);
    let view = camera(at(0.0, 0.0, 0.25));
    let before = rig.shoot(&view).hdr;

    // One character of family 4 takes a much longer path: the family's layer follows it, and
    // the report names both paths.
    let long = [4.0, 2.0, 1.0];
    rig.characters.set_skin(b, Some(profile(long))).unwrap();
    let conflicts = rig.characters.skin_family_conflicts();
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].family, 4);
    assert_eq!(conflicts[0].layer_path_mm, long);
    assert_eq!(conflicts[0].paths_mm.len(), 2);
    rig.characters.wait_for_skin_lut();
    let after = rig.shoot(&view).hdr;
    let changed = before
        .iter()
        .zip(&after)
        .filter(|(x, y)| (x[0] - y[0]).abs() > 1e-4)
        .count();
    assert!(changed > 20, "{changed} pixels relit by the new layer");

    // Both on the long path agree again.
    rig.characters.set_skin(a, Some(profile(long))).unwrap();
    assert!(rig.characters.skin_family_conflicts().is_empty());
}
