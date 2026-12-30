//! Cars and signals on the lane graph (POP-02, POP-16): the distance cars keep, the signals they
//! stop at, who gives way to whom, the junctions they leave free, and that no two of them ever
//! touch.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/watch.rs"]
mod watch;

use std::collections::BTreeMap;

use euc_nav::{JunctionId, LaneGraph, LaneId, SignalSlotId, SignalState};
use euc_population::{
    AgentId, ArmSet, DriverParams, PopulationError, SignalPhase, SignalPlan, Traffic, TrafficCar,
    TrafficFlow,
};
use roads::*;
use watch::*;

const HZ: u32 = 60;

fn car(id: u64, seed: u64, (lane, s_m): (LaneId, f32)) -> TrafficCar {
    TrafficCar {
        id: AgentId(id),
        seed,
        lane,
        s_m,
        speed_mps: 0.0,
        length_m: CAR_M,
        width_m: 1.8,
        driver: DriverParams::default(),
    }
}

/// Puts up to `count` cars on the lanes, one every `every` metres of each, `first` and up.
fn fill(flow: &mut TrafficFlow, g: &LaneGraph, count: usize, every: f32, seed: u64) -> usize {
    let mut put = 0;
    let mut s_m = CAR_M + 1.0;
    while put < count && s_m < 1_000.0 {
        for (id, lane) in g.lanes() {
            if put < count && s_m < lane.length_m() {
                let new = car(put as u64, seed + put as u64, (id, s_m));
                put += usize::from(flow.insert(g, new).is_ok());
            }
        }
        s_m += every;
    }
    put
}

/// The front's place on the ground, and its speed.
fn front(g: &LaneGraph, flow: &TrafficFlow, id: u64) -> (f64, f64, f32) {
    let p = flow.pose(g, AgentId(id)).unwrap();
    (p.pos.0.x, p.pos.0.z, p.speed_mps)
}

/// A seed with which a car put at `at` leaves the junction by a place `there` accepts.
fn seed_for(g: &LaneGraph, at: (LaneId, f32), there: impl Fn(f64, f64) -> bool) -> u64 {
    let goes = |seed: &u64| {
        let mut flow = TrafficFlow::new(HZ).unwrap();
        flow.insert(g, car(0, *seed, at)).unwrap();
        (0..3_600).any(|_| {
            flow.step(g);
            let (x, z, _) = front(g, &flow, 0);
            there(x, z)
        })
    };
    (0..64).find(goes).expect("a seed for every way out")
}

fn inside(x: f64, z: f64) -> bool {
    let r = f64::from(RADIUS_M);
    x.abs() < r && z.abs() < r
}

fn slot_of(g: &LaneGraph, lane: LaneId) -> SignalSlotId {
    g.signal_slot(junction(0), lane).unwrap()
}

/// The gap a driver of `headway_s` keeps behind a car at a steady 10 m/s.
fn steady_gap(headway_s: f32) -> f64 {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(3_000.0, 0.0), ONE_WAY);
    let g = r.graph();
    let mut flow = TrafficFlow::new(HZ).unwrap();
    let mut lead = car(1, 0, lane_at(&g, 60.0, 0.0, 1.0, 0.0));
    lead.driver.desired_speed_factor = 10.0 / LIMIT_MPS;
    let mut next = car(0, 0, lane_at(&g, 20.0, 0.0, 1.0, 0.0));
    next.driver.time_headway_s = headway_s;
    flow.insert(&g, lead).unwrap();
    flow.insert(&g, next).unwrap();
    for _ in 0..200 * HZ {
        flow.step(&g);
    }
    let (ahead, behind) = (front(&g, &flow, 1), front(&g, &flow, 0));
    assert!(
        (ahead.2 - 10.0).abs() < 0.05,
        "the car ahead does {}",
        ahead.2
    );
    ahead.0 - f64::from(CAR_M) - behind.0
}

#[test]
fn a_car_keeps_the_models_distance() {
    // (2 + 10 T) / sqrt(1 - (10 / 13.9)^4)
    for (headway_s, gap) in [(1.5, 19.87), (1.0, 14.02)] {
        let kept = steady_gap(headway_s);
        assert!((kept - gap).abs() < gap * 0.02, "{headway_s} s: {kept} m");
    }
}

#[test]
fn a_car_stops_at_red_and_goes_at_green() {
    let line = -f64::from(RADIUS_M);
    let mut g = cross(200.0).graph();
    let at = lane_at(&g, -150.0, 1.75, 1.0, 0.0);
    let last = lane_at(&g, -20.0, 1.75, 1.0, 0.0).0;
    let slot = slot_of(&g, last);

    g.set_signal_state(slot, SignalState::Red);
    let mut flow = TrafficFlow::new(HZ).unwrap();
    flow.insert(&g, car(0, 0, at)).unwrap();
    for _ in 0..40 * HZ {
        flow.step(&g);
        assert!(front(&g, &flow, 0).0 <= line);
    }
    let (x, _, v) = front(&g, &flow, 0);
    assert!(v < 0.01 && x > line - 5.0, "stands at {x}, {v} m/s");
    assert_eq!(flow.stats().held_by_signal, 1);
    g.set_signal_state(slot, SignalState::Green);
    for _ in 0..HZ {
        flow.step(&g);
    }
    assert!(front(&g, &flow, 0).2 > 0.5);
    assert_eq!(flow.stats().held_by_signal, 0);

    // With the slot `Off` it does not stop. Amber stops it where it can, and not where it is
    // too near: 13.9 m/s needs 32 m at 3 m/s².
    for (lit_at, stops) in [(0.0, false), (40.0, true), (25.0, false)] {
        g.set_signal_state(slot, SignalState::Off);
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let straight = seed_for(&g, at, |x, z| x > 16.0 && z.abs() < 5.0);
        flow.insert(&g, car(0, straight, at)).unwrap();
        let mut slowest = f32::INFINITY;
        for _ in 0..40 * HZ {
            flow.step(&g);
            let (x, _, v) = front(&g, &flow, 0);
            if line - x < lit_at && x < line {
                g.set_signal_state(slot, SignalState::Amber);
            }
            if x > -45.0 {
                slowest = slowest.min(v);
            }
            if x > 30.0 {
                break;
            }
        }
        let (x, _, v) = front(&g, &flow, 0);
        if stops {
            assert!(v < 0.01 && x < line, "amber at {lit_at} m: {x}, {v} m/s");
        } else {
            assert!(x > 30.0 && slowest > 10.0, "amber at {lit_at} m: {slowest}");
        }
    }
}

/// A street into a junction, one out of it `out_m` long, and ten hurried drivers close behind
/// each other: a car must see its line past the one in front.
fn hurried_line(out_m: f32) -> (LaneGraph, TrafficFlow) {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(End::Open(-800.0, 0.0), End::At(j), ONE_WAY);
    r.street(End::At(j), End::Open(out_m, 0.0), ONE_WAY);
    let g = r.graph();
    let mut flow = TrafficFlow::new(HZ).unwrap();
    for id in 0..10u64 {
        let mut c = car(id, id, lane_at(&g, -700.0 - 8.0 * id as f32, 0.0, 1.0, 0.0));
        c.driver.desired_speed_factor = 1.5;
        c.driver.time_headway_s = 0.5;
        flow.insert(&g, c).unwrap();
    }
    (g, flow)
}

#[test]
fn a_line_of_cars_stops_at_red() {
    let line = -f64::from(RADIUS_M);
    let (mut g, mut flow) = hurried_line(600.0);
    let slot = slot_of(&g, lane_at(&g, -20.0, 0.0, 1.0, 0.0).0);
    let stop_m = |v: f32| f64::from(v * v / 6.0);
    // Amber comes when the first can no longer stop.
    loop {
        flow.step(&g);
        let (x, _, v) = front(&g, &flow, 0);
        if line - x < stop_m(v) - 1.0 {
            break;
        }
    }
    let could: Vec<u64> = (0..10)
        .filter(|id| {
            let (x, _, v) = front(&g, &flow, *id);
            line - x > stop_m(v) + 0.5
        })
        .collect();
    assert!(could.len() >= 5, "{could:?}");
    g.set_signal_state(slot, SignalState::Amber);
    for tick in 0..60 * HZ {
        if tick == 209 {
            g.set_signal_state(slot, SignalState::Red);
        }
        flow.step(&g);
        for id in &could {
            let x = front(&g, &flow, *id).0;
            assert!(x <= line, "car {id} runs the light at tick {tick}");
        }
    }
}

#[test]
fn a_line_of_cars_stops_for_a_full_street() {
    let line = -f64::from(RADIUS_M);
    let (g, mut flow) = hurried_line(50.0);
    for tick in 0..120 * HZ {
        flow.step(&g);
        for id in 0..10 {
            let (x, _, v) = front(&g, &flow, id);
            let in_it = x > line && x < -line + f64::from(CAR_M);
            assert!(!(in_it && v < 0.1), "car {id} stands in it at tick {tick}");
        }
    }
    assert!(flow.stats().held_by_room > 0);
}

fn phase(arms: &[u8], green_s: f32) -> SignalPhase {
    SignalPhase {
        arms: ArmSet::of(arms).unwrap(),
        green_s,
    }
}

fn plan(phases: &[SignalPhase]) -> SignalPlan {
    SignalPlan {
        phases: phases.to_vec(),
        ..SignalPlan::none()
    }
}

/// One phase for each arm of a cross.
fn four_phases() -> SignalPlan {
    plan(&[0, 1, 2, 3].map(|arm| phase(&[arm], 12.0)))
}

/// The arms that show `state`, ascending.
fn showing(g: &LaneGraph, state: SignalState) -> Vec<u8> {
    let shows = g.signal_slots().filter(|s| g.signal_state(*s) == state);
    shows.map(|s| s.arm).collect()
}

/// The arms that get green together, in their order over `ticks`, checking that the others
/// show red and that all of them change in one tick.
fn greens(g: &mut LaneGraph, signals: &mut Traffic, ticks: u32) -> Vec<Vec<u8>> {
    let arms = g.signal_slots().count();
    let mut order: Vec<Vec<u8>> = Vec::new();
    let mut lit = (Vec::new(), SignalState::Red, 0);
    let mut changes = 0;
    for _ in 0..ticks {
        signals.step(g);
        let (green, amber) = (
            showing(g, SignalState::Green),
            showing(g, SignalState::Amber),
        );
        let red = showing(g, SignalState::Red).len();
        assert!(green.is_empty() || amber.is_empty(), "{green:?} {amber:?}");
        assert_eq!(green.len() + amber.len() + red, arms);
        let now = match (green.is_empty(), amber.is_empty()) {
            (false, _) => (green, SignalState::Green),
            (_, false) => (amber, SignalState::Amber),
            _ => (lit.0.clone(), SignalState::Red),
        };
        if (&now.0, now.1) == (&lit.0, lit.1) {
            lit.2 += 1;
            continue;
        }
        // 12 s of green, 13.9 / 4 s of amber, 1 s of red for all. What was lit at the start may
        // have been lit before it.
        let (was, held) = (lit.1, lit.2);
        changes += 1;
        if changes > 2 {
            let want = match was {
                SignalState::Green => 720,
                SignalState::Amber => 209,
                _ => 60,
            };
            assert_eq!(held, want, "{was:?}");
        }
        if now.1 == SignalState::Green {
            order.push(now.0.clone());
        } else {
            assert_eq!(now.0, lit.0, "one phase at a time");
        }
        lit = (now.0, now.1, 1);
    }
    order
}

/// Ticks of one phase, to the next one's green.
const TURN: u32 = 720 + 209 + 60;

/// `order` is `phases` over and over, from any of them.
fn in_turn(order: &[Vec<u8>], phases: &[&[u8]]) {
    let from = phases.iter().position(|p| *p == order[0]).unwrap();
    for (k, got) in order.iter().enumerate() {
        assert_eq!(got, phases[(from + k) % phases.len()], "{order:?}");
    }
}

