//! NARR-08: races and challenges as data, evaluated on the fixed tick. Every course here is
//! generated: straight sprints, a square circuit and seeded random courses.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    add_challenge_system, start_challenge, ActiveChallenge, Challenge, ChallengeEvent,
    ChallengeRecords, ChallengeRun, ChallengeSource, GateOrder, GateShape, GateSource, GridSlot,
    Leash, OutReason, RaceTime, Racer, RacerStatus, Reward, RewardOn, RunPhase, Scoring, Standing,
    Tier, WinCondition, CHALLENGE_VERSION,
};
use euc_narrative::mission::{add_mission_system, start_mission, MissionDirector};
use euc_narrative::quest::{MissionJournal, MissionState, QuestEffect, QuestKey, QuestSource};
use euc_reflect::LocKey;

const HZ: u32 = 10;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A plane gate at `(x, z)` facing the way `(dx, dz)` points.
fn plane(x: f64, z: f64, dx: f64, dz: f64) -> GateSource {
    GateSource {
        position: [x, 0.0, z],
        shape: GateShape::Plane {
            yaw_deg: (-dx).atan2(-dz).to_degrees(),
            pitch_deg: 0.0,
            half_width_m: 10.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    }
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

fn source(gates: Vec<GateSource>) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.course".into(),
        title: LocKey(7),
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

/// Gates every 100 m down −Z from the origin.
fn sprint(gates: usize) -> ChallengeSource {
    source(
        (1..=gates)
            .map(|i| plane(0.0, -100.0 * i as f64, 0.0, -1.0))
            .collect(),
    )
}

fn run(src: &ChallengeSource, racers: u16) -> ChallengeRun {
    ChallengeRun::new(Arc::new(src.cook().unwrap()), racers, 0, HZ).unwrap()
}

/// Ticks until the run ends or `max` ticks, each racer at `path(slot, tick)`. Returns every
/// event.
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

fn secs(t: RaceTime) -> f64 {
    t.as_secs(HZ)
}

/// A closed loop of straight sides; `at(d)` is the point `d` metres along it.
struct Loop {
    points: Vec<(f64, f64)>,
}

impl Loop {
    fn square(side: f64) -> Self {
        Self {
            points: vec![(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)],
        }
    }

    fn length(&self) -> f64 {
        (0..self.points.len()).map(|i| self.side(i)).sum()
    }

    fn side(&self, i: usize) -> f64 {
        let (a, b) = (self.points[i], self.points[(i + 1) % self.points.len()]);
        ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
    }

    fn at(&self, d: f64) -> WorldPos {
        let mut d = d.rem_euclid(self.length());
        for i in 0..self.points.len() {
            let len = self.side(i);
            if d <= len {
                let (a, b) = (self.points[i], self.points[(i + 1) % self.points.len()]);
                let t = d / len;
                return wp(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
            d -= len;
        }
        wp(self.points[0].0, self.points[0].1)
    }

    /// A gate at the middle of each side, facing along it.
    fn gates(&self) -> Vec<GateSource> {
        (0..self.points.len())
            .map(|i| {
                let (a, b) = (self.points[i], self.points[(i + 1) % self.points.len()]);
                plane((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, b.0 - a.0, b.1 - a.1)
            })
            .collect()
    }
}

fn finished(events: &[ChallengeEvent]) -> Vec<(u16, u32, RaceTime)> {
    events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Finished { slot, place, time } => Some((slot, place, time)),
            _ => None,
        })
        .collect()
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
fn a_time_trial_finishes_through_every_gate_in_order() {
    let mut r = run(&sprint(3), 1);
    // 10 m a tick: gate k (at 100k m) is crossed at tick 10k.
    let events = drive(&mut r, 100, |_, t| wp(0.0, -10.0 * t as f64 + 5.0));
    assert_eq!(events[0], ChallengeEvent::Go);
    assert_eq!(gates_taken(&events, 0), vec![0, 1, 2]);
    let fin = finished(&events);
    assert_eq!(fin.len(), 1);
    // Go at the position +5; the finish at −300 is 305 m on, at 10 m a tick: 30.5 ticks.
    assert_eq!(fin[0].2, RaceTime(30 * 65536 + 32768));
    assert!((secs(fin[0].2) - 3.05).abs() < 1e-9);
    assert_eq!(fin[0].2.as_millis(HZ), 3050);
    assert_eq!(
        *events.last().unwrap(),
        ChallengeEvent::Ended {
            won: true,
            tier: None
        }
    );
    let result = r.result().unwrap();
    assert!(result.won);
    assert_eq!(result.racers[0].splits.len(), 3);
    assert_eq!(result.racers[0].laps, vec![fin[0].2]);
}

#[test]
fn a_later_gate_does_not_count_before_the_next() {
    // Gate 0 is off to the side; the racer runs straight through gate 1 first.
    let mut src = sprint(2);
    src.gates[0].position = [100.0, 0.0, -100.0];
    let mut r = run(&src, 1);
    let events = drive(&mut r, 40, |_, t| wp(0.0, -10.0 * t as f64 + 5.0));
    assert!(gates_taken(&events, 0).is_empty());
    assert_eq!(r.status(0), Some(RacerStatus::Racing));
    assert_eq!(r.next_gate(0), Some(0));
}

#[test]
fn laps_close_on_the_last_gate_and_the_finish_is_the_last_lap() {
    let course = Loop::square(100.0);
    let mut src = source(course.gates());
    src.laps = 3;
    let mut r = run(&src, 1);
    // 4 m a tick from the corner at the origin: a lap of 400 m is 100 ticks.
    let events = drive(&mut r, 1000, |_, t| course.at(4.0 * t as f64));
    let laps: Vec<(u32, RaceTime)> = events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Lap { lap, time, .. } => Some((lap, time)),
            _ => None,
        })
        .collect();
    assert_eq!(laps.len(), 3);
    // The first lap ends half way up the fourth side (350 m), the others go round in full.
    assert!((secs(laps[0].1) - 8.75).abs() < 1e-4);
    assert!((secs(laps[1].1) - 10.0).abs() < 1e-4);
    assert!((secs(laps[2].1) - 10.0).abs() < 1e-4);
    let fin = finished(&events);
    assert!((secs(fin[0].2) - 28.75).abs() < 1e-4);
    assert_eq!(gates_taken(&events, 0).len(), 12);
}

#[test]
fn a_start_line_behind_the_grid_is_not_a_lap() {
    let course = Loop::square(100.0);
    let mut src = source(course.gates());
    src.laps = 2;
    let mut r = run(&src, 1);
    // Start 2 m before the start/finish gate (the last one, at 350 m): it is crossed at once
    // and ignored, then the racer goes round twice.
    let events = drive(&mut r, 1000, |_, t| course.at(348.0 + 4.0 * t as f64));
    let taken = gates_taken(&events, 0);
    assert_eq!(taken, vec![0, 1, 2, 3, 0, 1, 2, 3]);
    let fin = finished(&events);
    assert!((secs(fin[0].2) - 20.05).abs() < 1e-4, "{}", secs(fin[0].2));
}

#[test]
fn any_order_takes_every_gate_and_finishes_on_the_last() {
    let mut src = source(vec![
        cylinder(0.0, -300.0, 5.0),
        cylinder(0.0, -100.0, 5.0),
        cylinder(0.0, -200.0, 5.0),
    ]);
    src.order = GateOrder::AnyOrder;
    let mut r = run(&src, 1);
    let events = drive(&mut r, 100, |_, t| wp(0.0, -10.0 * t as f64 + 50.0));
    assert_eq!(gates_taken(&events, 0), vec![1, 2, 0]);
    let fin = finished(&events);
    // Gate 0's cylinder is entered 5 m before its centre: 345 m from the start.
    assert!((secs(fin[0].2) - 3.45).abs() < 1e-6);
}

#[test]
fn a_plane_gate_counts_only_in_its_facing_direction() {
    let cooked = sprint(1).cook().unwrap();
    let gate = cooked.gates()[0];
    // Faces −Z: crossing from z = −90 to −110 counts, the other way does not.
    assert_eq!(
        gate.crossing([0.0, 0.0, -90.0], [0.0, 0.0, -110.0]),
        Some(0.5)
    );
    assert_eq!(gate.crossing([0.0, 0.0, -110.0], [0.0, 0.0, -90.0]), None);
    // Outside its extents, or standing on it, nothing.
    assert_eq!(gate.crossing([11.0, 0.0, -90.0], [11.0, 0.0, -110.0]), None);
    assert_eq!(gate.crossing([0.0, 6.0, -90.0], [0.0, 6.0, -110.0]), None);
    assert_eq!(gate.crossing([0.0, 0.0, -100.0], [0.0, 0.0, -100.0]), None);
    // A pitched gate faces up the slope.
    let mut src = sprint(1);
    src.gates[0].shape = GateShape::Plane {
        yaw_deg: 0.0,
        pitch_deg: 45.0,
        half_width_m: 10.0,
        half_height_m: 10.0,
    };
    let gate = src.cook().unwrap().gates()[0];
    assert!(gate
        .crossing([0.0, -5.0, -95.0], [0.0, 5.0, -105.0])
        .is_some());
    assert!(gate
        .crossing([0.0, 5.0, -105.0], [0.0, -5.0, -95.0])
        .is_none());
}

#[test]
fn a_cylinder_counts_from_any_side() {
    let src = source(vec![cylinder(0.0, 0.0, 10.0)]);
    let gate = src.cook().unwrap().gates()[0];
    for (a, b) in [
        ([-20.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ([20.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ([0.0, 0.0, -20.0], [0.0, 0.0, 0.0]),
        ([0.0, 0.0, 20.0], [0.0, 0.0, 0.0]),
    ] {
        assert_eq!(gate.crossing(a, b), Some(0.5), "{a:?}");
    }
    // From above, through the top.
    assert_eq!(gate.crossing([0.0, 15.0, 0.0], [0.0, -5.0, 0.0]), Some(0.5));
    // Already inside, or passing above.
    assert_eq!(gate.crossing([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]), None);
    assert_eq!(gate.crossing([-20.0, 6.0, 0.0], [0.0, 6.0, 0.0]), None);
}

#[test]
fn two_gates_in_one_tick_are_taken_in_order() {
    let mut src = sprint(3);
    src.gates[1].position = [0.0, 0.0, -101.0];
    let mut r = run(&src, 1);
    let events = drive(&mut r, 100, |_, t| wp(0.0, -10.0 * t as f64 + 5.0));
    let times: Vec<RaceTime> = events
        .iter()
        .filter_map(|e| match *e {
            ChallengeEvent::Gate { time, .. } => Some(time),
            _ => None,
        })
        .collect();
    assert_eq!(gates_taken(&events, 0), vec![0, 1, 2]);
    assert!(times[0] < times[1] && times[1] < times[2]);
    // Gates 0 and 1 in the same tick, at 10.5 and 10.6 ticks.
    assert_eq!(times[0].0 / 65536, times[1].0 / 65536);
}

#[test]
fn same_tick_finishes_are_placed_by_where_they_crossed() {
    let mut r = run(&sprint(1), 3);
    // Slot 1 is half a metre ahead of slot 0, slot 2 half a metre behind: all three finish in
    // one tick.
    let events = drive(&mut r, 100, |slot, t| {
        let lead = [0.0, 0.5, -0.5][usize::from(slot)];
        wp(0.0, -10.0 * t as f64 + 1.0 - lead)
    });
    let fin = finished(&events);
    assert_eq!(
        fin.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
        vec![(1, 1), (0, 2), (2, 3)]
    );
    assert_eq!(fin[0].2 .0 / 65536, fin[2].2 .0 / 65536);
    let mut standings: Vec<Standing> = Vec::new();
    r.standings(&mut standings);
    assert_eq!(
        standings.iter().map(|s| s.slot).collect::<Vec<_>>(),
        vec![1, 0, 2]
    );
}

#[test]
fn standings_while_racing_go_by_progress_then_distance() {
    let mut r = run(&sprint(3), 3);
    let speeds = [10.0, 12.0, 9.0];
    for t in 0..16 {
        let positions: Vec<WorldPos> = (0..3)
            .map(|s| wp(0.0, -speeds[s] * t as f64 + 5.0))
            .collect();
        r.tick(&positions).unwrap();
    }
    let mut standings = Vec::new();
    r.standings(&mut standings);
    assert_eq!(
        standings.iter().map(|s| s.slot).collect::<Vec<_>>(),
        vec![1, 0, 2]
    );
    assert_eq!(standings[0].gates, 1);
}

#[test]
fn the_countdown_counts_seconds_then_goes() {
    let mut src = sprint(1);
    src.countdown_s = 3.0;
    let mut r = run(&src, 1);
    let mut events = Vec::new();
    // The racer jumps forward during the countdown: nothing counts, and time starts at "go".
    for t in 0..31 {
        r.tick(&[wp(0.0, -(t as f64))]).unwrap();
    }
    r.drain_events(&mut events);
    assert_eq!(
        events,
        vec![
            ChallengeEvent::Countdown { seconds_left: 3 },
            ChallengeEvent::Countdown { seconds_left: 2 },
            ChallengeEvent::Countdown { seconds_left: 1 },
            ChallengeEvent::Go,
        ]
    );
    assert_eq!(r.phase(), RunPhase::Running);
    assert_eq!(r.elapsed(), RaceTime::ZERO);
    // A false start is the game's rule.
    let mut r = run(&src, 2);
    r.tick(&[wp(0.0, 0.0), wp(5.0, 0.0)]).unwrap();
    r.fail(1, key("false_start"));
    assert_eq!(
        r.status(1),
        Some(RacerStatus::Out {
            reason: OutReason::Rule(key("false_start")),
            at: RaceTime::ZERO
        })
    );
}

#[test]
fn the_time_limit_fails_a_slow_racer_and_bonuses_extend_it() {
    let mut src = sprint(2);
    src.time_limit_s = Some(2.0);
    src.gates[0].bonus_s = 3.0;
    let mut r = run(&src, 2);
    // Slot 0 at 10 m a tick takes gate 0 at 1.05 s and gate 1 at 2.05 s, inside 5 s. Slot 1 at
    // 1 m a tick never reaches gate 0 and is out at 2 s.
    let events = drive(&mut r, 200, |slot, t| {
        let v = [10.0, 1.0][usize::from(slot)];
        wp(0.0, -v * t as f64 + 5.0)
    });
    assert_eq!(finished(&events).len(), 1);
    assert_eq!(
        r.status(1),
        Some(RacerStatus::Out {
            reason: OutReason::TimeLimit,
            at: RaceTime::from_secs(2.0, HZ)
        })
    );
    assert!(events.contains(&ChallengeEvent::Out {
        slot: 1,
        reason: OutReason::TimeLimit
    }));
    // At 4 m a tick: gate 0 at 2.625 s is after the 2 s limit, so the bonus never comes.
    let mut r = run(&src, 1);
    drive(&mut r, 200, |_, t| wp(0.0, -4.0 * t as f64 + 5.0));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Out {
            reason: OutReason::TimeLimit,
            ..
        })
    ));
    // At 6 m a tick: gate 0 at 1.75 s brings the limit to 5 s, gate 1 at 3.42 s finishes.
    let mut r = run(&src, 1);
    for t in 0..19 {
        r.tick(&[wp(0.0, -6.0 * t as f64 + 5.0)]).unwrap();
    }
    assert_eq!(r.time_left(0), Some(RaceTime::from_secs(3.2, HZ)));
    drive(&mut r, 200, |_, t| wp(0.0, -6.0 * (t + 19) as f64 + 5.0));
    assert!(matches!(r.status(0), Some(RacerStatus::Finished { .. })));
}

#[test]
fn the_leash_warns_then_fails() {
    let mut src = sprint(1);
    src.leash = Some(Leash {
        distance_m: 150.0,
        grace_s: 1.0,
    });
    let mut r = run(&src, 1);
    // Out sideways at 10 m a tick: beyond 150 m of the gate (at z −100) from x ≈ 112.
    let mut events = Vec::new();
    let mut warned_at = None;
    for t in 0..40u64 {
        r.tick(&[wp(10.0 * t as f64, 0.0)]).unwrap();
        r.drain_events(&mut events);
        if warned_at.is_none() && events.contains(&ChallengeEvent::LeashWarning { slot: 0 }) {
            warned_at = Some(t);
        }
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    let warned_at = warned_at.unwrap();
    assert_eq!(warned_at, 12);
    assert!(events.contains(&ChallengeEvent::Out {
        slot: 0,
        reason: OutReason::Leash
    }));
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Out {
            reason: OutReason::Leash,
            at
        }) if at == RaceTime::from_ticks(22)
    ));
    // Coming back inside resets the grace.
    let mut r = run(&src, 1);
    for t in 0..60u64 {
        let x = if (t / 8) % 2 == 0 { 200.0 } else { 0.0 };
        r.tick(&[wp(x, 0.0)]).unwrap();
    }
    assert_eq!(r.status(0), Some(RacerStatus::Racing));
}

#[test]
fn a_racer_that_is_moved_takes_nothing_on_the_way() {
    let mut src = sprint(3);
    src.leash = Some(Leash {
        distance_m: 150.0,
        grace_s: 1.0,
    });
    let mut r = run(&src, 1);
    // Before the first tick there is nothing to move, and nothing breaks.
    r.moved(0, wp(0.0, 5.0)).unwrap();
    drive(&mut r, 1, |_, _| wp(0.0, 5.0));
    while r.phase() == RunPhase::Countdown {
        drive(&mut r, 1, |_, _| wp(0.0, 5.0));
    }
    r.moved(0, wp(0.0, -350.0)).unwrap();
    let events = drive(&mut r, 1, |_, _| wp(0.0, -350.0));
    assert!(gates_taken(&events, 0).is_empty());
    assert!(r.route(0).is_empty());
    assert_eq!((r.last_gate(0), r.next_gate(0)), (None, Some(0)));
    assert!(events.contains(&ChallengeEvent::LeashWarning { slot: 0 }));
    // Its leash starts anew: 9 ticks and 8 are not one second.
    drive(&mut r, 8, |_, _| wp(0.0, -350.0));
    r.moved(0, wp(0.0, -351.0)).unwrap();
    drive(&mut r, 8, |_, _| wp(0.0, -351.0));
    assert_eq!(r.status(0), Some(RacerStatus::Racing));
    r.moved(0, wp(0.0, -90.0)).unwrap();
    let events = drive(&mut r, 1, |_, _| wp(0.0, -110.0));
    assert_eq!(gates_taken(&events, 0), [0], "from there on it counts");
    assert_eq!((r.last_gate(0), r.route(0)), (Some(0), &[0][..]));
    // What is no place, no slot or a ghost's is refused.
    assert!(r.moved(0, wp(f64::NAN, 0.0)).is_err());
    assert!(r.moved(1, wp(0.0, 0.0)).is_err());
    assert_eq!((r.last_gate(1), r.route(1)), (None, &[][..]));
    let mut recorded = run(&src, 1);
    recorded.record_ghost(0).unwrap();
    drive(&mut recorded, 3, |_, _| wp(0.0, 5.0));
    let ghost = recorded.ghost(0).unwrap();
    let mut raced = run(&src, 2);
    raced.race_ghost(1, Arc::new(ghost)).unwrap();
    assert!(raced.is_ghost(1) && !raced.is_ghost(0));
    assert!(raced.moved(1, wp(0.0, 0.0)).is_err());
}

#[test]
fn a_game_rule_fails_a_racer() {
    let mut r = run(&sprint(2), 1);
    drive(&mut r, 5, |_, t| wp(0.0, -10.0 * t as f64 + 5.0));
    r.fail(0, key("wrecked"));
    let mut events = Vec::new();
    r.drain_events(&mut events);
    assert_eq!(
        events,
        vec![
            ChallengeEvent::Out {
                slot: 0,
                reason: OutReason::Rule(key("wrecked"))
            },
            ChallengeEvent::Ended {
                won: false,
                tier: None
            },
        ]
    );
    // Once out, nothing more happens to it.
    r.retire(0);
    r.drain_events(&mut events);
    assert_eq!(events.len(), 2);
}

#[test]
fn end_marks_racers_still_going_unfinished() {
    let mut r = run(&sprint(1), 2);
    drive(&mut r, 15, |slot, t| {
        wp(0.0, -[10.0, 2.0][usize::from(slot)] * t as f64 + 5.0)
    });
    assert!(matches!(
        r.status(0),
        Some(RacerStatus::Finished { place: 1, .. })
    ));
    r.end();
    assert_eq!(r.phase(), RunPhase::Ended);
    assert!(matches!(
        r.status(1),
        Some(RacerStatus::Out {
            reason: OutReason::Unfinished,
            ..
        })
    ));
    assert!(r.result().unwrap().won);
}

fn tiered(win: WinCondition) -> ChallengeSource {
    let mut src = sprint(1);
    src.win = win;
    src.tiers = vec![
        Tier {
            name: key("tier.a"),
            time_s: 5.0,
            points: 0,
        },
        Tier {
            name: key("tier.b"),
            time_s: 12.0,
            points: 0,
        },
        Tier {
            name: key("tier.c"),
            time_s: 20.0,
            points: 0,
        },
    ];
    src
}

/// The subject (slot 0) runs at `v` m a tick, slot 1 at 10.
fn outcome(src: &ChallengeSource, v: f64) -> (bool, Option<u8>) {
    let mut r = run(src, 2);
    drive(&mut r, 1000, |slot, t| {
        wp(0.0, -[v, 10.0][usize::from(slot)] * t as f64 + 5.0)
    });
    let result = r.result().unwrap();
    (result.won, result.tier)
}

#[test]
fn win_conditions_and_tiers() {
    // 105 m at 1 m a tick: 10.5 s, under tier b; at 0.6 m a tick 17.5 s, tier c.
    let src = tiered(WinCondition::Time { under_s: 15.0 });
    assert_eq!(outcome(&src, 1.0), (true, Some(1)));
    assert_eq!(outcome(&src, 0.6), (false, Some(2)));
    assert_eq!(outcome(&src, 0.5), (false, None));
    assert_eq!(outcome(&src, 30.0), (true, Some(0)));
    let src = tiered(WinCondition::Place { at_most: 1 });
    assert_eq!(outcome(&src, 1.0), (false, Some(1)));
    assert_eq!(outcome(&src, 11.0), (true, Some(0)));
    let src = tiered(WinCondition::Finish);
    assert_eq!(outcome(&src, 1.0), (true, Some(1)));
}

#[test]
fn rewards_follow_the_outcome() {
    let mut src = tiered(WinCondition::Time { under_s: 15.0 });
    let give = |name: &str| QuestEffect::GiveItem {
        item: key(name),
        count: 1,
    };
    src.rewards = vec![
        Reward {
            on: RewardOn::Win,
            effect: give("won"),
        },
        Reward {
            on: RewardOn::Lose,
            effect: give("lost"),
        },
        Reward {
            on: RewardOn::Finish,
            effect: give("finished"),
        },
        Reward {
            on: RewardOn::Tier(key("tier.a")),
            effect: give("a"),
        },
        Reward {
            on: RewardOn::Tier(key("tier.b")),
            effect: give("b"),
        },
        Reward {
            on: RewardOn::PlaceAtMost(1),
            effect: give("first"),
        },
    ];
    let challenge = Arc::new(src.cook().unwrap());
    let rewards = |v: f64| {
        let mut r = ChallengeRun::new(challenge.clone(), 2, 0, HZ).unwrap();
        drive(&mut r, 1000, |slot, t| {
            wp(0.0, -[v, 10.0][usize::from(slot)] * t as f64 + 5.0)
        });
        let mut out = Vec::new();
        r.result().unwrap().rewards(&challenge, &mut out);
        out
    };
    assert_eq!(rewards(1.0), vec![give("won"), give("finished"), give("b")]);
    assert_eq!(
        rewards(30.0),
        vec![
            give("won"),
            give("finished"),
            give("a"),
            give("b"),
            give("first")
        ]
    );
    assert_eq!(rewards(0.6), vec![give("lost"), give("finished")]);
}

#[test]
fn the_cook_refuses_bad_sources() {
    let good = || {
        let mut s = sprint(2);
        s.grid = vec![GridSlot {
            position: [0.0, 0.0, 5.0],
            yaw_deg: 0.0,
        }];
        s
    };
    assert!(good().cook().is_ok());
    type Edit = fn(&mut ChallengeSource);
    let cases: Vec<(&str, Edit)> = vec![
        ("newer version", |s| s.version = CHALLENGE_VERSION + 1),
        ("empty name", |s| s.name = " ".into()),
        ("no gates", |s| s.gates.clear()),
        ("too many gates", |s| {
            s.gates = vec![s.gates[0].clone(); euc_narrative::challenge::MAX_GATES + 1]
        }),
        ("zero laps", |s| s.laps = 0),
        ("any order with laps", |s| {
            s.order = GateOrder::AnyOrder;
            s.laps = 2;
        }),
        ("grid too long", |s| {
            s.grid = vec![s.grid[0]; euc_narrative::challenge::MAX_RACERS + 1]
        }),
        ("nan position", |s| s.gates[0].position[1] = f64::NAN),
        ("nan grid", |s| s.grid[0].yaw_deg = f64::INFINITY),
        ("zero width", |s| {
            s.gates[0].shape = GateShape::Plane {
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                half_width_m: 0.0,
                half_height_m: 1.0,
            }
        }),
        ("steep pitch", |s| {
            s.gates[0].shape = GateShape::Plane {
                yaw_deg: 0.0,
                pitch_deg: 90.0,
                half_width_m: 1.0,
                half_height_m: 1.0,
            }
        }),
        ("negative radius", |s| {
            s.gates[0].shape = GateShape::Cylinder {
                radius_m: -1.0,
                half_height_m: 1.0,
            }
        }),
        ("negative bonus", |s| s.gates[0].bonus_s = -1.0),
        ("negative countdown", |s| s.countdown_s = -1.0),
        ("zero time limit", |s| s.time_limit_s = Some(0.0)),
        ("zero leash", |s| {
            s.leash = Some(Leash {
                distance_m: 0.0,
                grace_s: 1.0,
            })
        }),
        ("negative grace", |s| {
            s.leash = Some(Leash {
                distance_m: 10.0,
                grace_s: -1.0,
            })
        }),
        ("zero place", |s| s.win = WinCondition::Place { at_most: 0 }),
        ("zero time win", |s| {
            s.win = WinCondition::Time { under_s: 0.0 }
        }),
        ("tiers slower first", |s| {
            s.tiers = vec![
                Tier {
                    name: key("x"),
                    time_s: 10.0,
                    points: 0,
                },
                Tier {
                    name: key("y"),
                    time_s: 10.0,
                    points: 0,
                },
            ]
        }),
        ("reward names no tier", |s| {
            s.rewards = vec![Reward {
                on: RewardOn::Tier(key("missing")),
                effect: QuestEffect::FailMission,
            }]
        }),
        ("reward place zero", |s| {
            s.rewards = vec![Reward {
                on: RewardOn::PlaceAtMost(0),
                effect: QuestEffect::FailMission,
            }]
        }),
    ];
    for (name, edit) in cases {
        let mut s = good();
        edit(&mut s);
        assert!(s.cook().is_err(), "{name} cooked");
    }
    // A run needs racers, a subject among them, room on the grid and a tick rate.
    let c = Arc::new(good().cook().unwrap());
    assert!(ChallengeRun::new(c.clone(), 0, 0, HZ).is_err());
    assert!(ChallengeRun::new(c.clone(), 2, 0, HZ).is_err());
    assert!(ChallengeRun::new(c.clone(), 1, 1, HZ).is_err());
    assert!(ChallengeRun::new(c.clone(), 1, 0, 0).is_err());
    let mut r = ChallengeRun::new(c, 1, 0, HZ).unwrap();
    assert!(r.tick(&[]).is_err());
    assert!(r.tick(&[wp(f64::NAN, 0.0)]).is_err());
}

#[test]
fn the_source_round_trips_through_ron() {
    let text = r#"(
        version: 1,
        name: "test.loop",
        title: 3,
        order: Sequential,
        laps: 2,
        gates: [
            (position: (0.0, 0.0, -100.0), shape: Plane(yaw_deg: 0.0, half_width_m: 8.0, half_height_m: 4.0)),
            (position: (0.0, 0.0, -200.0), shape: Cylinder(radius_m: 6.0, half_height_m: 4.0), bonus_s: 2.5),
        ],
        grid: [(position: (0.0, 0.0, 4.0)), (position: (3.0, 0.0, 4.0), yaw_deg: 0.0)],
        countdown_s: 3.0,
        time_limit_s: Some(60.0),
        win: Place(at_most: 3),
        tiers: [(name: "tier.a", time_s: 40.0)],
        rewards: [(on: Tier("tier.a"), effect: GiveItem(item: "token", count: 1))],
        on_win: Some("test.loop.won"),
    )"#;
    let src = ChallengeSource::from_ron(text).unwrap();
    assert_eq!(src.grid.len(), 2);
    assert_eq!(src.on_win, Some(key("test.loop.won")));
    let back = ChallengeSource::from_ron(&src.to_ron().unwrap()).unwrap();
    assert_eq!(back, src);
    let cooked = src.cook().unwrap();
    assert_eq!(
        cooked.grid_pose(1).unwrap().0,
        WorldPos(DVec3::new(3.0, 0.0, 4.0))
    );
    assert!(cooked.grid_pose(2).is_none());
    assert_eq!(
        cooked.start_source().position,
        WorldPos(DVec3::new(0.0, 0.0, 4.0))
    );
}

