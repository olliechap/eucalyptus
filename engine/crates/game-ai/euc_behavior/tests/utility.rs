//! Utility sets (BEH-11): response curves by column, scoring (R3), dual-utility selection with
//! inertia and commitment (R4), missing inputs, cook refusals, the batch equal to one brain at a
//! time, utility states hosting option trees, the threat keys, and `bench_utility_12x4`.

use std::sync::Arc;

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, WorldTransform};

mod utility_world;
use utility_world::*;

struct Brainlet {
    bb: Blackboard,
    perception: Option<PerceptionMemory>,
    pos: Option<WorldPos>,
    state: UtilityState,
}

impl Brainlet {
    fn new(l: &Arc<BbLayout>) -> Self {
        Self {
            bb: Blackboard::new(l.clone()),
            perception: None,
            pos: None,
            state: UtilityState::default(),
        }
    }

    fn view(&self, i: usize, tick: u64) -> UtilityView<'_> {
        UtilityView {
            entity: ent(i as u64 + 1),
            tick,
            bb: &self.bb,
            perception: self.perception.as_ref(),
            pos: self.pos,
            state: &self.state,
        }
    }
}

fn score_one(set: &UtilitySet, reg: &BtTaskRegistry, b: &Brainlet, tick: u64) -> Vec<f32> {
    UtilityBatch::default()
        .score(set, reg, 1, |_| b.view(0, tick))
        .to_vec()
}

fn record(target: Entity, at: WorldPos, awareness: Awareness) -> TargetMemory {
    TargetMemory {
        target,
        last_pos: at,
        last_vel: Vec3::ZERO,
        last_seen_tick: 0,
        last_checked_tick: 0,
        confidence: 1.0,
        meter: 1.0,
        awareness,
        sense: SenseKind::Hearing,
        visible: false,
        aim_point: at,
    }
}