#[test]
fn one_arm_at_a_time_has_green() {
    let mut g = cross(60.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let set = |t: &mut Traffic, p: &SignalPlan| t.signals.set_plan(junction(0), p.clone());
    set(&mut traffic, &four_phases()).unwrap();
    let order = greens(&mut g, &mut traffic, 40 * TURN + 100);
    assert!(order.len() >= 40);
    in_turn(&order, &[&[0], &[1], &[2], &[3]]);

    // The game's plan starts when the arm that has green is done.
    let mine = plan(&[0, 2, 1, 3].map(|arm| phase(&[arm], 12.0)));
    set(&mut traffic, &mine).unwrap();
    assert_eq!(traffic.signals.plan(junction(0)), Some(&mine));
    let order = greens(&mut g, &mut traffic, 40 * TURN);
    assert_eq!(order[1], [0]);
    in_turn(&order[1..], &[&[0], &[2], &[1], &[3]]);
}

#[test]
fn opposite_arms_are_green_together() {
    let mut g = cross(60.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let order = greens(&mut g, &mut traffic, 20 * TURN);
    in_turn(&order, &[&[0, 2], &[1, 3]]);

    // Three streets: a pair and one alone, whatever the number of the one alone.
    let cases: [(usize, [&[u8]; 2]); 3] = [
        (0, [&[0], &[1, 2]]),
        (1, [&[0, 2], &[1]]),
        (2, [&[0, 1], &[2]]),
    ];
    for (alone, phases) in cases {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        let mut ends = vec![(-60.0, 0.0), (60.0, 0.0)];
        ends.insert(alone, (0.0, 60.0));
        for (x, z) in ends {
            r.street(End::Open(x, z), End::At(j), TWO_WAY);
        }
        let mut g = r.graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        let order = greens(&mut g, &mut traffic, 20 * TURN);
        in_turn(&order, &phases);
    }
}

#[test]
fn lights_do_not_change_in_step() {
    let run = || {
        let mut g = grid(20, 100.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        let slots: Vec<SignalSlotId> = g.signal_slots().collect();
        let mut was = vec![SignalState::Off; slots.len()];
        let mut changed = Vec::new();
        for _ in 0..300 * HZ {
            traffic.step(&mut g);
            let mut junctions = Vec::new();
            for (slot, was) in slots.iter().zip(&mut was) {
                let now = g.signal_state(*slot);
                if now != std::mem::replace(was, now) {
                    junctions.push(slot.junction);
                }
            }
            junctions.dedup();
            changed.push(junctions.len());
        }
        changed
    };
    let changed = run();
    // The first tick is the loading.
    assert_eq!(changed[0], 400);
    let most = *changed[1..].iter().max().unwrap();
    println!("at most {most} of 400 change in a tick");
    assert!(most <= 20, "{most}");
    assert!(changed[1..].iter().sum::<usize>() > 400 * 3 * 15);
    assert_eq!(changed, run());
}

#[test]
fn a_plan_is_kept_and_checked() {
    let mut traffic = Traffic::new(HZ).unwrap();
    let j = junction(0);
    let nobody = SignalPhase {
        arms: ArmSet::none(),
        green_s: 5.0,
    };
    for bad in [
        plan(&[nobody]),
        plan(&[phase(&[0], 5.0), phase(&[0], 5.0)]),
        plan(&[phase(&[0, 2], 5.0), phase(&[1, 2], 5.0)]),
        plan(&[phase(&[0], 0.9)]),
        plan(&[phase(&[0], 121.0)]),
        plan(&[phase(&[0], f32::NAN)]),
    ] {
        let got = traffic.signals.set_plan(j, bad);
        assert!(matches!(got, Err(PopulationError::Invalid(_))), "{got:?}");
    }
    assert_eq!(traffic.signals.plan(j), None);
    assert_eq!(ArmSet::of(&[0, 63]).map(|s| s.iter().count()), Some(2));
    assert_eq!(ArmSet::of(&[0, 64]), None);

    // Set before the junction loads, kept while it is gone.
    let mine = plan(&[3, 2, 1, 0].map(|arm| phase(&[arm], 1.0)));
    traffic.signals.set_plan(j, mine.clone()).unwrap();
    let chunks = cross(60.0).chunks();
    let mut g = graph_of(chunks.clone());
    traffic.step(&mut g);
    assert_eq!(traffic.signals.plan(j), Some(&mine));
    let lit = showing(&g, SignalState::Green);
    assert_eq!(lit.len(), 1);

    // The chunk that holds the junction comes again: its slots start `Off`, and the phase and
    // its time go on.
    let held = chunks.iter().find(|c| !c.junctions.is_empty()).unwrap();
    for _ in 0..30 {
        traffic.step(&mut g);
    }
    g.insert_chunk(held.clone()).unwrap();
    assert_eq!(showing(&g, SignalState::Off).len(), 4);
    traffic.step(&mut g);
    assert_eq!(showing(&g, SignalState::Green), lit);
    for _ in 0..30 {
        traffic.step(&mut g);
    }
    // One second of green, not a new one.
    assert_eq!(showing(&g, SignalState::Amber), lit);

    // One that leaves out an arm gives way to the default.
    traffic
        .signals
        .set_plan(j, plan(&[phase(&[0], 5.0)]))
        .unwrap();
    let shown = traffic.signals.plan(j).unwrap();
    assert_eq!(*shown, plan(&[phase(&[0, 2], 12.0), phase(&[1, 3], 12.0)]));
}

#[test]
fn lights_go_out_and_come_back() {
    let chunks = cross(60.0).chunks();
    let mut g = graph_of(chunks.clone());
    let mut traffic = Traffic::new(HZ).unwrap();
    let j = junction(0);
    traffic.step(&mut g);
    assert_eq!(showing(&g, SignalState::Green).len(), 2);

    // Out: after the green, the amber and the red of the arms that had green.
    traffic.signals.set_plan(j, SignalPlan::none()).unwrap();
    assert_eq!(traffic.signals.plan(j), Some(&SignalPlan::none()));
    let mut seen = Vec::new();
    for _ in 0..20 * HZ {
        traffic.step(&mut g);
        let states = [SignalState::Green, SignalState::Amber, SignalState::Off];
        let now = states.map(|s| showing(&g, s).len());
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert_eq!(seen, [[2, 0, 0], [0, 2, 0], [0, 0, 0], [0, 0, 4]]);

    // A chunk that comes again leaves them out.
    let held = chunks.iter().find(|c| !c.junctions.is_empty()).unwrap();
    g.insert_chunk(held.clone()).unwrap();
    traffic.step(&mut g);
    assert_eq!(showing(&g, SignalState::Off).len(), 4);

    // Back: red for all while a car is in the junction, then the first phase.
    let at = lane_at(&g, -20.0, 1.75, 1.0, 0.0);
    traffic.flow.insert(&g, car(0, 0, at)).unwrap();
    while !traffic.flow.occupies(j) {
        traffic.step(&mut g);
    }
    let all = plan(&[phase(&[0, 1, 2, 3], 5.0)]);
    traffic.signals.set_plan(j, all).unwrap();
    traffic.step(&mut g);
    while traffic.flow.occupies(j) {
        assert_eq!(showing(&g, SignalState::Red).len(), 4);
        traffic.step(&mut g);
    }
    traffic.step(&mut g);
    // One phase stays green, and ends at once for a new plan.
    for _ in 0..200 * HZ {
        assert_eq!(showing(&g, SignalState::Green).len(), 4);
        traffic.step(&mut g);
    }
    traffic.signals.set_plan(j, four_phases()).unwrap();
    traffic.step(&mut g);
    assert_eq!(showing(&g, SignalState::Amber).len(), 4);
    for _ in 0..(209 + 60) {
        traffic.step(&mut g);
    }
    assert_eq!(showing(&g, SignalState::Green), [0]);
}

#[test]
fn a_lone_arm_stays_green() {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(End::Open(-100.0, 0.0), End::At(j), ONE_WAY);
    r.street(End::At(j), End::Open(100.0, 0.0), ONE_WAY);
    let mut g = r.graph();
    let slots: Vec<SignalSlotId> = g.signal_slots().collect();
    assert_eq!(slots.len(), 1);
    let mut traffic = Traffic::new(HZ).unwrap();
    for _ in 0..200 * HZ {
        traffic.step(&mut g);
        assert_eq!(g.signal_state(slots[0]), SignalState::Green);
    }
}

#[test]
fn green_waits_for_an_empty_junction() {
    // The way out to the east is a stub that one car fills.
    let build = || {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-100.0, 0.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(20.0, 0.0), ONE_WAY);
        r.street(End::Open(0.0, -100.0), End::At(j), ONE_WAY);
        r.graph()
    };
    for blocked in [true, false] {
        let mut g = build();
        let mut traffic = Traffic::new(HZ).unwrap();
        let west = lane_at(&g, -16.0, 0.0, 1.0, 0.0);
        let other = slot_of(&g, lane_at(&g, 0.0, -20.0, 0.0, 1.0).0);
        traffic.flow.insert(&g, car(0, 0, west)).unwrap();
        // Once it is past its line another car stands in its way out.
        while front(&g, &traffic.flow, 0).0 < -f64::from(RADIUS_M) + 0.5 {
            traffic.step(&mut g);
        }
        if blocked {
            let stub = lane_at(&g, 19.9, 0.0, 1.0, 0.0);
            traffic.flow.insert(&g, car(1, 0, stub)).unwrap();
        } else {
            traffic.flow.remove(AgentId(0));
        }
        let mut came = None;
        for tick in 0..40 * HZ {
            traffic.step(&mut g);
            if came.is_none() && g.signal_state(other) == SignalState::Green {
                came = Some(tick);
            }
        }
        if blocked {
            assert_eq!(came, None, "green with a car in the junction");
            assert!(traffic.flow.occupies(junction(0)));
            let all_red = g
                .signal_slots()
                .all(|s| g.signal_state(s) == SignalState::Red);
            assert!(all_red);
            assert!(traffic.flow.remove(AgentId(0)));
            traffic.step(&mut g);
            assert_eq!(g.signal_state(other), SignalState::Green);
        } else {
            // 12 s of green, 3.5 s of amber and one of red, less what has run.
            let came = came.expect("the other arm's green");
            assert!(came < 17 * HZ, "{came}");
        }
    }
}

#[test]
fn a_full_street_does_not_block_the_one_that_crosses_it() {
    side_by_side(&[Lights::Default, Lights::Off], a_full_street);
}

fn a_full_street(lights: Lights) {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(End::Open(-300.0, 0.0), End::At(j), ONE_WAY);
    r.street(End::At(j), End::Open(60.0, 0.0), ONE_WAY);
    r.street(End::Open(0.0, -300.0), End::At(j), ONE_WAY);
    // No longer than one lane, so that neither way out goes on: a draw would avoid the other.
    r.street(End::At(j), End::Open(0.0, 150.0), ONE_WAY);
    let mut g = r.graph();
    let (east, south) = (|x: f64, _: f64| x > 16.0, |_: f64, z: f64| z > 16.0);
    let mut traffic = Traffic::new(HZ).unwrap();
    set_lights(&g, &mut traffic, lights);
    // The way through the junction is the draw after the ones over cell edges, so each car
    // looks for its own seed.
    let mut put = |id: u64, at: (LaneId, f32), east_bound: bool| {
        let seed = if east_bound {
            seed_for(&g, at, east)
        } else {
            seed_for(&g, at, south)
        };
        traffic.flow.insert(&g, car(id, seed, at)).unwrap();
    };
    for k in 0..12u64 {
        let back = -20.0 - 20.0 * k as f32;
        put(k, lane_at(&g, back, 0.0, 1.0, 0.0), true);
        put(100 + k, lane_at(&g, 0.0, back, 0.0, 1.0), false);
    }
    let mut held = 0;
    for tick in 0..240 * HZ {
        traffic.step(&mut g);
        held = held.max(traffic.flow.stats().held_by_room);
        for id in traffic.flow.ids() {
            let (x, z, v) = front(&g, &traffic.flow, id.0);
            let tail_in = inside(x, z)
                || (x > 0.0 && x < 14.0 + f64::from(CAR_M))
                || (z > 0.0 && z < 14.0 + f64::from(CAR_M));
            assert!(
                !(tail_in && v < 0.1),
                "{id:?} stands in the junction at {tick}"
            );
        }
    }
    let through = (100..112).filter(|k| front(&g, &traffic.flow, *k).1 > 14.0);
    assert_eq!(through.count(), 12, "the crossing street flows");
    let in_street = (0..12).filter(|k| front(&g, &traffic.flow, *k).0 > 14.0);
    let in_street = in_street.count();
    assert!((4..=7).contains(&in_street), "{in_street} cars in 46 m");
    assert!(held > 0);
}

/// Runs cars that are taken out where the road ends until `count` have gone, and checks that
/// none touch.
fn all_get_through(g: &mut LaneGraph, traffic: &mut Traffic, watch: &mut Watch, count: usize) {
    let mut gone = 0;
    for tick in 0..600 * HZ {
        traffic.step(g);
        watch.see(g, &traffic.flow);
        let touch = watch.touching(&traffic.flow);
        assert_eq!(touch, None, "at tick {tick}");
        for id in traffic.flow.at_end().to_vec() {
            assert!(traffic.flow.remove(id));
            gone += 1;
        }
        if gone == count {
            return;
        }
    }
    panic!("{gone} of {count} got through");
}

#[test]
fn two_lanes_join_without_touching() {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(End::Open(-420.0, 0.0), End::At(j), TWO_ONE_WAY);
    r.street(End::At(j), End::Open(300.0, 0.0), ONE_WAY);
    let mut g = r.graph();
    let lanes = [-1.75, 1.75].map(|z| lane_at(&g, -20.0, z, 1.0, 0.0).0);
    for lane in lanes {
        assert_eq!(g.successors(lane).len(), 1, "both lanes join the one");
    }
    let mut traffic = Traffic::new(HZ).unwrap();
    for k in 0..40u64 {
        let z = if k % 2 == 0 { -1.75 } else { 1.75 };
        let at = lane_at(&g, -20.0 - 19.0 * (k / 2) as f32, z, 1.0, 0.0);
        traffic.flow.insert(&g, car(k, k, at)).unwrap();
    }
    all_get_through(&mut g, &mut traffic, &mut Watch::default(), 40);
}

#[test]
fn cars_that_wait_for_each_other_find_another_way() {
    // A block driven one way round, with a street out at each corner, full to the last metre
    // with cars whose first of each street means to go on round.
    let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    let out = [(-100.0, 0.0), (100.0, -100.0), (200.0, 100.0), (0.0, 200.0)];
    let mut r = Roads::default();
    let at = corners.map(|(x, z)| r.junction(x, z));
    for k in 0..4 {
        r.street(End::At(at[k]), End::At(at[(k + 1) % 4]), ONE_WAY);
        r.street(End::At(at[k]), End::Open(out[k].0, out[k].1), ONE_WAY);
    }
    let mut g = r.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let mut id = 0;
    for k in 0..4 {
        let ((x, z), to) = (corners[k], corners[(k + 1) % 4]);
        let mid = ((x + to.0) * 0.5, (z + to.1) * 0.5);
        let (lane, _) = lane_at(&g, mid.0, mid.1, to.0 - x, to.1 - z);
        let next = corners[(k + 2) % 4];
        let goes_on = seed_for(&g, (lane, 70.0), |x, z| {
            let far = |c: (f32, f32)| (x - f64::from(c.0)).hypot(z - f64::from(c.1));
            far(next) < 60.0 && far(to) > 20.0
        });
        for n in 0..11 {
            let new = car(id, goes_on, (lane, 70.0 - 6.5 * n as f32));
            traffic.flow.insert(&g, new).unwrap();
            id += 1;
        }
    }
    all_get_through(&mut g, &mut traffic, &mut Watch::default(), 44);
}

/// Junctions each car and all cars drove through, and how long the longest stood.
#[derive(Debug)]
struct Drive {
    least_turns: u32,
    turns: u32,
    longest_stand_s: u32,
    /// Seconds all cars stood, and those of them inside a junction.
    stood_s: u32,
    stood_inside_s: u32,
    /// Changes of lanes, but for one that ends in the tick in which another begins.
    changes: u32,
}

/// Drives `traffic` for `ticks`, or until two cars touch, looking every `every` ticks.
fn drive(
    g: &mut LaneGraph,
    traffic: &mut Traffic,
    watch: &mut Watch,
    ticks: u32,
    every: u32,
) -> Result<Drive, String> {
    let centres: Vec<P> = g.junctions().map(|(_, p, _)| (p.0.x, p.0.z)).collect();
    let mut turns: BTreeMap<AgentId, (Option<usize>, u32)> = BTreeMap::new();
    let mut stood = (0, 0);
    let (mut changes, mut changing) = (0, 0);
    for tick in 0..ticks {
        traffic.step(g);
        watch.see(g, &traffic.flow);
        let stats = traffic.flow.stats();
        stood.0 += stats.standing;
        stood.1 += stats.standing_inside;
        changes += stats.changing.saturating_sub(changing);
        changing = stats.changing;
        if tick % every == 0
            && let Some(pair) = watch.touching(&traffic.flow)
        {
            return Err(format!("{pair:?} touch at tick {tick}"));
        }
        if tick % 10 != 0 {
            continue;
        }
        for (id, trail) in &watch.trails {
            let p = trail[0];
            let at = centres.iter().position(|c| inside(p.0 - c.0, p.1 - c.1));
            let t = turns.entry(*id).or_default();
            if at.is_some() && at != t.0 {
                t.1 += 1;
            }
            t.0 = at;
        }
    }
    Ok(Drive {
        least_turns: turns.values().map(|t| t.1).min().unwrap_or(0),
        turns: turns.values().map(|t| t.1).sum(),
        longest_stand_s: watch.longest_stand / HZ,
        stood_s: stood.0 / HZ,
        stood_inside_s: stood.1 / HZ,
        changes,
    })
}

/// What the lights of a town do.
#[derive(Clone, Copy, Debug)]
enum Lights {
    Default,
    Off,
    /// Every arm of every junction has green for ever.
    AllGreen,
}

fn set_lights(g: &LaneGraph, traffic: &mut Traffic, lights: Lights) {
    let mut arms: BTreeMap<JunctionId, Vec<u8>> = BTreeMap::new();
    for slot in g.signal_slots() {
        arms.entry(slot.junction).or_default().push(slot.arm);
    }
    for (junction, arms) in arms {
        let plan = match lights {
            Lights::Default => return,
            Lights::Off => SignalPlan::none(),
            Lights::AllGreen => plan(&[phase(&arms, 12.0)]),
        };
        traffic.signals.set_plan(junction, plan).unwrap();
    }
}

/// Which streets have two lanes each way.
#[derive(Clone, Copy, Debug)]
enum Streets {
    /// One row, whose lanes all go on but at its ends.
    OneRow,
    /// All along x, and none along z: a lane ends at every side of the town.
    AlongX,
}

impl Streets {
    fn graph(self) -> LaneGraph {
        let roads = match self {
            Streets::OneRow => grid(4, 100.0),
            Streets::AlongX => wide_grid(4, 100.0),
        };
        roads.graph()
    }
}

/// `count` cars on 16 junctions.
fn town(streets: Streets, count: usize, lights: Lights, seed: u64) -> (LaneGraph, Traffic) {
    let g = streets.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let every = if count > 200 { 8.0 } else { 12.0 };
    // With one limit for every street, green everywhere is the same run as no lights at all,
    // unless the cars are others.
    let seed = if matches!(lights, Lights::AllGreen) {
        1_000 + seed
    } else {
        seed
    };
    assert_eq!(fill(&mut traffic.flow, &g, count, every, seed), count);
    set_lights(&g, &mut traffic, lights);
    (g, traffic)
}

/// Runs each case on a thread of its own.
fn side_by_side<T: Copy + Sync>(cases: &[T], run: impl Fn(T) + Sync) {
    std::thread::scope(|scope| {
        for case in cases {
            let run = &run;
            scope.spawn(move || run(*case));
        }
    });
}

#[test]
fn ten_minutes_without_a_touch() {
    let cases = [Lights::Default, Lights::Off, Lights::AllGreen];
    side_by_side(&cases, |lights| {
        let (mut g, mut traffic) = town(Streets::OneRow, 150, lights, 7);
        let drove = drive(&mut g, &mut traffic, &mut Watch::default(), 36_000, 1);
        println!("150 cars, {lights:?}: {drove:?}");
        let drove = drove.unwrap();
        let most_s = match lights {
            Lights::Default => 150,
            _ => 90,
        };
        assert!(drove.longest_stand_s < most_s, "{lights:?}: {drove:?}");
        // With each way held until the rear was out of the junction it was 1,838 and 2,813.
        let least = match lights {
            Lights::Default => 1_838,
            _ => 3_095,
        };
        assert!(drove.turns >= least, "{lights:?}: {drove:?}");
        assert!(drove.stood_inside_s * 100 < drove.stood_s, "{drove:?}");
        assert!(drove.least_turns >= 5, "{lights:?}: {drove:?}");
        assert!(drove.changes >= 40, "{lights:?}: {drove:?}");
    });
}

#[test]
fn ten_minutes_where_lanes_end() {
    let cases = [Lights::Default, Lights::Off, Lights::AllGreen];
    side_by_side(&cases, |lights| {
        let (mut g, mut traffic) = town(Streets::AlongX, 150, lights, 7);
        let drove = drive(&mut g, &mut traffic, &mut Watch::default(), 36_000, 1);
        println!("150 cars, lanes that end, {lights:?}: {drove:?}");
        let drove = drove.unwrap();
        assert!(drove.longest_stand_s < 180, "{lights:?}: {drove:?}");
        assert!(drove.turns >= 1_800, "{lights:?}: {drove:?}");
        assert!(drove.stood_inside_s * 100 < drove.stood_s, "{drove:?}");
        // Without changes some stand at the end of their lanes from the first minute on.
        assert!(drove.least_turns >= 3, "{lights:?}: {drove:?}");
        assert!(drove.changes >= 200, "{lights:?}: {drove:?}");
    });
}

#[test]
fn a_full_town_keeps_moving() {
    // With lights a street of one lane now and then waits long for room in full ones, while the
    // cars of other arms take it. Seed 7 has such a stand of 257 s, in which nobody near changes
    // lanes; without changes it had 97 s. Over 40 other seeds the longest stands are 51 to 165 s
    // with changes and 48 to 165 s without. So the limit holds for two of three seeds in a row,
    // and none may stand much longer.
    let runs = [
        (Lights::Default, 7),
        (Lights::Default, 8),
        (Lights::Default, 9),
        (Lights::Off, 7),
    ];
    let long = std::sync::atomic::AtomicU32::new(0);
    side_by_side(&runs, |(lights, seed)| {
        let drove = full_town(Streets::OneRow, lights, seed);
        assert!(drove.turns > 3_000, "{lights:?} {seed}: {drove:?}");
        if matches!(lights, Lights::Default) {
            assert!(drove.longest_stand_s <= 360, "{seed}: {drove:?}");
            let is_long = u32::from(drove.longest_stand_s >= 240);
            long.fetch_add(is_long, std::sync::atomic::Ordering::Relaxed);
        } else {
            assert!(drove.longest_stand_s < 240, "{seed}: {drove:?}");
        }
    });
    assert!(long.into_inner() <= 1);
}

#[test]
fn a_full_town_where_lanes_end_keeps_moving() {
    side_by_side(&[Lights::Default, Lights::Off], |lights| {
        let drove = full_town(Streets::AlongX, lights, 7);
        assert!(drove.turns > 3_000, "{lights:?}: {drove:?}");
        assert!(drove.longest_stand_s <= 360, "{lights:?}: {drove:?}");
        assert!(drove.changes > 300, "{lights:?}: {drove:?}");
    });
}

/// 250 cars for 20 minutes.
fn full_town(streets: Streets, lights: Lights, seed: u64) -> Drive {
    let (mut g, mut traffic) = town(streets, 250, lights, seed);
    let mut watch = Watch::default();
    let drove = drive(&mut g, &mut traffic, &mut watch, 72_000, 6).unwrap();
    println!("250 cars, {streets:?}, {lights:?}, seed {seed}: {drove:?}");
    assert!(drove.least_turns >= 5, "{lights:?} {seed}: {drove:?}");
    drove
}

#[test]
fn drivers_of_every_kind_do_not_touch() {
    let cases = [Streets::OneRow, Streets::AlongX]
        .map(|streets| [(streets, Lights::Default), (streets, Lights::Off)]);
    side_by_side(cases.as_flattened(), drivers_of_every_kind);
}

fn drivers_of_every_kind((streets, lights): (Streets, Lights)) {
    let mut g = streets.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let mut watch = Watch::default();
    let mut rng = euc_math::Rng::stream(11, euc_math::StreamId(1));
    let mut put = 0;
    let lanes: Vec<(LaneId, f32)> = g.lanes().map(|(id, l)| (id, l.length_m())).collect();
    for step in 0..6 {
        for (lane, length) in &lanes {
            let length_m = 3.0 + rng.f32() * 12.0;
            let s_m = 16.0 + 18.0 * step as f32;
            let mut new = car(put, put, (*lane, s_m));
            new.length_m = length_m;
            let mut between = |least: f32, most: f32| least + (most - least) * rng.f32();
            new.driver = DriverParams {
                desired_speed_factor: between(0.5, 1.5),
                time_headway_s: between(0.5, 3.0),
                min_gap_m: between(0.5, 10.0),
                max_accel_m_s2: between(0.3, 6.0),
                comfort_decel_m_s2: between(0.5, 9.0),
                politeness: between(0.0, 1.0),
                change_threshold_m_s2: between(0.0, 2.0),
                ..DriverParams::default()
            };
            if put < 100 && s_m < *length && traffic.flow.insert(&g, new).is_ok() {
                watch.lengths.insert(AgentId(put), f64::from(length_m));
                put += 1;
            }
        }
    }
    assert_eq!(put, 100);
    set_lights(&g, &mut traffic, lights);
    let drove = drive(&mut g, &mut traffic, &mut watch, 18_000, 1).unwrap();
    println!("every kind of driver, {streets:?}, {lights:?}: {drove:?}");
    assert!(drove.least_turns >= 1);
    let least = match streets {
        Streets::OneRow => 10,
        Streets::AlongX => 40,
    };
    assert!(drove.changes >= least, "{streets:?}, {lights:?}: {drove:?}");
}

#[test]
fn a_skew_junction_keeps_cars_apart() {
    const REACH_M: f32 = 140.0;
    let arms = [0.0_f32, 50.0, 180.0, 240.0].map(|deg| {
        let (z, x) = deg.to_radians().sin_cos();
        (x, z)
    });
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    for (x, z) in arms {
        r.street(End::Open(x * REACH_M, z * REACH_M), End::At(j), TWO_WAY);
    }
    let mut g = r.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let none = SignalPlan::none();
    traffic.signals.set_plan(junction(0), none).unwrap();
    let starts = arms.map(|(x, z)| {
        // 120 m out, on the lane that goes in.
        let at = (x * 120.0 + z * 1.75, z * 120.0 - x * 1.75);
        lane_at(&g, at.0, at.1, -x, -z)
    });
    let mut watch = Watch::default();
    let mut rng = euc_math::Rng::stream(5, euc_math::StreamId(1));
    let (mut id, mut through, mut long) = (0, [0; 4], 0);
    let mut next = [4.5, 12.0, 4.5, 12.0];
    for tick in 0..300 * HZ {
        for (arm, at) in starts.into_iter().enumerate() {
            // The arm is in the id, and another car comes whenever there is room for it.
            let mut new = car(id * 4 + arm as u64, id, at);
            new.length_m = next[arm];
            let (new_id, length_m) = (new.id, f64::from(new.length_m));
            if traffic.flow.insert(&g, new).is_ok() {
                watch.lengths.insert(new_id, length_m);
                next[arm] = if rng.f32() < 0.3 { 12.0 } else { 4.5 };
                id += 1;
            }
        }
        traffic.step(&mut g);
        watch.see(&g, &traffic.flow);
        let touch = watch.touching(&traffic.flow);
        assert_eq!(touch, None, "at tick {tick}");
        for id in traffic.flow.at_end().to_vec() {
            assert!(traffic.flow.remove(id));
            through[(id.0 % 4) as usize] += 1;
            long += u32::from(watch.length(id) > 10.0);
            watch.trails.remove(&id);
            watch.stood.remove(&id);
        }
    }
    println!("skew: through {through:?}, {long} long, {id} came");
    assert!(through.iter().all(|n| *n >= 5), "{through:?}");
    assert!(long >= 5, "{long}");
}

/// A cross with lines `radius_m` from its centre whose arms show what `plan` says.
fn crossing(reach: f32, radius_m: f32, plan: SignalPlan) -> (LaneGraph, Traffic) {
    let g = cross_of(reach, radius_m).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    traffic.signals.set_plan(junction(0), plan).unwrap();
    (g, traffic)
}

/// Every arm of a cross green for ever.
fn all_green() -> SignalPlan {
    plan(&[phase(&[0, 1, 2, 3], 12.0)])
}

/// The place `back_m` before the centre on the arm whose cars go the way of (dx, dz).
fn on_arm(g: &LaneGraph, back_m: f32, (dx, dz): (f32, f32)) -> (LaneId, f32) {
    let x = -dx * back_m - dz * 1.75;
    let z = -dz * back_m + dx * 1.75;
    lane_at(g, x, z, dx, dz)
}

/// A seed with which a car there leaves the cross going the way of (dx, dz).
fn seed_to(g: &LaneGraph, at: (LaneId, f32), (dx, dz): (f32, f32)) -> u64 {
    seed_for(g, at, |x, z| {
        let along = x * f64::from(dx) + z * f64::from(dz);
        along > 18.0 && (x * f64::from(dz) - z * f64::from(dx)).abs() < 5.0
    })
}

const EAST: (f32, f32) = (1.0, 0.0);
const WEST: (f32, f32) = (-1.0, 0.0);
const NORTH: (f32, f32) = (0.0, -1.0);
const SOUTH: (f32, f32) = (0.0, 1.0);

/// A car `back_m` before the centre at `mps`, that comes the first way and goes the second.
fn bound(
    g: &LaneGraph,
    id: u64,
    back_m: f32,
    mps: f32,
    (comes, goes): ((f32, f32), (f32, f32)),
) -> TrafficCar {
    let at = on_arm(g, back_m, comes);
    TrafficCar {
        speed_mps: mps,
        ..car(id, seed_to(g, at, goes), at)
    }
}

/// How far past its line, against the way it came, a car's front is.
fn past_line(g: &LaneGraph, flow: &TrafficFlow, id: u64, comes: (f32, f32), radius_m: f32) -> f64 {
    let (x, z, _) = front(g, flow, id);
    x * f64::from(comes.0) + z * f64::from(comes.1) + f64::from(radius_m)
}

#[test]
fn two_arms_at_once_move_more() {
    let through = |four: bool, straight: bool| {
        let mut g = cross(500.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        if four {
            let j = junction(0);
            traffic.signals.set_plan(j, four_phases()).unwrap();
        }
        for k in 0..40u64 {
            for (arm, comes) in [EAST, WEST].into_iter().enumerate() {
                let at = on_arm(&g, 20.0 + 8.0 * k as f32, comes);
                let id = k * 2 + arm as u64;
                // One that would lie over a cell edge is left out.
                if at.1 < CAR_M {
                    continue;
                }
                let seed = if straight { seed_to(&g, at, comes) } else { id };
                traffic.flow.insert(&g, car(id, seed, at)).unwrap();
            }
        }
        let all = traffic
            .flow
            .stats()
            .cars
            .max(traffic.flow.ids().count() as u32);
        for _ in 0..300 * HZ {
            traffic.step(&mut g);
            for id in traffic.flow.at_end().to_vec() {
                traffic.flow.remove(id);
            }
        }
        let waiting = |id: AgentId| {
            let (x, z, _) = front(&g, &traffic.flow, id.0);
            // The even ones come from the west, on the lane at z above 0.
            if id.0.is_multiple_of(2) {
                x < -14.0 && z > 0.0
            } else {
                x > 14.0 && z < 0.0
            }
        };
        let left = traffic.flow.ids().filter(|id| waiting(*id)).count() as u32;
        println!(
            "four phases {four}, all straight on {straight}: {} of {all} through",
            all - left
        );
        all - left
    };
    // Twice as many where all go straight on. Where the draw decides, a car that waits to turn
    // across holds up the ones behind it in the one lane there is.
    for (straight, more) in [(true, 1.8), (false, 1.4)] {
        let (two, four) = (through(false, straight), through(true, straight));
        assert!(f64::from(two) >= more * f64::from(four), "{two} and {four}");
    }
}

#[test]
fn a_turn_across_waits_for_a_gap() {
    // Alone it does not stop; before six that come it does, and goes after the last of them.
    // More would take longer than the 20 s after which it goes first.
    for oncoming in [0, 6u64] {
        let (mut g, mut traffic) = crossing(800.0, RADIUS_M, all_green());
        traffic.step(&mut g);
        let turner = bound(&g, 0, 60.0, 10.0, (EAST, NORTH));
        traffic.flow.insert(&g, turner).unwrap();
        let mut back_m = 70.0;
        for k in 0..oncoming {
            // Back from where the piece of lane it is put on is too short to stop in, or
            // begins under it.
            let room = |back_m: f32| {
                let (lane, s_m) = on_arm(&g, back_m, WEST);
                (g.lane(lane).unwrap().length_m() - s_m, s_m)
            };
            while room(back_m).0 < 32.0 || room(back_m).1 < CAR_M {
                back_m += 4.0;
            }
            let c = bound(&g, 1 + k, back_m, 13.0, (WEST, WEST));
            traffic.flow.insert(&g, c).unwrap();
            back_m += 45.0;
        }
        let (mut slowest, mut slowest_oncoming) = (f32::INFINITY, f32::INFINITY);
        let mut last_was_through = false;
        for _ in 0..120 * HZ {
            traffic.step(&mut g);
            let v = front(&g, &traffic.flow, 0).2;
            if past_line(&g, &traffic.flow, 0, EAST, RADIUS_M) > 0.0 {
                last_was_through =
                    past_line(&g, &traffic.flow, oncoming, WEST, RADIUS_M) > 0.0 || oncoming == 0;
                break;
            }
            slowest = slowest.min(v);
            for id in 1..=oncoming {
                slowest_oncoming = slowest_oncoming.min(front(&g, &traffic.flow, id).2);
            }
        }
        println!("{oncoming} come: the turner {slowest} m/s, they {slowest_oncoming} m/s");
        assert!(last_was_through);
        if oncoming == 0 {
            assert!(slowest > 4.0, "{slowest}");
        } else {
            assert!(slowest < 0.1, "{slowest}");
            assert!(slowest_oncoming > 0.9 * LIMIT_MPS, "{slowest_oncoming}");
        }
    }
}

#[test]
fn cars_behind_do_not_lock_two_turners() {
    let (mut g, mut traffic) = crossing(300.0, RADIUS_M, all_green());
    traffic.step(&mut g);
    let ways = [(EAST, NORTH), (WEST, SOUTH), (EAST, EAST), (WEST, WEST)];
    for (id, way) in ways.into_iter().enumerate() {
        let back = if id < 2 { 16.0 } else { 23.0 };
        let c = bound(&g, id as u64, back, 0.0, way);
        traffic.flow.insert(&g, c).unwrap();
    }
    for _ in 0..20 * HZ {
        traffic.step(&mut g);
    }
    for (id, (comes, _)) in ways.into_iter().enumerate() {
        let past = past_line(&g, &traffic.flow, id as u64, comes, RADIUS_M);
        assert!(past > 0.0, "car {id} is {past} m past its line");
    }
}

#[test]
fn two_turners_that_cross_do_not_lock() {
    // Lines 14 m from the centre leave room for both at once, lines 8 m from it do not.
    for (radius_m, together) in [(14.0, true), (8.0, false)] {
        let (mut g, mut traffic) = crossing(300.0, radius_m, all_green());
        traffic.step(&mut g);
        for (id, way) in [(EAST, NORTH), (WEST, SOUTH)].into_iter().enumerate() {
            let c = bound(&g, id as u64, radius_m + 2.0, 0.0, way);
            traffic.flow.insert(&g, c).unwrap();
        }
        let mut watch = Watch::default();
        let mut went = [None; 2];
        for tick in 0..30 * HZ {
            traffic.step(&mut g);
            watch.see(&g, &traffic.flow);
            assert_eq!(watch.touching(&traffic.flow), None);
            for (id, comes) in [EAST, WEST].into_iter().enumerate() {
                let past = past_line(&g, &traffic.flow, id as u64, comes, radius_m);
                if past > 0.0 && went[id].is_none() {
                    went[id] = Some(tick);
                }
            }
        }
        let [Some(a), Some(b)] = went else {
            panic!("{went:?} with lines at {radius_m} m");
        };
        let apart = a.abs_diff(b);
        println!("lines at {radius_m} m: {apart} ticks apart");
        assert_eq!(apart < 10, together, "{radius_m} m: {went:?}");
        assert!(together || apart > HZ, "{radius_m} m: {went:?}");
    }
}

/// Two cars of one junction, the first a step ahead of the second, and what they do.
struct Pair {
    g: LaneGraph,
    traffic: Traffic,
    /// The lights run; otherwise they show what the test sets.
    lights: bool,
    watch: Watch,
    tick: u32,
    /// When each front crossed its line.
    crossed: BTreeMap<u64, u32>,
    /// The slowest each has been since then, until it was out.
    slowest_in: BTreeMap<u64, f32>,
}

impl Pair {
    fn new((g, traffic): (LaneGraph, Traffic)) -> Self {
        Self {
            g,
            traffic,
            lights: true,
            watch: Watch::default(),
            tick: 0,
            crossed: BTreeMap::new(),
            slowest_in: BTreeMap::new(),
        }
    }

    fn put(&mut self, new: TrafficCar) {
        self.watch.lengths.insert(new.id, f64::from(new.length_m));
        self.traffic.flow.insert(&self.g, new).unwrap();
    }

    /// One tick, in which nobody may touch.
    fn step(&mut self) {
        if self.lights {
            self.traffic.step(&mut self.g);
        } else {
            self.traffic.flow.step(&self.g);
        }
        self.watch.see(&self.g, &self.traffic.flow);
        let touch = self.watch.touching(&self.traffic.flow);
        assert_eq!(touch, None, "at tick {}", self.tick);
        let ids: Vec<u64> = self.traffic.flow.ids().map(|id| id.0).collect();
        for id in ids {
            let (x, z, v) = front(&self.g, &self.traffic.flow, id);
            if inside(x, z) {
                self.crossed.entry(id).or_insert(self.tick);
                let slowest = self.slowest_in.entry(id).or_insert(v);
                *slowest = slowest.min(v);
            }
        }
        self.tick += 1;
    }

    fn step_until(&mut self, most_s: u32, done: impl Fn(&Self) -> bool) {
        let end = self.tick + most_s * HZ;
        while !done(self) {
            assert!(self.tick < end, "crossed {:?}", self.crossed);
            self.step();
        }
    }

    fn at(&self, id: u64) -> (f64, f64, f32) {
        front(&self.g, &self.traffic.flow, id)
    }
}

#[test]
fn the_next_one_starts_in_time() {
    let mut p = Pair::new(crossing(300.0, RADIUS_M, SignalPlan::none()));
    p.traffic.step(&mut p.g);
    let mut lorry = bound(&p.g, 0, 16.0, 0.0, (WEST, WEST));
    lorry.length_m = 12.0;
    lorry.driver.max_accel_m_s2 = 1.0;
    p.put(lorry);
    let (south, west) = ((NORTH, NORTH), (EAST, NORTH));
    let next = [(1, south), (2, west)].map(|(id, way)| bound(&p.g, id, 16.0, 0.0, way));
    next.into_iter().for_each(|c| p.put(c));
    for _ in 0..30 * HZ {
        p.step();
    }
    let at_s = [0, 1, 2].map(|id| p.crossed[&id] as f32 / HZ as f32);
    println!(
        "fronts cross at {at_s:?} s, slowest inside {:?}",
        p.slowest_in
    );
    assert!(at_s[0] < at_s[1] && at_s[1] < 7.5, "{at_s:?}");
    assert!(at_s[1] < at_s[2] && at_s[2] < 12.0, "{at_s:?}");
    assert!(p.slowest_in.values().all(|v| *v > 0.1));
}

/// A slow body of `length_m` drives west over a junction, 8 m before the next one, and a car
/// comes north behind it. Then another car stands in the first one's way out, at a red light.
fn behind_one_that_stops(length_m: f32) -> Pair {
    let mut r = Roads::default();
    let (j, next) = (r.junction(0.0, 0.0), r.junction(-36.0, 0.0));
    r.street_of(End::Open(200.0, 0.0), End::At(j), ONE_WAY, 8.0);
    r.street_of(End::At(j), End::At(next), ONE_WAY, 8.0);
    r.street(End::At(next), End::Open(-200.0, 0.0), ONE_WAY);
    r.street(End::Open(0.0, 200.0), End::At(j), ONE_WAY);
    r.street(End::At(j), End::Open(0.0, -200.0), ONE_WAY);
    let g = r.graph();
    let mut p = Pair::new((g, Traffic::new(HZ).unwrap()));
    p.lights = false;
    let at = lane_at(&p.g, 16.0, 0.0, -1.0, 0.0);
    let mut first = car(0, seed_for(&p.g, at, |x, _| x < -16.0), at);
    first.length_m = length_m;
    first.driver.max_accel_m_s2 = 1.0;
    first.driver.desired_speed_factor = 0.5;
    p.put(first);
    p.step_until(10, |p| p.crossed.contains_key(&0));
    let at = lane_at(&p.g, 0.0, 16.0, 0.0, -1.0);
    let mut second = car(1, seed_for(&p.g, at, |_, z| z < -16.0), at);
    second.driver.max_accel_m_s2 = 2.5;
    p.put(second);
    p
}

/// Puts the car in the way that [`behind_one_that_stops`] tells of.
fn stop_the_first(p: &mut Pair) {
    show_the_first(p, SignalState::Red);
    p.put(car(2, 0, lane_at(&p.g, -20.0, 0.0, -1.0, 0.0)));
}

fn show_the_first(p: &mut Pair, state: SignalState) {
    let lane = lane_at(&p.g, -20.0, 0.0, -1.0, 0.0).0;
    let slot = p.g.signal_slot(junction(1), lane).unwrap();
    p.g.set_signal_state(slot, state);
}

#[test]
fn a_car_that_stops_inside_is_not_hit() {
    let mut p = behind_one_that_stops(12.0);
    p.step_until(20, |p| p.crossed.contains_key(&1));
    stop_the_first(&mut p);
    for _ in 0..30 * HZ {
        p.step();
    }
    let ((x, _, v), (_, z, w)) = (p.at(0), p.at(1));
    println!("the first stands at {x}, the second at {z}");
    // The first one's rear is on the way north, and the second stands before that.
    assert!(v < 0.1 && x + 12.0 > -3.0, "{x} {v}");
    assert!(w < 0.1 && z > 1.0 && z < 14.0, "{z} {w}");
    assert_eq!(p.traffic.flow.stats().standing_inside, 2);
    show_the_first(&mut p, SignalState::Off);
    p.step_until(20, |p| p.at(0).0 < -50.0 && p.at(1).1 < -20.0);
}

#[test]
fn wherever_the_first_one_stops_it_is_not_hit() {
    // Its rear comes to stand from 5.4 m past the middle of the other way to right on it.
    let mut stood = 0;
    let lengths = (0..12).map(|k| 8.2 + 0.5 * k as f32);
    let count = lengths.len();
    for length_m in lengths {
        let mut p = behind_one_that_stops(length_m);
        p.step_until(20, |p| p.crossed.contains_key(&1));
        stop_the_first(&mut p);
        for _ in 0..20 * HZ {
            p.step();
        }
        let z = p.at(1).1;
        println!("{length_m} m long: the second is at {z}");
        assert!(!(-14.0..1.0).contains(&z), "{length_m} m long: {z}");
        stood += usize::from(z > 0.0);
    }
    assert!(stood > 3 && stood < count - 1, "{stood} of {count}");
}

#[test]
fn a_tail_past_the_place_holds_nobody() {
    let mut p = behind_one_that_stops(8.0);
    stop_the_first(&mut p);
    p.step_until(30, |p| p.at(1).1 < -20.0);
    let (x, _, v) = p.at(0);
    println!("the first stands at {x}");
    assert!(v < 0.1 && x + 8.0 > -14.0 && x + 8.0 < -2.0, "{x} {v}");
}

#[test]
fn two_that_join_do_not_lock() {
    let mut p = Pair::new(crossing(300.0, RADIUS_M, all_green()));
    p.traffic.step(&mut p.g);
    let across = bound(&p.g, 0, 16.0, 0.0, (EAST, NORTH));
    let near = bound(&p.g, 1, 16.0, 0.0, (WEST, NORTH));
    p.put(across);
    p.step_until(10, |p| p.crossed.contains_key(&0));
    p.put(near);
    p.step_until(20, |p| p.at(0).1 < -25.0 && p.at(1).1 < -25.0);
    println!("crossed at {:?}, slowest {:?}", p.crossed, p.slowest_in);
}

#[test]
fn oncoming_cars_do_not_brake_for_a_turner() {
    // The nearest one before which the turner still goes.
    let slowest = (40..120).step_by(2).find_map(|back_m| {
        let mut p = Pair::new(crossing(300.0, RADIUS_M, all_green()));
        p.traffic.step(&mut p.g);
        let turner = bound(&p.g, 0, 16.0, 0.0, (EAST, NORTH));
        let comes = bound(&p.g, 1, back_m as f32, 13.5, (WEST, WEST));
        p.put(turner);
        p.traffic.flow.insert(&p.g, comes).ok()?;
        let mut slowest = f32::INFINITY;
        while !p.crossed.contains_key(&1) {
            p.step();
            slowest = slowest.min(p.at(1).2);
        }
        let first = p.crossed.get(&0).is_some_and(|t| *t < p.crossed[&1]);
        println!("{back_m} m: the turner is first {first}, the other does {slowest} m/s");
        first.then_some(slowest)
    });
    assert!(slowest.unwrap() > 0.9 * LIMIT_MPS, "{slowest:?}");
}

#[test]
fn a_long_line_does_not_shut_a_turn_out() {
    let two = plan(&[phase(&[0, 2], 12.0), phase(&[1, 3], 12.0)]);
    for (lights, plan) in [(true, two), (false, SignalPlan::none())] {
        let (mut g, mut traffic) = crossing(800.0, RADIUS_M, plan);
        // The line is there before it.
        let mut id = 1;
        for _ in 0..60 * HZ {
            let c = bound_again(&g, id);
            id += u64::from(traffic.flow.insert(&g, c).is_ok());
            traffic.step(&mut g);
        }
        let turner = bound(&g, 0, 16.0, 0.0, (EAST, NORTH));
        traffic.flow.insert(&g, turner).unwrap();
        let (mut ambers, mut was, mut went) = (0, SignalState::Off, None);
        let slot = slot_of(&g, on_arm(&g, 16.0, EAST).0);
        for tick in 0..120 * HZ {
            // One more comes whenever there is room for it.
            let c = bound_again(&g, id);
            id += u64::from(traffic.flow.insert(&g, c).is_ok());
            traffic.step(&mut g);
            let now = g.signal_state(slot);
            ambers += u32::from(was == SignalState::Amber && now != was);
            was = now;
            if past_line(&g, &traffic.flow, 0, EAST, RADIUS_M) > 0.0 {
                went = Some(tick / HZ);
                break;
            }
        }
        println!("lights {lights}: through after {went:?} s, {ambers} ambers, {id} came");
        let went = went.expect("it goes");
        assert!(id > 5);
        if lights {
            assert!(ambers < 2, "{ambers}");
        } else {
            assert!((20..40).contains(&went), "{went} s");
        }
    }
}

/// One of a line of cars that come straight on from the east.
fn bound_again(g: &LaneGraph, id: u64) -> TrafficCar {
    thread_local! {
        static SEED: std::cell::OnceCell<u64> = const { std::cell::OnceCell::new() };
    }
    let at = on_arm(g, 120.0, WEST);
    let seed = SEED.with(|s| *s.get_or_init(|| seed_to(g, at, WEST)));
    TrafficCar {
        speed_mps: 12.0,
        ..car(id, seed, at)
    }
}

#[test]
fn the_faster_road_goes_first() {
    // Both come straight on, one from the west and one from the north, on roads of these limits
    // and as far from their lines as they drive in 4 s; the second also 5 m nearer.
    let slowest = |limits: [f32; 2], nearer_m: f32| {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        for ((dx, dz), limit) in [EAST, SOUTH].into_iter().zip(limits) {
            r.street_of(
                End::Open(-dx * 300.0, -dz * 300.0),
                End::At(j),
                ONE_WAY,
                limit,
            );
            r.street_of(
                End::At(j),
                End::Open(dx * 300.0, dz * 300.0),
                ONE_WAY,
                limit,
            );
        }
        let mut g = r.graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        let none = SignalPlan::none();
        traffic.signals.set_plan(junction(0), none).unwrap();
        for (id, ((dx, dz), v)) in [EAST, SOUTH].into_iter().zip(limits).enumerate() {
            let near = if id == 1 { nearer_m } else { 0.0 };
            let back = RADIUS_M + 6.0 * v - near;
            let at = lane_at(&g, -dx * back, -dz * back, dx, dz);
            let seed = seed_for(&g, at, |x, z| x * f64::from(dx) + z * f64::from(dz) > 18.0);
            let c = TrafficCar {
                speed_mps: v * 0.95,
                ..car(id as u64, seed, at)
            };
            traffic.flow.insert(&g, c).unwrap();
        }
        let mut least = [f32::INFINITY; 2];
        for _ in 0..20 * HZ {
            traffic.step(&mut g);
            for (id, least) in least.iter_mut().enumerate() {
                *least = least.min(front(&g, &traffic.flow, id as u64).2 / limits[id]);
            }
        }
        least
    };
    let (fast, slow) = (13.9, 8.3);
    for (limits, first) in [([fast, slow], 0), ([slow, fast], 1)] {
        let least = slowest(limits, 0.0);
        assert!(least[first] > 0.9, "{limits:?}: {least:?}");
        assert!(least[1 - first] < 0.8, "{limits:?}: {least:?}");
    }
    // On equal roads the nearer one goes.
    for (nearer_m, first) in [(5.0, 1), (-5.0, 0)] {
        let least = slowest([slow, slow], nearer_m);
        assert!(least[first] > 0.9, "{nearer_m} m: {least:?}");
        assert!(least[1 - first] < 0.9, "{nearer_m} m: {least:?}");
    }
}

#[test]
fn the_check_sees_a_touch_and_not_two_abreast() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(200.0, 0.0), TWO_ONE_WAY);
    let g = r.graph();
    let seen = |a: (f32, f32), b: (f32, f32)| {
        // Two flows, since one would refuse a second car on top of the first.
        let mut watch = Watch::default();
        let mut both = TrafficFlow::new(HZ).unwrap();
        let mut other = TrafficFlow::new(HZ).unwrap();
        let at = |(x, z)| lane_at(&g, x, z, 1.0, 0.0);
        both.insert(&g, car(0, 0, at(a))).unwrap();
        other.insert(&g, car(1, 0, at(b))).unwrap();
        watch.see(&g, &both);
        watch.see(&g, &other);
        both.insert(&g, car(1, 0, at((150.0, 0.0)))).unwrap();
        watch.touching(&both).is_some()
    };
    assert!(!seen((50.0, -1.75), (50.0, 1.75)), "abreast");
    assert!(!seen((50.0, 1.75), (54.6, 1.75)), "one behind the other");
    assert!(seen((50.0, 1.75), (54.4, 1.75)), "one in the other");
}

#[test]
fn a_car_that_turns_off_is_not_clipped() {
    // Each turn for the first car, a long one, with the next one going straight on.
    for way in [|_: f64, z: f64| z > 16.0, |_: f64, z: f64| z < -16.0] {
        let mut g = cross(300.0).graph();
        let ahead = lane_at(&g, -20.0, 1.75, 1.0, 0.0);
        let behind = lane_at(&g, -36.0, 1.75, 1.0, 0.0);
        let turns = seed_for(&g, ahead, way);
        let straight = seed_for(&g, behind, |x, z| x > 16.0 && z.abs() < 5.0);
        let mut traffic = Traffic::new(HZ).unwrap();
        let mut watch = Watch::default();
        let mut first = car(0, turns, ahead);
        first.length_m = 12.0;
        first.driver.max_accel_m_s2 = 0.3;
        // One in a hurry, that would be through before the long one has swung clear.
        let mut next = car(1, straight, behind);
        next.driver.max_accel_m_s2 = 6.0;
        next.driver.time_headway_s = 0.5;
        next.driver.min_gap_m = 0.5;
        watch.lengths.insert(AgentId(0), 12.0);
        traffic.flow.insert(&g, first).unwrap();
        traffic.flow.insert(&g, next).unwrap();
        all_get_through(&mut g, &mut traffic, &mut watch, 2);
    }
}

#[test]
fn a_slow_bend_is_slowed_for() {
    let g = cross(300.0).graph();
    let at = lane_at(&g, -250.0, 1.75, 1.0, 0.0);
    let last = lane_at(&g, -20.0, 1.75, 1.0, 0.0).0;
    let entry_mps = |way: fn(f64, f64) -> bool| {
        let mut flow = TrafficFlow::new(HZ).unwrap();
        flow.insert(&g, car(0, seed_for(&g, at, way), at)).unwrap();
        loop {
            flow.step(&g);
            let (x, _, v) = front(&g, &flow, 0);
            if x > -f64::from(RADIUS_M) {
                return v;
            }
        }
    };
    let allowed = |way: fn(f64, f64) -> bool| {
        let leads = |c: &&euc_nav::LaneConnector| {
            let p = g.lane(c.to).unwrap().point_at(5.0).0;
            way(p.x, p.z)
        };
        let c = g.successors(last).iter().find(leads).unwrap();
        (g.settings().lateral_accel_mps2 * c.min_radius_m).sqrt()
    };
    let turns: [fn(f64, f64) -> bool; 2] = [|_, z| z > 16.0, |_, z| z < -16.0];
    for way in turns {
        let (v, most) = (entry_mps(way), allowed(way));
        assert!(most < 10.0, "the bend is not slow: {most} m/s");
        assert!(v <= most + 0.5 && v > most - 2.0, "{v} m/s into {most}");
    }
    let v = entry_mps(|x, _| x > 16.0);
    assert!(v > 0.95 * LIMIT_MPS, "straight on at {v} m/s");

    // The same for one close behind a car that goes straight on, which must not hide the bend.
    let g = cross(900.0).graph();
    for way in turns {
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let ahead = lane_at(&g, -700.0, 1.75, 1.0, 0.0);
        let behind = lane_at(&g, -710.0, 1.75, 1.0, 0.0);
        let straight = seed_for(&g, ahead, |x, _| x > 16.0);
        let mut next = car(0, seed_for(&g, behind, way), behind);
        next.driver.desired_speed_factor = 1.5;
        next.driver.time_headway_s = 0.5;
        next.driver.min_gap_m = 0.5;
        flow.insert(&g, car(1, straight, ahead)).unwrap();
        flow.insert(&g, next).unwrap();
        let v = loop {
            flow.step(&g);
            let (x, _, v) = front(&g, &flow, 0);
            if x > -f64::from(RADIUS_M) {
                break v;
            }
        };
        let most = allowed(way);
        assert!(v <= most + 0.5, "{v} m/s into {most} behind another");
    }
}

#[test]
fn a_street_that_unloads_takes_its_cars() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(800.0, 0.0), ONE_WAY);
    let chunks = r.chunks();
    let mut g = graph_of(chunks.clone());
    let mut flow = TrafficFlow::new(HZ).unwrap();
    // The second car's tail is in the chunk that goes, the third is all in it, the fourth's
    // front is.
    let places = [500.0, 322.0, 250.0, 162.0, 100.0];
    for (id, x) in places.iter().enumerate() {
        let new = car(id as u64, 0, lane_at(&g, 40.0, 0.0, 1.0, 0.0));
        let (lane, s_m) = lane_at(&g, *x, 0.0, 1.0, 0.0);
        let s_m = s_m.max(CAR_M);
        flow.insert(&g, TrafficCar { lane, s_m, ..new }).unwrap();
    }
    // Until every front is where the tails straddle the edges.
    for _ in 0..60 {
        flow.step(&g);
    }
    assert!(flow.lost().is_empty());
    let going = chunk_at(200.0, 0.0);
    assert!(g.remove_chunk(going));
    let inside_it = |x: f64| x > 160.0 && x - f64::from(CAR_M) < 320.0;
    let xs: Vec<f64> = (0..5).map(|id| flow_x(&flow, &chunks, id)).collect();
    let want: Vec<AgentId> = (0..5u64)
        .filter(|id| inside_it(xs[*id as usize]))
        .map(AgentId)
        .collect();
    assert!(want.len() >= 2, "{xs:?}");
    flow.step(&g);
    assert_eq!(flow.lost(), want);
    flow.step(&g);
    assert!(flow.lost().is_empty(), "each is listed once");

    // The rest go on: the one before the gap to the edge of what is loaded, where it stands.
    for _ in 0..60 * HZ {
        flow.step(&g);
    }
    assert_eq!(flow.at_end(), [AgentId(0), AgentId(4)]);
    let (x, _, _) = front(&g, &flow, 4);
    assert!(x > 155.0 && x < 160.0, "{x}");
    // A street with no cars on it takes none.
    assert!(g.remove_chunk(chunk_at(400.0, 0.0)));
    flow.step(&g);
    assert!(flow.lost().is_empty());

    // With the street back it drives on, and new cars drive it.
    let back = chunks.iter().find(|c| c.key == going).unwrap();
    g.insert_chunk(back.clone()).unwrap();
    flow.insert(&g, car(9, 0, lane_at(&g, 250.0, 0.0, 1.0, 0.0)))
        .unwrap();
    for _ in 0..10 * HZ {
        flow.step(&g);
    }
    assert!(front(&g, &flow, 4).0 > 170.0);
    assert!(front(&g, &flow, 9).0 > 260.0);
}

