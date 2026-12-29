//! Lights that are tied to the clock, so that a road has green after green, and a phase that a game
//! asks for (POP-19).

#[path = "support/errands.rs"]
mod errands;
#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use errands::*;
use euc_nav::{ConnectorKind, JunctionId, LaneConnector, LaneGraph, SignalSlotId, SignalState};
use euc_population::{
    send_member, wave_offset_s, AgentId, ArmSet, SignalPhase, SignalPlan, Traffic, TrafficVehicles,
};
use roads::*;
use town::{anywhere, at, everywhere, record, Town, HZ};

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;
/// Amber in a street of 13.9 m/s, and the second of red after it, in ticks.
const AMBER: u64 = 209;
const RED: u64 = 60;

fn phase(arms: &[u8], green_s: f32) -> SignalPhase {
    SignalPhase {
        arms: ArmSet::of(arms).unwrap(),
        green_s,
    }
}

/// The arms of a [`cross`] that face each other together: 12 s, and 8 s.
fn two_phases(offset_s: Option<f32>) -> SignalPlan {
    SignalPlan {
        phases: vec![phase(&[0, 2], 12.0), phase(&[1, 3], 8.0)],
        offset_s,
    }
}

/// The state that some arm of a junction shows but red, and the arms that show it.
fn shows(g: &LaneGraph, junction: JunctionId) -> (SignalState, Vec<u8>) {
    let slots: Vec<_> = g
        .signal_slots()
        .filter(|s| s.junction == junction)
        .collect();
    let showing = |state| -> Vec<u8> {
        let mine = slots.iter().filter(|s| g.signal_state(**s) == state);
        mine.map(|s| s.arm).collect()
    };
    let (green, amber) = (showing(SignalState::Green), showing(SignalState::Amber));
    assert!(green.is_empty() || amber.is_empty(), "{green:?} {amber:?}");
    if !green.is_empty() {
        (SignalState::Green, green)
    } else if !amber.is_empty() {
        (SignalState::Amber, amber)
    } else {
        (SignalState::Red, Vec::new())
    }
}

/// What a junction shows, one after the other, and from which tick on.
#[derive(Default)]
struct Seen(Vec<(u64, SignalState, Vec<u8>)>);

impl Seen {
    fn look(&mut self, g: &LaneGraph, junction: JunctionId, tick: u64) {
        let (state, arms) = shows(g, junction);
        if self
            .0
            .last()
            .is_none_or(|(_, s, a)| (*s, a) != (state, &arms))
        {
            self.0.push((tick, state, arms));
        }
    }

    /// When these arms got green, and for how long: the ones that have ended.
    fn greens(&self, arms: &[u8]) -> Vec<(u64, u64)> {
        let two = self.0.windows(2);
        let mine = two.filter(|w| w[0].1 == SignalState::Green && w[0].2 == arms);
        mine.map(|w| (w[0].0, w[1].0 - w[0].0)).collect()
    }
}

fn run(g: &mut LaneGraph, traffic: &mut Traffic, seen: &mut Seen, ticks: std::ops::Range<u64>) {
    for tick in ticks {
        traffic.step(g);
        seen.look(g, junction(0), tick);
    }
}

