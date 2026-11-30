//! NARR-17: a challenge run saved part way and loaded again carries on exactly as the run that
//! never stopped, on its own and through gameplay's saves; damaged, newer and mismatched saves
//! are refused. Courses and paths are generated.

use std::sync::Arc;

use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveError, SaveKind, SaveStorage, Saves};
use euc_math::det::soft;
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    add_challenge_system, start_challenge, ActiveChallenge, ActiveChallengeLoaded,
    ActiveChallengeSaves, Challenge, ChallengeEvent, ChallengeRecordSaves, ChallengeRecords,
    ChallengeRun, ChallengeSource, GateOrder, GateShape, GateSource, Ghost, Leash, OutReason,
    PickupSource, Racer, RacerStatus, Reward, RewardOn, RunPhase, Scoring, Standing, Tier,
    WinCondition, ACTIVE_CHALLENGE_SAVE_KEY, CHALLENGE_RUN_VERSION, CHALLENGE_VERSION,
};
use euc_narrative::quest::{QuestEffect, QuestKey};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const HZ: u32 = 60;
const TAU: f64 = std::f64::consts::TAU;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn cylinder(x: f64, z: f64, radius_m: f64) -> GateSource {
    GateSource {
        position: [x, 0.0, z],
        shape: GateShape::Cylinder {
            radius_m,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    }
}

fn plane(x: f64, z: f64, next: Vec<u32>) -> GateSource {
    GateSource {
        position: [x, 0.0, z],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 12.0,
            half_height_m: 4.0,
        },
        bonus_s: 0.0,
        next,
        points: 0,
    }
}

fn pickup(x: f64, z: f64, points: u32, bonus_s: f64) -> PickupSource {
    PickupSource {
        position: [x, 0.0, z],
        radius_m: 4.0,
        half_height_m: 5.0,
        points,
        bonus_s,
    }
}

fn base(name: &str, order: GateOrder, gates: Vec<GateSource>) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: name.into(),
        title: LocKey(17),
        order,
        laps: 1,
        gates,
        grid: Vec::new(),
        countdown_s: 1.0,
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

/// The circuit: four cylinder gates round a circle of 60 m, two laps, a time limit each gate
/// extends, a leash and place tiers.
const R: f64 = 60.0;

fn on_circle(theta: f64) -> (f64, f64) {
    (R * soft::sin64(theta), -R + R * soft::cos64(theta))
}

fn circuit() -> ChallengeSource {
    let gates = (0..4)
        .map(|k| {
            let (x, z) = on_circle((k as f64 + 0.5) * TAU / 4.0);
            GateSource {
                bonus_s: 2.0,
                ..cylinder(x, z, 8.0)
            }
        })
        .collect();
    let mut src = base("test.save.circuit", GateOrder::Sequential, gates);
    src.laps = 2;
    src.time_limit_s = Some(8.0);
    src.leash = Some(Leash {
        distance_m: 100.0,
        grace_s: 1.0,
    });
    src.win = WinCondition::Place { at_most: 1 };
    src.tiers = vec![Tier {
        name: key("gold"),
        time_s: 14.0,
        points: 0,
    }];
    src.rewards = vec![Reward {
        on: RewardOn::Win,
        effect: QuestEffect::GiveItem {
            item: key("cup"),
            count: 1,
        },
    }];
    src
}

/// Round the circuit at `omega` rad/s from just before the start, wobbling a little; `wander`
/// sends the racer straight out from the centre after that many seconds.
fn lap_path(omega: f64, wobble: f64, wander: Option<f64>, frame: u64) -> WorldPos {
    let t = (frame as f64 / f64::from(HZ) - 1.0).max(0.0);
    let theta = -0.1 + omega * t;
    let r = R + wobble * soft::sin64(t * 3.1);
    let (mut x, mut z) = (r * soft::sin64(theta), -R + r * soft::cos64(theta));
    if let Some(w) = wander.filter(|w| t > *w) {
        let out = 25.0 * (t - w);
        let (ox, oz) = on_circle(-0.1 + omega * w);
        x = ox * (1.0 + out / R);
        z = -R + (oz + R) * (1.0 + out / R);
    }
    wp(x, z)
}

