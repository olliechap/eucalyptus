//! Normal maps in the character draw (CHAR-16) on whatever adapter is present (lavapipe here):
//! the G-buffer normal against the CPU twin as the joint turns the tangent frame, the screen
//! frame for meshes without tangents, characters without a map left bit-identical, and a lit
//! golden of a normal-mapped character. Each test returns early when there is no adapter.
//!
//! After a deliberate change to the look, rewrite the golden on the software driver with
//! `EUC_CHAR_BLESS=1 cargo test -p euc_char_render --test normal_map` and review the PNG.

use std::path::{Path, PathBuf};

use euc_char_render::{
    perturb_normal, unpack_normal, CharacterDesc, CharacterError, CharacterFeature, CharacterId,
    CharacterNormalMap, Characters,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, Mat4, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
    GBUFFER_NORMAL,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const SIZE: u32 = 96;
const BLESS_ENV: &str = "EUC_CHAR_BLESS";
/// Texels a side of the test maps.
const MAP_SIZE: u32 = 64;
/// A texel that tilts the normal along the map's +X (towards U) and a little along +Y.
const TILT_TEXEL: [u8; 4] = [214, 150, 220, 255];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer with characters and lighting under one sun without shadows and a black sky, so
/// the golden's pixels are the sun's direct light on the mapped normals.
struct Rig {
    r: Renderer,
    characters: Characters,
    lighting: LightingHandle,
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
        lighting.request_capture(&[LIT_HDR, GBUFFER_NORMAL]);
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
        let mut sun = LightDesc::directional(Vec3::new(0.6, -0.5, -0.6).normalize_or_zero(), 4.0);
        sun.casts_shadows = false;
        sun.contact_shadows = false;
        lighting.set_light(1, sun);
        Some(Self {
            r,
            characters,
            lighting,
        })
    }

    /// Spawns a character of `mesh` skinned to one joint at the origin, posed by `rotation`.
    fn spawn(&mut self, mesh: &MeshData, rotation: Quat) -> CharacterId {
        let mut mesh = mesh.clone();
        mesh.joints = vec![[0; 4]; mesh.positions.len()];
        mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
        let device = self.r.device().clone();
        let mesh = self
            .characters
            .add_mesh(&device, self.r.scene_mut(), &mesh)
            .unwrap();
        let material = self.r.scene_mut().add_material(MaterialParams {
            base_color: [0.6, 0.6, 0.6, 1.0],
            roughness: 0.6,
            ..MaterialParams::default()
        });
        let id = self
            .characters
            .spawn(
                self.r.scene_mut(),
                CharacterDesc::new(mesh, material, WorldPos::ORIGIN),
            )
            .unwrap();
        self.pose(id, rotation);
        id
    }

    fn pose(&mut self, id: CharacterId, rotation: Quat) {
        let joint = Transform {
            translation: Vec3::ZERO,
            rotation,
            scale: Vec3::ONE,
        };
        let matrix: Mat4 = euc_renderer::math::instance_matrix(&joint, Vec3::ZERO);
        self.characters
            .set_pose(self.r.scene_mut(), id, &[matrix])
            .unwrap();
    }

    /// The lit frame and the G-buffer normals, decoded.
    fn shoot(&mut self, view: &View) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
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
                .to_f32()
                .unwrap()
        };
        (read(LIT_HDR), read(GBUFFER_NORMAL))
    }
}

fn camera(eye: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

fn oct_decode(e: [f32; 4]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize_or_zero()
}

fn map(device: &Device, texels: &[u8]) -> Texture {
    device
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.normal_map",
                MAP_SIZE,
                MAP_SIZE,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[texels],
        )
        .unwrap()
}

fn constant_map(device: &Device, texel: [u8; 4]) -> Texture {
    map(device, &texel.repeat((MAP_SIZE * MAP_SIZE) as usize))
}

fn texel_f32(texel: [u8; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| f32::from(texel[i]) / 255.0)
}

/// The pixel at the frame's centre, the cube's +Z face from a camera on +Z.
fn centre(normals: &[[f32; 4]]) -> Vec3 {
    oct_decode(normals[(SIZE / 2 * SIZE + SIZE / 2) as usize])
}

/// The CPU twin of the centre pixel: the +Z face, whose bind tangent is +X with sign -1
/// (`MeshData::cube`), turned by the joint.
fn twin(rotation: Quat, texel: [u8; 4], strength: f32) -> Vec3 {
    let t = rotation.rotate(Vec3::X);
    perturb_normal(
        rotation.rotate(Vec3::Z),
        [t.x, t.y, t.z, -1.0],
        unpack_normal(texel_f32(texel), strength, false),
    )
    .unwrap()
}

