//! NARR-19: a cylinder gate is taken by a racer passing right through it within one tick, at the
//! analytic entry point, and a points challenge's standings rank finishers not yet placed by
//! score, then time. Every course here is generated.

use std::sync::Arc;

use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    scripted_start, scripted_step, Challenge, ChallengeEvent, ChallengeRun, ChallengeSource,
    GateKind, GateOrder, GateShape, GateSource, PickupSource, RaceTime, RacerStatus, RunPhase,
    Scoring, ScriptedRacer, Standing, WinCondition, CHALLENGE_VERSION,
};
use euc_reflect::LocKey;

const HZ: u32 = 10;
const SUB: f64 = 65536.0;
const R: f64 = 5.0;
const H: f64 = 5.0;

fn at(p: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0], p[1], p[2]))
}

fn cylinder(p: [f64; 3], radius_m: f64, half_height_m: f64) -> GateSource {
    GateSource {
        position: p,
        shape: GateShape::Cylinder {
            radius_m,
            half_height_m,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    }
}

fn plane_z(z: f64) -> GateSource {
    GateSource {
        position: [0.0, 0.0, z],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 40.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    }
}

fn source(gates: Vec<GateSource>) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.gates".into(),
        title: LocKey(11),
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

/// One racer goes from `a` to `b` in the first running tick. Returns the gates it took, with
/// their times.
fn one_tick(src: &ChallengeSource, a: [f64; 3], b: [f64; 3]) -> Vec<(u32, RaceTime)> {
    let mut r = ChallengeRun::new(Arc::new(src.cook().unwrap()), 1, 0, HZ).unwrap();
    // The countdown's tick ("go") sets the start; the next tick moves.
    r.tick(&[at(a)]).unwrap();
    r.tick(&[at(b)]).unwrap();
    let mut events = Vec::new();
    r.drain_events(&mut events);
    events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Gate { gate, time, .. } => Some((gate, time)),
            _ => None,
        })
        .collect()
}

/// The time of fraction `f` along the first running tick.
fn time_of(f: f64) -> RaceTime {
    RaceTime((f * SUB).round() as u64)
}

/// Within one 1/65536 of a tick (the fraction is found by a different but equivalent formula).
fn close(t: RaceTime, f: f64) {
    let want = time_of(f);
    assert!(
        t.0.abs_diff(want.0) <= 1,
        "crossing at {} not {} (fraction {f})",
        t.0,
        want.0
    );
}

/// A line through the cylinder's ground circle at `offset` from its axis, heading `deg` round
/// from +X, 20 m each side of the closest point; the analytic entry fraction.
fn chord(deg: f64, offset: f64, y: (f64, f64)) -> ([f64; 3], [f64; 3], f64) {
    let (s, c) = deg.to_radians().sin_cos();
    let (u, n) = ([c, s], [-s, c]);
    let p = |along: f64| [n[0] * offset + u[0] * along, n[1] * offset + u[1] * along];
    let (a, b) = (p(-20.0), p(20.0));
    let half = (R * R - offset * offset).max(0.0).sqrt();
    ([a[0], y.0, a[1]], [b[0], y.1, b[1]], (20.0 - half) / 40.0)
}

#[test]
fn a_fast_pass_through_a_cylinder_is_taken_from_any_angle() {
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    for k in 0..24 {
        let deg = 15.0 * f64::from(k) + 1.25;
        for offset in [0.0, 1.5, -3.0, 4.0, -4.9] {
            let (a, b, f) = chord(deg, offset, (0.0, 0.0));
            let taken = one_tick(&src, a, b);
            assert_eq!(taken.len(), 1, "{deg}° at {offset} m");
            assert_eq!(taken[0].0, 0);
            close(taken[0].1, f);
        }
    }
}

#[test]
fn a_cylinder_off_the_origin_is_entered_at_the_analytic_point() {
    // The racer starts 30 m out and ends 30 m beyond, crossing at an angle in Y too.
    let c = [1234.5, -20.0, -987.25];
    let src = source(vec![cylinder(c, 6.0, 3.0)]);
    let (a, b) = (
        [c[0] - 30.0, c[1] - 1.0, c[2] + 2.0],
        [c[0] + 30.0, c[1] + 1.0, c[2] + 2.0],
    );
    // Ground line at 2 m from the axis: enters at x = -sqrt(36 - 4).
    let f = (30.0 - 32f64.sqrt()) / 60.0;
    let taken = one_tick(&src, a, b);
    assert_eq!(taken.len(), 1);
    close(taken[0].1, f);
}

