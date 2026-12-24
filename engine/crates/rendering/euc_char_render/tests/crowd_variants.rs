//! Crowd appearance from the agent seed (CHAR-26) on whatever adapter is present (lavapipe
//! here): a pedestrian's seed picks a row of its crowd mesh's variant table, and it wears that
//! row as a crowd body, an impostor and a character after promotion. Each GPU test returns early
//! with no adapter. Generated data only: a bent tube, an atlas built from joint transforms,
//! tables built in code, seeds from `splitmix64`.

use std::collections::{BTreeMap, BTreeSet};

use euc_char_render::{
    appearance_variant, crowd_posed_mesh, AnimTexture, CharacterError, CharacterFeature,
    CharacterId, CharacterLodChain, CharacterMeshId, CharacterPose, Characters, CrowdCharacter,
    CrowdClip, CrowdDesc, CrowdForm, CrowdFrame, CrowdId, CrowdLook, CrowdMeshId, CrowdVariant,
    CrowdVariantTable, CrowdVariantsId, Crowds, SkinnedCharacter, CROWD_GROUP_FADE_SHIFT,
    CROWD_GROUP_NO_SHADOW, CROWD_GROUP_VARIANT_SHIFT, CROWD_IMPOSTOR_SCOPE,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_geometry::{ImpostorFeature, Impostors};
use euc_geometry_build::impostor::{
    bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_math::{splitmix64, DVec3, Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, InstanceId, InstanceOverrides, MaterialId, MaterialParams, MeshData,
    Renderer, RendererDesc, View, ViewId, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::Device;

/// The LOD table's reference field of view, so a screen-size distance is the distance.
const FOV: f32 = 60.0 * std::f32::consts::PI / 180.0;
const PHASE: f32 = 0.25;
const CLIP_KEY: u64 = 11;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Joint rows: joint 0 lifted by `lift`, joint 1 turned by `angle` about Z at 1 m.
fn rows(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let (s, c) = (angle.sin(), angle.cos());
    [
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, lift, 0.0, 0.0, 1.0, 0.0],
        [c, -s, 0.0, s, s, c, 0.0, 1.0 - c + lift, 0.0, 0.0, 1.0, 0.0],
    ]
}

/// A 2 m tube of twelve sides: the lower half on joint 0, the upper on joint 1.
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

/// `swing` (key 11, 8 frames): the upper half swinging about Z.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| rows(0.6 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(CLIP_KEY, 8.0 / 30.0, 8, &swing).unwrap();
    atlas
}

/// The tube's impostor posed at `PHASE`, baked white: a variant's colour is its group's tint.
fn bake(mesh: &MeshData, atlas: &AnimTexture, clip: Option<CrowdClip>) -> Impostor {
    let posed = crowd_posed_mesh(mesh, atlas, clip, PHASE).unwrap();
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
        base_color: [1.0; 4],
        roughness: 0.6,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Sphere,
        frames: 12,
        atlas_px: 1024,
        supersample: 2,
        ..ImpostorSettings::default()
    };
    bake_impostor(&bake_mesh, &[material], &settings).unwrap().0
}

/// Four outfits' base colours, near white so every tint shows.
const OUTFITS: [[f32; 3]; 4] = [
    [0.9, 0.9, 0.9],
    [0.85, 0.9, 0.95],
    [0.95, 0.85, 0.9],
    [0.9, 0.95, 0.85],
];

/// A table of `rows` rows (at most 64): row k wears outfit k % 4 and a tint from a 4 × 4 × 4 grid.
fn table(rows: usize) -> CrowdVariantTable {
    CrowdVariantTable {
        version: 1,
        outfits: (0..4).map(|k| format!("outfit_{k}")).collect(),
        variants: (0..rows)
            .map(|k| CrowdVariant {
                outfit: (k % 4) as u16,
                tint: (
                    0.25 + 0.25 * (k % 4) as f32,
                    0.25 + 0.25 * ((k / 4) % 4) as f32,
                    0.25 + 0.25 * ((k / 16) % 4) as f32,
                ),
            })
            .collect(),
    }
}

/// The linear value of an sRGB-encoded byte, and the byte of a linear value.
fn encode(linear: f32) -> f32 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    s * 255.0
}

/// A look's colour as the `Albedo` capture stores it, in 255ths.
fn look_bytes(colour: [f32; 3]) -> [f32; 3] {
    colour.map(encode)
}

/// The renderer's `hash_color` of a G-buffer id, as the `InstanceIds` capture stores it.
fn id_bytes(id: u32) -> [f32; 3] {
    let mut h = id.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    h = ((h >> ((h >> 28) + 4)) ^ h).wrapping_mul(277_803_737);
    h = (h >> 22) ^ h;
    [h & 255, (h >> 8) & 255, (h >> 16) & 255].map(|c| encode(c as f32 / 255.0 * 0.8 + 0.2))
}