/// A branching points course: gate 0, then a left or right gate worth different points, then
/// the last; pickups on both sides, some with time.
fn fork() -> ChallengeSource {
    let mut gates = vec![
        plane(0.0, -40.0, vec![1, 2]),
        plane(-20.0, -100.0, vec![3]),
        plane(20.0, -100.0, vec![3]),
        plane(0.0, -160.0, Vec::new()),
    ];
    gates[1].points = 5;
    gates[2].points = 3;
    gates[3].points = 1;
    let mut src = base("test.save.fork", GateOrder::Sequential, gates);
    src.scoring = Scoring::Points;
    src.time_limit_s = Some(9.0);
    src.win = WinCondition::Score { at_least: 8 };
    src.tiers = vec![
        Tier {
            name: key("gold"),
            time_s: 0.0,
            points: 15,
        },
        Tier {
            name: key("silver"),
            time_s: 0.0,
            points: 6,
        },
    ];
    src.pickups = vec![
        pickup(-20.0, -70.0, 4, 1.5),
        pickup(20.0, -70.0, 2, 0.0),
        pickup(-20.0, -130.0, 3, 0.5),
        pickup(0.0, -20.0, 1, 0.0),
        pickup(20.0, -135.0, 6, 2.0),
    ];
    src
}

/// Down −Z at `speed` m/s, swaying towards `side` (−1 left, 1 right) between the first and last
/// gates.
fn fork_path(speed: f64, side: f64, frame: u64) -> WorldPos {
    let t = (frame as f64 / f64::from(HZ) - 1.0).max(0.0);
    let z = 1.0 - speed * t;
    let sway = if z < -40.0 && z > -160.0 {
        side * 20.0 * soft::sin64((-40.0 - z) * std::f64::consts::PI / 120.0)
    } else {
        0.0
    };
    wp(sway + 0.37 * soft::sin64(t * 2.3), z)
}

/// Gates in any order along a weaving line.
fn weave_x(z: f64) -> f64 {
    25.0 * soft::sin64(z * std::f64::consts::PI / 60.0)
}

fn scatter() -> ChallengeSource {
    let gates = [-90.0, -30.0, -150.0, -60.0, -120.0]
        .iter()
        .map(|&z| cylinder(weave_x(z), z, 6.0))
        .collect();
    let mut src = base("test.save.scatter", GateOrder::AnyOrder, gates);
    src.win = WinCondition::Time { under_s: 9.0 };
    src
}

fn scatter_path(speed: f64, offset: f64, frame: u64) -> WorldPos {
    let t = (frame as f64 / f64::from(HZ) - 1.0).max(0.0);
    let z = 5.0 - speed * t;
    wp(weave_x(z) + offset, z)
}

/// What the game does to a run before a tick.
#[derive(Clone, Copy, Debug)]
enum Act {
    Fail(u16),
    Retire(u16),
    End,
}

/// A run to save part way: its course, racers, paths, what the game does, which slot records a
/// ghost and which races one.
struct Scenario {
    src: ChallengeSource,
    racers: u16,
    path: fn(u16, u64) -> WorldPos,
    acts: Vec<(u64, Act)>,
    record: Option<u16>,
    race: Option<(u16, Arc<Ghost>)>,
    frames: u64,
}

impl Scenario {
    fn fresh(&self) -> ChallengeRun {
        let mut run =
            ChallengeRun::new(Arc::new(self.src.cook().unwrap()), self.racers, 0, HZ).unwrap();
        if let Some(slot) = self.record {
            run.record_ghost(slot).unwrap();
        }
        if let Some((slot, ghost)) = &self.race {
            run.race_ghost(*slot, ghost.clone()).unwrap();
        }
        run
    }

    /// The game's actions for `frame`, then the tick.
    fn advance(&self, run: &mut ChallengeRun, frame: u64) {
        for (_, act) in self.acts.iter().filter(|(f, _)| *f == frame) {
            match *act {
                Act::Fail(slot) => run.fail(slot, key("wrecked")),
                Act::Retire(slot) => run.retire(slot),
                Act::End => run.end(),
            }
        }
        let positions: Vec<WorldPos> = (0..self.racers).map(|s| (self.path)(s, frame)).collect();
        run.tick(&positions).unwrap();
    }
}

/// What a run showed after one tick: its save before the events were drained, the events and
/// the standings.
#[derive(Debug, PartialEq)]
struct Seen {
    bytes: Vec<u8>,
    events: Vec<ChallengeEvent>,
    standings: Vec<Standing>,
}

