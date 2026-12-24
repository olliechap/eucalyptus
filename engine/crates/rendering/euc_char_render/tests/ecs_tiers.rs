//! Population tiers on ECS characters and crowd bodies (CHAR-29): an entity's `CharacterTier`
//! component picks its row of the LOD table, as a character and as a crowd body, and follows it
//! through every promotion and demotion between the two forms. On whatever adapter is present
//! (lavapipe here); each test returns early with none. Generated data only: a cube, an atlas of
//! joint rows, its impostor.

use euc_char_render::{
    AnimTexture, CharacterFeature, CharacterId, CharacterLod, CharacterLodChain, CharacterMeshId,
    CharacterTier, Characters, CrowdCharacter, CrowdForm, CrowdFrame, CrowdId, CrowdMeshId, Crowds,
    SkinProfile, SkinnedCharacter, REFERENCE_FOV_Y_DEG,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_geometry::{ImpostorFeature, Impostors};
use euc_math::{DVec3, Quat, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{FrameInput, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

const TIERS: [CharacterTier; 4] = [
    CharacterTier::Active,
    CharacterTier::Reduced,
    CharacterTier::Minimal,
    CharacterTier::Player,
];
/// One distance in each column of the default table (8, 25 and 80 m edges).
const COLUMNS: [f64; 4] = [4.0, 15.0, 50.0, 120.0];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The table's cell, as the module spec draws it.
fn cell(tier: CharacterTier, column: usize) -> CharacterLod {
    use CharacterLod::*;
    let row = match tier {
        CharacterTier::Active => [Hero, Near, Crowd, Impostor],
        CharacterTier::Reduced => [Near, Crowd, Crowd, Impostor],
        CharacterTier::Minimal => [Impostor; 4],
        CharacterTier::Player => [Hero, Hero, Near, Crowd],
    };
    row[column]
}

/// Looking down -Z from the origin with the table's reference field of view, so screen-size
/// metres are metres.
fn camera() -> View {
    View::perspective(
        ViewId(0),
        WorldPos::ORIGIN,
        REFERENCE_FOV_Y_DEG.to_radians(),
        64,
        64,
    )
    .looking_at(at(0.0, 0.0, -10.0))
}

/// `k` of four across the view at `d` metres down -Z.
fn place(k: usize, d: f64) -> WorldPos {
    at((k as f64 - 1.5) * 0.15 * d, 0.0, -d)
}

fn cube() -> MeshData {
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    cube
}

fn rows(x: f32) -> [f32; 12] {
    [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
}

/// Clip key 5: four frames of joint 0 moving right.
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    let frames: Vec<[f32; 12]> = (0..4).map(|f| rows(0.1 * f as f32)).collect();
    atlas.add_clip(5, 4.0 / 30.0, 4, &frames).unwrap();
    atlas
}

/// The cube's impostor, baked from its crowd pose.
fn cube_impostor() -> euc_geometry_format::impostor::Impostor {
    use euc_geometry_build::impostor::{
        bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
    };
    let atlas = atlas();
    let posed = euc_char_render::crowd_posed_mesh(&cube(), &atlas, atlas.clip(5), 0.5).unwrap();
    let sections = [BakeSection {
        first_index: 0,
        index_count: posed.indices.len() as u32,
        material: 0,
    }];
    let mesh = BakeMesh {
        positions: &posed.positions,
        normals: &posed.normals,
        indices: &posed.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let settings = ImpostorSettings {
        frames: 8,
        atlas_px: 512,
        ..ImpostorSettings::default()
    };
    bake_impostor(&mesh, &[BakeMaterial::default()], &settings)
        .unwrap()
        .0
}

struct Rig {
    r: Renderer,
    characters: Characters,
    crowds: Crowds,
    material: MaterialId,
    char_mesh: CharacterMeshId,
    crowd_mesh: CrowdMeshId,
}

/// The character feature with the cube as a character mesh and as a crowd mesh whose impostor
/// is in geometry's table.
fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    r.add_feature(Box::new(feature)).expect("feature");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .expect("impostor feature");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.5, 0.5, 0.5]).standard_material());
    let char_mesh = characters
        .add_mesh(&device, r.scene_mut(), &cube())
        .unwrap();
    let atlas = crowds.add_atlas(&device, atlas()).unwrap();
    let crowd_mesh = crowds
        .add_mesh(&device, r.scene_mut(), &cube(), atlas)
        .unwrap();
    crowds.use_impostors(impostors.clone());
    let id = impostors.register(cube_impostor()).unwrap();
    crowds.set_impostor(crowd_mesh, Some(id)).unwrap();
    Some(Rig {
        r,
        characters,
        crowds,
        material,
        char_mesh,
        crowd_mesh,
    })
}

