//! Cars and signals on the lane graph (POP-02): the distance cars keep, the signals they stop
//! at, the junctions they leave free, and that no two of them ever touch.

#[path = "support/roads.rs"]
mod roads;

use std::collections::{BTreeMap, VecDeque};

use euc_nav::{LaneGraph, LaneId, SignalSlotId, SignalState};
use euc_population::{
    AgentId, DriverParams, PopulationError, SignalPhase, SignalPlan, Traffic, TrafficCar,
    TrafficFlow,
};
use roads::*;

const HZ: u32 = 60;
const CAR_M: f32 = 4.5;
const CAR_WIDTH_M: f64 = 1.8;

fn car(id: u64, seed: u64, (lane, s_m): (LaneId, f32)) -> TrafficCar {
    TrafficCar {
        id: AgentId(id),
        seed,
        lane,
        s_m,
        speed_mps: 0.0,
        length_m: CAR_M,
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

type P = (f64, f64);

/// What the tests see of the cars: where each front has been, and so where its body lies.
#[derive(Default)]
struct Watch {
    trails: BTreeMap<AgentId, VecDeque<P>>,
    /// Of cars that are not [`CAR_M`] long.
    lengths: BTreeMap<AgentId, f64>,
    /// Ticks each car has stood without a break.
    stood: BTreeMap<AgentId, u32>,
    longest_stand: u32,
}

/// A box on the ground: its middle, the way it points and its half length.
#[derive(Clone, Copy)]
struct Slab {
    mid: P,
    dir: P,
    half: f64,
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn overlap(a: &Slab, b: &Slab) -> bool {
    let d = (b.mid.0 - a.mid.0, b.mid.1 - a.mid.1);
    let w = CAR_WIDTH_M * 0.5;
    let reach = |s: &Slab, axis: P| {
        s.half * dot(s.dir, axis).abs() + w * dot((-s.dir.1, s.dir.0), axis).abs()
    };
    [a.dir, (-a.dir.1, a.dir.0), b.dir, (-b.dir.1, b.dir.0)]
        .iter()
        .all(|axis| dot(d, *axis).abs() < reach(a, *axis) + reach(b, *axis) - 0.01)
}

impl Watch {
    fn see(&mut self, g: &LaneGraph, flow: &TrafficFlow) {
        for id in flow.ids() {
            let pose = flow.pose(g, id).unwrap();
            let p = (pose.pos.0.x, pose.pos.0.z);
            let trail = self.trails.entry(id).or_insert_with(|| {
                // Where it was put it lies straight back along its lane.
                let f = (f64::from(pose.forward.x), f64::from(pose.forward.z));
                VecDeque::from([p, (p.0 - f.0 * 30.0, p.1 - f.1 * 30.0)])
            });
            let far = |a: P, b: P| dot((a.0 - b.0, a.1 - b.1), (a.0 - b.0, a.1 - b.1)) > 0.25;
            if trail.len() > 1 && !far(trail[1], p) {
                trail[0] = p;
            } else {
                trail.push_front(p);
            }
            trail.truncate(80);
            let stood = self.stood.entry(id).or_default();
            *stood = if pose.speed_mps < 0.1 { *stood + 1 } else { 0 };
            self.longest_stand = self.longest_stand.max(*stood);
        }
    }

    fn length(&self, id: AgentId) -> f64 {
        *self.lengths.get(&id).unwrap_or(&f64::from(CAR_M))
    }

    /// The body, from the front back along the way the front came.
    fn body(&self, id: AgentId) -> Vec<Slab> {
        let mut left = self.length(id);
        let mut out: Vec<Slab> = Vec::new();
        let trail = &self.trails[&id];
        let mut from = trail[0];
        let mut run = 0.0;
        for (i, p) in trail.iter().enumerate().skip(1) {
            let d = (from.0 - p.0, from.1 - p.1);
            run = dot(d, d).sqrt();
            // Slabs of about a metre follow a bend closely.
            if run >= left.min(1.0) || i + 1 == trail.len() {
                let half = run.min(left) * 0.5;
                let dir = (d.0 / run, d.1 / run);
                let mid = (from.0 - dir.0 * half, from.1 - dir.1 * half);
                out.push(Slab { mid, dir, half });
                left -= half * 2.0;
                from = (from.0 - dir.0 * half * 2.0, from.1 - dir.1 * half * 2.0);
                if left < 0.01 {
                    break;
                }
            }
        }
        // The last straight piece may be longer than a metre.
        if left > 0.01 && run > 0.0 {
            let last = *out.last().unwrap();
            let half = left * 0.5;
            let back = last.half + half;
            let mid = (
                last.mid.0 - last.dir.0 * back,
                last.mid.1 - last.dir.1 * back,
            );
            out.push(Slab { mid, half, ..last });
        }
        out
    }

    /// The first pair of cars that overlap.
    fn touching(&self, flow: &TrafficFlow) -> Option<(AgentId, AgentId)> {
        let mut near: Vec<(f64, AgentId)> =
            flow.ids().map(|id| (self.trails[&id][0].0, id)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, (x, a)) in near.iter().enumerate() {
            let pa = self.trails[a][0];
            let mut body = None;
            for (_, b) in near[i + 1..].iter().take_while(|(bx, _)| bx - x < 30.0) {
                let pb = self.trails[b][0];
                let d = (pa.0 - pb.0, pa.1 - pb.1);
                // Bodies further apart than their two lengths and a width cannot meet.
                let reach = self.length(*a) + self.length(*b) + CAR_WIDTH_M;
                if dot(d, d) > reach * reach {
                    continue;
                }
                let one = body.get_or_insert_with(|| self.body(*a));
                let other = self.body(*b);
                if one.iter().any(|p| other.iter().any(|q| overlap(p, q))) {
                    return Some((*a, *b));
                }
            }
        }
        None
    }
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

/// The arms in the order they get green over `ticks`, checking that never two may go.
fn greens(g: &mut LaneGraph, signals: &mut Traffic, ticks: u32) -> Vec<u8> {
    let slots: Vec<SignalSlotId> = g.signal_slots().collect();
    let mut order: Vec<u8> = Vec::new();
    let mut lit = (0, SignalState::Red, 0);
    let mut changes = 0;
    for _ in 0..ticks {
        signals.step(g);
        let going: Vec<(u8, SignalState)> = slots
            .iter()
            .map(|s| (s.arm, g.signal_state(*s)))
            .filter(|(_, s)| *s != SignalState::Red)
            .collect();
        assert!(going.len() <= 1, "{going:?} at once");
        let now = going.first().copied().unwrap_or((lit.0, SignalState::Red));
        if (now.0, now.1) == (lit.0, lit.1) {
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
            order.push(now.0);
        }
        lit = (now.0, now.1, 1);
    }
    order
}

#[test]
fn one_arm_at_a_time_has_green() {
    let mut g = cross(60.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let ten_cycles = 40 * (720 + 209 + 60);
    let order = greens(&mut g, &mut traffic, ten_cycles + 100);
    assert_eq!(order[..40], [0, 1, 2, 3].repeat(10));

    // The game's plan starts when the arm that has green is done.
    let phase = |arm| SignalPhase { arm, green_s: 12.0 };
    let plan = SignalPlan {
        phases: [0, 2, 1, 3].map(phase).to_vec(),
    };
    traffic.signals.set_plan(junction(0), plan.clone()).unwrap();
    assert_eq!(traffic.signals.plan(junction(0)), Some(&plan));
    let order = greens(&mut g, &mut traffic, ten_cycles);
    assert_eq!(order[..9], [0, 0, 2, 1, 3, 0, 2, 1, 3]);
}

#[test]
fn a_plan_is_kept_and_checked() {
    let phase = |arm, green_s| SignalPhase { arm, green_s };
    let plan = |phases: &[SignalPhase]| SignalPlan {
        phases: phases.to_vec(),
    };
    let mut traffic = Traffic::new(HZ).unwrap();
    let j = junction(0);
    for bad in [
        plan(&[]),
        plan(&[phase(0, 5.0), phase(0, 5.0)]),
        plan(&[phase(0, 0.9)]),
        plan(&[phase(0, 121.0)]),
        plan(&[phase(0, f32::NAN)]),
    ] {
        let got = traffic.signals.set_plan(j, bad);
        assert!(matches!(got, Err(PopulationError::Invalid(_))), "{got:?}");
    }
    assert_eq!(traffic.signals.plan(j), None);

    // Set before the junction loads, kept while it is gone.
    let mine = plan(&[phase(3, 1.0), phase(2, 120.0), phase(1, 5.0), phase(0, 5.0)]);
    traffic.signals.set_plan(j, mine.clone()).unwrap();
    let chunks = cross(60.0).chunks();
    let mut g = graph_of(chunks.clone());
    traffic.step(&mut g);
    assert_eq!(traffic.signals.plan(j), Some(&mine));
    let green = |g: &LaneGraph| {
        let lit = |s: &SignalSlotId| g.signal_state(*s) == SignalState::Green;
        g.signal_slots().find(lit).map(|s| s.arm)
    };
    assert_eq!(green(&g), Some(3));

    // The chunk that holds the junction comes again: its slots start `Off`, and the phase and
    // its time go on.
    let held = chunks.iter().find(|c| !c.junctions.is_empty()).unwrap();
    for _ in 0..30 {
        traffic.step(&mut g);
    }
    g.insert_chunk(held.clone()).unwrap();
    assert_eq!(green(&g), None);
    traffic.step(&mut g);
    assert_eq!(green(&g), Some(3));
    for _ in 0..30 {
        traffic.step(&mut g);
    }
    assert_eq!(green(&g), None, "one second of green, not a new one");

    // One that leaves out an arm gives way to the default.
    traffic.signals.set_plan(j, plan(&[phase(0, 5.0)])).unwrap();
    let shown = traffic.signals.plan(j).unwrap();
    assert_eq!(shown.phases, [0, 1, 2, 3].map(|arm| phase(arm, 12.0)));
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

/// Junctions each car drove through, and how long the longest stood.
struct Drive {
    least_turns: u32,
    longest_stand_s: u32,
}

/// Drives `traffic` for `ticks`, or until two cars touch.
fn drive(
    g: &mut LaneGraph,
    traffic: &mut Traffic,
    watch: &mut Watch,
    ticks: u32,
    signals: bool,
) -> Result<Drive, String> {
    let centres: Vec<P> = g.junctions().map(|(_, p, _)| (p.0.x, p.0.z)).collect();
    let mut turns: BTreeMap<AgentId, (Option<usize>, u32)> = BTreeMap::new();
    for tick in 0..ticks {
        if signals {
            traffic.step(g);
        } else {
            traffic.flow.step(g);
        }
        watch.see(g, &traffic.flow);
        if let Some(pair) = watch.touching(&traffic.flow) {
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
        longest_stand_s: watch.longest_stand / HZ,
    })
}

#[test]
fn ten_minutes_without_a_touch() {
    let start = || {
        let g = grid(4, 100.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        assert_eq!(fill(&mut traffic.flow, &g, 150, 12.0, 7), 150);
        (g, traffic)
    };
    let (mut g, mut traffic) = start();
    let drove = drive(&mut g, &mut traffic, &mut Watch::default(), 36_000, true).unwrap();
    assert!(drove.longest_stand_s < 150, "{}", drove.longest_stand_s);
    assert!(drove.least_turns >= 5, "{}", drove.least_turns);

    // Nothing but the signals keeps two arms' cars apart, and the check sees it.
    let (mut g, mut traffic) = start();
    let off = drive(&mut g, &mut traffic, &mut Watch::default(), 36_000, false);
    assert!(off.is_err());
}

#[test]
fn drivers_of_every_kind_do_not_touch() {
    let mut g = grid(4, 100.0).graph();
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
                ..DriverParams::default()
            };
            if put < 100 && s_m < *length && traffic.flow.insert(&g, new).is_ok() {
                watch.lengths.insert(AgentId(put), f64::from(length_m));
                put += 1;
            }
        }
    }
    assert_eq!(put, 100);
    let drove = drive(&mut g, &mut traffic, &mut watch, 18_000, true).unwrap();
    assert!(drove.least_turns >= 1);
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
    let run = |seed: u64, backwards: bool| {
        let mut g = grid(4, 100.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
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
    let one = run(1, false);
    assert_eq!(one, run(1, true));
    assert_ne!(one, run(2, false));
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
