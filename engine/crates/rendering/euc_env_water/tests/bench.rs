//! The water query benches the perf gate reads (ENV-02): `bench_water_sample` and
//! `bench_water_batch`, against the environment spec's budget table (80 ns, hard limit 150 ns
//! for one sample; 2 µs, hard limit 4 µs for 64 points), whose baselines are filed under the
//! module's first crate, `euc_env_render`. Run them by hand optimised:
//! `cargo test --release -p euc_env_water --test bench -- --ignored --nocapture`.
//!
//! The fixture is a storm sea with a river and a lake beside it, sampled over the sea, where a
//! sample costs most. Each fixture is also checked in plain `cargo test`.

use euc_env_water::{
    OceanCascade, OceanSettings, OceanWaves, OceanWind, RiverPoint, RiverRock, StillWater,
    WaterBody, WaterBodyId, WaterQuery, WaterShape, WaterWorld, WaveSpectrum,
};
use euc_math::{DVec3, Rng, StreamId, Vec2, WorldPos};
use euc_verify_harness::bench;

/// Samples timed together for the single-sample bench.
const SAMPLES: usize = 10_000;
/// The batch the budget names: a hull's points.
const BATCH: usize = 64;

fn world() -> WaterWorld {
    world_of(12)
}

/// The bench's world with `count` waves in its sea.
fn world_of(count: u8) -> WaterWorld {
    let mut world = WaterWorld::new(60).unwrap();
    let sea = OceanSettings {
        waves: OceanWaves::Spectrum {
            spectrum: WaveSpectrum::PiersonMoskowitz,
            wind: OceanWind {
                direction: Vec2::new(1.0, 0.3),
                speed_mps: 15.0,
            },
            count,
            spread: 0.5,
            choppiness: 0.7,
            amplitude_scale: 1.0,
        },
        ..OceanSettings::wind_sea(0.0, 11, OceanWind::CALM)
    };
    world.set_ocean(sea, 0, 0).unwrap();
    world
        .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
        .unwrap();
    let points = (0..20)
        .map(|i| RiverPoint {
            pos: WorldPos(DVec3::new(
                2_000.0 + f64::from(i) * 50.0,
                5.0,
                30.0 * f64::from(i % 3),
            )),
            width_m: 30.0,
            depth_m: 3.0,
            speed_mps: 1.0,
        })
        .collect();
    world
        .insert(WaterBodyId(2), WaterBody::new(WaterShape::River { points }))
        .unwrap();
    let lake = StillWater {
        outline: vec![
            [3_000.0, 0.0],
            [3_500.0, 0.0],
            [3_500.0, 500.0],
            [3_000.0, 500.0],
        ],
        level_m: 20.0,
        depth_m: 8.0,
    };
    world
        .insert(WaterBodyId(3), WaterBody::new(WaterShape::Lake(lake)))
        .unwrap();
    world
}

/// Points over the open sea, spread over 1 km.
fn points(count: usize) -> Vec<WorldPos> {
    let mut rng = Rng::stream(1, StreamId::from_name("euc_env_water.bench.points"));
    (0..count)
        .map(|_| {
            WorldPos(DVec3::new(
                rng.f64() * 1_000.0 - 1_000.0,
                0.0,
                rng.f64() * 1_000.0,
            ))
        })
        .collect()
}

/// A hull's points: 64 within a 12 m boat.
fn hull() -> Vec<WorldPos> {
    (0..BATCH)
        .map(|i| {
            let (u, v) = ((i % 16) as f64, (i / 16) as f64);
            WorldPos(DVec3::new(-500.0 + u * 0.8, 0.0, 200.0 + v * 1.0))
        })
        .collect()
}

#[test]
fn the_bench_fixtures_do_their_work() {
    let world = world();
    assert_eq!(world.ocean().waves().unwrap().len(), 12);
    for p in points(100) {
        let s = world.sample(p, 1_000).expect("over the sea");
        assert_eq!(s.body, Some(WaterBodyId(1)));
        assert!(s.normal.y < 1.0, "the sea is not flat");
    }
    let hull = hull();
    let mut out = vec![None; BATCH];
    world.sample_batch(&hull, 1_000, &mut out);
    assert!(out.iter().all(Option::is_some));
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_water_sample() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = world();
    let points = points(SAMPLES);
    let mut tick = 0;
    let per_run_ms = bench::measure("euc_env_water::sample_x10000", || {
        tick += 1;
        let mut sum = 0.0;
        for p in &points {
            sum += world.sample(*p, tick).map_or(0.0, |s| s.surface_height_m);
        }
        sum
    });
    let per_sample_ns: Vec<f64> = per_run_ms
        .iter()
        .map(|ms| ms * 1.0e6 / SAMPLES as f64)
        .collect();
    bench::record("euc_env_render::bench_water_sample", "ns", &per_sample_ns);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_water_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = world();
    let hull = hull();
    let mut out = vec![None; BATCH];
    const RUNS: usize = 1_000;
    let mut tick = 0;
    let per_runs_ms = bench::measure("euc_env_water::batch_x1000", || {
        for _ in 0..RUNS {
            tick += 1;
            world.sample_batch(&hull, tick, &mut out);
        }
        out[0]
    });
    let per_batch_us: Vec<f64> = per_runs_ms
        .iter()
        .map(|ms| ms * 1.0e3 / RUNS as f64)
        .collect();
    bench::record("euc_env_render::bench_water_batch", "µs", &per_batch_us);
}