/// Where a car is with every chunk loaded.
fn flow_x(flow: &TrafficFlow, chunks: &[euc_nav::LaneChunk], id: u64) -> f64 {
    front(&graph_of(chunks.to_vec()), flow, id).0
}

#[test]
fn the_same_seed_gives_the_same_traffic() {
    let run = |seed: u64, backwards: bool, (streets, lights): (Streets, Lights)| {
        let mut g = streets.graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        set_lights(&g, &mut traffic, lights);
        let mut cars: Vec<TrafficCar> = g
            .lanes()
            .filter(|(_, l)| l.length_m() > 25.0)
            .enumerate()
            .map(|(k, (lane, _))| car(k as u64, seed + k as u64, (lane, 20.0)))
            .collect();
        if backwards {
            cars.reverse();
        }
        for c in cars {
            traffic.flow.insert(&g, c).unwrap();
        }
        let mut hashes = Vec::new();
        for tick in 1..=6_000 {
            traffic.step(&mut g);
            if tick % 600 == 0 {
                hashes.push(traffic.flow.state_hash());
            }
        }
        hashes
    };
    for case in [
        (Streets::OneRow, Lights::Default),
        (Streets::OneRow, Lights::Off),
        (Streets::AlongX, Lights::Default),
        (Streets::AlongX, Lights::Off),
    ] {
        let one = run(1, false, case);
        assert_eq!(one, run(1, true, case));
        assert_ne!(one, run(2, false, case));
    }
}

