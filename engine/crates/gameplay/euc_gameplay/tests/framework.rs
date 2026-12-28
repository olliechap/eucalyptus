//! Saves, params, settings, cvars, camera and the input adapter.

use std::sync::Arc;

use euc_ecs::{EntityGuid, World};
use euc_gameplay::camera::{CameraMode, CameraParams, CameraRig, CameraView};
use euc_gameplay::harness::{Script, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_math::{Quat, Vec3};
use euc_physics::{CollisionLayer, LayerMask, WorldTransform};

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

fn harness_with_saves() -> TraversalHarness {
    let (mut h, _) = TraversalHarness::on_course(0, MovementParams::default(), |c| c.gap).unwrap();
    persist(&mut h.world, h.pawn).unwrap();
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    h.world.insert_resource(saves);
    h
}

#[test]
fn save_and_load_round_trip() {
    let mut h = harness_with_saves();
    h.run(&Script::new().hold(90, fwd()));
    Saves::save_now(&h.world, "slot1", SaveKind::Manual).unwrap();
    let saved_at = h.position();
    let saved_move = h.movement().unwrap().clone();
    let saved_point = *h.world.get::<RespawnPoint>(h.pawn).unwrap();
    assert_eq!(saved_point.checkpoint, Some(1));
    h.run(&Script::new().hold(40, fwd().back()));
    assert!(h.position().distance(saved_at) > 1.0);
    Saves::load_now(&mut h.world, "slot1").unwrap();
    assert_eq!(h.position(), saved_at);
    // Everything but the ground body, whose handle belongs to the physics world it came from;
    // the next grounded move finds it again.
    assert!(saved_move.ground_body.is_some());
    let expected = CharacterMovement {
        ground_body: None,
        ..saved_move
    };
    assert_eq!(h.movement().unwrap(), &expected);
    assert_eq!(h.world.get::<RespawnPoint>(h.pawn).unwrap(), &saved_point);
    // It carries on from there.
    h.run(&Script::new().hold(5, fwd()));
    assert!(h.position().0.x > saved_at.0.x);
}

#[test]
fn requests_autosave_and_checkpoint_saves_run_in_the_saves_system() {
    let mut h = harness_with_saves();
    {
        let saves = h.world.resource_mut::<Saves>().unwrap();
        saves.autosave_interval_secs = 1.0;
    }
    // The pawn walks through the checkpoint at x = 5 in about 1.3 s.
    h.run(&Script::new().hold(100, fwd()));
    let ticket = h
        .world
        .resource_mut::<Saves>()
        .unwrap()
        .request_save("manual", SaveKind::Manual);
    h.step(fwd());
    let saves = h.world.resource_mut::<Saves>().unwrap();
    let outcomes = saves.take_outcomes();
    let kinds: Vec<_> = outcomes.iter().map(|o| (o.slot.as_str(), o.kind)).collect();
    assert!(
        kinds.contains(&("autosave", Some(SaveKind::Auto))),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&("checkpoint", Some(SaveKind::Checkpoint))),
        "{kinds:?}"
    );
    let manual = outcomes.iter().find(|o| o.ticket == ticket).unwrap();
    assert_eq!(manual.result, Ok(()));
    let bytes = saves.storage.read("checkpoint").unwrap();
    let game = saves.codec.decode(&bytes).unwrap();
    assert_eq!(game.header.kind, SaveKind::Checkpoint);
    assert_eq!(game.global.pawns[0].respawn.unwrap().checkpoint, Some(1));
    let missing = saves.request_load("nothing_here");
    h.step(fwd());
    let saves = h.world.resource_mut::<Saves>().unwrap();
    let outcome = saves
        .take_outcomes()
        .into_iter()
        .find(|o| o.ticket == missing);
    assert_eq!(
        outcome.unwrap().result,
        Err(SaveError::NotFound("nothing_here".into()))
    );
}