/// ENV-30's wave-count guidance: the batch at 6, 12 and 24 waves, printed, not recorded (the
/// budget row is the 12-wave batch above). The cost is about linear in the waves.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_water_batch_by_waves() {
    let _alone = euc_verify_harness::bench::exclusive();
    let hull = hull();
    let mut out = vec![None; BATCH];
    const RUNS: usize = 1_000;
    for count in [6, 12, 24] {
        let world = world_of(count);
        assert_eq!(world.ocean().waves().unwrap().len(), usize::from(count));
        let mut tick = 0;
        let per_runs_ms = bench::measure("euc_env_water::batch_by_waves_x1000", || {
            for _ in 0..RUNS {
                tick += 1;
                world.sample_batch(&hull, tick, &mut out);
            }
            out[0]
        });
        let mut per_batch_us: Vec<f64> = per_runs_ms
            .iter()
            .map(|ms| ms * 1.0e3 / RUNS as f64)
            .collect();
        per_batch_us.sort_by(f64::total_cmp);
        println!(
            "euc_env_water::bench_water_batch at {count} waves: median {:.2} µs",
            per_batch_us[per_batch_us.len() / 2]
        );
    }
}

/// A sample with eight rocks in reach costs under twice one without (ENV-41), in one run.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn one_sample_costs_little() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut world = world();
    let mut rng = Rng::stream(2, StreamId::from_name("euc_env_water.bench.rocks"));
    // On the first bend of the river, 30 m wide.
    let points: Vec<_> = (0..SAMPLES)
        .map(|_| {
            WorldPos(DVec3::new(
                2_010.0 + 4.0 * rng.f64(),
                0.0,
                6.0 + 4.0 * rng.f64(),
            ))
        })
        .collect();
    let time = |world: &WaterWorld| {
        let runs = bench::measure("euc_env_water::rocks_x10000", || {
            let flows = points.iter().filter_map(|p| world.sample(*p, 1));
            flows.map(|s| f64::from(s.flow_mps.x)).sum::<f64>()
        });
        runs.iter().copied().fold(f64::INFINITY, f64::min) * 1.0e6 / SAMPLES as f64
    };
    let without = time(&world);
    let rocks: Vec<_> = (0..8)
        .map(|i| RiverRock {
            x: 2_008.0 + f64::from(i % 4) * 3.0,
            z: 5.0 + f64::from(i / 4) * 6.0,
            radius_m: 2.0,
        })
        .collect();
    world.set_rocks(WaterBodyId(2), &rocks).unwrap();
    let with = time(&world);
    println!("a sample in the river: {without:.0} ns, {with:.0} ns with eight rocks in reach");
    assert!(with < 2.0 * without);
}

/// Four swell waves and a cascade cost no more than twelve waves, for a sample and for a hull, in
/// one run; and what making a tick's grid costs (ENV-33).
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn a_cascade_costs_no_more_than_its_waves() {
    let _alone = euc_verify_harness::bench::exclusive();
    let twelve = world();
    let mut four = world_of(4);
    let mut sea = four.ocean().clone();
    sea.cascade = Some(OceanCascade { res: 64 });
    // A wind so strong that all four are longer than the grid carries.
    if let OceanWaves::Spectrum { wind, .. } = &mut sea.waves {
        wind.speed_mps = 30.0;
    }
    assert_eq!(sea.waves().unwrap().len(), 4);
    four.set_ocean(sea, 0, 0).unwrap();
    four.prepare(1);
    let (points, hull) = (points(SAMPLES), hull());
    let least = |runs: Vec<f64>| runs.into_iter().fold(f64::INFINITY, f64::min);
    let time = |world: &WaterWorld| {
        let one = bench::measure("euc_env_water::cascade_x10000", || {
            let heights = points.iter().filter_map(|p| world.sample(*p, 1));
            heights.map(|s| s.surface_height_m).sum::<f64>()
        });
        let mut out = vec![None; BATCH];
        let batch = bench::measure("euc_env_water::cascade_batch_x1000", || {
            for _ in 0..1_000 {
                world.sample_batch(&hull, 1, &mut out);
            }
            out[0]
        });
        [
            least(one) * 1.0e6 / SAMPLES as f64,
            least(batch) * 1.0e3 / 1_000.0,
        ]
    };
    let ([a, b], [c, d]) = (time(&twelve), time(&four));
    println!("twelve waves: {a:.0} ns, {b:.2} us a hull; four and a grid: {c:.0} ns, {d:.2} us");
    let mut tick = 1;
    let table = bench::measure("euc_env_water::cascade_table_x100", || {
        for _ in 0..100 {
            tick += 1;
            four.prepare(tick);
        }
        tick
    });
    println!("a tick's grid: {:.3} ms", least(table) / 100.0);
    assert!(c <= a && d <= b);
}