fn diff(pixel: &[u8], want: [f32; 3]) -> f32 {
    (0..3)
        .map(|c| (f32::from(pixel[c]) - want[c]).abs())
        .fold(0.0, f32::max)
}

fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .chunks(4)
        .zip(background.chunks(4))
        .map(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2))
        .collect()
}

struct Rig {
    r: Renderer,
    crowds: Crowds,
    characters: Characters,
    impostors: Impostors,
    outfits: Vec<MaterialId>,
    plain: MaterialId,
    mesh: CrowdMeshId,
    char_mesh: CharacterMeshId,
    clip: Option<CrowdClip>,
    pose: Vec<[f32; 12]>,
}

/// The character and impostor features, the tube as a crowd mesh (its impostor baked white)
/// and a character mesh, four outfits and a grey material, and the table's columns at 1, 3
/// and 12 m.
fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let characters = feature.characters();
    r.add_feature(Box::new(feature)).expect("feature");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .expect("impostor feature");
    let outfits = OUTFITS
        .iter()
        .map(|c| {
            r.scene_mut().add_material(MaterialParams {
                base_color: [c[0], c[1], c[2], 1.0],
                ..MaterialParams::default()
            })
        })
        .collect();
    let plain = r.scene_mut().add_material(MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        ..MaterialParams::default()
    });
    let atlas = atlas();
    let clip = atlas.clip(CLIP_KEY);
    let mut pose = Vec::new();
    atlas.sample_rows(clip, PHASE, &mut pose);
    let tube = tube();
    let impostor = impostors.register(bake(&tube, &atlas, clip)).unwrap();
    let atlas_id = crowds.add_atlas(&device, atlas).unwrap();
    let mesh = crowds
        .add_mesh(&device, r.scene_mut(), &tube, atlas_id)
        .unwrap();
    let char_mesh = characters.add_mesh(&device, r.scene_mut(), &tube).unwrap();
    crowds.use_impostors(impostors.clone());
    crowds.set_impostor(mesh, Some(impostor)).unwrap();
    characters.set_lod_chain(CharacterLodChain {
        distances_m: [1.0, 3.0, 12.0],
        ..CharacterLodChain::default()
    });
    Some(Rig {
        r,
        crowds,
        characters,
        impostors,
        outfits,
        plain,
        mesh,
        char_mesh,
        clip,
        pose,
    })
}

impl Rig {
    /// Registers `table` with the four outfits and binds it to the tube.
    fn bind(&mut self, table: &CrowdVariantTable) -> CrowdVariantsId {
        let id = self
            .crowds
            .add_variants(self.r.scene(), table, &self.outfits)
            .unwrap();
        self.crowds
            .set_variants(self.r.scene_mut(), self.mesh, Some(id))
            .unwrap();
        id
    }

    fn spawn(&mut self, position: WorldPos, seed: Option<u64>) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    seed,
                    ..CrowdDesc::new(self.mesh, self.plain, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, self.clip, PHASE).unwrap();
        id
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

    /// A look's colour: its outfit's base colour times its tint, as the impostor group's tint.
    fn colour(&self, look: CrowdLook) -> [f32; 3] {
        let base = self.r.scene().material(look.material).unwrap().base_color;
        [
            base[0] * look.tint[0],
            base[1] * look.tint[1],
            base[2] * look.tint[2],
        ]
    }

    /// Whether `instance` wears `look`: its material and tint.
    fn wears(&self, instance: InstanceId, look: CrowdLook) -> bool {
        let scene = self.r.scene();
        scene.material_of(instance) == Some(look.material)
            && scene.overrides(instance).map(|o| o.tint) == Some(look.tint)
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
    }

    /// An ECS pedestrian: a character and a crowd body of the tube with `seed`, in crowd form
    /// when `crowd`.
    fn pedestrian(&self, world: &mut World, position: WorldPos, seed: u64, crowd: bool) -> Entity {
        let e = world.spawn();
        world
            .insert(e, SkinnedCharacter::new(self.char_mesh, self.plain))
            .unwrap();
        world
            .insert(
                e,
                CharacterPose {
                    rows: self.pose.clone(),
                },
            )
            .unwrap();
        world
            .insert(
                e,
                CrowdCharacter {
                    seed: Some(seed),
                    ..CrowdCharacter::new(self.mesh, self.plain)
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

    fn ecs_frame(&mut self, world: &World, views: &[View]) {
        self.r.extract(world);
        self.frame(views);
    }

    fn ecs_capture(&mut self, world: &World, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.extract(world);
        self.capture(view, debug)
    }

    /// Live characters and crowd members by scanning ids below `below`.
    fn live(&self, below: u32) -> (Vec<CharacterId>, Vec<CrowdId>) {
        let characters = (0..below)
            .map(CharacterId)
            .filter(|id| self.characters.instance(*id).is_some())
            .collect();
        let members = (0..below)
            .map(CrowdId)
            .filter(|id| self.crowds.instance(*id).is_some())
            .collect();
        (characters, members)
    }
}

fn crowd_frame() -> CrowdFrame {
    CrowdFrame {
        clip_key: CLIP_KEY,
        phase: PHASE,
        facing: 0.0,
        fade: None,
    }
}

/// Looking down -Z from 1 m up.
fn camera(width: u32, height: u32) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 0.0), FOV, width, height)
        .looking_at(at(0.0, 1.0, -10.0))
}

