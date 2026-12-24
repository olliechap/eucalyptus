//! Alpha-cut crowd parts (CHAR-35) on whatever adapter is present (lavapipe here): a crowd mesh
//! part given CHAR-20's coverage is cut in the G-buffer, the renderer's shadow views and
//! lighting's maps, on the promoted character and in a masked impostor bake, and uncut parts keep
//! CHAR-32's bytes. Each GPU test returns early with no adapter. Generated data only: CHAR-07's
//! bar and CHAR-28's tube with a card beside them, CHAR-20's checker coverage, grey, green and
//! plain materials, atlases built from joint transforms, seeds from `splitmix64`.
//!
//! The same rig checks colour, metal-rough and emissive maps on crowd parts (CHAR-40): a mapped
//! crowd part draws as its mapped character twin, unmapped and white-mapped parts keep their
//! bytes, and a promoted pedestrian keeps the mesh's maps.

use euc_char_render::{
    appearance_variant, crowd_posed_mesh, AnimTexture, CharacterDesc, CharacterError,
    CharacterFeature, CharacterId, CharacterLodChain, CharacterMeshId, CharacterPose,
    CharacterTier, Characters, CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm, CrowdFrame,
    CrowdId, CrowdMeshId, CrowdShadowStats, CrowdVariant, CrowdVariantTable, Crowds, PartCoverage,
    PartDomain, PartMaps, SkinnedCharacter,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_geometry::{ImpostorFeature, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeAlpha, BakeMaterial, BakeMesh, BakeSection, BakeTexture, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    CASCADE_SHADOWS,
};
use euc_math::{splitmix64, DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::{
    DebugView, FrameInput, Mat4Ext, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc,
    View, ViewId,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

/// The LOD table's reference field of view, so a screen-size distance is the distance.
const FOV: f32 = 60.0 * std::f32::consts::PI / 180.0;
const PHASE: f32 = 0.25;
const CLIP_KEY: u64 = 11;
/// The impostor column of the tube's rigs (`r.char.lod_distances_m` "1, 2, 6") and its default
/// band of 10%: a member at 6.3 m draws as both forms at share 8.
const COLUMN: f32 = 6.0;
const BAND_D: f32 = 6.3;

/// The bake's atlas: R5's bake at the largest size the ruling allows, so a part's colour reaches
/// its interior at the 5 m switch footprint.
const BAKE_PX: u32 = 2048;

const GREY: [f32; 3] = [0.5, 0.5, 0.5];
const GREEN: [f32; 3] = [0.2, 0.6, 0.3];
const PLAIN: [f32; 3] = [0.6, 0.5, 0.4];
fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ---------------------------------------------------------------------------------------------
// Meshes and atlases

/// Splits `mesh` into parts by height: a triangle whose vertices' mean height is below
/// `cuts[k]` (and not below an earlier cut) is in part k, the rest in the last part. The index
/// buffer is reordered part by part, and `submeshes` names the ranges when `parts` is set;
/// otherwise the same reordered mesh has no submeshes, so the two draw the same triangles.
fn split(mesh: &MeshData, cuts: &[f32], parts: bool) -> MeshData {
    let mut out = mesh.clone();
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); cuts.len() + 1];
    for tri in mesh.indices.chunks(3) {
        let mean = tri
            .iter()
            .map(|&v| mesh.positions[v as usize][1])
            .sum::<f32>()
            / 3.0;
        let part = cuts.iter().position(|c| mean < *c).unwrap_or(cuts.len());
        buckets[part].extend_from_slice(tri);
    }
    out.indices.clear();
    out.submeshes.clear();
    for bucket in buckets {
        assert!(!bucket.is_empty(), "every part has triangles");
        let start = out.indices.len() as u32;
        out.indices.extend(bucket);
        out.submeshes.push(start..out.indices.len() as u32);
    }
    if !parts {
        out.submeshes.clear();
    }
    out
}

/// Two parts split at the joint (1 m).
fn halves(mesh: &MeshData) -> MeshData {
    split(mesh, &[1.0], true)
}

fn rows_of(t: &Transform) -> [f32; 12] {
    euc_renderer::math::instance_matrix(t, Vec3::ZERO).to_affine_rows()
}

/// CHAR-07's bar, 2 m tall: rings of four vertices; the lower rings follow joint 0, the middle
/// ring is shared, the upper rings follow joint 1, and one ring's weights do not sum to one.
/// With `caps`, CHAR-25's caps close it, so its shadow from above is solid.
fn bar(caps: bool) -> MeshData {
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
    if caps {
        for top in [0u32, 20] {
            mesh.indices
                .extend([top, top + 1, top + 2, top, top + 2, top + 3]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

/// The bar's two joints with the upper one bent by `angle` about Z at 1 m, and the whole lifted
/// by `lift`.
fn bend(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    let up = Vec3::new(0.0, lift, 0.0);
    [
        rows_of(&Transform {
            translation: up,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }),
        rows_of(&Transform {
            translation: pivot - rotation.rotate(pivot) + up,
            rotation,
            scale: Vec3::ONE,
        }),
    ]
}

/// CHAR-07's two clips for the bar: `swing` (key 11, 8 frames) and `lift` (key 22, 5 frames).
fn bar_atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| bend(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(11, 8.0 / 30.0, 8, &swing).unwrap();
    let lift: Vec<[f32; 12]> = (0..5)
        .flat_map(|f| bend(0.2, 0.3 * (std::f32::consts::TAU * f as f32 / 5.0).sin()))
        .collect();
    atlas.add_clip(22, 5.0 / 30.0, 5, &lift).unwrap();
    atlas
}

/// Joint rows: joint 0 lifted by `lift`, joint 1 turned by `angle` about Z at 1 m.
fn rows(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let (s, c) = (angle.sin(), angle.cos());
    [
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, lift, 0.0, 0.0, 1.0, 0.0],
        [c, -s, 0.0, s, s, c, 0.0, 1.0 - c + lift, 0.0, 0.0, 1.0, 0.0],
    ]
}

/// CHAR-28's tube: 2 m of twelve sides, the lower half on joint 0, the upper on joint 1.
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

/// CHAR-28's `swing` (key 11, 8 frames) for the tube.
fn tube_atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| rows(0.6 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(CLIP_KEY, 8.0 / 30.0, 8, &swing).unwrap();
    atlas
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
// Captures

/// The sRGB byte value of a linear colour channel, as the `Albedo` capture stores it.
fn encode(linear: f32) -> f32 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    s * 255.0
}

/// A colour as the `Albedo` capture stores it, in 255ths (CHAR-26's `look_bytes`).
fn look_bytes(colour: [f32; 3]) -> [f32; 3] {
    colour.map(encode)
}

fn diff(pixel: &[u8], want: [f32; 3]) -> f32 {
    (0..3)
        .map(|c| (f32::from(pixel[c]) - want[c]).abs())
        .fold(0.0, f32::max)
}

/// Pixels that differ from `background`.
fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .chunks(4)
        .zip(background.chunks(4))
        .map(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2))
        .collect()
}

fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|m| **m).count()
}

/// Pixels pressing against the silhouette of either of two twins and nowhere else (CHAR-28).
fn holes_and_extras(f: &[bool], b: &[bool], i: &[bool]) -> (usize, usize) {
    let holes = (0..f.len()).filter(|&k| b[k] && i[k] && !f[k]).count();
    let extras = (0..f.len()).filter(|&k| f[k] && !b[k] && !i[k]).count();
    (holes, extras)
}

// ---------------------------------------------------------------------------------------------
// The rig

/// How lighting is wired (CHAR-25's rigs).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lighting {
    Off,
    Hook,
}

struct Rig {
    r: Renderer,
    crowds: Crowds,
    characters: Characters,
    impostors: Impostors,
    lighting: Option<LightingHandle>,
    grey: MaterialId,
    plain: MaterialId,
    green: MaterialId,
}