fn sample_game() -> SaveGame {
    SaveGame {
        header: SaveHeader {
            game_version: "1.0".into(),
            timestamp_unix_secs: 1_700_000_000,
            playtime_secs: 12.5,
            kind: SaveKind::Manual,
        },
        global: GlobalSave {
            pawns: vec![PawnSave {
                riding: None,
                items: None,
                carried: None,
                guid: EntityGuid(3),
                transform: WorldTransform::at(harness::wp(1.0, 2.0, 3.0)),
                movement: None,
                respawn: None,
            }],
            minter: None,
            tombstones: vec![EntityGuid(9)],
        },
        subsystems: vec![SubsystemBlob {
            key: "narrative".into(),
            version: 2,
            data: vec![1, 2, 3],
        }],
        cells: Vec::new(),
    }
}

#[test]
fn damaged_and_newer_files_are_refused() {
    let codec = SaveCodec::default();
    let bytes = codec.encode(&sample_game()).unwrap();
    assert_eq!(codec.decode(&bytes).unwrap(), sample_game());

    let mut flipped = bytes.clone();
    flipped[30] ^= 0x10;
    assert_eq!(codec.decode(&flipped), Err(SaveError::ChecksumMismatch));
    let mut bad_hash = bytes.clone();
    let last = bad_hash.len() - 1;
    bad_hash[last] ^= 1;
    assert_eq!(codec.decode(&bad_hash), Err(SaveError::ChecksumMismatch));
    assert_eq!(
        codec.decode(&bytes[..bytes.len() - 5]),
        Err(SaveError::Truncated)
    );
    assert_eq!(codec.decode(&bytes[..10]), Err(SaveError::Truncated));
    assert_eq!(codec.decode(b"PNG"), Err(SaveError::Truncated));
    assert_eq!(codec.decode(b"NOTASAVEFILE"), Err(SaveError::BadMagic));
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(matches!(codec.decode(&longer), Err(SaveError::Corrupt(_))));

    let mut newer_format = bytes.clone();
    newer_format[4..6].copy_from_slice(&(SAVE_FORMAT + 1).to_le_bytes());
    assert_eq!(
        codec.decode(&newer_format),
        Err(SaveError::NewerFormat {
            found: SAVE_FORMAT + 1,
            supported: SAVE_FORMAT
        })
    );
    let newer = SaveCodec::new(SAVE_SCHEMA + 1, Vec::new());
    let from_newer = newer.encode(&sample_game()).unwrap();
    assert_eq!(
        codec.decode(&from_newer),
        Err(SaveError::NewerSchema {
            found: SAVE_SCHEMA + 1,
            supported: SAVE_SCHEMA
        })
    );
    // A good frame around a payload that is not a SaveGame.
    let junk = codec
        .encode_payload(SAVE_SCHEMA, b"{\"header\": 5}")
        .unwrap();
    assert!(matches!(codec.decode(&junk), Err(SaveError::Corrupt(_))));
}

/// Pretend this build's schema called the game version `build`, and the next one renamed it.
fn rename_build(value: &mut serde_json::Value) -> Result<(), String> {
    let header = value
        .get_mut("header")
        .and_then(|h| h.as_object_mut())
        .ok_or("no header")?;
    let build = header.remove("build").ok_or("no build field")?;
    header.insert("game_version".into(), build);
    Ok(())
}

#[test]
fn older_schemas_are_migrated() {
    let v1 = SaveCodec::new(SAVE_SCHEMA, Vec::new());
    let mut old = serde_json::to_value(sample_game()).unwrap();
    let header = old["header"].as_object_mut().unwrap();
    let version = header.remove("game_version").unwrap();
    header.insert("build".into(), version);
    let file = v1
        .encode_payload(SAVE_SCHEMA, &serde_json::to_vec(&old).unwrap())
        .unwrap();

    let mut migrations = engine_migrations();
    migrations.push(Migration {
        from: SAVE_SCHEMA,
        apply: rename_build,
    });
    let v2 = SaveCodec::new(SAVE_SCHEMA + 1, migrations);
    assert_eq!(v2.decode(&file).unwrap(), sample_game());
    let no_path = SaveCodec::new(SAVE_SCHEMA + 1, engine_migrations());
    assert_eq!(
        no_path.decode(&file),
        Err(SaveError::MissingMigration(SAVE_SCHEMA))
    );
    let current = v2.encode(&sample_game()).unwrap();
    assert_eq!(v2.decode(&current).unwrap(), sample_game());
}

