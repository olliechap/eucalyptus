//! A warm traffic tick allocates nothing (POP-02, POP-16): signals and cars, with lights
//! and without, cars that change lanes too, once the step's scratch
//! has grown to the cars. Its own test binary without libtest's harness, so nothing else
//! allocates while the counting allocator counts.

#[path = "support/roads.rs"]
mod roads;

use euc_memory::CountingAllocator;
use euc_nav::LaneId;
use euc_population::{AgentId, DriverParams, SignalPlan, Traffic, TrafficCar};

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
