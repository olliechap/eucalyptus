//! Squads, attack tokens, reaction time and aim error (BEH-07): a squad of six against a scripted
//! player who walks back and forth behind a wall.

use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef, WorldTransform};

const SOLDIER: &str = include_str!("../examples/combat.brain.ron");

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Arena {
    w: World,
    squad: Entity,
    members: Vec<Entity>,
    player: Entity,
}

/// Six soldiers at x = 0 looking along +X; the player walks z -12..12 at x = 24; a wall at x = 12
/// hides it from part of the squad part of the time.
fn arena(seed: u64, difficulty: Difficulty) -> Arena {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BehaviorPlugin.install(&mut w);
    w.insert_resource(BrainClock { tick: 0, seed });
    w.insert_resource(CombatTuning {
        difficulty,
        ..CombatTuning::default()
    });
    let asset = BrainAsset::cook(
        &BrainAssetDef::from_ron(SOLDIER).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap();
    let id = w
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    let wall = w.spawn();
    w.insert(wall, WorldTransform::at(wp(12.0, 2.0, 3.0)))
        .unwrap();
    w.insert(wall, RigidBody::fixed()).unwrap();
    w.insert(
        wall,
        Collider::new(ShapeRef::cuboid(Vec3::new(0.25, 2.0, 3.0))),
    )
    .unwrap();
    let squad = w.spawn();
    let members: Vec<Entity> = (0..6)
        .map(|i| {
            let e = w.spawn();
            w.insert(e, WorldTransform::at(wp(0.0, 0.0, -7.5 + 3.0 * i as f64)))
                .unwrap();
            w.insert(
                e,
                Perception {
                    look_dir: Vec3::new(1.0, 0.0, 0.0),
                    fov_deg: 150.0,
                    ..Perception::default()
                },
            )
            .unwrap();
            let mut brain = Brain::new(id);
            brain.squad = Some(squad);
            w.insert(e, brain).unwrap();
            e
        })
        .collect();
    w.insert(
        squad,
        Squad {
            members: members.clone(),
        },
    )
    .unwrap();
    let player = w.spawn();
    w.insert(player, WorldTransform::at(wp(24.0, 0.0, -12.0)))
        .unwrap();
    w.insert(
        player,
        Perceivable {
            faction: FactionId(1),
            ..Perceivable::default()
        },
    )
    .unwrap();
    Arena {
        w,
        squad,
        members,
        player,
    }
}

/// The player's z at `tick`: 4 m/s back and forth over 24 m.
fn player_z(tick: u64) -> f64 {
    let t = (tick % 720) as f64 / 60.0 * 4.0;
    if t < 24.0 {
        -12.0 + t
    } else {
        36.0 - t
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Tick {
    fire: Vec<bool>,
    seen: Vec<bool>,
    token: Vec<bool>,
    look: Vec<Option<WorldPos>>,
}

fn step(a: &mut Arena, tick: u64) -> Tick {
    a.w.insert(a.player, WorldTransform::at(wp(24.0, 0.0, player_z(tick))))
        .unwrap();
    a.w.run_schedule();
    let mut t = Tick {
        fire: vec![],
        seen: vec![],
        token: vec![],
        look: vec![],
    };
    for &m in &a.members {
        let actions = a.w.get::<BrainActions>(m).copied().unwrap_or_default();
        t.fire.push(actions.fire);
        t.look.push(actions.look_at);
        t.seen.push(
            a.w.get::<PerceptionMemory>(m)
                .and_then(|p| p.last_known(a.player).map(|r| r.visible))
                .unwrap_or(false),
        );
        t.token
            .push(a.w.get::<SquadMember>(m).is_some_and(|s| s.token));
    }
    t
}

fn run(seed: u64, difficulty: Difficulty, ticks: u64) -> Vec<Tick> {
    let mut a = arena(seed, difficulty);
    (0..ticks).map(|t| step(&mut a, t)).collect()
}

#[test]
fn shooters_never_exceed_the_attack_tokens() {
    for (difficulty, tokens) in [(Difficulty::Normal, 2), (Difficulty::Hard, 4)] {
        let ticks = run(11, difficulty, 1440);
        let mut most = 0;
        for (i, t) in ticks.iter().enumerate() {
            // A shooter fires at the player while it sees the player.
            let shooters = (0..6).filter(|&m| t.fire[m] && t.seen[m]).count();
            assert!(
                shooters <= tokens,
                "{difficulty:?} tick {i}: {shooters} shooters"
            );
            assert!(t.token.iter().filter(|&&x| x).count() <= tokens);
            for m in 0..6 {
                assert!(
                    !(t.fire[m] && t.seen[m]) || t.token[m],
                    "member {m} fired without a token"
                );
            }
            most = most.max(shooters);
        }
        assert_eq!(most, tokens, "{difficulty:?} never filled its tokens");
        // Suppressing: members without a token fire at the player's last known point while it
        // is out of their sight.
        assert!(ticks
            .iter()
            .any(|t| (0..6).any(|m| t.fire[m] && !t.seen[m])));
    }
}

#[test]
fn tokens_rotate_so_everyone_gets_a_turn() {
    let ticks = run(5, Difficulty::Normal, 1800);
    for m in 0..6 {
        let held = ticks.iter().filter(|t| t.token[m]).count();
        assert!(held > 60, "member {m} held a token for {held} ticks");
    }
}

/// From getting a token on a seen target to the first shot: the configured 280 ms ± 60 ms.
#[test]
fn reaction_time_follows_the_difficulty() {
    for (difficulty, tier) in [
        (Difficulty::Normal, DifficultyTier::NORMAL),
        (Difficulty::Hard, DifficultyTier::HARD),
    ] {
        let mut delays: Vec<f64> = Vec::new();
        for seed in 0..6 {
            let ticks = run(seed, difficulty, 1440);
            for m in 0..6 {
                let mut start: Option<usize> = None;
                for (i, t) in ticks.iter().enumerate() {
                    let ready = t.token[m] && t.seen[m];
                    match (start, ready, t.fire[m]) {
                        (None, true, false)
                            if i == 0 || !(ticks[i - 1].token[m] && ticks[i - 1].seen[m]) =>
                        {
                            start = Some(i)
                        }
                        (None, true, true)
                            if i == 0 || !(ticks[i - 1].token[m] && ticks[i - 1].seen[m]) =>
                        {
                            delays.push(0.0);
                        }
                        (Some(s), true, true) => {
                            delays.push((i - s) as f64);
                            start = None;
                        }
                        (Some(_), false, _) => start = None,
                        _ => {}
                    }
                    if !ready {
                        start = None;
                    }
                }
            }
        }
        let mean_ticks = f64::from(tier.reaction_mean_ms) * 0.06;
        let spread_ticks = f64::from(tier.reaction_spread_ms) * 0.06;
        assert!(
            delays.len() >= 30,
            "{difficulty:?}: {} samples",
            delays.len()
        );
        let mean = delays.iter().sum::<f64>() / delays.len() as f64;
        assert!(
            (mean - mean_ticks).abs() <= 2.0,
            "{difficulty:?}: mean {mean} ticks, want {mean_ticks}"
        );
        for d in &delays {
            assert!(
                (*d - mean_ticks).abs() <= 2.0 * spread_ticks + 2.0,
                "{difficulty:?}: {d} ticks"
            );
        }
    }
}

#[test]
fn reaction_and_aim_models() {
    let tier = DifficultyTier::NORMAL;
    let mut rng = Rng::stream(3, StreamId(9));
    let samples: Vec<u32> = (0..4000)
        .map(|_| tier.reaction_ticks(60.0, &mut rng))
        .collect();
    let mean = samples.iter().map(|&s| f64::from(s)).sum::<f64>() / 4000.0;
    let var = samples
        .iter()
        .map(|&s| (f64::from(s) - mean).powi(2))
        .sum::<f64>()
        / 4000.0;
    assert!((mean - 16.8).abs() < 0.3, "mean {mean}");
    assert!((var.sqrt() - 3.6).abs() < 0.4, "spread {}", var.sqrt());
    // The cone starts at 3°, settles to 0.5° over 1.5 s, and grows with crossing speed.
    assert_eq!(tier.aim_error_deg(0.0, 0.0), 3.0);
    assert!((tier.aim_error_deg(0.75, 0.0) - 1.75).abs() < 1e-5);
    assert_eq!(tier.aim_error_deg(5.0, 0.0), 0.5);
    assert!((tier.aim_error_deg(5.0, 0.5) - 2.5).abs() < 1e-5);
    // Aim error stays inside its cone, and spreads over it.
    let (from, at) = (wp(0.0, 1.6, 0.0), wp(20.0, 1.6, 5.0));
    let to = at.relative_to(from);
    let mut widest = 0.0f32;
    for _ in 0..500 {
        let p = aim_with_error(from, at, 3.0, &mut rng);
        let d = p.relative_to(from);
        let angle = (d.dot(to) / (d.length() * to.length()))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        assert!(angle <= 3.0 + 1e-3, "{angle}");
        widest = widest.max(angle);
    }
    assert!(widest > 2.7);
}

#[test]
fn aim_error_shrinks_on_target() {
    // Members' aim points scatter less the longer they hold the player in sight.
    let mut a = arena(2, Difficulty::Normal);
    let mut early = Vec::new();
    let mut late = Vec::new();
    let mut since = [0u32; 6];
    for tick in 0..1440 {
        let t = step(&mut a, tick);
        for (m, held) in since.iter_mut().enumerate() {
            if !(t.token[m] && t.seen[m]) {
                *held = 0;
                continue;
            }
            *held += 1;
            let Some(look) = t.look[m] else { continue };
            let eye = a.w.get::<WorldTransform>(a.members[m]).unwrap().position;
            let eye = eye.offset(Vec3::new(0.0, 1.6, 0.0));
            let aim =
                a.w.get::<PerceptionMemory>(a.members[m])
                    .unwrap()
                    .last_known(a.player)
                    .unwrap()
                    .aim_point;
            let want = aim.relative_to(eye);
            let got = look.relative_to(eye);
            let angle = (want.normalize_or_zero().dot(got.normalize_or_zero()))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
            match *held {
                1..=10 => early.push(angle),
                100.. => late.push(angle),
                _ => {}
            }
        }
    }
    let avg = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    assert!(
        early.len() > 20 && late.len() > 20,
        "{} early {} late",
        early.len(),
        late.len()
    );
    assert!(
        avg(&late) < avg(&early) * 0.75,
        "early {} late {}",
        avg(&early),
        avg(&late)
    );
}

#[test]
fn same_seed_same_fight_and_difficulty_changes_only_tuning() {
    assert_eq!(
        run(9, Difficulty::Normal, 600),
        run(9, Difficulty::Normal, 600)
    );
    assert_ne!(
        run(9, Difficulty::Normal, 600),
        run(10, Difficulty::Normal, 600)
    );
    // Roles and the squad's shooter count.
    let mut a = arena(1, Difficulty::Normal);
    for t in 0..240 {
        step(&mut a, t);
    }
    let roles: Vec<SquadRole> = a
        .members
        .iter()
        .map(|m| a.w.get::<SquadMember>(*m).unwrap().role)
        .collect();
    assert_eq!(
        roles,
        [
            SquadRole::Leader,
            SquadRole::Rifleman,
            SquadRole::Flanker,
            SquadRole::Suppressor,
            SquadRole::Rifleman,
            SquadRole::Flanker
        ]
    );
    let holders = a.w.resource::<AttackTokens>().unwrap().holders(a.player);
    assert!(holders.len() <= 2);
    assert!(a.w.get::<SquadMember>(a.members[0]).unwrap().squad == Some(a.squad));
}

#[test]
fn targets_spread_over_the_squad() {
    // Two players in sight: the squad splits between them rather than piling on one.
    let mut a = arena(4, Difficulty::Normal);
    let other = a.w.spawn();
    a.w.insert(other, WorldTransform::at(wp(20.0, 0.0, -14.0)))
        .unwrap();
    a.w.insert(
        other,
        Perceivable {
            faction: FactionId(1),
            ..Perceivable::default()
        },
    )
    .unwrap();
    a.w.insert(a.player, WorldTransform::at(wp(20.0, 0.0, 14.0)))
        .unwrap();
    for _ in 0..120 {
        a.w.run_schedule();
    }
    let on = |t: Entity| {
        a.members
            .iter()
            .filter(|m| a.w.get::<SquadMember>(**m).unwrap().target == Some(t))
            .count()
    };
    assert_eq!((on(a.player), on(other)), (3, 3));
    let tokens = a.w.resource::<AttackTokens>().unwrap();
    assert_eq!(
        tokens.holders(a.player).len() + tokens.holders(other).len(),
        4
    );
}

#[test]
fn settings_file_and_cvars_set_the_attack_tokens() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let d = CombatTuning::from_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!((d.tiers[1].attack_tokens, d.tiers[2].attack_tokens), (2, 4));
    let mut saved = Values::new();
    saved.set("ai.attack_tokens.normal", SettingValue::Int(3));
    let t = CombatTuning::from_settings(&catalogue.resolve(&saved, None));
    assert_eq!(t.tier().attack_tokens, 3);
    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars.set("ai.attack_tokens.hard", "i64", &6i64).unwrap();
    let mut c = CombatTuning::default();
    c.apply_cvars(&cvars);
    assert_eq!(c.tiers[2].attack_tokens, 6);
}

fn traced_run(trace: bool, ticks: u64) -> (Vec<Tick>, Option<BrainTrace>, Arena) {
    let mut a = arena(21, Difficulty::Normal);
    if trace {
        let mut brain = *a.w.get::<Brain>(a.members[0]).unwrap();
        brain.flags.set(BrainFlags::DEBUG_TRACE, true);
        a.w.insert(a.members[0], brain).unwrap();
    }
    let ticks: Vec<Tick> = (0..ticks).map(|t| step(&mut a, t)).collect();
    let trace = a.w.get::<BrainTrace>(a.members[0]).cloned();
    (ticks, trace, a)
}

#[test]
fn traces_are_stable_and_change_nothing() {
    let (plain, none, _) = traced_run(false, 600);
    assert!(none.is_none(), "an untraced brain records nothing");
    let (ticks, trace, mut a) = traced_run(true, 600);
    assert_eq!(ticks, plain, "tracing does not change what brains do");
    let trace = trace.unwrap();
    assert_eq!(trace.records.len(), 600);
    assert!(a.members[1..]
        .iter()
        .all(|m| a.w.get::<BrainTrace>(*m).is_none()));
    // The calm-to-combat transition, the token's branch and its task are all in it.
    let all: Vec<&BrainTraceRecord> = trace.records.iter().collect();
    assert!(all
        .iter()
        .any(|r| r.transitions == [("calm".to_string(), "combat".to_string())]));
    assert!(all
        .iter()
        .any(|r| r.nodes.iter().any(|n| n.ends_with("engage"))));
    assert!(all
        .iter()
        .any(|r| r.nodes.iter().any(|n| n.contains("if attack_token IsSet"))));
    assert!(all.iter().any(|r| r.actions.fire && r.token == Some(true)));
    assert_eq!(all[0].role.as_deref(), Some("Leader"));
    // The same run traces the same records.
    let (_, again, _) = traced_run(true, 600);
    assert_eq!(again.unwrap(), trace);
    // Inspection and debug draw read the same state.
    let inspected = inspect_brain(&a.w, a.members[0]).unwrap();
    assert_eq!(inspected.asset, "example_soldier");
    assert_eq!(inspected.state.as_deref(), Some("combat"));
    assert!(inspected.traced);
    assert_eq!(inspected.blackboard.len(), 4);
    assert_eq!(inspected.blackboard[0].key, "attack_token");
    assert!(inspected
        .perception
        .iter()
        .any(|p| p.target == a.player.to_bits()));
    let mut draw = euc_diagnostics::DebugDraw::new();
    debug_draw(&mut a.w, WorldPos::ORIGIN, &mut draw);
    assert!(draw.lines().len() >= 2, "{} lines", draw.lines().len());
}

/// FNV-1a 64 over 600 ticks of `step`'s records: fire, seen, token, and look as f64 bits.
fn combat_digest() -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        for b in v.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for t in run(7, Difficulty::Normal, 600) {
        for i in 0..t.fire.len() {
            mix(u64::from(t.fire[i]) | u64::from(t.seen[i]) << 1 | u64::from(t.token[i]) << 2);
            match t.look[i] {
                Some(p) => {
                    mix(1);
                    mix(p.0.x.to_bits());
                    mix(p.0.y.to_bits());
                    mix(p.0.z.to_bits());
                }
                None => mix(0),
            }
        }
    }
    h
}

/// Brains without a utility set decide exactly as before the decide passes (BEH-11): the digest
/// was printed on the base commit 6fc9317a, before the passes existed.
#[test]
fn combat_decisions_match_the_base_commit() {
    let digest = combat_digest();
    println!("combat digest {digest:#018x}");
    assert_eq!(digest, BASE_COMBAT_DIGEST);
}

const BASE_COMBAT_DIGEST: u64 = 0x387c_0df2_3f57_5abf;
