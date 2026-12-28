//! The cloth shading model (CHAR-44): its energy, checked by quadrature on the CPU, and its
//! draw on whatever adapter is present (lavapipe here). The GPU tests return early when there is
//! no adapter.
//!
//! `EUC_SHEEN_SHOTS=<dir> cargo test -p euc_char_render --test sheen -- shots` writes a picture
//! of black, red and white fabrics for a person or an agent to look at.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use euc_char_render::{
    shading_models, CharacterDesc, CharacterError, CharacterFeature, CharacterId,
    CharacterLodChain, CharacterLodMesh, CharacterLods, Characters, ClothSheen, EyeProfile,
    PartMaps, SkinProfile, TeethProfile, CLOTH_MODEL_ID, EYE_MODEL_ID, SKIN_MODEL_ID,
    TEETH_MODEL_ID,
};
use euc_lighting::units::{brdf_cos, SurfaceParams};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_math::{DVec3, Mat4, Vec3, WorldPos};
use euc_renderer::{
    decode_model_word, FrameInput, MaterialParams, MeshData, Renderer, RendererDesc,
    ShadingModelDesc, View, ViewId, GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL,
    MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, TextureDesc, TextureUsage};

/// The bound of the twin comparisons: `tests/eyes_teeth.rs`'s.
const FACE_RELATIVE: f32 = 0.0034;
const FACE_FLOOR: f32 = 1e-4;

// The CPU twin of `CLOTH_WGSL`, written from the ruling's formula.

fn albedo(c: f32, r: f32) -> f32 {
    let x = 1.0 - c;
    let t = 2.0 * r - 1.0;
    let k0 = 0.036 + t * (0.148 - 0.035 * t);
    let k1 = 0.878 + t * (-0.251 + 0.191 * t);
    let k2 = -1.843 + t * (1.490 - 1.326 * t);
    let k3 = 1.871 + t * (-1.961 + 1.484 * t);
    k0 + x * (k1 + x * (k2 + x * k3))
}

/// The lobe at amount 1 and a white tint, times the cosine.
fn lobe(n: Vec3, v: Vec3, l: Vec3, r: f32) -> f32 {
    let nl = n.dot(l).max(0.0);
    if nl <= 0.0 {
        return 0.0;
    }
    let nv = n.dot(v).abs().clamp(1e-4, 1.0);
    let nh = n.dot((v + l).normalize_or_zero()).clamp(0.0, 1.0);
    let inv = 1.0 / (r * r);
    let d = (2.0 + inv) * (1.0 - nh * nh).max(1e-7).powf(0.5 * inv) / TAU;
    d * nl / (4.0 * (nl + nv - nl * nv))
}

/// What the model is given besides directions.
#[derive(Clone, Copy)]
struct Fabric {
    base: [f32; 3],
    roughness: f32,
    amount: f32,
    /// The sheen's roughness.
    r: f32,
    /// Whether the base makes room for the sheen; the control turns it off.
    keep: bool,
}

fn cloth(n: Vec3, v: Vec3, l: Vec3, f: &Fabric) -> [f32; 3] {
    let nl = n.dot(l).max(0.0);
    if nl <= 0.0 {
        return [0.0; 3];
    }
    let nv = n.dot(v).abs().clamp(1e-4, 1.0);
    let tint = f.base.map(|c| 0.5 + 0.5 * c.clamp(0.0, 1.0));
    let most = f.amount * tint[0].max(tint[1]).max(tint[2]);
    let keep = if f.keep {
        1.0 - most * albedo(nv, f.r).max(albedo(nl.min(1.0), f.r))
    } else {
        1.0
    };
    let standard = brdf_cos(
        n,
        v,
        l,
        &SurfaceParams {
            base_color: f.base,
            roughness: f.roughness,
            metallic: 0.0,
        },
    );
    let sheen = f.amount * lobe(n, v, l, f.r);
    std::array::from_fn(|c| standard[c] * keep + tint[c] * sheen)
}

const N: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// The direction at cosine `c` from the normal, in the XZ plane.
fn towards(c: f32) -> Vec3 {
    Vec3::new((1.0 - c * c).max(0.0).sqrt(), 0.0, c)
}

