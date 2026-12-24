//! Colour, metal-rough and emissive maps on character parts (CHAR-39) on whatever adapter is
//! present (lavapipe here): the G-buffer against the CPU twin (`apply_part_maps`), a map on one
//! part leaving the other's bytes alone, a translucent part's colour map, clearing the maps
//! back to the plain bytes, and a lit golden of a mapped character. Each test returns early
//! when there is no adapter.
//!
//! After a deliberate change to the look, rewrite the golden on the software driver with
//! `EUC_CHAR_BLESS=1 cargo test -p euc_char_render --test part_maps` and review the PNG.

use std::path::{Path, PathBuf};

use euc_char_render::{
    apply_part_maps, CharacterDesc, CharacterError, CharacterFeature, CharacterId, Characters,
    PartMaps, PartSurface, PartTexels,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
    GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const SIZE: u32 = 96;
const BLESS_ENV: &str = "EUC_CHAR_BLESS";
/// Texels a side of the test maps; the checker has 4 × 4 squares.
const MAP_SIZE: u32 = 32;
/// The checker's two colour texels (sRGB bytes).
const CHECK_A: [u8; 4] = [255, 128, 64, 255];
const CHECK_B: [u8; 4] = [64, 255, 128, 255];
/// Part 0 sits left of the image's middle and part 1 right of it.
const LEFT: Vec3 = Vec3::new(-0.45, 0.0, 0.0);
const RIGHT: Vec3 = Vec3::new(0.45, 0.0, 0.0);

const MATERIAL: MaterialParams = MaterialParams {
    base_color: [0.8, 0.6, 0.4, 1.0],
    emissive: [0.5, 0.25, 0.125],
    roughness: 0.6,
    metallic: 0.5,
    occlusion: 1.0,
};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// `plane` turned to face +Z and moved to `centre`.
fn facing_camera(half: f32, centre: Vec3) -> MeshData {
    let mut mesh = MeshData::plane(half, half);
    for p in &mut mesh.positions {
        *p = [p[0] + centre.x, -p[2] + centre.y, p[1] + centre.z];
    }
    for n in &mut mesh.normals {
        *n = [n[0], -n[2], n[1]];
    }
    mesh
}

/// Appends `part` to `mesh` as a new submesh.
fn append(mesh: &mut MeshData, part: &MeshData) {
    let base = mesh.positions.len() as u32;
    let first = mesh.indices.len() as u32;
    mesh.positions.extend(&part.positions);
    mesh.normals.extend(&part.normals);
    mesh.uvs.extend(&part.uvs);
    mesh.tangents
        .extend(vec![[1.0, 0.0, 0.0, 1.0]; part.positions.len()]);
    mesh.indices.extend(part.indices.iter().map(|i| i + base));
    mesh.submeshes.push(first..mesh.indices.len() as u32);
}

/// Two square parts side by side, on joint 0.
fn two_parts() -> MeshData {
    let mut mesh = MeshData::default();
    append(&mut mesh, &facing_camera(0.4, LEFT));
    append(&mut mesh, &facing_camera(0.4, RIGHT));
    mesh.joints = vec![[0; 4]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    mesh
}

fn texture(device: &Device, format: Format, texel: impl Fn(u32, u32) -> [u8; 4]) -> Texture {
    let mut texels = Vec::new();
    for y in 0..MAP_SIZE {
        for x in 0..MAP_SIZE {
            texels.extend(texel(x, y));
        }
    }
    device
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.part_map",
                MAP_SIZE,
                MAP_SIZE,
                format,
                TextureUsage::SAMPLED,
            ),
            &[&texels],
        )
        .unwrap()
}

fn srgb(device: &Device, texel: [u8; 4]) -> Texture {
    texture(device, Format::Rgba8UnormSrgb, |_, _| texel)
}

