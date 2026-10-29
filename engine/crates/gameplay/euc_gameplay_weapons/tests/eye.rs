//! One eye for the camera, the shot and bots' aim (GAME-26): a first-person shot lands under the
//! crosshair standing and crouched, a crouched third-person shot leaves the crouched eye, a
//! crouched bot hits what it looks at, and the deprecated `AimOrigin` is the same eye.

use euc_behavior::BrainActions;
use euc_ecs::Entity;
use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::{Vec3, WorldPos};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

/// A floor, and a wall whose face is at x = 10 in front of a shooter at the origin facing +X.
fn scene() -> GreyboxBuilder {
    GreyboxBuilder::new()
        .block(wp(-10.0, -1.0, -20.0), wp(30.0, 0.0, 20.0), 0)
        .block(wp(10.0, 0.0, -20.0), wp(11.0, 20.0, 20.0), 0)
}

/// A harness whose pawn at the origin carries a rifle with no recoil or spread.
fn shooter(builder: &GreyboxBuilder) -> TraversalHarness {
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        builder,
        RespawnRules { kill_height: -50.0 },
        wp(0.0, 0.0, 0.0),
        FACE_PLUS_X,
    )
    .unwrap();
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    h.world
        .insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    let pawn = h.pawn;
    give_rifle(&mut h, pawn);
    h
}

fn give_rifle(h: &mut TraversalHarness, owner: Entity) {
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    def.recoil = RecoilPattern::default();
    def.spread = SpreadModel::default();
    def.ammo_item = None;
    def.name = format!("rifle_{}", owner.to_bits());
    let tags = h.world.resource::<TagRegistry>().unwrap().clone();
    let id = h
        .world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(def, &tags)
        .unwrap();
    let library = h.world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = h.world.spawn();
    h.world
        .insert(weapon, Weapon::new(id, owner, &library))
        .unwrap();
    h.world.insert(owner, ActiveWeapon(weapon)).unwrap();
}