#[test]
fn dir_storage_replaces_files_whole() {
    let scratch = euc_verify_harness::scratch_dir("euc_gameplay_saves");
    let root = scratch.path();
    let storage = DirSaveStorage::new(root);
    let codec = SaveCodec::default();
    let first = codec.encode(&sample_game()).unwrap();
    storage.write("slot_a", &first).unwrap();
    let mut game = sample_game();
    game.header.playtime_secs = 99.0;
    let second = codec.encode(&game).unwrap();
    storage.write("slot_a", &second).unwrap();
    assert_eq!(
        codec.decode(&storage.read("slot_a").unwrap()).unwrap(),
        game
    );
    let names: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["slot_a.msav".to_string()],
        "temp file left behind"
    );
    for bad in ["", "../escape", "a/b", "dot.dot", &"x".repeat(65)] {
        assert_eq!(
            storage.write(bad, &first),
            Err(SaveError::InvalidSlot(bad.to_string()))
        );
    }
    assert_eq!(
        storage.read("absent"),
        Err(SaveError::NotFound("absent".into()))
    );
    std::fs::write(root.join("broken.msav"), &first[..first.len() / 2]).unwrap();
    assert_eq!(
        codec.decode(&storage.read("broken").unwrap()),
        Err(SaveError::Truncated)
    );
}

struct Counter;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Score(u32);

impl euc_ecs::Resource for Score {}

impl SaveParticipant for Counter {
    fn key(&self) -> String {
        "score".into()
    }

    fn version(&self) -> u32 {
        1
    }

    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError> {
        Ok(world
            .resource::<Score>()
            .map_or(0, |s| s.0)
            .to_le_bytes()
            .to_vec())
    }

    fn load(&self, world: &mut World, _version: u32, data: &[u8]) -> Result<(), SaveError> {
        let bytes: [u8; 4] = data.try_into().map_err(|_| SaveError::Participant {
            key: "score".into(),
            message: "wrong length".into(),
        })?;
        world.insert_resource(Score(u32::from_le_bytes(bytes)));
        Ok(())
    }
}

#[test]
fn participants_save_their_own_blobs() {
    let mut h = harness_with_saves();
    h.world.insert_resource(Score(41));
    h.world
        .resource_mut::<Saves>()
        .unwrap()
        .participants
        .push(Arc::new(Counter));
    Saves::save_now(&h.world, "p", SaveKind::Manual).unwrap();
    h.world.insert_resource(Score(0));
    Saves::load_now(&mut h.world, "p").unwrap();
    assert_eq!(h.world.resource::<Score>(), Some(&Score(41)));
}

#[test]
fn movement_params_load_from_ron_and_match_the_template() {
    let text = include_str!("../templates/default.move.ron");
    assert_eq!(
        MovementParams::from_ron(text).unwrap(),
        MovementParams::default()
    );
    let tuned = MovementParams::from_ron("(climb_speed: 2.0, jump_height: 0.8)").unwrap();
    assert_eq!(tuned.climb_speed, 2.0);
    assert_eq!(tuned.jump_height, 0.8);
    assert_eq!(tuned.walk_speed, MovementParams::default().walk_speed);
    assert!(MovementParams::from_ron("(radius: -1.0)").is_err());
    assert!(MovementParams::from_ron("(walk_speed: \"fast\")").is_err());
    assert!(MovementParams::from_ron("(crouch_half_height: 2.0)").is_err());
    let round = MovementParams::from_ron(&tuned.to_ron().unwrap()).unwrap();
    assert_eq!(round, tuned);
}

