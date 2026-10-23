//! A bot in the test arena walks to a point and shoots a target through the player path (BEH-04):
//! its brain writes actions, the bot controller turns them into controller input, and movement,
//! the weapon and the damage pipeline do the rest. Nothing here writes a transform or health.

use euc_behavior::{
    ActionOutcome, ActionResult, Blackboard, Brain, BrainActions, BrainAsset, BrainAssetDef,
    BrainLibrary, BtTaskRegistry, CombatTuning, FactionId, Perceivable, Perception,
    PerceptionMemory, Squad,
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
    arena_with(BRAIN, false, 0.0)
}

/// Walk to the goal, then engage whatever the bot perceives with the difficulty's reaction, aim
/// error and recoil pull.
const COMBAT_BRAIN: &str = r#"(
    version: 1,
    name: "arena_soldier",
    blackboard: [(name: "goal", type: Pos)],
    trees: [
        ("main", Sequence([
            Task(name: "move_to", params: {"key": Key("goal"), "arrive_m": Num(0.5)}),
            Task(name: "engage", params: {"min_awareness": Num(2)}),
        ])),
    ],
    machine: None,
)"#;

/// The arena with `brain`; `recoil` keeps the rifle's recoil pattern, and `recoil_comp` is how
/// much of it the bot pulls against (aim error off).
fn arena_with(brain: &str, recoil: bool, recoil_comp: f32) -> Arena {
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
    if !recoil {
        def.recoil = RecoilPattern::default();
    }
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
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(brain).unwrap(), &registry).unwrap();
    let mut tuning = CombatTuning::default();
    for tier in &mut tuning.tiers {
        tier.recoil_comp = recoil_comp;
        tier.aim_cone_deg = 0.0;
        tier.aim_floor_deg = 0.0;
        tier.aim_motion_deg = 0.0;
    }
    h.world.insert_resource(tuning);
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

/// Hits on the target in the first two seconds of fire.
fn hits_in_a_spray(recoil_comp: f32) -> (usize, usize) {
    let mut a = arena_with(COMBAT_BRAIN, true, recoil_comp);
    let (mut shots, mut hits, mut first) = (0, 0, None);
    for t in 0..900 {
        a.h.step(idle());
        for f in a.h.world.read_events::<WeaponFired>() {
            if f.owner != a.bot {
                continue;
            }
            first.get_or_insert(t);
            shots += 1;
            hits += usize::from(f.hit.and_then(|h| h.entity) == Some(a.target));
        }
        if first.is_some_and(|f| t > f + 120) {
            break;
        }
    }
    (shots, hits)
}

#[test]
fn combat_bot_pulls_against_recoil() {
    let (shots, loose) = hits_in_a_spray(0.0);
    let (_, held) = hits_in_a_spray(1.0);
    assert!(shots >= 15, "{shots} shots");
    // Without pulling down the rifle climbs off the target; pulling down keeps it on.
    assert!(
        loose < shots / 2,
        "{loose} of {shots} hit without pulling down"
    );
    assert!(held >= shots * 9 / 10, "{held} of {shots} hit pulling down");
}

/// Patrols between `a` and `b` while calm; in combat, engages with an attack token and
/// suppresses without one.
const SOAK_BRAIN: &str = r#"(
    version: 1,
    name: "soak_soldier",
    blackboard: [
        (name: "a", type: Pos),
        (name: "b", type: Pos),
        (name: "attack_token", type: Bool),
        (name: "squad_target", type: Entity),
    ],
    trees: [
        ("patrol", Sequence([
            Succeed(Task(name: "move_to", params: {"key": Key("a"), "arrive_m": Num(0.75)})),
            Task(name: "wait", params: {"ticks": Num(30)}),
            Succeed(Task(name: "move_to", params: {"key": Key("b"), "arrive_m": Num(0.75)})),
            Task(name: "wait", params: {"ticks": Num(30)}),
        ])),
        ("fight", Selector([
            Condition(key: "attack_token", op: IsSet, abort: Both, child: Task(name: "engage", params: {"token": Key("attack_token")})),
            Task(name: "suppress"),
        ])),
    ],
    machine: Some((
        initial: "calm",
        states: [
            (name: "calm", tree: Some("patrol"), transitions: [
                (to: "combat", when: Key(key: "squad_target", op: IsSet)),
            ]),
            (name: "combat", tree: Some("fight"), transitions: [
                (to: "calm", when: Key(key: "squad_target", op: NotSet)),
            ]),
        ],
    )),
)"#;

/// What a soak saw.
struct Soak {
    /// The longest any bot wanted to move without moving, in ticks.
    longest_stuck: u32,
    /// The most bots shooting at the target while seeing it at once.
    most_shooters: usize,
    /// Per bot: ticks firing, metres walked.
    fired: Vec<u32>,
    walked: Vec<f64>,
}