#[test]
fn the_cook_is_the_same_bits_twice() {
    let course = Loop::square(250.0);
    let mut src = source(course.gates());
    src.laps = 3;
    let (a, b) = (src.cook().unwrap(), src.cook().unwrap());
    assert_eq!(a, b);
    assert_eq!(a.course_hash(), b.course_hash());
    // Pinned: the cook's trig is `det::soft`, so these bits hold on every platform.
    let forward = match a.gates()[0].kind {
        euc_narrative::challenge::GateKind::Plane { forward, .. } => forward,
        _ => unreachable!(),
    };
    assert_eq!(
        forward.map(f64::to_bits),
        [4607182418800017408, 0, 13587824233749151744]
    );
    let mut moved = src.clone();
    moved.gates[2].position[0] += 0.001;
    assert_ne!(moved.cook().unwrap().course_hash(), a.course_hash());
    let mut retitled = src.clone();
    retitled.title = LocKey(99);
    assert_eq!(retitled.cook().unwrap().course_hash(), a.course_hash());
}

fn random_course(rng: &mut Rng) -> ChallengeSource {
    let gates = 1 + rng.range_u32(0..8) as usize;
    let mut src = source(
        (0..gates)
            .map(|_| {
                let (x, z) = (rng.f64() * 400.0 - 200.0, rng.f64() * 400.0 - 200.0);
                if rng.range_u32(0..2) == 0 {
                    plane(x, z, rng.f64() - 0.5, rng.f64() - 0.5)
                } else {
                    cylinder(x, z, 5.0 + rng.f64() * 30.0)
                }
            })
            .collect(),
    );
    if rng.range_u32(0..2) == 0 {
        src.order = GateOrder::AnyOrder;
    } else {
        src.laps = 1 + rng.range_u32(0..3);
    }
    if rng.range_u32(0..2) == 0 {
        src.time_limit_s = Some(5.0 + rng.f64() * 60.0);
    }
    if rng.range_u32(0..3) == 0 {
        src.leash = Some(Leash {
            distance_m: 100.0 + rng.f64() * 300.0,
            grace_s: rng.f64() * 2.0,
        });
    }
    src
}