#[test]
fn an_offset_is_kept() {
    let cycle = 720 + 480 + 2 * (AMBER + RED);
    for (offset_s, offset) in [(0.0, 0), (7.5, 450), (35.0, 2_100)] {
        let mut g = cross(200.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        let plan = two_phases(Some(offset_s));
        traffic.signals.set_plan(junction(0), plan).unwrap();
        let mut seen = Seen::default();
        run(&mut g, &mut traffic, &mut seen, 0..11 * cycle);
        let greens = seen.greens(&[0, 2]);
        assert!(greens.len() >= 10, "{greens:?}");
        let due = |tick: u64| (tick + 10 * cycle - offset).is_multiple_of(cycle);
        // The first may have been on when the lights began.
        for (from, long) in greens.iter().filter(|g| g.0 > 0) {
            assert!(due(*from) && *long == 720, "{offset_s}: {from} {long}");
        }
        for (from, long) in seen.greens(&[1, 3]).iter().skip(1) {
            assert!(due(*from - 720 - AMBER - RED) && *long == 480, "{from}");
        }

        // It unloads and comes again, in every part of the cycle.
        for part in 0..12 {
            let start = 11 * cycle + part * (3 * cycle + cycle / 12);
            let mut seen = Seen::default();
            let chunks = cross(200.0).chunks();
            for chunk in &chunks {
                assert!(g.remove_chunk(chunk.key));
            }
            run_blank(&mut g, &mut traffic, cycle / 12);
            for chunk in chunks {
                g.insert_chunk(chunk).unwrap();
            }
            let from = start + cycle / 12;
            run(
                &mut g,
                &mut traffic,
                &mut seen,
                from..start + 3 * cycle + cycle / 12,
            );
            for arms in [[0, 2], [1, 3]] {
                let greens = seen.greens(&arms);
                assert!(greens.len() >= 2);
                assert!(greens.iter().all(|g| g.1 >= 180), "{greens:?}");
                let before = if arms[0] == 0 { 0 } else { 720 + AMBER + RED };
                // One that was on at once, or came early, is not the first that is due.
                assert!(greens[1..].iter().all(|g| due(g.0 - before)), "{greens:?}");
            }
        }
    }
}

/// With nothing loaded.
fn run_blank(g: &mut LaneGraph, traffic: &mut Traffic, ticks: u64) {
    for _ in 0..ticks {
        traffic.step(g);
    }
}

/// Cars that are still in the junction make a phase start late. It ends on time, so the next is not
/// later for it.
#[test]
fn an_offset_is_kept_with_traffic() {
    let mut town = Town::new(grid(4, 100.0).graph(), anywhere(), Told::default());
    let ids: Vec<_> = town.lanes.junctions().map(|(id, _, _)| id).collect();
    town.populate();
    let mut plans = Vec::new();
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    for (i, id) in (0..).zip(&ids) {
        let mut plan = traffic.signals().plan(*id).unwrap().clone();
        plan.offset_s = Some(i as f32 * 3.1);
        plans.push(plan.clone());
        traffic.signals_mut().set_plan(*id, plan).unwrap();
    }
    town.fill(150, 16.0, 7);
    town.sources(everywhere(150.0, 150.0));
    let mut seen: Vec<_> = ids.iter().map(|_| Seen::default()).collect();
    for tick in 1..20 * MINUTE {
        town.populate();
        for (seen, id) in seen.iter_mut().zip(&ids) {
            seen.look(&town.lanes, *id, tick);
        }
    }
    assert!(town.flow().stats().cars > 140);
    let (mut latest, mut least, mut late, mut all) = (0, u64::MAX, 0, 0);
    for ((i, seen), plan) in (0..).zip(&seen).zip(&plans) {
        let count = plan.phases.len() as u64;
        let cycle = count * (720 + AMBER + RED);
        let offset = (i as f32 * 3.1 * HZ as f32).round() as u64;
        for (k, phase) in (0..).zip(&plan.phases) {
            let arms: Vec<u8> = phase.arms.iter().collect();
            // Those of the first two cycles: what was on before the plan, and the first by the clock.
            for (from, long) in seen.greens(&arms) {
                if from < 2 * cycle {
                    continue;
                }
                let by = (from + 100 * cycle - offset - k * (cycle / count)) % cycle;
                latest = latest.max(by);
                least = least.min(long);
                late += u32::from(by > 0);
                all += 1;
            }
        }
    }
    println!(
        "{late} of {all} greens late, by {:.1} s at most; the shortest {:.1} s",
        latest as f32 / HZ as f32,
        least as f32 / HZ as f32
    );
    assert!(late > 100 && latest <= 10 * SECOND, "{late} {latest}");
    assert!(least >= 3 * SECOND, "{least}");
}

fn signal_of(connector: &LaneConnector) -> Option<SignalSlotId> {
    match connector.kind {
        ConnectorKind::Junction { signal, .. } => Some(signal),
        ConnectorKind::Continue => None,
    }
}

/// Five junctions 200 m apart, each with a street across.
fn a_long_road() -> Roads {
    let mut r = Roads::default();
    let j: Vec<_> = (0..5).map(|i| r.junction(200.0 * i as f32, 0.0)).collect();
    for i in 0..5 {
        let x = 200.0 * i as f32;
        let from = if i == 0 {
            End::Open(-300.0, 0.0)
        } else {
            End::At(j[i - 1])
        };
        r.street(from, End::At(j[i]), TWO_WAY);
        r.street(End::Open(x, -150.0), End::At(j[i]), TWO_WAY);
        r.street(End::At(j[i]), End::Open(x, 150.0), TWO_WAY);
    }
    r.street(End::At(j[4]), End::Open(1_200.0, 0.0), TWO_WAY);
    r
}

#[test]
fn a_green_wave() {
    const CARS: u64 = 8;
    let stands = |wave: bool| {
        let (mut town, _) = town_of(a_long_road(), (400.0, 0.0));
        let near = [0.0, 400.0, 800.0].map(|x| everywhere(x, 0.0));
        town.sources(near.into_iter().flatten().collect());
        town.populate();
        let slots: Vec<_> = town.lanes.signal_slots().collect();
        // The arms along the road are those whose cars go along x.
        let along: Vec<_> = town
            .lanes
            .lanes()
            .filter(|(_, l)| l.direction_at(l.length_m()).x.abs() > 0.9)
            .flat_map(|(id, _)| town.lanes.successors(id).iter().filter_map(signal_of))
            .collect();
        let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
        for i in 0..5 {
            let id = junction(i);
            let arms = |is_along: bool| {
                let mine = slots.iter().filter(|s| s.junction == id);
                let arms = mine.filter(|s| along.contains(s) == is_along);
                arms.map(|s| s.arm).collect::<Vec<_>>()
            };
            let plan = SignalPlan {
                phases: vec![phase(&arms(true), 20.0), phase(&arms(false), 12.0)],
                offset_s: Some(if wave {
                    wave_offset_s(200.0 * i as f32, LIMIT_MPS)
                } else {
                    0.0
                }),
            };
            traffic.signals_mut().set_plan(id, plan).unwrap();
        }
        for id in 0..CARS {
            town.add(record(id, 1, at(-40.0 - 12.0 * id as f64, 1.75), id));
        }
        for _ in 0..SECOND {
            town.populate();
        }
        assert_eq!(town.flow().stats().cars, CARS as u32);
        for id in 0..CARS {
            let to = errand(at(1_100.0, 1.75), 0.0);
            send_member(&mut town.world, AgentId(id), to, false).unwrap();
        }
        let mut goes = [true; CARS as usize];
        let mut stands = 0;
        for tick in 0..6 * MINUTE {
            town.populate();
            let mut left = 0;
            for (id, goes) in (0..).zip(&mut goes) {
                let Some(pose) = town.flow().pose(&town.lanes, AgentId(id)) else {
                    continue;
                };
                let x = pose.pos.0.x;
                left += u32::from(x < 830.0);
                // From the first junction on; at that one they all wait.
                if *goes && pose.speed_mps < 0.1 && (20.0..830.0).contains(&x) {
                    stands += 1;
                }
                *goes = pose.speed_mps > if *goes { 0.1 } else { 2.0 };
            }
            if left == 0 {
                println!(
                    "wave {wave}: {stands} stands, through in {} s",
                    tick / SECOND
                );
                return stands;
            }
        }
        panic!("they never came through");
    };
    let (with, without) = (stands(true), stands(false));
    assert!(without >= 8 && with * 2 <= without, "{with} {without}");
}

/// A cross whose first phase is green now.
fn begun() -> (LaneGraph, Traffic, Seen, u64) {
    let mut g = cross(200.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    traffic
        .signals
        .set_plan(junction(0), two_phases(Some(0.0)))
        .unwrap();
    let mut seen = Seen::default();
    run(&mut g, &mut traffic, &mut seen, 0..1);
    // From now on without a clock: a new plan begins with its first phase.
    traffic
        .signals
        .set_plan(junction(0), two_phases(None))
        .unwrap();
    let began = 720 + AMBER + RED;
    run(&mut g, &mut traffic, &mut seen, 1..began + 1);
    assert_eq!(seen.0.last().unwrap().0, began);
    assert_eq!(shows(&g, junction(0)), (SignalState::Green, vec![0, 2]));
    (g, traffic, Seen::default(), began)
}

#[test]
fn a_phase_is_forced() {
    let green = SignalState::Green;
    // Asked for in the green of the other, in its amber and in the red after it.
    for (wait, amber_from) in [(300, 300), (720 + 50, 720), (720 + AMBER + 30, 720)] {
        let (mut g, mut traffic, mut seen, began) = begun();
        let now = began + wait;
        run(&mut g, &mut traffic, &mut seen, began + 1..now);
        traffic.signals.force_phase(junction(0), 1, 20.0).unwrap();
        run(&mut g, &mut traffic, &mut seen, now..now + 4_000);
        let starts = began + amber_from + AMBER + RED;
        let long = 20 * SECOND;
        let next = starts + long + AMBER + RED;
        assert_eq!(seen.greens(&[1, 3])[0], (starts, long), "{wait}");
        // Then the plan goes on with the one after it, for its own time.
        assert!(seen.greens(&[0, 2]).contains(&(next, 720)), "{wait}");
        // Amber and red are whole.
        for w in seen.0.windows(2).skip(1) {
            match w[0].1 {
                SignalState::Amber => assert_eq!(w[1].0 - w[0].0, AMBER),
                SignalState::Red => assert_eq!(w[1].0 - w[0].0, RED),
                _ => {}
            }
        }
    }

    // In its own green it stays, from now on, longer or shorter.
    for seconds in [2, 60] {
        let (mut g, mut traffic, mut seen, began) = begun();
        run(&mut g, &mut traffic, &mut seen, began + 1..began + 300);
        let phase = traffic.signals.force_phase(junction(0), 0, seconds as f32);
        phase.unwrap();
        let ends = began + 300 + seconds * SECOND;
        run(&mut g, &mut traffic, &mut seen, began + 300..ends + 600);
        let amber = seen.0.iter().find(|s| s.1 == SignalState::Amber).unwrap();
        assert_eq!((amber.0, &amber.2), (ends, &vec![0, 2]));
        assert_eq!(seen.0.last().unwrap().1, green);
    }

    // The second call counts.
    let (mut g, mut traffic, mut seen, began) = begun();
    run(&mut g, &mut traffic, &mut seen, began + 1..began + 300);
    traffic.signals.force_phase(junction(0), 1, 20.0).unwrap();
    traffic.signals.force_phase(junction(0), 1, 5.0).unwrap();
    run(&mut g, &mut traffic, &mut seen, began + 300..began + 2_000);
    assert_eq!(seen.greens(&[1, 3])[0].1, 5 * SECOND);

    // With an offset the clock has it again after that.
    let mut g = cross(200.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let plan = two_phases(Some(0.0));
    traffic.signals.set_plan(junction(0), plan).unwrap();
    let mut seen = Seen::default();
    run(&mut g, &mut traffic, &mut seen, 0..300);
    traffic.signals.force_phase(junction(0), 1, 47.0).unwrap();
    run(&mut g, &mut traffic, &mut seen, 300..20_000);
    let greens = seen.greens(&[0, 2]);
    let (last, cycle) = (&greens[2..], 720 + 480 + 2 * (AMBER + RED));
    assert!(last.len() > 5);
    assert!(last.iter().all(|g| g.0.is_multiple_of(cycle) && g.1 == 720));
}

/// A car that is in the junction is waited for.
#[test]
fn a_forced_phase_waits_for_the_junction() {
    let (mut town, _) = town_of(cross(200.0), (0.0, 0.0));
    town.populate();
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    let signals = traffic.signals_mut();
    signals.set_plan(junction(0), two_phases(None)).unwrap();
    town.fill(16, 20.0, 3);
    let mut waited = 0;
    let mut asked = 0;
    for tick in 0..10 * MINUTE {
        let before = shows(&town.lanes, junction(0));
        let was_in = town.flow().occupies(junction(0));
        if tick % (7 * SECOND) == 0 {
            asked += 1;
            let signals = town.world.resource_mut::<TrafficVehicles>().unwrap();
            let forced = signals
                .signals_mut()
                .force_phase(junction(0), asked % 2, 4.0);
            forced.unwrap();
        }
        town.populate();
        let now = shows(&town.lanes, junction(0));
        if now.0 == SignalState::Green && before.0 == SignalState::Red {
            assert!(!was_in, "at tick {tick}");
        }
        waited += u32::from(before.0 == SignalState::Red && was_in);
    }
    assert!(waited > 60, "{waited}");
}

#[test]
fn what_is_refused() {
    let mut g = cross(200.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let j = junction(0);
    for offset_s in [-1.0, 3_601.0, f32::NAN] {
        assert!(traffic
            .signals
            .set_plan(j, two_phases(Some(offset_s)))
            .is_err());
    }
    traffic.signals.set_plan(j, two_phases(None)).unwrap();
    let signals = &mut traffic.signals;
    assert!(signals.force_phase(j, 0, 5.0).is_err(), "not loaded yet");
    traffic.step(&mut g);
    let signals = &mut traffic.signals;
    assert!(signals.force_phase(junction(7), 0, 5.0).is_err());
    assert!(signals.force_phase(j, 2, 5.0).is_err());
    for seconds in [0.5, 601.0, f32::NAN, f32::INFINITY] {
        assert!(signals.force_phase(j, 0, seconds).is_err(), "{seconds}");
    }
    // In a new plan it is forgotten, and with no lights there is none.
    signals.force_phase(j, 1, 600.0).unwrap();
    let mut long = two_phases(None);
    long.phases[1].green_s = 5.0;
    signals.set_plan(j, long).unwrap();
    let mut seen = Seen::default();
    run(&mut g, &mut traffic, &mut seen, 1..4_000);
    assert!(seen
        .greens(&[1, 3])
        .contains(&(seen.greens(&[1, 3])[0].0, 300)));
    // As when the junction unloads.
    traffic.signals.force_phase(j, 1, 600.0).unwrap();
    for chunk in cross(200.0).chunks() {
        assert!(g.remove_chunk(chunk.key));
        run_blank(&mut g, &mut traffic, 1);
        g.insert_chunk(chunk).unwrap();
    }
    let mut seen = Seen::default();
    run(&mut g, &mut traffic, &mut seen, 0..4_000);
    assert!(seen.greens(&[1, 3]).iter().all(|g| g.1 <= 300));
    // One phase stays green, and is nothing to force.
    let always = SignalPlan {
        phases: vec![phase(&[0, 1, 2, 3], 5.0)],
        offset_s: Some(4.0),
    };
    traffic.signals.set_plan(j, always).unwrap();
    run_blank(&mut g, &mut traffic, 3_000);
    traffic.signals.force_phase(j, 0, 5.0).unwrap();
    for _ in 0..3_000 {
        traffic.step(&mut g);
        assert_eq!(shows(&g, j), (SignalState::Green, vec![0, 1, 2, 3]));
    }
    traffic.signals.set_plan(j, SignalPlan::none()).unwrap();
    run_blank(&mut g, &mut traffic, 3_000);
    assert!(traffic.signals.force_phase(j, 0, 5.0).is_err());

    for (along_m, speed_mps) in [(100.0, 0.0), (f32::NAN, 10.0), (-50.0, 10.0), (50.0, -1.0)] {
        assert_eq!(wave_offset_s(along_m, speed_mps), 0.0);
    }
    assert_eq!(wave_offset_s(100.0, 10.0), 10.0);
    assert_eq!(wave_offset_s(1.0e9, 10.0), 3_600.0);
}

/// Offsets on one row and a phase forced now and then, with the cars put in forwards and backwards.
#[test]
fn the_same_twice() {
    let run = |backwards: bool| {
        let mut town = Town::new(grid(4, 100.0).graph(), anywhere(), Told::default());
        town.sources(everywhere(150.0, 150.0));
        town.populate();
        let lanes: Vec<_> = town.lanes.lanes().map(|(_, l)| l.point_at(20.0)).collect();
        let mut cars: Vec<_> = (0..).zip(lanes).take(80).collect();
        if backwards {
            cars.reverse();
        }
        for (id, place) in cars {
            town.add(record(id, 1, place, 5));
        }
        let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
        for i in 4..8 {
            let mut plan = traffic.signals().plan(junction(i)).unwrap().clone();
            plan.offset_s = Some(wave_offset_s(100.0 * i as f32, 13.9));
            traffic.signals_mut().set_plan(junction(i), plan).unwrap();
        }
        let mut seen = Vec::new();
        for tick in 0..10 * MINUTE {
            if tick % (23 * SECOND) == 0 {
                let at = junction((tick / (23 * SECOND) % 16) as usize);
                let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
                traffic.signals_mut().force_phase(at, 1, 6.0).unwrap();
            }
            town.populate();
            let states: Vec<_> = town.lanes.signal_slots().collect();
            let states: Vec<_> = states.iter().map(|s| town.lanes.signal_state(*s)).collect();
            seen.push((town.flow().state_hash(), states));
        }
        seen
    };
    assert!(run(false) == run(true));
}
