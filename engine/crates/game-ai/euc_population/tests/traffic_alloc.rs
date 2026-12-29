//! A warm traffic tick allocates nothing (POP-02, POP-16): signals and cars, with lights
//! and without, cars that change lanes too, and 64 road users (POP-27), once the step's scratch
//! has grown to the cars. Its own test binary without libtest's harness, so nothing else
//! allocates while the counting allocator counts.

#[path = "support/roads.rs"]
mod roads;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::LaneId;
use euc_population::{AgentId, DriverParams, RoadUser, SignalPlan, Traffic, TrafficCar};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    for lights in [true, false] {
        warm_ticks(lights, roads::grid(4, 100.0));
        warm_ticks(lights, roads::wide_grid(4, 100.0));
    }
}

fn warm_ticks(lights: bool, roads: roads::Roads) {
    let mut g = roads.graph();
    let mut traffic = Traffic::new(60).unwrap();
    if !lights {
        for (junction, _, _) in g.junctions() {
            let none = SignalPlan::none();
            traffic.signals.set_plan(junction, none).unwrap();
        }
    }
    let lanes: Vec<LaneId> = g
        .lanes()
        .filter(|(_, l)| l.length_m() > 25.0)
        .map(|(id, _)| id)
        .collect();
    let car = |id: u64, lane: LaneId, s_m: f32| TrafficCar {
        id: AgentId(id),
        seed: id,
        lane,
        s_m,
        speed_mps: 0.0,
        length_m: 4.5,
        width_m: 1.8,
        driver: DriverParams::default(),
    };
    for (id, lane) in (0..).zip(&lanes) {
        traffic.flow.insert(&g, car(id, *lane, 20.0)).unwrap();
    }
    for _ in 0..3_600 {
        traffic.step(&mut g);
    }
    let turned = traffic.flow.state_hash();
    let before = GLOBAL.report();
    let mut changing = 0;
    for _ in 0..3_600 {
        traffic.step(&mut g);
        changing += traffic.flow.stats().changing;
    }
    let allocations = GLOBAL.report().allocations - before.allocations;
    assert_ne!(traffic.flow.state_hash(), turned, "nothing moved");
    assert_eq!(allocations, 0, "3,600 warm ticks allocated");
    assert!(changing > 0, "nobody changed lanes");

    // People who cross, 64 of them, in the streets along x and along z.
    let mut people = [RoadUser::person(WorldPos::default(), Vec3::ZERO); 64];
    let mut walk = |traffic: &mut Traffic, tick: u32| {
        for (i, person) in people.iter_mut().enumerate() {
            let across = f64::from((tick + 97 * i as u32) % 1_800) / 100.0 - 9.0;
            let along = 30.0 + 100.0 * (i % 3) as f64 + 5.0 * (i % 8) as f64;
            let street = 100.0 * (i / 2 % 4) as f64;
            let (x, z) = if i % 2 == 0 {
                (along, street + across)
            } else {
                (street + across, along)
            };
            let way = if i % 2 == 0 { Vec3::Z } else { Vec3::X };
            *person = RoadUser::person(WorldPos(DVec3::new(x, 0.0, z)), way * 0.6);
        }
        traffic.flow.set_road_users(&people);
    };
    for tick in 0..3_600 {
        walk(&mut traffic, tick);
        traffic.step(&mut g);
    }
    let before = GLOBAL.report();
    let mut blocked = 0;
    for tick in 0..3_600 {
        walk(&mut traffic, tick);
        traffic.step(&mut g);
        blocked += traffic.flow.stats().blocked;
    }
    let allocations = GLOBAL.report().allocations - before.allocations;
    assert_eq!(allocations, 0, "3,600 warm ticks with road users allocated");
    assert!(blocked > 0, "nobody stopped for them");
    traffic.flow.set_road_users(&[]);

    // The count sees a car more than there was room for.
    let mut allocations = 0;
    'more: for s_m in [5.0, 12.0, 19.0, 26.0] {
        for (id, lane) in (1_000 + s_m as u64 * 1_000..).zip(&lanes) {
            let before = GLOBAL.report();
            let put = traffic.flow.insert(&g, car(id, *lane, s_m)).is_ok();
            allocations += GLOBAL.report().allocations - before.allocations;
            if put && allocations > 0 {
                break 'more;
            }
        }
    }
    assert!(allocations > 0, "a new car was not counted");
    println!("traffic_alloc: ok, lights {lights}, 3,600 ticks, 0 allocations");
}
