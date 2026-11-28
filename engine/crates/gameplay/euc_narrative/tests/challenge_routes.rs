//! NARR-16: branching routes, points from gates and pickups, and score challenges. Every course
//! here is generated: a fork, a forked loop and seeded random branching courses.

use std::sync::Arc;

use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    ChallengeEvent, ChallengeRun, ChallengeSource, GateOrder, GateShape, GateSource, Leash,
    OutReason, PickupSource, RaceTime, RacerStatus, ResultStatus, Reward, RewardOn, RunPhase,
    Scoring, Tier, WinCondition, CHALLENGE_VERSION, MAX_BRANCHES,
};
use euc_narrative::quest::{QuestEffect, QuestKey};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const HZ: u32 = 10;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A plane gate at `(x, z)` facing −Z, 10 m either side.
fn gate(x: f64, z: f64, next: Vec<u32>) -> GateSource {
    GateSource {
        position: [x, 0.0, z],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 10.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next,
        points: 0,
    }
}

fn source(gates: Vec<GateSource>) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.fork".into(),
        title: LocKey(3),
        order: GateOrder::Sequential,
        laps: 1,
        gates,
        grid: Vec::new(),
        countdown_s: 0.0,
        time_limit_s: None,
        leash: None,
        win: WinCondition::Finish,
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Time,
        pickups: Vec::new(),
    }
}

/// Gate 0 at z −100 forks to gate 1 (x −50) or gate 2 (x +50) at z −200; both rejoin at gate 3
/// at z −300.
fn fork() -> ChallengeSource {
    source(vec![
        gate(0.0, -100.0, vec![1, 2]),
        gate(-50.0, -200.0, vec![3]),
        gate(50.0, -200.0, Vec::new()),
        gate(0.0, -300.0, Vec::new()),
    ])
}

/// The point `d` metres along the polyline through `points` (held at the end).
fn along(points: &[(f64, f64)], d: f64) -> WorldPos {
    let mut d = d.max(0.0);
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if d <= len {
            let t = d / len;
            return wp(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        d -= len;
    }
    let last = points[points.len() - 1];
    wp(last.0, last.1)
}

const LEFT: &[(f64, f64)] = &[
    (0.0, 0.0),
    (0.0, -100.0),
    (-50.0, -200.0),
    (0.0, -300.0),
    (0.0, -320.0),
];
const RIGHT: &[(f64, f64)] = &[
    (0.0, 0.0),
    (0.0, -100.0),
    (50.0, -200.0),
    (0.0, -300.0),
    (0.0, -320.0),
];

fn run(src: &ChallengeSource, racers: u16) -> ChallengeRun {
    ChallengeRun::new(Arc::new(src.cook().unwrap()), racers, 0, HZ).unwrap()
}

fn drive(
    run: &mut ChallengeRun,
    max: u64,
    path: impl Fn(u16, u64) -> WorldPos,
) -> Vec<ChallengeEvent> {
    let mut events = Vec::new();
    for tick in 0..max {
        let positions: Vec<WorldPos> = (0..run.racer_count()).map(|s| path(s, tick)).collect();
        run.tick(&positions).unwrap();
        run.drain_events(&mut events);
        if run.phase() == RunPhase::Ended {
            break;
        }
    }
    events
}

fn gates_taken(events: &[ChallengeEvent], who: u16) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Gate { slot, gate, .. } if slot == who => Some(gate),
            _ => None,
        })
        .collect()
}