/// Seeds from `splitmix64` at `state`.
fn seeds(state: u64, n: usize) -> Vec<u64> {
    let mut s = state;
    (0..n).map(|_| splitmix64(&mut s)).collect()
}

#[test]
fn crowd_members_wear_their_variant() {
    let Some(mut rig) = rig() else {
        return;
    };
    let t = table(64);
    // Refused bindings.
    let scene = rig.r.scene();
    assert!(matches!(
        rig.crowds.add_variants(scene, &t, &rig.outfits[..3]),
        Err(CharacterError::Variants(_))
    ));
    let mut unknown = rig.outfits.clone();
    unknown[2] = MaterialId(9_999);
    assert!(matches!(
        rig.crowds.add_variants(scene, &t, &unknown),
        Err(CharacterError::Variants(_))
    ));
    let glass = rig.r.scene_mut().add_material(MaterialParams::default());
    rig.r
        .scene_mut()
        .set_material_flags(glass, MATERIAL_FLAG_TRANSLUCENT)
        .unwrap();
    let mut translucent = rig.outfits.clone();
    translucent[1] = glass;
    assert!(matches!(
        rig.crowds.add_variants(rig.r.scene(), &t, &translucent),
        Err(CharacterError::Variants(_))
    ));
    assert!(matches!(
        rig.crowds
            .set_variants(rig.r.scene_mut(), rig.mesh, Some(CrowdVariantsId(7))),
        Err(CharacterError::UnknownVariants(CrowdVariantsId(7)))
    ));
    let table_id = rig
        .crowds
        .add_variants(rig.r.scene(), &t, &rig.outfits)
        .unwrap();
    assert!(matches!(
        rig.crowds
            .set_variants(rig.r.scene_mut(), CrowdMeshId(5), Some(table_id)),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    // A member spawned before the table: its own material and a tint of 1.
    let early = rig.spawn(at(0.0, 0.0, -5.0), Some(41));
    let unseeded = rig.spawn(at(1.0, 0.0, -5.0), None);
    let instance = rig.crowds.instance(early).unwrap();
    assert_eq!(rig.r.scene().material_of(instance), Some(rig.plain));
    assert_eq!(rig.r.scene().overrides(instance).unwrap().tint, [1.0; 4]);
    assert_eq!(rig.crowds.variant(early), None);
    rig.crowds
        .set_variants(rig.r.scene_mut(), rig.mesh, Some(table_id))
        .unwrap();
    assert_eq!(rig.crowds.variants(rig.mesh), Some(table_id));
    let look = rig.crowds.look(rig.mesh, 41).unwrap();
    assert_eq!(look.variant, appearance_variant(41, 64).unwrap());
    let row = t.variants[usize::from(look.variant)];
    assert_eq!(look.material, rig.outfits[usize::from(row.outfit)]);
    assert_eq!(look.tint, [row.tint.0, row.tint.1, row.tint.2, 1.0]);
    assert!(rig.wears(instance, look));
    assert_eq!(rig.crowds.variant(early), Some(look.variant));
    assert_eq!(rig.crowds.seed(early), Some(41));
    // A seeded member at spawn wears its row at once.
    let seeded = rig.spawn(at(-1.0, 0.0, -5.0), Some(1234));
    let look2 = rig.crowds.look(rig.mesh, 1234).unwrap();
    assert!(rig.wears(rig.crowds.instance(seeded).unwrap(), look2));
    // Unseeded on a mesh with a table: its own material, tint 1.
    let plain_instance = rig.crowds.instance(unseeded).unwrap();
    assert_eq!(rig.r.scene().material_of(plain_instance), Some(rig.plain));
    assert_eq!(
        rig.r.scene().overrides(plain_instance).unwrap().tint,
        [1.0; 4]
    );
    // Changing the seed changes the look; an emission survives.
    let own = rig.r.scene().overrides(instance).unwrap();
    rig.r
        .scene_mut()
        .set_overrides(
            instance,
            InstanceOverrides {
                emissive: [0.2, 0.0, 0.1],
                ..own
            },
        )
        .unwrap();
    for seed in [7u64, 99, 41] {
        rig.crowds
            .set_seed(rig.r.scene_mut(), early, Some(seed))
            .unwrap();
        let look = rig.crowds.look(rig.mesh, seed).unwrap();
        assert!(rig.wears(instance, look));
        assert_eq!(
            rig.r.scene().overrides(instance).unwrap().emissive,
            [0.2, 0.0, 0.1]
        );
    }
    // Unbinding puts both back.
    rig.crowds
        .set_variants(rig.r.scene_mut(), rig.mesh, None)
        .unwrap();
    assert_eq!(rig.r.scene().material_of(instance), Some(rig.plain));
    assert_eq!(rig.r.scene().overrides(instance).unwrap().tint, [1.0; 4]);
    assert_eq!(rig.crowds.variant(early), None);
    assert_eq!(rig.crowds.look(rig.mesh, 41), None);
}

/// Seeds whose rows are three distinct rows, four each.
fn three_rows_of_four(rows: u16) -> Vec<(u64, u16)> {
    let mut picked: BTreeMap<u16, Vec<u64>> = BTreeMap::new();
    let mut state = 3u64;
    while picked.values().filter(|v| v.len() >= 4).count() < 3 {
        let seed = splitmix64(&mut state);
        let row = appearance_variant(seed, rows).unwrap();
        if picked.len() < 3 || picked.contains_key(&row) {
            picked.entry(row).or_default().push(seed);
        }
    }
    picked
        .into_iter()
        .filter(|(_, v)| v.len() >= 4)
        .flat_map(|(row, v)| v.into_iter().take(4).map(move |s| (s, row)))
        .collect()
}

#[test]
fn impostor_groups_split_by_variant_and_carry_its_colour() {
    let (Some(mut rig), Some(mut bare)) = (rig(), rig()) else {
        return;
    };
    let t = table(64);
    rig.bind(&t);
    let view = camera(96, 96);
    let seeded = three_rows_of_four(64);
    assert_eq!(seeded.len(), 12);
    // Past the band (13.2 m), across the view.
    let spot = |k: usize, d: f64| {
        let a = (-20.0 + 2.5 * k as f64).to_radians();
        at(d * a.sin(), 0.0, -d * a.cos())
    };
    let mut members = Vec::new();
    let mut quiet_row = None;
    for (k, &(seed, row)) in seeded.iter().enumerate() {
        let id = rig.spawn(spot(k, 20.0), Some(seed));
        bare.spawn(spot(k, 20.0), None);
        // For the first row, two members cast no shadow.
        if quiet_row.is_none_or(|r| r == row)
            && members.iter().filter(|(_, r, q)| *r == row && *q).count() < 2
        {
            quiet_row = Some(row);
            rig.crowds.set_cast_shadow(id, false).unwrap();
            members.push((id, row, true));
        } else {
            members.push((id, row, false));
        }
    }
    let unseeded: Vec<CrowdId> = (12..16)
        .map(|k| {
            bare.spawn(spot(k, 20.0), None);
            rig.spawn(spot(k, 20.0), None)
        })
        .collect();
    for _ in 0..2 {
        rig.frame(std::slice::from_ref(&view));
        bare.frame(std::slice::from_ref(&view));
    }
    let k = u64::from(rig.mesh.0);
    let scope = rig.impostors.scoped(CROWD_IMPOSTOR_SCOPE);
    for &(id, row, quiet) in &members {
        assert_eq!(rig.crowds.form(id), Some(CrowdForm::Impostor));
        let mut key = k | (u64::from(row) + 1) << CROWD_GROUP_VARIANT_SHIFT;
        if quiet {
            key |= CROWD_GROUP_NO_SHADOW;
        }
        assert_eq!(rig.crowds.impostor_group(id), Some(key));
        let look = rig
            .crowds
            .look(rig.mesh, rig.crowds.seed(id).unwrap())
            .unwrap();
        assert_eq!(scope.tint(key), Some(rig.colour(look)), "row {row}");
    }
    for &id in &unseeded {
        assert_eq!(rig.crowds.impostor_group(id), Some(k));
    }
    assert_eq!(scope.tint(k), Some([1.0; 3]));
    // Three rows, one split by casting, and the unseeded group.
    assert_eq!(scope.group_count(), 5);
    // Variants change no form.
    assert_eq!(rig.crowds.stats(), bare.crowds.stats());
    assert_eq!(rig.crowds.batches(), bare.crowds.batches());
    assert_eq!(rig.crowds.impostor_stats(), bare.crowds.impostor_stats());
    assert_eq!(rig.crowds.band_stats(), bare.crowds.band_stats());
    for (id, _, _) in &members {
        assert_eq!(rig.crowds.form(*id), bare.crowds.form(*id));
    }
    // In the band: each member in its share's group of its row, with its row's colour.
    for (n, &(id, _, quiet)) in members.iter().enumerate() {
        if quiet {
            continue;
        }
        rig.crowds
            .set_transform(
                rig.r.scene_mut(),
                id,
                spot(n, 12.6),
                Quat::IDENTITY,
                Vec3::ONE,
            )
            .unwrap();
    }
    for _ in 0..2 {
        rig.frame(std::slice::from_ref(&view));
    }
    let mut fading = 0;
    for &(id, row, quiet) in &members {
        if quiet {
            continue;
        }
        let share = rig.crowds.band_share(id).unwrap();
        assert!(share > 0, "{id:?} in the band");
        fading += 1;
        let key = k
            | u64::from(share) << CROWD_GROUP_FADE_SHIFT
            | (u64::from(row) + 1) << CROWD_GROUP_VARIANT_SHIFT;
        assert_eq!(rig.crowds.impostor_group(id), Some(key));
        let look = rig
            .crowds
            .look(rig.mesh, rig.crowds.seed(id).unwrap())
            .unwrap();
        assert_eq!(scope.tint(key), Some(rig.colour(look)));
    }
    assert_eq!(fading, 10);
    // Moving between groups: a member unseeded goes to the plain groups on the next frame.
    let (moved, _, _) = members[0];
    rig.crowds.set_seed(rig.r.scene_mut(), moved, None).unwrap();
    rig.frame(std::slice::from_ref(&view));
    let group = rig.crowds.impostor_group(moved).unwrap();
    assert_eq!(group >> CROWD_GROUP_VARIANT_SHIFT, 0);
    // Unbinding moves them all, and emptied groups go in the frame they empty.
    rig.crowds
        .set_variants(rig.r.scene_mut(), rig.mesh, None)
        .unwrap();
    rig.frame(std::slice::from_ref(&view));
    for &(id, _, _) in &members {
        assert_eq!(
            rig.crowds.impostor_group(id).unwrap() >> CROWD_GROUP_VARIANT_SHIFT,
            0
        );
    }
    let keys: BTreeSet<u64> = members
        .iter()
        .chain(
            unseeded
                .iter()
                .map(|id| (*id, 0, false))
                .collect::<Vec<_>>()
                .iter(),
        )
        .filter_map(|(id, _, _)| rig.crowds.impostor_group(*id))
        .collect();
    assert_eq!(scope.group_count(), keys.len());
    let table_handle = rig.impostors.clone();
    drop(rig);
    assert_eq!(table_handle.scoped(CROWD_IMPOSTOR_SCOPE).group_count(), 0);
}

/// Per-pixel checks of one form: pixels within `tolerance`, their count, the worst and the
/// mean difference.
fn pixel_check(image: &[u8], mask: &[bool], want: [f32; 3]) -> (Vec<f32>, f32) {
    let diffs: Vec<f32> = mask
        .iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(k, _)| diff(&image[k * 4..k * 4 + 4], want))
        .collect();
    let mean = diffs.iter().sum::<f32>() / diffs.len().max(1) as f32;
    (diffs, mean)
}

#[test]
fn each_form_shows_the_variant_colour() {
    let Some(mut rig) = rig() else {
        return;
    };
    // Two rows: row 0 grey-blue, row 1 a warm colour.
    let t = CrowdVariantTable {
        version: 1,
        outfits: vec!["outfit_0".into(), "outfit_1".into()],
        variants: vec![
            CrowdVariant {
                outfit: 0,
                tint: (0.3, 0.4, 0.8),
            },
            CrowdVariant {
                outfit: 1,
                tint: (0.9, 0.5, 0.2),
            },
        ],
    };
    let id = rig
        .crowds
        .add_variants(rig.r.scene(), &t, &rig.outfits[..2])
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), rig.mesh, Some(id))
        .unwrap();
    let seed = seeds(11, 64)
        .into_iter()
        .find(|s| appearance_variant(*s, 2) == Some(1))
        .unwrap();
    let look = rig.crowds.look(rig.mesh, seed).unwrap();
    let want = look_bytes(rig.colour(look));
    let row0 = look_bytes(
        rig.colour(
            rig.crowds
                .look(
                    rig.mesh,
                    seeds(11, 64)
                        .into_iter()
                        .find(|s| appearance_variant(*s, 2) == Some(0))
                        .unwrap(),
                )
                .unwrap(),
        ),
    );
    let control = |other: [f32; 3]| {
        (0..3)
            .map(|c| (want[c] - other[c]).abs())
            .fold(0.0, f32::max)
    };
    assert!(control(row0) >= 40.0 && control([255.0; 3]) >= 40.0);
    let view = camera(256, 256);
    let mut world = World::new(WorldDesc::default());
    let background = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let no_ids = rig.ecs_capture(&world, &view, DebugView::InstanceIds);
    let e = rig.pedestrian(&mut world, at(0.0, 0.0, -4.0), seed, false);
    let mut report = Vec::new();
    for (name, d, crowd) in [
        ("character", 4.0, false),
        ("body", 8.0, true),
        ("band", 12.6, true),
        ("impostor", 16.0, true),
    ] {
        world
            .insert(
                e,
                WorldTransform {
                    position: at(0.0, 0.0, -d),
                    rotation: Quat::IDENTITY,
                },
            )
            .unwrap();
        if crowd {
            world.insert(e, crowd_frame()).unwrap();
        } else {
            world.remove::<CrowdFrame>(e).unwrap();
        }
        for _ in 0..2 {
            rig.ecs_frame(&world, std::slice::from_ref(&view));
        }
        let albedo = rig.ecs_capture(&world, &view, DebugView::Albedo);
        let ids = rig.ecs_capture(&world, &view, DebugView::InstanceIds);
        let all = covered(&albedo, &background);
        let body = covered(&ids, &no_ids);
        let imp: Vec<bool> = all.iter().zip(&body).map(|(a, b)| *a && !*b).collect();
        let (bd, bmean) = pixel_check(&albedo, &body, want);
        let (id_, imean) = pixel_check(&albedo, &imp, want);
        let bworst = bd.iter().copied().fold(0.0, f32::max);
        let iworst = id_.iter().copied().fold(0.0, f32::max);
        report.push(format!(
            "{name}: body {} pixels worst {bworst:.1} mean {bmean:.2}; impostor {} pixels worst {iworst:.1} mean {imean:.2}",
            bd.len(),
            id_.len()
        ));
        if name != "impostor" {
            assert!(
                bd.len() >= 200 || name == "band",
                "{name}: {} pixels",
                bd.len()
            );
            assert!(bworst <= 2.0, "{name}: body worst {bworst}");
        }
        if name == "band" || name == "impostor" {
            assert!(
                id_.len() >= 100 || name == "band",
                "{name}: {} pixels",
                id_.len()
            );
            let near = id_.iter().filter(|d| **d <= 4.0).count();
            assert!(
                near as f32 >= 0.95 * id_.len() as f32,
                "{name}: {near} of {}",
                id_.len()
            );
            assert!(imean <= 2.0, "{name}: impostor mean {imean}");
        }
        if name == "impostor" {
            assert!(bd.is_empty());
        }
    }
    for line in report {
        println!("{line}");
    }
}