#[test]
fn curve_columns_match_scalar_eval() {
    let curves = [
        ResponseCurve::Linear { m: 1.0, b: 0.0 },
        ResponseCurve::Linear { m: -2.5, b: 1.25 },
        ResponseCurve::Logistic { k: 10.0, x0: 0.5 },
        ResponseCurve::Logistic { k: -3.0, x0: 0.2 },
        ResponseCurve::Exponential { k: 2.0 },
        ResponseCurve::Exponential { k: 0.3 },
        ResponseCurve::Piecewise(vec![(0.0, 0.0), (0.3, 0.0), (0.33, 1.0)]),
        ResponseCurve::Piecewise(vec![(0.0, 0.4), (0.15, 1.0), (0.85, 1.0), (1.0, 0.0)]),
    ];
    let mut rng = Rng::stream(1, StreamId(2));
    let mut xs: Vec<f32> = vec![
        0.0,
        1.0,
        -1e30,
        1e30,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    while xs.len() < 10_000 {
        xs.push(rng.f32() * 4.0 - 1.5);
    }
    for c in &curves {
        let mut col = xs.clone();
        c.eval_column(&mut col);
        for (x, y) in xs.iter().zip(&col) {
            assert_eq!(c.eval(*x).to_bits(), y.to_bits(), "{c:?} at {x}");
        }
    }
}

#[test]
fn curves_validate() {
    let refused = [
        ResponseCurve::Linear {
            m: f32::NAN,
            b: 0.0,
        },
        ResponseCurve::Logistic {
            k: f32::INFINITY,
            x0: 0.0,
        },
        ResponseCurve::Exponential { k: -1.0 },
        ResponseCurve::Piecewise(vec![]),
        ResponseCurve::Piecewise((0..9).map(|i| (i as f32, 0.5)).collect()),
        ResponseCurve::Piecewise(vec![(0.5, 0.0), (0.2, 1.0)]),
        ResponseCurve::Piecewise(vec![(0.0, 1.5)]),
    ];
    for c in &refused {
        assert!(c.validate().is_err(), "{c:?} is refused");
    }
    let def = BrainAssetDef::from_ron(include_str!("../examples/civilian.brain.ron")).unwrap();
    let mut n = 0;
    for (_, set) in &def.utility {
        for o in &set.options {
            for c in &o.considerations {
                c.curve.validate().unwrap();
                n += 1;
            }
        }
    }
    assert_eq!(n, 4, "the example civilian's four curves");
}

#[test]
fn compensation_and_weight_follow_r3() {
    let reg = BtTaskRegistry::new();
    let l = layout(&[("k", BbType::F32)]);
    let mut b = Brainlet::new(&l);
    let k = l.key::<f32>("k").unwrap();
    b.bb.set(k, 0.5);
    let key = || con(UtilityInput::Key("k".into()));
    let set = cook(
        &set_def(
            vec![
                opt("one", 0, 1.0, vec![key()]),
                opt("four", 0, 1.0, vec![key(), key(), key(), key()]),
                opt("half", 0, 0.5, vec![key(), key(), key(), key()]),
                opt("none", 0, 0.75, vec![]),
            ],
            1,
            0.1,
        ),
        &l,
        &reg,
    );
    let s = score_one(&set, &reg, &b, 0);
    let c: f32 = 0.6875;
    let four = 1.0f32 * c * c * c * c;
    assert!(s[0] == 0.5);
    assert!(s[1] == four, "{} vs {four}", s[1]);
    assert!(s[2] == 0.5 * four);
    assert!(s[3] == 0.75);
}

fn ranked(ranks: &[u8], top_n: u8, inertia: f32) -> UtilitySet {
    let reg = BtTaskRegistry::new();
    let l = layout(&[]);
    let options = ranks
        .iter()
        .enumerate()
        .map(|(i, r)| opt(&format!("o{i}"), *r, 1.0, vec![]))
        .collect();
    cook(&set_def(options, top_n, inertia), &l, &reg)
}

#[test]
fn dual_utility_takes_the_top_rank_then_the_weighted_top_n() {
    let mut rng = Rng::stream(5, StreamId(5));
    let set = ranked(&[0, 1], 1, 0.0);
    let mut st = UtilityState::default();
    let pick = set
        .select(&[0.9, 0.1], &mut st, false, 0, &mut rng)
        .unwrap();
    assert_eq!(pick.option, 1, "rank 1 at 0.1 beats rank 0 at 0.9");
    let mut st = UtilityState::default();
    let pick = set
        .select(&[0.9, 0.0], &mut st, false, 0, &mut rng)
        .unwrap();
    assert_eq!(pick.option, 0, "a rank at 0 does not count");

    let set = ranked(&[0, 0, 0], 2, 0.0);
    let mut counts = [0u32; 3];
    for _ in 0..10_000 {
        let mut st = UtilityState::default();
        let p = set
            .select(&[0.6, 0.3, 0.1], &mut st, false, 0, &mut rng)
            .unwrap();
        counts[usize::from(p.option)] += 1;
    }
    let pct = |n: u32| f64::from(n) / 100.0;
    assert!((pct(counts[0]) - 66.67).abs() <= 1.5, "{counts:?}");
    assert!((pct(counts[1]) - 33.33).abs() <= 1.5, "{counts:?}");
    assert_eq!(counts[2], 0);

    let set = ranked(&[0, 0, 0], 1, 0.0);
    let mut st = UtilityState::default();
    let p = set
        .select(&[0.4, 0.4, 0.4], &mut st, false, 0, &mut rng)
        .unwrap();
    assert_eq!(p.option, 0, "a tie goes to the lower index");
    let mut st = UtilityState::default();
    assert_eq!(
        set.select(&[0.0, 0.0, 0.0], &mut st, false, 0, &mut rng),
        None
    );
    assert_eq!(st.current, None);
}

#[test]
fn inertia_and_commitment() {
    let mut rng = Rng::stream(6, StreamId(6));
    let set = ranked(&[0, 0], 1, 0.1);
    let mut st = UtilityState::default();
    let p = set
        .select(&[0.5, 0.1], &mut st, false, 1, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 0,
            start: true
        }
    );
    let p = set
        .select(&[0.5, 0.54], &mut st, true, 2, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 0,
            start: false
        },
        "inertia keeps A"
    );
    assert_eq!(st.last_chosen[0], 1, "a kept option keeps its last_chosen");
    let p = set
        .select(&[0.5, 0.56], &mut st, true, 3, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 1,
            start: true
        },
        "B beats A with inertia"
    );
    assert_eq!(st.last_chosen[1], 3);
    // A finished option restarts.
    let mut st = UtilityState {
        current: Some(0),
        ..UtilityState::default()
    };
    let p = set
        .select(&[0.5, 0.4], &mut st, false, 4, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 0,
            start: true
        }
    );
    // A running option whose rank bucket loses is left.
    let set = ranked(&[0, 0, 1], 1, 0.1);
    let mut st = UtilityState {
        current: Some(0),
        ..UtilityState::default()
    };
    let p = set
        .select(&[0.5, 0.1, 0.2], &mut st, true, 5, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 2,
            start: true
        }
    );
    // With top_n 2, a running option still in the top 2 is kept with no draw.
    let set = ranked(&[0, 0, 0], 2, 0.1);
    let mut st = UtilityState {
        current: Some(0),
        ..UtilityState::default()
    };
    let untouched = rng.clone();
    let p = set
        .select(&[0.45, 0.5, 0.1], &mut st, true, 6, &mut rng)
        .unwrap();
    assert_eq!(
        p,
        UtilityPick {
            option: 0,
            start: false
        }
    );
    assert_eq!(rng.next_u64(), untouched.clone().next_u64(), "no rng draw");
}

