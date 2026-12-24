//! A warmed crowd of flyers allocates and frees nothing while it steps on the caller's thread:
//! goals, searches, avoidance, movement, swoops and events (NAV-26).

use std::sync::Arc;

use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::{
    FlightConfig, FlightCrowd, FlightEvent, FlightTarget, FlightVolumeBuilder, FlyerId,
    FlyerParams, Swoop,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn main() {
    // 32 by 12 by 32 m with a wall across it that leaves a gap at one end.
    let mut volume =
        FlightVolumeBuilder::new(WorldPos::ORIGIN, [64, 24, 64], 0.5, 0.4, 64).unwrap();
    for z in 0..54 {
        for y in 0..24 {
            volume.block([32, y, z]);
        }
    }
    let mut crowd = FlightCrowd::new(Arc::new(volume.build()), FlightConfig::default());
    let ids: Vec<FlyerId> = (0..24)
        .map(|i| {
            let at = wp(2.0 + f64::from(i % 6), 2.0 + f64::from(i / 6), 4.0);
            crowd.add_agent(at, FlyerParams::default()).unwrap()
        })
        .collect();
    let (mut paths, mut struck) = (0, 0);
    let (mut allocs, mut frees) = (0, 0);
    // There and back, over and over: the first half is warm-up, the rest is counted.
    for tick in 0..4800 {
        let before = GLOBAL.report();
        let side = if tick / 400 % 2 == 0 { 26.0 } else { 6.0 };
        let goal = wp(side, 1.0, 4.0 + f64::from(tick % 400) * 0.01);
        for (i, &id) in ids.iter().enumerate() {
            let height_m = 1.0 + (i % 8) as f32;
            let target = FlightTarget::Above {
                point: goal,
                height_m,
            };
            crowd.set_target(id, target).unwrap();
        }
        if tick % 400 == 380 {
            crowd.swoop(
                ids[7],
                Swoop {
                    at: goal,
                    speed_mps: 10.0,
                    strike_m: 1.0,
                },
            );
        }
        crowd.update(1.0 / 60.0);
        for event in crowd.drain_events() {
            paths += u32::from(matches!(event, FlightEvent::PathReady { .. }));
            struck += u32::from(matches!(event, FlightEvent::SwoopStruck { .. }));
        }
        let after = GLOBAL.report();
        if tick >= 2400 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
    }
    assert!(paths > 100 && struck > 5, "{paths} paths, {struck} strikes");
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "a warmed crowd of flyers allocated or freed"
    );
    println!("flight_alloc: ok, 2400 warmed steps, no allocations");
}