#[test]
fn settings_and_cvars_tune_movement() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/gameplay/gameplay-framework.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    for key in SETTING_KEYS {
        assert!(catalogue.setting(key).is_some(), "{key} is not declared");
    }
    let mut p = MovementParams::default();
    p.apply_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(p.step_height_m, 0.45);
    let mut values = Values::new();
    values.set("gameplay.move.step_height_m", SettingValue::Float(0.3));
    values.set(
        "gameplay.save.autosave_interval_secs",
        SettingValue::Int(120),
    );
    let resolved = catalogue.resolve(&values, None);
    p.apply_settings(&resolved);
    assert!((p.step_height_m - 0.3).abs() < 1e-6);
    let mut saves = Saves::new(MemorySaveStorage::new());
    assert_eq!(saves.autosave_interval_secs, 300.0);
    saves.apply_settings(&resolved);
    assert_eq!(saves.autosave_interval_secs, 120.0);

    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars
        .set("gameplay.move.climb_speed", "f64", &2.5f64)
        .unwrap();
    cvars.set("gameplay.move.ladder_tag", "i64", &4i64).unwrap();
    cvars.set("gameplay.move.radius", "f64", &-1.0f64).unwrap();
    let mut p = MovementParams::default();
    // A bad value refuses the whole batch.
    assert!(p.apply_cvars(&cvars).is_empty());
    assert_eq!(p, MovementParams::default());
    cvars.set("gameplay.move.radius", "f64", &0.4f64).unwrap();
    let mut changed = p.apply_cvars(&cvars);
    changed.sort();
    assert_eq!(changed, vec!["climb_speed", "ladder_tag", "radius"]);
    assert_eq!(p.climb_speed, 2.5);
    assert_eq!(p.ladder_tag, 4);
    assert_eq!(p.radius, 0.4);
}

#[test]
fn camera_sits_behind_the_shoulder_with_no_lag() {
    let (mut h, course) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    // Yaw 0 looks down -Z, so the camera is at +Z and +X (right shoulder).
    h.run(&Script::new().hold(5, MoveIntent::idle_at(0.0)));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let rel = view.position.relative_to(h.position());
    assert!((rel.x - 0.55).abs() < 1e-4, "{rel:?}");
    assert!((rel.y - 1.6).abs() < 1e-4, "{rel:?}");
    assert!((rel.z - 3.2).abs() < 1e-4, "{rel:?}");
    assert_eq!(view.mode, CameraMode::ThirdPerson);
    // No rotational lag: the view turns on the same tick as the input.
    h.step(MoveIntent::idle_at(1.0));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let want = Quat::from_axis_angle(Vec3::UP, 1.0);
    assert!((view.rotation.y - want.y).abs() < 1e-6 && (view.rotation.w - want.w).abs() < 1e-6);
    // First person sits at the eye.
    h.world
        .insert(controller, CameraRig::first_person())
        .unwrap();
    h.step(MoveIntent::idle_at(0.0));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let rel = view.position.relative_to(h.position());
    assert!(
        rel.x.abs() < 1e-5
            && (rel.y - PawnEye::default().eye_height_m).abs() < 1e-5
            && rel.z.abs() < 1e-5
    );
    let _ = course;
}

#[test]
fn camera_pivot_offset_moves_the_view() {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world
        .insert(
            controller,
            CameraRig {
                pivot_offset: Vec3::new(0.0, 1.0, -0.5),
                ..CameraRig::default()
            },
        )
        .unwrap();
    h.run(&Script::new().hold(5, MoveIntent::idle_at(0.0)));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let rel = view.position.relative_to(h.position());
    assert!((rel.x - 0.55).abs() < 1e-4, "{rel:?}");
    assert!((rel.y - 2.6).abs() < 1e-4, "{rel:?}");
    assert!((rel.z - 2.7).abs() < 1e-4, "{rel:?}");
}