fn rig(lighting: Lighting) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let characters = feature.characters();
    let casters = feature.casters();
    r.add_feature(Box::new(feature)).expect("feature");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .expect("impostor feature");
    crowds.use_impostors(impostors.clone());
    let lighting = (lighting == Lighting::Hook).then(|| {
        let feature = LightingFeature::new()
            .with_casters(casters)
            .with_impostors(impostors.clone());
        let handle = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        handle.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            cascades: 1,
            shadow_distance_m: 12.0,
            shadow_resolution: 1024,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        let mut sun = LightDesc::directional(Vec3::new(0.1, -0.5, -0.85).normalize_or_zero(), 5.0);
        sun.contact_shadows = false;
        handle.set_light(1, sun);
        handle.request_capture(&[CASCADE_SHADOWS]);
        handle
    });
    let mut material = |c: [f32; 3]| {
        r.scene_mut().add_material(MaterialParams {
            base_color: [c[0], c[1], c[2], 1.0],
            roughness: 0.5,
            ..MaterialParams::default()
        })
    };
    let (grey, plain, green) = (material(GREY), material(PLAIN), material(GREEN));
    characters.set_lod_chain(CharacterLodChain {
        distances_m: [1.0, 2.0, COLUMN],
        ..CharacterLodChain::default()
    });
    Some(Rig {
        r,
        crowds,
        characters,
        impostors,
        lighting,
        grey,
        plain,
        green,
    })
}

/// A crowd mesh and its clip.
#[derive(Clone, Copy)]
struct Mesh {
    id: CrowdMeshId,
    clip: Option<CrowdClip>,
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

    fn spawn(
        &mut self,
        mesh: Mesh,
        position: WorldPos,
        seed: Option<u64>,
        tier: CharacterTier,
    ) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    seed,
                    ..CrowdDesc::new(mesh.id, self.plain, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, mesh.clip, PHASE).unwrap();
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

    fn ecs_frame(&mut self, world: &World, view: &View) {
        self.r.extract(world);
        self.frame(std::slice::from_ref(view));
    }

    fn ecs_capture(&mut self, world: &World, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.extract(world);
        self.capture(view, debug)
    }

    /// The impostor's share of a member's pixels in sixteenths (CHAR-31's `share`).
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

    /// Live characters by scanning ids below `below`.
    fn live_characters(&self, below: u32) -> Vec<CharacterId> {
        (0..below)
            .map(CharacterId)
            .filter(|id| self.characters.instance(*id).is_some())
            .collect()
    }

    /// An ECS pedestrian of crowd mesh `mesh` and character mesh `char_mesh` (in that order) seeded `seed`, in
    /// crowd form when `crowd`.
    fn pedestrian(
        &self,
        world: &mut World,
        (mesh, char_mesh): (CrowdMeshId, CharacterMeshId),
        pose: &[[f32; 12]],
        position: WorldPos,
        seed: Option<u64>,
        crowd: bool,
    ) -> Entity {
        let e = world.spawn();
        world
            .insert(e, SkinnedCharacter::new(char_mesh, self.plain))
            .unwrap();
        world
            .insert(
                e,
                CharacterPose {
                    rows: pose.to_vec(),
                },
            )
            .unwrap();
        world
            .insert(
                e,
                CrowdCharacter {
                    seed,
                    ..CrowdCharacter::new(mesh, self.plain)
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
        if crowd {
            world.insert(e, crowd_frame()).unwrap();
        }
        e
    }

    /// The cascade of `view` after the last frame.
    fn cascade(&self, view: &View) -> Vec<f32> {
        self.lighting
            .as_ref()
            .unwrap()
            .read_capture_layer(self.r.device(), view.id, CASCADE_SHADOWS, 0)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }

    /// The renderer's shadow view `id`'s depth after the last frame.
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

fn crowd_frame() -> CrowdFrame {
    CrowdFrame {
        clip_key: CLIP_KEY,
        phase: PHASE,
        facing: 0.0,
    }
}

/// Looking down -Z from 1 m up.
fn camera(size: u32) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 0.0), FOV, size, size).looking_at(at(0.0, 1.0, -10.0))
}

/// CHAR-25's views: looking down at the origin from above as the sun does, and a shadow view
/// looking down -Z at the bar from 5 m south.
fn high_camera() -> View {
    View::perspective(ViewId(0), at(0.0, 5.0, 7.0), 1.0, 96, 64).looking_at(at(0.0, 0.5, 0.0))
}

fn shadow_view() -> View {
    View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 3.0, 10.0, 128)
}

// ---------------------------------------------------------------------------------------------
// Cards and coverage

/// CHAR-20's coverage maps are 32 × 32: the checker's cells are 8 texels.
const MAP: u32 = 32;
const CUTOFF: f32 = 0.5;
/// The card: 1 m square beside the upper half, from `CARD_X` across and 1 m up.
const CARD_X: f32 = 0.35;
const CARD: f32 = 1.0;

/// A coverage map's texels: white, with `alpha(x, y)` as alpha. The same bytes are uploaded and
/// given to the bake.
fn coverage_texels(alpha: impl Fn(u32, u32) -> u8) -> Vec<u8> {
    let mut texels = Vec::new();
    for y in 0..MAP {
        for x in 0..MAP {
            texels.extend([255, 255, 255, alpha(x, y)]);
        }
    }
    texels
}

/// CHAR-20's 4 × 4 checker.
fn checker_texels() -> Vec<u8> {
    let check = MAP / 4;
    coverage_texels(|x, y| {
        if (x / check + y / check).is_multiple_of(2) {
            255
        } else {
            0
        }
    })
}

/// Every texel below the cutoff.
fn below_texels() -> Vec<u8> {
    coverage_texels(|_, _| 64)
}

fn upload(rig: &Rig, texels: &[u8]) -> Texture {
    rig.r
        .device()
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.coverage",
                MAP,
                MAP,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[texels],
        )
        .unwrap()
}

/// The checker, all-below and the checker at cutoff 0 in `rig`.
struct Maps {
    checker: PartCoverage,
    below: PartCoverage,
    zero: PartCoverage,
}

fn maps(rig: &Rig) -> Maps {
    let checker = upload(rig, &checker_texels());
    Maps {
        checker: PartCoverage::cut(checker, CUTOFF),
        below: PartCoverage::cut(upload(rig, &below_texels()), CUTOFF),
        zero: PartCoverage::cut(checker, 0.0),
    }
}

/// `mesh` with a card appended as its last part: two back-to-back quads (so a turned member
/// still shows one face), UVs (0, 0) to (1, 1), every vertex on joint 1, so it bends with the
/// upper half.
fn carded(mesh: &MeshData) -> MeshData {
    let mut out = mesh.clone();
    let mut parts = mesh.parts();
    let start = out.indices.len() as u32;
    let (x0, x1, y0, y1) = (CARD_X, CARD_X + CARD, 1.0, 1.0 + CARD);
    for (normal, corners) in [
        (1.0f32, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]),
        (-1.0, [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]),
    ] {
        let base = out.positions.len() as u32;
        for (x, y) in corners {
            out.positions.push([x, y, 0.0]);
            out.normals.push([0.0, 0.0, normal]);
            out.uvs.push([(x - x0) / CARD, 1.0 - (y - y0) / CARD]);
            out.joints.push([1, 0, 0, 0]);
            out.weights.push([1.0, 0.0, 0.0, 0.0]);
            out.tangents.push([1.0, 0.0, 0.0, 1.0]);
        }
        out.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    parts.push(start..out.indices.len() as u32);
    out.submeshes = parts;
    out
}

/// One row (outfit 0, untinted) with the outfit `[grey, green]`: bar or tube grey, card green.
fn bind_card(rig: &mut Rig, mesh: CrowdMeshId) {
    let t = CrowdVariantTable {
        version: 1,
        outfits: vec!["outfit_a".into()],
        variants: vec![CrowdVariant {
            outfit: 0,
            tint: (1.0, 1.0, 1.0),
        }],
    };
    let outfits = vec![vec![rig.grey, rig.green]];
    let id = rig
        .crowds
        .add_part_variants(rig.r.scene(), &t, &outfits)
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), mesh, Some(id))
        .unwrap();
}