fn look(pitch: f32, crouched: bool, fire: bool) -> MoveIntent {
    let intent = MoveIntent {
        look_yaw: FACE_PLUS_X,
        look_pitch: pitch,
        actions: PawnActions {
            fire,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    };
    if crouched {
        intent.with_crouch()
    } else {
        intent
    }
}

fn shots(h: &TraversalHarness) -> Vec<WeaponFired> {
    h.world.read_events::<WeaponFired>().to_vec()
}

fn dist(a: WorldPos, b: WorldPos) -> f32 {
    a.relative_to(b).length()
}

#[test]
fn first_person_shot_lands_on_the_crosshair() {
    for eye in [None, Some(1.75)] {
        for crouched in [false, true] {
            for pitch_deg in [-30.0f32, 0.0, 30.0] {
                let mut h = shooter(&scene());
                let (controller, pawn) = (h.controller, h.pawn);
                h.world
                    .insert(controller, CameraRig::first_person())
                    .unwrap();
                if let Some(eye_height_m) = eye {
                    h.world.insert(pawn, PawnEye { eye_height_m }).unwrap();
                }
                let pitch = pitch_deg.to_radians();
                for _ in 0..6 {
                    h.step(look(pitch, crouched, false));
                }
                h.step(look(pitch, crouched, true));
                let fired = shots(&h);
                assert_eq!(fired.len(), 1);
                let shot = fired[0].hit.expect("the shot hits the floor or the wall");
                // The crosshair: the centre ray of the view the same tick showed.
                let view = *h.world.get::<CameraView>(controller).unwrap();
                let centre = view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
                let seen = trace_hitscan(&h.world, pawn, view.position, centre, 100.0)
                    .expect("the crosshair is on the floor or the wall");
                let d = dist(seen.position, shot.position);
                assert!(
                    d < 1e-3,
                    "eye {eye:?} crouched {crouched} pitch {pitch_deg}: {d} m apart"
                );
            }
        }
    }
}

#[test]
fn frame_presentation_looks_from_the_pawn_eye() {
    let mut h = shooter(&scene());
    let (controller, pawn) = (h.controller, h.pawn);
    h.world.insert_resource(CameraPresentation::Frame);
    h.world
        .insert(controller, CameraRig::first_person())
        .unwrap();
    h.world
        .insert(pawn, PawnEye { eye_height_m: 1.75 })
        .unwrap();
    for _ in 0..6 {
        h.step(look(0.0, true, false));
    }
    assert!(h.world.get::<CharacterMovement>(pawn).unwrap().crouched);
    let latched = euc_input::LatchedView {
        view: euc_input::ViewAngles {
            yaw: FACE_PLUS_X + 0.2,
            pitch: 0.1,
        },
        ..euc_input::LatchedView::default()
    };
    present_cameras(&mut h.world, 1.0 / 240.0, Some((controller, &latched)));
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let eye = eye_of(&h.world, pawn).unwrap();
    assert!(dist(view.position, eye) < 1e-5, "{view:?} {eye:?}");
    assert!((eye.0.y - (h.position().0.y + 1.05)).abs() < 1e-5);
}

#[test]
fn crouched_third_person_shot_leaves_the_crouched_eye() {
    let mut h = shooter(&scene());
    let pawn = h.pawn;
    h.world.insert(pawn, AimRig::default()).unwrap();
    for _ in 0..6 {
        h.step(look(0.0, true, false));
    }
    h.step(look(0.0, true, true));
    let fired = shots(&h);
    assert_eq!(fired.len(), 1);
    let eye = eye_of(&h.world, pawn).unwrap();
    let feet = h.position();
    assert!(dist(fired[0].origin, eye) < 1e-5);
    assert!(
        (eye.0.y - (feet.0.y + 0.9)).abs() < 1e-5,
        "{eye:?} {feet:?}"
    );
    let solve = solve_aim(&h.world, pawn, look_dir(FACE_PLUS_X, 0.0), eye).unwrap();
    let hit = fired[0].hit.unwrap();
    assert!(dist(hit.position, solve.target) < 1e-3);
}

#[test]
fn crouched_bot_hits_what_it_looks_at() {
    let mut h =
        shooter(&GreyboxBuilder::new().block(wp(-10.0, -1.0, -20.0), wp(30.0, 0.0, 20.0), 0));
    BotsPlugin.install(&mut h.world);
    let (_, bot) = h
        .add_player(2, MovementParams::default(), wp(0.0, 0.0, 5.0), FACE_PLUS_X)
        .unwrap();
    give_rifle(&mut h, bot);
    h.world.insert(bot, PawnEye { eye_height_m: 1.75 }).unwrap();
    // A target box 5 m in front of the bot; aim at its chest.
    let target = h.world.spawn();
    h.world
        .insert(target, euc_physics::WorldTransform::at(wp(5.3, 1.0, 5.0)))
        .unwrap();
    h.world
        .insert(target, euc_physics::RigidBody::fixed())
        .unwrap();
    h.world
        .insert(
            target,
            euc_physics::Collider::new(euc_physics::ShapeRef::cuboid(Vec3::new(0.3, 1.0, 0.3))),
        )
        .unwrap();
    let chest = wp(5.0, 1.3, 5.0);
    let mut actions = BrainActions {
        look_at: Some(chest),
        crouch: true,
        ..BrainActions::default()
    };
    h.world.insert(bot, actions).unwrap();
    for _ in 0..6 {
        h.step(look(0.0, false, false));
    }
    actions.fire = true;
    h.world.insert(bot, actions).unwrap();
    // The bot's input reaches its pawn on the next tick, as a player's does.
    let mut fired = Vec::new();
    for _ in 0..2 {
        h.step(look(0.0, false, false));
        fired.extend(shots(&h).into_iter().filter(|s| s.owner == bot));
    }
    assert!(h.world.get::<CharacterMovement>(bot).unwrap().crouched);
    assert_eq!(fired.len(), 1);
    let hit = fired[0].hit.expect("the bot hits the target");
    assert!(dist(hit.position, chest) < 1e-2, "{:?}", hit.position);
}

#[test]
#[allow(deprecated)]
fn aim_origin_alias_is_the_pawn_eye() {
    let mut h = shooter(&scene());
    let (controller, pawn) = (h.controller, h.pawn);
    h.world
        .insert(controller, CameraRig::first_person())
        .unwrap();
    h.world
        .insert(pawn, AimOrigin { eye_height_m: 1.75 })
        .unwrap();
    for _ in 0..6 {
        h.step(look(0.0, false, false));
    }
    h.step(look(0.0, false, true));
    let feet = h.position();
    let view = *h.world.get::<CameraView>(controller).unwrap();
    let fired = shots(&h);
    assert!((view.position.0.y - (feet.0.y + 1.75)).abs() < 1e-5);
    assert!((fired[0].origin.0.y - (feet.0.y + 1.75)).abs() < 1e-5);
}