#[test]
fn camera_is_pulled_in_front_of_walls() {
    let (mut h, _) = TraversalHarness::on_course(0, MovementParams::default(), |c| {
        harness::wp(8.5, 0.0, c.tall_wall.0.z)
    })
    .unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    // Facing -X puts the camera's back direction into the wall at x = 10.
    let face_minus_x = std::f32::consts::FRAC_PI_2;
    h.run(&Script::new().hold(3, MoveIntent::idle_at(face_minus_x)));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    assert!(view.position.0.x < 10.0 - 0.19, "{:?}", view.position);
    assert!(view.position.0.x > h.position().0.x + 0.5);
}

#[test]
fn camera_passes_through_layers_it_does_not_collide_with() {
    let (mut h, _) = TraversalHarness::on_course(0, MovementParams::default(), |c| {
        harness::wp(8.5, 0.0, c.tall_wall.0.z)
    })
    .unwrap();
    let controller = h.controller;
    let mut rig = CameraRig::default();
    // The course is on the default layer, so the sweep sees nothing.
    rig.params.collision_layers = LayerMask::ALL.without(CollisionLayer::DEFAULT);
    h.world.insert(controller, rig).unwrap();
    let face_minus_x = std::f32::consts::FRAC_PI_2;
    h.run(&Script::new().hold(3, MoveIntent::idle_at(face_minus_x)));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let rel = view.position.relative_to(h.position());
    assert!(view.position.0.x > 10.0, "{:?}", view.position);
    assert!((rel.x - 3.2).abs() < 1e-3, "{rel:?}");
}

#[test]
fn camera_params_validate() {
    assert!(CameraParams::default().validate().is_ok());
    let bad = CameraParams {
        fov_deg: 0.0,
        ..CameraParams::default()
    };
    assert!(bad.validate().is_err());
}

#[test]
fn intent_comes_from_input_actions() {
    use euc_input::*;
    use euc_platform::{InputEvent, KeyCode, Modifiers};
    let b = IntentBindings::default();
    let button = |id, name| InputAction {
        id,
        ..InputAction::button(name)
    };
    let mut map = ActionMap::new(&[
        button(b.forward, "move_forward"),
        button(b.left, "move_left"),
        button(b.jump, "jump"),
    ]);
    let bind = |action, key| Binding::new(action, Control::Key(key), Trigger::Down);
    map.push_context(
        InputContext::new("walk", 0)
            .bind(bind(b.forward, KeyCode::W))
            .bind(bind(b.left, KeyCode::A))
            .bind(bind(b.jump, KeyCode::Space)),
    );
    let mods = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };
    let slot = PlayerSlot(0);
    map.sample(
        slot,
        &[
            InputEvent::KeyDown {
                key: KeyCode::W,
                mods,
            },
            InputEvent::KeyDown {
                key: KeyCode::Space,
                mods,
            },
        ],
        1.0 / 60.0,
    );
    let intent = intent_from_actions(&map, slot, &b, 0.5, -0.1);
    assert_eq!(intent.move_axis, euc_math::Vec2::new(0.0, 1.0));
    assert!(intent.jump && !intent.crouch && !intent.sprint);
    assert_eq!((intent.look_yaw, intent.look_pitch), (0.5, -0.1));
    // The tick's InputFrame gives the same intent, read off an entity as a server would.
    let mut layout = euc_input::InputFrameAssembler::from_map(&map, 8).unwrap();
    // The keys went down at the end of the first 60th of a second: the tick that starts then.
    let tick_ns = 1_000_000_000 / 60;
    layout.observe(&map, slot, tick_ns);
    let mut frame = layout.assemble(slot, 1, tick_ns, tick_ns);
    assert_eq!(frame.edges.len(), 2);
    frame.view = euc_input::ViewAngles {
        yaw: 0.5,
        pitch: -0.1,
    };
    let mut world = World::new(euc_ecs::WorldDesc::default());
    let player = world.spawn();
    world
        .insert(player, euc_input::InputFrameComponent(frame))
        .unwrap();
    let stored = &world
        .get::<euc_input::InputFrameComponent>(player)
        .unwrap()
        .0;
    assert_eq!(intent_from_frame(stored, &layout, &b), intent);
    map.sample(
        slot,
        &[InputEvent::KeyDown {
            key: KeyCode::A,
            mods,
        }],
        1.0 / 60.0,
    );
    let intent = intent_from_actions(&map, slot, &b, 0.0, 0.0);
    let len = intent.move_axis.length();
    assert!((len - 1.0).abs() < 1e-6, "diagonal is clamped to 1");
    assert!(intent.move_axis.x < 0.0 && intent.move_axis.y > 0.0);
}