#[test]
fn debug_views_restore_the_variant_tint() {
    let Some(mut rig) = rig() else {
        return;
    };
    rig.bind(&table(64));
    let view = camera(64, 64);
    let mut world = World::new(WorldDesc::default());
    let body = rig.pedestrian(&mut world, at(-0.5, 0.0, -6.0), 5, true);
    let person = rig.pedestrian(&mut world, at(0.5, 0.0, -4.0), 6, false);
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    rig.set("r.char.debug_view", SettingValue::Text("lod".into()));
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    for (e, seed) in [(body, 105u64), (person, 106)] {
        let mut c = *world.get::<CrowdCharacter>(e).unwrap();
        c.seed = Some(seed);
        world.insert(e, c).unwrap();
    }
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    rig.set("r.char.debug_view", SettingValue::Text("off".into()));
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    let (characters, members) = rig.live(16);
    assert_eq!((characters.len(), members.len()), (1, 1));
    let member = rig.crowds.instance(members[0]).unwrap();
    assert!(rig.wears(member, rig.crowds.look(rig.mesh, 105).unwrap()));
    let character = rig.characters.instance(characters[0]).unwrap();
    assert!(rig.wears(character, rig.crowds.look(rig.mesh, 106).unwrap()));
}

#[test]
fn ten_thousand_seeds_keep_their_variant_through_promotion() {
    let Some(mut rig) = rig() else {
        return;
    };
    rig.bind(&table(64));
    let view = camera(64, 64);
    let all = seeds(0, 10_000);
    assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), 10_000);
    #[allow(clippy::disallowed_methods)]
    let started = std::time::Instant::now();
    let mut mismatches = 0usize;
    let mut checked = 0usize;
    let mut world = World::new(WorldDesc::default());
    let mut below = 0u32;
    for round in all.chunks(1_000) {
        // Behind the camera, so nothing is drawn or skinned.
        let entities: Vec<Entity> = round
            .iter()
            .enumerate()
            .map(|(k, seed)| rig.pedestrian(&mut world, at(0.05 * k as f64, 0.0, 5.0), *seed, true))
            .collect();
        below += 3_000;
        for crowd in [true, false, true] {
            for &e in &entities {
                if crowd {
                    world.insert(e, crowd_frame()).unwrap();
                } else {
                    world.remove::<CrowdFrame>(e).unwrap();
                }
            }
            rig.ecs_frame(&world, std::slice::from_ref(&view));
            let (characters, members) = rig.live(below);
            if crowd {
                assert_eq!(rig.crowds.len(), 1_000, "members");
                assert_eq!(members.len(), 1_000);
                let worn: BTreeSet<u64> = members
                    .iter()
                    .filter_map(|id| rig.crowds.seed(*id))
                    .collect();
                assert_eq!(worn, round.iter().copied().collect());
                for id in members {
                    let seed = rig.crowds.seed(id).unwrap();
                    let look = rig.crowds.look(rig.mesh, seed).unwrap();
                    checked += 1;
                    if !rig.wears(rig.crowds.instance(id).unwrap(), look)
                        || rig.crowds.variant(id) != Some(look.variant)
                    {
                        mismatches += 1;
                    }
                }
            } else {
                assert_eq!(characters.len(), 1_000);
                for id in characters {
                    let instance = rig.characters.instance(id).unwrap();
                    let (p, _, _) = rig.r.scene().pose(instance).unwrap();
                    let k = (p.0.x / 0.05).round() as usize;
                    let look = rig.crowds.look(rig.mesh, round[k]).unwrap();
                    checked += 1;
                    if !rig.wears(instance, look) {
                        mismatches += 1;
                    }
                }
            }
        }
        for e in entities {
            world.despawn(e).unwrap();
        }
        rig.ecs_frame(&world, std::slice::from_ref(&view));
    }
    println!(
        "{checked} forms checked through promotion, {mismatches} mismatches, in {:.1} s",
        started.elapsed().as_secs_f32()
    );
    assert_eq!(checked, 30_000);
    assert_eq!(mismatches, 0);
}