fn observe(run: &mut ChallengeRun) -> Seen {
    let bytes = run.to_save_bytes();
    let mut events = Vec::new();
    run.drain_events(&mut events);
    let mut standings = Vec::new();
    run.standings(&mut standings);
    Seen {
        bytes,
        events,
        standings,
    }
}

/// The run that never stopped: what it showed every tick, its result and its ghost.
struct Reference {
    before: Vec<u8>,
    seen: Vec<Seen>,
    result: Vec<u8>,
    ghost: Option<Vec<u8>>,
}

fn reference(sc: &Scenario) -> Reference {
    let mut run = sc.fresh();
    let before = run.to_save_bytes();
    let seen: Vec<Seen> = (0..sc.frames)
        .map(|f| {
            sc.advance(&mut run, f);
            observe(&mut run)
        })
        .collect();
    assert_eq!(run.phase(), RunPhase::Ended, "the scenario runs to its end");
    Reference {
        before,
        seen,
        result: run.result().unwrap().to_bytes(),
        ghost: sc.record.map(|s| run.ghost(s).unwrap().to_bytes()),
    }
}

/// Saves a run after `at` ticks (with that tick's events not yet drained), loads it on a
/// challenge cooked again, and checks it against the reference on every tick after.
fn resume_at(sc: &Scenario, reference: &Reference, at: u64) {
    let mut run = sc.fresh();
    for f in 0..at {
        sc.advance(&mut run, f);
        if f + 1 < at {
            run.drain_events(&mut Vec::new());
        }
    }
    let bytes = run.to_save_bytes();
    let expected = match at {
        0 => &reference.before,
        _ => &reference.seen[at as usize - 1].bytes,
    };
    assert_eq!(&bytes, expected, "the save after {at} ticks");
    drop(run);
    let fresh = Arc::new(sc.src.cook().unwrap());
    let mut loaded = ChallengeRun::from_save_bytes(fresh, &bytes).unwrap();
    assert_eq!(
        loaded.to_save_bytes(),
        bytes,
        "a loaded run saves the same bytes"
    );
    if at > 0 {
        let seen = observe(&mut loaded);
        assert_eq!(seen, reference.seen[at as usize - 1], "tick {}", at - 1);
    }
    for f in at..sc.frames {
        sc.advance(&mut loaded, f);
        let expected = &reference.seen[f as usize];
        // The whole state every 16 ticks and at the end; what the game sees on every tick.
        if f % 16 == 0 || f + 1 == sc.frames {
            assert_eq!(
                observe(&mut loaded),
                *expected,
                "tick {f} after a save at {at}"
            );
        } else {
            let mut events = Vec::new();
            loaded.drain_events(&mut events);
            let mut standings = Vec::new();
            loaded.standings(&mut standings);
            assert_eq!(
                (&events, &standings),
                (&expected.events, &expected.standings),
                "tick {f} after a save at {at}"
            );
        }
    }
    assert_eq!(loaded.result().unwrap().to_bytes(), reference.result);
    assert_eq!(
        sc.record.map(|s| loaded.ghost(s).unwrap().to_bytes()),
        reference.ghost
    );
}

/// The ticks to save at: the first and last few, every `step`, and wherever something happened.
fn save_points(reference: &Reference, step: u64) -> Vec<u64> {
    let n = reference.seen.len() as u64;
    let mut at: Vec<u64> = (0..n).step_by(step as usize).collect();
    at.extend([0, 1, 2, 59, 60, 61, 62, n - 1, n]);
    // Around every tick where something other than a gate or a score happened (a lap, the
    // leash, a finish, an out, the end), and around every fifth gate.
    let mut gates = 0;
    for (f, seen) in reference.seen.iter().enumerate() {
        let notable = seen.events.iter().any(|e| {
            !matches!(
                e,
                ChallengeEvent::Gate { .. } | ChallengeEvent::Score { .. }
            )
        });
        gates += seen
            .events
            .iter()
            .filter(|e| matches!(e, ChallengeEvent::Gate { .. }))
            .count();
        if notable || gates >= 5 {
            gates = 0;
            at.extend([f as u64, f as u64 + 1]);
        }
    }
    at.retain(|a| *a <= n);
    at.sort_unstable();
    at.dedup();
    at
}

fn has(reference: &Reference, pred: impl Fn(&ChallengeEvent) -> bool) -> bool {
    reference.seen.iter().flat_map(|s| &s.events).any(pred)
}