/// Runs a seeded course with seeded wandering racers; returns the events and result bytes.
fn random_run(seed: u64) -> (String, Vec<u8>) {
    let mut rng = Rng::stream(seed, StreamId::from_name("narr08.course"));
    let src = random_course(&mut rng);
    let racers = 1 + rng.range_u32(0..4) as u16;
    let mut r = run(&src, racers);
    // Each racer heads for a seeded target and turns to a new one every so often.
    let mut pos: Vec<(f64, f64)> = (0..racers).map(|_| (0.0, 0.0)).collect();
    let mut events = Vec::new();
    let gates: Vec<[f64; 3]> = r.challenge().gates().iter().map(|g| g.centre).collect();
    for tick in 0..600u64 {
        for (slot, p) in pos.iter_mut().enumerate() {
            let target = match r.next_gate(slot as u16) {
                Some(g) if rng.range_u32(0..4) != 0 => (gates[g as usize][0], gates[g as usize][2]),
                _ => (rng.f64() * 600.0 - 300.0, rng.f64() * 600.0 - 300.0),
            };
            let (dx, dz) = (target.0 - p.0, target.1 - p.1);
            let len = (dx * dx + dz * dz).sqrt().max(1e-9);
            let step = 3.0 + rng.f64() * 9.0;
            p.0 += dx / len * step;
            p.1 += dz / len * step;
        }
        if tick == 300 && rng.range_u32(0..4) == 0 {
            r.fail(0, key("wrecked"));
        }
        let positions: Vec<WorldPos> = pos.iter().map(|p| wp(p.0, p.1)).collect();
        r.tick(&positions).unwrap();
        r.drain_events(&mut events);
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    r.end();
    r.drain_events(&mut events);
    let result = r.result().unwrap();
    let bytes = result.to_bytes();
    assert_eq!(
        euc_narrative::challenge::ChallengeResult::from_bytes(&bytes).unwrap(),
        result
    );
    (format!("{events:?}"), bytes)
}

#[test]
fn same_positions_give_the_same_events_and_bytes() {
    let mut finishes = 0;
    for seed in 0..400 {
        let a = random_run(seed);
        let b = random_run(seed);
        assert_eq!(a, b, "seed {seed}");
        finishes += a.0.matches("Finished").count();
    }
    // The seeded racers do finish courses, so the comparison covers finishes too.
    assert!(finishes > 50, "{finishes}");
}

const WAITS_ON_RACE: &str = r#"(
    version: 1,
    title: 1,
    objectives: [(id: 1, text: 2)],
    nodes: [
        (id: 1, kind: Start),
        (id: 2, kind: Objective(objective: 1, on: Event("test.race.won"))),
        (id: 3, kind: Succeed),
    ],
    edges: [(1, 2), (2, 3)],
)"#;