#[test]
fn no_identity_pops_over_a_60_s_walk() {
    let Some(mut rig) = rig() else {
        return;
    };
    let t = table(64);
    rig.bind(&t);
    rig.set("r.char.lod2_cap", SettingValue::Int(8));
    // CHAR-31: the one-frame switch this test measures (its two captures a frame would step a
    // switch timer between them).
    rig.set("r.char.crowd_switch_frames", SettingValue::Int(0));
    let all = seeds(26, 32);
    let rows: BTreeSet<u16> = all
        .iter()
        .map(|s| appearance_variant(*s, 64).unwrap())
        .collect();
    assert!(rows.len() >= 16, "{} rows worn", rows.len());
    // Looking down +Z from 1 m up.
    let view = View::perspective(ViewId(0), at(0.0, 1.0, 0.0), FOV, 256, 144)
        .looking_at(at(0.0, 1.0, 10.0));
    let mut world = World::new(WorldDesc::default());
    let background = rig.ecs_capture(&world, &view, DebugView::Albedo);
    let lane = |k: usize| 0.5 * (k as f64 - 15.5);
    // z from 2 m to 30 m and back at 1.4 m/s, starting 1.25 k seconds in.
    let depth = |k: usize, t: f64| {
        let period = 2.0 * 28.0 / 1.4;
        let u = (t + 1.25 * k as f64).rem_euclid(period) * 1.4;
        2.0 + if u <= 28.0 { u } else { 56.0 - u }
    };
    let looks: Vec<CrowdLook> = all
        .iter()
        .map(|s| rig.crowds.look(rig.mesh, *s).unwrap())
        .collect();
    let mut crowd_form = [true; 32];
    let entities: Vec<Entity> = (0..32)
        .map(|k| {
            let z = depth(k, 0.0);
            crowd_form[k] = z > 5.0;
            rig.pedestrian(&mut world, at(lane(k), 0.0, z), all[k], crowd_form[k])
        })
        .collect();
    let mut phases = [0.0f32; 32];
    rig.ecs_frame(&world, std::slice::from_ref(&view));
    #[allow(clippy::disallowed_methods)]
    let started = std::time::Instant::now();
    let (mut pops, mut promotions, mut demotions) = (0usize, 0usize, 0usize);
    let (mut as_character, mut as_body, mut as_band, mut as_impostor, mut over_cap) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut character_pixels, mut body_pixels) = (0usize, 0usize);
    let mut below = 64u32;
    let scope = rig.impostors.scoped(CROWD_IMPOSTOR_SCOPE);
    for frame in 1..=600 {
        let t = frame as f64 * 0.1;
        for (k, &e) in entities.iter().enumerate() {
            let z = depth(k, t);
            let d = ((lane(k)).powi(2) + z * z).sqrt();
            if crowd_form[k] && d < 5.0 {
                crowd_form[k] = false;
                promotions += 1;
                world.remove::<CrowdFrame>(e).unwrap();
            } else if !crowd_form[k] && d > 6.0 {
                crowd_form[k] = true;
                demotions += 1;
                world.insert(e, crowd_frame()).unwrap();
            }
            if crowd_form[k] {
                phases[k] = (phases[k] + 0.1).fract();
                world
                    .insert(
                        e,
                        CrowdFrame {
                            phase: phases[k],
                            ..crowd_frame()
                        },
                    )
                    .unwrap();
            }
            world
                .insert(
                    e,
                    WorldTransform {
                        position: at(lane(k), 0.0, z),
                        rotation: Quat::IDENTITY,
                    },
                )
                .unwrap();
        }
        let albedo = rig.ecs_capture(&world, &view, DebugView::Albedo);
        let ids = rig.ecs_capture(&world, &view, DebugView::InstanceIds);
        below += 8;
        let (characters, members) = rig.live(below);
        assert_eq!(characters.len() + members.len(), 32, "frame {frame}");
        // Each live form, by its lane, and the id colour of its slot.
        let mut slots: Vec<([f32; 3], usize)> = Vec::new();
        let lane_of = |rig: &Rig, instance: InstanceId| {
            let (p, _, _) = rig.r.scene().pose(instance).unwrap();
            ((p.0.x / 0.5) + 15.5).round() as usize
        };
        for id in &characters {
            let instance = rig.characters.instance(*id).unwrap();
            let k = lane_of(&rig, instance);
            as_character += 1;
            if !rig.wears(instance, looks[k]) {
                pops += 1;
            }
            let slot = rig.r.scene().slot(instance).unwrap();
            slots.push((id_bytes(slot + 1), k));
        }
        for id in &members {
            let instance = rig.crowds.instance(*id).unwrap();
            let k = lane_of(&rig, instance);
            if !rig.wears(instance, looks[k]) || rig.crowds.variant(*id) != Some(looks[k].variant) {
                pops += 1;
            }
            match rig.crowds.form(*id) {
                Some(CrowdForm::Impostor) => {
                    let share = rig.crowds.band_share(*id).unwrap();
                    if share > 0 {
                        as_band += 1;
                    } else {
                        as_impostor += 1;
                    }
                    let key = rig.crowds.impostor_group(*id).unwrap();
                    if key >> CROWD_GROUP_VARIANT_SHIFT != u64::from(looks[k].variant) + 1
                        || scope.tint(key) != Some(rig.colour(looks[k]))
                    {
                        pops += 1;
                    }
                }
                _ => as_body += 1,
            }
            let slot = rig.r.scene().slot(instance).unwrap();
            slots.push((id_bytes(slot + 1), k));
        }
        over_cap += rig.crowds.impostor_stats().over_cap as usize;
        let covered_now = covered(&albedo, &background);
        for (p, c) in covered_now.iter().enumerate() {
            let px = &ids[p * 4..p * 4 + 4];
            if px[..3] == [0, 0, 0] {
                continue;
            }
            let Some(&(_, k)) = slots
                .iter()
                .filter(|(colour, _)| diff(px, *colour) <= 3.0)
                .min_by(|a, b| diff(px, a.0).total_cmp(&diff(px, b.0)))
            else {
                pops += 1;
                continue;
            };
            let _ = c;
            let want = look_bytes(rig.colour(looks[k]));
            if diff(&albedo[p * 4..p * 4 + 4], want) > 2.0 {
                pops += 1;
            }
            if crowd_form[k] {
                body_pixels += 1;
            } else {
                character_pixels += 1;
            }
        }
    }
    println!(
        "600 frames in {:.1} s: {promotions} promotions, {demotions} demotions; pedestrian-frames as characters {as_character}, bodies {as_body}, fading {as_band}, impostors {as_impostor} ({over_cap} over the cap); pixels checked: characters {character_pixels}, bodies {body_pixels}; identity pops {pops}",
        started.elapsed().as_secs_f32()
    );
    assert_eq!(pops, 0);
    assert!(promotions >= 20 && demotions >= 20);
    assert!(as_character >= 1_000 && as_body >= 1_000 && as_band >= 50 && as_impostor >= 1_000);
    assert!(over_cap > 0);
    assert!(character_pixels >= 5_000 && body_pixels >= 5_000);
}