struct NanScorer;

impl UtilityScorer for NanScorer {
    fn score(&self, _: &UtilityView<'_>) -> f32 {
        f32::NAN
    }
}

#[test]
fn missing_inputs_score_their_missing_value() {
    let mut reg = BtTaskRegistry::new();
    reg.register_scorer("nan", NanScorer);
    let l = layout(&[("home", BbType::Pos)]);
    for missing in [0.0f32, 0.7] {
        let c = |input| ConsiderationDef {
            missing,
            ..con(input)
        };
        let set = cook(
            &set_def(
                vec![
                    opt("threat", 0, 1.0, vec![c(UtilityInput::ThreatDistance)]),
                    opt(
                        "home",
                        0,
                        1.0,
                        vec![c(UtilityInput::DistanceTo("home".into()))],
                    ),
                    opt(
                        "threat_no_pos",
                        0,
                        1.0,
                        vec![c(UtilityInput::ThreatDistance)],
                    ),
                    opt("since", 0, 1.0, vec![c(UtilityInput::TicksSinceChosen)]),
                    opt("nan", 0, 1.0, vec![c(UtilityInput::Scorer("nan".into()))]),
                ],
                1,
                0.1,
            ),
            &l,
            &reg,
        );
        // No perception, no position, nothing chosen, a NaN scorer.
        let b = Brainlet::new(&l);
        let s = score_one(&set, &reg, &b, 10);
        assert!(s.iter().all(|x| x.to_bits() == missing.to_bits()), "{s:?}");
        // A record but no position: ThreatDistance is still missing.
        let mut b = Brainlet::new(&l);
        b.perception = Some(PerceptionMemory {
            records: vec![record(ent(9), wp(3.0, 0.0, 0.0), Awareness::Alerted)],
        });
        let s = score_one(&set, &reg, &b, 10);
        assert_eq!(s[2].to_bits(), missing.to_bits());
    }
}

/// An observer at the origin looking along +X, with a brain and its memory, in a physics world.
fn arena() -> (World, Entity) {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BehaviorPlugin.install(&mut w);
    let obs = w.spawn();
    w.insert(obs, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        obs,
        Perception {
            look_dir: Vec3::new(1.0, 0.0, 0.0),
            ..Perception::default()
        },
    )
    .unwrap();
    (w, obs)
}

fn shooter(w: &mut World, at: WorldPos) -> Entity {
    let t = w.spawn();
    w.insert(t, WorldTransform::at(at)).unwrap();
    w.insert(
        t,
        Perceivable {
            faction: FactionId(1),
            visibility: 0.0,
            ..Perceivable::default()
        },
    )
    .unwrap();
    t
}

fn bang(w: &mut World, from: Entity, at: WorldPos) {
    w.send_event(GameplayLoudness {
        pos: at,
        radius_m: 80.0,
        kind: LoudnessKind::Gunshot,
        source: Some(from),
        tick: 0,
    });
}