/// The integral over the hemisphere of a function of the light's direction: a midpoint rule of
/// 800 steps round by 400 up.
fn hemisphere<const K: usize>(f: impl Fn(Vec3) -> [f32; K]) -> [f32; K] {
    let (round, up) = (800, 400);
    let mut sum = [0.0f64; K];
    for i in 0..up {
        let theta = (i as f32 + 0.5) / up as f32 * FRAC_PI_2;
        let mut ring = [0.0f64; K];
        for j in 0..round {
            let phi = (j as f32 + 0.5) / round as f32 * TAU;
            let l = Vec3::new(
                theta.sin() * phi.cos(),
                theta.sin() * phi.sin(),
                theta.cos(),
            );
            for (r, x) in ring.iter_mut().zip(f(l)) {
                *r += f64::from(x);
            }
        }
        for (s, r) in sum.iter_mut().zip(ring) {
            *s += r * f64::from(theta.sin());
        }
    }
    let step = f64::from(FRAC_PI_2 / up as f32 * TAU / round as f32);
    sum.map(|s| (s * step) as f32)
}

/// Runs `f` for each item on its own thread.
fn each<T: Send>(items: Vec<T>, f: impl Fn(T) + Sync) {
    std::thread::scope(|s| {
        for item in items {
            s.spawn(|| f(item));
        }
    });
}

/// The fitted bound is at least the share of light the lobe sends back, close to it, and below 1.
#[test]
fn the_albedo_bound_covers_the_lobe() {
    let roughnesses: Vec<f32> = (0..9).map(|i| 0.5 + i as f32 / 16.0).collect();
    each(roughnesses, |r| {
        for i in 0..45 {
            let c = 1e-4 + (1.0 - 1e-4) * i as f32 / 44.0;
            let v = towards(c);
            let [share] = hemisphere(|l| [lobe(N, v, l, r)]);
            let bound = albedo(c, r);
            assert!(
                bound >= share && bound <= share + 0.07 && bound < 1.0,
                "roughness {r}, cosine {c}: bound {bound}, share {share}"
            );
        }
    });
    // Why the range stops at 0.5: a narrower lobe returns more than arrives by itself.
    let v = towards(1e-4);
    let [narrow] = hemisphere(|l| [lobe(N, v, l, 0.35)]);
    assert!(narrow > 1.0, "the control's share {narrow}");
}

/// The white furnace: under even light, cloth returns no more than the larger of what arrives
/// and what the standard model returns. The total is linear in the amount, between the standard
/// model at 0 and the amount checked here, 1.
#[test]
fn cloth_returns_no_more_than_arrives() {
    let mut cases = Vec::new();
    for roughness in [0.3, 0.6, 1.0] {
        for r in [0.5, 0.6, 0.7, 0.85, 1.0] {
            cases.push((roughness, r));
        }
    }
    let grey = |g: f32, roughness, amount, r, keep| Fabric {
        base: [g; 3],
        roughness,
        amount,
        r,
        keep,
    };
    each(cases, |(roughness, r)| {
        for i in 0..12 {
            let c = 0.02 + 0.98 * i as f32 / 11.0;
            let v = towards(c);
            for base in [0.0, 0.5, 1.0] {
                let plain = grey(base, roughness, 0.0, r, true);
                let fuzzy = grey(base, roughness, 1.0, r, true);
                let [standard, total] =
                    hemisphere(|l| [cloth(N, v, l, &plain)[0], cloth(N, v, l, &fuzzy)[0]]);
                assert!(
                    total <= standard.max(1.0) + 1e-3,
                    "base {base}, roughness {roughness}, sheen {r}, cosine {c}: {total}, \
                     standard {standard}"
                );
            }
        }
    });
    let v = towards(0.05);
    let (plain, control) = (
        grey(1.0, 0.6, 0.0, 0.5, false),
        grey(1.0, 0.6, 1.0, 0.5, false),
    );
    let [standard, total] =
        hemisphere(|l| [cloth(N, v, l, &plain)[0], cloth(N, v, l, &control)[0]]);
    assert!(
        total > standard + 0.5,
        "without making room: {total}, standard {standard}"
    );
}