#[test]
fn a_branch_takes_whichever_gate_is_crossed_first() {
    let mut r = run(&fork(), 2);
    let mut next = Vec::new();
    r.next_gates(0, &mut next);
    assert_eq!(next, [0]);
    let events = drive(&mut r, 200, |slot, t| {
        along(if slot == 0 { LEFT } else { RIGHT }, 10.0 * t as f64)
    });
    assert_eq!(gates_taken(&events, 0), [0, 1, 3]);
    assert_eq!(gates_taken(&events, 1), [0, 2, 3]);
    let result = r.result().unwrap();
    assert_eq!(result.racers[0].gates, [0, 1, 3]);
    assert_eq!(result.racers[1].gates, [0, 2, 3]);
    assert!(result
        .racers
        .iter()
        .all(|r| matches!(r.status, ResultStatus::Finished { .. })));
    // While racing between gate 0 and the fork both branches are candidates, in authored order.
    let mut r = run(&fork(), 1);
    drive(&mut r, 15, |_, t| along(LEFT, 10.0 * t as f64));
    r.next_gates(0, &mut next);
    assert_eq!(next, [1, 2]);
}

#[test]
fn a_tie_between_branches_goes_to_the_first_named() {
    // Gates 1 and 2 stand in the same place; gate 0 names 2 first.
    let src = source(vec![
        gate(0.0, -100.0, vec![2, 1]),
        gate(0.0, -200.0, vec![3]),
        gate(0.0, -200.0, Vec::new()),
        gate(0.0, -300.0, Vec::new()),
    ]);
    let mut r = run(&src, 1);
    let events = drive(&mut r, 100, |_, t| wp(0.0, 1.0 - 10.0 * t as f64));
    assert_eq!(gates_taken(&events, 0), [0, 2, 3]);
}

#[test]
fn routes_rejoin_and_the_last_gate_closes_the_lap() {
    let mut src = fork();
    src.laps = 2;
    // Down the left, round the outside back to behind gate 0, then down the right.
    let back = [(0.0, -350.0), (200.0, -350.0), (200.0, 50.0), (0.0, 50.0)];
    let mut path: Vec<(f64, f64)> = LEFT[..4].to_vec();
    path.extend(back);
    path.extend(&RIGHT[1..]);
    let mut r = run(&src, 1);
    let events = drive(&mut r, 1000, |_, t| along(&path, 10.0 * t as f64));
    assert_eq!(gates_taken(&events, 0), [0, 1, 3, 0, 2, 3]);
    let laps: Vec<u32> = events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Lap { lap, .. } => Some(lap),
            _ => None,
        })
        .collect();
    assert_eq!(laps, [1, 2]);
    let result = r.result().unwrap();
    assert_eq!(result.racers[0].gates, [0, 1, 3, 0, 2, 3]);
    assert_eq!(result.racers[0].splits.len(), 6);
    assert!(result.won);
}

#[test]
fn the_leash_follows_the_nearest_branch() {
    let mut src = fork();
    src.leash = Some(Leash {
        distance_m: 120.0,
        grace_s: 0.0,
    });
    let mut r = run(&src, 1);
    // Through gate 0, then out to the right: 50 m from gate 2 and 143 m from gate 1, inside
    // the leash only because it is measured to the nearest branch.
    let mut events = drive(&mut r, 9, |_, t| wp(0.0, -40.0 - 10.0 * t as f64));
    assert_eq!(gates_taken(&events, 0), [0]);
    r.tick(&[wp(90.0, -170.0)]).unwrap();
    assert_eq!(r.next_gate(0), Some(2));
    r.tick(&[wp(-90.0, -170.0)]).unwrap();
    assert_eq!(r.next_gate(0), Some(1));
    r.drain_events(&mut events);
    assert!(!events
        .iter()
        .any(|e| matches!(e, ChallengeEvent::LeashWarning { .. })));
    // Far from both: out.
    r.tick(&[wp(300.0, -150.0)]).unwrap();
    assert_eq!(
        r.status(0),
        Some(RacerStatus::Out {
            reason: OutReason::Leash,
            at: r.elapsed()
        })
    );
}

