//! Characters from ECS components (CHAR-01): the same pixels as the handle's, and the
//! `r.char.debug_view` setting. Each test returns early when there is no adapter.

use euc_char_render::{
    CharacterDesc, CharacterFeature, CharacterMeshId, CharacterPose, Characters, SkinProfile,
    SkinnedCharacter,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{DebugView, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

/// A renderer with the character feature, one skinned cube mesh and one material.
fn setup() -> Option<(Renderer, Characters, CharacterMeshId, MaterialId)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    r.add_feature(Box::new(feature)).expect("feature");
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.5, 0.4]).standard_material());
    Some((r, characters, mesh, material))
}

fn frame(r: &mut Renderer) -> Vec<u8> {
    r.render_and_capture(&[camera()], ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap()
}

/// Joint 0 moved `x` metres right.
fn rows(x: f32) -> Vec<[f32; 12]> {
    vec![[1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]]
}

fn turned() -> Quat {
    Quat::from_axis_angle(Vec3::Y, 0.6)
}

#[test]
fn ecs_character_draws_like_handle_character() {
    let Some((mut by_handle, characters, mesh, material)) = setup() else {
        return;
    };
    let (mut by_ecs, ecs_characters, ecs_mesh, ecs_material) = setup().unwrap();
    assert_eq!((mesh, material), (ecs_mesh, ecs_material));
    by_handle.set_debug_view(DebugView::Albedo);
    by_ecs.set_debug_view(DebugView::Albedo);

    let mut desc = CharacterDesc::new(mesh, material, at(-0.3, 0.1, 0.0));
    desc.rotation = turned();
    let id = characters.spawn(by_handle.scene_mut(), desc).unwrap();
    characters
        .set_pose_rows(by_handle.scene_mut(), id, &rows(0.4))
        .unwrap();

    let mut world = World::new(WorldDesc::default());
    let entity: Entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(
            entity,
            WorldTransform {
                position: at(-0.3, 0.1, 0.0),
                rotation: turned(),
            },
        )
        .unwrap();
    world
        .insert(entity, CharacterPose { rows: rows(0.4) })
        .unwrap();
    by_ecs.extract(&world);
    let golden = frame(&mut by_handle);
    assert!(golden.chunks(4).any(|p| p[0] > 0), "the character shows");
    assert_eq!(frame(&mut by_ecs), golden, "first frame");
    assert_eq!(ecs_characters.len(), 1);

    // The entity moves and its pose changes; the handle's character does the same.
    world.get_mut::<CharacterPose>(entity).unwrap().rows = rows(-0.2);
    world.get_mut::<WorldTransform>(entity).unwrap().position = at(0.2, -0.1, 0.0);
    world.get_mut::<SkinnedCharacter>(entity).unwrap().fade = 1.0;
    by_ecs.extract(&world);
    characters
        .set_pose_rows(by_handle.scene_mut(), id, &rows(-0.2))
        .unwrap();
    characters
        .set_transform(
            by_handle.scene_mut(),
            id,
            at(0.2, -0.1, 0.0),
            turned(),
            Vec3::ONE,
        )
        .unwrap();
    characters.set_fade(id, 1.0).unwrap();
    assert_eq!(frame(&mut by_ecs), frame(&mut by_handle), "moved and faded");
    assert_eq!(
        ecs_characters.fade(euc_char_render::CharacterId(0)),
        Some(1.0)
    );

    world.get_mut::<SkinnedCharacter>(entity).unwrap().fade = 0.0;
    characters.set_fade(id, 0.0).unwrap();
    by_ecs.extract(&world);
    let shown = frame(&mut by_ecs);
    assert_eq!(shown, frame(&mut by_handle), "solid again");
    // A frame without an extract keeps the character where the last one put it.
    assert_eq!(frame(&mut by_ecs), shown);

    // Despawning the entity removes the character.
    world.despawn(entity).unwrap();
    by_ecs.extract(&world);
    let empty = frame(&mut by_ecs);
    assert!(ecs_characters.is_empty());
    assert!(by_ecs.scene().is_empty());
    assert!(empty.chunks(4).all(|p| p[0] == 0));
    assert_eq!(by_ecs.device().take_validation_errors(), Vec::new());
}

#[test]
fn debug_view_setting_tints_and_restores() {
    let Some((mut r, characters, mesh, material)) = setup() else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = characters
        .spawn(
            r.scene_mut(),
            CharacterDesc::new(mesh, material, WorldPos::ORIGIN),
        )
        .unwrap();
    let centre = |image: &[u8]| {
        let i = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
        [image[i], image[i + 1], image[i + 2]]
    };
    let plain = centre(&frame(&mut r));
    assert!(plain[0] > plain[2], "the albedo is warm: {plain:?}");

    // Applying settings resets `r.debug_view` to its default, so it is looked up too.
    let set = |r: &mut Renderer, value: &str| {
        let value = value.to_string();
        r.apply_settings(&|key| match key {
            "r.char.debug_view" => Some(SettingValue::Text(value.clone())),
            "r.debug_view" => Some(SettingValue::Text("albedo".into())),
            _ => None,
        })
    };
    assert!(set(&mut r, "lod").contains(&"r.char.debug_view".to_string()));
    let lod = centre(&frame(&mut r));
    assert!(
        lod[1] > lod[0] + 40 && lod[1] > lod[2] + 40,
        "LOD 0 is green: {lod:?}"
    );
    set(&mut r, "profile");
    let profile = centre(&frame(&mut r));
    assert_ne!(profile, lod);

    set(&mut r, "off");
    assert_eq!(
        centre(&frame(&mut r)),
        plain,
        "the character's own look is back"
    );
    let instance = characters.instance(id).unwrap();
    assert_eq!(r.scene().overrides(instance), Some(Default::default()));
    // An unknown value is refused and changes nothing.
    assert!(!set(&mut r, "sparkles").contains(&"r.char.debug_view".to_string()));
    assert_eq!(centre(&frame(&mut r)), plain);
}

/// REND-28. A tracked character that snaps (a teleport, a respawn) is drawn with no motion on
/// the first frame that draws it there, and with normal motion again after; a snap that two
/// ticks in one frame record over before anything draws it still counts.
#[test]
fn a_snapped_character_has_no_motion_on_its_first_frame() {
    use euc_physics::{publish_tick_alpha, PreviousTransform, TickRecorder};
    let Some((mut r, characters, mesh, material)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let mut world = World::new(WorldDesc::default());
    let pawn = world.spawn();
    world
        .insert(pawn, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(pawn, WorldTransform::at(at(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .insert(pawn, CharacterPose { rows: rows(0.0) })
        .unwrap();
    assert!(PreviousTransform::track(&mut world, pawn));
    let mut recorder = TickRecorder::new();
    let mut move_to = |world: &mut World, x: f64, snap: bool| {
        recorder.record(world);
        world.get_mut::<WorldTransform>(pawn).unwrap().position = at(x, 0.0, 0.0);
        // A respawn resets the pose as well.
        world.get_mut::<CharacterPose>(pawn).unwrap().rows = rows(if snap { 0.3 } else { 0.0 });
        if snap {
            PreviousTransform::snap(world, pawn);
        }
    };
    // Where the GPU draws the character this frame and where it was last frame, in x.
    let draw = |r: &mut Renderer, world: &mut World, alpha: f32| {
        publish_tick_alpha(world, alpha, 1, 1);
        r.extract(world);
        frame(r);
        let gpu = r.scene_mut().read_instances(&device).unwrap()[0];
        (gpu.transform[3], gpu.previous[3])
    };
    draw(&mut r, &mut world, 1.0);
    // A tick moves it a metre: drawn halfway, with motion.
    move_to(&mut world, 1.0, false);
    assert_eq!(draw(&mut r, &mut world, 0.5), (0.5, 0.0));
    // Across the map: no motion on the frame that draws it there, none on the next.
    move_to(&mut world, 300.0, true);
    assert_eq!(draw(&mut r, &mut world, 0.25), (300.0, 300.0));
    assert_eq!(draw(&mut r, &mut world, 0.75), (300.0, 300.0));
    // The next tick moves on from there with motion.
    move_to(&mut world, 302.0, false);
    assert_eq!(draw(&mut r, &mut world, 0.5), (301.0, 300.0));
    // Two ticks in one frame: the snap's flag is cleared by the second record.
    move_to(&mut world, -300.0, true);
    move_to(&mut world, -298.0, false);
    assert!(!world.get::<PreviousTransform>(pawn).unwrap().teleport);
    assert_eq!(draw(&mut r, &mut world, 0.5), (-299.0, -299.0));
    assert_eq!(draw(&mut r, &mut world, 0.75), (-298.5, -299.0));
    assert_eq!(characters.len(), 1);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// A crowd mesh, the one-joint cube, on an atlas: clip key 5, four frames, joint 0 moved 0.1 m right a
/// frame (CHAR-07).
fn crowd_rig(r: &mut Renderer, crowds: &euc_char_render::Crowds) -> euc_char_render::CrowdMeshId {
    let device = r.device().clone();
    let mut atlas = euc_char_render::AnimTexture::new(1, 30.0).unwrap();
    let frames: Vec<[f32; 12]> = (0..4).map(|f| rows(0.1 * f as f32)[0]).collect();
    atlas.add_clip(5, 4.0 / 30.0, 4, &frames).unwrap();
    let atlas = crowds.add_atlas(&device, atlas).unwrap();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    crowds
        .add_mesh(&device, r.scene_mut(), &cube, atlas)
        .unwrap()
}

/// [`setup`] with the feature's crowd handle and a crowd mesh ([`crowd_rig`]).
#[allow(clippy::type_complexity)]
fn crowd_setup() -> Option<(
    Renderer,
    Characters,
    euc_char_render::Crowds,
    euc_char_render::CrowdMeshId,
    CharacterMeshId,
    MaterialId,
)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    r.add_feature(Box::new(feature)).expect("feature");
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.5, 0.4]).standard_material());
    let crowd_mesh = crowd_rig(&mut r, &crowds);
    Some((r, characters, crowds, crowd_mesh, mesh, material))
}

#[test]
fn ecs_crowd_members_follow_their_entities() {
    use euc_char_render::{CrowdCharacter, CrowdClip, CrowdDesc, CrowdFrame};
    use euc_physics::PreviousTransform;
    let Some((mut by_handle, _, crowds, mesh, _, material)) = crowd_setup() else {
        return;
    };
    let (mut by_ecs, _, ecs_crowds, ecs_mesh, _, ecs_material) = crowd_setup().unwrap();
    assert_eq!((mesh, material), (ecs_mesh, ecs_material));
    by_handle.set_debug_view(DebugView::Albedo);
    by_ecs.set_debug_view(DebugView::Albedo);
    let facing = 0.4f32;
    let turn = |q: Quat| q * Quat::from_axis_angle(Vec3::Y, facing);

    let mut desc = CrowdDesc::new(mesh, material, at(-0.3, 0.1, 0.0));
    desc.rotation = turn(turned());
    let id = crowds.spawn(by_handle.scene_mut(), desc).unwrap();
    crowds.set_frame(id, Some(CrowdClip(0)), 0.5).unwrap();

    let mut world = World::new(WorldDesc::default());
    let entity: Entity = world.spawn();
    world
        .insert(entity, CrowdCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(
            entity,
            WorldTransform {
                position: at(-0.3, 0.1, 0.0),
                rotation: turned(),
            },
        )
        .unwrap();
    let frame_of = |phase: f32| CrowdFrame {
        clip_key: 5,
        phase,
        facing,
    };
    world.insert(entity, frame_of(0.5)).unwrap();
    by_ecs.extract(&world);
    let golden = frame(&mut by_handle);
    assert!(golden.chunks(4).any(|p| p[0] > 0), "the body shows");
    assert_eq!(frame(&mut by_ecs), golden, "first frame");
    assert_eq!(ecs_crowds.len(), 1);

    // The phase and the place change; the handle's member does the same.
    *world.get_mut::<CrowdFrame>(entity).unwrap() = frame_of(0.75);
    world.get_mut::<WorldTransform>(entity).unwrap().position = at(0.2, -0.1, 0.0);
    by_ecs.extract(&world);
    crowds.set_frame(id, Some(CrowdClip(0)), 0.75).unwrap();
    crowds
        .set_transform(
            by_handle.scene_mut(),
            id,
            at(0.2, -0.1, 0.0),
            turn(turned()),
            Vec3::ONE,
        )
        .unwrap();
    assert_eq!(frame(&mut by_ecs), frame(&mut by_handle), "moved");

    // A snap draws with no motion: the instance's last place is this frame's.
    let device = by_ecs.device().clone();
    assert!(PreviousTransform::track(&mut world, entity));
    world.get_mut::<WorldTransform>(entity).unwrap().position = at(40.0, 0.0, 0.0);
    PreviousTransform::snap(&mut world, entity);
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    let gpu = by_ecs.scene_mut().read_instances(&device).unwrap()[0];
    assert_eq!(gpu.transform, gpu.previous, "a snap has no motion");

    // Without its frame, or without the entity, there is no member.
    world.remove::<CrowdFrame>(entity).unwrap();
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert!(ecs_crowds.is_empty());
    world.insert(entity, frame_of(0.1)).unwrap();
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert_eq!(ecs_crowds.len(), 1);
    world.despawn(entity).unwrap();
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert!(ecs_crowds.is_empty());
    assert!(by_ecs.scene().is_empty());
    assert_eq!(by_ecs.device().take_validation_errors(), Vec::new());
}

#[test]
fn an_entity_draws_as_a_crowd_member_or_a_character_never_both() {
    use euc_char_render::{CrowdCharacter, CrowdFrame};
    let Some((mut r, characters, crowds, mesh, character_mesh, material)) = crowd_setup() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(character_mesh, material))
        .unwrap();
    world
        .insert(entity, CrowdCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let crowd_frame = CrowdFrame {
        clip_key: 5,
        phase: 0.2,
        facing: 0.0,
    };
    for k in 0..7 {
        let as_crowd = k % 2 == 1;
        if as_crowd {
            world.insert(entity, crowd_frame).unwrap();
        } else if world.get::<CrowdFrame>(entity).is_some() {
            world.remove::<CrowdFrame>(entity).unwrap();
        }
        r.extract(&world);
        frame(&mut r);
        assert_eq!(crowds.len(), usize::from(as_crowd), "frame {k}");
        assert_eq!(characters.len(), usize::from(!as_crowd), "frame {k}");
        assert_eq!(crowds.len() + characters.len(), 1);
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// The one-joint cube's impostor, baked from its crowd pose at `phase` (CHAR-08).
fn cube_impostor(phase: f32) -> euc_geometry_format::impostor::Impostor {
    use euc_geometry_build::impostor::{
        bake_impostor, BakeMaterial, BakeMesh, BakeSection, ImpostorSettings,
    };
    let mut atlas = euc_char_render::AnimTexture::new(1, 30.0).unwrap();
    let frames: Vec<[f32; 12]> = (0..4).map(|f| rows(0.1 * f as f32)[0]).collect();
    atlas.add_clip(5, 4.0 / 30.0, 4, &frames).unwrap();
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let posed = euc_char_render::crowd_posed_mesh(&cube, &atlas, atlas.clip(5), phase).unwrap();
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
    let material = BakeMaterial {
        base_color: [0.6, 0.5, 0.4, 1.0],
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        frames: 8,
        atlas_px: 512,
        ..ImpostorSettings::default()
    };
    bake_impostor(&mesh, &[material], &settings).unwrap().0
}

#[test]
fn ecs_crowd_members_take_impostor_form_past_the_distance() {
    use euc_char_render::{CrowdCharacter, CrowdClip, CrowdDesc, CrowdForm, CrowdFrame};
    use euc_geometry::{ImpostorFeature, Impostors};
    // Two renderers, one driven by the handle and one by ECS, each with geometry's impostor
    // feature on its own table and the impostor column moved to 3 m, so the camera's 4 m is past
    // it and a member drawn at 2 m is inside.
    let Some((mut by_handle, handle_chars, crowds, mesh, _, material)) = crowd_setup() else {
        return;
    };
    let (mut by_ecs, ecs_chars, ecs_crowds, ecs_mesh, _, _) = crowd_setup().unwrap();
    for (r, characters, crowds, mesh) in [
        (&mut by_handle, &handle_chars, &crowds, mesh),
        (&mut by_ecs, &ecs_chars, &ecs_crowds, ecs_mesh),
    ] {
        let impostors = Impostors::new();
        r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
            .expect("impostor feature");
        let id = impostors.register(cube_impostor(0.5)).unwrap();
        crowds.use_impostors(impostors.clone());
        crowds.set_impostor(mesh, Some(id)).unwrap();
        let mut chain = characters.lod_chain();
        chain.distances_m = [1.0, 2.0, 3.0];
        characters.set_lod_chain(chain);
        r.set_debug_view(DebugView::Albedo);
    }
    let facing = 0.4f32;
    let turn = |q: Quat| q * Quat::from_axis_angle(Vec3::Y, facing);

    let mut desc = CrowdDesc::new(mesh, material, WorldPos::ORIGIN);
    desc.rotation = turn(turned());
    let id = crowds.spawn(by_handle.scene_mut(), desc).unwrap();
    crowds.set_frame(id, Some(CrowdClip(0)), 0.5).unwrap();

    let mut world = World::new(WorldDesc::default());
    let entity: Entity = world.spawn();
    world
        .insert(entity, CrowdCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(
            entity,
            WorldTransform {
                position: WorldPos::ORIGIN,
                rotation: turned(),
            },
        )
        .unwrap();
    world
        .insert(
            entity,
            CrowdFrame {
                clip_key: 5,
                phase: 0.5,
                facing,
            },
        )
        .unwrap();
    // The first frame keeps the view the next one decides the form from.
    frame(&mut by_handle);
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    let golden = frame(&mut by_handle);
    assert_eq!(crowds.form(id), Some(CrowdForm::Impostor));
    let members = ecs_crowds.impostor_members(ecs_mesh);
    assert_eq!(members.len(), 1, "the entity's member is an impostor");
    assert!(golden.chunks(4).any(|p| p[0] > 0), "the impostor shows");
    by_ecs.extract(&world);
    assert_eq!(
        frame(&mut by_ecs),
        golden,
        "a placement at the drawn transform, turned by the facing"
    );

    // Moved inside the impostor distance, it is a body again.
    world.get_mut::<WorldTransform>(entity).unwrap().position = at(0.0, 0.0, 2.5);
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert!(ecs_crowds.impostor_members(ecs_mesh).is_empty());
    assert_eq!(ecs_crowds.form(members[0]), Some(CrowdForm::Body));

    // Back out, then gone: the placement goes on the next frame.
    world.get_mut::<WorldTransform>(entity).unwrap().position = WorldPos::ORIGIN;
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert_eq!(ecs_crowds.impostor_members(ecs_mesh).len(), 1);
    world.despawn(entity).unwrap();
    by_ecs.extract(&world);
    frame(&mut by_ecs);
    assert!(ecs_crowds.is_empty());
    assert!(ecs_crowds.impostor_members(ecs_mesh).is_empty());
    assert_eq!(by_ecs.device().take_validation_errors(), Vec::new());
}

#[test]
fn an_ecs_crowd_members_fade_flags_follow_its_component() {
    use euc_char_render::{CrowdCharacter, CrowdFrame, CrowdId};
    use euc_renderer::{
        FLAG_HIDDEN, FLAG_MOVES, FLAG_NEAR_FADE, FLAG_SIGHT_FADE, FLAG_USER_0, FLAG_USER_1,
        FLAG_USER_2,
    };
    let Some((mut r, _, crowds, mesh, _, material)) = crowd_setup() else {
        return;
    };
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    let mut body = CrowdCharacter::new(mesh, material);
    body.fade_flags = FLAG_NEAR_FADE;
    world.insert(entity, body).unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let still = CrowdFrame {
        clip_key: 5,
        phase: 0.0,
        facing: 0.0,
    };
    world.insert(entity, still).unwrap();
    // As spawned, changed, then turned off.
    for flags in [FLAG_NEAR_FADE, FLAG_SIGHT_FADE, 0] {
        world.get_mut::<CrowdCharacter>(entity).unwrap().fade_flags = flags;
        r.extract(&world);
        frame(&mut r);
        let instance = (0..2)
            .find_map(|k| crowds.instance(CrowdId(k)))
            .expect("the member");
        assert_eq!(
            r.scene().flags(instance),
            Some(FLAG_HIDDEN | FLAG_MOVES | flags)
        );
    }
    // The game's own flags go the same way (REND-69), on every part.
    for flags in [FLAG_USER_2, FLAG_USER_0 | FLAG_USER_1, 0] {
        world.get_mut::<CrowdCharacter>(entity).unwrap().user_flags = flags | 1;
        r.extract(&world);
        frame(&mut r);
        let instance = (0..2)
            .find_map(|k| crowds.instance(CrowdId(k)))
            .expect("the member");
        for part in r.scene().model_parts(instance) {
            assert_eq!(
                r.scene().flags(part),
                Some(FLAG_HIDDEN | FLAG_MOVES | flags)
            );
        }
    }
}
