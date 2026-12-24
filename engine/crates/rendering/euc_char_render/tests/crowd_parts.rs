//! Crowd meshes with parts (CHAR-32) on whatever adapter is present (lavapipe here): a crowd
//! mesh's submeshes draw one instanced draw a part, each in the material its pedestrian's outfit
//! gives, on the body, through the band and the switch, as an impostor baked for that outfit and
//! on the promoted character; shadows draw the whole mesh. Each GPU test returns early with no
//! adapter. Generated data only: CHAR-07's bar and CHAR-28's tube split into parts by height,
//! grey and plain coloured materials, atlases built from joint transforms, seeds from
//! `splitmix64`.

use euc_char_render::{
    appearance_variant, crowd_posed_mesh, AnimTexture, CharacterDesc, CharacterError,
    CharacterFeature, CharacterId, CharacterLodChain, CharacterMeshId, CharacterPose,
    CharacterTier, Characters, CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm, CrowdFrame,
    CrowdId, CrowdMeshId, CrowdVariant, CrowdVariantTable, Crowds, SkinnedCharacter,
    CROWD_GROUP_VARIANT_SHIFT, CROWD_IMPOSTOR_SCOPE, MAX_CROWD_PARTS,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_geometry::{band_share, ImpostorFeature, ImpostorId, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    CASCADE_SHADOWS,
};
use euc_math::{splitmix64, DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, InstanceId, Mat4Ext, MaterialId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::Device;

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
const RED: [f32; 3] = [0.7, 0.2, 0.2];
const BLUE: [f32; 3] = [0.2, 0.3, 0.7];
const PLAIN: [f32; 3] = [0.6, 0.5, 0.4];
/// Row 1's tint; row 0's is 1.
const TINT1: [f32; 3] = [0.9, 0.9, 1.0];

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

/// Three parts split at thirds of the 2 m height.
fn thirds(mesh: &MeshData, parts: bool) -> MeshData {
    split(mesh, &[2.0 / 3.0, 4.0 / 3.0], parts)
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

/// The impostor of `mesh` posed at `PHASE`, baked as R5 says: one section a part of the posed
/// mesh, each in `colours[k]` (one colour covers every part).
fn bake(
    mesh: &MeshData,
    atlas: &AnimTexture,
    clip: Option<CrowdClip>,
    colours: &[[f32; 3]],
) -> Impostor {
    let posed = crowd_posed_mesh(mesh, atlas, clip, PHASE).unwrap();
    let parts = posed.parts();
    let sections: Vec<BakeSection> = parts
        .iter()
        .enumerate()
        .map(|(k, range)| BakeSection {
            first_index: range.start,
            index_count: range.end - range.start,
            material: k.min(colours.len() - 1) as u32,
        })
        .collect();
    let materials: Vec<BakeMaterial> = colours
        .iter()
        .map(|c| BakeMaterial {
            base_color: [c[0], c[1], c[2], 1.0],
            roughness: 0.5,
            ..BakeMaterial::default()
        })
        .collect();
    let bake_mesh = BakeMesh {
        positions: &posed.positions,
        normals: &posed.normals,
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

/// Two outfits of two parts: A is grey and red, B grey and blue. Row 0 wears A untinted, row 1
/// wears B tinted `TINT1`.
fn table() -> CrowdVariantTable {
    CrowdVariantTable {
        version: 1,
        outfits: vec!["outfit_a".into(), "outfit_b".into()],
        variants: vec![
            CrowdVariant {
                outfit: 0,
                tint: (1.0, 1.0, 1.0),
            },
            CrowdVariant {
                outfit: 1,
                tint: (TINT1[0], TINT1[1], TINT1[2]),
            },
        ],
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

fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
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

/// Each part's interior in a body's `Albedo` capture of `size` × `size`: a covered pixel is in
/// the part whose colour (`parts[k]`, in 255ths) it is nearest, and in its interior when every
/// pixel within 2 (Chebyshev) is covered and in the same part.
fn interiors(albedo: &[u8], background: &[u8], size: u32, parts: &[[f32; 3]]) -> Vec<Vec<bool>> {
    let cover = covered(albedo, background);
    let n = size as i64;
    let class: Vec<Option<usize>> = (0..cover.len())
        .map(|k| {
            cover[k].then(|| {
                (0..parts.len())
                    .min_by(|a, b| {
                        diff(&albedo[k * 4..], parts[*a])
                            .total_cmp(&diff(&albedo[k * 4..], parts[*b]))
                    })
                    .unwrap()
            })
        })
        .collect();
    (0..parts.len())
        .map(|part| {
            (0..cover.len())
                .map(|k| {
                    let (x, y) = (k as i64 % n, k as i64 / n);
                    (-2..=2).all(|dy| {
                        (-2..=2).all(|dx| {
                            let (px, py) = (x + dx, y + dy);
                            (0..n).contains(&px)
                                && (0..n).contains(&py)
                                && class[(py * n + px) as usize] == Some(part)
                        })
                    })
                })
                .collect()
        })
        .collect()
}

fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|m| **m).count()
}

/// The differences from `want` over `mask` (CHAR-26's `pixel_check`).
fn pixel_diffs(image: &[u8], mask: &[bool], want: [f32; 3]) -> Vec<f32> {
    mask.iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(k, _)| diff(&image[k * 4..k * 4 + 4], want))
        .collect()
}

/// The per-channel median over `mask`.
fn median(image: &[u8], mask: &[bool]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let mut v: Vec<u8> = mask
            .iter()
            .enumerate()
            .filter(|(_, m)| **m)
            .map(|(k, _)| image[k * 4 + c])
            .collect();
        v.sort_unstable();
        *o = f32::from(v[v.len() / 2]);
    }
    out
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
    red: MaterialId,
    blue: MaterialId,
    plain: MaterialId,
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
        let mut sun = LightDesc::directional(Vec3::new(0.1, -1.0, 0.05).normalize_or_zero(), 5.0);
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
    let (grey, red, blue, plain) = (
        material(GREY),
        material(RED),
        material(BLUE),
        material(PLAIN),
    );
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
        red,
        blue,
        plain,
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

    /// Binds `table()` with outfit A `[grey, red]` and B `[grey, blue]` to `mesh`.
    fn bind_outfits(&mut self, mesh: CrowdMeshId) {
        let outfits = vec![vec![self.grey, self.red], vec![self.grey, self.blue]];
        let id = self
            .crowds
            .add_part_variants(self.r.scene(), &table(), &outfits)
            .unwrap();
        self.crowds
            .set_variants(self.r.scene_mut(), mesh, Some(id))
            .unwrap();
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

    /// The largest scene slot of a member's parts (CHAR-32's fade limit).
    fn max_slot(&self, id: CrowdId) -> u32 {
        let scene = self.r.scene();
        std::iter::once(self.crowds.instance(id).unwrap())
            .chain(self.crowds.part_instances(id))
            .map(|i| scene.slot(i).unwrap())
            .max()
            .unwrap()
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

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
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

    /// The materials of a crowd member's parts, in part order.
    fn member_materials(&self, id: CrowdId) -> Vec<MaterialId> {
        let scene = self.r.scene();
        std::iter::once(self.crowds.instance(id).unwrap())
            .chain(self.crowds.part_instances(id))
            .map(|i| scene.material_of(i).unwrap())
            .collect()
    }

    /// The materials of a character's parts, in part order.
    fn character_materials(&self, id: CharacterId) -> Vec<MaterialId> {
        let scene = self.r.scene();
        std::iter::once(self.characters.instance(id).unwrap())
            .chain(self.characters.part_instances(id))
            .map(|i| scene.material_of(i).unwrap())
            .collect()
    }

    fn tint_of(&self, instance: InstanceId) -> [f32; 4] {
        self.r.scene().overrides(instance).unwrap().tint
    }

    /// Live characters by scanning ids below `below`.
    fn live_characters(&self, below: u32) -> Vec<CharacterId> {
        (0..below)
            .map(CharacterId)
            .filter(|id| self.characters.instance(*id).is_some())
            .collect()
    }

    fn live_members(&self, below: u32) -> Vec<CrowdId> {
        (0..below)
            .map(CrowdId)
            .filter(|id| self.crowds.instance(*id).is_some())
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

/// CHAR-07's camera: looking at the origin from 4 m south, 1 m up.
fn bar_camera() -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 4.0), 1.0, 64, 64).looking_at(at(0.0, 1.0, 0.0))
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
// Tests

#[test]
fn part_outfits_bind_by_part_count() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let two = rig.add_mesh(&halves(&tube()), tube_atlas(), CLIP_KEY);
    let one = rig.add_mesh(&tube(), tube_atlas(), CLIP_KEY);
    assert_eq!(rig.crowds.parts(two.id), Some(2));
    assert_eq!(rig.crowds.parts(one.id), Some(1));
    assert_eq!(rig.crowds.parts(CrowdMeshId(99)), None);
    let t = table();
    let (grey, red, blue) = (rig.grey, rig.red, rig.blue);
    let refused = |rig: &Rig, outfits: Vec<Vec<MaterialId>>| {
        matches!(
            rig.crowds.add_part_variants(rig.r.scene(), &t, &outfits),
            Err(CharacterError::Variants(_))
        )
    };
    // An empty list, nine materials, an unknown material and a translucent one.
    assert!(refused(&rig, vec![vec![], vec![grey]]));
    assert!(refused(
        &rig,
        vec![vec![grey; MAX_CROWD_PARTS + 1], vec![grey]]
    ));
    assert!(refused(
        &rig,
        vec![vec![grey, MaterialId(9_999)], vec![grey]]
    ));
    let glass = rig.r.scene_mut().add_material(MaterialParams::default());
    rig.r
        .scene_mut()
        .set_material_flags(glass, MATERIAL_FLAG_TRANSLUCENT)
        .unwrap();
    assert!(refused(&rig, vec![vec![grey, glass], vec![grey]]));
    // A three-material outfit on a two-part mesh is refused; one and two are taken.
    let three = rig
        .crowds
        .add_part_variants(rig.r.scene(), &t, &[vec![grey, red, blue], vec![grey]])
        .unwrap();
    assert!(matches!(
        rig.crowds
            .set_variants(rig.r.scene_mut(), two.id, Some(three)),
        Err(CharacterError::Variants(_))
    ));
    assert_eq!(rig.crowds.variants(two.id), None);
    let mixed = rig
        .crowds
        .add_part_variants(rig.r.scene(), &t, &[vec![grey, red], vec![blue]])
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), two.id, Some(mixed))
        .unwrap();
    let (s0, s1) = (seed_of(0, 2), seed_of(1, 2));
    assert_eq!(rig.crowds.look_parts(two.id, s0), Some(vec![grey, red]));
    assert_eq!(rig.crowds.look_parts(two.id, s1), Some(vec![blue, blue]));
    assert_eq!(rig.crowds.look(two.id, s0).unwrap().material, grey);
    assert_eq!(rig.crowds.look_parts(one.id, s0), None);
    // A nine-part mesh is refused.
    let mut nine = tube();
    let n = nine.indices.len() as u32;
    let step = n / 30 * 3;
    nine.submeshes = (0..9)
        .map(|k| k * step..if k == 8 { n } else { (k + 1) * step })
        .collect();
    let device = rig.r.device().clone();
    let atlas = rig.crowds.add_atlas(&device, tube_atlas()).unwrap();
    assert!(matches!(
        rig.crowds
            .add_mesh(&device, rig.r.scene_mut(), &nine, atlas),
        Err(CharacterError::Render(euc_renderer::RenderError::BadMesh(
            _
        )))
    ));
    // Part instances: none for one part, one for two; every part gone after `despawn`.
    let single = rig.spawn(one, at(0.0, 0.0, -4.0), None, CharacterTier::Active);
    assert!(rig.crowds.part_instances(single).is_empty());
    let parted = rig.spawn(two, at(0.0, 0.0, -4.0), Some(s0), CharacterTier::Active);
    let parts = rig.crowds.part_instances(parted);
    assert_eq!(parts.len(), 1);
    assert_eq!(rig.member_materials(parted), vec![grey, red]);
    let all: Vec<InstanceId> = std::iter::once(rig.crowds.instance(parted).unwrap())
        .chain(parts)
        .collect();
    rig.crowds.despawn(rig.r.scene_mut(), parted);
    for i in all {
        assert_eq!(rig.r.scene().slot(i), None);
    }
    assert!(rig.crowds.part_instances(parted).is_empty());
    assert!(rig.crowds.part_instances(CrowdId(999)).is_empty());
    // Outfit impostors: refused with no table, for an outfit past the table's and for an
    // unknown mesh; read back; cleared by `set_variants`.
    let impostor = rig
        .impostors
        .register(bake(
            &halves(&tube()),
            &tube_atlas(),
            two.clip,
            &[GREY, RED],
        ))
        .unwrap();
    assert!(matches!(
        Crowds::default().set_outfit_impostor(CrowdMeshId(0), 0, Some(impostor)),
        Err(CharacterError::NoImpostorTable)
    ));
    assert!(matches!(
        rig.crowds.set_outfit_impostor(two.id, 2, Some(impostor)),
        Err(CharacterError::Variants(_))
    ));
    assert!(matches!(
        rig.crowds.set_outfit_impostor(one.id, 0, Some(impostor)),
        Err(CharacterError::Variants(_))
    ));
    assert!(matches!(
        rig.crowds
            .set_outfit_impostor(CrowdMeshId(99), 0, Some(impostor)),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    rig.crowds
        .set_outfit_impostor(two.id, 1, Some(impostor))
        .unwrap();
    assert_eq!(rig.crowds.outfit_impostor(two.id, 1), Some(impostor));
    assert_eq!(rig.crowds.outfit_impostor(two.id, 0), None);
    rig.crowds
        .set_variants(rig.r.scene_mut(), two.id, Some(mixed))
        .unwrap();
    assert_eq!(
        rig.crowds.outfit_impostor(two.id, 1),
        Some(impostor),
        "the same table"
    );
    rig.crowds
        .set_variants(rig.r.scene_mut(), two.id, None)
        .unwrap();
    assert_eq!(rig.crowds.outfit_impostor(two.id, 1), None);
}

#[test]
fn a_two_part_crowd_member_draws_like_its_two_part_character_twin() {
    let (Some(mut crowd), Some(mut twin)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let mesh = halves(&bar(false));
    let m = crowd.add_mesh(&mesh, bar_atlas(), 11);
    crowd.bind_outfits(m.id);
    let atlas = bar_atlas();
    let char_mesh = twin
        .characters
        .add_mesh(&twin.r.device().clone(), twin.r.scene_mut(), &mesh)
        .unwrap();
    let seed = seed_of(0, 2);
    let view = bar_camera();
    let mut rows = Vec::new();
    let mut worst = (0.0f32, 0u8);
    for (phase, facing) in [(0.3, 0.0), (0.71, 0.0), (0.3, 2.2), (0.55, -0.8)] {
        let rotation = Quat::from_axis_angle(Vec3::Y, facing);
        let id = crowd
            .crowds
            .spawn(
                crowd.r.scene_mut(),
                CrowdDesc {
                    rotation,
                    seed: Some(seed),
                    ..CrowdDesc::new(m.id, crowd.plain, WorldPos::ORIGIN)
                },
            )
            .unwrap();
        crowd.crowds.set_frame(id, m.clip, phase).unwrap();
        assert_eq!(crowd.member_materials(id), vec![crowd.grey, crowd.red]);
        let (grey, red) = (twin.grey, twin.red);
        let character = twin
            .characters
            .spawn_parts(
                twin.r.scene_mut(),
                CharacterDesc {
                    rotation,
                    cast_shadow: false,
                    ..CharacterDesc::new(char_mesh, grey, WorldPos::ORIGIN)
                },
                &[grey, red],
            )
            .unwrap();
        atlas.sample_rows(m.clip, phase, &mut rows);
        twin.characters
            .set_pose_rows(twin.r.scene_mut(), character, &rows)
            .unwrap();
        // In step, so both draw the same frame numbers (the jitter follows the frame).
        let mut shots = Vec::new();
        for debug in [DebugView::Normals, DebugView::Depth, DebugView::Albedo] {
            shots.push((crowd.capture(&view, debug), twin.capture(&view, debug)));
        }
        let depth_cover =
            |d: &[u8]| -> Vec<bool> { d.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect() };
        let (a, b) = (depth_cover(&shots[1].0), depth_cover(&shots[1].1));
        assert!(count(&a) > 40, "the bar is drawn");
        for (k, (x, y)) in shots.iter().enumerate() {
            let (share, channel) = compare(x, &a, y, &b);
            worst = (worst.0.max(share), worst.1.max(channel));
            assert!(
                share <= 0.01,
                "phase {phase} facing {facing} capture {k}: {share} of pixels differ"
            );
            assert!(
                channel <= 2,
                "phase {phase} facing {facing} capture {k}: channels differ by {channel}"
            );
        }
        crowd.crowds.despawn(crowd.r.scene_mut(), id);
        twin.characters.despawn(twin.r.scene_mut(), character);
    }
    println!(
        "two-part crowd member against its two-part character: {:.4} of covered pixels differ, channels by {}",
        worst.0, worst.1
    );
}

/// CHAR-07's `compare`: the share of covered pixels whose coverage differs, and the largest
/// channel difference where both cover.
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

#[test]
fn parts_draw_one_batch_a_part_and_shadows_stay_whole() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let m = rig.add_mesh(&thirds(&bar(true), true), bar_atlas(), 11);
    assert_eq!(rig.crowds.parts(m.id), Some(3));
    let view = bar_camera();
    for k in 0..10 {
        rig.spawn(
            m,
            at(-1.8 + 0.4 * f64::from(k), 0.0, 0.0),
            None,
            CharacterTier::Active,
        );
    }
    rig.frame(std::slice::from_ref(&view));
    let batches = rig.crowds.batches();
    assert_eq!(
        batches
            .iter()
            .map(|b| (b.mesh, b.part, b.first_instance, b.instances))
            .collect::<Vec<_>>(),
        vec![(m.id, 0, 0, 10), (m.id, 1, 10, 10), (m.id, 2, 20, 10)]
    );
    let stats = rig.crowds.stats();
    assert_eq!((stats.batches, stats.drawn, stats.members), (3, 10, 10));

    // Shadows: a three-part member casts texel for texel as the same mesh without submeshes,
    // in the renderer's shadow view and in lighting's cascade.
    for lighting in [Lighting::Off, Lighting::Hook] {
        let (Some(mut parted), Some(mut whole)) = (rig_with(lighting), rig_with(lighting)) else {
            return;
        };
        let pm = parted.add_mesh(&thirds(&bar(true), true), bar_atlas(), 11);
        let wm = whole.add_mesh(&thirds(&bar(true), false), bar_atlas(), 11);
        assert_eq!(whole.crowds.parts(wm.id), Some(1));
        for (r, mesh) in [(&mut parted, pm), (&mut whole, wm)] {
            let id = r.spawn(mesh, WorldPos::ORIGIN, None, CharacterTier::Active);
            r.place(id, WorldPos::ORIGIN);
            r.crowds
                .set_transform(
                    r.r.scene_mut(),
                    id,
                    WorldPos::ORIGIN,
                    Quat::from_axis_angle(Vec3::Y, 0.4),
                    Vec3::ONE,
                )
                .unwrap();
        }
        let views: Vec<View> = match lighting {
            Lighting::Off => vec![bar_camera(), shadow_view()],
            Lighting::Hook => vec![high_camera()],
        };
        for _ in 0..3 {
            parted.frame(&views);
            whole.frame(&views);
        }
        let (a, b) = match lighting {
            Lighting::Off => (
                parted.shadow_depth(ViewId(1)),
                whole.shadow_depth(ViewId(1)),
            ),
            Lighting::Hook => (parted.cascade(&views[0]), whole.cascade(&views[0])),
        };
        let cast = a.iter().filter(|d| **d > 0.0).count();
        assert!(cast > 200, "{lighting:?}: the member casts ({cast} texels)");
        let differ = a
            .iter()
            .zip(&b)
            .filter(|(x, y)| x.to_bits() != y.to_bits())
            .count();
        println!("{lighting:?}: {cast} texels cast, {differ} differ from the whole mesh");
        assert_eq!(differ, 0, "{lighting:?}");
        assert_eq!(parted.crowds.shadow_stats(), whole.crowds.shadow_stats());
        assert_eq!(parted.crowds.shadow_stats().casting, 1);
    }
}

fn rig_with(lighting: Lighting) -> Option<Rig> {
    rig(lighting)
}

/// The tube rig of the colour tests: the two-part tube with `table()`, outfit impostors baked
/// per part for A and B, and the mesh's white bake.
struct Tube {
    mesh: Mesh,
    white: ImpostorId,
    outfit: [ImpostorId; 2],
}

fn tube_rig(rig: &mut Rig, bakes: &[Impostor; 3], outfit_impostors: bool) -> Tube {
    let mesh = rig.add_mesh(&halves(&tube()), tube_atlas(), CLIP_KEY);
    rig.bind_outfits(mesh.id);
    let white = rig.impostors.register(bakes[0].clone()).unwrap();
    let a = rig.impostors.register(bakes[1].clone()).unwrap();
    let b = rig.impostors.register(bakes[2].clone()).unwrap();
    rig.crowds.set_impostor(mesh.id, Some(white)).unwrap();
    if outfit_impostors {
        rig.crowds.set_outfit_impostor(mesh.id, 0, Some(a)).unwrap();
        rig.crowds.set_outfit_impostor(mesh.id, 1, Some(b)).unwrap();
    }
    Tube {
        mesh,
        white,
        outfit: [a, b],
    }
}

/// The white bake, outfit A's and outfit B's, each once per test.
fn tube_bakes() -> [Impostor; 3] {
    let mesh = halves(&tube());
    let atlas = tube_atlas();
    let clip = atlas.clip(CLIP_KEY);
    [
        bake(&mesh, &atlas, clip, &[[1.0; 3]]),
        bake(&mesh, &atlas, clip, &[GREY, RED]),
        bake(&mesh, &atlas, clip, &[GREY, BLUE]),
    ]
}

/// The two parts' colours of row `row`, in 255ths.
fn row_colours(row: u16) -> [[f32; 3]; 2] {
    match row {
        0 => [look_bytes(GREY), look_bytes(RED)],
        _ => [look_bytes(mul(GREY, TINT1)), look_bytes(mul(BLUE, TINT1))],
    }
}

const FORM_VIEW: u32 = 512;

#[test]
fn each_part_wears_its_outfit_on_every_form() {
    let (Some(mut b), Some(mut f), Some(mut c)) =
        (rig(Lighting::Off), rig(Lighting::Off), rig(Lighting::Off))
    else {
        return;
    };
    let bakes = tube_bakes();
    let bt = tube_rig(&mut b, &bakes, true);
    let ft = tube_rig(&mut f, &bakes, true);
    let ct = tube_rig(&mut c, &bakes, true);
    let char_mesh = c
        .characters
        .add_mesh(&c.r.device().clone(), c.r.scene_mut(), &halves(&tube()))
        .unwrap();
    let mut pose = Vec::new();
    let atlas = tube_atlas();
    atlas.sample_rows(atlas.clip(CLIP_KEY), PHASE, &mut pose);
    let view = camera(FORM_VIEW);
    let far = at(0.0, 0.0, 100.0);
    let background = f.capture(&view, DebugView::Albedo);
    let mut report = Vec::new();
    for row in [0u16, 1] {
        let seed = seed_of(row, 2);
        let want = row_colours(row);
        let other = |k: usize| want[1 - k];
        let bid = b.spawn(bt.mesh, far, Some(seed), CharacterTier::Player);
        let fid = f.spawn(ft.mesh, far, Some(seed), CharacterTier::Active);
        let mut world = World::new(WorldDesc::default());
        let e = c.pedestrian(
            &mut world,
            (ct.mesh.id, char_mesh),
            &pose,
            far,
            Some(seed),
            false,
        );
        for form in ["body", "band", "switch", "impostor", "character"] {
            // Where the member stands, and its form.
            let d = if form == "switch" { 5.0 } else { BAND_D };
            let z = f.place_at(fid, 0.0, d);
            b.place(bid, at(0.0, 0.0, -z));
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
            // The body twin's interiors.
            for _ in 0..2 {
                b.frame(std::slice::from_ref(&view));
            }
            let body = b.capture(&view, DebugView::Albedo);
            let masks = interiors(&body, &background, FORM_VIEW, &want);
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
                    assert_eq!(c.live_characters(8).len(), 1);
                    c.ecs_capture(&world, &view, DebugView::Albedo)
                }
                "switch" => {
                    f.set("r.char.crowd_switch_frames", SettingValue::Int(16));
                    f.crowds.set_tier(fid, CharacterTier::Active).unwrap();
                    for _ in 0..3 {
                        f.frame(std::slice::from_ref(&view));
                    }
                    assert_eq!(f.share(fid), 0);
                    f.crowds.set_tier(fid, CharacterTier::Minimal).unwrap();
                    for _ in 0..7 {
                        f.frame(std::slice::from_ref(&view));
                    }
                    // The capture is the eighth decision.
                    let image = f.capture(&view, DebugView::Albedo);
                    assert_eq!(f.crowds.switch_share(fid), Some(8), "switch");
                    image
                }
                _ => {
                    // The impostor follows the switch, whose timer runs on from share 8.
                    for _ in 0..if form == "impostor" { 12 } else { 3 } {
                        f.frame(std::slice::from_ref(&view));
                    }
                    let image = f.capture(&view, DebugView::Albedo);
                    let want_share = match form {
                        "body" => 0,
                        "band" => 8,
                        _ => 16,
                    };
                    assert_eq!(f.share(fid), want_share, "{form}");
                    if form == "band" {
                        let slot = f.max_slot(fid);
                        let dist = f.distance(fid);
                        assert_eq!(band_share(dist - COLUMN, COLUMN * 0.1, slot), 8);
                    }
                    image
                }
            };
            for (k, mask) in masks.iter().enumerate() {
                let n = count(mask);
                assert!(
                    n >= 1_000,
                    "row {row} {form} part {k}: interior of {n} pixels"
                );
                let diffs = pixel_diffs(&image, mask, want[k]);
                let worst = diffs.iter().copied().fold(0.0, f32::max);
                if form == "impostor" {
                    let m = median(&image, mask);
                    let off = (0..3)
                        .map(|i| (m[i] - want[k][i]).abs())
                        .fold(0.0, f32::max);
                    let own = mask
                        .iter()
                        .enumerate()
                        .filter(|(_, x)| **x)
                        .filter(|(p, _)| {
                            let px = &image[p * 4..p * 4 + 4];
                            diff(px, want[k]) < diff(px, other(k))
                        })
                        .count();
                    let own_share = own as f32 / n as f32;
                    report.push(format!(
                        "row {row} impostor part {k}: {n} pixels, median off {off:.1}, {:.2}% nearer its own colour, worst {worst:.1}",
                        100.0 * own_share
                    ));
                    assert!(off <= 1.0, "row {row} impostor part {k}: median off {off}");
                    assert!(
                        own_share >= 0.98,
                        "row {row} impostor part {k}: {own_share}"
                    );
                } else {
                    report.push(format!(
                        "row {row} {form} part {k}: {n} pixels, worst {worst:.1}"
                    ));
                    assert!(worst <= 1.0, "row {row} {form} part {k}: worst {worst}");
                }
            }
            if form == "character" {
                world.despawn(e).unwrap();
                c.ecs_frame(&world, &view);
            }
        }
        b.crowds.despawn(b.r.scene_mut(), bid);
        f.crowds.despawn(f.r.scene_mut(), fid);
    }
    for line in report {
        println!("{line}");
    }
}

#[test]
fn outfits_without_their_own_impostor_keep_char_26_s_tint() {
    let (Some(mut b), Some(mut f)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let bakes = tube_bakes();
    let bt = tube_rig(&mut b, &bakes, false);
    let ft = tube_rig(&mut f, &bakes, false);
    let view = camera(FORM_VIEW);
    let far = at(0.0, 0.0, 100.0);
    let background = f.capture(&view, DebugView::Albedo);
    let seed = seed_of(1, 2);
    let bid = b.spawn(bt.mesh, far, Some(seed), CharacterTier::Player);
    let fid = f.spawn(ft.mesh, far, Some(seed), CharacterTier::Minimal);
    let z = f.place_at(fid, 0.0, BAND_D);
    b.place(bid, at(0.0, 0.0, -z));
    for _ in 0..2 {
        b.frame(std::slice::from_ref(&view));
    }
    let body = b.capture(&view, DebugView::Albedo);
    let masks = interiors(&body, &background, FORM_VIEW, &row_colours(1));
    let key = u64::from(ft.mesh.id.0) | 2 << CROWD_GROUP_VARIANT_SHIFT;
    let scope = f.impostors.scoped(CROWD_IMPOSTOR_SCOPE);
    let fallback = mul(GREY, TINT1);
    let check = |f: &mut Rig, colours: [[f32; 3]; 2], what: &str| {
        for _ in 0..2 {
            f.frame(std::slice::from_ref(&view));
        }
        let image = f.capture(&view, DebugView::Albedo);
        assert_eq!(f.crowds.form(fid), Some(CrowdForm::Impostor));
        assert_eq!(f.crowds.impostor_group(fid), Some(key));
        for (k, mask) in masks.iter().enumerate() {
            let n = count(mask);
            assert!(n >= 1_000, "{what} part {k}: interior of {n} pixels");
            let m = median(&image, mask);
            let off = (0..3)
                .map(|i| (m[i] - colours[k][i]).abs())
                .fold(0.0, f32::max);
            println!(
                "{what} part {k}: {n} pixels, median {m:?} against {:?}",
                colours[k]
            );
            assert!(off <= 1.0, "{what} part {k}: median off {off}");
        }
    };
    // No outfit impostor: the mesh's white bake, tinted as part 0 (CHAR-26's rule).
    check(&mut f, [look_bytes(fallback); 2], "white bake");
    assert_eq!(scope.tint(key), Some(fallback));
    assert_eq!(f.crowds.outfit_impostor(ft.mesh.id, 1), None);
    // B's own bake: the row's tint alone, and each part's own colour.
    f.crowds
        .set_outfit_impostor(ft.mesh.id, 1, Some(ft.outfit[1]))
        .unwrap();
    check(&mut f, row_colours(1), "outfit bake");
    assert_eq!(scope.tint(key), Some(TINT1));
    // Back to the mesh's.
    f.crowds.set_outfit_impostor(ft.mesh.id, 1, None).unwrap();
    check(&mut f, [look_bytes(fallback); 2], "white bake again");
    assert_eq!(scope.tint(key), Some(fallback));
    assert_eq!(f.crowds.impostor(ft.mesh.id), Some(ft.white));
}

#[test]
fn a_parted_member_fades_with_no_hole_or_extra() {
    let (Some(mut b), Some(mut i), Some(mut f)) =
        (rig(Lighting::Off), rig(Lighting::Off), rig(Lighting::Off))
    else {
        return;
    };
    let bakes = tube_bakes();
    let (bt, it, ft) = (
        tube_rig(&mut b, &bakes, true),
        tube_rig(&mut i, &bakes, true),
        tube_rig(&mut f, &bakes, true),
    );
    const SIZE: u32 = 384;
    let view = camera(SIZE);
    let far = at(0.0, 0.0, 100.0);
    let background = f.capture(&view, DebugView::Albedo);
    let no_ids = f.capture(&view, DebugView::InstanceIds);
    let seed = seed_of(0, 2);
    let bid = b.spawn(bt.mesh, far, Some(seed), CharacterTier::Player);
    let iid = i.spawn(it.mesh, far, Some(seed), CharacterTier::Minimal);
    let fid = f.spawn(ft.mesh, far, Some(seed), CharacterTier::Active);
    let colours = row_colours(0);
    let (mut frames, mut worst_split, mut splits) = (0usize, 0.0f32, 0usize);
    let mut check = |b: &mut Rig, i: &mut Rig, f: &mut Rig, what: String| {
        let fa = f.capture(&view, DebugView::Albedo);
        let fi = f.capture(&view, DebugView::InstanceIds);
        let ba = b.capture(&view, DebugView::Albedo);
        let ia = i.capture(&view, DebugView::Albedo);
        let (fm, bm, im) = (
            covered(&fa, &background),
            covered(&ba, &background),
            covered(&ia, &background),
        );
        assert_eq!(holes_and_extras(&fm, &bm, &im), (0, 0), "{what}");
        frames += 1;
        // Every part's pixels split with the impostor's at the member's share.
        let share = f.share(fid);
        let body = covered(&fi, &no_ids);
        let want = (16 - share) as f32 / 16.0;
        for (k, part) in interiors(&ba, &background, SIZE, &colours)
            .iter()
            .enumerate()
        {
            let both: Vec<usize> = (0..fm.len()).filter(|&p| part[p] && im[p]).collect();
            if both.len() >= 300 {
                let got = both.iter().filter(|&&p| body[p]).count() as f32 / both.len() as f32;
                worst_split = worst_split.max((got - want).abs());
                splits += 1;
                assert!(
                    (got - want).abs() <= 0.08,
                    "{what} part {k}: split {got} against {want} at share {share}"
                );
            }
        }
        share
    };
    // A walk through the band.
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
    // A tier switch at 40 m, with the column past it.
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
    // Each check captures twice, two decisions: 32 frames step the share by one a check.
    f.set("r.char.crowd_switch_frames", SettingValue::Int(32));
    f.crowds.set_tier(fid, CharacterTier::Minimal).unwrap();
    let out: Vec<u32> = (0..17)
        .map(|k| check(&mut b, &mut i, &mut f, format!("switch out, decision {k}")))
        .collect();
    assert_eq!(out, (1..=17).map(|k: u32| k.min(16)).collect::<Vec<_>>());
    f.crowds.set_tier(fid, CharacterTier::Active).unwrap();
    let back: Vec<u32> = (0..17)
        .map(|k| check(&mut b, &mut i, &mut f, format!("switch in, decision {k}")))
        .collect();
    assert_eq!(
        back,
        (1..=17)
            .map(|k: u32| 16u32.saturating_sub(k))
            .collect::<Vec<_>>()
    );
    println!(
        "{frames} frames with no hole or extra; {splits} part splits checked, worst error {worst_split:.4}"
    );
}

#[test]
fn a_promoted_pedestrian_keeps_each_part_s_outfit() {
    let Some(mut rig) = rig(Lighting::Off) else {
        return;
    };
    let mesh = rig.add_mesh(&halves(&tube()), tube_atlas(), CLIP_KEY);
    // Four rows over two outfits.
    let t = CrowdVariantTable {
        version: 1,
        outfits: vec!["outfit_a".into(), "outfit_b".into()],
        variants: (0..4)
            .map(|k| CrowdVariant {
                outfit: (k % 2) as u16,
                tint: (0.6 + 0.1 * k as f32, 1.0, 0.9),
            })
            .collect(),
    };
    let outfits = vec![vec![rig.grey, rig.red], vec![rig.grey, rig.blue]];
    let vid = rig
        .crowds
        .add_part_variants(rig.r.scene(), &t, &outfits)
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), mesh.id, Some(vid))
        .unwrap();
    let device = rig.r.device().clone();
    let two = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &halves(&tube()))
        .unwrap();
    let three = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &thirds(&tube(), true))
        .unwrap();
    let atlas = tube_atlas();
    let mut pose = Vec::new();
    atlas.sample_rows(atlas.clip(CLIP_KEY), PHASE, &mut pose);
    let view = camera(64);
    let mut s = 3;
    let seeds: Vec<u64> = (0..64).map(|_| splitmix64(&mut s)).collect();
    let mut world = World::new(WorldDesc::default());
    // Behind the camera, so nothing is drawn.
    let entities: Vec<Entity> = seeds
        .iter()
        .enumerate()
        .map(|(k, seed)| {
            rig.pedestrian(
                &mut world,
                (mesh.id, two),
                &pose,
                at(0.05 * k as f64, 0.0, 5.0),
                Some(*seed),
                true,
            )
        })
        .collect();
    let (mut checked, mut mismatches) = (0usize, 0usize);
    for crowd in [true, false, true] {
        for &e in &entities {
            if crowd {
                world.insert(e, crowd_frame()).unwrap();
            } else {
                world.remove::<CrowdFrame>(e).unwrap();
            }
        }
        rig.ecs_frame(&world, &view);
        if crowd {
            let members = rig.live_members(1_000);
            assert_eq!(members.len(), 64);
            for id in members {
                let seed = rig.crowds.seed(id).unwrap();
                let look = rig.crowds.look(mesh.id, seed).unwrap();
                checked += 1;
                let instances: Vec<InstanceId> = std::iter::once(rig.crowds.instance(id).unwrap())
                    .chain(rig.crowds.part_instances(id))
                    .collect();
                if Some(rig.member_materials(id)) != rig.crowds.look_parts(mesh.id, seed)
                    || instances.iter().any(|i| rig.tint_of(*i) != look.tint)
                {
                    mismatches += 1;
                }
            }
        } else {
            let characters = rig.live_characters(1_000);
            assert_eq!(characters.len(), 64);
            for id in characters {
                let instance = rig.characters.instance(id).unwrap();
                let (p, _, _) = rig.r.scene().pose(instance).unwrap();
                let k = (p.0.x / 0.05).round() as usize;
                let look = rig.crowds.look(mesh.id, seeds[k]).unwrap();
                checked += 1;
                let instances: Vec<InstanceId> = std::iter::once(instance)
                    .chain(rig.characters.part_instances(id))
                    .collect();
                if Some(rig.character_materials(id)) != rig.crowds.look_parts(mesh.id, seeds[k])
                    || instances.iter().any(|i| rig.tint_of(*i) != look.tint)
                {
                    mismatches += 1;
                }
            }
        }
    }
    println!("{checked} forms checked through promotion, {mismatches} mismatches");
    assert_eq!(checked, 192);
    assert_eq!(mismatches, 0);
    for e in entities {
        world.despawn(e).unwrap();
    }
    rig.ecs_frame(&world, &view);

    // A three-part character takes the look on parts 0 and 1, and part 2 keeps part 0's; a
    // seed of `None` puts every part back to its own material.
    let seed = seeds[0];
    let look = rig.crowds.look_parts(mesh.id, seed).unwrap();
    let e = rig.pedestrian(
        &mut world,
        (mesh.id, three),
        &pose,
        at(0.0, 0.0, 5.0),
        Some(seed),
        false,
    );
    rig.ecs_frame(&world, &view);
    let character = rig.live_characters(1_000)[0];
    assert_eq!(
        rig.character_materials(character),
        vec![look[0], look[1], look[0]]
    );
    let mut cc = *world.get::<CrowdCharacter>(e).unwrap();
    cc.seed = None;
    world.insert(e, cc).unwrap();
    rig.ecs_frame(&world, &view);
    assert_eq!(rig.character_materials(character), vec![rig.plain; 3]);
    world.despawn(e).unwrap();
    rig.ecs_frame(&world, &view);

    // On one seed in view: each part's interior on the last crowd frame and the first
    // character frame.
    const SIZE: u32 = 256;
    let view = camera(SIZE);
    let background = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let seed = seed_of(1, 4);
    let e = rig.pedestrian(
        &mut world,
        (mesh.id, two),
        &pose,
        at(0.0, 0.0, -4.0),
        Some(seed),
        true,
    );
    for _ in 0..2 {
        rig.ecs_frame(&world, &view);
    }
    let crowd = rig.ecs_capture(&world, &view, DebugView::Albedo);
    assert_eq!(rig.live_members(1_000).len(), 1);
    world.remove::<CrowdFrame>(e).unwrap();
    let character = rig.ecs_capture(&world, &view, DebugView::Albedo);
    assert_eq!(rig.live_characters(1_000).len(), 1);
    let colour = |m: MaterialId| {
        let base = rig.r.scene().material(m).unwrap().base_color;
        let tint = rig.crowds.look(mesh.id, seed).unwrap().tint;
        look_bytes([base[0] * tint[0], base[1] * tint[1], base[2] * tint[2]])
    };
    let parts = rig.crowds.look_parts(mesh.id, seed).unwrap();
    let want = [colour(parts[0]), colour(parts[1])];
    for (k, mask) in interiors(&crowd, &background, SIZE, &want)
        .iter()
        .enumerate()
    {
        let n = count(mask);
        assert!(n >= 1_000, "part {k}: interior of {n} pixels");
        let worst = (0..mask.len())
            .filter(|&p| mask[p])
            .map(|p| {
                (0..3)
                    .map(|c| crowd[p * 4 + c].abs_diff(character[p * 4 + c]))
                    .max()
                    .unwrap()
            })
            .max()
            .unwrap();
        println!("part {k}: {n} pixels, crowd against character worst {worst}");
        assert!(worst <= 1, "part {k}: {worst}");
    }
}