#[test]
fn the_cook_refuses_bad_routes() {
    type Edit = fn(&mut ChallengeSource);
    let cases: [(&str, Edit); 9] = [
        ("backwards", |s| s.gates[2].next = vec![1]),
        ("itself", |s| s.gates[1].next = vec![1]),
        ("past the end", |s| s.gates[0].next = vec![1, 4]),
        ("repeated", |s| s.gates[0].next = vec![1, 1]),
        ("too many", |s| {
            s.gates[0].next = (1..=MAX_BRANCHES as u32 + 1).collect();
            s.gates
                .extend((0..MAX_BRANCHES).map(|i| gate(0.0, -400.0 - i as f64, Vec::new())));
        }),
        ("unreachable", |s| s.gates[0].next = vec![1]),
        ("on the last gate", |s| s.gates[3].next = vec![0]),
        ("in any order", |s| s.order = GateOrder::AnyOrder),
        ("in a version 1 source", |s| s.version = 1),
    ];
    assert!(fork().cook().is_ok());
    for (name, edit) in cases {
        let mut src = fork();
        edit(&mut src);
        assert!(
            matches!(src.cook(), Err(NarrativeError::Invalid(_))),
            "{name}: {:?}",
            src.cook().map(|_| ())
        );
    }
    // Points, pickups and score challenges also need version 2.
    for edit in [
        (|s: &mut ChallengeSource| s.gates[0].points = 1) as fn(&mut ChallengeSource),
        |s| s.scoring = Scoring::Points,
        |s| s.pickups.push(pickup(0.0, -50.0, 1)),
    ] {
        let mut src = source(vec![gate(0.0, -100.0, Vec::new())]);
        src.version = 1;
        edit(&mut src);
        assert!(src.cook().is_err());
        src.version = 2;
        assert!(src.cook().is_ok());
    }
    // A score win needs points scoring, and point tiers fall.
    let mut src = source(vec![gate(0.0, -100.0, Vec::new())]);
    src.win = WinCondition::Score { at_least: 5 };
    assert!(src.cook().is_err());
    src.scoring = Scoring::Points;
    assert!(src.cook().is_ok());
    src.tiers = vec![tier("a", 10), tier("b", 10)];
    assert!(src.cook().is_err());
    src.tiers = vec![tier("a", 10), tier("b", 0)];
    assert!(src.cook().is_err());
    src.tiers = vec![tier("a", 10), tier("b", 5)];
    assert!(src.cook().is_ok());
    let mut bad = src.clone();
    bad.pickups.push(PickupSource {
        radius_m: 0.0,
        ..pickup(0.0, 0.0, 1)
    });
    assert!(bad.cook().is_err());
}

#[test]
fn routes_and_points_change_the_course_hash() {
    let plain = source(
        (0..4)
            .map(|i| gate(0.0, -100.0 * (i + 1) as f64, Vec::new()))
            .collect(),
    );
    let hash = plain.cook().unwrap().course_hash();
    // Naming the gate that comes next anyway is the same course.
    let mut named = plain.clone();
    named.gates[0].next = vec![1];
    assert_eq!(named.cook().unwrap().course_hash(), hash);
    // A version 1 source of the same course hashes the same.
    let mut old = plain.clone();
    old.version = 1;
    assert_eq!(old.cook().unwrap().course_hash(), hash);
    let mut forked = plain.clone();
    forked.gates[0].next = vec![1, 2];
    let mut scored = plain.clone();
    scored.gates[1].points = 5;
    let mut picked = plain.clone();
    picked.pickups.push(pickup(5.0, -50.0, 0));
    let mut points = plain.clone();
    points.scoring = Scoring::Points;
    let hashes = [&forked, &scored, &picked, &points].map(|s| s.cook().unwrap().course_hash());
    for (i, h) in hashes.iter().enumerate() {
        assert_ne!(*h, hash, "{i}");
        assert!(hashes[i + 1..].iter().all(|o| o != h), "{i}");
    }
}

fn pickup(x: f64, z: f64, points: u32) -> PickupSource {
    PickupSource {
        position: [x, 0.0, z],
        radius_m: 3.0,
        half_height_m: 5.0,
        points,
        bonus_s: 0.0,
    }
}

fn tier(name: &str, points: u32) -> Tier {
    Tier {
        name: key(name),
        time_s: 0.0,
        points,
    }
}