/// The impostor of a carded `mesh` posed at `PHASE` in `[grey, green]`, as R9 says: one section a
/// part, the card's masked by the coverage `texels` at `CUTOFF` (unmasked with `None`), and the
/// posed mesh's uvs.
fn bake_card(
    mesh: &MeshData,
    atlas: &AnimTexture,
    clip: Option<CrowdClip>,
    texels: Option<&[u8]>,
) -> Impostor {
    let posed = crowd_posed_mesh(mesh, atlas, clip, PHASE).unwrap();
    let parts = posed.parts();
    let sections: Vec<BakeSection> = parts
        .iter()
        .enumerate()
        .map(|(k, range)| BakeSection {
            first_index: range.start,
            index_count: range.end - range.start,
            material: (k + 1 == parts.len()) as u32,
        })
        .collect();
    let texture = texels.map(|t| BakeTexture {
        width: MAP,
        height: MAP,
        rgba: t.to_vec(),
        srgb: false,
    });
    let materials = [
        BakeMaterial {
            base_color: [GREY[0], GREY[1], GREY[2], 1.0],
            roughness: 0.5,
            ..BakeMaterial::default()
        },
        BakeMaterial {
            base_color: [GREEN[0], GREEN[1], GREEN[2], 1.0],
            roughness: 0.5,
            alpha: if texture.is_some() {
                BakeAlpha::Mask(CUTOFF)
            } else {
                BakeAlpha::Opaque
            },
            base_color_texture: texture.as_ref(),
            double_sided: false,
            ..BakeMaterial::default()
        },
    ];
    let bake_mesh = BakeMesh {
        positions: &posed.positions,
        normals: &posed.normals,
        uv0: &posed.uvs,
        indices: &posed.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Sphere,
        frames: 12,
        atlas_px: BAKE_PX,
        supersample: 2,
        ..ImpostorSettings::default()
    };
    bake_impostor(&bake_mesh, &materials, &settings).unwrap().0
}

/// Looking at the origin from 4 m south, 1 m up (CHAR-07's camera at `size`).
fn bar_view(size: u32) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 4.0), 1.0, size, size).looking_at(at(0.0, 1.0, 0.0))
}

/// The card's pixels in an `Albedo` capture: covered, and nearer the card's green than grey.
fn card_pixels(albedo: &[u8], background: &[u8]) -> Vec<bool> {
    let (green, grey) = (look_bytes(GREEN), look_bytes(GREY));
    covered(albedo, background)
        .iter()
        .enumerate()
        .map(|(k, c)| *c && diff(&albedo[k * 4..], green) < diff(&albedo[k * 4..], grey))
        .collect()
}

/// The share of `region` set in `mask`.
fn share_in(mask: &[bool], region: &[bool]) -> f32 {
    let n = count(region);
    let kept = (0..region.len()).filter(|&k| region[k] && mask[k]).count();
    kept as f32 / n.max(1) as f32
}

/// The approximate side, in pixels, of one checker cell over `region` (the card is 4 × 4 cells).
fn cell_side(region: &[bool]) -> f32 {
    (count(region) as f32 / 16.0).sqrt()
}

fn depth_cover(depth: &[f32]) -> Vec<bool> {
    depth.iter().map(|d| *d > 0.0).collect()
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

fn depth_gap(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .filter(|(x, y)| **x > 0.0 && **y > 0.0)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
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

impl Rig {
    fn counter(&self, name: &str) -> Option<u64> {
        self.r
            .feature_counters(CharacterFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    }

    /// The carded bar's crowd member (bound to `[grey, green]`) or its character twin
    /// (`spawn_parts([grey, green])`), at the origin turned by `facing`, posed at `phase`.
    fn bar_member(&mut self, mesh: Mesh, facing: f32, phase: f32) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    seed: Some(seed_of(0, 1)),
                    ..CrowdDesc::new(mesh.id, self.plain, WorldPos::ORIGIN)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, mesh.clip, phase).unwrap();
        id
    }

    fn bar_twin(&mut self, mesh: CharacterMeshId, facing: f32, phase: f32) -> CharacterId {
        let (grey, green) = (self.grey, self.green);
        let id = self
            .characters
            .spawn_parts(
                self.r.scene_mut(),
                CharacterDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    ..CharacterDesc::new(mesh, grey, WorldPos::ORIGIN)
                },
                &[grey, green],
            )
            .unwrap();
        let atlas = bar_atlas();
        let mut rows = Vec::new();
        atlas.sample_rows(atlas.clip(11), phase, &mut rows);
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, &rows)
            .unwrap();
        id
    }
}

// ---------------------------------------------------------------------------------------------
// Tests

