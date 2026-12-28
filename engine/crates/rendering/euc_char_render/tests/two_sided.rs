//! Character parts with a two-sided material are drawn from both sides (CHAR-51), read from the
//! G-buffer on whatever adapter is present (lavapipe here). A flat sheet is looked at from in
//! front and from behind: pixel `x` of one view and `SIZE - 1 - x` of the other are one point of
//! it. Each test returns early when there is no adapter.

use euc_char_render::{
    CharacterCloth, CharacterClothDesc, CharacterDesc, CharacterFeature, CharacterId,
    CharacterNormalMap, Characters, ClothPose, PartCoverage, SkinProfile, SKIN_MODEL_ID,
};
use euc_lighting::{
    AoMethod, GiMethod, LightingFeature, LightingHandle, LightingSettings, ReflectionMethod,
};
use euc_math::{DVec3, Mat4, Quat, Vec3, WorldPos};
use euc_physics::{ClothDesc, ClothMesh};
use euc_renderer::{
    decode_model_word, FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc,
    View, ViewId, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION,
    GBUFFER_NORMAL, MATERIAL_FLAG_TWO_SIDED,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

const SIZE: u32 = 96;
/// The camera's distance and its field of view.
const FAR: f32 = 3.0;
const FOV: f32 = 0.8;
const TARGETS: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
];

const PAINT: MaterialParams = MaterialParams {
    base_color: [0.8, 0.2, 0.1, 1.0],
    emissive: [0.5, 0.25, 0.125],
    roughness: 0.6,
    metallic: 0.25,
    occlusion: 1.0,
};
const OTHER: MaterialParams = MaterialParams {
    base_color: [0.1, 0.2, 0.8, 1.0],
    ..PAINT
};

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

