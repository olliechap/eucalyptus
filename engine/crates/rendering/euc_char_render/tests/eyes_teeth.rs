//! The eye and teeth shading models (CHAR-03) on whatever adapter is present (lavapipe here):
//! the iris, pupil and mask an eye writes, its parallax, a lit face with skin, eyes and teeth
//! against the CPU twin of each model (the face golden), and frames of the other models
//! unchanged by registering these. Each test returns early when there is no adapter.

use euc_char_render::{
    iris_mask, shading_models, skin_lut_layer, skin_lut_sample, skin_shading_model, CharacterDesc,
    CharacterFeature, CharacterId, Characters, EyeProfile, SkinProfile, TeethProfile, CORNEA_IOR,
    EYE_F0, EYE_IRIS_NORM, EYE_MODEL_ID, IRIS_DEPTH_MAX_MM, SKIN_MODEL_ID, TEETH_MODEL_ID,
};
use euc_lighting::units::{brdf_cos, SurfaceParams};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    decode_model_word, FrameInput, Mat4, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId, GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL,
};
use euc_rhi::Device;

/// The bound of the twin comparisons: the skin face test's (CHAR-02), the f16 rounding of the
/// HDR target, with the same floor.
const FACE_RELATIVE: f32 = 0.0034;
const FACE_FLOOR: f32 = 1e-4;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// What a character draws with.
#[derive(Clone, Copy)]
enum Surface {
    Standard,
    Skin(SkinProfile),
    Eye(EyeProfile),
    Teeth(TeethProfile),
}

impl Surface {
    fn material(&self) -> MaterialParams {
        match self {
            Surface::Standard => SkinProfile::with_albedo([0.7, 0.5, 0.4]).standard_material(),
            Surface::Skin(p) => p.standard_material(),
            Surface::Eye(p) => p.standard_material(),
            Surface::Teeth(p) => p.standard_material(),
        }
    }
}

/// A renderer with characters and lighting: one sun without shadows, no AO, no reflections but
/// the (black) sky, so each pixel is the sun's direct light alone.
struct Rig {
    r: Renderer,
    characters: Characters,
    lighting: LightingHandle,
    sun: LightDesc,
    size: u32,
}

impl Rig {
    fn new(size: u32, sun: Vec3) -> Option<Self> {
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
        let mut sun = LightDesc::directional(sun.normalize_or_zero(), 4.0);
        sun.casts_shadows = false;
        sun.contact_shadows = false;
        lighting.set_light(1, sun);
        Some(Self {
            r,
            characters,
            lighting,
            sun,
            size,
        })
    }

    /// Spawns a character of `mesh` (made skinned to one joint) at the origin, drawn with
    /// `surface`.
    fn spawn(&mut self, mesh: &MeshData, surface: Surface) -> CharacterId {
        let mut mesh = mesh.clone();
        mesh.joints = vec![[0; 4]; mesh.positions.len()];
        mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
        let device = self.r.device().clone();
        let mesh = self
            .characters
            .add_mesh(&device, self.r.scene_mut(), &mesh)
            .unwrap();
        let material = self.r.scene_mut().add_material(surface.material());
        let id = self
            .characters
            .spawn(
                self.r.scene_mut(),
                CharacterDesc::new(mesh, material, WorldPos::ORIGIN),
            )
            .unwrap();
        self.characters
            .set_pose(self.r.scene_mut(), id, &[Mat4::IDENTITY])
            .unwrap();
        match surface {
            Surface::Standard => {}
            Surface::Skin(p) => {
                self.characters.set_skin(id, Some(p)).unwrap();
                self.characters.wait_for_skin_lut();
            }
            Surface::Eye(p) => self.characters.set_eye(id, Some(p)).unwrap(),
            Surface::Teeth(p) => self.characters.set_teeth(id, Some(p)).unwrap(),
        }
        id
    }