#[test]
fn crowd_part_coverage_is_validated_and_kept_per_mesh_part() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let a = rig.add_mesh(&carded(&bar(false)), bar_atlas(), 11);
    let b = rig.add_mesh(&carded(&bar(false)), bar_atlas(), 11);
    let one = rig.add_mesh(&bar(false), bar_atlas(), 11);
    let m = maps(&rig);
    // Refusals, in order: the cutoff first, even on an unknown mesh.
    for bad in [f32::NAN, -0.1, 1.1] {
        let c = PartCoverage {
            cutoff: bad,
            ..m.checker
        };
        assert!(matches!(
            rig.crowds.set_part_coverage(a.id, 1, Some(c)),
            Err(CharacterError::InvalidCoverage)
        ));
        assert!(matches!(
            rig.crowds.set_part_coverage(CrowdMeshId(99), 1, Some(c)),
            Err(CharacterError::InvalidCoverage)
        ));
    }
    assert!(matches!(
        rig.crowds
            .set_part_coverage(CrowdMeshId(99), 0, Some(m.checker)),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    assert!(matches!(
        rig.crowds.set_part_coverage(a.id, 2, Some(m.checker)),
        Err(CharacterError::UnknownPart { part: 2, parts: 2 })
    ));
    // Read back, domains, removal.
    assert_eq!(rig.crowds.part_domain(a.id, 1), Some(PartDomain::Opaque));
    rig.crowds
        .set_part_coverage(a.id, 1, Some(m.checker))
        .unwrap();
    assert_eq!(rig.crowds.part_coverage(a.id, 1), Some(m.checker));
    assert_eq!(rig.crowds.part_domain(a.id, 1), Some(PartDomain::AlphaCut));
    assert_eq!(rig.crowds.part_domain(a.id, 0), Some(PartDomain::Opaque));
    assert_eq!(rig.crowds.part_domain(a.id, 2), None);
    assert_eq!(rig.crowds.part_domain(CrowdMeshId(99), 0), None);
    rig.crowds.set_part_coverage(b.id, 1, Some(m.zero)).unwrap();
    assert_eq!(rig.crowds.part_domain(b.id, 1), Some(PartDomain::Opaque));
    // Two meshes keep theirs apart.
    assert_eq!(rig.crowds.part_coverage(b.id, 1), Some(m.zero));
    assert_eq!(rig.crowds.part_coverage(a.id, 1), Some(m.checker));
    // A one-part mesh takes one on part 0.
    rig.crowds
        .set_part_coverage(one.id, 0, Some(m.checker))
        .unwrap();
    assert_eq!(
        rig.crowds.part_domain(one.id, 0),
        Some(PartDomain::AlphaCut)
    );
    rig.crowds.set_part_coverage(one.id, 0, None).unwrap();
    assert_eq!(rig.crowds.part_coverage(one.id, 0), None);
    // Batches: the cut part's is cut, every other one not; the same draws as with no coverage.
    let view = bar_view(64);
    for (mesh, x) in [(a, -1.0), (b, 0.0), (one, 1.0)] {
        rig.spawn(mesh, at(x, 0.0, 0.0), None, CharacterTier::Active);
    }
    rig.frame(std::slice::from_ref(&view));
    let cut = rig.crowds.batches();
    assert_eq!(
        cut.iter()
            .map(|b| (b.mesh, b.part, b.cut))
            .collect::<Vec<_>>(),
        vec![
            (a.id, 0, false),
            (a.id, 1, true),
            (b.id, 0, false),
            (b.id, 1, false),
            (one.id, 0, false)
        ]
    );
    let stats = rig.crowds.stats();
    rig.crowds.set_part_coverage(a.id, 1, None).unwrap();
    rig.frame(std::slice::from_ref(&view));
    let uncut = rig.crowds.batches();
    assert!(uncut.iter().all(|b| !b.cut));
    let key =
        |b: &euc_char_render::CrowdRenderBatch| (b.mesh, b.part, b.first_instance, b.instances);
    assert_eq!(
        cut.iter().map(key).collect::<Vec<_>>(),
        uncut.iter().map(key).collect::<Vec<_>>()
    );
    assert_eq!(rig.crowds.stats(), stats);
}

#[test]
fn a_cut_crowd_part_draws_like_its_cut_character_twin() {
    let (Some(mut crowd), Some(mut twin)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let mesh = carded(&bar(false));
    let m = crowd.add_mesh(&mesh, bar_atlas(), 11);
    bind_card(&mut crowd, m.id);
    let char_mesh = twin
        .characters
        .add_mesh(&twin.r.device().clone(), twin.r.scene_mut(), &mesh)
        .unwrap();
    let (cm, tm) = (maps(&crowd), maps(&twin));
    // 512, the ruling's largest view: at 256 the 2.2 rad pose leaves R under 1,500 pixels.
    const SIZE: u32 = 512;
    let view = bar_view(SIZE);
    let background = crowd.capture(&view, DebugView::Albedo);
    let _ = twin.capture(&view, DebugView::Albedo);
    let mut worst = (0.0f32, 0u8);
    let mut report = Vec::new();
    for (phase, facing) in [(0.3, 0.0), (0.71, 0.0), (0.3, 2.2), (0.55, -0.8)] {
        let id = crowd.bar_member(m, facing, phase);
        let character = twin.bar_twin(char_mesh, facing, phase);
        let mut region = Vec::new();
        for (what, c, t) in [
            ("uncut", None, None),
            ("checker", Some(cm.checker), Some(tm.checker)),
            ("all below", Some(cm.below), Some(tm.below)),
        ] {
            crowd.crowds.set_part_coverage(m.id, 1, c).unwrap();
            twin.characters.set_part_coverage(character, 1, t).unwrap();
            let mut shots = Vec::new();
            for debug in [DebugView::Albedo, DebugView::Normals, DebugView::Depth] {
                shots.push((crowd.capture(&view, debug), twin.capture(&view, debug)));
            }
            let dc = |d: &[u8]| -> Vec<bool> { d.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect() };
            let (a, b) = (dc(&shots[2].0), dc(&shots[2].1));
            for (k, (x, y)) in shots.iter().enumerate() {
                let (share, channel) = compare(x, &a, y, &b);
                worst = (worst.0.max(share), worst.1.max(channel));
                assert!(
                    share <= 0.01,
                    "{phase} {facing} {what} capture {k}: {share} differ"
                );
                assert!(
                    channel <= 2,
                    "{phase} {facing} {what} capture {k}: channels by {channel}"
                );
            }
            let (ca, ta) = (
                card_pixels(&shots[0].0, &background),
                card_pixels(&shots[0].1, &background),
            );
            if what == "uncut" {
                region = ca.clone();
                let n = count(&region);
                assert!(n >= 1_500, "{phase} {facing}: R of {n} pixels");
                assert!(cell_side(&region) >= 8.0, "{phase} {facing}: cells");
            }
            let (kc, kt) = (share_in(&ca, &region), share_in(&ta, &region));
            report.push(format!(
                "phase {phase} facing {facing} {what}: R {} pixels, crowd keeps {kc:.3}, twin {kt:.3}",
                count(&region)
            ));
            match what {
                "uncut" => assert!(kc >= 0.999 && kt >= 0.99, "{what}: {kc} {kt}"),
                "checker" => {
                    assert!(
                        (0.3..=0.7).contains(&kc),
                        "{phase} {facing}: crowd keeps {kc}"
                    );
                    assert!(
                        (0.3..=0.7).contains(&kt),
                        "{phase} {facing}: twin keeps {kt}"
                    );
                }
                _ => assert!(kc == 0.0 && kt == 0.0, "{what}: {kc} {kt}"),
            }
        }
        crowd.crowds.despawn(crowd.r.scene_mut(), id);
        twin.characters.despawn(twin.r.scene_mut(), character);
    }
    for line in report {
        println!("{line}");
    }
    println!(
        "cut crowd part against its cut character twin: {:.4} of covered pixels differ, channels by {}",
        worst.0, worst.1
    );
}

#[test]
fn a_cut_crowd_part_casts_its_holes_like_its_character_twin() {
    let phase = 0.3;
    // The renderer's shadow view, then lighting's cascade.
    for lighting in [Lighting::Off, Lighting::Hook] {
        let (Some(mut crowd), Some(mut twin)) = (rig(lighting), rig(lighting)) else {
            return;
        };
        let mesh = carded(&bar(true));
        let m = crowd.add_mesh(&mesh, bar_atlas(), 11);
        bind_card(&mut crowd, m.id);
        let char_mesh = twin
            .characters
            .add_mesh(&twin.r.device().clone(), twin.r.scene_mut(), &mesh)
            .unwrap();
        let (cm, tm) = (maps(&crowd), maps(&twin));
        let _id = crowd.bar_member(m, 0.0, phase);
        let character = twin.bar_twin(char_mesh, 0.0, phase);
        let views: Vec<View> = match lighting {
            Lighting::Off => vec![
                bar_view(64),
                View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 4.0, 10.0, 192),
            ],
            Lighting::Hook => vec![high_camera()],
        };
        let read = |r: &Rig| match lighting {
            Lighting::Off => r.shadow_depth(ViewId(1)),
            Lighting::Hook => r.cascade(&views[0]),
        };
        let mut depths = Vec::new();
        for (what, c, t) in [
            ("uncut", None, None),
            ("all below", Some(cm.below), Some(tm.below)),
            ("checker", Some(cm.checker), Some(tm.checker)),
        ] {
            crowd.crowds.set_part_coverage(m.id, 1, c).unwrap();
            twin.characters.set_part_coverage(character, 1, t).unwrap();
            for _ in 0..3 {
                crowd.frame(&views);
                twin.frame(&views);
            }
            let (a, b) = (read(&crowd), read(&twin));
            let (ca, cb) = (depth_cover(&a), depth_cover(&b));
            let (overlap, gap) = (iou(&ca, &cb), depth_gap(&a, &b));
            println!(
                "{lighting:?} {what}: crowd {} texels, twin {} texels, IoU {overlap:.4}, depth gap {gap:e}",
                count(&ca),
                count(&cb)
            );
            assert!(overlap >= 0.995, "{lighting:?} {what}: IoU {overlap}");
            assert!(gap <= 1e-4, "{lighting:?} {what}: depth gap {gap}");
            assert_eq!(
                crowd.crowds.shadow_stats(),
                CrowdShadowStats {
                    casting: 1,
                    shadow_drawn: u32::from(lighting == Lighting::Off)
                },
                "{lighting:?} {what}"
            );
            if lighting == Lighting::Hook {
                let casters = crowd
                    .lighting
                    .as_ref()
                    .unwrap()
                    .stats()
                    .shadow_feature_casters;
                assert_eq!(casters, 1, "{what}: casters count members");
                assert_eq!(crowd.counter("crowd_map_drawn"), Some(1), "{what}");
            }
            depths.push((ca, cb));
        }
        // The card's shadow region: what the uncut card casts that the all-below one does not.
        let region: Vec<bool> = (0..depths[0].0.len())
            .map(|k| depths[0].0[k] && !depths[1].0[k])
            .collect();
        let n = count(&region);
        println!("{lighting:?}: the card's shadow region is {n} texels");
        assert!(n >= 1_000, "{lighting:?}: region of {n} texels");
        assert!(cell_side(&region) >= 8.0, "{lighting:?}: cells");
        for (k, (ca, cb)) in depths.iter().enumerate() {
            let (kc, kt) = (share_in(ca, &region), share_in(cb, &region));
            println!(
                "{lighting:?} run {k}: the card's shadow keeps {kc:.3} (crowd), {kt:.3} (twin)"
            );
            match k {
                0 => assert!(kc == 1.0 && kt >= 0.99),
                1 => assert!(kc == 0.0 && kt <= 0.01),
                _ => {
                    assert!((0.3..=0.7).contains(&kc), "{lighting:?}: crowd keeps {kc}");
                    assert!((0.3..=0.7).contains(&kt), "{lighting:?}: twin keeps {kt}");
                }
            }
        }
    }
}

/// Every capture of one run of `uncut_crowd_parts_keep_char_32_s_bytes`: the `Albedo`, `Normals`,
/// `Depth` and `InstanceIds` captures, then the shadow view's and the cascade's depths.
struct Shots {
    images: Vec<Vec<u8>>,
    shadow: Vec<f32>,
    cascade: Vec<f32>,
}

fn shots(rig: &mut Rig, main: &View) -> Shots {
    let views = [main.clone(), shadow_view()];
    rig.frame(&views);
    let shadow = rig.shadow_depth(ViewId(1));
    let cascade = rig.cascade(main);
    let images = [
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::Depth,
        DebugView::InstanceIds,
    ]
    .map(|d| rig.capture(main, d))
    .to_vec();
    Shots {
        images,
        shadow,
        cascade,
    }
}

#[test]
fn uncut_crowd_parts_keep_char_32_s_bytes() {
    let main = bar_view(128);
    // Three runs: never cut; the checker given and then removed; a texture at cutoff 0.
    let mut runs = Vec::new();
    for run in 0..3 {
        let Some(mut rig) = rig(Lighting::Hook) else {
            return;
        };
        let m = rig.add_mesh(&carded(&bar(true)), bar_atlas(), 11);
        bind_card(&mut rig, m.id);
        let maps = maps(&rig);
        rig.bar_member(m, 0.4, 0.3);
        match run {
            1 => rig
                .crowds
                .set_part_coverage(m.id, 1, Some(maps.checker))
                .unwrap(),
            2 => rig
                .crowds
                .set_part_coverage(m.id, 1, Some(maps.zero))
                .unwrap(),
            _ => {}
        }
        rig.frame(&[main.clone(), shadow_view()]);
        if run == 1 {
            assert!(rig.crowds.batches().iter().any(|b| b.cut));
            rig.crowds.set_part_coverage(m.id, 1, None).unwrap();
        }
        let s = shots(&mut rig, &main);
        let batches = rig.crowds.batches();
        assert!(batches.iter().all(|b| !b.cut), "run {run}");
        runs.push((s, batches, rig.crowds.shadow_stats()));
    }
    for (k, (s, batches, stats)) in runs.iter().enumerate().skip(1) {
        let first = &runs[0];
        for (i, (a, b)) in s.images.iter().zip(&first.0.images).enumerate() {
            assert!(a == b, "run {k} capture {i} differs");
        }
        let bits = |d: &[f32]| d.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(
            bits(&s.shadow),
            bits(&first.0.shadow),
            "run {k} shadow view"
        );
        assert_eq!(bits(&s.cascade), bits(&first.0.cascade), "run {k} cascade");
        assert_eq!(batches, &first.1);
        assert_eq!(stats, &first.2);
    }
    assert!(
        runs[0].0.shadow.iter().any(|d| *d > 0.0) && runs[0].0.cascade.iter().any(|d| *d > 0.0)
    );

    // A cut mesh beside an uncut one: nothing outside the card's regions moves.
    let mut two = Vec::new();
    for coverage in 0..3 {
        let Some(mut rig) = rig(Lighting::Hook) else {
            return;
        };
        let a = rig.add_mesh(&carded(&bar(true)), bar_atlas(), 11);
        bind_card(&mut rig, a.id);
        let b = rig.add_mesh(&halves(&bar(true)), bar_atlas(), 11);
        let maps = maps(&rig);
        let ida = rig.bar_member(a, 0.0, 0.3);
        rig.place(ida, at(-1.6, 0.0, 0.0));
        let idb = rig.spawn(b, at(1.2, 0.0, 0.0), None, CharacterTier::Active);
        rig.crowds.set_frame(idb, b.clip, 0.6).unwrap();
        let c = [None, Some(maps.checker), Some(maps.below)][coverage];
        rig.crowds.set_part_coverage(a.id, 1, c).unwrap();
        rig.frame(&[main.clone(), shadow_view()]);
        let s = shots(&mut rig, &main);
        let batches: Vec<_> = rig
            .crowds
            .batches()
            .into_iter()
            .filter(|x| x.mesh == b.id)
            .collect();
        two.push((s, batches));
    }
    let background = {
        let Some(mut rig) = rig(Lighting::Off) else {
            return;
        };
        rig.capture(&main, DebugView::Albedo)
    };
    // R: the uncut card's pixels; the card's shadow regions: what the uncut card casts that the
    // all-below one does not.
    let r = card_pixels(&two[0].0.images[0], &background);
    let shadow_region: Vec<bool> = (0..two[0].0.shadow.len())
        .map(|k| two[0].0.shadow[k] > 0.0 && two[2].0.shadow[k] == 0.0)
        .collect();
    let cascade_region: Vec<bool> = (0..two[0].0.cascade.len())
        .map(|k| two[0].0.cascade[k] > 0.0 && two[2].0.cascade[k] == 0.0)
        .collect();
    assert!(count(&r) > 500 && count(&shadow_region) > 100 && count(&cascade_region) > 20);
    let (cut, uncut) = (&two[1], &two[0]);
    for (i, (a, b)) in cut.0.images.iter().zip(&uncut.0.images).enumerate() {
        let outside = (0..r.len())
            .filter(|&k| !r[k] && a[k * 4..k * 4 + 4] != b[k * 4..k * 4 + 4])
            .count();
        let inside = (0..r.len())
            .filter(|&k| r[k] && a[k * 4..k * 4 + 4] != b[k * 4..k * 4 + 4])
            .count();
        println!("capture {i}: {inside} pixels differ inside R, {outside} outside");
        assert_eq!(outside, 0, "capture {i}");
    }
    for (what, a, b, region) in [
        (
            "shadow view",
            &cut.0.shadow,
            &uncut.0.shadow,
            &shadow_region,
        ),
        ("cascade", &cut.0.cascade, &uncut.0.cascade, &cascade_region),
    ] {
        let outside = (0..a.len())
            .filter(|&k| !region[k] && a[k].to_bits() != b[k].to_bits())
            .count();
        println!("{what}: {outside} texels differ outside the card's shadow region");
        assert_eq!(outside, 0, "{what}");
    }
    assert_eq!(cut.1, uncut.1);
}

/// The carded tube rig of the form tests: its mesh with `[grey, green]`, the card cut by the
/// checker, and its impostor the masked outfit bake.
fn card_tube(
    rig: &mut Rig,
    masked: &Impostor,
    unmasked: &Impostor,
) -> (Mesh, [euc_geometry::ImpostorId; 2]) {
    let mesh = rig.add_mesh(&carded(&tube()), tube_atlas(), CLIP_KEY);
    bind_card(rig, mesh.id);
    let m = rig.impostors.register(masked.clone()).unwrap();
    let u = rig.impostors.register(unmasked.clone()).unwrap();
    rig.crowds.set_impostor(mesh.id, Some(u)).unwrap();
    rig.crowds.set_outfit_impostor(mesh.id, 0, Some(m)).unwrap();
    (mesh, [m, u])
}

fn tube_card_bakes() -> (Impostor, Impostor) {
    let mesh = carded(&tube());
    let atlas = tube_atlas();
    let clip = atlas.clip(CLIP_KEY);
    let texels = checker_texels();
    (
        bake_card(&mesh, &atlas, clip, Some(&texels)),
        bake_card(&mesh, &atlas, clip, None),
    )
}

const FORM_VIEW: u32 = 512;

#[test]
fn each_form_of_a_cut_member_keeps_its_holes() {
    let (Some(mut b), Some(mut f), Some(mut c)) =
        (rig(Lighting::Off), rig(Lighting::Off), rig(Lighting::Off))
    else {
        return;
    };
    let (masked, unmasked) = tube_card_bakes();
    let (bm, _) = card_tube(&mut b, &masked, &unmasked);
    let (fm, _) = card_tube(&mut f, &masked, &unmasked);
    let (cmesh, _) = card_tube(&mut c, &masked, &unmasked);
    let char_mesh = c
        .characters
        .add_mesh(&c.r.device().clone(), c.r.scene_mut(), &carded(&tube()))
        .unwrap();
    let mut pose = Vec::new();
    let atlas = tube_atlas();
    atlas.sample_rows(atlas.clip(CLIP_KEY), PHASE, &mut pose);
    let view = camera(FORM_VIEW);
    let far = at(0.0, 0.0, 100.0);
    let background = f.capture(&view, DebugView::Albedo);
    let seed = seed_of(0, 1);
    let bid = b.spawn(bm, far, Some(seed), CharacterTier::Player);
    let fid = f.spawn(fm, far, Some(seed), CharacterTier::Active);
    // R at the two places the forms stand, from the uncut body.
    let mut regions = Vec::new();
    for d in [BAND_D, 5.0] {
        let z = f.place_at(fid, 0.0, d);
        b.place(bid, at(0.0, 0.0, -z));
        for _ in 0..2 {
            b.frame(std::slice::from_ref(&view));
        }
        let r = card_pixels(&b.capture(&view, DebugView::Albedo), &background);
        let n = count(&r);
        assert!(n >= 1_500 && cell_side(&r) >= 8.0, "R at {d} m: {n} pixels");
        regions.push((d, z, r));
    }
    for rig in [&b, &f, &c] {
        let m = maps(rig);
        let mesh = [bm, fm, cmesh][[&b, &f, &c]
            .iter()
            .position(|x| std::ptr::eq(*x, rig))
            .unwrap()];
        rig.crowds
            .set_part_coverage(mesh.id, 1, Some(m.checker))
            .unwrap();
    }
    let mut world = World::new(WorldDesc::default());
    let e = c.pedestrian(
        &mut world,
        (cmesh.id, char_mesh),
        &pose,
        far,
        Some(seed),
        false,
    );
    let mut report = Vec::new();
    for form in ["body", "band", "switch", "impostor", "character"] {
        let (d, z, region) = if form == "switch" {
            &regions[1]
        } else {
            &regions[0]
        };
        f.place(fid, at(0.0, 0.0, -z));
        b.place(bid, at(0.0, 0.0, -z));
        for _ in 0..2 {
            b.frame(std::slice::from_ref(&view));
        }
        let body = covered(&b.capture(&view, DebugView::Albedo), &background);
        let image = match form {
            "character" => {
                world
                    .insert(
                        e,
                        WorldTransform {
                            position: at(0.0, 0.0, -z),
                            rotation: Quat::IDENTITY,
                        },
                    )
                    .unwrap();
                for _ in 0..2 {
                    c.ecs_frame(&world, &view);
                }
                c.ecs_capture(&world, &view, DebugView::Albedo)
            }
            "switch" => {
                f.crowds.set_tier(fid, CharacterTier::Active).unwrap();
                for _ in 0..20 {
                    f.frame(std::slice::from_ref(&view));
                }
                assert_eq!(f.share(fid), 0);
                f.crowds.set_tier(fid, CharacterTier::Minimal).unwrap();
                for _ in 0..7 {
                    f.frame(std::slice::from_ref(&view));
                }
                let image = f.capture(&view, DebugView::Albedo);
                assert_eq!(f.crowds.switch_share(fid), Some(8));
                image
            }
            _ => {
                f.crowds
                    .set_tier(
                        fid,
                        match form {
                            "body" => CharacterTier::Player,
                            "impostor" => CharacterTier::Minimal,
                            _ => CharacterTier::Active,
                        },
                    )
                    .unwrap();
                for _ in 0..20 {
                    f.frame(std::slice::from_ref(&view));
                }
                let image = f.capture(&view, DebugView::Albedo);
                let want = match form {
                    "body" => 0,
                    "band" => 8,
                    _ => 16,
                };
                assert_eq!(f.share(fid), want, "{form}");
                image
            }
        };
        let cover = covered(&image, &background);
        let (body_share, share) = (share_in(&body, region), share_in(&cover, region));
        let agree = (0..region.len())
            .filter(|&k| region[k] && body[k] == cover[k])
            .count() as f32
            / count(region) as f32;
        report.push(format!(
            "{form} at {d} m: R {} pixels, body covers {body_share:.3}, {form} {share:.3}, agreement {agree:.3}",
            count(region)
        ));
        assert!((0.25..=0.75).contains(&share), "{form}: covers {share}");
        match form {
            "character" => assert!(1.0 - agree <= 0.01, "character: {agree}"),
            "body" => assert_eq!(agree, 1.0),
            _ => {
                assert!(
                    (share - body_share).abs() <= 0.10,
                    "{form}: {share} against {body_share}"
                );
                if form == "impostor" {
                    assert!(agree >= 0.80, "impostor: agreement {agree}");
                }
            }
        }
    }
    for line in report {
        println!("{line}");
    }
}

#[test]
fn a_cut_member_fades_with_no_hole_or_extra() {
    let (Some(mut b), Some(mut i), Some(mut f)) =
        (rig(Lighting::Off), rig(Lighting::Off), rig(Lighting::Off))
    else {
        return;
    };
    let (masked, unmasked) = tube_card_bakes();
    let mut meshes = Vec::new();
    for r in [&mut b, &mut i, &mut f] {
        let (m, _) = card_tube(r, &masked, &unmasked);
        let maps = maps(r);
        r.crowds
            .set_part_coverage(m.id, 1, Some(maps.checker))
            .unwrap();
        meshes.push(m);
    }
    const SIZE: u32 = 384;
    let view = camera(SIZE);
    let far = at(0.0, 0.0, 100.0);
    let background = f.capture(&view, DebugView::Albedo);
    let seed = seed_of(0, 1);
    let bid = b.spawn(meshes[0], far, Some(seed), CharacterTier::Player);
    let iid = i.spawn(meshes[1], far, Some(seed), CharacterTier::Minimal);
    let fid = f.spawn(meshes[2], far, Some(seed), CharacterTier::Active);
    let mut frames = 0usize;
    let mut check = |b: &mut Rig, i: &mut Rig, f: &mut Rig, what: String| {
        let fm = covered(&f.capture(&view, DebugView::Albedo), &background);
        let bm = covered(&b.capture(&view, DebugView::Albedo), &background);
        let im = covered(&i.capture(&view, DebugView::Albedo), &background);
        assert_eq!(holes_and_extras(&fm, &bm, &im), (0, 0), "{what}");
        frames += 1;
        f.share(fid)
    };
    let mut seen = Vec::new();
    for d in (0..=35)
        .map(|k| 5.7 + 0.03 * k as f32)
        .chain((0..35).rev().map(|k| 5.7 + 0.03 * k as f32))
    {
        let z = f.place_at(fid, 0.0, d);
        b.place(bid, at(0.0, 0.0, -z));
        i.place(iid, at(0.0, 0.0, -z));
        seen.push(check(&mut b, &mut i, &mut f, format!("band at {d}")));
    }
    assert!(seen.contains(&0) && seen.contains(&16) && seen.iter().any(|s| (1..16).contains(s)));
    for r in [&b, &i, &f] {
        r.characters.set_lod_chain(CharacterLodChain {
            distances_m: [1.0, 2.0, 60.0],
            ..CharacterLodChain::default()
        });
    }
    let z = f.place_at(fid, 0.0, 40.0);
    b.place(bid, at(0.0, 0.0, -z));
    i.place(iid, at(0.0, 0.0, -z));
    for r in [&mut b, &mut i, &mut f] {
        for _ in 0..2 {
            r.frame(std::slice::from_ref(&view));
        }
    }
    assert_eq!(f.share(fid), 0);
    f.crowds.set_tier(fid, CharacterTier::Minimal).unwrap();
    let out: Vec<u32> = (0..17)
        .map(|k| check(&mut b, &mut i, &mut f, format!("switch out {k}")))
        .collect();
    assert_eq!(out, (1..=17).map(|k: u32| k.min(16)).collect::<Vec<_>>());
    f.crowds.set_tier(fid, CharacterTier::Active).unwrap();
    let back: Vec<u32> = (0..17)
        .map(|k| check(&mut b, &mut i, &mut f, format!("switch in {k}")))
        .collect();
    assert_eq!(
        back,
        (1..=17)
            .map(|k: u32| 16u32.saturating_sub(k))
            .collect::<Vec<_>>()
    );
    println!("{frames} frames with no hole or extra");
}

#[test]
fn a_cut_member_s_impostor_casts_its_holes() {
    let (Some(mut imp), Some(mut body)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let (masked, unmasked) = tube_card_bakes();
    let (im, [m, u]) = card_tube(&mut imp, &masked, &unmasked);
    let (bm, _) = card_tube(&mut body, &masked, &unmasked);
    let maps_b = maps(&body);
    let maps_i = maps(&imp);
    imp.crowds
        .set_part_coverage(im.id, 1, Some(maps_i.checker))
        .unwrap();
    let place = at(0.0, 0.0, -6.3);
    let seed = seed_of(0, 1);
    imp.spawn(im, place, Some(seed), CharacterTier::Minimal);
    body.spawn(bm, place, Some(seed), CharacterTier::Player);
    let views = [
        camera(64),
        View::shadow(ViewId(1), at(0.0, 1.0, -1.3), 4.0, 10.0, 192),
    ];
    let cast = |r: &mut Rig| {
        for _ in 0..3 {
            r.frame(&views);
        }
        depth_cover(&r.shadow_depth(ViewId(1)))
    };
    let masked_cast = cast(&mut imp);
    imp.crowds.set_outfit_impostor(im.id, 0, Some(u)).unwrap();
    let unmasked_cast = cast(&mut imp);
    imp.crowds.set_outfit_impostor(im.id, 0, Some(m)).unwrap();
    body.crowds
        .set_part_coverage(bm.id, 1, Some(maps_b.below))
        .unwrap();
    let tube_only = cast(&mut body);
    body.crowds
        .set_part_coverage(bm.id, 1, Some(maps_b.checker))
        .unwrap();
    let body_cut = cast(&mut body);
    // The card's shadow region: what the unmasked impostor casts beside the tube.
    let region: Vec<bool> = (0..unmasked_cast.len())
        .map(|k| unmasked_cast[k] && !tube_only[k])
        .collect();
    let n = count(&region);
    let (ms, bs) = (
        share_in(&masked_cast, &region),
        share_in(&body_cut, &region),
    );
    println!("impostor shadow: region {n} texels, masked keeps {ms:.3}, cut body {bs:.3}");
    assert!(
        n >= 1_000 && cell_side(&region) >= 8.0,
        "region of {n} texels"
    );
    assert!((0.3..=0.7).contains(&ms), "masked keeps {ms}");
    assert!((ms - bs).abs() <= 0.10, "masked {ms} against body {bs}");
}

#[test]
fn a_promoted_pedestrian_keeps_its_cut_parts() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let mesh = rig.add_mesh(&carded(&tube()), tube_atlas(), CLIP_KEY);
    let t = CrowdVariantTable {
        version: 1,
        outfits: vec!["outfit_a".into()],
        variants: (0..2)
            .map(|k| CrowdVariant {
                outfit: 0,
                tint: (0.8 + 0.2 * k as f32, 1.0, 1.0),
            })
            .collect(),
    };
    let outfits = vec![vec![rig.grey, rig.green]];
    let vid = rig
        .crowds
        .add_part_variants(rig.r.scene(), &t, &outfits)
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), mesh.id, Some(vid))
        .unwrap();
    let maps = maps(&rig);
    rig.crowds
        .set_part_coverage(mesh.id, 1, Some(maps.checker))
        .unwrap();
    let device = rig.r.device().clone();
    let two = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &carded(&tube()))
        .unwrap();
    let three = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &carded(&halves(&tube())))
        .unwrap();
    let atlas = tube_atlas();
    let mut pose = Vec::new();
    atlas.sample_rows(atlas.clip(CLIP_KEY), PHASE, &mut pose);
    let view = camera(64);
    let mut s = 5;
    let seeds: Vec<u64> = (0..16).map(|_| splitmix64(&mut s)).collect();
    let mut world = World::new(WorldDesc::default());
    // Behind the camera; even seeds on the two-part character mesh, odd on the three-part one.
    let entities: Vec<Entity> = seeds
        .iter()
        .enumerate()
        .map(|(k, seed)| {
            let char_mesh = if k % 2 == 0 { two } else { three };
            rig.pedestrian(
                &mut world,
                (mesh.id, char_mesh),
                &pose,
                at(0.05 * k as f64, 0.0, 5.0),
                Some(*seed),
                true,
            )
        })
        .collect();
    let mismatches = |rig: &Rig| {
        let mut bad = 0;
        let characters = rig.live_characters(1_000);
        assert_eq!(characters.len(), 16);
        for id in characters {
            let parts = 1 + rig.characters.part_instances(id).len() as u32;
            for k in 0..parts {
                let want = if k < 2 {
                    rig.crowds.part_coverage(mesh.id, k)
                } else {
                    None
                };
                if rig.characters.part_coverage(id, k) != want {
                    bad += 1;
                }
            }
        }
        bad
    };
    let mut bad = 0;
    for crowd in [true, false, true, false] {
        for &e in &entities {
            if crowd {
                world.insert(e, crowd_frame()).unwrap();
            } else {
                world.remove::<CrowdFrame>(e).unwrap();
            }
        }
        rig.ecs_frame(&world, &view);
        if !crowd {
            bad += mismatches(&rig);
        }
    }
    println!("32 promotions checked, {bad} coverage mismatches");
    assert_eq!(bad, 0);
    // A change on the mesh reaches every promoted character on the next frame.
    rig.crowds.set_part_coverage(mesh.id, 1, None).unwrap();
    rig.ecs_frame(&world, &view);
    for id in rig.live_characters(1_000) {
        assert_eq!(rig.characters.part_coverage(id, 1), None);
    }
    rig.crowds
        .set_part_coverage(mesh.id, 1, Some(maps.checker))
        .unwrap();
    rig.ecs_frame(&world, &view);
    assert_eq!(mismatches(&rig), 0);
    // A seed of `None` puts every crowd-given coverage back.
    for &e in &entities {
        let mut cc = *world.get::<CrowdCharacter>(e).unwrap();
        cc.seed = None;
        world.insert(e, cc).unwrap();
    }
    rig.ecs_frame(&world, &view);
    for id in rig.live_characters(1_000) {
        let parts = 1 + rig.characters.part_instances(id).len() as u32;
        for k in 0..parts {
            assert_eq!(rig.characters.part_coverage(id, k), None);
        }
    }
    for e in entities {
        world.despawn(e).unwrap();
    }
    rig.ecs_frame(&world, &view);

    // On one seed in view: R's coverage on the last crowd frame and the first character frame.
    const SIZE: u32 = 256;
    let view = camera(SIZE);
    let background = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let seed = seeds[0];
    rig.crowds.set_part_coverage(mesh.id, 1, None).unwrap();
    let e = rig.pedestrian(
        &mut world,
        (mesh.id, two),
        &pose,
        at(0.0, 0.0, -3.5),
        Some(seed),
        true,
    );
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let region = card_pixels(
        &rig.ecs_capture(&world, &view, DebugView::Albedo),
        &background,
    );
    let n = count(&region);
    assert!(n >= 1_500 && cell_side(&region) >= 8.0, "R of {n} pixels");
    rig.crowds
        .set_part_coverage(mesh.id, 1, Some(maps.checker))
        .unwrap();
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let crowd = covered(
        &rig.ecs_capture(&world, &view, DebugView::Albedo),
        &background,
    );
    world.remove::<CrowdFrame>(e).unwrap();
    let character = covered(
        &rig.ecs_capture(&world, &view, DebugView::Albedo),
        &background,
    );
    let differ = (0..n.max(region.len()))
        .filter(|&k| k < region.len() && region[k] && crowd[k] != character[k])
        .count();
    let kept = share_in(&crowd, &region);
    println!(
        "one seed: R {n} pixels, the crowd keeps {kept:.3}, {differ} differ from the character"
    );
    assert!((0.3..=0.7).contains(&kept));
    assert!(differ as f32 <= 0.01 * n as f32, "{differ} of {n}");
}