/// From in front of a sheet that faces +z, or from behind it.
fn camera(front: bool) -> View {
    let eye = at(0.0, 0.0, if front { FAR } else { -FAR });
    View::perspective(ViewId(0), eye, FOV, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

/// Pixel `i` of the other camera's picture.
fn mirrored(i: usize) -> usize {
    let w = SIZE as usize;
    i / w * w + (w - 1 - i % w)
}

/// Appends a square of `half` metres a side, in `n` by `n` cells, that faces +z about `centre`,
/// bent back by `bend` times x squared.
fn sheet(mesh: &mut MeshData, half: f32, n: u32, centre: Vec3, bend: f32) {
    let (base, first) = (mesh.positions.len() as u32, mesh.indices.len() as u32);
    for row in 0..=n {
        for column in 0..=n {
            let (u, v) = (column as f32 / n as f32, row as f32 / n as f32);
            let (x, y) = (half * (2.0 * u - 1.0), half * (1.0 - 2.0 * v));
            let normal = Vec3::new(2.0 * bend * x, 0.0, 1.0).normalize_or_zero();
            mesh.positions
                .push([centre.x + x, centre.y + y, centre.z - bend * x * x]);
            mesh.normals.push([normal.x, normal.y, normal.z]);
            mesh.uvs.push([u, v]);
            mesh.tangents.push([normal.z, 0.0, -normal.x, 1.0]);
        }
    }
    for row in 0..n {
        for column in 0..n {
            let a = base + row * (n + 1) + column;
            let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
            mesh.indices.extend([a, c, b, b, c, d]);
        }
    }
    mesh.submeshes.push(first..mesh.indices.len() as u32);
}

/// `mesh` on one joint.
fn skinned(mut mesh: MeshData) -> MeshData {
    mesh.joints = vec![[0; 4]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    mesh
}

fn one_sheet() -> MeshData {
    let mut mesh = MeshData::default();
    sheet(&mut mesh, 0.5, 4, Vec3::ZERO, 0.0);
    skinned(mesh)
}

/// A frame's G-buffer: each target's bytes, and what they say.
#[derive(PartialEq)]
struct Frame {
    bytes: Vec<Vec<u8>>,
    albedo: Vec<[f32; 4]>,
    normal: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
    motion: Vec<[f32; 4]>,
}

impl Frame {
    /// The pixels something was drawn at.
    fn drawn(&self) -> Vec<usize> {
        (0..self.albedo.len())
            .filter(|&i| self.albedo[i][..3].iter().any(|c| *c > 0.0))
            .collect()
    }

    fn normal(&self, i: usize) -> Vec3 {
        let [x, y, ..] = self.normal[i];
        let z = 1.0 - x.abs() - y.abs();
        let n = if z >= 0.0 {
            Vec3::new(x, y, z)
        } else {
            let wrap = |a: f32, b: f32| (1.0 - b.abs()).copysign(a);
            Vec3::new(wrap(x, y), wrap(y, x), z)
        };
        n.normalize_or_zero()
    }

    /// Pixel `i` of every target.
    fn pixel(&self, i: usize) -> Vec<&[u8]> {
        self.bytes
            .iter()
            .map(|b| {
                let size = b.len() / (SIZE * SIZE) as usize;
                &b[i * size..(i + 1) * size]
            })
            .collect()
    }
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
        lighting.request_capture(&TARGETS);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            reflections: ReflectionMethod::Probes,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        Some(Self {
            r,
            characters,
            lighting,
        })
    }

    /// A character of `mesh` at the origin, each part with a material and its flags.
    fn spawn(
        &mut self,
        mesh: &MeshData,
        parts: &[(MaterialParams, u32)],
    ) -> (CharacterId, Vec<MaterialId>) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = self.characters.add_mesh(&device, scene, mesh).unwrap();
        let materials: Vec<MaterialId> = parts
            .iter()
            .map(|(params, flags)| {
                let m = scene.add_material(*params);
                scene.set_material_flags(m, *flags).unwrap();
                m
            })
            .collect();
        let desc = CharacterDesc::new(mesh, materials[0], WorldPos::ORIGIN);
        let id = self.characters.spawn_parts(scene, desc, &materials);
        let id = id.unwrap();
        self.characters
            .set_pose(scene, id, &[Mat4::IDENTITY])
            .unwrap();
        (id, materials)
    }

    fn draw(&mut self, view: &View) -> Frame {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        let device = self.r.device();
        assert_eq!(device.take_validation_errors(), Vec::new());
        let read = |name: &str| {
            let read = self.lighting.read_capture(device, view.id, name);
            read.unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let floats = |name: &str| read(name).to_f32().unwrap();
        let albedo = read(GBUFFER_ALBEDO).to_rgba8().unwrap();
        Frame {
            albedo: albedo
                .chunks(4)
                .map(|p| [0, 1, 2, 3].map(|i| f32::from(p[i]) / 255.0))
                .collect(),
            normal: floats(GBUFFER_NORMAL),
            emissive: floats(GBUFFER_EMISSIVE),
            motion: floats(GBUFFER_MOTION),
            bytes: TARGETS.iter().map(|n| read(n).bytes).collect(),
        }
    }

    /// The frames of both cameras.
    fn both(&mut self) -> (Frame, Frame) {
        (self.draw(&camera(true)), self.draw(&camera(false)))
    }

    fn texture(&self, texel: impl Fn(u32, u32) -> [u8; 4]) -> Texture {
        const N: u32 = 32;
        let texels: Vec<u8> = (0..N * N).flat_map(|i| texel(i % N, i / N)).collect();
        let (format, usage) = (Format::Rgba8Unorm, TextureUsage::SAMPLED);
        let desc = TextureDesc::d2("test.map", N, N, format, usage);
        let device = self.r.device();
        device
            .create_texture_with_levels(&desc, &[&texels])
            .unwrap()
    }
}

fn close(a: &[f32], b: &[f32], by: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

/// The same pixels seen from behind as from in front, and the same surface there.
fn assert_same_surface(front: &Frame, back: &Frame) {
    let drawn = front.drawn();
    assert!(drawn.len() > 500, "{} pixels", drawn.len());
    let mut seen: Vec<usize> = back.drawn().into_iter().map(mirrored).collect();
    seen.sort_unstable();
    assert_eq!(drawn, seen, "the pixels it covers");
    for i in drawn {
        let j = mirrored(i);
        let normals = (front.normal(i), back.normal(j));
        assert!(
            (normals.0 + normals.1).length() < 2e-3,
            "pixel {i}: {normals:?}"
        );
        assert_eq!(front.albedo[i], back.albedo[j], "albedo at {i}");
        // Roughness and metallic, then emission.
        assert!(close(&front.normal[i][2..], &back.normal[j][2..], 1e-3));
        assert!(close(&front.emissive[i][..3], &back.emissive[j][..3], 1e-3));
    }
}

#[test]
fn one_sided_parts_do_not_change() {
    let mut mesh = MeshData::default();
    for x in [-0.75, 0.0, 0.75] {
        sheet(&mut mesh, 0.25, 2, Vec3::new(x, 0.0, 0.0), 0.0);
    }
    let mesh = skinned(mesh);
    // The middle sheet's pixels, with a pixel or two of the background round it.
    let middle = |i: usize| (30..66).contains(&(i % SIZE as usize));
    let mut frames = Vec::new();
    for sides in [
        [0, 0],
        [MATERIAL_FLAG_TWO_SIDED, 0],
        [0, MATERIAL_FLAG_TWO_SIDED],
    ] {
        let Some(mut rig) = Rig::new() else { return };
        rig.spawn(&mesh, &[(OTHER, sides[0]), (PAINT, 0), (OTHER, sides[1])]);
        let (front, back) = rig.both();
        assert!(front.drawn().into_iter().any(middle));
        assert!(!back.drawn().into_iter().any(middle), "{sides:?}");
        assert_eq!(back.drawn().is_empty(), sides == [0, 0], "{sides:?}");
        frames.push(front);
    }
    for frame in &frames[1..] {
        for i in (0..(SIZE * SIZE) as usize).filter(|i| middle(*i)) {
            assert!(frame.pixel(i) == frames[0].pixel(i), "pixel {i}");
        }
    }
}

#[test]
fn a_two_sided_sheet_draws_from_behind() {
    let Some(mut rig) = Rig::new() else { return };
    rig.spawn(&one_sheet(), &[(PAINT, MATERIAL_FLAG_TWO_SIDED)]);
    let (front, back) = rig.both();
    assert_same_surface(&front, &back);
    // The square's own size on the screen, in pixels, within one a side.
    let side = 0.5 / (FAR * (FOV * 0.5).tan()) * SIZE as f32;
    let (least, most) = ((side - 1.0).powi(2), (side + 1.0).powi(2));
    let drawn = back.drawn();
    assert!((least..=most).contains(&(drawn.len() as f32)), "{side}");
    for i in drawn {
        // It faces the camera behind it.
        let n = back.normal(i);
        assert!((n - Vec3::new(0.0, 0.0, -1.0)).length() < 2e-3, "{n:?}");
    }
}

/// The flag is read each frame, with no respawn.
#[test]
fn the_flag_is_read_live() {
    let Some(mut rig) = Rig::new() else { return };
    let (_, materials) = rig.spawn(&one_sheet(), &[(PAINT, 0)]);
    let mut seen = |flags: u32| {
        let scene = rig.r.scene_mut();
        scene.set_material_flags(materials[0], flags).unwrap();
        !rig.draw(&camera(false)).drawn().is_empty()
    };
    assert_eq!(
        [0, MATERIAL_FLAG_TWO_SIDED, 0, MATERIAL_FLAG_TWO_SIDED].map(&mut seen),
        [false, true, false, true]
    );
}

#[test]
fn a_cut_part_is_cut_from_behind_too() {
    let Some(mut rig) = Rig::new() else { return };
    let (id, _) = rig.spawn(&one_sheet(), &[(PAINT, MATERIAL_FLAG_TWO_SIDED)]);
    let whole = rig.draw(&camera(false)).drawn().len();
    // Holes in no mirror-image pattern.
    let holes = rig.texture(|x, y| {
        let hole = (x / 8 + 2 * (y / 8)).is_multiple_of(3);
        [255, 255, 255, if hole { 0 } else { 255 }]
    });
    let cut = PartCoverage {
        texture: Some(holes),
        cutoff: 0.5,
    };
    rig.characters.set_part_coverage(id, 0, Some(cut)).unwrap();
    let (front, back) = rig.both();
    assert_same_surface(&front, &back);
    let left = back.drawn().len();
    assert!(
        left < whole * 4 / 5 && left > whole / 2,
        "{left} of {whole}"
    );
}

#[test]
fn a_normal_map_turns_with_the_side() {
    let Some(mut rig) = Rig::new() else { return };
    let (id, _) = rig.spawn(&one_sheet(), &[(PAINT, MATERIAL_FLAG_TWO_SIDED)]);
    let bumps = rig.texture(|x, y| {
        if (x / 8 + y / 8).is_multiple_of(2) {
            [190, 90, 220, 255]
        } else {
            [90, 140, 220, 255]
        }
    });
    let map = CharacterNormalMap::new(bumps);
    rig.characters.set_normal_map(id, Some(map)).unwrap();
    let (front, back) = rig.both();
    assert_same_surface(&front, &back);
    let tilted = front.drawn().into_iter().filter(|&i| {
        let n = front.normal(i);
        n.z < 0.95
    });
    assert!(tilted.count() > 200, "the map shows");
}

#[test]
fn skin_keeps_its_model_from_behind() {
    let Some(mut rig) = Rig::new() else { return };
    let mut mesh = MeshData::default();
    // One metre's bend: the relief is under a millimetre in the columns compared.
    sheet(&mut mesh, 0.5, 32, Vec3::ZERO, 1.0);
    let (id, _) = rig.spawn(&skinned(mesh), &[(PAINT, MATERIAL_FLAG_TWO_SIDED)]);
    let skin = SkinProfile::with_albedo([0.7, 0.5, 0.4]);
    rig.characters.set_skin(id, Some(skin)).unwrap();
    rig.characters.wait_for_skin_lut();
    let (front, back) = rig.both();
    let w = SIZE as usize;
    for y in w / 2 - 8..w / 2 + 8 {
        for x in w / 2 - 1..=w / 2 {
            let i = y * w + x;
            let j = mirrored(i);
            let (a, b) = (front.emissive[i][3], back.emissive[j][3]);
            assert_eq!(decode_model_word(a).0, SKIN_MODEL_ID, "{a}");
            assert_eq!(a, b, "the model word");
            let (a, b) = (front.normal[i][3], back.normal[j][3]);
            assert!(a > 2e-3, "it is curved: {a}");
            assert!((a - b).abs() < 5e-5, "curvature {a} and {b}");
        }
    }
}

/// From outside, a closed body's inner side is always behind its outer one.
#[test]
fn a_closed_two_sided_box_looks_the_same() {
    let eye = at(1.2, 0.9, 2.4);
    let view = View::perspective(ViewId(0), eye, FOV, SIZE, SIZE).looking_at(WorldPos::ORIGIN);
    let frames = [0, MATERIAL_FLAG_TWO_SIDED].map(|flags| {
        let mut rig = Rig::new()?;
        rig.spawn(&skinned(MeshData::cube(0.4)), &[(PAINT, flags)]);
        Some(rig.draw(&view))
    });
    let [Some(one), Some(both)] = frames else {
        return;
    };
    assert!(one.drawn().len() > 500);
    for ((name, a), b) in TARGETS.iter().zip(&one.bytes).zip(&both.bytes) {
        assert!(a == b, "{name}");
    }
}

#[test]
fn both_sides_have_motion() {
    let Some(mut rig) = Rig::new() else { return };
    let (id, _) = rig.spawn(&one_sheet(), &[(PAINT, MATERIAL_FLAG_TWO_SIDED)]);
    let step = Vec3::new(0.06, 0.03, 0.0);
    // A metre at the sheet, as a share of the picture.
    let share = 0.5 / (FAR * (FOV * 0.5).tan());
    for (front, right) in [(true, 1.0), (false, -1.0)] {
        for place in [Vec3::ZERO, step] {
            let scene = rig.r.scene_mut();
            let to = at(place.x, place.y, place.z);
            rig.characters
                .set_transform(scene, id, to, Quat::IDENTITY, Vec3::ONE)
                .unwrap();
            let frame = rig.draw(&camera(front));
            if place == Vec3::ZERO {
                continue;
            }
            let expected = [step.x * right * share, -step.y * share];
            let drawn = frame.drawn();
            assert!(drawn.len() > 500);
            for i in drawn {
                let motion = &frame.motion[i][..2];
                assert!(close(motion, &expected, 1e-4), "{motion:?}, {expected:?}");
            }
        }
    }
}

/// A simulated cape behind a narrow body, looked at from the body's side: what shows on either
/// side of the body is the cape's inner side.
#[test]
fn a_two_sided_cape_shows_its_inner_side() {
    let mut mesh = MeshData::default();
    sheet(&mut mesh, 0.1, 1, Vec3::new(0.0, 0.0, -0.3), 0.0);
    sheet(&mut mesh, 0.5, 12, Vec3::ZERO, 0.0);
    let mesh = skinned(mesh);
    let rows = [[
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0f32,
    ]];
    for (flags, shows) in [(MATERIAL_FLAG_TWO_SIDED, true), (0, false)] {
        let Some(mut rig) = Rig::new() else { return };
        // The body is two-sided in both, so it is seen in both.
        let body = (OTHER, MATERIAL_FLAG_TWO_SIDED);
        let (id, _) = rig.spawn(&mesh, &[body, (PAINT, flags)]);
        let part = rig
            .characters
            .cloth_part(euc_char_render::CharacterMeshId(0), &mesh, 1)
            .unwrap();
        let first = part.vertices().start;
        let desc = CharacterClothDesc {
            anchor: 0,
            pinned: (first..first + 13).collect(),
            cloth: ClothDesc::new(ClothMesh::default(), Vec::new()),
        };
        let pose = ClothPose {
            position: WorldPos::ORIGIN,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            rows: &rows,
        };
        let mut cape = CharacterCloth::new(part, &desc, &pose).unwrap();
        for _ in 0..30 {
            let wind = Vec3::new(0.0, 0.0, 1.5);
            cape.step(&pose, 1.0 / 60.0, wind, &[]).unwrap();
        }
        rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
        let frame = rig.draw(&camera(false));
        assert_eq!(rig.characters.cloth_stats().drawn, 1);
        let (mut red, mut blue) = (0, 0);
        for i in frame.drawn() {
            let [r, _, b, _] = frame.albedo[i];
            if r > b {
                red += 1;
                assert!(frame.normal(i).z < 0.0, "it faces the camera");
            } else {
                blue += 1;
            }
        }
        assert!(blue > 50, "{blue} pixels of the body");
        assert_eq!(red > 500, shows, "{red} pixels of the cape");
        assert!(shows || red == 0, "{red} pixels of the cape");
    }
}