#[test]
fn plugin_needs_physics_first() {
    let mut world = World::new(euc_ecs::WorldDesc::default());
    assert_eq!(
        GameplayPlugin::default().install(&mut world),
        Err(GameplayError::PhysicsMissing)
    );
}

#[test]
fn bot_controller_fires_through_same_path() {
    use euc_input::{ActionMap, InputAction, InputFrameAssembler};
    let (mut h, course) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    let human_feet = course.vault;
    let (human, human_pawn) = h
        .add_player(2, MovementParams::default(), human_feet, FACE_PLUS_X)
        .unwrap();
    h.world.get_mut::<PlayerController>(human).unwrap().kind = ControllerKind::LocalHuman;

    // The human's fire comes from an input frame, the same frame a server would receive.
    let bindings = IntentBindings::default();
    let map = ActionMap::new(&[InputAction {
        id: bindings.fire,
        ..InputAction::button("fire")
    }]);
    let layout = InputFrameAssembler::from_map(&map, 8).unwrap();
    let mut frame = euc_input::InputFrame::new(1, 0);
    frame.set_button(layout.button_of(bindings.fire).unwrap(), true);
    let human_intent = intent_from_frame(&frame, &layout, &bindings);
    assert!(human_intent.actions.fire);
    h.set_input(human, human_intent);

    // The bot's brain says "look at the target and fire" in world terms.
    let bot_intent = PawnCommand {
        look_at: Some(Vec3::new(1.0, 0.0, 0.0)),
        actions: PawnActions {
            fire: true,
            ..PawnActions::default()
        },
        ..PawnCommand::default()
    }
    .to_intent(&MoveIntent::default());
    h.step(bot_intent);

    let bot_sees = h.world.get::<PawnInput>(h.pawn).unwrap().0.actions;
    let human_sees = h.world.get::<PawnInput>(human_pawn).unwrap().0.actions;
    assert!(bot_sees.fire);
    assert_eq!(bot_sees, human_sees);
    // Looking at +X is the same yaw the harness faces.
    assert!((bot_intent.look_yaw - FACE_PLUS_X).abs() < 1e-5);
    // Releasing fire is seen next tick, and only a new press is an edge.
    h.step(MoveIntent::default());
    let released = h.world.get::<PawnInput>(h.pawn).unwrap().0.actions;
    assert!(!released.fire);
    assert!(bot_sees.pressed_since(&released).fire);
    assert!(!bot_sees.pressed_since(&bot_sees).fire);
}