#[test]
fn insert_refuses_what_cannot_be() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(150.0, 0.0), ONE_WAY);
    let mut g = r.graph();
    let lane = lane_at(&g, 50.0, 0.0, 1.0, 0.0).0;
    let length = g.lane(lane).unwrap().length_m();
    let mut flow = TrafficFlow::new(HZ).unwrap();
    // Each case with the nearest one that is taken.
    let mut refused = |what: &str, bad: TrafficCar, good: Option<TrafficCar>| {
        let got = flow.insert(&g, bad);
        assert!(got.is_err(), "{what}");
        if let Some(good) = good {
            let id = good.id;
            assert_eq!(flow.insert(&g, good), Ok(()), "{what}");
            assert!(flow.remove(id));
        }
        got.unwrap_err()
    };
    let at = |s_m: f32| car(5, 0, (lane, s_m));
    let with = |change: &dyn Fn(&mut TrafficCar)| {
        let mut c = at(50.0);
        change(&mut c);
        c
    };
    let gone = car(5, 0, (LaneId::from_bits(lane.to_bits() + 7), 50.0));
    let e = refused("a lane that is not there", gone.clone(), Some(at(50.0)));
    assert_eq!(e, PopulationError::UnknownLane(gone.lane));
    let e = refused("a car half off its lane", at(CAR_M - 0.01), Some(at(CAR_M)));
    assert!(matches!(e, PopulationError::Invalid(_)));
    refused("past the end", at(length + 0.01), Some(at(length)));
    refused("nowhere", at(f32::NAN), None);
    let long = |m: f32| with(&|c| c.length_m = m);
    refused("too short a car", long(0.99), Some(long(1.0)));
    refused("too long a car", long(25.01), Some(long(25.0)));
    // 100 m left stop 24.49 m/s at 3 m/s².
    let fast = |v: f32| with(&|c| c.speed_mps = v);
    refused("too fast for its lane", fast(24.6), Some(fast(24.4)));
    refused("backwards", fast(-0.1), Some(fast(0.0)));
    let driver = |b: f32| with(&|c| c.driver.comfort_decel_m_s2 = b);
    refused("a driver out of range", driver(9.1), Some(driver(9.0)));

    flow.insert(&g, car(1, 0, (lane, 60.0))).unwrap();
    let mut refused = |what: &str, bad: TrafficCar, good: TrafficCar| {
        let id = bad.id;
        let e = flow.insert(&g, bad).expect_err(what);
        assert_eq!(e, PopulationError::NoRoom(id), "{what}");
        assert_eq!(flow.insert(&g, good), Ok(()), "{what}");
        assert!(flow.remove(id));
    };
    // The car there covers 55.5 to 60 m, and drivers want 2 m.
    refused("too near the car ahead", at(53.51), at(53.49));
    refused("too near the car behind", at(66.49), at(66.51));
    refused("on top of it", at(60.0), at(70.0));
    // From 12 m/s it stops in 24 m.
    let fast = |s_m: f32| TrafficCar {
        speed_mps: 12.0,
        ..at(s_m)
    };
    refused("too fast behind it", fast(31.6), fast(31.4));
    let e = flow.insert(&g, car(1, 0, (lane, 100.0)));
    assert_eq!(e, Err(PopulationError::DuplicateAgent(AgentId(1))));
    // One that comes fast from behind.
    flow.remove(AgentId(1));
    flow.insert(&g, fast(30.0)).unwrap();
    let new = |s_m: f32| car(6, 0, (lane, s_m));
    let e = flow.insert(&g, new(58.4));
    assert_eq!(e, Err(PopulationError::NoRoom(AgentId(6))));
    assert_eq!(flow.insert(&g, new(58.6)), Ok(()));
    assert_eq!(flow.ids().collect::<Vec<_>>(), [AgentId(5), AgentId(6)]);

    // A lane of another kind.
    let mut chunks = cross(60.0).chunks();
    for c in &mut chunks {
        c.connectors.clear();
        for l in &mut c.lanes {
            l.kind = euc_nav::LaneKind::Bus;
        }
    }
    g = graph_of(chunks);
    let bus = g.lanes().next().unwrap().0;
    let e = TrafficFlow::new(HZ)
        .unwrap()
        .insert(&g, car(1, 0, (bus, 20.0)));
    assert_eq!(e, Err(PopulationError::UnknownLane(bus)));
    assert!(TrafficFlow::new(0).is_err() && Traffic::new(1_001).is_err());
}