#[test]
fn swapping_view_and_light_changes_nothing() {
    let directions: Vec<Vec3> = (1..8)
        .flat_map(|i| {
            (0..5).map(move |j| {
                let (theta, phi) = (i as f32 * 0.19, j as f32 * 1.3);
                Vec3::new(
                    theta.sin() * phi.cos(),
                    theta.sin() * phi.sin(),
                    theta.cos(),
                )
            })
        })
        .collect();
    for r in [0.5, 0.7, 1.0] {
        let f = Fabric {
            base: [0.8, 0.2, 0.05],
            roughness: 0.4,
            amount: 0.7,
            r,
            keep: true,
        };
        for &a in &directions {
            for &b in &directions {
                let one = cloth(N, a, b, &f).map(|x| x / N.dot(b));
                let other = cloth(N, b, a, &f).map(|x| x / N.dot(a));
                for c in 0..3 {
                    assert!(
                        (one[c] - other[c]).abs() <= 1e-5 * one[c].max(other[c]),
                        "{a:?} {b:?} channel {c}: {} and {}",
                        one[c],
                        other[c]
                    );
                }
            }
        }
    }
}

/// With light and view together the sheen grows towards the silhouette and is 0 head on.
#[test]
fn the_edge_is_pale() {
    let sheen = |degrees: f32| {
        let v = towards(degrees.to_radians().cos());
        lobe(N, v, v, 0.5)
    };
    assert!(
        sheen(75.0) > 8.0 * sheen(30.0),
        "{} and {}",
        sheen(75.0),
        sheen(30.0)
    );
    assert!(sheen(0.0) < 1e-6, "{}", sheen(0.0));
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Appends a sphere to `mesh` as a submesh of its own, skinned to joint 0.
fn sphere(mesh: &mut MeshData, radius: f32, centre: Vec3) {
    let (rings, segments) = (32u32, 64u32);
    let base = mesh.positions.len() as u32;
    let first = mesh.indices.len() as u32;
    for i in 0..=rings {
        let theta = PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let phi = TAU * j as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            let p = centre + n * radius;
            mesh.positions.push([p.x, p.y, p.z]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs
                .push([j as f32 / segments as f32, i as f32 / rings as f32]);
            mesh.joints.push([0; 4]);
            mesh.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
    }
    let row = segments + 1;
    for i in 0..rings {
        for j in 0..segments {
            let a = base + i * row + j;
            if i > 0 {
                mesh.indices.extend([a, a + 1, a + row]);
            }
            if i + 1 < rings {
                mesh.indices.extend([a + 1, a + row + 1, a + row]);
            }
        }
    }
    mesh.submeshes.push(first..mesh.indices.len() as u32);
}

const LEFT: Vec3 = Vec3::new(-0.11, 0.0, 0.0);
const RIGHT: Vec3 = Vec3::new(0.11, 0.0, 0.0);

/// Two spheres side by side, one part each.
fn two_spheres() -> MeshData {
    let mut mesh = MeshData::default();
    sphere(&mut mesh, 0.1, LEFT);
    sphere(&mut mesh, 0.1, RIGHT);
    mesh
}

fn matte(base: [f32; 3], roughness: f32) -> MaterialParams {
    MaterialParams {
        base_color: [base[0], base[1], base[2], 1.0],
        emissive: [0.0; 3],
        roughness,
        metallic: 0.0,
        occlusion: 1.0,
    }
}

const PLAIN: [f32; 3] = [0.5, 0.2, 0.1];
const FUZZ: ClothSheen = ClothSheen {
    amount: 0.6,
    roughness: 0.6,
};

/// A renderer with characters and lighting: one sun without shadows and a black sky, so each
/// pixel is the sun's direct light alone.
struct Rig {
    r: Renderer,
    characters: Characters,
    lighting: LightingHandle,
    sun: LightDesc,
}

impl Rig {
    fn new(sun: Vec3, models: Vec<ShadingModelDesc>) -> Option<Self> {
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
        r.scene_mut().set_shading_models(models);
        Some(Self {
            r,
            characters,
            lighting,
            sun,
        })
    }

    fn side_lit() -> Option<Self> {
        Self::new(Vec3::new(1.0, -0.5, -0.6), shading_models())
    }

    fn spawn(&mut self, mesh: &MeshData, materials: &[MaterialParams]) -> CharacterId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = self.characters.add_mesh(&device, scene, mesh).unwrap();
        let ids: Vec<_> = materials.iter().map(|m| scene.add_material(*m)).collect();
        let id = self
            .characters
            .spawn_parts(
                scene,
                CharacterDesc::new(mesh, ids[0], WorldPos::ORIGIN),
                &ids,
            )
            .unwrap();
        self.characters
            .set_pose(scene, id, &[Mat4::IDENTITY])
            .unwrap();
        id
    }

    fn shoot(&mut self) -> Shot {
        self.shoot_with(
            &View::perspective(ViewId(0), at(0.0, 0.0, 0.8), 0.6, 128, 128)
                .looking_at(WorldPos::ORIGIN),
        )
    }

    fn shoot_with(&mut self, view: &View) -> Shot {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        let device = self.r.device();
        let read = |name: &str| {
            self.lighting
                .read_capture(device, view.id, name)
                .expect(name)
        };
        Shot {
            view: view.clone(),
            hdr: read(LIT_HDR).to_f32().unwrap(),
            albedo: read(GBUFFER_ALBEDO).to_rgba8().unwrap(),
            normal: read(GBUFFER_NORMAL).to_f32().unwrap(),
            emissive: read(GBUFFER_EMISSIVE).to_f32().unwrap(),
        }
    }
}

struct Shot {
    view: View,
    hdr: Vec<[f32; 4]>,
    albedo: Vec<u8>,
    normal: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
}

impl Shot {
    fn model(&self, i: usize) -> (u8, u32) {
        decode_model_word(self.emissive[i][3])
    }

    fn pixel_bits(&self, i: usize) -> Vec<u32> {
        let mut bits: Vec<u32> = [self.hdr[i], self.normal[i], self.emissive[i]]
            .iter()
            .flatten()
            .map(|f| f.to_bits())
            .collect();
        bits.extend(self.albedo[4 * i..4 * i + 4].iter().map(|b| u32::from(*b)));
        bits
    }

    /// Every target's bits in the left or the right half of the picture.
    fn half(&self, right: bool) -> Vec<u32> {
        (0..self.hdr.len())
            .filter(|i| (*i as u32 % self.view.width >= self.view.width / 2) == right)
            .flat_map(|i| self.pixel_bits(i))
            .collect()
    }

    fn bits(&self) -> Vec<u32> {
        (0..self.hdr.len())
            .flat_map(|i| self.pixel_bits(i))
            .collect()
    }

    /// The covered pixels of the left or the right half.
    fn covered(&self, right: bool) -> Vec<usize> {
        (0..self.hdr.len())
            .filter(|&i| (i as u32 % self.view.width >= self.view.width / 2) == right)
            .filter(|&i| self.albedo[4 * i..4 * i + 3].iter().any(|b| *b > 0))
            .collect()
    }

    /// The models drawn in the left or the right half, each once.
    fn models(&self, right: bool) -> Vec<(u8, u32)> {
        let mut models: Vec<_> = self
            .covered(right)
            .into_iter()
            .map(|i| self.model(i))
            .collect();
        models.sort_unstable();
        models.dedup();
        models
    }
}

fn srgb_decode(byte: f32) -> f32 {
    let s = byte / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

/// The world direction from pixel `i` towards the eye.
fn to_eye(view: &View, i: usize) -> Vec3 {
    let (x, y) = (i as u32 % view.width, i as u32 / view.width);
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let ray = view
        .rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0));
    (ray * -1.0).normalize_or_zero()
}

