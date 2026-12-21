//! The weather benches the perf gate reads (WTHR-12), against
//! `verify/baselines/reference/euc_weather.json` and the module spec's budget table. Run them
//! by hand optimised:
//! `cargo test --release -p euc_weather --test bench -- --ignored --nocapture`.
//!
//! Each fixture is also checked in plain `cargo test`, so a bench never times something that
//! has quietly stopped doing its work.
// A benchmark reads the wall clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::time::Instant;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_verify_harness::bench;
use euc_weather::{
    celestial, CelestialSettings, ClimateProfile, FrontKind, RegionId, SeasonCalendar, ShelterMap,
    ShelterMask, SurfaceWetness, WeatherFront, WeatherGrid, WeatherGridDesc, WetnessClipmap,
    WetnessDrivers, WetnessModel, WindField, WindQuery, WindSample, CLIPMAP_LEVELS, CLIPMAP_SIDE,
    DEFAULT_CELL_M, MAX_FRONTS,
};
use euc_world::{CellId, GridDesc};

/// The fixed tick the benches step at, in seconds.
const TICK_S: f64 = 1.0 / 60.0;
/// Ticks timed together where one is too short to time.
const TICKS: usize = 1_000;
/// Queries in the batch the wind budget names.
const BATCH: usize = 1_024;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A 16 by 16 grid of default regions (the budget's 256 near regions), started at noon on day
/// 120 of the temperate climate.
fn grid() -> (WeatherGrid, euc_weather::WorldClock, SeasonCalendar) {
    let mut grid = WeatherGrid::new(
        WeatherGridDesc::centred(16, 16, DEFAULT_CELL_M, 12),
        ClimateProfile::temperate(),
    )
    .unwrap();
    let clock = euc_weather::WorldClock::at(0, 120, 12.0);
    let calendar = SeasonCalendar::default();
    grid.update(&clock, &calendar);
    (grid, clock, calendar)
}

/// [`grid`] with [`MAX_FRONTS`] fronts of every kind spread over it and moving.
fn grid_with_fronts() -> (WeatherGrid, euc_weather::WorldClock, SeasonCalendar) {
    let (mut grid, clock, calendar) = grid();
    let mut rng = Rng::stream(3, StreamId::from_name("euc_weather.bench.fronts"));
    let kinds = FrontKind::ALL;
    let half = f64::from(16 * DEFAULT_CELL_M) / 2.0;
    for k in 0..MAX_FRONTS {
        let centre = at(
            (rng.f64() * 2.0 - 1.0) * half,
            (rng.f64() * 2.0 - 1.0) * half,
        );
        let velocity = Vec3::new(rng.f32() * 20.0 - 10.0, 0.0, rng.f32() * 20.0 - 10.0);
        let radius = 2_000.0 + rng.f32() * 8_000.0;
        grid.spawn_front(WeatherFront::new(
            kinds[k % kinds.len()],
            centre,
            velocity,
            radius,
        ))
        .unwrap();
    }
    (grid, clock, calendar)
}

/// A wind field following [`grid_with_fronts`], so a sample reads the weather's prevailing
/// wind and the regions' and fronts' factors.
fn following_wind() -> (WindField, f64) {
    let (grid, clock, _) = grid_with_fronts();
    let mut wind = WindField::default();
    wind.follow(&grid);
    (wind, clock.seconds())
}

/// [`BATCH`] queries over the grid, at heights up to 60 m, inside one second of game time.
fn wind_queries(t: f64) -> Vec<WindQuery> {
    let mut rng = Rng::stream(4, StreamId::from_name("euc_weather.bench.wind"));
    let half = f64::from(16 * DEFAULT_CELL_M) / 2.0;
    (0..BATCH)
        .map(|_| WindQuery {
            pos: at(
                (rng.f64() * 2.0 - 1.0) * half,
                (rng.f64() * 2.0 - 1.0) * half,
            ),
            altitude_m: rng.f32() * 60.0,
            t_game_s: t + rng.f64(),
        })
        .collect()
}

/// The started grid moved to the time by which every region has taken a decision: the start
/// spreads first decisions over one dwell, the longest of which is the climate's
/// `dwell_max_s`.
fn every_region_due(
    grid: &WeatherGrid,
    clock: &euc_weather::WorldClock,
) -> euc_weather::WorldClock {
    let mut later = *clock;
    later.set_seconds(clock.seconds() + f64::from(grid.climate().dwell_max_s));
    later
}

/// A surface integrated to the grid's time, and the grid one wetness step (a game second)
/// later: the next update integrates every region once.
fn wetness() -> (SurfaceWetness, WeatherGrid) {
    let (mut grid, mut clock, calendar) = grid_with_fronts();
    let mut surface = SurfaceWetness::new(WetnessModel::default());
    surface.update(&grid, WetnessDrivers::default());
    clock.set_seconds(clock.seconds() + 1.0);
    grid.update(&clock, &calendar);
    (surface, grid)
}

/// Regions whose exposure classes one tick steps at `env.wetness_hz`'s default (2 Hz) and
/// 60 ticks a second: 256 × 2 / 60, rounded up.
const CLASS_SLICE: u32 = 9;
/// Clipmap rows one tick refreshes at 2 Hz and 60 ticks a second: 768 × 2 / 60, rounded up.
const CLIPMAP_ROWS: u32 = 26;

/// The P5 wetness tick's state: [`wetness`] with every region's exposure classes integrated
/// to the surface's time, shelter masks resident over the clipmap's finest level and more
/// (6 × 6 leaf cells of 128 m with roofs, half shelter and open ground), and a clipmap
/// centred on the origin and filled.
fn sheltered_wetness() -> (SurfaceWetness, WeatherGrid, ShelterMap, WetnessClipmap) {
    let (mut grid, mut clock, calendar) = grid_with_fronts();
    let mut surface = SurfaceWetness::new(WetnessModel::default());
    surface.update(&grid, WetnessDrivers::default());
    // A minute of weather, then every region's classes brought to it.
    clock.set_seconds(clock.seconds() + 60.0);
    grid.update(&clock, &calendar);
    surface.update(&grid, WetnessDrivers::default());
    surface.update_classes(&grid, WetnessDrivers::default(), grid.region_count());
    clock.set_seconds(clock.seconds() + 1.0);
    grid.update(&clock, &calendar);
    let world = GridDesc::default();
    let mut shelter = ShelterMap::new(world);
    for dz in 0..6 {
        for dx in 0..6 {
            let cell = CellId::new(0, 509 + dx, 509 + dz, 0).unwrap();
            let mut mask = ShelterMask::open(cell, 1.0, 128);
            for (i, (e, c)) in mask
                .exposure
                .iter_mut()
                .zip(mask.puddle_capacity.iter_mut())
                .enumerate()
            {
                let (x, z) = (i % 128, i / 128);
                *e = [0, 128, 255][(x / 16 + z / 16 + (dx + dz) as usize) % 3];
                *c = if (x / 8) % 2 == 0 { 255 } else { 96 };
            }
            shelter.insert(mask).unwrap();
        }
    }
    let mut clipmap = WetnessClipmap::new();
    clipmap.refresh(&surface, Some(&shelter), 0);
    (surface, grid, shelter, clipmap)
}

/// One P5 wetness tick: the coarse step, one slice of exposure classes and a budget of
/// clipmap rows, as the plugin runs them.
fn wetness_tick(
    surface: &mut SurfaceWetness,
    grid: &WeatherGrid,
    shelter: &ShelterMap,
    clipmap: &mut WetnessClipmap,
) -> u32 {
    surface.update(grid, WetnessDrivers::default());
    surface.update_classes(grid, WetnessDrivers::default(), CLASS_SLICE);
    clipmap.refresh(surface, Some(shelter), CLIPMAP_ROWS)
}

#[test]
fn the_bench_fixtures_do_their_work() {
    // Regions: every one decides by `every_region_due`.
    let (grid, clock, calendar) = grid();
    assert_eq!(grid.region_count(), 256);
    let mut later = grid.clone();
    later.update(&every_region_due(&grid, &clock), &calendar);
    assert!(later.decisions_taken() - grid.decisions_taken() >= 256);
    // Fronts: the cap, all moving.
    let (mut grid, mut clock, calendar) = grid_with_fronts();
    let before: Vec<WorldPos> = grid.fronts().map(|(_, f)| f.centre).collect();
    assert_eq!(before.len(), MAX_FRONTS);
    clock.set_seconds(clock.seconds() + 1.0);
    grid.update(&clock, &calendar);
    let after: Vec<WorldPos> = grid.fronts().map(|(_, f)| f.centre).collect();
    assert!(before.iter().zip(&after).all(|(a, b)| a != b));
    // Wind: the field follows the weather, and the batch agrees with one query at a time.
    let (wind, t) = following_wind();
    assert!(wind.follows_weather());
    let queries = wind_queries(t);
    let mut out = vec![WindSample::default(); BATCH];
    wind.sample_batch(&queries, &mut out);
    for (q, s) in queries.iter().zip(&out) {
        assert_eq!(*s, wind.sample(q.pos, q.altitude_m, q.t_game_s));
    }
    // Wetness: the update integrates, so the surface's time moves on.
    let (mut surface, grid) = wetness();
    let from = surface.at_s();
    surface.update(&grid, WetnessDrivers::default());
    assert_eq!(surface.at_s(), from + 1.0);
    // The P5 tick: the coarse step, a slice of classes that integrates, the row budget, with
    // the masks under the clipmap's finest level.
    let (mut surface, grid, shelter, mut clipmap) = sheltered_wetness();
    assert_eq!(grid.region_count(), 256);
    assert_eq!(
        CLASS_SLICE,
        (256.0f64 * 2.0 / 60.0).ceil() as u32,
        "the slice at 2 Hz"
    );
    assert_eq!(
        CLIPMAP_ROWS,
        (f64::from(CLIPMAP_SIDE * CLIPMAP_LEVELS as u32) * 2.0 / 60.0).ceil() as u32
    );
    assert_eq!(shelter.len(), 36);
    let classes = |s: &SurfaceWetness| {
        (0..CLASS_SLICE)
            .map(|i| s.region_classes(RegionId(i)).unwrap())
            .collect::<Vec<_>>()
    };
    let before = classes(&surface);
    let from = surface.at_s();
    assert_eq!(
        wetness_tick(&mut surface, &grid, &shelter, &mut clipmap),
        CLIPMAP_ROWS
    );
    assert_eq!(surface.at_s(), from + 1.0);
    assert_ne!(classes(&surface), before);
    let (x, z) = (0.5, 0.5);
    assert!(shelter
        .exposure_at(WorldPos(DVec3::new(x, 0.0, z)))
        .is_some());
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_celestial() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // One tick: the clock moves on and the sky is worked out for it.
    let settings = CelestialSettings::new(-33.9, 151.2);
    let mut clock = euc_weather::WorldClock::at(0, 120, 6.0);
    let per_ticks_ms = bench::measure("euc_weather::celestial_x1000", || {
        let mut elevation = 0.0;
        for _ in 0..TICKS {
            clock.advance(TICK_S);
            elevation += celestial(&clock, &settings).sun.elevation_deg;
        }
        elevation
    });
    let per_tick_us: Vec<f64> = per_ticks_ms
        .iter()
        .map(|ms| ms * 1.0e3 / TICKS as f64)
        .collect();
    bench::record("euc_weather::bench_celestial", "µs", &per_tick_us);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_fronts() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // One tick of a grid with the most fronts, at the default time scale (two game seconds a
    // tick): the fronts move, and now and then a region's decision falls due, as in a game
    // (about one tick in thirty; the count is printed).
    let (mut grid, mut clock, calendar) = grid_with_fronts();
    let decided = grid.decisions_taken();
    let per_ticks_ms = bench::measure("euc_weather::fronts_x1000", || {
        for _ in 0..TICKS {
            clock.advance(TICK_S);
            grid.update(&clock, &calendar);
        }
    });
    let per_tick_us: Vec<f64> = per_ticks_ms
        .iter()
        .map(|ms| ms * 1.0e3 / TICKS as f64)
        .collect();
    bench::record("euc_weather::bench_fronts", "µs", &per_tick_us);
    println!(
        "decisions while timing fronts: {}",
        grid.decisions_taken() - decided
    );
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_regions() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // The worst tick: every one of the 256 regions takes its decision in the same update,
    // where the clock would slice them across the bucket. Each sample is one such update on a
    // fresh copy of the started grid, scaled to 256 decisions (a region whose dwell is short
    // may take two).
    let (grid, clock, calendar) = grid();
    let due = every_region_due(&grid, &clock);
    let sample = || {
        let mut copy = grid.clone();
        let started = Instant::now();
        copy.update(&due, &calendar);
        let took = started.elapsed().as_secs_f64();
        let decisions = (copy.decisions_taken() - grid.decisions_taken()) as f64;
        took * 256.0 / decisions
    };
    std::hint::black_box(sample());
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| sample() * 1.0e3)
        .collect();
    bench::record("euc_weather::bench_regions", "ms", &samples);
}