#[test]
fn inputs_read_only_what_the_brain_perceived() {
    let reg = BtTaskRegistry::new();
    let l = layout(&[]);
    let raw = |input, hi| ConsiderationDef {
        range: (0.0, hi),
        ..con(input)
    };
    let set = cook(
        &set_def(
            vec![
                opt("d", 0, 1.0, vec![raw(UtilityInput::ThreatDistance, 100.0)]),
                opt("a", 0, 1.0, vec![raw(UtilityInput::ThreatAwareness, 3.0)]),
            ],
            1,
            0.1,
        ),
        &l,
        &reg,
    );
    // Two worlds alike but for the target's true position after it was heard.
    let setup = || {
        let (mut w, obs) = arena();
        let t = shooter(&mut w, wp(-20.0, 0.0, 0.0));
        bang(&mut w, t, wp(-20.0, 1.0, 0.0));
        w.run_schedule();
        w.run_schedule();
        (w, obs, t)
    };
    let scores = |w: &World, obs: Entity| {
        let mut b = Brainlet::new(&l);
        b.perception = w.get::<PerceptionMemory>(obs).cloned();
        b.pos = w.get::<WorldTransform>(obs).map(|t| t.position);
        score_one(&set, &reg, &b, 0)
    };
    let (mut w, obs, t) = setup();
    let (mut still, still_obs, _) = setup();
    let before = scores(&w, obs);
    assert!(before[0] > 0.0 && before[1] > 0.0, "{before:?}");
    // The target moves 30 m with no new percept: its inputs follow only the brain's memory, the
    // same as where it stood still (awareness decays alike in both).
    w.insert(t, WorldTransform::at(wp(-50.0, 0.0, 0.0)))
        .unwrap();
    for _ in 0..2 {
        w.run_schedule();
        still.run_schedule();
    }
    let after = scores(&w, obs);
    assert_eq!(after, scores(&still, still_obs), "ground truth is not read");
    assert_eq!(
        after[0], before[0],
        "the distance is to the remembered point"
    );
    // A fresh noise from the new place changes them.
    bang(&mut w, t, wp(-50.0, 1.0, 0.0));
    w.run_schedule();
    w.run_schedule();
    let heard = scores(&w, obs);
    assert_ne!(heard[0], before[0]);
    assert_ne!(heard[1], after[1]);
}

/// One way to break a set definition.
type Edit = Box<dyn Fn(&mut UtilitySetDef)>;

#[test]
fn utility_sets_refuse_bad_definitions() {
    let mut reg = BtTaskRegistry::new();
    reg.register_scorer("ok", NanScorer);
    let l = layout(&[("f", BbType::F32), ("p", BbType::Pos), ("i", BbType::I32)]);
    let good = || {
        set_def(
            vec![opt("a", 0, 1.0, vec![con(UtilityInput::Key("f".into()))])],
            1,
            0.1,
        )
    };
    try_cook(&good(), &l, &reg).unwrap();
    let edits: Vec<(&str, Edit)> = vec![
        ("no options", Box::new(|d| d.options.clear())),
        (
            "33 options",
            Box::new(|d| {
                d.options = (0..33)
                    .map(|i| opt(&format!("o{i}"), 0, 1.0, vec![]))
                    .collect()
            }),
        ),
        (
            "9 considerations",
            Box::new(|d| d.options[0].considerations = vec![con(UtilityInput::Key("f".into())); 9]),
        ),
        (
            "a duplicate name",
            Box::new(|d| d.options.push(opt("a", 0, 1.0, vec![]))),
        ),
        (
            "an unknown tree",
            Box::new(|d| d.options[0].tree = "nope".into()),
        ),
        (
            "a Pos key as a number",
            Box::new(|d| d.options[0].considerations[0].input = UtilityInput::Key("p".into())),
        ),
        (
            "an unknown key",
            Box::new(|d| d.options[0].considerations[0].input = UtilityInput::Key("q".into())),
        ),
        (
            "DistanceTo a number",
            Box::new(|d| {
                d.options[0].considerations[0].input = UtilityInput::DistanceTo("i".into())
            }),
        ),
        (
            "an unregistered scorer",
            Box::new(|d| {
                d.options[0].considerations[0].input = UtilityInput::Scorer("nope".into())
            }),
        ),
        (
            "a range out of order",
            Box::new(|d| d.options[0].considerations[0].range = (1.0, 1.0)),
        ),
        (
            "a range not finite",
            Box::new(|d| d.options[0].considerations[0].range = (0.0, f32::INFINITY)),
        ),
        (
            "missing above 1",
            Box::new(|d| d.options[0].considerations[0].missing = 1.5),
        ),
        (
            "a bad curve",
            Box::new(|d| {
                d.options[0].considerations[0].curve = ResponseCurve::Exponential { k: -1.0 }
            }),
        ),
        ("a weight above 1", Box::new(|d| d.options[0].weight = 2.0)),
        ("a weight NaN", Box::new(|d| d.options[0].weight = f32::NAN)),
        ("inertia above 1", Box::new(|d| d.inertia = 1.5)),
        ("top_n 0", Box::new(|d| d.top_n = 0)),
        ("top_n 9", Box::new(|d| d.top_n = 9)),
    ];
    assert!(edits.len() >= 13);
    for (why, edit) in &edits {
        let mut d = good();
        edit(&mut d);
        assert!(try_cook(&d, &l, &reg).is_err(), "{why} is refused");
    }
}

/// A scorer reading the brain's own blackboard, as games' scorers do.
struct HalfOfF0;