const FRAME: CrowdFrame = CrowdFrame {
    clip_key: 5,
    phase: 0.5,
    facing: 0.0,
    fade: None,
};

impl Rig {
    fn frame(&mut self, world: &World) {
        self.r.extract(world);
        self.r
            .render(&FrameInput {
                views: &[camera()],
                time: 0.0,
            })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    /// An entity with a character and, with `crowd`, a crowd body in crowd form.
    fn entity(
        &self,
        world: &mut World,
        position: WorldPos,
        tier: Option<CharacterTier>,
        crowd: bool,
    ) -> Entity {
        let e = world.spawn();
        world
            .insert(e, SkinnedCharacter::new(self.char_mesh, self.material))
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
            world
                .insert(e, CrowdCharacter::new(self.crowd_mesh, self.material))
                .unwrap();
            world.insert(e, FRAME).unwrap();
        }
        if let Some(t) = tier {
            world.insert(e, t).unwrap();
        }
        e
    }

    /// The one live character, when there is one: ids grow by one a spawn.
    fn live_character(&self) -> Option<CharacterId> {
        (0..256)
            .rev()
            .map(CharacterId)
            .find(|id| self.characters.tier(*id).is_some())
    }

    fn live_member(&self) -> Option<CrowdId> {
        (0..256)
            .rev()
            .map(CrowdId)
            .find(|id| self.crowds.tier(*id).is_some())
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
    }
}

#[test]
fn ecs_characters_take_their_tier_row() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    // Ids follow entity order: tier k at column c is id 4c + k, then the untiered one, 16.
    let mut entities = Vec::new();
    for (c, d) in COLUMNS.iter().enumerate() {
        for (k, tier) in TIERS.iter().enumerate() {
            entities.push((
                rig.entity(&mut world, place(k, *d), Some(*tier), false),
                c,
                k,
            ));
        }
    }
    rig.entity(&mut world, at(0.0, 0.5, -4.0), None, false);
    rig.frame(&world);
    let check = |rig: &Rig, shift: usize| {
        for (n, &(_, c, k)) in entities.iter().enumerate() {
            let tier = TIERS[(k + shift) % 4];
            let id = CharacterId(n as u32);
            assert_eq!(
                rig.characters.tier(id),
                Some(tier),
                "{tier:?} at column {c}"
            );
            assert_eq!(
                rig.characters.lod(id),
                Some(cell(tier, c)),
                "{tier:?} at column {c}"
            );
        }
    };
    check(&rig, 0);
    assert_eq!(
        rig.characters.tier(CharacterId(16)),
        Some(CharacterTier::Active)
    );
    assert_eq!(
        rig.characters.lod(CharacterId(16)),
        Some(CharacterLod::Hero)
    );

    // Rotate every tier one row on.
    for shift in 1..4 {
        for &(e, _, k) in &entities {
            *world.get_mut::<CharacterTier>(e).unwrap() = TIERS[(k + shift) % 4];
        }
        rig.frame(&world);
        check(&rig, shift);
    }
    // Back to the first rows, then one component removed: that character is `Active`.
    for &(e, _, k) in &entities {
        *world.get_mut::<CharacterTier>(e).unwrap() = TIERS[k];
    }
    let (minimal_near, _, _) = entities[2];
    world.remove::<CharacterTier>(minimal_near).unwrap();
    rig.frame(&world);
    assert_eq!(
        rig.characters.tier(CharacterId(2)),
        Some(CharacterTier::Active)
    );
    assert_eq!(rig.characters.lod(CharacterId(2)), Some(CharacterLod::Hero));
    world.insert(minimal_near, CharacterTier::Minimal).unwrap();

    // One hero: players first, then the nearest. The player at 4 m keeps it; the player at
    // 15 m and the active ones at 4 m drop to the near LOD.
    rig.characters.set_lod_chain(CharacterLodChain {
        hero_cap: 1,
        ..CharacterLodChain::default()
    });
    rig.frame(&world);
    assert_eq!(rig.characters.lod(CharacterId(3)), Some(CharacterLod::Hero));
    assert_eq!(rig.characters.lod(CharacterId(7)), Some(CharacterLod::Near));
    assert_eq!(rig.characters.lod(CharacterId(0)), Some(CharacterLod::Near));
    assert_eq!(
        rig.characters.lod(CharacterId(16)),
        Some(CharacterLod::Near)
    );
}