/// Each lit pixel of a fabric is the twin's, from the captured G-buffer.
#[test]
fn a_lit_garment_matches_the_twin() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let id = rig.spawn(&two_spheres(), &[matte(PLAIN, 0.5), matte([0.05; 3], 0.9)]);
    let velvet = ClothSheen {
        amount: 1.0,
        roughness: 0.5,
    };
    rig.characters.set_part_sheen(id, 0, Some(FUZZ)).unwrap();
    rig.characters.set_part_sheen(id, 1, Some(velvet)).unwrap();
    let shot = rig.shoot();
    let l = rig.sun.direction.normalize_or_zero() * -1.0;
    for (right, sheen) in [(false, FUZZ), (true, velvet)] {
        let pixels = shot.covered(right);
        assert!(pixels.len() > 1000, "{} pixels", pixels.len());
        let mut lit = 0;
        for i in pixels {
            assert_eq!(shot.model(i), (CLOTH_MODEL_ID, sheen.param()));
            let [nx, ny, roughness, slot] = shot.normal[i];
            assert!((slot - sheen.amount).abs() < 1e-3, "slot {slot}");
            let n = oct_decode([nx, ny]);
            let v = to_eye(&shot.view, i);
            let twin = |offset: f32| {
                let base = std::array::from_fn(|c| {
                    srgb_decode((f32::from(shot.albedo[4 * i + c]) + offset).clamp(0.0, 255.0))
                });
                let fabric = Fabric {
                    base,
                    roughness,
                    amount: slot,
                    r: 0.5 + (sheen.param() - 1) as f32 / 420.0,
                    keep: true,
                };
                let direct = cloth(n, v, l, &fabric);
                std::array::from_fn::<f32, 3, _>(|c| {
                    direct[c] * rig.sun.intensity * rig.sun.color[c]
                })
            };
            // Half a step of the stored colour either way, as `eyes_teeth.rs` explains.
            let (low, high) = (twin(-0.5), twin(0.5));
            for c in 0..3 {
                let got = shot.hdr[i][c];
                let (a, b) = (low[c].min(high[c]), low[c].max(high[c]));
                let slack = FACE_RELATIVE * b + FACE_FLOOR;
                assert!(
                    got >= a - slack && got <= b + slack,
                    "pixel {i} channel {c}: got {got}, expected {a} to {b}"
                );
            }
            lit += usize::from(n.dot(l) > 0.0);
        }
        assert!(lit > 500, "{lit} lit pixels");
    }
}