// ---------------------------------------------------------------------------------------------
// Colour, metal-rough and emissive maps on crowd parts (CHAR-40)

/// A texture of `texel(x, y)` in `format`.
fn upload_as(rig: &Rig, format: Format, texel: impl Fn(u32, u32) -> [u8; 4]) -> Texture {
    let mut texels = Vec::new();
    for y in 0..MAP {
        for x in 0..MAP {
            texels.extend(texel(x, y));
        }
    }
    rig.r
        .device()
        .create_texture_with_levels(
            &TextureDesc::d2("test.part_map", MAP, MAP, format, TextureUsage::SAMPLED),
            &[&texels],
        )
        .unwrap()
}

/// A colour checker, a metal-rough split and an emissive stripe, each uploaded in `rig`.
fn part_maps_of(rig: &Rig) -> PartMaps {
    let check = MAP / 4;
    PartMaps {
        base_color: Some(upload_as(rig, Format::Rgba8UnormSrgb, |x, y| {
            if (x / check + y / check).is_multiple_of(2) {
                [255, 96, 32, 255]
            } else {
                [64, 255, 200, 255]
            }
        })),
        metallic_roughness: Some(upload_as(rig, Format::Rgba8Unorm, |x, _| {
            if x / check < 2 {
                [255, 40, 220, 255]
            } else {
                [255, 200, 30, 255]
            }
        })),
        emissive: Some(upload_as(rig, Format::Rgba8UnormSrgb, |_, y| {
            if y / check == 1 {
                [255, 160, 40, 255]
            } else {
                [0, 0, 0, 255]
            }
        })),
    }
}