#[test]
fn grazing_the_rim_takes_it_only_from_inside() {
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    for deg in [0.0, 37.0, 90.0, 211.0] {
        let (a, b, f) = chord(deg, R - 1e-6, (0.0, 0.0));
        let taken = one_tick(&src, a, b);
        assert_eq!(taken.len(), 1, "{deg}° just inside the rim");
        close(taken[0].1, f);
        let (a, b, _) = chord(deg, R + 1e-6, (0.0, 0.0));
        assert!(one_tick(&src, a, b).is_empty(), "{deg}° just outside");
    }
}

#[test]
fn passing_over_or_under_is_not_a_crossing() {
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    for deg in [0.0, 120.0, 300.0] {
        for y in [H + 0.01, -H - 0.01, 50.0] {
            let (a, b, _) = chord(deg, 0.0, (y, y));
            assert!(one_tick(&src, a, b).is_empty(), "{deg}° at y {y}");
        }
        // Climbing through the slab, but above the top while inside the circle.
        let (a, b, _) = chord(deg, 0.0, (4.0, 8.0));
        assert!(one_tick(&src, a, b).is_empty(), "{deg}° climbing over");
    }
}

#[test]
fn the_top_and_the_side_give_the_later_entry() {
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    // Straight down through the top: in at y = 5, 15 m into 40.
    let taken = one_tick(&src, [0.0, 20.0, 0.0], [0.0, -20.0, 0.0]);
    assert_eq!(taken.len(), 1);
    close(taken[0].1, 15.0 / 40.0);
    // Climbing from y 0 to 10 over 40 m: inside the circle from x = -5 (y 3.75), below the
    // top until x = 0: the side is the entry.
    let taken = one_tick(&src, [-20.0, 0.0, 0.0], [20.0, 10.0, 0.0]);
    assert_eq!(taken.len(), 1);
    close(taken[0].1, 15.0 / 40.0);
    // Diving from y 10 to 0: over the top at the side, in through the top at x = 0.
    let taken = one_tick(&src, [-20.0, 10.0, 0.0], [20.0, 0.0, 0.0]);
    assert_eq!(taken.len(), 1);
    close(taken[0].1, 0.5);
}

#[test]
fn leaving_or_staying_inside_is_not_a_crossing() {
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    assert!(one_tick(&src, [0.0, 0.0, 0.0], [30.0, 0.0, 0.0]).is_empty());
    assert!(one_tick(&src, [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]).is_empty());
    assert!(one_tick(&src, [30.0, 0.0, 0.0], [30.0, 0.0, 0.0]).is_empty());
}

#[test]
fn a_lap_of_one_gate_is_one_lap_a_pass() {
    for i in 0..64 {
        let x = -4.9 + 0.153 * f64::from(i);
        let mut src = source(vec![cylinder([0.0; 3], 5.0, 3.0)]);
        src.laps = 3;
        assert_eq!(one_tick(&src, [x, 0.0, 9.0], [0.1, 0.0, -0.3]).len(), 1);
        assert_eq!(one_tick(&src, [x, 0.0, 9.0], [0.1, 0.0, -9.0]).len(), 1);
    }
}