#[test]
fn one_material_outfits_on_parts_draw_as_one_part() {
    let (Some(mut parted), Some(mut whole)) = (rig(Lighting::Off), rig(Lighting::Off)) else {
        return;
    };
    let pm = parted.add_mesh(&halves(&bar(false)), bar_atlas(), 11);
    let wm = whole.add_mesh(&split(&bar(false), &[1.0], false), bar_atlas(), 11);
    let view = bar_camera();
    let seeds = [seed_of(0, 2), seed_of(1, 2)];
    let run = |parted: &mut Rig, whole: &mut Rig, what: &str| {
        let mut ids = Vec::new();
        for (r, m) in [(&mut *parted, pm), (&mut *whole, wm)] {
            for (k, seed) in seeds.iter().enumerate() {
                let id = r
                    .crowds
                    .spawn(
                        r.r.scene_mut(),
                        CrowdDesc {
                            seed: Some(*seed),
                            rotation: Quat::from_axis_angle(Vec3::Y, 0.3),
                            ..CrowdDesc::new(m.id, r.plain, at(-0.6 + 1.2 * k as f64, 0.0, 0.0))
                        },
                    )
                    .unwrap();
                r.crowds
                    .set_frame(id, m.clip, 0.3 + 0.2 * k as f32)
                    .unwrap();
                ids.push(id);
            }
        }
        for debug in [DebugView::Albedo, DebugView::Normals, DebugView::Depth] {
            let a = parted.capture(&view, debug);
            let b = whole.capture(&view, debug);
            let drawn = a.chunks(4).filter(|p| p[..3] != a[..3]).count();
            let differ = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
            println!("{what} {debug:?}: {drawn} pixels drawn, {differ} differ");
            assert!(drawn > 40, "{what} {debug:?}: drawn");
            assert_eq!(differ, 0, "{what} {debug:?}");
        }
        for (k, id) in ids.into_iter().enumerate() {
            let r = if k < 2 { &mut *parted } else { &mut *whole };
            r.crowds.despawn(r.r.scene_mut(), id);
        }
    };
    // No table: every part draws `CrowdDesc::material`.
    run(&mut parted, &mut whole, "no table");
    // A v1 table, one material an outfit.
    let t = table();
    for (r, m) in [(&mut parted, pm), (&mut whole, wm)] {
        let outfits = [r.red, r.blue];
        let id = r.crowds.add_variants(r.r.scene(), &t, &outfits).unwrap();
        r.crowds
            .set_variants(r.r.scene_mut(), m.id, Some(id))
            .unwrap();
    }
    run(&mut parted, &mut whole, "one-material outfits");
}