fn circuit_path(slot: u16, frame: u64) -> WorldPos {
    match slot {
        0 => lap_path(1.0, 0.8, None, frame),
        1 => lap_path(0.93, 1.3, None, frame),
        // Slot 2 races a ghost; the game's position is not used.
        2 => wp(1e5, 1e5),
        3 => lap_path(0.9, 0.5, Some(3.0), frame),
        4 => lap_path(0.2, 0.2, None, frame),
        _ => lap_path(0.8, 0.9, None, frame),
    }
}

/// A ghost of the circuit to race: a solo run at its own pace.
fn circuit_ghost() -> Arc<Ghost> {
    let mut run = ChallengeRun::new(Arc::new(circuit().cook().unwrap()), 1, 0, HZ).unwrap();
    run.record_ghost(0).unwrap();
    for f in 0..2_000 {
        run.tick(&[lap_path(0.97, 1.0, None, f)]).unwrap();
        if run.phase() == RunPhase::Ended {
            break;
        }
    }
    Arc::new(run.ghost(0).unwrap())
}

#[test]
fn a_circuit_resumes_exactly_wherever_it_is_saved() {
    let sc = Scenario {
        src: circuit(),
        racers: 7,
        path: circuit_path,
        acts: vec![(30, Act::Fail(6)), (400, Act::Retire(5))],
        record: Some(0),
        race: Some((2, circuit_ghost())),
        frames: 1_000,
    };
    let reference = reference(&sc);
    // What this course is here to save: laps, leash grace and the leash, the time limit, a game
    // rule during the countdown, a retirement, places and the end.
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Lap { lap: 2, .. }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::LeashWarning { slot: 3 }
    )));
    for reason in [OutReason::Leash, OutReason::TimeLimit, OutReason::Retired] {
        assert!(
            has(
                &reference,
                |e| matches!(e, ChallengeEvent::Out { reason: r, .. } if *r == reason)
            ),
            "{reason:?}"
        );
    }
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Out {
            slot: 6,
            reason: OutReason::Rule(_)
        }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Finished { slot: 2, .. }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Ended { .. }
    )));
    for at in save_points(&reference, 37) {
        resume_at(&sc, &reference, at);
    }
}

fn fork_path_for(slot: u16, frame: u64) -> WorldPos {
    match slot {
        0 => fork_path(24.0, -1.0, frame),
        1 => fork_path(26.0, 1.0, frame),
        _ => fork_path(9.0, -1.0, frame),
    }
}

#[test]
fn a_branching_points_run_resumes_exactly() {
    let sc = Scenario {
        src: fork(),
        racers: 3,
        path: fork_path_for,
        acts: Vec::new(),
        record: Some(1),
        race: None,
        frames: 900,
    };
    let reference = reference(&sc);
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Gate { gate: 1, .. }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Gate { gate: 2, .. }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Score {
            pickup: Some(_),
            ..
        }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Finished { slot: 2, .. }
    )));
    for at in save_points(&reference, 23) {
        resume_at(&sc, &reference, at);
    }
}

fn scatter_path_for(slot: u16, frame: u64) -> WorldPos {
    match slot {
        0 => scatter_path(20.0, 0.0, frame),
        1 => scatter_path(22.0, 2.5, frame),
        _ => scatter_path(6.0, -1.5, frame),
    }
}

#[test]
fn an_any_order_run_resumes_exactly_until_the_game_ends_it() {
    let sc = Scenario {
        src: scatter(),
        racers: 3,
        path: scatter_path_for,
        acts: vec![(700, Act::End)],
        record: None,
        race: None,
        frames: 760,
    };
    let reference = reference(&sc);
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Lap {
            slot: 0,
            lap: 1,
            ..
        }
    )));
    assert!(has(&reference, |e| matches!(
        e,
        ChallengeEvent::Out {
            slot: 2,
            reason: OutReason::Unfinished
        }
    )));
    for at in save_points(&reference, 29) {
        resume_at(&sc, &reference, at);
    }
}