#[test]
fn the_system_sends_events_rewards_and_quest_events() {
    let mut world = World::new(WorldDesc::default());
    add_challenge_system(&mut world);
    add_mission_system(&mut world);
    world.insert_resource(ChallengeRecords::new());
    let graph = Arc::new(
        QuestSource::from_ron(WAITS_ON_RACE)
            .unwrap()
            .cook(AssetId(0x08))
            .unwrap(),
    );
    start_mission(&mut world, MissionDirector::new(graph, Vec::new()), 1);

    let mut src = sprint(2);
    src.grid = vec![
        GridSlot {
            position: [0.0, 0.0, 5.0],
            yaw_deg: 0.0,
        },
        GridSlot {
            position: [3.0, 0.0, 5.0],
            yaw_deg: 0.0,
        },
    ];
    src.on_win = Some(key("test.race.won"));
    src.rewards = vec![Reward {
        on: RewardOn::Win,
        effect: QuestEffect::GiveItem {
            item: key("token"),
            count: 2,
        },
    }];
    let challenge: Arc<Challenge> = Arc::new(src.cook().unwrap());
    start_challenge(
        &mut world,
        ChallengeRun::new(challenge.clone(), 2, 0, HZ).unwrap(),
    );
    // Slot 0 is driven; slot 1 has no racer and stays on its grid slot.
    let racer = world.spawn();
    let mut seen = Vec::new();
    let mut effects = Vec::new();
    for t in 0..60u64 {
        world
            .insert(
                racer,
                Racer {
                    slot: 0,
                    position: wp(0.0, -10.0 * t as f64 + 5.0),
                },
            )
            .unwrap();
        world.run_schedule();
        seen.extend(world.read_events::<ChallengeEvent>());
        effects.extend(world.read_events::<QuestEffect>());
        if t == 30 {
            // Slot 1 never moved; the game ends the run.
            world.resource_mut::<ActiveChallenge>().unwrap().run.end();
        }
    }
    assert!(seen.contains(&ChallengeEvent::Go));
    assert!(seen.iter().any(|e| matches!(
        e,
        ChallengeEvent::Finished {
            slot: 0,
            place: 1,
            ..
        }
    )));
    assert_eq!(
        seen.iter()
            .filter(|e| matches!(e, ChallengeEvent::Ended { won: true, .. }))
            .count(),
        1
    );
    assert!(effects.contains(&QuestEffect::GiveItem {
        item: key("token"),
        count: 2
    }));
    // The mission waited on the race and succeeded.
    assert_eq!(
        world.resource::<MissionJournal>().unwrap().state,
        MissionState::Succeeded
    );
    let records = world.resource::<ChallengeRecords>().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records.best(challenge.id()).unwrap().won);
}