impl UtilityScorer for HalfOfF0 {
    fn score(&self, view: &UtilityView<'_>) -> f32 {
        match view.bb.get_dyn(0) {
            Some(BbDyn::F32(x)) => x * 0.5,
            _ => f32::NAN,
        }
    }
}

/// Every input kind over 12 options; 1,000 brains with memory on some and positions on all but 50.
fn mixed(reg: &BtTaskRegistry) -> (UtilitySet, Vec<Brainlet>) {
    let mut keys: Vec<(String, BbType)> = (0..12).map(|i| (format!("f{i}"), BbType::F32)).collect();
    keys.push(("home".into(), BbType::Pos));
    keys.push(("e".into(), BbType::Entity));
    keys.push(("flag".into(), BbType::Bool));
    let refs: Vec<(&str, BbType)> = keys.iter().map(|(n, t)| (n.as_str(), *t)).collect();
    let l = layout(&refs);
    let inputs = |i: usize, j: usize| match (i + j) % 8 {
        0 => UtilityInput::Key(format!("f{}", (i * 3 + j) % 12)),
        1 => UtilityInput::DistanceTo("home".into()),
        2 => UtilityInput::ThreatAwareness,
        3 => UtilityInput::ThreatDistance,
        4 => UtilityInput::TicksSinceChosen,
        5 => UtilityInput::Scorer("half".into()),
        6 => UtilityInput::Key("e".into()),
        _ => UtilityInput::Key("flag".into()),
    };
    let options = (0..12)
        .map(|i| {
            let cons = (0..1 + i % 4)
                .map(|j| ConsiderationDef {
                    input: inputs(i, j),
                    range: if (i + j) % 8 == 1 || (i + j) % 8 == 3 {
                        (0.0, 80.0)
                    } else if (i + j) % 8 == 4 {
                        (0.0, 600.0)
                    } else {
                        (0.0, 3.0 - (j as f32) * 0.5)
                    },
                    curve: curve(i + j),
                    missing: ((i * 7 + j) % 5) as f32 * 0.2,
                })
                .collect();
            opt(
                &format!("o{i}"),
                (i % 3 == 0) as u8,
                0.25 + (i % 4) as f32 * 0.25,
                cons,
            )
        })
        .collect();
    let set = cook(&set_def(options, 3, 0.1), &l, reg);
    let mut rng = Rng::stream(9, StreamId(9));
    let (f, home, e, flag) = (
        |i: usize| l.key::<f32>(&format!("f{i}")).unwrap(),
        l.index("home").unwrap(),
        l.index("e").unwrap(),
        l.key::<bool>("flag").unwrap(),
    );
    let brains = (0..1000)
        .map(|i| {
            let mut b = Brainlet::new(&l);
            for k in 0..12 {
                b.bb.set(f(k), rng.f32() * 3.0);
            }
            let at = |rng: &mut Rng| {
                wp(
                    f64::from(rng.f32()) * 100.0 - 50.0,
                    0.0,
                    f64::from(rng.f32()) * 100.0 - 50.0,
                )
            };
            b.bb.set_dyn(home, BbDyn::Pos(at(&mut rng))).unwrap();
            if i % 3 == 0 {
                b.bb.set_dyn(e, BbDyn::Entity(Some(ent(77)))).unwrap();
            }
            b.bb.set(flag, i % 2 == 0);
            if i >= 50 {
                b.pos = Some(at(&mut rng));
            }
            if i % 4 != 0 {
                let lvl = [
                    Awareness::Unaware,
                    Awareness::Suspicious,
                    Awareness::Alerted,
                    Awareness::Combat,
                ][i % 4];
                b.perception = Some(PerceptionMemory {
                    records: vec![record(ent(5), at(&mut rng), lvl)],
                });
            }
            b.state.last_chosen = (0..12)
                .map(|o| {
                    if (i + o) % 5 == 0 {
                        u64::MAX
                    } else {
                        rng.range_u32(0..900) as u64
                    }
                })
                .collect();
            b
        })
        .collect();
    (set, brains)
}

