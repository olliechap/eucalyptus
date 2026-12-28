//! The traffic benches the perf gate reads (POP-02), against
//! `verify/baselines/reference/euc_population.json` and the module spec's budget table. Run
//! them by hand optimised:
//! `cargo test --release -p euc_population --test bench -- --ignored --nocapture`.
//!
//! Each fixture is also checked in plain `cargo test`, so a bench never times something that
//! has quietly stopped doing its work.
// A benchmark reads the wall clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

#[path = "support/roads.rs"]
mod roads;

use std::time::Instant;

use euc_nav::{LaneGraph, SignalState};
use euc_population::{AgentId, DriverParams, Traffic, TrafficCar, TrafficFlow};
use euc_verify_harness::bench;

const HZ: u32 = 60;
/// Ticks timed together: a tick when nothing changes would be all a single one measured.
const TICKS: u32 = 1_000;

/// 150 cars on the grid of 16 junctions, a minute in.
fn town() -> (LaneGraph, Traffic) {
    let mut g = roads::grid(4, 100.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let mut id = 0;
    for step in 0..12 {
        let s_m = 5.5 + 12.0 * step as f32;
        for (lane, l) in g.lanes() {
            let car = TrafficCar {
                id: AgentId(id),
                seed: id,
                lane,
                s_m,
                speed_mps: 0.0,
                length_m: 4.5,
                driver: DriverParams::default(),
            };
            if id < 150 && s_m < l.length_m() && traffic.flow.insert(&g, car).is_ok() {
                id += 1;
            }
        }
    }
    for _ in 0..60 * HZ {
        traffic.step(&mut g);
    }
    (g, traffic)
}

/// The signals of `side * side` junctions, most of four arms.
fn signals(side: usize) -> (LaneGraph, Traffic) {
    let mut g = roads::grid(side, 100.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    traffic.signals.update(&mut g, &traffic.flow);
    (g, traffic)
}

fn greens(g: &LaneGraph) -> Vec<bool> {
    g.signal_slots()
        .map(|s| g.signal_state(s) == SignalState::Green)
        .collect()
}

#[test]
fn the_fixtures_do_their_work() {
    let (mut g, mut traffic) = town();
    assert_eq!(traffic.flow.stats().cars, 150);
    let before = traffic.flow.state_hash();
    traffic.step(&mut g);
    assert_ne!(traffic.flow.state_hash(), before);

    let (mut g, mut traffic) = signals(4);
    let start = greens(&g);
    assert_eq!(start.iter().filter(|on| **on).count(), 16);
    for _ in 0..TICKS {
        traffic.signals.update(&mut g, &traffic.flow);
    }
    let now = greens(&g);
    assert_eq!(now.iter().filter(|on| **on).count(), 16);
    assert_ne!(start, now, "every junction has gone on to its next arm");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_minimal_traffic() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let (mut g, mut traffic) = town();
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                traffic.signals.update(&mut g, &traffic.flow);
                let start = Instant::now();
                traffic.flow.step(&g);
                let ms = start.elapsed().as_secs_f64() * 1_000.0;
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_minimal_traffic", "ms", &samples);

    // The tick after a street comes or goes looks every way up again.
    let mut again = traffic.flow.clone();
    let key = g.chunk_keys().last().unwrap();
    assert!(g.remove_chunk(key));
    let start = Instant::now();
    again.step(&g);
    let after = start.elapsed().as_secs_f64() * 1_000.0;
    println!("worst tick {worst:.4} ms, the tick after a chunk went {after:.4} ms");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_signals() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let start = Instant::now();
    let (mut g, mut traffic) = signals(45);
    println!("cooked in {:.1} s", start.elapsed().as_secs_f64());
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let start = Instant::now();
                traffic.signals.update(&mut g, &traffic.flow);
                let ms = start.elapsed().as_secs_f64() * 1_000.0;
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_signals", "ms", &samples);

    let mut fresh = Traffic::new(HZ).unwrap();
    let none = TrafficFlow::new(HZ).unwrap();
    let start = Instant::now();
    fresh.signals.update(&mut g, &none);
    let after = start.elapsed().as_secs_f64() * 1_000.0;
    println!("worst tick {worst:.4} ms, the tick after a chunk came {after:.4} ms");
}
