//! A bot in the test arena walks to a point and shoots a target through the player path (BEH-04):
//! its brain writes actions, the bot controller turns them into controller input, and movement,
//! the weapon and the damage pipeline do the rest. Nothing here writes a transform or health.

use euc_behavior::{
    ActionOutcome, ActionResult, Blackboard, Brain, BrainActions, BrainAsset, BrainAssetDef,
    BrainLibrary, BtTaskRegistry, FactionId, Perceivable, Perception,
};
use euc_ecs::{Entity, World};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::{Vec3, WorldPos};
use euc_physics::{Collider, RigidBody, ShapeRef, WorldTransform};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

const SET: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

/// Walk to `goal`, then attack whatever the bot perceives.
const BRAIN: &str = r#"(
    version: 1,
    name: "arena_bot",
    blackboard: [(name: "goal", type: Pos)],
    trees: [
        ("main", Sequence([
            Task(name: "move_to", params: {"key": Key("goal"), "arrive_m": Num(0.5)}),
            Task(name: "attack", params: {"min_awareness": Num(2)}),
        ])),
    ],
    machine: None,
)"#;

fn goal() -> WorldPos {
    wp(2.0, 0.0, 9.0)
}

struct Arena {
    h: TraversalHarness,
    bot: Entity,
    target: Entity,
}

fn arena() -> Arena {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    h.world
        .insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    BotsPlugin.install(&mut h.world);

    // The bot: a second player, between lanes B and C, facing +X.
    let (_, bot) = h
        .add_player(
            2,
            MovementParams::default(),
            wp(-6.0, 0.0, 9.0),
            FACE_PLUS_X,
        )
        .unwrap();
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    def.damage.falloff.clear();
    def.spread = SpreadModel::default();
    def.recoil = RecoilPattern::default();
    def.ammo_item = None;
    def.mag_size = 10_000;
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
        .insert(weapon, Weapon::new(id, bot, &library))
        .unwrap();
    h.world.insert(bot, ActiveWeapon(weapon)).unwrap();

    let registry = h.world.resource::<BtTaskRegistry>().unwrap().clone();
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(BRAIN).unwrap(), &registry).unwrap();
    let mut bb = Blackboard::new(asset.layout.clone());
    bb.set(asset.layout.key::<WorldPos>("goal").unwrap(), goal());
    let brain = h
        .world
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    h.world.insert(bot, Brain::new(brain)).unwrap();
    h.world.insert(bot, bb).unwrap();
    h.world.insert(bot, BrainActions::default()).unwrap();
    h.world
        .insert(
            bot,
            Perception {
                look_dir: Vec3::new(1.0, 0.0, 0.0),
                ..Perception::default()
            },
        )
        .unwrap();

    // The target: a box in open floor past the goal, seen at heights inside the box.
    let target = h.world.spawn();
    h.world
        .insert(target, WorldTransform::at(wp(7.0, 0.9, 9.0)))
        .unwrap();
    h.world.insert(target, RigidBody::fixed()).unwrap();
    h.world
        .insert(
            target,
            Collider::new(ShapeRef::cuboid(Vec3::new(0.3, 0.9, 0.3))),
        )
        .unwrap();
    h.world
        .insert(
            target,
            AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
        )
        .unwrap();
    h.world.insert(target, DamageTaker::default()).unwrap();
    h.world
        .insert(
            target,
            Perceivable {
                faction: FactionId(1),
                points: [0.6, 0.3, -0.3],
                visibility: 1.0,
            },
        )
        .unwrap();
    Arena { h, bot, target }
}

fn health(world: &World, e: Entity) -> f32 {
    world
        .get::<AttributeSet>(e)
        .unwrap()
        .current("health")
        .unwrap()
}

fn idle() -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        ..MoveIntent::default()
    }
}

#[test]
fn arena_bot_reaches_point_and_hits_target() {
    let mut a = arena();
    a.h.step(idle());
    let player_start = a.h.world.get::<WorldTransform>(a.h.pawn).unwrap().position;
    let mut reached_at = None;
    let mut first_hit_at = None;
    for t in 0..600 {
        a.h.step(idle());
        let w = &a.h.world;
        if reached_at.is_none()
            && w.read_events::<ActionOutcome>()
                .iter()
                .any(|o| o.entity == a.bot && o.result == ActionResult::Reached)
        {
            reached_at = Some(t);
        }
        if first_hit_at.is_none()
            && w.read_events::<WeaponFired>()
                .iter()
                .any(|f| f.owner == a.bot && f.hit.and_then(|h| h.entity) == Some(a.target))
        {
            first_hit_at = Some(t);
        }
        if first_hit_at.is_some() && t > first_hit_at.unwrap() + 30 {
            break;
        }
    }
    let reached_at = reached_at.expect("the bot reports reaching its goal");
    let pos = a.h.world.get::<WorldTransform>(a.bot).unwrap().position;
    let off = pos.relative_to(goal());
    assert!(
        Vec3::new(off.x, 0.0, off.z).length() < 1.0,
        "the bot stands at its goal: {pos:?}"
    );
    let hit_at = first_hit_at.expect("the bot shoots the target");
    assert!(hit_at > reached_at, "it fires only after the walk finishes");
    assert!(
        health(&a.h.world, a.target) < 1000.0,
        "the damage pipeline applied the hits"
    );
    // The human player on lane E stood still.
    let player = a.h.world.get::<WorldTransform>(a.h.pawn).unwrap().position;
    let moved = player.relative_to(player_start);
    assert!(
        Vec3::new(moved.x, 0.0, moved.z).length() < 0.01,
        "{player_start:?} -> {player:?}"
    );
}