#[test]
fn batched_scoring_equals_one_at_a_time() {
    let mut reg = BtTaskRegistry::new();
    reg.register_scorer("half", HalfOfF0);
    let (set, brains) = mixed(&reg);
    let n = set.len();
    let tick = 1000;
    let all = UtilityBatch::default()
        .score(&set, &reg, brains.len(), |i| brains[i].view(i, tick))
        .to_vec();
    assert!(all.iter().any(|s| *s > 0.0));
    for (i, b) in brains.iter().enumerate() {
        let one = score_one(&set, &reg, b, tick);
        let a: Vec<u32> = all[i * n..(i + 1) * n]
            .iter()
            .map(|x| x.to_bits())
            .collect();
        let o: Vec<u32> = one.iter().map(|x| x.to_bits()).collect();
        assert_eq!(a, o, "brain {i}");
    }
    let mut batch = UtilityBatch::default();
    let mut rng = Rng::stream(4, StreamId(4));
    let mut at = 0;
    let mut split = Vec::new();
    while at < brains.len() {
        let len = (rng.range_u32(1..98) as usize).min(brains.len() - at);
        split
            .extend_from_slice(batch.score(&set, &reg, len, |k| brains[at + k].view(at + k, tick)));
        at += len;
    }
    assert!(
        split
            .iter()
            .zip(&all)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "groups"
    );
    // Selection from the same scores and the same stream picks the same.
    let pick = |scores: &[f32]| {
        let mut out = Vec::new();
        for (i, b) in brains.iter().enumerate() {
            let mut st = b.state.clone();
            let mut r = Rng::stream(3, StreamId(i as u64));
            out.push(set.select(
                &scores[i * n..(i + 1) * n],
                &mut st,
                i % 2 == 0,
                tick,
                &mut r,
            ));
        }
        out
    };
    assert_eq!(pick(&all), pick(&split));
}

const HOSTED: &str = r#"(
    version: 2,
    name: "hosted",
    blackboard: [(name: "c", type: F32), (name: "w", type: F32), (name: "leave", type: Bool)],
    trees: [
        ("cower", Task(name: "cower", params: {"ticks": Num(1000)})),
        ("wait", Task(name: "wait", params: {"ticks": Num(2)})),
        ("rest", Task(name: "wait", params: {"ticks": Num(1000)})),
    ],
    utility: [("pick", (options: [
        (name: "cower", tree: "cower", considerations: [(input: Key("c"))]),
        (name: "wait", tree: "wait", considerations: [(input: Key("w"))]),
    ]))],
    machine: Some((initial: "u", states: [
        (name: "u", utility: Some("pick"), transitions: [
            (to: "other", when: Key(key: "leave", op: IsSet)),
            (to: "done", when: TreeDone(Success)),
        ]),
        (name: "other", tree: Some("rest")),
        (name: "done", tree: Some("rest")),
    ])),
)"#;

struct One {
    asset: BrainAsset,
    bb: Blackboard,
    actions: BrainActions,
    rt: BrainRuntime,
    tick: u64,
    perception: Option<PerceptionMemory>,
}

impl One {
    fn new(text: &str) -> Self {
        let asset = BrainAsset::cook(
            &BrainAssetDef::from_ron(text).unwrap(),
            &BtTaskRegistry::new(),
        )
        .unwrap();
        Self {
            bb: Blackboard::new(asset.layout.clone()),
            rt: BrainRuntime::new(&asset, 7, ent(1)),
            asset,
            actions: BrainActions::default(),
            tick: 0,
            perception: None,
        }
    }

    fn set_f(&mut self, key: &str, v: f32) {
        let k = self.asset.layout.key::<f32>(key).unwrap();
        self.bb.begin_tick(self.tick);
        self.bb.set(k, v);
    }

    fn think(&mut self) -> Option<BtStatus> {
        let reg = BtTaskRegistry::new();
        let r = think(
            &self.asset,
            &reg,
            ThinkParts {
                entity: ent(1),
                tick: self.tick,
                bb: &mut self.bb,
                squad_bb: None,
                actions: &mut self.actions,
                perception: self.perception.as_ref(),
                outcomes: &[],
                runtime: &mut self.rt,
                tracing: true,
                pos: Some(wp(0.0, 1.6, 0.0)),
                tier: None,
            },
        );
        self.tick += 1;
        r
    }

    fn state(&self) -> &str {
        let m = self.asset.machine.as_ref().unwrap();
        &m.states[usize::from(self.rt.leaf.unwrap())].name
    }
}