#[test]
fn a_draw_avoids_a_lane_that_leads_nowhere() {
    // East is a lane with no end but its own, south goes on over a cell edge.
    let roads = |south: bool| {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-100.0, 0.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(100.0, 0.0), ONE_WAY);
        if south {
            r.street(End::At(j), End::Open(0.0, 300.0), ONE_WAY);
        }
        r.graph()
    };
    for (g, east) in [(roads(true), false), (roads(false), true)] {
        let at = lane_at(&g, -30.0, 0.0, 1.0, 0.0);
        for seed in 0..200 {
            let mut flow = TrafficFlow::new(HZ).unwrap();
            flow.insert(&g, car(0, seed, at)).unwrap();
            for _ in 0..12 * HZ {
                flow.step(&g);
            }
            let (x, z, _) = front(&g, &flow, 0);
            let took = if east { (x, z) } else { (z, x) };
            assert!(took.0 > 14.0 && took.1.abs() < 1.0, "seed {seed}: {x} {z}");
        }
    }
}

/// Two lanes east to a junction with one way out, to the north: the left lane goes on and the
/// right one, at z 1.75, leads nowhere. `street_m` is the length up to the line.
fn one_lane_ends(street_m: f32) -> LaneGraph {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(
        End::Open(-street_m - RADIUS_M, 0.0),
        End::At(j),
        TWO_ONE_WAY,
    );
    r.street(End::At(j), End::Open(0.0, -200.0), ONE_WAY);
    let g = r.graph();
    let ways = |z: f32| {
        let lane = lane_at(&g, -20.0, z, 1.0, 0.0).0;
        g.successors(lane).len()
    };
    assert_eq!([ways(-1.75), ways(1.75)], [1, 0]);
    g
}