/// White maps: every factor times one.
fn white_maps(rig: &Rig) -> PartMaps {
    PartMaps {
        base_color: Some(upload_as(rig, Format::Rgba8UnormSrgb, |_, _| [255; 4])),
        metallic_roughness: Some(upload_as(rig, Format::Rgba8Unorm, |_, _| [255; 4])),
        emissive: Some(upload_as(rig, Format::Rgba8UnormSrgb, |_, _| [255; 4])),
    }
}

const MAP_VIEWS: [DebugView; 5] = [
    DebugView::Albedo,
    DebugView::Normals,
    DebugView::Depth,
    DebugView::RoughnessMetal,
    DebugView::Emissive,
];

/// A crowd card with maps draws as a character card with the same maps (the CPU twin of the
/// character path, `apply_part_maps`, is held in `part_maps.rs`), with and without a cut.
#[test]
fn a_mapped_crowd_part_draws_like_its_mapped_character_twin() {
    let (Some(mut crowd), Some(mut twin)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let mesh = carded(&bar(false));
    let m = crowd.add_mesh(&mesh, bar_atlas(), 11);
    bind_card(&mut crowd, m.id);
    let char_mesh = twin
        .characters
        .add_mesh(&twin.r.device().clone(), twin.r.scene_mut(), &mesh)
        .unwrap();
    let (cm, tm) = (part_maps_of(&crowd), part_maps_of(&twin));
    let (cc, tc) = (maps(&crowd), maps(&twin));
    const SIZE: u32 = 256;
    let view = bar_view(SIZE);
    let background = crowd.capture(&view, DebugView::Albedo);
    let _ = twin.capture(&view, DebugView::Albedo);
    let mut worst = (0.0f32, 0u8);
    for (phase, facing) in [(0.3, 0.0), (0.55, -0.8)] {
        let id = crowd.bar_member(m, facing, phase);
        let character = twin.bar_twin(char_mesh, facing, phase);
        let plain = crowd.capture(&view, DebugView::Albedo);
        let region = card_pixels(&plain, &background);
        assert!(count(&region) >= 500, "R of {} pixels", count(&region));
        for (what, cut) in [("mapped", false), ("mapped and cut", true)] {
            crowd.crowds.set_part_maps(m.id, 1, Some(cm)).unwrap();
            twin.characters
                .set_part_maps(character, 1, Some(tm))
                .unwrap();
            let (c, t) = if cut {
                (Some(cc.checker), Some(tc.checker))
            } else {
                (None, None)
            };
            crowd.crowds.set_part_coverage(m.id, 1, c).unwrap();
            twin.characters.set_part_coverage(character, 1, t).unwrap();
            let shots: Vec<(Vec<u8>, Vec<u8>)> = MAP_VIEWS
                .iter()
                .map(|d| (crowd.capture(&view, *d), twin.capture(&view, *d)))
                .collect();
            let dc = |d: &[u8]| -> Vec<bool> { d.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect() };
            let (a, b) = (dc(&shots[2].0), dc(&shots[2].1));
            for (k, (x, y)) in shots.iter().enumerate() {
                let (share, channel) = compare(x, &a, y, &b);
                worst = (worst.0.max(share), worst.1.max(channel));
                assert!(
                    share <= 0.01,
                    "{phase} {facing} {what} capture {k}: {share} differ"
                );
                assert!(
                    channel <= 2,
                    "{phase} {facing} {what} capture {k}: channels by {channel}"
                );
            }
            if !cut {
                // The maps changed the card: most of its pixels differ from the plain albedo.
                let changed = (0..region.len())
                    .filter(|&i| {
                        region[i] && shots[0].0[i * 4..i * 4 + 3] != plain[i * 4..i * 4 + 3]
                    })
                    .count();
                assert!(
                    changed * 10 > count(&region) * 9,
                    "{changed} of {} changed",
                    count(&region)
                );
            }
        }
        crowd.crowds.set_part_maps(m.id, 1, None).unwrap();
        crowd.crowds.set_part_coverage(m.id, 1, None).unwrap();
        crowd.crowds.despawn(crowd.r.scene_mut(), id);
        twin.characters.despawn(twin.r.scene_mut(), character);
    }
    println!(
        "mapped crowd part against its mapped character twin: {:.4} of covered pixels differ, channels by {}",
        worst.0, worst.1
    );
}

/// Parts without maps, cleared maps and white maps draw the crowd's plain bytes, in every
/// G-buffer channel; the maps are refused past the mesh's parts and on an unknown mesh.
#[test]
fn unmapped_and_white_mapped_crowd_parts_keep_their_bytes() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let m = rig.add_mesh(&carded(&bar(false)), bar_atlas(), 11);
    bind_card(&mut rig, m.id);
    assert!(matches!(
        rig.crowds.set_part_maps(m.id, 2, None),
        Err(CharacterError::UnknownPart { part: 2, parts: 2 })
    ));
    assert!(matches!(
        rig.crowds.set_part_maps(CrowdMeshId(99), 0, None),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    let view = bar_view(128);
    let _ = rig.bar_member(m, 0.4, 0.3);
    let shoot = |rig: &mut Rig| -> Vec<Vec<u8>> {
        MAP_VIEWS.iter().map(|d| rig.capture(&view, *d)).collect()
    };
    let plain = shoot(&mut rig);
    let maps = part_maps_of(&rig);
    rig.crowds.set_part_maps(m.id, 1, Some(maps)).unwrap();
    assert_eq!(rig.crowds.part_maps(m.id, 1), Some(maps));
    assert_eq!(rig.crowds.part_maps(m.id, 0), None);
    let mapped = shoot(&mut rig);
    assert_ne!(mapped[0], plain[0]);
    // Part 0 has no maps: the bar's pixels (grey, not the card) are unchanged.
    rig.crowds.set_part_maps(m.id, 1, None).unwrap();
    assert_eq!(shoot(&mut rig), plain);
    rig.crowds
        .set_part_maps(m.id, 1, Some(PartMaps::default()))
        .unwrap();
    assert_eq!(rig.crowds.part_maps(m.id, 1), None);
    let white = white_maps(&rig);
    for part in 0..2 {
        rig.crowds.set_part_maps(m.id, part, Some(white)).unwrap();
    }
    // Through the record-reading vertex stage, times one: the same bytes.
    assert_eq!(shoot(&mut rig), plain);
}

/// A promoted pedestrian's character takes the crowd mesh's maps on its parts, a change on the
/// mesh reaches it on the next frame, and a seed of `None` takes them away again.
#[test]
fn a_promoted_pedestrian_keeps_its_part_maps() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let mesh = rig.add_mesh(&carded(&tube()), tube_atlas(), CLIP_KEY);
    bind_card(&mut rig, mesh.id);
    let maps = part_maps_of(&rig);
    rig.crowds.set_part_maps(mesh.id, 1, Some(maps)).unwrap();
    let device = rig.r.device().clone();
    let two = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &carded(&tube()))
        .unwrap();
    let atlas = tube_atlas();
    let mut pose = Vec::new();
    atlas.sample_rows(atlas.clip(CLIP_KEY), PHASE, &mut pose);
    let mut world = World::new(WorldDesc::default());
    let view = camera(128);
    let background = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let e = rig.pedestrian(
        &mut world,
        (mesh.id, two),
        &pose,
        at(0.0, 0.0, -3.5),
        Some(seed_of(0, 1)),
        true,
    );
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let as_crowd = rig.ecs_capture(&world, &view, DebugView::Albedo);
    world.remove::<CrowdFrame>(e).unwrap();
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let characters = rig.live_characters(1_000);
    assert_eq!(characters.len(), 1);
    let id = characters[0];
    assert_eq!(rig.characters.part_maps(id, 0), None);
    assert_eq!(rig.characters.part_maps(id, 1), Some(maps));
    let as_character = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let region = card_pixels(&as_crowd, &background);
    let n = count(&region);
    assert!(n >= 300, "R of {n} pixels");
    let differ = (0..region.len())
        .filter(|&k| region[k])
        .filter(|&k| (0..3).any(|c| as_crowd[k * 4 + c].abs_diff(as_character[k * 4 + c]) > 2))
        .count();
    println!("promotion: {differ} of {n} card pixels change colour");
    assert!(differ as f32 <= 0.01 * n as f32, "{differ} of {n}");
    // A change on the mesh reaches the character.
    rig.crowds.set_part_maps(mesh.id, 1, None).unwrap();
    rig.ecs_frame(&world, &view);
    assert_eq!(rig.characters.part_maps(id, 1), None);
    rig.crowds.set_part_maps(mesh.id, 1, Some(maps)).unwrap();
    rig.ecs_frame(&world, &view);
    assert_eq!(rig.characters.part_maps(id, 1), Some(maps));
    // A seed of `None` puts the crowd-given maps back to none.
    let mut cc = *world.get::<CrowdCharacter>(e).unwrap();
    cc.seed = None;
    world.insert(e, cc).unwrap();
    rig.ecs_frame(&world, &view);
    assert_eq!(rig.characters.part_maps(id, 1), None);
}