#[test]
fn utility_states_run_their_option_trees() {
    let mut b = One::new(HOSTED);
    b.set_f("c", 1.0);
    b.think();
    assert_eq!(b.rt.utility[0].current, Some(0));
    assert!(b.actions.crouch, "cower runs");
    // Switching away from cower aborts it.
    b.set_f("c", 0.0);
    b.set_f("w", 1.0);
    assert_eq!(b.think(), Some(BtStatus::Running));
    assert_eq!(b.rt.utility[0].current, Some(1));
    assert!(!b.actions.crouch, "the abort cleared crouch");
    assert!(b
        .rt
        .trace
        .iter()
        .any(|(_, t)| matches!(t, BtTrace::Abort(_))));
    // wait (2 ticks) finishes: the result is the state's, and TreeDone(Success) fires next think.
    b.think();
    assert_eq!(b.think(), Some(BtStatus::Success));
    assert_eq!(b.state(), "u");
    b.think();
    assert_eq!(b.state(), "done", "TreeDone from a utility state");

    // A finished option restarts with its tree reset (no TreeDone transition this time).
    let text = HOSTED.replace("(to: \"done\", when: TreeDone(Success)),", "");
    let mut b = One::new(&text);
    b.set_f("w", 1.0);
    for _ in 0..3 {
        b.think();
    }
    assert_eq!(b.rt.state_status[0], Some(BtStatus::Success));
    let chosen = b.rt.utility[0].last_chosen[1];
    b.rt.trace.clear();
    assert_eq!(b.think(), Some(BtStatus::Running));
    assert!(b.rt.utility[0].last_chosen[1] > chosen, "restarted");
    assert!(matches!(b.rt.trace.first(), Some((_, BtTrace::Start(_)))));

    // Leaving the state aborts the running option and clears `current`.
    b.set_f("w", 0.0);
    b.set_f("c", 1.0);
    b.think();
    assert!(b.actions.crouch);
    let k = b.asset.layout.key::<bool>("leave").unwrap();
    b.bb.begin_tick(b.tick);
    b.bb.set(k, true);
    b.think();
    assert_eq!(b.state(), "other");
    assert!(!b.actions.crouch, "cower aborted");
    assert_eq!(b.rt.utility[0].current, None);
}

#[test]
fn a_state_hosts_a_tree_or_a_set() {
    let reg = BtTaskRegistry::new();
    let both = HOSTED.replace(
        "(name: \"u\", utility: Some(\"pick\"),",
        "(name: \"u\", utility: Some(\"pick\"), tree: Some(\"rest\"),",
    );
    assert!(BrainAsset::cook(&BrainAssetDef::from_ron(&both).unwrap(), &reg).is_err());
    let unknown = HOSTED.replace("utility: Some(\"pick\")", "utility: Some(\"nope\")");
    assert!(BrainAsset::cook(&BrainAssetDef::from_ron(&unknown).unwrap(), &reg).is_err());
    // A parent tree with a child utility state: the child's set runs.
    let nested = HOSTED
        .replace("initial: \"u\", states: [", "initial: \"top\", states: [(name: \"top\", tree: Some(\"rest\"), initial: Some(\"u\")),")
        .replace("(name: \"u\", utility", "(name: \"u\", parent: Some(\"top\"), utility");
    let a = BrainAsset::cook(&BrainAssetDef::from_ron(&nested).unwrap(), &reg).unwrap();
    let m = a.machine.as_ref().unwrap();
    let leaf = m.descend(m.initial);
    assert_eq!(m.running_host(leaf), Some((leaf, StateHost::Utility(0))));
    assert_eq!(m.running_tree(leaf), None);
}

const KEYED: &str = r#"(
    version: 2,
    name: "keyed",
    blackboard: [
        (name: "threat", type: Entity),
        (name: "threat_level", type: I32),
        (name: "threat_pos", type: Pos),
        (name: "fled", type: I32),
    ],
    trees: [("t", Selector([
        Condition(key: "threat_level", op: Ge, value: 2.0, abort: LowerPriority,
            child: Task(name: "set", params: {"key": Key("fled"), "value": Num(1)})),
        Task(name: "wait", params: {"ticks": Num(1000000)}),
    ]))],
)"#;