/// A sheen on one part leaves the other's pixels as they were, taking it off leaves nothing
/// behind, and registering the model changes no frame of the others.
#[test]
fn parts_without_sheen_do_not_change() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let materials = [matte(PLAIN, 0.5), matte([0.6; 3], 0.8)];
    let id = rig.spawn(&two_spheres(), &materials);
    let before = rig.shoot();
    rig.characters.set_part_sheen(id, 1, Some(FUZZ)).unwrap();
    assert_eq!(rig.characters.part_sheen(id, 1), Some(FUZZ));
    let with = rig.shoot();
    assert!(before.half(false) == with.half(false), "part 0 changed");
    assert!(before.half(true) != with.half(true), "part 1 did not");
    let none = ClothSheen {
        amount: 0.0,
        ..FUZZ
    };
    for off in [None, Some(none)] {
        rig.characters.set_part_sheen(id, 1, Some(FUZZ)).unwrap();
        rig.shoot();
        rig.characters.set_part_sheen(id, 1, off).unwrap();
        assert_eq!(rig.characters.part_sheen(id, 1), None);
        assert!(
            before.bits() == rig.shoot().bits(),
            "a sheen left something"
        );
    }

    let mut without = shading_models();
    without.retain(|m| m.id != CLOTH_MODEL_ID);
    assert_eq!(without.len(), 3);
    for model in [SKIN_MODEL_ID, EYE_MODEL_ID, TEETH_MODEL_ID] {
        let frames = [without.clone(), shading_models()].map(|models| {
            let mut rig = Rig::new(Vec3::new(1.0, -0.5, -0.6), models).unwrap();
            let id = rig.spawn(&two_spheres(), &materials);
            set_profile(&rig, id, model);
            let shot = rig.shoot();
            assert!(shot.models(false).iter().all(|m| m.0 == model));
            shot.bits()
        });
        assert!(frames[0] == frames[1], "a frame of model {model} changed");
    }
}