fn checker(device: &Device) -> Texture {
    let check = MAP_SIZE / 4;
    texture(device, Format::Rgba8UnormSrgb, |x, y| {
        if (x / check + y / check).is_multiple_of(2) {
            CHECK_A
        } else {
            CHECK_B
        }
    })
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_texel(texel: [u8; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| to_linear(f32::from(texel[i]) / 255.0))
}

fn unorm_texel(texel: [u8; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| f32::from(texel[i]) / 255.0)
}

/// One G-buffer frame: albedo (linear, decoded from the sRGB target), normal-material and
/// emissive, and the lit frame.
struct Frame {
    albedo: Vec<[f32; 3]>,
    normal: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
    lit: Vec<[f32; 4]>,
    albedo_bytes: Vec<u8>,
}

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
        let mut sun = LightDesc::directional(Vec3::new(-0.4, -0.5, -1.0).normalize_or_zero(), 3.0);
        sun.casts_shadows = false;
        sun.contact_shadows = false;
        lighting.set_light(1, sun);
        Some(Self {
            r,
            characters,
            lighting,
        })
    }

    /// A two-part character at the origin, both parts with `materials`.
    fn spawn(&mut self, materials: [MaterialParams; 2]) -> (CharacterId, [MaterialId; 2]) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = self
            .characters
            .add_mesh(&device, scene, &two_parts())
            .unwrap();
        let ids = materials.map(|m| scene.add_material(m));
        let id = self
            .characters
            .spawn_parts(
                scene,
                CharacterDesc::new(mesh, ids[0], WorldPos::ORIGIN),
                &ids,
            )
            .unwrap();
        (id, ids)
    }

    fn shoot(&mut self) -> Frame {
        let view = View::perspective(ViewId(0), at(0.0, 0.0, 3.0), 0.8, SIZE, SIZE)
            .looking_at(WorldPos::ORIGIN);
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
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
        let albedo_bytes = read(GBUFFER_ALBEDO).to_rgba8().unwrap();
        Frame {
            albedo: albedo_bytes
                .chunks(4)
                .map(|p| [0, 1, 2].map(|i| to_linear(f32::from(p[i]) / 255.0)))
                .collect(),
            normal: read(GBUFFER_NORMAL).to_f32().unwrap(),
            emissive: read(GBUFFER_EMISSIVE).to_f32().unwrap(),
            lit: read(LIT_HDR).to_f32().unwrap(),
            albedo_bytes,
        }
    }
}

/// The pixels of a part's square, well inside its edges: the left part's or the right one's.
fn part_pixels(frame: &Frame, right: bool) -> Vec<usize> {
    (0..(SIZE * SIZE) as usize)
        .filter(|&i| {
            let x = i as u32 % SIZE;
            let side = if right {
                x > SIZE / 2 + 4
            } else {
                x + 4 < SIZE / 2
            };
            side && frame.albedo[i].iter().any(|c| *c > 0.0)
        })
        .collect()
}

fn twin(texels: PartTexels) -> PartSurface {
    let m = MATERIAL;
    apply_part_maps(
        PartSurface {
            base_color: [m.base_color[0], m.base_color[1], m.base_color[2]],
            roughness: m.roughness,
            metallic: m.metallic,
            emissive: m.emissive,
        },
        texels,
        [0.0; 3],
    )
}

fn near(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
}

/// The sRGB G-buffer's rounding, in linear terms, at the colours here.
const ALBEDO_TOLERANCE: f32 = 0.012;

#[test]
fn a_colour_checker_multiplies_the_base_colour() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let (id, _) = rig.spawn([MATERIAL; 2]);
    let plain = rig.shoot();
    let pixels = part_pixels(&plain, false);
    assert!(
        pixels.len() > 400,
        "{} pixels on the left part",
        pixels.len()
    );
    let want = twin(PartTexels::default()).base_color;
    assert!(pixels
        .iter()
        .all(|&i| near(plain.albedo[i], want, ALBEDO_TOLERANCE)));

    rig.characters
        .set_part_maps(id, 0, Some(PartMaps::base_color(checker(&device))))
        .unwrap();
    let mapped = rig.shoot();
    let a = twin(PartTexels {
        base_color: Some(srgb_texel(CHECK_A)),
        ..PartTexels::default()
    })
    .base_color;
    let b = twin(PartTexels {
        base_color: Some(srgb_texel(CHECK_B)),
        ..PartTexels::default()
    })
    .base_color;
    let on_a = pixels
        .iter()
        .filter(|&&i| near(mapped.albedo[i], a, ALBEDO_TOLERANCE))
        .count();
    let on_b = pixels
        .iter()
        .filter(|&&i| near(mapped.albedo[i], b, ALBEDO_TOLERANCE))
        .count();
    // Both colours show over most of the square; the rest is the filtered seams between squares.
    assert!(on_a * 4 > pixels.len(), "{on_a} of {} on A", pixels.len());
    assert!(on_b * 4 > pixels.len(), "{on_b} of {} on B", pixels.len());
    assert!(
        (on_a + on_b) * 10 > pixels.len() * 6,
        "{} of {} on either",
        on_a + on_b,
        pixels.len()
    );
    // Roughness, metallic and emissive are the material's still.
    for &i in &pixels {
        assert_eq!(mapped.normal[i][2..], plain.normal[i][2..]);
        assert_eq!(mapped.emissive[i][..3], plain.emissive[i][..3]);
    }
}