/// Seeded courses of either order and scoring, saved at a random tick.
#[test]
fn random_runs_resume_exactly() {
    for seed in 0..40u64 {
        let mut rng = Rng::stream(seed, StreamId::from_name("narr17.resume"));
        let mut src = match rng.range_u32(0..3) {
            0 => circuit(),
            1 => fork(),
            _ => scatter(),
        };
        src.name = format!("test.save.random.{seed}");
        if rng.range_u32(0..2) == 0 {
            src.scoring = Scoring::Points;
            src.win = WinCondition::Finish;
            src.tiers.clear();
        }
        let paths: [fn(u16, u64) -> WorldPos; 3] = [circuit_path, fork_path_for, scatter_path_for];
        let path = match src.order {
            GateOrder::AnyOrder => paths[2],
            GateOrder::Sequential if src.laps == 2 => paths[0],
            GateOrder::Sequential => paths[1],
        };
        let racers = 1 + rng.range_u32(0..3) as u16;
        let sc = Scenario {
            path,
            racers,
            acts: vec![(rng.range_u32(100..600) as u64, Act::End)],
            record: Some(rng.range_u32(0..u32::from(racers)) as u16),
            race: None,
            frames: 650,
            src: src.clone(),
        };
        let reference = reference(&sc);
        let at = rng.range_u32(0..650) as u64;
        resume_at(&sc, &reference, at);
    }
}

#[test]
fn the_same_state_gives_the_same_bytes() {
    let sc = Scenario {
        src: fork(),
        racers: 3,
        path: fork_path_for,
        acts: Vec::new(),
        record: Some(0),
        race: None,
        frames: 200,
    };
    let (mut a, mut b) = (sc.fresh(), sc.fresh());
    for f in 0..200 {
        sc.advance(&mut a, f);
        sc.advance(&mut b, f);
        assert_eq!(a.to_save_bytes(), b.to_save_bytes());
        assert_eq!(a.to_save_bytes(), a.to_save_bytes());
    }
    let bytes = a.to_save_bytes();
    assert_eq!(&bytes[..4], b"MCRS");
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        CHALLENGE_RUN_VERSION
    );
    let (id, course) = ChallengeRun::saved_course(&bytes).unwrap();
    assert_eq!(id, a.challenge().id());
    assert_eq!(course, a.challenge().course_hash());
}

/// The bytes with the body's hash made good again, so the decoder itself sees the damage.
fn rehash(bytes: &mut [u8]) {
    let n = bytes.len();
    let hash = *blake3::hash(&bytes[6..n - 32]).as_bytes();
    bytes[n - 32..].copy_from_slice(&hash);
}

fn part_way() -> (Arc<Challenge>, Vec<u8>) {
    let sc = Scenario {
        src: circuit(),
        racers: 4,
        path: circuit_path,
        acts: Vec::new(),
        record: Some(0),
        race: Some((2, circuit_ghost())),
        frames: 300,
    };
    let mut run = sc.fresh();
    for f in 0..300 {
        sc.advance(&mut run, f);
    }
    (run.challenge().clone(), run.to_save_bytes())
}

#[test]
fn another_course_or_a_newer_version_is_refused() {
    let (challenge, bytes) = part_way();
    // Another challenge.
    let mut other = circuit();
    other.name = "test.save.other".into();
    let other = Arc::new(other.cook().unwrap());
    assert!(ChallengeRun::from_save_bytes(other, &bytes).is_err());
    // Another cut of the same challenge.
    let mut moved = circuit();
    moved.gates[2].position[0] += 1.0;
    let moved = Arc::new(moved.cook().unwrap());
    assert_eq!(moved.id(), challenge.id());
    let err = ChallengeRun::from_save_bytes(moved, &bytes).unwrap_err();
    assert!(err.to_string().contains("another cut"), "{err}");
    // A newer version.
    let mut newer = bytes.clone();
    newer[4..6].copy_from_slice(&(CHALLENGE_RUN_VERSION + 1).to_le_bytes());
    assert!(matches!(
        ChallengeRun::from_save_bytes(challenge.clone(), &newer),
        Err(NarrativeError::BadVersion(v)) if v == CHALLENGE_RUN_VERSION + 1
    ));
    // Not a run at all.
    assert!(ChallengeRun::from_save_bytes(challenge.clone(), b"MCHR").is_err());
    assert!(ChallengeRun::from_save_bytes(challenge, &[]).is_err());
}