#[test]
fn ecs_crowd_bodies_take_their_tier_row() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    let mut members = Vec::new();
    for (c, d) in COLUMNS.iter().enumerate() {
        for (k, tier) in TIERS.iter().enumerate() {
            rig.entity(&mut world, place(k, *d), Some(*tier), true);
            members.push((c, *tier));
        }
    }
    // The first frame keeps the view the next one decides from.
    rig.frame(&world);
    rig.frame(&world);
    for (n, &(c, tier)) in members.iter().enumerate() {
        let id = CrowdId(n as u32);
        assert_eq!(rig.crowds.tier(id), Some(tier));
        let far = cell(tier, c) == CharacterLod::Impostor;
        let want = if far {
            CrowdForm::Impostor
        } else {
            CrowdForm::Body
        };
        assert_eq!(rig.crowds.form(id), Some(want), "{tier:?} at column {c}");
        if tier == CharacterTier::Player {
            assert_eq!(rig.crowds.form(id), Some(CrowdForm::Body));
        }
    }
    assert_eq!(rig.crowds.impostor_stats().impostors, 6);

    // The cap with three members in view: the player keeps its body, the others turn.
    let Some(mut capped) = self::rig() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    capped.entity(&mut world, place(0, 4.0), Some(CharacterTier::Active), true);
    capped.entity(
        &mut world,
        place(1, 15.0),
        Some(CharacterTier::Reduced),
        true,
    );
    capped.entity(
        &mut world,
        place(3, 50.0),
        Some(CharacterTier::Player),
        true,
    );
    capped.set("r.char.lod2_cap", SettingValue::Int(1));
    capped.frame(&world);
    capped.frame(&world);
    assert_eq!(capped.crowds.form(CrowdId(0)), Some(CrowdForm::Impostor));
    assert_eq!(capped.crowds.form(CrowdId(1)), Some(CrowdForm::Impostor));
    assert_eq!(capped.crowds.form(CrowdId(2)), Some(CrowdForm::Body));
    assert_eq!(capped.crowds.impostor_stats().over_cap, 2);
}

/// Toggles `entity`'s crowd form every 3 frames over 24 frames and checks every frame's form
/// and LOD against the table at `column`.
fn follow(rig: &mut Rig, world: &mut World, entity: Entity, tier: CharacterTier, column: usize) {
    for k in 0..24 {
        let as_crowd = (k / 3) % 2 == 0;
        if as_crowd {
            if world.get::<CrowdFrame>(entity).is_none() {
                world.insert(entity, FRAME).unwrap();
            }
        } else if world.get::<CrowdFrame>(entity).is_some() {
            world.remove::<CrowdFrame>(entity).unwrap();
        }
        rig.frame(world);
        if as_crowd {
            assert_eq!(rig.characters.len(), 0, "frame {k}");
            let id = rig.live_member().expect("a member");
            assert_eq!(rig.crowds.tier(id), Some(tier), "frame {k}");
            let want = if cell(tier, column) == CharacterLod::Impostor {
                CrowdForm::Impostor
            } else {
                CrowdForm::Body
            };
            assert_eq!(rig.crowds.form(id), Some(want), "{tier:?}, frame {k}");
        } else {
            assert_eq!(rig.crowds.len(), 0, "frame {k}");
            let id = rig.live_character().expect("a character");
            assert_eq!(rig.characters.tier(id), Some(tier), "frame {k}");
            assert_eq!(
                rig.characters.lod(id),
                Some(cell(tier, column)),
                "{tier:?}, frame {k}"
            );
        }
    }
}

#[test]
fn a_tier_follows_the_pedestrian_through_promotion_and_demotion() {
    for (column, d) in [(1, 15.0), (3, 120.0)] {
        for tier in TIERS {
            let Some(mut rig) = rig() else {
                return;
            };
            let mut world = World::new(WorldDesc::default());
            let e = rig.entity(&mut world, place(1, d), Some(tier), false);
            world
                .insert(e, CrowdCharacter::new(rig.crowd_mesh, rig.material))
                .unwrap();
            rig.frame(&world);
            follow(&mut rig, &mut world, e, tier, column);
        }
    }

    // A tier changed while in crowd form: an impostor on the next frame, and the promotion
    // after it a character at the impostor LOD.
    let Some(mut rig) = rig() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    let e = rig.entity(
        &mut world,
        place(1, 15.0),
        Some(CharacterTier::Active),
        true,
    );
    rig.frame(&world);
    rig.frame(&world);
    let id = rig.live_member().unwrap();
    assert_eq!(rig.crowds.form(id), Some(CrowdForm::Body));
    *world.get_mut::<CharacterTier>(e).unwrap() = CharacterTier::Minimal;
    rig.frame(&world);
    assert_eq!(rig.crowds.form(id), Some(CrowdForm::Impostor));
    world.remove::<CrowdFrame>(e).unwrap();
    rig.frame(&world);
    let character = rig.live_character().unwrap();
    assert_eq!(rig.characters.lod(character), Some(CharacterLod::Impostor));
}