#[test]
fn the_mapped_normal_follows_the_skinned_tangent() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let texture = constant_map(&device, TILT_TEXEL);
    let view = camera(at(0.0, 0.0, 3.0));
    let id = rig.spawn(&MeshData::cube(0.5), Quat::IDENTITY);
    rig.characters
        .set_normal_map(id, Some(CharacterNormalMap::new(texture)))
        .unwrap();
    let mut seen = Vec::new();
    // Turns about the face's normal keep the face to the camera and turn its tangent.
    for angle in [0.0f32, 0.6, -1.3] {
        let rotation = Quat::from_axis_angle(Vec3::Z, angle);
        rig.pose(id, rotation);
        let (_, normals) = rig.shoot(&view);
        let drawn = centre(&normals);
        let expected = twin(rotation, TILT_TEXEL, 1.0);
        assert!(
            (drawn - expected).length() < 0.01,
            "angle {angle}: drawn {drawn:?}, twin {expected:?}"
        );
        seen.push(drawn);
    }
    // The tilt turned with the joint: the drawn normals differ as the twin's do.
    assert!((seen[0] - seen[1]).length() > 0.2 && (seen[1] - seen[2]).length() > 0.2);
    // Half the strength tilts less, along the same direction.
    rig.pose(id, Quat::IDENTITY);
    let half = CharacterNormalMap {
        strength: 0.5,
        ..CharacterNormalMap::new(texture)
    };
    rig.characters.set_normal_map(id, Some(half)).unwrap();
    let (_, normals) = rig.shoot(&view);
    let drawn = centre(&normals);
    let expected = twin(Quat::IDENTITY, TILT_TEXEL, 0.5);
    assert!((drawn - expected).length() < 0.01, "{drawn:?} {expected:?}");
    assert!(drawn.z > seen[0].z);
}

#[test]
fn a_mesh_without_tangents_takes_its_frame_from_the_screen() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let texture = constant_map(&device, TILT_TEXEL);
    let view = camera(at(0.0, 0.0, 3.0));
    let mut bare = MeshData::cube(0.5);
    bare.tangents.clear();
    let rotation = Quat::from_axis_angle(Vec3::Z, 0.6);
    let id = rig.spawn(&bare, rotation);
    rig.characters
        .set_normal_map(id, Some(CharacterNormalMap::new(texture)))
        .unwrap();
    let (_, normals) = rig.shoot(&view);
    let drawn = centre(&normals);
    // The cube's UVs run along its stored tangents, so the screen frame finds the same one.
    let expected = twin(rotation, TILT_TEXEL, 1.0);
    assert!(
        (drawn - expected).length() < 0.02,
        "drawn {drawn:?}, twin {expected:?}"
    );
}

#[test]
fn characters_without_a_map_draw_the_same_bits() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let view = camera(at(1.2, 0.8, 2.6));
    let id = rig.spawn(&MeshData::cube(0.5), Quat::from_axis_angle(Vec3::Y, 0.4));
    let bits = |v: &[[f32; 4]]| -> Vec<u32> { v.iter().flatten().map(|f| f.to_bits()).collect() };
    let (hdr, normals) = rig.shoot(&view);
    let plain = (bits(&hdr), bits(&normals));
    // A map at strength 0 draws as none.
    let texture = constant_map(&device, TILT_TEXEL);
    let off = CharacterNormalMap {
        strength: 0.0,
        ..CharacterNormalMap::new(texture)
    };
    rig.characters.set_normal_map(id, Some(off)).unwrap();
    let (hdr, normals) = rig.shoot(&view);
    assert_eq!((bits(&hdr), bits(&normals)), plain, "strength 0");
    // A map changes the frame, and clearing it brings the same bits back.
    rig.characters
        .set_normal_map(id, Some(CharacterNormalMap::new(texture)))
        .unwrap();
    let (_, normals) = rig.shoot(&view);
    assert_ne!(bits(&normals), plain.1, "a tilting map changes the normals");
    rig.characters.set_normal_map(id, None).unwrap();
    let (hdr, normals) = rig.shoot(&view);
    assert_eq!((bits(&hdr), bits(&normals)), plain, "cleared");
    // Bad strengths are refused and leave the character as it was.
    for strength in [f32::NAN, f32::INFINITY, -0.5] {
        let bad = CharacterNormalMap {
            strength,
            ..CharacterNormalMap::new(texture)
        };
        assert!(matches!(
            rig.characters.set_normal_map(id, Some(bad)),
            Err(CharacterError::InvalidNormalMap)
        ));
    }
    assert_eq!(rig.characters.normal_map(id), None);
}