#[test]
fn damaged_saves_never_panic() {
    let (challenge, bytes) = part_way();
    for n in (0..bytes.len()).step_by(3) {
        assert!(ChallengeRun::from_save_bytes(challenge.clone(), &bytes[..n]).is_err());
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(ChallengeRun::from_save_bytes(challenge.clone(), &long).is_err());
    let mut rng = Rng::stream(17, StreamId::from_name("narr17.damage"));
    let mut loaded = 0;
    for i in 0..6_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + rng.range_u32(0..3) {
            let at = rng.range_u32(0..damaged.len() as u32) as usize;
            damaged[at] ^= 1 << rng.range_u32(0..8);
        }
        // The hash catches damage; made good half the time, the body's own checks run.
        if i % 2 == 0 {
            rehash(&mut damaged);
        } else {
            assert!(ChallengeRun::from_save_bytes(challenge.clone(), &damaged).is_err());
            continue;
        }
        if let Ok(mut run) = ChallengeRun::from_save_bytes(challenge.clone(), &damaged) {
            loaded += 1;
            // What loads saves as itself and plays on.
            let again = run.to_save_bytes();
            let back = ChallengeRun::from_save_bytes(challenge.clone(), &again).unwrap();
            assert_eq!(back.to_save_bytes(), again);
            let positions: Vec<WorldPos> = (0..run.racer_count())
                .map(|s| circuit_path(s, 300))
                .collect();
            for _ in 0..30 {
                run.tick(&positions).unwrap();
            }
            run.end();
        }
    }
    // Some damage lands on values any state may hold (a position, a time), so some loads pass.
    assert!(loaded > 0);
}

/// Whatever a header's counters say, a run whose state does not hold together is refused.
#[test]
fn state_that_does_not_hold_together_is_refused() {
    let (challenge, bytes) = part_way();
    // Body offsets after the magic and version: id 8, course 32, tick rate 4, subject 2,
    // racers 2, phase 1, countdown 8, ticks 8, frame 8.
    let at = |field: usize| 6 + field;
    let with = |offset: usize, value: &[u8]| {
        let mut b = bytes.clone();
        b[offset..offset + value.len()].copy_from_slice(value);
        rehash(&mut b);
        b
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("no tick rate", with(at(40), &0u32.to_le_bytes())),
        ("a subject out of range", with(at(44), &9u16.to_le_bytes())),
        ("countdown with ticks", with(at(48), &[0])),
        ("ended with no outcome", with(at(48), &[2])),
        ("an unknown phase", with(at(48), &[7])),
        (
            "running with a countdown",
            with(at(49), &5u64.to_le_bytes()),
        ),
        (
            "ticks after the frame",
            with(at(57), &u64::MAX.to_le_bytes()),
        ),
        ("frame 0 with positions", with(at(65), &0u64.to_le_bytes())),
        (
            "a frame past the bound",
            with(at(65), &(1u64 << 41).to_le_bytes()),
        ),
    ];
    for (what, b) in cases {
        assert!(
            ChallengeRun::from_save_bytes(challenge.clone(), &b).is_err(),
            "{what}"
        );
    }
}

/// A shared store, so a save written in one world is read in another.
#[derive(Clone, Default)]
struct Shared(Arc<MemorySaveStorage>);

impl SaveStorage for Shared {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        self.0.write(slot, bytes)
    }
    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        self.0.read(slot)
    }
}

fn game_world(storage: &Shared, challenges: Vec<Arc<Challenge>>) -> World {
    let mut world = World::new(WorldDesc::default());
    add_challenge_system(&mut world);
    let mut saves = Saves::new(storage.clone());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    saves.participants.push(Arc::new(ChallengeRecordSaves));
    saves
        .participants
        .push(Arc::new(ActiveChallengeSaves::from_challenges(challenges)));
    world.insert_resource(saves);
    world.insert_resource(ChallengeRecords::new());
    world
}

/// One tick of the game: slots 0 and 1 have racers, slot 2 has none and keeps its last position.
fn game_tick(
    world: &mut World,
    racers: &[euc_ecs::Entity],
    frame: u64,
) -> (Vec<ChallengeEvent>, Vec<QuestEffect>) {
    for (slot, &e) in racers.iter().enumerate() {
        world
            .insert(
                e,
                Racer {
                    slot: slot as u16,
                    position: circuit_path(slot as u16, frame),
                },
            )
            .unwrap();
    }
    world.run_schedule();
    (world.read_events(), world.read_events())
}

fn spawn_racers(world: &mut World) -> Vec<euc_ecs::Entity> {
    (0..2).map(|_| world.spawn()).collect()
}