fn set_profile(rig: &Rig, id: CharacterId, model: u8) {
    let c = &rig.characters;
    match model {
        SKIN_MODEL_ID => {
            c.set_skin(id, Some(SkinProfile::with_albedo(PLAIN)))
                .unwrap();
            c.wait_for_skin_lut();
        }
        EYE_MODEL_ID => c
            .set_eye(id, Some(EyeProfile::with_iris([0.2, 0.1, 0.05])))
            .unwrap(),
        _ => c
            .set_teeth(id, Some(TeethProfile::with_albedo([0.8; 3])))
            .unwrap(),
    }
}

/// A first part with a skin, eye or teeth profile keeps it, and its sheen shows once the profile
/// goes. The other part's sheen is its own.
#[test]
fn skin_wins_on_the_first_part() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let id = rig.spawn(&two_spheres(), &[matte(PLAIN, 0.5); 2]);
    let fabric = vec![(CLOTH_MODEL_ID, FUZZ.param())];
    for model in [SKIN_MODEL_ID, EYE_MODEL_ID, TEETH_MODEL_ID] {
        for part in [0, 1] {
            rig.characters.set_part_sheen(id, part, None).unwrap();
        }
        set_profile(&rig, id, model);
        let before = rig.shoot();
        for part in [0, 1] {
            rig.characters.set_part_sheen(id, part, Some(FUZZ)).unwrap();
        }
        let with = rig.shoot();
        assert!(
            before.half(false) == with.half(false),
            "model {model} changed under a sheen"
        );
        assert_eq!(with.models(true), fabric);
        // A skin replaces an eye or teeth, so this clears whichever it was.
        set_profile(&rig, id, SKIN_MODEL_ID);
        rig.characters.set_skin(id, None).unwrap();
        assert_eq!(rig.shoot().models(false), fabric, "after model {model}");
    }
}

#[test]
fn a_metal_map_does_not_reach_the_slot() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let mut metal = matte(PLAIN, 0.5);
    metal.metallic = 1.0;
    let id = rig.spawn(&two_spheres(), &[metal; 2]);
    let white = rig
        .r
        .device()
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.metal",
                2,
                2,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&[255u8; 16]],
        )
        .unwrap();
    for part in [0, 1] {
        let maps = PartMaps {
            metallic_roughness: Some(white),
            ..PartMaps::default()
        };
        rig.characters.set_part_maps(id, part, Some(maps)).unwrap();
    }
    rig.characters.set_part_sheen(id, 1, Some(FUZZ)).unwrap();
    let shot = rig.shoot();
    for (right, expected) in [(false, 1.0), (true, FUZZ.amount)] {
        for i in shot.covered(right) {
            let slot = shot.normal[i][3];
            assert!((slot - expected).abs() < 1e-3, "slot {slot} at {i}");
        }
    }
}

/// A lighter mesh whose parts are in another order draws each with its own part's sheen.
#[test]
fn a_lod_keeps_the_parts_sheen() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let id = rig.spawn(&two_spheres(), &[matte(PLAIN, 0.5); 2]);
    let device = rig.r.device().clone();
    let mut swapped = MeshData::default();
    sphere(&mut swapped, 0.1, RIGHT);
    sphere(&mut swapped, 0.1, LEFT);
    let near = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &swapped)
        .unwrap();
    rig.characters.set_part_sheen(id, 1, Some(FUZZ)).unwrap();
    rig.shoot();
    let own = rig.characters.drawn_mesh(id).unwrap();
    let lods = CharacterLods {
        near: Some(CharacterLodMesh {
            mesh: near,
            parts: vec![1, 0],
        }),
        crowd: None,
    };
    rig.characters.set_mesh_lods(own, lods).unwrap();
    let mut chain = CharacterLodChain::default();
    chain.distances_m = chain.distances_m.map(|d| d * 0.05);
    rig.characters.set_lod_chain(chain);
    let shot = rig.shoot();
    assert_eq!(rig.characters.drawn_mesh(id), Some(near));
    assert_eq!(shot.models(false), vec![(0, 0)]);
    assert_eq!(shot.models(true), vec![(CLOTH_MODEL_ID, FUZZ.param())]);
}