/// Three gates down −Z worth 10 each; pickups on the line at z −50 and −150 (5 each) and one
/// off it at x 40 (100).
fn collect() -> ChallengeSource {
    let mut src = source(
        (1..=3)
            .map(|i| GateSource {
                points: 10,
                ..gate(0.0, -100.0 * i as f64, Vec::new())
            })
            .collect(),
    );
    src.name = "test.collect".into();
    src.scoring = Scoring::Points;
    src.pickups = vec![
        pickup(0.0, -50.0, 5),
        pickup(0.0, -150.0, 5),
        pickup(40.0, -150.0, 100),
    ];
    src
}

fn scores(events: &[ChallengeEvent], who: u16) -> Vec<(u32, u32, Option<u32>)> {
    events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Score {
                slot,
                points,
                total,
                pickup,
            } if slot == who => Some((points, total, pickup)),
            _ => None,
        })
        .collect()
}

#[test]
fn points_from_gates_and_pickups() {
    let mut r = run(&collect(), 1);
    let events = drive(&mut r, 100, |_, t| wp(0.0, 1.0 - 10.0 * t as f64));
    assert_eq!(
        scores(&events, 0),
        [
            (5, 5, Some(0)),
            (10, 15, None),
            (5, 20, Some(1)),
            (10, 30, None),
            (10, 40, None)
        ]
    );
    assert_eq!(r.score(0), Some(40));
    let result = r.result().unwrap();
    assert_eq!(result.racers[0].score, 40);
    assert_eq!(result.scoring, Scoring::Points);
    // A pickup and a gate on the same tick come in the order they were crossed.
    let mut r = run(&collect(), 1);
    let events = drive(&mut r, 10, |_, t| wp(0.0, 1.0 - 120.0 * t as f64));
    assert_eq!(
        scores(&events, 0),
        [
            (5, 5, Some(0)),
            (10, 15, None),
            (5, 20, Some(1)),
            (10, 30, None),
            (10, 40, None)
        ]
    );
    // A pickup is taken once.
    let mut r = run(&collect(), 1);
    let path = [
        (0.0, 0.0),
        (0.0, -60.0),
        (0.0, -40.0),
        (0.0, -60.0),
        (0.0, -400.0),
    ];
    let events = drive(&mut r, 200, |_, t| along(&path, 5.0 * t as f64));
    assert_eq!(
        scores(&events, 0).iter().filter(|s| s.2 == Some(0)).count(),
        1
    );
}

#[test]
fn a_points_challenge_places_by_score_when_it_ends() {
    // Slot 0 is fast down the line (40 points); slot 1 is slower but detours for the 100 and
    // misses the second pickup on the line (135).
    let mut r = run(&collect(), 2);
    let detour = [
        (0.0, 0.0),
        (0.0, -120.0),
        (40.0, -145.0),
        (40.0, -155.0),
        (0.0, -180.0),
        (0.0, -400.0),
    ];
    let events = drive(&mut r, 300, |slot, t| {
        if slot == 0 {
            wp(0.0, 1.0 - 20.0 * t as f64)
        } else {
            along(&detour, 10.0 * t as f64)
        }
    });
    assert_eq!(r.score(0), Some(40));
    assert_eq!(r.score(1), Some(135));
    // No finish is announced until the run ends; then in place order.
    let finishes: Vec<(usize, u16, u32)> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match *e {
            ChallengeEvent::Finished { slot, place, .. } => Some((i, slot, place)),
            _ => None,
        })
        .collect();
    assert_eq!(
        finishes.iter().map(|f| (f.1, f.2)).collect::<Vec<_>>(),
        [(1, 1), (0, 2)]
    );
    let last_gate_of_1 = events
        .iter()
        .rposition(|e| matches!(e, ChallengeEvent::Gate { slot: 1, .. }))
        .unwrap();
    assert!(finishes[0].0 > last_gate_of_1);
    assert!(matches!(
        events.last(),
        Some(ChallengeEvent::Ended { won: true, .. })
    ));
    // Equal scores go by time.
    let mut r = run(&collect(), 2);
    drive(&mut r, 300, |slot, t| {
        wp(0.0, 1.0 - (10.0 + 5.0 * f64::from(slot)) * t as f64)
    });
    assert!(matches!(
        r.status(1),
        Some(RacerStatus::Finished { place: 1, .. })
    ));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Finished { place: 2, .. })
    ));
}