#[test]
fn nobody_stays_in_a_lane_that_ends() {
    for lights in [Lights::Default, Lights::Off] {
        let mut g = one_lane_ends(440.0);
        let mut traffic = Traffic::new(HZ).unwrap();
        set_lights(&g, &mut traffic, lights);
        for k in 0..40u64 {
            let z = if k % 2 == 0 { -1.75 } else { 1.75 };
            let at = lane_at(&g, -40.0 - 20.0 * (k / 2) as f32, z, 1.0, 0.0);
            traffic.flow.insert(&g, car(k, k, at)).unwrap();
        }
        let mut watch = Watch::default();
        let mut through = 0;
        for tick in 0..600 * HZ {
            traffic.step(&mut g);
            watch.see(&g, &traffic.flow);
            let touch = watch.touching(&traffic.flow);
            assert_eq!(touch, None, "at tick {tick}");
            for id in traffic.flow.at_end().to_vec() {
                let (_, z, _) = front(&g, &traffic.flow, id.0);
                assert!(z < -150.0, "{id:?} stands at the end of its lane");
                assert!(traffic.flow.remove(id));
                through += 1;
            }
            if through == 40 {
                println!("{lights:?}: all through after {} s", tick / HZ);
                break;
            }
        }
        assert_eq!(through, 40, "{lights:?}");
    }
}