#[test]
fn a_run_resumes_through_the_games_saves() {
    let challenge = Arc::new(circuit().cook().unwrap());
    let new_run = || {
        let mut run = ChallengeRun::new(challenge.clone(), 3, 0, HZ).unwrap();
        run.record_ghost(0).unwrap();
        run
    };
    // The world that never stopped.
    let store = Shared::default();
    let mut world = game_world(&store, vec![challenge.clone()]);
    start_challenge(&mut world, new_run());
    let racers = spawn_racers(&mut world);
    let mut expected = Vec::new();
    for f in 0..1_000 {
        expected.push(game_tick(&mut world, &racers, f));
    }
    assert!(expected
        .iter()
        .any(|(e, _)| e.iter().any(|e| matches!(e, ChallengeEvent::Ended { .. }))));
    let records = world.resource::<ChallengeRecords>().unwrap().clone();
    assert_eq!(records.len(), 1);
    for at in [1u64, 59, 61, 333, 640] {
        let store = Shared::default();
        let mut first = game_world(&store, vec![challenge.clone()]);
        start_challenge(&mut first, new_run());
        let racers = spawn_racers(&mut first);
        for f in 0..at {
            assert_eq!(game_tick(&mut first, &racers, f), expected[f as usize]);
        }
        Saves::save_now(&first, "slot", SaveKind::Manual).unwrap();
        drop(first);
        // A fresh world, with the challenge cooked again.
        let mut second = game_world(&store, vec![Arc::new(circuit().cook().unwrap())]);
        Saves::load_now(&mut second, "slot").unwrap();
        assert_eq!(
            second.resource::<ActiveChallengeLoaded>(),
            Some(&ActiveChallengeLoaded::Resumed(challenge.id()))
        );
        let racers = spawn_racers(&mut second);
        for f in at..1_000 {
            assert_eq!(
                game_tick(&mut second, &racers, f),
                expected[f as usize],
                "tick {f} after a save at {at}"
            );
        }
        assert_eq!(second.resource::<ChallengeRecords>().unwrap(), &records);
    }
}

#[test]
fn a_save_after_the_end_does_not_reward_twice() {
    let challenge = Arc::new(circuit().cook().unwrap());
    let store = Shared::default();
    let mut world = game_world(&store, vec![challenge.clone()]);
    start_challenge(
        &mut world,
        ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap(),
    );
    let racers = spawn_racers(&mut world)[..1].to_vec();
    let mut rewards = 0;
    for f in 0..1_000 {
        rewards += game_tick(&mut world, &racers, f).1.len();
    }
    assert_eq!(rewards, 1, "the win's reward");
    Saves::save_now(&world, "slot", SaveKind::Manual).unwrap();
    let mut world = game_world(&store, vec![challenge]);
    Saves::load_now(&mut world, "slot").unwrap();
    assert_eq!(
        world.resource::<ActiveChallenge>().unwrap().run.phase(),
        RunPhase::Ended
    );
    let racers = spawn_racers(&mut world)[..1].to_vec();
    for f in 1_000..1_100 {
        let (events, effects) = game_tick(&mut world, &racers, f);
        assert!(events.is_empty() && effects.is_empty());
    }
}

#[test]
fn no_challenge_saves_empty_and_a_gone_or_changed_one_is_dropped() {
    let challenge = Arc::new(circuit().cook().unwrap());
    let store = Shared::default();
    // No challenge: an empty blob, which loads as none.
    let world = game_world(&store, vec![challenge.clone()]);
    Saves::save_now(&world, "empty", SaveKind::Manual).unwrap();
    let mut world = game_world(&store, vec![challenge.clone()]);
    start_challenge(
        &mut world,
        ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap(),
    );
    Saves::load_now(&mut world, "empty").unwrap();
    assert!(world.resource::<ActiveChallenge>().is_none());
    assert!(world.resource::<ActiveChallengeLoaded>().is_none());
    // A run part way.
    let mut world = game_world(&store, vec![challenge.clone()]);
    start_challenge(
        &mut world,
        ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap(),
    );
    let racers = spawn_racers(&mut world)[..1].to_vec();
    for f in 0..200 {
        game_tick(&mut world, &racers, f);
    }
    Saves::save_now(&world, "part", SaveKind::Manual).unwrap();
    // The game no longer has the challenge.
    let mut gone = game_world(&store, Vec::new());
    start_challenge(
        &mut gone,
        ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap(),
    );
    Saves::load_now(&mut gone, "part").unwrap();
    assert!(gone.resource::<ActiveChallenge>().is_none());
    assert_eq!(
        gone.resource::<ActiveChallengeLoaded>(),
        Some(&ActiveChallengeLoaded::ChallengeGone(challenge.id()))
    );
    // The course changed since the save.
    let mut moved = circuit();
    moved.gates[0].position[2] -= 2.0;
    let mut changed = game_world(&store, vec![Arc::new(moved.cook().unwrap())]);
    Saves::load_now(&mut changed, "part").unwrap();
    assert!(changed.resource::<ActiveChallenge>().is_none());
    assert_eq!(
        changed.resource::<ActiveChallengeLoaded>(),
        Some(&ActiveChallengeLoaded::CourseChanged(challenge.id()))
    );
}