    fn camera(&self, eye: WorldPos, target: WorldPos, fov: f32) -> View {
        View::perspective(ViewId(0), eye, fov, self.size, self.size).looking_at(target)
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

    fn albedo(&self, i: usize) -> [f32; 3] {
        std::array::from_fn(|c| srgb_decode(f32::from(self.albedo[4 * i + c])))
    }

    /// The linear albedo half an 8-bit sRGB step below and above the stored byte: any decoder whose
    /// result re-encodes to the stored byte lies between them. lavapipe's decode is off the exact
    /// curve by up to +2.4 % at byte 8, about −2 % at bytes 21–39 and +0.7 % near byte 97 (under
    /// 0.25 % above byte 135), so only dark albedo (iris, pupil) needs the interval.
    fn albedo_bounds(&self, i: usize) -> [[f32; 3]; 2] {
        let byte = |c: usize| f32::from(self.albedo[4 * i + c]);
        [
            std::array::from_fn(|c| srgb_decode((byte(c) - 0.5).max(0.0))),
            std::array::from_fn(|c| srgb_decode((byte(c) + 0.5).min(255.0))),
        ]
    }

    fn bits(&self) -> Vec<u32> {
        let flat = |v: &[[f32; 4]]| v.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
        let mut bits = flat(&self.hdr);
        bits.extend(self.albedo.iter().map(|b| u32::from(*b)));
        bits.extend(flat(&self.normal));
        bits.extend(flat(&self.emissive));
        bits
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

fn oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

fn srgb_decode(byte: f32) -> f32 {
    let s = byte / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// A UV sphere of `radius` around `centre`, squashed along Z by `squash`, counter-clockwise
/// from outside. With `planar_uv` its UVs are the eye convention (a projection from the front,
/// `(0.5, 0.5)` at the front pole and the silhouette on the unit square's inscribed circle);
/// otherwise latitude and longitude.
fn sphere(radius: f32, centre: Vec3, squash: f32, planar_uv: bool) -> MeshData {
    let (rings, segments) = (32u32, 64u32);
    let mut mesh = MeshData::default();
    for i in 0..=rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let phi = std::f32::consts::TAU * j as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            mesh.positions.push([
                centre.x + n.x * radius,
                centre.y + n.y * radius,
                centre.z + n.z * radius * squash,
            ]);
            let sn = Vec3::new(n.x, n.y, n.z / squash).normalize_or_zero();
            mesh.normals.push([sn.x, sn.y, sn.z]);
            mesh.uvs.push(if planar_uv {
                [0.5 + n.x * 0.5, 0.5 - n.y * 0.5]
            } else {
                [j as f32 / segments as f32, i as f32 / rings as f32]
            });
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

const EYE_RADIUS: f32 = 0.012;

fn eye_profile(depth_mm: f32) -> EyeProfile {
    EyeProfile {
        iris: [0.25, 0.12, 0.05],
        iris_radius_uv: 0.25,
        iris_depth_mm: depth_mm,
        ..EyeProfile::with_iris([0.0; 3])
    }
}

/// The eye model's CPU twin: per unit of light, times the cosine.
fn eye_twin(n: Vec3, v: Vec3, l: Vec3, base: [f32; 3], roughness: f32, slot: f32) -> [f32; 3] {
    let fresnel = |c: f32| EYE_F0 + (1.0 - EYE_F0) * (1.0 - c.clamp(0.0, 1.0)).powi(5);
    let nl = n.dot(l);
    let sclera = nl.max(0.0);
    let iris = if nl > 0.0 {
        let cos_t = (1.0 - (1.0 - nl * nl) / (CORNEA_IOR * CORNEA_IOR))
            .max(0.0)
            .sqrt();
        cos_t * (1.0 - fresnel(nl)) * (1.0 - fresnel(n.dot(v))) / EYE_IRIS_NORM
    } else {
        0.0
    };
    let k = sclera + (iris - sclera) * slot.clamp(0.0, 1.0);
    // The tear film's lobe: base EYE_F0, metallic 1, so no diffuse.
    let specular = brdf_cos(
        n,
        v,
        l,
        &SurfaceParams {
            base_color: [EYE_F0; 3],
            roughness,
            metallic: 1.0,
        },
    );
    std::array::from_fn(|c| base[c] / std::f32::consts::PI * k + specular[c])
}

/// The teeth model's CPU twin.
fn teeth_twin(n: Vec3, v: Vec3, l: Vec3, base: [f32; 3], roughness: f32, param: u32) -> [f32; 3] {
    let w = (param & 15) as f32 / 30.0;
    let wrapped = ((n.dot(l) + w) / ((1.0 + w) * (1.0 + w))).max(0.0);
    let specular = dielectric_specular(n, v, l, roughness);
    std::array::from_fn(|c| base[c] / std::f32::consts::PI * wrapped + specular[c])
}

fn dielectric_specular(n: Vec3, v: Vec3, l: Vec3, roughness: f32) -> [f32; 3] {
    brdf_cos(
        n,
        v,
        l,
        &SurfaceParams {
            base_color: [0.0; 3],
            roughness,
            metallic: 0.0,
        },
    )
}

/// The UV distance from the iris centre, in iris radii, of the point the ray through pixel
/// `(x, y)` meets on an eye at the origin facing +Z (no parallax).
fn iris_r(view: &View, x: u32, y: u32, radius_uv: f32) -> Option<f32> {
    let d = to_eye(view, x, y) * -1.0;
    let o = Vec3::new(
        view.position.0.x as f32,
        view.position.0.y as f32,
        view.position.0.z as f32,
    );
    let b = o.dot(d);
    let c = o.dot(o) - EYE_RADIUS * EYE_RADIUS;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let p = o + d * (-b - disc.sqrt());
    let u = Vec3::new(p.x / EYE_RADIUS * 0.5, p.y / EYE_RADIUS * 0.5, 0.0);
    Some(u.length() / radius_uv)
}

/// Head on, without parallax: the pupil is black, the iris has the profile's colour, the
/// sclera the material's, and the mask in the metallic slot follows the iris.
#[test]
fn an_eye_writes_its_iris_pupil_and_mask() {
    let Some(mut rig) = Rig::new(64, Vec3::new(0.0, 0.0, -1.0)) else {
        return;
    };
    rig.r.scene_mut().set_shading_models(shading_models());
    let profile = eye_profile(0.0);
    rig.spawn(
        &sphere(EYE_RADIUS, Vec3::ZERO, 1.0, true),
        Surface::Eye(profile),
    );
    let view = rig.camera(at(0.0, 0.0, 0.2), WorldPos::ORIGIN, 0.2);
    let shot = rig.shoot(&view);
    let (mut pupil, mut iris, mut sclera) = (0, 0, 0);
    let close = |a: [f32; 3], b: [f32; 3], tol: f32| (0..3).all(|c| (a[c] - b[c]).abs() <= tol);
    for y in 0..rig.size {
        for x in 0..rig.size {
            let i = (y * rig.size + x) as usize;
            if shot.model(i) == (0, 0) {
                continue;
            }
            assert_eq!(shot.model(i), (EYE_MODEL_ID, 0), "word at {x},{y}");
            let Some(r) = iris_r(&view, x, y, profile.iris_radius_uv) else {
                continue;
            };
            let slot = shot.normal[i][3];
            let albedo = shot.albedo(i);
            assert!(
                (slot - iris_mask(r, profile.limbus)).abs() < 0.15,
                "mask {slot} at {x},{y}, r {r}"
            );
            if r < profile.pupil_size - profile.limbus - 0.03 {
                assert!(close(albedo, [0.0; 3], 0.01), "pupil {albedo:?} at {x},{y}");
                pupil += 1;
            } else if r > profile.pupil_size + profile.limbus + 0.03
                && r < 1.0 - profile.limbus - 0.03
            {
                assert!(
                    close(albedo, profile.iris, 0.02),
                    "iris {albedo:?} at {x},{y}"
                );
                iris += 1;
            } else if r > 1.0 + profile.limbus + 0.03 {
                assert!(slot == 0.0, "sclera mask {slot} at {x},{y}");
                assert!(
                    close(albedo, profile.sclera, 0.01),
                    "sclera {albedo:?} at {x},{y}"
                );
                sclera += 1;
            }
        }
    }
    assert!(
        pupil > 10 && iris > 40 && sclera > 200,
        "{pupil} {iris} {sclera}"
    );
}

/// The eye of the parallax tests, seen from `side` metres to its right.
fn side_shot(depth_mm: f32, side: f64) -> Option<(View, Shot, u32)> {
    let mut rig = Rig::new(PARALLAX_SIZE, Vec3::new(0.0, 0.0, -1.0))?;
    rig.r.scene_mut().set_shading_models(shading_models());
    rig.spawn(
        &sphere(EYE_RADIUS, Vec3::ZERO, 1.0, true),
        Surface::Eye(eye_profile(depth_mm)),
    );
    let view = rig.camera(at(side, 0.0, 0.16), WorldPos::ORIGIN, 0.2);
    let shot = rig.shoot(&view);
    Some((view, shot, rig.size))
}

/// Large enough that the parallax is about five pixels.
const PARALLAX_SIZE: u32 = 256;

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The draw's iris on the CPU, from the profile as the draw words carry it: the albedo and mask
/// at pixel `(x, y)` of an eye at the origin facing +Z, and the iris radius `r` after
/// parallax. The view ray meets the eyeball, refracts by `CORNEA_IOR` and walks the chamber's
/// depth, which falls from the profile's at the centre to 0 at the limbus; the walk's tangent
/// offset moves the lookup by the planar UV's gradient, `(x, −y) / 2R`.
fn eye_lookup(view: &View, x: u32, y: u32, profile: &EyeProfile) -> Option<([f32; 3], f32, f32)> {
    let [w0, w1] = profile.draw_words();
    let unit = |w: u32, k: u32| ((w >> (8 * k)) & 255) as f32 / 255.0;
    let colour = [unit(w0, 0), unit(w0, 1), unit(w0, 2)];
    let pupil_size = unit(w0, 3);
    let radius = (unit(w1, 0) * 0.5).max(1e-4);
    let depth = unit(w1, 1) * IRIS_DEPTH_MAX_MM * 1e-3;
    let limbus = unit(w1, 2).max(1e-3);
    let v = to_eye(view, x, y);
    let o = Vec3::new(
        view.position.0.x as f32,
        view.position.0.y as f32,
        view.position.0.z as f32,
    );
    let d = v * -1.0;
    let b = o.dot(d);
    let disc = b * b - (o.dot(o) - EYE_RADIUS * EYE_RADIUS);
    if disc < 0.0 {
        return None;
    }
    let p = o + d * (-b - disc.sqrt());
    let n = p * (1.0 / EYE_RADIUS);
    let (mut cx, mut cy) = (p.x / (2.0 * EYE_RADIUS), -p.y / (2.0 * EYE_RADIUS));
    let r0 = (cx * cx + cy * cy).sqrt() / radius;
    if depth > 0.0 && r0 < 1.0 + limbus {
        let nv = n.dot(v).clamp(0.0, 1.0);
        let cos_t = (1.0 - (1.0 - nv * nv) / (CORNEA_IOR * CORNEA_IOR))
            .max(0.0)
            .sqrt();
        let refracted = v * (-1.0 / CORNEA_IOR) + n * (nv / CORNEA_IOR - cos_t);
        let h = depth * (1.0 - r0 * r0).max(0.0);
        let offset = refracted * (h / cos_t.max(0.1));
        let tangent = offset + n * -offset.dot(n);
        cx += tangent.x / (2.0 * EYE_RADIUS);
        cy -= tangent.y / (2.0 * EYE_RADIUS);
    }
    let r = (cx * cx + cy * cy).sqrt() / radius;
    let mask = 1.0 - smoothstep(1.0 - limbus, 1.0 + limbus, r);
    let pupil = 1.0 - smoothstep(pupil_size - limbus, pupil_size + limbus, r);
    let albedo = std::array::from_fn(|c| {
        let iris = colour[c] * colour[c] * (1.0 - pupil);
        profile.sclera[c] + (iris - profile.sclera[c]) * mask
    });
    Some((albedo, mask, r))
}

/// The screen centroid (x) of the pupil: black pixels inside the iris mask.
fn pupil_centroid(size: u32, pupil: impl Fn(usize) -> bool) -> f32 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for i in 0..(size * size) as usize {
        if pupil(i) {
            sum += (i as u32 % size) as f32 + 0.5;
            weight += 1.0;
        }
    }
    assert!(weight > 10.0, "{weight} pupil pixels");
    sum / weight
}

/// Seen from the side, the iris behind the cornea shifts towards the viewer, by as much as the
/// refracted ray through the chamber predicts (within 10 % or half a pixel; lavapipe is within
/// 0.12 px, and a straight ray shifts a third further: 6.96 px against 5.29). Away from the
/// rings, each pixel's mask and albedo are the twin's, which a chamber without the dome's
/// falloff misses.
#[test]
fn the_iris_shifts_as_the_refracted_ray_predicts() {
    let profile = eye_profile(2.5);
    for side in [0.1, -0.1] {
        let (Some((view, flat, size)), Some((_, deep, _))) =
            (side_shot(0.0, side), side_shot(2.5, side))
        else {
            return;
        };
        let measured = |shot: &Shot| {
            pupil_centroid(size, |i| {
                shot.model(i).0 == EYE_MODEL_ID
                    && shot.normal[i][3] > 0.99
                    && shot.albedo(i).iter().sum::<f32>() < 0.01
            })
        };
        let twin = |depth_mm: f32| {
            let profile = eye_profile(depth_mm);
            pupil_centroid(size, |i| {
                eye_lookup(&view, i as u32 % size, i as u32 / size, &profile).is_some_and(
                    |(albedo, mask, _)| mask > 0.99 && albedo.iter().sum::<f32>() < 0.01,
                )
            })
        };
        // The camera's right is (c, 0, -s): the iris centre (0, 0, R) sits on the side away
        // from the camera, and parallax brings it back towards the middle.
        let got = (measured(&deep) - measured(&flat)) * side.signum() as f32;
        let expected = (twin(2.5) - twin(0.0)) * side.signum() as f32;
        assert!(expected > 5.0, "side {side}: the twin's shift {expected}");
        assert!(
            (got - expected).abs() <= (0.1 * expected).max(0.5),
            "side {side}: shifted {got} px, the refracted ray {expected}"
        );
        let (mut compared, pupil, iris, sclera) = (0, 0.35, 1.0, 0.08);
        let close = |a: [f32; 3], b: [f32; 3], tol: f32| (0..3).all(|c| (a[c] - b[c]).abs() <= tol);
        for i in 0..(size * size) as usize {
            let (x, y) = (i as u32 % size, i as u32 / size);
            let Some((albedo, mask, r)) = eye_lookup(&view, x, y, &profile) else {
                continue;
            };
            let ring = |edge: f32| (r - edge).abs() < sclera + 0.06;
            if deep.model(i).0 != EYE_MODEL_ID || ring(pupil) || ring(iris) {
                continue;
            }
            assert!(
                (deep.normal[i][3] - mask).abs() < 0.02,
                "side {side}: mask {} at {x},{y}, twin {mask} (r {r})",
                deep.normal[i][3]
            );
            assert!(
                close(deep.albedo(i), albedo, 0.02),
                "side {side}: albedo {:?} at {x},{y}, twin {albedo:?} (r {r})",
                deep.albedo(i)
            );
            compared += 1;
        }
        assert!(compared > 3000, "{compared} pixels compared");
    }
}

/// One pixel of a twin comparison.
struct Pixel {
    x: u32,
    y: u32,
    model: u8,
    nl: f32,
    slot: f32,
    base: [f32; 3],
    got: [f32; 3],
    /// The twin with the albedo at either end of its byte's step.
    expected: [[f32; 3]; 2],
}

impl Pixel {
    fn within(&self, c: usize) -> bool {
        let (lo, hi) = (
            self.expected[0][c].min(self.expected[1][c]),
            self.expected[0][c].max(self.expected[1][c]),
        );
        let slack = FACE_RELATIVE * hi + FACE_FLOOR;
        self.got[c] >= lo - slack && self.got[c] <= hi + slack
    }
}

/// A head in skin family 3 with two eyes and a row of teeth in front of it, lit by a sun from
/// the upper left (`models` registered), and each character pixel against its model's twin.
fn lit_face(
    models: Vec<euc_renderer::ShadingModelDesc>,
    eyes_and_teeth: bool,
) -> Option<(Vec<Pixel>, Vec<u32>)> {
    let mut rig = Rig::new(160, Vec3::new(1.0, -0.5, -0.6))?;
    rig.r.scene_mut().set_shading_models(models);
    let skin = SkinProfile {
        family: 3,
        mean_free_path_mm: [1.2, 0.5, 0.3],
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    };
    rig.spawn(&sphere(0.09, Vec3::ZERO, 1.0, false), Surface::Skin(skin));
    let eye = eye_profile(2.5);
    let teeth = TeethProfile {
        translucency: 1.0,
        ..TeethProfile::with_albedo([0.85, 0.8, 0.7])
    };
    if eyes_and_teeth {
        for x in [-0.032, 0.032] {
            rig.spawn(
                &sphere(EYE_RADIUS, Vec3::new(x, 0.02, 0.078), 1.0, true),
                Surface::Eye(eye),
            );
        }
        rig.spawn(
            &sphere(0.022, Vec3::new(0.0, -0.035, 0.084), 0.35, false),
            Surface::Teeth(teeth),
        );
    }
    let view = rig.camera(at(0.03, 0.02, 0.25), at(0.0, 0.0, 0.05), 1.0);
    let shot = rig.shoot(&view);
    let layer = skin_lut_layer(skin.mean_free_path_mm);
    let l = rig.sun.direction.normalize_or_zero() * -1.0;
    let mut pixels = Vec::new();
    for y in 0..rig.size {
        for x in 0..rig.size {
            let i = (y * rig.size + x) as usize;
            let (model, param) = shot.model(i);
            if model == 0 {
                continue;
            }
            let [nx, ny, roughness, slot] = shot.normal[i];
            let n = oct_decode([nx, ny]);
            let v = to_eye(&view, x, y);
            let base = shot.albedo(i);
            let twin = |base: [f32; 3]| -> [f32; 3] {
                let direct: [f32; 3] = match model {
                    SKIN_MODEL_ID => {
                        let falloff = skin_lut_sample(&layer, n.dot(l), slot);
                        let specular = dielectric_specular(n, v, l, roughness);
                        std::array::from_fn(|c| {
                            base[c] / std::f32::consts::PI * falloff[c] + specular[c]
                        })
                    }
                    EYE_MODEL_ID => eye_twin(n, v, l, base, roughness, slot),
                    TEETH_MODEL_ID => teeth_twin(n, v, l, base, roughness, param),
                    other => panic!("model {other} at {x},{y}"),
                };
                std::array::from_fn(|c| direct[c] * rig.sun.intensity * rig.sun.color[c])
            };
            let expected = shot.albedo_bounds(i).map(twin);
            let got = shot.hdr[i];
            pixels.push(Pixel {
                x,
                y,
                model,
                nl: n.dot(l),
                slot,
                base,
                got: [got[0], got[1], got[2]],
                expected,
            });
        }
    }
    Some((pixels, shot.bits()))
}

/// The face golden: every skin, eye and teeth pixel of the lit face matches its model's twin,
/// the irises stay lit by refracted light where the sclera's cosine falls off, and the teeth
/// are lit past the terminator.
#[test]
fn lit_face_with_eyes_and_teeth_matches_each_models_twin() {
    let Some((pixels, _)) = lit_face(shading_models(), true) else {
        return;
    };
    for p in &pixels {
        for c in 0..3 {
            assert!(
                p.within(c),
                "model {} pixel {},{} channel {c}: got {}, expected {} to {} (n·l {}, slot {})",
                p.model,
                p.x,
                p.y,
                p.got[c],
                p.expected[0][c],
                p.expected[1][c],
                p.nl,
                p.slot
            );
        }
    }
    let count = |m| pixels.iter().filter(|p| p.model == m).count();
    assert!(count(SKIN_MODEL_ID) > 2000, "{} skin", count(SKIN_MODEL_ID));
    assert!(count(EYE_MODEL_ID) > 300, "{} eye", count(EYE_MODEL_ID));
    assert!(
        count(TEETH_MODEL_ID) > 300,
        "{} teeth",
        count(TEETH_MODEL_ID)
    );
    // Iris pixels with a low n·l get more light than a plain cosine gives.
    let refracted = pixels
        .iter()
        .filter(|p| p.model == EYE_MODEL_ID && p.slot > 0.99 && p.nl > 0.02 && p.nl < 0.4)
        .filter(|p| p.got[0] > 1.5 * p.base[0] / std::f32::consts::PI * p.nl * 4.0)
        .count();
    assert!(refracted > 5, "{refracted} iris pixels lit by refraction");
    let wrapped = pixels
        .iter()
        .filter(|p| p.model == TEETH_MODEL_ID && p.nl < -0.02 && p.got[0] > 1e-3)
        .count();
    assert!(
        wrapped > 5,
        "{wrapped} teeth pixels lit past the terminator"
    );
}

/// Registering the eye and teeth models next to skin leaves a frame with skin alone
/// bit-identical: they add branches to the one lighting resolve and the one character
/// pipeline, no permutations.
#[test]
fn registering_eyes_and_teeth_leaves_skin_frames_identical() {
    let (Some((_, skin_only)), Some((_, all))) = (
        lit_face(vec![skin_shading_model()], false),
        lit_face(shading_models(), false),
    ) else {
        return;
    };
    assert!(
        skin_only == all,
        "registering eyes and teeth changed a skin frame"
    );
}

/// One model per character: setting an eye or teeth profile replaces the others, and clearing
/// it draws the standard model.
#[test]
fn a_character_has_one_shading_model() {
    let Some(mut rig) = Rig::new(32, Vec3::new(0.0, 0.0, -1.0)) else {
        return;
    };
    let id = rig.spawn(
        &sphere(0.05, Vec3::ZERO, 1.0, false),
        Surface::Skin(SkinProfile::with_albedo([0.7, 0.5, 0.4])),
    );
    let c = &rig.characters;
    c.set_eye(id, Some(eye_profile(2.5))).unwrap();
    assert!(c.skin(id).is_none() && c.eye(id).is_some());
    c.set_teeth(id, Some(TeethProfile::with_albedo([0.9; 3])))
        .unwrap();
    assert!(c.eye(id).is_none() && c.teeth(id).is_some());
    c.set_skin(id, Some(SkinProfile::with_albedo([0.7, 0.5, 0.4])))
        .unwrap();
    assert!(c.teeth(id).is_none() && c.skin(id).is_some());
    c.set_skin(id, None).unwrap();
    assert!(c.skin(id).is_none() && c.eye(id).is_none() && c.teeth(id).is_none());
    // CHAR-17: a NaN or non-positive mean free path is refused and changes nothing.
    for path in [
        [f32::NAN, 1.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, -2.0, f32::INFINITY],
    ] {
        let mut bad = SkinProfile::with_albedo([0.7, 0.5, 0.4]);
        bad.mean_free_path_mm = path;
        assert!(matches!(
            c.set_skin(id, Some(bad)),
            Err(euc_char_render::CharacterError::InvalidSkin)
        ));
        assert!(c.skin(id).is_none());
    }
    let _ = Surface::Standard.material();
}