/// Batches of [`BATCH`] queries timed together in one wind sample, so a sample spans about
/// 4 ms and a run of the default 15 about 60 ms, long enough to average over a burst of steal
/// on a shared VM (WTHR-14). The recorded figure is still one query's or one batch's.
const SAMPLE_BATCHES: usize = 32;

/// Times `batch` (one batch of [`BATCH`] queries) [`SAMPLE_BATCHES`] times a sample, after one
/// warm-up, and returns each sample's milliseconds a batch. Every timed batch is one unit of
/// the instruction report (VER-16), which `record_counted` then records as a `batch`: the
/// report's figure divided by 1,024 is one query's.
fn wind_samples<T>(name: &str, mut batch: impl FnMut() -> T) -> Vec<f64> {
    println!("{name}: {}", bench::host_header());
    let steal = bench::StealMeter::start();
    std::hint::black_box(batch());
    bench::count_from_here();
    let per_batch_ms: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let started = Instant::now();
            for _ in 0..SAMPLE_BATCHES {
                std::hint::black_box(bench::counted(&mut batch));
            }
            started.elapsed().as_secs_f64() * 1.0e3 / SAMPLE_BATCHES as f64
        })
        .collect();
    bench::record_counted(name, "batch");
    println!(
        "{name}: {} over the run; a counted batch is {BATCH} queries",
        steal.report()
    );
    per_batch_ms
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_wind_one() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // One query is too short to time: time the batch's queries one at a time and record one.
    let (wind, t) = following_wind();
    let queries = wind_queries(t);
    const NAME: &str = "euc_weather::bench_wind_one";
    let per_batch_ms = wind_samples(NAME, || {
        queries
            .iter()
            .map(|q| wind.sample(q.pos, q.altitude_m, q.t_game_s).velocity_m_s.x)
            .sum::<f32>()
    });
    let per_query_ns: Vec<f64> = per_batch_ms
        .iter()
        .map(|ms| ms * 1.0e6 / BATCH as f64)
        .collect();
    bench::record(NAME, "ns", &per_query_ns);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_wind_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (wind, t) = following_wind();
    let queries = wind_queries(t);
    let mut out = vec![WindSample::default(); BATCH];
    const NAME: &str = "euc_weather::bench_wind_batch";
    let per_batch_ms = wind_samples(NAME, || {
        wind.sample_batch(&queries, &mut out);
    });
    bench::record(NAME, "ms", &per_batch_ms);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_wetness() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // The P5 tick the budget row names (WTHR-09): the coarse surface integrating (once a
    // game second, every one of the 256 regions one step), one slice of exposure classes
    // (9 regions, four classes each) and 26 clipmap rows, with shelter masks resident. Each
    // sample is one such tick on fresh copies.
    println!("bench_wetness: {}", bench::host_header());
    let (surface, grid, shelter, clipmap) = sheltered_wetness();
    let sample = || {
        let (mut surface, mut clipmap) = (surface.clone(), clipmap.clone());
        let started = Instant::now();
        let rows = wetness_tick(&mut surface, &grid, &shelter, &mut clipmap);
        std::hint::black_box((rows, surface.at_s()));
        started.elapsed().as_secs_f64()
    };
    std::hint::black_box(sample());
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| sample() * 1.0e3)
        .collect();
    bench::record("euc_weather::bench_wetness", "ms", &samples);
    // Printed, not recorded: a recentre of every level by more than 1/8 of it, and a
    // teleport that refills all three levels.
    let timed = |centre: WorldPos| {
        let mut copy = clipmap.clone();
        copy.set_centre(centre);
        let started = Instant::now();
        let rows = copy.refresh(&surface, Some(&shelter), 0);
        (started.elapsed().as_secs_f64() * 1.0e3, rows)
    };
    let (recentre_ms, recentre_rows) = timed(at(600.0, 600.0));
    let (teleport_ms, teleport_rows) = timed(at(20_000.0, -9_000.0));
    println!(
        "bench_wetness: recentre {recentre_ms:.3} ms ({recentre_rows} rows and columns), \
         teleport {teleport_ms:.3} ms ({teleport_rows} rows)"
    );
}
