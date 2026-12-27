//! A look for each part of an entity's character (CHAR-47, [`CharacterParts`]) on whatever
//! adapter is present (lavapipe here): the same G-buffer as a character dressed through the
//! handle. Each test returns early when there is no adapter. A garment's look is in
//! `tests/cloth.rs`.

use euc_char_render::{
    AnimTexture, CharacterDesc, CharacterFeature, CharacterId, CharacterMeshId, CharacterParts,
    Characters, ClothSheen, CrowdCharacter, CrowdMeshId, CrowdVariant, CrowdVariantTable, Crowds,
    PartCoverage, PartLook, PartMaps, SkinnedCharacter,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_lighting::{LightingFeature, LightingHandle};
use euc_math::{DVec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::{
    FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
    GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

const SIZE: u32 = 96;
const GBUFFER: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
];
/// The character's own material, then the ones looks name.
const COLOURS: [[f32; 3]; 3] = [[0.4, 0.4, 0.4], [0.8, 0.05, 0.05], [0.05, 0.1, 0.8]];
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// Three squares side by side facing +Z, one part each, on joint 0.
fn three_parts() -> MeshData {
    let mut mesh = MeshData::default();
    for x in [-0.7f32, 0.0, 0.7] {
        let base = mesh.positions.len() as u32;
        let first = mesh.indices.len() as u32;
        for (u, v) in [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
            mesh.positions
                .push([x + (u - 0.5) * 0.6, (0.5 - v) * 0.6, 0.0]);
            mesh.normals.push([0.0, 0.0, 1.0]);
            mesh.uvs.push([u, v]);
            mesh.joints.push([0; 4]);
            mesh.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        mesh.submeshes.push(first..mesh.indices.len() as u32);
    }
    mesh
}

struct Rig {
    r: Renderer,
    characters: Characters,
    crowds: Crowds,
    lighting: LightingHandle,
    mesh: CharacterMeshId,
    materials: [MaterialId; 3],
    checker: Texture,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let (characters, crowds) = (feature.characters(), feature.crowds());
        r.add_feature(Box::new(feature)).expect("characters");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&GBUFFER);
        let mesh = characters
            .add_mesh(&device, r.scene_mut(), &three_parts())
            .unwrap();
        let materials = COLOURS.map(|c| {
            r.scene_mut().add_material(MaterialParams {
                base_color: [c[0], c[1], c[2], 1.0],
                ..MaterialParams::default()
            })
        });
        // Two texels a side: white and opaque, and grey with no alpha.
        let (a, b) = ([255u8; 4], [90u8, 90, 90, 0]);
        let checker = device
            .create_texture_with_levels(
                &TextureDesc::d2(
                    "test.checker",
                    2,
                    2,
                    Format::Rgba8UnormSrgb,
                    TextureUsage::SAMPLED,
                ),
                &[&[a, b, b, a].concat()],
            )
            .unwrap();
        Some(Self {
            r,
            characters,
            crowds,
            lighting,
            mesh,
            materials,
            checker,
        })
    }

    /// Every G-buffer target after a frame.
    fn shoot(&mut self) -> Vec<Vec<u8>> {
        let view = View::perspective(
            ViewId(0),
            WorldPos(DVec3::new(0.0, 0.0, 3.0)),
            0.8,
            SIZE,
            SIZE,
        )
        .looking_at(WorldPos::ORIGIN);
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
        let device = self.r.device();
        assert_eq!(device.take_validation_errors(), Vec::new());
        GBUFFER
            .iter()
            .map(|name| {
                let image = self.lighting.read_capture(device, view.id, name);
                image.unwrap_or_else(|e| panic!("{name}: {e}")).bytes
            })
            .collect()
    }

    fn shoot_world(&mut self, world: &World) -> Vec<Vec<u8>> {
        self.r.extract(world);
        self.shoot()
    }

    /// The looks the tests dress a character in: its own material with a sheen, red with a
    /// colour map, and blue cut by the checker's alpha.
    fn looks(&self) -> Vec<PartLook> {
        vec![
            PartLook {
                sheen: Some(ClothSheen {
                    amount: 0.5,
                    roughness: 0.7,
                }),
                ..PartLook::default()
            },
            PartLook {
                material: Some(self.materials[1]),
                maps: PartMaps::base_color(self.checker),
                ..PartLook::default()
            },
            PartLook {
                material: Some(self.materials[2]),
                coverage: Some(PartCoverage::cut(self.checker, 0.5)),
                ..PartLook::default()
            },
        ]
    }

    /// The character `looks` make, through the handle; `material` is its own.
    fn dressed(&mut self, material: MaterialId, looks: &[PartLook]) -> CharacterId {
        let materials: Vec<MaterialId> = (0..3)
            .map(|k| looks.get(k).and_then(|l| l.material).unwrap_or(material))
            .collect();
        let desc = CharacterDesc::new(self.mesh, material, WorldPos::ORIGIN);
        let c = &self.characters;
        let id = c.spawn_parts(self.r.scene_mut(), desc, &materials).unwrap();
        for (k, look) in looks.iter().enumerate() {
            let k = k as u32;
            c.set_part_maps(id, k, Some(look.maps)).unwrap();
            c.set_part_coverage(id, k, look.coverage).unwrap();
            c.set_part_sheen(id, k, look.sheen).unwrap();
        }
        id
    }

    /// The frame of the character `looks` make, in a scene of its own.
    fn expected(material: usize, looks: impl Fn(&Rig) -> Vec<PartLook>) -> Vec<Vec<u8>> {
        let mut rig = Self::new().unwrap();
        let looks = looks(&rig);
        rig.dressed(rig.materials[material], &looks);
        // Twice, so that nothing spawned on the frame that is read.
        rig.shoot();
        rig.shoot()
    }

    fn entity(&self, world: &mut World) -> Entity {
        let e = world.spawn();
        let character = SkinnedCharacter::new(self.mesh, self.materials[0]);
        world.insert(e, character).unwrap();
        world
            .insert(e, WorldTransform::at(WorldPos::ORIGIN))
            .unwrap();
        e
    }
}

fn world() -> World {
    World::new(WorldDesc::default())
}

/// Compares every target, naming the first that differs.
fn same(got: &[Vec<u8>], want: &[Vec<u8>], what: &str) {
    for ((g, w), name) in got.iter().zip(want).zip(GBUFFER) {
        assert!(g == w, "{what}: {name} differs");
    }
}

fn dress(world: &mut World, e: Entity, looks: Vec<PartLook>) {
    world.insert(e, CharacterParts::new(looks)).unwrap();
}

#[test]
fn an_entitys_parts_draw_like_the_handles() {
    let Some(mut rig) = Rig::new() else { return };
    let mut world = world();
    let e = rig.entity(&mut world);
    dress(&mut world, e, rig.looks());
    let first = rig.shoot_world(&world);
    let want = Rig::expected(0, Rig::looks);
    let plain = Rig::expected(0, |_| Vec::new());
    assert!(want[0] != plain[0] && want[2] != plain[2]);
    same(&first, &want, "the first frame");
    same(&rig.shoot_world(&world), &want, "the next frame");
    // Equal looks in a list of their own change nothing.
    dress(&mut world, e, rig.looks());
    let revision = rig.r.scene().material_revision();
    same(&rig.shoot_world(&world), &want, "an equal list");
    assert_eq!(rig.r.scene().material_revision(), revision);
}

#[test]
fn a_change_and_a_removal_reach_the_frame() {
    let Some(mut rig) = Rig::new() else { return };
    let mut world = world();
    let e = rig.entity(&mut world);
    dress(&mut world, e, rig.looks());
    rig.shoot_world(&world);
    // Part 0 turns blue and the others lose what they had.
    let blue = |rig: &Rig| {
        vec![PartLook {
            material: Some(rig.materials[2]),
            ..PartLook::default()
        }]
    };
    dress(&mut world, e, blue(&rig));
    same(
        &rig.shoot_world(&world),
        &Rig::expected(0, blue),
        "shortened",
    );
    // The character's own material changes under the looks.
    dress(&mut world, e, rig.looks());
    rig.shoot_world(&world);
    let own = rig.materials[1];
    world.get_mut::<SkinnedCharacter>(e).unwrap().material = own;
    same(
        &rig.shoot_world(&world),
        &Rig::expected(1, Rig::looks),
        "its own material",
    );
    let _ = world.remove::<CharacterParts>(e);
    let plain = |_: &Rig| Vec::new();
    same(
        &rig.shoot_world(&world),
        &Rig::expected(1, plain),
        "removed",
    );
    // The parts it left behind follow the character's material.
    let own = rig.materials[2];
    world.get_mut::<SkinnedCharacter>(e).unwrap().material = own;
    same(
        &rig.shoot_world(&world),
        &Rig::expected(2, plain),
        "removed, then another material",
    );
    assert_eq!(rig.characters.len(), 1, "never respawned");
}

/// A crowd mesh of the same three parts with one outfit: all red, untinted.
fn crowd_mesh(rig: &mut Rig) -> CrowdMeshId {
    let device = rig.r.device().clone();
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    atlas.add_clip(5, 1.0 / 30.0, 1, &[IDENTITY]).unwrap();
    let atlas = rig.crowds.add_atlas(&device, atlas).unwrap();
    let mesh = rig
        .crowds
        .add_mesh(&device, rig.r.scene_mut(), &three_parts(), atlas)
        .unwrap();
    let table = CrowdVariantTable {
        version: 1,
        outfits: vec!["red".into()],
        variants: vec![CrowdVariant {
            outfit: 0,
            tint: (1.0, 1.0, 1.0),
        }],
    };
    let red = vec![vec![rig.materials[1]; 3]];
    let id = rig
        .crowds
        .add_part_variants(rig.r.scene(), &table, &red)
        .unwrap();
    rig.crowds
        .set_variants(rig.r.scene_mut(), mesh, Some(id))
        .unwrap();
    mesh
}

#[test]
fn a_crowd_look_wins_and_gives_way() {
    let Some(mut rig) = Rig::new() else { return };
    let mesh = crowd_mesh(&mut rig);
    let mut world = world();
    let e = rig.entity(&mut world);
    let seeded = CrowdCharacter {
        seed: Some(3),
        ..CrowdCharacter::new(mesh, rig.materials[0])
    };
    let red = Rig::expected(1, |_| Vec::new());
    let own = Rig::expected(0, Rig::looks);
    // Both from the start, then the look goes, comes back over the parts, and goes again.
    world.insert(e, seeded).unwrap();
    dress(&mut world, e, rig.looks());
    same(&rig.shoot_world(&world), &red, "a crowd look at spawn");
    for round in 0..2 {
        let _ = world.remove::<CrowdCharacter>(e);
        same(
            &rig.shoot_world(&world),
            &own,
            &format!("gone, round {round}"),
        );
        world.insert(e, seeded).unwrap();
        same(
            &rig.shoot_world(&world),
            &red,
            &format!("back, round {round}"),
        );
    }
    // A pedestrian without a seed wears no look, so its own parts show.
    world
        .insert(
            e,
            CrowdCharacter {
                seed: None,
                ..seeded
            },
        )
        .unwrap();
    same(&rig.shoot_world(&world), &own, "no seed");
}

#[test]
fn short_long_and_bad_lists_do_no_harm() {
    let Some(mut rig) = Rig::new() else { return };
    let mut world = world();
    let e = rig.entity(&mut world);
    dress(&mut world, e, Vec::new());
    let plain = Rig::expected(0, |_| Vec::new());
    same(&rig.shoot_world(&world), &plain, "an empty list");
    let mut long = rig.looks();
    long.extend(rig.looks());
    dress(&mut world, e, long);
    let want = Rig::expected(0, Rig::looks);
    same(&rig.shoot_world(&world), &want, "a list past the parts");
    // Over good looks: what is not valid is as if it were not given.
    let mut bad = rig.looks();
    bad[0].material = Some(MaterialId(9999));
    bad[0].sheen = Some(ClothSheen {
        amount: 2.0,
        roughness: 0.7,
    });
    bad[2].coverage = Some(PartCoverage::cut(rig.checker, f32::NAN));
    dress(&mut world, e, bad);
    let good = |rig: &Rig| {
        let mut looks = rig.looks();
        looks[0].sheen = None;
        looks[2].coverage = None;
        looks
    };
    same(&rig.shoot_world(&world), &Rig::expected(0, good), "bad");
}

#[test]
fn a_character_without_the_component_is_untouched() {
    let Some(mut rig) = Rig::new() else { return };
    let mut world = world();
    let e = rig.entity(&mut world);
    let got = rig.shoot_world(&world);
    let mut handle = Rig::new().unwrap();
    let desc = CharacterDesc::new(handle.mesh, handle.materials[0], WorldPos::ORIGIN);
    let id = handle.characters.spawn(handle.r.scene_mut(), desc).unwrap();
    same(&got, &handle.shoot(), "a plain character");
    assert!(handle.characters.part_instances(id).is_empty());
    assert_eq!(rig.r.scene().len(), handle.r.scene().len());
    // Nor does a change of material make instances for its parts.
    world.get_mut::<SkinnedCharacter>(e).unwrap().material = rig.materials[1];
    rig.shoot_world(&world);
    assert_eq!(rig.r.scene().len(), handle.r.scene().len());
}
