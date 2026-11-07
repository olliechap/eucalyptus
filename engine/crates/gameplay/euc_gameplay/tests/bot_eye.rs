//! GAME-27: a bot pawn sees from its eye, [`eye_of`]: a crouched bot sees from its crouched eye.

use euc_behavior::{FactionId, Perceivable, Perception, PerceptionMemory, SenseKind};
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::Vec3;
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef, WorldTransform};

/// A bot pawn at the origin looking along +X, a 1.2 m wall 2 m out, and a target 4 m out whose
/// sight points are at 0.8 to 1.0 m: a standing eye (1.6 m) sees over the wall, a crouched one
/// (0.9 m) does not.
fn arena(crouched: bool) -> (World, Entity, Entity) {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BotsPlugin.install(&mut w);
    let wall = w.spawn();
    w.insert(wall, WorldTransform::at(wp(2.0, 0.6, 0.0)))
        .unwrap();
    w.insert(wall, RigidBody::fixed()).unwrap();
    w.insert(
        wall,
        Collider::new(ShapeRef::cuboid(Vec3::new(0.1, 0.6, 3.0))),
    )
    .unwrap();
    let bot = w.spawn();
    w.insert(bot, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        bot,
        Pawn {
            controller: None,
            kind: PawnKind::Character,
        },
    )
    .unwrap();
    w.insert(
        bot,
        CharacterMovement {
            crouched,
            ..CharacterMovement::new(&MovementParams::default(), 0.0)
        },
    )
    .unwrap();
    w.insert(
        bot,
        Perception {
            look_dir: Vec3::new(1.0, 0.0, 0.0),
            ..Perception::default()
        },
    )
    .unwrap();
    let target = w.spawn();
    w.insert(target, WorldTransform::at(wp(4.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        target,
        Perceivable {
            faction: FactionId(1),
            points: [1.0, 0.9, 0.8],
            ..Perceivable::default()
        },
    )
    .unwrap();
    (w, bot, target)
}

fn sees(w: &World, bot: Entity, target: Entity) -> bool {
    w.get::<PerceptionMemory>(bot).is_some_and(|m| {
        m.records
            .iter()
            .any(|r| r.target == target && r.sense == SenseKind::Sight)
    })
}

#[test]
fn a_crouched_bot_behind_a_low_wall_does_not_see_beyond_it() {
    let (mut w, bot, target) = arena(false);
    w.run_fixed_ticks(10);
    assert!(
        sees(&w, bot, target),
        "standing, the bot sees over the wall"
    );
    let (mut w, bot, target) = arena(true);
    w.run_fixed_ticks(10);
    let eye = w.get::<Perception>(bot).unwrap().eye_height_m;
    assert!(
        (eye - (1.6 - AimRig::default().crouch_drop)).abs() < 1e-5,
        "{eye}"
    );
    assert!(
        !sees(&w, bot, target),
        "crouched, the wall hides the target"
    );
}

/// A perceiver that is not a pawn keeps its own eye height.
#[test]
fn a_perceiver_that_is_not_a_pawn_keeps_its_eye() {
    let (mut w, bot, _) = arena(false);
    w.remove::<Pawn>(bot).unwrap();
    w.get_mut::<Perception>(bot).unwrap().eye_height_m = 3.0;
    w.run_fixed_ticks(2);
    assert_eq!(w.get::<Perception>(bot).unwrap().eye_height_m, 3.0);
}