#[test]
fn a_segment_ending_inside_is_judged_as_before() {
    // NARR-08's case: outside to inside, the first point inside. The arithmetic is unchanged.
    let src = source(vec![cylinder([0.0, 0.0, 0.0], R, H)]);
    let taken = one_tick(&src, [-20.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].1, time_of(0.75));
    let gate = src.cook().unwrap().gates()[0];
    assert_eq!(
        gate.crossing([-20.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        Some(0.75)
    );
    assert_eq!(
        gate.crossing([-20.0, 0.0, 0.0], [20.0, 0.0, 0.0]),
        Some(0.375)
    );
}

#[test]
fn several_cylinders_in_one_tick_are_taken_in_order() {
    let mut src = source(vec![
        cylinder([0.0, 0.0, -20.0], 3.0, 2.0),
        cylinder([0.0, 0.0, -50.0], 3.0, 2.0),
        cylinder([0.0, 0.0, -80.0], 3.0, 2.0),
    ]);
    let taken = one_tick(&src, [0.0, 0.0, 0.0], [0.0, 0.0, -100.0]);
    assert_eq!(taken.iter().map(|t| t.0).collect::<Vec<_>>(), [0, 1, 2]);
    for (t, z) in taken.iter().zip([17.0, 47.0, 77.0]) {
        close(t.1, z / 100.0);
    }
    // In any order, the same three, earliest first.
    src.order = GateOrder::AnyOrder;
    let taken = one_tick(&src, [0.0, 0.0, -100.0], [0.0, 0.0, 0.0]);
    assert_eq!(taken.iter().map(|t| t.0).collect::<Vec<_>>(), [2, 1, 0]);
    close(taken[0].1, 17.0 / 100.0);
}

/// A points sprint: two 200 m-apart lines, a 50-point pickup on the centre line.
fn points_sprint() -> ChallengeSource {
    let mut src = source(vec![plane_z(-100.0), plane_z(-200.0)]);
    src.scoring = Scoring::Points;
    src.pickups = vec![PickupSource {
        position: [0.0, 0.0, -50.0],
        radius_m: 2.0,
        half_height_m: 2.0,
        points: 50,
        bonus_s: 0.0,
    }];
    src
}

fn slots(standings: &[Standing]) -> Vec<u16> {
    standings.iter().map(|s| s.slot).collect()
}

#[test]
fn points_standings_rank_pending_finishers_by_score_then_time() {
    let mut r = ChallengeRun::new(Arc::new(points_sprint().cook().unwrap()), 5, 0, HZ).unwrap();
    // Slot 0 misses the pickup and is fastest (0 points); slots 1 and 4 take it (50), slot 4
    // faster; slot 2 is still going; slot 3 retires.
    let speed = [30.0, 12.0, 1.0, 1.0, 20.0];
    let x = [10.0, 0.0, 0.0, 0.0, 0.0];
    let mut standings = Vec::new();
    for t in 0..40u64 {
        let positions: Vec<WorldPos> = (0..5)
            .map(|s| at([x[s], 0.0, 1.0 - speed[s] * t as f64]))
            .collect();
        r.tick(&positions).unwrap();
        if t == 2 {
            r.retire(3);
        }
    }
    assert_eq!(r.phase(), RunPhase::Running);
    for s in [0, 1, 4] {
        assert!(matches!(
            r.status(s),
            Some(RacerStatus::Finished { place: 0, .. })
        ));
    }
    assert_eq!(
        (r.score(0), r.score(1), r.score(4)),
        (Some(0), Some(50), Some(50))
    );
    r.standings(&mut standings);
    assert_eq!(slots(&standings), [4, 1, 0, 2, 3]);
    // When the run ends the places agree with the standings.
    r.end();
    r.standings(&mut standings);
    assert_eq!(slots(&standings), [4, 1, 0, 2, 3]);
    for (k, s) in standings.iter().take(4).enumerate() {
        assert!(
            matches!(s.status, RacerStatus::Finished { place, .. } if place == k as u32 + 1),
            "{s:?}"
        );
    }
}

#[test]
fn time_standings_still_go_by_place() {
    let mut src = points_sprint();
    src.scoring = Scoring::Time;
    let mut r = ChallengeRun::new(Arc::new(src.cook().unwrap()), 3, 0, HZ).unwrap();
    let speed = [12.0, 30.0, 1.0];
    let x = [0.0, 10.0, 0.0];
    let mut standings = Vec::new();
    for t in 0..40u64 {
        let positions: Vec<WorldPos> = (0..3)
            .map(|s| at([x[s], 0.0, 1.0 - speed[s] * t as f64]))
            .collect();
        r.tick(&positions).unwrap();
    }
    // Slot 0 scored and slot 1 did not, but a time challenge ranks by place.
    assert_eq!((r.score(0), r.score(1)), (Some(50), Some(0)));
    r.standings(&mut standings);
    assert_eq!(slots(&standings), [1, 0, 2]);
}

/// A seeded course of cylinders scattered over 400 m, some raised, laps 1 or 2.
fn random_course(rng: &mut Rng) -> ChallengeSource {
    let n = 2 + rng.range_u32(0..6) as usize;
    let gates = (0..n)
        .map(|_| {
            cylinder(
                [
                    rng.f64() * 400.0 - 200.0,
                    rng.f64() * 6.0 - 3.0,
                    rng.f64() * 400.0 - 200.0,
                ],
                0.5 + rng.f64() * 6.0,
                0.5 + rng.f64() * 4.0,
            )
        })
        .collect();
    let mut src = source(gates);
    src.laps = 1 + rng.range_u32(0..2);
    if rng.range_u32(0..3) == 0 {
        src.order = GateOrder::AnyOrder;
        src.laps = 1;
    }
    src
}

struct Outcome {
    events: Vec<ChallengeEvent>,
    result: Vec<u8>,
    ghost: Vec<u8>,
    /// Gates taken on a tick that ended outside the gate.
    passes: usize,
}

fn outside(challenge: &Challenge, gate: u32, p: WorldPos) -> bool {
    let g = challenge.gates()[gate as usize];
    let GateKind::Cylinder {
        radius_m,
        half_height_m,
    } = g.kind
    else {
        unreachable!()
    };
    let d = [
        p.0.x - g.centre[0],
        p.0.y - g.centre[1],
        p.0.z - g.centre[2],
    ];
    d[0] * d[0] + d[2] * d[2] > radius_m * radius_m || d[1].abs() > half_height_m
}

/// Three scripted racers fast enough (up to 60 m a tick) to pass through most gates within one
/// tick; slot 0 recorded.
fn random_run(seed: u64) -> Outcome {
    let mut rng = Rng::stream(seed, StreamId(19));
    let src = random_course(&mut rng);
    let challenge = Arc::new(src.cook().unwrap());
    let racers: Vec<ScriptedRacer> = (0..3)
        .map(|_| ScriptedRacer {
            speed_mps: 50.0 + rng.f64() * 550.0,
            branch: 0,
        })
        .collect();
    let mut r = ChallengeRun::new(challenge.clone(), 3, 0, HZ).unwrap();
    r.record_ghost(0).unwrap();
    let mut positions: Vec<WorldPos> = (0..3).map(|s| scripted_start(&challenge, s)).collect();
    let (mut events, mut passes) = (Vec::new(), 0);
    let mut fresh = Vec::new();
    for _ in 0..5_000 {
        scripted_step(&r, &racers, &mut positions);
        r.tick(&positions).unwrap();
        r.drain_events(&mut fresh);
        for e in &fresh {
            if let ChallengeEvent::Gate { slot, gate, .. } = *e
                && outside(&challenge, gate, positions[usize::from(slot)])
            {
                passes += 1;
            }
        }
        events.append(&mut fresh);
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    assert_eq!(r.phase(), RunPhase::Ended, "seed {seed}");
    for s in 0..3 {
        assert!(
            matches!(r.status(s), Some(RacerStatus::Finished { .. })),
            "seed {seed}: slot {s} {:?}",
            r.status(s)
        );
    }
    Outcome {
        events,
        result: r.result().unwrap().to_bytes(),
        ghost: r.ghost(0).unwrap().to_bytes(),
        passes,
    }
}

#[test]
fn fast_racers_finish_cylinder_courses_the_same_way_twice() {
    let mut passes = 0;
    for seed in 0..300 {
        let (a, b) = (random_run(seed), random_run(seed));
        assert_eq!(a.events, b.events, "seed {seed}");
        assert_eq!(a.result, b.result, "seed {seed}");
        assert_eq!(a.ghost, b.ghost, "seed {seed}");
        passes += a.passes;
    }
    // Most gates are passed right through: without NARR-19 these racers would not finish.
    assert!(passes > 1000, "{passes} passes");
}

#[test]
fn a_ghost_through_cylinders_replays_its_splits() {
    for seed in 0..40 {
        let mut rng = Rng::stream(seed, StreamId(19));
        let src = random_course(&mut rng);
        let challenge = Arc::new(src.cook().unwrap());
        let racer = [ScriptedRacer {
            speed_mps: 300.0 + rng.f64() * 300.0,
            branch: 0,
        }];
        let mut r = ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap();
        r.record_ghost(0).unwrap();
        let mut p = [scripted_start(&challenge, 0)];
        for _ in 0..5_000 {
            scripted_step(&r, &racer, &mut p);
            r.tick(&p).unwrap();
            if r.phase() == RunPhase::Ended {
                break;
            }
        }
        let recorded = r.result().unwrap();
        let ghost = Arc::new(r.ghost(0).unwrap());
        let mut r = ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap();
        r.race_ghost(0, ghost).unwrap();
        for _ in 0..5_000 {
            r.tick(&[at([1e6, 0.0, 1e6])]).unwrap();
            if r.phase() == RunPhase::Ended {
                break;
            }
        }
        let replay = r.result().unwrap();
        assert_eq!(
            replay.racers[0].splits, recorded.racers[0].splits,
            "seed {seed}"
        );
        assert_eq!(replay.to_bytes(), recorded.to_bytes(), "seed {seed}");
    }
}