#[test]
fn the_time_limit_finishes_a_points_racer() {
    let mut src = collect();
    src.time_limit_s = Some(12.0);
    let mut r = run(&src, 1);
    // 1 m a tick: gate 0 at tick 100, gate 1 not before the limit at tick 120.
    drive(&mut r, 400, |_, t| wp(0.0, 1.0 - t as f64));
    assert_eq!(r.phase(), RunPhase::Ended);
    assert_eq!(
        r.status(0),
        Some(RacerStatus::Finished {
            place: 1,
            time: RaceTime::from_secs(12.0, HZ)
        })
    );
    assert_eq!(r.score(0), Some(15));
    // The game ending a points run finishes its racers with their scores too.
    let mut r = run(&collect(), 2);
    drive(&mut r, 60, |slot, t| {
        wp(0.0, 1.0 - (1.0 + f64::from(slot)) * t as f64)
    });
    r.end();
    assert!(matches!(
        r.status(1),
        Some(RacerStatus::Finished { place: 1, .. })
    ));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Finished { place: 2, .. })
    ));
    // A retired racer is still out.
    let mut r = run(&collect(), 1);
    r.tick(&[wp(0.0, 1.0)]).unwrap();
    r.retire(0);
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Out {
            reason: OutReason::Retired,
            ..
        })
    ));
}

#[test]
fn score_wins_and_point_tiers_give_rewards() {
    let mut src = collect();
    src.win = WinCondition::Score { at_least: 30 };
    src.tiers = vec![tier("gold", 100), tier("silver", 40), tier("bronze", 20)];
    src.rewards = vec![
        Reward {
            on: RewardOn::Tier(key("silver")),
            effect: QuestEffect::SetTag {
                tag: key("silver_or_better"),
                on: true,
            },
        },
        Reward {
            on: RewardOn::Win,
            effect: QuestEffect::SetTag {
                tag: key("won"),
                on: true,
            },
        },
    ];
    let outcome = |end_z: f64| {
        let mut r = run(&src, 1);
        let events = drive(&mut r, 400, |_, t| {
            wp(0.0, (1.0 - 10.0 * t as f64).max(end_z))
        });
        if r.phase() != RunPhase::Ended {
            r.end();
        }
        let result = r.result().unwrap();
        let mut effects = Vec::new();
        result.rewards(&r.challenge().clone(), &mut effects);
        (result.won, result.tier, effects, events.len())
    };
    // The whole line: 40 points, silver, a win.
    let (won, tier, effects, _) = outcome(-400.0);
    assert!(won);
    assert_eq!(tier, Some(1));
    assert_eq!(
        effects,
        [
            QuestEffect::SetTag {
                tag: key("silver_or_better"),
                on: true
            },
            QuestEffect::SetTag {
                tag: key("won"),
                on: true
            }
        ]
    );
    // Stopping before gate 1 (gate 0 and two pickups, 20 points): bronze, short of the win.
    let (won, tier, effects, _) = outcome(-160.0);
    assert!(!won);
    assert_eq!(tier, Some(2));
    assert!(effects.is_empty());
}

#[test]
fn pickups_extend_the_time_limit() {
    let mut src = source(vec![gate(0.0, -100.0, Vec::new())]);
    src.time_limit_s = Some(5.0);
    let mut r = run(&src, 1);
    // 1.5 m a tick reaches the gate at tick 67: past the 5 s limit.
    drive(&mut r, 200, |_, t| wp(0.0, 1.0 - 1.5 * t as f64));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Out {
            reason: OutReason::TimeLimit,
            ..
        })
    ));
    src.pickups = vec![PickupSource {
        bonus_s: 3.0,
        ..pickup(0.0, -30.0, 0)
    }];
    let mut r = run(&src, 1);
    drive(&mut r, 200, |_, t| wp(0.0, 1.0 - 1.5 * t as f64));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Finished { place: 1, .. })
    ));
    assert!(r.time_left(0).is_some());
}