#[test]
fn bad_sheens_and_parts_are_refused() {
    let Some(mut rig) = Rig::side_lit() else {
        return;
    };
    let mut glass = matte(PLAIN, 0.5);
    glass.base_color[3] = 0.5;
    let id = rig.spawn(&two_spheres(), &[matte(PLAIN, 0.5), glass]);
    let c = rig.characters.clone();
    c.set_part_sheen(id, 0, Some(FUZZ)).unwrap();
    for (amount, roughness) in [
        (-0.1, 0.7),
        (1.1, 0.7),
        (f32::NAN, 0.7),
        (0.5, f32::NAN),
        (0.5, f32::INFINITY),
    ] {
        let bad = ClothSheen { amount, roughness };
        assert!(!bad.is_valid());
        assert!(matches!(
            c.set_part_sheen(id, 0, Some(bad)),
            Err(CharacterError::InvalidSheen)
        ));
        assert_eq!(c.part_sheen(id, 0), Some(FUZZ), "a refusal changes nothing");
    }
    assert!(matches!(
        c.set_part_sheen(id, 2, Some(FUZZ)),
        Err(CharacterError::UnknownPart { part: 2, parts: 2 })
    ));

    // A translucent part takes the call and draws as it did.
    let slot = c.part_instances(id)[0];
    let material = {
        let scene = rig.r.scene();
        scene.slot_material(scene.slot(slot).unwrap()).unwrap()
    };
    rig.r
        .scene_mut()
        .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
        .unwrap();
    let before = rig.shoot();
    c.set_part_sheen(id, 1, Some(FUZZ)).unwrap();
    assert!(
        before.bits() == rig.shoot().bits(),
        "a translucent part changed"
    );

    c.despawn(rig.r.scene_mut(), id);
    assert_eq!(c.part_sheen(id, 0), None);
    assert!(matches!(
        c.set_part_sheen(id, 0, Some(FUZZ)),
        Err(CharacterError::UnknownCharacter(_))
    ));
}

/// Black, red and white fabrics at amounts 0, 0.5 and 1, lit from the side: the picture an agent
/// who did not write the model looks at. It writes nothing unless `EUC_SHEEN_SHOTS` names a
/// directory.
#[test]
fn shots() {
    let Some(dir) = std::env::var_os("EUC_SHEEN_SHOTS") else {
        return;
    };
    let mut rig = Rig::new(Vec3::new(1.0, -0.6, -0.35), shading_models()).expect("an adapter");
    let mut mesh = MeshData::default();
    let mut materials = Vec::new();
    let colours = [[0.01; 3], [0.5, 0.02, 0.02], [0.8; 3]];
    for (row, base) in colours.iter().enumerate() {
        for column in 0..3 {
            let centre = Vec3::new(column as f32 * 0.24 - 0.24, 0.24 - row as f32 * 0.24, 0.0);
            sphere(&mut mesh, 0.1, centre);
            materials.push(matte(*base, 0.8));
        }
    }
    let id = rig.spawn(&mesh, &materials);
    let view =
        View::perspective(ViewId(0), at(0.0, 0.0, 2.0), 0.4, 720, 720).looking_at(WorldPos::ORIGIN);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, roughness) in [("narrow", 0.5), ("wool", 0.7), ("bloom", 0.8)] {
        for part in 0..9 {
            let sheen = ClothSheen {
                amount: (part % 3) as f32 * 0.5,
                roughness,
            };
            rig.characters
                .set_part_sheen(id, part, Some(sheen))
                .unwrap();
        }
        let shot = rig.shoot_with(&view);
        // A fixed exposure and the sRGB curve, over a grey backdrop.
        let mut rgba = Vec::with_capacity(shot.hdr.len() * 4);
        for (i, px) in shot.hdr.iter().enumerate() {
            let covered = shot.normal[i][2] > 0.0;
            for c in &px[..3] {
                let v = if covered {
                    1.0 - (-c.max(0.0) * 1.2).exp()
                } else {
                    0.03
                };
                let srgb = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                rgba.push((srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            rgba.push(255);
        }
        euc_verify::image::Image::new(view.width, view.height, rgba)
            .unwrap()
            .save_png(&std::path::Path::new(&dir).join(format!("sheen_{name}.png")))
            .unwrap();
    }
}