#[test]
fn metal_rough_and_emissive_maps_move_their_channels() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let (id, _) = rig.spawn([MATERIAL; 2]);
    let plain = rig.shoot();
    let mr = [200, 128, 64, 255];
    let glow = [255, 128, 0, 255];
    rig.characters
        .set_part_maps(
            id,
            0,
            Some(PartMaps {
                base_color: None,
                metallic_roughness: Some(texture(&device, Format::Rgba8Unorm, |_, _| mr)),
                emissive: Some(srgb(&device, glow)),
            }),
        )
        .unwrap();
    let mapped = rig.shoot();
    let want = twin(PartTexels {
        base_color: None,
        metallic_roughness: Some(unorm_texel(mr)),
        emissive: Some(srgb_texel(glow)),
    });
    let pixels = part_pixels(&plain, false);
    assert!(pixels.len() > 400);
    for &i in &pixels {
        // The G-buffer's roughness and metallic are half floats.
        let n = mapped.normal[i];
        assert!(
            (n[2] - want.roughness).abs() < 2e-3,
            "roughness {} for {}",
            n[2],
            want.roughness
        );
        assert!(
            (n[3] - want.metallic).abs() < 2e-3,
            "metallic {} for {}",
            n[3],
            want.metallic
        );
        let e = mapped.emissive[i];
        assert!(
            near([e[0], e[1], e[2]], want.emissive, 2e-3),
            "{e:?} for {:?}",
            want.emissive
        );
        assert_eq!(
            mapped.albedo_bytes[i * 4..i * 4 + 3],
            plain.albedo_bytes[i * 4..i * 4 + 3]
        );
    }
}

#[test]
fn a_map_on_one_part_leaves_the_other_alone() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let (id, _) = rig.spawn([MATERIAL; 2]);
    let plain = rig.shoot();
    rig.characters
        .set_part_maps(
            id,
            1,
            Some(PartMaps {
                base_color: Some(checker(&device)),
                metallic_roughness: Some(texture(&device, Format::Rgba8Unorm, |_, _| {
                    [0, 64, 255, 255]
                })),
                emissive: Some(srgb(&device, [0, 255, 0, 255])),
            }),
        )
        .unwrap();
    let mapped = rig.shoot();
    let left = part_pixels(&plain, false);
    let right = part_pixels(&plain, true);
    assert!(left.len() > 400 && right.len() > 400);
    for &i in &left {
        assert_eq!(
            mapped.albedo_bytes[i * 4..i * 4 + 4],
            plain.albedo_bytes[i * 4..i * 4 + 4]
        );
        assert_eq!(mapped.normal[i], plain.normal[i]);
        assert_eq!(mapped.emissive[i], plain.emissive[i]);
    }
    let changed = right
        .iter()
        .filter(|&&i| mapped.albedo_bytes[i * 4..i * 4 + 3] != plain.albedo_bytes[i * 4..i * 4 + 3])
        .count();
    assert_eq!(changed, right.len());
    assert_eq!(rig.characters.part_maps(id, 0), None);
    assert!(rig.characters.part_maps(id, 1).is_some());
}

#[test]
fn clearing_the_maps_returns_the_plain_bytes() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let (id, _) = rig.spawn([MATERIAL; 2]);
    let plain = rig.shoot();
    let maps = PartMaps {
        base_color: Some(checker(&device)),
        metallic_roughness: Some(texture(&device, Format::Rgba8Unorm, |_, _| {
            [9, 99, 199, 255]
        })),
        emissive: Some(srgb(&device, [10, 20, 30, 255])),
    };
    for part in 0..2 {
        rig.characters.set_part_maps(id, part, Some(maps)).unwrap();
    }
    let mapped = rig.shoot();
    assert_ne!(mapped.albedo_bytes, plain.albedo_bytes);
    rig.characters.set_part_maps(id, 0, None).unwrap();
    // An empty set is the same as none.
    rig.characters
        .set_part_maps(id, 1, Some(PartMaps::default()))
        .unwrap();
    assert_eq!(rig.characters.part_maps(id, 1), None);
    let cleared = rig.shoot();
    assert_eq!(cleared.albedo_bytes, plain.albedo_bytes);
    assert_eq!(cleared.normal, plain.normal);
    assert_eq!(cleared.emissive, plain.emissive);
    assert_eq!(cleared.lit, plain.lit);
}