#[test]
fn threat_keys_follow_perception() {
    let reg = BtTaskRegistry::new();
    let (mut w, obs) = arena();
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(KEYED).unwrap(), &reg).unwrap();
    let l = asset.layout.clone();
    let id = w
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    w.insert(obs, Brain::new(id)).unwrap();
    let mut bb = Blackboard::new(l.clone());
    let marker = wp(1.0, 2.0, 3.0);
    bb.set_dyn(l.index("threat_pos").unwrap(), BbDyn::Pos(marker))
        .unwrap();
    w.insert(obs, bb).unwrap();
    let get = |w: &World, k: &str| {
        w.get::<Blackboard>(obs)
            .unwrap()
            .get_dyn(l.index(k).unwrap())
            .unwrap()
    };
    for _ in 0..3 {
        w.run_schedule();
    }
    assert_eq!(get(&w, "threat"), BbDyn::Entity(None));
    assert_eq!(get(&w, "threat_level"), BbDyn::I32(0));
    assert_eq!(get(&w, "threat_pos"), BbDyn::Pos(marker), "left as it was");
    assert_eq!(get(&w, "fled"), BbDyn::I32(0));
    let t = shooter(&mut w, wp(-20.0, 0.0, 0.0));
    bang(&mut w, t, wp(-20.0, 1.5, 0.0));
    // Heard on the second run (events are read the run after they are sent); the brain is woken
    // or thinks within its interval.
    let mut runs = 0;
    while get(&w, "threat_level") != BbDyn::I32(2) {
        w.run_schedule();
        runs += 1;
        assert!(runs < 10, "the threat reached the blackboard");
    }
    assert_eq!(get(&w, "threat"), BbDyn::Entity(Some(t)));
    assert_eq!(get(&w, "threat_pos"), BbDyn::Pos(wp(-20.0, 1.5, 0.0)));
    assert_eq!(
        get(&w, "fled"),
        BbDyn::I32(1),
        "the observer abort fired the same think"
    );

    // A layout without the keys is untouched; one declaring threat_level as F32 is refused.
    let plain = BrainAsset::cook(
        &BrainAssetDef::from_ron(include_str!("../examples/neutral.brain.ron")).unwrap(),
        &reg,
    )
    .unwrap();
    assert!(plain.layout.index(KEY_THREAT).is_none());
    let bad = KEYED.replace(
        "(name: \"threat_level\", type: I32)",
        "(name: \"threat_level\", type: F32)",
    );
    assert!(BrainAsset::cook(&BrainAssetDef::from_ron(&bad).unwrap(), &reg).is_err());
    let mut b = One::new(include_str!("../examples/neutral.brain.ron"));
    b.perception = Some(PerceptionMemory {
        records: vec![record(t, wp(5.0, 0.0, 0.0), Awareness::Combat)],
    });
    let before = b.bb.clone();
    b.think();
    for k in 0..before.layout().len() as u16 {
        assert_eq!(
            b.bb.get_dyn(k),
            before.get_dyn(k),
            "the neutral brain's keys"
        );
    }
}

fn median(samples: &[f64]) -> f64 {
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    s[s.len() / 2]
}

#[test]
#[ignore = "bench: cargo test -p euc_behavior --release --test utility -- --ignored bench_utility_12x4"]
fn bench_utility_12x4() {
    use euc_verify_harness::bench;
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let (reg, set, mut brains) = bench_world();
    let n = set.len();
    let mut batch = UtilityBatch::default();
    let mut scores = vec![0.0f32; n * brains.len()];
    let mut rngs: Vec<Rng> = (0..brains.len())
        .map(|i| Rng::stream(1, StreamId(i as u64)))
        .collect();
    let mut tick = 600u64;
    let batch_ms = bench::measure("euc_behavior::bench_utility_12x4_batch", || {
        tick += 1;
        let s = batch.score(&set, &reg, brains.len(), |i| UtilityView {
            entity: ent(i as u64 + 1),
            tick,
            bb: &brains[i].0,
            perception: None,
            pos: Some(brains[i].1),
            state: &brains[i].2,
        });
        scores.copy_from_slice(s);
        let mut picked = 0;
        for (i, b) in brains.iter_mut().enumerate() {
            picked += usize::from(
                set.select(
                    &scores[i * n..(i + 1) * n],
                    &mut b.2,
                    true,
                    tick,
                    &mut rngs[i],
                )
                .is_some(),
            );
        }
        picked
    });
    // The batch's ms for 1,000 brains is the µs per brain: the same numbers, judged by the row.
    bench::record("euc_behavior::bench_utility_12x4", "µs", &batch_ms);
    // For the review: a batch of one per brain.
    let mut one = UtilityBatch::default();
    let single = bench::measure("euc_behavior::bench_utility_12x4_single", || {
        tick += 1;
        let mut sum = 0.0f32;
        for (i, b) in brains.iter().enumerate() {
            let s = one.score(&set, &reg, 1, |_| UtilityView {
                entity: ent(i as u64 + 1),
                tick,
                bb: &b.0,
                perception: None,
                pos: Some(b.1),
                state: &b.2,
            });
            sum += s[0];
        }
        sum
    });
    println!(
        "bench_utility_12x4: median {:.4} µs per brain (target 2, limit 5); batches of one {:.4} µs per brain",
        median(&batch_ms),
        median(&single)
    );
}