/// Rows of one to three gates down −Z, each gate naming every gate of the next row; points on
/// some gates, pickups scattered, and either scoring.
fn random_course(rng: &mut Rng) -> ChallengeSource {
    let rows = 2 + rng.range_u32(0..5) as usize;
    let mut widths: Vec<usize> = (0..rows)
        .map(|_| 1 + rng.range_u32(0..3) as usize)
        .collect();
    // One gate starts the course and one ends it.
    widths[0] = 1;
    widths[rows - 1] = 1;
    let mut gates = Vec::new();
    let mut first = 0u32;
    for (row, &n) in widths.iter().enumerate() {
        let after = first + n as u32;
        let next: Vec<u32> = match widths.get(row + 1) {
            Some(&m) => (after..after + m as u32).collect(),
            None => Vec::new(),
        };
        for lane in 0..n {
            let x = (lane as f64 - (n as f64 - 1.0) / 2.0) * 30.0;
            gates.push(GateSource {
                points: rng.range_u32(0..4) as u32,
                next: if next.len() > 1
                    || next.first().is_some_and(|&g| g != gates.len() as u32 + 1)
                {
                    next.clone()
                } else {
                    Vec::new()
                },
                ..gate(x, -60.0 * (row + 1) as f64, Vec::new())
            });
        }
        first = after;
    }
    let mut src = source(gates);
    src.name = format!("test.random.{}", rng.range_u32(0..1000));
    src.scoring = if rng.range_u32(0..2) == 0 {
        Scoring::Time
    } else {
        Scoring::Points
    };
    src.time_limit_s = (rng.range_u32(0..2) == 0).then(|| 5.0 + rng.f64() * 20.0);
    src.pickups = (0..rng.range_u32(0..6))
        .map(|_| PickupSource {
            bonus_s: rng.f64(),
            ..pickup(
                (rng.f64() - 0.5) * 60.0,
                -rng.f64() * 60.0 * rows as f64,
                rng.range_u32(0..10) as u32,
            )
        })
        .collect();
    src
}

/// Events, result bytes and the slot 0 ghost of a seeded run on a random branching course.
fn random_run(seed: u64) -> (String, Vec<u8>, Vec<u8>) {
    let mut rng = Rng::stream(seed, StreamId::from_name("narr16.course"));
    let src = random_course(&mut rng);
    let racers = 1 + rng.range_u32(0..4) as u16;
    let mut r = run(&src, racers);
    r.record_ghost(0).unwrap();
    let lanes: Vec<(f64, f64)> = (0..racers)
        .map(|_| ((rng.f64() - 0.5) * 80.0, 2.0 + rng.f64() * 8.0))
        .collect();
    let mut events = Vec::new();
    for t in 0..400u64 {
        let positions: Vec<WorldPos> = lanes
            .iter()
            .enumerate()
            .map(|(i, &(x, v))| {
                let sway = ((t as f64 * 0.1 + i as f64).sin()) * 20.0;
                wp(x * 0.5 + sway, 1.0 - v * t as f64)
            })
            .collect();
        r.tick(&positions).unwrap();
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    r.end();
    r.drain_events(&mut events);
    let result = r.result().unwrap();
    (
        format!("{events:?}"),
        result.to_bytes(),
        r.ghost(0).unwrap().to_bytes(),
    )
}

#[test]
fn same_positions_give_the_same_bytes_on_branching_courses() {
    let mut branched = 0;
    for seed in 0..300 {
        let a = random_run(seed);
        let b = random_run(seed);
        assert_eq!(a, b, "seed {seed}");
        let mut rng = Rng::stream(seed, StreamId::from_name("narr16.course"));
        if random_course(&mut rng).cook().unwrap().branches() {
            branched += 1;
        }
    }
    assert!(branched > 100, "{branched} branching courses");
}