/// Six bots in a squad patrol the open floor west of the course while the target box shows
/// itself for 10 s in every 25 s; `ticks` at 60 Hz.
fn soak(ticks: u32) -> Soak {
    let mut a = arena_with(BRAIN, false, 0.6);
    let registry = a.h.world.resource::<BtTaskRegistry>().unwrap().clone();
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(SOAK_BRAIN).unwrap(), &registry).unwrap();
    let layout = asset.layout.clone();
    let id =
        a.h.world
            .resource_mut::<BrainLibrary>()
            .unwrap()
            .add(asset)
            .unwrap();
    let library = a.h.world.resource::<WeaponLibrary>().unwrap().clone();
    let rifle =
        a.h.world
            .get::<Weapon>(a.h.world.get::<ActiveWeapon>(a.bot).unwrap().0)
            .unwrap()
            .def;
    // The arena's own bot steps aside: it is not in the squad.
    let _ = a.h.world.remove::<Brain>(a.bot);
    let squad = a.h.world.spawn();
    let mut bots = Vec::new();
    for i in 0..6u32 {
        let z = 1.0 + 3.5 * f64::from(i);
        let (_, bot) =
            a.h.add_player(
                10 + u64::from(i),
                MovementParams::default(),
                wp(-16.0, 0.0, z),
                FACE_PLUS_X,
            )
            .unwrap();
        let weapon = a.h.world.spawn();
        a.h.world
            .insert(weapon, Weapon::new(rifle, bot, &library))
            .unwrap();
        a.h.world.insert(bot, ActiveWeapon(weapon)).unwrap();
        let mut bb = Blackboard::new(layout.clone());
        // Crossing paths: each bot walks to the far side of the floor and back.
        bb.set(layout.key::<WorldPos>("a").unwrap(), wp(-16.0, 0.0, z));
        bb.set(
            layout.key::<WorldPos>("b").unwrap(),
            wp(-2.0, 0.0, 19.0 - z),
        );
        let mut brain = Brain::new(id);
        brain.squad = Some(squad);
        a.h.world.insert(bot, brain).unwrap();
        a.h.world.insert(bot, bb).unwrap();
        a.h.world.insert(bot, BrainActions::default()).unwrap();
        a.h.world
            .insert(
                bot,
                Perception {
                    look_dir: Vec3::new(1.0, 0.0, 0.0),
                    ..Perception::default()
                },
            )
            .unwrap();
        bots.push(bot);
    }
    a.h.world
        .insert(
            squad,
            Squad {
                members: bots.clone(),
            },
        )
        .unwrap();
    let mut still = vec![0u32; bots.len()];
    let mut last: Vec<WorldPos> = bots
        .iter()
        .map(|b| a.h.world.get::<WorldTransform>(*b).unwrap().position)
        .collect();
    let mut out = Soak {
        longest_stuck: 0,
        most_shooters: 0,
        fired: vec![0; bots.len()],
        walked: vec![0.0; bots.len()],
    };
    for t in 0..ticks {
        let shown = t % 1500 < 600;
        a.h.world
            .get_mut::<Perceivable>(a.target)
            .unwrap()
            .visibility = if shown { 1.0 } else { 0.0 };
        a.h.step(idle());
        let mut shooters = 0;
        for (i, &b) in bots.iter().enumerate() {
            let pos = a.h.world.get::<WorldTransform>(b).unwrap().position;
            let step = pos.relative_to(last[i]);
            let moved = Vec3::new(step.x, 0.0, step.z).length();
            out.walked[i] += f64::from(moved);
            last[i] = pos;
            let actions =
                a.h.world
                    .get::<BrainActions>(b)
                    .copied()
                    .unwrap_or_default();
            still[i] = if actions.move_to.is_some() && moved < 0.005 {
                still[i] + 1
            } else {
                0
            };
            out.longest_stuck = out.longest_stuck.max(still[i]);
            let sees =
                a.h.world
                    .get::<PerceptionMemory>(b)
                    .and_then(|m| m.last_known(a.target).map(|r| r.visible))
                    .unwrap_or(false);
            if actions.fire {
                out.fired[i] += 1;
                shooters += usize::from(sees);
            }
        }
        out.most_shooters = out.most_shooters.max(shooters);
    }
    out
}

fn check_soak(s: &Soak) {
    eprintln!(
        "soak: longest still while moving {} ticks, most shooters {}, fired {:?} ticks, walked {:?} m",
        s.longest_stuck,
        s.most_shooters,
        s.fired,
        s.walked.iter().map(|w| w.round()).collect::<Vec<_>>()
    );
    // Ten seconds still while asked to move is stuck; the controller reports blocked moves
    // after 45 ticks and the brain moves on.
    assert!(
        s.longest_stuck < 600,
        "a bot stood stuck for {} ticks",
        s.longest_stuck
    );
    assert!(
        s.most_shooters <= 2,
        "{} shooters on Normal",
        s.most_shooters
    );
    assert_eq!(s.most_shooters, 2);
    for (i, (f, w)) in s.fired.iter().zip(&s.walked).enumerate() {
        assert!(
            *f > 0 && *w > 20.0,
            "bot {i} fired {f} ticks and walked {w} m"
        );
    }
}

#[test]
fn bot_soak_one_minute() {
    check_soak(&soak(3600));
}

/// The build spec's ten-minute soak.
#[test]
#[ignore = "soak: cargo test -p euc_gameplay_weapons --release --test arena -- --ignored bot_soak_ten_minutes"]
fn bot_soak_ten_minutes() {
    check_soak(&soak(36_000));
}