#[test]
fn damaged_or_newer_active_challenge_blobs_fail_the_load() {
    let challenge = Arc::new(circuit().cook().unwrap());
    let participant = ActiveChallengeSaves::from_challenges([challenge.clone()]);
    use euc_gameplay::SaveParticipant;
    assert_eq!(participant.key(), ACTIVE_CHALLENGE_SAVE_KEY);
    let mut world = World::new(WorldDesc::default());
    start_challenge(
        &mut world,
        ChallengeRun::new(challenge.clone(), 2, 1, HZ).unwrap(),
    );
    let bytes = participant.save(&world).unwrap();
    assert_eq!(&bytes[..4], b"MCAC");
    let active = ActiveChallenge::from_save_bytes(challenge.clone(), &bytes).unwrap();
    assert_eq!(active.to_save_bytes(), bytes);
    let mut fresh = World::new(WorldDesc::default());
    assert!(participant
        .load(&mut fresh, participant.version() + 1, &bytes)
        .is_err());
    let mut damaged = bytes.clone();
    let n = damaged.len();
    damaged[n / 2] ^= 4;
    assert!(participant
        .load(&mut fresh, participant.version(), &damaged)
        .is_err());
    rehash(&mut damaged);
    assert!(participant
        .load(&mut fresh, participant.version(), &damaged)
        .is_err());
    for n in 0..bytes.len() {
        assert!(ActiveChallenge::from_save_bytes(challenge.clone(), &bytes[..n]).is_err());
    }
    participant
        .load(&mut fresh, participant.version(), &bytes)
        .unwrap();
    assert_eq!(
        fresh.resource::<ActiveChallenge>().unwrap().to_save_bytes(),
        bytes
    );
}

fn slalom() -> ChallengeSource {
    let gates = (1..=4)
        .map(|i| {
            plane(
                if i % 2 == 0 { 15.0 } else { -15.0 },
                -40.0 * f64::from(i),
                Vec::new(),
            )
        })
        .collect();
    let mut src = base("test.save.slalom", GateOrder::Sequential, gates);
    src.time_limit_s = Some(20.0);
    src
}

fn golden_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/slalom_part.mcrs")
}

/// A slalom saved half way down with its subject's ghost recording, a second racer finished
/// and a third out.
#[test]
fn the_run_save_golden() {
    let challenge = Arc::new(slalom().cook().unwrap());
    let mut run = ChallengeRun::new(challenge.clone(), 3, 0, HZ).unwrap();
    run.record_ghost(0).unwrap();
    for f in 0..160u64 {
        let t = (f as f64 / f64::from(HZ) - 1.0).max(0.0);
        if f == 100 {
            run.fail(2, key("wrecked"));
        }
        let x = |z: f64| 15.0 * soft::cos64(z * std::f64::consts::PI / 40.0) + 0.000_37;
        let (z0, z1) = (3.000_123 - 25.0 * t, 3.000_123 - 110.0 * t);
        run.tick(&[wp(x(z0), z0), wp(x(z1), z1), wp(0.0, 0.0)])
            .unwrap();
        run.drain_events(&mut Vec::new());
    }
    assert_eq!(run.status(0), Some(RacerStatus::Racing));
    assert!(matches!(
        run.status(1),
        Some(RacerStatus::Finished { place: 1, .. })
    ));
    let bytes = run.to_save_bytes();
    // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(golden_path(), &bytes).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("tests/golden/slalom_part.mcrs");
    assert_eq!(
        bytes, golden,
        "the run save bytes changed: bless deliberately"
    );
    let loaded = ChallengeRun::from_save_bytes(challenge, &golden).unwrap();
    assert_eq!(loaded.to_save_bytes(), golden);
}