#[test]
fn a_full_street_lets_them_in() {
    // Green for 12 s in 40, and for ever.
    side_by_side(&[12, 40], |green_s| {
        let mut g = one_lane_ends(300.0);
        let slot = slot_of(&g, lane_at(&g, -20.0, -1.75, 1.0, 0.0).0);
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let mut watch = Watch::default();
        let starts = [-1.75, 1.75].map(|z| lane_at(&g, -305.0, z, 1.0, 0.0));
        let (mut id, mut through, mut out) = (0u64, 0, 0);
        // How many from the lane that goes on have passed since the last one from the other.
        let (mut in_a_row, mut most) = (0, 0);
        for tick in 0..600 * HZ {
            let green = tick / HZ % 40 < green_s;
            g.set_signal_state(
                slot,
                if green {
                    SignalState::Green
                } else {
                    SignalState::Red
                },
            );
            for (lane, at) in starts.into_iter().enumerate() {
                let new = TrafficCar {
                    speed_mps: 6.0,
                    ..car(id * 2 + lane as u64, id, at)
                };
                id += u64::from(flow.insert(&g, new).is_ok());
            }
            flow.step(&g);
            watch.see(&g, &flow);
            let touch = watch.touching(&flow);
            assert_eq!(touch, None, "at tick {tick}");
            assert_eq!(flow.at_end(), [], "one stands at the end of its lane");
            // They are gone before the end of the street, which would hold them up.
            let ids: Vec<AgentId> = flow.ids().collect();
            for gone in ids {
                if front(&g, &flow, gone.0).1 > -100.0 {
                    continue;
                }
                assert!(flow.remove(gone));
                watch.trails.remove(&gone);
                watch.stood.remove(&gone);
                through += 1;
                out += gone.0 % 2;
                in_a_row = if gone.0 % 2 == 1 { 0 } else { in_a_row + 1 };
                // The first ones come at speed, too near to stop for one that asks.
                if out >= 2 {
                    most = most.max(in_a_row);
                }
            }
        }
        let longest_s = watch.longest_stand / HZ;
        println!("green {green_s} s in 40: {out} of {through} from the lane that ends, at most {most} between two, longest stand {longest_s} s");
        // It settles at one for every three that pass.
        let fails = [longest_s >= 60, most > 4, out < 2, out * 5 < through];
        assert_eq!(fails, [false; 4], "stand, in a row, two came, of all");
    });
}

/// A street from x 0 to `long_m` with these lanes, and a car at half the limit on one of them
/// ahead of one that drives at the limit.
fn behind_a_slow_one(
    long_m: f32,
    lanes: &[(f32, euc_nav_build::LaneTravel)],
    z: f32,
) -> (LaneGraph, TrafficFlow) {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(long_m, 0.0), lanes);
    let g = r.graph();
    let mut flow = TrafficFlow::new(HZ).unwrap();
    let mut slow = car(1, 0, lane_at(&g, 80.0, z, 1.0, 0.0));
    slow.driver.desired_speed_factor = 0.5;
    slow.driver.politeness = 0.0;
    slow.speed_mps = 0.5 * LIMIT_MPS;
    let mut fast = car(0, 0, lane_at(&g, 20.0, z, 1.0, 0.0));
    fast.speed_mps = 13.5;
    flow.insert(&g, slow).unwrap();
    flow.insert(&g, fast).unwrap();
    (g, flow)
}

#[test]
fn a_slow_car_is_overtaken() {
    for (lanes, z, passes) in [
        (TWO_ONE_WAY, 1.75, true),
        (TWO_ONE_WAY, -1.75, true),
        (ONE_WAY, 0.0, false),
    ] {
        let (g, mut flow) = behind_a_slow_one(680.0, lanes, z);
        let mut watch = Watch::default();
        let mut slowest = f32::INFINITY;
        while front(&g, &flow, 0).0 < 600.0 {
            flow.step(&g);
            watch.see(&g, &flow);
            assert_eq!(watch.touching(&flow), None);
            slowest = slowest.min(front(&g, &flow, 0).2);
        }
        let ahead = front(&g, &flow, 0).0 - front(&g, &flow, 1).0;
        println!(
            "{} lanes: {ahead} m ahead, slowest {slowest} m/s",
            lanes.len()
        );
        assert_eq!(ahead > 0.0, passes);
        assert_eq!(slowest > 0.8 * 13.5, passes, "{slowest}");
    }
}

#[test]
fn a_car_that_waits_to_turn_is_passed() {
    for (lanes, z, passes) in [(FOUR_LANES, 1.75, true), (TWO_WAY, 1.75, false)] {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-300.0, 0.0), End::At(j), lanes);
        r.street(End::At(j), End::Open(300.0, 0.0), lanes);
        r.street(End::Open(0.0, -200.0), End::At(j), TWO_WAY);
        r.street(End::At(j), End::Open(0.0, 200.0), TWO_WAY);
        let mut g = r.graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        traffic
            .signals
            .set_plan(junction(0), SignalPlan::none())
            .unwrap();
        let mut watch = Watch::default();
        let oncoming: Vec<(LaneId, f32)> = lanes
            .iter()
            .filter(|(offset, _)| *offset < 0.0)
            .map(|(offset, _)| lane_at(&g, 120.0, *offset, -1.0, 0.0))
            .collect();
        let straight: Vec<u64> = oncoming
            .iter()
            .map(|at| seed_for(&g, *at, |x, z| x < -16.0 && z.abs() < 7.0))
            .collect();
        let mut id = 2;
        let mut come = |g: &LaneGraph, flow: &mut TrafficFlow| {
            for (at, seed) in oncoming.iter().zip(&straight) {
                let c = TrafficCar {
                    speed_mps: 12.0,
                    ..car(id, *seed, *at)
                };
                id += u64::from(flow.insert(g, c).is_ok());
            }
        };
        for _ in 0..20 * HZ {
            come(&g, &mut traffic.flow);
            traffic.step(&mut g);
        }
        let turner = lane_at(&g, -16.0, z, 1.0, 0.0);
        let turner = car(0, seed_for(&g, turner, |_, z| z < -16.0), turner);
        let behind = lane_at(&g, -96.0, z, 1.0, 0.0);
        let goes_on = seed_for(&g, behind, |x, z| x > 16.0 && z.abs() < 7.0);
        let next = TrafficCar {
            speed_mps: 12.0,
            ..car(1, goes_on, behind)
        };
        traffic.flow.insert(&g, turner).unwrap();
        traffic.flow.insert(&g, next).unwrap();
        let mut entered = [None; 2];
        for tick in 0..60 * HZ {
            come(&g, &mut traffic.flow);
            traffic.step(&mut g);
            watch.see(&g, &traffic.flow);
            let touch = watch.touching(&traffic.flow);
            assert_eq!(touch, None, "at tick {tick}");
            for (id, entered) in entered.iter_mut().enumerate() {
                if front(&g, &traffic.flow, id as u64).0 > -13.0 {
                    entered.get_or_insert(tick);
                }
            }
        }
        println!(
            "{} lanes: the turner and the next enter at {entered:?}",
            lanes.len()
        );
        let [Some(turner), Some(next)] = entered else {
            panic!("{entered:?}");
        };
        assert_eq!(next < turner, passes, "{entered:?}");
    }
}