#[test]
fn a_white_map_draws_the_plain_bytes() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let (id, _) = rig.spawn([MATERIAL; 2]);
    let plain = rig.shoot();
    let white = srgb(&device, [255; 4]);
    rig.characters
        .set_part_maps(
            id,
            0,
            Some(PartMaps {
                base_color: Some(white),
                metallic_roughness: Some(texture(&device, Format::Rgba8Unorm, |_, _| [255; 4])),
                emissive: Some(white),
            }),
        )
        .unwrap();
    let mapped = rig.shoot();
    // Times one is exact: the maps' path changes no byte when the texels are white.
    assert_eq!(mapped.albedo_bytes, plain.albedo_bytes);
    assert_eq!(mapped.normal, plain.normal);
    assert_eq!(mapped.emissive, plain.emissive);
}

#[test]
fn a_translucent_part_takes_its_colour_map() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let glass = MaterialParams {
        base_color: [0.9, 0.9, 0.9, 0.6],
        roughness: 0.4,
        ..MaterialParams::default()
    };
    let (id, materials) = rig.spawn([MATERIAL, glass]);
    rig.r
        .scene_mut()
        .set_material_flags(materials[1], MATERIAL_FLAG_TRANSLUCENT)
        .unwrap();
    let plain = rig.shoot();
    // The translucent part is not in the G-buffer: its pixels are found in the lit frame.
    let right: Vec<usize> = (0..(SIZE * SIZE) as usize)
        .filter(|&i| i as u32 % SIZE > SIZE / 2 + 4 && plain.lit[i][..3].iter().any(|c| *c > 0.0))
        .filter(|&i| plain.albedo[i].iter().all(|c| *c == 0.0))
        .collect();
    assert!(right.len() > 400, "{} translucent pixels", right.len());
    let white = srgb(&device, [255; 4]);
    rig.characters
        .set_part_maps(id, 1, Some(PartMaps::base_color(white)))
        .unwrap();
    assert_eq!(rig.shoot().lit, plain.lit);
    // A red map keeps the red and takes away green and blue.
    rig.characters
        .set_part_maps(
            id,
            1,
            Some(PartMaps::base_color(srgb(&device, [255, 0, 0, 255]))),
        )
        .unwrap();
    let red = rig.shoot();
    for &i in &right {
        let (p, r) = (plain.lit[i], red.lit[i]);
        assert!(r[1] < p[1] && r[2] < p[2], "{r:?} against {p:?}");
        assert!(
            (r[0] - p[0]).abs() <= p[0] * 0.02 + 1e-4,
            "{r:?} against {p:?}"
        );
    }
}

#[test]
fn unknown_characters_and_parts_are_refused() {
    let Some(mut rig) = Rig::new() else { return };
    let (id, _) = rig.spawn([MATERIAL; 2]);
    assert!(matches!(
        rig.characters
            .set_part_maps(id, 2, Some(PartMaps::default())),
        Err(CharacterError::UnknownPart { part: 2, parts: 2 })
    ));
    let scene = rig.r.scene_mut();
    rig.characters.despawn(scene, id);
    assert!(matches!(
        rig.characters.set_part_maps(id, 0, None),
        Err(CharacterError::UnknownCharacter(_))
    ));
    assert_eq!(rig.characters.part_maps(id, 0), None);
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

/// A lit two-part character: the left part with a colour checker and a metal-rough map, the
/// right with an emissive map over a dimmer colour.
#[test]
fn a_mapped_character_matches_its_golden() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let dim = MaterialParams {
        base_color: [0.3, 0.3, 0.35, 1.0],
        emissive: [1.0, 1.0, 1.0],
        roughness: 0.7,
        metallic: 0.0,
        occlusion: 1.0,
    };
    let (id, _) = rig.spawn([MATERIAL, dim]);
    let check = MAP_SIZE / 4;
    rig.characters
        .set_part_maps(
            id,
            0,
            Some(PartMaps {
                base_color: Some(checker(&device)),
                metallic_roughness: Some(texture(&device, Format::Rgba8Unorm, |x, _| {
                    if x / check < 2 {
                        [255, 60, 0, 255]
                    } else {
                        [255, 230, 255, 255]
                    }
                })),
                emissive: None,
            }),
        )
        .unwrap();
    rig.characters
        .set_part_maps(
            id,
            1,
            Some(PartMaps {
                emissive: Some(texture(&device, Format::Rgba8UnormSrgb, |x, y| {
                    if (x / check + y / check).is_multiple_of(3) {
                        [255, 160, 40, 255]
                    } else {
                        [0, 0, 0, 255]
                    }
                })),
                ..PartMaps::default()
            }),
        )
        .unwrap();
    let frame = rig.shoot();
    against_golden(&device, "character_color_mapped", &tonemap(&frame.lit));
}