#[test]
fn pawn_command_moves_toward_its_direction() {
    let intent = PawnCommand {
        move_dir: Vec3::new(0.0, 0.0, -2.0),
        look_at: Some(Vec3::new(1.0, 0.0, 0.0)),
        ..PawnCommand::default()
    }
    .to_intent(&MoveIntent::default());
    // Facing +X, moving -Z is to the left at full stick.
    assert!(
        (intent.move_axis.x + 1.0).abs() < 1e-5,
        "{:?}",
        intent.move_axis
    );
    assert!(intent.move_axis.y.abs() < 1e-5);
    assert!((intent.wish() - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
}

/// BEH-10: `frame_from_intent` writes the frame `intent_from_frame` reads back, so a server-side
/// bot's frame drives its pawn exactly as its intent says: exactly with a move stick in the
/// layout, and through the four move buttons, rounded to -1, 0 or 1, without one.
#[test]
fn a_bots_frame_reads_back_as_its_intent() {
    use euc_input::{ActionMap, InputAction, InputFrameAssembler};
    let buttons = [
        "move_forward",
        "move_back",
        "move_left",
        "move_right",
        "jump",
        "crouch",
        "sprint",
        "fire",
        "aim",
        "reload",
        "use",
        "melee",
    ]
    .map(InputAction::button);
    let digital = InputFrameAssembler::from_map(&ActionMap::new(&buttons), 8).unwrap();
    let mut with_stick = buttons.to_vec();
    with_stick.push(InputAction::axis2d("move"));
    let stick = InputFrameAssembler::from_map(&ActionMap::new(&with_stick), 8).unwrap();
    let plain = IntentBindings::default();
    let analog = IntentBindings {
        move_axis: Some(euc_input::ActionId::from_name("move")),
        ..plain
    };
    let intents = [
        MoveIntent::default(),
        MoveIntent {
            move_axis: euc_math::Vec2::new(0.6, -0.8),
            look_yaw: 1.25,
            look_pitch: -0.3,
            jump: true,
            sprint: true,
            actions: PawnActions {
                fire: true,
                aim: true,
                melee: true,
                ..PawnActions::default()
            },
            ..MoveIntent::default()
        },
        MoveIntent {
            move_axis: euc_math::Vec2::new(-0.2, 0.3),
            look_yaw: -3.0,
            crouch: true,
            actions: PawnActions {
                reload: true,
                use_: true,
                ..PawnActions::default()
            },
            ..MoveIntent::default()
        },
    ];
    // Equal up to the wire's quantisation: axes at 8 bits, view angles at their wire step,
    // compared round the circle.
    let close = |a: &MoveIntent, b: &MoveIntent| {
        let wrap = |d: f32| {
            (d + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
        };
        (a.move_axis - b.move_axis).length() < 0.02
            && wrap(a.look_yaw - b.look_yaw).abs() < 1e-3
            && (a.look_pitch - b.look_pitch).abs() < 1e-3
            && (a.jump, a.crouch, a.sprint, a.actions) == (b.jump, b.crouch, b.sprint, b.actions)
    };
    for intent in intents {
        let frame = frame_from_intent(&intent, 7, &stick, &analog);
        assert_eq!(frame.tick, 7);
        // The frame is what the wire would carry: quantising it again changes nothing.
        assert_eq!(frame.quantized(stick.schema()), frame);
        let back = intent_from_frame(&frame, &stick, &analog);
        assert!(close(&back, &intent), "{back:?} from {intent:?}");
        assert!(
            back.move_axis.length() <= 1.0 + 1e-6,
            "the stick stays in the unit disc"
        );
        // Without a stick the move axis is rounded onto the buttons; everything else is as close.
        let frame = frame_from_intent(&intent, 7, &digital, &plain);
        let back = intent_from_frame(&frame, &digital, &plain);
        let round = |v: f32| {
            if v >= 0.5 {
                1.0
            } else if v <= -0.5 {
                -1.0
            } else {
                0.0
            }
        };
        let axis = intent.move_axis;
        let expected = MoveIntent {
            move_axis: euc_math::Vec2::new(round(axis.x), round(axis.y)),
            ..intent
        }
        .sanitized();
        assert!(close(&back, &expected), "{back:?} from {intent:?}");
        assert!(back.move_axis.length() <= 1.0 + 1e-6);
    }
}