#[test]
fn two_go_for_one_gap() {
    // Side by side behind slow cars in the outer lanes. Both look in the same tick.
    let run = |ids: [u64; 2], backwards: bool| {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(500.0, 0.0), THREE_ONE_WAY);
        let g = r.graph();
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let mut cars = Vec::new();
        for (k, z) in [-3.5, 3.5].into_iter().enumerate() {
            let mut slow = car(100 + k as u64, 0, lane_at(&g, 90.0, z, 1.0, 0.0));
            slow.driver.desired_speed_factor = 0.5;
            slow.driver.politeness = 0.0;
            slow.speed_mps = 4.0;
            cars.push(slow);
            cars.push(TrafficCar {
                speed_mps: 11.0,
                ..car(ids[k], 0, lane_at(&g, 40.0, z, 1.0, 0.0))
            });
        }
        if backwards {
            cars.reverse();
        }
        for c in cars {
            flow.insert(&g, c).unwrap();
        }
        let mut watch = Watch::default();
        let mut first = None;
        for tick in 0..15 * HZ {
            flow.step(&g);
            watch.see(&g, &flow);
            let touch = watch.touching(&flow);
            assert_eq!(touch, None, "at tick {tick}");
            if flow.stats().changing > 0 && first.is_none() && tick % HZ == 30 {
                // Who is nearer to the middle lane.
                let off = ids.map(|id| front(&g, &flow, id).1.abs());
                assert_eq!(flow.stats().changing, 1, "{off:?}");
                first = Some(usize::from(off[1] < off[0]));
            }
        }
        (first, flow.state_hash())
    };
    let one = run([0, 15], false);
    assert_eq!(one.0, Some(0));
    assert_eq!(one, run([0, 15], true));
    assert_eq!(run([15, 0], false).0, Some(1));
}

#[test]
fn the_one_behind_is_not_cut_up() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(400.0, 0.0), TWO_ONE_WAY);
    let g = r.graph();
    let (mut worst, mut at_once) = (0.0f32, 0);
    for k in 0..200 {
        let gap = 5.0 + 75.0 * k as f32 / 199.0;
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let at = |x: f32, z: f32| lane_at(&g, x, z, 1.0, 0.0);
        let mut slow = car(1, 0, at(150.0, 1.75));
        slow.driver.desired_speed_factor = 0.5;
        slow.driver.politeness = 0.0;
        slow.speed_mps = 3.0;
        // The id that looks in the first tick.
        let changer = TrafficCar {
            speed_mps: 9.0,
            ..car(14, 0, at(110.0, 1.75))
        };
        let next = TrafficCar {
            speed_mps: LIMIT_MPS,
            ..car(2, 0, at(110.0 - CAR_M - gap, -1.75))
        };
        for c in [slow, changer, next] {
            flow.insert(&g, c).unwrap();
        }
        let mut last = LIMIT_MPS;
        for tick in 0..8 * HZ {
            flow.step(&g);
            at_once += u32::from(tick == 0 && flow.stats().changing == 1);
            let v = front(&g, &flow, 2).2;
            worst = worst.max((last - v) * HZ as f32);
            last = v;
        }
        if k == 199 {
            assert!(at_once > 0, "the largest gap is not taken");
        }
    }
    println!("{at_once} of 200 gaps taken at once, the one behind brakes {worst} m/s² at most");
    assert!(at_once > 20 && at_once < 180, "{at_once}");
    assert!(worst < 2.2, "{worst}");
}

#[test]
fn a_change_keeps_its_line() {
    // The cell edge is at 160 m, in the middle of the change; and a bend of 50 m.
    let mut straight = Roads::default();
    straight.street(End::Open(0.0, 0.0), End::Open(400.0, 0.0), TWO_ONE_WAY);
    let mut bend = Roads::default();
    bend.bend((20.0, 80.0), 60.0, TWO_ONE_WAY);
    let cases = [
        ("an edge", straight.graph(), (145.0, 0.0), 190.0, (1.0, 0.0)),
        ("a bend", bend.graph(), (22.0, 20.0), 63.0, (1.0, 0.0)),
    ];
    for (what, g, (x, z), ahead, (dx, dz)) in cases {
        for side in [-1.75, 1.75] {
            let mut flow = TrafficFlow::new(HZ).unwrap();
            let (lane, s_m) = lane_at(&g, x, z + side, dx, dz);
            let s_m = s_m.max(CAR_M);
            let start = car(14, 0, (lane, s_m));
            let start = TrafficCar {
                speed_mps: 6.0,
                ..start
            };
            // One that stands ahead makes it change.
            let mut stands = if what == "a bend" {
                car(1, 0, (lane, ahead))
            } else {
                car(1, 0, lane_at(&g, ahead, z + side, dx, dz))
            };
            stands.driver.desired_speed_factor = 0.5;
            stands.driver.max_accel_m_s2 = 0.3;
            stands.driver.politeness = 0.0;
            flow.insert(&g, start).unwrap();
            flow.insert(&g, stands).unwrap();
            let mut last = flow.pose(&g, AgentId(14)).unwrap();
            let (mut worst, mut changed, mut lanes_seen) = ((0.0f64, 0.0f32), 0, Vec::new());
            for _ in 0..12 * HZ {
                flow.step(&g);
                let now = flow.pose(&g, AgentId(14)).unwrap();
                let step = now.pos.relative_to(last.pos).length();
                let says = 0.5 * (now.speed_mps + last.speed_mps) / HZ as f32;
                worst.0 = worst.0.max(f64::from(step - says));
                let turned = now.forward.dot(last.forward).clamp(-1.0, 1.0).acos();
                worst.1 = worst.1.max(turned.to_degrees());
                if flow.stats().changing > 0 {
                    changed += 1;
                    lanes_seen.push(now.pos.0.x);
                }
                last = now;
                if !flow.at_end().is_empty() || (changed > 0 && flow.stats().changing == 0) {
                    break;
                }
            }
            println!("{what}, from {side}: {worst:?} m and degrees at most, {changed} ticks in it");
            assert!(changed > 60, "{what}: {changed}");
            assert!(worst.0 < 0.02 && worst.1 < 3.0, "{what}: {worst:?}");
            if what == "an edge" {
                assert!(lanes_seen[0] < 158.0 && *lanes_seen.last().unwrap() > 162.0);
            }
            // It ends on the other lane.
            let (new, _) = g
                .nearest_lane(
                    last.pos,
                    last.forward,
                    euc_nav::LaneKindMask::of(euc_nav::LaneKind::Car),
                )
                .unwrap();
            let (at, off) = g.lane(new).unwrap().project(last.pos);
            println!("  {at} m along, {off} m beside");
            assert!(off.abs() < 0.02, "{off}");
        }
    }
}

#[test]
fn one_that_comes_too_late() {
    let mut g = one_lane_ends(300.0);
    let mut traffic = Traffic::new(HZ).unwrap();
    let end = -f64::from(RADIUS_M);
    for (id, back_m) in [(0, 10.0), (1, 25.0), (2, 40.0)] {
        let at = lane_at(&g, -RADIUS_M - back_m, 1.75, 1.0, 0.0);
        traffic.flow.insert(&g, car(id, id, at)).unwrap();
    }
    let mut watch = Watch::default();
    for _ in 0..90 * HZ {
        traffic.step(&mut g);
        watch.see(&g, &traffic.flow);
        assert_eq!(watch.touching(&traffic.flow), None);
    }
    assert!(traffic.flow.at_end().contains(&AgentId(0)));
    let (x, z, _) = front(&g, &traffic.flow, 0);
    assert!(x < end && x > end - 4.0 && z > 1.0, "{x} {z}");
    for id in [1, 2] {
        let (_, z, _) = front(&g, &traffic.flow, id);
        assert!(z < -150.0, "car {id} is at {z}");
    }
}

#[test]
fn a_street_goes_in_a_change() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(480.0, 0.0), TWO_ONE_WAY);
    let chunks = r.chunks();
    let mut g = graph_of(chunks.clone());
    let mut flow = TrafficFlow::new(HZ).unwrap();
    let mut slow = car(1, 0, lane_at(&g, 230.0, 1.75, 1.0, 0.0));
    slow.driver.desired_speed_factor = 0.5;
    slow.driver.politeness = 0.0;
    let fast = lane_at(&g, 120.0, 1.75, 1.0, 0.0);
    flow.insert(&g, slow).unwrap();
    flow.insert(
        &g,
        TrafficCar {
            speed_mps: 13.0,
            ..car(0, 0, fast)
        },
    )
    .unwrap();
    let mut watch = Watch::default();
    let mut step = |g: &LaneGraph, flow: &mut TrafficFlow| {
        flow.step(g);
        watch.see(g, flow);
        assert_eq!(watch.touching(flow), None);
    };
    while flow.stats().changing == 0 || front(&g, &flow, 0).0 < 135.0 {
        step(&g, &mut flow);
        assert!(front(&g, &flow, 0).0 < 158.0);
    }
    let going = chunk_at(200.0, 0.0);
    assert!(g.remove_chunk(going));
    for tick in 0..20 * HZ {
        step(&g, &mut flow);
        assert_eq!(
            flow.lost(),
            if tick == 0 { vec![AgentId(1)] } else { vec![] }
        );
    }
    let (x, z, v) = front(&g, &flow, 0);
    println!("stands at {x}, {z}");
    assert!(
        v < 0.1 && x > 150.0 && x < 160.1 && z.abs() < 1.7,
        "{x} {z} {v}"
    );
    assert_eq!(flow.stats().changing, 1);
    let back = chunks.iter().find(|c| c.key == going).unwrap();
    g.insert_chunk(back.clone()).unwrap();
    for _ in 0..15 * HZ {
        step(&g, &mut flow);
    }
    let (x, z, _) = front(&g, &flow, 0);
    assert!(x > 200.0 && (z + 1.75).abs() < 0.01, "{x} {z}");
    assert_eq!(flow.stats().changing, 0);
}

#[test]
fn nobody_waits_inside_for_one_that_asks() {
    // Between two junctions there are 44 m, and the right one of two lanes ends there.
    let mut r = Roads::default();
    let (j, k) = (r.junction(0.0, 0.0), r.junction(72.0, 0.0));
    r.street(End::Open(-200.0, 0.0), End::At(j), TWO_ONE_WAY);
    r.street(End::At(j), End::At(k), TWO_ONE_WAY);
    r.street(End::At(k), End::Open(72.0, -200.0), ONE_WAY);
    let mut g = r.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    set_lights(&g, &mut traffic, Lights::Off);
    let starts = [-1.75, 1.75].map(|z| lane_at(&g, -150.0, z, 1.0, 0.0));
    // The one the second lane leads to ends.
    let dead = lane_at(&g, 40.0, 1.75, 1.0, 0.0).0;
    assert!(g.successors(dead).is_empty());
    let mut watch = Watch::default();
    let (mut id, mut waited, mut through, mut from_dead) = (0u64, 0, 0, 0);
    for tick in 0..600 * HZ {
        for (lane, at) in starts.into_iter().enumerate() {
            let new = TrafficCar {
                speed_mps: 6.0,
                ..car(id * 2 + lane as u64, id, at)
            };
            id += u64::from(traffic.flow.insert(&g, new).is_ok());
        }
        traffic.step(&mut g);
        watch.see(&g, &traffic.flow);
        assert_eq!(watch.touching(&traffic.flow), None, "at tick {tick}");
        let stats = traffic.flow.stats();
        assert_eq!(stats.standing_inside, 0, "at tick {tick}");
        waited += stats.waiting_to_change;
        let ids: Vec<AgentId> = traffic.flow.ids().collect();
        for gone in ids {
            if front(&g, &traffic.flow, gone.0).1 > -100.0 {
                continue;
            }
            assert!(traffic.flow.remove(gone));
            watch.trails.remove(&gone);
            watch.stood.remove(&gone);
            through += 1;
            from_dead += gone.0 % 2;
        }
    }
    println!(
        "{from_dead} of {through} from the lane that ends, waited {} s in all, longest {} s",
        waited / HZ,
        watch.longest_stand / HZ
    );
    assert!(waited > 10 * HZ && from_dead > 30, "{waited} {from_dead}");
}