/// A UV sphere of `radius` with tangents along U (around the axis) and V running down from the
/// north pole, counter-clockwise from outside.
fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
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
            mesh.positions
                .push([n.x * radius, n.y * radius, n.z * radius]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs
                .push([j as f32 / segments as f32, i as f32 / rings as f32]);
            // U grows with phi; V grows with theta, so the map's +Y (where V decreases) points
            // north, and the bitangent `cross(n, t) * w` must too.
            let t = Vec3::new(-phi.sin(), 0.0, phi.cos());
            let north = Vec3::new(
                -theta.cos() * phi.cos(),
                theta.sin(),
                -theta.cos() * phi.sin(),
            );
            let w = if n.cross(t).dot(north) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            mesh.tangents.push([t.x, t.y, t.z, w]);
        }
    }
    let stride = segments + 1;
    for i in 0..rings {
        for j in 0..segments {
            let a = i * stride + j;
            let b = a + stride;
            if i != 0 {
                mesh.indices.extend([a, a + 1, b]);
            }
            if i != rings - 1 {
                mesh.indices.extend([a + 1, b + 1, b]);
            }
        }
    }
    mesh
}

/// Raised ridges across U and a row of dimples along V, as a tangent-space map.
fn ridged_map() -> Vec<u8> {
    let mut texels = Vec::with_capacity((MAP_SIZE * MAP_SIZE * 4) as usize);
    for y in 0..MAP_SIZE {
        for x in 0..MAP_SIZE {
            let u = (x as f32 + 0.5) / MAP_SIZE as f32;
            let v = (y as f32 + 0.5) / MAP_SIZE as f32;
            let tau = std::f32::consts::TAU;
            let dx = 0.7 * (tau * 8.0 * u).cos();
            let dy = 0.4 * (tau * 4.0 * v).cos() * (tau * 2.0 * u).sin();
            let n = Vec3::new(-dx, dy, 1.0).normalize_or_zero();
            for c in [n.x, n.y, n.z] {
                texels.push(((c * 0.5 + 0.5) * 255.0 + 0.5) as u8);
            }
            texels.push(255);
        }
    }
    texels
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Nits to display: exposure, a soft shoulder, then the sRGB curve.
fn tonemap(radiance: &[[f32; 4]]) -> Image {
    let lit: Vec<f32> = radiance
        .iter()
        .map(|p| luma(*p))
        .filter(|l| *l > 0.0)
        .collect();
    let mean = lit.iter().sum::<f32>() / lit.len().max(1) as f32;
    let exposure = 0.18 / mean.max(1e-3);
    let mut rgba = Vec::with_capacity(radiance.len() * 4);
    for px in radiance {
        for c in &px[..3] {
            let v = 1.0 - (-c.max(0.0) * exposure * 1.5).exp();
            let srgb = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            rgba.push((srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        rgba.push(255);
    }
    Image::new(SIZE, SIZE, rgba).expect("image")
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

/// On a software driver, compares the frame with golden `name`, or writes it when blessing.
fn against_golden(device: &Device, name: &str, image: &Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = golden_path(name);
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    assert_eq!(
        (golden.width, golden.height),
        (image.width, image.height),
        "{name}: golden size"
    );
    let result = flip(&golden, image, DEFAULT_PPD, &[]).expect("flip");
    // The threshold the renderer's goldens use for a scene against its approved golden.
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// A lit, turned sphere with a ridged normal map: the golden REND-05 asked for. The map shows
/// as light and shade across the ridges where the plain sphere shades smoothly, and the
/// ridges follow the joint's turn.
#[test]
fn lit_normal_mapped_character_matches_its_golden() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let view = camera(at(0.0, 0.3, 2.2));
    let rotation = Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.2).normalize_or_zero(), 0.5);
    let id = rig.spawn(&uv_sphere(0.6, 32, 48), rotation);
    let (plain, _) = rig.shoot(&view);
    let texture = map(&device, &ridged_map());
    rig.characters
        .set_normal_map(id, Some(CharacterNormalMap::new(texture)))
        .unwrap();
    let (mapped, _) = rig.shoot(&view);
    // The ridges move the light: many drawn pixels change by more than a tenth.
    let changed = plain
        .iter()
        .zip(&mapped)
        .filter(|(a, b)| {
            let (a, b) = (luma(**a), luma(**b));
            a > 0.0 && (a - b).abs() > 0.1 * a.max(b)
        })
        .count();
    let drawn = plain.iter().filter(|p| luma(**p) > 0.0).count();
    assert!(drawn > 1500, "{drawn} pixels drawn");
    assert!(changed * 4 > drawn, "{changed} of {drawn} pixels changed");
    against_golden(&device, "character_normal_mapped", &tonemap(&mapped));
}
